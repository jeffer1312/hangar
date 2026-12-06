#!/usr/bin/env python3
"""Compila e distribui os testes Rust do Portão.

Uso: rust-pr-tests.py rest <pacote>...             crates afetados, menos o hangar-server
     rust-pr-tests.py prepare <arquivo.tar.zst>    compila e arquiva os testes de integração
     rust-pr-tests.py server <fatia> <total>       executa uma fatia do arquivo extraído em crates/
"""

import json
import os
import shutil
import subprocess
import sys
import tomllib
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = ROOT / "crates"
SERVER = "hangar-server"
TEST_MANIFEST = Path("target/pr-test-binaries.json")


def rest(packages: list[str]) -> int:
    selected = [p for p in packages if p != SERVER]
    if not selected:
        print("nenhum crate mudado além do hangar-server")
        return 0
    prefix = ["mold", "-run"] if shutil.which("mold") else []
    command = [*prefix, "cargo", "test", "--locked", "--no-fail-fast", "--lib", "--tests", *(a for p in selected for a in ("-p", p))]
    print("+", " ".join(command), flush=True)
    return subprocess.run(command, cwd=CRATES).returncode


def prepare(archive: Path) -> int:
    prefix = ["mold", "-run"] if shutil.which("mold") else []
    subprocess.run(
        [*prefix, "cargo", "build", "--locked", "-p", "hangar-cano", "-p", "hangar-integrations",
         "--bin", "hangar-cano", "--bin", "hangar-fixture-mcp"],
        cwd=CRATES, check=True,
    )
    # Sem `--bins` nem `--examples`: os binários normais (`hangar-server` e fixtures) já saem como
    # dependência de `CARGO_BIN_EXE_*` nos `compiler-artifact`, evitando compilar/empacotar dezenas de
    # harnesses vazios sem `#[test]`.
    command = [
        *prefix, "cargo", "test", "--locked", "-p", SERVER,
        "--test", "*", "--no-run", "--message-format=json",
    ]
    tests: dict[str, str] = {}
    files = {Path("target/debug") / name for name in ("hangar-cano", "hangar-fixture-mcp")}
    with subprocess.Popen(command, cwd=CRATES, stdout=subprocess.PIPE, text=True) as build:
        for line in build.stdout:
            message = json.loads(line)
            if message["reason"] == "compiler-message":
                print(message["message"].get("rendered") or "", end="", file=sys.stderr)
            if message["reason"] != "compiler-artifact" or not message["executable"]:
                continue
            executable = Path(message["executable"]).relative_to(CRATES)
            files.add(executable)
            if message["profile"]["test"]:
                target = message["target"]
                tests[f"{target['kind'][0]}:{target['name']}"] = str(executable)
        if build.wait():
            return 1

    manifest = tomllib.loads((CRATES / SERVER / "Cargo.toml").read_text())
    expected = {f"test:{target['name']}" for target in manifest.get("test", [])}
    missing = expected - tests.keys()
    if missing:
        print(f"::error::executáveis de teste ausentes: {', '.join(sorted(missing))}")
        return 1

    # No CI (onde target/debug não é salvo de volta ao cache), remove tabelas DWARF dos executáveis
    # antes de empacotar: reduz drasticamente o tamanho do artefato e o tempo de download/extração.
    if os.environ.get("GITHUB_ACTIONS") == "true" and shutil.which("strip"):
        subprocess.run(
            ["strip", "--strip-debug", *(str(f) for f in sorted(files))],
            cwd=CRATES, check=True,
        )
    # Os testes de integração guardam caminhos absolutos e usam target/tmp.
    (CRATES / "target/tmp").mkdir(exist_ok=True)
    (CRATES / TEST_MANIFEST).write_text(
        json.dumps({"workspace": str(CRATES), "tests": tests}), encoding="utf-8",
    )
    subprocess.run(
        ["tar", "--no-recursion", "-I", "zstd -1 -T0", "-cf", archive, TEST_MANIFEST, "target/tmp", *sorted(files)],
        cwd=CRATES, check=True,
    )
    print(f"Arquivo de testes com {len(tests)} executáveis e {archive.stat().st_size:,} bytes", flush=True)
    return 0


def server(part: int, total: int) -> int:
    manifest = json.loads((CRATES / TEST_MANIFEST).read_text(encoding="utf-8"))
    if manifest["workspace"] != str(CRATES):
        print("::error::o checkout da fatia precisa estar no mesmo caminho usado na compilação")
        return 1
    tests = manifest["tests"]
    package = CRATES / SERVER
    binary = CRATES / tests["test:it"]
    listing = subprocess.check_output([binary, "--list", "--format", "terse"], cwd=package, text=True)
    names = [line.removesuffix(": test") for line in listing.splitlines() if line.endswith(": test")]
    if not names:
        print("::error::a lista dos testes de integração do servidor veio vazia")
        return 1
    mine = [name for name in names if zlib.crc32(name.encode()) % total == part]
    print(f"fatia {part}/{total}: {len(mine)} de {len(names)} testes de integração", flush=True)
    failed = bool(mine) and subprocess.run([binary, "--exact", *mine], cwd=package).returncode != 0

    small = sorted(k for k in tests if k.startswith("test:") and k != "test:it")
    extra = small[part::total]
    if part == 0:
        extra += sorted(k for k in tests if k.startswith(("bin:", "example:")))
    for target in extra:
        print(f"fatia {part}/{total}: {target}", flush=True)
        failed |= subprocess.run([CRATES / tests[target]], cwd=package).returncode != 0
    if not (mine or extra):
        print(f"::error::a fatia {part}/{total} ficou sem teste")
        return 1
    return int(failed)


def main() -> int:
    args = sys.argv[1:]
    if args[:1] == ["rest"]:
        return rest(args[1:])
    if args[:1] == ["prepare"] and len(args) == 2:
        return prepare(Path(args[1]).resolve())
    if args[:1] == ["server"] and len(args) == 3 and args[1].isdigit() and args[2].isdigit() and int(args[1]) < int(args[2]):
        return server(int(args[1]), int(args[2]))
    print(__doc__.split("\n\n")[1], file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
