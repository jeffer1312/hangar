//! O que acorda o loop e o `then`: as transições de turno do vigia de avisos. Pergunta aberta pausa
//! o loop; fim de turno confirmado (a sessão segue parada e a fila não acabou de digitar nada) dá a
//! volta do loop ou, sem loop ativo, dispara o vínculo `then`. Na subida, os loops ativos voltam:
//! sessão sumida falha, sessão parada ganha a volta. O `then` dos agentes de terminal usa o
//! estado confirmado do ator; o Kimi pode repetir o mesmo idle no hook durante um turno.
use super::store::{is_active, lock as loop_lock, status, Store};
use crate::push::TurnEvent;
use crate::routes::AppState;
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// O drain do fim de turno pega a entrada em até um quadro; a volta espera isso assentar.
pub const SETTLE: Duration = Duration::from_millis(1500);
/// Espera entre leituras da lista que falhou: dobra a cada vez, até o teto.
const RETRY_MIN: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);

pub trait Host: Send + Sync + 'static {
    fn store(&self) -> Store;
    fn guard<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, Result<(crate::runtime::ingress::IngressPass, SessionRow), &'static str>>;
    fn terminal_live(&self, name: &str) -> Option<crate::runtime::protocol::LiveReceiver>;
    /// `Err` = a lista não se leu agora; `Ok(None)` = lida, sem esta sessão.
    fn row_by_sid<'a>(&'a self, sid: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, &'static str>>;
    /// A lista inteira; `None` enquanto ela não sabe quem está vivo.
    fn rows(&self) -> BoxFuture<'_, Option<Vec<SessionRow>>>;
    /// A fila entregou algo neste fim de turno (o turno que vem é do texto, não do trabalho).
    fn just_sent<'a>(&'a self, name: &'a str, since: f64) -> BoxFuture<'a, bool>;
    /// `false` = a lista não se leu e nada foi feito: a volta pode ser tentada de novo.
    fn tick(&self, row: SessionRow) -> BoxFuture<'static, bool>;
    fn automations(&self) -> Result<bool, &'static str>;
    fn deliver<'a>(&'a self, target: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>>;
    fn notify(&self, name: &str, status: &str, reason: &str);
    fn now(&self) -> f64;
    fn diag(&self, event: &'static str, key: &str, code: &str, reason: &'static str);
}

#[derive(Debug, PartialEq)]
pub enum Chain { Off, Absent, Sent, Dropped, Failed(String) }

/// Um salto só: entregue, o vínculo sai; falha de entrega o mantém para o próximo fim de turno.
pub async fn fire_chain(host: &dyn Host, name: &str) -> Chain {
    match host.automations() {
        Ok(false) => return Chain::Off,
        Ok(true) => {},
        Err(code) => {
            host.diag("loop.chain_failed", name, code, "configuração inválida; vínculo preservado sem entregar");
            return Chain::Failed(code.into());
        }
    }
    let store = host.store();
    let Some(link) = store.chain(name) else { return Chain::Absent };
    let field = |k: &str| link.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let (Some(target), Some(text)) = (field("target"), field("text")) else {
        // Torto nunca fica repetindo lixo.
        if let Err(e) = store.clear_chain(name) { tracing::warn!(session = name, kind = ?e.kind(), "then: vínculo torto não saiu"); }
        return Chain::Dropped;
    };
    match host.deliver(&target, &text).await {
        Ok(()) => {
            if let Err(e) = store.clear_chain(name) {
                host.diag("loop.chain_failed", name, "chain_clear_failed", "then entregue, mas o vínculo não saiu e vai repetir");
                tracing::warn!(session = name, kind = ?e.kind(), "then: vínculo entregue não saiu");
            }
            Chain::Sent
        }
        Err(code) => {
            host.diag("loop.chain_failed", name, &code, "then não entregue; o vínculo fica para o próximo fim de turno");
            Chain::Failed(code)
        }
    }
}

pub struct Watcher<H: Host> {
    pub host: Arc<H>,
    pub settle: Duration,
    pending: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    inflight: Mutex<HashSet<String>>,
    /// As sessões que já tiveram transição enquanto a subida espera a lista: o turno delas é do evento, não da
    /// retomada, senão a mesma parada dá duas voltas. `None` depois da subida.
    turned: Mutex<Option<HashSet<String>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl<H: Host> Watcher<H> {
    pub fn new(host: Arc<H>, settle: Duration) -> Arc<Self> {
        Arc::new(Self { host, settle, pending: Mutex::default(), inflight: Mutex::default(), turned: Mutex::new(Some(HashSet::new())) })
    }

    /// Qualquer transição desarma o fim de turno ainda assentando da mesma sessão.
    pub fn on_event(self: &Arc<Self>, ev: TurnEvent) {
        let TurnEvent { sid, state, ts } = ev;
        if let Some(h) = lock(&self.pending).remove(&sid) { h.abort(); }
        if let Some(turned) = lock(&self.turned).as_mut() { turned.insert(sid.clone()); }
        match state.as_str() {
            "awaiting_input" => {
                let (me, key) = (self.clone(), sid.clone());
                let h = tokio::spawn(async move {
                    let Some(row) = me.listed_row(&sid).await else { return };
                    tokio::spawn(async move { me.pause(row).await });
                });
                lock(&self.pending).insert(key, h.abort_handle());
            }
            "idle" => self.arm(sid, ts),
            _ => {}
        }
    }

    /// O fim de turno da sessão: espera assentar e dá a volta, até ela sair ou outra transição cancelar.
    fn arm(self: &Arc<Self>, sid: String, ts: f64) {
        let (me, key) = (self.clone(), sid.clone());
        let h = tokio::spawn(async move {
            tokio::time::sleep(me.settle).await;
            if !me.confirmed_idle(&sid).await { return; }
            let mut wait = RETRY_MIN;
            while let Some(row) = me.listed_row(&sid).await {
                // A volta em si não é cancelada no meio.
                let turn = { let me = me.clone(); tokio::spawn(async move { me.idle(row, ts).await }) };
                if !matches!(turn.await, Ok(false)) { return; }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RETRY_MAX);
            }
        });
        lock(&self.pending).insert(key, h.abort_handle());
    }

    /// A linha da sessão. A lista que falhou por um instante não perde o turno: lê de novo enquanto houver loop
    /// ativo ou vínculo esperando.
    async fn listed_row(&self, sid: &str) -> Option<SessionRow> {
        let mut wait = RETRY_MIN;
        loop {
            let code = match self.host.row_by_sid(sid).await {
                Ok(row) => return row,
                Err(code) => code,
            };
            let store = self.host.store();
            if !store.any_active() && !store.any_chain() { return None; }
            if wait == RETRY_MIN {
                self.host.diag("loop.turno_sem_lista", sid, code, "lista indisponível; o turno do loop e do then espera a próxima leitura");
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(RETRY_MAX);
        }
    }

    async fn confirmed_idle(&self, sid: &str) -> bool {
        let Some(row) = self.listed_row(sid).await else { return false };
        if row.provider != "kimi" { return true; }
        let Some(mut live) = self.host.terminal_live(&row.name) else { return false };
        let (mut observed, mut deferred) = (false, false);
        let mut idle_since = None;
        loop {
            let current = live.borrow_and_update().clone();
            let mut idle = false;
            if let Some(current) = current {
                if let Some(binding) = &current.binding {
                    if binding.conversation != sid || row.lifecycle_id.as_deref() != Some(crate::runtime::other_terminal::lifecycle_id(&binding.key, binding.generation).as_str()) { return false; }
                    if current.public_state["state"] == "dead" { return false; }
                    idle = current.error.is_none() && current.public_state["state"] == "idle";
                }
            } else if observed { return false; }
            if idle {
                if !deferred { return true; }
                let since = idle_since.get_or_insert_with(tokio::time::Instant::now);
                if since.elapsed() >= self.settle { return true; }
            } else {
                deferred = true;
                idle_since = None;
            }
            observed = true;
            if let Some(since) = idle_since {
                tokio::select! {
                    _ = tokio::time::sleep_until(since + self.settle) => {},
                    changed = live.changed() => if changed.is_err() { return false; },
                }
            } else if live.changed().await.is_err() { return false; }
        }
    }

    fn supports_loop(&self, row: &SessionRow) -> bool {
        if row.provider == "claude" { return true; }
        self.host.diag("loop.provider_refused", &row.name, "loop_provider_unsupported", "loop preservado: provedor incompatível com o vínculo");
        false
    }

    async fn pause(&self, row: SessionRow) {
        let store = self.host.store();
        if !store.get(&row.name).is_some_and(|d| status(&d) == "running") { return; }
        if !self.supports_loop(&row) { return; }
        let (_pass, row) = match self.host.guard(&row).await {
            Ok(guarded) => guarded,
            Err(code) => {
                self.host.diag("loop.pause_refused", &row.name, code, "pausa recusada; vínculo preservado");
                return;
            }
        };
        let _one = loop_lock(&row.name).await;
        if !store.get(&row.name).is_some_and(|d| status(&d) == "running") { return; }
        let mut fields = serde_json::Map::new();
        fields.insert("status".into(), json!("paused_awaiting"));
        if let Err(e) = store.update(&row.name, fields) {
            self.host.diag("loop.pausa_falhou", &row.name, &format!("{:?}", e.kind()), "loop não pausou na pergunta; segue rodando");
        }
    }

    /// `false` só quando a lista não se leu na hora da volta e nada foi feito.
    async fn idle(&self, row: SessionRow, ts: f64) -> bool {
        let active = self.host.store().get(&row.name).is_some_and(|d| is_active(&d));
        if active && !self.supports_loop(&row) { return true; }
        if !crate::push::watch::turn_notices(&row.provider) { return true; }
        if !active {
            fire_chain(&*self.host, &row.name).await;
            return true;
        }
        row.provider != "claude" || self.host.just_sent(&row.name, ts).await || self.tick(row).await
    }

    /// Uma volta em voo por sessão.
    async fn tick(&self, row: SessionRow) -> bool {
        let name = row.name.clone();
        if !lock(&self.inflight).insert(name.clone()) { return true; }
        let done = self.host.tick(row).await;
        lock(&self.inflight).remove(&name);
        done
    }

    /// Os loops ativos depois do reinício: sessão sumida falha e avisa; parada ganha a volta.
    pub async fn boot(self: &Arc<Self>) {
        if let Some(rows) = self.boot_rows().await { self.resume(rows).await; }
        *lock(&self.turned) = None;
    }

    /// A lista da subida, lida até sair enquanto houver loop ativo a retomar.
    async fn boot_rows(&self) -> Option<Vec<SessionRow>> {
        let mut wait = RETRY_MIN;
        while self.host.store().any_active() {
            if let Some(rows) = self.host.rows().await { return Some(rows); }
            let next = (wait * 2).min(RETRY_MAX);
            // A subida normal leva alguns segundos para ter lista: só a demora vai ao diário, uma vez.
            if next == RETRY_MAX && wait != RETRY_MAX {
                self.host.diag("loop.boot_resume_falhou", "loops", "list_unavailable", "lista indisponível na subida; a retomada dos loops espera a próxima leitura");
            }
            tokio::time::sleep(wait).await;
            wait = next;
        }
        None
    }

    async fn resume(self: &Arc<Self>, rows: Vec<SessionRow>) {
        let live: HashMap<String, SessionRow> = rows.into_iter().map(|r| (super::store::file_stem(&r.name), r)).collect();
        let store = self.host.store();
        for stem in store.stems() {
            let row = {
                let _one = loop_lock(&stem).await;
                if !store.get(&stem).is_some_and(|d| is_active(&d)) { continue; }
                let Some(row) = live.get(&stem) else {
                    let env = HostEnv { host: &*self.host, name: &stem };
                    if let Err(e) = super::tick::end(&store, &stem, "failed", "sessão morta no boot", &env) {
                        self.host.diag("loop.boot_resume_falhou", &stem, &format!("{:?}", e.kind()), "loop de sessão morta não foi encerrado");
                    }
                    continue;
                };
                row.clone()
            };
            if row.state != "idle" || !self.supports_loop(&row) { continue; }
            match key_of(&row) {
                Some(sid) if lock(&self.turned).as_ref().is_some_and(|turned| turned.contains(&sid)) => {}
                Some(sid) => self.arm(sid, self.host.now()),
                // Sem conversa gravada não há transição que a cancele.
                None => { let me = self.clone(); tokio::spawn(async move { me.tick(row).await }); }
            }
        }
    }
}

/// O fim do loop visto pela subida: só o relógio e o aviso.
struct HostEnv<'a> { host: &'a dyn Host, name: &'a str }

impl super::tick::Env for HostEnv<'_> {
    fn now(&self) -> f64 { self.host.now() }
    fn automations(&self) -> Result<bool, &'static str> { self.host.automations() }
    fn branch(&self) -> Option<String> { None }
    fn entry_delivered(&self, _id: Option<String>) -> BoxFuture<'_, Option<bool>> { Box::pin(async { None }) }
    fn run_check(&self, _cmd: String) -> BoxFuture<'_, (i64, String)> { Box::pin(async { (super::check::UNRUNNABLE, String::new()) }) }
    fn last_assistant(&self) -> BoxFuture<'_, Option<String>> { Box::pin(async { None }) }
    fn enqueue(&self, _text: String) -> BoxFuture<'_, Result<(), String>> { Box::pin(async { Err("boot".into()) }) }
    fn notify(&self, status: &str, reason: &str) { self.host.notify(self.name, status, reason); }
}

/// Revalida a seleção sob o mesmo ingresso que impede troca de vida durante a conferência.
async fn enter_tick<F>(gates: &crate::runtime::ingress::IngressGates, expected: &SessionRow, current: F)
    -> Result<(crate::runtime::ingress::IngressPass, SessionRow), &'static str>
where F: std::future::Future<Output = Result<Option<SessionRow>, &'static str>> {
    let pass = gates.enter(&expected.name, Duration::ZERO).await.map_err(|_| "session_transfer_busy")?;
    let row = current.await?.ok_or("loop_life_changed")?;
    if row.provider != "claude" { return Err("loop_provider_unsupported"); }
    if expected.lifecycle_id.as_deref().is_none_or(str::is_empty) || row.lifecycle_id.as_deref().is_none_or(str::is_empty) {
        return Err("loop_life_unavailable");
    }
    if row.name != expected.name || row.lifecycle_id != expected.lifecycle_id || row.jsonl != expected.jsonl {
        return Err("loop_life_changed");
    }
    Ok((pass, row))
}

const LIST_UNAVAILABLE: &str = "loop_list_unavailable";

/// O servidor de verdade.
pub struct Live { pub st: Arc<AppState> }

fn key_of(row: &SessionRow) -> Option<String> { row.jsonl.as_deref().map(crate::locate::session_key) }

impl Host for Live {
    fn terminal_live(&self, name: &str) -> Option<crate::runtime::protocol::LiveReceiver> {
        self.st.state.runtime.get().map(|runtime| runtime.live(name))
    }
    fn store(&self) -> Store { super::store(&self.st) }
    fn guard<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, Result<(crate::runtime::ingress::IngressPass, SessionRow), &'static str>> {
        Box::pin(async move {
            let runtime = self.st.state.runtime.get().ok_or("runtime_unavailable")?;
            let current = async { super::fresh_row(&self.st, &row.name).await.map_err(|_| LIST_UNAVAILABLE) };
            enter_tick(runtime.ingress(), row, current).await
        })
    }
    fn row_by_sid<'a>(&'a self, sid: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, &'static str>> {
        Box::pin(async move {
            let mut unknown = false;
            for fresh in [false, true] {
                let read = if fresh { self.st.list.refresh().await } else { self.st.list.snapshot().await };
                let produced = read.map_err(|e| e.code)?;
                if let Some(row) = produced.rows.iter().find(|r| key_of(r).as_deref() == Some(sid)) { return Ok(Some(row.clone())); }
                unknown = produced.facts.unknown;
            }
            // Sem os fatos, sessão viva pode faltar: a ausência não vale.
            if unknown { Err("list_facts_unknown") } else { Ok(None) }
        })
    }
    fn rows(&self) -> BoxFuture<'_, Option<Vec<SessionRow>>> {
        Box::pin(async move {
            let produced = self.st.list.snapshot().await.ok()?;
            // Sem os fatos, sessão viva pode faltar: não dá para dizer quem morreu.
            (!produced.facts.unknown).then(|| produced.rows.to_vec())
        })
    }
    fn just_sent<'a>(&'a self, name: &'a str, since: f64) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let Some(runtime) = self.st.state.runtime.get() else { return false };
            let id = format!("loop-load:{}", crate::mods::state::random_hex(8));
            let Ok(Value::Array(rows)) = runtime.queue_action(name, id, crate::runtime::queue::Action::Load).await else { return false };
            // Margem para o relógio do hook e o do servidor.
            rows.iter().any(|r| ["claimed_ts", "dispatched_ts"].iter().any(|k| r[*k].as_f64().is_some_and(|t| t >= since - 1.0)))
        })
    }
    fn tick(&self, row: SessionRow) -> BoxFuture<'static, bool> {
        let st = self.st.clone();
        Box::pin(async move {
            let name = row.name.clone();
            let host = Live { st: st.clone() };
            let (pass, row) = match host.guard(&row).await {
                Ok(guarded) => guarded,
                Err(code) => {
                    st.diag.report("loop.tick_refused", &name, code, "tique recusado; vínculo preservado");
                    return code != LIST_UNAVAILABLE;
                }
            };
            let env = super::Live { st: st.clone(), row, pass };
            if let Err(e) = super::tick::run_tick(&super::store(&st), &name, &env).await {
                let code = e.get_ref().and_then(|error| error.downcast_ref::<super::ConfigFailure>())
                    .map_or_else(|| format!("{:?}", e.kind()), |error| error.0.into());
                st.diag.report("loop.tick_failed", &name, &code, "volta do loop interrompida; trabalho preservado");
            }
            true
        })
    }
    fn automations(&self) -> Result<bool, &'static str> { super::automations(&self.st) }
    fn deliver<'a>(&'a self, target: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            // A rota de encadeamento só aceita o dono.
            let message = crate::session_write::message_source::MessageContext::automation(&self.st, true);
            message.scope(crate::session_write::input::deliver_text(&self.st, target, text)).await
                .map_err(|d| d["code"].as_str().unwrap_or("erro_envio_falhou_desconhecida").to_owned())
        })
    }
    fn notify(&self, name: &str, status: &str, reason: &str) { super::notify(&self.st, name, status, reason); }
    fn now(&self) -> f64 { crate::nav_requests::now() }
    fn diag(&self, event: &'static str, key: &str, code: &str, reason: &'static str) {
        tracing::warn!(code, session = key, "{reason}");
        self.st.diag.report(event, key, code, reason);
    }
}

/// Liga o vigia do loop e do `then`; vive enquanto os `JoinHandle` não forem abortados.
pub fn start(st: Arc<AppState>) -> Vec<tokio::task::JoinHandle<()>> {
    if st.state.runtime.get().is_none() { return Vec::new(); }
    let watcher = Watcher::new(Arc::new(Live { st }), SETTLE);
    let mut rx = crate::push::subscribe();
    let w = watcher.clone();
    let events = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => w.on_event(ev),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(code = "loop_turns_lagged", perdidas = n, "loop: transições de turno perdidas");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
    let boot = tokio::spawn(async move { watcher.boot().await });
    vec![events, boot]
}

#[cfg(test)]
mod tests;
