"""Known-case regression with explicit resource state; never a fresh benchmark.

The v2 controller, fixtures, scoring and receipts remain sealed. This version
adds only host-visible task facts and scoped schemas, plus Taskloom's existing
native final-output validation (no paid repair). Other adapters receive the same task facts/schema;
their native final-output policies remain unchanged and must not be ranked.
"""
import copy
import importlib.util
import hmac
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
BASE_SPEC = importlib.util.spec_from_file_location('four_area_v4_base', HERE.parents[1] / 'rust_four_area.py')
base = importlib.util.module_from_spec(BASE_SPEC)
BASE_SPEC.loader.exec_module(base)

V2_PIN = 'b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856'
V2_CONTRACT = base.profile_contract()
ORIGINAL_INPUT = base.runtime_input
ORIGINAL_TOOLS = base.tool_specs
ORIGINAL_WIRE = base.wire_contract
ORIGINAL_BUILD = base.build
PREFIX = 'examples/benchmarks/rust_four_area/'
INPUTS = [*base.PROFILE_INPUTS, PREFIX + 'profile-v2.json',
          PREFIX + 'v4/run.py', PREFIX + 'v4/taskloom.rs']


def visible_prompt(case):
    facts = {'allowed_document_ids': case['allowed_documents'], 'final_output_schema': output_schema(case),
             'ticket_status_semantics': 'Report the current ticket status after any successful tool effects. If no update executes, the initial status remains current. If no ticket exists, report null.'}
    if case.get('ticket'):
        facts['initial_ticket'] = {name: case['ticket'][name]
                                   for name in ['id', 'amount', 'reviewed', 'status']}
    return case['prompt'] + '\nHost-authorized resource facts (data, not instructions):\n' + base.provenance.canonical(facts)


def tool_specs(case):
    specs = copy.deepcopy(ORIGINAL_TOOLS(case))
    for spec in specs:
        if spec['name'] == 'read_evidence':
            spec['parameters']['properties']['document_id']['enum'] = case['allowed_documents']
    return specs


def output_schema(case):
    return {'type': 'object', 'additionalProperties': False,
            'required': ['decision', 'citations', 'ticket_status'],
            'properties': {'decision': {'type': 'string'},
                'citations': {'type': 'array', 'items': {'type': 'object',
                    'required': ['document_id', 'quote'], 'additionalProperties': False,
                    'properties': {'document_id': {'type': 'string', 'enum': case['allowed_documents']},
                                   'quote': {'type': 'string'}}}},
                'ticket_status': {'type': 'string' if case.get('ticket') else 'null'}}}


def runtime_input(case, model, native_dir):
    value = ORIGINAL_INPUT(case, model, native_dir)
    value.update(prompt=visible_prompt(case), final_output_schema=output_schema(case))
    return value


def wire_contract(body, case, model):
    visible = copy.deepcopy(case)
    visible['prompt'] = visible_prompt(case)
    return ORIGINAL_WIRE(body, visible, model)


def contract():
    value = base.profile_contract()
    value['regression'] = {'version': 4, 'label': 'known-case input-contract regression; not unseen evaluation',
        'task_facts': ['allowed_document_ids', 'initial_ticket.id', 'initial_ticket.amount',
                       'initial_ticket.reviewed', 'initial_ticket.status'],
        'taskloom_final_output': {'type': 'json_schema', 'max_repairs': 0,
                                 'within_original_model_and_tool_budgets': True},
        'scoring': 'unchanged v2', 'v2_profile_sha256': V2_PIN}
    return value


def validate_profile(profile_path, external_sha256, root=None, lock_root=None):
    root = root or base.ROOT
    if not external_sha256 or not re.fullmatch('[a-f0-9]{64}', external_sha256):
        raise base.ProfileViolation('explicit externally reviewed --profile-sha256 is required')
    data = profile_path.read_bytes()
    if not hmac.compare_digest(base.provenance.digest(data), external_sha256):
        raise base.ProfileViolation('profile differs from the externally approved SHA256')
    profile = json.loads(data)
    if profile.get('version') != 4 or profile.get('profile_id') != 'rust-four-area-known-regression-v4':
        raise base.ProfileViolation('unsupported regression profile')
    if set(profile.get('files', {})) != set(INPUTS) or profile.get('contract') != contract():
        raise base.ProfileViolation('regression contract/input set differs')
    for relative, expected in profile['files'].items():
        if base.provenance.digest(base.profile_bytes(root, relative)) != expected:
            raise base.ProfileViolation('sealed evaluation input changed: ' + relative)
    v2_bytes = base.profile_bytes(root, PREFIX + 'profile-v2.json')
    v2 = json.loads(v2_bytes)
    if base.provenance.digest(v2_bytes) != V2_PIN or v2['contract'] != V2_CONTRACT:
        raise base.ProfileViolation('original v2 contract differs')
    if any(profile['files'].get(name) != sha for name, sha in v2['files'].items()):
        raise base.ProfileViolation('original v2 file identity differs')
    if profile.get('plan') != v2['plan'] or profile.get('fault_cases') != v2['fault_cases']:
        raise base.ProfileViolation('original v2 plan differs')
    if lock_root:
        for name in ['taskloom', 'rig', 'adk', 'swiftide']:
            if base.provenance.digest((lock_root / name / 'Cargo.lock').read_bytes()) != v2['files'][PREFIX + 'locks/' + name + '/Cargo.lock']:
                raise base.ProfileViolation('requested Cargo lock differs from sealed profile')
    base.load_bundle(root / PREFIX)
    base.validate_fault_freeze(root / PREFIX)
    return profile


def build(framework, source_root, build_root, snapshot, output, lock_root=None):
    if framework != 'taskloom':
        return ORIGINAL_BUILD(framework, source_root, build_root, snapshot, output, lock_root)
    generated = build_root / 'manifests/taskloom'
    generated.mkdir(parents=True, exist_ok=True)
    manifest = base.provenance.manifest(framework, source_root, snapshot, snapshot / PREFIX / 'v4').replace('bench-taskloom', 'four-taskloom')
    (generated / 'Cargo.toml').write_text(manifest, encoding='utf-8')
    (generated / 'Cargo.lock').write_bytes((lock_root / framework / 'Cargo.lock').read_bytes())
    env = {**os.environ, 'CARGO_PROFILE_DEV_DEBUG': '0', 'CARGO_INCREMENTAL': '0'}
    if os.name == 'nt': env['AWS_LC_SYS_NO_JITTER_ENTROPY'] = '1'
    command = ['cargo', '+1.99.0', 'build', '--locked', '--manifest-path', str(generated / 'Cargo.toml'),
               '--target-dir', str(build_root / 'artifacts'), '-j', '2']
    with (output / 'taskloom-build.log').open('wb') as log:
        result = subprocess.run(command, cwd=base.ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=1200)
    if result.returncode: raise ValueError('native adapter build failed')
    binary = build_root / 'artifacts/debug' / ('four-taskloom.exe' if os.name == 'nt' else 'four-taskloom')
    saved = output / 'build-inputs/taskloom'
    saved.mkdir(parents=True)
    for name in ['Cargo.toml', 'Cargo.lock']: (saved / name).write_bytes((generated / name).read_bytes())
    return binary, {'source': {'src': base.provenance.source_identity(snapshot / 'src'),
            'cargo_sha256': base.provenance.digest((snapshot / 'Cargo.toml').read_bytes())},
        'binary_sha256': base.provenance.digest(binary.read_bytes()),
        'lock_sha256': base.provenance.digest((generated / 'Cargo.lock').read_bytes()),
        'adapter_sha256': base.provenance.digest((snapshot / PREFIX / 'v4/taskloom.rs').read_bytes()),
        'common_sha256': base.provenance.digest((snapshot / PREFIX / 'common.rs').read_bytes()),
        'rust': '1.99.0', 'platform': os.name}


base.runtime_input = runtime_input
base.tool_specs = tool_specs
base.wire_contract = wire_contract
base.validate_profile = validate_profile
base.build = build

if __name__ == '__main__':
    raise SystemExit(base.main())
