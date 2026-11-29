"""Offline real schema-1/2 -> 3 upgrade and complete-backup rollback acceptance.

No original SQL metadata is relabelled. Historical production sources are taken
from Git. A fixture-only driver is added; schema 1 excludes quota instrumentation
because that historical API did not exist. Credentials are never printed.
"""
import argparse
import datetime
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tarfile
import uuid
from urllib.parse import quote, urlsplit, urlunsplit

SOURCE = Path(__file__).resolve().parents[2]
COMMITS = {1: '910a8954e7dc895fe2379f6327c7d5e003b12c3f',
           2: '8f681b02ee2d2ee4ec3bd76999af18bc858bc3ac'}


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write(path, data):
    with Path(path).open('x', encoding='utf-8') as file:
        json.dump(data, file, ensure_ascii=False, indent=2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--evidence-root', required=True)
    parser.add_argument('--target-dir', required=True)
    parser.add_argument('--postgres-credentials', required=True)
    parser.add_argument('--container-id', required=True)
    options = parser.parse_args()
    root = Path(options.evidence_root).resolve()
    root.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(__file__, root / 'controller.py')
    start_free = shutil.disk_usage(root).free
    receipt = {'started_utc': datetime.datetime.now(datetime.timezone.utc).isoformat(),
               'controller_sha256': sha(__file__), 'historical_commits': COMMITS,
               'scope': 'offline explicit migration; fixture models; no hot cross-schema upgrade',
               'cases': [{'backend': backend, 'historical_schema': schema, 'status': 'notrun',
                          'admission_state': 'closed', 'manual_review_required': True}
                         for backend in ('sqlite', 'postgres') for schema in (1, 2)],
               'builds': {}}
    command_index = 0

    def run(args, cwd=SOURCE, env=None, input_bytes=None, binary=False):
        nonlocal command_index
        command_index += 1
        result = subprocess.run(args, cwd=cwd, env=env, input=input_bytes, capture_output=True)
        stem = root / f'command-{command_index:03d}'
        stem.with_suffix('.stdout').write_bytes(result.stdout)
        stem.with_suffix('.stderr').write_bytes(result.stderr)
        write(stem.with_suffix('.json'), {'argv': [str(arg) for arg in args], 'cwd': str(cwd),
                                         'exit_code': result.returncode})
        if result.returncode:
            raise RuntimeError(f'command-{command_index:03d} failed with exit {result.returncode}')
        return result.stdout if binary else result.stdout.decode('utf-8', errors='replace')

    def space():
        consumed = start_free - shutil.disk_usage(root).free
        if consumed > 3 * 1024 ** 3:
            raise RuntimeError('stopped: incremental evidence/build disk growth exceeded 3GiB')
        receipt['disk_growth_bytes'] = consumed

    def snapshot(schema):
        destination = root / f'source-v{schema}'
        destination.mkdir()
        if schema in COMMITS:
            archive = run(['git', 'archive', '--format=tar', COMMITS[schema]], binary=True)
            with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as tar:
                for member in tar.getmembers():
                    resolved = (destination / member.name).resolve()
                    assert resolved.is_relative_to(destination), 'archive outside snapshot'
                    assert not member.issym() and not member.islnk(), 'no archive links'
                tar.extractall(destination)
        else:
            files = [SOURCE / 'Cargo.toml', SOURCE / 'Cargo.lock', SOURCE / 'README.md']
            for base in ('src', 'examples'):
                files.extend(path for path in (SOURCE / base).rglob('*')
                             if path.is_file() and (base == 'src' or path.suffix in ('.rs', '.md')))
            for path in files:
                target = destination / path.relative_to(SOURCE)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
        text = (SOURCE / 'examples/database/schema_upgrade_drill.rs').read_text(encoding='utf-8')
        adaptation = 'none; added fixture-only example'
        if schema == 1:
            begin = text.index('// BEGIN_QUOTA_API')
            end = text.index('// END_QUOTA_API') + len('// END_QUOTA_API')
            text = text[:begin] + 'async fn quota(_db: &SqlDatabase, _initialize: bool) -> Value { Value::Null }' + text[end:]
            adaptation = 'fixture driver quota API replaced by null stub; original v1 never had project quota'
        (destination / 'examples').mkdir(exist_ok=True)
        driver = destination / 'examples/schema_upgrade_drill.rs'
        driver.write_text(text, encoding='utf-8')
        # Git archives preserve old mtimes. Rebase timestamps (never contents)
        # so Cargo's shared target cannot reuse a newer other-version artifact.
        for path in destination.rglob('*'):
            if path.is_file():
                os.utime(path, None)
        files = {path.relative_to(destination).as_posix(): sha(path)
                 for path in destination.rglob('*') if path.is_file()}
        manifest = {'schema': schema, 'commit': COMMITS.get(schema), 'adaptation': adaptation,
                    'files': files, 'driver_sha256': sha(driver)}
        write(root / f'source-v{schema}-manifest.json', manifest)
        return destination, manifest

    credentials = json.loads(Path(options.postgres_credentials).read_text(encoding='utf-8'))
    original = urlsplit(credentials['TASKLOOM_TEST_POSTGRES_URL'])
    inspected = json.loads(run(['docker', 'inspect', options.container_id]))[0]
    assert inspected['Id'] == options.container_id
    assert inspected['Config']['Labels']['taskloom.acceptance'] == 'four-area-20261129'
    assert inspected['State']['Running']
    bindings = inspected['NetworkSettings']['Ports']['5432/tcp']
    assert len(bindings) == 1 and bindings[0]['HostIp'] == '127.0.0.1'
    assert original.hostname == '127.0.0.1' and original.port == int(bindings[0]['HostPort'])
    receipt['postgres'] = {'container_id': options.container_id, 'label': 'four-area-20261129',
                           'loopback_port': original.port}

    def create_database(prefix):
        name = prefix + uuid.uuid4().hex
        assert len(name) < 63 and name.replace('_', '').isalnum()
        run(['docker', 'exec', options.container_id, 'psql', '-U', 'postgres', '-d', 'postgres',
             '-v', 'ON_ERROR_STOP=1', '-c', 'CREATE DATABASE ' + name])
        return name, urlunsplit(original._replace(path='/' + name))

    env = dict(os.environ, CARGO_TARGET_DIR=str(Path(options.target_dir).resolve()),
               CARGO_PROFILE_DEV_DEBUG='0', CARGO_PROFILE_TEST_DEBUG='0', CARGO_INCREMENTAL='0')
    binaries = {}
    frozen = {}
    try:
        for schema in (1, 2, 3):
            source, manifest = snapshot(schema)
            frozen[schema] = (source, manifest)
            try:
                build = run(['cargo', 'build', '--locked', '--features', 'database', '--example',
                             'schema_upgrade_drill', '--message-format=json'], cwd=source, env=env)
                messages = [json.loads(line) for line in build.splitlines() if line.startswith('{')]
                library = [item for item in messages if item.get('reason') == 'compiler-artifact'
                           and item.get('target', {}).get('name') == 'taskloom'
                           and 'lib' in item.get('target', {}).get('kind', [])][-1]
                assert library['fresh'] is False, 'historical source must actually rebuild its runtime library'
                executable = [item['executable'] for item in messages
                              if item.get('reason') == 'compiler-artifact' and item.get('executable')
                              and item.get('target', {}).get('name') == 'schema_upgrade_drill'][-1]
                binary = root / f'schema-v{schema}.exe'
                shutil.copyfile(executable, binary)
                binaries[schema] = binary
                assert manifest['files'] == {path.relative_to(source).as_posix(): sha(path)
                                             for path in source.rglob('*') if path.is_file()}
                receipt['builds'][schema] = {'status': 'passed', 'binary': str(binary),
                                             'sha256': sha(binary), 'manifest': f'source-v{schema}-manifest.json'}
            except Exception as error:
                receipt['builds'][schema] = {'status': 'failed', 'error': str(error)}
            space()

        for case in receipt['cases']:
            backend, schema = case['backend'], case['historical_schema']
            if schema not in binaries or 3 not in binaries:
                case['reason'] = 'required immutable binary build failed'
                continue
            folder = root / f'{backend}-v{schema}'
            folder.mkdir()
            phase = 'prepare'
            case['evidence'] = str(folder)
            try:
                if backend == 'sqlite':
                    database = folder / 'original.sqlite'
                    restore = folder / 'restored.sqlite'
                    dsn = 'sqlite://' + quote(str(database), safe='') + '?mode=rwc&cache=private'
                    restored_dsn = 'sqlite://' + quote(str(restore), safe='') + '?mode=rwc&cache=private'
                    names = {'original': str(database), 'restored': str(restore)}
                else:
                    name, dsn = create_database(f'taskloom_upgrade_v{schema}_')
                    restored_name, restored_dsn = create_database(f'taskloom_restore_v{schema}_')
                    names = {'original': name, 'restored': restored_name}
                write(folder / 'credentials-private.json', {'original': dsn, 'restored': restored_dsn})
                case['databases'] = names

                def action(version, name, restored=False, extra=None):
                    nonlocal phase
                    phase = name
                    action_env = dict(env, TASKLOOM_MIGRATION_URL=restored_dsn if restored else dsn)
                    action_env['TASKLOOM_MIGRATION_TOKEN_FILE'] = str(folder / 'fixture-token-private.txt')
                    if extra:
                        action_env.update(extra)
                    output = folder / f'{name}.json'
                    run([str(binaries[version]), name.split('--')[0], str(output)],
                        cwd=frozen[version][0], env=action_env)
                    return json.loads(output.read_text(encoding='utf-8'))

                def backup(path):
                    if backend == 'sqlite':
                        with sqlite3.connect(database) as connection, sqlite3.connect(path) as target:
                            connection.backup(target)
                    else:
                        path.write_bytes(run(['docker', 'exec', options.container_id, 'pg_dump', '-U',
                                              'postgres', '-d', names['original'], '--no-owner',
                                              '--no-privileges'], binary=True))

                seeded = action(schema, 'seed')
                assert seeded['schema'] == schema and seeded['live_leases'] == 0
                assert 'taskloom_jobs' not in seeded['tables']
                assert seeded['checks']['tool_invocations'] == 0
                assert seeded['checks']['state']['approval_run']['status'] == 'waiting_approval'
                for record in seeded['records']:
                    envelope = json.loads(record['body'])
                    assert envelope['version'] == 1
                    assert envelope['namespace'] == record['namespace']
                    assert envelope['family'] == record['family'] and envelope['id'] == record['id']
                original_backup = folder / ('quiescent-backup.sqlite' if backend == 'sqlite' else 'quiescent-backup.sql')
                backup(original_backup)
                case['quiescent_backup_sha256'] = sha(original_backup)
                cold = action(schema, 'cold')
                assert cold['records'] == seeded['records']
                migrated = action(3, 'migrate-current')
                assert migrated['schema'] == 3 and 'taskloom_jobs' in migrated['tables']
                assert migrated['records'] == seeded['records'], 'migration must preserve original payload bytes'
                assert migrated['checks']['state']['dataset'] == seeded['checks']['state']['dataset']
                refused = action(schema, 'refuse-new')
                assert refused['records'] == migrated['records']
                mutated = action(3, 'mutate-current')
                assert mutated['checks']['tool_invocations'] == 0
                state = mutated['checks']['state']
                assert len(state['completed_session']['turns']) == 2
                assert state['approval_run']['report']['stop_reason'] == 'permission_denied'
                assert state['quota']['usage']['uncertain_micros'] == 26
                assert state['quota']['usage']['committed_micros'] == 42
                assert state['quota']['usage']['in_flight_micros'] == 13
                assert state['unknown_effect']['tool_steps'][0]['progress']['type'] == 'uncertain'
                assert mutated['checks']['interrupted_local_fixture_invocations'] == 1
                assert all(token['revoked'] for token in state['identities']['tokens'].values())
                assert not state['identities']['users']['historical-approver']['enabled']
                latest_backup = folder / ('latest-before-rollback.sqlite' if backend == 'sqlite' else 'latest-before-rollback.sql')
                backup(latest_backup)
                # Settlement can be newer only in a complete run checkpoint.
                # Replaying the reservation journal alone would resurrect an
                # older in-flight charge and discard its newer settled amount.
                newest = {}
                for record in mutated['records']:
                    if record['family'] not in ('budget', 'run'):
                        continue
                    value = json.loads(record['body'])['value']
                    budget = value if record['family'] == 'budget' else value['report']['budget']
                    previous = newest.get(record['id'])
                    if previous and previous['value']['generation'] == budget['generation']:
                        assert previous['value'] == budget, 'conflicting equal-generation rollback budgets'
                    if previous is None or previous['value']['generation'] < budget['generation']:
                        newest[record['id']] = {'id': record['id'], 'value': budget,
                                                'authoritative_source_family': record['family']}
                budgets = [newest[key] for key in sorted(newest)]
                runs = [json.loads(record['body'])['value'] for record in mutated['records'] if record['family'] == 'run']
                sessions = [json.loads(record['body'])['value'] for record in mutated['records'] if record['family'] == 'session']
                ledger = {'dataset': state['dataset'], 'budgets': budgets,
                          'runs': runs, 'sessions': sessions, 'identities': state['identities'],
                          'full_latest_backup_sha256': sha(latest_backup), 'admission': 'closed until exact critical-state replay and gates verified'}
                write(folder / 'rollback-budget-ledger.json', ledger)
                seeded_map = {(record['namespace'], record['family'], record['id']): record for record in seeded['records']}
                changed = [{'namespace':record['namespace'],'family':record['family'],'id':record['id'],
                            'before_sha256':hashlib.sha256(seeded_map[(record['namespace'],record['family'],record['id'])]['body'].encode()).hexdigest() if (record['namespace'],record['family'],record['id']) in seeded_map else None,
                            'latest_sha256':hashlib.sha256(record['body'].encode()).hexdigest()}
                           for record in mutated['records'] if seeded_map.get((record['namespace'],record['family'],record['id'])) != record]
                write(folder / 'point-in-time-rpo-differences.json', {'target_admission':'closed', 'changed_or_added_records':changed,
                      'stale_pending_approval_without_replay':True,'latest_rejection_and_revocation_must_be_replayed':True})
                # Restore complete old database to an isolated, still-closed target.
                phase = 'restore-complete-backup'
                if backend == 'sqlite':
                    shutil.copyfile(original_backup, restore)
                else:
                    run(['docker', 'exec', '-i', options.container_id, 'psql', '-U', 'postgres',
                         '-d', names['restored'], '-v', 'ON_ERROR_STOP=1'], input_bytes=original_backup.read_bytes())
                restored = action(schema, 'cold--restored-before-ledger', restored=True)
                assert restored['records'] == seeded['records']
                replayed = action(schema, 'import-critical-before-admission', restored=True,
                                  extra={'TASKLOOM_MIGRATION_LEDGER': str(folder / 'rollback-budget-ledger.json')})
                gated = action(schema, 'verify-critical-gates', restored=True)
                final = action(schema, 'cold--restored-after-ledger', restored=True)
                final_budgets = {record['id']: json.loads(record['body'])['value']
                                 for record in final['records'] if record['family'] == 'budget'}
                assert final_budgets == {entry['id']: entry['value'] for entry in budgets}
                for family in ('run','session','identity'):
                    expected = {(record['namespace'],record['id']):json.loads(record['body'])['value'] for record in mutated['records'] if record['family']==family}
                    actual = {(record['namespace'],record['id']):json.loads(record['body'])['value'] for record in final['records'] if record['family']==family}
                    assert actual == expected, 'latest critical payload differs: ' + family
                for check in ('old_pending_ticket_refused','unknown_effect_preserved_no_automatic_replay','non_idempotent_retry_refused','revoked_token_refused'):
                    assert gated['checks'][check] is True
                assert replayed['checks']['revoked_token_and_cached_actor_refused'] is True
                assert gated['checks']['tool_invocations'] == 0
                if schema == 2:
                    assert final['checks']['state']['quota']['usage'] == state['quota']['usage']
                assert sha(original_backup) == case['quiescent_backup_sha256']
                case.update(status='passed', phase='completed', old_payload_bytes_preserved=True,
                            old_binary_rejected_schema3=True, point_in_time_restore_verified=True,
                            latest_rejection_and_sessions_preserved=True,latest_unknown_effect_preserved=True,
                            latest_identity_revocations_preserved=True,old_pending_ticket_cannot_be_approved=True,
                            latest_critical_state_exact=True, admission_state='closed',
                            recovery_gate='unsupported_gate_schema1_project_quota' if schema==1 else 'critical_fixture_compatibility_verified',
                            manual_review_required=schema==1,admission_opened=False,
                            latest_budget_generations_replayed_before_admission=True,
                            latest_committed_micros=42, latest_uncertain_micros=26,
                            latest_in_flight_micros=13, historical_v1_project_quota='unsupported' if schema == 1 else 'not_applicable',
                            latest_backup_sha256=sha(latest_backup), ledger_sha256=sha(folder / 'rollback-budget-ledger.json'))
            except Exception as error:
                case.update(status='failed', phase=phase, error=f'{type(error).__name__}: {error}')
            space()
    finally:
        receipt['finished_utc'] = datetime.datetime.now(datetime.timezone.utc).isoformat()
        receipt['counts'] = {status: sum(case['status'] == status for case in receipt['cases'])
                             for status in ('passed', 'failed', 'notrun')}
        receipt['recovery_gate_counts'] = {'critical_fixture_compatibility_verified':sum(case.get('recovery_gate')=='critical_fixture_compatibility_verified' for case in receipt['cases']),
                                          'unsupported_gate':sum(case.get('recovery_gate','').startswith('unsupported_gate') for case in receipt['cases']),
                                          'admission_opened':0}
        write(root / 'receipt.json', receipt)
        print(json.dumps({'receipt': str(root / 'receipt.json'), 'counts': receipt['counts']}))
    return 0 if receipt['counts']['passed'] == 4 else 1


if __name__ == '__main__':
    raise SystemExit(main())
