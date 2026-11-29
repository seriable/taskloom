"""Verify a pinned source bundle, install into a new directory, and exercise it.

Python 3.11+. No Git checkout, signing, registry publication or cloud model is
used. The explicit manifest hash is the trust input, not a hash from the bundle.
Builds are --locked/--offline with an installed Rust toolchain and a selected
Cargo cache. An isolated HOME and allowlisted environment prevent ambient model
configuration. This is not an OS sandbox for trusted source/build scripts.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import threading
import time
import tomllib

_SPEC = importlib.util.spec_from_file_location("taskloom_install_release_rules", Path(__file__).with_name("source_release.py"))
release = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(release)
Rejected = release.Rejected
MAX_BINARY = 256 * 1024 * 1024
MAX_COMMAND_OUTPUT = 4 * 1024 * 1024
TEMPLATES = ("business", "research", "knowledge", "approval")


def require(condition, message):
    if not condition:
        release.reject(message)


def portable_path(name):
    if not isinstance(name, str) or not release.source_path(name):
        return False
    for part in name.split("/"):
        if part.endswith((".", " ")) or any(c in part for c in '<>"|?*'):
            return False
        base = part.split(".", 1)[0].casefold()
        if base in {"con", "prn", "aux", "nul", "conin$", "conout$"} or re.fullmatch(r"(?:com|lpt)[1-9]", base):
            return False
    return True


def validate_paths(files):
    seen, directories = set(), {}
    for entry in files:
        require(isinstance(entry, dict) and set(entry) == {"path", "mode", "bytes", "sha256"}, "exact source-file manifest fields required")
        name = entry["path"]
        require(portable_path(name), "source path is unsafe or not portable")
        folded = name.casefold()
        require(folded not in seen, "duplicate or case-folded source path")
        seen.add(folded)
        require(entry["mode"] in ("100644", "100755") and type(entry["bytes"]) is int and 0 <= entry["bytes"] <= release.MAX_ARTIFACT
                and isinstance(entry["sha256"], str) and re.fullmatch("[0-9a-f]{64}", entry["sha256"]), "invalid source-file mode, size or hash")
        parts = name.split("/")
        for count in range(1, len(parts)):
            directory = "/".join(parts[:count])
            key = directory.casefold()
            require(key not in directories or directories[key] == directory, "case-aliased source directory")
            directories[key] = directory
    require(not seen.intersection(directories), "source file/directory prefix collision")
    require([f["path"] for f in files] == sorted(f["path"] for f in files), "source manifest paths must use canonical order")


def git_tree(files, algorithm):
    """Rebuild the Git tree from raw bytes/modes without executing Git/hooks."""
    def object_id(kind, data):
        return hashlib.new(algorithm, kind + b" " + str(len(data)).encode("ascii") + b"\0" + data).digest()
    tree = {}
    for entry in files:
        parts = entry["path"].split("/")
        parent = tree
        for part in parts[:-1]:
            parent = parent.setdefault(part, {})
        parent[parts[-1]] = (entry["mode"].encode("ascii"), object_id(b"blob", entry["data"]))
    def encode(node):
        rows = []
        for name, value in node.items():
            raw = name.encode("utf-8")
            if isinstance(value, dict):
                rows.append((raw + b"/", b"40000 " + raw + b"\0" + object_id(b"tree", encode(value))))
            else:
                mode, digest = value
                rows.append((raw + b"\0", mode + b" " + raw + b"\0" + digest))
        return b"".join(value for _, value in sorted(rows))
    return object_id(b"tree", encode(tree)).hex()


def no_links(path, must_exist=False):
    """Check every observed ancestor, including Windows junction/reparse points."""
    require(path.is_absolute() and ".." not in path.parts, "explicit normalized absolute filesystem path required")
    for ancestor in reversed((path, *path.parents)):
        try:
            info = ancestor.lstat()
        except FileNotFoundError:
            if ancestor == path and must_exist:
                release.reject("explicit filesystem input is unavailable")
            continue
        require(not stat.S_ISLNK(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400), "symlink or reparse-point filesystem input/output rejected")
    return path


def verified_bundle(bundle, manifest_sha256):
    require(isinstance(manifest_sha256, str) and re.fullmatch("[0-9a-f]{64}", manifest_sha256), "explicit exact manifest SHA-256 required")
    bundle = no_links(Path(bundle), True)
    require(bundle.is_dir(), "explicit bundle directory required")
    encoded = release.regular_bytes(bundle / release.MANIFEST, release.MAX_META)
    require(release.sha(encoded) == manifest_sha256, "trusted manifest SHA-256 differs")
    document = release.json_input(encoded)
    require(isinstance(document, dict) and set(document) == {"format", "source", "package", "artifact", "files", "claims"}
            and release.canonical(document) == encoded, "exact canonical source manifest required")
    source = document["source"]
    require(isinstance(source, dict) and set(source) == {"commit", "tree", "clean"} and source["clean"] is True
            and all(isinstance(source[key], str) and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", source[key]) for key in ("commit", "tree"))
            and len(source["commit"]) == len(source["tree"]), "invalid pinned Git source identity")
    declared_files = document["files"]
    require(isinstance(declared_files, list) and 1 <= len(declared_files) <= release.MAX_FILES, "source manifest file count rejected")
    validate_paths(declared_files)
    artifact = release.regular_bytes(bundle / release.ARTIFACT, release.MAX_ARTIFACT)
    require(release.regular_bytes(bundle / release.CHECKSUM, 256) == f"{release.sha(artifact)}  {release.ARTIFACT}\n".encode("ascii"), "exact artifact checksum file differs")
    try:
        with gzip.GzipFile(fileobj=io.BytesIO(artifact), mode="rb") as stream:
            raw_tar = stream.read(release.MAX_TAR + 1)
    except (OSError, ValueError, EOFError):
        release.reject("bounded source gzip rejected")
    require(len(raw_tar) <= release.MAX_TAR, "source gzip expansion exceeds bound")
    files, timestamp, total = [], None, 0
    try:
        with tarfile.open(fileobj=io.BytesIO(raw_tar), mode="r:") as archive:
            for entry in declared_files:
                info = archive.next()
                require(info is not None and info.name == "source/" + entry["path"] and info.isreg() and not info.issym() and not info.islnk()
                        and not getattr(info, "sparse", None) and not info.linkname, "archive entry is missing, linked, sparse or differs from the manifest")
                require(info.size == entry["bytes"] and info.mode == (0o755 if entry["mode"] == "100755" else 0o644)
                        and info.uid == info.gid == 0 and info.uname == info.gname == "" and type(info.mtime) is int and 0 <= info.mtime <= 0xffffffff,
                        "source tar size, ownership, mode or timestamp differs")
                timestamp = info.mtime if timestamp is None else timestamp
                require(info.mtime == timestamp, "source tar timestamps differ")
                stream = archive.extractfile(info)  # Reads bytes only; never extract()/extractall().
                data = stream.read(entry["bytes"] + 1)
                require(len(data) == entry["bytes"] and release.sha(data) == entry["sha256"], "archive source bytes differ from the manifest")
                total += len(data)
                require(total <= release.MAX_SOURCE, "aggregate source bytes exceed bound")
                files.append({**entry, "data": data})
            require(archive.next() is None, "archive has unlisted source entries")
    except (tarfile.TarError, OSError, ValueError, OverflowError) as failure:
        if isinstance(failure, Rejected):
            raise
        release.reject("source tar structure rejected")
    require(release.source_tar(files, timestamp) == raw_tar and release.compressed(raw_tar) == artifact, "source archive is not the exact canonical release tar/gzip")
    package_bytes = next((f["data"] for f in files if f["path"] == "Cargo.toml"), None)
    lock_bytes = next((f["data"] for f in files if f["path"] == "Cargo.lock"), None)
    require(package_bytes is not None and lock_bytes is not None, "source Cargo.toml and Cargo.lock required")
    try:
        cargo = tomllib.loads(package_bytes.decode("utf-8"))
        package = cargo["package"]
        lock = tomllib.loads(lock_bytes.decode("utf-8"))
        require(package["name"] == "taskloom" and package["rust-version"] == "1.86" and cargo["features"]["default"] == []
                and isinstance(package["version"], str) and re.fullmatch(r"[0-9A-Za-z.+-]{1,64}", package["version"])
                and type(lock["version"]) is int and lock["version"] in (3, 4), "unsupported Taskloom source or lock profile")
    except (UnicodeError, KeyError, TypeError, tomllib.TOMLDecodeError):
        release.reject("source Cargo metadata/lock rejected")
    require(git_tree(files, "sha1" if len(source["tree"]) == 40 else "sha256") == source["tree"], "actual source bytes/modes differ from the declared Git tree")
    expected = release.manifest(source, files, package, artifact, raw_tar)
    require(expected == document, "manifest differs from the actual package/artifact/source contract")
    return {"manifest": document, "manifest_sha256": manifest_sha256, "files": files, "lock_sha256": release.sha(lock_bytes)}


def extract_verified(verified, destination):
    validate_paths([{key: entry[key] for key in ("path","mode","bytes","sha256")} for entry in verified["files"]])
    require(all(type(entry["data"]) is bytes and len(entry["data"]) == entry["bytes"] and release.sha(entry["data"]) == entry["sha256"] for entry in verified["files"]), "verified extraction bytes changed before create")
    destination = no_links(Path(destination))
    require(destination.parent.is_dir() and not os.path.lexists(destination), "destination must be new with an existing protected parent")
    try:
        destination.mkdir(mode=0o700)
        source = destination / "source"
        source.mkdir(mode=0o700)
        for entry in verified["files"]:
            path = source.joinpath(*entry["path"].split("/"))
            no_links(path)
            path.parent.mkdir(parents=True, exist_ok=True)
            no_links(path)
            release.write_new(path, entry["data"])
            if os.name != "nt":
                path.chmod(0o755 if entry["mode"] == "100755" else 0o644)
        return source
    except OSError:
        release.reject("create-only verified extraction failed; partial new destination retained")


_SYSTEM_ENV = {"PATH", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "PATHEXT", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE",
               "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMW6432", "COMMONPROGRAMFILES", "COMMONPROGRAMFILES(X86)",
               "INCLUDE", "LIB", "LIBPATH", "VCINSTALLDIR", "VCTOOLSINSTALLDIR", "VSINSTALLDIR", "VISUALSTUDIOVERSION",
               "WINDOWSSDKDIR", "WINDOWSSDKVERSION", "UNIVERSALCRTSDKDIR", "UCRTVERSION", "VSCMD_ARG_HOST_ARCH", "VSCMD_ARG_TGT_ARCH"}


def clean_environment(original, home, temporary, cargo_home, rustup_home, target, toolchain):
    environment = {key: value for key, value in original.items() if key.upper() in _SYSTEM_ENV}
    environment.update(HOME=str(home), USERPROFILE=str(home), APPDATA=str(home / "AppData/Roaming"), LOCALAPPDATA=str(home / "AppData/Local"),
                       XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"), XDG_DATA_HOME=str(home / ".local/share"),
                       TEMP=str(temporary), TMP=str(temporary), TMPDIR=str(temporary), CARGO_HOME=str(cargo_home), RUSTUP_HOME=str(rustup_home),
                       RUSTUP_TOOLCHAIN=toolchain, CARGO_TARGET_DIR=str(target), CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0",
                       CARGO_BUILD_JOBS="2",
                       CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0", GIT_TERMINAL_PROMPT="0", PYTHONNOUSERSITE="1")
    return environment


class Commands:
    def __init__(self, root, environment, timeout):
        self.root, self.environment, self.timeout = root, environment, timeout
        self.records = []
        self.logs = root / "logs"
        self.logs.mkdir()

    @staticmethod
    def terminate(process):
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW, timeout=15, check=False)
        else:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    def run(self, argv, cwd, expected=0):
        argv = [str(value) for value in argv]
        started = time.monotonic()
        try:
            process = subprocess.Popen(argv, cwd=cwd, env=self.environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                       creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0, start_new_session=os.name != "nt")
        except OSError:
            release.reject("required explicitly installed tool or executable is unavailable")
        output = [bytearray(), bytearray()]
        failures = []
        def drain(stream, destination):
            try:
                while True:
                    chunk = stream.read(8192)
                    if not chunk:
                        break
                    if len(destination) + len(chunk) > MAX_COMMAND_OUTPUT:
                        failures.append("output_bound")
                        self.terminate(process)
                        break
                    destination.extend(chunk)
            except OSError:
                failures.append("output_read")
            finally:
                stream.close()
        readers = [threading.Thread(target=drain, args=(stream, output[index]), daemon=True) for index, stream in enumerate((process.stdout, process.stderr))]
        for reader in readers:
            reader.start()
        try:
            code = process.wait(timeout=self.timeout)
        except subprocess.TimeoutExpired:
            failures.append("timeout")
            self.terminate(process)
            code = process.wait(timeout=15)
        for reader in readers:
            reader.join(timeout=15)
        require(not any(reader.is_alive() for reader in readers), "command output reader did not terminate")
        number = len(self.records) + 1
        for index, name in enumerate(("stdout", "stderr")):
            release.write_new(self.logs / f"{number:03d}-{name}.log", bytes(output[index]))
        record = {"argv": argv, "cwd": str(cwd), "exit_code": code, "expected": expected, "elapsed_ms": int((time.monotonic() - started) * 1000),
                  "stdout_sha256": release.sha(output[0]), "stderr_sha256": release.sha(output[1]), "stdout_bytes": len(output[0]), "stderr_bytes": len(output[1]), "failures": failures}
        self.records.append(record)
        require(not failures and (code == expected if expected is not None else code != 0), f"clean-install command {number} failed; inspect its private local logs")
        return bytes(output[0])

    def json(self, argv, cwd):
        return release.json_input(self.run(argv, cwd))


def copy_binary(path, destination):
    no_links(path, True)
    data = release.regular_bytes(path, MAX_BINARY)
    require(len(data) > 0, "compiled binary is empty")
    release.write_new(destination, data)
    if os.name != "nt":
        destination.chmod(0o755)
    return {"path": str(destination), "bytes": len(data), "sha256": release.sha(data)}


def verify_extracted(verified, source):
    wanted = {f["path"]: f for f in verified["files"]}
    actual = set()
    for directory, dirs, files in os.walk(source, followlinks=False):
        for name in dirs:
            no_links(Path(directory) / name, True)
        for name in files:
            path = no_links(Path(directory) / name, True)
            relative = path.relative_to(source).as_posix()
            require(relative in wanted, "build/run introduced an unlisted source file")
            data = release.regular_bytes(path, release.MAX_ARTIFACT)
            require(release.sha(data) == wanted[relative]["sha256"] and len(data) == wanted[relative]["bytes"], "verified source changed during build/run")
            if os.name != "nt":
                require(bool(path.stat().st_mode & 0o111) == (wanted[relative]["mode"] == "100755"), "verified executable source mode changed")
            actual.add(relative)
    require(actual == set(wanted), "verified source files disappeared during build/run")


def exercise_template(commands, cli, cargo, source, work, target, template):
    project = work / template
    commands.run([cli, "new", project, "--template", template, "--taskloom-path", source], work)
    config = release.json_input(release.regular_bytes(project / "starter.json", release.MAX_META))
    require(config.get("mode") == "offline", "generated acceptance template must explicitly select offline mode")
    # New workspace metadata is first resolved from the verified source lock
    # seed offline; its resulting lock is then verified by a locked rebuild.
    commands.run([cargo, "build", "--offline"], project)
    lock = release.sha(release.regular_bytes(project / "Cargo.lock", release.MAX_META))
    commands.run([cargo, "build", "--locked", "--offline"], project)
    require(lock == release.sha(release.regular_bytes(project / "Cargo.lock", release.MAX_META)), "generated lock changed during locked rebuild")
    executable = template + (".exe" if os.name == "nt" else "")
    binary = copy_binary(target / "debug" / executable, project / ("installed-" + executable))
    def run(*args):
        return commands.json([binary["path"], *args], project)
    run("import", "handbook", "Handbook", "knowledge/handbook.md")
    require(bool(run("search", "approval").get("hits")), "generated knowledge search produced no evidence")
    started = run("start", "demo", "approval recovery")
    approved = template in ("approval", "business")
    requests = project / ".taskloom/requests"
    if approved:
        require(started.get("status") == "waiting_approval" and not requests.exists(), "write occurred before exact approval")
        ticket = started["pending_approval"]["request_id"]
        if template == "business":
            require(bool(started["pending_approval"]["call"]["arguments"]["report"]["citations"]), "business approval omitted its evidence report")
        commands.run([binary["path"], "approve", "demo", "wrong-ticket", "operator", "rejected admission control"], project, expected=None)
        require(run("inspect", "demo").get("status") == "waiting_approval", "wrong ticket changed approval state")
        run("approve", "demo", ticket, "clean-install-operator", "reviewed exact arguments and local destination")
        require(not requests.exists(), "recording approval dispatched a write")
        started = run("resume", "demo")
        files = list(requests.glob("*.json"))
        require(len(files) == 1, "business write count differs")
        before = release.regular_bytes(files[0], release.MAX_META)
        run("resume", "demo")
        require(list(requests.glob("*.json")) == files and release.regular_bytes(files[0], release.MAX_META) == before, "completed resume repeated or changed the effect")
        denied = run("start", "denied", "approval recovery")
        run("reject", "denied", denied["pending_approval"]["request_id"], "operator", "not authorized")
        commands.run([binary["path"], "resume", "denied"], project, expected=None)
        require(run("inspect", "denied")["report"]["stop_reason"] == "permission_denied" and len(list(requests.glob("*.json"))) == 1, "denied write escaped its permission boundary")
    require(started.get("stop_reason") == "completed", "generated offline task did not complete")
    if template != "approval":
        verified = run("verify", "demo")
        require(bool(verified.get("sources")), "generated report has no verified original sources")
        if template == "business":
            require(release.json_input(before)["report"] == verified["report"], "business output differs from the reviewed evidence report")
    state = run("inspect", "demo")
    trace = run("trace", "demo")
    require(state["report"]["stop_reason"] == "completed" and bool(trace.get("spans")), "generated task lost persistent diagnostics")
    (project / "starter.json").rename(project / "starter.saved.json")
    playback = run("replay", "demo")
    require(playback.get("model_dispatches") == playback.get("tool_dispatches") == 0 and playback["messages"] == state["report"]["messages"], "cold history replay dispatched or changed history")
    return {"passed": True, "offline_protocol_fixture": True, "binary": binary, "lock_sha256": lock, "separate_process_approval_resume": approved,
            "evidence_report_then_exact_approval_then_one_local_write": template == "business", "denial_and_wrong_ticket_controls": approved, "cold_history_replay": True}


def install(args):
    # No extraction, directory creation or child process before full admission.
    verified = verified_bundle(args.bundle, args.manifest_sha256)
    destination = no_links(args.destination)
    target = no_links(args.target_dir)
    require(not os.path.lexists(destination) and destination.parent.is_dir(), "destination must be a new directory")
    require(not target.is_relative_to(destination) and not destination.is_relative_to(target)
            and not target.is_relative_to(args.bundle) and not args.bundle.is_relative_to(target)
            and not destination.is_relative_to(args.bundle) and not args.bundle.is_relative_to(destination), "target, bundle and installation roots must be separate")
    require(1 <= len(args.templates) <= len(TEMPLATES) and len(set(args.templates)) == len(args.templates) and all(t in TEMPLATES for t in args.templates), "explicit supported unique template list required")
    require(re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", args.toolchain) and 30 <= args.command_timeout <= 3600, "installed toolchain or command timeout invalid")
    original = dict(os.environ)
    original_home = Path.home()
    cargo_home = no_links(args.cargo_home or Path(original.get("CARGO_HOME", original_home / ".cargo")), True)
    rustup_home = no_links(args.rustup_home or Path(original.get("RUSTUP_HOME", original_home / ".rustup")), True)
    require(cargo_home.is_dir() and rustup_home.is_dir(), "explicit Cargo cache and installed rustup home required")
    source = extract_verified(verified, destination)
    receipt = {"format": "taskloom-clean-source-install-v1", "status": "incomplete", "platform": sys.platform,
               "manifest_sha256": verified["manifest_sha256"], "source": verified["manifest"]["source"], "package": verified["manifest"]["package"],
               "artifact_sha256": verified["manifest"]["artifact"]["sha256"], "source_lock_sha256": verified["lock_sha256"], "commands": [], "templates": {},
               "offline": True, "os_network_sandbox": False, "trusted_source_execution": True,
               "validation_tools":{"clean_install_sha256":release.sha(release.regular_bytes(Path(__file__).absolute(),release.MAX_ARTIFACT)),"source_release_sha256":release.sha(release.regular_bytes(Path(__file__).with_name("source_release.py").absolute(),release.MAX_ARTIFACT))},
               "not_run": ["real cloud models or cloud identities", "real Kubernetes/IdP", "multi-host or multi-region acceptance", "maintainer signature/identity verification", "public registry or GitHub publication"]}
    commands = None
    try:
        home, temporary, work = destination / "home", destination / "temp", destination / "work"
        for folder in (home, temporary, work):
            folder.mkdir(mode=0o700)
        target.mkdir(parents=True, exist_ok=True)
        environment = clean_environment(original, home, temporary, cargo_home, rustup_home, target, args.toolchain)
        commands = Commands(destination, environment, args.command_timeout)
        cargo = Path(commands.run(["rustup", "which", "--toolchain", args.toolchain, "cargo"], work).decode("utf-8").strip())
        rustc = Path(commands.run(["rustup", "which", "--toolchain", args.toolchain, "rustc"], work).decode("utf-8").strip())
        no_links(cargo, True); no_links(rustc, True)
        environment["RUSTC"] = str(rustc)
        receipt["toolchain"] = {"selected": args.toolchain, "cargo": commands.run([cargo, "--version"], work).decode("utf-8").strip(),
                                "rustc": commands.run([rustc, "--version", "--verbose"], work).decode("utf-8").strip()}
        commands.run([cargo, "build", "--locked", "--offline", "--features", "app", "--bin", "taskloom"], source)
        runtime = work / "runtime"; runtime.mkdir()
        executable = "taskloom.exe" if os.name == "nt" else "taskloom"
        binary = copy_binary(target / "debug" / executable, runtime / executable)
        receipt["cli_binary"] = binary
        version = commands.run([binary["path"], "--version"], runtime).decode("utf-8").strip()
        require(version == "taskloom " + verified["manifest"]["package"]["version"], "installed CLI version differs from the pinned source package")
        config = runtime / "project.json"
        commands.run([binary["path"], "init", config], runtime)
        proposed = release.json_input(release.regular_bytes(config, release.MAX_META))
        require(proposed.get("provider") == {"type": "offline"} and proposed.get("database") is None and not proposed.get("mcp") and not proposed.get("mcp_stdio")
                and not proposed.get("skills") and not proposed.get("skill_registry") and not proposed.get("observability") and not proposed.get("sandbox") and not proposed.get("memory")
                and not any(proposed.get("research", {}).values()) and proposed.get("retrieval", {}).get("mode") == "lexical"
                and proposed.get("retrieval", {}).get("embedding") is None and not proposed.get("retrieval", {}).get("qdrant") and not proposed.get("retrieval", {}).get("pgvector") and not proposed.get("retrieval", {}).get("http_rerank"), "initial configuration was not explicitly offline without remote services")
        commands.json([binary["path"], "config-check", config], runtime)
        document = runtime / "handbook.md"
        release.write_new(document, b"Approval recovery requires exact arguments and explicit resume.\n")
        # The App CLI's text import intentionally reports a plain revision
        # summary. Validate durable state separately instead of parsing it as JSON.
        commands.run([binary["path"], "--config", config, "import", "handbook", "Handbook", document], runtime)
        corpus = commands.json([binary["path"], "--config", config, "knowledge"], runtime)
        require(corpus["documents"]["handbook"]["text"] == document.read_text(encoding="utf-8"), "installed CLI import did not persist the exact source")
        commands.json([binary["path"], "--config", config, "run", "smoke", "approval recovery"], runtime)
        inspected = commands.json([binary["path"], "--config", config, "inspect", "smoke"], runtime)
        require(inspected["report"]["stop_reason"] == "completed", "installed CLI offline task failed")
        receipt["cli_smoke"] = {"init": True, "config_check": True, "run": True, "inspect": True, "separate_processes": True}
        for template in args.templates:
            receipt["templates"][template] = exercise_template(commands, binary["path"], cargo, source, work, target, template)
        verify_extracted(verified, source)
        receipt["verified_source_unchanged"] = True
        receipt["model_backend"] = "deterministic offline fixtures; no cloud model selected"
        receipt["status"] = "passed"
    except (Rejected, OSError, KeyError, ValueError, subprocess.SubprocessError):
        receipt["status"] = "failed"
        receipt["failure"] = "clean installation or offline acceptance failed; inspect private bounded command logs and retained new directory"
        raise
    finally:
        if commands is not None:
            receipt["commands"] = commands.records
        release.write_new(destination / "clean-install-receipt.json", release.canonical(receipt))
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--manifest-sha256", required=True)
    parser.add_argument("--destination", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, required=True)
    parser.add_argument("--cargo-home", type=Path)
    parser.add_argument("--rustup-home", type=Path)
    parser.add_argument("--toolchain", default="1.86.0")
    parser.add_argument("--templates", nargs="+", choices=TEMPLATES, default=["business"])
    parser.add_argument("--command-timeout", type=int, default=1800)
    args = parser.parse_args()
    try:
        result = install(args)
    except Rejected as failure:
        parser.exit(2, f"Clean installation rejected: {failure}\n")
    except (OSError, KeyError, ValueError, subprocess.SubprocessError):
        parser.exit(2, "Clean installation failed; inspect retained private receipt/logs\n")
    print(json.dumps({"status": result["status"], "manifest_sha256": result["manifest_sha256"], "source": result["source"],
                      "receipt": str(args.destination / "clean-install-receipt.json"), "platform": result["platform"],
                      "templates": list(result["templates"]), "offline": True}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
