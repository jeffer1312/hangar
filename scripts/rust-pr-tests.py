#!/usr/bin/env python3
"""Compila e distribui os testes Rust do Portão.

Uso: rust-pr-tests.py rest <pacote>...             crates afetados, menos o hangar-server
     rust-pr-tests.py integration <parte> <total>  uma parte dos executáveis de integração do hangar-server
"""

import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = ROOT / "crates"
SERVER = "hangar-server"


def rest(packages: list[str]) -> int:
    selected = [p for p in packages if p != SERVER]
    if not selected:
        print("nenhum crate mudado além do hangar-server")
        return 0
    prefix = ["mold", "-run"] if shutil.which("mold") else []
    command = [*prefix, "cargo", "test", "--locked", "--no-fail-fast", "--tests", *(a for p in selected for a in ("-p", p))]
    print("+", " ".join(command), flush=True)
    return subprocess.run(command, cwd=CRATES).returncode


def integration(part: int, total: int) -> int:
    manifest = tomllib.loads((CRATES / SERVER / "Cargo.toml").read_text(encoding="utf-8"))
    names = sorted(target["name"] for target in manifest.get("test", []))
    mine = names[part::total]
    if not mine:
        print(f"::error::a parte {part}/{total} ficou sem teste")
        return 1
    print(f"parte {part}/{total}: {', '.join(mine)} (de {', '.join(names)})", flush=True)
    selection = ["--locked", "-p", SERVER, "-p", "hangar-cano", "-p", "hangar-integrations",
                 *(arg for name in mine for arg in ("--test", name))]
    # Os testes executam o hangar-cano e o hangar-fixture-mcp: `cano_v2` e `catalog_live` só entram na compilação, para
    # o cargo gerar os dois na mesma invocação, com as mesmas features.
    helpers = ["--test", "cano_v2", "--test", "catalog_live"]
    prefix = ["mold", "-run"] if shutil.which("mold") else []
    for command in ([*prefix, "cargo", "test", *selection, *helpers, "--no-run"],
                    ["cargo", "test", "--no-fail-fast", *selection]):
        print("+", " ".join(command), flush=True)
        if code := subprocess.run(command, cwd=CRATES).returncode:
            return code
    return 0


def main() -> int:
    args = sys.argv[1:]
    if args[:1] == ["rest"]:
        return rest(args[1:])
    if args[:1] == ["integration"] and len(args) == 3 and args[1].isdigit() and args[2].isdigit() and int(args[1]) < int(args[2]):
        return integration(int(args[1]), int(args[2]))
    print(__doc__.split("\n\n")[1], file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
