"""Local admission/ownership controls only. No Docker, Kubernetes or network."""
import contextlib
import copy
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SOURCE = Path(__file__).resolve().parents[1]/'examples/operations/kubernetes_local_accept.py'
SPEC = importlib.util.spec_from_file_location('kubernetes_local_accept', SOURCE)
M = importlib.util.module_from_spec(SPEC); SPEC.loader.exec_module(M)


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True); path.write_bytes(data)
    return hashlib.sha256(data).hexdigest()


def fixture(directory):
    root=directory/'source'; records=[]
    for name in ['Cargo.toml','Cargo.lock','src/lib.rs','deploy/entrypoint.sh','deploy/helm/taskloom/Chart.yaml']:
        path=root/name; value=write(path, name.encode())
        records.append({'path':name,'sha256':value})
    manifest=directory/'manifest.json'; manifest_sha=write(manifest,json.dumps({'source':{'commit':'a'*40},'files':records}).encode())
    binaries={}
    for name in ['taskloom','admin']:
        path=directory/name; elf=bytearray(20);elf[:6]=b'\x7fELF\x02\x01';elf[18:20]=b'\x3e\x00'
        value=write(path,bytes(elf)+name.encode());binaries[name]={'path':str(path),'sha256':value}
    source_files={r['path']:r['sha256'] for r in records if r['path'] in ['Cargo.toml','Cargo.lock'] or r['path'].startswith('src/')}
    witness={'status':'passed','binary':{'sha256':binaries['taskloom']['sha256']},'schema_version':3,'source_files':source_files,
             'source_sha256':hashlib.sha256(json.dumps(source_files,sort_keys=True,separators=(',',':')).encode()).hexdigest()}
    path=directory/'witness.json';binaries['cli_build_witness']={'path':str(path),'sha256':write(path,json.dumps(witness).encode())}
    tools={}
    for name,version in [('kind','v0.32.0'),('helm','v3.19.0'),('kubectl','v1.36.1')]:
        path=directory/(name+'.fixture');tools[name]={'path':str(path),'sha256':write(path,name.encode()),'version':version}
    images={name:{'reference':'cached-'+name+':local','id':'sha256:'+digit*64,'version':''} for name,digit in [('base','b'),('compiler','c'),('postgres','d'),('node','e')]}
    images['node'].update(reference='kindest/node@sha256:'+'f'*64,version='v1.36.1')
    images['postgres'].update(version='16.15')
    spec={'controller_sha256':M.sha(SOURCE),'tools':tools,'images':images,'binaries':binaries,
          'source':{'root':str(root),'manifest':str(manifest),'manifest_sha256':manifest_sha,'commit':'a'*40},'guard_paths':[]}
    return spec


def save_spec(directory, value):
    path=directory/'reviewed.json';digest=write(path,json.dumps(value).encode());return path,digest


class Admission(unittest.TestCase):
    def test_valid_reviewed_spec_is_pure(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);value=fixture(directory);path,pin=save_spec(directory,value)
            with patch.object(M.subprocess,'run') as run,patch.object(M.subprocess,'check_output') as output:
                admitted,_=M.load_spec(path,pin)
            self.assertEqual(admitted,value);run.assert_not_called();output.assert_not_called()

    def test_external_spec_and_controller_pins_are_required(self):
        for kind in ['spec','controller']:
            with self.subTest(kind=kind),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);value=fixture(directory)
                if kind=='controller':value['controller_sha256']='0'*64
                path,pin=save_spec(directory,value)
                with self.assertRaises(M.Refused):M.load_spec(path,'0'*64 if kind=='spec' else pin)

    def test_tag_only_node_and_tool_minor_drift_are_refused(self):
        for change in ['node_tag','minor','tool_bytes']:
            with self.subTest(change=change),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);value=fixture(directory)
                if change=='node_tag':value['images']['node']['reference']='kindest/node:latest'
                if change=='minor':value['tools']['kubectl']['version']='v1.34.0'
                if change=='tool_bytes':Path(value['tools']['kind']['path']).write_bytes(b'tampered')
                path,pin=save_spec(directory,value)
                with self.assertRaises(M.Refused):M.load_spec(path,pin)

    def test_changed_source_and_unlisted_chart_cannot_reach_tools(self):
        for change in ['source','extra_chart','escape']:
            with self.subTest(change=change),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);value=fixture(directory);root=Path(value['source']['root'])
                if change=='source':(root/'src/lib.rs').write_bytes(b'changed')
                if change=='extra_chart':write(root/'deploy/helm/taskloom/templates/unreviewed.yaml',b'{}')
                if change=='escape':
                    path=Path(value['source']['manifest']);manifest=json.loads(path.read_text());manifest['files'][0]['path']='../../outside'
                    value['source']['manifest_sha256']=write(path,json.dumps(manifest).encode())
                path,pin=save_spec(directory,value)
                with patch.object(M.subprocess,'run') as run, self.assertRaises(M.Refused):M.load_spec(path,pin)
                run.assert_not_called()

    def test_elf_and_same_program_alias_are_refused(self):
        for change in ['windows_exe','same_binary']:
            with self.subTest(change=change),tempfile.TemporaryDirectory() as temp:
                directory=Path(temp);value=fixture(directory)
                if change=='windows_exe':value['binaries']['admin']['sha256']=write(Path(value['binaries']['admin']['path']),b'MZfixture')
                else:value['binaries']['admin']=copy.deepcopy(value['binaries']['taskloom'])
                path,pin=save_spec(directory,value)
                with self.assertRaises(M.Refused):M.load_spec(path,pin)

    def test_existing_output_is_untouched(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);marker=directory/'original';marker.write_text('preserve')
            with contextlib.redirect_stdout(io.StringIO()):code=M.main(['--spec','unused','--spec-sha256','0'*64,'--out',str(directory)])
            self.assertEqual(code,1);self.assertEqual(marker.read_text(),'preserve');self.assertFalse((directory/'summary.json').exists())

    def test_bad_pin_keeps_not_run_and_never_echoes_private_value(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);value=fixture(directory);path,pin=save_spec(directory,value);out=directory/'new'
            private='sk-private-fixture-value-not-a-hash'
            with contextlib.redirect_stdout(io.StringIO()),patch.object(M.subprocess,'run') as run:
                code=M.main(['--spec',str(path),'--spec-sha256',private,'--out',str(out)])
            text=(out/'summary.json').read_text();report=json.loads(text)
            self.assertEqual(code,1);run.assert_not_called();self.assertNotIn(private,text)
            self.assertEqual(sum(v['status']=='not_run' for v in report['stages'].values()),9)

    def test_remote_docker_refusal_does_not_call_cleanup_tools(self):
        with tempfile.TemporaryDirectory() as temp:
            directory=Path(temp);value=fixture(directory);out=directory/'run';out.mkdir()
            manifest=json.loads(Path(value['source']['manifest']).read_text());campaign=M.Campaign(out,value,manifest)
            with patch.dict(os.environ,{'DOCKER_HOST':'ssh://unreviewed-host'}),patch.object(M.subprocess,'run') as run:
                code=campaign.run()
            self.assertEqual(code,1);run.assert_not_called()

    def test_owner_set_label_and_image_are_exact(self):
        old=[{'id':'a'*64,'cluster':'owned','image_id':'sha256:'+'b'*64}]
        M.verify_owned_nodes(old,copy.deepcopy(old),'owned')
        for changed in [[],old+[{'id':'c'*64,'cluster':'owned','image_id':'sha256:'+'b'*64}],
                        [{**old[0],'cluster':'other'}],[{**old[0],'image_id':'sha256:'+'c'*64}]]:
            with self.subTest(changed=changed),self.assertRaises(M.Refused):M.verify_owned_nodes(old,changed,'owned')

    def test_embedded_program_is_readable_and_has_no_private_fixed_paths(self):
        compile(M.APPLICATION_PROGRAM,'application-runner.py','exec')
        self.assertNotIn('D:',M.APPLICATION_PROGRAM);self.assertNotIn('c333a422',M.APPLICATION_PROGRAM)
        self.assertNotIn('import yaml',M.APPLICATION_PROGRAM)
        self.assertIn('127.0.0.1',M.FIXTURE_SOURCE)


if __name__=='__main__':unittest.main()
