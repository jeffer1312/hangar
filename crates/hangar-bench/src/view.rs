//! A rodada lida do disco para a tela: resumo, execuções, casos e o detalhe de uma execução. Serve também a
//! rodada antiga, sem estado do servidor: com tudo registrado ela terminou; faltando, ficou interrompida.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hangar_costs::pricing::Pricing;
use serde::Serialize;
use serde_json::{Value, json};

use crate::duel;
use crate::record::{self, graded};
use crate::report;
use crate::service::{LostCost, Phase, RunState};
use crate::standby::Paused;
use crate::verdict::{self, Verdict};

/// Linhas do diff no detalhe de uma execução; o resto fica no `diff.patch`.
pub(crate) const DIFF_LINES: usize = 400;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Running {
    pub exec_id: String,
    pub case: String,
    pub competitor: String,
    /// Nulo no duelo.
    pub since_ts: Option<f64>,
    /// A sessão aberta na tentativa de agora, para a tela abrir a conversa.
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CompetitorBrief {
    pub id: String,
    pub name: String,
    /// Nulo na rodada que não gravou o campo.
    pub harness: Option<String>,
    pub effort: Option<String>,
    pub mean_pct: Option<f64>,
}

/// O resumo de uma rodada (`RunSummary` do contrato).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RunSummary {
    pub run_id: String,
    /// `duel` no duelo de layout, `request` no pedido livre; ausente na rodada de testes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    pub created_ts: f64,
    pub suite_name: String,
    pub suite_path: String,
    pub state: Phase,
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub running: Vec<Running>,
    /// Registros mais o gasto das execuções cortadas no meio; nulo no duelo.
    pub cost_usd: Option<f64>,
    /// Parte do gasto não tem preço conhecido: `cost_usd` é só o que se sabe.
    pub cost_partial: bool,
    pub estimate_usd: Option<f64>,
    pub competitors: Vec<CompetitorBrief>,
    pub cases: Vec<String>,
    pub env: String,
    pub error: Option<String>,
    /// O teto em US$ da rodada; nulo sem teto.
    pub max_usd: Option<f64>,
    /// Interrompida pelo teto: o Continuar pede um maior.
    pub capped: bool,
    /// Quem não conseguiu iniciar e ainda tem execução esperando.
    pub paused: Vec<Paused>,
    /// Quem saiu da comparação: o que não fez não conta no `total`.
    pub dropped: Vec<String>,
    /// O veredito geral, igual ao `verdict.all` do detalhe; nulo sem dois competidores com nota no mesmo caso.
    pub verdict: Option<Verdict>,
}

/// O que o servidor sabe da rodada além do disco.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Live {
    /// A rodada roda numa tarefa deste servidor.
    pub running_here: bool,
    /// A subida já tratou a rodada marcada ativa: `running` gravado sem tarefa é queda.
    pub booted: bool,
}

/// Uma execução planejada, na ordem da fila.
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub id: String,
    pub case: String,
    pub competitor: String,
    /// O nome que a fila dá à sessão dela.
    pub session: String,
}

pub(crate) fn run_dir(root: &Path, run_id: &str) -> PathBuf {
    root.join("runs").join(run_id)
}

/// Id que vira pasta: nada de separador nem `..`.
pub(crate) fn safe_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// As execuções do `run.json`, como a fila as monta.
pub(crate) fn planned(run: &Value) -> Vec<Planned> {
    let strings = |value: &Value| value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let cases = strings(&run["cases"]);
    let competitors: Vec<String> = run["competitors"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).map(str::to_owned).collect();
    let repeat = run["repeat"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(1).max(1);
    let run_id = run["run_id"].as_str().unwrap_or_default();
    let mut out = Vec::new();
    for case in &cases {
        for k in 1..=repeat {
            let suffix = (repeat > 1).then_some(k);
            for competitor in &competitors {
                out.push(Planned {
                    id: record::exec_id(case, competitor, suffix),
                    case: case.clone(),
                    competitor: competitor.clone(),
                    session: record::session_name(run_id, case, competitor, suffix),
                });
            }
        }
    }
    out
}

/// O que os eventos dizem de uma execução.
#[derive(Debug, Clone, Default)]
pub(crate) struct ExecEvents {
    pub recorded: bool,
    /// Primeiro evento da tentativa atual; nulo quando a última tentativa terminou sem registro.
    pub since_ts: Option<f64>,
    /// A tarefa caiu (pânico): sem registro, a retomada refaz.
    pub crashed: bool,
    pub last_error: Option<String>,
    /// `session_opened` de cada tentativa: `(ts, sessão, transcript)`; o transcript é o último que a tentativa mostrou.
    pub opened: Vec<(f64, String, Option<String>)>,
    /// As tentativas de `opened` que falharam na partida com uso.
    pub failed_starts: Vec<FailedStart>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FailedStart {
    pub opened_ts: f64,
    pub usd: Option<f64>,
    /// A conversa tinha linha cortada: `usd` é só o que se leu.
    pub partial: bool,
}

impl ExecEvents {
    /// As aberturas fora do registro, cortadas ou com partida que falhou com uso: `(ts, transcript, a falha)`.
    /// A última é a do registro, menos quando falhou na partida: a refeita pode ter registrado sem abrir sessão.
    pub(crate) fn unrecorded(&self) -> impl Iterator<Item = (f64, Option<&str>, Option<FailedStart>)> {
        let cut = self.opened.len().saturating_sub(usize::from(self.recorded));
        self.opened.iter().enumerate().filter_map(move |(index, (ts, _, transcript))| {
            let failed = self.failed_starts.iter().find(|failed| failed.opened_ts.total_cmp(ts).is_eq()).copied();
            (index < cut || failed.is_some()).then(|| (*ts, transcript.as_deref(), failed))
        })
    }
}

/// Fim de tentativa sem registro: fechamento pela interrupção ou pela retomada, a tarefa que caiu ou o agente que não
/// iniciou.
fn ends_attempt(event: &Value) -> bool {
    let phase = event["phase"].as_str().unwrap_or_default();
    match event["event"].as_str() {
        Some("session_closed") => matches!(phase, "interrupt" | "resume"),
        Some("failed") => matches!(phase, "panic" | "resume"),
        Some("start_failed") => true,
        _ => false,
    }
}

pub(crate) fn read_exec_events(events_file: &Path) -> BTreeMap<String, ExecEvents> {
    let mut out: BTreeMap<String, ExecEvents> = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(events_file) else { return out };
    for line in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let Some(exec_id) = event["exec_id"].as_str().filter(|id| !id.is_empty()) else { continue };
        let entry = out.entry(exec_id.to_owned()).or_default();
        let ts = event["ts"].as_f64().unwrap_or(0.0);
        match event["event"].as_str() {
            Some("recorded") => entry.recorded = true,
            Some("session_opened") => {
                let session = event["session"].as_str().unwrap_or_default().to_owned();
                entry.opened.push((ts, session, event["transcript"].as_str().map(str::to_owned)));
            }
            // O transcript que apareceu depois da abertura é da tentativa aberta por último.
            Some("transcript_found") => {
                if let (Some(last), Some(path)) = (entry.opened.last_mut(), event["transcript"].as_str()) {
                    last.2 = Some(path.to_owned());
                }
            }
            Some("failed") => entry.last_error = event["error"].as_str().map(str::to_owned),
            // O agente nem trabalhou: sem uso na conversa, a sessão aberta nesta tentativa não gastou nada.
            Some("start_failed") => {
                let opened = entry.opened.last().map(|(opened, ..)| *opened).filter(|opened| entry.since_ts.is_some_and(|since| *opened >= since));
                match opened {
                    Some(opened) if event["spent"] == true => {
                        entry.failed_starts.push(FailedStart { opened_ts: opened, usd: event["usd"].as_f64(), partial: event["partial"] == true });
                    }
                    Some(_) => drop(entry.opened.pop()),
                    None => {}
                }
            }
            _ => {}
        }
        if ends_attempt(&event) {
            entry.since_ts = None;
            entry.crashed = event["phase"] == "panic";
        // A limpeza da cópia vem depois do fim: não é tentativa nova.
        } else if entry.since_ts.is_none() && event["phase"] != "cleanup" && !matches!(event["event"].as_str(), Some("recorded")) {
            entry.since_ts = Some(ts);
            entry.crashed = false;
        }
    }
    out
}

/// `run.json` lido.
pub(crate) fn read_run(root: &Path, run_id: &str) -> Result<Value, String> {
    record::read_run_value(&run_dir(root, run_id).join("run.json"))
}

/// Os registros de uma rodada por `exec_id`.
pub(crate) fn records(run: &Value, execs: Vec<report::Exec>) -> BTreeMap<String, report::Exec> {
    let repeat = run["repeat"].as_u64().unwrap_or(1).max(1);
    execs
        .into_iter()
        .map(|exec| {
            let suffix = (repeat > 1).then(|| u32::try_from(exec.repeat).unwrap_or(1));
            (record::exec_id(&exec.case, &exec.competitor.id, suffix), exec)
        })
        .collect()
}

/// Outro processo (o `hangar-server bench run` do terminal) segura a rodada.
pub(crate) fn foreign_lock(run_dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(run_dir.join("lock")) else { return false };
    let Ok(pid) = text.trim().parse::<u32>() else { return false };
    pid != std::process::id() && hangar_core::terminal_process::pid_alive(pid).unwrap_or(false)
}

fn suite_name(run: &Value) -> String {
    let path = run["suite"]["path"].as_str().unwrap_or_default();
    crate::suite::Suite::load(Path::new(path))
        .map(|suite| suite.name)
        .unwrap_or_else(|_| Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Tudo de uma rodada que o resumo e o detalhe dividem.
pub(crate) struct Loaded {
    pub run: Value,
    pub summary: RunSummary,
    pub planned: Vec<Planned>,
    pub events: BTreeMap<String, ExecEvents>,
    pub records: BTreeMap<String, report::Exec>,
    /// As tentativas que não chegaram ao registro, com as partidas que falharam com uso.
    pub lost: Vec<LostCost>,
    /// O placar sem os casos da prova final escondida.
    pub report: report::Report,
    pub hidden: BTreeSet<String>,
    /// `{cases, competitors: [{id, name, mean_pct, graded, executions}]}` da prova final; nulo sem ela.
    pub holdout: Value,
}

/// # Errors
///
/// Rodada sem `run.json` legível.
pub(crate) fn load(root: &Path, run_id: &str, saved: Option<&RunState>, live: Live, pricing: &Pricing) -> Result<Loaded, String> {
    let dir = run_dir(root, run_id);
    let (run, execs, unreadable) = report::load(&dir)?;
    let hidden = crate::holdout::hidden(&run);
    let (secret, open): (Vec<report::Exec>, Vec<report::Exec>) = execs.into_iter().partition(|exec| hidden.contains(&exec.case));
    let board = report::build(run_id, &crate::holdout::side(&run, &hidden, false), &open, unreadable, pricing);
    let hidden_board = (!hidden.is_empty()).then(|| report::build(run_id, &crate::holdout::side(&run, &hidden, true), &secret, Vec::new(), pricing));
    let holdout = hidden_board.as_ref().map_or(Value::Null, |board| {
        let rows: Vec<Value> = board
            .competitors
            .iter()
            .map(|row| json!({"id": row.info.id, "name": row.info.name, "mean_pct": row.mean_pct, "graded": row.graded, "executions": row.executions}))
            .collect();
        json!({"cases": hidden.len(), "competitors": rows})
    });
    let hidden_cost: f64 = hidden_board.as_ref().map_or(0.0, |board| board.competitors.iter().map(|row| row.cost.total_usd).sum());
    let records = records(&run, open.into_iter().chain(secret).collect());
    let events = read_exec_events(&dir.join("events.jsonl"));
    let recorded = |id: &str| records.contains_key(id) || events.get(id).is_some_and(|e| e.recorded);
    let dropped = saved.map(|saved| saved.dropped.clone()).unwrap_or_default();
    // Quem saiu com uma execução ainda aberta segue na tela até ela fechar.
    let alive = saved.is_some_and(|saved| saved.state.is_active() && (live.running_here || !live.booted));
    let open_now = |id: &str| alive && events.get(id).is_some_and(|e| e.since_ts.is_some());
    let planned: Vec<Planned> = planned(&run).into_iter().filter(|exec| recorded(&exec.id) || !dropped.contains(&exec.competitor) || open_now(&exec.id)).collect();
    let done = planned.iter().filter(|exec| recorded(&exec.id)).count();
    let all_recorded = done == planned.len();
    let (state, error) = match saved {
        Some(saved) if saved.state.is_active() && !live.running_here && live.booted => {
            (Phase::Interrupted, Some(saved.error.clone().unwrap_or_else(|| "o servidor parou no meio da rodada".to_owned())))
        }
        Some(saved) => (saved.state, saved.error.clone()),
        None if foreign_lock(&dir) => (Phase::Running, None),
        None if all_recorded => (Phase::Done, None),
        None => (Phase::Interrupted, None),
    };
    let active = state.is_active();
    // A prova final escondida não aparece caso a caso, nem enquanto roda.
    let running = planned
        .iter()
        .filter(|exec| active && !recorded(&exec.id) && !hidden.contains(&exec.case))
        .filter_map(|exec| {
            let events = events.get(&exec.id)?;
            let since_ts = events.since_ts?;
            let session = events.opened.last().filter(|(ts, name, _)| *ts >= since_ts && !name.is_empty()).map(|(_, name, _)| name.clone());
            Some(Running { exec_id: exec.id.clone(), case: exec.case.clone(), competitor: exec.competitor.clone(), since_ts: Some(since_ts), session })
        })
        .collect();
    let failed = planned.iter().filter(|exec| records.get(&exec.id).is_some_and(|record| !graded(&record.status))).count();
    // Registrada e com a página só na cópia também espera a pessoa.
    let owes = |id: &str| !recorded(id) || crate::duel::page::waits(&dir.join("exec").join(id));
    let waits = |competitor: &str| planned.iter().any(|exec| exec.competitor == competitor && owes(&exec.id));
    let paused: Vec<Paused> = saved.map(|saved| saved.paused.iter().filter(|paused| waits(&paused.competitor)).cloned().collect()).unwrap_or_default();
    let verdict = Some(verdict::verdict(&board, None)).filter(|verdict| verdict.kind != verdict::Kind::None);
    let lost = crate::service::with_failed_starts(saved.map(|saved| saved.lost.clone()).unwrap_or_default(), &events);
    let cost_partial = lost.iter().any(LostCost::unpriced) || records.values().any(|record| report::exec_cost(record, pricing).unpriced());
    let lost_usd: f64 = lost.iter().filter_map(|lost| lost.usd).sum();
    let cost: f64 = board.competitors.iter().map(|row| row.cost.total_usd).sum::<f64>() + hidden_cost + lost_usd;
    let mut summary = RunSummary {
        run_id: run_id.to_owned(),
        kind: None,
        created_ts: record::created_ts(&run),
        suite_name: suite_name(&run),
        suite_path: run["suite"]["path"].as_str().unwrap_or_default().to_owned(),
        state,
        total: planned.len(),
        done,
        failed,
        running,
        cost_usd: Some(cost),
        cost_partial,
        estimate_usd: run["estimate"]["total_usd"].as_f64(),
        competitors: board
            .competitors
            .iter()
            .map(|row| CompetitorBrief {
                id: row.info.id.clone(),
                name: row.info.name.clone(),
                harness: Some(row.info.harness.clone()).filter(|harness| harness != "?"),
                effort: row.info.effort.clone(),
                mean_pct: row.mean_pct,
            })
            .collect(),
        cases: run["cases"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|case| !hidden.contains(*case)).map(str::to_owned).collect(),
        env: run["env"].as_str().unwrap_or_default().to_owned(),
        error,
        max_usd: run["estimate"]["max_usd"].as_f64(),
        capped: state == Phase::Interrupted && saved.is_some_and(|saved| saved.capped),
        paused,
        dropped,
        verdict,
    };
    if let Some(kind) = record::kind_of(&run) {
        blind(&mut summary, kind);
    }
    Ok(Loaded { run, summary, planned, events, records, lost, report: board, hidden, holdout })
}

/// O duelo antes dos votos: nada que ligue uma página a quem a fez. A sessão, o custo, o tempo e a falha contariam.
fn blind(summary: &mut RunSummary, kind: &'static str) {
    summary.kind = Some(kind);
    summary.suite_name = if kind == duel::REQUEST_KIND { duel::REQUEST_NAME } else { duel::NAME }.to_owned();
    summary.failed = 0;
    // As letras do pedido livre já aparecem durante a criação: a lista de quem trabalha diria de quem é cada uma.
    if kind == duel::REQUEST_KIND {
        summary.running.clear();
    }
    for running in &mut summary.running {
        running.since_ts = None;
        running.session = None;
    }
    (summary.cost_usd, summary.cost_partial, summary.estimate_usd) = (None, false, None);
    summary.verdict = None;
    for competitor in &mut summary.competitors {
        competitor.mean_pct = None;
    }
}

/// As rodadas em disco, a mais nova primeiro.
/// Alguma rodada gravada, sem ler os registros: para no primeiro `run.json`.
pub(crate) fn has_run(root: &Path) -> bool {
    std::fs::read_dir(root.join("runs")).is_ok_and(|entries| entries.flatten().any(|entry| entry.path().join("run.json").is_file()))
}

pub(crate) fn run_ids(root: &Path) -> Vec<String> {
    ids_where(root, |_| true)
}

/// As rodadas de testes, a mais nova primeiro: o duelo não tem nota e não entra em média nenhuma.
pub(crate) fn test_run_ids(root: &Path) -> Vec<String> {
    ids_where(root, |run| !record::is_duel(run))
}

fn ids_where(root: &Path, keep: impl Fn(&Value) -> bool) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join("runs")) else { return Vec::new() };
    let mut ids: Vec<(f64, String)> = entries
        .flatten()
        .filter(|entry| entry.path().join("run.json").is_file())
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().into_owned();
            let run = record::read_run_value(&entry.path().join("run.json")).ok()?;
            keep(&run).then(|| (record::created_ts(&run), id))
        })
        .collect();
    ids.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    ids.into_iter().map(|(_, id)| id).collect()
}

/// `{path, name, cases, front, back}` de cada suíte que alguma rodada usou e que ainda está no disco.
pub(crate) fn suites(runs: &[Value]) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for run in runs {
        let Some(path) = run["suite"]["path"].as_str().filter(|_| !record::is_duel(run)) else { continue };
        if !seen.insert(path.to_owned()) {
            continue;
        }
        let Ok(suite) = crate::suite::Suite::load(Path::new(path)) else { continue };
        let (mut cases, mut front, mut back) = (0, 0, 0);
        for entry in std::fs::read_dir(suite.dir.join("cases")).into_iter().flatten().flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path().join("case.toml")) else { continue };
            cases += 1;
            match toml::from_str::<toml::Value>(&text).ok().and_then(|value| value.get("category").and_then(|c| c.as_str().map(str::to_owned))).as_deref() {
                Some("front") => front += 1,
                Some("back") => back += 1,
                _ => {}
            }
        }
        out.push(json!({"path": path, "name": suite.name, "cases": cases, "front": front, "back": back}));
    }
    out
}

/// O primeiro título markdown do enunciado.
pub(crate) fn title(prompt: &str) -> Option<String> {
    prompt.lines().find_map(|line| {
        let text = line.trim_start().strip_prefix('#')?.trim_start_matches('#').trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

fn case_rows(run: &Value, records: &BTreeMap<String, report::Exec>, hidden: &BTreeSet<String>) -> Vec<Value> {
    let suite = PathBuf::from(run["suite"]["path"].as_str().unwrap_or_default());
    run["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|case| !hidden.contains(*case))
        .map(|case| {
            let dir = suite.join("cases").join(case);
            let toml: Option<toml::Value> = std::fs::read_to_string(dir.join("case.toml")).ok().and_then(|text| toml::from_str(&text).ok());
            let field = |key: &str| toml.as_ref().and_then(|value| value.get(key)).and_then(|value| value.as_str().map(str::to_owned));
            // O registro da rodada vence o case.toml: é ele que o placar usa, e é onde a revisão grava a categoria nova.
            let category = records.values().find(|exec| exec.case == case).and_then(|exec| exec.category.clone()).or_else(|| field("category"));
            let title = std::fs::read_to_string(dir.join("prompt.md")).ok().as_deref().and_then(title);
            json!({"case": case, "title": title, "repo": field("repo"), "category": category})
        })
        .collect()
}

/// O registro marca a leitura fora da cópia em `leak_suspects`.
fn leaked(raw: &Value) -> bool {
    raw["leak_suspects"].as_array().is_some_and(|leaks| !leaks.is_empty())
}

/// O registro guarda as quatro parcelas (entrada, cache lido, cache gravado, saída); a tela mostra a soma.
fn token_total(tokens: &Value) -> Option<f64> {
    let parts: Vec<f64> = tokens.as_object()?.values().filter_map(Value::as_f64).collect();
    (!parts.is_empty()).then(|| parts.iter().sum())
}

fn raw_record(root: &Path, run_id: &str, exec_id: &str) -> Option<Value> {
    let text = std::fs::read_to_string(run_dir(root, run_id).join("exec").join(exec_id).join("record.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// `GET runs/{id}`.
pub(crate) fn detail(root: &Path, loaded: &Loaded, pricing: &Pricing) -> Value {
    if record::is_duel(&loaded.run) {
        return duel_detail(loaded);
    }
    let run_id = &loaded.summary.run_id;
    // A prova final escondida não aparece caso a caso: só a nota total, em `holdout`.
    let execs: Vec<Value> = loaded
        .planned
        .iter()
        .filter(|exec| !loaded.hidden.contains(&exec.case))
        .map(|exec| {
            let events = loaded.events.get(&exec.id);
            let record = loaded.records.get(&exec.id);
            let raw = record.and_then(|_| raw_record(root, run_id, &exec.id));
            let running = loaded.summary.running.iter().find(|running| running.exec_id == exec.id);
            let state = match (record, running) {
                (Some(record), _) if graded(&record.status) => "done",
                (Some(_), _) => "failed",
                (None, Some(_)) => "running",
                (None, None) if events.is_some_and(|events| events.crashed) => "failed",
                (None, None) => "queue",
            };
            let score = raw.as_ref().map(|raw| &raw["score"]);
            json!({
                "exec_id": exec.id, "case": exec.case, "competitor": exec.competitor, "state": state,
                "pct": score.and_then(|s| s["pct"].as_f64()), "ok": score.and_then(|s| s["new_ok"].as_u64()),
                "total": score.and_then(|s| s["new_total"].as_u64()), "regressions": score.and_then(|s| s["regressions"].as_u64()),
                "cost_usd": record.and_then(|record| report::exec_cost(record, pricing).usd),
                "agent_s": record.and_then(|record| record.agent_s),
                "tokens": raw.as_ref().and_then(|raw| token_total(&raw["tokens"])),
                "leak": raw.as_ref().is_some_and(leaked),
                "since_ts": running.map(|running| running.since_ts),
            })
        })
        .collect();
    let verdicts = verdict::verdicts(&loaded.report);
    json!({
        "summary": loaded.summary,
        "report": loaded.report,
        "verdict": verdicts,
        "execs": execs,
        "cases": case_rows(&loaded.run, &loaded.records, &loaded.hidden),
        "holdout": loaded.holdout,
    })
}

/// O detalhe do duelo, com os mesmos campos: o andamento e os pedidos. A execução que falhou aparece como pronta, porque
/// a falha também diz de quem é a página que falta.
fn duel_detail(loaded: &Loaded) -> Value {
    // No pedido livre nem o andamento por agente sai: as letras mostram o de cada resposta.
    let shown = if loaded.summary.kind == Some(duel::KIND) { &loaded.planned[..] } else { &[] };
    let execs: Vec<Value> = shown
        .iter()
        .map(|exec| {
            let recorded = loaded.records.contains_key(&exec.id) || loaded.events.get(&exec.id).is_some_and(|events| events.recorded);
            let state = if recorded {
                "done"
            } else if loaded.summary.running.iter().any(|running| running.exec_id == exec.id) {
                "running"
            } else {
                "queue"
            };
            json!({
                "exec_id": exec.id, "case": exec.case, "competitor": exec.competitor, "state": state,
                "pct": null, "ok": null, "total": null, "regressions": null, "cost_usd": null, "agent_s": null, "tokens": null,
                "leak": false, "since_ts": null,
            })
        })
        .collect();
    let cases: Vec<Value> = loaded.run["duel"]["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|ask| json!({"case": ask["id"], "title": ask["title"], "repo": null, "category": null}))
        .collect();
    json!({"summary": loaded.summary, "report": null, "verdict": null, "execs": execs, "cases": cases, "holdout": null})
}

/// `GET runs/{id}/execs/{exec_id}`. `None`: a execução não é da rodada.
pub(crate) fn exec_detail(root: &Path, run: &Value, run_id: &str, exec_id: &str, pricing: &Pricing) -> Option<Value> {
    if !planned(run).iter().any(|exec| exec.id == exec_id) {
        return None;
    }
    let dir = run_dir(root, run_id).join("exec").join(exec_id);
    let raw = raw_record(root, run_id, exec_id).unwrap_or(Value::Null);
    let diff = std::fs::read_to_string(dir.join("diff.patch")).unwrap_or_default();
    let lines: Vec<&str> = diff.lines().collect();
    let truncated = lines.len() > DIFF_LINES;
    let shown = if truncated { lines[..DIFF_LINES].join("\n") + "\n" } else { diff };
    let reply = std::fs::read_to_string(dir.join("reply.md")).ok();
    let events = read_exec_events(&run_dir(root, run_id).join("events.jsonl"));
    let cost = report::parse_record(&raw).map(|exec| report::exec_cost(&exec, pricing).usd).unwrap_or(None);
    Some(json!({
        "failed": raw["failed"].as_array().cloned().unwrap_or_default(),
        "files": raw["files_changed"].as_array().cloned().unwrap_or_default(),
        "diff": shown,
        "diff_truncated": truncated,
        "reply": reply,
        "turns": raw["turns"],
        "tokens": token_total(&raw["tokens"]),
        "cost_usd": cost,
        "agent_s": raw["time"]["agent_s"],
        "status": raw["status"],
        "invalid_reason": raw["invalid_reason"],
        "detail": events.get(exec_id).and_then(|events| events.last_error.clone()).or_else(|| raw["grade_note"].as_str().map(str::to_owned)),
        "session": raw["session"],
    }))
}

#[cfg(test)]
mod tests {
    use super::{ExecEvents, FailedStart, leaked, read_exec_events, run_ids, token_total};
    use serde_json::json;

    #[test]
    fn runs_with_the_old_date_field_keep_their_place_in_the_list() {
        let dir = tempfile::tempdir().unwrap();
        for (id, run) in [("velha", json!({"created_ts": 100.0})), ("antiga", json!({"created": "2026-06-14T12:00:00Z"})), ("nova", json!({"created_ts": 1.9e9}))] {
            let run_dir = dir.path().join("runs").join(id);
            std::fs::create_dir_all(&run_dir).unwrap();
            std::fs::write(run_dir.join("run.json"), run.to_string()).unwrap();
        }
        assert_eq!(run_ids(dir.path()), ["nova", "antiga", "velha"]);
    }

    /// A partida que falhou só segue na conta com uso na conversa, e a limpeza que falha depois do fim não reabre a tentativa.
    #[test]
    fn a_failed_start_counts_only_when_it_spent_and_a_late_cleanup_opens_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("events.jsonl");
        let line = |exec: &str, event: &str, ts: f64, extra: serde_json::Value| {
            let mut line = json!({"event": event, "exec_id": exec, "ts": ts});
            line.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            line.to_string()
        };
        let lines: Vec<String> = [("livre", false), ("gasta", true)]
            .into_iter()
            .flat_map(|(exec, spent)| {
                [
                    line(exec, "copy_ready", 1.0, json!({})),
                    line(exec, "session_opened", 2.0, json!({"session": "s", "transcript": "/t"})),
                    line(exec, "start_failed", 3.0, json!({"error": "x", "spent": spent, "usd": 0.5})),
                    line(exec, "failed", 4.0, json!({"phase": "cleanup", "error": "x"})),
                ]
            })
            .collect();
        std::fs::write(&file, lines.join("\n")).unwrap();
        let events = read_exec_events(&file);
        assert_eq!((events["livre"].opened.len(), events["gasta"].opened.len()), (0, 1));
        assert_eq!((events["livre"].failed_starts.len(), &events["gasta"].failed_starts), (0, &vec![FailedStart { opened_ts: 2.0, usd: Some(0.5), partial: false }]));
        assert_eq!((events["livre"].since_ts, events["gasta"].since_ts), (None, None));
    }

    /// A refeita que registrou sem abrir sessão deixa a partida que falhou como última abertura: ela segue na conta, e a
    /// abertura do próprio registro não.
    #[test]
    fn a_billed_failed_start_stays_unrecorded_after_the_retry_records() {
        let opened = |ts: f64| (ts, "s".to_owned(), Some("/t".to_owned()));
        let start = FailedStart { opened_ts: 2.0, usd: Some(0.6), partial: false };
        let failed = ExecEvents { recorded: true, opened: vec![opened(2.0)], failed_starts: vec![start], ..ExecEvents::default() };
        assert_eq!(failed.unrecorded().collect::<Vec<_>>(), [(2.0, Some("/t"), Some(start))]);
        let retried = ExecEvents { opened: vec![opened(1.0), opened(2.0), opened(3.0)], ..failed };
        assert_eq!(retried.unrecorded().collect::<Vec<_>>(), [(1.0, Some("/t"), None), (2.0, Some("/t"), Some(start))]);
    }

    #[test]
    fn the_row_reads_tokens_and_leaks_from_the_record() {
        assert_eq!(token_total(&json!({"input": 20, "cache_read": 800, "cache_write": 80, "output": 100})), Some(1000.));
        assert_eq!(token_total(&json!(null)), None);
        assert!(leaked(&json!({"leak_suspects": [{"kind": "repo"}]})));
        assert!(!leaked(&json!({"leak_suspects": []})) && !leaked(&json!({})));
    }
}
