#!/usr/bin/env python3
"""Regras do AGENTS.md e de docs/decisoes/ que se conferem pelo diff e pelos Cargo.toml, sem compilar.

Uso: check-rules.py <base> <head>      (compara head com o ancestral comum)
Saída 0 = ok; 1 = regra descumprida; 2 = intervalo ilegível.
"""
import functools
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import NamedTuple

SERVER = "hangar-server"
# O Antigravity ignora o que passa disso em cada arquivo de regras.
AGENTS_MD_LIMIT = 24_000
TESTS = re.compile(r"\.test\.|(^|/)tests?/|/__mocks__/|(^|/)fixtures?(/|\.)|(^|[/_])tests?\.rs$|/cases\.rs$|\.nativeSetup\.|vitest\.config\.|(^|/)tests?[_-]")
COMMENT = re.compile(r"\s*(//|/\*|\*(\s|/|$)|<!--)")
HASH_COMMENT = re.compile(r"\s*#(?!\[)")
HASH_FILES = (".py", ".sh", ".fish", ".ps1", ".yaml", ".yml", ".toml")
JS_TEST_PATHS = ("*.test.ts", "*.test.tsx", "*.test.svelte.ts", "*.test.js", "*.test.mjs", "*.test.cjs")
RUST_TEST_PATHS = ("crates/*.rs", "desktop-native/*.rs", ":!desktop-native/vendor/**")
RUST_CFG_TEST = re.compile(r"#\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^)]*\))\s*\)\s*\]")
RUST_PAUSED = re.compile(r"start_paused\s*=\s*true|\.start_paused\s*\(\s*true\s*\)|tokio::time::pause\s*\(\s*\)")
RUST_TEST_ATTR = re.compile(r"(?m)^[ \t]*#\[(?:tokio::)?test\b")
RUST_ASSERT_CALL = re.compile(r"\b(?:debug_)?assert(?:_eq|_ne)?!\s*\(")
RUST_ELAPSED_CMP = re.compile(r"\.elapsed\s*\(\s*\)\s*(?:\.as_(?:secs|millis|micros|nanos)\w*\(\s*\)\s*)?<=?")
CHAR_LITERAL = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|[^'\n])|[^\\'\n])'")
RAW_STRING_START = re.compile(r'b?r(#*)"')
USE_FAKE_TIMERS = re.compile(r"\buseFakeTimers\s*\(([^)]*)\)")
SET_TIMEOUT_CALL = re.compile(r"\bsetTimeout\s*\(")
JS_NUM_CONST_DECL = re.compile(r"\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::\s*number\s*)?=\s*([^;\n,)]+)")
JS_SCOPE_CALL = re.compile(r"\b(describe|it|test)(?:\.(?:only|skip|concurrent|sequential|todo|for|each))*\s*(?:\(|`)")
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
    # Trecho mais barato que `pattern`, presente em todo arquivo que ela acusa.
    needle: re.Pattern | None = None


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
    # Para quem julga o texto sem comentários: trecho de uma linha só, que o arquivo cru tem sempre que a regra acusa
    # (a `pattern` pode só casar depois de sair um comentário do meio dela).
    needle: re.Pattern | None = None


LINE_RULES = (
    LineRule(
        "NOME_ANTIGO", "Nome antigo (claude-pocket)",
        "O nome antigo só existe em ponte de compatibilidade: escreva com o nome novo e não leia o antigo.",
        ("*", ":!*.md"), re.compile(r"[\w.:/-]*claude[-_]pocket[\w.:/-]*", re.I), re.compile(r"^scripts/(test_)?check[-_]rules\.py$"),
        needle=re.compile(r"claude[-_]pocket", re.I)),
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
        "A abertura de sessão passa por hangar-terminal-launch e session_open. Os outros módulos mandam um SessionOpenRequest. O tmux privado (-L) da ligação do agy não é sessão do usuário e fica em hangar-antigravity/src/call.rs.",
        ("crates/*.rs",), re.compile(r"['\"]([^'\"\n]*\s)?new-session(?![\w-])"),
        re.compile(r"^crates/(?:hangar-(?:server|session-base)/src/session_open/|hangar-terminal-launch/src/lib\.rs$|hangar-antigravity/src/call\.rs$)")),
)

TEST_RULES = (
    TestRule(
        "TESTE_RELOGIO", "Relógio real em teste JS/TS",
        "Use vi.useFakeTimers() + vi.setSystemTime(...) ou timestamp fixo em vez de Date.now()/new Date() em testes.",
        JS_TEST_PATHS,
        re.compile(r"\bDate\.now\(\)|\bnew Date\(\s*\)"),
        re.compile(r"^scripts/(test_)?check[-_]rules\.py$"),
        safe_kind="js_date",
        needle=re.compile(r"Date\.now\(\)|new Date\(")),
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
        scanner="set_timeout",
        needle=re.compile(r"setTimeout")),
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
        None,
        re.compile(r"(?!)"),
        safe_kind="rust_paused",
        scanner="rust_wall_clock",
        needle=re.compile(r"\.elapsed")),
    TestRule(
        "TESTE_SKIP", "Teste pulado ou #[ignore] sem motivo",
        "Não introduza it.skip/describe.skip, @pytest.mark.skip/@unittest.skip sem motivo ou #[ignore] sem justificativa (#[ignore = \"...\"]).",
        (*JS_TEST_PATHS, *RUST_TEST_PATHS, "*.py"),
        re.compile(
            r"\b(?:it|test|describe)\.skip\b"
            r"|#\[\s*ignore\s*(?:\(\s*\)|=\s*[\"']\s*[\"'])?\s*\]"
            r"|@(?:pytest\.mark|unittest)\.skip\b(?:\s*\(\s*(?:reason\s*=\s*)?(?:[\"']\s*[\"'])?\s*\))?(?!\s*\()"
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


# Só leitura: a mesma chamada (show, merge-base) se repete entre as regras.
@functools.cache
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


def strip_inline_comment(line: str, is_hash: bool, is_rust: bool = False) -> str:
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
        if is_rust and ch == "'":
            lit = CHAR_LITERAL.match(line, i)
            if lit:
                i = lit.end()
                continue
            i += 1
            continue
        if ch in ('"',) or (not is_rust and ch in ("'", "`")):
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


@functools.cache
def strip_comments(path: str, text: str) -> str:
    is_hash = path.endswith(HASH_FILES)
    is_rust = path.endswith(".rs")
    comment = HASH_COMMENT if is_hash else COMMENT
    return "\n".join("" if comment.match(line) else strip_inline_comment(line, is_hash, is_rust) for line in text.splitlines())


def _skip_rust_literal(text: str, i: int) -> int | None:
    """Se `text[i]` iniciar literal de char, string ou raw string em Rust, devolve o índice logo após o término."""
    n = len(text)
    ch = text[i]
    if ch == "'":
        lit = CHAR_LITERAL.match(text, i)
        return lit.end() if lit else None
    if ch in ("r", "b") and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
        raw = RAW_STRING_START.match(text, i)
        if raw:
            closing = '"' + raw.group(1)
            end = text.find(closing, raw.end())
            return n if end < 0 else end + len(closing)
    if ch == '"':
        j = i + 1
        while j < n:
            if text[j] == "\\" and j + 1 < n:
                j += 2
                continue
            if text[j] == '"':
                return j + 1
            j += 1
        return n
    return None


def _skip_rust_block_comment(text: str, i: int) -> int:
    """Pula comentário `/* ... */` (com aninhamento do Rust) começando em `i`."""
    n = len(text)
    depth = 1
    i += 2
    while i < n and depth > 0:
        if i + 1 < n and text[i:i + 2] == "/*":
            depth += 1
            i += 2
        elif i + 1 < n and text[i:i + 2] == "*/":
            depth -= 1
            i += 2
        else:
            i += 1
    return i


def _scan_rust_item_end(text: str, start: int) -> int:
    """Encontra o fim de um item Rust que começa em um atributo `#[...]` em `start`."""
    n = len(text)
    i = start
    # Pula o atributo inicial e atributos irmãos `#[...]` até o item anotado.
    while i < n:
        while i < n and text[i] in " \t\r\n":
            i += 1
        if i + 1 < n and text[i:i + 2] == "//":
            nl = text.find("\n", i)
            i = n if nl < 0 else nl + 1
            continue
        if i + 1 < n and text[i:i + 2] == "/*":
            i = _skip_rust_block_comment(text, i)
            continue
        if i + 1 < n and text[i:i + 2] == "#[":
            depth = 0
            while i < n:
                lit_end = _skip_rust_literal(text, i)
                if lit_end is not None:
                    i = lit_end
                    continue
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
    # Acompanha o item até `{ ... }` balanceado, ou até `;`/`,` fora de `(...)`, `[...]` e `<...>`.
    brace_depth = 0
    paren_depth = 0
    bracket_depth = 0
    angle_depth = 0
    in_block = False
    while i < n:
        if i + 1 < n and text[i:i + 2] == "//":
            nl = text.find("\n", i)
            i = n if nl < 0 else nl + 1
            continue
        if i + 1 < n and text[i:i + 2] == "/*":
            i = _skip_rust_block_comment(text, i)
            continue
        lit_end = _skip_rust_literal(text, i)
        if lit_end is not None:
            i = lit_end
            continue
        ch = text[i]
        if not in_block and ch == "-" and i + 1 < n and text[i + 1] == ">":
            i += 2
            continue
        if ch == "{":
            brace_depth += 1
            in_block = True
        elif ch == "}":
            if brace_depth > 0:
                brace_depth -= 1
                if in_block and brace_depth == 0:
                    return i + 1
        elif not in_block:
            if ch == "(":
                paren_depth += 1
            elif ch == ")" and paren_depth > 0:
                paren_depth -= 1
            elif ch == "[":
                bracket_depth += 1
            elif ch == "]" and bracket_depth > 0:
                bracket_depth -= 1
            elif ch == "<":
                angle_depth += 1
            elif ch == ">" and angle_depth > 0:
                angle_depth -= 1
            elif ch in (";", ",") and paren_depth == 0 and bracket_depth == 0 and angle_depth == 0:
                return i + 1
        i += 1
    return n


def rust_test_blocks(text: str) -> str:
    """Extrai apenas os itens/blocos anotados com `#[cfg(test)]` ou `#[cfg(all(test, ...))]`, sem englobar produção."""
    blocks: list[str] = []
    pos = 0
    for m in RUST_CFG_TEST.finditer(text):
        if m.start() < pos:
            continue
        line_start = text.rfind("\n", 0, m.start()) + 1
        if COMMENT.match(text[line_start:m.start()]):
            continue
        end = _scan_rust_item_end(text, m.start())
        blocks.append(text[m.start():end])
        pos = end
    return "\n".join(blocks)


@functools.cache
def test_code(path: str, text: str) -> str:
    """Trecho de teste de um arquivo: o arquivo todo se for de teste, ou só blocos #[cfg(test)] em .rs."""
    if TESTS.search(path):
        return text
    if path.endswith(".rs"):
        return rust_test_blocks(text)
    return ""


def js_fake_timers_covers_clean(clean: str, target: str) -> bool:
    if target == "Date" and re.search(r"\bsetSystemTime\s*\(|spyOn\s*\(\s*Date\b", clean):
        return True
    for m in USE_FAKE_TIMERS.finditer(clean):
        args = m.group(1)
        if "toFake" not in args:
            return True
        if re.search(rf"['\"]{target}['\"]", args):
            return True
    return False


def parse_js_number(expr: str) -> float | None:
    """Converte literal numérico JS (decimal, hex, octal, binário, float, científico, com `_`) em float."""
    s = expr.strip()
    if s.startswith("+"):
        s = s[1:].strip()
    if not s:
        return None
    s = re.sub(r"(?<=[0-9a-fA-F])_(?=[0-9a-fA-F])", "", s)
    if "_" in s:
        return None
    try:
        if re.fullmatch(r"0[xX][0-9a-fA-F]+", s):
            return float(int(s, 16))
        if re.fullmatch(r"0[oO][0-7]+", s):
            return float(int(s, 8))
        if re.fullmatch(r"0[bB][01]+", s):
            return float(int(s, 2))
        if re.fullmatch(r"(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?", s):
            return float(s)
    except ValueError:
        return None
    return None


def collect_js_numeric_consts(clean: str) -> list[tuple[int, str, float]]:
    consts: list[tuple[int, str, float]] = []
    for m in JS_NUM_CONST_DECL.finditer(clean):
        val = parse_js_number(m.group(2))
        if val is not None:
            consts.append((m.start(), m.group(1), val))
    return consts


def _skip_js_literal_or_comment(text: str, i: int) -> int | None:
    """Pula string, template literal ou comentário de bloco JS começando em `i`."""
    n = len(text)
    ch = text[i]
    if ch == "/" and i + 1 < n and text[i + 1] == "*":
        end = text.find("*/", i + 2)
        return n if end < 0 else end + 2
    if ch in ("'", '"'):
        j = i + 1
        while j < n:
            if text[j] == "\\" and j + 1 < n:
                j += 2
                continue
            if text[j] == ch:
                return j + 1
            j += 1
        return n
    if ch == "`":
        j = i + 1
        while j < n:
            if text[j] == "\\" and j + 1 < n:
                j += 2
                continue
            if text[j] == "$" and j + 1 < n and text[j + 1] == "{":
                j = _find_matching_delim(text, j + 1, "{", "}")
                continue
            if text[j] == "`":
                return j + 1
            j += 1
        return n
    return None


def _find_matching_delim(text: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    """A partir de `text[open_idx] == open_ch`, devolve o índice logo após o `close_ch` correspondente."""
    n = len(text)
    depth = 1
    i = open_idx + 1
    while i < n and depth > 0:
        skipped = _skip_js_literal_or_comment(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text[i] == open_ch:
            depth += 1
        elif text[i] == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return n


def _split_js_scope(
    clean: str,
    start: int,
    end: int,
    target: str,
    inherited_safe: bool,
    outer_consts: dict[str, float],
) -> list[tuple[str, bool, dict[str, float]]]:
    """Separa `describe`/`it`/`test` em blocos com isenção de fake timers restrita ao escopo que a configura."""
    spans: list[tuple[str, int, int, int | None]] = []
    i = start
    depth = 0
    while i < end:
        skipped = _skip_js_literal_or_comment(clean, i)
        if skipped is not None:
            i = min(skipped, end)
            continue
        ch = clean[i]
        if ch in "([{":
            depth += 1
            i += 1
            continue
        if ch in ")]}":
            if depth > 0:
                depth -= 1
            i += 1
            continue
        if depth == 0 and ch in ("d", "i", "t"):
            prev = clean[i - 1] if i > start else ""
            if prev not in (".", "$", "_") and not prev.isalnum():
                m = JS_SCOPE_CALL.match(clean, i, end)
                if m:
                    kind = m.group(1)
                    open_idx = m.end() - 1
                    if clean[open_idx] == "`":
                        after_first = min(_skip_js_literal_or_comment(clean, open_idx) or end, end)
                    else:
                        after_first = min(_find_matching_delim(clean, open_idx, "(", ")"), end)
                    call_end = after_first
                    last_open_paren = open_idx if clean[open_idx] == "(" else None
                    # `.each(...)("nome", fn)` / `.for(...)("nome", fn)` têm um segundo grupo `(...)`.
                    k = after_first
                    while k < end and clean[k] in " \t\r\n":
                        k += 1
                    if k < end and clean[k] == "(" and (".each" in clean[i:open_idx] or ".for" in clean[i:open_idx]):
                        last_open_paren = k
                        call_end = min(_find_matching_delim(clean, k, "(", ")"), end)
                    spans.append((kind, i, call_end, last_open_paren))
                    i = call_end
                    continue
        i += 1

    # Tudo fora de `describe`/`it`/`test` no escopo atual (inclui `beforeEach`/`beforeAll` e topo do arquivo).
    preamble_parts: list[str] = []
    cur = start
    for _, s, e, _ in spans:
        preamble_parts.append(clean[cur:s])
        cur = e
    preamble_parts.append(clean[cur:end])
    preamble = "\n".join(preamble_parts)

    scope_consts = dict(outer_consts)
    for _, name, val in collect_js_numeric_consts(preamble):
        scope_consts[name] = val
    scope_safe = inherited_safe or js_fake_timers_covers_clean(preamble, target)

    chunks: list[tuple[str, bool, dict[str, float]]] = []
    cur = start
    for kind, s, e, paren_idx in spans:
        if cur < s:
            chunks.append((clean[cur:s], scope_safe, scope_consts))
        if kind == "describe" and paren_idx is not None:
            # Encontra o corpo `{ ... }` do callback no nível superior dos argumentos do `describe(...)`.
            body_open = -1
            body_close = -1
            j = paren_idx + 1
            inner_depth = 0
            while j < e - 1:
                skipped = _skip_js_literal_or_comment(clean, j)
                if skipped is not None:
                    j = min(skipped, e - 1)
                    continue
                c = clean[j]
                if c == "{" and inner_depth == 0:
                    body_open = j
                    body_close = min(_find_matching_delim(clean, j, "{", "}"), e)
                    j = body_close
                    continue
                if c in "([{":
                    inner_depth += 1
                elif c in ")]}" and inner_depth > 0:
                    inner_depth -= 1
                j += 1
            if body_open >= 0 and body_close > body_open + 1:
                chunks.append((clean[s:body_open], scope_safe, scope_consts))
                chunks.extend(_split_js_scope(clean, body_open + 1, body_close - 1, target, scope_safe, scope_consts))
                chunks.append((clean[body_close:e], scope_safe, scope_consts))
            else:
                chunks.append((clean[s:e], scope_safe, scope_consts))
        else:
            span_text = clean[s:e]
            is_safe = scope_safe or js_fake_timers_covers_clean(span_text, target)
            chunks.append((span_text, is_safe, scope_consts))
        cur = e
    if cur < end:
        chunks.append((clean[cur:end], scope_safe, scope_consts))
    return chunks


def find_nonzero_set_timeouts(
    path: str,
    snippet: str,
    outer_consts: dict[str, float] | None = None,
    already_clean: bool = False,
) -> list[tuple[str, str]]:
    """Scanner balanceado de `setTimeout(cb, delay)` (multilinha, outras bases ou constante local) quando `delay > 0`."""
    clean = snippet if already_clean else strip_comments(path, snippet)
    local_consts = collect_js_numeric_consts(clean)
    found: list[tuple[str, str]] = []
    n = len(clean)
    for m in SET_TIMEOUT_CALL.finditer(clean):
        i = m.end()
        depth = 0
        comma = -1
        arg2_end = -1
        while i < n:
            skipped = _skip_js_literal_or_comment(clean, i)
            if skipped is not None:
                i = skipped
                continue
            ch = clean[i]
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                if depth == 0:
                    if comma >= 0:
                        arg2_end = i
                    break
                depth -= 1
            elif ch == "," and depth == 0:
                if comma < 0:
                    comma = i
                else:
                    arg2_end = i
                    break
            i += 1
        if comma < 0 or arg2_end < 0:
            continue
        arg2 = clean[comma + 1:arg2_end].strip()
        if not arg2:
            continue
        val = parse_js_number(arg2)
        if val is None and re.fullmatch(r"[A-Za-z_$][\w$]*", arg2):
            for pos, name, cval in reversed(local_consts):
                if name == arg2 and pos < m.start():
                    val = cval
                    break
            if val is None and outer_consts:
                val = outer_consts.get(arg2)
        if val is None or val <= 0:
            continue
        line_start = clean.rfind("\n", 0, m.start()) + 1
        line_end = clean.find("\n", m.start())
        line = clean[line_start:line_end if line_end >= 0 else len(clean)]
        found.append((f"setTimeout:{arg2}", " ".join(line.split())))
    return found


def find_rust_wall_clock(path: str, snippet: str) -> list[tuple[str, str]]:
    """Scanner balanceado de `assert!(... .elapsed() < ...)` (uma ou várias linhas), preservando `while`."""
    clean = strip_comments(path, snippet)
    found: list[tuple[str, str]] = []
    n = len(clean)
    for m in RUST_ASSERT_CALL.finditer(clean):
        i = m.end()
        depth = 1
        while i < n and depth > 0:
            if i + 1 < n and clean[i:i + 2] == "/*":
                i = _skip_rust_block_comment(clean, i)
                continue
            lit_end = _skip_rust_literal(clean, i)
            if lit_end is not None:
                i = lit_end
                continue
            if clean[i] == "(":
                depth += 1
            elif clean[i] == ")":
                depth -= 1
            i += 1
        if depth != 0:
            continue
        body = clean[m.end():i - 1]
        hit = RUST_ELAPSED_CMP.search(body)
        if not hit:
            continue
        key = "assert_elapsed:" + re.sub(r"\s+", "", hit.group())
        found.append((key, " ".join(clean[m.start():i].split())))
    return found


def matches_in(path: str, snippet: str, pattern: re.Pattern, already_clean: bool = False) -> list[tuple[str, str]]:
    found = []
    is_hash = path.endswith(HASH_FILES)
    is_rust = path.endswith(".rs")
    comment = HASH_COMMENT if is_hash else COMMENT
    for match in pattern.finditer(snippet):
        start, end = snippet.rfind("\n", 0, match.start()) + 1, snippet.find("\n", match.start())
        line = snippet[start:end if end >= 0 else len(snippet)]
        if not already_clean:
            if comment.match(line):
                continue
            code_part = strip_inline_comment(line, is_hash, is_rust)
            if match.start() - start >= len(code_part):
                continue
        found.append((re.sub(r"\s+", "", re.sub(r"[\"`]", "'", match.group())), " ".join(line.split())))
    return found


@functools.cache
def _scan_rust_test_chunks(path: str, snippet: str) -> tuple[tuple[str, bool], ...]:
    """Separa cada `#[test]` / `#[tokio::test]` com fim balanceado para que helpers seguintes não herdem `start_paused`."""
    chunks: list[tuple[str, bool]] = []
    pos = 0
    for m in RUST_TEST_ATTR.finditer(snippet):
        if m.start() < pos:
            continue
        line_start = snippet.rfind("\n", 0, m.start()) + 1
        if COMMENT.match(snippet[line_start:m.start()]):
            continue
        if pos < m.start():
            chunks.append((snippet[pos:m.start()], False))
        end = _scan_rust_item_end(snippet, m.start())
        test_src = snippet[m.start():end]
        is_paused = bool(RUST_PAUSED.search(strip_comments(path, test_src)))
        chunks.append((test_src, is_paused))
        pos = end
    if pos < len(snippet):
        chunks.append((snippet[pos:], False))
    return tuple(chunks)


def test_rule_matches_tagged(path: str, snippet: str, rule: TestRule) -> list[tuple[str, str, bool]]:
    """Retorna `(chave, linha, contexto_seguro)` de todas as ocorrências, para casar base e head antes de descartar isenções."""
    if rule.safe_kind in ("js_date", "js_timeout"):
        target = "Date" if rule.safe_kind == "js_date" else "setTimeout"
        clean = strip_comments(path, snippet)
        tagged: list[tuple[str, str, bool]] = []
        for chunk, is_safe, consts in _split_js_scope(clean, 0, len(clean), target, False, {}):
            if not chunk.strip():
                continue
            if rule.scanner == "set_timeout":
                items = find_nonzero_set_timeouts(path, chunk, outer_consts=consts, already_clean=True)
            else:
                assert rule.pattern is not None
                items = matches_in(path, chunk, rule.pattern, already_clean=True)
            tagged.extend((k, line, is_safe) for k, line in items)
        return tagged
    if rule.safe_kind == "rust_paused":
        tagged = []
        for chunk, is_paused in _scan_rust_test_chunks(path, snippet):
            if not chunk.strip():
                continue
            if rule.scanner == "rust_wall_clock":
                items = find_rust_wall_clock(path, chunk)
            else:
                assert rule.pattern is not None
                items = matches_in(path, chunk, rule.pattern)
            tagged.extend((k, line, is_paused) for k, line in items)
        return tagged
    if rule.scanner == "set_timeout":
        return [(k, line, False) for k, line in find_nonzero_set_timeouts(path, snippet)]
    if rule.scanner == "rust_wall_clock":
        return [(k, line, False) for k, line in find_rust_wall_clock(path, snippet)]
    assert rule.pattern is not None
    return [(k, line, False) for k, line in matches_in(path, snippet, rule.pattern)]


def new_test_lines(base: str, head: str, rule: TestRule) -> list[str]:
    """Como `new_lines`, mas julgando apenas código de teste (arquivos de teste e blocos #[cfg(test)])."""
    start = git("merge-base", base, head).strip()
    found = []
    for status, before, after in changed(base, head, *rule.paths):
        if status == "D" or rule.allowed.search(after):
            continue
        text = show(head, after)
        # Só o depois acusa: sem o trecho nele, nada a julgar.
        if not (rule.needle or rule.pattern).search(text):
            continue
        after_snippet = test_code(after, text)
        if not after_snippet:
            continue
        before_safe_exact: dict[tuple[str, str], int] = {}
        before_safe_by_key: dict[str, int] = {}
        before_unsafe_by_key: dict[str, int] = {}
        if status != "A" and not rule.allowed.search(before):
            before_snippet = test_code(before, show(start, before))
            if before_snippet:
                for key, line, is_safe in test_rule_matches_tagged(before, before_snippet, rule):
                    if is_safe:
                        before_safe_exact[(key, line)] = before_safe_exact.get((key, line), 0) + 1
                        before_safe_by_key[key] = before_safe_by_key.get(key, 0) + 1
                    else:
                        before_unsafe_by_key[key] = before_unsafe_by_key.get(key, 0) + 1
        after_items = test_rule_matches_tagged(after, after_snippet, rule)
        # 1. Ocorrências ainda seguras no head consomem primeiro o crédito seguro da base
        #    (impede que um sleep antigo em teste pausado vire crédito para um novo teste não pausado).
        for key, line, is_safe in after_items:
            if not is_safe:
                continue
            if before_safe_exact.get((key, line), 0) > 0:
                before_safe_exact[(key, line)] -= 1
                before_safe_by_key[key] -= 1
            elif before_safe_by_key.get(key, 0) > 0:
                before_safe_by_key[key] -= 1
            elif before_unsafe_by_key.get(key, 0) > 0:
                before_unsafe_by_key[key] -= 1
        # 2. Ocorrências fora de contexto seguro no head só são dispensadas por crédito não seguro pré-existente
        #    ou pela mesma linha intocada cuja configuração de pausa/fake-timers foi removida.
        for key, line, is_safe in after_items:
            if is_safe:
                continue
            if before_unsafe_by_key.get(key, 0) > 0:
                before_unsafe_by_key[key] -= 1
            elif before_safe_exact.get((key, line), 0) > 0 and before_safe_by_key.get(key, 0) > 0:
                before_safe_exact[(key, line)] -= 1
                before_safe_by_key[key] -= 1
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
        text = show(head, after)
        if not (rule.needle or rule.pattern).search(text):
            continue
        # Velha é só a que a regra já julgava: copiar de um teste para a produção é ocorrência nova.
        old: dict[str, int] = {}
        if status != "A" and judged(before):
            for key, _ in matches(before, show(start, before), rule):
                old[key] = old.get(key, 0) + 1
        for key, line in matches(after, text, rule):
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


@functools.cache
def blob_reader() -> subprocess.Popen:
    # Um processo para todos os arquivos: abrir um `git show` por arquivo pesa em PR grande.
    return subprocess.Popen(["git", "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)


def read_blob(spec: str) -> str | None:
    """O texto como o `git()` devolveria; None quando não é um arquivo legível por aqui."""
    # O `cat-file` lê um nome por linha e descarta o \r do fim.
    if "\n" in spec or spec.endswith("\r"):
        return None
    reader = blob_reader()
    reader.stdin.write(f"{spec}\n".encode())
    reader.stdin.flush()
    header = re.fullmatch(rb"\w+ (\w+) (\d+)\n", reader.stdout.readline())
    if not header:
        return None
    size = int(header[2])
    data = reader.stdout.read(size + 1)
    # Objeto danificado: o cabeçalho sai inteiro e o conteúdo, cortado.
    if header[1] != b"blob" or len(data) != size + 1:
        return None
    return data[:-1].decode("utf-8", "replace").replace("\r\n", "\n").replace("\r", "\n")


@functools.cache
def show(rev: str, path: str) -> str:
    """O arquivo naquele commit; binário não tem texto a julgar."""
    text = read_blob(f"{rev}:{path}")
    if text is None:
        # O `git show` dá o erro e a saída 2 de sempre.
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


def server_dependents(head: str) -> list[str]:
    """Nenhum crate depende do hangar-server: o que ele precisa desce para o hangar-core. Lê a ponta, não a árvore."""
    found = []
    files = git("-c", "core.quotePath=false", "ls-tree", "-r", "--name-only", head, "--", "crates", "desktop-native/Cargo.toml")
    for manifest in sorted(re.findall(r"(?m)^(?:crates/[^/\n]+|desktop-native)/Cargo\.toml$", files)):
        if manifest == f"crates/{SERVER}/Cargo.toml":
            continue
        data = tomllib.loads(show(head, manifest))
        for scope in [data, *data.get("target", {}).values()]:
            for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, spec in scope.get(kind, {}).items():
                    if name == SERVER or (isinstance(spec, dict) and spec.get("package") == SERVER):
                        found.append(f"{manifest} ({kind})")
    return found


def agents_md_over(head: str) -> list[str]:
    """Lê a ponta, não a árvore."""
    entry = git("ls-tree", "-l", head, "--", "AGENTS.md").split()
    if entry and entry[0] == "120000":
        return ["AGENTS.md é link: o tamanho medido seria o do caminho, não o do conteúdo"]
    size = int(entry[3]) if entry else 0
    return [f"AGENTS.md: {size} bytes"] if size > AGENTS_MD_LIMIT else []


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
         "O que o módulo precisa desce para o hangar-core, ou vira trait que o servidor implementa.", server_dependents(head)),
        ("AGENTS.md grande demais",
         f"Acima de {AGENTS_MD_LIMIT} bytes o Antigravity não lê o resto: a regra de uma área vai para "
         '"Regras vigentes" de docs/decisoes/<área>.md.', agents_md_over(head)),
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
