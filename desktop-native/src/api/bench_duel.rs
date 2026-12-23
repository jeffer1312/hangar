//! Duelo de layout (`/api/bench/duels`, só do dono): os pedidos, a votação às cegas, o resultado e o ranking. Tolerante
//! como o resto da Bancada; o token vai só no cabeçalho, também para o HTML e a imagem das páginas.
use super::bench::{RunState, count, lenient, list, truthy};
use super::{Api, Failure, SendBy, failed_response};
use reqwest::{Method, header};
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// O pedido que a pessoa escreve.
pub const OWN_ASK: &str = "duel-own";
/// Agentes num duelo.
pub const SIDES: usize = 4;
/// As páginas de um pedido se enfrentam todas entre si.
pub const MATCHES_PER_ASK: usize = SIDES * (SIDES - 1) / 2;

/// A lista de duelos do `overview`: sem a chave o servidor é de antes deles, e lista ilegível é lista vazia.
pub(super) fn duel_list<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<DuelSummary>>, D::Error> { list(d).map(Some) }

/// Um pedido pronto, em `GET asks`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ask {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub title: String,
    #[serde(deserialize_with = "lenient")] pub brief: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Asks {
    #[serde(deserialize_with = "list")] pub asks: Vec<Ask>,
    /// O tamanho máximo do pedido escrito pela pessoa.
    #[serde(deserialize_with = "count")] pub own_max_chars: u32,
}

/// As escolhas do Novo duelo, como ficam no rascunho do servidor. `asks` leva `duel-own` quando o escrito está marcado.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct DuelChoice {
    #[serde(deserialize_with = "list")] pub competitors: Vec<String>,
    #[serde(deserialize_with = "list")] pub asks: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub own: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage { Creating, Voting, Counted, Revealed, #[default] #[serde(other)] Unknown }

/// Um duelo na lista do `overview`: nada aqui diz quem fez qual página.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DuelSummary {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub created_ts: f64,
    #[serde(deserialize_with = "lenient")] pub phase: RunState,
    #[serde(deserialize_with = "lenient")] pub stage: Stage,
    /// Os títulos dos pedidos.
    #[serde(deserialize_with = "list")] pub asks: Vec<String>,
    #[serde(deserialize_with = "count")] pub voted: u32,
    #[serde(deserialize_with = "count")] pub total: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Choice { A, B, Tie }

/// Duas páginas do mesmo pedido, lado a lado.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Match {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub ask: String,
    #[serde(deserialize_with = "lenient")] pub a: String,
    #[serde(deserialize_with = "lenient")] pub b: String,
    #[serde(deserialize_with = "lenient")] pub vote: Option<Choice>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DuelAsk {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub title: String,
    #[serde(deserialize_with = "lenient")] pub prompt: String,
    #[serde(deserialize_with = "list")] pub pages: Vec<String>,
    /// Páginas que não ficaram prontas; de quem, só depois da revelação.
    #[serde(deserialize_with = "count")] pub failed: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DuelAgent {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub harness: String,
    #[serde(deserialize_with = "lenient")] pub engine: Option<String>,
    #[serde(deserialize_with = "lenient")] pub effort: Option<String>,
}

/// O pedido que um agente não entregou e por quê.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct FailedPage {
    #[serde(deserialize_with = "lenient")] pub ask: String,
    #[serde(deserialize_with = "lenient")] pub reason: String,
}

/// O que cada agente fez, só depois da revelação.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DuelResult {
    #[serde(deserialize_with = "lenient")] pub competitor: DuelAgent,
    #[serde(deserialize_with = "count")] pub position: u32,
    #[serde(deserialize_with = "count")] pub wins: u32,
    #[serde(deserialize_with = "count")] pub ties: u32,
    #[serde(deserialize_with = "count")] pub losses: u32,
    #[serde(deserialize_with = "lenient")] pub agent_s: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub usd: Option<f64>,
    /// Parte do gasto não tem preço conhecido.
    #[serde(deserialize_with = "truthy")] pub usd_partial: bool,
    #[serde(deserialize_with = "list")] pub failed: Vec<FailedPage>,
    /// A página da miniatura; nula para quem não entregou nenhuma.
    #[serde(deserialize_with = "lenient")] pub thumb: Option<String>,
}

/// `GET duels/{run_id}`: a votação inteira. O que cada rota de voto responde é isto também.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Duel {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub phase: RunState,
    #[serde(deserialize_with = "lenient")] pub stage: Stage,
    #[serde(deserialize_with = "lenient")] pub revision: u64,
    /// Já houve outra votação deste duelo: os nomes dele já foram vistos.
    #[serde(deserialize_with = "truthy")] pub again: bool,
    #[serde(deserialize_with = "list")] pub asks: Vec<DuelAsk>,
    #[serde(deserialize_with = "list")] pub matches: Vec<Match>,
    #[serde(deserialize_with = "list")] pub results: Vec<DuelResult>,
}

impl Duel {
    pub fn next_match(&self) -> Option<usize> { self.matches.iter().position(|m| m.vote.is_none()) }

    /// O último duelo votado: as páginas vêm na ordem do servidor e os votos também.
    pub fn last_vote(&self) -> Option<usize> { self.matches.iter().rposition(|m| m.vote.is_some()) }

    pub fn ask(&self, id: &str) -> Option<&DuelAsk> { self.asks.iter().find(|ask| ask.id == id) }

    pub fn failed(&self) -> u32 { self.asks.iter().map(|ask| ask.failed).sum() }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RankRow {
    #[serde(deserialize_with = "count")] pub position: u32,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub harness: String,
    #[serde(deserialize_with = "lenient")] pub engine: Option<String>,
    #[serde(deserialize_with = "lenient")] pub model: String,
    #[serde(deserialize_with = "lenient")] pub effort: Option<String>,
    /// De 0 a 100: quantas vezes a página dele foi a preferida, com o empate valendo meio.
    #[serde(deserialize_with = "lenient")] pub pct: f64,
    #[serde(deserialize_with = "count")] pub duels: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ranking {
    #[serde(deserialize_with = "list")] pub rows: Vec<RankRow>,
    /// Duelos que ficaram de fora porque o servidor não leu os votos deles.
    #[serde(deserialize_with = "count")] pub unreadable: u32,
}

/// No evento da lista: a versão da votação que o servidor acabou de gravar.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DuelMark {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub revision: u64,
}

/// Uma recusa da votação, com a votação de agora quando o servidor a manda junto; no pedido livre, com o pedido.
#[derive(Clone, Debug)]
pub struct Refusal<T = Duel> { pub failure: Failure, pub duel: Option<T> }

impl<T: DeserializeOwned> Refusal<T> {
    pub(super) fn read(failure: Failure, body: Option<&Value>) -> Self {
        let duel = body.and_then(|b| b.get("detail")?.get("params")?.get("duel")).filter(|d| d.is_object())
            .and_then(|d| serde_json::from_value(d.clone()).ok());
        Self { failure, duel }
    }
}

impl Api {
    /// Voto, desfazer, revelar e votar de novo: o `path` é o que vem depois de `bench/duels`.
    pub async fn duel_send(&self, method: Method, path: &[&str], body: Option<Value>, seconds: u64) -> Result<Duel, Box<Refusal>> {
        let whole: Vec<&str> = ["bench", "duels"].iter().chain(path).copied().collect();
        self.ballot_send(method, &whole, body, seconds).await
    }

    /// Uma gravação que responde com a cédula inteira; a recusa pode trazer a de agora.
    pub(super) async fn ballot_send<T: DeserializeOwned>(&self, method: Method, path: &[&str], body: Option<Value>, seconds: u64) -> Result<T, Box<Refusal<T>>> {
        let refused = |failure| Box::new(Refusal { failure, duel: None });
        let label = method.as_str().to_owned();
        let target = self.server_target(&method, path, &[]).await;
        let mut request = self.client.request(method, target).header(header::ACCEPT, "application/json");
        if let Some(body) = body { request = request.json(&body); }
        let response = request.timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|e| refused(Failure::lost(&label, &e, true)))?;
        if !response.status().is_success() {
            let (body, failure) = failed_response(response, true, &label, Some(self.base.as_str()), Some(self)).await;
            return Err(Box::new(Refusal::read(failure, body.as_ref())));
        }
        response.json().await.map_err(|_| refused(Failure::transport(true)))
    }

    /// O HTML inteiro de uma página, para o motor daqui: nenhum endereço do servidor vai junto.
    pub async fn duel_page(&self, run: &str, page: &str, seconds: u64) -> Result<String, Failure> {
        let bytes = self.server_bytes(&["bench", "duels", run, "pages", page], seconds).await?;
        String::from_utf8(bytes).map_err(|_| Failure::local("invalid_response"))
    }

    /// A imagem da página na largura pedida: inteira ou, com `top`, só a primeira tela, que o servidor só tira na largura
    /// de computador.
    pub async fn duel_shot(&self, run: &str, page: &str, width: u32, top: bool, seconds: u64) -> Result<Vec<u8>, Failure> {
        let width = width.to_string();
        let query = [("width", width.as_str()), ("top", "1")];
        self.server_bytes_query(&["bench", "duels", run, "pages", page, "shot"], if top { &query } else { &query[..1] }, seconds).await
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, Duel, DuelSummary, Ranking, Refusal, Stage};
    use crate::api::Failure;
    use crate::api::bench::{Draft, Event, Overview};
    use serde_json::json;

    #[test]
    fn unknown_and_missing_fields_leave_the_duel_standing() {
        let duel: Duel = serde_json::from_value(json!({"run_id": "r1", "stage": "voting", "revision": 3, "novo": {"x": 1}, "results": null,
            "asks": [{"id": "duel-sales", "title": "Painel", "failed": 1}, 7],
            "matches": [{"id": "m1", "a": "p1", "b": "p2", "vote": "tie"}, {"id": "m2", "vote": "outro"}]})).unwrap();
        assert_eq!((duel.stage, duel.asks.len(), duel.failed(), duel.results.len()), (Stage::Voting, 1, 1, 0));
        assert_eq!((duel.matches[0].vote, duel.next_match(), duel.last_vote()), (Some(Choice::Tie), Some(1), Some(0)));
        let empty: Duel = serde_json::from_value(json!({"stage": "etapa_nova"})).unwrap();
        assert_eq!((empty.stage, empty.next_match(), empty.again), (Stage::Unknown, None, false));
        assert!(serde_json::from_value::<Duel>(json!({"again": true})).unwrap().again);
    }

    /// Sem a chave, o servidor não tem as rotas do duelo; com a lista vazia, tem.
    #[test]
    fn an_overview_without_duels_is_an_older_server() {
        let read = |value| serde_json::from_value::<Overview>(value).unwrap().duels;
        assert_eq!(read(json!({"runs": []})), None);
        assert_eq!(read(json!({"runs": [], "duels": []})), Some(Vec::new()));
        let duels = read(json!({"duels": [{"run_id": "r1", "created_ts": 5, "phase": "done", "stage": "voting", "asks": ["Painel"], "voted": 2, "total": 6}, "lixo"]})).unwrap();
        assert_eq!(duels, [DuelSummary { run_id: "r1".into(), created_ts: 5., phase: super::RunState::Done, stage: Stage::Voting, asks: vec!["Painel".into()], voted: 2, total: 6 }]);
    }

    #[test]
    fn the_draft_and_the_event_carry_the_duel() {
        let draft: Draft = serde_json::from_value(json!({"revision": 2, "request_id": "r", "duel_request_id": "d", "new_duel": {"competitors": ["a"], "asks": ["duel-own"], "own": "agenda"}})).unwrap();
        assert_eq!((draft.duel_request_id.as_str(), draft.new_duel.unwrap().own.as_str()), ("d", "agenda"));
        let event: Event = serde_json::from_value(json!({"active": {"run_id": "r1", "kind": "duel"}, "duel": {"run_id": "r1", "revision": 9}})).unwrap();
        assert!(event.active.unwrap().is_duel());
        assert_eq!(event.duel.map(|mark| mark.revision), Some(9));
    }

    #[test]
    fn the_ranking_says_how_many_duels_were_left_out() {
        let read = |value| serde_json::from_value::<Ranking>(value).unwrap();
        let ranking = read(json!({"rows": [{"position": 1, "name": "Um", "effort": null, "pct": 71, "duels": 42}], "votes": 6, "unreadable": 2}));
        assert_eq!((ranking.rows[0].pct, ranking.rows[0].duels, ranking.unreadable), (71., 42, 2));
        assert_eq!(read(json!({"rows": []})).unreadable, 0);
    }

    #[test]
    fn a_refused_vote_brings_the_ballot_of_now() {
        let body = json!({"detail": {"code": "bench_duel_vote_conflict", "params": {"duel": {"run_id": "r1", "stage": "voting", "revision": 8}}}});
        assert_eq!(Refusal::<Duel>::read(Failure::local("x"), Some(&body)).duel.map(|d| d.revision), Some(8));
        assert!(Refusal::<Duel>::read(Failure::local("x"), Some(&json!({"detail": "texto"}))).duel.is_none());
    }
}
