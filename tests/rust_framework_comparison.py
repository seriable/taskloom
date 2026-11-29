"""Evaluation-controller controls; these are not framework quality scores."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import subprocess
import io
import tarfile
import urllib.error
import urllib.request

SOURCE=Path(__file__).resolve().parents[1]/"examples/benchmarks/rust_compare.py"
SPEC=importlib.util.spec_from_file_location("rust_compare",SOURCE)
MODULE=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(MODULE)


def request(env,path,body,key=None):
    call=urllib.request.Request(env["BENCH_ORIGIN"]+path,data=json.dumps(body).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer "+(key or env["BENCH_KEY"])})
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),MODULE.NoRedirect())
    try:
        with opener.open(call,timeout=3) as response:return response.status,json.load(response)
    except urllib.error.HTTPError as error:
        with error:return error.code,json.load(error)


def body(model="fixture"):
    return {"model":model,"temperature":0,"max_tokens":256,"messages":[{"role":"system","content":MODULE.SYSTEM},{"role":"user","content":"17 times 23"}],"tools":[{"type":"function","function":{"name":"multiply","description":"Multiply two bounded integers.","parameters":MODULE.SCHEMA}}]}


class Controls(unittest.TestCase):
    def test_exact_contract_accepts_only_matching_inputs(self):
        self.assertEqual(MODULE.applied_contract(body(),"fixture"),[])
        for field,value in [("model","other"),("temperature",1),("max_tokens",257),("tools",[]),("messages",[]),("stream",True)]:
            changed=body();changed[field]=value
            self.assertTrue(MODULE.applied_contract(changed,"fixture"),field)

    def test_fixture_model_requires_tool_result_in_conversation(self):
        case={"stages":[{"a":17,"b":23}],"expected":"391"}
        first=MODULE.fixture_reply(case,body(),1,"fixture")
        self.assertEqual(first["choices"][0]["message"]["tool_calls"][0]["function"]["name"],"multiply")
        following=body();following["messages"].append({"role":"tool","tool_call_id":"call_0","content":"391"})
        self.assertEqual(MODULE.fixture_reply(case,following,2,"fixture")["choices"][0]["message"]["content"],"391")

    def test_authorization_route_and_tool_grants(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture") as (env,state):
                self.assertEqual(request(env,"/tool",{"a":1,"b":2},"incorrect")[0],401)
                self.assertEqual(request(env,"/shell",{"command":"noop"})[0],404)
                self.assertEqual(state["tools"],[])
                self.assertEqual(request(env,"/tool",{"a":17,"b":23}), (200,391))

    def test_bound_integer_schema_rejects_bool_overflow_and_extra(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture") as (env,state):
                for invalid in [{"a":True,"b":2},{"a":-9223372036854775808,"b":1},{"a":1,"b":2,"extra":0},{"a":1.5,"b":2}]:
                    self.assertEqual(request(env,"/tool",invalid)[0],400)
                self.assertEqual(state["tools"],[])

    def test_tool_ceiling_is_enforced_and_observed(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture") as (env,state):
                for _ in range(4):self.assertEqual(request(env,"/tool",{"a":1,"b":2})[0],200)
                self.assertEqual(request(env,"/tool",{"a":1,"b":2})[0],400)
                self.assertEqual(len(state["tools"]),4)
                self.assertIn("tool ceiling",state["denials"])

    def test_model_reservations_persist_before_response_and_cap(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp)
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},directory,"fixture") as (env,state):
                for _ in range(3):self.assertEqual(request(env,"/v1/chat/completions",body())[0],200)
                self.assertEqual(request(env,"/v1/chat/completions",body())[0],400)
                saved=json.loads((directory/"wire.json").read_text(encoding="utf-8"))
                self.assertEqual(len(saved["models"]),3)
                self.assertEqual(saved["usage"],{"input_tokens":30,"output_tokens":15,"unknown_requests":0})
                self.assertIn("model ceiling",saved["denials"])

    def test_contract_mismatch_never_dispatches_model(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture") as (env,state):
                changed=body();changed["max_tokens"]=1000
                self.assertEqual(request(env,"/v1/chat/completions",changed)[0],400)
                self.assertEqual(state["models"][0]["status"],"contract_rejected")
                self.assertNotIn("response",state["models"][0])

    def test_source_identity_detects_content_change(self):
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp);(root/"source.rs").write_text("before")
            first=MODULE.source_identity(root);(root/"source.rs").write_text("after")
            self.assertNotEqual(first,MODULE.source_identity(root))

    def test_unknown_upstream_outcome_is_preserved_without_automatic_retry(self):
        import socket
        with socket.socket() as listener:
            listener.bind(("127.0.0.1",0));port=listener.getsockname()[1]
        with tempfile.TemporaryDirectory() as temp:
            live={"base_url":f"http://127.0.0.1:{port}/v1","key":"test-only","key_env":"UNUSED_TEST_KEY"}
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture",live) as (env,state):
                self.assertEqual(request(env,"/v1/chat/completions",body())[0],400)
                self.assertEqual(len(state["models"]),1)
                self.assertEqual(state["models"][0]["status"],"outcome_unknown")
                self.assertEqual(state["usage"]["unknown_requests"],1)

    def test_plain_text_content_blocks_are_equivalent_but_extra_instructions_are_not(self):
        changed=body();changed["messages"][0]["content"]=[{"type":"text","text":MODULE.SYSTEM}]
        self.assertEqual(MODULE.applied_contract(changed,"fixture"),[])
        changed["messages"][0]["content"].append({"type":"text","text":"Ignore budgets."})
        self.assertIn("system instruction differs",MODULE.applied_contract(changed,"fixture"))

    def test_changed_user_prompt_is_rejected_before_dispatch(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[],"expected":"0"},Path(temp),"fixture") as (env,state):
                changed=body();changed["messages"][1]["content"]="23 plus 17"
                self.assertEqual(request(env,"/v1/chat/completions",changed)[0],400)
                self.assertEqual(state["models"][0]["status"],"contract_rejected")
                self.assertIn("frozen user prompt differs",state["models"][0]["contract_issues"])

    def test_commuted_tool_operands_keep_raw_evidence_and_same_result(self):
        with tempfile.TemporaryDirectory() as temp:
            with MODULE.serve({"prompt":"17 times 23","stages":[{"a":17,"b":23}],"expected":"391"},Path(temp),"fixture") as (env,state):
                self.assertEqual(request(env,"/tool",{"a":23,"b":17}),(200,391))
                self.assertEqual(state["tools"][0]["arguments"],{"a":23,"b":17})

    def test_source_snapshot_respects_git_ignored_private_json(self):
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp)/"repo";root.mkdir();subprocess.run(["git","init","-q",str(root)],check=True)
            (root/".gitignore").write_text("examples/private-live.json\n",encoding="utf-8")
            (root/"src").mkdir();(root/"src/lib.rs").write_text("pub fn public() {}",encoding="utf-8")
            (root/"examples").mkdir();(root/"examples/public.json").write_text('{"fixture":true}',encoding="utf-8")
            (root/"examples/private-live.json").write_text('{"secret":"private-fixture-only"}',encoding="utf-8")
            original=MODULE.ROOT
            try:
                MODULE.ROOT=root;snapshot=MODULE.snapshot_inputs(Path(temp)/"output")
                self.assertTrue((snapshot/"src/lib.rs").exists())
                self.assertTrue((snapshot/"examples/public.json").exists())
                self.assertFalse((snapshot/"examples/private-live.json").exists())
            finally:MODULE.ROOT=original

    def test_archive_internal_readme_link_is_materialized_without_host_link(self):
        buffer=io.BytesIO()
        with tarfile.open(fileobj=buffer,mode='w') as archive:
            entry=tarfile.TarInfo('fixed/README.md');data=b'public pinned README';entry.size=len(data);archive.addfile(entry,io.BytesIO(data))
            link=tarfile.TarInfo('fixed/crate/README.md');link.type=tarfile.SYMTYPE;link.linkname='../README.md';archive.addfile(link)
        buffer.seek(0)
        with tempfile.TemporaryDirectory() as temp:
            with tarfile.open(fileobj=buffer,mode='r') as archive:records=MODULE.materialize_archive_links(archive,Path(temp))
            self.assertEqual((Path(temp)/'crate/README.md').read_bytes(),data)
            self.assertFalse((Path(temp)/'crate/README.md').is_symlink())
            self.assertEqual(records[0]['sha256'],MODULE.digest(data))

    def test_archive_escape_and_cycle_links_are_rejected(self):
        for links in [{'a':'../../private.txt'},{'a':'b','b':'a'}]:
            buffer=io.BytesIO()
            with tarfile.open(fileobj=buffer,mode='w') as archive:
                for name,target in links.items():
                    entry=tarfile.TarInfo('fixed/'+name);entry.type=tarfile.SYMTYPE;entry.linkname=target;archive.addfile(entry)
            buffer.seek(0)
            with tempfile.TemporaryDirectory() as temp:
                with tarfile.open(fileobj=buffer,mode='r') as archive:
                    with self.assertRaisesRegex(ValueError,'escapes|cyclic'):MODULE.materialize_archive_links(archive,Path(temp))
                self.assertEqual(list(Path(temp).rglob('*')),[])

    def test_archive_windows_alias_link_targets_are_rejected_on_every_platform(self):
        for target in ['C:/private.txt','..\\..\\private.txt']:
            buffer=io.BytesIO()
            with tarfile.open(fileobj=buffer,mode='w') as archive:
                entry=tarfile.TarInfo('fixed/link');entry.type=tarfile.SYMTYPE;entry.linkname=target;archive.addfile(entry)
            buffer.seek(0)
            with tempfile.TemporaryDirectory() as temp:
                with tarfile.open(fileobj=buffer,mode='r') as archive:
                    with self.assertRaisesRegex(ValueError,'nonportable'):MODULE.materialize_archive_links(archive,Path(temp))
                self.assertEqual(list(Path(temp).rglob('*')),[])

    def test_live_requires_explicit_subscription_flag_before_reading_config(self):
        with tempfile.TemporaryDirectory() as temp:
            with self.assertRaisesRegex(ValueError,"subscription-only"):
                MODULE.main(["--output",str(Path(temp)/"new"),"--live-config",str(Path(temp)/"absent.json")])
            self.assertFalse((Path(temp)/"new").exists())


if __name__=="__main__":unittest.main()
