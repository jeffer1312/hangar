//! O pedido de uma sessão para ligar a página de um assistente do dono no Hangar. Quem pediu espera o desfecho; o dono
//! responde pelo cartão. A credencial da página nasce em quem atende a resposta e nunca passa por aqui.
use std::{collections::HashMap, fmt, sync::{Arc, Mutex, MutexGuard}, time::Duration};

use hangar_core::ids::random_hex;
use serde::Serialize;
use tokio::{sync::watch, time::Instant};
use url::{Host, Url};

const MAX_OPEN: usize = 8;
const MAX_NAME: usize = 40;
const MAX_URL: usize = 2000;
/// Sessão que o dono acabou de recusar não abre outro cartão antes disso.
const COOLDOWN: Duration = Duration::from_secs(30);

/// O cartão do dono.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Card {
    pub id: String,
    /// Muda a cada pedido: a resposta vale só para o cartão em que a pessoa agiu.
    pub interaction_id: String,
    /// `servidor::sessao` de quem pediu.
    pub origin: String,
    pub name: String,
    pub url: String,
}

/// Corpo do evento `own_assistant` da lista do dono.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Feed { pub requests: Vec<Card> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome { Connected, Declined, TimedOut }

/// Por que o pedido não abriu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused { Name, Address, Insecure, Busy, Cooldown }

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "own_assistant_name_invalid: `name` tem de 1 a 40 caracteres, sem quebra de linha nem caractere de controle",
            Self::Address => "own_assistant_address_invalid: `url` é o endereço completo da página, em http ou https, sem usuário e senha",
            Self::Insecure => "own_assistant_address_insecure: em http, só endereço desta máquina (127.0.0.1, localhost) recebe a chave e abre o microfone; use https",
            Self::Busy => "own_assistant_request_open: já há um pedido desta sessão, ou pedidos demais, esperando o dono",
            Self::Cooldown => "own_assistant_just_declined: o dono acabou de recusar; não peça de novo sem ele pedir",
        })
    }
}

/// Por que a resposta não vale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerError { Lost, Stale, Answered }

#[derive(Clone, Copy, PartialEq, Eq)]
enum State { Open, Claimed, Done(Outcome) }

struct Entry { card: Card, session: String, seq: u64, state: watch::Sender<State> }

#[derive(Default)]
struct Inner { open: HashMap<String, Entry>, declined: HashMap<String, Instant>, seq: u64 }

/// Os pedidos abertos deste servidor, só na memória.
pub struct Requests { inner: Mutex<Inner>, feed: watch::Sender<Arc<Feed>> }

impl Default for Requests {
    fn default() -> Self { Self { inner: Mutex::default(), feed: watch::channel(Arc::default()).0 } }
}

/// Sem controle nem marca de direção: elas trocariam no cartão a ordem do que a pessoa lê.
fn name_ok(name: &str) -> bool {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    !name.is_empty() && name.chars().count() <= MAX_NAME && !name.contains(hidden)
}

fn this_machine(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// O endereço como o cartão o mostra: já normalizado, com o domínio em ASCII, para um parecido não se passar por outro.
fn address(raw: &str) -> Result<String, Refused> {
    let url = Url::parse(raw.trim()).map_err(|_| Refused::Address)?;
    if raw.len() > MAX_URL || !matches!(url.scheme(), "http" | "https") || url.host_str().is_none()
        || !url.username().is_empty() || url.password().is_some() { return Err(Refused::Address); }
    if url.scheme() == "http" && !this_machine(&url) { return Err(Refused::Insecure); }
    Ok(url.into())
}

impl Requests {
    pub fn feed(&self) -> watch::Receiver<Arc<Feed>> { self.feed.subscribe() }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Sai só quando muda, na ordem em que os pedidos chegaram.
    fn publish(&self, inner: &Inner) {
        let mut open: Vec<&Entry> = inner.open.values().filter(|entry| !matches!(*entry.state.borrow(), State::Done(_))).collect();
        open.sort_by_key(|entry| entry.seq);
        let next = Feed { requests: open.into_iter().map(|entry| entry.card.clone()).collect() };
        self.feed.send_if_modified(|current| if **current == next { false } else { *current = Arc::new(next); true });
    }

    /// Abre o cartão da sessão `session` do servidor `server`.
    pub fn open(self: &Arc<Self>, server: &str, session: &str, name: &str, url: &str) -> Result<Waiting, Refused> {
        let name = name.trim();
        if !name_ok(name) { return Err(Refused::Name); }
        let url = address(url)?;
        let now = Instant::now();
        let mut inner = self.lock();
        inner.declined.retain(|_, until| *until > now);
        if inner.declined.contains_key(session) { return Err(Refused::Cooldown); }
        if inner.open.len() >= MAX_OPEN || inner.open.values().any(|entry| entry.session == session) { return Err(Refused::Busy); }
        let id = random_hex(16);
        let card = Card { id: id.clone(), interaction_id: random_hex(16), origin: format!("{server}::{session}"), name: name.to_owned(), url };
        let (state, changes) = watch::channel(State::Open);
        inner.seq += 1;
        let seq = inner.seq;
        inner.open.insert(id.clone(), Entry { card, session: session.to_owned(), seq, state });
        self.publish(&inner);
        Ok(Waiting { requests: self.clone(), id, changes })
    }

    /// Reserva o pedido para uma resposta: a segunda recebe `Answered`. Solta sem `settle`, ele volta a esperar o dono.
    pub fn claim(self: &Arc<Self>, id: &str, interaction_id: &str) -> Result<Claim, AnswerError> {
        let inner = self.lock();
        let entry = inner.open.get(id).ok_or(AnswerError::Lost)?;
        if *entry.state.borrow() != State::Open { return Err(AnswerError::Answered); }
        if entry.card.interaction_id != interaction_id { return Err(AnswerError::Stale); }
        entry.state.send_replace(State::Claimed);
        Ok(Claim { requests: self.clone(), id: id.to_owned(), name: entry.card.name.clone(), settled: false })
    }

    /// Fecha por prazo o que ninguém respondeu nem está respondendo.
    fn expire(&self, id: &str) -> bool {
        let mut inner = self.lock();
        if inner.open.get(id).is_some_and(|entry| *entry.state.borrow() != State::Open) { return false; }
        inner.open.remove(id);
        self.publish(&inner);
        true
    }
}

/// Quem pediu, à espera do dono. Largado (chamada cancelada, sessão fechada), o cartão some.
pub struct Waiting { requests: Arc<Requests>, id: String, changes: watch::Receiver<State> }

impl Waiting {
    pub async fn settle(mut self, within: Duration) -> Outcome {
        let deadline = Instant::now() + within;
        loop {
            let state = *self.changes.borrow_and_update();
            match state {
                State::Done(outcome) => return outcome,
                State::Open if Instant::now() >= deadline => {
                    if self.requests.expire(&self.id) { return Outcome::TimedOut; }
                }
                // A resposta em curso passa do prazo: dizer que ninguém respondeu seria falso.
                State::Claimed => { if self.changes.changed().await.is_err() { return Outcome::TimedOut; } }
                State::Open => { let _ = tokio::time::timeout_at(deadline, self.changes.changed()).await; }
            }
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut inner = self.requests.lock();
        if inner.open.remove(&self.id).is_some() { self.requests.publish(&inner); }
    }
}

/// A resposta em curso.
pub struct Claim { requests: Arc<Requests>, id: String, name: String, settled: bool }

impl Claim {
    pub fn name(&self) -> &str { &self.name }

    pub fn settle(mut self, outcome: Outcome) {
        self.settled = true;
        let mut inner = self.requests.lock();
        let Some(entry) = inner.open.get(&self.id) else { return };
        entry.state.send_replace(State::Done(outcome));
        let session = entry.session.clone();
        if outcome == Outcome::Declined { inner.declined.insert(session, Instant::now() + COOLDOWN); }
        self.requests.publish(&inner);
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.settled { return; }
        if let Some(entry) = self.requests.lock().open.get(&self.id) { entry.state.send_replace(State::Open); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "http://127.0.0.1:8790";

    const LATER: Duration = Duration::from_secs(600);

    #[test]
    fn the_address_and_the_name_are_what_the_card_can_show_truthfully() {
        assert_eq!(address(" http://127.0.0.1:8790 ").unwrap(), "http://127.0.0.1:8790/");
        for good in ["http://localhost:3000/x", "http://jarvis.localhost", "http://[::1]:3000", "https://assistant.test/desk"] { assert!(address(good).is_ok(), "{good}"); }
        for bad in ["", "assistant.test", "file:///etc/passwd", "javascript:alert(1)", "https://me:pw@assistant.test/", "https://me@assistant.test/"] {
            assert_eq!(address(bad), Err(Refused::Address), "{bad}");
        }
        for open in ["http://assistant.test", "http://192.168.0.10:3000", "http://localhost.test"] { assert_eq!(address(open), Err(Refused::Insecure), "{open}"); }
        assert!(name_ok("Harvey") && name_ok("Zé da Silva"));
        for bad in ["", "a\nb", "a\u{202e}b", "a\u{61c}b", "a\u{2028}b", "x".repeat(41).as_str()] { assert!(!name_ok(bad), "{bad:?}"); }
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_answer_reaches_who_asked_and_counts_once() {
        let requests = Arc::new(Requests::default());
        let feed = requests.feed();
        let waiting = requests.open("casa", "web", " Harvey ", PAGE).unwrap();
        let card = feed.borrow().requests[0].clone();
        assert_eq!((card.origin.as_str(), card.name.as_str()), ("casa::web", "Harvey"));
        assert_eq!(requests.claim(&card.id, "outra").err(), Some(AnswerError::Stale));
        // A gravação da chave falhou: o cartão continua valendo.
        drop(requests.claim(&card.id, &card.interaction_id).unwrap());
        let claim = requests.claim(&card.id, &card.interaction_id).unwrap();
        assert_eq!(requests.claim(&card.id, &card.interaction_id).err(), Some(AnswerError::Answered));
        claim.settle(Outcome::Connected);
        assert!(feed.borrow().requests.is_empty());
        assert_eq!(waiting.settle(LATER).await, Outcome::Connected);
        assert_eq!(requests.claim(&card.id, &card.interaction_id).err(), Some(AnswerError::Lost));
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_session_waits_before_asking_again_and_another_does_not() {
        let requests = Arc::new(Requests::default());
        let waiting = requests.open("casa", "web", "Harvey", PAGE).unwrap();
        assert_eq!(requests.open("casa", "web", "Harvey", PAGE).err(), Some(Refused::Busy));
        let card = requests.feed().borrow().requests[0].clone();
        requests.claim(&card.id, &card.interaction_id).unwrap().settle(Outcome::Declined);
        assert_eq!(waiting.settle(LATER).await, Outcome::Declined);
        assert_eq!(requests.open("casa", "web", "Harvey", PAGE).err(), Some(Refused::Cooldown));
        assert!(requests.open("casa", "outra", "Harvey", PAGE).is_ok());
        tokio::time::advance(COOLDOWN).await;
        assert!(requests.open("casa", "web", "Harvey", PAGE).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn without_an_answer_the_card_leaves_at_the_deadline_or_with_who_asked() {
        let requests = Arc::new(Requests::default());
        let feed = requests.feed();
        assert_eq!(requests.open("casa", "web", "Harvey", PAGE).unwrap().settle(LATER).await, Outcome::TimedOut);
        assert!(feed.borrow().requests.is_empty());
        drop(requests.open("casa", "web", "Harvey", PAGE).unwrap());
        assert!(feed.borrow().requests.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_in_progress_at_the_deadline_still_counts() {
        let requests = Arc::new(Requests::default());
        let waiting = requests.open("casa", "web", "Harvey", PAGE).unwrap();
        let card = requests.feed().borrow().requests[0].clone();
        let claim = requests.claim(&card.id, &card.interaction_id).unwrap();
        let (outcome, ()) = tokio::join!(waiting.settle(Duration::ZERO), async {
            tokio::task::yield_now().await;
            claim.settle(Outcome::Connected);
        });
        assert_eq!(outcome, Outcome::Connected);
    }
}
