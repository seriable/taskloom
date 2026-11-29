"""Exercise generated projects in separate OS processes; no paid model calls.

python examples/starters/accept.py --cli target/debug/taskloom.exe --work-dir target/starter-accept
The work directory must not exist. It retains projects, locks and acceptance.json.
"""
from __future__ import annotations

import argparse
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading


def command(argv: list[str], cwd: Path, env: dict[str, str]) -> subprocess.CompletedProcess:
    result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True, encoding="utf-8", timeout=240)
    if result.returncode:
        raise RuntimeError(f"command failed ({result.returncode}): {argv}\n{result.stderr[-6000:]}")
    return result


def different_final_control(binary: Path, project: Path, environment: dict[str, str]) -> dict:
    """Real loopback HTTP deliberately disagrees after a known approved write."""
    observed = []

    class Provider(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            size = int(self.headers['Content-Length'])
            assert 0 < size <= 1024 * 1024
            request = json.loads(self.rfile.read(size))
            observed.append(request)
            tools = [json.loads(m['content'])['output'] for m in request['messages'] if m['role'] == 'tool']
            call = None
            if not tools:
                call = {'id': 'search-1', 'name': 'knowledge_search', 'arguments': {'query': 'approval recovery', 'top_k': 3}}
            elif 'hits' in tools[-1]:
                citations = [{'chunk_id': h['chunk']['id'], 'quote': h['chunk']['text'].splitlines()[0]} for h in tools[-1]['hits']]
                report = {'text': '\n'.join(c['quote'] + ' [[' + c['chunk_id'] + ']]' for c in citations), 'citations': citations}
                if not self.server.skip_write:
                    call = {'id': 'write-1', 'name': 'create_request', 'arguments': {'report': report}}
            else:
                report = dict(tools[-1]['report'])
                report['text'] += '\nA different final presentation with the same valid citations.'
            message = {'role': 'assistant', 'content': None if call else json.dumps(report)}
            if call:
                message['tool_calls'] = [{'id': call['id'], 'type': 'function', 'function': {'name': call['name'], 'arguments': json.dumps(call['arguments'])}}]
            payload = json.dumps({'id': 'loopback-business', 'model': request['model'], 'object': 'chat.completion',
                                  'choices': [{'index': 0, 'message': message, 'finish_reason': 'tool_calls' if call else 'stop'}],
                                  'usage': {'prompt_tokens': 2, 'completion_tokens': 2, 'total_tokens': 4}}).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Provider)
    server.skip_write = False
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    env = dict(environment, TASKLOOM_BUSINESS_FIXTURE_KEY='loopback-business-fixture-only')
    config = project / '.taskloom/final-report-fixture.json'
    config.write_text(json.dumps({'mode': 'openai', 'model': 'business-fixture', 'base_url': f'http://127.0.0.1:{server.server_port}/v1',
                                 'key_env': 'TASKLOOM_BUSINESS_FIXTURE_KEY', 'namespace': 'loopback-only-final-report-control',
                                 'prices': [{'prefix': 'business-fixture', 'input_per_million': 1, 'output_per_million': 1}], 'max_cost_micros': 1000000}), encoding='utf-8')
    requests = project / '.taskloom/requests'
    before = set(requests.glob('*.json'))

    def run(*args):
        return json.loads(command([str(binary), '--config', str(config), *args], project, env).stdout)

    try:
        started = run('start', 'different-final', 'approval recovery')
        assert started['status'] == 'waiting_approval'
        approved = started['pending_approval']['call']['arguments']['report']
        run('approve', 'different-final', started['pending_approval']['request_id'], 'operator', 'reviewed exact report; do not authorize a different final report')
        failed = subprocess.run([str(binary), '--config', str(config), 'resume', 'different-final'], cwd=project, env=env, capture_output=True, timeout=30)
        assert failed.returncode != 0
        state = run('inspect', 'different-final')
        assert state['report']['stop_reason'] != 'completed'
        written = set(requests.glob('*.json')) - before
        assert len(written) == 1 and json.loads(next(iter(written)).read_bytes())['report'] == approved
        assert len(observed) == 3, 'no automatic second model/write after final mismatch'
        server.skip_write = True
        count_before = set(requests.glob('*.json'))
        skipped = subprocess.run([str(binary), '--config', str(config), 'start', 'missing-write', 'approval recovery'], cwd=project, env=env, capture_output=True, timeout=30)
        assert skipped.returncode != 0
        assert run('inspect', 'missing-write')['report']['stop_reason'] != 'completed'
        assert set(requests.glob('*.json')) == count_before and len(observed) == 5
        return {'passed': True, 'loopback_http_requests': 5, 'cloud_requests': 0, 'known_write_retained': True,
                'different_final_refused': True, 'missing_approved_write_refused': True}
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, help="optional shared Cargo build directory")
    args = parser.parse_args()
    source = Path(__file__).resolve().parents[2]
    cli, root = args.cli.resolve(), args.work_dir.resolve()
    if not cli.is_file():
        raise SystemExit("build the app CLI first: cargo build --locked --features app --bin taskloom")
    root.mkdir(parents=True, exist_ok=False)
    env = os.environ.copy()
    # The fixtures must run even without any provider secret or live config.
    env.pop("OPENAI_API_KEY", None)
    build = args.target_dir.resolve() if args.target_dir else root / "build"
    env["CARGO_TARGET_DIR"] = str(build)
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    env.setdefault("CARGO_INCREMENTAL", "0")
    receipt = {"schema": 1, "kind": "offline-generated-project-process-acceptance", "cloud_model_requests": 0, "loopback_model_requests": 0, "templates": {}}
    for template in ("research", "knowledge", "approval", "business"):
        print(f"Building and exercising {template} starter", flush=True)
        project = root / template
        command([str(cli), "new", str(project), "--template", template, "--taskloom-path", str(source)], source, env)
        command(["cargo", "build", "--offline"], project, env)
        command(["cargo", "build", "--locked", "--offline"], project, env)
        binary = build / "debug" / (template + (".exe" if sys.platform == "win32" else ""))

        def run(*arguments: str):
            return json.loads(command([str(binary), *arguments], project, env).stdout)

        imported = run("import", "handbook", "Handbook", "knowledge/handbook.md")
        assert imported["documents"]["handbook"]["title"] == "Handbook"
        hits = run("search", "approval")
        assert hits["hits"]
        started = run("start", "demo", "approval recovery")
        if template in ("approval", "business"):
            assert started["status"] == "waiting_approval"
            assert not (project / ".taskloom/requests").exists()
            ticket = started["pending_approval"]["request_id"]
            if template == "approval":
                assert started["pending_approval"]["call"]["arguments"] == {"summary": "approval recovery"}
            else:
                assert started["pending_approval"]["call"]["arguments"]["report"]["citations"]
            wrong = subprocess.run([str(binary), "approve", "demo", "wrong-ticket", "operator", "not the exact ticket"], cwd=project, env=env, capture_output=True, timeout=30)
            assert wrong.returncode != 0
            assert run("inspect", "demo")["status"] == "waiting_approval"
            run("approve", "demo", ticket, "acceptance-operator", "reviewed exact arguments and local destination")
            assert not (project / ".taskloom/requests").exists(), "approval must not execute the effect"
            if template == "business":
                relocated = root / "business-relocated"
                shutil.copytree(project, relocated)
                moved = subprocess.run([str(binary), "resume", "demo"], cwd=relocated, env=env, capture_output=True, text=True, encoding="utf-8", timeout=30)
                assert moved.returncode != 0 and "resume configuration or tool definitions differ" in moved.stderr
                assert not (relocated / ".taskloom/requests").exists(), "copied approval must not authorize a new destination"
                assert not (project / ".taskloom/requests").exists(), "rejected relocation must leave original writes unchanged"
            finished = run("resume", "demo")
            assert finished["stop_reason"] == "completed"
            files = list((project / ".taskloom/requests").glob("*.json"))
            assert len(files) == 1
            before = files[0].read_bytes()
            run("resume", "demo")
            assert files[0].read_bytes() == before
            assert len(list((project / ".taskloom/requests").glob("*.json"))) == 1
            rejected = run("start", "rejected", "approval recovery" if template == "business" else "this request is denied")
            rejected_ticket = rejected["pending_approval"]["request_id"]
            run("reject", "rejected", rejected_ticket, "operator", "not authorized")
            denied = subprocess.run([str(binary), "resume", "rejected"], cwd=project, env=env, capture_output=True, timeout=30)
            assert denied.returncode != 0
            assert run("inspect", "rejected")["report"]["stop_reason"] == "permission_denied"
            assert len(list((project / ".taskloom/requests").glob("*.json"))) == 1
        else:
            assert started["stop_reason"] == "completed"
            verified = run("verify", "demo")
            assert verified["sources"]
            failed = subprocess.run([str(binary), "start", "no-evidence", "zzzz_no_matching_evidence_9287"], cwd=project, env=env, capture_output=True, timeout=30)
            assert failed.returncode != 0
            failure = run("trace", "no-evidence")
            assert failure["issues"], "failed run must retain diagnostic evidence"
        if template == "business":
            verified = run("verify", "demo")
            written = json.loads(files[0].read_bytes())
            assert written["report"] == verified["report"]
            assert verified["sources"]
            no_evidence = subprocess.run([str(binary), "start", "no-evidence", "zzzz_no_matching_evidence_9287"], cwd=project, env=env, capture_output=True, timeout=30)
            assert no_evidence.returncode != 0
            assert len(list((project / ".taskloom/requests").glob("*.json"))) == 1
        state = run("inspect", "demo")
        assert state["report"]["stop_reason"] == "completed"
        trace = run("trace", "demo")
        attempts = 2 if template == "business" else 1
        boundaries = 5 if template == "business" else 3
        assert trace["spans"] and trace["metrics"]["tool_attempts"] == attempts
        recorded = run("record", "recorded", "approval recovery", "example.cassette.json")
        if template in ("approval", "business"):
            ticket = recorded["pending_approval"]["request_id"]
            run("approve", "recorded", ticket, "operator", "reviewed fresh recording effect")
            run("record-resume", "recorded", "example.cassette.json")
        cassette = run("cassette-inspect", "example.cassette.json")
        assert cassette["sealed"] and cassette["boundaries"] == boundaries
        real_files = list((project / ".taskloom/requests").glob("*.json")) if template in ("approval", "business") else []
        replay = run("cassette-replay", "example.cassette.json", "cassette-demo")
        if template in ("approval", "business"):
            assert replay["status"] == "waiting_approval"
            new_ticket = replay["pending_approval"]["request_id"]
            assert new_ticket != ticket
            run("cassette-approve", "example.cassette.json", "cassette-demo", new_ticket, "operator", "reviewed simulated boundary under new run")
            replay = run("cassette-resume", "example.cassette.json", "cassette-demo")
        assert replay["stop_reason"] == "completed" and replay["consumed_boundaries"] == boundaries
        assert replay["real_model_dispatches"] == 0 and replay["real_tool_dispatches"] == 0
        if template in ("approval", "business"):
            assert list((project / ".taskloom/requests").glob("*.json")) == real_files
        assert run("cassette-diff", "example.cassette.json", "example.cassette.json") == []
        branch = run("cassette-branch", "example.cassette.json", "branched", "recovery")
        assert branch["status"] == "ready"
        assert run("inspect", "branched")["tool_steps"] == []
        branch = run("record-resume", "branched", "branch.cassette.json")
        if template in ("approval", "business"):
            assert branch["status"] == "waiting_approval"
            run("approve", "branched", branch["pending_approval"]["request_id"], "operator", "reviewed changed branch arguments")
            run("record-resume", "branched", "branch.cassette.json")
        differences = run("cassette-diff", "example.cassette.json", "branch.cassette.json")
        assert any(item["field"] == "initial_input" for item in differences)
        if template == 'business':
            receipt['different_final_report_control'] = different_final_control(binary, project, env)
            receipt['loopback_model_requests'] += receipt['different_final_report_control']['loopback_http_requests']
        # Cold reads remain available with a missing provider configuration.
        (project / "starter.json").rename(project / "starter.saved.json")
        playback = run("replay", "demo")
        run("trace", "demo")
        assert playback["model_dispatches"] == 0 and playback["tool_dispatches"] == 0
        assert playback["messages"] == state["report"]["messages"]
        receipt["templates"][template] = {"passed": True, "separate_process_commands": True, "cold_replay": True, "completed": True, "tool_attempts": attempts, "boundary_cassette_replay": True, "fresh_branch_and_diff": True,
            "retrieval_report_exact_approval_then_local_write": template == "business",
            "copied_approved_state_new_destination_refused": template == "business"}
    (root / "acceptance.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
