//! Placar de uma rodada: por competidor, a média das notas, regressões, custo e tempo; a tabela caso ×
//! competidor; os testes que falharam em todos os competidores com nota no caso (R9) e as suspeitas de
//! vazamento. Só lê o que a rodada gravou (`run.json` e os `record.json`); não refaz nota nem custo gravado.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use hangar_costs::pricing::Pricing;
use hangar_costs::py::LocalTs;
use hangar_costs::rows::UsageRow;
use hangar_costs::session_cost::{self, SessionCost};
use hangar_session_open_policy::known_config_dir;
use serde::Serialize;
use serde_json::Value;

use crate::record::graded;

/// Uma execução lida do `record.json`, tolerante a campo ausente (rodada importada, formato antigo).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Exec {
    pub case: String,
    pub category: Option<String>,
    pub competitor: CompetitorInfo,
    /// Qual repetição do par (`--repeat`); registro sem o campo é a única.
    pub repeat: u64,
    pub env: String,
    pub env_left_on: Vec<String>,
    pub env_removed: Vec<String>,
    pub status: String,
    pub invalid_reason: Option<String>,
    /// O arquivo que a execução entregou (a página do duelo); nulo na rodada de testes.
    pub artifact: Option<String>,
    /// `(pct, regressões)`; nulo quando o registro não tem `score`.
    pub score: Option<(f64, u64)>,
    pub failed: Vec<String>,
    pub grade_note: Option<String>,
    pub agent_s: Option<u64>,
    /// `[input, cache_read, cache_write, output]`.
    pub tokens: Option<[i64; 4]>,
    pub tokens_scope: Option<String>,
    pub cost_usd: Option<f64>,
    pub cost_null_reason: Option<String>,
    pub effective_model: Option<String>,
    pub effective_tier: Option<String>,
    pub leak_suspects: Vec<LeakOut>,
    /// Por que a varredura de vazamento ou a conferência das instruções não rodou; nulo quando rodou ou não se aplica.
    pub unscanned: Option<String>,
    /// O id da lista de cotas da conta que a sessão usou.
    pub account: Option<String>,
    /// O envelope de leitura do agente; registro de antes do campo não foi isolado (`none`).
    pub isolation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CompetitorInfo {
    pub id: String,
    pub name: String,
    pub harness: String,
    pub model: String,
    pub effort: Option<String>,
    pub engine: Option<String>,
    /// A velocidade pedida; rodada de antes do campo não tem.
    pub service_tier: Option<String>,
}

impl CompetitorInfo {
    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        let id = text("id")?;
        Some(Self {
            name: text("name").unwrap_or_else(|| id.clone()),
            id,
            harness: text("harness").unwrap_or_else(|| "?".to_owned()),
            model: text("model").unwrap_or_else(|| "?".to_owned()),
            effort: text("effort"),
            engine: text("engine"),
            service_tier: text("service_tier"),
        })
    }

    /// Nome com harness e modelo, sempre: dois competidores com o mesmo nome não se confundem.
    fn label(&self) -> String {
        let harness = match &self.engine {
            Some(engine) => format!("{} via motor {engine}", self.harness),
            None => self.harness.clone(),
        };
        let effort = self.effort.as_ref().map(|effort| format!(" · {effort}")).unwrap_or_default();
        let tier = self.service_tier.as_ref().map(|tier| format!(" · velocidade {tier}")).unwrap_or_default();
        format!("{} ({harness} · {}{effort}{tier})", self.name, self.model)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LeakOut {
    pub kind: String,
    pub tool: String,
    pub excerpt: String,
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// Registro sem `leak_scan` é de antes do campo: não se sabe se a varredura rodou, e ele não passa por limpo.
fn unscanned_reason(record: &Value) -> Option<String> {
    let Some(leak) = record.get("leak_scan") else { return Some("estado da varredura desconhecido, registro sem o campo".to_owned()) };
    let pending = |label: &str, state: &Value| state.as_str().filter(|state| *state != "ok").map(|state| format!("{label} {state}"));
    let parts: Vec<String> = [pending("vazamento", leak), pending("instruções", &record["instructions_check"])].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Lê uma execução; sem caso ou sem id do competidor, o registro não serve ao placar.
pub(crate) fn parse_record(record: &Value) -> Option<Exec> {
    let score = &record["score"];
    let tokens = &record["tokens"];
    let token = |key: &str| tokens[key].as_i64();
    let leak_suspects = record["leak_suspects"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| LeakOut {
                    kind: text_of(&item["kind"]).unwrap_or_default(),
                    tool: text_of(&item["tool"]).unwrap_or_default(),
                    excerpt: text_of(&item["excerpt"]).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Exec {
        case: record["case"].as_str()?.to_owned(),
        category: text_of(&record["category"]),
        competitor: CompetitorInfo::from_value(&record["competitor"])?,
        repeat: record["repeat"].as_u64().unwrap_or(1),
        env: text_of(&record["env"]).unwrap_or_else(|| "?".to_owned()),
        env_left_on: strings(&record["env_left_on"]),
        env_removed: strings(&record["env_removed"]),
        status: text_of(&record["status"]).unwrap_or_else(|| "?".to_owned()),
        invalid_reason: text_of(&record["invalid_reason"]),
        artifact: text_of(&record["artifact"]["file"]),
        score: score["pct"].as_f64().map(|pct| (pct, score["regressions"].as_u64().unwrap_or(0))),
        failed: strings(&record["failed"]),
        grade_note: text_of(&record["grade_note"]),
        agent_s: record["time"]["agent_s"].as_u64(),
        tokens: (|| Some([token("input")?, token("cache_read")?, token("cache_write")?, token("output")?]))(),
        tokens_scope: text_of(&record["tokens_scope"]),
        cost_usd: record["cost"]["usd"].as_f64(),
        cost_null_reason: text_of(&record["cost"]["null_reason"]),
        effective_model: text_of(&record["effective"]["model"]),
        effective_tier: text_of(&record["effective"]["service_tier"]),
        leak_suspects,
        unscanned: unscanned_reason(record),
        account: text_of(&record["account"]),
        isolation: text_of(&record["isolation"]).unwrap_or_else(|| "none".to_owned()),
    })
}

impl Exec {
    fn graded(&self) -> Option<(f64, u64)> {
        if graded(&self.status) { self.score } else { None }
    }

    /// Por que a execução ficou sem nota: o status, com o motivo do `invalid`; status com nota e sem `score` também.
    fn ungraded_reason(&self) -> String {
        match (&self.invalid_reason, graded(&self.status)) {
            (_, true) => format!("{} sem score no registro", self.status),
            (Some(reason), false) => format!("{} ({reason})", self.status),
            (None, false) => self.status.clone(),
        }
    }
}

/// O que ficou ligado no ambiente de um competidor: a marca vai junto do nome no placar.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct EnvMark {
    pub env: String,
    pub left_on: Vec<String>,
    pub removed: Vec<String>,
}

impl EnvMark {
    fn text(&self) -> String {
        let mut out = format!("env {}", self.env);
        if !self.left_on.is_empty() {
            let _ = write!(out, ": ficou ligado {}", self.left_on.join(", "));
        }
        if !self.removed.is_empty() {
            let _ = write!(out, "; saiu também {}", self.removed.join(", "));
        }
        out
    }
}

/// Custo de uma execução: o gravado; sem ele, os tokens preçados agora pela tabela; sem os dois, o motivo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ExecCost {
    pub usd: Option<f64>,
    /// `record` (o `cost.usd` do registro) ou `table_estimate` (tokens × tabela, feito pelo placar).
    pub source: Option<&'static str>,
    pub null_reason: Option<String>,
}

impl ExecCost {
    /// Sem registro de uso, a execução não gastou; com uso sem preço, gastou e não dá para contar.
    pub(crate) fn unpriced(&self) -> bool {
        self.usd.is_none() && !without_use(self.null_reason.as_deref())
    }
}

pub(crate) fn exec_cost(exec: &Exec, pricing: &Pricing) -> ExecCost {
    if let Some(usd) = exec.cost_usd {
        return ExecCost { usd: Some(usd), source: Some("record"), null_reason: None };
    }
    let none = |reason: String| ExecCost { usd: None, source: None, null_reason: Some(reason) };
    // O registro já sabe que o modelo do motor é desconhecido: a tabela não acertaria.
    if exec.cost_null_reason.as_deref() == Some("engine_model_unknown") {
        return none("engine_model_unknown".to_owned());
    }
    let Some(tokens) = exec.tokens else {
        return none(exec.cost_null_reason.clone().unwrap_or_else(|| "no_tokens".to_owned()));
    };
    // Em motor, o modelo efetivo do transcript pode ser o apelido da Anthropic; o pedido é o do provedor.
    let model = match (&exec.competitor.engine, &exec.effective_model) {
        (None, Some(model)) => model.clone(),
        _ => exec.competitor.model.clone(),
    };
    let estimate = price(&model, tokens, pricing);
    match estimate.cost_usd {
        Some(usd) => ExecCost { usd: Some(usd), source: Some("table_estimate"), null_reason: None },
        None if !estimate.has_usage => none("no_usage".to_owned()),
        None => {
            let models = if estimate.missing_models.is_empty() { model } else { estimate.missing_models.join(", ") };
            none(format!("missing_models: {models}"))
        }
    }
}

/// `US$ 1.23`; o zero sai sem sinal (a soma de valores minúsculos pode dar `-0.00`).
pub(crate) fn usd(value: f64) -> String {
    let text = format!("{value:.2}");
    if text.trim_start_matches('-').bytes().all(|byte| byte == b'0' || byte == b'.') {
        "US$ 0.00".to_owned()
    } else {
        format!("US$ {text}")
    }
}

/// Tokens de uma execução (`[input, cache_read, cache_write, output]`) pela tabela. O registro não separa o cache
/// de 1 h: toda escrita sai pela tarifa de 5 min.
pub(crate) fn price(model: &str, [input, cache_read, cache_write, output]: [i64; 4], pricing: &Pricing) -> SessionCost {
    let row = UsageRow {
        ts: LocalTs(0),
        source: "bench".to_owned(),
        provider: String::new(),
        model: model.to_owned(),
        project: String::new(),
        session_id: String::new(),
        input,
        output,
        cache_write,
        cache_read,
        subagente: false,
        account_id: None,
        codex_long_context: false,
        cache_write_1h: 0,
        fast: false,
        regravado: 0,
        regravado_1h: 0,
        reported_usd: None,
    };
    session_cost::estimate_rows(vec![row], pricing)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Ungraded {
    pub case: String,
    pub status: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CostSummary {
    /// Soma das execuções com custo (gravado ou estimado).
    pub total_usd: f64,
    /// `total_usd` dividido pelos casos com custo (com repetição, as execuções de um caso contam uma vez).
    pub per_case_usd: Option<f64>,
    pub with_cost: usize,
    /// Quantas dessas vieram da tabela, não do registro.
    pub estimated: usize,
    /// Execuções sem custo e o motivo.
    pub without: Vec<Ungraded>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CompetitorRow {
    #[serde(flatten)]
    pub info: CompetitorInfo,
    pub label: String,
    pub env: Vec<EnvMark>,
    pub executions: usize,
    pub graded: usize,
    /// Média simples, uma casa, das notas por caso; com `--repeat`, a nota do caso é a média das repetições com
    /// nota, e o caso repetido não pesa mais que os outros.
    pub mean_pct: Option<f64>,
    /// Soma, por caso, da maior regressão entre as execuções com nota (sem repetição, a soma de todas).
    pub regressions: u64,
    /// Só das execuções com nota.
    pub mean_agent_s: Option<f64>,
    pub cost: CostSummary,
    pub tokens_scope: Vec<String>,
    /// Velocidade que os transcripts mostram → execuções; `?` quando o transcript não diz.
    pub effective_tiers: BTreeMap<String, usize>,
    pub ungraded: Vec<Ungraded>,
    pub ungraded_by_status: BTreeMap<String, usize>,
    /// Execuções sem a varredura de vazamento (ou sem a conferência das instruções), com o motivo.
    pub unscanned: Vec<Ungraded>,
    /// Casos das execuções que rodaram sem envelope de leitura: a nota não prova que o agente ficou na cópia.
    pub unisolated: Vec<String>,
    /// Execuções suspeitas (tentaram ler fora da cópia), com os tipos do que tentaram.
    pub suspect: Vec<Ungraded>,
    /// O dono seguiu sem ele: o que não fez saiu da rodada.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dropped: bool,
    /// Casos da rodada sem `record.json` deste competidor (rodada interrompida).
    pub missing_cases: Vec<String>,
    /// Por caso com duas ou mais execuções com nota: a maior `pct` menos a menor.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variation_by_case: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variation: Option<Variation>,
    /// Com `repeat` > 1 no `run.json`: por caso com algum registro, as repetições sem registro.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub missing_repeats: BTreeMap<String, Vec<u64>>,
}

/// A variação observada entre repetições do mesmo competidor: a média e a maior das diferenças por caso.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Variation {
    pub mean: f64,
    pub max: f64,
    pub n_cases: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Cell {
    pub status: String,
    pub pct: Option<f64>,
    pub regressions: Option<u64>,
    pub cost: ExecCost,
    pub agent_s: Option<u64>,
    pub grade_note: Option<String>,
    /// Com repetição: quantas execuções a célula junta (a nota é a média das com nota, o custo a soma, o tempo a
    /// média e as regressões a maior).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<usize>,
    /// `repeat` da rodada, quando passa de 1: `runs` menor que ele é repetição que falta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u64>,
    /// Com duas ou mais execuções com nota: a maior `pct` menos a menor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variation: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CaseRow {
    pub case: String,
    /// `back`, `front` ou nulo.
    pub category: Option<String>,
    /// Por id de competidor; competidor sem registro no caso fica de fora.
    pub cells: BTreeMap<String, Cell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct SuspectCase {
    pub case: String,
    /// Competidores cuja nota no caso entrou na comparação (com nota e sem `grade_note`). Com repetição, o
    /// competidor só conta como falho num teste que falhou em todas as repetições comparadas dele.
    pub compared: usize,
    pub competitors: usize,
    pub tests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct LeakRow {
    pub case: String,
    pub competitor: String,
    #[serde(flatten)]
    pub leak: LeakOut,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Report {
    pub run_id: String,
    pub env: Option<String>,
    /// O `--category` da rodada; nulo = todas.
    pub category: Option<String>,
    /// Cota de 7 dias de cada conta usada, no começo e no fim da rodada.
    pub quota: QuotaBoard,
    pub competitors: Vec<CompetitorRow>,
    pub cases: Vec<CaseRow>,
    pub suspect_tests: Vec<SuspectCase>,
    pub leak_suspects: Vec<LeakRow>,
    /// Registros que o placar não leu, com o motivo: o placar sai sem eles.
    pub unreadable: Vec<String>,
    /// Não se sabe quem saiu da comparação: sem veredito, que poderia ser de quem saiu.
    #[serde(skip)]
    pub dropped_unread: bool,
}

/// O custo é nulo porque não houve uso; por qualquer outro motivo, gastou e não dá para contar.
pub(crate) fn without_use(null_reason: Option<&str>) -> bool {
    matches!(null_reason, Some("no_usage" | "no_tokens" | "no_transcript"))
}

/// Uma conta usada na rodada: quem a usou e o uso de 7 dias lido no começo e no fim.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct QuotaRow {
    /// O id da lista de cotas (`claude:<config_dir>`, `codex:<CODEX_HOME>`); nulo quando a conta não foi identificada.
    pub account: Option<String>,
    pub label: Option<String>,
    pub competitors: Vec<String>,
    /// Nulo quando a conta não estava na leitura.
    pub start: Option<Reading>,
    pub end: Option<Reading>,
}

/// O uso de 7 dias de uma conta numa leitura; nulos quando a conta não tinha a janela.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Reading {
    pub pct: Option<f64>,
    pub reset_ts: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct QuotaBoard {
    pub accounts: Vec<QuotaRow>,
    /// Nulo quando a rodada não tem a leitura da fase.
    pub start: Option<QuotaRead>,
    pub end: Option<QuotaRead>,
}

/// Uma leitura da lista de cotas: quando a bancada leu e, na falha, o motivo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct QuotaRead {
    pub read_ts: f64,
    pub error: Option<String>,
}

/// Mesma conta: o caminho do Claude pela regra do servidor (barra final, link, Windows); os outros ids sem a barra final.
pub(crate) fn same_account(a: &str, b: &str) -> bool {
    match (a.strip_prefix("claude:"), b.strip_prefix("claude:")) {
        (Some(a), Some(b)) => known_config_dir([a], b).is_some(),
        _ => a.trim_end_matches(['/', '\\']) == b.trim_end_matches(['/', '\\']),
    }
}

/// A conta de cada execução, ligada à leitura de 7 dias do começo e do fim. Claude sem conta na abertura é a padrão
/// (`default` na leitura); outra sem conta fica sem id. A ordem é a dos competidores.
fn quota_board(run: &Value, competitors: &[CompetitorInfo], execs: &[Exec]) -> QuotaBoard {
    let reading = |phase: &str| &run["quota"][phase];
    let accounts = |phase: &str| reading(phase)["accounts"].as_array().cloned().unwrap_or_default();
    let (start, end) = (accounts("start"), accounts("end"));
    let default_id = start.iter().chain(&end).find(|account| account["default"] == true).and_then(|account| account["id"].as_str());
    let same = |a: Option<&str>, b: Option<&str>| match (a, b) {
        (Some(a), Some(b)) => same_account(a, b),
        (a, b) => a == b,
    };
    let mut rows: Vec<QuotaRow> = Vec::new();
    for info in competitors {
        let used: BTreeSet<Option<&str>> = execs.iter().filter(|exec| exec.competitor.id == info.id).map(|exec| exec.account.as_deref()).collect();
        for account in used {
            let id = account.or_else(|| default_id.filter(|_| info.harness == "claude"));
            if let Some(row) = rows.iter_mut().find(|row| same(row.account.as_deref(), id)) {
                if !row.competitors.contains(&info.id) {
                    row.competitors.push(info.id.clone());
                }
                continue;
            }
            let find = |list: &[Value]| id.and_then(|id| list.iter().find(|account| account["id"].as_str().is_some_and(|known| same_account(known, id))).cloned());
            let (first, last) = (find(&start), find(&end));
            let usage = |account: &Value| Reading { pct: account["pct_7d"].as_f64(), reset_ts: account["reset_ts"].as_f64() };
            rows.push(QuotaRow {
                account: id.map(str::to_owned),
                label: first.iter().chain(&last).find_map(|account| text_of(&account["label"])),
                competitors: vec![info.id.clone()],
                start: first.as_ref().map(usage),
                end: last.as_ref().map(usage),
            });
        }
    }
    let read = |phase: &str| reading(phase)["read_ts"].as_f64().map(|read_ts| QuotaRead { read_ts, error: text_of(&reading(phase)["error"]) });
    QuotaBoard { accounts: rows, start: read("start"), end: read("end") }
}

/// O que `load` devolve: o `run.json`, as execuções lidas e os registros que ficaram de fora, com o motivo.
pub(crate) type Loaded = (Value, Vec<Exec>, Vec<String>);

/// Lê `run.json` e `exec/*/record.json` de uma rodada, qualquer que seja o nome da pasta da execução.
///
/// # Errors
///
/// `run.json` ausente ou ilegível, ou a pasta `exec` que não abre.
pub(crate) fn load(run_dir: &Path) -> Result<Loaded, String> {
    #[cfg(test)]
    crate::on_loop::note();
    let run_file = run_dir.join("run.json");
    let text = std::fs::read_to_string(&run_file).map_err(|error| format!("{}: {error}", run_file.display()))?;
    let mut run: Value = serde_json::from_str(&text).map_err(|error| format!("{}: {error}", run_file.display()))?;
    let mut unreadable = Vec::new();
    match crate::service::dropped_in(run_dir) {
        Ok(dropped) if dropped.is_empty() => {}
        Ok(dropped) => run["dropped"] = serde_json::json!(dropped),
        Err(error) => {
            unreadable.push(format!("{error}; sem saber quem saiu da comparação, o placar não dá veredito"));
            run["dropped_unread"] = true.into();
        }
    }
    let exec_dir = run_dir.join("exec");
    let mut dirs: Vec<_> = match std::fs::read_dir(&exec_dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("{}: {error}", exec_dir.display())),
    };
    dirs.sort();
    let mut execs: Vec<Exec> = Vec::new();
    for dir in dirs {
        let path = dir.join("record.json");
        let parsed = std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|error| error.to_string()))
            .and_then(|value| parse_record(&value).ok_or_else(|| "sem case ou competitor.id".to_owned()));
        match parsed {
            Ok(exec) if execs.iter().any(|seen| seen.case == exec.case && seen.competitor.id == exec.competitor.id && seen.repeat == exec.repeat) => {
                let repeat = if exec.repeat > 1 { format!(" (repetição {})", exec.repeat) } else { String::new() };
                unreadable.push(format!("{}: registro repetido de {} × {}{repeat}", path.display(), exec.case, exec.competitor.id));
            }
            Ok(exec) => execs.push(exec),
            Err(reason) => unreadable.push(format!("{}: {reason}", path.display())),
        }
    }
    Ok((run, execs, unreadable))
}

/// O placar. A ordem dos competidores e dos casos é a do `run.json`; o que só aparece nos registros vem depois.
pub(crate) fn build(run_id: &str, run: &Value, execs: &[Exec], unreadable: Vec<String>, pricing: &Pricing) -> Report {
    let mut competitors: Vec<CompetitorInfo> =
        run["competitors"].as_array().map(|items| items.iter().filter_map(CompetitorInfo::from_value).collect()).unwrap_or_default();
    let mut extra: Vec<&CompetitorInfo> =
        execs.iter().map(|exec| &exec.competitor).filter(|info| !competitors.iter().any(|known| known.id == info.id)).collect();
    extra.sort_by(|a, b| a.id.cmp(&b.id));
    extra.dedup_by(|a, b| a.id == b.id);
    let extra: Vec<CompetitorInfo> = extra.into_iter().cloned().collect();
    competitors.extend(extra);

    let mut cases: Vec<String> = run["cases"].as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
    let extra_cases: BTreeSet<String> = execs.iter().map(|exec| exec.case.clone()).filter(|case| !cases.contains(case)).collect();
    cases.extend(extra_cases);

    // Rodada de antes do `--repeat`: uma execução por par.
    let repeat = run["repeat"].as_u64().unwrap_or(1).max(1);
    let costs: Vec<ExecCost> = execs.iter().map(|exec| exec_cost(exec, pricing)).collect();
    let dropped = strings(&run["dropped"]);
    let rows = competitors
        .iter()
        .map(|info| {
            let mut row = competitor_row(info, &cases, execs, &costs, repeat);
            // Quem saiu da comparação não deve nada: vale o que já tinha terminado.
            if dropped.contains(&info.id) {
                row.dropped = true;
                row.missing_cases.clear();
                row.missing_repeats.clear();
            }
            row
        })
        .collect();
    let case_rows = cases.iter().map(|case| case_row(case, execs, &costs, repeat)).collect();
    let leak_suspects = execs
        .iter()
        .flat_map(|exec| exec.leak_suspects.iter().map(|leak| LeakRow { case: exec.case.clone(), competitor: exec.competitor.id.clone(), leak: leak.clone() }))
        .collect();
    Report {
        run_id: run_id.to_owned(),
        env: run["env"].as_str().map(str::to_owned),
        category: run["category"].as_str().map(str::to_owned),
        quota: quota_board(run, &competitors, execs),
        suspect_tests: suspects(&cases, competitors.len(), execs),
        competitors: rows,
        cases: case_rows,
        leak_suspects,
        unreadable,
        dropped_unread: run["dropped_unread"] == true,
    }
}

fn case_row(case: &str, execs: &[Exec], costs: &[ExecCost], repeat: u64) -> CaseRow {
    let mut groups: BTreeMap<String, Vec<(&Exec, &ExecCost)>> = BTreeMap::new();
    for (exec, cost) in execs.iter().zip(costs).filter(|(exec, _)| exec.case == case) {
        groups.entry(exec.competitor.id.clone()).or_default().push((exec, cost));
    }
    let cells = groups.into_iter().map(|(id, runs)| (id, cell(&runs, repeat))).collect();
    // A categoria vem do registro: o `run.json` guarda só a lista de casos.
    let category = execs.iter().filter(|exec| exec.case == case).find_map(|exec| exec.category.clone());
    CaseRow { case: case.to_owned(), category, cells }
}

/// A célula de um competidor num caso; com uma execução, ela como está no registro. Com `repeat` > 1, a célula diz
/// quantas das repetições têm registro.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "poucas execuções, tempo em segundos")]
fn cell(runs: &[(&Exec, &ExecCost)], repeat: u64) -> Cell {
    let graded: Vec<(&Exec, (f64, u64))> = runs.iter().filter_map(|(exec, _)| exec.graded().map(|grade| (*exec, grade))).collect();
    let (first, first_cost) = runs[0];
    let repeated = repeat > 1 || runs.len() > 1;
    let (counted, expected) = if repeated { (Some(runs.len()), (repeat > 1).then_some(repeat)) } else { (None, None) };
    if runs.len() == 1 {
        let grade = first.graded();
        return Cell {
            status: first.status.clone(),
            pct: grade.map(|(pct, _)| pct),
            regressions: grade.map(|(_, regressions)| regressions),
            cost: first_cost.clone(),
            agent_s: first.agent_s,
            grade_note: first.grade_note.clone(),
            runs: counted,
            repeat: expected,
            variation: None,
        };
    }
    let pcts: Vec<f64> = graded.iter().map(|(_, (pct, _))| *pct).collect();
    let priced: Vec<&ExecCost> = runs.iter().map(|(_, cost)| *cost).filter(|cost| cost.usd.is_some()).collect();
    let cost = if priced.is_empty() {
        first_cost.clone()
    } else {
        let estimated = priced.iter().any(|cost| cost.source == Some("table_estimate"));
        ExecCost {
            usd: Some(priced.iter().filter_map(|cost| cost.usd).sum()),
            source: Some(if estimated { "table_estimate" } else { "record" }),
            null_reason: None,
        }
    };
    let times: Vec<u64> = graded.iter().filter_map(|(exec, _)| exec.agent_s).collect();
    Cell {
        // O status da primeira com nota; sem nenhuma, o da primeira.
        status: graded.first().map_or(first, |(exec, _)| *exec).status.clone(),
        pct: mean_tenths(&pcts),
        regressions: graded.iter().map(|(_, (_, regressions))| *regressions).max(),
        cost,
        agent_s: (!times.is_empty()).then(|| (times.iter().sum::<u64>() as f64 / times.len() as f64).round() as u64),
        grade_note: runs.iter().find_map(|(exec, _)| exec.grade_note.clone()),
        runs: counted,
        repeat: expected,
        variation: spread(&pcts),
    }
}

/// A maior nota menos a menor, uma casa; com menos de duas, nada.
fn spread(pcts: &[f64]) -> Option<f64> {
    if pcts.len() < 2 {
        return None;
    }
    let max = pcts.iter().copied().fold(f64::MIN, f64::max);
    let min = pcts.iter().copied().fold(f64::MAX, f64::min);
    Some(((max - min) * 10.0).round() / 10.0)
}

#[allow(clippy::cast_precision_loss, reason = "poucas execuções")]
fn competitor_row(info: &CompetitorInfo, cases: &[String], execs: &[Exec], costs: &[ExecCost], repeat: u64) -> CompetitorRow {
    let mine: Vec<(&Exec, &ExecCost)> = execs.iter().zip(costs).filter(|(exec, _)| exec.competitor.id == info.id).collect();
    let graded: Vec<(f64, u64, Option<u64>)> =
        mine.iter().filter_map(|(exec, _)| exec.graded().map(|(pct, regressions)| (pct, regressions, exec.agent_s))).collect();
    let ungraded: Vec<Ungraded> = mine
        .iter()
        .filter(|(exec, _)| exec.graded().is_none())
        .map(|(exec, _)| Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason: exec.ungraded_reason() })
        .collect();
    let unscanned: Vec<Ungraded> = mine
        .iter()
        .filter_map(|(exec, _)| exec.unscanned.clone().map(|reason| Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason }))
        .collect();
    let mut ungraded_by_status = BTreeMap::new();
    for item in &ungraded {
        *ungraded_by_status.entry(item.status.clone()).or_insert(0) += 1;
    }
    let env: BTreeSet<EnvMark> =
        mine.iter().map(|(exec, _)| EnvMark { env: exec.env.clone(), left_on: exec.env_left_on.clone(), removed: exec.env_removed.clone() }).collect();
    let tokens_scope: BTreeSet<String> = mine.iter().filter_map(|(exec, _)| exec.tokens_scope.clone()).collect();
    let mut effective_tiers = BTreeMap::new();
    for (exec, _) in &mine {
        *effective_tiers.entry(exec.effective_tier.clone().unwrap_or_else(|| "?".to_owned())).or_insert(0) += 1;
    }
    let with_cost: Vec<(f64, &'static str)> = mine.iter().filter_map(|(_, cost)| cost.usd.zip(cost.source)).collect();
    let total_usd: f64 = with_cost.iter().map(|(usd, _)| usd).sum();
    // Com repetição, o custo de um caso é o das execuções dele juntas.
    let cases_with_cost: BTreeSet<&str> = mine.iter().filter(|(_, cost)| cost.usd.is_some()).map(|(exec, _)| exec.case.as_str()).collect();
    let cost = CostSummary {
        total_usd,
        per_case_usd: (!cases_with_cost.is_empty()).then(|| total_usd / cases_with_cost.len() as f64),
        with_cost: with_cost.len(),
        estimated: with_cost.iter().filter(|(_, source)| *source == "table_estimate").count(),
        without: mine
            .iter()
            .filter(|(_, cost)| cost.usd.is_none())
            .map(|(exec, cost)| Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason: cost.null_reason.clone().unwrap_or_default() })
            .collect(),
    };
    let times: Vec<u64> = graded.iter().filter_map(|(_, _, time)| *time).collect();
    // A nota de cada caso é a média das repetições com nota: o caso repetido não pesa mais que os outros.
    let mut by_case: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut worst_regressions: BTreeMap<&str, u64> = BTreeMap::new();
    for (exec, _) in &mine {
        if let Some((pct, regressions)) = exec.graded() {
            by_case.entry(exec.case.as_str()).or_default().push(pct);
            let worst = worst_regressions.entry(exec.case.as_str()).or_default();
            *worst = (*worst).max(regressions);
        }
    }
    let mut missing_repeats: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    if repeat > 1 {
        for case in cases {
            let done: BTreeSet<u64> = mine.iter().filter(|(exec, _)| exec.case == *case).map(|(exec, _)| exec.repeat).collect();
            let missing: Vec<u64> = (1..=repeat).filter(|k| !done.contains(k)).collect();
            // Caso sem registro nenhum já sai em `missing_cases`.
            if !done.is_empty() && !missing.is_empty() {
                missing_repeats.insert(case.clone(), missing);
            }
        }
    }
    let case_means: Vec<f64> = by_case.values().filter_map(|pcts| mean_tenths(pcts)).collect();
    let variation_by_case: BTreeMap<String, f64> =
        by_case.iter().filter_map(|(case, pcts)| spread(pcts).map(|spread| ((*case).to_owned(), spread))).collect();
    let variation = (!variation_by_case.is_empty()).then(|| {
        let spreads: Vec<f64> = variation_by_case.values().copied().collect();
        Variation {
            mean: ((spreads.iter().sum::<f64>() / spreads.len() as f64) * 10.0).round() / 10.0,
            max: spreads.iter().copied().fold(0.0, f64::max),
            n_cases: spreads.len(),
        }
    });
    CompetitorRow {
        label: info.label(),
        info: info.clone(),
        env: env.into_iter().collect(),
        executions: mine.len(),
        graded: graded.len(),
        mean_pct: mean_tenths(&case_means),
        regressions: worst_regressions.values().sum(),
        mean_agent_s: (!times.is_empty()).then(|| times.iter().sum::<u64>() as f64 / times.len() as f64),
        cost,
        tokens_scope: tokens_scope.into_iter().collect(),
        effective_tiers,
        ungraded,
        ungraded_by_status,
        unscanned,
        unisolated: mine.iter().filter(|(exec, _)| exec.isolation == "none").map(|(exec, _)| exec.case.clone()).collect(),
        suspect: mine
            .iter()
            .filter(|(exec, _)| !exec.leak_suspects.is_empty())
            .map(|(exec, _)| {
                let kinds: BTreeSet<&str> = exec.leak_suspects.iter().map(|leak| leak.kind.as_str()).collect();
                Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason: kinds.into_iter().collect::<Vec<_>>().join(", ") }
            })
            .collect(),
        dropped: false,
        missing_cases: cases.iter().filter(|case| !mine.iter().any(|(exec, _)| exec.case == **case)).cloned().collect(),
        variation_by_case,
        variation,
        missing_repeats,
    }
}

/// Média com uma casa, somada em décimos inteiros: `pct` já tem uma casa, e a soma em `f64` decidiria o meio
/// (86,45) pelo erro binário.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, reason = "notas de 0 a 100 com uma casa")]
fn mean_tenths(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let tenths: i64 = values.iter().map(|value| (value * 10.0).round() as i64).sum();
    Some((tenths as f64 / values.len() as f64).round() / 10.0)
}

/// Ids que falharam em todos os competidores com nota no caso, com ao menos dois para comparar (R9). A nota com
/// `grade_note` (setup da nota quebrado pelo diff) dá todo id como falho e fica fora da comparação.
fn suspects(cases: &[String], competitors: usize, execs: &[Exec]) -> Vec<SuspectCase> {
    let mut out = Vec::new();
    for case in cases {
        // Por competidor, os ids que falharam em todas as repetições comparadas dele.
        let mut failed_by: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for exec in execs.iter().filter(|exec| exec.case == *case && exec.graded().is_some() && exec.grade_note.is_none()) {
            let failed: BTreeSet<&str> = exec.failed.iter().map(String::as_str).collect();
            failed_by
                .entry(exec.competitor.id.as_str())
                .and_modify(|seen| seen.retain(|id| failed.contains(id)))
                .or_insert(failed);
        }
        if failed_by.len() < 2 {
            continue;
        }
        let mut sets = failed_by.values();
        let mut tests = sets.next().cloned().unwrap_or_default();
        for set in sets {
            tests.retain(|id| set.contains(id));
        }
        if !tests.is_empty() {
            out.push(SuspectCase { case: case.clone(), compared: failed_by.len(), competitors, tests: tests.into_iter().map(str::to_owned).collect() });
        }
    }
    out
}

/// O placar em texto, para o terminal.
pub(crate) fn text(report: &Report) -> String {
    let mut out = String::new();
    let executions: usize = report.competitors.iter().map(|row| row.executions).sum();
    let _ = write!(out, "rodada {} · {executions} execuções", report.run_id);
    if let Some(env) = &report.env {
        let _ = write!(out, " · ambiente pedido {env}");
    }
    if let Some(category) = &report.category {
        let _ = write!(out, " · categoria {category}");
    }
    out.push('\n');
    for line in &report.unreadable {
        let _ = writeln!(out, "aviso: registro fora do placar: {line}");
    }

    out.push_str("\ncompetidores\n");
    for row in &report.competitors {
        let marks: Vec<String> = row.env.iter().map(EnvMark::text).collect();
        let marks = if marks.is_empty() { "sem registro".to_owned() } else { marks.join(" | ") };
        let _ = writeln!(out, "  {}  {} [{marks}]", row.info.id, row.label);
        let mean = row.mean_pct.map_or_else(|| "sem nota".to_owned(), |pct| format!("{pct:.1}%"));
        let time = row.mean_agent_s.map_or_else(|| "?".to_owned(), |secs| format!("{secs:.0} s"));
        let _ = writeln!(out, "    média {mean} em {} com nota · regressões {} · tempo médio {time}", row.graded, row.regressions);
        if let Some(variation) = &row.variation {
            let cases: Vec<String> = row.variation_by_case.iter().map(|(case, spread)| format!("{case} {spread:.1}")).collect();
            let _ = writeln!(
                out,
                "    variação observada: média {:.1} pp, maior {:.1} pp em {} caso(s) repetido(s) ({})",
                variation.mean,
                variation.max,
                variation.n_cases,
                cases.join("; ")
            );
        }
        let _ = writeln!(out, "    custo {}", cost_line(&row.cost, &row.tokens_scope));
        if !row.effective_tiers.is_empty() {
            let tiers: Vec<String> = row.effective_tiers.iter().map(|(tier, count)| format!("{tier} {count}")).collect();
            let _ = writeln!(out, "    velocidade no transcript: {}", tiers.join(", "));
        }
        if row.ungraded.is_empty() {
            out.push_str("    sem nota: nenhuma\n");
        } else {
            let items: Vec<String> = row.ungraded.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
            let _ = writeln!(out, "    sem nota: {} ({})", row.ungraded.len(), items.join("; "));
        }
        if !row.unscanned.is_empty() {
            let items: Vec<String> = row.unscanned.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
            let _ = writeln!(out, "    sem varredura: {} ({})", row.unscanned.len(), items.join("; "));
        }
        if !row.unisolated.is_empty() {
            let _ = writeln!(out, "    sem isolamento: {} ({})", row.unisolated.len(), row.unisolated.join(", "));
        }
        if !row.suspect.is_empty() {
            let items: Vec<String> = row.suspect.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
            let _ = writeln!(out, "    suspeita: {} ({})", row.suspect.len(), items.join("; "));
        }
        if row.dropped {
            let _ = writeln!(out, "    saiu da comparação: vale só o que já tinha terminado");
        }
        if !row.missing_cases.is_empty() {
            let _ = writeln!(out, "    sem registro: {}", row.missing_cases.join(", "));
        }
        if !row.missing_repeats.is_empty() {
            let items: Vec<String> = row
                .missing_repeats
                .iter()
                .map(|(case, missing)| format!("{case} {}", missing.iter().map(|k| format!("r{k}")).collect::<Vec<_>>().join(", ")))
                .collect();
            let _ = writeln!(out, "    faltam: {}", items.join("; "));
        }
    }

    out.push_str("\ncaso × competidor\n");
    out.push_str(&matrix(report));

    out.push_str("\ntestes suspeitos (falharam em todos os competidores com nota no caso)\n");
    if report.suspect_tests.is_empty() {
        out.push_str("  nenhum\n");
    }
    for suspect in &report.suspect_tests {
        let _ = writeln!(out, "  {} ({} de {} competidores comparados)", suspect.case, suspect.compared, suspect.competitors);
        for id in &suspect.tests {
            let _ = writeln!(out, "    {id}");
        }
    }

    out.push_str(&quota_text(&report.quota));

    out.push_str("\nsuspeitas de vazamento\n");
    let unscanned: usize = report.competitors.iter().map(|row| row.unscanned.len()).sum();
    if report.leak_suspects.is_empty() && unscanned == 0 {
        out.push_str("  nenhuma\n");
    }
    for row in &report.leak_suspects {
        let _ = writeln!(out, "  {} × {}  {} em {}: {}", row.case, row.competitor, row.leak.kind, row.leak.tool, row.leak.excerpt);
    }
    // Execução que não foi varrida não é limpa: o placar não afirma "nenhuma" por ela.
    if unscanned > 0 {
        let none = if report.leak_suspects.is_empty() { "nenhuma nas execuções varridas; " } else { "" };
        let _ = writeln!(out, "  {none}{unscanned} sem varredura (listadas nos competidores)");
    }
    out
}

fn quota_text(board: &QuotaBoard) -> String {
    let mut out = "\ncota de 7 dias por conta (começo → fim)\n".to_owned();
    if board.accounts.is_empty() {
        out.push_str("  nenhuma conta registrada\n");
    }
    let pct = |reading: Option<Reading>| reading.and_then(|reading| reading.pct).map_or_else(|| "?".to_owned(), |pct| format!("{pct:.1}%"));
    for row in &board.accounts {
        let name = match (&row.label, &row.account) {
            (_, None) => "conta não identificada".to_owned(),
            (Some(label), Some(id)) => format!("{label} ({id})"),
            (None, Some(id)) => id.clone(),
        };
        let _ = writeln!(out, "  {name} · {}: {} → {}", row.competitors.join(", "), pct(row.start), pct(row.end));
    }
    for (phase, read) in [("começo", &board.start), ("fim", &board.end)] {
        if let Some(error) = read.as_ref().and_then(|read| read.error.as_ref()) {
            let _ = writeln!(out, "  leitura do {phase} falhou: {error}");
        }
    }
    out
}

fn cost_line(cost: &CostSummary, scopes: &[String]) -> String {
    let mut out = if cost.with_cost == 0 {
        "sem valor".to_owned()
    } else {
        let mut text = usd(cost.total_usd);
        if cost.estimated > 0 {
            let _ = write!(text, " ({} de {} estimado(s) pela tabela)", cost.estimated, cost.with_cost);
        }
        if let Some(per_case) = cost.per_case_usd {
            let _ = write!(text, " · {} por caso", usd(per_case));
        }
        text
    };
    if !cost.without.is_empty() {
        let items: Vec<String> = cost.without.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
        let _ = write!(out, " · sem custo: {}", items.join("; "));
    }
    if !scopes.is_empty() {
        let _ = write!(out, " · tokens {}", scopes.join("/"));
    }
    out
}

fn matrix(report: &Report) -> String {
    let ids: Vec<&str> = report.competitors.iter().map(|row| row.info.id.as_str()).collect();
    let mut table: Vec<Vec<String>> = vec![std::iter::once("caso".to_owned()).chain(ids.iter().map(|id| (*id).to_owned())).collect()];
    let (mut estimated, mut noted) = (false, false);
    for row in &report.cases {
        let mut line = vec![row.category.as_ref().map_or_else(|| row.case.clone(), |category| format!("{} [{category}]", row.case))];
        for id in &ids {
            let Some(cell) = row.cells.get(*id) else {
                line.push("—".to_owned());
                continue;
            };
            let mut text = match (cell.pct, cell.regressions) {
                (Some(pct), Some(regressions)) => format!("{pct:.1}% r{regressions}"),
                _ => cell.status.clone(),
            };
            if let Some(runs) = cell.runs {
                match cell.repeat {
                    Some(repeat) if (runs as u64) < repeat => {
                        let _ = write!(text, " {runs}/{repeat}");
                    }
                    _ => {
                        let _ = write!(text, " {runs}×");
                    }
                }
                if let Some(spread) = cell.variation {
                    let _ = write!(text, " Δ{spread:.1}");
                }
            }
            if cell.grade_note.is_some() {
                noted = true;
                text.push('!');
            }
            if let Some(usd) = cell.cost.usd {
                let _ = write!(text, " {}", self::usd(usd));
                if cell.cost.source == Some("table_estimate") {
                    estimated = true;
                    text.push('*');
                }
            }
            line.push(text);
        }
        table.push(line);
    }
    let widths: Vec<usize> = (0..table[0].len()).map(|column| table.iter().map(|line| line[column].chars().count()).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for line in &table {
        let cells: Vec<String> = line.iter().zip(&widths).map(|(cell, width)| format!("{cell}{}", " ".repeat(width - cell.chars().count()))).collect();
        let _ = writeln!(out, "  {}", cells.join("  ").trim_end());
    }
    out.push_str("  rN = regressões; — = sem registro\n");
    if report.cases.iter().any(|row| row.cells.values().any(|cell| cell.runs.is_some())) {
        out.push_str("  N× = execuções juntas na célula (nota média, maior regressão, custo somado); k/N = só k das N repetições com registro; Δ = maior nota menos a menor\n");
    }
    if estimated {
        out.push_str("  * custo estimado pela tabela (o registro não tem custo)\n");
    }
    if noted {
        out.push_str("  ! nota com o setup da nota quebrado pelo diff (todos os testes contam como falha)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pricing() -> (tempfile::TempDir, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        let pricing = Pricing::load(dir.path());
        (dir, pricing)
    }

    fn competitor(id: &str, harness: &str, model: &str) -> Value {
        json!({"id": id, "name": format!("Nome {id}"), "harness": harness, "model": model})
    }

    /// Registro com nota e custo gravado de US$ 1; `extra` troca campos de topo.
    fn record(case: &str, comp: &Value, pct: f64, regressions: u64, failed: &[&str], extra: Value) -> Value {
        let mut value = json!({
            "format": 1, "run_id": "r", "exec_id": format!("{case}__{}", comp["id"].as_str().unwrap()), "case": case,
            "competitor": comp, "env": "clean", "env_left_on": [], "env_removed": [], "status": "ok", "invalid_reason": null,
            "score": {"new_ok": 1, "new_total": 1, "pct": pct, "regressions": regressions, "missing_ids": 0},
            "failed": failed, "time": {"agent_s": 100, "setup_s": 1, "grade_s": 1},
            "tokens": null, "cost": {"usd": 1.0, "source": "table", "missing_models": [], "null_reason": null},
            "turns": 3, "files_changed": [], "effective": {"model": comp["model"]}, "tokens_scope": "all", "grade_note": null,
            "leak_suspects": [],
        });
        if let (Some(fields), Value::Object(more)) = (value.as_object_mut(), extra) {
            fields.extend(more);
        }
        value
    }

    fn execs(records: &[Value]) -> Vec<Exec> {
        records.iter().map(|record| parse_record(record).unwrap()).collect()
    }

    fn run(competitors: &[&Value], cases: &[&str]) -> Value {
        json!({"run_id": "r", "env": "clean", "competitors": competitors, "cases": cases})
    }

    #[test]
    fn mean_counts_only_graded_and_rounds_the_half_up_in_tenths() {
        let (_dir, pricing) = pricing();
        let a = competitor("a", "claude", "claude-opus-5-5");
        // 97,5 + 81,8 + 66,7 + 99,8 = 345,8 → média 86,45, que sai 86,5.
        let records = [
            record("C1", &a, 97.5, 0, &[], json!({})),
            record("C2", &a, 81.8, 1, &[], json!({})),
            record("C3", &a, 66.7, 2, &[], json!({})),
            record("C4", &a, 99.8, 0, &[], json!({})),
            record("C5", &a, 0.0, 0, &[], json!({"status": "account_limit", "score": null})),
            record("C6", &a, 0.0, 0, &[], json!({"status": "invalid", "invalid_reason": "esforço não aplicado", "score": null})),
            // Status com nota, mas o registro não trouxe o score: sem nota, com o porquê.
            record("C7", &a, 0.0, 0, &[], json!({"status": "timeout", "score": null})),
        ];
        let report = build("r", &run(&[&a], &["C1", "C2", "C3", "C4", "C5", "C6", "C7"]), &execs(&records), Vec::new(), &pricing);
        let row = &report.competitors[0];
        assert_eq!(row.mean_pct, Some(86.5));
        assert_eq!((row.graded, row.executions, row.regressions), (4, 7, 3));
        assert_eq!(row.ungraded_by_status, BTreeMap::from([("account_limit".to_owned(), 1), ("invalid".to_owned(), 1), ("timeout".to_owned(), 1)]));
        let reasons: Vec<&str> = row.ungraded.iter().map(|item| item.reason.as_str()).collect();
        assert_eq!(reasons, ["account_limit", "invalid (esforço não aplicado)", "timeout sem score no registro"]);
        let text = text(&report);
        assert!(text.contains("média 86.5% em 4 com nota · regressões 3 · tempo médio 100 s"), "{text}");
        assert!(text.contains("sem nota: 3 (C5 account_limit; C6 invalid (esforço não aplicado); C7 timeout sem score no registro)"), "{text}");
    }

    /// Por conta usada, a cota de 7 dias no começo e no fim; o Claude sem conta na abertura é a padrão da leitura.
    #[test]
    fn the_board_shows_the_7d_quota_of_each_account_used() {
        let (_dir, pricing) = pricing();
        let (a, b, c) = (competitor("a", "claude", "m"), competitor("b", "claude", "m"), competitor("c", "codex", "m"));
        let records = [
            record("C1", &a, 100.0, 0, &[], json!({"account": "claude:/h/.claude-x"})),
            record("C2", &a, 100.0, 0, &[], json!({"account": "claude:/h/.claude-x"})),
            record("C1", &b, 100.0, 0, &[], json!({"account": null})),
            record("C1", &c, 100.0, 0, &[], json!({"account": "codex:/h/.codex"})),
        ];
        let account = |id: &str, label: &str, default: bool, pct: f64| {
            json!({"id": id, "label": label, "provider": "claude", "default": default, "pct_7d": pct, "reset_ts": 900.0})
        };
        let mut run = run(&[&a, &b, &c], &["C1", "C2"]);
        run["quota"] = json!({
            "start": {"read_ts": 1.0, "error": null, "accounts": [account("claude:/h/.claude-x", "x", false, 40.0), account("claude:/h/.claude", "padrao", true, 10.0)]},
            "end": {"read_ts": 2.0, "error": null, "accounts": [account("claude:/h/.claude-x/", "x", false, 55.5)]},
        });
        let report = build("r", &run, &execs(&records), Vec::new(), &pricing);
        let pct = |reading: Option<Reading>| reading.map(|reading| reading.pct);
        let rows: Vec<_> = report.quota.accounts.iter()
            .map(|row| (row.account.as_deref(), row.competitors.iter().map(String::as_str).collect(), pct(row.start), pct(row.end)))
            .collect();
        assert_eq!(rows, [
            (Some("claude:/h/.claude-x"), vec!["a"], Some(Some(40.0)), Some(Some(55.5))),
            (Some("claude:/h/.claude"), vec!["b"], Some(Some(10.0)), None),
            (Some("codex:/h/.codex"), vec!["c"], None, None),
        ]);
        assert_eq!(report.quota.start, Some(QuotaRead { read_ts: 1.0, error: None }));
        let board = text(&report);
        assert!(board.contains("cota de 7 dias por conta (começo → fim)\n"), "{board}");
        assert!(board.contains("  x (claude:/h/.claude-x) · a: 40.0% → 55.5%\n"), "{board}");
        assert!(board.contains("  padrao (claude:/h/.claude) · b: 10.0% → ?\n"), "{board}");
        assert!(board.contains("  codex:/h/.codex · c: ? → ?\n"), "{board}");

        run["quota"]["end"] = json!({"read_ts": 2.0, "error": "HTTP 503: fora", "accounts": []});
        let report = build("r", &run, &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.quota.end, Some(QuotaRead { read_ts: 2.0, error: Some("HTTP 503: fora".into()) }));
        assert!(text(&report).contains("  leitura do fim falhou: HTTP 503: fora\n"), "{}", text(&report));
    }

    #[test]
    fn the_case_carries_its_category_and_the_run_its_filter() {
        let (_dir, pricing) = pricing();
        let a = competitor("a", "claude", "claude-opus-5-5");
        let records = [record("C1", &a, 100.0, 0, &[], json!({"category": "back"})), record("C2", &a, 50.0, 0, &[], json!({}))];
        let mut run = run(&[&a], &["C1", "C2"]);
        run["category"] = json!("back");
        let report = build("r", &run, &execs(&records), Vec::new(), &pricing);
        let categories: Vec<Option<&str>> = report.cases.iter().map(|row| row.category.as_deref()).collect();
        assert_eq!(categories, [Some("back"), None]);
        assert_eq!(report.category.as_deref(), Some("back"));
        let text = text(&report);
        assert!(text.contains(" · categoria back\n"), "{text}");
        assert!(text.contains("  C1 [back]"), "{text}");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!((&json["category"], &json["cases"][0]["category"]), (&json!("back"), &json!("back")));
    }

    #[test]
    fn name_carries_harness_model_and_env_mark() {
        let (_dir, pricing) = pricing();
        let codex = json!({"id": "cx", "name": "Codex", "harness": "codex", "model": "gpt-6.2-sol", "effort": "high"});
        let motor = json!({"id": "mt", "name": "Motor", "harness": "claude", "model": "gpt-6.2-sol", "engine": "sol"});
        let records = [
            record("C1", &codex, 50.0, 0, &[], json!({
                "env": "clean_partial", "env_left_on": ["codex_global_instructions", "codex_user_config"], "env_removed": ["codex_project_hooks"],
            })),
            record("C1", &motor, 50.0, 0, &[], json!({"env": "user"})),
        ];
        let report = build("r", &run(&[&codex, &motor], &["C1"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.competitors[0].label, "Codex (codex · gpt-6.2-sol · high)");
        assert_eq!(report.competitors[1].label, "Motor (claude via motor sol · gpt-6.2-sol)");
        let text = text(&report);
        assert!(
            text.contains("  cx  Codex (codex · gpt-6.2-sol · high) [env clean_partial: ficou ligado codex_global_instructions, codex_user_config; saiu também codex_project_hooks]\n"),
            "{text}"
        );
        assert!(text.contains("  mt  Motor (claude via motor sol · gpt-6.2-sol) [env user]\n"), "{text}");
    }

    #[test]
    fn suspects_are_the_ids_every_compared_competitor_failed() {
        let (_dir, pricing) = pricing();
        let (a, b, c) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"), competitor("c", "codex", "m"));
        let records = [
            record("C1", &a, 50.0, 0, &["t::comum", "t::so_a"], json!({})),
            record("C1", &b, 50.0, 0, &["t::comum", "t::so_b"], json!({})),
            // Setup da nota quebrado pelo diff: todo id falhou, e ele não decide o que é suspeito.
            record("C1", &c, 0.0, 0, &["t::comum", "t::so_a", "t::so_b"], json!({"grade_note": "setup_failed_after_agent_diff"})),
            // Um só competidor com nota no caso: nada para comparar.
            record("C2", &a, 0.0, 0, &["t::x"], json!({})),
            record("C2", &b, 0.0, 0, &["t::x"], json!({"status": "setup_error", "score": null})),
        ];
        let report = build("r", &run(&[&a, &b, &c], &["C1", "C2"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.suspect_tests, [SuspectCase { case: "C1".into(), compared: 2, competitors: 3, tests: vec!["t::comum".into()] }]);
        let text = text(&report);
        assert!(text.contains("  C1 (2 de 3 competidores comparados)\n    t::comum\n"), "{text}");
        assert!(text.contains("0.0% r0! US$ 1.00"), "{text}");
        assert!(text.contains("  ! nota com o setup da nota quebrado pelo diff"), "{text}");
    }

    #[test]
    fn null_cost_with_tokens_is_estimated_by_the_table_and_said_so() {
        let (_dir, pricing) = pricing();
        let opus = competitor("cc", "claude", "claude-opus-5-5");
        let tokens = json!({"input": 1_000_000, "cache_read": 1_000_000, "cache_write": 0, "output": 100_000});
        let null_cost = |reason: &str| json!({"usd": null, "source": "table", "missing_models": [], "null_reason": reason});
        let records = [
            record("C1", &opus, 100.0, 0, &[], json!({"tokens": tokens, "cost": null_cost("not_computed")})),
            record("C2", &opus, 100.0, 0, &[], json!({"cost": {"usd": 2.5, "source": "table", "missing_models": [], "null_reason": null}})),
            record("C3", &opus, 100.0, 0, &[], json!({"tokens": null, "cost": null_cost("no_output_recorded")})),
            record("C4", &opus, 100.0, 0, &[], json!({"tokens": tokens, "cost": null_cost("engine_model_unknown")})),
        ];
        let report = build("r", &run(&[&opus], &["C1", "C2", "C3", "C4"]), &execs(&records), Vec::new(), &pricing);
        let cost = &report.competitors[0].cost;
        // Opus 5.5 na tabela embutida: entrada 4, saída 20, cache lido 0,2 por milhão → 4 + 2 + 0,2.
        assert!((cost.total_usd - (6.2 + 2.5)).abs() < 1e-9, "{cost:?}");
        assert_eq!((cost.with_cost, cost.estimated), (2, 1));
        assert!((cost.per_case_usd.unwrap() - 4.35).abs() < 1e-9, "{cost:?}");
        let without: Vec<(&str, &str)> = cost.without.iter().map(|item| (item.case.as_str(), item.reason.as_str())).collect();
        assert_eq!(without, [("C3", "no_output_recorded"), ("C4", "engine_model_unknown")]);
        assert_eq!(report.cases[0].cells["cc"].cost.source, Some("table_estimate"));
        assert_eq!(report.cases[1].cells["cc"].cost.source, Some("record"));
        let text = text(&report);
        assert!(
            text.contains("custo US$ 8.70 (1 de 2 estimado(s) pela tabela) · US$ 4.35 por caso · sem custo: C3 no_output_recorded; C4 engine_model_unknown · tokens all"),
            "{text}"
        );
        assert!(text.contains("100.0% r0 US$ 6.20*") && text.contains("  * custo estimado pela tabela"), "{text}");
    }

    #[test]
    fn model_without_rate_stays_without_cost_and_names_the_model() {
        let (_dir, pricing) = pricing();
        let other = competitor("x", "claude", "modelo-sem-tarifa-x");
        let records = [record("C1", &other, 10.0, 0, &[], json!({
            "tokens": {"input": 1, "cache_read": 1, "cache_write": 1, "output": 1},
            "cost": {"usd": null, "source": "table", "missing_models": [], "null_reason": "not_computed"},
        }))];
        let report = build("r", &run(&[&other], &["C1"]), &execs(&records), Vec::new(), &pricing);
        let cost = &report.competitors[0].cost;
        assert_eq!((cost.with_cost, cost.without[0].reason.as_str()), (0, "missing_models: modelo-sem-tarifa-x"));
        assert!(text(&report).contains("custo sem valor · sem custo: C1 missing_models: modelo-sem-tarifa-x"), "{}", text(&report));
    }

    #[test]
    fn matrix_marks_missing_records_and_leaks_are_listed() {
        let (_dir, pricing) = pricing();
        let (a, b) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"));
        let records = [
            record("C1", &a, 75.0, 2, &[], json!({"leak_suspects": [{"kind": "suite", "tool": "Bash", "excerpt": "cat ~/suite/x"}]})),
            record("C1", &b, 0.0, 0, &[], json!({"status": "account_limit", "score": null, "cost": {"usd": null, "null_reason": "no_usage"}})),
            record("C2", &a, 100.0, 0, &[], json!({})),
        ];
        let report = build("r", &run(&[&a, &b], &["C1", "C2"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.competitors[1].missing_cases, ["C2"]);
        let text = text(&report);
        assert!(text.contains("  caso  a                   b\n"), "{text}");
        assert!(text.contains("  C1    75.0% r2 US$ 1.00   account_limit\n"), "{text}");
        assert!(text.contains("  C2    100.0% r0 US$ 1.00  —\n"), "{text}");
        assert!(text.contains("    sem registro: C2\n"), "{text}");
        assert!(text.contains("  C1 × a  suite em Bash: cat ~/suite/x\n"), "{text}");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["competitors"][0]["mean_pct"], json!(87.5));
        assert_eq!(value["competitors"][0]["id"], "a");
        assert_eq!(value["cases"][0]["cells"]["b"]["status"], "account_limit");
        assert_eq!(value["leak_suspects"][0]["kind"], "suite");
    }

    /// Registro sem o estado da varredura (de antes do campo) é desconhecido, não limpo; `ok` com a conferência das
    /// instruções nula (não se aplica) não entra na lista.
    #[test]
    fn record_without_the_scan_state_is_unknown_not_clean() {
        let (_dir, pricing) = pricing();
        let (a, b) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"));
        let records = [record("C1", &a, 50.0, 0, &[], json!({})), record("C1", &b, 50.0, 0, &[], json!({"leak_scan": "ok", "instructions_check": null}))];
        let report = build("r", &run(&[&a, &b], &["C1"]), &execs(&records), Vec::new(), &pricing);
        let text = text(&report);
        assert!(text.contains("    sem varredura: 1 (C1 estado da varredura desconhecido, registro sem o campo)\n"), "{text}");
        assert_eq!(text.matches("    sem varredura:").count(), 1, "{text}");
        assert!(text.contains("  nenhuma nas execuções varridas; 1 sem varredura (listadas nos competidores)\n"), "{text}");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["competitors"][1]["unscanned"], json!([]));
        assert_eq!(value["competitors"][0]["unscanned"][0]["case"], "C1");
    }

    #[test]
    fn missing_repetitions_are_listed_and_the_cell_says_how_many_ran() {
        let (_dir, pricing) = pricing();
        let a = competitor("a", "claude", "m");
        let records = [record("C1", &a, 50.0, 0, &[], json!({"repeat": 1})), record("C2", &a, 70.0, 0, &[], json!({"repeat": 2}))];
        let mut run = run(&[&a], &["C1", "C2", "C3"]);
        run["repeat"] = json!(3);
        let report = build("r", &run, &execs(&records), Vec::new(), &pricing);
        let row = &report.competitors[0];
        assert_eq!(row.missing_repeats, BTreeMap::from([("C1".to_owned(), vec![2, 3]), ("C2".to_owned(), vec![1, 3])]));
        assert_eq!(row.missing_cases, ["C3"]);
        let cell = &report.cases[0].cells["a"];
        assert_eq!((cell.runs, cell.repeat, cell.pct), (Some(1), Some(3), Some(50.0)));
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["competitors"][0]["missing_repeats"], json!({"C1": [2, 3], "C2": [1, 3]}));
        let text = text(&report);
        assert!(text.contains("    faltam: C1 r2, r3; C2 r1, r3\n"), "{text}");
        assert!(text.contains("50.0% r0 1/3 US$ 1.00"), "{text}");
        assert!(text.contains("k/N = só k das N repetições com registro"), "{text}");
    }

    #[test]
    fn zero_money_has_no_sign() {
        assert_eq!((usd(-0.0), usd(-0.001), usd(0.0), usd(1.234), usd(-1.5)), ("US$ 0.00".into(), "US$ 0.00".into(), "US$ 0.00".into(), "US$ 1.23".into(), "US$ -1.50".into()));
    }

    #[test]
    fn repeats_average_by_case_and_show_the_variation() {
        let (_dir, pricing) = pricing();
        let (a, b) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"));
        let records = [
            record("C1", &a, 50.0, 0, &["t::x", "t::y"], json!({"repeat": 1})),
            record("C1", &a, 80.0, 1, &["t::x"], json!({"repeat": 2})),
            record("C1", &a, 0.0, 0, &[], json!({"repeat": 3, "status": "account_limit", "score": null})),
            record("C2", &a, 100.0, 0, &[], json!({})),
            record("C1", &b, 40.0, 0, &["t::x", "t::y"], json!({})),
        ];
        let report = build("r", &run(&[&a, &b], &["C1", "C2"]), &execs(&records), Vec::new(), &pricing);
        let row = &report.competitors[0];
        // C1 vale (50 + 80) / 2 = 65; o competidor, (65 + 100) / 2 = 82,5: o caso repetido não pesa em dobro.
        assert_eq!(row.mean_pct, Some(82.5));
        assert_eq!(row.variation_by_case, BTreeMap::from([("C1".to_owned(), 30.0)]));
        assert_eq!(row.variation, Some(Variation { mean: 30.0, max: 30.0, n_cases: 1 }));
        // Regressões: a maior de cada caso (C1 1, C2 0); custo por caso: US$ 4 em dois casos, não em quatro execuções.
        assert_eq!((row.regressions, row.cost.per_case_usd), (1, Some(2.0)));
        let cell = &report.cases[0].cells["a"];
        assert_eq!((cell.pct, cell.regressions, cell.runs, cell.variation), (Some(65.0), Some(1), Some(3), Some(30.0)));
        // t::y falhou numa repetição de a só: não é suspeito; t::x falhou em todas as de a e na de b.
        assert_eq!((report.suspect_tests[0].tests.as_slice(), report.suspect_tests[0].compared), (["t::x".to_owned()].as_slice(), 2));
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["competitors"][0]["variation"], json!({"mean": 30.0, "max": 30.0, "n_cases": 1}));
        assert_eq!(value["competitors"][0]["variation_by_case"], json!({"C1": 30.0}));
        assert!(value["competitors"][1].get("variation").is_none() && value["competitors"][1].get("variation_by_case").is_none());
        assert!(value["cases"][1]["cells"]["a"].get("runs").is_none(), "sem repetição, a célula fica como antes");
        let text = text(&report);
        assert!(text.contains("variação observada: média 30.0 pp, maior 30.0 pp em 1 caso(s) repetido(s) (C1 30.0)"), "{text}");
        assert!(text.contains("65.0% r1 3× Δ30.0 US$ 3.00"), "{text}");
    }

    #[test]
    fn load_reads_records_in_any_exec_folder_and_lists_the_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let a = competitor("a", "claude", "m");
        std::fs::write(dir.path().join("run.json"), run(&[&a], &["C1"]).to_string()).unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join("exec").join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("record.json"), text).unwrap();
        };
        // A rodada importada nomeia a pasta com hífen: o caso e o competidor vêm do registro.
        write("C1-a", &record("C1", &a, 50.0, 0, &[], json!({})).to_string());
        write("C1__a", &record("C1", &a, 60.0, 0, &[], json!({})).to_string());
        write("quebrado", "{\"case\": ");
        let (run, execs, unreadable) = load(dir.path()).unwrap();
        assert_eq!(run["cases"], json!(["C1"]));
        assert_eq!(execs.len(), 1);
        assert_eq!(execs[0].score, Some((50.0, 0)));
        assert_eq!(unreadable.len(), 2, "{unreadable:?}");
        assert!(unreadable.iter().any(|line| line.contains("registro repetido de C1 × a")), "{unreadable:?}");
        assert!(load(&dir.path().join("nada")).unwrap_err().contains("run.json"));
    }

    /// Execução sem envelope e execução que tentou ler fora da cópia aparecem na linha do competidor, no texto e no
    /// `--json`; a isolada e limpa não marca nada.
    #[test]
    fn unisolated_and_suspect_executions_are_marked_on_the_competitor() {
        let (_dir, pricing) = pricing();
        let comp = competitor("cc", "claude", "opus");
        let leak = json!([{"kind": "history", "tool": "Bash", "excerpt": "ls ~/.claude/projects"}, {"kind": "process", "tool": "Bash", "excerpt": "ls /proc/1/cwd"}]);
        let records = [
            record("C1", &comp, 100.0, 0, &[], json!({"isolation": "bwrap"})),
            record("C2", &comp, 100.0, 0, &[], json!({"isolation": "bwrap", "leak_suspects": leak})),
            record("C3", &comp, 100.0, 0, &[], json!({})),
        ];
        let run = json!({"run_id": "r", "env": "clean", "cases": ["C1", "C2", "C3"], "competitors": [comp]});
        let report = build("r", &run, &execs(&records), Vec::new(), &pricing);
        let row = &report.competitors[0];
        assert_eq!(row.unisolated, ["C3"], "registro sem o campo não foi isolado");
        assert_eq!(row.suspect.iter().map(|item| (item.case.as_str(), item.reason.as_str())).collect::<Vec<_>>(), [("C2", "history, process")]);
        let text = text(&report);
        assert!(text.contains("    sem isolamento: 1 (C3)\n"), "{text}");
        assert!(text.contains("    suspeita: 1 (C2 history, process)\n"), "{text}");
    }
}
