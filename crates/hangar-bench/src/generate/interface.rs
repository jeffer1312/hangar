//! Interface esperada por uma sessão do Hangar, como a bancada abre os competidores, mas fora do runner: nada vai
//! para `runs/` nem para o histórico da estimativa. A sessão trabalha numa cópia da partida com o pedido, os testes
//! escondidos e o diff da solução ao lado, e só devolve o texto; quem confere e grava o `interface.md` é o gerador.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use hangar_costs::pricing::{Pricing, custo};
use regex::Regex;

use super::draft::{self, DraftInfo, InterfaceInfo};
use crate::copy;
use crate::driver::{self, BenchEnv, Driver, OpenSpec};
use crate::runner::{self, AgentEnd, Timing};
use crate::suite::{Case, Competitor};
use crate::usage;

/// Pasta, dentro da cópia, com o que a sessão lê e o caso não entrega ao competidor.
const SIDE: &str = "_interface";
const HEADING: &str = "## Interface esperada";
const AGENT_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Resposta típica de uma seção de interface: base da estimativa mínima.
const OUTPUT_TOKENS: i64 = 2_000;
/// Palavras que abrem uma declaração ou uma rota: assinatura sem pontuação de código começa por uma delas.
const DECLARATION_WORDS: &[&str] = &[
    "export", "default", "async", "function", "def", "class", "interface", "type", "enum", "struct", "trait", "fn", "pub", "const", "let",
    "var", "static", "public", "protected", "internal", "abstract", "record", "func", "impl", "module", "namespace", "declare", "GET",
    "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS",
];

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`((?:[^`\\\n]|\\.)*)`"#).expect("regex fixa"));
/// Nomes de parâmetro separados por vírgula, como no `pytest.mark.parametrize`: repetem a assinatura, não são valor.
static NAME_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w+(\s*,\s*\w+)+$").expect("regex fixa"));
/// Tipos e palavras de declaração que o teste cita entre aspas (`typeof x === 'function'`, `method: 'POST'`) e a
/// assinatura usa como código.
const CODE_WORDS: &[&str] = &[
    "number", "string", "boolean", "function", "object", "undefined", "symbol", "bigint", "null", "true", "false", "int", "float", "str",
    "bool", "dict", "list", "tuple", "None", "True", "False",
];
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").expect("regex fixa"));

pub(crate) fn prompt() -> String {
    format!(
        "Escreva a seção \"Interface esperada\" de uma tarefa de programação. O código desta pasta é o de antes da tarefa. \
Em {SIDE}/prompt.md está o pedido que quem fizer a tarefa vai receber; em {SIDE}/tests/, os testes que vão avaliar o trabalho; \
em {SIDE}/solution.patch, a solução de referência.\n\n\
O pedido já diz o que fazer. A interface só completa onde fica e como se chama cada coisa que os testes importam ou chamam e \
que o pedido não nomeia: export, função, classe, componente, rota (método e caminho) e tipo.\n\n\
Responda com a linha \"{HEADING}\" e, abaixo dela, uma linha por item no formato `arquivo: assinatura`, por exemplo \
`src/precos.ts: export function aplicar(total: number, codigo: string): number` ou `api/rotas.py: POST /pedidos`. \
Nada além dessas linhas: sem prosa, sem valores (texto entre aspas, números, mensagens), sem dizer o que o código faz ou o \
que os testes conferem. Sem nada a listar, responda só o título. Não copie trechos da solução nem dos testes, não cite a \
pasta {SIDE} e não altere arquivos."
    )
}

/// Estimativa mínima: tudo que a sessão precisa ler, uma vez, mais uma resposta típica, pela tabela de custos.
/// Leitura repetida e cache ficam de fora: o custo real costuma ser maior.
pub(crate) fn minimum_usd(case: &Case, patch_bytes: usize, model: &str, pricing: &Pricing) -> Option<f64> {
    let hidden = case.hidden.iter().map(|path| case.dir.join("hidden").join(path));
    let read: u64 = hidden.chain([case.dir.join("prompt.md")]).filter_map(|path| std::fs::metadata(path).ok()).map(|meta| meta.len()).sum();
    #[allow(clippy::cast_possible_wrap, reason = "tamanho de arquivos de teste, muito abaixo de i64::MAX")]
    let input = ((read as usize + patch_bytes + prompt().len()) / 4) as i64;
    pricing.rate_for(model).map(|rate| custo(&rate, input, OUTPUT_TOKENS, 0, 0).iter().sum())
}

/// Média do custo real das interfaces já geradas nesta suíte.
pub(crate) fn previous_mean(suite: &crate::suite::Suite) -> Option<(f64, usize)> {
    let costs: Vec<f64> = super::review::drafts(suite)
        .into_iter()
        .filter_map(|(_, info)| info.ok()?.interface?.cost_usd)
        .collect();
    #[allow(clippy::cast_precision_loss, reason = "poucos rascunhos")]
    (!costs.is_empty()).then(|| (costs.iter().sum::<f64>() / costs.len() as f64, costs.len()))
}

/// Nome da sessão da interface de um caso: quem interrompe fecha por ele.
pub(crate) fn session_name(case: &Case) -> String {
    format!("bench-iface-{}", crate::record::session_safe(&case.id))
}

/// O que a sessão lê ao lado da partida, nos caminhos que o [`prompt`] cita: o pedido, os testes escondidos e a solução.
pub(crate) fn fill_side(case: &Case, side: &Path) -> Result<(), String> {
    let tests = side.join("tests");
    std::fs::create_dir_all(&tests).map_err(|error| format!("{}: {error}", tests.display()))?;
    copy::overlay(&case.dir.join("hidden"), &case.hidden, &tests).map_err(|error| error.to_string())?;
    for (from, name) in [(case.dir.join("prompt.md"), "prompt.md"), (case.solution_patch(), "solution.patch")] {
        std::fs::copy(&from, side.join(name)).map_err(|error| format!("{}: {error}", from.display()))?;
    }
    Ok(())
}

/// Roda a sessão e grava `interface.md` e o custo no `draft.toml`.
///
/// # Errors
///
/// Cópia, abertura, sessão que não termina ou resposta recusada por [`accept`].
#[allow(clippy::too_many_arguments, reason = "um passo só, chamado de um lugar")]
pub(crate) async fn generate<D: Driver>(
    driver: &D,
    clone: &Path,
    case: &Case,
    info: &mut DraftInfo,
    competitor: &Competitor,
    pricing: &Pricing,
    forbidden: &[String],
    work: &Path,
) -> Result<(), String> {
    let literals = test_literals(&case.dir.join("hidden"), &case.hidden)?;
    let copy = copy::prepare(clone, case, &work.join("agent")).await.map_err(|error| error.to_string())?;
    fill_side(case, &copy.dir.join(SIDE))?;
    let name = session_name(case);
    let cwd = copy.dir.to_string_lossy().into_owned();
    let prompt = prompt();
    let body = driver::open_body(&OpenSpec { name: &name, cwd: &cwd, competitor, env: BenchEnv::Clean, prompt: &prompt, isolation: None });
    let opened = driver.open(body).await.map_err(|error| format!("abertura da sessão: {error}"))?;
    let mut jsonl = opened.jsonl.clone();
    let end = runner::wait(driver, &opened.name, AGENT_TIMEOUT, &Timing::REAL, &mut jsonl).await;
    runner::settle_transcript(driver, &opened.name, &Timing::REAL, &mut jsonl).await;
    let history = driver.history(&opened.name).await;
    let _ = driver.close(&opened.name).await;
    if !matches!(end, AgentEnd::Done) {
        return Err(format!("a sessão não terminou normalmente: {}", end.label()));
    }
    let reply = driver::last_reply(&history.map_err(|error| format!("conversa da sessão: {error}"))?);
    let section = accept(&reply, forbidden, &literals)?;
    let file = case.dir.join("interface.md");
    std::fs::write(&file, section).map_err(|error| format!("{}: {error}", file.display()))?;
    let cost = match jsonl {
        Some(transcript) => usage::read(competitor.harness, Path::new(&transcript), competitor.engine.is_some(), pricing).map_err(|error| format!("transcript ilegível: {error}")),
        None => Err("a sessão não mostrou o transcript".to_owned()),
    };
    info.interface = Some(match cost {
        Ok(usage) => InterfaceInfo { competitor: competitor.id.clone(), model: usage.effective.model, cost_usd: usage.cost.usd, cost_error: None },
        Err(error) => InterfaceInfo { competitor: competitor.id.clone(), model: None, cost_usd: None, cost_error: Some(error) },
    });
    draft::write_info(&case.dir, info)
}

/// A seção que vai para o `interface.md`: o título e uma linha `arquivo: assinatura` por item, sem marcador de lista
/// nem crase.
///
/// # Errors
///
/// O motivo da recusa: título ausente, a pasta lateral citada, termo de `forbidden_in_prompt`, linha fora do formato,
/// prosa no lugar da assinatura ou texto literal dos testes escondidos.
fn accept<'a>(reply: &'a str, forbidden: &[String], literals: &BTreeSet<String>) -> Result<String, String> {
    let again = "rode de novo ou escreva à mão";
    let Some(at) = reply.find(HEADING) else { return Err(format!("a resposta não traz \"{HEADING}\"")) };
    let text = &reply[at + HEADING.len()..];
    if text.contains(SIDE) {
        return Err(format!("a resposta cita a pasta {SIDE}; {again}"));
    }
    if let Some(term) = forbidden.iter().find(|term| text.contains(term.as_str())) {
        return Err(format!("a resposta contém {term:?}, proibido por forbidden_in_prompt; {again}"));
    }
    let mut items = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("```")) {
        let item = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
        let trim = |text: &'a str| text.trim_matches(|char: char| char == '`' || char.is_whitespace());
        let parts = item.split_once(": ").map(|(path, signature)| (trim(path), trim(signature)));
        let file_like = |path: &str| path.contains(['/', '.']) && !path.contains(char::is_whitespace);
        let Some((path, signature)) = parts.filter(|(path, signature)| file_like(path) && signature.contains(char::is_alphabetic)) else {
            return Err(format!("linha fora do formato `arquivo: assinatura`: {line:?}; {again}"));
        };
        if !looks_like_code(signature) {
            return Err(format!("a linha traz prosa no lugar da assinatura: {line:?}; {again}"));
        }
        if let Some(literal) = leaked(signature, literals) {
            return Err(format!("a linha {line:?} contém {literal:?}, texto entre aspas dos testes escondidos; {again}"));
        }
        items.push(format!("{path}: {signature}"));
    }
    Ok(if items.is_empty() { format!("{HEADING}\n") } else { format!("{HEADING}\n\n{}\n", items.join("\n")) })
}

/// Assinatura tem pontuação de código, começa por palavra de declaração ou de rota, ou é um nome só.
fn looks_like_code(signature: &str) -> bool {
    let first = signature.split_whitespace().next().unwrap_or_default();
    signature.contains(['(', '<', '{', '[', '=', '|', ':']) || DECLARATION_WORDS.contains(&first) || !signature.contains(char::is_whitespace)
}

/// Texto entre aspas nos testes escondidos que a assinatura não pode trazer. Ficam de fora o curto (menos de 3
/// caracteres), caminho sem espaço (import, rota), lista de nomes de parâmetro, tipo ou palavra de declaração e palavra
/// que os testes também usam fora das aspas, como o nome importado.
fn test_literals(hidden: &Path, files: &[PathBuf]) -> Result<BTreeSet<String>, String> {
    let mut literals = BTreeSet::new();
    let mut names = BTreeSet::new();
    for file in files {
        let path = hidden.join(file);
        let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        for captures in QUOTED.captures_iter(&text) {
            if let Some(found) = (1..=3).find_map(|group| captures.get(group)) {
                literals.insert(found.as_str().trim().to_owned());
            }
        }
        names.extend(WORD.find_iter(&QUOTED.replace_all(&text, " ")).map(|word| word.as_str().to_owned()));
    }
    literals.retain(|literal| {
        let spaced = literal.contains(char::is_whitespace);
        let code_word = DECLARATION_WORDS.contains(&literal.as_str()) || CODE_WORDS.contains(&literal.as_str());
        literal.chars().count() >= 3 && !(literal.contains('/') && !spaced) && !NAME_LIST.is_match(literal) && !names.contains(literal) && !code_word
    });
    Ok(literals)
}

/// O primeiro literal que aparece na assinatura: com espaço, em qualquer lugar; sem espaço, como palavra inteira.
fn leaked<'a>(line: &str, literals: &'a BTreeSet<String>) -> Option<&'a str> {
    let word_char = |char: char| char.is_alphanumeric() || char == '_';
    let as_word = |literal: &str| {
        line.match_indices(literal).any(|(at, _)| {
            let before = line[..at].chars().next_back();
            let after = line[at + literal.len()..].chars().next();
            !before.is_some_and(word_char) && !after.is_some_and(word_char)
        })
    };
    literals.iter().map(String::as_str).find(|literal| if literal.contains(char::is_whitespace) { line.contains(literal) } else { as_word(literal) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(files: &[(&str, &str)]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let paths = files.iter().map(|(path, _)| PathBuf::from(path)).collect();
        (dir, paths)
    }

    const TEST_JS: &str = "import { desconto, CupomInvalido } from '../src/calc.js';\n\
test('BEMVINDO10 tira 10% do preço', () => { assert.equal(desconto(200, 'BEMVINDO10'), 180); });\n\
test('cupom desconhecido', () => { assert.throws(() => desconto(1, 'XYZ'), { message: \"cupom não aceito\" }); });\n";

    #[test]
    fn only_file_and_signature_lines_are_kept() {
        let reply = "Pronto.\n\n## Interface esperada\n\n- `src/calc.js`: `export function desconto(preco, cupom)`\nsrc/calc.js: export class CupomInvalido extends Error\napi/rotas.py: POST /pedidos\n";
        let section = accept(reply, &[], &BTreeSet::new()).unwrap();
        assert_eq!(
            section,
            "## Interface esperada\n\nsrc/calc.js: export function desconto(preco, cupom)\nsrc/calc.js: export class CupomInvalido extends Error\napi/rotas.py: POST /pedidos\n"
        );
        assert_eq!(accept("## Interface esperada\n", &[], &BTreeSet::new()).unwrap(), "## Interface esperada\n");
        let fenced = "```markdown\n## Interface esperada\n\nsrc/calc.js: export function desconto(preco, cupom)\n```\n";
        assert_eq!(accept(fenced, &[], &BTreeSet::new()).unwrap(), "## Interface esperada\n\nsrc/calc.js: export function desconto(preco, cupom)\n");
    }

    #[test]
    fn prose_or_a_line_without_file_is_refused() {
        for (reply, expected) in [
            ("## Interface esperada\n\nsrc/calc.js: passa a devolver o preço com desconto quando o cupom existe\n", "prosa"),
            ("## Interface esperada\n\nA função desconto fica em src/calc.js.\n", "fora do formato"),
            ("## Interface esperada\n\n### Funções\nsrc/calc.js: export function desconto(preco, cupom)\n", "fora do formato"),
            ("## Interface esperada\n\nNota: o desconto do cupom é de 10% (180 para 200)\n", "fora do formato"),
            ("## Interface esperada\n\nsrc/calc.js: 180\n", "fora do formato"),
            ("## Interface esperada\n\nsrc/calc.js: export function desconto()\nVeja _interface/tests.\n", "_interface"),
        ] {
            let error = accept(reply, &[], &BTreeSet::new()).unwrap_err();
            assert!(error.contains(expected), "{reply:?} → {error}");
        }
    }

    #[test]
    fn a_literal_from_the_hidden_tests_is_refused() {
        let (dir, files) = hidden(&[("test/calc.test.js", TEST_JS)]);
        let literals = test_literals(dir.path(), &files).unwrap();
        let clean = "## Interface esperada\n\nsrc/calc.js: export function desconto(preco: number, cupom: string): number\nsrc/calc.js: export class CupomInvalido extends Error\n";
        assert!(accept(clean, &[], &literals).is_ok(), "{literals:?}");
        for (leak, literal) in [
            ("src/calc.js: export const CUPONS: { BEMVINDO10: number }", "BEMVINDO10"),
            ("src/calc.js: class CupomInvalido(message = \"cupom não aceito\")", "cupom não aceito"),
        ] {
            let error = accept(&format!("## Interface esperada\n\n{leak}\n"), &[], &literals).unwrap_err();
            assert!(error.contains(&format!("{literal:?}")) && error.contains("testes escondidos"), "{error}");
        }
    }

    #[test]
    fn imports_parameter_lists_and_names_used_in_code_are_not_literals() {
        let python = "import pytest\nfrom calc import desconto\n@pytest.mark.parametrize(\"preco, cupom\", [(1, 'FRETE5')])\ndef test_x(preco, cupom):\n    mocker.patch('calc.desconto')\n    assert getattr(calc, 'desconto')\n";
        let (dir, files) = hidden(&[("tests/test_calc.py", python)]);
        let literals = test_literals(dir.path(), &files).unwrap();
        assert_eq!(literals, BTreeSet::from(["FRETE5".to_owned(), "calc.desconto".to_owned()]));
        assert!(accept("## Interface esperada\n\ncalc.py: def desconto(preco, cupom)\n", &[], &literals).is_ok());
    }

    #[test]
    fn types_keywords_and_the_file_path_quoted_in_the_tests_do_not_refuse() {
        let js = "import { desconto } from '../src/calc.js';\nexpect(typeof desconto).toBe('function');\nfetch(url, { method: 'POST' });\nconst file = join(root, 'src', 'calc.js');\n";
        let (dir, files) = hidden(&[("test/calc.test.js", js)]);
        let literals = test_literals(dir.path(), &files).unwrap();
        let reply = "## Interface esperada\n\nsrc/calc.js: export function desconto(preco: number): number\napi/rotas.js: POST /pedidos\n";
        assert!(accept(reply, &[], &literals).is_ok(), "{literals:?}");
    }
}
