//! O pedido livre: a pessoa pede o que quiser, cada agente responde uma vez e ela escolhe a preferida entre todas as
//! respostas. É um duelo de um pedido só: a fila, a pausa e a retomada são as dele.
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::asks::{self, Free, PROJECT, Project};
use super::ballot::{self, Ballot, Favorite, Refusal};
use super::page::{self, REPLY_FILE};
use super::start;
use super::store::{self, CREATING, INVALID, Votes};
use crate::cli::canonical;
use crate::copy;
use crate::record::{self, Kind, now_ts};
use crate::runner::CHAT_FILE;
use crate::service::{Phase, Service, ServiceError};
use crate::start::{NewRun, Selection};
use crate::view::{Loaded, Planned};

const AGENTS: std::ops::RangeInclusive<usize> = 2..=6;
const FILES_MAX: usize = 10;
/// Em bytes, o que qualquer sistema de arquivos aceita com folga.
const FILE_NAME_MAX: usize = 120;

/// Abre pelo nome um arquivo que a pessoa enviou ao servidor.
pub type Uploads = Box<dyn Fn(&str) -> std::io::Result<File> + Send + Sync>;

/// Corpo do `POST /api/bench/requests`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FreeRequest {
    pub request_id: String,
    pub competitors: Vec<String>,
    pub text: String,
    #[serde(default)]
    pub project: Option<PathBuf>,
    #[serde(default)]
    pub files: Vec<Attached>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Attached {
    /// O nome que o envio devolveu.
    pub file: String,
    /// O nome que a pessoa deu.
    pub name: String,
}

/// Como está a resposta de um agente.
enum Entry {
    Queue,
    Working { since_ts: f64, step: &'static str },
    Done { kind: &'static str, text: Option<String> },
    Failed(&'static str),
}

fn entry(root: &Path, loaded: &Loaded, work: &Path, exec: &Planned) -> Entry {
    let dir = store::exec_dir(root, &loaded.summary.run_id, &exec.id);
    let over = loaded.summary.state == Phase::Done;
    // Registrada com a resposta só na cópia: ela ainda pode chegar até o fim da rodada.
    if over || (loaded.records.contains_key(&exec.id) && !page::waits(&dir)) {
        if let Some(reason) = store::failure(root, loaded, &exec.id) {
            return Entry::Failed(reason);
        }
        if loaded.records.get(&exec.id).and_then(|record| record.artifact.as_deref()) != Some(REPLY_FILE) {
            return Entry::Done { kind: "page", text: None };
        }
        // Antes do fim, o texto não sai: não vale ler o arquivo a cada releitura da tela.
        if !over {
            return Entry::Done { kind: "text", text: None };
        }
        return match std::fs::read_to_string(dir.join(REPLY_FILE)) {
            Ok(text) => Entry::Done { kind: "text", text: Some(text) },
            Err(error) => {
                eprintln!("hangar-server bench: {}: a resposta não se lê: {error}", exec.id);
                Entry::Failed(INVALID)
            }
        };
    }
    match loaded.events.get(&exec.id).and_then(|events| events.since_ts).filter(|_| loaded.summary.state.is_active()) {
        Some(since_ts) => {
            // Sem ler a página, que pode ter megabytes: é só o passo do andamento, relido a cada poucos segundos.
            let page = std::fs::symlink_metadata(work.join(&exec.id).join("agent").join(page::ANSWER)).is_ok_and(|file| file.is_file() && file.len() > 0);
            Entry::Working { since_ts, step: if page { "page" } else { "answer" } }
        }
        None => Entry::Queue,
    }
}

/// O pedido como a tela o lê, com as respostas de quem ficou nele.
struct Board<'a> {
    loaded: &'a Loaded,
    entries: Vec<(&'a Planned, Entry)>,
}

impl<'a> Board<'a> {
    fn new(root: &Path, loaded: &'a Loaded) -> Result<Self, ServiceError> {
        let summary = &loaded.summary;
        let work = record::paths_of(root, &summary.run_id, &loaded.run).map_err(ServiceError::Io)?.run_work_dir();
        let staying = loaded.planned.iter().filter(|exec| !summary.dropped.contains(&exec.competitor));
        Ok(Self { loaded, entries: staying.map(|exec| (exec, entry(root, loaded, &work, exec))).collect() })
    }

    fn draw(&self, seed: &str) -> Ballot {
        ballot::lineup(self.entries.iter().map(|(exec, _)| exec.id.clone()).collect(), seed)
    }

    /// Os ids das respostas que dá para escolher.
    fn valid(&self, ballot: &Ballot) -> Vec<String> {
        let delivered = |exec_id: &str| self.entries.iter().any(|(exec, entry)| exec.id == exec_id && matches!(entry, Entry::Done { .. }));
        ballot.pages.iter().filter(|page| delivered(&page.exec_id)).map(|page| page.id.clone()).collect()
    }

    fn body(&self, service: &Service, votes: &Votes) -> Result<Value, ServiceError> {
        let (summary, run) = (&self.loaded.summary, &self.loaded.run);
        let ask = store::asks_of(run)?.into_iter().next().ok_or(ServiceError::NotFound)?;
        let free = ask.request.unwrap_or_default();
        let ballot = votes.ballots.last().ok_or(ServiceError::NotFound)?;
        let (creating, revealed) = (summary.state != Phase::Done, ballot.revealed_ts.is_some());
        let pricing = service.pricing();
        let answers: Vec<Value> = ballot
            .pages
            .iter()
            .filter_map(|page| self.entries.iter().find(|(exec, _)| exec.id == page.exec_id).map(|(exec, entry)| (page, exec, entry)))
            .map(|(page, exec, entry)| {
                let mut answer = json!({
                    "id": page.id, "state": "queue", "step": null, "since_ts": null, "agent_s": null, "kind": null, "text": null,
                    "reason": null, "competitor": null, "usd": null, "usd_partial": false,
                });
                match entry {
                    Entry::Queue => {}
                    Entry::Working { since_ts, step } => {
                        (answer["state"], answer["step"], answer["since_ts"]) = (json!("working"), json!(step), json!(since_ts));
                    }
                    Entry::Done { kind, text } => {
                        answer["state"] = json!("done");
                        if !creating {
                            (answer["kind"], answer["text"]) = (json!(kind), json!(text));
                        }
                    }
                    Entry::Failed(reason) => {
                        answer["state"] = json!("failed");
                        if revealed {
                            answer["reason"] = json!(reason);
                        }
                    }
                }
                // Entre o fim e a escolha, o tempo ajudaria a adivinhar de quem é.
                if creating || revealed {
                    answer["agent_s"] = json!(self.loaded.records.get(&exec.id).and_then(|record| record.agent_s));
                }
                if revealed {
                    let competitor = run["competitors"].as_array().into_iter().flatten().find(|competitor| competitor["id"] == exec.competitor);
                    let (usd, partial) = store::spent(self.loaded, &pricing, |id| id == exec.id);
                    answer["competitor"] = competitor.map_or(Value::Null, store::unveiled);
                    (answer["usd"], answer["usd_partial"]) = (json!(usd), json!(partial));
                }
                answer
            })
            .collect();
        Ok(json!({
            "run_id": summary.run_id, "phase": summary.state, "stage": stage(summary.state, Some(ballot)), "revision": votes.revision,
            "again": votes.ballots.len() > 1, "prompt": ask.prompt, "project": free.project.map(|project| project.name), "files": free.files,
            "pick": ballot.pick.as_ref().map(|pick| picked(&pick.favorite)), "answers": answers,
        }))
    }
}

/// `creating`, `choosing` ou `revealed` do contrato.
fn stage(state: Phase, ballot: Option<&Ballot>) -> &'static str {
    match ballot.and_then(|ballot| ballot.revealed_ts) {
        _ if state != Phase::Done => CREATING,
        Some(_) => "revealed",
        None => "choosing",
    }
}

fn picked(favorite: &Favorite) -> Value {
    match favorite {
        Favorite::Answer { answer } => json!({"choice": "answer", "answer": answer}),
        Favorite::Tie => json!({"choice": "tie", "answer": null}),
        Favorite::None => json!({"choice": "none", "answer": null}),
    }
}

/// Uma linha de `overview.requests`. Ler a lista não sorteia cédula.
pub(crate) fn brief(root: &Path, loaded: &Loaded) -> Value {
    let summary = &loaded.summary;
    let votes = store::load(root, &summary.run_id).unwrap_or_else(|error| {
        // Abrir o pedido mostra o erro; a lista dos outros continua.
        eprintln!("hangar-server bench: {error}");
        None
    });
    let ballot = votes.as_ref().and_then(|votes| votes.ballots.last());
    let winner = |answer: &str| {
        let exec_id = ballot?.exec_of(answer)?;
        let exec = loaded.planned.iter().find(|exec| exec.id == exec_id)?;
        summary.competitors.iter().find(|competitor| competitor.id == exec.competitor)
    };
    let pick = ballot.and_then(|ballot| ballot.pick.as_ref()).map(|pick| {
        let found = if let Favorite::Answer { answer } = &pick.favorite { winner(answer) } else { None };
        json!({"choice": picked(&pick.favorite)["choice"], "name": found.map(|found| &found.name), "harness": found.and_then(|found| found.harness.as_ref())})
    });
    // A que falhou também tem registro, mas não é resposta pronta.
    let delivered = loaded.planned.iter().filter(|exec| !summary.dropped.contains(&exec.competitor) && store::failure(root, loaded, &exec.id).is_none()).count();
    json!({
        "run_id": summary.run_id, "created_ts": summary.created_ts, "phase": summary.state, "stage": stage(summary.state, ballot),
        "title": loaded.run["duel"]["asks"][0]["title"], "agents": summary.competitors.iter().filter(|competitor| !summary.dropped.contains(&competitor.id)).count(),
        "answers_done": delivered, "picked": pick,
    })
}

/// A pasta do repositório escolhido e o último commit dele: a cópia parte do que está gravado.
async fn project_at(path: &Path) -> Result<(PathBuf, Project), ServiceError> {
    let refused = |why: &dyn std::fmt::Display| ServiceError::Invalid(format!("a pasta escolhida não é um projeto git com ao menos um commit: {why}"));
    if !path.is_absolute() {
        return Err(refused(&"o caminho precisa ser completo"));
    }
    let line = |out: Vec<u8>| String::from_utf8_lossy(&out).trim_end_matches(['\r', '\n']).to_owned();
    let top = copy::git(path, ["rev-parse", "--show-toplevel"]).await.map(line).map_err(|error| refused(&error))?;
    let top = canonical(Path::new(&top)).map_err(|error| refused(&error))?;
    let commit = copy::git(&top, ["rev-parse", "--verify", "HEAD^{commit}"]).await.map(line).map_err(|error| refused(&error))?;
    let name = top.file_name().map_or_else(|| top.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned());
    Ok((top, Project { name, commit }))
}

/// Nome que o Windows reserva a um dispositivo, com qualquer extensão.
fn windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// Os nomes que os arquivos ganham na rodada: o da pessoa, sem o que algum sistema recusa e sem repetir. O nome do envio
/// já serve, porque o servidor o abriu.
fn kept_names(files: &[Attached]) -> Vec<String> {
    let mut names: Vec<String> = Vec::with_capacity(files.len());
    for attached in files {
        let last = attached.name.rsplit(['/', '\\']).next().unwrap_or_default();
        let clean: String = last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '-' } else { c }).collect();
        let clean = clean.trim().trim_end_matches(['.', ' ']);
        let wanted = if clean.is_empty() || clean.len() > FILE_NAME_MAX || windows_device(clean) { attached.file.as_str() } else { clean };
        let taken = |name: &str| names.iter().any(|other| other.to_lowercase() == name.to_lowercase());
        let name = std::iter::once(wanted.to_owned()).chain((2..).map(|n| format!("{n}-{wanted}"))).find(|name| !taken(name));
        names.extend(name);
    }
    names
}

fn select(service: &Service, request: &FreeRequest, project: Option<(PathBuf, Project)>) -> Result<start::Planned, ServiceError> {
    start::check_agents(&request.request_id, &request.competitors, AGENTS)?;
    if request.files.len() > FILES_MAX {
        return Err(ServiceError::Invalid(format!("mande até {FILES_MAX} arquivos")));
    }
    let mut opened = Vec::with_capacity(request.files.len());
    for attached in &request.files {
        let file = service.upload(&attached.file)?.map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput => {
                ServiceError::Invalid(format!("o arquivo {:?} não está mais no servidor; mande de novo", attached.name))
            }
            _ => ServiceError::Io(format!("o arquivo {:?} não se abriu: {error}", attached.name)),
        })?;
        opened.push(Arc::new(file));
    }
    let names = kept_names(&request.files);
    let (repos, project) = project.map(|(path, project)| ((PROJECT.to_owned(), path), project)).unzip();
    let ask = asks::free(&request.text, Free { project, files: names.clone() }).map_err(ServiceError::Invalid)?;
    let (run, selection, estimate): (NewRun, Selection, _) = start::plan(&service.root, &request.competitors, vec![ask])?;
    let selection = Selection { repos: repos.into_iter().collect(), files: names.into_iter().zip(opened).collect(), ..selection };
    Ok((run, selection, estimate))
}

impl Service {
    /// Começa o pedido e volta já, com o id da rodada; com outra rodando, de qualquer tipo, `Active`.
    pub(crate) async fn start_request(self: &Arc<Self>, request: FreeRequest) -> Result<String, ServiceError> {
        // Numa tarefa solta, pelo mesmo motivo do `start`.
        let me = self.clone();
        tokio::spawn(async move {
            let project = match &request.project {
                Some(path) => Some(project_at(path).await?),
                None => None,
            };
            me.reserve(request.request_id.clone(), Some(Kind::Request), move |me| select(me, &request, project)).await
        })
        .await
        .map_err(|error| ServiceError::Io(error.to_string()))?
    }

    /// `GET requests/{run_id}`. A primeira leitura com tudo pronto sorteia as letras da escolha. As da criação são outras e
    /// não se gravam: o aviso de um agente pausado tem o nome dele, e a única letra parada seria a dele.
    pub(crate) fn request(&self, run_id: &str) -> Result<Value, ServiceError> {
        let loaded = self.load_kind(run_id, Kind::Request)?;
        if loaded.summary.state == Phase::Done {
            return self.on_request(&loaded, |_, _, _| Ok(false));
        }
        let board = Board::new(&self.root, &loaded)?;
        board.body(self, &Votes::new(vec![board.draw(run_id)]))
    }

    pub(crate) fn request_pick(&self, run_id: &str, favorite: Favorite) -> Result<Value, ServiceError> {
        self.on_request(&self.load_done(run_id, Kind::Request)?, |board, votes, _| {
            let ballot = votes.ballots.last_mut().ok_or(Refusal::Unknown)?;
            let valid = board.valid(ballot);
            ballot.choose(favorite, &valid, now_ts())
        })
    }

    /// Escolher de novo, com letras novas.
    pub(crate) fn request_restart(&self, run_id: &str, revision: u64) -> Result<Value, ServiceError> {
        self.on_request(&self.load_done(run_id, Kind::Request)?, |_, votes, draw| store::restart(votes, draw, revision))
    }

    fn on_request(&self, loaded: &Loaded, change: impl FnOnce(&Board<'_>, &mut Votes, &dyn Fn() -> Ballot) -> Result<bool, Refusal>) -> Result<Value, ServiceError> {
        let board = Board::new(&self.root, loaded)?;
        self.revise(&loaded.summary.run_id, &|| board.draw(&hangar_core::ids::random_hex(16)), |votes, draw| change(&board, votes, draw), |votes| board.body(self, votes))
    }

    /// `GET requests/{run_id}/answers/{answer}/chat`: a conversa de quem respondeu, que diz quem ele é.
    pub(crate) fn request_chat(&self, run_id: &str, answer: &str) -> Result<Value, ServiceError> {
        if self.kind_of(run_id)? != Kind::Request {
            return Err(ServiceError::NotFound);
        }
        let votes = store::load(&self.root, run_id).map_err(ServiceError::Io)?;
        let Some(ballot) = votes.as_ref().and_then(|votes| votes.ballots.last()).filter(|ballot| ballot.revealed_ts.is_some()) else {
            return Err(ServiceError::DuelBlind);
        };
        let exec_id = ballot.exec_of(answer).ok_or_else(|| ServiceError::Missing("resposta desconhecida neste pedido".to_owned()))?;
        let path = store::exec_dir(&self.root, run_id, exec_id).join(CHAT_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            // Quem falhou antes de conversar não deixou conversa, e a tela diz isso.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"events": []})),
            Err(error) => return Err(ServiceError::Io(format!("{}: {error}", path.display()))),
        };
        let events: Value = serde_json::from_str(&text).map_err(|error| ServiceError::Io(format!("{}: {error}", path.display())))?;
        Ok(json!({"events": events}))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use super::*;
    use crate::duel::ranking;
    use crate::duel::start::tests::{Bed, bed, finished};
    use crate::service::Feed;
    use crate::view;

    const LIMIT: Duration = Duration::from_secs(60);

    fn free(request_id: &str, competitors: &[&str]) -> FreeRequest {
        FreeRequest {
            request_id: request_id.into(),
            competitors: competitors.iter().map(|id| (*id).to_owned()).collect(),
            text: "Escreva um convite\npara a festa".into(),
            project: None,
            files: Vec::new(),
        }
    }

    fn attached(file: &str, name: &str) -> Attached {
        Attached { file: file.into(), name: name.into() }
    }

    fn by_state<'a>(body: &'a Value, state: &str) -> Vec<&'a Value> {
        body["answers"].as_array().unwrap().iter().filter(|answer| answer["state"] == state).collect()
    }

    fn id(answer: &Value) -> String {
        answer["id"].as_str().unwrap().to_owned()
    }

    fn refusal(result: Result<Value, ServiceError>) -> Refusal {
        let Err(ServiceError::Duel { refusal, .. }) = result else { panic!("esperava uma recusa: {result:?}") };
        refusal
    }

    /// Página, texto e nenhuma resposta: até a escolha nada diz de quem é cada uma, e a escolha conta no ranking.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_pick_says_who_made_each_answer_and_it_counts_in_the_ranking() {
        let bed = bed(["answer_page", "cites", "mute", "page_dead"]);
        let service = bed.service();
        let run_id = service.start_request(free("r", &["a", "b", "c", "d"])).await.unwrap();
        assert_eq!(service.start_request(free("r", &["a", "b", "c", "d"])).await, Ok(run_id.clone()), "o mesmo pedido não começa outra rodada");
        let end = finished(&service, &run_id, Phase::Done).await;
        assert_eq!((end.kind, end.headline), (Some(Kind::Request), None));
        assert!(bed.no_copies(&run_id));

        let choosing = service.request(&run_id).unwrap();
        assert_eq!((&choosing["stage"], &choosing["prompt"], &choosing["pick"]), (&json!("choosing"), &json!("Escreva um convite\npara a festa"), &Value::Null));
        let shown = choosing.to_string();
        assert!(!shown.contains("Agente") && !shown.contains("duel-own__") && !shown.contains("agent_error") && !shown.contains("answer_missing"), "{shown}");
        let (done, failed) = (by_state(&choosing, "done"), by_state(&choosing, "failed"));
        assert_eq!((done.len(), failed.len()), (2, 2));
        assert!(done.iter().chain(&failed).all(|answer| answer["agent_s"].is_null()));
        let text = done.iter().find(|answer| answer["kind"] == "text").unwrap();
        assert_eq!(text["text"], "Veja nota.txt", "sem o caminho da cópia");
        let page = done.iter().find(|answer| answer["kind"] == "page").unwrap();
        assert!(service.duel_html(&run_id, &id(page), true).unwrap().starts_with("<!doctype html><title>resposta"));
        assert_eq!(service.request_chat(&run_id, &id(text)), Err(ServiceError::DuelBlind));
        assert_eq!(service.duel(&run_id), Err(ServiceError::NotFound), "não é um duelo de layout");

        let favorite = Favorite::Answer { answer: id(text) };
        assert_eq!(refusal(service.request_pick(&run_id, Favorite::Answer { answer: id(failed[0]) })), Refusal::Unknown);
        let revealed = service.request_pick(&run_id, favorite.clone()).unwrap();
        assert_eq!((&revealed["stage"], &revealed["pick"]), (&json!("revealed"), &json!({"choice": "answer", "answer": id(text)})));
        assert_eq!(service.request_pick(&run_id, favorite).unwrap(), revealed);
        assert_eq!(refusal(service.request_pick(&run_id, Favorite::Tie)), Refusal::VoteConflict);
        let who: BTreeSet<(String, String)> = revealed["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|answer| (answer["competitor"]["id"].as_str().unwrap().to_owned(), answer["reason"].as_str().unwrap_or_default().to_owned()))
            .collect();
        let wanted = [("a", ""), ("b", ""), ("c", "answer_missing"), ("d", "agent_error")];
        assert_eq!(who, wanted.map(|(who, why)| (who.to_owned(), why.to_owned())).into_iter().collect());
        assert_eq!(service.request_chat(&run_id, &id(text)).unwrap()["events"][0]["kind"], "assistant_msg");
        std::fs::remove_file(store::exec_dir(&bed.root(), &run_id, "duel-own__b").join(CHAT_FILE)).unwrap();
        assert_eq!(service.request_chat(&run_id, &id(text)), Ok(json!({"events": []})), "sem conversa guardada, o pedido continua existindo");

        let overview = service.overview();
        assert_eq!((&overview["duels"], &overview["runs"]), (&json!([]), &json!([])));
        let line = &overview["requests"][0];
        assert_eq!((&line["title"], &line["agents"], &line["answers_done"]), (&json!("Escreva um convite"), &json!(4), &json!(2)));
        assert_eq!(line["picked"], json!({"choice": "answer", "name": "Agente b", "harness": "claude"}));
        let board = ranking::ranking(&bed.root());
        assert_eq!((&board["votes"], &board["rows"][0]["name"], &board["rows"][0]["pct"]), (&json!(1), &json!("Agente b"), &json!(100)));

        let again = service.request_restart(&run_id, revealed["revision"].as_u64().unwrap()).unwrap();
        assert_eq!((&again["stage"], &again["again"], &again["pick"]), (&json!("choosing"), &json!(true), &Value::Null));
        assert!(again["answers"].as_array().unwrap().iter().all(|answer| !shown.contains(&id(answer))), "letras novas");
        assert_eq!(ranking::ranking(&bed.root())["votes"], 1, "a escolha de antes vale até a nova");
    }

    /// Durante a criação cada letra mostra o andamento dela, e as letras da escolha são outras.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_progress_shows_each_letter_without_saying_whose_it_is() {
        let bed = bed(["answer_page", "cites", "mute", "hang"]);
        let service = bed.service();
        let run_id = service.start_request(free("r", &["a", "b", "c", "d"])).await.unwrap();
        let mut feed = service.subscribe();
        tokio::time::timeout(LIMIT, feed.wait_for(|feed: &Feed| feed.event["active"]["done"] == 3)).await.expect("três prontas").unwrap();
        tokio::time::timeout(LIMIT, bed.driver.hang_opened.notified()).await.expect("a sessão do quarto abriu");

        let body = service.request(&run_id).unwrap();
        assert_eq!((&body["stage"], by_state(&body, "done").len(), by_state(&body, "failed").len()), (&json!("creating"), 2, 1));
        assert!(body["answers"].as_array().unwrap().iter().all(|answer| answer["kind"].is_null() && answer["text"].is_null() && answer["reason"].is_null()));
        let working = by_state(&body, "working")[0];
        assert!(working["step"] == "answer" && working["since_ts"].is_f64(), "{working}");
        let copy = bed.dir.path().join("work").join(&run_id).join("duel-own__d").join("agent");
        std::fs::write(copy.join(page::ANSWER), "<!doctype html>").unwrap();
        assert_eq!(by_state(&service.request(&run_id).unwrap(), "working")[0]["step"], "page");

        let detail = service.run(&run_id).unwrap();
        for (place, summary) in [("overview", &service.overview()["active"]), ("rodada", &detail["summary"])] {
            assert_eq!((&summary["kind"], &summary["running"]), (&json!(Kind::Request), &json!([])), "{place}: {summary}");
        }
        assert_eq!(detail["execs"], json!([]));
        assert_eq!(refusal(service.request_pick(&run_id, Favorite::None)), Refusal::NotReady);
        let early = service.duel_page_dir(&run_id, &id(by_state(&body, "done")[0]));
        assert!(matches!(early, Err(ServiceError::Duel { refusal: Refusal::NotReady, .. })), "a página pronta primeiro espera as outras");

        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        let stopped = service.request(&run_id).unwrap();
        assert_eq!((&stopped["stage"], by_state(&stopped, "queue").len(), &stopped["revision"]), (&json!("creating"), 1, &body["revision"]), "as letras da criação ficam");
        *bed.driver.override_model.lock().unwrap() = Some("cites".into());
        service.resume(&run_id, None).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        let ids = |body: &Value| body["answers"].as_array().unwrap().iter().map(id).collect::<BTreeSet<_>>();
        let choosing = service.request(&run_id).unwrap();
        assert!(choosing["stage"] == "choosing" && ids(&choosing).is_disjoint(&ids(&body)), "quem viu a letra parada não sabe qual é a dela na escolha");
        assert_eq!(ids(&service.request(&run_id).unwrap()), ids(&choosing), "as da escolha não mudam mais");
    }

    async fn project(bed: &Bed) -> PathBuf {
        let dir = bed.dir.path().join("loja");
        std::fs::create_dir_all(&dir).unwrap();
        copy::git(&dir, ["init", "-q"]).await.unwrap();
        for name in ["nota.txt", page::ANSWER] {
            std::fs::write(dir.join(name), "gravado\n").unwrap();
        }
        copy::git(&dir, ["add", "-A"]).await.unwrap();
        copy::git(&dir, ["commit", "-q", "-m", "inicial"]).await.unwrap();
        std::fs::write(dir.join("solto.txt"), "fora do commit\n").unwrap();
        dir
    }

    fn with_uploads(bed: &Bed) -> Arc<Service> {
        let service = bed.service();
        let dir = bed.dir.path().join("envios");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a1.png", "b2.png"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        service.bind_uploads(Box::new(move |name| File::open(dir.join(name))));
        service
    }

    /// A cópia parte do último commit, com os arquivos da pessoa, e o original não muda.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_and_its_files_reach_the_copy_of_each_agent() {
        let bed = bed(["cites", "answer_page", "cites", "cites"]);
        let service = with_uploads(&bed);
        let dir = project(&bed).await;
        let request = FreeRequest { project: Some(dir.clone()), files: vec![attached("a1.png", "fotos/Foto.png"), attached("b2.png", "foto.png")], ..free("r", &["a", "b"]) };
        let run_id = service.start_request(request).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;

        let found: Vec<BTreeSet<String>> = bed.driver.found_in_cwd.lock().unwrap().iter().map(|found| found.iter().cloned().collect()).collect();
        let wanted: BTreeSet<String> = [".git", "anexos", "nota.txt"].map(str::to_owned).into();
        assert_eq!(found, [wanted.clone(), wanted], "sem o que não foi commitado e sem a resposta que já estava no projeto");
        let prompts: Vec<String> = bed.driver.opened.lock().unwrap().iter().map(|body| body["initial_prompt"].as_str().unwrap().to_owned()).collect();
        assert!(prompts.iter().all(|prompt| prompt.contains("Foto.png, 2-foto.png")), "{prompts:?}");
        let files = view::run_dir(&bed.root(), &run_id).join("files");
        assert_eq!((std::fs::read_to_string(files.join("Foto.png")).unwrap(), std::fs::read_to_string(files.join("2-foto.png")).unwrap()), ("a1.png".into(), "b2.png".into()));
        assert!(dir.join("solto.txt").is_file() && dir.join(page::ANSWER).is_file());

        let body = service.request(&run_id).unwrap();
        assert_eq!((&body["project"], &body["files"]), (&json!("loja"), &json!(["Foto.png", "2-foto.png"])));
        assert_eq!(by_state(&body, "done").len(), 2, "o arquivo do projeto não passou por resposta de quem respondeu com texto");
    }

    /// Parar e Continuar refaz só quem falta, na cópia do mesmo commit e com os mesmos arquivos.
    #[tokio::test(flavor = "multi_thread")]
    async fn continuing_a_request_keeps_its_project_and_files() {
        let bed = bed(["cites", "hang", "cites", "cites"]);
        let service = with_uploads(&bed);
        let request = FreeRequest { project: Some(project(&bed).await), files: vec![attached("a1.png", "foto.png")], ..free("r", &["a", "b"]) };
        let run_id = service.start_request(request).await.unwrap();
        let mut feed = service.subscribe();
        tokio::time::timeout(LIMIT, feed.wait_for(|feed: &Feed| feed.event["active"]["done"] == 1)).await.expect("o primeiro pronto").unwrap();
        tokio::time::timeout(LIMIT, bed.driver.hang_opened.notified()).await.expect("a sessão do segundo abriu");
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        *bed.driver.override_model.lock().unwrap() = Some("cites".into());
        service.resume(&run_id, None).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert_eq!((bed.opens("a"), bed.opens("b")), (1, 2));
        let found = bed.driver.found_in_cwd.lock().unwrap();
        assert!(found.iter().all(|found| found.contains(&"nota.txt".to_owned()) && found.contains(&"anexos".to_owned())), "{found:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_cannot_run_is_refused_before_any_run_exists() {
        let bed = bed(["cites"; 4]);
        let plain = bed.service();
        let with_file = FreeRequest { files: vec![attached("a1.png", "a")], ..free("r", &["a", "b"]) };
        assert_eq!(plain.start_request(with_file).await, Err(ServiceError::Unavailable), "sem os anexos ligados");
        let service = with_uploads(&bed);
        let empty = bed.dir.path().join("vazia");
        std::fs::create_dir_all(&empty).unwrap();
        for wrong in [
            free("r", &["a"]),
            free("r", &["a", "a"]),
            free("r", &["a", "z"]),
            FreeRequest { text: " ".into(), ..free("r", &["a", "b"]) },
            FreeRequest { project: Some(empty), ..free("r", &["a", "b"]) },
            FreeRequest { project: Some("loja".into()), ..free("r", &["a", "b"]) },
            FreeRequest { files: vec![attached("sumiu.png", "foto.png")], ..free("r", &["a", "b"]) },
            FreeRequest { files: (0..=FILES_MAX).map(|n| attached("a1.png", &n.to_string())).collect(), ..free("r", &["a", "b"]) },
        ] {
            assert!(matches!(service.start_request(wrong.clone()).await, Err(ServiceError::Invalid(_))), "{wrong:?}");
        }
        assert!(view::run_ids(&bed.root()).is_empty());
    }

    #[test]
    fn a_file_keeps_its_name_when_every_system_takes_it() {
        let long = "x".repeat(FILE_NAME_MAX + 1);
        let files = [("e1", "C:\\fotos\\praia.png"), ("e2", "Praia.png"), ("e3", "praia.png"), ("e4", ".."), ("e5", "a:b?.txt "), ("e6", long.as_str()), ("e7", "aux.txt"), ("e8", "com10.txt")];
        let names = kept_names(&files.map(|(file, name)| attached(file, name)));
        assert_eq!(names, ["praia.png", "2-Praia.png", "3-praia.png", "e4", "a-b-.txt", "e6", "e7", "com10.txt"]);
    }
}
