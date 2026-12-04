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
    ChannelHub, ExtChannelHandle, ExtSink, ExternalPane, GroupSummary, SessionSummary, UiPolicy,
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
        let handle = ExtChannelHandle::start(home, token, sink)?;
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

#[derive(Default)]
struct SnapshotCache {
    /// Último snapshot válido observado pelo bridge ou pelo sink; evita tratar erro do `ListHub` como lista vazia.
    last_valid: Mutex<Option<(Vec<SessionSummary>, Vec<GroupSummary>)>>,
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
    fn prime_snapshot(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.hub.observe().rows().is_some()
                || self.cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner).is_some()
            {
                return;
            }
            // Partida fria: desperta o `ListHub` e aguarda um snapshot real antes de responder `Registered` (ou erro).
            let _internal = self.hub.subscribe_internal(&self.list, &self.devices, &self.diag);
            let mut observer = self.hub.observe();
            let deadline = tokio::time::sleep(COLD_SNAPSHOT_WAIT);
            tokio::pin!(deadline);
            loop {
                if let Some(rows) = observer.rows_and_update() {
                    let snap = build_snapshot(&rows, &self.mods);
                    *self.cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = Some(snap);
                    return;
                }
                tokio::select! {
                    biased;
                    _ = &mut deadline => return,
                    changed = observer.changed() => {
                        if changed.is_err() { return; }
                    }
                }
            }
        })
    }

    fn snapshot(&self) -> Option<(Vec<SessionSummary>, Vec<GroupSummary>)> {
        if let Some(rows) = self.hub.observe().rows() {
            let snap = build_snapshot(&rows, &self.mods);
            *self.cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = Some(snap.clone());
            return Some(snap);
        }
        self.cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner).clone()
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

    fn toast(&self, plugin_id: &str, session: &str, text: &str, timeout_ms: u64) {
        self.mods.external_toast(session, plugin_id, text, timeout_ms);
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
                if prev.state == "working" && next.state != "working" {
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
        // Sem assinante conectado: ocioso, sem manter o produtor da lista acordado.
        prev_sessions.clear();
        prev_groups.clear();
        *cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = None;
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

        // Enquanto houver pelo menos um assinante externo, acompanha o `ListHub` por assinatura interna.
        let _internal = deps.hub.subscribe_internal(&deps.list, &deps.devices, &deps.diag);
        let mut observer = deps.hub.observe();
        if let Some(rows) = observer.rows_and_update() {
            let (s, g) = build_snapshot(&rows, &deps.mods);
            *cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = Some((s.clone(), g.clone()));
            let next_sessions: BTreeMap<String, SessionSummary> =
                s.into_iter().map(|item| (item.name.clone(), item)).collect();
            let next_groups: BTreeMap<String, GroupSummary> =
                g.into_iter().map(|item| (item.id.clone(), item)).collect();
            // Difunde contra `prev` vazio para não perder sessões abertas entre `snapshot()` e o despertar do `ListHub`.
            for (event, payload) in diff_snapshots(&prev_sessions, &next_sessions, &prev_groups, &next_groups) {
                hub.broadcast_event(event, payload);
            }
            prev_sessions = next_sessions;
            prev_groups = next_groups;
        } else {
            prev_sessions.clear();
            prev_groups.clear();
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
                    let Some(rows) = observer.rows_and_update() else { continue };
                    let (s, g) = build_snapshot(&rows, &deps.mods);
                    *cache.last_valid.lock().unwrap_or_else(PoisonError::into_inner) = Some((s.clone(), g.clone()));
                    let next_sessions: BTreeMap<String, SessionSummary> =
                        s.into_iter().map(|item| (item.name.clone(), item)).collect();
                    let next_groups: BTreeMap<String, GroupSummary> =
                        g.into_iter().map(|item| (item.id.clone(), item)).collect();
                    for (event, payload) in diff_snapshots(&prev_sessions, &next_sessions, &prev_groups, &next_groups) {
                        hub.broadcast_event(event, payload);
                    }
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
    }
}
