"""Pinned, owned local Kubernetes acceptance. No tools/images are downloaded.

Use an externally reviewed SHA256 run specification and a new output directory.
This runs real local components with a labelled loopback HTTP model fixture;
it does not establish cloud inference, NetworkPolicy enforcement or production SLO.
Python 3.11+ and a local Linux Docker daemon are required.
"""
import argparse
import base64
import copy
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import tarfile
import time
import uuid


# Fixed fixture and integration harness are readable source, emitted only into the new private run.
FIXTURE_SOURCE = r'''
use std::{env,io::{Read,Write},net::{TcpListener,TcpStream},sync::atomic::{AtomicU64,Ordering},time::Duration};
static SEQUENCE:AtomicU64=AtomicU64::new(0);
fn main(){
 if env::args().any(|arg|arg=="--check"){std::process::exit(if TcpStream::connect("127.0.0.1:8081").is_ok(){0}else{1});}
 let listener=TcpListener::bind("127.0.0.1:8081").expect("fixture bind");
 let expected=env::var("TASKLOOM_MODEL_KEY").expect("fixture-only env required");
 println!("{{\"fixture\":true,\"listen\":\"127.0.0.1:8081\",\"cloud\":false}}");
 for socket in listener.incoming(){let Ok(mut socket)=socket else{continue};let expected=expected.clone();std::thread::spawn(move||{
  let _=socket.set_read_timeout(Some(Duration::from_secs(10)));let mut bytes=Vec::new();let mut buffer=[0;4096];
  let boundary=loop{let Ok(count)=socket.read(&mut buffer)else{return};if count==0{return}bytes.extend_from_slice(&buffer[..count]);if bytes.len()>1048576{return}if let Some(pos)=bytes.windows(4).position(|v|v==b"\r\n\r\n"){break pos+4}};
  let header=String::from_utf8_lossy(&bytes[..boundary]).to_string();let mut length=0;let mut authorized=false;
  for line in header.lines().skip(1){if let Some((name,value))=line.split_once(':'){if name.eq_ignore_ascii_case("content-length"){length=value.trim().parse::<usize>().unwrap_or(1048577)}if name.eq_ignore_ascii_case("authorization"){authorized=value.trim()==format!("Bearer {expected}")}}}
  if length>1048576{return}while bytes.len()<boundary+length{let Ok(count)=socket.read(&mut buffer)else{return};if count==0{return}bytes.extend_from_slice(&buffer[..count]);}
  if !authorized||!header.starts_with("POST /v1/chat/completions "){let _=socket.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");return}
  let body=String::from_utf8_lossy(&bytes[boundary..boundary+length]);let marker=body.split("k8s-probe:").nth(1).unwrap_or("").chars().take_while(|c|c.is_ascii_alphanumeric()||*c=='-').take(128).collect::<String>();
  let sequence=SEQUENCE.fetch_add(1,Ordering::SeqCst)+1;println!("{{\"fixture\":true,\"sequence\":{sequence},\"request_bytes\":{length},\"marker\":\"{marker}\"}}");
  let response=format!(r#"{{"id":"owned-k8s-fixture-{sequence}","object":"chat.completion","model":"k8s-fixture","choices":[{{"index":0,"message":{{"role":"assistant","content":"Fixture completed safely."}},"finish_reason":"stop"}}],"usage":{{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}}}}"#);
  let _=socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",response.len()).as_bytes());let _=socket.write_all(response.as_bytes());
 });}
}
'''

APPLICATION_PROGRAM = r'''"""Actual owned local K8s candidate components. No cloud model or production SLO."""
from pathlib import Path
import base64, copy, hashlib, json, os, socket, subprocess, time, urllib.error, urllib.request, uuid

B = Path(__file__).resolve().parent
PRIVATE = B / 'private'
INPUTS = json.loads((B / 'inputs.json').read_text())
NS = INPUTS['namespace']
CLUSTER = INPUTS['cluster_name']
KUBE = [INPUTS['kubectl'], '--kubeconfig', INPUTS['kubeconfig'], '--context', 'kind-' + CLUSTER,
        '--cache-dir', str(PRIVATE / 'kubectl-cache')]
IMAGE = INPUTS['app_image']
PG_IMAGE = INPUTS['postgres_image']
EXPECTED = [INPUTS['cli_sha256'], INPUTS['admin_sha256']]
NAMES = ['owned_namespace', 'real_postgres_ready', 'cold_check_no_implicit_migration',
         'explicit_migration_job', 'two_api_two_worker_ready', 'actual_candidate_elf_in_all_pods',
         'public_health_no_secrets', 'missing_invalid_auth', 'sql_membership_role_scope',
         'both_api_replicas_share_catalog', 'queue_refuses_direct_execution',
         'task_before_worker_replacement', 'worker_replacement_new_uid',
         'task_after_worker_replacement', 'token_revocation_both_replicas',
         'disabled_queue_readiness_fails_closed', 'only_labelled_local_model_fixture']
REPORT = {'version': 1, 'scope': __doc__, 'source_commit': INPUTS['source_commit'],
          'namespace': NS, 'cluster': CLUSTER, 'cloud_model_requests': 0,
          'cases': {name: {'status': 'not_run'} for name in NAMES}, 'failures': [],
          'network_policy_enforcement': 'not verified: default kindnet does not enforce NetworkPolicy',
          'fixture_scaffold': 'candidate Helm renders; explicit test-only 127.0.0.1 model sidecar appended to each API/worker Deployment'}
ordinal = 0
forwards = []
phase = 'initialization'


def save(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')


def persist():
    values = list(REPORT['cases'].values())
    REPORT['totals'] = {state: sum(v['status'] == state for v in values) for state in ['passed', 'failed', 'not_run']}
    REPORT['totals']['denominator'] = len(values)
    save(B / 'app-report.json', REPORT)


def check(name, passed, **observed):
    REPORT['cases'][name] = {'status': 'passed' if passed else 'failed', **observed}
    persist()
    if not passed:
        raise RuntimeError(name)


def k(parts, data=None, allow=False, secret_output=False, timeout=120):
    global ordinal
    result = subprocess.run(KUBE + ['-n', NS] + list(map(str, parts)), input=data, capture_output=True, timeout=timeout)
    ordinal += 1
    if not secret_output:
        (PRIVATE / f'kubectl-{ordinal:03}.log').write_bytes(result.stdout + b'\n' + result.stderr)
    if result.returncode and not allow:
        raise RuntimeError('kubectl_command_failed')
    return result


def apply(objects, name):
    path = PRIVATE / (name + '.json')
    save(path, {'apiVersion': 'v1', 'kind': 'List', 'items': objects})
    return k(['apply', '-f', path])


def get(resource, label=None):
    parts = ['get', resource, '-o', 'json']
    if label:
        parts += ['-l', label]
    return json.loads(k(parts).stdout)


def pods(component):
    return get('pods', 'app.kubernetes.io/instance=goal,app.kubernetes.io/component=' + component)['items']


def rendered_objects(path):
    text=k(['create','--dry-run=client','--validate=false','-f',path,'-o','json']).stdout.decode()
    decoder=json.JSONDecoder();objects=[]
    while text.strip():
        value,end=decoder.raw_decode(text.lstrip());text=text.lstrip()[end:]
        objects.extend(value.get('items',[value]) if value.get('kind')=='List' else [value])
    return objects


def pgsql(statement):
    pod = get('pods', 'app=goal-postgres')['items'][0]['metadata']['name']
    return k(['exec', pod, '--', 'psql', '-X', '-U', 'taskloom_accept', '-d', 'taskloom_accept', '-Atc', statement]).stdout.decode().strip()


def forward(pod):
    sock = socket.socket(); sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]; sock.close()
    log = (PRIVATE / (pod + '-port-forward.log')).open('wb')
    process = subprocess.Popen(KUBE + ['-n', NS, 'port-forward', '--address', '127.0.0.1', 'pod/' + pod, str(port) + ':8080'], stdout=log, stderr=log)
    forwards.append((process, log))
    for _ in range(80):
        if process.poll() is not None:
            raise RuntimeError('owned_port_forward_exited')
        try:
            with socket.create_connection(('127.0.0.1', port), timeout=.2):
                return 'http://127.0.0.1:' + str(port)
        except OSError:
            time.sleep(.1)
    raise RuntimeError('port_forward_deadline')


def http(origin, path, token=None, body=None):
    headers = {'Content-Type': 'application/json'}
    if token:
        headers['Authorization'] = 'Bearer ' + token
    req = urllib.request.Request(origin + path, data=json.dumps(body).encode() if body is not None else None, headers=headers)
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=10) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        with error:
            return error.code, json.load(error)


def exec_api(parts, data=None, secret_output=False):
    return k(['exec', '-i', API_PODS[0], '-c', 'api', '--', *parts], data=data, secret_output=secret_output)


def file_api(name, value):
    exec_api(['sh', '-ec', 'cat > /tmp/' + name], json.dumps(value).encode())
    return '/tmp/' + name


def complete(origin, token, identity):
    prefix = '/tenants/kind-goal/projects/project-a/api'
    status, value = http(origin, prefix + '/queue/jobs', token, {'task': {'type': 'run', 'id': identity, 'prompt': 'k8s-probe:' + identity}, 'actor': 'untrusted-spoofed-client'})
    if status not in [200, 201, 202]:
        raise RuntimeError('queue_submission_refused')
    job_id = value.get('job', value).get('id', 'run-' + identity)
    for _ in range(200):
        status, value = http(origin, prefix + '/queue/jobs/' + job_id, token)
        job = value.get('job', value)
        if status == 200 and job.get('state') == 'completed':
            state_status, state = http(origin, prefix + '/runs/' + identity, token)
            if state_status != 200:
                raise RuntimeError('completed_run_missing')
            save(PRIVATE / (identity + '-run.json'), state)
            save(PRIVATE / (identity + '-job.json'), value)
            return value
        if job.get('state') in ['failed', 'stopped', 'waiting', 'paused']:
            save(PRIVATE / (identity + '-unexpected-job.json'), value)
            raise RuntimeError('unexpected_job_state')
        time.sleep(.2)
    raise RuntimeError('job_completion_deadline')


if (B/'app-report.json').exists():
    raise RuntimeError('choose_new_output_preserve_results')
persist()
try:
    phase = 'owned_namespace'
    if k(['get', 'namespace', NS], allow=True).returncode == 0:
        raise RuntimeError('owned_namespace_already_exists_choose_new_run')
    apply([{'apiVersion': 'v1', 'kind': 'Namespace', 'metadata': {'name': NS, 'labels': {'taskloom.io/acceptance-run': INPUTS['nonce'], 'taskloom.io/role': 'taskloom-ingress'}}}], 'namespace')
    namespace = get('namespace/' + NS)
    check(phase, namespace['metadata']['labels']['taskloom.io/acceptance-run'] == INPUTS['nonce'], uid=namespace['metadata']['uid'])
    password = uuid.uuid4().hex + uuid.uuid4().hex
    model_key = 'fixture-' + uuid.uuid4().hex
    database_url = 'postgres://taskloom_accept:' + password + '@goal-postgres:5432/taskloom_accept?sslmode=disable'
    secret = {'apiVersion': 'v1', 'kind': 'Secret', 'metadata': {'name': 'taskloom-secrets'}, 'type': 'Opaque', 'data': {name: base64.b64encode(value.encode()).decode() for name, value in {'postgres-password': password, 'database-url': database_url, 'model-key': model_key}.items()}}
    apply([secret], 'secrets')
    pg = {'apiVersion': 'apps/v1', 'kind': 'Deployment', 'metadata': {'name': 'goal-postgres'}, 'spec': {'replicas': 1, 'selector': {'matchLabels': {'app': 'goal-postgres'}}, 'template': {'metadata': {'labels': {'app': 'goal-postgres'}}, 'spec': {'automountServiceAccountToken': False, 'containers': [{'name': 'postgres', 'image': PG_IMAGE, 'imagePullPolicy': 'Never', 'env': [{'name': 'POSTGRES_PASSWORD', 'valueFrom': {'secretKeyRef': {'name': 'taskloom-secrets', 'key': 'postgres-password'}}}, {'name': 'POSTGRES_USER', 'value': 'taskloom_accept'}, {'name': 'POSTGRES_DB', 'value': 'taskloom_accept'}], 'ports': [{'containerPort': 5432}], 'readinessProbe': {'exec': {'command': ['pg_isready', '-h', '127.0.0.1', '-U', 'taskloom_accept', '-d', 'taskloom_accept']}, 'periodSeconds': 2}, 'volumeMounts': [{'name': 'data', 'mountPath': '/var/lib/postgresql/data'}]}], 'volumes': [{'name': 'data', 'emptyDir': {}}]}}}}
    service = {'apiVersion': 'v1', 'kind': 'Service', 'metadata': {'name': 'goal-postgres'}, 'spec': {'selector': {'app': 'goal-postgres'}, 'ports': [{'port': 5432, 'targetPort': 5432}]}}
    phase = 'real_postgres_ready'
    apply([pg, service], 'postgres')
    k(['rollout', 'status', 'deployment/goal-postgres', '--timeout=120s'])
    check(phase, pgsql('SHOW server_version').startswith(INPUTS['postgres_version']), server_version=INPUTS['postgres_version'], data_scope='owned ephemeral local Pod emptyDir')
    objects = rendered_objects(B/'explicit-migration-render.yaml')
    migration = next(v for v in objects if v['kind'] == 'Job')
    apply([v for v in objects if v['kind'] != 'Job'], 'maintenance-base')
    cold = copy.deepcopy(migration); cold['metadata']['name'] = 'goal-cold-no-migrate'
    cold['spec']['activeDeadlineSeconds'] = 60
    cold['spec']['template']['spec']['containers'][0]['args'] = ['taskloom', 'service-check', '/etc/taskloom/host.json']
    phase = 'cold_check_no_implicit_migration'
    apply([cold], 'cold-check')
    k(['wait', '--for=condition=Failed', 'job/goal-cold-no-migrate', '--timeout=70s'], allow=True, timeout=80)
    cold_status = get('job/goal-cold-no-migrate')['status']
    check(phase, cold_status.get('failed', 0) >= 1 and pgsql("SELECT to_regclass('public.taskloom_meta') IS NULL") == 't', expected_native_refusal=True, schema_created_by_readiness=False)
    phase = 'explicit_migration_job'
    apply([migration], 'migration')
    k(['wait', '--for=condition=Complete', 'job/' + migration['metadata']['name'], '--timeout=120s'])
    check(phase, pgsql('SELECT version FROM taskloom_meta WHERE singleton=1') == '3', schema=3, automatic_migration=False)
    objects = rendered_objects(B/'default-fixture-render.yaml')
    for value in objects:
        if value['kind'] == 'Deployment':
            value['spec']['template']['spec']['containers'].append({'name': 'model-fixture', 'image': IMAGE, 'imagePullPolicy': 'Never', 'command': ['/usr/local/bin/model-fixture'], 'env': [{'name': 'TASKLOOM_MODEL_KEY', 'valueFrom': {'secretKeyRef': {'name': 'taskloom-secrets', 'key': 'model-key'}}}], 'securityContext': {'readOnlyRootFilesystem': True, 'allowPrivilegeEscalation': False, 'capabilities': {'drop': ['ALL']}}, 'resources': {'requests': {'cpu': '10m', 'memory': '16Mi'}, 'limits': {'cpu': '1', 'memory': '128Mi'}}})
    phase = 'two_api_two_worker_ready'
    apply(objects, 'candidate-app-with-labelled-fixture-sidecar')
    for component in ['api', 'worker']:
        k(['rollout', 'status', 'deployment/goal-taskloom-' + component, '--timeout=150s'], timeout=160)
    API_PODS = [p['metadata']['name'] for p in pods('api')]
    WORKER_PODS = pods('worker')
    check(phase, len(API_PODS) == 2 and len(WORKER_PODS) == 2 and all(get('deployment/goal-taskloom-' + v)['status'].get('readyReplicas') == 2 for v in ['api', 'worker']), api_replicas=2, worker_replicas=2, image=IMAGE)
    phase = 'actual_candidate_elf_in_all_pods'
    hashes = []
    for component in ['api', 'worker']:
        for pod in pods(component):
            text = k(['exec', pod['metadata']['name'], '-c', component, '--', 'sha256sum', '/usr/local/bin/taskloom', '/usr/local/bin/taskloom-admin']).stdout.decode()
            hashes.append({'pod': pod['metadata']['name'], 'uid': pod['metadata']['uid'], 'node': pod['spec']['nodeName'], 'matching': all(value in text for value in EXPECTED)})
    check(phase, all(v['matching'] for v in hashes), pod_witnesses=hashes, cli_sha256=EXPECTED[0], admin_sha256=EXPECTED[1])
    ORIGINS = [forward(name) for name in API_PODS]
    phase = 'public_health_no_secrets'
    health = [http(url, '/health/ready') for url in ORIGINS] + [http(url, '/health/live') for url in ORIGINS]
    check(phase, all(v[0] == 200 for v in health) and all(private not in json.dumps(health) for private in [password, model_key, database_url]), healthy_replicas=2)
    prefix = '/tenants/kind-goal/projects/project-a/api'
    phase = 'missing_invalid_auth'
    check(phase, http(ORIGINS[0], prefix + '/setup')[0] == 401 and http(ORIGINS[1], prefix + '/setup', 'invalid-local-fixture-bearer')[0] == 401)
    tokens = {}; token_ids = {}
    for name, project, role in [('reader', 'project-a', 'reader'), ('runner', 'project-a', 'runner'), ('foreign', 'project-b', 'operator')]:
        catalog = json.loads(exec_api(['taskloom-admin', 'catalog']).stdout)
        path = file_api(name + '.json', {'id': name, 'enabled': True, 'memberships': [{'tenant': 'kind-goal', 'project': project, 'role': role}]})
        exec_api(['taskloom-admin', 'put-user', path, str(catalog['revision']), 'kind-host-operator'])
        issued = json.loads(exec_api(['taskloom-admin', 'issue', name, '/tmp/' + name + '.token', 'kind-host-operator']).stdout)
        token = exec_api(['cat', '/tmp/' + name + '.token'], secret_output=True).stdout.decode()
        (PRIVATE / (name + '.private-token')).write_text(token, encoding='utf-8'); tokens[name] = token; token_ids[name] = issued['token_id']
    quota = file_api('quota.json', {'currency': 'USD', 'max_cost_micros': 0, 'max_outstanding_attempts': 2})
    exec_api(['taskloom-admin', 'quota-set', 'kind-goal', 'project-a', quota, '0', 'kind-host-operator', 'explicit zero-price local fixture ceiling'])
    phase = 'sql_membership_role_scope'
    reader_write = http(ORIGINS[0], prefix + '/queue/jobs', tokens['reader'], {'task': {'type': 'run', 'id': 'denied-reader', 'prompt': 'not dispatched'}, 'actor': 'spoofed'})[0]
    check(phase, http(ORIGINS[0], prefix + '/setup', tokens['reader'])[0] == 200 and reader_write == 403 and http(ORIGINS[1], prefix + '/setup', tokens['foreign'])[0] == 403, reader_write_status=reader_write, foreign_project_status=403)
    phase = 'both_api_replicas_share_catalog'
    setup = [http(url, prefix + '/setup', tokens['runner']) for url in ORIGINS]
    check(phase, all(v[0] == 200 for v in setup), replicas=2)
    phase = 'queue_refuses_direct_execution'
    direct = http(ORIGINS[0], prefix + '/runs', tokens['runner'], {'id': 'denied-direct', 'prompt': 'not dispatched'})
    check(phase, direct[0] == 409, status_code=direct[0])
    phase = 'task_before_worker_replacement'
    first = complete(ORIGINS[0], tokens['runner'], 'before-replacement')
    check(phase, True, job_state='completed', job_id=first.get('job', first).get('id'))
    phase = 'worker_replacement_new_uid'
    victim = WORKER_PODS[0]; old_uids = {p['metadata']['uid'] for p in WORKER_PODS}
    for pod in WORKER_PODS:
        log = k(['logs', pod['metadata']['name'], '-c', 'model-fixture']).stdout
        (PRIVATE / (pod['metadata']['name'] + '-fixture-before.log')).write_bytes(log)
    k(['delete', 'pod', victim['metadata']['name'], '--wait=true'], timeout=80)
    k(['rollout', 'status', 'deployment/goal-taskloom-worker', '--timeout=120s'])
    replacements = pods('worker')
    check(phase, len(replacements) == 2 and any(p['metadata']['uid'] not in old_uids for p in replacements), prior_uids=sorted(old_uids), new_uids=[p['metadata']['uid'] for p in replacements], mode='one known-idle Pod replacement, same candidate binary, no zero-downtime/PDB-eviction claim')
    phase = 'task_after_worker_replacement'
    second = complete(ORIGINS[1], tokens['runner'], 'after-replacement')
    check(phase, True, job_state='completed', job_id=second.get('job', second).get('id'))
    phase = 'token_revocation_both_replicas'
    exec_api(['taskloom-admin', 'revoke', token_ids['reader'], 'kind-host-operator'])
    check(phase, all(http(url, prefix + '/setup', tokens['reader'])[0] == 401 for url in ORIGINS), no_api_restart=True)
    phase = 'disabled_queue_readiness_fails_closed'
    policy = http(ORIGINS[0], prefix + '/queue', tokens['runner'])[1]
    save(PRIVATE / 'policy-before-disable.json', policy)
    revision = policy.get('policy', policy).get('revision')
    if revision is None:
        revision = policy.get('control', {}).get('revision')
    null_path = file_api('disabled-queue.json', None)
    exec_api(['taskloom', '--config', '/etc/taskloom/project.json', 'queue-configure', null_path, str(revision), 'kind-host-operator', 'explicit owned readiness refusal probe'])
    ready = [http(url, '/health/ready')[0] for url in ORIGINS]
    check(phase, ready == [503, 503], statuses=ready, expected_fail_closed=True)
    phase = 'only_labelled_local_model_fixture'
    logs = []
    for component in ['api', 'worker']:
        for pod in pods(component):
            content = k(['logs', pod['metadata']['name'], '-c', 'model-fixture']).stdout
            (PRIVATE / (pod['metadata']['name'] + '-fixture-final.log')).write_bytes(content)
            logs.append(content.decode())
    check(phase, all('"cloud":false' in value for value in logs), configured_endpoint='127.0.0.1 sidecar only', model_alias='k8s-fixture', not_real_llm_quality=True)
except Exception as error:
    if phase in REPORT['cases'] and REPORT['cases'][phase]['status'] == 'not_run':
        REPORT['cases'][phase] = {'status': 'failed'}
    REPORT['failures'].append({'phase': phase, 'exception_type': type(error).__name__})
finally:
    for process, stream in forwards:
        if process.poll() is None:
            process.terminate(); process.wait(timeout=10)
        stream.close()
    for resource in ['pods', 'deployments', 'jobs', 'events', 'endpointslices']:
        try:
            value = k(['get', resource, '-o', 'json'], allow=True).stdout
            (PRIVATE / (resource + '-final.json')).write_bytes(value)
        except Exception:
            pass
    REPORT['status'] = 'passed' if not REPORT['failures'] and all(v['status'] == 'passed' for v in REPORT['cases'].values()) else 'failed'
    persist()
    print(json.dumps({'status': REPORT['status'], 'totals': REPORT['totals'], 'failures': REPORT['failures']}))
raise SystemExit(0 if REPORT['status'] == 'passed' else 1)
'''

STAGES = ['preflight', 'fixture_compile', 'image_build', 'cluster_create',
          'nodes_ready', 'image_load', 'helm_controls', 'application',
          'evidence_export', 'owned_cleanup']


class Refused(Exception):
    """Only fixed caller-safe codes are exposed; exception text stays private."""


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def digest(value):
    if not isinstance(value, str) or not re.fullmatch('[a-f0-9]{64}', value):
        raise Refused('invalid_sha256')
    return value


def keys(value, expected):
    if not isinstance(value, dict) or set(value) != set(expected):
        raise Refused('specification_shape_invalid')


def absolute(value):
    if not isinstance(value, str) or not Path(value).is_absolute():
        raise Refused('absolute_path_required')
    return Path(value)


def pinned_file(value):
    keys(value, ['path', 'sha256'])
    path = absolute(value['path'])
    if path.is_symlink() or sha(path) != digest(value['sha256']):
        raise Refused('pinned_file_mismatch')
    return path


def load_spec(path, expected):
    if sha(path) != digest(expected):
        raise Refused('external_spec_pin_mismatch')
    spec = json.loads(Path(path).read_text(encoding='utf-8'))
    keys(spec, ['controller_sha256', 'tools', 'images', 'binaries', 'source', 'guard_paths'])
    if sha(__file__) != digest(spec['controller_sha256']):
        raise Refused('controller_pin_mismatch')
    keys(spec['tools'], ['kind', 'helm', 'kubectl'])
    for tool in spec['tools'].values():
        keys(tool, ['path', 'sha256', 'version'])
        pinned_file({name: tool[name] for name in ['path', 'sha256']})
        if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', tool['version']):
            raise Refused('tool_version_invalid')
    keys(spec['images'], ['node', 'base', 'compiler', 'postgres'])
    for image in spec['images'].values():
        keys(image, ['reference', 'id', 'version'])
        if not isinstance(image['reference'], str) or not re.fullmatch('[a-z0-9][a-z0-9./_:@-]*', image['reference']):
            raise Refused('image_reference_invalid')
        if not re.fullmatch('sha256:[a-f0-9]{64}', image['id']):
            raise Refused('image_id_invalid')
    node = spec['images']['node']
    if not re.fullmatch('(?:[a-z0-9.-]+/)?kindest/node@sha256:[a-f0-9]{64}', node['reference']):
        raise Refused('digest_qualified_kindest_node_required')
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', node['version']):
        raise Refused('node_version_invalid')
    if node['version'].split('.')[:2] != spec['tools']['kubectl']['version'].split('.')[:2]:
        raise Refused('kubectl_node_minor_mismatch')
    if not re.fullmatch(r'[0-9]+\.[0-9]+(?:\.[0-9]+)?', spec['images']['postgres']['version']):
        raise Refused('postgres_version_invalid')
    keys(spec['binaries'], ['taskloom', 'admin', 'cli_build_witness'])
    for binary in spec['binaries'].values():
        pinned_file(binary)
    if spec['binaries']['taskloom']['sha256'] == spec['binaries']['admin']['sha256']:
        raise Refused('distinct_cli_admin_required')
    for name in ['taskloom', 'admin']:
        with Path(spec['binaries'][name]['path']).open('rb') as stream:
            header = stream.read(20)
        if len(header) != 20 or header[:6] != b'\x7fELF\x02\x01' or header[18:20] != b'\x3e\x00':
            raise Refused('linux_amd64_elf_required')
    keys(spec['source'], ['root', 'manifest', 'manifest_sha256', 'commit'])
    root = absolute(spec['source']['root'])
    manifest_path = pinned_file({'path': spec['source']['manifest'], 'sha256': spec['source']['manifest_sha256']})
    manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
    if not re.fullmatch('[a-f0-9]{40}', spec['source']['commit']) or manifest['source']['commit'] != spec['source']['commit']:
        raise Refused('source_identity_mismatch')
    records = {}
    for item in manifest['files']:
        name = item['path']
        if not isinstance(name, str) or '\\' in name or Path(name).is_absolute() or '..' in Path(name).parts:
            raise Refused('source_path_invalid')
        path = root / name
        if path.is_symlink() or not path.resolve().is_relative_to(root.resolve()) or sha(path) != digest(item['sha256']):
            raise Refused('source_file_mismatch')
        records[name] = item['sha256']
    chart = root / 'deploy/helm/taskloom'
    actual = {path.relative_to(root).as_posix() for path in chart.rglob('*') if path.is_file()}
    if not actual or actual != {name for name in records if name.startswith('deploy/helm/taskloom/')} or 'deploy/entrypoint.sh' not in records:
        raise Refused('chart_input_set_mismatch')
    witness = json.loads(Path(spec['binaries']['cli_build_witness']['path']).read_text(encoding='utf-8'))
    if witness.get('status') != 'passed' or witness.get('binary', {}).get('sha256') != spec['binaries']['taskloom']['sha256'] or witness.get('schema_version') != 3:
        raise Refused('cli_build_witness_mismatch')
    expected_sources = {name: value for name, value in records.items() if name in ['Cargo.toml', 'Cargo.lock'] or name.startswith('src/')}
    if witness.get('source_files') != expected_sources:
        raise Refused('cli_witness_source_mismatch')
    encoded = json.dumps(expected_sources, sort_keys=True, separators=(',', ':')).encode()
    if witness.get('source_sha256') != hashlib.sha256(encoded).hexdigest():
        raise Refused('cli_witness_source_digest_mismatch')
    if not isinstance(spec['guard_paths'], list):
        raise Refused('disk_guard_invalid')
    for guard in spec['guard_paths']:
        keys(guard, ['path', 'minimum_free_gib'])
        absolute(guard['path'])
        if type(guard['minimum_free_gib']) is not int or not 3 <= guard['minimum_free_gib'] <= 1024:
            raise Refused('disk_guard_invalid')
    return spec, manifest


def verify_owned_nodes(expected, current, cluster):
    if {node['id'] for node in expected} != {node['id'] for node in current}:
        raise Refused('owned_node_set_changed')
    for node in current:
        original = next(value for value in expected if value['id'] == node['id'])
        if node['cluster'] != cluster or node['image_id'] != original['image_id']:
            raise Refused('owned_node_identity_changed')


class Campaign:
    def __init__(self, out, spec, manifest):
        self.out, self.spec, self.manifest = out, spec, manifest
        self.private = out / 'private'; self.private.mkdir()
        self.nonce = uuid.uuid4().hex[:12]
        self.cluster = 'taskloom-goal-' + self.nonce
        self.namespace = 'taskloom-goal-' + self.nonce
        self.kubeconfig = self.private / 'kubeconfig.yaml'
        self.phase = 'preflight'; self.ordinal = 0; self.owned = []; self.containers = []
        self.local_checked = False; self.creation_started = False
        self.env = dict(os.environ, KUBECONFIG=str(self.kubeconfig), KIND_EXPERIMENTAL_PROVIDER='docker',
                        HELM_CACHE_HOME=str(self.private/'helm-cache'), HELM_CONFIG_HOME=str(self.private/'helm-config'), HELM_DATA_HOME=str(self.private/'helm-data'))
        self.report = {'version': 1, 'status': 'running', 'scope': 'Owned local two-Docker-node Kubernetes integration with labelled offline model fixture; not production/multihost/model-quality/SLO',
                       'controller_sha256': spec['controller_sha256'], 'source_commit': spec['source']['commit'], 'source_manifest_sha256': spec['source']['manifest_sha256'],
                       'stages': {stage: {'status': 'not_run'} for stage in STAGES}, 'failures': [], 'cloud_model_requests': 0,
                       'network_policy_enforcement': 'unverified: default kindnet does not enforce NetworkPolicy', 'publisher_signature_verified': False}
        self.before_global = self.global_config_hash()
        self.inputs = {'nonce': self.nonce, 'cluster_name': self.cluster, 'namespace': self.namespace,
                       'kubectl': spec['tools']['kubectl']['path'], 'kubeconfig': str(self.kubeconfig), 'app_image': 'taskloom-goal-app:' + self.nonce,
                       'postgres_image': 'taskloom-goal-pg:' + self.nonce, 'postgres_version': spec['images']['postgres']['version'],
                       'cli_sha256': spec['binaries']['taskloom']['sha256'], 'admin_sha256': spec['binaries']['admin']['sha256'], 'source_commit': spec['source']['commit']}
        self.save('inputs.json', self.inputs)

    def save(self, name, value):
        path = self.out/name
        temporary = path.with_suffix(path.suffix+'.tmp')
        temporary.write_text(json.dumps(value, indent=2, ensure_ascii=False)+'\n', encoding='utf-8'); temporary.replace(path)

    def stage(self, name, **value):
        self.phase = name
        self.report['stages'][name] = {'status': 'passed', **value}; self.save('summary.json', self.report)

    def disk(self):
        if shutil.disk_usage(self.out).free < 5*1024**3:
            raise Refused('output_disk_below_5gib')
        for guard in self.spec['guard_paths']:
            if shutil.disk_usage(guard['path']).free < guard['minimum_free_gib']*1024**3:
                raise Refused('guard_disk_below_threshold')

    def command(self, parts, *, timeout=120, data=None, allow=False, env=None):
        self.disk(); self.ordinal += 1
        result = subprocess.run(list(map(str, parts)), input=data, capture_output=True, timeout=timeout, env=env or self.env, cwd=self.out)
        (self.private/('command-%03d.log'%self.ordinal)).write_bytes(result.stdout+b'\n'+result.stderr)
        if result.returncode and not allow:
            raise Refused('owned_command_failed')
        return result

    def docker_json(self, parts):
        return json.loads(self.command(['docker', *parts]).stdout)

    def kube(self, parts, **options):
        return self.command([self.spec['tools']['kubectl']['path'], '--kubeconfig', self.kubeconfig, '--context', 'kind-'+self.cluster,
                             '--cache-dir', self.private/'kubectl-cache', *parts], **options)

    def global_config_hash(self):
        path = Path.home()/'.kube/config'
        return sha(path) if path.exists() else None

    def nodes(self):
        values = self.command(['docker','ps','-aq','--no-trunc','--filter','label=io.x-k8s.kind.cluster='+self.cluster]).stdout.decode().split()
        nodes = []
        for identity in values:
            item = self.docker_json(['inspect', identity])[0]; labels = item['Config'].get('Labels') or {}
            if labels.get('io.x-k8s.kind.cluster') != self.cluster:
                raise Refused('kind_node_label_changed')
            nodes.append({'id': item['Id'], 'cluster': labels['io.x-k8s.kind.cluster'], 'role': labels.get('io.x-k8s.kind.role'),
                          'image_id': item['Image'], 'api_bindings': (item.get('NetworkSettings',{}).get('Ports') or {}).get('6443/tcp')})
        return nodes

    def owned_container(self, role, image, parts, *, mounts=None, env=None):
        create = ['docker','create','--pull=never','--name','taskloom-goal-'+role+'-'+self.nonce,
                  '--label','com.taskloom.local-acceptance='+self.nonce,'--network','none','--read-only','--tmpfs','/tmp',
                  '--cap-drop','ALL','--security-opt','no-new-privileges=true']
        for mount in mounts or []: create += ['--mount', mount]
        if env: create += ['--env','TASKLOOM_MODEL_KEY']
        create += [image, *parts]
        identity = self.command(create, env=env).stdout.decode().strip()
        self.containers.append((identity,image)); self.save('owned-helper-containers.json', self.containers)
        result = self.command(['docker','start','--attach',identity],timeout=180,allow=True)
        state = self.docker_json(['inspect',identity])[0]['State']
        return subprocess.CompletedProcess(result.args, state['ExitCode'] if not state['Running'] else 1, result.stdout, result.stderr)

    def preflight(self):
        endpoint = os.environ.get('DOCKER_HOST')
        if not endpoint:
            endpoint = json.loads(self.command(['docker','context','inspect','--format','{{json .Endpoints.docker.Host}}']).stdout)
        if not endpoint.startswith(('unix://','npipe://')):
            raise Refused('local_docker_endpoint_required')
        self.local_checked = True
        info = self.command(['docker','info','--format','{{json .}}']).stdout
        details = json.loads(info)
        if details['OSType'] != 'linux': raise Refused('linux_docker_required')
        for name, tool in self.spec['tools'].items():
            arguments = ['version','--client=true','-o','json'] if name=='kubectl' else ['version','--short'] if name=='helm' else ['version']
            if tool['version'] not in self.command([tool['path'],*arguments]).stdout.decode():
                raise Refused('tool_version_mismatch')
        self.images = {}
        for name, required in self.spec['images'].items():
            image = self.docker_json(['image','inspect',required['reference']])[0]
            if image['Id'] != required['id'] or image['Architecture'] != 'amd64' or image['Os'] != 'linux':
                raise Refused('cached_image_mismatch')
            self.images[name] = image
        if self.spec['images']['node']['reference'] not in self.images['node']['RepoDigests']:
            raise Refused('node_digest_not_verified')
        for variable in self.images['base']['Config'].get('Env') or []:
            name, _, value = variable.partition('=')
            if name.startswith(('TASKLOOM_', 'AWS_', 'AZURE_', 'GOOGLE_', 'OPENAI_', 'ANTHROPIC_')) or (name.upper() in ['HTTP_PROXY','HTTPS_PROXY','ALL_PROXY'] and value):
                raise Refused('base_image_environment_not_os_only')
        if self.nodes(): raise Refused('fresh_cluster_name_collision')
        snapshot = self.out/'source-inputs'; snapshot.mkdir()
        shutil.copytree(Path(self.spec['source']['root'])/'deploy/helm/taskloom',snapshot/'chart')
        shutil.copyfile(Path(self.spec['source']['root'])/'deploy/entrypoint.sh',snapshot/'entrypoint.sh')
        source_records = {value['path']:value['sha256'] for value in self.manifest['files']}
        if sha(snapshot/'entrypoint.sh')!=source_records['deploy/entrypoint.sh']:
            raise Refused('entrypoint_changed_during_capture')
        for path in (snapshot/'chart').rglob('*'):
            if path.is_file() and sha(path)!=source_records['deploy/helm/taskloom/'+path.relative_to(snapshot/'chart').as_posix()]:
                raise Refused('chart_changed_during_capture')
        self.stage('preflight', tool_hashes={name:value['sha256'] for name,value in self.spec['tools'].items()},
                   image_ids={name:value['Id'] for name,value in self.images.items()}, global_kubeconfig_unchanged=True)

    def build(self):
        self.phase = 'fixture_compile'
        build = self.out/'fixture-build'; build.mkdir()
        (build/'model-fixture.rs').write_text(FIXTURE_SOURCE, encoding='utf-8')
        if ',' in str(build): raise Refused('docker_mount_path_contains_comma')
        result=self.owned_container('compiler',self.images['compiler']['Id'],['rustc','/work/model-fixture.rs','-o','/work/model-fixture','-C','debuginfo=0','-C','opt-level=2'],
                             mounts=['type=bind,source='+str(build)+',target=/work'])
        if result.returncode or not (build/'model-fixture').is_file(): raise Refused('fixture_compilation_failed')
        self.stage('fixture_compile', source_sha256=hashlib.sha256(FIXTURE_SOURCE.encode()).hexdigest(),binary_sha256=sha(build/'model-fixture'),network='none')
        self.phase = 'image_build'
        context = self.out/'image-context'; context.mkdir()
        shutil.copyfile(self.spec['binaries']['taskloom']['path'],context/'taskloom')
        shutil.copyfile(self.spec['binaries']['admin']['path'],context/'taskloom-admin')
        shutil.copyfile(build/'model-fixture',context/'model-fixture')
        shutil.copyfile(self.out/'source-inputs/entrypoint.sh',context/'entrypoint.sh')
        alias = 'taskloom-goal-base:'+self.nonce
        self.command(['docker','tag',self.images['base']['Id'],alias])
        (context/'Dockerfile').write_text('FROM '+alias+'\nUSER root\nCOPY --chmod=0555 taskloom /usr/local/bin/taskloom\nCOPY --chmod=0555 taskloom-admin /usr/local/bin/taskloom-admin\nCOPY --chmod=0555 model-fixture /usr/local/bin/model-fixture\nCOPY --chmod=0555 entrypoint.sh /usr/local/bin/taskloom-entrypoint\nUSER 10001:10001\nWORKDIR /var/lib/taskloom\nENTRYPOINT ["/usr/local/bin/taskloom-entrypoint"]\nCMD ["taskloom","service-serve","/etc/taskloom/host.json"]\n',encoding='utf-8')
        self.command(['docker','build','--network=none','--pull=false','-t',self.inputs['app_image'],context],timeout=240)
        self.app_image = self.docker_json(['image','inspect',self.inputs['app_image']])[0]
        result = self.owned_container('image-check',self.app_image['Id'],['sha256sum','/usr/local/bin/taskloom','/usr/local/bin/taskloom-admin'])
        if result.returncode or not all(value in result.stdout.decode() for value in [self.inputs['cli_sha256'],self.inputs['admin_sha256']]):
            raise Refused('image_binary_hash_mismatch')
        self.stage('image_build', image_id=self.app_image['Id'],cli_sha256=self.inputs['cli_sha256'],admin_sha256=self.inputs['admin_sha256'])

    def cluster_create(self):
        self.phase = 'cluster_create'
        config = self.out/'kind-config.yaml'
        config.write_text('kind: Cluster\napiVersion: kind.x-k8s.io/v1alpha4\nnetworking:\n  apiServerAddress: "127.0.0.1"\n  apiServerPort: 0\nnodes:\n- role: control-plane\n- role: worker\n',encoding='utf-8')
        self.creation_started = True
        result = self.command([self.spec['tools']['kind']['path'],'create','cluster','--name',self.cluster,'--image',self.spec['images']['node']['reference'],
                               '--config',config,'--kubeconfig',self.kubeconfig,'--retain','--wait','120s'],timeout=480,allow=True)
        self.owned = self.nodes(); self.save('ownership.json', self.owned)
        if result.returncode: raise Refused('kind_create_failed')
        if len(self.owned)!=2 or any(node['image_id']!=self.images['node']['Id'] for node in self.owned):
            raise Refused('node_image_set_mismatch')
        control = [node for node in self.owned if node['role']=='control-plane']
        if len(control)!=1 or not control[0]['api_bindings'] or any(value['HostIp']!='127.0.0.1' for value in control[0]['api_bindings']):
            raise Refused('api_publication_not_loopback')
        self.stage('cluster_create', nodes=2, api_host_bind='127.0.0.1')
        self.phase = 'nodes_ready'
        self.kube(['wait','--for=condition=Ready','nodes','--all','--timeout=120s'],timeout=130)
        ready = self.kube(['get','--raw=/readyz']).stdout.decode().strip()
        version = json.loads(self.kube(['version','-o','json']).stdout)
        if ready!='ok' or version['serverVersion']['gitVersion']!=self.spec['images']['node']['version']:
            raise Refused('api_version_or_readiness_mismatch')
        self.stage('nodes_ready',ready_nodes=2,server_version=version['serverVersion']['gitVersion'])

    def load_images(self):
        self.phase = 'image_load'
        self.command([self.spec['tools']['kind']['path'],'load','docker-image',self.inputs['app_image'],'--name',self.cluster],timeout=180)
        self.command(['docker','tag',self.images['postgres']['Id'],self.inputs['postgres_image']])
        archive = self.out/'postgres-platform.tar'
        self.command(['docker','image','save','--platform','linux/amd64','-o',archive,self.inputs['postgres_image']],timeout=180)
        self.command([self.spec['tools']['kind']['path'],'load','image-archive',archive,'--name',self.cluster],timeout=180)
        self.stage('image_load',postgres_archive_sha256=sha(archive),postgres_source_image_id=self.images['postgres']['Id'])

    def helm(self):
        self.phase = 'helm_controls'
        chart = self.out/'chart'; shutil.copytree(self.out/'source-inputs/chart',chart)
        values = {'image':{'repository':'taskloom-goal-app','tag':self.nonce,'pullPolicy':'Never'},'scope':{'tenant':'kind-goal','project':'project-a'},
                  'provider':{'type':'openai','base_url':'http://127.0.0.1:8081/v1','key_env':'TASKLOOM_MODEL_KEY','namespace':'local-fixture-'+self.nonce},
                  'model':'k8s-fixture','prices':[{'prefix':'k8s-fixture','input_per_million':0,'output_per_million':0}], 'maxCostMicrosPerRun':0,
                  'api':{'replicas':2},'worker':{'replicas':2},'queue':{'maxOpenJobs':8,'maxRunning':2,'expectedPolicyRevision':0},
                  'networkPolicy':{'enabled':True,'allowedEgressCIDRs':['10.244.0.0/16','10.96.0.0/12']}}
        self.save('values.json',values)
        cases = [('default-fixture',{},True),('migration-before-maintenance',{'migration':{'enabled':True,'jobId':'test'}},False),
                 ('worker-over-capacity',{'worker':{'replicas':3}},False),('grace-too-short',{'terminationGracePeriodSeconds':25},False),
                 ('migration-operator-injection',{'maintenance':{'enabled':True},'api':{'replicas':0},'worker':{'replicas':0},'migration':{'enabled':True,'jobId':'test','operator':'x;synthetic'}},False),
                 ('explicit-migration',{'maintenance':{'enabled':True},'api':{'replicas':0},'worker':{'replicas':0},'migration':{'enabled':True,'jobId':'initial','configureQueue':True}},True)]
        rows=[]
        for name,override,expected in cases:
            self.save(name+'-values.json',override)
            result=self.command([self.spec['tools']['helm']['path'],'template','goal',chart,'--namespace',self.namespace,'--kube-version',self.spec['images']['node']['version'].lstrip('v'),
                                 '-f',self.out/'values.json','-f',self.out/(name+'-values.json')],allow=True)
            (self.out/(name+'-render.yaml')).write_bytes(result.stdout)
            rows.append({'case':name,'status':'passed' if (result.returncode==0)==expected else 'failed','exit_code':result.returncode})
        self.save('helm-report.json',{'rows':rows})
        if any(row['status']!='passed' for row in rows): raise Refused('helm_contract_failed')
        self.stage('helm_controls',passed=6,total=6)

    def application(self):
        self.phase='application'
        program=self.out/'application-runner.py';program.write_text(APPLICATION_PROGRAM,encoding='utf-8')
        result=self.command([sys.executable,program],timeout=900,allow=True)
        application=json.loads((self.out/'app-report.json').read_text(encoding='utf-8'))
        self.report['application_checks']=application['cases']
        if result.returncode or application['status']!='passed':raise Refused('application_acceptance_failed')
        self.stage('application',passed=17,total=17,runner_sha256=sha(program))

    def cleanup(self):
        errors=[]
        try:
            current=self.nodes() if self.local_checked and self.creation_started else []
            if current:
                if not self.owned:
                    self.owned=current;self.save('ownership.json',self.owned)
                verify_owned_nodes(self.owned,current,self.cluster)
                if any(node['image_id']!=self.images['node']['Id'] for node in current):raise Refused('owned_node_image_changed')
                self.phase='evidence_export'
                result=self.command([self.spec['tools']['kind']['path'],'export','logs',self.private/'kind-logs','--name',self.cluster],timeout=180,allow=True)
                if result.returncode:errors.append('node_logs_export_failed')
                else:self.stage('evidence_export',status_detail='private logs exported before delete')
                if self.kubeconfig.exists():shutil.copyfile(self.kubeconfig,self.private/'kubeconfig-before-delete.yaml')
                self.phase='owned_cleanup'
                self.command([self.spec['tools']['kind']['path'],'delete','cluster','--name',self.cluster,'--kubeconfig',self.kubeconfig],timeout=180)
                if self.nodes():raise Refused('owned_nodes_remain')
            for identity,image in self.containers:
                item=self.docker_json(['inspect',identity])[0]
                if item['Config'].get('Labels',{}).get('com.taskloom.local-acceptance')!=self.nonce or item['Image']!=image:
                    raise Refused('owned_helper_identity_changed')
                self.command(['docker','rm','--force',identity])
            if self.global_config_hash()!=self.before_global:raise Refused('global_kubeconfig_changed')
            self.stage('owned_cleanup',remaining_owned_nodes=0,global_kubeconfig_unchanged=True,helper_containers_removed=len(self.containers))
        except Exception as error:errors.append(error.args[0] if isinstance(error,Refused) else type(error).__name__)
        self.report['failures'] += [{'phase':'cleanup','code':value} for value in errors]

    def run(self):
        self.save('summary.json',self.report)
        try:
            self.preflight();self.build();self.cluster_create();self.load_images();self.helm();self.application()
        except Exception as error:
            self.report['stages'][self.phase]={'status':'failed'}
            self.report['failures'].append({'phase':self.phase,'code':error.args[0] if isinstance(error,Refused) else 'input_or_tool_failure','exception_type':type(error).__name__})
        finally:
            self.cleanup()
        if sha(__file__)!=self.report['controller_sha256']:
            self.report['failures'].append({'phase':'controller','code':'controller_changed_during_run'})
        self.report['status']='passed_local_components_only' if not self.report['failures'] and all(value['status']=='passed' for value in self.report['stages'].values()) else 'failed_or_not_run'
        self.report['artifact_hashes']={path.name:sha(path) for path in self.out.glob('*.json') if path.name not in ['summary.json','inputs.json']}
        self.report['privacy']='private/ contains kubeconfig, Secrets, bearers and raw logs; never publish it. Only sanitized summary/hash statuses are public.'
        self.save('summary.json',self.report)
        return 0 if self.report['status']=='passed_local_components_only' else 1


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--spec',type=Path,required=True)
    parser.add_argument('--spec-sha256',required=True,help='External reviewed specification pin; never derive from an unreviewed file at admission')
    parser.add_argument('--out',type=Path,required=True,help='New, absolute private output directory; never reused')
    args=parser.parse_args(argv)
    if not args.out.is_absolute() or args.out.exists() or not args.out.parent.is_dir():
        print(json.dumps({'status':'refused','code':'new_absolute_output_required'}));return 1
    args.out.mkdir()
    try:
        spec,manifest=load_spec(args.spec,args.spec_sha256)
        result=Campaign(args.out,spec,manifest).run()
    except Exception as error:
        report={'version':1,'status':'refused_before_execution','controller_sha256':sha(__file__),
                'code':error.args[0] if isinstance(error,Refused) else 'input_validation_failed','exception_type':type(error).__name__,
                'stages':{stage:{'status':'failed' if stage=='preflight' else 'not_run'} for stage in STAGES},'cloud_model_requests':0}
        (args.out/'summary.json').write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8');result=1
    print(json.dumps({'status':'passed_local_components_only' if result==0 else 'failed_or_not_run','summary_file':'summary.json'}))
    return result





if __name__=='__main__':raise SystemExit(main())
