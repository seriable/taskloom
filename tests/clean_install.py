"""Pure bundle admission/extraction controls; never build or execute a release.

Temporary Git repositories contain inert explicit fixtures only. Real clean
Windows/Linux installation is a separate run against a frozen candidate bundle.
"""
import argparse
import copy
import gzip
import importlib.util
import io
import os
from pathlib import Path
import stat
import subprocess
import tarfile
import tempfile
import unittest
import builtins
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("taskloom_clean_install_fixture", ROOT / "examples/release/clean_install.py")
install = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(install)
release = install.release


class CleanInstallAdmission(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.git("init", "--quiet")
        self.git("config", "core.autocrlf", "false")
        self.git("config", "user.name", "Inert clean-install admission fixture")
        self.git("config", "user.email", "admission@example.invalid")
        (self.repo / "Cargo.toml").write_text('[package]\nname="taskloom"\nversion="0.0.0-test"\nedition="2021"\nrust-version="1.86"\n[features]\ndefault=[]\napp=[]\n', encoding="utf-8")
        (self.repo / "Cargo.lock").write_text('version = 4\n\n[[package]]\nname="taskloom"\nversion="0.0.0-test"\n', encoding="utf-8")
        (self.repo / "src/bin").mkdir(parents=True)
        (self.repo / "src/lib.rs").write_text("// Inert source fixture; never compiled.\n", encoding="utf-8")
        (self.repo / "src/bin/taskloom.rs").write_text("// Inert source fixture; never executed.\n", encoding="utf-8")
        (self.repo / "README.md").write_text("Not a release. 中文 admission fixture.\n", encoding="utf-8")
        self.git("add", ".")
        self.git("commit", "--quiet", "-m", "Inert fixture")
        self.bundle = self.root / "bundle"
        release.prepare(self.repo, self.bundle)
        self.original = {name: (self.bundle / name).read_bytes() for name in (release.MANIFEST, release.ARTIFACT, release.CHECKSUM)}
        self.pin = release.sha(self.original[release.MANIFEST])

    def tearDown(self):
        self.temp.cleanup()

    def git(self, *arguments):
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0")
        subprocess.run(["git", "-C", str(self.repo), *arguments], env=env, capture_output=True, check=True, timeout=30)

    def restore(self):
        for name, data in self.original.items():
            (self.bundle / name).write_bytes(data)

    def document(self):
        return release.json_input(self.original[release.MANIFEST])

    def set_document(self, document):
        data = release.canonical(document)
        (self.bundle / release.MANIFEST).write_bytes(data)
        return release.sha(data)

    def set_tar(self, raw, compressed=None):
        artifact = release.compressed(raw) if compressed is None else compressed
        document = self.document()
        document["artifact"].update(bytes=len(artifact), sha256=release.sha(artifact), uncompressed_tar_bytes=len(raw))
        (self.bundle / release.ARTIFACT).write_bytes(artifact)
        (self.bundle / release.CHECKSUM).write_bytes(f"{release.sha(artifact)}  {release.ARTIFACT}\n".encode("ascii"))
        return self.set_document(document)

    def test_exact_source_tree_canonical_archive_and_create_only_extraction(self):
        verified = install.verified_bundle(self.bundle, self.pin)
        self.assertEqual(verified["manifest"]["source"]["tree"], install.git_tree(verified["files"], "sha1"))
        with mock.patch.object(tarfile.TarFile, "extract", side_effect=AssertionError("unsafe extract used")), mock.patch.object(tarfile.TarFile, "extractall", side_effect=AssertionError("unsafe extractall used")):
            destination = self.root / "installed"
            source = install.extract_verified(verified, destination)
        self.assertEqual(source.joinpath("README.md").read_bytes(), (self.repo / "README.md").read_bytes())
        install.verify_extracted(verified, source)
        source.joinpath("README.md").write_text("changed", encoding="utf-8")
        with self.assertRaises(release.Rejected):
            install.verify_extracted(verified, source)

    def test_wrong_pin_rejects_before_any_output_or_child_process(self):
        args = argparse.Namespace(bundle=self.bundle, manifest_sha256="0" * 64, destination=self.root / "install", target_dir=self.root / "build",
                                  toolchain="1.86.0", command_timeout=60, templates=["business"], cargo_home=self.root, rustup_home=self.root)
        with mock.patch.object(subprocess, "Popen", side_effect=AssertionError("no child admitted")):
            with self.assertRaises(release.Rejected):
                install.install(args)
        self.assertFalse(args.destination.exists())
        self.assertFalse(args.target_dir.exists())

    def test_duplicate_noncanonical_manifest_checksum_and_git_tree_are_rejected(self):
        for kind in ("duplicate", "noncanonical", "checksum", "tree", "claims"):
            with self.subTest(kind=kind):
                self.restore()
                pin = self.pin
                if kind == "duplicate":
                    raw = self.original[release.MANIFEST].replace(b'{"artifact":', b'{"format":"duplicate","artifact":', 1)
                    (self.bundle / release.MANIFEST).write_bytes(raw)
                    pin = release.sha(raw)
                elif kind == "noncanonical":
                    raw = b" " + self.original[release.MANIFEST]
                    (self.bundle / release.MANIFEST).write_bytes(raw)
                    pin = release.sha(raw)
                elif kind == "checksum":
                    (self.bundle / release.CHECKSUM).write_bytes(b"untrusted checksum\n")
                else:
                    document = self.document()
                    if kind == "tree":
                        document["source"]["tree"] = "0" * 40
                    else:
                        document["claims"]["quality_or_test_attestation"] = True
                    pin = self.set_document(document)
                with self.assertRaises(release.Rejected):
                    install.verified_bundle(self.bundle, pin)

    def test_traversal_devices_case_aliases_and_prefix_collisions_fail(self):
        paths = ["../escaped", "/absolute", "C:/drive", "a\\b", "NUL.txt", "dir/COM1", "dir/AUX", "trailing.", "trailing ", "wild*card", "hidden:stream"]
        for name in paths:
            with self.subTest(path=name):
                self.restore()
                document = self.document()
                document["files"][0]["path"] = name
                document["files"].sort(key=lambda row: row["path"])
                with self.assertRaises(release.Rejected):
                    install.verified_bundle(self.bundle, self.set_document(document))
        for names in [("A", "a"), ("A/one", "a/two"), ("a", "a/child")]:
            with self.subTest(names=names):
                entries = [{"path": name, "mode": "100644", "bytes": 0, "sha256": release.sha(b"")} for name in sorted(names)]
                with self.assertRaises(release.Rejected):
                    install.validate_paths(entries)

    def test_symlinks_hardlinks_sparse_and_unlisted_entries_never_extract(self):
        verified = install.verified_bundle(self.bundle, self.pin)
        original_tar = gzip.decompress(self.original[release.ARTIFACT])
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.DIRTYPE):
            with self.subTest(kind=kind):
                out = io.BytesIO()
                with tarfile.open(fileobj=out, mode="w", format=tarfile.PAX_FORMAT) as archive:
                    for index, entry in enumerate(verified["files"]):
                        info = tarfile.TarInfo("source/" + entry["path"])
                        info.mode = 0o644
                        info.mtime = 1
                        if index == 0:
                            info.type = kind
                            info.linkname = "../../outside"
                            archive.addfile(info)
                        else:
                            info.size = entry["bytes"]
                            archive.addfile(info, io.BytesIO(entry["data"]))
                self.restore()
                pin = self.set_tar(out.getvalue())
                with self.assertRaises(release.Rejected):
                    install.verified_bundle(self.bundle, pin)
        self.restore()
        pin = self.set_tar(original_tar + b"unlisted trailing data")
        with self.assertRaises(release.Rejected):
            install.verified_bundle(self.bundle, pin)

    def test_noncanonical_gzip_and_bounded_expansion_are_rejected(self):
        raw = gzip.decompress(self.original[release.ARTIFACT])
        pin = self.set_tar(raw, gzip.compress(raw, mtime=1234))
        with self.assertRaises(release.Rejected):
            install.verified_bundle(self.bundle, pin)
        self.restore()
        with mock.patch.object(release, "MAX_TAR", 1024):
            with self.assertRaises(release.Rejected):
                install.verified_bundle(self.bundle, self.pin)

    def test_existing_destination_and_changed_verified_bytes_are_not_overwritten(self):
        verified = install.verified_bundle(self.bundle, self.pin)
        destination = self.root / "exists"
        destination.mkdir()
        sentinel = destination / "sentinel"
        sentinel.write_bytes(b"keep")
        with self.assertRaises(release.Rejected):
            install.extract_verified(verified, destination)
        self.assertEqual(sentinel.read_bytes(), b"keep")
        changed = copy.deepcopy(verified)
        changed["files"][0]["data"] += b"mutation"
        with self.assertRaises(release.Rejected):
            install.extract_verified(changed, self.root / "changed")
        self.assertFalse((self.root / "changed").exists())

    def test_parent_reparse_or_dotdot_is_rejected(self):
        path = self.bundle / release.MANIFEST
        original = Path.lstat
        def observed(candidate):
            result = original(candidate)
            if candidate == self.bundle:
                return argparse.Namespace(st_mode=stat.S_IFDIR, st_file_attributes=0x400)
            return result
        with mock.patch.object(Path, "lstat", observed):
            with self.assertRaises(release.Rejected):
                install.no_links(path, True)
        with self.assertRaises(release.Rejected):
            install.no_links(self.root / "unused/../aliased")

    def test_environment_is_allowlisted_and_no_provider_or_config_is_inherited(self):
        original = {"PATH": "reviewed-tool-path", "SystemRoot": "reviewed-system", "OPENAI_API_KEY": "private", "AWS_SESSION_TOKEN": "private",
                    "GOOGLE_APPLICATION_CREDENTIALS": "private", "AZURE_CLIENT_SECRET": "private", "TASKLOOM_CONFIG": "private", "HTTP_PROXY": "private",
                    "RUSTC_WRAPPER": "private", "CARGO_ENCODED_RUSTFLAGS": "private", "UNRECOGNIZED_MODEL_SECRET": "private", "HOME": "ambient-home",
                    "CARGO_BUILD_JOBS": "999"}
        env = install.clean_environment(original, self.root / "home", self.root / "tmp", self.root / "cargo", self.root / "rustup", self.root / "target", "1.86.0")
        self.assertEqual(env["PATH"], "reviewed-tool-path")
        self.assertFalse(any(value == "private" for value in env.values()))
        self.assertEqual(env["HOME"], str(self.root / "home"))
        self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
        self.assertEqual(env["CARGO_INCREMENTAL"], "0")
        self.assertEqual(env["CARGO_BUILD_JOBS"], "2")

    def test_standard_library_install_validation_without_cryptography_does_not_fake_sign(self):
        original = builtins.__import__
        def unavailable(name,*args,**kwargs):
            if name == "cryptography" or name.startswith("cryptography."):
                raise ImportError("explicit missing optional dependency fixture")
            return original(name,*args,**kwargs)
        spec = importlib.util.spec_from_file_location("taskloom_clean_install_no_crypto_fixture", ROOT / "examples/release/clean_install.py")
        module = importlib.util.module_from_spec(spec)
        with mock.patch.object(builtins,"__import__",unavailable):
            spec.loader.exec_module(module)
        self.assertIsNone(module.release.Ed25519PrivateKey)
        verified = module.verified_bundle(self.bundle,self.pin)
        self.assertEqual(verified["manifest_sha256"],self.pin)
        with self.assertRaises(module.release.Rejected):
            module.release.sign(self.repo,self.bundle,self.root/"no-private-key",self.root/"no-signature")
        with self.assertRaises(module.release.Rejected):
            module.release.verify(self.repo,self.bundle,self.root/"no-signature",self.root/"no-public-key")
        self.assertFalse((self.root/"no-signature").exists())


if __name__ == "__main__":
    unittest.main()
