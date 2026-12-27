//! Limite semanal: o uso de cada conta desde a renovação da janela de 7 dias, somado entre as máquinas do dono.
//! A conta é reconhecida entre máquinas pela identidade do login, nunca pela pasta: `anthropic:<uuid>` e
//! `chatgpt:<account_id>`.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{pricing::Pricing, report_costs::row_cost, rows::UsageRow};

pub use hangar_quota_history::WEEK_SECS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spent {
    pub input: i64,
    pub output: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub cost_input: f64,
    pub cost_output: f64,
    pub cost_cache_write: f64,
    pub cost_cache_read: f64,
    /// Tokens de modelos sem preço na tabela: o custo deles não entra, e o cliente avisa.
    #[serde(default)]
    pub unpriced: i64,
    /// Sessões e subagentes distintos do intervalo; somar entre máquinas não repete, a sessão vive numa só.
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub subagents: i64,
}

impl Spent {
    pub fn add(&mut self, other: &Spent) {
        self.input += other.input;
        self.output += other.output;
        self.cache_write += other.cache_write;
        self.cache_read += other.cache_read;
        self.cost_input += other.cost_input;
        self.cost_output += other.cost_output;
        self.cost_cache_write += other.cost_cache_write;
        self.cost_cache_read += other.cost_cache_read;
        self.unpriced += other.unpriced;
        self.sessions += other.sessions;
        self.subagents += other.subagents;
    }

    pub fn finite(&self) -> bool {
        [self.cost_input, self.cost_output, self.cost_cache_write, self.cost_cache_read].iter().all(|v| v.is_finite())
    }
}

/// Uma conta com a janela de 7 dias lida; `rows` são as linhas de cota dela (uma por pasta logada na conta).
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub identity: String,
    pub rows: Vec<String>,
    pub label: String,
    pub provider: String,
    pub pct: f64,
    pub reset_ts: f64,
    pub read_ts: Option<f64>,
}

impl Window {
    pub fn start(&self) -> f64 { self.reset_ts - WEEK_SECS }
}

pub fn claude_identity(config: &Path, home: &Path) -> Option<String> {
    let (uuid, _) = crate::account_info(config, home, "").ok()?;
    (!uuid.is_empty()).then(|| format!("anthropic:{uuid}"))
}

/// `Ok(None)`: pasta sem login. Erro: o `auth.json` existe e não foi lido, e a conta dele é desconhecida.
fn read_codex_identity(home: &Path) -> std::io::Result<Option<String>> {
    let bytes = match std::fs::read(home.join("auth.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let raw: Value = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
    Ok(raw["tokens"]["account_id"].as_str().filter(|s| !s.is_empty()).map(|id| format!("chatgpt:{id}")))
}

/// De quem é cada pasta do Codex (`codex:<pasta>`) desta máquina, lido uma vez por pedido: duas leituras do mesmo
/// `auth.json` poderiam discordar no meio da conta.
#[derive(Default)]
pub struct CodexLogins {
    owners: Vec<(String, String)>,
    /// As pastas cujo `auth.json` existe e não se leu: não dá para saber de que conta elas são.
    pub unread: Vec<String>,
}

impl CodexLogins {
    pub fn read(homes: Vec<(String, std::path::PathBuf)>) -> Self {
        let mut logins = Self::default();
        for (key, home) in homes {
            match read_codex_identity(&home) {
                Ok(Some(identity)) => logins.owners.push((key, identity)),
                Ok(None) => {}
                Err(_) => logins.unread.push(key),
            }
        }
        logins
    }

    /// As chaves de provedor das linhas de uma identidade nesta máquina. As do Claude são a própria identidade; as do
    /// Codex, a de cada pasta logada nela. Uma pasta de `unread` pode ser desta conta e não está aqui: quem não pode
    /// somar a menos confere antes.
    pub fn local_keys(&self, identity: &str) -> Vec<String> {
        if identity.starts_with("anthropic:") { return vec![identity.to_owned()]; }
        self.owners.iter().filter(|(_, owner)| owner == identity).map(|(key, _)| key.clone()).collect()
    }

    /// A identidade da linha de cota (`claude:<pasta>`, `codex:<pasta>`); outros provedores não têm janela semanal
    /// aqui, e a pasta de login ilegível só não entra (`unread` diz qual).
    pub fn quota_identity(&self, id: &str, home: &Path) -> Option<String> {
        if let Some(path) = id.strip_prefix("claude:") { return claude_identity(Path::new(path), home); }
        self.owners.iter().find(|(key, _)| key == id).map(|(_, identity)| identity.clone())
    }
}

/// Uma por identidade, da leitura mais nova: duas pastas na mesma conta trazem a mesma janela. Leitura guardada de uma
/// semana que já renovou fica fora: o uso dela não é o da janela atual.
pub fn windows(quotas: &Value, now: f64, identity: impl Fn(&str) -> Option<String>) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for row in quotas.as_array().into_iter().flatten() {
        let Some((pct, reset_ts)) = hangar_quota_history::week_window(row).filter(|(_, ts)| *ts > now) else { continue };
        let Some(row_id) = row["id"].as_str() else { continue };
        let Some(id) = identity(row_id) else { continue };
        let read_ts = row["ts"].as_f64();
        let window = Window { label: row["label"].as_str().unwrap_or_default().to_owned(),
            provider: row["provedor"].as_str().unwrap_or_default().to_owned(), pct, reset_ts, read_ts, identity: id, rows: vec![row_id.to_owned()] };
        match out.iter_mut().find(|w| w.identity == window.identity) {
            Some(seen) => {
                if seen.read_ts.unwrap_or(0.0) < window.read_ts.unwrap_or(0.0) { *seen = Window { rows: std::mem::take(&mut seen.rows), ..window }; }
                seen.rows.push(row_id.to_owned());
            }
            None => out.push(window),
        }
    }
    out
}

/// O minuto de `start` (segundos), em microssegundos: o índice soma as linhas por minuto, e o minuto da renovação entra
/// inteiro.
pub fn from_micros(start: f64) -> i64 {
    // Em float: o `as` satura num início absurdo em vez de estourar a multiplicação inteira.
    ((start / 60.0).floor() * 60_000_000.0) as i64
}

/// As linhas das `keys` a partir de `start` (segundos). Linha de motor tem outro provedor e fica fora: não gasta o
/// limite da conta.
pub fn since(rows: Vec<UsageRow>, keys: &[String], start: f64) -> Vec<UsageRow> {
    let from = from_micros(start);
    rows.into_iter().filter(|r| counts(r, keys, from, i64::MAX)).collect()
}

fn counts(row: &UsageRow, keys: &[String], from: i64, to: i64) -> bool { row.ts.0 >= from && row.ts.0 < to && keys.contains(&row.provider) }

/// O que as linhas das `keys` gastaram de `start` até `end` (segundos; `None`, até agora).
pub fn spent(rows: &[UsageRow], keys: &[String], start: f64, end: Option<f64>, pricing: &Pricing) -> Spent {
    let (from, to) = (from_micros(start), end.map_or(i64::MAX, from_micros));
    let mut total = Spent::default();
    let (mut sessions, mut subagents) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    for row in rows.iter().filter(|r| counts(r, keys, from, to)) {
        if row.subagente { subagents.insert(row.session_id.as_str()); } else { sessions.insert(row.session_id.as_str()); }
        let tokens = row.input + row.output + row.cache_write + row.cache_read;
        let (cost, unpriced) = match row_cost(row, pricing) { Some(cost) => (cost, 0), None => (Default::default(), tokens) };
        total.add(&Spent { input: row.input, output: row.output, cache_write: row.cache_write, cache_read: row.cache_read,
            cost_input: cost[0], cost_output: cost[1], cost_cache_write: cost[2], cost_cache_read: cost[3], unpriced, ..Default::default() });
    }
    total.sessions = sessions.len() as i64;
    total.subagents = subagents.len() as i64;
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::py::LocalTs;
    use serde_json::json;

    fn row(provider: &str, secs: i64, input: i64) -> UsageRow {
        UsageRow { ts: LocalTs(secs * 1_000_000), source: "claude".into(), provider: provider.into(), model: "?".into(),
            project: String::new(), session_id: String::new(), input, output: 2, cache_write: 3, cache_read: 4, subagente: false,
            account_id: None, codex_long_context: false, cache_write_1h: 0, fast: false, regravado: 0, regravado_1h: 0, reported_usd: None }
    }

    #[test]
    fn only_the_account_rows_from_the_window_start_count() {
        let keys = vec!["anthropic:a".to_owned()];
        let rows = [row("anthropic:a", 59, 100), row("anthropic:a", 60, 10), row("anthropic:b", 200, 1000), row("openrouter", 300, 1000)];
        let got = spent(&rows, &keys, 100.0, None, &Pricing::load(Path::new("/nonexistent-pricing-dir")));
        assert_eq!((got.input, got.output, got.cache_write, got.cache_read), (10, 2, 3, 4));
        assert_eq!((got.unpriced, got.cost_input), (19, 0.0), "sem tabela de preço, os tokens vão para unpriced");
    }

    #[test]
    fn a_past_week_counts_up_to_the_same_point_with_its_sessions() {
        let keys = vec!["anthropic:a".to_owned()];
        let mut sub = row("anthropic:a", 600, 1);
        (sub.subagente, sub.session_id) = (true, "s1/subagents/x".into());
        let mut late = row("anthropic:a", 1200, 1000);
        late.session_id = "s2".into();
        let mut first = row("anthropic:a", 120, 10);
        first.session_id = "s1".into();
        let got = spent(&[first.clone(), first, sub, late], &keys, 100.0, Some(1200.0), &Pricing::load(Path::new("/nonexistent-pricing-dir")));
        assert_eq!((got.input, got.sessions, got.subagents), (21, 1, 1), "o minuto do fim já é da semana atual");
    }

    #[test]
    fn since_renewal_report_counts_only_the_account_from_the_renewal_minute() {
        let rows = vec![row("anthropic:a", 59, 100), row("anthropic:a", 60, 10), row("anthropic:a", 3600, 1),
            row("anthropic:b", 200, 1000), row("openrouter", 300, 1000)];
        let kept = since(rows, &["anthropic:a".to_owned()], 100.0);
        let pricing = Pricing::load(Path::new("/nonexistent-pricing-dir"));
        let report = crate::report_costs::build(kept, "renovacao", LocalTs(7_200_000_000), &pricing, &|_| None);
        assert_eq!(report.totals.input, 11);
        assert_eq!(report.by_provider.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(), ["anthropic:a"]);
        assert!(report.anterior.is_none(), "sem janela anterior para comparar");
    }

    #[test]
    fn one_window_per_account_with_the_newest_reading() {
        let week = |pct: f64, ts: f64| json!({"rotulo":"7d","pct":pct,"reset_ts":1000.0,"por_modelo":false, "ts": ts});
        let quotas = json!([
            {"id":"claude:/a","label":"A","provedor":"claude","ts":10.0,"janelas":[{"rotulo":"5h","pct":1.0,"reset_ts":5.0},week(30.0, 0.0)]},
            {"id":"claude:/b","label":"B","provedor":"claude","ts":20.0,"janelas":[week(31.0, 0.0)]},
            {"id":"codex:/c","label":"C","provedor":"codex","ts":5.0,"janelas":[{"rotulo":"Fable","pct":9.0,"reset_ts":7.0,"por_modelo":true}]},
            {"id":"codex:/d","label":"D","provedor":"codex","ts":30.0,"janelas":[{"rotulo":"7d","pct":100.0,"reset_ts":400.0,"por_modelo":false}]},
        ]);
        let got = windows(&quotas, 500.0, |id| Some(if id == "codex:/c" { "chatgpt:c".into() } else { "anthropic:x".into() }));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].label.as_str(), got[0].pct, got[0].start()), ("B", 31.0, 1000.0 - WEEK_SECS));
        assert_eq!(got[0].rows, ["claude:/a", "claude:/b"], "o gráfico junta as leituras das duas pastas");
    }

    #[test]
    fn an_unread_codex_login_leaves_only_its_own_folder_out() {
        let dir = tempfile::tempdir().unwrap();
        let home = |name: &str, auth: Option<&str>| {
            let home = dir.path().join(name);
            std::fs::create_dir_all(&home).unwrap();
            if let Some(auth) = auth { std::fs::write(home.join("auth.json"), auth).unwrap(); }
            (format!("codex:{}", home.display()), home)
        };
        let codex = [home("good", Some(r#"{"tokens":{"account_id":"a"}}"#)), home("torn", Some("{")), home("out", None)];
        let logins = CodexLogins::read(codex.to_vec());
        assert_eq!(logins.unread, [codex[1].0.clone()], "pasta sem login não é ilegível");
        assert_eq!(logins.local_keys("chatgpt:a"), [codex[0].0.clone()], "a pasta legível segue na soma");
        assert_eq!(logins.local_keys("anthropic:x"), ["anthropic:x"]);
        let quotas = Value::Array(codex.iter().map(|(id, _)| json!({"id":id,"label":"x","provedor":"codex","ts":1.0,
            "janelas":[{"rotulo":"7d","pct":10.0,"reset_ts":1000.0,"por_modelo":false}]})).collect());
        let got = windows(&quotas, 500.0, |id| logins.quota_identity(id, dir.path()));
        assert_eq!(got.iter().map(|w| w.identity.as_str()).collect::<Vec<_>>(), ["chatgpt:a"]);

        // Consertada a pasta, ela volta à soma no pedido seguinte; o que já tinha lido segue com a mesma resposta.
        std::fs::write(codex[1].1.join("auth.json"), r#"{"tokens":{"account_id":"a"}}"#).unwrap();
        assert_eq!(logins.local_keys("chatgpt:a"), [codex[0].0.clone()]);
        assert_eq!(CodexLogins::read(codex.to_vec()).local_keys("chatgpt:a"), [codex[0].0.clone(), codex[1].0.clone()]);
    }
}
