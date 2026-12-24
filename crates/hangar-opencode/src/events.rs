//! Uma ligação de eventos com o serviço do OpenCode, repartida entre as sessões do Hangar. O serviço só sobe
//! quando uma sessão precisa: parado por `opencode service stop`, ele continua parado.

use crate::client::{CallError, Client, Events, valid_id};
use crate::service::{self, Failure, Launch};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

const CAPACITY: usize = 4096;
const PARENTS: usize = 4096;
/// Níveis de conversa, contando a raiz.
pub const MAX_DEPTH: usize = 8;
const RETRY: Duration = Duration::from_secs(1);
const RETRY_WANTED: Duration = Duration::from_secs(30);
const RETRY_IDLE: Duration = Duration::from_secs(5);

pub enum Signal {
    /// Ligação no ar, ou de novo depois de eventos perdidos: quem recebe refaz o retrato inteiro.
    Up(Client),
    Down,
    /// A subida pedida falhou; o hub continua tentando.
    Failed(Failure),
    Event(Arc<Value>),
}

struct Subscriber { id: u64, tx: mpsc::Sender<Signal>, lagged: bool }

#[derive(Default)]
struct State {
    subscribers: HashMap<String, Vec<Subscriber>>,
    /// Mãe de cada sessão vista; `None` é sessão raiz.
    parents: HashMap<String, Option<String>>,
    client: Option<Client>,
    wanted: bool,
    running: bool,
    next: u64,
}

#[derive(Debug, PartialEq)]
enum Owner { Found(String), Ask(String), Nobody }

impl State {
    fn deliver(&mut self, session: &str, signal: impl Fn() -> Signal) {
        let Some(list) = self.subscribers.get_mut(session) else { return };
        for one in list.iter_mut().filter(|one| !one.lagged) { one.lagged = one.tx.try_send(signal()).is_err(); }
    }

    fn broadcast(&mut self, signal: impl Fn() -> Signal) {
        for one in self.subscribers.values_mut().flatten().filter(|one| !one.lagged) { one.lagged = one.tx.try_send(signal()).is_err(); }
    }

    /// Evento sem dono conhecido: pode ser o pedido de um subagente de qualquer uma, e ele não chega de novo.
    fn lose(&mut self) { for one in self.subscribers.values_mut().flatten() { one.lagged = true; } }

    /// Quem perdeu evento recebe a situação atual assim que couber.
    fn refresh(&mut self) {
        let client = self.client.clone();
        for one in self.subscribers.values_mut().flatten().filter(|one| one.lagged) {
            one.lagged = one.tx.try_send(client.clone().map_or(Signal::Down, Signal::Up)).is_err();
        }
    }

    /// Permissão, pergunta e fim de execução de subagente chegam com o id dele; o dono é a sessão de cima.
    fn owner(&self, session: &str) -> Owner {
        let mut at = session;
        for _ in 0..MAX_DEPTH {
            if self.subscribers.contains_key(at) { return Owner::Found(at.to_owned()); }
            match self.parents.get(at) {
                Some(Some(parent)) => at = parent,
                Some(None) => return Owner::Nobody,
                None => return Owner::Ask(at.to_owned()),
            }
        }
        Owner::Nobody
    }

    fn learn(&mut self, session: &str, parent: Option<&str>) {
        if self.parents.len() >= PARENTS { self.parents.clear(); }
        self.parents.insert(session.to_owned(), parent.map(str::to_owned));
    }
}

fn session_of(event: &Value) -> Option<&str> {
    let data = &event["data"];
    data["sessionID"].as_str().or_else(|| data["form"]["sessionID"].as_str())
}

/// O que grava na conversa do subagente: os `.delta` dele encheriam a fila da mãe.
pub fn child_wrote(kind: &str) -> bool {
    matches!(kind, "session.tool.called" | "session.tool.success" | "session.tool.failed" | "session.step.ended" | "session.step.failed")
}

pub const SPENT: &str = "session.usage.updated";

fn climbs(kind: &str) -> bool {
    ["permission.", "form.", "session.execution."].iter().any(|prefix| kind.starts_with(prefix)) || child_wrote(kind) || kind == SPENT
}

pub struct Hub { inner: Arc<Inner> }

struct Inner {
    launch: Box<dyn Fn() -> Launch + Send + Sync>,
    state: Mutex<State>,
    woken: Notify,
    /// Duas subidas ao mesmo tempo abririam dois serviços.
    opening: tokio::sync::Mutex<()>,
}

pub struct Subscription { pub signals: mpsc::Receiver<Signal>, inner: Arc<Inner>, session: String, id: u64 }

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut state = self.inner.state();
        let Some(list) = state.subscribers.get_mut(&self.session) else { return };
        list.retain(|one| one.id != self.id);
        if list.is_empty() { state.subscribers.remove(&self.session); }
    }
}

impl Hub {
    /// `launch` pode bloquear (sondagem do escopo): roda fora do runtime, a cada tentativa.
    pub fn new(launch: impl Fn() -> Launch + Send + Sync + 'static) -> Self {
        Self { inner: Arc::new(Inner { launch: Box::new(launch), state: Mutex::default(), woken: Notify::new(), opening: tokio::sync::Mutex::new(()) }) }
    }

    /// Já ligado ao dublê do serviço, sem a tarefa dos eventos.
    #[cfg(any(test, feature = "test-support"))]
    pub fn connected(client: Client) -> Self {
        let hub = Self::new(|| -> Launch { unreachable!("o dublê já está ligado") });
        {
            let mut state = hub.inner.state();
            state.client = Some(client);
            state.running = true;
        }
        hub
    }

    pub fn subscribe(&self, session: &str) -> Subscription {
        let (tx, signals) = mpsc::channel(CAPACITY);
        let mut state = self.inner.state();
        state.next += 1;
        let id = state.next;
        if let Some(client) = &state.client { let _ = tx.try_send(Signal::Up(client.clone())); }
        state.subscribers.entry(session.to_owned()).or_default().push(Subscriber { id, tx, lagged: false });
        if !std::mem::replace(&mut state.running, true) { tokio::spawn(work(self.inner.clone())); }
        drop(state);
        Subscription { signals, inner: self.inner.clone(), session: session.to_owned(), id }
    }

    /// Uma sessão precisa do serviço no ar.
    pub fn wake(&self) {
        let mut state = self.inner.state();
        if state.client.is_none() { state.wanted = true; }
        drop(state);
        self.inner.woken.notify_one();
    }

    /// O serviço para uma consulta avulsa (modelos, agentes), sem depender de sessão aberta.
    pub async fn client(&self, start: bool) -> Result<Option<Client>, Failure> {
        if let Some(client) = self.inner.state().client.clone() { return Ok(Some(client)); }
        self.inner.connect(start).await
    }

    /// `session` é a conversa `root` ou um subagente dela, em qualquer profundidade.
    pub async fn belongs(&self, client: &Client, session: &str, root: &str) -> Result<bool, CallError> {
        Ok(self.depth(client, session, root).await?.is_some())
    }

    /// A quantos níveis de `root` está `session`; `None` quando não é dela.
    pub async fn depth(&self, client: &Client, session: &str, root: &str) -> Result<Option<usize>, CallError> {
        let mut at = session.to_owned();
        for depth in 0..MAX_DEPTH {
            if at == root { return Ok(Some(depth)); }
            if !valid_id("ses_", &at) { return Ok(None); }
            let Some(parent) = self.inner.parent(client, &at).await? else { return Ok(None) };
            at = parent;
        }
        Ok(None)
    }

    /// Recusa antes de criar a sessão: programa ausente ou antigo demais. No ar, a versão já foi conferida.
    pub async fn check(&self) -> Result<(), Failure> {
        if self.inner.state().client.is_some() { return Ok(()); }
        let launch = self.inner.launch().await?;
        service::usable(&launch).await.map(|_| ())
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }

    async fn parent(&self, client: &Client, session: &str) -> Result<Option<String>, CallError> {
        let known = self.state().parents.get(session).cloned();
        if let Some(known) = known { return Ok(known); }
        let parent = match client.call_within(Duration::from_secs(5), "GET", &format!("/api/session/{session}"), None).await {
            Ok(found) => found["data"]["parentID"].as_str().map(str::to_owned),
            Err(error) if error.status() == Some(404) => None,
            Err(error) => return Err(error),
        };
        self.state().learn(session, parent.as_deref());
        Ok(parent)
    }

    async fn launch(self: &Arc<Self>) -> Result<Launch, Failure> {
        let inner = self.clone();
        tokio::task::spawn_blocking(move || (inner.launch)()).await
            .map_err(|error| Failure::new("opencode_service_failed", format!("preparo do OpenCode: {error}")))
    }

    async fn connect(self: &Arc<Self>, start: bool) -> Result<Option<Client>, Failure> {
        let launch = self.launch().await?;
        let _one = self.opening.lock().await;
        service::connect(&launch, start).await
    }

    async fn open(self: &Arc<Self>, start: bool) -> Result<Option<(Client, Events)>, Failure> {
        let failed = |error: CallError| Failure::new("opencode_service_failed", error.to_string()).because(error.cause());
        let Some(client) = self.connect(start).await? else { return Ok(None) };
        let mut events = client.events().await.map_err(failed)?;
        // O retrato só vale depois do primeiro evento: antes dele, o que acontecer ainda não chega por aqui.
        while events.next().await.map_err(failed)?.is_empty() {}
        Ok(Some((client, events)))
    }

    fn finished(&self) -> bool {
        let mut state = self.state();
        if !state.subscribers.is_empty() { return false; }
        state.running = false;
        state.client = None;
        true
    }

    async fn pump(&self, client: &Client, mut events: Events) {
        loop {
            match events.next().await {
                Ok(found) => for event in found { self.route(client, event).await; },
                Err(error) => { tracing::warn!(cause = error.cause(), "ligação de eventos do OpenCode caiu"); return; }
            }
            let mut state = self.state();
            if state.subscribers.is_empty() { return; }
            state.refresh();
        }
    }

    async fn route(&self, client: &Client, event: Value) {
        let (Some(session), Some(kind)) = (session_of(&event).map(str::to_owned), event["type"].as_str().map(str::to_owned)) else { return };
        if kind == "session.created" { self.state().learn(&session, event["data"]["parentID"].as_str()); }
        let event = Arc::new(event);
        for _ in 0..=MAX_DEPTH {
            let asked = {
                let mut state = self.state();
                if state.subscribers.contains_key(&session) { state.deliver(&session, || Signal::Event(event.clone())); return; }
                if !climbs(&kind) { return; }
                match state.owner(&session) {
                    Owner::Found(root) => { state.deliver(&root, || Signal::Event(event.clone())); return; }
                    Owner::Nobody => return,
                    Owner::Ask(asked) => asked,
                }
            };
            if !valid_id("ses_", &asked) { return; }
            if let Err(error) = self.parent(client, &asked).await {
                // Só adia a leitura ou o custo do subagente: o próximo traz o que faltou.
                if child_wrote(&kind) || kind == SPENT { return; }
                tracing::warn!(cause = error.cause(), kind, "dona de uma sessão do OpenCode não encontrada; as sessões refazem o retrato");
                self.state().lose();
                return;
            }
        }
    }
}

async fn work(inner: Arc<Inner>) {
    let mut wait = RETRY;
    while !inner.finished() {
        let wanted = inner.state().wanted;
        match inner.open(wanted).await {
            Ok(Some((client, events))) => {
                wait = RETRY;
                {
                    let mut state = inner.state();
                    state.client = Some(client.clone());
                    state.wanted = false;
                    state.broadcast(|| Signal::Up(client.clone()));
                }
                inner.pump(&client, events).await;
                let mut state = inner.state();
                state.client = None;
                state.broadcast(|| Signal::Down);
            }
            Ok(None) => {}
            Err(failure) => {
                tracing::warn!(code = failure.code, cause = failure.cause, wanted, "OpenCode fora do ar");
                if wanted { inner.state().broadcast(|| Signal::Failed(failure.clone())); }
            }
        }
        inner.state().refresh();
        tokio::select! { () = inner.woken.notified() => {} () = tokio::time::sleep(wait) => {} }
        wait = (wait * 2).min(if wanted { RETRY_WANTED } else { RETRY_IDLE });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn subscribed(session: &str, capacity: usize) -> (State, mpsc::Receiver<Signal>) {
        let (tx, rx) = mpsc::channel(capacity);
        let mut state = State::default();
        state.subscribers.insert(session.into(), vec![Subscriber { id: 1, tx, lagged: false }]);
        (state, rx)
    }

    #[test]
    fn a_subagent_request_reaches_the_session_that_started_it() {
        let (mut state, _rx) = subscribed("ses_root", 4);
        state.learn("ses_child", Some("ses_root"));
        state.learn("ses_grandchild", Some("ses_child"));
        state.learn("ses_other", None);
        assert_eq!(state.owner("ses_grandchild"), Owner::Found("ses_root".into()));
        assert_eq!(state.owner("ses_other"), Owner::Nobody);
        assert_eq!(state.owner("ses_new"), Owner::Ask("ses_new".into()));
        for kind in ["permission.asked", "form.created", "session.execution.started", "session.tool.called", "session.tool.success", "session.step.ended", SPENT] {
            assert!(climbs(kind), "{kind}");
        }
        for kind in ["session.text.delta", "session.reasoning.delta", "session.tool.input.delta", "session.tool.progress", "session.step.started"] {
            assert!(!climbs(kind), "{kind}");
        }
        assert_eq!(session_of(&json!({"data": {"form": {"sessionID": "ses_child"}}})), Some("ses_child"));
    }

    #[test]
    fn a_reader_that_fell_behind_gets_the_current_situation_instead_of_a_gap() {
        let (mut state, mut rx) = subscribed("ses_root", 1);
        let event = Arc::new(json!({}));
        for _ in 0..3 { state.deliver("ses_root", || Signal::Event(event.clone())); }
        state.client = Some(Client::new("http://127.0.0.1:1", "x").unwrap());
        state.refresh();
        assert!(matches!(rx.try_recv(), Ok(Signal::Event(_))));
        assert!(rx.try_recv().is_err(), "ainda sem espaço quando o refresh passou");
        state.refresh();
        assert!(matches!(rx.try_recv(), Ok(Signal::Up(_))));
        state.deliver("ses_root", || Signal::Event(event.clone()));
        assert!(matches!(rx.try_recv(), Ok(Signal::Event(_))));
        state.lose();
        state.refresh();
        assert!(matches!(rx.try_recv(), Ok(Signal::Up(_))), "evento sem dono também refaz o retrato");
    }
}
