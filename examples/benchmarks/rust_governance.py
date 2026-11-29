"""Execute pinned native governance controls. These are distinct native suites,
not identical workloads and not a comparative reliability ranking. No cloud calls.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import rust_compare as compare


def recipe(name,sources,snapshot,generated):
    def dep(crate,path,features=(),default=False):
        return f'{crate} = {{path={json.dumps(path.resolve().as_posix())},default-features={str(default).lower()},features={json.dumps(list(features))}}}\n'
    common='''serde = {version="1",features=["derive"]}
serde_json = "1"
tokio = {version="1",features=["full","test-util"]}
tempfile = "3"
anyhow = "1"
async-trait = "0.1"
futures = "0.3"
futures-util = "0.3"
tracing = "0.1"
tracing-subscriber = {version="0.3",features=["env-filter"]}
chrono = {version="0.4",features=["serde"]}
uuid = {version="1",features=["v4","v7","serde"]}
'''
    head=f'[package]\nname="governance-{name}"\nversion="0.0.0"\nedition="2024"\n[workspace]\n'
    if name=="rig":
        tests=[snapshot/"examples/benchmarks/rust/rig_governance.rs",sources/"rig/crates/rig-cassette/tests/durable_execution.rs"]
        head+=''.join(f'[[test]]\nname="control_{index}"\npath={json.dumps(path.as_posix())}\n' for index,path in enumerate(tests))
        common+=dep("rig-core",sources/"rig/crates/rig-core",["test-utils","reqwest","rustls"])+dep("rig-agent",sources/"rig/crates/rig-agent",["test-utils"])+dep("rig-cassette",sources/"rig/crates/rig-cassette",["agent"])
        scope="native AgentRun/effect-log replay; own OS-kill test at a synced pending-call checkpoint; approval decision is host code; not unknown-effect recovery"
    elif name=="swiftide":
        tests=[snapshot/"examples/benchmarks/rust/swiftide_governance.rs"]
        head+='[[test]]\nname="control_0"\npath='+json.dumps(tests[0].as_posix())+'\n'
        common+=dep("swiftide",sources/"swiftide/swiftide",["swiftide-agents","openai"])
        scope="native ApprovalRequired and DefaultContext history; own OS-kill after synced history, changed-argument feedback rejected, approved call executes once; host stores checkpoint, not a transactional action ledger"
    elif name=="taskloom":
        tests=[snapshot/"tests/agent_durable.rs"]
        head+='[features]\ndefault=["runtime","openai"]\nruntime=[]\nopenai=[]\n[[test]]\nname="control_0"\npath='+json.dumps(tests[0].as_posix())+'\n'
        common+=dep("taskloom",snapshot,["runtime","openai"])
        scope="native file-run approvals, exact tickets, OS-process tool/model crash, unknown outcomes, reservation journal failures, cancellation and replay refusal"
    else:
        source=sources/"adk/adk-durability-gates"
        tests=[source/"tests/gates.rs",source/"src/lib.rs",source/"src/bin/adk-durability-gate.rs"]
        if os.name=="nt":
            # Adapt only the upstream TEST harness, never the ADK libraries.
            # Three cases use portable Child::kill; the SIGSTOP/CONT case is
            # explicitly ignored rather than being counted as passed on Windows.
            generated.mkdir(parents=True,exist_ok=True)
            raw=tests[0].read_text(encoding="utf-8")
            start=raw.index("#![cfg(all(");end=raw.index("\n))]",start)+len("\n))]")
            derived=raw[:start]+'#![cfg(feature = "sqlite")]'+raw[end:]
            old='    #[tokio::test(flavor = "multi_thread")]\n    async fn stalled_worker()'
            if derived.count(old)!=1:raise ValueError("pinned upstream gate layout changed")
            derived=derived.replace(old,'    #[tokio::test(flavor = "multi_thread")]\n    #[ignore = "requires POSIX SIGSTOP/SIGCONT"]\n    async fn stalled_worker()')
            (generated/"windows_gates.rs").write_text(derived,encoding="utf-8")
            worker=tests[2].read_text(encoding="utf-8")
            old='#[tokio::main]\nasync fn main()'
            if worker.count(old)!=1:raise ValueError("pinned worker entrypoint layout changed")
            worker=worker.replace(old,'async fn upstream_main()')
            worker+='\nfn main() { std::thread::Builder::new().stack_size(32*1024*1024).spawn(|| { tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_stack_size(32*1024*1024).enable_all().build().unwrap().block_on(upstream_main()) }).unwrap().join().unwrap(); }\n'
            (generated/"windows_worker.rs").write_text(worker,encoding="utf-8")
            compare.save(generated/"adaptation.json",{"runtime_source_modified":False,"upstream_gate_sha256":compare.digest(raw.encode()),"derived_gate_sha256":compare.digest(derived.encode()),"changes":["test-only file cfg Unix -> SQLite","ignore POSIX SIGSTOP/SIGCONT case","test worker Windows stack 32 MiB"],"upstream_worker_sha256":compare.digest(tests[2].read_bytes()),"derived_worker_sha256":compare.digest(worker.encode())})
            tests=[generated/"windows_gates.rs",tests[1],generated/"windows_worker.rs"]
        head='[package]\nname="adk-durability-gates"\nversion="0.0.0"\nedition="2024"\n[workspace]\n'
        head+='[features]\ndefault=["gates","sqlite"]\ngates=[]\nsqlite=[]\npostgres=[]\nredis=[]\nmongodb=[]\nneo4j=[]\nfirestore=[]\n'
        head+='[lib]\npath='+json.dumps(tests[1].as_posix())+'\n[[bin]]\nname="adk-durability-gate"\npath='+json.dumps(tests[2].as_posix())+'\n[[test]]\nname="gates"\npath='+json.dumps(tests[0].as_posix())+'\n'
        for crate,features in [("adk-agent",[]),("adk-core",["cron"]),("adk-runner",[]),("adk-server",["background"]),("adk-session",["sqlite"])]:common+=dep(crate,sources/"adk"/crate,features,True)
        scope="pinned native SQLite OS-process gates: killed charge, single schedule firing, replicated kill switch; Windows adapts only test cfg/entrypoint stack and ignores POSIX stalled-worker; native ADK library source untouched" if os.name=="nt" else "unmodified upstream SQLite OS-process gates: SIGKILL during charge, stalled-worker epoch fencing, single schedule firing, replicated kill switch"
    return head+'[dependencies]\n'+common,tests,scope


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-root",required=True,type=Path)
    parser.add_argument("--target-dir",required=True,type=Path)
    parser.add_argument("--output",required=True,type=Path)
    parser.add_argument("--frameworks",nargs="+",choices=["rig","adk","swiftide","taskloom"],default=["rig","adk","swiftide","taskloom"])
    parser.add_argument("--toolchain",default="1.99.0")
    args=parser.parse_args()
    if args.output.exists():raise ValueError("preserve previous outcomes; choose a new output directory")
    args.output.mkdir(parents=True)
    snapshot=compare.snapshot_inputs(args.output)
    report={"version":1,"mode":"native-governance-controls","controller_sha256":compare.digest(Path(__file__).read_bytes()),"source_snapshot_manifest_sha256":compare.digest((args.output/"source-snapshot-manifest.json").read_bytes()),"platform":os.name,"ranking":False,"same_workload":False,"frameworks":{}}
    for name in args.frameworks:
        entry={"status":"not_run"};report["frameworks"][name]=entry
        compare.save(args.output/"summary.json",report)
        try:
            entry["source"]=compare.fetch_source(name,args.source_root/name) if name!="taskloom" else {"src":compare.source_identity(snapshot/"src"),"build_input":"source-snapshot"}
            manifest,tests,scope=recipe(name,args.source_root,snapshot,args.output/"generated-test-harness"/name)
            entry["scope"]=scope;entry["tests"]=[{"path":str(path),"sha256":compare.digest(path.read_bytes())} for path in tests]
            build=args.source_root/"governance-build"/name;build.mkdir(parents=True,exist_ok=True);(build/"Cargo.toml").write_text(manifest,encoding="utf-8")
            command=["cargo","+"+args.toolchain,"test","--manifest-path",str(build/"Cargo.toml"),"--target-dir",str(args.target_dir),"--tests","-j","2","--","--test-threads=1"]
            env={**os.environ,"CARGO_PROFILE_DEV_DEBUG":"0","CARGO_PROFILE_TEST_DEBUG":"0","CARGO_INCREMENTAL":"0"}
            if os.name=="nt":env["AWS_LC_SYS_NO_JITTER_ENTROPY"]="1"
            if name=="adk":env["RUST_MIN_STACK"]="33554432"
            with (args.output/(name+".log")).open("wb") as log:completed=subprocess.run(command,cwd=compare.ROOT,env=env,stdout=log,stderr=subprocess.STDOUT,timeout=1200)
            output=(args.output/(name+".log")).read_text(encoding="utf-8",errors="replace")
            totals=[int(n) for n in re.findall(r"test result: ok\. (\d+) passed",output)]
            entry.update(status="verified" if completed.returncode==0 and sum(totals)>0 else "failed",tests_passed=sum(totals),exit_code=completed.returncode,log_sha256=compare.digest((args.output/(name+".log")).read_bytes()))
            if (build/"Cargo.lock").exists():entry["cargo_lock_sha256"]=compare.digest((build/"Cargo.lock").read_bytes())
            saved_build=args.output/"build-inputs"/name;saved_build.mkdir(parents=True,exist_ok=True)
            for filename in ["Cargo.toml","Cargo.lock"]:
                if (build/filename).exists():(saved_build/filename).write_bytes((build/filename).read_bytes())
        except (OSError,ValueError,subprocess.SubprocessError) as error:entry.update(status="failed",failure_type=type(error).__name__)
        compare.save(args.output/"summary.json",report);print(name,entry["status"],entry.get("tests_passed",0),flush=True)
    compare.save(args.output/"summary.json",report)
    return 0 if all(value["status"]=="verified" for value in report["frameworks"].values()) else 1


if __name__=="__main__":raise SystemExit(main())
