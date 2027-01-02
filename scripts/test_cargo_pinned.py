"""Wrapper contra Cargo externo de ensaio e fixação do par de autenticação (sem compilar Rust)."""
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def _module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


FAKE_CARGO = r'''
import json, os, pathlib, subprocess, sys
root = pathlib.Path(os.environ["FAKE_REPO"])
initial = pathlib.Path(os.environ["FAKE_TARGET"])
if sys.argv[1] == "metadata":
    print(json.dumps({"target_directory": str(initial),"build_directory":str(initial),"workspace_root":str(root/"crates"),"packages":[{"name":name,"source":None} for name in ["hangar-auth","hangar-server"]]}))
    sys.exit(0)
target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", initial))
for index, arg in enumerate(sys.argv):
    if arg == "--target-dir":
        target = pathlib.Path(sys.argv[index + 1])
    elif arg.startswith("--target-dir="):
        target = pathlib.Path(arg.split("=", 1)[1])
mode = os.environ.get("FAKE_WRONG", "")
bucket = target / "debug"
bucket.mkdir(parents=True, exist_ok=True)
server = bucket / "hangar-server"
server.write_bytes(b"new-server-from-cargo")
server.chmod(0o755)
library = (target / "different-target" / "debug" if mode == "target" else bucket) / "deps/libhangar_auth.so"
library.parent.mkdir(parents=True, exist_ok=True)
library.write_bytes(b"new-library-from-cargo")
profile = {"opt_level": "0", "debuginfo": 2, "debug_assertions": True, "overflow_checks": True, "test": False}
manifest = root / "crates/hangar-auth/Cargo.toml"
if mode == "workspace":
    manifest = root.parent / "other-worktree/crates/hangar-auth/Cargo.toml"
auth_profile = {**profile, "opt_level": "3"} if mode == "profile" else profile
if mode != "missing":
    print(json.dumps({"reason": "compiler-artifact", "manifest_path": str(manifest),
        "package_id": "path+file://" + str(manifest.parent) + "#hangar-auth@0.1.0",
        "target": {"name": "hangar_auth", "crate_types": ["rlib", "cdylib"]},
        "profile": auth_profile, "filenames": [str(library)], "executable": None}), flush=True)
print(json.dumps({"reason": "compiler-artifact", "manifest_path": str(root / "crates/hangar-server/Cargo.toml"),
    "package_id": "path+file://" + str(root / "crates/hangar-server") + "#hangar-server@0.1.0",
    "target": {"name": "hangar-server", "crate_types": ["bin"]}, "profile": profile,
    "filenames": [str(server)], "executable": str(server)}), flush=True)
print("saída do teste de ensaio", flush=True)
if os.environ.get("FAKE_DEPENDENCY_LIBRARY"):
    # Com build-dir separado, a biblioteca que é só dependência não vai para o target.
    dependency = initial.parent / "build-dir/debug/build/hangar-auth/abc/out/libhangar_auth-abc.so"
    dependency.parent.mkdir(parents=True, exist_ok=True)
    dependency.write_bytes(b"dependency-library")
    print(json.dumps({"reason": "compiler-artifact", "manifest_path": str(root / "crates/hangar-auth/Cargo.toml"),
        "target": {"name": "hangar_auth", "crate_types": ["rlib", "cdylib"]},
        "profile": profile, "filenames": [str(dependency)], "executable": None}), flush=True)
if sys.argv[1] == "test" and "--no-run" not in sys.argv and os.environ.get("FAKE_TEST"):
    # Como o Cargo: o executável de teste roda pelo runner configurado, na pasta do pacote.
    runner = []
    for index, arg in enumerate(sys.argv[:-1]):
        if arg == "--config" and ".runner=" in sys.argv[index + 1]:
            runner = json.loads(sys.argv[index + 1].split("=", 1)[1])
    rest = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    if subprocess.call([*runner, os.environ["FAKE_TEST"], *rest], cwd=root / "crates/hangar-server", close_fds=False):
        sys.exit(101)
sys.exit(int(os.environ.get("FAKE_EXIT", "0")))
'''

# Executável de teste de ensaio: anota onde e com o que rodou e se a trava da máquina estava livre.
FAKE_TEST = r'''#!/usr/bin/env bash
printf '%s\n' "$PWD" "$@" > "$FAKE_TEST_LOG"
if flock -n "$HANGAR_BUILD_LOCK" true; then echo livre; else echo presa; fi >> "$FAKE_TEST_LOG"
if { : >&9; } 2>/dev/null; then echo herdada; else echo fechada; fi > "$FAKE_TEST_LOG.fd"
printf %s "${TMPDIR:-}" > "$FAKE_TEST_LOG.tmpdir"
[[ -z ${FAKE_TEST_HANG:-} ]] || exec tail -f /dev/null
exit "${FAKE_TEST_EXIT:-0}"
'''


def _published(server):
    return {path.relative_to(server.parent): path.read_bytes() for path in server.parent.rglob("*") if path.is_file()}


def _pair(server):
    manifest = json.loads(server.with_suffix(".auth.json").read_bytes())
    return server.parent / manifest["library"], manifest["library_sha256"]


def _attested_artifacts(root, source_target):
    bucket = source_target / "debug"
    bucket.mkdir(parents=True)
    server, library = bucket / "hangar-server", bucket / "libhangar_auth.so"
    server.write_bytes(b"new-server-from-cargo")
    server.chmod(0o755)
    library.write_bytes(b"new-library-from-cargo")
    profile = {"test": False}
    return [
        {"reason": "compiler-artifact", "manifest_path": str(root / "crates/hangar-server/Cargo.toml"),
         "target": {"name": "hangar-server"}, "executable": str(server), "profile": profile},
        {"reason": "compiler-artifact", "manifest_path": str(root / "crates/hangar-auth/Cargo.toml"),
         "target": {"name": "hangar_auth", "crate_types": ["cdylib"]}, "filenames": [str(library)], "profile": profile},
    ]


class SharedAuthPairTests(unittest.TestCase):
    def test_pair_uses_only_chosen_worktree_and_preserves_open_immutable_library(self):
        publish = _module("pin_auth_pair_test", ROOT / "scripts/pin-auth-pair.py").publish
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            first, second = tmp_path / "first", tmp_path / "second"
            for directory in (first, second):
                directory.mkdir()
                (directory / "hangar-server.exe").write_bytes(directory.name.encode())
                (directory / "hangar_auth.dll").write_bytes(("library-" + directory.name).encode())
                publish(directory / "hangar-server.exe", directory / "hangar_auth.dll")
            library, digest = _pair(first / "hangar-server.exe")
            self.assertEqual(library.parent.name, digest)
            self.assertTrue(library.is_relative_to(first))
            with library.open("rb") as old:
                (first / "hangar_auth.dll").write_bytes(b"new-library")
                (first / "hangar-server.exe").write_bytes(b"new-server")
                publish(first / "hangar-server.exe", first / "hangar_auth.dll")
                new_library, new_digest = _pair(first / "hangar-server.exe")
                self.assertNotEqual(new_digest, digest)
                self.assertNotEqual(new_library, library)
                self.assertEqual(old.read(), b"library-first")
                self.assertEqual(library.read_bytes(), b"library-first")
            self.assertTrue(_pair(second / "hangar-server.exe")[0].is_relative_to(second))


@unittest.skipUnless(sys.platform.startswith("linux"), "wrapper usa flock/ionice no Linux")
class CargoPinnedTests(unittest.TestCase):
    def _checkout(self, tmp_path):
        root = tmp_path / "checkout"
        scripts = root / "scripts"
        scripts.mkdir(parents=True)
        for name in ("cargo-pinned", "pin-auth-pair.py", "cargo-freshness.sh"):
            shutil.copyfile(ROOT / "scripts" / name, scripts / name)
        for name in ("hangar-auth", "hangar-server"):
            manifest = root / "crates" / name / "Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\n')
        tools = tmp_path / "tools"
        tools.mkdir()
        cargo = tools / "cargo"
        cargo.write_text(f"#!{sys.executable}\n" + FAKE_CARGO)
        cargo.chmod(0o755)
        git = tools / "git"
        git.write_text('#!/bin/sh\n[ "$1" = rev-parse ] && [ "$2" = --show-toplevel ] || exit 1\nprintf "%s\\n" "$FAKE_REPO"\n')
        git.chmod(0o755)
        pinned = root / "crates/target/debug"
        pinned.mkdir(parents=True)
        server, library = pinned / "hangar-server", pinned / "libhangar_auth.so"
        server.write_bytes(b"old-server")
        server.chmod(0o755)
        library.write_bytes(b"old-library")
        publisher = _module("pin_auth_for_wrapper", ROOT / "scripts/pin-auth-pair.py")
        publisher.publish(server, library)
        environment = {
            "PATH": str(tools) + os.pathsep + os.defpath,
            "HOME": str(tmp_path),
            "FAKE_REPO": str(root),
            "FAKE_TARGET": str(tmp_path / "shared-target"),
            "HANGAR_BUILD_LOCK": str(tmp_path / "build.lock"),
            "CARGO_BUILD_JOBS": "3",
        }
        return root, server, library, environment

    def _run(self, root, environment, *args):
        return subprocess.run(["bash", str(root / "scripts/cargo-pinned"), *args], cwd=root, env=environment,
                              capture_output=True, text=True, timeout=120)

    def _fake_test(self, tmp_path, environment):
        test = tmp_path / "tools" / "it-abc"
        test.write_text(FAKE_TEST)
        test.chmod(0o755)
        log = tmp_path / "test.log"
        # Target do próprio checkout: o executável de teste não é dividido com outra worktree.
        environment.update({"FAKE_TEST": str(test), "FAKE_TEST_LOG": str(log),
                            "FAKE_TARGET": str(tmp_path / "checkout/crates/target")})
        return log

    def test_shared_target_without_worktree_wrapper_keeps_tests_inside_the_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, _, _, environment = self._checkout(Path(tmp))
            log = self._fake_test(Path(tmp), environment)
            environment["FAKE_TARGET"] = str(Path(tmp) / "shared-target")
            result = self._run(root, environment, "test", "-p", "hangar-server")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(log.read_text().splitlines()[-1], "presa")
            # O processo que o teste deixa vivo não pode segurar a trava depois do script.
            self.assertEqual(Path(f"{log}.fd").read_text().strip(), "fechada")
            self.assertIn("dentro da trava", result.stderr)

    def test_test_executables_run_after_the_machine_lock_is_released(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, server, _, environment = self._checkout(Path(tmp))
            log = self._fake_test(Path(tmp), environment)
            result = self._run(root, environment, "test", "-p", "hangar-server", "--test", "it", "--", "--exact", "filtro")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(log.read_text().splitlines(),
                             [str(root / "crates/hangar-server"), "--exact", "filtro", "livre"])
            self.assertEqual(server.read_bytes(), b"new-server-from-cargo")

    def test_tests_leave_a_tmpfs_tmp_unless_tmpdir_is_set(self):
        for filesystem, own, expected in (
            ("tmpfs", {}, "/var/tmp"), ("btrfs", {}, ""), ("tmpfs", {"TMPDIR": "/tmp"}, "/tmp"),
        ):
            with self.subTest(filesystem=filesystem, own=own), tempfile.TemporaryDirectory() as tmp:
                root, _, _, environment = self._checkout(Path(tmp))
                log = self._fake_test(Path(tmp), environment)
                stat = Path(tmp) / "tools" / "stat"
                stat.write_text(f"#!/bin/sh\necho {filesystem}\n")
                stat.chmod(0o755)
                result = self._run(root, {**environment, **own}, "test", "-p", "hangar-server")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(Path(f"{log}.tmpdir").read_text(), expected)

    def test_auth_library_built_only_as_a_dependency_does_not_stop_the_tests(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, server, _, environment = self._checkout(Path(tmp))
            log = self._fake_test(Path(tmp), environment)
            result = self._run(root, {**environment, "FAKE_DEPENDENCY_LIBRARY": "1"}, "test", "-p", "hangar-server", "--lib")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue(log.exists(), "o executável de teste não rodou")
            self.assertEqual(_pair(server)[0].read_bytes(), b"new-library-from-cargo")

    def test_failing_test_executable_fails_the_command(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, _, _, environment = self._checkout(Path(tmp))
            self._fake_test(Path(tmp), environment)
            result = self._run(root, {**environment, "FAKE_TEST_EXIT": "101"}, "test", "-p", "hangar-server")
            self.assertEqual(result.returncode, 101, result.stdout + result.stderr)

    def test_test_executable_past_the_deadline_is_killed_and_named(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, _, _, environment = self._checkout(Path(tmp))
            self._fake_test(Path(tmp), environment)
            result = self._run(root, {**environment, "FAKE_TEST_HANG": "1", "HANGAR_TEST_TIMEOUT": "1s"}, "test", "-p", "hangar-server")
            self.assertEqual(result.returncode, 124, result.stdout + result.stderr)
            self.assertIn("it-abc", result.stderr)
            self.assertIn("HANGAR_TEST_TIMEOUT", result.stderr)

    def _agent(self, tmp_path):
        root, _, _, environment = self._checkout(tmp_path)
        (tmp_path / "tools" / "git").unlink()
        environment.update({"CP_SESSION_NAME": "agente", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"})
        git = lambda *args: subprocess.run(
            ["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
            cwd=root, env=environment, check=True, capture_output=True, text=True).stdout.strip()
        git("init", "-q", "-b", "tarefa")
        git("commit", "-q", "--allow-empty", "-m", "base")
        run = lambda *args, **extra: self._run(root, {**environment, **extra}, *args)
        return git, run

    def test_agent_checks_the_server_once_until_the_push(self):
        with tempfile.TemporaryDirectory() as tmp:
            git, run = self._agent(Path(tmp))
            check = ("check", "-p", "hangar-server")
            self.assertEqual(run(*check, FAKE_EXIT="101").returncode, 101)
            first = run(*check)
            self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
            git("commit", "-q", "--allow-empty", "-m", "ajuste")
            self.assertEqual(run(*check).returncode, 2)
            self.assertEqual(run("check").returncode, 2)
            self.assertEqual(run("check", "-p", "hangar-auth").returncode, 0)
            self.assertEqual(run(*check, HANGAR_CHECK_AUTORIZADO="pedido").returncode, 0)
            self.assertEqual(run(*check, CP_SESSION_NAME="").returncode, 0)
            git("update-ref", "refs/remotes/origin/tarefa", "HEAD")
            self.assertEqual(run(*check).returncode, 0)

    def test_agent_does_not_check_the_server_tests(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, run = self._agent(Path(tmp))
            for args in (("--tests",), ("--all-targets",), ("--profile", "test")):
                with self.subTest(args=args):
                    self.assertEqual(run("check", "-p", "hangar-server", *args).returncode, 2)
            self.assertEqual(run("check", "-p", "hangar-auth", "--tests").returncode, 0)

    def test_native_check_reserves_less_memory_per_job(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, _, _, environment = self._checkout(Path(tmp))
            del environment["CARGO_BUILD_JOBS"]
            meminfo = Path(tmp) / "meminfo"
            available = f"MemAvailable: {10 * 1024 * 1024} kB\n"
            nproc = Path(tmp) / "tools" / "nproc"
            nproc.write_text("#!/bin/sh\necho 8\n")
            nproc.chmod(0o755)
            native = ("--manifest-path", "../desktop-native/Cargo.toml")
            for args, memory, jobs in (
                (("check", *native), available, 4), (("check", f"{native[0]}={native[1]}"), available, 4),
                (("check", *native, "--tests"), available, 1), (("check", *native, "--bins"), available, 1),
                (("clippy", *native, "--all-targets"), available, 1), (("build", *native), available, 1),
                (("check", *native, "--profile", "test"), available, 1),
                (("build", "-p", "hangar-server"), available, 1), (("check", *native), "", 2),
            ):
                with self.subTest(args=args, memory=memory):
                    meminfo.write_text(memory)
                    result = self._run(root, {**environment, "HANGAR_MEMINFO": str(meminfo)}, *args)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIn(f"cargo-pinned: -j {jobs},", result.stderr)

    def test_a_build_already_in_a_scope_opens_no_other(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, _, _, environment = self._checkout(Path(tmp))
            log = Path(tmp) / "scopes"
            runner = Path(tmp) / "tools" / "systemd-run"
            runner.write_text('#!/usr/bin/env bash\necho "$*" >> "$FAKE_SCOPES"\n'
                              'while (( $# )); do case "$1" in --) shift; break ;; -p) shift 2 ;; -*) shift ;; *) break ;; esac; done\nexec "$@"\n')
            runner.chmod(0o755)
            meminfo = Path(tmp) / "meminfo"
            meminfo.write_text(f"MemAvailable: {40 * 1024 * 1024} kB\n")
            environment.update({"FAKE_SCOPES": str(log), "HANGAR_MEMINFO": str(meminfo)})
            for extra, opens in (({"HANGAR_BUILD_SCOPED": "1"}, False), ({}, True), ({"HANGAR_BUILD_SCOPED": ""}, True)):
                with self.subTest(extra=extra):
                    log.unlink(missing_ok=True)
                    result = self._run(root, {**environment, **extra}, "build", "-p", "hangar-server")
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual(log.exists(), opens)
                    self.assertIn("teto 38 GB" if opens else "escopo de memória de quem chamou", result.stderr)

    def test_the_largest_crates_queue_on_the_lock_the_caller_names(self):
        with tempfile.TemporaryDirectory() as tmp:
            rustc = Path(tmp) / "rustc"
            rustc.write_text('#!/usr/bin/env bash\nfor lock in "$OWN.server" "$MACHINE.server"; do\n'
                             '    flock -n "$lock" true && echo livre || echo presa\ndone\n')
            rustc.chmod(0o755)
            own, machine = (str(Path(tmp) / name) for name in ("own", "machine"))
            environment = {"PATH": os.defpath, "OWN": own, "MACHINE": machine, "HANGAR_BUILD_LOCK": own}
            for extra, expected in (({}, ["presa", "livre"]), ({"HANGAR_BUILD_SERVER_LOCK": machine + ".server"}, ["livre", "presa"])):
                with self.subTest(extra=extra):
                    result = subprocess.run(
                        ["bash", str(ROOT / "scripts/cargo-worktree-rustc"), str(rustc), "--crate-name", "hangar_server"],
                        env={**environment, **extra}, capture_output=True, text=True, timeout=120)
                    self.assertEqual(result.stdout.split(), expected, result.stderr)

    def test_switching_workspace_keeps_units_owned_by_a_worktree(self):
        with tempfile.TemporaryDirectory() as tmp:
            build = Path(tmp) / "build"
            owned, shared = (build / "debug/build/hangar-core" / unit for unit in ("0" * 16, "1" * 16))
            for unit in (owned, shared):
                (unit / "fingerprint").mkdir(parents=True)
            (owned / ".hangar-worktree").write_text("/outra/worktree")
            metadata = Path(tmp) / "metadata.json"
            metadata.write_text(json.dumps({
                "workspace_root": tmp, "target_directory": str(build),
                "packages": [{"name": "hangar-core", "source": None, "dependencies": []}]}))
            subprocess.run(["bash", str(ROOT / "scripts/cargo-freshness.sh"), str(metadata), str(build)],
                           check=True, capture_output=True, timeout=120)
            self.assertTrue((owned / "fingerprint").is_dir())
            self.assertFalse((shared / "fingerprint").exists())

    def test_failed_cargo_after_artifact_output_preserves_the_whole_pair(self):
        for target in ("shared", "local", "explicit-local"):
            with self.subTest(target=target), tempfile.TemporaryDirectory() as tmp:
                root, server, library, environment = self._checkout(Path(tmp))
                before = _published(server)
                args = ["build", "-p", "hangar-server"]
                if target == "local":
                    environment["FAKE_TARGET"] = str(root / "crates/target")
                elif target == "explicit-local":
                    args.extend(["--target-dir", str(root / "crates/target")])
                result = self._run(root, {**environment, "FAKE_EXIT": "37"}, *args)
                self.assertEqual(result.returncode, 37, result.stdout + result.stderr)
                self.assertIn("saída do teste de ensaio", result.stdout)
                self.assertEqual(_published(server), before)
                self.assertEqual(server.read_bytes(), b"old-server")
                self.assertEqual(library.read_bytes(), b"old-library")

    def test_successful_cargo_pairs_the_attested_cdylib_from_deps(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, server, _, environment = self._checkout(Path(tmp))
            result = self._run(root, environment, "test", "-p", "hangar-server")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            metadata = json.loads(server.with_suffix(".auth.json").read_bytes())
            digest = metadata["library_sha256"]
            self.assertEqual(server.read_bytes(), b"new-server-from-cargo")
            self.assertEqual((server.parent / metadata["library"]).read_bytes(), b"new-library-from-cargo")
            self.assertEqual(digest, hashlib.sha256(b"new-library-from-cargo").hexdigest())
            self.assertEqual(metadata["library"], f"auth/{digest}/libhangar_auth.so")
            self.assertIn("saída do teste de ensaio", result.stdout)
            self.assertEqual(metadata["server_sha256"], hashlib.sha256(server.read_bytes()).hexdigest())

    def test_unattested_library_never_reuses_another_pair_or_filesystem_candidate(self):
        for wrong in ("profile", "target", "workspace", "missing"):
            with self.subTest(wrong=wrong), tempfile.TemporaryDirectory() as tmp:
                root, server, _, environment = self._checkout(Path(tmp))
                before = _published(server)
                result = self._run(root, {**environment, "FAKE_WRONG": wrong, "FAKE_DEPENDENCY_LIBRARY": "1"}, "test", "-p", "hangar-server")
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(_published(server), before)

    def test_corrupt_immutable_library_preserves_the_whole_pair(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, server, _, environment = self._checkout(Path(tmp))
            digest = hashlib.sha256(b"new-library-from-cargo").hexdigest()
            immutable = server.parent / "auth" / digest / "libhangar_auth.so"
            immutable.parent.mkdir(parents=True)
            immutable.write_bytes(b"corrupt-immutable-library")
            before = _published(server)
            result = self._run(root, environment, "build", "-p", "hangar-server")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("auth_library_hash_mismatch", result.stderr)
            self.assertEqual(_published(server), before)

    def test_metadata_publication_failure_restores_the_whole_pair(self):
        for after_replace in (False, True):
            with self.subTest(after_replace=after_replace), tempfile.TemporaryDirectory() as tmp:
                root, server, _, environment = self._checkout(Path(tmp))
                source_target = Path(environment["FAKE_TARGET"])
                records = _attested_artifacts(root, source_target)
                publisher = _module("pin_auth_metadata_failure", ROOT / "scripts/pin-auth-pair.py")
                before = _published(server)
                replace, injected = publisher.os.replace, []

                def fail_metadata(source, destination):
                    if Path(destination) == server.with_suffix(".auth.json") and not injected:
                        injected.append(True)
                        self.assertEqual(server.read_bytes(), b"new-server-from-cargo")
                        if after_replace:
                            replace(source, destination)
                        raise OSError("metadata_publication_failed")
                    return replace(source, destination)

                with mock.patch.object(publisher.os, "replace", fail_metadata):
                    with self.assertRaisesRegex(OSError, "metadata_publication_failed"):
                        publisher.pin_artifacts(records, source_target, root / "crates/target", root / "crates")
                digest = hashlib.sha256(b"new-library-from-cargo").hexdigest()
                immutable = Path("auth") / digest / "libhangar_auth.so"
                self.assertEqual(_published(server), {**before, immutable: b"new-library-from-cargo"})

    def test_metadata_publication_and_rollback_failures_are_both_visible(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, server, _, environment = self._checkout(Path(tmp))
            source_target = Path(environment["FAKE_TARGET"])
            records = _attested_artifacts(root, source_target)
            publisher = _module("pin_auth_rollback_failure", ROOT / "scripts/pin-auth-pair.py")
            replace, injected = publisher.os.replace, []

            def fail_publication_and_rollback(source, destination):
                if Path(destination) == server.with_suffix(".auth.json") and not injected:
                    injected.append(True)
                    raise OSError("metadata_publication_failed")
                if injected and Path(destination) == server:
                    raise PermissionError("server_rollback_failed")
                return replace(source, destination)

            with mock.patch.object(publisher.os, "replace", fail_publication_and_rollback):
                with self.assertRaisesRegex(BaseExceptionGroup, "auth_pair_publication_and_rollback_failed") as failure:
                    publisher.pin_artifacts(records, source_target, root / "crates/target", root / "crates")
            original, rollback = failure.exception.exceptions
            self.assertIsInstance(original, OSError)
            self.assertEqual(str(original), "metadata_publication_failed")
            self.assertIsInstance(rollback, RuntimeError)
            self.assertEqual(str(rollback), f"auth_pair_rollback_failed: {server}")
            self.assertIsInstance(rollback.__cause__, PermissionError)
            self.assertEqual(str(rollback.__cause__), "server_rollback_failed")
            saved = list(server.parent.glob(".cargo-pinned-backup-*"))
            self.assertEqual(len(saved), 1)
            self.assertEqual(saved[0].read_bytes(), b"old-server")
            self.assertEqual(rollback.__notes__, [f"previous_artifact: {saved[0]}"])


if __name__ == "__main__":
    unittest.main()
