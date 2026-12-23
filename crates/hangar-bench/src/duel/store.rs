//! A votação em disco (`runs/<id>/duel.json`) e o duelo como a tela o lê. Até a revelação, nada aqui diz de quem é uma
//! página, nem a mensagem de erro: o nome da pasta da execução leva o agente.
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hangar_costs::pricing::Pricing;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::asks::Ask;
use super::ballot::{self, Ballot, Choice, Refusal, Tally};
use super::page::{self, PAGE_FILE, REPLY_FILE};
use crate::record::{self, Kind, now_ts};
use crate::report::{self, ExecCost};
use crate::service::{self, LostCost, Phase, Service, ServiceError, locked};
use crate::suite::FORMAT;
use crate::view::{self, Loaded};

const FILE: &str = "duel.json";
/// A etapa da rodada que ainda não terminou.
pub(super) const CREATING: &str = "creating";
/// Os motivos que a tela conhece; qualquer outro sai como `invalid`.
const REASONS: [&str; 9] =
    ["page_missing", "page_not_file", "page_too_large", "page_not_html", "answer_missing", "session_not_closed", "account_limit", "agent_error", "setup_error"];
pub(super) const INVALID: &str = "invalid";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Votes {
    pub format: u32,
    /// Cresce a cada gravação, também ao desfazer.
    #[serde(default)]
    pub revision: u64,
    /// A última é a de agora; as outras são as de antes de cada "Votar de novo".
    pub ballots: Vec<Ballot>,
}

impl Votes {
    pub(super) const fn new(ballots: Vec<Ballot>) -> Self {
        Self { format: FORMAT, revision: 0, ballots }
    }
}

/// `Ok(None)`: ninguém abriu a votação ainda.
pub(crate) fn load(root: &Path, run_id: &str) -> Result<Option<Votes>, String> {
    let path = view::run_dir(root, run_id).join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    serde_json::from_str(&text).map(Some).map_err(|error| format!("{}: {error}", path.display()))
}

fn save(root: &Path, run_id: &str, votes: &Votes) -> Result<(), String> {
    let path = view::run_dir(root, run_id).join(FILE);
    let bytes = serde_json::to_vec_pretty(votes).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// Uma página pedida a um agente.
struct Side {
    exec_id: String,
    ask: String,
    competitor: String,
    /// Por que ela não entra na votação; nulo na que entra.
    failure: Option<&'static str>,
}

/// As de quem ficou no duelo, na ordem dos pedidos: seguir sem um agente tira também as páginas que ele já fez.
fn sides(root: &Path, loaded: &Loaded) -> Vec<Side> {
    let summary = &loaded.summary;
    loaded
        .planned
        .iter()
        .filter(|exec| !summary.dropped.contains(&exec.competitor))
        .map(|exec| Side { exec_id: exec.id.clone(), ask: exec.case.clone(), competitor: exec.competitor.clone(), failure: failure(root, loaded, &exec.id) })
        .collect()
}

pub(super) fn failure(root: &Path, loaded: &Loaded, exec_id: &str) -> Option<&'static str> {
    let Some(record) = loaded.records.get(exec_id) else { return Some(INVALID) };
    if let Some(file) = record.artifact.as_deref().filter(|file| [PAGE_FILE, REPLY_FILE].contains(file)) {
        return (!exec_dir(root, &loaded.summary.run_id, exec_id).join(file).is_file()).then_some(INVALID);
    }
    let reason = if record.status == "page_error" { record.invalid_reason.as_deref() } else { Some(record.status.as_str()) };
    Some(REASONS.into_iter().find(|known| reason == Some(*known)).unwrap_or(INVALID))
}

pub(super) fn exec_dir(root: &Path, run_id: &str, exec_id: &str) -> PathBuf {
    view::run_dir(root, run_id).join("exec").join(exec_id)
}

pub(super) fn asks_of(run: &Value) -> Result<Vec<Ask>, ServiceError> {
    Vec::<Ask>::deserialize(&run["duel"]["asks"]).map_err(|error| ServiceError::Io(format!("os pedidos do duelo não se leem no run.json: {error}")))
}

fn new_ballot(asks: &[Ask], sides: &[Side]) -> Ballot {
    let valid: Vec<(String, Vec<String>)> = asks
        .iter()
        .map(|ask| (ask.id.clone(), sides.iter().filter(|side| side.ask == ask.id && side.failure.is_none()).map(|side| side.exec_id.clone()).collect()))
        .collect();
    ballot::draw(&valid, &hangar_core::ids::random_hex(16))
}

/// Uma linha de `overview.duels`. Ler a lista não sorteia cédula: sem ela, o total sai das páginas que valem.
pub(crate) fn brief(root: &Path, loaded: &Loaded) -> Value {
    let summary = &loaded.summary;
    let votes = load(root, &summary.run_id).unwrap_or_else(|error| {
        // Abrir o duelo mostra o erro; a lista das outras rodadas continua.
        eprintln!("hangar-server bench: {error}");
        None
    });
    let (stage, voted, total) = match votes.as_ref().and_then(|votes| votes.ballots.last()) {
        _ if summary.state != Phase::Done => (CREATING, 0, 0),
        Some(ballot) => (ballot.stage(), ballot.votes.len(), ballot.matches.len()),
        None => {
            let mut pages: BTreeMap<String, usize> = BTreeMap::new();
            for side in sides(root, loaded).into_iter().filter(|side| side.failure.is_none()) {
                *pages.entry(side.ask).or_default() += 1;
            }
            let total = pages.values().map(|pages| pages * (pages - 1) / 2).sum::<usize>();
            (if total == 0 { "counted" } else { "voting" }, 0, total)
        }
    };
    let titles: Vec<&Value> = loaded.run["duel"]["asks"].as_array().into_iter().flatten().map(|ask| &ask["title"]).collect();
    let agents = summary.competitors.iter().filter(|competitor| !summary.dropped.contains(&competitor.id)).count();
    json!({
        "run_id": summary.run_id, "created_ts": summary.created_ts, "phase": summary.state, "stage": stage, "asks": titles, "agents": agents,
        "pages_done": summary.done, "pages_total": summary.total, "voted": voted, "total": total,
    })
}

/// O gasto conhecido das execuções e se falta o preço de alguma parte dele.
pub(super) fn spent(loaded: &Loaded, pricing: &Pricing, mine: impl Fn(&str) -> bool) -> (Option<f64>, bool) {
    let costs: Vec<ExecCost> = loaded.records.iter().filter(|(id, _)| mine(id)).map(|(_, record)| report::exec_cost(record, pricing)).collect();
    let extra: Vec<&LostCost> = loaded.lost.iter().filter(|lost| mine(&lost.exec_id)).collect();
    let known: Vec<f64> = costs.iter().filter_map(|cost| cost.usd).chain(extra.iter().filter_map(|lost| lost.usd)).collect();
    let partial = costs.iter().any(ExecCost::unpriced) || extra.iter().any(|lost| lost.unpriced());
    ((!known.is_empty()).then(|| known.iter().sum()), partial)
}

/// O agente como a revelação o mostra.
pub(super) fn unveiled(competitor: &Value) -> Value {
    json!({
        "id": competitor["id"], "name": competitor["name"], "harness": competitor["harness"], "engine": competitor["engine"],
        "model": competitor["model"], "effort": competitor["effort"],
    })
}

/// Abre outra cédula sobre a que já foi revelada; a de antes fica guardada. `revision` é a que a tela viu: o segundo
/// toque não abre outra.
pub(super) fn restart(votes: &mut Votes, draw: &dyn Fn() -> Ballot, revision: u64) -> Result<bool, Refusal> {
    if votes.revision != revision {
        return Err(Refusal::Stale);
    }
    if votes.ballots.last().is_some_and(|ballot| ballot.revealed_ts.is_none()) {
        return Err(Refusal::NotRevealed);
    }
    votes.ballots.push(draw());
    Ok(true)
}

impl Service {
    /// O tipo da rodada, sem ler os registros dela; a de testes não tem votação.
    pub(super) fn kind_of(&self, run_id: &str) -> Result<Kind, ServiceError> {
        if !view::safe_id(run_id) {
            return Err(ServiceError::NotFound);
        }
        view::read_run(&self.root, run_id).ok().and_then(|run| record::kind_of(&run)).ok_or(ServiceError::NotFound)
    }

    /// A rodada, quando é do tipo pedido.
    pub(super) fn load_kind(&self, run_id: &str, kind: Kind) -> Result<Loaded, ServiceError> {
        if !view::safe_id(run_id) {
            return Err(ServiceError::NotFound);
        }
        let saved = service::read_state(&self.root, run_id);
        let loaded = view::load(&self.root, run_id, saved.as_ref(), self.live(run_id), &self.pricing()).map_err(|_| ServiceError::NotFound)?;
        if loaded.summary.kind == Some(kind) { Ok(loaded) } else { Err(ServiceError::NotFound) }
    }

    /// A do tipo pedido, só depois de tudo pronto.
    pub(super) fn load_done(&self, run_id: &str, kind: Kind) -> Result<Loaded, ServiceError> {
        let loaded = self.load_kind(run_id, kind)?;
        if loaded.summary.state == Phase::Done { Ok(loaded) } else { Err(ServiceError::Duel { refusal: Refusal::NotReady, duel: Value::Null }) }
    }

    /// `GET duels/{run_id}`. A primeira leitura depois do fim da rodada sorteia a cédula.
    pub(crate) fn duel(&self, run_id: &str) -> Result<Value, ServiceError> {
        let loaded = self.load_kind(run_id, Kind::Duel)?;
        if loaded.summary.state != Phase::Done {
            return Ok(json!({
                "run_id": run_id, "phase": loaded.summary.state, "stage": CREATING, "revision": 0, "again": false, "voted": 0, "total": 0, "last_vote": null,
                "asks": [], "matches": [], "results": null,
            }));
        }
        self.change(&loaded, |_, _| Ok(false))
    }

    pub(crate) fn duel_vote(&self, run_id: &str, match_id: &str, choice: Choice) -> Result<Value, ServiceError> {
        self.on_ballot(run_id, |ballot| ballot.vote(match_id, choice, now_ts()))
    }

    pub(crate) fn duel_undo(&self, run_id: &str, match_id: &str) -> Result<Value, ServiceError> {
        self.on_ballot(run_id, |ballot| ballot.undo(match_id))
    }

    pub(crate) fn duel_reveal(&self, run_id: &str) -> Result<Value, ServiceError> {
        self.on_ballot(run_id, |ballot| ballot.reveal(now_ts()))
    }

    /// Muda a cédula de agora.
    fn on_ballot(&self, run_id: &str, edit: impl FnOnce(&mut Ballot) -> Result<bool, Refusal>) -> Result<Value, ServiceError> {
        self.change(&self.load_done(run_id, Kind::Duel)?, |votes, _| votes.ballots.last_mut().map_or(Err(Refusal::Unknown), edit))
    }

    /// Outra cédula, com ids, ordem e lados novos.
    pub(crate) fn duel_restart(&self, run_id: &str, revision: u64) -> Result<Value, ServiceError> {
        self.change(&self.load_done(run_id, Kind::Duel)?, |votes, draw| restart(votes, draw, revision))
    }

    fn change(&self, loaded: &Loaded, change: impl FnOnce(&mut Votes, &dyn Fn() -> Ballot) -> Result<bool, Refusal>) -> Result<Value, ServiceError> {
        let (asks, sides) = (asks_of(&loaded.run)?, sides(&self.root, loaded));
        self.revise(&loaded.summary.run_id, &|| new_ballot(&asks, &sides), change, |votes| Ok(self.duel_body(loaded, &asks, &sides, votes)))
    }

    /// Relê, muda e grava sob a trava: dois aparelhos votando no mesmo duelo deixam um voto só. `change` recebe a votação,
    /// já com cédula, e como sortear outra, e diz se mudou; o que recusa não muda nada. `body` é a resposta.
    pub(super) fn revise(
        &self,
        run_id: &str,
        draw: &dyn Fn() -> Ballot,
        change: impl FnOnce(&mut Votes, &dyn Fn() -> Ballot) -> Result<bool, Refusal>,
        body: impl FnOnce(&Votes) -> Result<Value, ServiceError>,
    ) -> Result<Value, ServiceError> {
        let _guard = locked(&self.votes);
        let mut votes = load(&self.root, run_id).map_err(ServiceError::Io)?.unwrap_or_else(|| Votes::new(Vec::new()));
        let drawn = votes.ballots.is_empty();
        if drawn {
            votes.ballots.push(draw());
        }
        let changed = change(&mut votes, draw);
        if drawn || changed == Ok(true) {
            votes.revision += 1;
            save(&self.root, run_id, &votes).map_err(ServiceError::Io)?;
            self.note_duel(run_id, votes.revision);
        }
        let duel = body(&votes)?;
        match changed {
            Ok(_) => Ok(duel),
            Err(refusal) => Err(ServiceError::Duel { refusal, duel }),
        }
    }

    fn duel_body(&self, loaded: &Loaded, asks: &[Ask], sides: &[Side], votes: &Votes) -> Value {
        let Some(ballot) = votes.ballots.last() else { return Value::Null };
        let page_of = |side: &Side| ballot.pages.iter().find(|page| page.exec_id == side.exec_id).map(|page| page.id.clone());
        let asks: Vec<Value> = asks
            .iter()
            .map(|ask| {
                let (found, lost): (Vec<Option<String>>, Vec<Option<String>>) = sides.iter().filter(|side| side.ask == ask.id).map(page_of).partition(Option::is_some);
                // Em ordem de id, que é sorteado: a ordem dos agentes ligaria um pedido ao outro.
                let mut pages: Vec<String> = found.into_iter().flatten().collect();
                pages.sort();
                json!({"id": ask.id, "title": ask.title, "prompt": ask.prompt, "pages": pages, "failed": lost.len()})
            })
            .collect();
        let matches: Vec<Value> =
            ballot.matches.iter().map(|pair| json!({"id": pair.id, "ask": pair.ask, "a": pair.a, "b": pair.b, "vote": ballot.vote_on(&pair.id)})).collect();
        json!({
            "run_id": loaded.summary.run_id, "phase": loaded.summary.state, "stage": ballot.stage(), "revision": votes.revision,
            // Só se vota de novo depois de ver os nomes.
            "again": votes.ballots.len() > 1,
            "voted": ballot.votes.len(), "total": ballot.matches.len(), "last_vote": ballot.votes.last().map(|vote| &vote.match_id), "asks": asks, "matches": matches,
            "results": ballot.revealed_ts.map(|_| self.results(loaded, sides, ballot)),
        })
    }

    /// Quem fez cada página e quanto gastou, do mais votado ao menos; no empate, na ordem da rodada.
    fn results(&self, loaded: &Loaded, sides: &[Side], ballot: &Ballot) -> Vec<Value> {
        let pricing = self.pricing();
        let mut rows: Vec<(u32, Value)> = Vec::new();
        for competitor in loaded.run["competitors"].as_array().into_iter().flatten() {
            let Some(id) = competitor["id"].as_str().filter(|id| !loaded.summary.dropped.iter().any(|dropped| dropped == id)) else { continue };
            let mine: Vec<&Side> = sides.iter().filter(|side| side.competitor == id).collect();
            let is_mine = |exec_id: &str| mine.iter().any(|side| side.exec_id == exec_id);
            let mut tally = Tally::default();
            for (a, b, choice) in ballot.outcomes() {
                for (exec_id, won) in [a, b].into_iter().zip(choice.sides()) {
                    if is_mine(exec_id) {
                        tally.count(won);
                    }
                }
            }
            let records: Vec<&report::Exec> = mine.iter().filter_map(|side| loaded.records.get(&side.exec_id)).collect();
            let (usd, usd_partial) = spent(loaded, &pricing, is_mine);
            let (mut pages, mut failed) = (Vec::new(), Vec::new());
            for side in &mine {
                match ballot.pages.iter().find(|page| page.exec_id == side.exec_id) {
                    Some(page) => pages.push(json!({"ask": side.ask, "page": page.id})),
                    None => failed.push(json!({"ask": side.ask, "reason": side.failure.unwrap_or(INVALID)})),
                }
            }
            rows.push((
                tally.half_points(),
                json!({
                    "competitor": unveiled(competitor),
                    "wins": tally.wins, "ties": tally.ties, "losses": tally.losses, "points": f64::from(tally.half_points()) / 2.0,
                    "agent_s": records.iter().filter_map(|record| record.agent_s).sum::<u64>(),
                    "usd": usd, "usd_partial": usd_partial,
                    "thumb": pages.first().map(|page| page["page"].clone()), "pages": pages, "failed": failed,
                }),
            ));
        }
        rows.sort_by_key(|row| Reverse(row.0));
        let points: Vec<u32> = rows.iter().map(|row| row.0).collect();
        rows.into_iter()
            .map(|(own, mut row)| {
                row["position"] = json!(1 + points.iter().filter(|other| **other > own).count());
                row
            })
            .collect()
    }

    /// A pasta com a página `page_id` da cédula de agora.
    pub(crate) fn duel_page_dir(&self, run_id: &str, page_id: &str) -> Result<PathBuf, ServiceError> {
        // No pedido livre a tela já mostra as letras: a página que fica pronta primeiro espera as outras, não sumiu.
        if self.kind_of(run_id)? == Kind::Request && service::read_state(&self.root, run_id).is_some_and(|saved| saved.state != Phase::Done) {
            return Err(ServiceError::Duel { refusal: Refusal::NotReady, duel: Value::Null });
        }
        let votes = load(&self.root, run_id).map_err(ServiceError::Io)?;
        let exec_id = votes.as_ref().and_then(|votes| votes.ballots.last()).and_then(|ballot| ballot.exec_of(page_id));
        exec_id.map(|exec_id| exec_dir(&self.root, run_id, exec_id)).ok_or_else(|| ServiceError::Missing("página desconhecida nesta votação".to_owned()))
    }

    /// O HTML como a votação o abre; `raw`: como o agente o escreveu, para baixar.
    pub(crate) fn duel_html(&self, run_id: &str, page_id: &str, raw: bool) -> Result<String, ServiceError> {
        let dir = self.duel_page_dir(run_id, page_id)?;
        if raw { written_in(&dir) } else { html_in(&dir) }
    }
}

pub(crate) fn html_in(dir: &Path) -> Result<String, ServiceError> {
    written_in(dir).map(|html| page::served(&html))
}

fn written_in(dir: &Path) -> Result<String, ServiceError> {
    match std::fs::read_to_string(dir.join(PAGE_FILE)) {
        Ok(html) => Ok(html),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(ServiceError::Missing("a página não está mais no disco".to_owned())),
        Err(error) => Err(ServiceError::Io(format!("a página não se lê: {error}"))),
    }
}

/// Duelos escritos direto no disco, sem agente nenhum.
#[cfg(test)]
pub(crate) mod fixture {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::runner::Timing;

    pub(crate) fn agent(id: &str, name: &str, model: &str, effort: &str) -> Value {
        json!({"id": id, "name": name, "harness": "claude", "model": model, "effort": effort, "account": "/contas/segredo", "engine": null})
    }

    /// Todo valor que diz quem é o agente leva `segredo`, para o teste da cegueira o procurar na saída.
    pub(crate) fn secret_agents() -> [Value; 4] {
        [1, 2, 3, 4].map(|n| agent(&format!("segredo-id-{n}"), &format!("Segredo Nome {n}"), &format!("segredo-modelo-{n}"), "high"))
    }

    pub(crate) struct Disk(tempfile::TempDir);

    impl Disk {
        pub(crate) fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        pub(crate) fn root(&self) -> PathBuf {
            self.0.path().join("bench")
        }

        /// Um servidor novo na mesma pasta.
        pub(crate) fn service(&self) -> Arc<Service> {
            Arc::new(Service::build(self.root(), Some(self.0.path().join("work")), Timing::REAL, false, Some(self.0.path().join("pricing")), Duration::from_secs(3)))
        }

        /// `failed`: execução, status e motivo das que não entregaram página.
        pub(crate) fn duel(&self, run_id: &str, created_ts: f64, state: &str, asks: &[&str], agents: &[Value], failed: &[(&str, &str, Option<&str>)]) {
            let dir = view::run_dir(&self.root(), run_id);
            std::fs::create_dir_all(&dir).unwrap();
            let listed: Vec<Value> = asks.iter().map(|ask| json!({"id": ask, "title": format!("Título de {ask}"), "brief": "", "prompt": "O pedido."})).collect();
            let run = json!({"run_id": run_id, "created_ts": created_ts, "suite": {"path": dir}, "cases": asks, "competitors": agents, "env": "clean", "repeat": 1, "kind": "duel", "duel": {"asks": listed}});
            std::fs::write(dir.join("run.json"), run.to_string()).unwrap();
            std::fs::write(dir.join("service.json"), json!({"state": state}).to_string()).unwrap();
            for ask in asks {
                for (at, agent) in agents.iter().enumerate() {
                    let exec_id = format!("{ask}__{}", agent["id"].as_str().unwrap());
                    let exec = dir.join("exec").join(&exec_id);
                    std::fs::create_dir_all(&exec).unwrap();
                    let mut record = json!({
                        "case": ask, "competitor": agent, "status": "ok", "invalid_reason": null, "session": format!("bench-segredo-{at}"),
                        "time": {"agent_s": 100 + at}, "cost": {"usd": 0.5}, "leak_scan": "ok",
                    });
                    if let Some((_, status, reason)) = failed.iter().find(|failed| failed.0 == exec_id) {
                        (record["status"], record["invalid_reason"]) = (json!(status), json!(reason));
                    } else {
                        record["artifact"] = json!({"kind": "page", "file": PAGE_FILE, "bytes": 20});
                        std::fs::write(exec.join(PAGE_FILE), format!("<!doctype html><p>{ask} {at}</p>")).unwrap();
                    }
                    std::fs::write(exec.join("record.json"), record.to_string()).unwrap();
                }
            }
        }

        /// Vota em tudo que falta; `choose` recebe as execuções dos lados A e B.
        pub(crate) fn vote_all(&self, service: &Service, run_id: &str, choose: impl Fn(&str, &str) -> Choice) {
            service.duel(run_id).unwrap();
            let ballot = load(&self.root(), run_id).unwrap().unwrap().ballots.pop().unwrap();
            for pair in &ballot.matches {
                service.duel_vote(run_id, &pair.id, choose(ballot.exec_of(&pair.a).unwrap(), ballot.exec_of(&pair.b).unwrap())).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::fixture::{Disk, secret_agents};
    use super::*;

    fn refused(result: Result<Value, ServiceError>) -> (Refusal, Value) {
        match result {
            Err(ServiceError::Duel { refusal, duel }) => (refusal, duel),
            other => panic!("era para recusar: {other:?}"),
        }
    }

    fn assert_blind(place: &str, out: &str) {
        assert!(!out.to_lowercase().contains("segredo"), "{place} diz de quem é: {out}");
    }

    /// Nada do que sai antes da revelação liga uma página a um agente; a que falhou só se conta.
    #[test]
    fn nothing_names_an_agent_before_the_reveal() {
        let disk = Disk::new();
        let failed = [("duel-sales__segredo-id-2", "page_error", Some("page_missing")), ("duel-pricing__segredo-id-3", "agent_error", None), ("duel-pricing__segredo-id-4", "novo_status", None)];
        for state in ["running", "stopped", "interrupted"] {
            disk.duel(state, 1.0, state, &["duel-sales"], &secret_agents(), &[]);
        }
        disk.duel("r1", 2.0, "done", &["duel-sales", "duel-pricing"], &secret_agents(), &failed);
        let service = disk.service();
        for state in ["running", "stopped", "interrupted"] {
            let duel = service.duel(state).unwrap();
            assert_eq!((&duel["stage"], &duel["phase"], &duel["asks"], &duel["matches"], &duel["results"]), (&json!("creating"), &json!(state), &json!([]), &json!([]), &Value::Null));
            assert_blind(state, &duel.to_string());
            assert_eq!(refused(service.duel_reveal(state)), (Refusal::NotReady, Value::Null));
        }

        let voting = service.duel("r1").unwrap();
        assert_eq!((&voting["stage"], &voting["voted"], &voting["total"], &voting["revision"], &voting["again"]), (&json!("voting"), &json!(0), &json!(3 + 1), &json!(1), &json!(false)));
        assert_eq!((&voting["asks"][0]["failed"], &voting["asks"][1]["failed"]), (&json!(1), &json!(2)));
        let pages = |ask: &Value| ask["pages"].as_array().unwrap().iter().map(|page| page.as_str().unwrap().to_owned()).collect::<Vec<_>>();
        let (sales, pricing) = (pages(&voting["asks"][0]), pages(&voting["asks"][1]));
        assert_eq!((sales.len(), pricing.len(), sales.is_sorted()), (3, 2, true));
        for pair in voting["matches"].as_array().unwrap() {
            let own = if pair["ask"] == "duel-sales" { &sales } else { &pricing };
            assert!(own.iter().any(|page| pair["a"] == **page) && own.iter().any(|page| pair["b"] == **page), "só página que vale entra em par: {pair}");
        }
        assert_blind("voting", &voting.to_string());
        let first = voting["matches"][0]["id"].as_str().unwrap();
        service.duel_vote("r1", first, Choice::A).unwrap();
        let (refusal, duel) = refused(service.duel_vote("r1", first, Choice::B));
        assert_eq!((refusal, &duel["matches"][0]["vote"]), (Refusal::VoteConflict, &json!("a")), "a recusa traz o que o outro aparelho votou");
        assert_blind("conflito", &duel.to_string());
        // Dois aparelhos: o voto do terceiro par chegou antes do que o primeiro ganhou de volta.
        let third = voting["matches"][2]["id"].as_str().unwrap();
        service.duel_undo("r1", first).unwrap();
        service.duel_vote("r1", third, Choice::A).unwrap();
        assert_eq!(service.duel_vote("r1", first, Choice::A).unwrap()["last_vote"], *first, "vale a ordem dos votos, e não a dos pares");
        service.duel_undo("r1", first).unwrap();
        assert_eq!(service.duel_undo("r1", third).unwrap()["last_vote"], Value::Null);

        disk.vote_all(&service, "r1", |_, _| Choice::Tie);
        let counted = service.duel("r1").unwrap();
        assert_eq!((&counted["stage"], &counted["results"]), (&json!("counted"), &Value::Null));
        assert_blind("counted", &counted.to_string());
        assert_blind("overview.duels", &service.overview()["duels"].to_string());
        assert_blind("página", &service.duel_html("r1", &sales[0], false).unwrap());
        // O detalhe da rodada pode dizer quem compete, mas não a página nem a sessão.
        let run = service.run("r1").unwrap().to_string();
        assert!(!run.contains("bench-segredo") && sales.iter().chain(&pricing).all(|page| !run.contains(page.as_str())), "{run}");
        assert!(matches!(service.duel("r-nada"), Err(ServiceError::NotFound)));
        assert!(matches!(service.duel_html("r1", "pg-nada", false), Err(ServiceError::Missing(_))));
    }

    #[test]
    fn the_reveal_says_who_made_each_page_and_what_it_cost() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales", "duel-pricing"], &secret_agents(), &[("duel-sales__segredo-id-2", "page_error", Some("page_missing"))]);
        let service = disk.service();
        assert_eq!(refused(service.duel_reveal("r1")).0, Refusal::VotesMissing(9));
        // O 1 ganha de todos, o 2 perde para todos e os outros empatam.
        disk.vote_all(&service, "r1", |a, b| {
            if a.ends_with("-1") || b.ends_with("-2") {
                Choice::A
            } else if b.ends_with("-1") || a.ends_with("-2") {
                Choice::B
            } else {
                Choice::Tie
            }
        });
        let duel = service.duel_reveal("r1").unwrap();
        assert_eq!((&duel["stage"], &service.duel_reveal("r1").unwrap()), (&json!("revealed"), &duel), "revelar de novo não muda nada");
        let results = duel["results"].as_array().unwrap();
        let rows: Vec<Value> = results.iter().map(|row| json!([row["competitor"]["id"], row["position"], row["wins"], row["ties"], row["losses"], row["points"]])).collect();
        assert_eq!(rows, [json!(["segredo-id-1", 1, 5, 0, 0, 5.0]), json!(["segredo-id-3", 2, 1, 2, 2, 2.0]), json!(["segredo-id-4", 2, 1, 2, 2, 2.0]), json!(["segredo-id-2", 4, 0, 0, 3, 0.0])]);
        let last = &results[3];
        assert_eq!((&last["failed"], &last["agent_s"], &last["usd"], &last["usd_partial"]), (&json!([{"ask": "duel-sales", "reason": "page_missing"}]), &json!(202), &json!(1.0), &json!(false)));
        assert_eq!((&last["pages"][0]["ask"], &last["thumb"]), (&json!("duel-pricing"), &last["pages"][0]["page"]), "a miniatura é a primeira página que ele entregou");
        assert_eq!(results[0]["thumb"], results[0]["pages"][0]["page"]);
        assert_eq!((&results[0]["pages"][0]["ask"], &results[0]["competitor"]["name"]), (&json!("duel-sales"), &json!("Segredo Nome 1")));
    }

    /// Quem saiu leva as páginas que já tinha feito, e com um agente só não há o que votar.
    #[test]
    fn who_was_dropped_leaves_the_vote() {
        let disk = Disk::new();
        for (run_id, dropped, total) in [("r3", &["segredo-id-1"][..], 3), ("r1", &["segredo-id-1", "segredo-id-2", "segredo-id-3"][..], 0)] {
            disk.duel(run_id, 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
            std::fs::write(view::run_dir(&disk.root(), run_id).join("service.json"), json!({"state": "done", "dropped": dropped}).to_string()).unwrap();
            let duel = disk.service().duel(run_id).unwrap();
            assert_eq!((&duel["total"], &duel["asks"][0]["failed"]), (&json!(total), &json!(0)), "{run_id}");
            assert_eq!(duel["stage"], if total == 0 { "counted" } else { "voting" });
        }
        let service = disk.service();
        let results = service.duel_reveal("r1").unwrap()["results"].clone();
        assert_eq!((results.as_array().unwrap().len(), &results[0]["competitor"]["id"]), (1, &json!("segredo-id-4")));
    }

    #[test]
    fn two_devices_voting_at_once_leave_one_vote() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let barrier = Barrier::new(2);
        // As duas também disputam a primeira leitura: só uma cédula pode nascer.
        let vote = |choice: Choice| {
            barrier.wait();
            let id = service.duel("r1").unwrap()["matches"][0]["id"].as_str().unwrap().to_owned();
            service.duel_vote("r1", &id, choice)
        };
        let (a, b) = std::thread::scope(|scope| {
            let (a, b) = (scope.spawn(|| vote(Choice::A)), scope.spawn(|| vote(Choice::B)));
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!([&a, &b].iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(refused(if a.is_ok() { b } else { a }).0, Refusal::VoteConflict);
        let saved = load(&disk.root(), "r1").unwrap().unwrap();
        assert_eq!((saved.ballots.len(), saved.ballots[0].votes.len(), saved.revision), (1, 1, 2));
    }

    /// "Votar de novo" sorteia outra cédula e guarda a de antes; o ranking só troca quando a nova é revelada.
    #[test]
    fn voting_again_keeps_the_old_ballot_and_the_ranking_until_the_next_reveal() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let leader = || super::super::ranking::ranking(&disk.root())["rows"][0]["model"].clone();
        let favor = |side: &'static str| move |a: &str, b: &str| if a.ends_with(side) { Choice::A } else if b.ends_with(side) { Choice::B } else { Choice::Tie };
        disk.vote_all(&service, "r1", favor("-1"));
        let counted = service.duel("r1").unwrap()["revision"].as_u64().unwrap();
        assert_eq!(refused(service.duel_restart("r1", counted)).0, Refusal::NotRevealed);
        let revealed = service.duel_reveal("r1").unwrap();
        assert_eq!(leader(), "segredo-modelo-1");

        // Outro servidor na mesma pasta lê a mesma votação.
        let service = disk.service();
        assert_eq!(service.duel("r1").unwrap(), revealed);
        let revision = revealed["revision"].as_u64().unwrap();
        let before = load(&disk.root(), "r1").unwrap().unwrap();
        let again = service.duel_restart("r1", revision).unwrap();
        assert_eq!((&revealed["again"], &again["again"]), (&json!(false), &json!(true)));
        assert_eq!((&again["stage"], &again["voted"], &again["results"], again["revision"].as_u64()), (&json!("voting"), &json!(0), &Value::Null, Some(revision + 1)));
        assert_eq!(refused(service.duel_restart("r1", revision)).0, Refusal::Stale, "o segundo toque não abre outra");
        let after = load(&disk.root(), "r1").unwrap().unwrap();
        assert_eq!((after.ballots.len(), &after.ballots[0]), (2, &before.ballots[0]));
        assert_ne!(again["asks"][0]["pages"], revealed["asks"][0]["pages"], "ids novos");
        disk.vote_all(&service, "r1", favor("-2"));
        assert_eq!(leader(), "segredo-modelo-1");
        service.duel_reveal("r1").unwrap();
        assert_eq!(leader(), "segredo-modelo-2");
    }

    /// A lista conta os duelos possíveis sem abrir a votação, e cada gravação chega ao outro aparelho pelo evento.
    #[tokio::test]
    async fn the_list_does_not_draw_and_each_write_reaches_the_other_device() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales", "duel-pricing"], &secret_agents(), &[("duel-sales__segredo-id-1", "page_error", Some("page_missing"))]);
        let service = disk.service();
        let wanted = |stage: &str, voted: u64| {
            json!([{"run_id": "r1", "created_ts": 1.0, "phase": "done", "stage": stage, "asks": ["Título de duel-sales", "Título de duel-pricing"], "agents": 4, "pages_done": 8, "pages_total": 8, "voted": voted, "total": 9}])
        };
        let overview = service.overview();
        assert_eq!((&overview["duels"], &overview["runs"]), (&wanted("voting", 0), &json!([])));
        assert_eq!(load(&disk.root(), "r1"), Ok(None), "ler a lista não sorteia");

        let mut feed = service.subscribe();
        feed.borrow_and_update();
        let duel = service.duel("r1").unwrap();
        assert!(feed.has_changed().unwrap());
        assert_eq!(feed.borrow_and_update().event["duel"], json!({"run_id": "r1", "revision": 1}));
        assert_eq!(service.duel("r1").unwrap(), duel);
        assert!(!feed.has_changed().unwrap(), "ler de novo não grava");
        service.duel_vote("r1", duel["matches"][0]["id"].as_str().unwrap(), Choice::Tie).unwrap();
        assert_eq!(service.overview()["duels"], wanted("voting", 1));
        service.boot().await;
        assert_eq!(feed.borrow_and_update().event["duel"], json!({"run_id": "r1", "revision": 2}), "o andamento publicado depois não apaga o aviso");
    }

    #[test]
    fn an_unreadable_vote_file_is_an_error_and_is_not_drawn_over() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let path = view::run_dir(&disk.root(), "r1").join(FILE);
        std::fs::write(&path, "{").unwrap();
        assert!(matches!(disk.service().duel("r1"), Err(ServiceError::Io(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    }
}
