"""Public-CLI SQL/API exercise with scoped project catalogs and fixed local load.

Explicit offline model, four worker processes. Not a cloud, multi-machine or
24-hour production SLO. Freeze the contract before dispatch; preserve failures.
"""
import argparse
import concurrent.futures
import ctypes
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import Request, build_opener, ProxyHandler
import uuid


def save(path, value):
    with path.open('x', encoding='utf-8') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sources(root):
    return {path.relative_to(root).as_posix(): digest(path) for path in
            [root / 'Cargo.toml', root / 'Cargo.lock', *sorted(p for p in (root / 'src').rglob('*') if p.is_file())]}


def process_resources(pid):
    """Read counters for our own child; failure is not silently a zero sample."""
    if os.name == 'nt':
        from ctypes import wintypes

        class Memory(ctypes.Structure):
            _fields_ = [('cb', wintypes.DWORD), ('faults', wintypes.DWORD),
                        *[(name, ctypes.c_size_t) for name in (
                            'peak_working', 'working', 'peak_paged', 'paged',
                            'peak_nonpaged', 'nonpaged', 'pagefile', 'peak_pagefile', 'private')]]

        kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        psapi = ctypes.WinDLL('psapi', use_last_error=True)
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        kernel.GetProcessHandleCount.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(Memory), wintypes.DWORD]
        handle = kernel.OpenProcess(0x1000 | 0x10, False, pid)
        if not handle:
            raise OSError('owned child resource handle unavailable')
        try:
            memory = Memory()
            memory.cb = ctypes.sizeof(memory)
            count = wintypes.DWORD()
            if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(memory), memory.cb):
                raise OSError('owned child memory counters unavailable')
            if not kernel.GetProcessHandleCount(handle, ctypes.byref(count)):
                raise OSError('owned child handle counters unavailable')
            return {'rss_bytes': memory.working, 'private_bytes': memory.private,
                    'handles_or_fds': count.value}
        finally:
            kernel.CloseHandle(handle)
    if os.name == 'posix' and Path('/proc').is_dir():
        status = (Path('/proc') / str(pid) / 'status').read_text()
        rss = next(int(line.split()[1]) * 1024 for line in status.splitlines() if line.startswith('VmRSS:'))
        return {'rss_bytes': rss, 'handles_or_fds': len(list((Path('/proc') / str(pid) / 'fd').iterdir()))}
    raise RuntimeError('resource counters require Windows or Linux procfs')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--taskloom', type=Path, required=True)
    parser.add_argument('--admin', type=Path, required=True)
    parser.add_argument('--taskloom-sha256', required=True)
    parser.add_argument('--admin-sha256', required=True)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--seconds', type=int, required=True)
    parser.add_argument('--profile', choices=['finite-v2', 'local-one-hour-v2'], default='finite-v2')
    parser.add_argument('--database-url-env', required=True)
    args = parser.parse_args()
    extended = args.profile == 'local-one-hour-v2'
    if extended and args.seconds != 3600:
        raise ValueError('local-one-hour-v2 requires exactly3600 seconds, not a shortened substitute')
    if not extended and not 60 <= args.seconds <= 600:
        raise ValueError('finite-v2 requires60..600 seconds; longer runs require their explicit profile')
    interval = 10 if extended else 1
    expected_per_project = args.seconds // interval
    url = os.environ[args.database_url_env]
    if urlsplit(url).hostname != '127.0.0.1' or urlsplit(url).scheme not in ('postgres', 'postgresql'):
        raise ValueError('explicit loopback PostgreSQL fixture required')
    exe, admin, source = args.taskloom.resolve(), args.admin.resolve(), args.source.resolve()
    if digest(exe) != args.taskloom_sha256 or digest(admin) != args.admin_sha256:
        raise ValueError('explicit reviewed executable SHA256 differs; no launch')
    root = args.out.resolve()
    root.mkdir(parents=True, exist_ok=False)
    system = {'PATH','SYSTEMROOT','WINDIR','COMSPEC','PATHEXT','TEMP','TMP','TMPDIR','HOME','USERPROFILE','LOCALAPPDATA','APPDATA'}
    env = {key:value for key,value in os.environ.items() if key.upper() in system}
    env['TASKLOOM_DATABASE_URL'] = url
    source_files = sources(source)
    contract = {'schema': 1, 'seconds': args.seconds, 'api_replicas': 2, 'users': 2,
                'projects': 2, 'workers': 4, 'submit_interval_seconds': interval,
                'max_running_per_project': 2, 'max_open_per_project': 16,
                'lease_ms': 10000, 'drain_deadline_seconds': 60,
                'maximum_unexpected_errors': 0, 'maximum_request_ms': 10000,
                'source_files': source_files, 'taskloom_sha256': digest(exe),
                'admin_sha256': digest(admin), 'model': 'explicit offline fixture',
                'scope': __doc__}
    if extended:
        contract.update({'profile': args.profile, 'expected_jobs_per_project': expected_per_project,
                         'controller_sha256': digest(Path(__file__)),
                         'resource_samples': 'all six owned children every10 seconds, first sample baseline',
                         'maximum_rss_growth_bytes_per_process': 256 * 1024 * 1024,
                         'maximum_handle_or_fd_growth_per_process': 256,
                         'maximum_sustained_overshoot_seconds': 60,
                         'scope': 'One-hour local offline SQL/API/process stability; not production SLO or model quality'})
    contract.update({'service_entrypoint':'taskloom service-serve','console':True,
                     'catalog_scope_checked':True,'controller_sha256':digest(Path(__file__)),
                     'ambient_credentials_forwarded':False})
    save(root / 'contract.json', contract)
    report = {'completed': False, 'checks': {}, 'failures': [], 'accepted': 0,
              'completed_jobs': 0, 'http_samples_ms': [], 'cloud_model_requests': 0,
              'observed_running_peak_per_project': [0, 0], 'observed_open_peak_per_project': [0, 0],
              'contract_sha256': digest(root / 'contract.json')}
    children, logs = [], []
    opener = build_opener(ProxyHandler({}))
    resources = []

    def sample_resources():
        samples = []
        for child in children:
            sample = {'pid': child.pid, **process_resources(child.pid)}
            samples.append(sample)
        resources.append({'elapsed_seconds': round(time.monotonic() - started, 3), 'children': samples})
        # This directory is create-only and private. Atomic progress is an
        # observation, never a completion receipt or source of authorization.
        temp = root / 'progress-next.json'
        with temp.open('w', encoding='utf-8') as stream:
            json.dump({'status': 'running', 'elapsed_seconds': resources[-1]['elapsed_seconds'],
                       'accepted': report['accepted'], 'resource_sample_groups': len(resources),
                       'children': samples}, stream, indent=2)
        os.replace(temp, root / 'progress.json')

    def cli(binary, parts, config=None):
        argv = [str(binary)] + ([] if config is None else ['--config', str(config)]) + list(map(str, parts))
        result = subprocess.run(argv, env=env, capture_output=True, timeout=60)
        if result.returncode:
            # No arbitrary DB/provider stderr enters a distributable receipt.
            raise RuntimeError('owned CLI failed: ' + str(parts[0]))
        if parts[0] == 'put-user':
            return None  # This administrative command reports a plain revision.
        try:
            return json.loads(result.stdout) if result.stdout.strip() else None
        except json.JSONDecodeError as error:
            raise RuntimeError('owned CLI returned non-JSON: ' + str(parts[0])) from error

    def launch(binary, parts, label):
        log = (root / (label + '.log')).open('xb')
        logs.append(log)
        process = subprocess.Popen([str(binary), *map(str, parts)], env=env, stdout=log,
                                   stderr=log, creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0)
        children.append(process)
        return process

    def api(replica, project, token, path, body=None):
        request = Request(f'http://127.0.0.1:{ports[replica]}/tenants/{tenant}/projects/{project}/api' + path,
                          data=None if body is None else json.dumps(body).encode(),
                          headers={'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json'})
        start = time.monotonic()
        with opener.open(request, timeout=10) as response:
            value = json.loads(response.read(16 * 1024 * 1024))
        return value, round((time.monotonic() - start) * 1000, 3)

    try:
        tenant = 'soak-' + uuid.uuid4().hex
        projects = ['p-' + uuid.uuid4().hex for _ in range(2)]
        configs, tokens, users = [], [], []
        defaults_path = root / 'defaults.json'
        subprocess.run([str(exe), 'init', str(defaults_path)], capture_output=True, check=True)
        defaults = json.loads(defaults_path.read_text())
        catalog_revision = None
        for index, project in enumerate(projects):
            config = dict(defaults, state_dir=str(root / ('state-' + str(index))), provider={'type': 'offline'},
                          limits=dict(defaults['limits'], max_cost_micros=0),
                          knowledge=False, database={'url_env': 'TASKLOOM_DATABASE_URL', 'tenant': tenant,
                          'project': project, 'lease_ms': 10000})
            path = root / ('app-' + str(index) + '.json')
            save(path, config)
            configs.append(path)
            cli(exe, ['database-migrate'], path)
            if catalog_revision is None:
                catalog_revision = cli(admin, ['catalog'])['revision']
            limits = root / ('queue-' + str(index) + '.json')
            save(limits, {'max_open_jobs': 16, 'max_running': 2})
            cli(exe, ['queue-configure', limits, '0', 'soak-operator', 'finite local contract'], path)
            quota = root / ('quota-' + str(index) + '.json')
            save(quota, {'currency': 'USD', 'max_cost_micros': 0, 'max_outstanding_attempts': 2})
            cli(admin, ['quota-set', tenant, project, quota, '0', 'soak-operator', 'offline fixture'])
            user = 'u-' + uuid.uuid4().hex
            users.append(user)
            user_path = root / ('user-' + str(index) + '.json')
            save(user_path, {'id': user, 'enabled': True, 'memberships': [
                {'tenant': tenant, 'project': project, 'role': 'runner'}]})
            cli(admin, ['put-user', user_path, str(catalog_revision), 'soak-operator'])
            catalog_revision += 1
            bearer = root / ('user-' + str(index) + '.bearer')
            cli(admin, ['issue', user, bearer, 'soak-operator'])
            catalog_revision += 1
            tokens.append(bearer.read_text())
        ports = []
        for index in range(2):
            with socket.socket() as sock:
                sock.bind(('127.0.0.1', 0))
                ports.append(sock.getsockname()[1])
            host = root / ('host-' + str(index) + '.json')
            save(host, {'listen': f'127.0.0.1:{ports[index]}', 'console':True, 'projects': [
                {'tenant': tenant, 'project': p, 'config': str(c)} for p, c in zip(projects, configs)]})
            launch(exe, ['service-serve', host], 'api-' + str(index))
        for replica in range(2):
            for _ in range(100):
                try:
                    api(replica, projects[0], tokens[0], '/identity')
                    break
                except URLError:
                    time.sleep(.1)
            else:
                raise RuntimeError('owned API readiness deadline')
            try:
                api(replica, projects[1], tokens[0], '/identity')
            except HTTPError as error:
                if error.code != 403:
                    raise RuntimeError('foreign project refusal differed')
            else:
                raise RuntimeError('foreign project was admitted')
        report['checks']['both_replicas_refuse_foreign_project'] = True
        def catalog(replica, user, overview=False):
            request=Request(f'http://127.0.0.1:{ports[replica]}/api/projects'+('/overview' if overview else ''),
                            headers={'Authorization':'Bearer '+tokens[user]})
            with opener.open(request,timeout=10) as response:
                if response.headers.get('Cache-Control') != 'no-store':
                    raise RuntimeError('catalog response is cacheable')
                value=json.loads(response.read(1024*1024+1))
            entries=value['projects']
            if len(entries)!=1 or entries[0]['tenant']!=tenant or entries[0]['project']!=projects[user] or entries[0]['role']!='runner':
                raise RuntimeError('catalog disclosed a foreign or unregistered project')
            if any(key in entries[0] for key in ['config','state_dir','database_url','user','token']):
                raise RuntimeError('catalog exposed host or principal material')
            return entries[0]
        for replica in range(2):
            for user in range(2):
                catalog(replica,user)
        report['checks']['both_replicas_catalog_scope_exact']=True
        for index, config in enumerate(configs):
            for worker in range(2):
                launch(exe, ['--config', config, 'worker', f'soak-{index}-{worker}'], f'worker-{index}-{worker}')

        def submit(index, ordinal):
            value, elapsed = api(ordinal % 2, projects[index], tokens[index], '/queue/jobs',
                                 {'task': {'type': 'run', 'id': f'job-{ordinal:04}', 'prompt': 'offline sustained fixture'},
                                  'actor': 'untrusted-spoofed-actor'})
            if value['job']['submitted_by'] != users[index]:
                raise RuntimeError('authenticated submitter was not bound')
            return elapsed

        started = time.monotonic()
        if extended:
            sample_resources()
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            for ordinal in range(expected_per_project):
                if any(child.poll() is not None for child in children):
                    raise RuntimeError('owned replica or worker exited during sustained window')
                values = list(pool.map(lambda index: submit(index, ordinal), range(2)))
                report['http_samples_ms'].extend(values)
                report['accepted'] += 2
                for index, project in enumerate(projects):
                    jobs, _ = api(ordinal % 2, project, tokens[index], '/queue/jobs')
                    running = sum(j['state'] == 'running' for j in jobs['jobs'])
                    opened = sum(j['state'] not in ('completed', 'stopped') for j in jobs['jobs'])
                    report['observed_running_peak_per_project'][index] = max(report['observed_running_peak_per_project'][index], running)
                    report['observed_open_peak_per_project'][index] = max(report['observed_open_peak_per_project'][index], opened)
                    if running > 2 or opened > 16:
                        raise RuntimeError('observed running cap exceeded')
                if extended:
                    sample_resources()
                    if time.monotonic() - started > args.seconds + 60:
                        raise RuntimeError('one-hour sustained overshoot exceeded frozen bound')
                delay = started + (ordinal + 1) * interval - time.monotonic()
                if delay > 0:
                    time.sleep(delay)
        report['sustained_seconds'] = round(time.monotonic() - started, 3)
        if extended:
            sample_resources()
            first = resources[0]['children']
            last = resources[-1]['children']
            peaks = [{key: max(group['children'][index][key] for group in resources)
                      for key in initial if key != 'pid'} for index, initial in enumerate(first)]
            report['process_resources'] = [
                {'pid': initial['pid'], 'initial': initial, 'final': last[index], 'peak': peaks[index],
                 'samples': len(resources)} for index, initial in enumerate(first)]
            report['checks'].update({
                'full_one_hour_window': args.seconds <= report['sustained_seconds'] <= args.seconds + 60,
                'controller_unchanged': digest(Path(__file__)) == contract['controller_sha256'],
                'owned_process_rss_growth_within_frozen_bound': all(
                    peak['rss_bytes'] - initial['rss_bytes'] <= contract['maximum_rss_growth_bytes_per_process']
                    for initial, peak in zip(first, peaks)),
                'owned_process_handle_growth_within_frozen_bound': all(
                    peak['handles_or_fds'] - initial['handles_or_fds'] <= contract['maximum_handle_or_fd_growth_per_process']
                    for initial, peak in zip(first, peaks))})
        deadline = time.monotonic() + 60
        while True:
            jobs = [api(0, project, tokens[i], '/queue/jobs')[0]['jobs'] for i, project in enumerate(projects)]
            if all(len(rows) == expected_per_project and all(j['state'] == 'completed' and j['attempts'] == 1 for j in rows) for rows in jobs):
                break
            if time.monotonic() >= deadline:
                raise RuntimeError('finite queue drain deadline exceeded')
            time.sleep(.2)
        for replica in range(2):
            for user in range(2):
                entry=catalog(replica,user,True)
                if entry.get('operations_available') is not True or entry['operations']['jobs']!=expected_per_project or entry['operations']['open']!=0:
                    raise RuntimeError('scoped catalog overview differs from completed queue')
        report['checks']['both_replicas_catalog_overview_matches_queues']=True
        report['checks']['executables_unchanged']=digest(exe)==args.taskloom_sha256 and digest(admin)==args.admin_sha256
        report['completed_jobs'] = sum(map(len, jobs))
        report['checks'].update({'all_accepted_jobs_complete_once': report['completed_jobs'] == report['accepted'],
                                 'source_unchanged': sources(source) == source_files,
                                 'request_latency_within_frozen_bound': max(report['http_samples_ms']) <= 10000,
                                 'all_owned_processes_live_at_end': all(c.poll() is None for c in children)})
        report['completed'] = all(report['checks'].values())
    except Exception as error:
        report['failures'].append(type(error).__name__ + ': ' + str(error))
    finally:
        for child in reversed(children):
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=10)
        for log in logs:
            log.close()
        if extended:
            save(root / 'resource-samples.json', resources)
            report['resource_samples_sha256'] = digest(root / 'resource-samples.json')
            report['controller_sha256'] = digest(Path(__file__))
            # Preserve the last actual sample as well as the authoritative final
            # outcome, so a stale running observation is not mistaken for a job.
            with (root / 'progress-next.json').open('w', encoding='utf-8') as stream:
                json.dump({'status': 'passed' if report['completed'] and not report['failures'] else 'failed',
                           'accepted': report['accepted'], 'completed_jobs': report['completed_jobs'],
                           'resource_sample_groups': len(resources)}, stream, indent=2)
            os.replace(root / 'progress-next.json', root / 'progress.json')
        samples = sorted(report.pop('http_samples_ms'))
        report['latency'] = {'samples': len(samples), 'p50_ms': samples[len(samples)//2] if samples else None,
                             'p95_ms': samples[min(len(samples)-1, (len(samples)*95+99)//100-1)] if samples else None,
                             'max_ms': max(samples) if samples else None}
        report['status'] = 'passed' if report['completed'] and not report['failures'] else 'failed'
        save(root / 'acceptance.json', report)
        print(json.dumps(report, ensure_ascii=False, indent=2))
    if report['status'] != 'passed':
        raise SystemExit(1)


if __name__ == '__main__':
    main()
