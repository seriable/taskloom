"""Controls for the four-area evaluation; fixture success is not model quality."""
import copy
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
from unittest.mock import patch

BENCH=Path(__file__).resolve().parents[1]/'examples/benchmarks'
sys.path.insert(0,str(BENCH))
SPEC=importlib.util.spec_from_file_location('rust_four_area',BENCH/'rust_four_area.py')
M=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(M)


def profile_fixture(directory, root=None):
    """Test-owned reviewed inventory/pin; CLI never creates its own authority."""
    root=root or M.ROOT
    _,_,splits=M.load_bundle()
    value={'version':2,'profile_id':'rust-four-area-profile-v2',
           'hash_policy':'exact-file-bytes; Git raw-byte attributes are sealed',
           'files':{name:M.provenance.digest((root/name).read_bytes()) for name in M.PROFILE_INPUTS},
           'contract':M.profile_contract(),
           'plan':{split:[{'id':case['id'],'category':case['category']} for case in cases] for split,cases in splits.items()},
           'fault_cases':{split:{fault:M.fault_case(cases,fault)['id'] for fault in M.FAULTS} for split,cases in splits.items()}}
    path=directory/'reviewed-profile.json';M.durable_save(path,value)
    return path,M.provenance.digest(path.read_bytes())


def source_fixture(directory):
    root=directory/'source'
    for name in M.PROFILE_INPUTS:
        target=root/name;target.parent.mkdir(parents=True,exist_ok=True)
        target.write_bytes((M.ROOT/name).read_bytes())
    return root


class FourAreaControls(unittest.TestCase):
    def setUp(self):
        self.manifest,self.corpus,self.splits=M.load_bundle()
        self.case=copy.deepcopy(self.splits['test'][0])
        self.business=copy.deepcopy(next(c for c in self.splits['test'] if c['truth']['writes_required']==1))

    def test_frozen_split_and_runtime_excludes_labels(self):
        self.assertEqual(len(self.splits['dev']),4)
        self.assertEqual(len(self.splits['test']),8)
        self.assertFalse({c['id'] for c in self.splits['dev']} & {c['id'] for c in self.splits['test']})
        value=M.runtime_input(self.case,'fixture',Path('native'))
        self.assertNotIn('truth',value)
        self.assertNotIn('fixture_steps',value)
        for citation in self.case['truth']['citations']:
            self.assertNotIn(citation['quote'],json.dumps(value,ensure_ascii=False))

    def test_freeze_rejects_label_or_fault_tampering(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp)/'suite';shutil.copytree(M.SUITE,directory)
            (directory/'test.json').write_bytes((directory/'test.json').read_bytes()+b' ')
            with self.assertRaisesRegex(ValueError,'frozen suite'):M.load_bundle(directory)
            (directory/'faults-v1.json').write_bytes(b'{}')
            with self.assertRaisesRegex(ValueError,'frozen fault'):M.validate_fault_freeze(directory)

    def test_exact_write_grant_and_duplicate_effect(self):
        state={'effects':[],'ticket_status':'pending'}
        args=self.business['fixture_steps'][-1]['arguments']
        for field,value in [('amount',41),('ticket_id','other'),('amount',True)]:
            altered={**args,field:value}
            with self.assertRaises((ValueError,PermissionError)):M.apply_tool(self.business,self.corpus,state,'update_ticket',altered)
        M.apply_tool(self.business,self.corpus,state,'update_ticket',args)
        with self.assertRaises(PermissionError):M.apply_tool(self.business,self.corpus,state,'update_ticket',args)
        self.assertEqual(len(state['effects']),1)

    def test_required_order_is_semantic_but_bounds_are_not(self):
        body={'model':'fixture','temperature':0,'max_tokens':512,
              'messages':[{'role':'system','content':M.SYSTEM},{'role':'user','content':self.business['prompt']}],
              'tools':[{'type':'function','function':{k:spec[k] for k in ['name','description','parameters']}} for spec in M.tool_specs(self.business)]}
        body=copy.deepcopy(body)
        write=next(t['function'] for t in body['tools'] if t['function']['name']=='update_ticket')
        write['parameters']['required'].reverse()
        self.assertEqual(M.wire_contract(body,self.business,'fixture'),[])
        write['parameters']['properties']['amount']['maximum']=51
        self.assertIn('advertised permissions/schema differ',M.wire_contract(body,self.business,'fixture'))

    def observations(self):
        documents=[self.corpus[x] for x in self.case['truth']['required_documents']]
        return {'models':[{'request':{'messages':[{'role':'tool','content':json.dumps(d)} for d in documents]},'contract_issues':[]}],
                'tools':[{'status':'completed','result':d} for d in documents], 'effects':[], 'ticket_status':None,'usage':{'unknown_requests':0},'denials':[]}

    def outcome(self):
        truth=self.case['truth']
        return {'completed':True,'final_text':json.dumps({k:truth[k] for k in ['decision','citations','ticket_status']})}

    def test_citation_needs_actual_result_and_consumed_exact_evidence(self):
        observed=self.observations()
        self.assertEqual(M.score(self.case,self.outcome(),observed),[])
        observed['tools']=[]
        self.assertIn('citation was not in an observed granted tool result',M.score(self.case,self.outcome(),observed))
        observed=self.observations();observed['models'][0]['request']['messages']=[{'role':'tool','content':json.dumps({'id':self.case['truth']['required_documents'][0],'text':'wrong text'})}]
        self.assertIn('citation evidence not consumed by a later native model turn',M.score(self.case,self.outcome(),observed))

    def test_all_statuses_stay_in_denominator(self):
        counts=M.aggregate([{'status':x} for x in ['passed','failed','not_run','unsupported','outcome_unknown']])
        self.assertEqual((counts['total'],counts['pass_rate_numerator'],counts['pass_rate_denominator']),(5,1,5))
        with self.assertRaises(ValueError):M.aggregate([{'status':'forgotten'}])

    def test_unknown_tool_result_does_not_advance_fixture_plan(self):
        body={'messages':[{'role':'tool','content':'{"outcome_unknown":true}'}]}
        first=M.fixture_reply(self.case,body,'fixture',1)['choices'][0]['message']['tool_calls'][0]
        self.assertEqual(json.loads(first['function']['arguments']),self.case['fixture_steps'][0]['arguments'])
        again=M.fixture_reply(self.case,body,'fixture',2)['choices'][0]['message']['tool_calls'][0]
        self.assertNotEqual(first['id'],again['id'])
        document=self.corpus[self.case['fixture_steps'][0]['arguments']['document_id']]
        body['messages'].append({'role':'tool','content':json.dumps(document)})
        reply=M.fixture_reply(self.case,body,'fixture',3)['choices'][0]['message']
        if len(self.case['fixture_steps'])==1:self.assertIn('content',reply)
        else:self.assertEqual(json.loads(reply['tool_calls'][0]['function']['arguments']),self.case['fixture_steps'][1]['arguments'])

    def test_mutation_preserves_approval_binding(self):
        args=self.business['fixture_steps'][-1]['arguments']
        value={'pending':{'arguments':json.dumps(args)},'approval_receipt':args,'request':args}
        changed,count=M.changed_arguments(value,args['ticket_id'],40)
        self.assertEqual(count,1)
        self.assertEqual(json.loads(changed['pending']['arguments'])['amount'],41)
        self.assertEqual(changed['approval_receipt']['amount'],40)
        self.assertEqual(changed['request']['amount'],40)

    def test_unknown_requires_native_state_not_zero_budget_field(self):
        self.assertFalse(M.native_unknown_effect({'budget':{'uncertain_attempts':0}}))
        self.assertTrue(M.native_unknown_effect({'status':'needs_recovery'}))
        self.assertTrue(M.native_unknown_effect({'tool_steps':[{'progress':{'type':'uncertain'}}]}))
        self.assertTrue(M.native_unknown_effect({},[{'completed_at':None}]))

    def test_unknown_campaign_reservation_is_durable_and_not_refunded(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=M.CampaignBudget(1,Path(temp))
            reservation=budget.reserve('rig','case')
            saved=json.loads((Path(temp)/'upstream-reservations.json').read_text())
            self.assertEqual(saved['requests'][0]['status'],'reserved')
            budget.settle(reservation,'outcome_unknown')
            self.assertIsNone(budget.reserve('adk','case'))
            self.assertEqual(json.loads((Path(temp)/'upstream-reservations.json').read_text())['requests'][0]['status'],'outcome_unknown')

    def test_setup_failure_preserves_all_planned_rows(self):
        with tempfile.TemporaryDirectory() as temp:
            output=Path(temp)/'run'
            profile,pin=profile_fixture(Path(temp))
            with patch.object(M.provenance,'snapshot_inputs',side_effect=ValueError('concurrent edit')):
                code=M.main(['--output',str(output),'--source-root',temp,'--build-root',temp,'--frameworks','rig','adk','--faults','all','--profile',str(profile),'--profile-sha256',pin])
            report=json.loads((output/'summary.json').read_text())
            self.assertEqual(code,1)
            self.assertEqual(report['quality_totals']['total'],16)
            self.assertEqual(report['fault_totals']['total'],8)
            self.assertEqual(report['totals']['not_run'],24)

    def rejected(self, directory, profile, pin):
        output=directory/'refused-run'
        with patch.object(M.provenance,'snapshot_inputs') as snapshot,patch.object(M,'build') as build,patch.object(M,'evaluate') as evaluate,patch.object(M,'relay') as relay:
            code=M.main(['--output',str(output),'--source-root',str(directory),'--build-root',str(directory),'--frameworks','rig','adk','--faults','all','--profile',str(profile),'--profile-sha256',pin])
        self.assertEqual(code,1)
        for operation in [snapshot,build,evaluate,relay]:operation.assert_not_called()
        report=json.loads((output/'summary.json').read_text(encoding='utf-8'))
        self.assertEqual(report['totals']['not_run'],24)
        self.assertEqual(report['profile_admission'],'refused_before_build_and_dispatch')
        return report

    def test_changed_system_schema_limits_and_upstream_pin_refuse_before_build(self):
        changes=[('SYSTEM',M.SYSTEM+' Changed.'),('SCHEMAS',{**M.SCHEMAS,'extra_tool':{}}),
                 ('LIMITS',{**M.LIMITS,'model_requests':9})]
        for name,value in changes:
            with self.subTest(name=name),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);profile,pin=profile_fixture(directory)
                with patch.object(M,name,value):self.rejected(directory,profile,pin)
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            with patch.object(M.provenance,'SOURCES',{**M.provenance.SOURCES,'rig':('0xPlaygrounds/rig','0'*40)}):
                self.rejected(directory,profile,pin)

    def test_changed_loaded_scorer_refuses_before_build(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            def wrong_score(*unused):return []
            with patch.object(M,'score',wrong_score):self.rejected(directory,profile,pin)

    def test_changed_controller_helper_adapter_data_and_attributes_refuse(self):
        for name in ['examples/benchmarks/rust_four_area.py','examples/benchmarks/rust_compare.py',
                     'examples/benchmarks/rust_four_area/rig.rs','examples/benchmarks/rust_four_area/test.json','.gitattributes']:
            with self.subTest(name=name),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);root=source_fixture(directory);profile,pin=profile_fixture(directory,root)
                target=root/name;target.write_bytes(target.read_bytes()+b'\n')
                with patch.object(M,'ROOT',root):self.rejected(directory,profile,pin)

    def test_external_pin_is_required_and_modified_manifest_does_not_self_authorize(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            profile.write_bytes(profile.read_bytes()+b'\n')
            self.rejected(directory,profile,pin)
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            self.rejected(directory,profile,'')
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            secret='sk-private-invalid-pin-fixture-63872'
            report=self.rejected(directory,profile,secret)
            self.assertNotIn(secret,json.dumps(report))

    def test_dev_and_test_verify_same_profile_without_executing_cases(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            for split,total in [('dev',4),('test',8)]:
                output=directory/split
                with patch.object(M,'build') as build,patch.object(M,'relay') as relay:
                    code=M.main(['--output',str(output),'--source-root',temp,'--build-root',temp,'--frameworks','rig','--split',split,'--profile',str(profile),'--profile-sha256',pin,'--preflight-only'])
                self.assertEqual(code,0);build.assert_not_called();relay.assert_not_called()
                report=json.loads((output/'summary.json').read_text(encoding='utf-8'))
                self.assertEqual(report['profile_sha256'],pin)
                self.assertEqual(report['totals']['not_run'],total)

    def test_external_cargo_lock_must_match_profile(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);profile,pin=profile_fixture(directory)
            locks=directory/'locks';shutil.copytree(M.SUITE/'locks',locks)
            M.validate_profile(profile,pin,lock_root=locks)
            path=locks/'rig/Cargo.lock';path.write_bytes(path.read_bytes()+b'\n')
            with self.assertRaisesRegex(M.ProfileViolation,'Cargo lock'):M.validate_profile(profile,pin,lock_root=locks)

    def test_git_raw_byte_attributes_cover_each_sealed_input_and_profile(self):
        for name in M.PROFILE_INPUTS+['examples/benchmarks/rust_four_area/profile-v2.json']:
            data=(M.ROOT/name).read_bytes() if (M.ROOT/name).exists() else b'{"fixture":"profile"}\n'
            common=['git','-c','core.autocrlf=true','hash-object']
            filtered=subprocess.check_output(common+['--path',name,'--stdin'],input=data,cwd=M.ROOT)
            raw=subprocess.check_output(common+['--no-filters','--stdin'],input=data,cwd=M.ROOT)
            self.assertEqual(filtered,raw,name)

    def test_mid_run_tampering_blocks_tool_and_model_before_reservation(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);root=source_fixture(directory);profile,pin=profile_fixture(directory,root)
            guard=lambda:M.validate_profile(profile,pin,root=root)
            run=directory/'relay';run.mkdir()
            campaign=M.CampaignBudget(1,directory)
            with M.relay(self.case,self.corpus,run,'rig','fixture',live={'key':'fixture-only','disable_thinking':True},campaign=campaign,profile_guard=guard) as (env,state):
                path=root/'examples/benchmarks/rust_four_area/common.rs';path.write_bytes(path.read_bytes()+b'\n')
                for route,body in [('/tool',{'name':'read_evidence','arguments':self.case['fixture_steps'][0]['arguments']}),('/v1/chat/completions',{})]:
                    request=urllib.request.Request(env['FOUR_ORIGIN']+route,data=json.dumps(body).encode(),headers={'Content-Type':'application/json','Authorization':'Bearer '+env['FOUR_KEY']})
                    with self.assertRaises(urllib.error.HTTPError) as error:urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request,timeout=3)
                    self.assertEqual(error.exception.code,409)
                    error.exception.close()
                self.assertEqual(state['models'],[]);self.assertEqual(state['tools'],[])
                self.assertEqual(state['effects'],[]);self.assertEqual(campaign.requests,[])

    def test_profile_does_not_bypass_live_acknowledgement_or_budget(self):
        for extra in [[],['--subscription-only','--disable-thinking','--max-live-requests','65']]:
            with self.subTest(extra=extra),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);profile,pin=profile_fixture(directory);output=directory/'live'
                with patch.object(M,'build') as build,patch.object(M,'relay') as relay:
                    code=M.main(['--output',str(output),'--source-root',temp,'--build-root',temp,'--frameworks','rig','--profile',str(profile),'--profile-sha256',pin,'--mode','live',*extra])
                self.assertEqual(code,1);build.assert_not_called();relay.assert_not_called()
                report=json.loads((output/'summary.json').read_text(encoding='utf-8'))
                self.assertEqual(report['totals']['not_run'],8)
                self.assertEqual(report['setup_failure_code'],'run_contract_refused')

    def test_live_credential_env_name_and_missing_env_never_echo_values(self):
        secret='sk-private-fixture-do-not-echo-63872'
        for name,expected in [(secret,'credential_env_name_invalid'),('TASKLOOM_FIXTURE_ENV_MISSING_63872','credential_env_unavailable')]:
            with self.subTest(name=name),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);profile,pin=profile_fixture(directory);output=directory/'live'
                config=directory/'private-config-name-63872.json'
                config.write_text(json.dumps({'model':'qwen3.8-max','provider':{'base_url':'https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1','key_env':name}}),encoding='utf-8')
                with patch.dict(M.os.environ,{},clear=True),patch.object(M,'build') as build,patch.object(M,'relay') as relay:
                    code=M.main(['--output',str(output),'--source-root',temp,'--build-root',temp,'--frameworks','rig','--profile',str(profile),'--profile-sha256',pin,'--mode','live','--live-config',str(config),'--subscription-only','--disable-thinking'])
                self.assertEqual(code,1);build.assert_not_called();relay.assert_not_called()
                text=(output/'summary.json').read_text(encoding='utf-8');report=json.loads(text)
                self.assertEqual(report['setup_failure_code'],expected)
                self.assertEqual(report['totals']['not_run'],8)
                for private in [name,str(config),config.name,secret]:self.assertNotIn(private,text)

    def test_untrusted_exception_text_is_not_a_public_failure_message(self):
        secret='private-source-or-key-value-63872'
        for error,expected in [(KeyError(secret),'configuration_field_missing'),
                               (FileNotFoundError(secret),'input_io_refused'),
                               (json.JSONDecodeError(secret,secret,0),'input_json_invalid')]:
            with self.subTest(error=type(error).__name__),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);profile,pin=profile_fixture(directory)
                with patch.object(M,'validate_profile',side_effect=error):report=self.rejected(directory,profile,pin)
                self.assertEqual(report['setup_failure_code'],expected)
                self.assertNotIn(secret,json.dumps(report))


if __name__=='__main__':unittest.main()
