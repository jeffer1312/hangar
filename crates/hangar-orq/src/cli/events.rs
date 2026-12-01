//! `orq validate-events`: o contrato dos tipos e campos do `eventos.jsonl` (antes `orq-valida-eventos.py`).
use std::collections::BTreeSet;

use serde_json::Value;

use hangar_core::orq_codec::codec;
use hangar_core::pycompat::py;

use super::Report;

/// Tipos e campos obrigatórios: os seis da orquestração e os que só o `orq advance` escreve.
const TYPES: &[(&str, &[&str])] = &[
    ("execucao_inicio", &["plano", "branch", "gid"]),
    ("task_inicio", &["task", "titulo", "executor", "par"]),
    ("entrega", &["task", "rodada"]),
    ("veredito", &["task", "rodada", "resultado", "sessao"]),
    ("sessao_trocada", &["de", "para"]),
    ("execucao_fim", &["resultado"]),
    ("integrada", &["task", "commit"]),
    ("integracao_vermelha", &["task", "motivo"]),
    ("conflito", &["task", "motivo"]),
    ("advance_falhou", &["passo", "motivo"]),
    ("tudo_integrado", &[]),
    // Quem espera algo com fim conhecido; o app não lê.
    ("espera", &["sessao", "ate"]),
];
const RESULTS: &[&str] = &["aprova", "corrige", "devolvido", "reprova"];
const PHASES: &[&str] = &["codigo", "prova"];

/// Valida cada arquivo; sai 1 se algum tiver linha inválida, como o validador antigo.
pub(crate) fn validate_files(paths: &[String]) -> Report {
    let mut report = Report::default();
    let mut errors = 0;
    for path in paths {
        match std::fs::read(path) {
            Ok(raw) => {
                // Byte inválido cai no JSON da linha e sai como "json invalido", com o número da linha.
                let text = String::from_utf8_lossy(&raw);
                let found = validate_lines(path, &universal_lines(&text));
                errors += found.len();
                for line in found {
                    report.out.push_str(&line);
                    report.out.push('\n');
                }
            }
            Err(error) => {
                report.err.push_str(&format!("orq: {path}: {error}\n"));
                errors += 1;
            }
        }
    }
    report.code = u8::from(errors > 0);
    report
}

/// Os defeitos de cada linha, no formato `<arquivo>:<n>: <defeito>`.
pub(crate) fn validate_lines(label: &str, lines: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let i = i + 1;
        let line = py::strip(line);
        if line.is_empty() {
            continue;
        }
        let Some(event) = codec::loads(line) else {
            let why = serde_json::from_str::<Value>(line).err().map_or_else(|| "JSON inválido".into(), |e| e.to_string());
            out.push(format!("{label}:{i}: json invalido — {why}"));
            continue;
        };
        let kind = event.get("tipo").unwrap_or(&Value::Null);
        let Some((name, required)) = TYPES.iter().find(|(name, _)| kind.as_str() == Some(*name)) else {
            out.push(format!("{label}:{i}: tipo desconhecido {}", py::py_repr(kind)));
            continue;
        };
        if event.get("ts").is_none() {
            out.push(format!("{label}:{i}: sem ts"));
        }
        let missing: BTreeSet<&str> = required.iter().copied().filter(|k| event.get(*k).is_none()).collect();
        if !missing.is_empty() {
            out.push(format!("{label}:{i}: {name} sem {}", repr_list(missing)));
        }
        for field in ["task", "rodada"] {
            // `true` não é número: o leitor real a descarta como rodada desconhecida.
            if let Some(value) = event.get(field)
                && required.contains(&field)
                && crate::integer(value).is_none()
            {
                out.push(format!("{label}:{i}: {field} nao e numero ({})", py::py_repr(value)));
            }
        }
        let result = event.get("resultado").unwrap_or(&Value::Null);
        if *name == "veredito" && !RESULTS.contains(&result.as_str().unwrap_or("\0")) {
            out.push(format!("{label}:{i}: resultado {} fora de {}", py::py_repr(result), repr_list(RESULTS.iter().copied())));
        }
        if let Some(phase) = event.get("fase")
            && !PHASES.contains(&phase.as_str().unwrap_or("\0"))
        {
            out.push(format!("{label}:{i}: fase {} fora de {}", py::py_repr(phase), repr_list(PHASES.iter().copied())));
        }
        let until = event.get("ate").unwrap_or(&Value::Null);
        if *name == "espera" && !iso_with_offset(until) {
            out.push(format!("{label}:{i}: ate {} nao e ISO-8601 com offset", py::py_repr(until)));
        }
        if let Some(again) = event.get("reincide")
            && !again.is_boolean()
        {
            out.push(format!("{label}:{i}: reincide nao e bool ({})", py::py_repr(again)));
        }
    }
    out
}

/// `['a', 'b']`: o `repr` de uma lista de textos já ordenada.
fn repr_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    py::py_repr(&Value::Array(items.into_iter().map(|s| Value::String(s.to_owned())).collect()))
}

fn iso_with_offset(value: &Value) -> bool {
    value.as_str().and_then(py::fromisoformat).is_some_and(|(_, offset)| offset.is_some())
}

/// As linhas do modo texto do Python: `\n`, `\r\n` e `\r`, nada mais.
fn universal_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            b'\r' => {
                out.push(&text[start..i]);
                start = if bytes.get(i + 1) == Some(&b'\n') { i + 2 } else { i + 1 };
                i = start - 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(lines: &[&str]) -> Vec<String> {
        validate_lines("e", lines)
    }

    #[test]
    fn a_valid_line_has_no_defect() {
        let line = r#"{"ts": "2026-08-25T14:02:11-03:00", "tipo": "veredito", "task": 7, "rodada": 3, "resultado": "aprova", "sessao": "mx2-rev-t7", "commit": "8c34563b"}"#;
        assert!(check(&[line, "  "]).is_empty());
    }

    #[test]
    fn each_defect_has_the_old_validator_wording() {
        assert_eq!(check(&[r#"{"tipo": "nada"}"#]), ["e:1: tipo desconhecido 'nada'"]);
        assert_eq!(check(&[r#"{"ts": 1}"#]), ["e:1: tipo desconhecido None"]);
        assert_eq!(
            check(&[r#"{"tipo": "task_inicio", "task": true}"#]),
            [
                "e:1: sem ts",
                "e:1: task_inicio sem ['executor', 'par', 'titulo']",
                "e:1: task nao e numero (True)",
            ]
        );
        assert_eq!(
            check(&[r#"{"ts": "x", "tipo": "veredito", "task": 1, "rodada": 1.0, "resultado": "ok", "sessao": "s", "fase": "fim", "reincide": 1}"#]),
            [
                "e:1: rodada nao e numero (1.0)",
                "e:1: resultado 'ok' fora de ['aprova', 'corrige', 'devolvido', 'reprova']",
                "e:1: fase 'fim' fora de ['codigo', 'prova']",
                "e:1: reincide nao e bool (1)",
            ]
        );
        assert_eq!(
            check(&[r#"{"ts": "x", "tipo": "espera", "sessao": "s", "ate": "2026-12-01T10:00:00"}"#]),
            ["e:1: ate '2026-12-01T10:00:00' nao e ISO-8601 com offset"]
        );
        assert!(check(&["{"])[0].starts_with("e:1: json invalido — "));
    }

    #[test]
    fn files_are_split_like_python_text_mode() {
        assert_eq!(universal_lines("a\r\nb\rc\n\u{2028}d"), ["a", "b", "c", "\u{2028}d"]);
    }
    /// As duas listas convivem até o `orq-valida-eventos.py` sair: tipo ou campo novo entra nas duas.
    #[test]
    fn types_match_the_python_validator() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../skills/orquestrar/scripts/orq-valida-eventos.py");
        let source = std::fs::read_to_string(path).expect("o validador Python ainda existe");
        let quoted = regex::Regex::new(r#""([^"]+)""#).unwrap();
        let names = |text: &str| -> Vec<String> {
            let mut found: Vec<String> = quoted.captures_iter(text).map(|c| c[1].to_owned()).collect();
            found.sort();
            found
        };
        let block = source.split("TIPOS = {").nth(1).and_then(|rest| rest.split("\n}").next()).expect("bloco TIPOS");
        let entry = regex::Regex::new(r#"(?m)^\s*"(\w+)":\s*(\{[^}]*\}|set\(\)),"#).unwrap();
        let python: Vec<(String, Vec<String>)> =
            entry.captures_iter(block).map(|c| (c[1].to_owned(), names(&c[2]))).collect();
        let rust: Vec<(String, Vec<String>)> = TYPES
            .iter()
            .map(|(name, fields)| {
                let mut fields: Vec<String> = fields.iter().map(|f| (*f).to_owned()).collect();
                fields.sort();
                ((*name).to_owned(), fields)
            })
            .collect();
        assert_eq!(rust, python);
        let set = |name: &str| {
            let line = source.lines().find(|l| l.starts_with(name)).expect("constante do validador");
            names(line)
        };
        assert_eq!(set("RESULTADOS = "), RESULTS);
        assert_eq!(set("FASES = "), PHASES);
    }
}
