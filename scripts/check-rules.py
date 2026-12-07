#!/usr/bin/env python3
"""Regras do CLAUDE.md que se conferem pelo diff e pelos Cargo.toml, sem compilar.

Uso: check-rules.py <base> <head>      (compara head com o ancestral comum)
Saída 0 = ok; 1 = regra descumprida; 2 = intervalo ilegível.
"""
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import NamedTuple

SERVER = "hangar-server"
TESTS = re.compile(r"\.test\.|(^|/)tests?/|/__mocks__/|(^|/)fixtures?(/|\.)|(^|[/_])tests?\.rs$|/cases\.rs$|\.nativeSetup\.|vitest\.config\.|(^|/)tests?[_-]")
COMMENT = re.compile(r"\s*(//|/\*|\*(\s|/|$)|<!--)")
HASH_COMMENT = re.compile(r"\s*#(?!\[)")
HASH_FILES = (".py", ".sh", ".fish", ".ps1", ".yaml", ".yml", ".toml")
JS_TEST_PATHS = ("*.test.ts", "*.test.tsx", "*.test.svelte.ts", "*.test.js", "*.test.mjs", "*.test.cjs")
RUST_TEST_PATHS = ("crates/*.rs", "desktop-native/*.rs", ":!desktop-native/vendor/**")
RUST_CFG_TEST = re.compile(r"#\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^)]*\))\s*\)\s*\]")
RUST_PAUSED = re.compile(r"start_paused\s*=\s*true|\.start_paused\s*\(\s*true\s*\)|tokio::time::pause\s*\(\s*\)")
RUST_TEST_ATTR = re.compile(r"(?m)^[ \t]*#\[(?:tokio::)?test\b")
USE_FAKE_TIMERS = re.compile(r"\buseFakeTimers\s*\(([^)]*)\)")
SET_TIMEOUT_CALL = re.compile(r"\bsetTimeout\s*\(")
KEYBOARD = re.compile(
    r"(?m)^\s*import\s+(?:type\s+)?(?:\w+\s*,\s*)?\{[^}]*\bKeyboardAvoidingView\b[^}]*\}\s*from\s*['\"]react-native['\"]")


class LineRule(NamedTuple):
    """Uma linha nova que casa com `pattern` nos arquivos de `paths`; o que já existia não conta."""
    mark: str
    title: str
    help: str
    paths: tuple[str, ...]
    pattern: re.Pattern
    allowed: re.Pattern


class TestRule(NamedTuple):
    """Uma linha nova em código de teste (arquivo de teste ou blocos #[cfg(test)] em Rust) que casa com `pattern`."""
    mark: str
    title: str
    help: str
    paths: tuple[str, ...]
    pattern: re.Pattern | None
    allowed: re.Pattern
    # "rust_paused" (por teste), "js_date", "js_timeout" ou None.
    safe_kind: str | None = None
    # Scanner dedicado (ex.: "set_timeout") quando regex simples não basta.
    scanner: str | None = None


LINE_RULES = (
    LineRule(
        "NOME_ANTIGO", "Nome antigo (claude-pocket)",
        "O nome antigo só existe em ponte de compatibilidade: escreva com o nome novo e não leia o antigo.",
        ("*", ":!*.md"), re.compile(r"[\w.:/-]*claude[-_]pocket[\w.:/-]*", re.I), re.compile(r"^scripts/(test_)?check[-_]rules\.py$")),
    LineRule(
        "VIBRACAO", "Vibração fora do src/ui/haptics.ts",
        "No Expo, a vibração sai só por mobile/src/ui/haptics.ts.",
        ("mobile/*.ts", "mobile/*.tsx"), re.compile(r"['\"]expo-haptics['\"]|\bHaptics\.\w+|\bVibration\.\w+"),
        re.compile(r"^mobile/src/ui/haptics\.ts$")),
    LineRule(
        "ENDERECO", "Chamada com baseUrl cru",
        "Toda URL de chamada a um servidor sai por baseOf(servidor) (ou getBaseUrl do ApiEnv): baseUrl cru ignora a rede local.",
        tuple(f"{folder}/*.{ext}" for folder in ("frontend/src", "mobile/src", "mobile/app", "packages/core/src")
              for ext in ("ts", "tsx", "svelte")),
        re.compile(r"\.baseUrl\}(/(api|ws|cdp)\b|\$\{)|\.baseUrl\s*\+|new URL\((?:[^()]|\([^()]*\))*?,\s*[\w.?]*\.baseUrl\s*\)"),
        re.compile(r"(?!)")),
    LineRule(
        "LANCADOR", "Sessão aberta fora do lançador",
        "A abertura de sessão passa por hangar-terminal-launch e session_open. Os outros módulos mandam um SessionOpenRequest.",
        ("crates/*.rs",), re.compile(r"['\"]([^'\"\n]*\s)?new-session(?![\w-])"),
        re.compile(r"^crates/(?:hangar-server/src/session_open/|hangar-terminal-launch/src/lib\.rs$)")),
)

TEST_RULES = (
    TestRule(
        "TESTE_RELOGIO", "Relógio real em teste JS/TS",
        "Use vi.useFakeTimers() + vi.setSystemTime(...) ou timestamp fixo em vez de Date.now()/new Date() em testes.",
        JS_TEST_PATHS,
        re.compile(r"\bDate\.now\(\)|\bnew Date\(\s*\)"),
        re.compile(r"^scripts/(test_)?check[-_]rules\.py$"),
        safe_kind="js_date"),
    TestRule(
        "TESTE_RELOGIO", "Relógio real em teste Rust",
        "Use data/timestamp fixo, relógio injetado ou tempfile::tempdir() em vez de Utc::now()/Local::now()/SystemTime::now().",
        RUST_TEST_PATHS,
        re.compile(r"\b(?:chrono::)?(?:Utc|Local)::now\(\)|\b(?:std::time::)?SystemTime::now\(\)"),
        re.compile(r"(?!)")),
    TestRule(
        "TESTE_SLEEP", "thread::sleep em teste Rust",
        "Não use thread::sleep em testes: use canal/barreira, relógio injetado ou #[tokio::test(start_paused = true)].",
        RUST_TEST_PATHS,
        re.compile(r"\b(?:std::)?thread::sleep\s*\("),
        re.compile(r"(?!)")),
    TestRule(
        "TESTE_SLEEP", "tokio::time::sleep em relógio real em teste Rust",
        "Use #[tokio::test(start_paused = true)], tokio::time::pause() ou espera por barreira/condição em vez de tokio::time::sleep real.",
        RUST_TEST_PATHS,
        re.compile(r"\btokio::time::sleep\s*\("),
        re.compile(r"(?!)"),
        safe_kind="rust_paused"),
    TestRule(
        "TESTE_SLEEP", "setTimeout com atraso fixo em teste JS/TS",
        "Use vi.useFakeTimers() + vi.advanceTimersByTime(...) ou vi.waitFor/barreira em vez de setTimeout com atraso > 0.",
        JS_TEST_PATHS,
        None,
        re.compile(r"(?!)"),
        safe_kind="js_timeout",
        scanner="set_timeout"),
    TestRule(
        "TESTE_SLEEP", "sleep fixo em teste Python",
        "Não use time.sleep/asyncio.sleep em testes Python: use evento/barreira ou condição determinística.",
        ("*.py",),
        re.compile(r"\b(?:time|asyncio)\.sleep\s*\("),
        re.compile(r"^scripts/(test_)?check[-_]rules\.py$")),
    TestRule(
        "TESTE_WALL_CLOCK", "Asserção de tempo de parede (.elapsed() <) em teste Rust",
        "Sob carga no CI, limites de tempo de parede falham; prove a ordem com barreira ou use #[tokio::test(start_paused = true)].",
        RUST_TEST_PATHS,
        re.compile(r"\b(?:debug_)?assert(?:_eq|_ne)?!\s*\([^\n]*\.elapsed\(\)\s*(?:\.as_(?:secs|millis|micros|nanos)\w*\(\)\s*)?<=?"),
        re.compile(r"(?!)"),
        safe_kind="rust_paused"),
    TestRule(
        "TESTE_SKIP", "Teste pulado ou #[ignore] sem motivo",
        "Não introduza it.skip/describe.skip, @pytest.mark.skip/@unittest.skip sem motivo ou #[ignore] sem justificativa (#[ignore = \"...\"]).",
        (*JS_TEST_PATHS, *RUST_TEST_PATHS, "*.py"),
        re.compile(
            r"\b(?:it|test|describe)\.skip\b"
            r"|#\[\s*ignore\s*(?:\(\s*\)|=\s*[\"']\s*[\"'])?\s*\]"
            r"|@(?:pytest\.mark|unittest)\.skip(?:\s*\(\s*(?:reason\s*=\s*)?(?:[\"']\s*[\"'])?\s*\))?(?!\s*\()"
        ),
        re.compile(r"^scripts/(test_)?check[-_]rules\.py$")),
)


def authorized(base: str, head: str, mark: str) -> bool:
    # O motivo de verdade: o "<motivo>" copiado da ajuda não vale.
    pattern = rf"(^|[^A-Za-z_])HANGAR_{mark}_AUTORIZADO:[ \t]+(?!<)\S"
    return re.search(pattern, git("log", "--no-merges", "--format=%B", f"{base}..{head}"), re.M) is not None


def added_lines(base: str, head: str, *paths: str) -> list[tuple[str, str]]:
    """(nome no head, texto) de cada linha que o diff acrescenta."""
    found, name, header = [], "", False
    # Sem rename: arquivo movido para dentro conta inteiro.
    for line in git("-c", "core.quotePath=false", "diff", "--no-renames", "--no-ext-diff",
                    "--no-color", "--src-prefix=a/", "--dst-prefix=b/", "-U0", f"{base}...{head}", "--", *paths).splitlines():
        if line.startswith("diff --git "):
            name, header = "", True
        elif line.startswith("@@"):
            header = False
        elif header:
            # Só no cabeçalho: uma linha de conteúdo "++ x" vira "+++ x" no diff.
            if line.startswith("+++ b/"):
                name = line[6:].rstrip("\t")
        elif line.startswith("+"):
            found.append((name, line[1:]))
    return found


def git(*args: str) -> str:
    done = subprocess.run(["git", *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    if done.returncode:
        print(f"git {' '.join(args)}: {done.stderr.strip()}", file=sys.stderr)
        raise SystemExit(2)
    return done.stdout


def new_python(base: str, head: str) -> list[str]:
    """Linhas que o backend ganhou: nada nasce no Python sem autorização do dono."""
    if authorized(base, head, "PYTHON"):
        return []
    return [f"{name}: {line.strip()[:120]}" for name, line in added_lines(base, head, "backend/app")
            if line.strip() and not line.lstrip().startswith("#")]


def code(path: str, text: str) -> str:
    """O que a regra julga: no Rust, o módulo de teste do fim do arquivo fica de fora."""
    return text.split("#[cfg(test)]", 1)[0] if path.endswith(".rs") else text


def strip_inline_comment(line: str, is_hash: bool) -> str:
    """Remove comentário no fim da linha (fora de aspas), preservando atributos `#[...]`."""
    quote = ""
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if quote:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == quote:
                quote = ""
            i += 1
            continue
        if ch in ("'", '"', "`"):
            quote = ch
            i += 1
            continue
        if is_hash:
            if ch == "#" and (i + 1 >= n or line[i + 1] != "["):
                return line[:i]
        elif ch == "/" and i + 1 < n and line[i + 1] == "/":
            return line[:i]
        i += 1
    return line


def strip_comments(path: str, text: str) -> str:
    is_hash = path.endswith(HASH_FILES)
    comment = HASH_COMMENT if is_hash else COMMENT
    return "\n".join("" if comment.match(line) else strip_inline_comment(line, is_hash) for line in text.splitlines())


def rust_test_blocks(text: str) -> str:
    """Extrai apenas os itens/blocos anotados com `#[cfg(test)]` ou `#[cfg(all(test, ...))]`, sem englobar produção."""
    blocks: list[str] = []
    n = len(text)
    pos = 0
    for m in RUST_CFG_TEST.finditer(text):
        if m.start() < pos:
            continue
        line_start = text.rfind("\n", 0, m.start()) + 1
        if COMMENT.match(text[line_start:m.start()]):
            continue
        i = m.end()
        # Pula atributos irmãos `#[...]` até o item anotado.
        while i < n:
            while i < n and text[i] in " \t\r\n":
                i += 1
            if i + 1 < n and text[i:i + 2] == "//":
                nl = text.find("\n", i)
                i = n if nl < 0 else nl + 1
                continue
            if i + 1 < n and text[i:i + 2] == "#[":
                depth = 0
                while i < n:
                    if text[i] == "[":
                        depth += 1
                    elif text[i] == "]":
                        depth -= 1
                        if depth == 0:
                            i += 1
                            break
                    i += 1
                continue
            break
        # Acompanha o item até `{ ... }` balanceado, ou até `;`/`,` (campo de struct / import / assinatura).
        depth = 0
        in_block = False
        quote = ""
        while i < n:
            ch = text[i]
            if quote:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == quote:
                    quote = ""
                i += 1
                continue
            if ch == "/" and i + 1 < n and text[i + 1] == "/":
                nl = text.find("\n", i)
                i = n if nl < 0 else nl + 1
                continue
            if ch == '"':
                quote = '"'
                i += 1
                continue
            if ch == "{":
                depth += 1
                in_block = True
            elif ch == "}":
                if depth > 0:
                    depth -= 1
                    if in_block and depth == 0:
                        i += 1
                        break
            elif not in_block and ch in (";", ","):
                i += 1
                break
            i += 1
        blocks.append(text[m.start():i])
        pos = i
    return "\n".join(blocks)


def test_code(path: str, text: str) -> str:
    """Trecho de teste de um arquivo: o arquivo todo se for de teste, ou só blocos #[cfg(test)] em .rs."""
    if TESTS.search(path):
        return text
    if path.endswith(".rs"):
        return rust_test_blocks(text)
    return ""


def js_fake_timers_covers(path: str, snippet: str, target: str) -> bool:
    clean = strip_comments(path, snippet)
    if target == "Date" and re.search(r"\bsetSystemTime\s*\(|spyOn\s*\(\s*Date\b", clean):
        return True
    for m in USE_FAKE_TIMERS.finditer(clean):
        args = m.group(1)
        if "toFake" not in args:
            return True
        if re.search(rf"['\"]{target}['\"]", args):
            return True
    return False


def find_nonzero_set_timeouts(path: str, snippet: str) -> list[tuple[str, str]]:
    """Scanner balanceado de `setTimeout(cb, delay)` (multilinha ou com vírgula no callback) quando `delay > 0`."""
    clean = strip_comments(path, snippet)
    found: list[tuple[str, str]] = []
    n = len(clean)
    for m in SET_TIMEOUT_CALL.finditer(clean):
        i = m.end()
        depth = 0
        quote = ""
        comma = -1
        while i < n:
            ch = clean[i]
            if quote:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == quote:
                    quote = ""
                i += 1
                continue
            if ch in ("'", '"', "`"):
                quote = ch
                i += 1
                continue
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                if depth == 0:
                    break
                depth -= 1
            elif ch == "," and depth == 0:
                comma = i
                break
            i += 1
        if comma < 0:
            continue
        j = comma + 1
        while j < n and clean[j] in " \t\r\n":
            j += 1
        arg2_match = re.match(r"([1-9]\d*(?:_\d+)*)\b", clean[j:])
        if not arg2_match:
            continue
        delay = arg2_match.group(1)
        line_start = clean.rfind("\n", 0, m.start()) + 1
        line_end = clean.find("\n", m.start())
        line = clean[line_start:line_end if line_end >= 0 else len(clean)]
        found.append((f"setTimeout:{delay}", " ".join(line.split())))
    return found


def matches_in(path: str, snippet: str, pattern: re.Pattern) -> list[tuple[str, str]]:
    found = []
    is_hash = path.endswith(HASH_FILES)
    comment = HASH_COMMENT if is_hash else COMMENT
    for match in pattern.finditer(snippet):
        start, end = snippet.rfind("\n", 0, match.start()) + 1, snippet.find("\n", match.start())
        line = snippet[start:end if end >= 0 else len(snippet)]
        if comment.match(line):
            continue
        code_part = strip_inline_comment(line, is_hash)
        if match.start() - start >= len(code_part):
            continue
        found.append((re.sub(r"\s+", "", re.sub(r"[\"`]", "'", match.group())), " ".join(line.split())))
    return found


def test_rule_matches(path: str, snippet: str, rule: TestRule, apply_safe: bool) -> list[tuple[str, str]]:
    if apply_safe and rule.safe_kind == "js_date" and js_fake_timers_covers(path, snippet, "Date"):
        return []
    if apply_safe and rule.safe_kind == "js_timeout" and js_fake_timers_covers(path, snippet, "setTimeout"):
        return []
    if rule.safe_kind == "rust_paused":
        positions = [m.start() for m in RUST_TEST_ATTR.finditer(snippet)]
        chunks = [snippet] if not positions else [
            snippet[:positions[0]],
            *(snippet[a:b] for a, b in zip(positions, [*positions[1:], len(snippet)])),
        ]
        found: list[tuple[str, str]] = []
        for chunk in chunks:
            if not chunk.strip():
                continue
            if apply_safe and RUST_PAUSED.search(strip_comments(path, chunk)):
                continue
            assert rule.pattern is not None
            found.extend(matches_in(path, chunk, rule.pattern))
        return found
    if rule.scanner == "set_timeout":
        return find_nonzero_set_timeouts(path, snippet)
    assert rule.pattern is not None
    return matches_in(path, snippet, rule.pattern)


def new_test_lines(base: str, head: str, rule: TestRule) -> list[str]:
    """Como `new_lines`, mas julgando apenas código de teste (arquivos de teste e blocos #[cfg(test)])."""
    start = git("merge-base", base, head).strip()
    found = []
    for status, before, after in changed(base, head, *rule.paths):
        if status == "D" or rule.allowed.search(after):
            continue
        after_snippet = test_code(after, show(head, after))
        if not after_snippet:
            continue
        # Sempre popula `old` com as ocorrências pré-existentes (sem esconder por safe_context) para que
        # remover um teste com fake timers/start_paused não acuse código antigo intocado.
        old: dict[str, int] = {}
        if status != "A" and not rule.allowed.search(before):
            before_snippet = test_code(before, show(start, before))
            if before_snippet:
                for key, _ in test_rule_matches(before, before_snippet, rule, apply_safe=False):
                    old[key] = old.get(key, 0) + 1
        for key, line in test_rule_matches(after, after_snippet, rule, apply_safe=True):
            if old.get(key, 0) > 0:
                old[key] -= 1
            else:
                found.append(f"{after}: {line[:120]}")
    return [] if not found or authorized(base, head, rule.mark) else found


def matches(path: str, text: str, rule: LineRule) -> list[tuple[str, str]]:
    """(identidade, linha) de cada caso: a identidade é só o trecho casado, sem espaço e com uma aspa só, para que
    mexer no resto da linha não torne nova a ocorrência antiga."""
    return matches_in(path, code(path, text), rule.pattern)


def new_lines(base: str, head: str, rule: LineRule) -> list[str]:
    """O arquivo inteiro, antes e depois: só é velho o mesmo trecho que já estava no mesmo arquivo (ou no de onde ele
    foi renomeado), mesmo reformatado. Casa também a chamada que ocupa várias linhas."""
    start = git("merge-base", base, head).strip()
    judged = lambda name: not TESTS.search(name) and not rule.allowed.search(name)
    found = []
    for status, before, after in changed(base, head, *rule.paths):
        if status == "D" or not judged(after):
            continue
        # Velha é só a que a regra já julgava: copiar de um teste para a produção é ocorrência nova.
        old: dict[str, int] = {}
        if status != "A" and judged(before):
            for key, _ in matches(before, show(start, before), rule):
                old[key] = old.get(key, 0) + 1
        for key, line in matches(after, show(head, after), rule):
            if old.get(key, 0) > 0:
                old[key] -= 1
            else:
                found.append(f"{after}: {line[:120]}")
    return [] if not found or authorized(base, head, rule.mark) else found


def changed(base: str, head: str, *paths: str) -> list[tuple[str, str, str]]:
    """(estado, caminho antes, caminho depois) de cada arquivo do diff, com renomeação."""
    items = git("diff", "--find-renames", "--name-status", "-z", f"{base}...{head}", "--", *paths).split("\0")
    found, i = [], 0
    while i < len(items) and items[i]:
        status = items[i][0]
        if status in "RC":
            found.append((status, items[i + 1], items[i + 2]))
            i += 3
        else:
            found.append((status, items[i + 1], items[i + 1]))
            i += 2
    return found


def show(rev: str, path: str) -> str:
    """O arquivo naquele commit; binário não tem texto a julgar."""
    text = git("show", f"{rev}:{path}")
    return "" if "\0" in text else text


def changed_files(base: str, head: str, status: str, *paths: str) -> list[str]:
    return git("-c", "core.quotePath=false", "diff", "--find-renames", "--name-only", f"--diff-filter={status}",
               f"{base}...{head}", "--", *paths).splitlines()


def new_web_screens(base: str, head: str) -> list[str]:
    """A web fica com o que já tem: componente novo é recurso novo até o dono dizer o contrário."""
    found = [name for name in changed_files(base, head, "A", "frontend/src/*.svelte") if not TESTS.search(name)]
    return [] if not found or authorized(base, head, "WEB") else found


def raw_keyboard(base: str, head: str) -> list[str]:
    """O import pode ocupar várias linhas: vale o arquivo inteiro, e só o que passou a importar conta."""
    start = git("merge-base", base, head).strip()
    found = [after for status, before, after in changed(base, head, "mobile/*.ts", "mobile/*.tsx")
             if status != "D" and not TESTS.search(after) and KEYBOARD.search(show(head, after))
             and (status == "A" or TESTS.search(before) or not KEYBOARD.search(show(start, before)))]
    return [] if not found or authorized(base, head, "TECLADO") else found


def server_dependents() -> list[str]:
    """Nenhum crate depende do hangar-server: o que ele precisa desce para o hangar-core."""
    root = Path(git("rev-parse", "--show-toplevel").strip())
    found = []
    for manifest in [*sorted(root.glob("crates/*/Cargo.toml")), root / "desktop-native" / "Cargo.toml"]:
        if not manifest.is_file() or manifest.parent.name == SERVER:
            continue
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        for scope in [data, *data.get("target", {}).values()]:
            for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, spec in scope.get(kind, {}).items():
                    if name == SERVER or (isinstance(spec, dict) and spec.get("package") == SERVER):
                        found.append(f"{manifest.relative_to(root).as_posix()} ({kind})")
    return found


def with_mark(mark: str) -> str:
    return f" Com autorização do dono, ponha 'HANGAR_{mark}_AUTORIZADO: <motivo>' na mensagem de um commit."


def main() -> int:
    if len(sys.argv) != 3:
        print("uso: check-rules.py <base> <head>", file=sys.stderr)
        return 2
    base, head = sys.argv[1:]
    broken = [
        ("Linha nova no backend Python",
         "Nada nasce no Python: o lugar é o crates/." + with_mark("PYTHON"), new_python(base, head)),
        ("Crate dependendo do hangar-server",
         "O que o módulo precisa desce para o hangar-core, ou vira trait que o servidor implementa.", server_dependents()),
        ("Tela nova na web",
         "A web (frontend/) fica com o que já tem; recurso novo vai para desktop-native/ e mobile/." + with_mark("WEB"), new_web_screens(base, head)),
        ("KeyboardAvoidingView do react-native",
         "Use o do react-native-keyboard-controller, com automaticOffset." + with_mark("TECLADO"), raw_keyboard(base, head)),
        *((rule.title, rule.help + with_mark(rule.mark), new_lines(base, head, rule)) for rule in LINE_RULES),
        *((rule.title, rule.help + with_mark(rule.mark), new_test_lines(base, head, rule)) for rule in TEST_RULES),
    ]
    failed = False
    for title, help_text, found in broken:
        if not found:
            print(f"ok: {title}: nenhuma")
            continue
        failed = True
        print(f"::error title={title}::{help_text}")
        for item in found[:20]:
            print(f"  {item}")
        if len(found) > 20:
            print(f"  … e mais {len(found) - 20}")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
