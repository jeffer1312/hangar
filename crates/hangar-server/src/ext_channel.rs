//! Ponte entre o canal IPC externo (`hangar-ext-channel`) e o estado do `hangar-server`
//! (`Mods` e `ListHub`). Contrato 100% genérico: sem acoplamento a nenhum serviço consumidor.
use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hangar_api::session::SessionRow;
use hangar_ext_channel::{
    ChannelHub, ExtChannelHandle, ExtSink, ExternalPane, GroupSummary, PrimeGuard, SessionSummary, ToastKind, UiPolicy,
};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::devices::Registry;
use crate::diag::DiagClient;
use crate::list::bridge::ListBridge;
use crate::list::hub::ListHub;
use crate::mods::state::{ExternalUi, Mods, TerminalPane};

/// Dependências do canal IPC externo, desacopladas do `AppState` inteiro.
#[derive(Clone)]
pub struct ExtDeps {
    pub home: PathBuf,
    pub auth_token: String,
    pub hub: Arc<ListHub>,
    pub list: Arc<ListBridge>,
    pub devices: Arc<Registry>,
    pub diag: DiagClient,
    pub mods: Mods,
}

/// Supervisor em execução do canal IPC externo e do difusor de eventos de sessão/grupo.
pub struct Running {
    handle: ExtChannelHandle,
    stop_tx: watch::Sender<bool>,
    bridge_task: tokio::task::JoinHandle<()>,
}

impl Running {
    /// Sobe o canal IPC externo em `~/.hangar/run/` e inicia a ponte de eventos da lista de sessões.
    ///
    /// # Errors
    ///
    /// Devolve [`hangar_ext_channel::ChannelError`] se não conseguir abrir o transporte IPC ou gravar o arquivo de descoberta.
    pub fn start(deps: ExtDeps) -> Result<Self, hangar_ext_channel::ChannelError> {
        let home = deps.home.clone();
        let token = deps.auth_token.clone();
        let cache = Arc::new(SnapshotCache::default());
        let sink = Arc::new(ServerSink {
            hub: deps.hub.clone(),
            list: deps.list.clone(),
            devices: deps.devices.clone(),
            diag: deps.diag.clone(),
            mods: deps.mods.clone(),
            cache: cache.clone(),
        });
        let handle = ExtChannelHandle::start(home, token, sink, deps.list.floats.clone())?;
        let hub = handle.hub().clone();
        let (stop_tx, stop_rx) = watch::channel(false);
        let bridge_task = tokio::spawn(run_event_bridge(deps, hub, cache, stop_rx));
        Ok(Self { handle, stop_tx, bridge_task })
    }

    /// Encerra a ponte de eventos, fecha o listener IPC e remove `ext-channel.json` e o socket.
    pub async fn stop(self) {
        let _ = self.stop_tx.send(true);
        let _ = self.bridge_task.await;
        self.handle.shutdown().await;
    }
}

const COLD_SNAPSHOT_WAIT: Duration = Duration::from_secs(3);

type Snapshot = (Vec<SessionSummary>, Vec<GroupSummary>);

#[derive(Default)]
struct SnapshotCache {
    /// Serializa a leitura do `ListHub` com a gravação do último snapshot válido, impedindo regressões.
    last_valid: Mutex<Option<Snapshot>>,
    /// O último snapshot lido para um `Registered`: linha de base da ponte quando ela acorda, imune ao `clear`.
    delivered: Mutex<Option<Snapshot>>,
}

impl SnapshotCache {
    fn refresh_from_hub(&self, hub: &ListHub, mods: &Mods) -> Option<Snapshot> {
        let mut guard = self.last_valid.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rows) = hub.observe().rows() {
            let snap = build_snapshot(&rows, mods);
            *guard = Some(snap.clone());
            return Some(snap);
        }
        guard.clone()
    }

    fn record_from_observer(&self, observer: &mut crate::list::hub::PassiveObserver, mods: &Mods) -> Option<Snapshot> {
        let mut guard = self.last_valid.lock().unwrap_or_else(PoisonError::into_inner);
        let rows = observer.rows_and_update()?;
        let snap = build_snapshot(&rows, mods);
        *guard = Some(snap.clone());
        Some(snap)
    }

    fn mark_delivered(&self, snap: &Snapshot) {
        *self.delivered.lock().unwrap_or_else(PoisonError::into_inner) = Some(snap.clone());
    }

    fn take_delivered(&self) -> Option<Snapshot> {
        self.delivered.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn clear(&self) {
        *self.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

struct ServerSink {
    hub: Arc<ListHub>,
    list: Arc<ListBridge>,
    devices: Arc<Registry>,
    diag: DiagClient,
    mods: Mods,
    cache: Arc<SnapshotCache>,
}

impl ExtSink for ServerSink {
    fn prime_snapshot(&self) -> Pin<Box<dyn Future<Output = Option<PrimeGuard>> + Send + '_>> {
        Box::pin(async move {
            // A assinatura segura o `ListHub` acordado até o registro ler o snapshot: sem ela, a ponte ociosa
            // pode limpar o cache e o produtor parar entre o aquecimento e o `snapshot()`.
            let internal = self.hub.subscribe_internal(&self.list, &self.devices, &self.diag);
            let guard: PrimeGuard = Box::new(internal);
            if self.cache.refresh_from_hub(&self.hub, &self.mods).is_some() {
                return Some(guard);
            }
            // Partida fria: aguarda um snapshot real antes de responder `Registered` (ou erro).
            let mut observer = self.hub.observe();
            let deadline = tokio::time::sleep(COLD_SNAPSHOT_WAIT);
            tokio::pin!(deadline);
            loop {
                if self.cache.record_from_observer(&mut observer, &self.mods).is_some() {
                    return Some(guard);
                }
                tokio::select! {
                    biased;
                    _ = &mut deadline => return Some(guard),
                    changed = observer.changed() => {
                        if changed.is_err() { return Some(guard); }
                    }
                }
            }
        })
    }

    fn snapshot(&self) -> Option<Snapshot> {
        let snap = self.cache.refresh_from_hub(&self.hub, &self.mods)?;
        self.cache.mark_delivered(&snap);
        Some(snap)
    }

    fn publish_ui(
        &self,
        plugin_id: &str,
        policy: UiPolicy,
        session: &str,
        above: Option<Value>,
        context_card: Option<Value>,
        panes: Vec<ExternalPane>,
        shown_id: Option<String>,
        caps: Vec<String>,
    ) {
        let converted: Vec<TerminalPane> = panes
            .into_iter()
            .map(|p| TerminalPane {
                id: p.id,
                title: p.title,
                placement: p.placement,
                columns: p.columns,
                tree: p.tree,
                data: p.data,
            })
            .collect();
        self.mods.external_ui(
            session,
            plugin_id,
            ExternalUi { policy, above, context_card, panes: converted, shown_id, caps },
        );
    }

    fn clear_ui(&self, plugin_id: &str, session: &str) {
        self.mods.external_clear(session, plugin_id);
    }

    fn clear_plugin(&self, plugin_id: &str) {
        self.mods.external_clear_plugin(plugin_id);
    }

    fn toast(&self, plugin_id: &str, session: &str, text: &str, timeout_ms: u64, kind: ToastKind) {
        match kind {
            ToastKind::ActionError | ToastKind::Blocked => {
                self.mods.external_toast(session, plugin_id, text, timeout_ms);
            }
            // Aviso informativo/status transitório (ex.: reconexão) vai só ao diário e log, nunca à tela.
            ToastKind::Info => {
                tracing::info!(plugin = %plugin_id, session = %session, "aviso informativo de plugin externo mantido no log");
                self.diag.report("rust.ext_channel", session, "ext_toast_info", "aviso informativo de plugin externo");
            }
        }
    }
}

/// Converte linhas do `ListHub` em resumos de sessão e grupo (sem texto de conversa).
pub(crate) fn build_snapshot(rows: &[SessionRow], mods: &Mods) -> (Vec<SessionSummary>, Vec<GroupSummary>) {
    let mut sessions = Vec::with_capacity(rows.len());
    let mut groups: BTreeMap<String, GroupSummary> = BTreeMap::new();
    for row in rows {
        let native_plugins = mods.native_plugins(&row.name);
        let group_id = row.pair_gid.clone();
        if let Some(gid) = group_id.as_ref() {
            let entry = groups.entry(gid.clone()).or_insert_with(|| GroupSummary {
                id: gid.clone(),
                task: row.pair_task.clone(),
                members: Vec::new(),
            });
            if entry.task.is_none() && row.pair_task.is_some() {
                entry.task = row.pair_task.clone();
            }
            entry.members.push(row.name.clone());
        }
        sessions.push(SessionSummary {
            name: row.name.clone(),
            lifecycle_id: row.lifecycle_id.clone(),
            provider: row.provider.clone(),
            cwd: row.cwd.clone(),
            branch: row.branch.clone(),
            state: row.state.clone(),
            headless: row.headless,
            group: group_id,
            native_plugins,
        });
    }
    (sessions, groups.into_values().collect())
}

/// A UI externa de uma sessão que saiu da lista não passa a outra sessão aberta depois com o mesmo nome.
fn forget_closed(mods: &Mods, prev: &BTreeMap<String, SessionSummary>, next: &BTreeMap<String, SessionSummary>) {
    for name in prev.keys().filter(|name| !next.contains_key(*name)) {
        mods.external_forget_session(name);
    }
}

/// Calcula os eventos de diferença entre dois snapshots consecutivos.
pub(crate) fn diff_snapshots(
    prev_sessions: &BTreeMap<String, SessionSummary>,
    next_sessions: &BTreeMap<String, SessionSummary>,
    prev_groups: &BTreeMap<String, GroupSummary>,
    next_groups: &BTreeMap<String, GroupSummary>,
) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    for (name, next) in next_sessions {
        match prev_sessions.get(name) {
            None => events.push(("session.opened", json!(next))),
            Some(prev) if prev != next => {
                events.push(("session.updated", json!(next)));
                if prev.lifecycle_id == next.lifecycle_id && prev.state == "working" && next.state != "working" {
                    events.push((
                        "turn.finished",
                        json!({"name": next.name, "state": next.state, "provider": next.provider}),
                    ));
                }
            }
            Some(_) => {}
        }
    }
    for (name, prev) in prev_sessions {
        if !next_sessions.contains_key(name) {
            events.push((
                "session.closed",
                json!({"name": prev.name, "lifecycle_id": prev.lifecycle_id, "provider": prev.provider}),
            ));
        }
    }
    for (id, next) in next_groups {
        if prev_groups.get(id) != Some(next) {
            events.push(("group.changed", json!(next)));
        }
    }
    for id in prev_groups.keys() {
        if !next_groups.contains_key(id) {
            events.push(("group.changed", json!({"id": id, "task": null, "members": []})));
        }
    }
    events
}

async fn run_event_bridge(
    deps: ExtDeps,
    hub: ChannelHub,
    cache: Arc<SnapshotCache>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut subs = hub.subscriber_count();
    let mut prev_sessions: BTreeMap<String, SessionSummary> = BTreeMap::new();
    let mut prev_groups: BTreeMap<String, GroupSummary> = BTreeMap::new();

    loop {
        // Sem assinante conectado: ocioso, sem manter o produtor da lista acordado. Quem já se registrou de novo
        // mantém o snapshot que recebeu como linha de base.
        prev_sessions.clear();
        prev_groups.clear();
        if *subs.borrow_and_update() == 0 {
            cache.clear();
        }
        while *subs.borrow_and_update() == 0 {
            tokio::select! {
                biased;
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() { return; }
                }
                res = subs.changed() => {
                    if res.is_err() { return; }
                }
            }
        }

        // Semeia a linha de base com o snapshot já entregue no `Registered` para emitir `session.closed`
        // caso alguma sessão tenha fechado entre o registro e a primeira observação da ponte.
        if let Some((s, g)) = cache.take_delivered() {
            prev_sessions = s.into_iter().map(|item| (item.name.clone(), item)).collect();
            prev_groups = g.into_iter().map(|item| (item.id.clone(), item)).collect();
        }

        // Enquanto houver pelo menos um assinante externo, acompanha o `ListHub` por assinatura interna.
        let _internal = deps.hub.subscribe_internal(&deps.list, &deps.devices, &deps.diag);
        let mut observer = deps.hub.observe();
        if let Some((s, g)) = cache.record_from_observer(&mut observer, &deps.mods) {
            let next_sessions: BTreeMap<String, SessionSummary> =
                s.into_iter().map(|item| (item.name.clone(), item)).collect();
            let next_groups: BTreeMap<String, GroupSummary> =
                g.into_iter().map(|item| (item.id.clone(), item)).collect();
            for (event, payload) in diff_snapshots(&prev_sessions, &next_sessions, &prev_groups, &next_groups) {
                hub.broadcast_event(event, payload);
            }
            forget_closed(&deps.mods, &prev_sessions, &next_sessions);
            prev_sessions = next_sessions;
            prev_groups = next_groups;
        }

        while *subs.borrow() > 0 {
            tokio::select! {
                biased;
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() { return; }
                }
                res = subs.changed() => {
                    if res.is_err() { return; }
                }
                changed = observer.changed() => {
                    if changed.is_err() {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        break;
                    }
                    let Some((s, g)) = cache.record_from_observer(&mut observer, &deps.mods) else { continue };
                    let next_sessions: BTreeMap<String, SessionSummary> =
                        s.into_iter().map(|item| (item.name.clone(), item)).collect();
                    let next_groups: BTreeMap<String, GroupSummary> =
                        g.into_iter().map(|item| (item.id.clone(), item)).collect();
                    for (event, payload) in diff_snapshots(&prev_sessions, &next_sessions, &prev_groups, &next_groups) {
                        hub.broadcast_event(event, payload);
                    }
                    forget_closed(&deps.mods, &prev_sessions, &next_sessions);
                    prev_sessions = next_sessions;
                    prev_groups = next_groups;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(name: &str, state: &str, branch: Option<&str>) -> SessionSummary {
        SessionSummary {
            name: name.into(),
            lifecycle_id: Some(format!("k:{name}")),
            provider: "antigravity".into(),
            cwd: Some("/work".into()),
            branch: branch.map(str::to_owned),
            state: state.into(),
            headless: true,
            group: None,
            native_plugins: Vec::new(),
        }
    }

    #[test]
    fn diff_emits_opened_updated_turn_finished_closed_and_group_changed() {
        let mut prev_s = BTreeMap::new();
        prev_s.insert("a".into(), summary("a", "working", Some("main")));
        prev_s.insert("b".into(), summary("b", "idle", Some("main")));

        let mut next_s = BTreeMap::new();
        next_s.insert("a".into(), summary("a", "idle", Some("feat-1")));
        next_s.insert("c".into(), summary("c", "idle", Some("main")));

        let mut prev_g = BTreeMap::new();
        prev_g.insert("g1".into(), GroupSummary { id: "g1".into(), task: Some("T1".into()), members: vec!["a".into()] });
        let next_g = BTreeMap::new();

        let events = diff_snapshots(&prev_s, &next_s, &prev_g, &next_g);
        let names: Vec<&str> = events.iter().map(|(ev, _)| *ev).collect();
        assert!(names.contains(&"session.updated"));
        assert!(names.contains(&"turn.finished"));
        assert!(names.contains(&"session.opened"));
        assert!(names.contains(&"session.closed"));
        assert!(names.contains(&"group.changed"));

        // Troca de vida (`lifecycle_id` diferente) no mesmo nome não pode emitir `turn.finished`.
        let mut life_prev = BTreeMap::new();
        life_prev.insert("s".into(), SessionSummary { lifecycle_id: Some("k:life1".into()), ..summary("s", "working", Some("main")) });
        let mut life_next = BTreeMap::new();
        life_next.insert("s".into(), SessionSummary { lifecycle_id: Some("k:life2".into()), ..summary("s", "idle", Some("main")) });
        let life_events = diff_snapshots(&life_prev, &life_next, &BTreeMap::new(), &BTreeMap::new());
        assert!(life_events.iter().any(|(ev, _)| *ev == "session.updated"));
        assert!(!life_events.iter().any(|(ev, _)| *ev == "turn.finished"));
    }
}
