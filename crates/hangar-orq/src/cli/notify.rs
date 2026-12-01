//! `orq notify`: o único caminho de um recado ao árbitro, com a triagem que pode deixá-lo só no registro.
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use hangar_core::pycompat::{py, pyjson};

use super::args::Parsed;
use super::{Failure, Report, follow, jev, run};

/// `[aviso]` só vai ao registro; `[decisao]` acorda sem triagem.
static MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*\[(aviso|decis[aã]o)\]").expect("regex fixa"));
const WHOAMI_TIMEOUT: Duration = Duration::from_secs(5);
/// O registro da sombra guarda só o começo do recado.
const SHADOW_TEXT_CHARS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Wake,
    /// O modo só anota: o árbitro acorda e a linha do tempo diz que teria descartado.
    WouldDrop,
    Drop,
}

pub(crate) fn notify(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let d = run::base_dir(dir)?;
    let text = parsed.positional(0);
    let alarm = parsed.flag("alarm");
    let mark = MARK.captures(text).map(|found| found[1].to_lowercase());
    if mark.as_deref() == Some("aviso") {
        run::journal_append(&d, &format!("aviso: {text}"))?;
        return Ok(Report::line("journal"));
    }
    let marked = mark.is_some();
    let auto = follow::is_auto(&d);
    let who = if auto { sender(alarm) } else { None };
    let (mut kind, mut line) = ("woke", format!("acordou o árbitro: {text}"));
    if !marked && !alarm && auto {
        let (verdict, source, why) = triage_auto(&d, &run::config(&d)?, text);
        if verdict == Verdict::Drop {
            run::journal_append(&d, &format!("({source}: no action) {text}"))?;
            timeline(&d, "dropped", &format!("recado registrado sem acordar o árbitro ({why}): {text}"), who.as_deref());
            return Ok(Report::line(format!("journal ({source})")));
        }
        if verdict == Verdict::WouldDrop {
            kind = "would_drop";
            line = format!("teria descartado ({why}); acordou o árbitro: {text}");
        }
    } else if !marked && triage(&d, text, alarm) {
        run::journal_append(&d, &format!("(jev: no action) {text}"))?;
        return Ok(Report::line("journal (jev)"));
    }
    // Antes do envio: o envio que falha ainda deixa o recado no registro. O painel classifica pelos prefixos.
    run::journal_append(&d, &format!("{}: {text}", if alarm { "alarm" } else { "notify → arbiter" }))?;
    let sent = run::state(&d).and_then(|state| follow::send(&py::py_str(&state["arbiter"]), text, alarm, false));
    if let Err(failure) = sent {
        run::journal_append(&d, &format!("notify FAILED: {}", failure.message()))?;
        timeline(&d, "failed", &format!("recado ao árbitro não entregue ({}): {text}", failure.message()), who.as_deref());
        return Err(failure);
    }
    timeline(&d, kind, &line, who.as_deref());
    Ok(Report::line("arbiter woken"))
}

/// Execução comum: descarta só no modo `on`, com o Jev seguro e sem veto. A sombra (padrão) pergunta,
/// anota e acorda igual; alarme sempre pede ação, e acorda sem perguntar.
fn triage(d: &Path, text: &str, alarm: bool) -> bool {
    let mode = std::env::var("ORQ_JEV").unwrap_or_else(|_| "shadow".into());
    if mode == "off" || alarm {
        return false;
    }
    let would_drop = record(d, text, &json!(mode), &jev::config(false));
    mode == "on" && would_drop == Ok(true)
}

/// Execução auto: com chave e resposta o Jev decide, no modo do `orq.json`; sem chave ou com erro,
/// a regra medida. Devolve o veredito, a fonte e o motivo da linha do tempo.
fn triage_auto(d: &Path, cfg: &Value, text: &str) -> (Verdict, &'static str, String) {
    if std::env::var("ORQ_JEV").as_deref() != Ok("off") {
        let config = jev::config(true);
        if !config.key.is_empty() {
            let mode = cfg.get("jev").cloned().unwrap_or_else(|| json!("shadow"));
            if let Ok(would_drop) = record(d, text, &mode, &config) {
                return (verdict(would_drop, &mode), "jev", "jev".into());
            }
        }
    }
    by_rule(cfg, text)
}

fn by_rule(cfg: &Value, text: &str) -> (Verdict, &'static str, String) {
    let (decided, category) = crate::triage::decide(text);
    if decided == "wake" {
        return (Verdict::Wake, "regex", "regex".into());
    }
    let mode = cfg.get("regex").cloned().unwrap_or_else(|| json!("shadow"));
    let category = category.unwrap_or_else(|| "None".into());
    (verdict(true, &mode), "regex", format!("regex: {category}"))
}

/// Só o modo `on` descarta; qualquer outro modo anota que teria descartado.
fn verdict(drop: bool, mode: &Value) -> Verdict {
    match (drop, mode.as_str()) {
        (false, _) => Verdict::Wake,
        (true, Some("on")) => Verdict::Drop,
        (true, _) => Verdict::WouldDrop,
    }
}

/// Pergunta ao Jev e anota a resposta em `jev-shadow.jsonl`; `Ok` diz se ele descartaria.
fn record(d: &Path, text: &str, mode: &Value, config: &jev::Config) -> Result<bool, String> {
    let answer = jev::ask(config, text);
    let row = shadow_row(&run::now(), mode, text, &answer);
    if let Err(error) = run::append_line(&d.join("jev-shadow.jsonl"), &pyjson::dumps_unicode(&row, false)) {
        // Perder o registro da sombra nunca custa o recado ao árbitro.
        follow::warn(&format!("orq: jev-shadow.jsonl not written: {error}"));
    }
    answer.map(|answer| answer.would_drop())
}

fn shadow_row(ts: &str, mode: &Value, text: &str, answer: &Result<jev::Answer, String>) -> Value {
    let mut row = Map::new();
    row.insert("ts".into(), json!(ts));
    row.insert("mode".into(), mode.clone());
    row.insert("alarm".into(), json!(false));
    row.insert("text".into(), json!(text.chars().take(SHADOW_TEXT_CHARS).collect::<String>()));
    match answer {
        Ok(answer) => {
            let veto: Map<String, Value> = answer.veto.iter().map(|(key, value)| ((*key).to_owned(), json!(value))).collect();
            let probs: Map<String, Value> = answer.probs.iter().map(|(key, value)| (key.clone(), json!(value))).collect();
            row.insert("choice".into(), answer.choice.clone());
            row.insert("p".into(), json!(answer.p));
            row.insert("veto".into(), Value::Object(veto));
            row.insert("probs".into(), Value::Object(probs));
        }
        Err(error) => {
            row.insert("error".into(), json!(error));
        }
    }
    row.insert("would_drop".into(), json!(answer.as_ref().is_ok_and(jev::Answer::would_drop)));
    Value::Object(row)
}

/// Quem chamou, pela identidade que assina o recado; na dúvida, ninguém. `ORQ_WHOAMI`: testes.
fn sender(alarm: bool) -> Option<String> {
    if alarm {
        return Some("vigia".into());
    }
    let program = std::env::var("ORQ_WHOAMI").unwrap_or_else(|_| "hangar-send".into());
    let output = crate::bounded(&program, &["--whoami"], None, WHOAMI_TIMEOUT).ok()?;
    let name = if output.status.success() {
        py::strip(&String::from_utf8_lossy(&output.stdout)).to_owned()
    } else {
        String::new()
    };
    // "cli" e o "aviso:" são o fallback do me() do hangar-send: o nome pode ser o de outra sessão.
    let fallback = String::from_utf8_lossy(&output.stderr).contains("aviso:");
    (!name.is_empty() && name != "cli" && !fallback).then_some(name)
}

/// A linha do tempo do recado leva `from`, mesmo nulo: diz ao Hangar que ela veio do `notify`.
fn timeline(d: &Path, kind: &str, text: &str, sender: Option<&str>) {
    if !follow::is_auto(d) {
        return;
    }
    let row = json!({"ts": run::now(), "kind": kind, "text": text, "task": null, "from": sender});
    if let Err(error) = run::append_line(&crate::runs::timeline_path(d), &pyjson::dumps_unicode(&row, false)) {
        follow::warn(&format!("orq: timeline not written: {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_case_and_accent_tolerant() {
        let mark = |text: &str| MARK.captures(text).map(|found| found[1].to_lowercase());
        assert_eq!(mark("  [AVISO] binário congelado").as_deref(), Some("aviso"));
        assert_eq!(mark("[Decisão] T1: preciso da tela").as_deref(), Some("decisão"));
        assert_eq!(mark("[decisao] x").as_deref(), Some("decisao"));
        assert_eq!(mark("texto [aviso] no meio"), None);
    }

    #[test]
    fn only_mode_on_drops_and_the_rule_names_its_category() {
        assert_eq!(verdict(true, &json!("on")), Verdict::Drop);
        assert_eq!(verdict(true, &json!("shadow")), Verdict::WouldDrop);
        assert_eq!(verdict(true, &Value::Null), Verdict::WouldDrop);
        assert_eq!(verdict(false, &json!("on")), Verdict::Wake);
        let cfg = json!({"auto": true, "regex": "on"});
        assert_eq!(by_rule(&cfg, "T4 rodada 2 entregue ao revisor"), (Verdict::Drop, "regex", "regex: entrega".to_owned()));
        assert_eq!(by_rule(&json!({"auto": true}), "janela de prova fechada"), (Verdict::WouldDrop, "regex", "regex: janela".to_owned()));
        assert_eq!(by_rule(&cfg, "Peço a tela").0, Verdict::Wake);
    }

    #[test]
    fn the_shadow_row_keeps_the_python_keys_in_order() {
        let answer = Ok(jev::Answer {
            choice: json!("nothing"),
            p: 0.97,
            veto: vec![("context", 0.1), ("user", 0.2), ("problem", 0.1), ("deviation", 0.1)],
            probs: vec![("nothing".into(), 0.97)],
        });
        let row = shadow_row("t", &json!("shadow"), "tela fechada", &answer);
        assert_eq!(
            pyjson::dumps_unicode(&row, false),
            r#"{"ts": "t", "mode": "shadow", "alarm": false, "text": "tela fechada", "choice": "nothing", "p": 0.97, "veto": {"context": 0.1, "user": 0.2, "problem": 0.1, "deviation": 0.1}, "probs": {"nothing": 0.97}, "would_drop": true}"#
        );
        let failed = shadow_row("t", &json!("on"), &"x".repeat(600), &Err("no key".into()));
        assert_eq!(failed["error"], json!("no key"));
        assert_eq!(failed["would_drop"], json!(false));
        assert_eq!(failed["text"].as_str().map(str::len), Some(500));
    }

    #[test]
    fn the_notify_timeline_carries_from_even_when_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        timeline(d, "woke", "comum", Some("w-t4"));
        assert!(!crate::runs::timeline_path(d).exists());
        std::fs::write(d.join("orq.json"), json!({"arbiter": "arb", "auto": true}).to_string()).unwrap();
        timeline(d, "woke", "acordou o árbitro: x", Some("w-t4"));
        timeline(d, "failed", "y", None);
        let text = std::fs::read_to_string(crate::runs::timeline_path(d)).unwrap();
        let rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!((&rows[0]["from"], &rows[0]["task"], &rows[0]["kind"]), (&json!("w-t4"), &Value::Null, &json!("woke")));
        assert_eq!(rows[1].get("from"), Some(&Value::Null));
    }
}
