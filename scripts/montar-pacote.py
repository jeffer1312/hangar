#!/usr/bin/env python3
"""Monta o pacote por versão de um sistema (plano docs/superpowers/plans/2026-10-24-pacote-por-versao.md).

    montar-pacote.py --os linux-x86_64|windows-x86_64 --bin-dir <binários> \
        --out <pasta> [--channel <canal>]

Sai em <out>: `hangar-<versao>-<os>.tar.gz` (manifest.json na raiz, todo outro arquivo nele com o sha256)
e `package-entry-<os>.json` (a entrada do sistema no `package-<canal>.json`). O formato é o que o
crates/hangar-package aceita: só arquivos comuns, caminhos relativos com `/`, nenhum link.
Precisa de `git`; roda no checkout do commit que vai ser empacotado.
"""
import argparse
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from fnmatch import fnmatch
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
MANIFEST = "manifest.json"
# Teto do extrator (MANIFEST_MAX em crates/hangar-package/src/lib.rs): acima dele o pacote não abre.
MANIFEST_MAX = 4 << 20
# Sistema → sufixo dos executáveis nativos.
OSES = {"linux-x86_64": "", "windows-x86_64": ".exe"}
# Os instaladores vão juntos: a instalação nova roda o do `current`, em modo pacote (sem git nem build).
TREES = ["resources", "scripts", "skills", "plugins", "shell", "messages",
         "docs/atualizacoes", "docs/novidades", "docs/manual", "docs/tmux.conf.windows.example", "docs/tmux.conf.example",
         "VERSION", "install.sh", "install.ps1",
         # O passo das licenças de terceiros copia daqui para o app nativo já instalado.
         "desktop-native/licenses", "desktop-native/assets/fonts/LICENSES"]
# Testes, provas, medições e ferramentas de quem desenvolve: rodam do checkout (modo desenvolvedor).
EXCLUDE = [
    "*__pycache__*", "*.pyc", "*node_modules*", "*/tests/*", "*/test_*", "*/test-*", "*.test.*",
    "scripts/hooks/*", "scripts/prova-*", "scripts/medir-*", "scripts/probe-*", "scripts/RODAR-TESTE*",
    "scripts/cargo-pinned", "scripts/cargo-worktree-*", "scripts/memory-scope", "scripts/podar-target",
    "scripts/verificar-*", "scripts/ci-gates.sh",
    "scripts/check-*", "scripts/checar-*", "scripts/conferir-*", "scripts/core-front-tests.mjs",
    "scripts/hook-*.mjs", "scripts/i18n-compile.mjs", "scripts/deploy.sh", "scripts/comparar-custos.py",
    "scripts/post-merge.hook", "scripts/install-hooks.sh", "scripts/third-party-notices.sh",
    "scripts/migrate-to-*", "scripts/montar-pacote.py",
]


def die(msg: str):
    raise SystemExit(f"montar-pacote: {msg}")


def run(cmd: list, **kw) -> subprocess.CompletedProcess:
    return subprocess.run([str(c) for c in cmd], check=True, **kw)


def git(*args: str) -> bytes:
    return run(["git", "-C", REPO, *args], capture_output=True).stdout


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def const(path: str, pattern: str) -> int:
    m = re.search(pattern, (REPO / path).read_text(encoding="utf-8"), re.M)
    if not m:
        die(f"{pattern!r} não encontrado em {path}")
    return int(m.group(1))


def wanted(rel: str) -> bool:
    if rel.startswith("shell/") and not rel.endswith(".cjs"):
        return False  # de shell/ só os módulos que o scripts/hangar-preview-jev.cjs importa
    return not any(fnmatch(rel, p) for p in EXCLUDE)


def copy_repo(root: Path):
    out = git("ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *TREES)
    for rel in sorted({r for r in out.decode().split("\0") if r}):
        src = REPO / rel
        if not wanted(rel):
            continue
        if src.is_symlink():
            die(f"{rel}: link no repositório; o pacote só leva arquivo comum")
        if not src.is_file():
            print(f"montar-pacote: aviso: {rel} está no índice e não no disco; fica fora", file=sys.stderr)
            continue
        dst = root / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)


def safe_relative(rel: str) -> bool:
    """A regra do `is_safe_relative` do crates/hangar-package, mais o nome em UTF-8 que ele exige."""
    try:
        rel.encode("utf-8")
    except UnicodeEncodeError:
        return False
    return ":" not in rel and "\\" not in rel and all(c not in ("", ".", "..") for c in rel.split("/"))


def file_shas(root: Path) -> dict[str, str]:
    files = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        for name in sorted(dirnames + filenames):
            p = Path(dirpath, name)
            rel = p.relative_to(root).as_posix()
            if p.is_symlink() or not (p.is_dir() or p.is_file()):
                die(f"{rel!r}: link ou arquivo especial; o pacote só leva arquivo comum")
            if not safe_relative(rel):
                die(f"{rel!r}: caminho que o extrator recusa (`:`, `\\`, nome vazio, `.`/`..` ou não UTF-8)")
            if p.is_file() and rel != MANIFEST:
                files[rel] = sha256(p)
    return files


def frontmatter(text: str) -> tuple[dict, str]:
    """O `frontmatter` do crates/hangar-docs: linhas como o `str::lines` do Rust."""
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    lines = [line.removesuffix("\r") for line in lines]
    if not lines or lines[0].strip() != "---" or "---" not in lines[1:]:
        return {}, text
    end = lines.index("---", 1)
    fields = {}
    for line in lines[1:end]:
        if line.strip() and not line.lstrip().startswith("#") and ":" in line:
            key, value = line.split(":", 1)
            fields[key.strip()] = value.strip()
    return fields, "\n".join(lines[end + 1:]).strip()


def _note_files(folder: Path) -> list[tuple[str, str]]:
    names = sorted(p.name for p in folder.glob("*.md") if p.is_file() and not p.name.upper().startswith("README"))
    return [(n, (folder / n).read_text(encoding="utf-8")) for n in names]


def _stem(name: str) -> str:
    while name.endswith(".md"):  # o `trim_end_matches(".md")` do Rust
        name = name[:-3]
    return name


SYSTEMS = {"linux", "windows", "macos"}


def _for_system(value: str, system: str):
    """O `for_system` do crates/hangar-docs: vazio = todos; nome desconhecido = None."""
    names = value.replace(",", " ").split()
    if not set(names) <= SYSTEMS:
        return None
    return not names or system in names


def _hosted_media(url: str) -> bool:
    """O `hosted_media` do crates/hangar-docs: arquivo no site do Hangar, sem caractere que confunda o host."""
    path = url.removeprefix("https://hangar.dev.br/")
    return path != url and path != "" and all(33 <= ord(c) <= 126 and c not in "@\\\"'<>" for c in path)


def _clock(text: str) -> bool:
    parts = text.split(":")
    return 2 <= len(parts) <= 3 and all(p.isascii() and p.isdigit() and len(p) <= 2 and (i == 0 or len(p) == 2)
                                        for i, p in enumerate(parts))


def _video(f: dict):
    """O `video` do crates/hangar-docs: os quatro campos juntos, arquivos no site do Hangar; senão nenhum."""
    url, preview, poster, duration = (f.get(k) or "" for k in ("video", "previa", "capa", "duracao"))
    if not (all(_hosted_media(u) for u in (url, preview, poster)) and _clock(duration)):
        return None
    return {"url": url, "preview": preview, "poster": poster, "duration": duration}


def _app(f: dict):
    """O `app` do crates/hangar-docs: nível de 1 a 99; ausente é 0, outro valor ignora o arquivo (None)."""
    raw = f.get("app") or ""
    if not raw:
        return 0
    return int(raw) if raw.isascii() and raw.isdigit() and len(raw) <= 2 and int(raw) >= 1 else None


REQUIRES = {"bancada": "bench"}


def _requires(f: dict):
    """O `requires` do crates/hangar-docs: ausente é "", nome desconhecido ignora o arquivo (None)."""
    raw = f.get("requer") or ""
    return REQUIRES.get(raw) if raw else ""


def notes(root: Path, os_name: str) -> dict:
    """Avisos e novidades da versão, no formato do `GET /api/update/notes`. As regras são as do
    crates/hangar-server/src/update_notes e, nas novidades, do `news_item` do crates/hangar-docs
    (casos comuns em fixtures.json); aviso só de passo destrutivo
    de máquina que o steps.rs roda neste sistema: comando com prova, e comando para este sistema."""
    own = "comando_windows" if os_name.startswith("windows") else "comando_posix"
    warnings = []
    for name, text in _note_files(root / "docs/atualizacoes"):
        f, body = frontmatter(text)
        commands = [f.get(k) for k in ("comando", "comando_posix", "comando_windows")]
        if any(commands) and not f.get("prova"):
            continue  # o steps.rs ignora o arquivo
        command = (f.get(own) or f.get("comando") or "").strip()
        if f.get("titulo") and f.get("destrutivo", "").lower() in ("true", "sim", "1") and f.get("tipo") == "maquina" and command:
            warnings.append({"id": f.get("id") or name.removesuffix(".md"), "title": f["titulo"], "text": body})
    kinds = {"novo": "new", "melhoria": "improvement", "correcao": "fix"}
    places = {"desktop": "desktop", "celular": "mobile", "todos": "all"}
    news = []
    for name, text in _note_files(root / "docs/novidades"):
        f, body = frontmatter(text)
        kind, platforms = kinds.get(f.get("tipo")), places.get(f.get("onde"))
        app, requires = _app(f), _requires(f)
        if not (f.get("titulo") and kind and platforms and app is not None and requires is not None and _for_system(f.get("sistema", ""), os_name.split("-")[0])):
            continue
        item = {"id": _stem(name), "title": f["titulo"], "kind": kind, "text": body, "platforms": platforms,
                "try_it": f.get("experimente") or None,
                "animation": None if kind == "fix" else f.get("animacao") or None}
        if f.get("ancora"):
            item["anchor"] = f["ancora"]  # ausente sai sem a chave, como no news_item do hangar-docs
        if requires:
            item["requires"] = requires
        video = None if kind == "fix" else _video(f)
        if video:
            item["video"] = video
            app = max(app, 1)
        if app:
            item["app"] = app
        news.append(item)
    order = list(kinds.values())
    news.sort(key=lambda n: (order.index(n["kind"]), n["id"]))
    return {"warnings": warnings, "news": news}


def pack(root: Path, files: list[str], dest: Path):
    part = dest.with_name(dest.name + ".part")
    with tarfile.open(part, "w:gz", format=tarfile.PAX_FORMAT, compresslevel=6) as tar:
        for rel in [MANIFEST, *files]:
            p = root / rel
            st = p.stat()
            info = tarfile.TarInfo(rel)
            info.size, info.mode, info.mtime = st.st_size, st.st_mode & 0o777, int(st.st_mtime)
            with open(p, "rb") as f:
                tar.addfile(info, f)
    part.replace(dest)


def channel_of_checkout() -> str:
    branch = git("rev-parse", "--abbrev-ref", "HEAD").decode().strip()
    if branch == "HEAD":
        die("checkout sem branch: passe --channel")
    # Mesma limpeza do tag `server-<branch>` do server.yml.
    return "latest" if branch == "main" else re.sub(r"[^A-Za-z0-9._-]", "-", branch)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--os", required=True, choices=sorted(OSES))
    ap.add_argument("--bin-dir", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--channel", help="latest (main) ou o nome da branch; padrão: o do checkout")
    a = ap.parse_args(argv)
    exe = OSES[a.os]

    version = (REPO / "VERSION").read_text(encoding="utf-8").strip() + "." + git(
        "rev-list", "--count", "HEAD").decode().strip()
    if not re.fullmatch(r"\d+\.\d+\.\d+\.\d+", version):
        die(f"versão {version!r} fora do formato VERSION.commits")
    protocol = const("crates/hangar-server/src/lib.rs", r"^pub const INTERNAL_PROTOCOL: u32 = (\d+);")
    manifest = {
        "version": version,
        "commit": git("rev-parse", "HEAD").decode().strip(),
        "channel": a.channel or channel_of_checkout(),
        "protocol": protocol,
        "api": const("crates/hangar-api/src/lib.rs", r"^pub const CLIENT_API: u32 = (\d+);"),
        "os": a.os,
        # O lançador abre o hangar-server direto; versão sem o campo sobe pelo Python.
        "boot": "direct",
        # Chave da tela na release `dist-commits`: a mesma conta do ci.yml.
        "dist_key": hashlib.sha256(git("rev-parse", "HEAD:frontend", "HEAD:packages", "HEAD:messages",
                                       "HEAD:project.inlang", "HEAD:package.json",
                                       "HEAD:package-lock.json")).hexdigest(),
    }

    a.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=a.out, prefix=".montar-") as tmp:
        work, root = Path(tmp, "work"), Path(tmp, "pkg")
        work.mkdir()
        root.mkdir()

        (root / "bin").mkdir()
        for name in ("hangar-server", "hangar-cano"):
            src = next((a.bin_dir / n for n in (f"{name}{exe}", f"{name}-{a.os}{exe}")
                        if (a.bin_dir / n).is_file()), None)
            if src is None:
                die(f"{name}{exe} não está em {a.bin_dir}")
            shutil.copyfile(src, root / "bin" / f"{name}{exe}")
            # O artefato do Actions perde o bit de execução.
            (root / "bin" / f"{name}{exe}").chmod(0o755)
        auth_name = "hangar_auth.dll" if a.os.startswith("windows") else "libhangar_auth.dylib" if a.os.startswith("macos") else "libhangar_auth.so"
        suffix = Path(auth_name).suffix
        auth = next((a.bin_dir / n for n in (auth_name, f"hangar-auth-{a.os}{suffix}")
                     if (a.bin_dir / n).is_file()), None)
        if auth is None:
            die(f"{auth_name} não está em {a.bin_dir}")
        spec = importlib.util.spec_from_file_location("pin_auth_pair", Path(__file__).with_name("pin-auth-pair.py"))
        pair = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(pair)
        # O artefato publicado leva nome de plataforma; o carregador usa o nome nativo estável.
        native_auth = work / auth_name
        shutil.copyfile(auth, native_auth)
        pair.publish(root / "bin" / f"hangar-server{exe}", native_auth)
        copy_repo(root)
        version_notes = notes(root, a.os)

        files = file_shas(root)
        manifest["files"] = files
        text = json.dumps(manifest, indent=2, sort_keys=True)
        if len(text.encode()) > MANIFEST_MAX:
            die(f"{MANIFEST} com {len(text.encode())} bytes passa do teto de {MANIFEST_MAX} do extrator")
        (root / MANIFEST).write_text(text, encoding="utf-8")
        asset = a.out / f"hangar-{version}-{a.os}.tar.gz"
        pack(root, sorted(files), asset)

    entry = {k: manifest[k] for k in ("version", "protocol", "api", "commit", "dist_key")}
    entry.update(asset=asset.name, sha256=sha256(asset), notes=version_notes)
    (a.out / f"package-entry-{a.os}.json").write_text(json.dumps(entry, indent=2, sort_keys=True),
                                                      encoding="utf-8")
    print(f"{asset}: {len(files)} arquivos, {asset.stat().st_size} bytes, versão {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
