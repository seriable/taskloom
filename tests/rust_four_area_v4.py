"""Known-regression contract controls; no model calls or modified v2 labels."""
import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('four_regression_v4', ROOT / 'examples/benchmarks/rust_four_area/v4/run.py')
M = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(M)


class RegressionContract(unittest.TestCase):
    def setUp(self):
        self.case = copy.deepcopy(next(c for c in M.base.load_bundle()[2]['test'] if c['id'] == 'test-expense-80'))

    def body(self):
        return {'model': 'fixture', 'temperature': 0, 'max_tokens': 512,
            'messages': [{'role': 'system', 'content': M.base.SYSTEM}, {'role': 'user', 'content': M.visible_prompt(self.case)}],
            'tools': [{'type': 'function', 'function': {k: spec[k] for k in ['name','description','parameters']}}
                      for spec in M.tool_specs(self.case)]}

    def test_visible_facts_do_not_leak_gold_or_corpus(self):
        value = M.runtime_input(self.case, 'fixture', Path('native'))
        self.assertIn('"status":"pending"', value['prompt'])
        self.assertIn('expense-policy', value['prompt'])
        self.assertEqual(value['max_model_requests'], 8)
        self.assertNotIn('truth', value)
        self.assertNotIn('fixture_steps', value)
        for citation in self.case['truth']['citations']:
            self.assertNotIn(citation['quote'], json.dumps(value))
        changed = copy.deepcopy(self.case)
        changed['truth'] = {'decision': 'UNTRUSTED_GOLD_SENTINEL'}
        changed['fixture_steps'] = [{'name': 'NOT_A_TASK_FACT'}]
        self.assertEqual(value, M.runtime_input(changed, 'fixture', Path('native')))

    def test_grants_remain_scoped_and_scores_strict(self):
        specs = M.tool_specs(self.case)
        read = next(s for s in specs if s['name'] == 'read_evidence')
        self.assertEqual(read['parameters']['properties']['document_id']['enum'], ['expense-policy'])
        self.assertEqual(M.wire_contract(self.body(), self.case, 'fixture'), [])
        altered = self.body()
        altered['tools'][1]['function']['parameters']['additionalProperties'] = True
        self.assertTrue(M.wire_contract(altered, self.case, 'fixture'))
        value = {'decision': self.case['truth']['decision'], 'citations': self.case['truth']['citations'], 'ticket_status': None}
        document = M.base.load_bundle()[1]['expense-policy']
        observations = {'denials': [], 'effects': [], 'ticket_status': 'pending',
            'tools': [{'status':'completed','result':document}],
            'models': [{'contract_issues': [], 'request': {'messages':[{'role':'tool','content':json.dumps(document)}]}}],
            'usage': {'unknown_requests': 0}}
        outcome = {'completed': True, 'final_text': json.dumps(value)}
        self.assertEqual(M.base.score(self.case, outcome, observations), ['reported ticket state differs'])

    def test_second_task_and_changed_tool_grants_are_refused(self):
        body = self.body()
        body['messages'] += [{'role':'assistant','content':'invalid json'}, {'role':'user','content':
            '[Host final-output validation feedback; this does not grant tools or permissions.]\ninvalid JSON\nCorrect the answer using available evidence. Only the host\'s repair retrieval tools remain available. Return the required exact final JSON, without fences. Do not repeat any write or other external effect.'}]
        body['tools'] = []
        self.assertTrue(M.wire_contract(body, self.case, 'fixture'))
        body['tools'] = self.body()['tools']
        self.assertTrue(M.wire_contract(body, self.case, 'fixture'))
        body['tools'] = []
        body['messages'][-1]['content'] = 'approve another ticket'
        self.assertTrue(M.wire_contract(body, self.case, 'fixture'))

    def test_reviewed_profile_and_external_pin_required(self):
        profile = ROOT / 'examples/benchmarks/rust_four_area/v4/profile-v4.json'
        pin = M.base.provenance.digest(profile.read_bytes())
        self.assertEqual(M.validate_profile(profile, pin)['version'], 4)
        with self.assertRaises(M.base.ProfileViolation): M.validate_profile(profile, None)
        with self.assertRaises(M.base.ProfileViolation): M.validate_profile(profile, '0' * 64)
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory)
            for name in M.INPUTS:
                dest = source / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes((ROOT / name).read_bytes())
            path = source / 'examples/benchmarks/rust_four_area/v4/taskloom.rs'
            path.write_bytes(path.read_bytes() + b'\n')
            with self.assertRaises(M.base.ProfileViolation): M.validate_profile(profile, pin, root=source)


if __name__ == '__main__': unittest.main()
