#!/usr/bin/env python3
"""Quais travas do portão de merge (gate.yml) um conjunto de arquivos mudados aciona.

Lê os caminhos mudados (um por linha, relativos à raiz) no stdin e escreve `server=`, `native=` e
`mobile=` (`true`/`false`) no formato do GITHUB_OUTPUT. `--all` liga as três, para quando não há
base com que comparar. As pastas do desktop saem da cadeia de dependências por caminho dos
Cargo.toml, não de uma lista: crate novo de que o desktop dependa entra sozinho.

Escreve também `rust_packages=` (os crates do workspace que mudaram e os que dependem deles, cujos
testes o PR roda) e `rust_server=` (se o hangar-server está entre eles). `--rust-packages` imprime
só essa lista, um por linha, para o scripts/verificar-local.
`--ci` seleciona as partes do ci.yml no PR. `--all` nesse modo liga todas.
"""
import re
import sys
import tomllib
from fnmatch import fnmatchcase
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Mudou o próprio portão: tudo roda, senão um portão quebrado passaria sem ser exercitado.
GATE = ("scripts/gate-areas.py", "scripts/rule-tests.py", "scripts/rust-pr-tests.py", "scripts/setup-sccache.sh",
        "scripts/test_ci_areas.py", "scripts/test_rust_pr_tests.py", ".github/workflows/gate.yml")

# O que pode derrubar as travas do scripts/rule-tests.py; o resto é das suítes do push.
CRATES = ROOT / "crates"
# Fora do crates/ e lido pelo código ou pelos testes de Rust (include_str!, CARGO_MANIFEST_DIR/../..):
# mudança aqui vale para os crates cujo código cita o caminho, e para todos quando nenhum o cita.
RUST_READS = ("backend/tests/fixtures/", "resources/", "docs/atualizacoes/", "scripts/shell/",
              "scripts/omp/", "scripts/hangar-codex", "scripts/tests/",
              "scripts/test-wrappers.sh", "scripts/hangar-send", "scripts/hangar-preview",
              "scripts/install-skills-bridge.sh", "scripts/install-claude-wrapper.sh", "scripts/test-statusline.sh",
              "scripts/statusline.js", "scripts/test-install-hangar-send.sh", "scripts/hangar-engine",
              "skills/orquestrar/", "examples/connectors/", "scripts/install-hangar-send.sh")
# O código dos clientes: aqui vale o arquivo citado, não a pasta inteira, e leitura feita só por teste roda o crate que
# lê sem os que dependem dele (o teste de um crate não entra em quem o usa).
CLIENT_READS = ("messages/", "mobile/src/", "mobile/app/", "packages/core/src/", "desktop-native/src/")
SERVER = ("crates/",) + RUST_READS + CLIENT_READS
NATIVE = ("desktop-native/", "crates/Cargo.toml", "scripts/third-party-notices.sh", "packages/core/src/contextRefs.fixtures.json",
          "packages/core/src/whatsappInvisible.fixtures.json")
NODE = (".node-version", "package.json", "package-lock.json")
INLANG = ("messages/", "project.inlang/", "scripts/i18n-compile.mjs")
MOBILE_SHARED = ("packages/core/", "scripts/verificar-app.mjs") + NODE + INLANG
MOBILE_CONFIG = ("mobile/package.json", "mobile/package-lock.json", "mobile/babel.config.js", "mobile/metro.config.js",
                 "mobile/app.json", "mobile/eas.json", "mobile/plugins/")
CI_ALL = (".github/workflows/ci.yml", "scripts/gate-areas.py", "scripts/test_ci_areas.py")
CI_OMP = ("plugins/hangar/", "scripts/omp/", "scripts/pi/", "scripts/tests/", "scripts/test-omp-extensions.mjs") + NODE
CI_FRONTEND = ("frontend/", "packages/", "assets/", "VERSION", "tsconfig.json",
               "crates/hangar-api/tests/fixtures/status.json",
               "plugins/hangar/hooks/contextRefs.ts", "plugins/hangar/hooks/contextRefs.fixtures.ts",
               "scripts/test-i18n-compile.mjs") + NODE + INLANG
CI_STATUSLINE = (".node-version", "scripts/configure-statusline.cjs", "scripts/test-configure-statusline.cjs")


@cache
def load(manifest: Path) -> dict:
    return tomllib.loads(manifest.read_text())


def workspace_root(manifest: Path) -> Path | None:
    for folder in manifest.parent.parents:
        candidate = folder / "Cargo.toml"
        if candidate.is_file() and "workspace" in load(candidate):
            return candidate
        if folder == ROOT:
            return None
    return None


def path_deps(manifest: Path) -> list[Path]:
    data = load(manifest)
    tables = [data.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
    for target in data.get("target", {}).values():
        tables += [target.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
    workspace = None
    found = []
    for table in tables:
        for name, spec in table.items():
            if not isinstance(spec, dict):
                continue
            if "path" in spec:
                found.append((manifest.parent / spec["path"]).resolve())
            elif spec.get("workspace"):
                workspace = workspace or workspace_root(manifest)
                if workspace is None:
                    raise SystemExit(f"{manifest}: {name} vem do workspace, mas não achei o workspace")
                shared = load(workspace)["workspace"].get("dependencies", {}).get(name)
                if isinstance(shared, dict) and "path" in shared:
                    found.append((workspace.parent / shared["path"]).resolve())
    return found


def native_crates() -> list[str]:
    """As pastas fora do desktop-native de que ele depende por caminho, direta ou indiretamente."""
    seen: set[Path] = set()
    pending = [ROOT / "desktop-native" / "Cargo.toml"]
    while pending:
        for folder in path_deps(pending.pop()):
            if folder in seen or ROOT not in folder.parents:
                continue
            seen.add(folder)
            pending.append(folder / "Cargo.toml")
    inside = ROOT / "desktop-native"
    return sorted(f"{p.relative_to(ROOT).as_posix()}/" for p in seen if inside not in p.parents and p != inside)


# Dependências que o Cargo.toml não declara para testes: os testes do hangar-server executam os binários desses crates.
RUN_DEPENDENTS = {
    "hangar-cano": ("hangar-server",),
    "hangar-integrations": ("hangar-server",),
}

# Fixtures que os testes de outro crate também leem: a pasta e o crate que a lê além do dono.
SHARED_FIXTURES = {
    "crates/hangar-accounts-service/src/engines/environment.rs": "hangar-terminal-launch",
    "crates/hangar-server/src/orchestration/fixtures/": "hangar-accounts-service",
    # Os cenários da abertura: o hangar-runtime também os lê, e entra por depender do lançador.
    "crates/hangar-server/src/session_open/cases.rs": "hangar-terminal-launch",
    "crates/hangar-server/tests/fixtures/search/": "hangar-search",
    "crates/hangar-server/tests/it/common/search_home.rs": "hangar-search",
    "crates/hangar-server/tests/it/fixtures/usage_limit/": "hangar-limit-switch",
}


def rust_members() -> dict[Path, str]:
    """Pasta de cada crate do workspace → nome do pacote."""
    members = load(CRATES / "Cargo.toml")["workspace"]["members"]
    found = {}
    for member in members:
        folder = (CRATES / member).resolve()
        found[folder] = load(folder / "Cargo.toml")["package"]["name"]
    return found


def readers(members: dict[Path, str], prefix: str) -> set[Path]:
    """Os crates cujo código Rust cita o caminho (`../../<prefix>` ou `\"<prefix>`)."""
    bare = prefix.rstrip("/")
    needle = "../" + bare
    quoted = '"' + bare
    found = {m for m in members if any(needle in f.read_text(errors="replace") for f in m.rglob("*.rs"))}
    if found:
        return found
    return {m for m in members if any(quoted in f.read_text(errors="replace") for f in m.rglob("*.rs"))}


# Módulo de teste que fecha na coluna zero. O que não casar (`mod tests;`, `cfg(any(test, …))`) conta como produção.
TEST_MODULE = re.compile(r"^#\[cfg\(test\)\]\n(?:#\[[^\n]*\]\n)*mod \w+ \{\n.*?^\}", re.MULTILINE | re.DOTALL)
# `../<pasta>…` a partir do crate, ou o caminho a partir da raiz (`{root}/<pasta>…`, `"<pasta>…`). `"messages/…` fica
# de fora: é o repositório de mentira dos testes de merge do orq.
CLIENT_DIR = r"(?:mobile/(?:src|app)|packages/core/src|desktop-native/src)\b"
CITATION = re.compile(r"(?:\.\./(?=(?:messages|mobile|packages|desktop-native)\b)"
                      rf"|\}}/(?=messages/|{CLIENT_DIR})|\"(?={CLIENT_DIR}))([\w./-]+)")


def client_citations(members: dict[Path, str]) -> list[tuple[Path, str, bool]]:
    """Cada caminho que o código Rust cita: o crate, o caminho e se quem cita é código de produção."""
    found = set()
    for member in members:
        for source in member.rglob("*.rs"):
            text = source.read_text(errors="replace")
            production = "" if source.relative_to(member).parts[0] == "tests" else TEST_MODULE.sub("", text)
            shipped = set(CITATION.findall(production))
            found |= {(member, cited, cited in shipped) for cited in CITATION.findall(text)}
    return list(found)


def rust_packages(files: list[str] | None) -> list[str]:
    """Os crates mudados e os que dependem deles, direta ou indiretamente (dependência de teste inclusa).
    Crate que só lê o arquivo de um cliente num teste entra sem os que dependem dele. Arquivo do crates/ fora
    de qualquer crate (Cargo.toml, Cargo.lock, toolchain), leitura que ninguém cita e `None` valem todos."""
    members = rust_members()
    if files is None:
        return sorted(members.values())
    changed: set[Path] = set()
    for prefix in (p for p in RUST_READS if touches(files, (p,))):
        found = readers(members, prefix)
        if not found:
            return sorted(members.values())
        changed |= found
    changed |= {CRATES / reader for folder, reader in SHARED_FIXTURES.items() if touches(files, (folder,))}
    tested: set[Path] = set()
    clients = [f for f in files if touches([f], CLIENT_READS)]
    citations = client_citations(members) if clients else []
    for path in clients:
        # Prefixo: vale a pasta citada e o nome montado depois (`../messages/{locale}.json`).
        found = {(member, production) for member, cited, production in citations if path.startswith(cited)}
        if not found:
            return sorted(members.values())
        tested |= {member for member, _ in found}
        changed |= {member for member, production in found if production}
    for name in (f for f in files if f.startswith("crates/")):
        path = (ROOT / name).resolve()
        owner = next((m for m in members if m == path.parent or m in path.parents), None)
        if owner is None:
            return sorted(members.values())
        changed.add(owner)
    dependents: dict[Path, set[Path]] = {m: set() for m in members}
    for member in members:
        for dependency in path_deps(member / "Cargo.toml"):
            if dependency in dependents:
                dependents[dependency].add(member)
    by_name = {name: folder for folder, name in members.items()}
    for name, users in RUN_DEPENDENTS.items():
        dependents[by_name[name]].update(by_name[user] for user in users)
    pending = list(changed)
    while pending:
        for user in dependents[pending.pop()]:
            if user not in changed:
                changed.add(user)
                pending.append(user)
    return sorted(members[m] for m in changed | tested)


def touches(files: list[str], prefixes: tuple[str, ...]) -> bool:
    return any(f == p or (p.endswith("/") and f.startswith(p)) for f in files for p in prefixes)


def main() -> None:
    if "--ci" in sys.argv[1:]:
        files = [] if "--all" in sys.argv[1:] else sys.stdin.read().split("\0")
        every = "--all" in sys.argv[1:] or touches(files, CI_ALL)
        for name, paths in zip(("omp", "frontend", "statusline"), (CI_OMP, CI_FRONTEND, CI_STATUSLINE)):
            print(f"{name}={'true' if every or touches(files, paths) else 'false'}")
        return
    if "--rust-packages" in sys.argv[1:]:
        print("\n".join(rust_packages([line.strip() for line in sys.stdin if line.strip()])))
        return
    if "--all" in sys.argv[1:]:
        areas = dict(server=True, native=True, mobile=True)
        files = None
        gate_changed = True
        mobile_full = True
    else:
        files = sys.stdin.read().split("\0") if "--null" in sys.argv[1:] else [line.strip() for line in sys.stdin if line.strip()]
        gate_changed = touches(files, GATE)
        mobile_full = gate_changed or touches(files, MOBILE_SHARED + MOBILE_CONFIG) or any(
            fnmatchcase(path, "mobile/tsconfig*.json") or fnmatchcase(path, "mobile/vitest*.ts") for path in files
        )
        areas = dict(
            server=gate_changed or touches(files, SERVER),
            native=gate_changed or touches(files, NATIVE + tuple(native_crates())),
            mobile=mobile_full or touches(files, ("mobile/",)),
        )
    for name, on in areas.items():
        print(f"{name}={'true' if on else 'false'}")
    print(f"gate_changed={'true' if gate_changed else 'false'}")
    print(f"mobile_full={'true' if mobile_full else 'false'}")
    packages = rust_packages(None if gate_changed else files) if areas["server"] else []
    print(f"rust_packages={' '.join(packages)}")
    print(f"rust_server={'true' if 'hangar-server' in packages else 'false'}")


if __name__ == "__main__":
    main()
