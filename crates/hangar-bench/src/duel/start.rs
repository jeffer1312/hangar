//! O começo de um duelo: os quatro agentes, os pedidos e a mesma reserva da rodada de testes.
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use super::asks::{self, Ask};
use super::suite_in;
use crate::cli::pick_competitors;
use crate::driver::{self, BenchEnv};
use crate::estimate::Estimate;
use crate::newrun;
use crate::record::Kind;
use crate::service::{Service, ServiceError, check_request_id};
use crate::start::{NewRun, Selection};

const SIDES: usize = 4;

/// Corpo do `POST /api/bench/duels`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DuelRequest {
    pub request_id: String,
    pub competitors: Vec<String>,
    /// Ids dos pedidos prontos; `duel-own` é o escrito em `own`.
    pub asks: Vec<String>,
    #[serde(default)]
    pub own: Option<String>,
}

impl Service {
    /// Começa o duelo e volta já, com o id da rodada; com outra rodando, de qualquer tipo, `Active`.
    ///
    /// # Errors
    ///
    /// Ver [`ServiceError`].
    pub async fn start_duel(self: &Arc<Self>, request: DuelRequest) -> Result<String, ServiceError> {
        // Numa tarefa solta, pelo mesmo motivo do `start`.
        let me = self.clone();
        let request_id = request.request_id.clone();
        tokio::spawn(async move { me.reserve(request_id, Some(Kind::Duel), move |me| select(&me.root, &request)).await })
            .await
            .map_err(|error| ServiceError::Io(error.to_string()))?
    }
}

/// O que a reserva precisa de uma rodada.
pub(super) type Planned = (NewRun, Selection, Estimate);

fn select(root: &Path, request: &DuelRequest) -> Result<Planned, ServiceError> {
    check_agents(&request.request_id, &request.competitors, SIDES..=SIDES)?;
    let asks = asks::chosen(&request.asks, request.own.as_deref()).map_err(ServiceError::Invalid)?;
    plan(root, &request.competitors, asks)
}

/// O `request_id` e a quantidade de agentes, todos diferentes.
pub(super) fn check_agents(request_id: &str, ids: &[String], sides: RangeInclusive<usize>) -> Result<(), ServiceError> {
    check_request_id(request_id)?;
    if !sides.contains(&ids.len()) || ids.iter().enumerate().any(|(at, id)| ids[..at].contains(id)) {
        let (least, most) = (sides.start(), sides.end());
        let wanted = if least == most { least.to_string() } else { format!("de {least} a {most}") };
        return Err(ServiceError::Invalid(format!("escolha {wanted} agentes diferentes")));
    }
    Ok(())
}

/// A rodada sem suíte: uma execução de cada pedido por agente, todos ao mesmo tempo.
pub(super) fn plan(root: &Path, ids: &[String], asks: Vec<Ask>) -> Result<Planned, ServiceError> {
    let competitors = pick_competitors(&newrun::competitors_file(root, None), ids).map_err(ServiceError::Invalid)?;
    // O mesmo ambiente para todos: um lado com as regras do dono e outro sem não seria a mesma disputa.
    let clean = competitors.iter().all(|competitor| driver::env_unsupported(BenchEnv::Clean, competitor).is_none());
    let run = NewRun {
        suite: PathBuf::new(),
        cases: asks.iter().map(|ask| ask.id.clone()).collect(),
        category: None,
        competitors: ids.to_vec(),
        competitors_file: None,
        env: if clean { BenchEnv::Clean } else { BenchEnv::User },
        repos: Vec::new(),
        parallel: ids.len(),
        repeat: 1,
        max_usd: None,
        allow_unestimated: true,
        keep_copies: false,
        holdout: false,
    };
    let cases = asks.iter().map(asks::case_of).collect();
    // A pasta da suíte é a da rodada, que ainda não tem id.
    let selection = Selection { suite: suite_in(PathBuf::new()), cases, competitors, repos: Vec::new(), duel: Some(asks), files: Vec::new() };
    Ok((run, selection, Estimate { lines: Vec::new(), total_usd: 0.0, unestimated: 0, repeat: 1 }))
}

#[cfg(all(test, unix))]
pub(super) mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;
    use crate::duel::page::PAGE_FILE;
    use crate::runner::tests::{FAST, FakeDriver};
    use crate::service::{Feed, Finished, Phase, StartRequest};
    use crate::view;

    const LIMIT: Duration = Duration::from_secs(60);

    pub(in crate::duel) struct Bed {
        pub dir: tempfile::TempDir,
        pub driver: Arc<FakeDriver>,
    }

    /// Os agentes `a` a `d`, com o modelo que diz o que a sessão falsa de cada um faz.
    pub(in crate::duel) fn bed(models: [&str; 4]) -> Bed {
        let dir = tempfile::tempdir().unwrap();
        let text: String = ["a", "b", "c", "d"]
            .iter()
            .zip(models)
            .map(|(id, model)| format!("[[competitor]]\nid = \"{id}\"\nname = \"Agente {id}\"\nharness = \"claude\"\nmodel = \"{model}\"\n\n"))
            .collect();
        std::fs::create_dir_all(dir.path().join("bench")).unwrap();
        std::fs::write(dir.path().join("bench").join("competitors.toml"), text).unwrap();
        let driver = Arc::new(FakeDriver::new(dir.path().join("transcripts")));
        Bed { dir, driver }
    }

    fn request(request_id: &str, asks: &[&str]) -> DuelRequest {
        DuelRequest {
            request_id: request_id.into(),
            competitors: ["a", "b", "c", "d"].map(str::to_owned).to_vec(),
            asks: asks.iter().map(|id| (*id).to_owned()).collect(),
            own: Some("uma agenda de salão".into()),
        }
    }

    impl Bed {
        pub(in crate::duel) fn root(&self) -> PathBuf {
            self.dir.path().join("bench")
        }

        pub(in crate::duel) fn service(&self) -> Arc<Service> {
            let path = self.dir.path();
            let service = Service::build(self.root(), Some(path.join("work")), FAST, false, Some(path.join("pricing")), Duration::from_millis(20));
            service.bind(self.driver.clone());
            Arc::new(service)
        }

        pub(in crate::duel) fn record(&self, run_id: &str, exec: &str) -> Option<Value> {
            let text = std::fs::read_to_string(view::run_dir(&self.root(), run_id).join("exec").join(exec).join("record.json")).ok()?;
            Some(serde_json::from_str(&text).unwrap())
        }

        fn page(&self, run_id: &str, exec: &str) -> bool {
            view::run_dir(&self.root(), run_id).join("exec").join(exec).join(PAGE_FILE).is_file()
        }

        /// Quantas vezes a sessão do agente abriu.
        pub(in crate::duel) fn opens(&self, competitor: &str) -> usize {
            let end = format!("-{competitor}");
            self.driver.opened.lock().unwrap().iter().filter(|body| body["name"].as_str().is_some_and(|name| name.ends_with(&end))).count()
        }

        pub(in crate::duel) fn no_copies(&self, run_id: &str) -> bool {
            !self.dir.path().join("work").join(run_id).exists()
        }

        /// Um pedido com os três primeiros prontos e o `d` preso na sessão aberta.
        async fn three_done(&self, service: &Arc<Service>) -> (String, Feed) {
            let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
            let mut feed = service.subscribe();
            let wanted = |feed: &Feed| feed.event["active"]["done"] == 3 && feed.event["active"]["running"].as_array().is_some_and(|running| running.len() == 1);
            let feed = tokio::time::timeout(LIMIT, feed.wait_for(wanted)).await.expect("três prontos").unwrap().clone();
            tokio::time::timeout(LIMIT, self.driver.hang_opened.notified()).await.expect("a sessão do quarto abriu");
            (run_id, feed)
        }
    }

    pub(in crate::duel) async fn finished(service: &Service, run_id: &str, phase: Phase) -> Finished {
        let mut feed = service.subscribe();
        let wanted = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == phase);
        let feed = tokio::time::timeout(LIMIT, feed.wait_for(wanted)).await.expect("o duelo terminou").unwrap();
        feed.finished.clone().unwrap()
    }

    /// A página vale também de quem caiu ou bateu no limite depois de criá-la; a que falta fica registrada com o motivo
    /// e não segura o fim. Depois do fim, nada diz ainda de quem é cada uma.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_duel_ends_with_every_page_the_agents_left_and_stays_blind() {
        let bed = bed(["page", "nothing", "page_dead", "page_limit"]);
        let service = bed.service();
        let run_id = service.start_duel(request("r", &["duel-sales", asks::OWN])).await.unwrap();
        let end = finished(&service, &run_id, Phase::Done).await;
        assert_eq!((end.kind, end.headline, end.error), (Some(Kind::Duel), None, None));

        for ask in ["duel-sales", asks::OWN] {
            let found: Vec<(Value, Value, bool)> = ["a", "b", "c", "d"]
                .iter()
                .map(|side| {
                    let exec = format!("{ask}__{side}");
                    let record = bed.record(&run_id, &exec).unwrap();
                    assert_eq!((&record["score"], record["artifact"].is_object()), (&Value::Null, bed.page(&run_id, &exec)), "{record}");
                    (record["status"].clone(), record["invalid_reason"].clone(), record["artifact"].is_object())
                })
                .collect();
            let wanted = [("ok", Value::Null, true), ("page_error", json!("page_missing"), false), ("agent_error", Value::Null, true), ("account_limit", Value::Null, true)];
            assert_eq!(found, wanted.map(|(status, reason, page)| (json!(status), reason, page)), "{ask}");
        }
        assert!(bed.driver.found_in_cwd.lock().unwrap().iter().all(|found| found == &[".git"]), "a cópia nasce vazia");
        assert!(bed.no_copies(&run_id));
        let sent = bed.driver.opened.lock().unwrap().iter().any(|body| body["initial_prompt"].as_str().is_some_and(|prompt| prompt.trim_end().ends_with("uma agenda de salão")));
        assert!(sent, "o pedido da pessoa chega ao agente");

        let overview = service.overview();
        assert_eq!((&overview["runs"], &overview["suites"], &overview["active"], &overview["interrupted"]), (&json!([]), &json!([]), &Value::Null, &Value::Null));
        let detail = service.run(&run_id).unwrap();
        let states: BTreeSet<&str> = detail["execs"].as_array().unwrap().iter().map(|exec| exec["state"].as_str().unwrap()).collect();
        assert_eq!((states, &detail["summary"]["failed"]), (BTreeSet::from(["done"]), &json!(0)), "a que falhou não se distingue");
        assert_eq!((&detail["report"], &detail["verdict"], &detail["cases"][0]["title"]), (&Value::Null, &Value::Null, &json!("Painel de vendas")));
        assert_eq!(service.exec(&run_id, "duel-sales__a"), Err(ServiceError::DuelBlind));
    }

    /// As três saídas do andamento, com um agente ainda trabalhando, e Parar e Continuar, que refaz só ele.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_progress_is_blind_and_continue_redoes_only_what_is_missing() {
        let bed = bed(["page", "nothing", "page_dead", "hang"]);
        let service = bed.service();
        let (run_id, feed) = bed.three_done(&service).await;
        for (place, summary) in [("overview", &service.overview()["active"]), ("evento", &feed.event["active"]), ("rodada", &service.run(&run_id).unwrap()["summary"])] {
            assert_eq!((&summary["kind"], &summary["done"], &summary["total"], &summary["failed"]), (&json!(Kind::Duel), &json!(3), &json!(4), &json!(0)), "{place}: {summary}");
            let running = &summary["running"][0];
            assert_eq!((&running["session"], &running["since_ts"], &summary["cost_usd"], &summary["verdict"]), (&Value::Null, &Value::Null, &Value::Null, &Value::Null), "{place}: {summary}");
            assert!(!summary.to_string().contains("bench-"), "{place}: nenhum nome de sessão: {summary}");
        }

        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        assert!(bed.record(&run_id, "duel-sales__d").is_none());
        *bed.driver.override_model.lock().unwrap() = Some("page".into());
        service.resume(&run_id, None).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert!(bed.page(&run_id, "duel-sales__d") && bed.no_copies(&run_id));
        assert_eq!(["a", "b", "c", "d"].map(|side| bed.opens(side)), [1, 1, 1, 2]);
    }

    /// A queda do servidor no meio: a subida retoma o duelo, que não tem suíte em disco.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_crash_resumes_the_duel_on_boot() {
        let bed = bed(["page", "page", "page", "hang"]);
        let first = bed.service();
        let (run_id, _) = bed.three_done(&first).await;
        first.crash().await;
        assert_eq!(bed.driver.live(), 1, "a queda deixa a sessão aberta");
        *bed.driver.override_model.lock().unwrap() = Some("page".into());
        let second = bed.service();
        second.boot().await;
        finished(&second, &run_id, Phase::Done).await;
        assert_eq!((["a", "b", "c", "d"].map(|side| bed.opens(side)), bed.driver.live()), ([1, 1, 1, 2], 0));
        assert!(bed.page(&run_id, "duel-sales__d") && bed.no_copies(&run_id));
    }

    /// A conta no limite, sem página: o agente pausa já na primeira vez, sem registro, e seguir sem ele termina o duelo.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_account_at_its_limit_pauses_the_agent_and_the_duel_can_go_on_without_it() {
        let bed = bed(["page", "page", "page", "limit"]);
        let service = bed.service();
        let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
        let end = finished(&service, &run_id, Phase::Interrupted).await;
        let error = end.error.unwrap();
        assert!(error.starts_with("Agente d parou: a conta chegou ao limite de uso") && !error.contains("não conseguiu iniciar") && !error.contains("bench-"), "{error}");
        assert_eq!((bed.record(&run_id, "duel-sales__d"), bed.opens("d")), (None, 1), "não tenta de novo sozinho");
        let paused = service.overview()["interrupted"]["paused"][0].clone();
        assert_eq!((&paused["competitor"], &paused["started"]), (&json!("d"), &json!(true)));
        service.drop_competitor(&run_id, "d").await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        let summary = service.run(&run_id).unwrap()["summary"].clone();
        assert_eq!((&summary["done"], &summary["total"], &summary["dropped"]), (&json!(3), &json!(3), &json!(["d"])));
        assert!(bed.no_copies(&run_id));
    }

    /// A sessão que só fecha no fim da rodada ainda entrega a página; a que nunca fecha fica com o motivo.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_that_closes_late_still_delivers_its_page() {
        let late = bed(["page"; 4]);
        late.driver.unconfirmed_closes.store(1, Ordering::SeqCst);
        let service = late.service();
        let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        for side in ["a", "b", "c", "d"] {
            let record = late.record(&run_id, &format!("duel-sales__{side}")).unwrap();
            assert_eq!((&record["status"], &record["invalid_reason"], &record["artifact"]["file"]), (&json!("ok"), &Value::Null, &json!(PAGE_FILE)), "{record}");
            assert!(record.get("pending_status").is_none(), "{record}");
        }
        assert!(late.no_copies(&run_id));

        let stuck = bed(["page", "page", "page", "page_limit"]);
        stuck.driver.kill_unconfirmed.store(true, Ordering::SeqCst);
        let service = stuck.service();
        let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
        let end = finished(&service, &run_id, Phase::Done).await;
        assert!(end.error.is_some_and(|error| error.starts_with("sessões que não fecharam: ") && !error.contains("Agente") && !error.contains("bench-")), "o aviso sai antes dos votos e não diz de quem são");
        let record = stuck.record(&run_id, "duel-sales__a").unwrap();
        assert_eq!((&record["status"], &record["invalid_reason"]), (&json!("page_error"), &json!("session_not_closed")));
        assert!(!stuck.page(&run_id, "duel-sales__a"));
        let limited = stuck.record(&run_id, "duel-sales__d").unwrap();
        assert_eq!((&limited["invalid_reason"], &limited["pending_status"]), (&json!("session_not_closed"), &json!("account_limit")), "o limite não descarta a página");
    }

    /// Sem página, o limite pausa o agente também com a sessão sem fechar.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unclosed_session_does_not_hide_a_limit_without_a_page() {
        let bed = bed(["page", "page", "page", "limit"]);
        bed.driver.kill_unconfirmed.store(true, Ordering::SeqCst);
        let service = bed.service();
        let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
        let end = finished(&service, &run_id, Phase::Interrupted).await;
        assert!(end.error.is_some_and(|error| error.starts_with("Agente d parou: a conta chegou ao limite de uso")));
        assert!(bed.record(&run_id, "duel-sales__d").is_none());
    }

    /// A página que não deu para guardar pausa o agente dela: tentar de novo a recolhe da cópia, e seguir sem ele termina.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_that_could_not_be_saved_pauses_its_agent_until_it_is_saved_or_left_out() {
        for retry in [true, false] {
            let bed = bed(["gone", "page", "page", "page"]);
            let service = bed.service();
            let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
            let end = finished(&service, &run_id, Phase::Interrupted).await;
            assert!(end.error.is_some_and(|error| error.starts_with("Agente a parou: a página")));
            let paused = service.overview()["interrupted"]["paused"][0].clone();
            assert_eq!((&paused["competitor"], &paused["started"]), (&json!("a"), &json!(true)));
            assert_eq!(bed.record(&run_id, "duel-sales__a").unwrap()["pending_status"], "ok", "a cópia que sumiu não é página que o agente não fez");

            let copy = bed.dir.path().join("work").join(&run_id).join("duel-sales__a").join("agent");
            std::fs::create_dir_all(&copy).unwrap();
            std::fs::write(copy.join("index.html"), "<!doctype html><title>voltou</title>").unwrap();
            if retry {
                service.retry_competitor(&run_id, "a").await.unwrap();
            } else {
                service.drop_competitor(&run_id, "a").await.unwrap();
            }
            finished(&service, &run_id, Phase::Done).await;
            assert_eq!((bed.page(&run_id, "duel-sales__a"), bed.opens("a")), (retry, 1), "a página não é refeita");
            assert!(bed.no_copies(&run_id));
        }
    }

    /// O `request_id` é de um tipo de rodada só, e a rodada gravada antes do campo `kind` continua sendo de testes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_id_never_returns_a_run_of_the_other_kind() {
        let bed = bed(["page"; 4]);
        let old = view::run_dir(&bed.root(), "antiga");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("run.json"), json!({"run_id": "antiga", "created_ts": 1.0, "suite": {"path": "/s"}, "cases": [], "competitors": [], "env": "clean"}).to_string()).unwrap();
        std::fs::write(old.join("service.json"), json!({"request_id": "t", "state": "done"}).to_string()).unwrap();
        let service = bed.service();
        assert_eq!(service.start_duel(request("t", &["duel-sales"])).await, Err(ServiceError::RequestTaken { run_id: "antiga".into() }));
        let run_id = service.start_duel(request("r", &["duel-sales"])).await.unwrap();
        assert_eq!(service.start_duel(request("r", &["duel-sales"])).await, Ok(run_id.clone()));
        let tests: StartRequest = serde_json::from_value(json!({"suite": "/s", "competitors": ["a"], "env": "clean", "request_id": "r"})).unwrap();
        assert_eq!(service.start(tests).await, Err(ServiceError::RequestTaken { run_id: run_id.clone() }));
        finished(&service, &run_id, Phase::Done).await;
        let overview = service.overview();
        let listed: Vec<&str> = overview["runs"].as_array().unwrap().iter().map(|run| run["run_id"].as_str().unwrap()).collect();
        assert_eq!(listed, ["antiga"]);
        assert!(overview["runs"][0].get("kind").is_none());
    }

    /// O começo do duelo troca só o id dele no rascunho.
    #[tokio::test(flavor = "multi_thread")]
    async fn starting_a_duel_rotates_only_its_draft_id() {
        let bed = bed(["page"; 4]);
        let service = bed.service();
        let draft = service.draft().unwrap();
        let run_id = service.start_duel(request(draft["duel_request_id"].as_str().unwrap(), &["duel-sales"])).await.unwrap();
        let next = service.draft().unwrap();
        assert_eq!(next["request_id"], draft["request_id"]);
        assert_ne!(next["duel_request_id"], draft["duel_request_id"]);
        finished(&service, &run_id, Phase::Done).await;
    }

    #[test]
    fn the_selection_needs_four_agents_and_picks_one_environment_for_all() {
        let bed = bed(["page"; 4]);
        let (run, selection, _) = select(&bed.root(), &request("r", &["duel-sales", "duel-booking"])).unwrap();
        assert_eq!((run.env, run.parallel, run.repeat, run.max_usd), (BenchEnv::Clean, 4, 1, None));
        assert_eq!(selection.cases.iter().map(|case| (case.id.as_str(), case.agent_timeout_s)).collect::<Vec<_>>(), [("duel-sales", 1800), ("duel-booking", 1800)]);
        for wrong in [
            DuelRequest { competitors: ["a", "b", "c"].map(str::to_owned).to_vec(), ..request("r", &["duel-sales"]) },
            DuelRequest { competitors: ["a", "b", "c", "a"].map(str::to_owned).to_vec(), ..request("r", &["duel-sales"]) },
            DuelRequest { competitors: ["a", "b", "c", "z"].map(str::to_owned).to_vec(), ..request("r", &["duel-sales"]) },
            request("r", &["TOY-1"]),
            request(" ", &["duel-sales"]),
        ] {
            assert!(matches!(select(&bed.root(), &wrong), Err(ServiceError::Invalid(_))), "{wrong:?}");
        }
        let file = bed.root().join("competitors.toml");
        let text = std::fs::read_to_string(&file).unwrap().replacen("harness = \"claude\"", "harness = \"antigravity\"", 1);
        std::fs::write(&file, text).unwrap();
        assert_eq!(select(&bed.root(), &request("r", &["duel-sales"])).unwrap().0.env, BenchEnv::User, "um que não aceita o limpo leva os quatro para o do usuário");
    }
}
