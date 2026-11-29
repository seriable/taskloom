"""Run one allowlisted, zero-provider fixture and keep hash-bound safe evidence.

Build first with Cargo --no-run --message-format json. This tool never saves raw
stdout/stderr, environment variables, URLs, paths, prompts, or SQL error text.
It cannot certify that an arbitrary supplied executable implements the fixture.
"""
import argparse
import hashlib
import json
import itertools
import pathlib
import re
import subprocess
import threading
import time

CASES = {
    "database": "sqlite_transactions_leases_namespaces_and_durable_sdk",
    "durable-mcp": "sqlite_real_process_death_and_observed_before_runstore_adoption_recover_without_repost",
    "completed-stream": "openai::tests::only_completed_streams_are_recorded_and_cached",
    "store-deadline-control": "diagnostics::tests::two_second_task_deadline_observes_store_lock_and_does_not_claim_blocking_write_stopped",
    "mcp-guard": "sqlite_durable_post_cursor_observed_ack_and_scope_guards",
    "mcp-sql-failure": "sqlite_failed_unknown_reservation_poison_requires_new_epoch_and_sends_no_post",
    "mcp-probe-control": "mcp_failure_probe::controlled_runtime_block_keeps_original_panic_and_bounded_clock_evidence",
}
MCP_CASES = {"durable-mcp", "mcp-guard", "mcp-sql-failure", "mcp-probe-control"}
KEYS = set("kind branch error_class snapshot capacity evicted schedule_samples maximum_schedule_lateness_ms phases sequence phase status started_ms elapsed_ms budget_ms version object_sha256 expected_owner_sha256 expected_epoch locally_known_lost database observation database_unix_ms expires_unix_ms owner_sha256 epoch schema_version state failure local_renewal heartbeat_spawn_delay_ms attempts successes failures in_flight last_elapsed_ms maximum_elapsed_ms last_schedule_lateness_ms last_failure guard_refusals dropped_attempts evicted_samples recent attempt schedule_lateness_ms pool_wait_ms sql_execute_ms step interrupted_step".split())
VALUES = set("task lease completed_stream cache_hit replay store_lock_control database_600ms database_session_first_600ms database_active_run_600ms mcp_observed_700ms mcp_post_700ms lookup send record decode cache store_mkdir store_blocking_queue store_lock store_write_sync_persist in_flight returned dropped active expired fenced schema_mismatch present missing unavailable lease_refused pool_closed pool_timeout busy_or_locked statement_timeout_or_cancelled transport_or_protocol database pool_acquire sql_execute misconfigured rejected deadline not_recorded cancelled storage other transient content_rejected rate_limited unauthorized context_length".split())
KEYS.update("mode lease_duration_ms query_limit_ms evicted_steps evicted_clocks steps clock_samples baseline session registry secondary query_status before after monotonic_elapsed_ms wall_unix_ms outcome".split())
KEYS.update("server posts gets initializations".split())
VALUES.update("mcp_fixture mcp_guard_controls mcp_sql_failure_controls mcp_capacity_controls mcp_process_controls mcp_probe_control runtime_block drop hold observed no_cursor callback wrong_session wrong_request get_404 malformed replay big large_catalog post error timeout ok model budget protocol configuration tool permission conflict context storage_limit create open call pending resume acknowledge abandon_unknown fixture_fsync fixture_encode fixture_format fixture_adoption_fsync verify_ownership read_store reopen".split())


def safe(value, depth=0):
    if depth > 12:
        return False
    if value is None or isinstance(value, bool):
        return True
    if isinstance(value, int):
        return -(2**63) <= value <= 2**64 - 1
    if isinstance(value, str):
        return value in VALUES or re.fullmatch(r"[0-9a-f]{64}", value) is not None
    if isinstance(value, list):
        return len(value) <= 128 and all(safe(item, depth + 1) for item in value)
    if isinstance(value, dict):
        return len(value) <= 64 and all(key in KEYS and safe(item, depth + 1) for key, item in value.items())
    return False


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def source_digest(root):
    # Hash source, manifests and lockfile only; never inspect .env/config/data.
    result = hashlib.sha256()
    paths = []
    for path in itertools.chain([root / "Cargo.toml", root / "Cargo.lock"], (root / "src").rglob("*.rs"), (root / "tests").rglob("*.rs")):
        if len(paths) >= 8192:
            raise ValueError("source snapshot exceeds the file bound")
        paths.append(path)
    total_bytes = 0
    for path in sorted(paths):
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 16 * 1024 * 1024:
            raise ValueError("source snapshot has an unsupported file")
        total_bytes += path.stat().st_size
        if total_bytes > 256 * 1024 * 1024:
            raise ValueError("source snapshot exceeds the byte bound")
        result.update(path.relative_to(root).as_posix().encode() + b"\0")
        result.update(bytes.fromhex(digest(path)))
    return result.hexdigest()


def main():
    parser = argparse.ArgumentParser(__doc__)
    parser.add_argument("--binary", type=pathlib.Path, required=True)
    parser.add_argument("--source-root", type=pathlib.Path, required=True)
    parser.add_argument("--artifact-json", type=pathlib.Path, required=True)
    parser.add_argument("--case", choices=CASES, required=True)
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    root = args.source_root.resolve(strict=True)
    if args.artifact_json.stat().st_size > 16 * 1024 * 1024:
        raise ValueError("artifact evidence exceeds the byte bound")
    artifact = None
    for line in args.artifact_json.read_text(encoding="utf-8-sig").splitlines():
        item = json.loads(line)
        if item.get("reason") == "compiler-artifact" and item.get("executable") and pathlib.Path(item["executable"]).resolve() == binary:
            artifact = item
    if artifact is None or artifact.get("fresh") is not False:
        raise ValueError("a fresh=false compiler artifact for the supplied binary is required")
    expected_kind = ["test"] if args.case == "database" or args.case in MCP_CASES else ["lib"]
    expected_name = "agent_mcp_persistent" if args.case in MCP_CASES else ("database" if args.case == "database" else "taskloom")
    if artifact["target"]["kind"] != expected_kind or artifact["target"]["name"] != expected_name or artifact["profile"].get("test") is not True:
        raise ValueError("a matching test harness is required; CLI binaries are refused")
    source_path = pathlib.Path(artifact["target"]["src_path"]).resolve()
    if not source_path.is_relative_to(root):
        raise ValueError("compiler artifact source is outside the supplied snapshot")
    args.output.mkdir(parents=True, exist_ok=False)
    before_source = source_digest(root)
    before_binary = digest(binary)
    compiler = subprocess.check_output(["rustc", "-vV"], timeout=15)
    records, rejected, oversized = [], 0, 0
    selected_test_observed = False
    output_hash = hashlib.sha256()
    started = time.monotonic()
    process = subprocess.Popen([str(binary), "--exact", CASES[args.case], "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    expired = threading.Event()

    def terminate_owned():
        expired.set()
        process.kill()

    timer = threading.Timer(300, terminate_owned)
    timer.start()
    pending = bytearray()
    dropping = False
    try:
        for block in iter(lambda: process.stdout.read(4096), b""):
            output_hash.update(block)
            for byte in block:
                if byte == 10:
                    if not dropping and pending.startswith(b"test result:"):
                        selected_test_observed = re.search(rb"\b1 (?:passed|failed);", pending) is not None
                    if not dropping and b"TASKLOOM_DIAGNOSTIC " in pending:
                        try:
                            value = json.loads(pending.split(b"TASKLOOM_DIAGNOSTIC ", 1)[1])
                            if safe(value) and len(records) < 64:
                                records.append(value)
                            else:
                                rejected += 1
                        except (ValueError, UnicodeError):
                            rejected += 1
                    pending.clear()
                    dropping = False
                elif not dropping:
                    pending.append(byte)
                    if len(pending) > 65536:
                        oversized += 1
                        pending.clear()
                        dropping = True
        code = process.wait()
    finally:
        timer.cancel()
        process.stdout.close()
    receipt = {
        "version": 1, "case": args.case, "exit_code": code,
        "elapsed_ms": round((time.monotonic() - started) * 1000),
        "timed_out": expired.is_set(), "expected_paid_calls": 0,
        "selected_test_observed": selected_test_observed,
        "source_sha256_before": before_source, "source_sha256_after": source_digest(root),
        "binary_sha256_before": before_binary, "binary_sha256_after": digest(binary),
        "compiler_at_capture_sha256": hashlib.sha256(compiler).hexdigest(),
        "artifact_json_sha256": digest(args.artifact_json), "artifact_fresh": False,
        "output_sha256": output_hash.hexdigest(), "raw_output_retained": False,
        "diagnostics": records, "rejected_records": rejected, "oversized_lines": oversized,
        "historical_root_cause": "unknown",
        "source_binding": "capture-time hashes; pair with pre-build source manifest for compilation provenance",
    }
    (args.output / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"case": args.case, "exit_code": code, "diagnostics": len(records)}))
    stable = receipt["source_sha256_before"] == receipt["source_sha256_after"] and receipt["binary_sha256_before"] == receipt["binary_sha256_after"]
    return code if code else (0 if selected_test_observed and stable else 2)


if __name__ == "__main__":
    raise SystemExit(main())
