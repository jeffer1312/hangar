//! Prova final escondida: quem ajusta instruções vê a nota de um terço dos casos só somada por competidor, para a regra
//! nova não funcionar apenas nos casos em que foi escrita. A divisão sai da semente gravada no `run.json`.
use std::collections::BTreeSet;

use serde_json::{Value, json};

/// Com menos casos, um dos lados fica vazio.
pub(crate) const MIN_CASES: usize = 3;

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// Os casos escondidos (um terço, para baixo), na ordem da rodada. A mesma semente e os mesmos casos dão sempre a
/// mesma divisão.
pub(crate) fn split(seed: u64, cases: &[String]) -> Vec<String> {
    let mut ranked: Vec<(u64, &String)> = cases.iter().map(|case| (mix(seed ^ fnv(case)), case)).collect();
    ranked.sort();
    let chosen: BTreeSet<&String> = ranked.iter().take(cases.len() / 3).map(|(_, case)| *case).collect();
    cases.iter().filter(|case| chosen.contains(case)).cloned().collect()
}

pub(crate) fn new_seed() -> u64 {
    u64::from_str_radix(&hangar_core::ids::random_hex(8), 16).unwrap_or_else(|_| fnv(&crate::record::new_run_id()))
}

/// O campo `holdout` do `run.json`.
pub(crate) fn to_json(seed: u64, cases: &[String]) -> Value {
    json!({"seed": seed, "cases": split(seed, cases)})
}

/// Os casos escondidos de uma rodada; vazio quando ela não tem a prova.
pub(crate) fn hidden(run: &Value) -> BTreeSet<String> {
    run["holdout"]["cases"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// O `run.json` com só os casos de um dos lados, para o placar de cada um.
pub(crate) fn side(run: &Value, hidden: &BTreeSet<String>, wanted: bool) -> Value {
    let mut run = run.clone();
    if let Some(cases) = run["cases"].as_array_mut() {
        cases.retain(|case| case.as_str().is_some_and(|case| hidden.contains(case) == wanted));
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("C-{i}")).collect()
    }

    #[test]
    fn the_split_is_a_third_and_the_same_for_the_same_seed() {
        let all = cases(12);
        let hidden = split(42, &all);
        assert_eq!(hidden.len(), 4);
        assert_eq!(split(42, &all), hidden, "a semente gravada refaz a mesma divisão");
        assert!(hidden.iter().all(|case| all.contains(case)));
        let mut sorted = hidden.clone();
        sorted.sort_by_key(|case| all.iter().position(|c| c == case));
        assert_eq!(sorted, hidden, "na ordem da rodada");
        assert!((0..20).any(|seed| split(seed, &all) != hidden), "outra semente, outra divisão");
        assert_eq!(split(7, &cases(2)), Vec::<String>::new());
        assert_eq!(split(7, &cases(MIN_CASES)).len(), 1);
    }

    #[test]
    fn the_run_file_says_which_cases_hide() {
        let run = json!({"cases": ["A", "B", "C"], "holdout": to_json(9, &["A".into(), "B".into(), "C".into()])});
        let hidden = hidden(&run);
        assert_eq!(hidden.len(), 1);
        assert_eq!(side(&run, &hidden, true)["cases"].as_array().unwrap().len(), 1);
        assert_eq!(side(&run, &hidden, false)["cases"].as_array().unwrap().len(), 2);
        assert!(super::hidden(&json!({"cases": ["A"]})).is_empty());
    }

    /// A rodada com a prova escondida grava a semente e a divisão dela; o placar, o veredito e a lista de execuções
    /// ficam sem esses casos, que aparecem só na nota total por competidor, e o detalhe de uma execução escondida é
    /// recusado. O custo da rodada continua contando tudo.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_holdout_run_records_its_seed_and_keeps_those_cases_off_the_board() {
        use std::sync::Arc;
        use std::time::Duration;

        use crate::demo::{DemoDriver, write_suite};
        use crate::runner::tests::FAST;
        use crate::service::{Feed, Phase, Service, ServiceError, StartRequest};

        let dir = tempfile::tempdir().unwrap();
        let mut body = write_suite(&dir.path().join("demo")).unwrap();
        body["holdout"] = json!(true);
        let service = Service::build(dir.path().join("bench"), Some(dir.path().join("work")), FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(50));
        service.bind(Arc::new(DemoDriver::with_pace(dir.path().join("transcripts"), Duration::from_millis(60))));
        let service = Arc::new(service);
        let run_id = service.start(serde_json::from_value::<StartRequest>(body).unwrap()).await.unwrap();
        let mut feed = service.subscribe();
        let done = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == Phase::Done);
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(done)).await.expect("a rodada terminou").unwrap();

        let run = crate::view::read_run(&dir.path().join("bench"), &run_id).unwrap();
        let all: Vec<String> = run["cases"].as_array().unwrap().iter().map(|case| case.as_str().unwrap().to_owned()).collect();
        let seed = run["holdout"]["seed"].as_u64().expect("a semente fica no run.json");
        let secret = split(seed, &all);
        assert_eq!(secret.len(), 2);
        assert_eq!(hidden(&run).into_iter().collect::<Vec<_>>(), { let mut s = secret.clone(); s.sort(); s }, "a divisão gravada é a da semente");

        let detail = service.run(&run_id).unwrap();
        let shown = |list: &Value, key: &str| -> Vec<String> { list.as_array().unwrap().iter().map(|row| row[key].as_str().unwrap().to_owned()).collect() };
        for list in [shown(&detail["report"]["cases"], "case"), shown(&detail["cases"], "case"), shown(&detail["execs"], "case")] {
            assert!(list.iter().all(|case| !secret.contains(case)), "{list:?}");
            assert!(!list.is_empty());
        }
        assert!(detail["verdict"]["all"]["n_paired"].as_u64().unwrap() <= 4, "o veredito só compara os casos à vista");
        let totals = &detail["holdout"];
        assert_eq!(totals["cases"], 2);
        assert_eq!(totals["competitors"].as_array().unwrap().len(), 2);
        assert!(totals["competitors"][0]["mean_pct"].as_f64().is_some(), "{totals}");
        assert!(totals["competitors"][0].get("cells").is_none() && totals.get("cases_detail").is_none(), "sem caso a caso");
        assert_eq!(service.exec(&run_id, &format!("{}__demo-a", secret[0])), Err(ServiceError::Hidden));
        let board_cost: f64 = detail["report"]["competitors"].as_array().unwrap().iter().map(|row| row["cost"]["total_usd"].as_f64().unwrap()).sum();
        assert!(detail["summary"]["cost_usd"].as_f64().unwrap() > board_cost + 1e-9, "o custo da prova escondida entra na rodada");
        assert_eq!(detail["summary"]["total"], 12);
        let listed: Vec<&str> = detail["summary"]["cases"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(listed.len(), 4, "o resumo só lista os casos à vista: {listed:?}");
        assert!(listed.iter().all(|case| !secret.iter().any(|hidden| hidden == case)));
    }
}
