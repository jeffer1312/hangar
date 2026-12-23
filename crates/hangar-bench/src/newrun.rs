//! O que a aba Nova rodada pede ao servidor antes de começar: os competidores do arquivo e a estimativa com o custo,
//! o tempo e quanto da semana de cada assinatura a rodada deve gastar.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hangar_costs::pricing::Pricing;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::driver::{self, BenchEnv};
use crate::estimate::{self, Past};
use crate::record;
use crate::report;
use crate::start;
use crate::suite::{Category, Competitor, Harness};
use crate::view;

const ENVS: [&str; 3] = ["clean", "user_no_memory", "user"];

/// Corpo do `POST /api/bench/estimate`: o mesmo do `POST runs`, sem o que só o começo usa.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EstimateRequest {
    pub suite: PathBuf,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub cases: Vec<String>,
    pub competitors: Vec<String>,
    #[serde(default)]
    pub competitors_file: Option<PathBuf>,
    /// Aceito para o corpo ser o mesmo do começo: o que vem aqui não entra em `missing_repos`.
    #[serde(default)]
    pub repos: BTreeMap<String, PathBuf>,
    pub env: String,
    #[serde(default = "one")]
    pub repeat: u32,
    #[serde(default)]
    pub parallel: Option<usize>,
    #[serde(default)]
    pub holdout: bool,
}

const fn one() -> u32 {
    1
}

pub(crate) fn competitors_file(root: &Path, file: Option<&Path>) -> PathBuf {
    file.map_or_else(|| root.join("competitors.toml"), Path::to_owned)
}

/// As rodadas da suíte (pelo caminho canônico).
fn runs_of_suite(root: &Path, suite: &Path) -> BTreeSet<String> {
    start::runs_of(root, suite).into_iter().map(|(run_id, _)| run_id).collect()
}

/// `GET competitors`: a lista do arquivo, os ambientes que cada um aceita e se já tem execução com nota na suíte.
pub(crate) fn competitors(root: &Path, file: Option<&Path>, suite: Option<&Path>) -> Value {
    let file = competitors_file(root, file);
    let ran: BTreeSet<String> = suite.map_or_else(BTreeSet::new, |suite| {
        let runs = runs_of_suite(root, suite);
        estimate::load_history(root, None).into_iter().filter(|past| past.graded && runs.contains(&past.run_id)).map(|past| past.competitor).collect()
    });
    let ran_any = crate::roster::ran_ids(root);
    let (list, error) = match Competitor::load_all(&file) {
        Ok(list) => (list, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let rows: Vec<Value> = list
        .iter()
        .map(|competitor| {
            let envs: Vec<&str> =
                ENVS.iter().copied().filter(|env| driver::parse_env(env).is_some_and(|env| driver::env_unsupported(env, competitor).is_none())).collect();
            // O caminho inteiro, como a lista de contas o dá: `~` só este servidor sabe expandir.
            let account = competitor.account.as_deref().map(driver::expand_home);
            json!({"id": competitor.id, "name": competitor.name, "harness": competitor.harness, "model": competitor.model, "effort": competitor.effort,
                "account": account, "engine": competitor.engine, "envs": envs, "ran_suite": ran.contains(&competitor.id),
                "ran": ran_any.contains(&competitor.id)})
        })
        .collect();
    json!({"file": file.to_string_lossy(), "competitors": rows, "error": error})
}

/// O teto padrão: metade a mais que a estimativa, em múltiplos de US$ 5, nunca abaixo dela.
pub(crate) fn default_max_usd(total: f64) -> f64 {
    ((total * 1.5 / 5.0).round() * 5.0).max(total.ceil()).max(5.0)
}

/// Preparo da cópia, nota e registro de uma execução: do `copy_ready` ao `recorded` menos o tempo do agente, em
/// média, pelas rodadas de testes gravadas.
fn measured_overhead(root: &Path) -> Option<f64> {
    let mut gaps = Vec::new();
    for run_id in view::run_ids(root) {
        let dir = view::run_dir(root, &run_id);
        if view::read_run(root, &run_id).is_ok_and(|run| record::is_duel(&run)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join("events.jsonl")) else { continue };
        let mut ready: BTreeMap<String, f64> = BTreeMap::new();
        for event in text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
            let (Some(exec_id), Some(ts)) = (event["exec_id"].as_str(), event["ts"].as_f64()) else { continue };
            match event["event"].as_str() {
                Some("copy_ready") => {
                    ready.insert(exec_id.to_owned(), ts);
                }
                Some("recorded") => {
                    let Some(start) = ready.remove(exec_id) else { continue };
                    let record = std::fs::read_to_string(dir.join("exec").join(exec_id).join("record.json")).ok();
                    let agent = record.and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|raw| raw["time"]["agent_s"].as_f64());
                    if let Some(agent) = agent {
                        gaps.push((ts - start - agent).max(0.0));
                    }
                }
                _ => {}
            }
        }
    }
    #[allow(clippy::cast_precision_loss, reason = "contagem de execuções")]
    (!gaps.is_empty()).then(|| gaps.iter().sum::<f64>() / gaps.len() as f64)
}

/// A conta da lista de cotas em que o competidor vai rodar; nula quando não dá para saber (motor, outra conta nunca
/// usada).
fn account_of(competitor: &Competitor, history: &[Past], current: &[Value]) -> Option<String> {
    if competitor.engine.is_some() {
        return None;
    }
    let listed = |id: &str| current.iter().filter_map(|row| row["id"].as_str()).find(|known| report::same_account(known, id)).map(str::to_owned);
    match (competitor.harness, competitor.account.as_deref()) {
        (Harness::Claude, Some(dir)) => {
            // A abertura troca `~` pela pasta do usuário; a leitura de cota traz o caminho absoluto.
            let id = format!("claude:{}", driver::expand_home(dir));
            Some(listed(&id).unwrap_or(id))
        }
        (Harness::Claude, None) => current.iter().find(|row| row["default"] == true).and_then(|row| row["id"].as_str()).map(str::to_owned),
        _ => {
            let mut used: BTreeMap<&str, usize> = BTreeMap::new();
            for account in history.iter().filter(|past| past.competitor == competitor.id).filter_map(|past| past.account.as_deref()) {
                *used.entry(account).or_default() += 1;
            }
            let id = used.into_iter().max_by_key(|(_, count)| *count).map(|(id, _)| id)?;
            Some(listed(id).unwrap_or_else(|| id.to_owned()))
        }
    }
}

/// Pontos da semana por US$ de cada conta, pelas rodadas de testes que leram a cota antes e depois: o aumento contra o custo
/// dos competidores daquela conta.
fn points_per_usd(root: &Path, pricing: &Pricing) -> Vec<(String, f64, f64)> {
    let mut out = Vec::new();
    for run_id in view::run_ids(root) {
        let Ok((run, execs, unreadable)) = report::load(&view::run_dir(root, &run_id)) else { continue };
        if record::is_duel(&run) || run["quota"]["start"].is_null() || run["quota"]["end"].is_null() {
            continue;
        }
        let board = report::build(&run_id, &run, &execs, unreadable, pricing);
        for row in &board.quota.accounts {
            let (Some(account), Some(start), Some(end)) = (&row.account, row.start.and_then(|r| r.pct), row.end.and_then(|r| r.pct)) else { continue };
            let cost: f64 = board.competitors.iter().filter(|c| row.competitors.contains(&c.info.id)).map(|c| c.cost.total_usd).sum();
            // A semana renovou no meio: a diferença não mede a rodada.
            if end >= start && cost > 0.0 {
                out.push((account.clone(), end - start, cost));
            }
        }
    }
    out
}

/// A soma vazia de `f64` é `-0.0`; o JSON sai com o zero sem sinal.
fn unsigned(value: f64) -> f64 {
    value + 0.0
}

struct Line {
    competitor: usize,
    usd: Option<f64>,
    agent_s: Option<f64>,
}

/// `POST estimate`.
///
/// # Errors
///
/// Pedido inválido: suíte, casos, competidores ou ambiente.
pub(crate) fn estimate(root: &Path, request: &EstimateRequest, pricing: &Pricing, quotas: Result<Value, String>) -> Result<Value, String> {
    let env: BenchEnv = driver::parse_env(&request.env).ok_or("env: use clean, user ou user_no_memory")?;
    let category = match request.category.as_deref() {
        None | Some("" | "all") => None,
        Some(text) => Some(Category::parse(text).ok_or("category: use back ou front")?),
    };
    if request.repeat == 0 || request.repeat > 20 {
        return Err("repeat: de 1 a 20".to_owned());
    }
    if request.competitors.is_empty() {
        return Err("escolha ao menos um competidor".to_owned());
    }
    let parallel = request.parallel.unwrap_or(1).max(1);
    let (suite, cases, competitors) =
        start::load_selection(root, Some(&request.suite), &request.cases, category, &request.competitors, request.competitors_file.as_deref(), Some(env))?;
    if request.holdout && cases.len() < crate::holdout::MIN_CASES {
        return Err(format!("a prova final escondida precisa de ao menos {} casos", crate::holdout::MIN_CASES));
    }
    let remembered = start::remembered_repos(root, &suite.dir, Some(&cases));
    let missing_repos: BTreeSet<&str> =
        cases.iter().map(|case| case.repo.as_str()).filter(|repo| !request.repos.contains_key(*repo) && !remembered.contains_key(*repo)).collect();
    let history = estimate::load_history(root, None);
    let forecast = estimate::estimate(&start::pairs(&cases, &competitors), &history, pricing, request.repeat);
    let repeat = f64::from(request.repeat);
    let lines: Vec<Line> = forecast
        .lines
        .iter()
        .map(|line| {
            let index = competitors.iter().position(|c| c.id == line.competitor).unwrap_or_default();
            let agent_s = estimate::agent_time(&line.case, &competitors[index], &history).map(|s| s * repeat);
            Line { competitor: index, usd: line.usd, agent_s }
        })
        .collect();
    let overhead = measured_overhead(root);
    let per_run = request.repeat as usize;
    let reading = crate::quota::snapshot(quotas, crate::record::now_ts());
    let quota_error = reading["error"].as_str().map(str::to_owned);
    let current = reading["accounts"].as_array().cloned().unwrap_or_default();
    let mut rows = Vec::new();
    let mut by_account: BTreeMap<String, (Vec<String>, f64)> = BTreeMap::new();
    for (index, competitor) in competitors.iter().enumerate() {
        let mine: Vec<&Line> = lines.iter().filter(|line| line.competitor == index).collect();
        let usd = unsigned(mine.iter().filter_map(|line| line.usd).sum());
        let timed: Vec<f64> = mine.iter().filter_map(|line| line.agent_s).collect();
        let account = account_of(competitor, &history, &current);
        if let Some(account) = &account {
            let entry = by_account.entry(account.clone()).or_default();
            entry.0.push(competitor.id.clone());
            entry.1 += usd;
        }
        rows.push(json!({
            "id": competitor.id, "name": competitor.name, "harness": competitor.harness, "model": competitor.model, "effort": competitor.effort,
            "usd": usd, "unestimated": mine.iter().filter(|line| line.usd.is_none()).count() * per_run,
            "agent_s": (!timed.is_empty()).then(|| timed.iter().sum::<f64>()),
            "time_unestimated": mine.iter().filter(|line| line.agent_s.is_none()).count() * per_run,
            "account": account,
        }));
    }
    let timed: Vec<f64> = lines.iter().filter_map(|line| line.agent_s).collect();
    #[allow(clippy::cast_precision_loss, reason = "contagem de execuções")]
    let time_s = (!timed.is_empty()).then(|| {
        let executions = (timed.len() * per_run) as f64;
        // A fila não abre mais execuções ao mesmo tempo do que a rodada tem.
        let lanes = parallel.min(forecast.lines.len() * per_run).max(1);
        (timed.iter().sum::<f64>() + executions * overhead.unwrap_or(0.0)) / lanes as f64
    });
    let measured = points_per_usd(root, pricing);
    let accounts: Vec<Value> = by_account
        .into_iter()
        .map(|(account, (ids, usd))| {
            let now = current.iter().find(|row| row["id"].as_str().is_some_and(|id| report::same_account(id, &account)));
            let pct = now.and_then(|row| row["pct_7d"].as_f64());
            let (points, spent) = measured
                .iter()
                .filter(|(id, _, _)| report::same_account(id, &account))
                .fold((0.0, 0.0), |(points, spent), (_, delta, cost)| (points + delta, spent + cost));
            let ratio = (spent > 0.0).then(|| points / spent);
            json!({
                "account": account, "label": now.and_then(|row| row["label"].as_str()), "provider": now.and_then(|row| row["provider"].as_str()),
                "default": now.is_some_and(|row| row["default"] == true), "competitors": ids, "pct_now": pct,
                "pct_after": pct.zip(ratio).map(|(pct, ratio)| pct + ratio * usd), "points_per_usd": ratio,
                "reset_ts": now.and_then(|row| row["reset_ts"].as_f64()),
            })
        })
        .collect();
    Ok(json!({
        "cases": cases.len(), "repeat": request.repeat, "parallel": parallel,
        "executions": forecast.lines.len() * per_run,
        "holdout_cases": request.holdout.then(|| cases.len() / 3),
        "total_usd": unsigned(forecast.total_usd), "unestimated": forecast.unestimated, "max_usd": default_max_usd(forecast.total_usd),
        "time_s": time_s, "time_unestimated": lines.iter().filter(|line| line.agent_s.is_none()).count() * per_run, "overhead_s": overhead,
        "competitors": rows, "accounts": accounts, "quota_error": quota_error, "missing_repos": missing_repos,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A suíte da demonstração (seis casos, dois competidores) e o pedido de estimativa sobre ela.
    #[cfg(unix)]
    fn bed() -> (tempfile::TempDir, PathBuf, EstimateRequest) {
        let dir = tempfile::tempdir().unwrap();
        let body = crate::demo::write_suite(&dir.path().join("demo")).unwrap();
        let root = dir.path().join("bench");
        let request = EstimateRequest {
            suite: PathBuf::from(body["suite"].as_str().unwrap()),
            category: None,
            cases: vec!["DEMO-1".into()],
            competitors: vec!["demo-a".into(), "demo-b".into()],
            competitors_file: Some(PathBuf::from(body["competitors_file"].as_str().unwrap())),
            repos: BTreeMap::new(),
            env: "clean".into(),
            repeat: 1,
            parallel: None,
            holdout: false,
        };
        (dir, root, request)
    }

    fn quotas(pct: f64) -> Result<Value, String> {
        Ok(json!([{"id": "claude:/contas/a", "label": "pessoal", "provedor": "claude", "estado": "lida", "ativa": true,
            "janelas": [{"rotulo": "7d", "pct": pct, "reset_ts": 900.0}]}]))
    }

    /// Uma rodada antiga de `demo-a` no DEMO-1, com custo, tempo de agente, preparo e a semana da conta subindo, para o
    /// histórico pesar na estimativa.
    #[cfg(unix)]
    fn history(root: &Path, suite: &Path) {
        let run = root.join("runs").join("antiga");
        let exec = run.join("exec").join("DEMO-1__demo-a");
        std::fs::create_dir_all(&exec).unwrap();
        let reading = |pct: f64| json!({"read_ts": 1.0, "accounts": [{"id": "claude:/contas/a", "default": true, "pct_7d": pct}]});
        std::fs::write(run.join("run.json"), json!({"run_id": "antiga", "created_ts": 1.0, "suite": {"path": suite}, "cases": ["DEMO-1"], "env": "clean",
            "competitors": [{"id": "demo-a", "name": "A", "harness": "claude", "model": "claude-opus-5-5"}],
            "quota": {"start": reading(10.0), "end": reading(12.0)}}).to_string()).unwrap();
        std::fs::write(exec.join("record.json"), json!({"case": "DEMO-1", "status": "ok", "competitor": {"id": "demo-a", "name": "A", "harness": "claude",
            "model": "claude-opus-5-5"}, "score": {"pct": 100.0}, "cost": {"usd": 4.0}, "time": {"agent_s": 300}, "account": "claude:/contas/a"}).to_string()).unwrap();
        let events = [json!({"event": "copy_ready", "exec_id": "DEMO-1__demo-a", "ts": 100.0}), json!({"event": "recorded", "exec_id": "DEMO-1__demo-a", "ts": 500.0})];
        std::fs::write(run.join("events.jsonl"), events.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
    }

    /// Sem rodada anterior: nada tem base, o tempo e a semana ficam nulos (a tela diz "sem base"), e o teto padrão
    /// ainda vem.
    #[cfg(unix)]
    #[test]
    fn without_history_nothing_has_a_basis() {
        let (_dir, root, request) = bed();
        let pricing = Pricing::load(&root.join("pricing"));
        let out = estimate(&root, &request, &pricing, quotas(30.0)).unwrap();
        assert_eq!((&out["total_usd"], &out["unestimated"], &out["max_usd"], &out["time_s"], &out["time_unestimated"]),
            (&json!(0.0), &json!(2), &json!(5.0), &Value::Null, &json!(2)), "{out}");
        assert_eq!((&out["competitors"][0]["agent_s"], &out["competitors"][0]["unestimated"]), (&Value::Null, &json!(1)));
        let account = &out["accounts"][0];
        assert_eq!((&account["account"], &account["pct_now"], &account["pct_after"]), (&json!("claude:/contas/a"), &json!(30.0), &Value::Null), "{out}");
        assert_eq!(out["missing_repos"], json!(["loja"]), "nenhuma rodada diz onde está o clone");
        let told = EstimateRequest { repos: BTreeMap::from([("loja".to_owned(), PathBuf::from("/clones/loja"))]), ..request.clone() };
        assert_eq!(estimate(&root, &told, &pricing, quotas(30.0)).unwrap()["missing_repos"], json!([]));
        let refused = estimate(&root, &EstimateRequest { competitors: Vec::new(), ..request.clone() }, &pricing, quotas(30.0)).unwrap_err();
        assert!(refused.contains("competidor"), "{refused}");
        let few = estimate(&root, &EstimateRequest { holdout: true, ..request }, &pricing, quotas(30.0)).unwrap_err();
        assert!(few.contains("prova final"), "{few}");
    }

    /// Com a rodada antiga: US$ e tempo do competidor que já rodou, o preparo medido nos eventos, e a semana estimada
    /// pelos pontos por US$ daquela conta.
    #[cfg(unix)]
    #[test]
    fn with_history_the_estimate_has_cost_time_and_the_week_of_each_account() {
        let (_dir, root, request) = bed();
        history(&root, &crate::cli::canonical(&request.suite).unwrap());
        let pricing = Pricing::load(&root.join("pricing"));
        let out = estimate(&root, &request, &pricing, quotas(30.0)).unwrap();
        let a = &out["competitors"][0];
        assert_eq!((&a["id"], &a["usd"], &a["unestimated"], &a["agent_s"], &a["account"]),
            (&json!("demo-a"), &json!(4.0), &json!(0), &json!(300.0), &json!("claude:/contas/a")), "{out}");
        assert_eq!((&out["total_usd"], &out["unestimated"], &out["overhead_s"], &out["time_s"], &out["time_unestimated"]),
            (&json!(4.0), &json!(1), &json!(100.0), &json!(400.0), &json!(1)), "{out}");
        let account = &out["accounts"][0];
        assert_eq!((&account["pct_now"], &account["points_per_usd"], &account["pct_after"], &account["competitors"]),
            (&json!(30.0), &json!(0.5), &json!(32.0), &json!(["demo-a", "demo-b"])), "{out}");
        let listed = competitors(&root, request.competitors_file.as_deref(), Some(&request.suite));
        let ran: Vec<(&str, bool)> = listed["competitors"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap(), c["ran_suite"] == true)).collect();
        assert_eq!(ran, [("demo-a", true), ("demo-b", false), ("demo-c", false)]);
        assert_eq!(listed["competitors"][0]["envs"], json!(["clean", "user_no_memory", "user"]));
        assert_eq!((&listed["competitors"][0]["ran"], &listed["competitors"][1]["ran"]), (&json!(true), &json!(false)), "tirar só quem nunca rodou");
        let wide = estimate(&root, &EstimateRequest { parallel: Some(8), ..request.clone() }, &pricing, quotas(30.0)).unwrap();
        assert_eq!(wide["time_s"], json!(200.0), "com duas execuções, paralelo acima de 2 não encurta a previsão");
        let unread = estimate(&root, &request, &pricing, Err("HTTP 503".into())).unwrap();
        assert_eq!((&unread["quota_error"], &unread["accounts"][0]["pct_after"]), (&json!("HTTP 503"), &Value::Null));
    }

    /// O duelo de layout não pesa na estimativa da rodada de testes: nem custo, nem tempo, nem preparo, nem a semana.
    #[cfg(unix)]
    #[test]
    fn a_layout_duel_changes_nothing_in_the_estimate() {
        let (_dir, root, request) = bed();
        let pricing = Pricing::load(&root.join("pricing"));
        let before = estimate(&root, &request, &pricing, quotas(30.0)).unwrap();
        history(&root, &crate::cli::canonical(&request.suite).unwrap());
        assert_ne!(estimate(&root, &request, &pricing, quotas(30.0)).unwrap(), before, "como rodada de testes, pesaria");
        let file = view::run_dir(&root, "antiga").join("run.json");
        let mut run = record::read_run_value(&file).unwrap();
        run["kind"] = json!(crate::duel::KIND);
        std::fs::write(&file, run.to_string()).unwrap();
        assert_eq!(estimate(&root, &request, &pricing, quotas(30.0)).unwrap(), before);
    }

    /// Rodar só parte: os casos escolhidos limitam a conta; sem escolha, a suíte inteira; caso que não existe é recusado.
    #[cfg(unix)]
    #[test]
    fn the_chosen_cases_limit_the_estimate() {
        let (_dir, root, request) = bed();
        let pricing = Pricing::load(&root.join("pricing"));
        let two = estimate(&root, &EstimateRequest { cases: vec!["DEMO-1".into(), "DEMO-3".into()], ..request.clone() }, &pricing, quotas(30.0)).unwrap();
        assert_eq!((&two["cases"], &two["executions"]), (&json!(2), &json!(4)), "{two}");
        let all = estimate(&root, &EstimateRequest { cases: Vec::new(), ..request.clone() }, &pricing, quotas(30.0)).unwrap();
        assert_eq!(all["cases"], json!(6));
        let unknown = estimate(&root, &EstimateRequest { cases: vec!["NADA-9".into()], ..request }, &pricing, quotas(30.0)).unwrap_err();
        assert!(unknown.contains("NADA-9"), "{unknown}");
    }

    /// A conta com `~` acha a leitura da cota, que vem com o caminho absoluto.
    #[test]
    fn an_account_with_a_tilde_matches_the_quota_reading() {
        let Some(home) = std::env::home_dir() else { return };
        let competitor = Competitor {
            id: "c".into(),
            name: "c".into(),
            harness: Harness::Claude,
            model: "m".into(),
            effort: None,
            account: Some("~/.claude-trabalho".into()),
            engine: None,
            engine_account: None,
            service_tier: hangar_session_open_policy::ServiceTier::Default,
        };
        let listed = format!("claude:{}", home.join(".claude-trabalho").display());
        assert_eq!(account_of(&competitor, &[], &[json!({"id": listed})]), Some(listed));
    }

    #[test]
    fn the_default_cap_is_half_again_in_fives() {
        assert!((default_max_usd(30.5) - 45.0).abs() < 1e-9);
        assert!((default_max_usd(0.0) - 5.0).abs() < 1e-9);
        assert!((default_max_usd(2.2) - 5.0).abs() < 1e-9);
        assert!(default_max_usd(101.0) >= 101.0);
    }
}
