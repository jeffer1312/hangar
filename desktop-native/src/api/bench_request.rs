//! Pedido livre (`/api/bench/requests`, só do dono): um pedido qualquer que cada agente responde uma vez, em página ou em
//! texto, e a escolha às cegas entre as respostas. Tolerante como o resto da Bancada.
use super::bench::{RunState, count, lenient, list, truthy};
use super::bench_duel::{DuelAgent, Refusal};
use super::dto::ChatEvent;
use super::{Api, Failure};
use reqwest::Method;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MIN_AGENTS: usize = 2;
pub const MAX_AGENTS: usize = 6;
pub const MAX_CHARS: usize = 8000;
pub const MAX_FILES: usize = 10;

/// Os pedidos do `overview`: sem a chave o servidor é de antes deles, e lista ilegível é lista vazia.
pub(super) fn request_list<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<RequestSummary>>, D::Error> { list(d).map(Some) }

/// Um anexo: o arquivo que o envio devolveu e o nome que a pessoa deu.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct FileRef {
    #[serde(deserialize_with = "lenient")] pub file: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
}

/// As escolhas do "Fazer um pedido", como ficam no rascunho do servidor.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RequestChoice {
    #[serde(deserialize_with = "list")] pub competitors: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub text: String,
    /// A pasta do projeto; nula, "Sem projeto".
    #[serde(deserialize_with = "lenient")] pub project: Option<String>,
    #[serde(deserialize_with = "list")] pub files: Vec<FileRef>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestStage { Creating, Choosing, Revealed, #[default] #[serde(other)] Unknown }

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PickChoice { Answer, Tie, None }

/// A escolha feita; `answer` só quando uma resposta foi a preferida.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Pick {
    pub choice: PickChoice,
    #[serde(default, deserialize_with = "lenient")] pub answer: Option<String>,
}

/// Quem foi preferido, na lista do `overview`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Picked {
    pub choice: PickChoice,
    #[serde(default, deserialize_with = "lenient")] pub name: String,
    #[serde(default, deserialize_with = "lenient")] pub harness: String,
}

/// Um pedido na lista do `overview`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RequestSummary {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub created_ts: f64,
    #[serde(deserialize_with = "lenient")] pub phase: RunState,
    #[serde(deserialize_with = "lenient")] pub stage: RequestStage,
    /// A primeira linha do pedido.
    #[serde(deserialize_with = "lenient")] pub title: String,
    #[serde(deserialize_with = "count")] pub agents: u32,
    #[serde(deserialize_with = "count")] pub answers_done: u32,
    /// Nulo antes da escolha.
    #[serde(deserialize_with = "lenient")] pub picked: Option<Picked>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnswerState { Queue, Working, Done, Failed, #[default] #[serde(other)] Unknown }

/// O que quem trabalha já fez: `page` quando a página já existe na cópia.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Step { Answer, Page }

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnswerKind { Page, Text }

/// Uma resposta. A letra dela é a posição na lista; quem a fez só vem depois da escolha.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Answer {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub state: AnswerState,
    #[serde(deserialize_with = "lenient")] pub step: Option<Step>,
    #[serde(deserialize_with = "lenient")] pub since_ts: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub agent_s: Option<f64>,
    /// Só com todas prontas.
    #[serde(deserialize_with = "lenient")] pub kind: Option<AnswerKind>,
    #[serde(deserialize_with = "lenient")] pub text: Option<String>,
    #[serde(deserialize_with = "lenient")] pub reason: Option<String>,
    #[serde(deserialize_with = "lenient")] pub competitor: Option<DuelAgent>,
}

impl Answer {
    /// Página pronta para abrir.
    pub fn is_page(&self) -> bool { self.state == AnswerState::Done && self.kind == Some(AnswerKind::Page) }
}

/// `GET requests/{run_id}`: o pedido e as respostas. A escolha e o "Escolher de novo" respondem isto também.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Request {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub phase: RunState,
    #[serde(deserialize_with = "lenient")] pub stage: RequestStage,
    #[serde(deserialize_with = "lenient")] pub revision: u64,
    /// Já houve outra escolha deste pedido: os nomes dele já foram vistos.
    #[serde(deserialize_with = "truthy")] pub again: bool,
    #[serde(deserialize_with = "lenient")] pub prompt: String,
    /// O nome da pasta do projeto.
    #[serde(deserialize_with = "lenient")] pub project: Option<String>,
    #[serde(deserialize_with = "list")] pub files: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub pick: Option<Pick>,
    #[serde(deserialize_with = "list")] pub answers: Vec<Answer>,
}

impl Request {
    /// Quantas ficaram prontas; a que não foi entregue não conta.
    pub fn ready(&self) -> usize { self.answers.iter().filter(|a| a.state == AnswerState::Done).count() }

    /// Uma resposta sozinha não vence nem empata com ninguém.
    pub fn contested(&self) -> bool { self.ready() > 1 }

    /// As páginas prontas, na ordem das letras.
    pub fn pages(&self) -> impl Iterator<Item = &Answer> { self.answers.iter().filter(|a| a.is_page()) }
}

/// A conversa de quem fez a resposta, no formato do histórico de uma sessão.
#[derive(Debug, Deserialize)]
struct Chat { events: Vec<ChatEvent> }

impl Api {
    /// Escolher e escolher de novo: o `path` é o que vem depois de `bench/requests`.
    pub async fn request_send(&self, method: Method, path: &[&str], body: Option<Value>, seconds: u64) -> Result<Request, Box<Refusal<Request>>> {
        let whole: Vec<&str> = ["bench", "requests"].iter().chain(path).copied().collect();
        self.ballot_send(method, &whole, body, seconds).await
    }

    /// A página como o agente a escreveu, para baixar.
    pub async fn request_page_raw(&self, run: &str, answer: &str, seconds: u64) -> Result<Vec<u8>, Failure> {
        self.server_bytes_query(&["bench", "duels", run, "pages", answer], &[("raw", "1")], seconds).await
    }

    pub async fn request_chat(&self, run: &str, answer: &str, seconds: u64) -> Result<Vec<ChatEvent>, Failure> {
        let value = self.server_read(&["bench", "requests", run, "answers", answer, "chat"], &[], seconds).await?;
        serde_json::from_value::<Chat>(value).map(|chat| chat.events).map_err(|_| Failure::local("invalid_response"))
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, AnswerKind, AnswerState, FileRef, PickChoice, Request, RequestChoice, RequestStage, RequestSummary, Step};
    use crate::api::Failure;
    use crate::api::bench::{Draft, Event, Finished, Kind, Overview, RunState};
    use crate::api::bench_duel::Refusal;
    use serde_json::json;

    #[test]
    fn unknown_and_missing_fields_leave_the_request_standing() {
        let request: Request = serde_json::from_value(json!({"run_id": "r1", "stage": "creating", "phase": "running", "revision": 2, "prompt": "oi", "pick": null, "novo": 1,
            "answers": [{"id": "pg-1", "state": "working", "step": "page", "since_ts": 5.0, "competitor": null}, {"id": "pg-2", "state": "outro", "step": "nova"}, 7, {"id": "pg-3", "state": "failed"}]})).unwrap();
        assert_eq!((request.stage, request.answers.len(), request.ready()), (RequestStage::Creating, 3, 0));
        assert_eq!((request.answers[0].step, request.answers[1].step, request.answers[1].state), (Some(Step::Page), None, AnswerState::Unknown));
        let empty: Request = serde_json::from_value(json!({"stage": "etapa_nova", "pick": {"choice": "outra"}})).unwrap();
        assert_eq!((empty.stage, empty.pick), (RequestStage::Unknown, None));
    }

    #[test]
    fn the_answers_bring_the_kind_and_after_the_pick_who_made_them() {
        let request: Request = serde_json::from_value(json!({"stage": "revealed", "pick": {"choice": "answer", "answer": "pg-2"}, "answers": [
            {"id": "pg-1", "state": "done", "kind": "text", "text": "oi", "agent_s": 60.0, "competitor": {"id": "a", "name": "Um", "harness": "claude"}},
            {"id": "pg-2", "state": "done", "kind": "page"}, {"id": "pg-3", "state": "failed", "kind": "page", "reason": "answer_missing"}]})).unwrap();
        assert_eq!(request.ready(), 2, "a que falhou não está pronta");
        assert_eq!(request.pages().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["pg-2"], "a que falhou não tem página para abrir");
        assert_eq!((request.answers[0].kind, request.answers[0].competitor.as_ref().map(|c| c.name.as_str())), (Some(AnswerKind::Text), Some("Um")));
        assert_eq!(request.pick.map(|p| (p.choice, p.answer)), Some((PickChoice::Answer, Some("pg-2".into()))));
        assert_eq!(Answer::default().state, AnswerState::Unknown);
    }

    /// Sem a chave, o servidor não tem as rotas do pedido; com a lista vazia, tem.
    #[test]
    fn an_overview_without_requests_is_an_older_server() {
        let read = |value| serde_json::from_value::<Overview>(value).unwrap().requests;
        assert_eq!(read(json!({"duels": []})), None);
        assert_eq!(read(json!({"requests": []})), Some(Vec::new()));
        let requests = read(json!({"requests": [{"run_id": "r1", "phase": "done", "stage": "choosing", "title": "Preços", "agents": 4, "answers_done": 4, "picked": null}, "lixo"]})).unwrap();
        assert_eq!(requests, [RequestSummary { run_id: "r1".into(), phase: RunState::Done, stage: RequestStage::Choosing, title: "Preços".into(), agents: 4, answers_done: 4, ..Default::default() }]);
    }

    #[test]
    fn the_draft_and_the_event_carry_the_request() {
        let draft: Draft = serde_json::from_value(json!({"revision": 2, "ask_request_id": "q", "new_request": {"competitors": ["a"], "text": "oi", "project": null, "files": [{"file": "f1", "name": "foto.png"}]}})).unwrap();
        let choice = RequestChoice { competitors: vec!["a".into()], text: "oi".into(), project: None, files: vec![FileRef { file: "f1".into(), name: "foto.png".into() }] };
        assert_eq!((draft.ask_request_id.as_str(), draft.new_request), ("q", Some(choice)));
        let event: Event = serde_json::from_value(json!({"active": {"run_id": "r1", "kind": "request"}, "finished": {"run_id": "r0", "kind": "request", "state": "done"}})).unwrap();
        assert!(event.active.as_ref().is_some_and(|run| run.kind == Kind::Request));
        assert_eq!(event.finished, Some(Finished { run_id: "r0".into(), kind: Kind::Request, state: RunState::Done }));
    }

    #[test]
    fn a_refused_pick_brings_the_request_of_now() {
        let body = json!({"detail": {"code": "bench_duel_vote_conflict", "params": {"duel": {"run_id": "r1", "stage": "revealed", "revision": 8}}}});
        let refusal = Refusal::<Request>::read(Failure::local("x"), Some(&body));
        assert_eq!(refusal.duel.map(|r| (r.stage, r.revision)), Some((RequestStage::Revealed, 8)));
    }
}
