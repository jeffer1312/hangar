#!/usr/bin/env python3
"""Compila e distribui os testes Rust do Portão.

Uso: rust-pr-tests.py rest <pacote>...             crates afetados, menos o hangar-server
     rust-pr-tests.py prepare <arquivo.tar.zst>    compila e arquiva o hangar-server
     rust-pr-tests.py server <fatia> <total>       executa uma fatia do arquivo extraído em crates/
"""

import json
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
    command = ["cargo", "test", "--locked", "--no-fail-fast", *(a for p in selected for a in ("-p", p))]
    print("+", " ".join(command), flush=True)
    return subprocess.run(command, cwd=CRATES).returncode


def prepare(archive: Path) -> int:
    for args in (
        ("build", "-p", "hangar-cano", "-p", "hangar-integrations", "--bin", "hangar-cano", "--bin", "hangar-fixture-mcp"),
        # Compilar a biblioteca de teste e a normal juntas estoura a memória do runner.
        ("test", "-p", SERVER, "--lib", "--no-run"),
    ):
        subprocess.run(["mold", "-run", "cargo", *args, "--locked"], cwd=CRATES, check=True)

    command = [
        "mold", "-run", "cargo", "test", "--locked", "-p", SERVER,
        "--lib", "--tests", "--bins", "--examples", "--no-run", "--message-format=json",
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

    lib = "lib:hangar_server"
    manifest = tomllib.loads((CRATES / SERVER / "Cargo.toml").read_text())
    expected = {lib} | {f"test:{target['name']}" for target in manifest.get("test", [])}
    missing = expected - tests.keys()
    if missing:
        print(f"::error::executáveis de teste ausentes: {', '.join(sorted(missing))}")
        return 1

    subprocess.run(
        [sys.executable, "-I", ROOT / "scripts/rule-tests.py", "server-binary", CRATES / tests[lib]],
        check=True,
    )
    subprocess.run(["cargo", "test", "--locked", "-p", SERVER, "--doc"], cwd=CRATES, check=True)
    # Os testes de integração guardam caminhos absolutos e usam target/tmp.
    (CRATES / "target/tmp").mkdir(exist_ok=True)
    (CRATES / TEST_MANIFEST).write_text(
        json.dumps({"workspace": str(CRATES), "tests": tests}), encoding="utf-8",
    )
    subprocess.run(
        ["tar", "--no-recursion", "-I", "zstd -1 -T2", "-cf", archive, TEST_MANIFEST, "target/tmp", *sorted(files)],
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
    failed = False
    ran = False
    for target in ("lib:hangar_server", "test:it"):
        binary = CRATES / tests[target]
        listing = subprocess.check_output(
            [binary, "--list", "--format", "terse"], cwd=package, text=True,
        )
        names = [line.removesuffix(": test") for line in listing.splitlines() if line.endswith(": test")]
        if not names:
            print(f"::error::a lista de testes de {target} veio vazia")
            return 1
        mine = [name for name in names if zlib.crc32(name.encode()) % total == part]
        print(f"fatia {part}/{total}: {len(mine)} de {len(names)} testes de {target}", flush=True)
        if mine:
            ran = True
            failed |= subprocess.run([binary, "--exact", *mine], cwd=package).returncode != 0

    small = sorted(k for k in tests if k.startswith("test:") and k != "test:it")
    extra = small[part::total]
    if part == 0:
        extra += sorted(k for k in tests if k.startswith(("bin:", "example:")))
    for target in extra:
        print(f"fatia {part}/{total}: {target}", flush=True)
        ran = True
        failed |= subprocess.run([CRATES / tests[target]], cwd=package).returncode != 0
    if not ran:
        print(f"::error::a fatia {part}/{total} ficou sem teste")
    return int(failed or not ran)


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
