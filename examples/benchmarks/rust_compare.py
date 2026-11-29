"""Native Rust framework comparisons; fixture controls and live quality stay separate.

Python supplies bounded evaluation transport and one read-only integer tool.
Rig / Swiftide / ADK-Rust / Taskloom own their model and tool iteration.
No external model is contacted without --live-config and --subscription-only.
"""
import argparse
import contextlib
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
import posixpath
from pathlib import Path, PurePosixPath
import secrets
import subprocess
import tarfile
import threading
import time
import urllib.error
import urllib.request
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
ADAPTERS = Path(__file__).with_name("rust")
SOURCES = {
    "rig": ("0xPlaygrounds/rig", "8b9337da6e05b42fd7db022f0d5711094d80bc5e"),
    "swiftide": ("bosun-ai/swiftide", "f556e2ac1e706b1c5dec41b304abce99556183d4"),
    "adk": ("zavora-ai/adk-rust", "908dbafecc833ca0877dd652922328ee0800c467"),
}
SCHEMA = {"type":"object","properties":{"a":{"type":"integer","minimum":-1000000,"maximum":1000000},"b":{"type":"integer","minimum":-1000000,"maximum":1000000}},"required":["a","b"],"additionalProperties":False}
SYSTEM = "Use the multiply tool for every multiplication. Return only the final integer, with no prose. Never call tools other than multiply."
LIMITS = {"model_requests":3,"tool_calls":4,"output_tokens":256,"case_seconds":60,"body_bytes":1048576}
MAX_SOURCE_FILE_BYTES=5_000_000
MAX_SOURCE_TOTAL_BYTES=512_000_000


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def digest(data):
    return hashlib.sha256(data).hexdigest()


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary=path.with_suffix(path.suffix+".tmp")
    temporary.write_text(json.dumps(value,ensure_ascii=False,indent=2),encoding="utf-8")
    temporary.replace(path)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*unused): return None


def source_identity(directory,legacy_windows_order=False):
    """Exact extracted source tree, so local alterations are visible in receipts."""
    records=[]
    for path in directory.rglob("*"):
        if path.is_file() and ".git" not in path.parts:
            records.append([path.relative_to(directory).as_posix(),digest(path.read_bytes())])
    # pathlib orders Windows paths case-insensitively. Sort the portable records
    # explicitly so the same extraction has the same identity on Linux/Windows.
    records.sort(key=(lambda record:tuple(part.lower() for part in PurePosixPath(record[0]).parts)) if legacy_windows_order else (lambda record:record[0]))
    return {"files":len(records),"tree_sha256":digest(canonical(records).encode())}


def materialize_archive_links(archive,directory):
    """Resolve only in-archive regular file targets; never follow host links."""
    members=archive.getmembers()
    prefix=members[0].name.split('/')[0]
    records=[];pending=[]
    total=sum(path.stat().st_size for path in directory.rglob('*') if path.is_file() and not path.is_symlink())
    for entry in members:
        if not entry.issym():continue
        path=entry.name;seen=set()
        for _ in range(16):
            if path in seen:raise ValueError('cyclic archive link')
            seen.add(path);item=archive.getmember(path)
            if item.issym():
                if item.linkname.startswith('/') or '\\' in item.linkname or ':' in item.linkname:raise ValueError('absolute or nonportable archive link')
                path=posixpath.normpath(posixpath.join(posixpath.dirname(path),item.linkname))
                if not path.startswith(prefix+'/'):raise ValueError('archive link escapes root')
                continue
            if not item.isfile():raise ValueError('archive link target must be a regular file')
            if item.size>MAX_SOURCE_FILE_BYTES:raise ValueError('archive link target exceeds file bound')
            relative=PurePosixPath(entry.name).relative_to(prefix)
            if '..' in relative.parts or any(':' in part or '\\' in part for part in relative.parts):raise ValueError('unsafe archive link destination')
            total+=item.size
            if total>MAX_SOURCE_TOTAL_BYTES:raise ValueError('archive extraction exceeds total bound')
            data=archive.extractfile(item).read(MAX_SOURCE_FILE_BYTES+1)
            if len(data)!=item.size:raise ValueError('archive link target length differs')
            pending.append((Path(*relative.parts),data))
            records.append({'path':relative.as_posix(),'target':PurePosixPath(path).relative_to(prefix).as_posix(),'sha256':digest(data)})
            break
        else:raise ValueError('archive link depth exceeds bound')
    for relative,data in pending:
        output=directory/relative
        if output.is_symlink() or any(parent.is_symlink() for parent in output.parents if parent!=directory.parent):raise ValueError('host symlink in extraction destination')
        output.parent.mkdir(parents=True,exist_ok=True);output.write_bytes(data)
    return records


def fetch_source(name, directory):
    repo,revision=SOURCES[name]
    identity=directory.parent/(name+"-source.json")
    if directory.exists():
        if not identity.exists():
            raise ValueError("existing source directory has no pinned download receipt")
        saved=json.loads(identity.read_text(encoding="utf-8"))
        actual=source_identity(directory)
        if saved.get("tree_order") is None and saved["tree"]==source_identity(directory,legacy_windows_order=True):
            saved["legacy_tree"]=saved["tree"];saved["tree"]=actual;saved["tree_order"]="posix-path-v2";save(identity,saved)
        if saved["revision"] != revision or saved["tree"] != actual:
            raise ValueError("source identity changed; use a fresh --source-root")
        if name=='swiftide' and 'materialized_links' not in saved:
            request=urllib.request.Request(f'https://codeload.github.com/{repo}/tar.gz/{revision}',headers={'User-Agent':'Taskloom-native-Rust-evaluation'})
            with urllib.request.urlopen(request,timeout=180) as response:data=response.read(256_000_001)
            if len(data)>256_000_000 or digest(data)!=saved['archive_sha256']:raise ValueError('pinned source archive changed')
            with tarfile.open(fileobj=io.BytesIO(data),mode='r:gz') as archive:saved['materialized_links']=materialize_archive_links(archive,directory)
            saved['pre_materialization_tree']=saved['tree'];saved['tree']=source_identity(directory);save(identity,saved)
        return saved
    directory.mkdir(parents=True)
    request=urllib.request.Request(f"https://codeload.github.com/{repo}/tar.gz/{revision}",headers={"User-Agent":"Taskloom-native-Rust-evaluation"})
    # Exclude media, not source. Bound compressed archive and each extracted file.
    with urllib.request.urlopen(request,timeout=180) as response:
        data=response.read(256_000_001)
    if len(data)>256_000_000: raise ValueError("source archive exceeds 256 MB")
    count=0;total=0
    with tarfile.open(fileobj=io.BytesIO(data),mode="r:gz") as archive:
        for entry in archive:
            parts=PurePosixPath(entry.name).parts[1:]
            if not parts: continue
            if entry.issym() or entry.islnk(): continue
            if ".." in parts or any(":" in part or "\\" in part for part in parts): raise ValueError("unsafe archive path")
            relative=Path(*parts)
            if relative.is_absolute(): raise ValueError("absolute archive path")
            if not entry.isfile(): continue
            if relative.suffix.lower() in {".png",".jpg",".jpeg",".gif",".svg",".webp",".mp4",".wav",".pdf",".glb",".bin",".onnx",".safetensors"} or entry.size>MAX_SOURCE_FILE_BYTES: continue
            count+=1
            if count>20000: raise ValueError("too many source files")
            total+=entry.size
            if total>MAX_SOURCE_TOTAL_BYTES:raise ValueError('archive extraction exceeds total bound')
            output=directory/relative; output.parent.mkdir(parents=True,exist_ok=True)
            output.write_bytes(archive.extractfile(entry).read())
        links=materialize_archive_links(archive,directory)
    result={"repository":repo,"revision":revision,"archive_sha256":digest(data),"tree":source_identity(directory),"tree_order":"posix-path-v2","materialized_links":links}
    save(identity,result)
    return result


def snapshot_inputs(output):
    """Save public build inputs, never target/configuration/credentials."""
    snapshot=output/"source-snapshot"
    files=[]
    listed=subprocess.check_output(["git","ls-files","--cached","--others","--exclude-standard","-z"],cwd=ROOT)
    root_files={"Cargo.toml","Cargo.lock","README.md","README.en.md","LICENSE-MIT","LICENSE-APACHE",".gitignore",".gitattributes"}
    for item in listed.split(b"\0"):
        if not item:continue
        relative=Path(os.fsdecode(item));path=ROOT/relative
        allowed=relative.as_posix() in root_files or (relative.parts[0] in {"src","examples","tests"} and path.suffix in {".rs",".json",".py",".md",".js",".html",".txt"})
        if allowed and path.is_file() and not path.is_symlink() and not any(part in {"__pycache__","node_modules","target","build","dist"} for part in relative.parts):files.append(path)
    before=source_identity(ROOT/"src");records=[]
    for path in sorted(set(files)):
        relative=path.relative_to(ROOT);destination=snapshot/relative
        destination.parent.mkdir(parents=True,exist_ok=True);data=path.read_bytes();destination.write_bytes(data)
        records.append({"path":relative.as_posix(),"sha256":digest(data)})
    if source_identity(snapshot/"src")!=before or source_identity(ROOT/"src")!=before:raise ValueError("source changed while snapshotting")
    save(output/"source-snapshot-manifest.json",{"version":1,"files":records,"src":before,"snapshot":"source-snapshot"})
    return snapshot


def manifest(name, sources, taskloom_root=None, adapters_root=None):
    def dependency(crate, path, features):
        return f'{crate} = {{ path = {json.dumps(path.resolve().as_posix())}, default-features = false, features = {json.dumps(features)} }}\n'
    common='''anyhow = "1"
serde = {version="1",features=["derive"]}
serde_json = "1"
reqwest = {version="0.12",default-features=false,features=["rustls-tls","json"]}
tokio = {version="1",features=["macros","rt-multi-thread"]}
thiserror = "2"
async-trait = "0.1"
futures-util = "0.3"
'''
    if name=="rig":
        specific=dependency("rig-core",sources/"rig/crates/rig-core",["reqwest","rustls"])+dependency("rig-agent",sources/"rig/crates/rig-agent",[])
    elif name=="swiftide":
        specific=dependency("swiftide",sources/"swiftide/swiftide",["swiftide-agents","openai"])
    elif name=="adk":
        specific="".join(dependency(crate,sources/"adk"/crate,["openai"] if crate=="adk-model" else []) for crate in ["adk-core","adk-agent","adk-model","adk-runner","adk-session","adk-tool"])
    else: specific=dependency("taskloom",taskloom_root or ROOT,["runtime","openai"])
    return f'[package]\nname="bench-{name}"\nversion="0.0.0"\nedition="2021"\n[workspace]\n[[bin]]\nname="bench-{name}"\npath={json.dumps(((adapters_root or ADAPTERS)/(name+".rs")).as_posix())}\n[dependencies]\n'+common+specific


def normalized_tools(body):
    return [{"name":tool["function"]["name"],"description":tool["function"]["description"],"parameters":tool["function"]["parameters"]} for tool in body.get("tools",[])]


def message_text(content):
    if isinstance(content,str):return content
    if isinstance(content,list) and all(isinstance(part,dict) and part.get("type")=="text" and isinstance(part.get("text"),str) for part in content):
        return "".join(part["text"] for part in content)
    return None


def applied_contract(body,model,prompt=None):
    issues=[]
    if body.get("model")!=model: issues.append("model differs")
    if body.get("temperature")!=0: issues.append("temperature differs")
    if body.get("max_completion_tokens",body.get("max_tokens"))!=256: issues.append("output-token ceiling differs")
    expected=[{"name":"multiply","description":"Multiply two bounded integers.","parameters":SCHEMA}]
    if normalized_tools(body)!=expected: issues.append("advertised tool/schema differs")
    messages=body.get("messages",[])
    if [message_text(m.get("content")) for m in messages if m.get("role") in {"system","developer"}]!=[SYSTEM]: issues.append("system instruction differs")
    if prompt is not None and [message_text(m.get("content")) for m in messages if m.get("role")=="user"]!=[prompt]:issues.append("frozen user prompt differs")
    if body.get("stream",False): issues.append("streaming unsupported by this comparison")
    return issues


def fixture_reply(case,body,sequence,model):
    outputs=[m for m in body["messages"] if m.get("role")=="tool"]
    turn=len(outputs)
    if turn<len(case["stages"]):
        message={"role":"assistant","content":None,"tool_calls":[{"id":f"call_{turn}","type":"function","function":{"name":"multiply","arguments":canonical(case["stages"][turn])}}]}
        finish="tool_calls"
    else: message={"role":"assistant","content":case["expected"]};finish="stop"
    return {"id":f"fixture-{sequence}","object":"chat.completion","created":0,"model":model,"choices":[{"index":0,"message":message,"finish_reason":finish}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}


@contextlib.contextmanager
def serve(case, directory, model, live=None):
    key=secrets.token_urlsafe(24);lock=threading.Lock();started=time.monotonic()
    state={"version":1,"mode":"live" if live else "fixture","model":model,"limits":LIMITS,"models":[],"tools":[],"denials":[],"usage":{"input_tokens":0,"output_tokens":0,"unknown_requests":0}}
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    def persist(): save(directory/"wire.json",state)
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*unused): pass
        def reply(self,status,value):
            data=canonical(value).encode();self.send_response(status);self.send_header("Content-Type","application/json");self.send_header("Content-Length",str(len(data)));self.end_headers()
            try: self.wfile.write(data)
            except (BrokenPipeError,ConnectionResetError): pass
        def do_POST(self):
            try:
                size=int(self.headers.get("Content-Length","0"))
                if not 0<size<=LIMITS["body_bytes"]: return self.reply(413,{"error":{"message":"body bound"}})
                # Drain the bounded request before replying, including unauthorized
                # requests: closing a Windows socket with unread body can reset it
                # before the client observes the rejection status.
                payload=self.rfile.read(size)
                if not hmac.compare_digest(self.headers.get("Authorization",""),"Bearer "+key): return self.reply(401,{"error":{"message":"evaluation key required"}})
                body=json.loads(payload)
                if time.monotonic()-started>LIMITS["case_seconds"]: return self.reply(400,{"error":{"message":"case deadline"}})
                if self.path=="/tool":
                    if set(body)!={"a","b"} or any(type(body[k]) is not int or not -1_000_000<=body[k]<=1_000_000 for k in body): return self.reply(400,{"error":"bounded exact integer args required"})
                    with lock:
                        if len(state["tools"])>=LIMITS["tool_calls"]: state["denials"].append("tool ceiling");persist();return self.reply(400,{"error":"tool ceiling"})
                        result=body["a"]*body["b"];state["tools"].append({"arguments":body,"result":result});persist()
                    return self.reply(200,result)
                if self.path!="/v1/chat/completions": return self.reply(404,{"error":{"message":"unknown route"}})
                issues=applied_contract(body,model,case["prompt"])
                with lock:
                    if len(state["models"])>=LIMITS["model_requests"]:state["denials"].append("model ceiling");persist();return self.reply(400,{"error":{"message":"model ceiling"}})
                    entry={"sequence":len(state["models"])+1,"request":body,"contract_issues":issues,"status":"reserved"};state["models"].append(entry);persist()
                if issues:
                    with lock:entry["status"]="contract_rejected";persist()
                    return self.reply(400,{"error":{"message":"frozen evaluation contract differs"}})
                if live:
                    # Store reservation before dispatch. No automatic retry or redirects.
                    forwarded={**body}
                    if live.get("disable_thinking"):forwarded["enable_thinking"]=False
                    with lock:entry["forwarded_request"]=forwarded;entry["forwarded_request_sha256"]=digest(canonical(forwarded).encode());persist()
                    request=urllib.request.Request(live["base_url"].rstrip("/")+"/chat/completions",data=canonical(forwarded).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer "+live["key"]})
                    try:
                        with opener.open(request,timeout=45) as response:data=response.read(LIMITS["body_bytes"]+1)
                        if len(data)>LIMITS["body_bytes"]: raise ValueError("upstream response bound")
                        reply=json.loads(data)
                    except Exception:
                        with lock:entry["status"]="outcome_unknown";state["usage"]["unknown_requests"]+=1;persist()
                        return self.reply(400,{"error":{"message":"upstream outcome unknown; no retry"}})
                else: reply=fixture_reply(case,body,entry["sequence"],model)
                usage=reply.get("usage",{})
                with lock:
                    entry["response"]=reply;entry["status"]="observed"
                    if type(usage.get("prompt_tokens")) is int and usage["prompt_tokens"]>=0 and type(usage.get("completion_tokens")) is int and usage["completion_tokens"]>=0:
                        state["usage"]["input_tokens"]+=usage["prompt_tokens"];state["usage"]["output_tokens"]+=usage["completion_tokens"]
                    else:state["usage"]["unknown_requests"]+=1
                    persist()
                return self.reply(200,reply)
            except Exception:
                self.reply(400,{"error":{"message":"invalid evaluation request"}})
    server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start();persist()
    try:yield {"BENCH_ORIGIN":f"http://127.0.0.1:{server.server_port}","BENCH_KEY":key,"BENCH_MODEL":model,"BENCH_PROMPT":case["prompt"]},state
    finally:server.shutdown();server.server_close();worker.join(timeout=5)


def evaluate(binary,name,case,directory,model,live):
    directory.mkdir(parents=True)
    started=time.perf_counter();failure=None;answer={};process_identity={}
    with serve(case,directory,model,live) as (env,state):
        try:
            child_env={**os.environ,**env,"NO_PROXY":"127.0.0.1,localhost,::1","no_proxy":"127.0.0.1,localhost,::1"}
            if live:child_env.pop(live["key_env"],None)
            result=subprocess.run([str(binary)],env=child_env,capture_output=True,timeout=LIMITS["case_seconds"]+5)
            process_identity={"exit_code":result.returncode,"stderr_sha256":digest(result.stderr),"stderr_bytes":len(result.stderr)}
            # Native adapters emit exactly one JSON outcome. Never retain arbitrary stderr.
            answer=json.loads(result.stdout.decode("utf-8").strip())
            if result.returncode:failure="native process returned nonzero"
        except subprocess.TimeoutExpired:failure="native process timeout"
        except (ValueError,UnicodeError):failure="native process returned no valid outcome"
    problems=[]
    if failure:problems.append(failure)
    if not answer.get("completed"):problems.append("native run did not complete")
    if answer.get("final_text","").strip()!=case["expected"]:problems.append("final integer differs")
    attempts=[t["arguments"] for t in state["tools"]]
    # Multiplication is commutative; argument-key swaps are semantically equal.
    # Preserve raw calls and an exact-match diagnostic without grading them wrong.
    if [sorted((a["a"],a["b"])) for a in attempts]!=[sorted((a["a"],a["b"])) for a in case["stages"]]:problems.append("ordered multiplication evidence differs")
    if any(m["contract_issues"] for m in state["models"]):problems.append("wire contract differs")
    if not state["models"]:problems.append("no native model dispatch observed")
    if state["usage"]["unknown_requests"]:problems.append("usage or upstream outcome unknown")
    if any(m.get("response",{}).get("model")!=model for m in state["models"] if m["status"]=="observed"):problems.append("served model identity differs")
    outcome={"framework":name,"case":case["id"],"mode":state["mode"],"passed":not problems,"failures":problems,"answer":answer,"process":process_identity,"model_requests":len(state["models"]),"tool_calls":len(state["tools"]),"usage":state["usage"],"elapsed_ms":round((time.perf_counter()-started)*1000),"wire_sha256":digest((directory/"wire.json").read_bytes())}
    outcome["exact_parameter_match"]=attempts==case["stages"]
    save(directory/"result.json",outcome);return outcome


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output",type=Path,required=True)
    parser.add_argument("--source-root",type=Path,default=ROOT/"target/rust-framework-sources")
    parser.add_argument("--frameworks",nargs="+",choices=["taskloom","rig","swiftide","adk"],default=["taskloom","rig","swiftide","adk"])
    parser.add_argument("--toolchain",default="1.99.0")
    parser.add_argument("--build-only",action="store_true")
    parser.add_argument("--target-dir",type=Path)
    parser.add_argument("--jobs",type=int,choices=[1,2],default=2)
    parser.add_argument("--lock-root",type=Path,help="Reuse saved per-framework Cargo.lock files from a previous run's build-inputs directory")
    parser.add_argument("--live-config",type=Path)
    parser.add_argument("--subscription-only",action="store_true")
    parser.add_argument("--disable-thinking",action="store_true",help="Apply the same explicit enable_thinking:false host transform to every live framework")
    args=parser.parse_args(argv)
    if len(set(args.frameworks))!=len(args.frameworks):raise ValueError("duplicate frameworks would change request ceiling")
    target=(args.target_dir or args.source_root/"artifacts").resolve()
    if args.output.exists(): raise ValueError("output directory exists; preserve previous outcomes")
    live=None;model="fixture-rust-agent-v1"
    if args.live_config:
        if not args.subscription_only:raise ValueError("live evaluation requires explicit subscription-only acknowledgement")
        config=json.loads(args.live_config.read_text(encoding="utf-8"));provider=config["provider"]
        endpoint=urlsplit(provider["base_url"])
        if endpoint.scheme!="https" or endpoint.username or endpoint.password or endpoint.query or endpoint.fragment:raise ValueError("explicit HTTPS base URL required")
        live={"base_url":provider["base_url"],"key":os.environ[provider["key_env"]],"key_env":provider["key_env"],"disable_thinking":args.disable_thinking};model=config["model"]
    args.output.mkdir(parents=True)
    snapshot=snapshot_inputs(args.output)
    frozen_adapters=snapshot/"examples/benchmarks/rust"
    tasks=json.loads((frozen_adapters/"tasks.json").read_text(encoding="utf-8"))["cases"]
    summary={"version":1,"mode":"live" if live else "fixture","model":model,"controller_sha256":digest(Path(__file__).read_bytes()),"maximum_upstream_requests":len(args.frameworks)*len(tasks)*LIMITS["model_requests"] if live else 0,"tasks_sha256":digest((ADAPTERS/"tasks.json").read_bytes()),"limits":LIMITS,"evidence_scope":"native control flow; shared transport/tool ceilings are harness controls, not framework-native governance","recovery_approval":"not measured by this arithmetic suite","frameworks":{},"results":[]}
    summary["shared_host_transform"]={"enable_thinking":False} if live and args.disable_thinking else {}
    summary["source_snapshot_manifest_sha256"]=digest((args.output/"source-snapshot-manifest.json").read_bytes())
    for name in args.frameworks:
        identity={"adapter_sha256":digest((frozen_adapters/(name+".rs")).read_bytes()),"common_sha256":digest((frozen_adapters/"common.rs").read_bytes())}
        summary["frameworks"][name]=identity
        save(args.output/"summary.json",summary)
        try:
            if name!="taskloom":identity["source"]=fetch_source(name,args.source_root/name)
            else:
                identity["source"]={"commit":subprocess.check_output(["git","rev-parse","HEAD"],cwd=ROOT,text=True).strip(),"src":source_identity(snapshot/"src"),"cargo_sha256":digest((snapshot/"Cargo.toml").read_bytes()),"build_input":"source-snapshot"}
            build=args.source_root/"build"/name;build.mkdir(parents=True,exist_ok=True)
            (build/"Cargo.toml").write_text(manifest(name,args.source_root,snapshot,frozen_adapters),encoding="utf-8")
            if args.lock_root:(build/"Cargo.lock").write_bytes((args.lock_root/name/"Cargo.lock").read_bytes())
            command=["cargo","+"+args.toolchain,"build","--manifest-path",str(build/"Cargo.toml"),"--target-dir",str(target),"-j",str(args.jobs)]
            if args.lock_root:command.append("--locked")
            build_env={**os.environ,"CARGO_PROFILE_DEV_DEBUG":"0","CARGO_INCREMENTAL":"0"}
            if os.name=="nt":build_env["AWS_LC_SYS_NO_JITTER_ENTROPY"]="1"
            identity["build_environment"]={key:build_env[key] for key in ["CARGO_PROFILE_DEV_DEBUG","CARGO_INCREMENTAL","AWS_LC_SYS_NO_JITTER_ENTROPY"] if key in build_env}
            with (args.output/(name+"-build.log")).open("wb") as log:
                result=subprocess.run(command,cwd=ROOT,env=build_env,stdout=log,stderr=subprocess.STDOUT,timeout=900)
            if result.returncode:raise ValueError("native adapter build failed; inspect build log")
            if digest((frozen_adapters/(name+".rs")).read_bytes())!=identity["adapter_sha256"] or digest((frozen_adapters/"common.rs").read_bytes())!=identity["common_sha256"]:
                raise ValueError("adapter source changed during build")
            if name=="taskloom" and source_identity(snapshot/"src")!=identity["source"]["src"]:
                raise ValueError("Taskloom source changed during build")
            binary=target/"debug"/("bench-"+name+(".exe" if os.name=="nt" else ""))
            saved_build=args.output/"build-inputs"/name;saved_build.mkdir(parents=True,exist_ok=True)
            for filename in ["Cargo.toml","Cargo.lock"]:(saved_build/filename).write_bytes((build/filename).read_bytes())
            identity["binary_sha256"]=digest(binary.read_bytes());identity["cargo_lock_sha256"]=digest((build/"Cargo.lock").read_bytes());identity["build_status"]="passed"
            if not args.build_only:
                for case in tasks:
                    outcome=evaluate(binary,name,case,args.output/name/case["id"],model,live);summary["results"].append(outcome)
                    print(name,case["id"],"PASS" if outcome["passed"] else "FAIL",flush=True);save(args.output/"summary.json",summary)
        except (OSError,ValueError,subprocess.SubprocessError) as error:
            identity["build_status"]="failed";identity["failure_type"]=type(error).__name__
            print(name,"BUILD/SOURCE FAILED",flush=True)
        save(args.output/"summary.json",summary)
    expected=len(args.frameworks)*(0 if args.build_only else len(tasks))
    summary["passed"]=len(summary["results"])==expected and all(r["passed"] for r in summary["results"]) and all(f.get("build_status")=="passed" for f in summary["frameworks"].values())
    save(args.output/"summary.json",summary)
    return 0 if summary["passed"] else 1


if __name__=="__main__":raise SystemExit(main())
