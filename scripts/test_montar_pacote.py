"""montar-pacote.py: o pacote que sai tem exatamente os arquivos do manifesto, com o sha certo."""
import hashlib
import importlib.machinery
import importlib.util
import json
import os
import re
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Nome com hífen: spec_from_file_location não acha loader por sufixo sem o SourceFileLoader.
_path = Path(__file__).with_name("montar-pacote.py")
spec = importlib.util.spec_from_file_location(
    "montar_pacote", _path, loader=importlib.machinery.SourceFileLoader("montar_pacote", str(_path)))
mp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mp)

REPO = Path(__file__).resolve().parents[1]


def _git(*args: str) -> str:
    return subprocess.run(["git", "-C", str(REPO), *args], check=True, capture_output=True, text=True).stdout.strip()


def _fake_bins(tmp: Path, os_name: str) -> Path:
    exe = ".exe" if os_name.startswith("windows") else ""
    d = tmp / f"bins-{os_name}"
    d.mkdir()
    # Nomes do artefato `server-<sistema>` do server.yml.
    for b in ("hangar-server", "hangar-cano"):
        p = d / f"{b}-{os_name}{exe}"
        p.write_bytes(f"bin {b}".encode())
        p.chmod(0o755)
    suffix = ".dll" if os_name.startswith("windows") else ".so"
    (d / f"hangar-auth-{os_name}{suffix}").write_bytes(b"auth-library-fixture")
    return d


class MontarPacoteTests(unittest.TestCase):
    def test_pacote_tem_exatamente_os_arquivos_do_manifesto(self):
        for os_name in ("linux-x86_64", "windows-x86_64"):
            with self.subTest(os_name=os_name), tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                out = tmp_path / "out"
                rc = mp.main(["--os", os_name, "--bin-dir", str(_fake_bins(tmp_path, os_name)),
                              "--out", str(out), "--channel", "latest"])
                self.assertEqual(rc, 0)

                version = (REPO / "VERSION").read_text().strip() + "." + _git("rev-list", "--count", "HEAD")
                self.assertRegex(version, r"^\d+\.\d+\.\d+\.\d+$")
                archive = out / f"hangar-{version}-{os_name}.tar.gz"
                self.assertTrue(archive.is_file())

                members = {}
                with tarfile.open(archive) as t:
                    for m in t.getmembers():
                        self.assertTrue(m.isreg(), f"{m.name}: só arquivo comum")
                        name = m.name.removeprefix("./")
                        self.assertFalse(name.startswith("/") or ".." in name.split("/") or "\\" in name)
                        members[name] = (t.extractfile(m).read(), m.mode)

                manifest = json.loads(members.pop("manifest.json")[0])
                self.assertEqual(manifest["files"], {n: hashlib.sha256(b).hexdigest() for n, (b, _) in members.items()})
                self.assertEqual(manifest["version"], version)
                self.assertEqual(manifest["os"], os_name)
                self.assertEqual(manifest["channel"], "latest")
                self.assertEqual(manifest["boot"], "direct")
                self.assertEqual(manifest["commit"], _git("rev-parse", "HEAD"))
                rust_protocol = re.search(r"^pub const INTERNAL_PROTOCOL: u32 = (\d+);",
                                          (REPO / "crates/hangar-server/src/lib.rs").read_text(), re.M).group(1)
                self.assertEqual(manifest["protocol"], int(rust_protocol))
                api = re.search(r"^pub const CLIENT_API: u32 = (\d+);",
                                (REPO / "crates/hangar-api/src/lib.rs").read_text(), re.M).group(1)
                self.assertEqual(manifest["api"], int(api))
                trees = _git("rev-parse", "HEAD:frontend", "HEAD:packages", "HEAD:messages", "HEAD:project.inlang",
                             "HEAD:package.json", "HEAD:package-lock.json") + "\n"
                self.assertEqual(manifest["dist_key"], hashlib.sha256(trees.encode()).hexdigest())

                exe = ".exe" if os_name.startswith("windows") else ""
                for b in ("hangar-server", "hangar-cano"):
                    data, mode = members[f"bin/{b}{exe}"]
                    self.assertEqual(data, f"bin {b}".encode())
                    self.assertTrue(mode & 0o111)
                auth_pair = json.loads(members["bin/hangar-server.auth.json"][0])
                self.assertEqual(auth_pair["abi"], 1)
                self.assertEqual(auth_pair["store_version"], 1)
                self.assertEqual(hashlib.sha256(members[f"bin/hangar-server{exe}"][0]).hexdigest(), auth_pair["server_sha256"])
                self.assertEqual(members["bin/" + auth_pair["library"]][0], b"auth-library-fixture")
                self.assertEqual(hashlib.sha256(members["bin/" + auth_pair["library"]][0]).hexdigest(), auth_pair["library_sha256"])

                for must in ("VERSION", "install.sh", "install.ps1", "scripts/windows-tasks.ps1", "scripts/windows-wrappers.ps1",
                             "resources/", "skills/", "plugins/hangar/",
                             "messages/pt.json", "docs/atualizacoes/README.md", "shell/preview_fmt.cjs",
                             "scripts/hangar-send", "scripts/hangar-preview",
                             "docs/tmux.conf.windows.example", "docs/tmux.conf.example",
                             "desktop-native/licenses/", "desktop-native/assets/fonts/LICENSES/"):
                    self.assertTrue(any(n == must or n.startswith(must.rstrip("/") + "/") for n in members), must)

                self.assertEqual(
                    {n for n in members if n.startswith("docs/") and not n.startswith(("docs/atualizacoes/", "docs/novidades/", "docs/manual/"))},
                    {"docs/tmux.conf.windows.example", "docs/tmux.conf.example"},
                )
                self.assertIn("docs/novidades/2026-10-26-historico-do-compositor.md", members)
                self.assertTrue(any(n.startswith("docs/manual/") and not n.endswith("README.md") for n in members))
                for name in members:
                    self.assertFalse(name.startswith(("crates/", "frontend/", "backend/", "python/", ".git")), name)
                    self.assertNotIn("node_modules", name)
                    self.assertNotIn("__pycache__", name)
                    self.assertFalse(re.search(r"(^|/)(test_[^/]*\.py|[^/]*\.test\.[a-z]+)$", name), name)
                for dev in ("scripts/verificar-local", "scripts/cargo-pinned", "scripts/test_montar_pacote.py",
                            "scripts/montar-pacote.py", "scripts/prova-parte4.py", "scripts/hooks/pre-push"):
                    self.assertNotIn(dev, members)

                entry = json.loads((out / f"package-entry-{os_name}.json").read_text())
                notes = entry.pop("notes")
                self.assertEqual(entry, {
                    "version": version, "asset": archive.name, "sha256": hashlib.sha256(archive.read_bytes()).hexdigest(),
                    "protocol": manifest["protocol"], "api": manifest["api"], "commit": manifest["commit"],
                    "dist_key": manifest["dist_key"],
                })
                warnings = {w["id"] for w in notes["warnings"]}
                self.assertIn("2026-10-24-pacote-por-versao", warnings)
                self.assertNotIn("2026-09-14-headless-cli-preview", warnings)
                self.assertIn("2026-10-26-historico-do-compositor", {n["id"] for n in notes["news"]})

    def test_toda_novidade_do_repo_chega_a_algum_sistema(self):
        files = {mp._stem(name) for name, _ in mp._note_files(REPO / "docs/novidades")}
        shown = {n["id"] for os_name in (*mp.OSES, "macos-aarch64") for n in mp.notes(REPO, os_name)["news"]}
        self.assertEqual(files, shown, sorted(files - shown))

    def test_notas_iguais_as_do_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            cases = json.loads((REPO / "crates/hangar-server/src/update_notes/fixtures.json").read_text(encoding="utf-8"))
            for pasta in ("atualizacoes", "novidades"):
                (tmp_path / "docs" / pasta).mkdir(parents=True)
                for name, text in cases[pasta].items():
                    (tmp_path / "docs" / pasta / name).write_bytes(text.encode())
            for os_name in ("linux-x86_64", "windows-x86_64"):
                self.assertEqual(mp.notes(tmp_path, os_name), cases["notes"][os_name], os_name)

    def test_manifesto_acima_do_teto_do_extrator_falha_no_build(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(mp, "MANIFEST_MAX", 1000):
            tmp_path = Path(tmp)
            out = tmp_path / "out"
            with self.assertRaisesRegex(SystemExit, "manifest.json"):
                mp.main(["--os", "linux-x86_64", "--bin-dir", str(_fake_bins(tmp_path, "linux-x86_64")),
                         "--out", str(out), "--channel", "latest"])
            self.assertEqual(list(out.glob("*.tar.gz")), [])

    def test_link_na_arvore_recusa(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            (tmp_path / "a").write_text("x")
            os.symlink("a", tmp_path / "b")
            with self.assertRaisesRegex(SystemExit, "b"):
                mp.file_shas(tmp_path)

    def test_caminho_que_o_extrator_recusa_falha_no_build(self):
        for bad in (b"a:b", b"a\\b", b"\xffnome"):
            with self.subTest(bad=bad), tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                (tmp_path / "ok").mkdir()
                (tmp_path / "ok/bom.txt").write_text("x")
                culpado = os.fsencode(tmp_path / "ok") + b"/" + bad
                with open(culpado, "wb") as f:
                    f.write(b"x")
                with self.assertRaises(SystemExit) as ctx:
                    mp.file_shas(tmp_path)
                self.assertIn(repr("ok/" + os.fsdecode(bad)), str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
