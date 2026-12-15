//! Uso de 7 dias de cada conta no começo e no fim da rodada, pela lista de cotas do servidor (`GET /api/cotas`,
//! a mesma que as telas usam para sugerir conta). Fica no `run.json`, em `quota.start` e `quota.end`.
use std::path::Path;

use serde_json::{Value, json};

use crate::driver::Driver;
use crate::record::{now_ts, read_run_value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Start,
    End,
}

impl Phase {
    const fn key(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }
}

/// A leitura gravada: o momento, as contas e, na falha, o motivo.
pub(crate) fn snapshot(rows: Result<Value, String>, read_ts: f64) -> Value {
    match rows {
        Ok(rows) => {
            let accounts: Vec<Value> = rows.as_array().into_iter().flatten().filter_map(account).collect();
            json!({"read_ts": read_ts, "accounts": accounts, "error": null})
        }
        Err(error) => json!({"read_ts": read_ts, "accounts": [], "error": error}),
    }
}

/// A lista de cotas que não é um array é leitura falha.
fn as_list(rows: Value) -> Result<Value, String> {
    if rows.is_array() { Ok(rows) } else { Err("a lista de cotas não é um array".to_owned()) }
}

/// Os provedores de competidor; as outras linhas (motores, chaves de API) não são conta de sessão da bancada.
const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];

/// Uma conta da lista: a janela geral de 7 dias e o momento em que o servidor a leu.
fn account(row: &Value) -> Option<Value> {
    let provider = row["provedor"].as_str().filter(|provider| PROVIDERS.contains(provider))?;
    let id = row["id"].as_str()?;
    let window = row["janelas"].as_array().and_then(|windows| windows.iter().find(|window| window["rotulo"] == "7d" && window["por_modelo"] != true));
    // Rótulo com e-mail fica de fora: o id (caminho da conta) já identifica.
    let label = row["label"].as_str().filter(|label| !label.contains('@'));
    Some(json!({
        "id": id, "label": label, "provider": provider, "default": provider == "claude" && row["ativa"] == true, "state": row["estado"],
        "pct_7d": window.and_then(|window| window["pct"].as_f64()), "reset_ts": window.and_then(|window| window["reset_ts"].as_f64()),
        "ts": row["ts"].as_f64(),
    }))
}

/// Grava a leitura da fase no `run.json`, por cima da que houver.
///
/// # Errors
///
/// `run.json` que não lê ou não grava.
pub(crate) fn save(run_file: &Path, phase: Phase, reading: Value) -> Result<(), String> {
    let at = |error: &dyn std::fmt::Display| format!("{}: {error}", run_file.display());
    let mut run = read_run_value(run_file)?;
    let Some(fields) = run.as_object_mut() else { return Err(at(&"não é um objeto")) };
    let quota = fields.entry("quota").or_insert_with(|| json!({}));
    let Some(quota) = quota.as_object_mut() else { return Err(at(&"quota não é um objeto")) };
    quota.insert(phase.key().to_owned(), reading);
    let bytes = serde_json::to_vec_pretty(&run).map_err(|error| at(&error))?;
    hangar_core::fs::atomic_write(run_file, &bytes).map_err(|error| at(&error))
}

/// Lê as cotas e grava a leitura da fase. Falha de leitura ou de gravação vira aviso: a rodada segue.
pub(crate) async fn record<D: Driver>(driver: &D, run_file: &Path, phase: Phase) {
    // A retomada não lê de novo o começo: a leitura que vale é a da primeira vez.
    if phase == Phase::Start && read_run_value(run_file).is_ok_and(|run| !run["quota"]["start"].is_null()) {
        return;
    }
    let read_ts = now_ts();
    let rows = driver.quotas().await.map_err(|error| error.to_string()).and_then(as_list);
    if let Err(error) = &rows {
        eprintln!("hangar-server bench: aviso: cota de 7 dias ({}) não lida: {error}", phase.key());
    }
    if let Err(error) = save(run_file, phase, snapshot(rows, read_ts)) {
        eprintln!("hangar-server bench: aviso: cota de 7 dias ({}) não gravada: {error}", phase.key());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Value {
        json!([
            {"id": "claude:/h/.claude", "label": "pessoal", "provedor": "claude", "estado": "lida", "ativa": true, "ts": 100.0,
             "janelas": [{"rotulo": "5h", "pct": 5.0, "reset_ts": 10.0}, {"rotulo": "7d", "pct": 40.0, "reset_ts": 900.0, "por_modelo": false}]},
            {"id": "codex:/h/.codex", "label": "eu@exemplo.com", "provedor": "codex", "estado": "expirada", "ativa": false, "janelas": []},
            {"id": "chave:x", "label": "Chave", "provedor": "openrouter", "estado": "lida", "janelas": [{"rotulo": "7d", "pct": 1.0}]},
        ])
    }

    #[test]
    fn the_reading_keeps_the_7d_window_of_each_agent_account_without_email() {
        let reading = snapshot(Ok(rows()), 123.0);
        assert_eq!(reading, json!({"read_ts": 123.0, "error": null, "accounts": [
            {"id": "claude:/h/.claude", "label": "pessoal", "provider": "claude", "default": true, "state": "lida",
             "pct_7d": 40.0, "reset_ts": 900.0, "ts": 100.0},
            {"id": "codex:/h/.codex", "label": null, "provider": "codex", "default": false, "state": "expirada",
             "pct_7d": null, "reset_ts": null, "ts": null},
        ]}));
        assert_eq!(snapshot(Err("HTTP 503: fora".into()), 5.0), json!({"read_ts": 5.0, "accounts": [], "error": "HTTP 503: fora"}));
        assert_eq!(snapshot(as_list(json!({"x": 1})), 5.0)["error"], "a lista de cotas não é um array");
    }

    /// A guarda da leitura do começo é do `record` (coberta na retomada do runner); o `save` grava a fase pedida.
    #[test]
    fn save_writes_the_phase_and_keeps_the_rest_of_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("run.json");
        std::fs::write(&file, json!({"run_id": "r", "env": "user"}).to_string()).unwrap();
        save(&file, Phase::Start, json!({"read_ts": 1.0})).unwrap();
        save(&file, Phase::End, json!({"read_ts": 2.0})).unwrap();
        save(&file, Phase::End, json!({"read_ts": 4.0})).unwrap();
        let run: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((&run["quota"]["start"]["read_ts"], &run["quota"]["end"]["read_ts"], &run["env"]), (&json!(1.0), &json!(4.0), &json!("user")));
        let error = save(&dir.path().join("falta.json"), Phase::End, json!({})).unwrap_err();
        assert!(error.contains("falta.json"), "{error}");
    }
}
