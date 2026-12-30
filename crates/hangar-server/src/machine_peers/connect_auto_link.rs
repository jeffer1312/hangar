//! Ligação automática das máquinas online da mesma conta do Connect no `peers.json`.
//!
//! Roda por evento (Connect chegou em `ready` ou a lista de máquinas da conta foi lida), sem
//! varredura periódica. Respeita qualquer entrada já presente no `peers.json` (inclusive
//! `enabled: false`) e máquinas removidas manualmente (`peers-removed.json`).
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::Service;
use super::store::{Book, Store, valid_id};
use crate::connect::ConnectError;
use crate::connect::config::valid_label;
use crate::connect::peers::{AccountMachine, HandoverOutcome, Links, PendingHandover, account_machines};
use crate::connect::state::Linked;
use crate::routes::AppState;

/// Máquina que falhou no auto-link espera isto antes de nova tentativa automática.
const COOLDOWN: Duration = Duration::from_secs(600);

type Key = (PathBuf, String);

enum State {
    Running { token: u64, cancelled: Arc<AtomicBool>, done: watch::Receiver<bool> },
    /// Reserva mantida enquanto `link_peer` passa de `acquire_manual` para `Links::begin`.
    Manual,
    FailedAt(Instant),
}

impl State {
    fn busy(&self, now: Instant) -> bool {
        match self {
            State::Running { .. } | State::Manual => true,
            State::FailedAt(at) => now.saturating_duration_since(*at) < COOLDOWN,
        }
    }
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn states() -> MutexGuard<'static, HashMap<Key, State>> {
    static STATES: OnceLock<Mutex<HashMap<Key, State>>> = OnceLock::new();
    STATES.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn pending_rollbacks() -> MutexGuard<'static, HashMap<Key, String>> {
    static PENDING: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    PENDING.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn pending_handovers() -> MutexGuard<'static, HashMap<Key, PendingHandover>> {
    static HANDOVERS: OnceLock<Mutex<HashMap<Key, PendingHandover>>> = OnceLock::new();
    HANDOVERS.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn rollback_local(st: &AppState, store: &Store, id: &str, token: &str) {
    match store.remove_if_token(id, token) {
        Ok(_) => { pending_rollbacks().remove(&(store.path.clone(), id.to_owned())); }
        Err(error) => {
            pending_rollbacks().insert((store.path.clone(), id.to_owned()), token.to_owned());
            tracing::warn!(code = "connect.peer_auto_link_failed", reason = error.code, peer = %id, "falha ao desfazer entrada local do auto-link: {}", error.msg);
            st.diag.report_with("connect.peer_auto_link_failed", "", error.code, "falha ao desfazer entrada local após auto-link", json!({"peer": id}));
        }
    }
}

fn retry_pending_rollbacks(store: &Store) {
    let entries: Vec<(String, String)> = pending_rollbacks().iter()
        .filter(|((path, _), _)| *path == store.path)
        .map(|((_, id), token)| (id.clone(), token.clone()))
        .collect();
    for (id, token) in entries {
        if store.remove_if_token(&id, &token).is_ok() {
            let mut map = pending_rollbacks();
            let key = (store.path.clone(), id);
            if map.get(&key).is_some_and(|cur| cur == &token) {
                map.remove(&key);
            }
        }
    }
}

struct Slot { key: Key, token: u64, cancelled: Arc<AtomicBool>, done: watch::Sender<bool> }

impl Slot {
    fn claim_inner(path: &Path, id: &str, ui_links: &Links, ignore_cooldown: bool) -> Option<Self> {
        let mut states = states();
        if ui_links.in_progress(id) {
            return None;
        }
        let key = (path.to_path_buf(), id.to_owned());
        let busy = states.get(&key).is_some_and(|state| match state {
            State::Running { .. } | State::Manual => true,
            State::FailedAt(_) if ignore_cooldown => false,
            State::FailedAt(_) => state.busy(Instant::now()),
        });
        if busy {
            return None;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let cancelled = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = watch::channel(false);
        states.insert(key.clone(), State::Running { token, cancelled: cancelled.clone(), done: done_rx });
        Some(Self { key, token, cancelled, done: done_tx })
    }

    fn claim(path: &Path, id: &str, ui_links: &Links) -> Option<Self> { Self::claim_inner(path, id, ui_links, false) }

    fn claim_reconcile(path: &Path, id: &str, ui_links: &Links) -> Option<Self> { Self::claim_inner(path, id, ui_links, true) }

    fn finish(mut self, failed: bool) {
        let key = std::mem::take(&mut self.key);
        let mut states = states();
        if matches!(states.get(&key), Some(State::Running { token, .. }) if *token == self.token) {
            if failed {
                states.insert(key, State::FailedAt(Instant::now()));
            } else {
                states.remove(&key);
            }
        }
        drop(states);
        let _ = self.done.send(true);
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.key.1.is_empty() {
            let mut states = states();
            if matches!(states.get(&self.key), Some(State::Running { token, .. }) if *token == self.token) {
                states.remove(&self.key);
            }
        }
        let _ = self.done.send(true);
    }
}

/// Guarda da reserva manual: bloqueia qualquer `Slot` automático enquanto `link_peer` chama `Links::begin`.
pub struct ManualGuard { key: Key }

impl Drop for ManualGuard {
    fn drop(&mut self) {
        let mut map = states();
        if matches!(map.get(&self.key), Some(State::Manual)) {
            map.remove(&self.key);
        }
    }
}

/// Cancela qualquer auto-link em curso ou espera de falha e reserva atomicamente o slot para a ligação manual.
/// Retorna `None` se outra reserva manual estiver ativa ou o auto-link não encerrar dentro do prazo.
pub async fn acquire_manual(path: &Path, id: &str) -> Option<ManualGuard> {
    let key = (path.to_path_buf(), id.to_owned());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let wait = {
            let mut map = states();
            match map.get(&key) {
                Some(State::Running { cancelled, done, .. }) => {
                    cancelled.store(true, Ordering::Release);
                    Some(done.clone())
                }
                Some(State::Manual) => return None,
                Some(State::FailedAt(_)) | None => {
                    map.insert(key.clone(), State::Manual);
                    None
                }
            }
        };
        pending_handovers().remove(&key);
        let Some(mut done) = wait else {
            return Some(ManualGuard { key });
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || tokio::time::timeout(remaining, done.wait_for(|finished| *finished)).await.is_err() {
            return None;
        }
    }
}

#[cfg(test)]
fn start_cancel(path: &Path, id: &str) -> Option<watch::Receiver<bool>> {
    let key = (path.to_path_buf(), id.to_owned());
    let wait = {
        let mut map = states();
        match map.get(&key) {
            Some(State::Running { cancelled, done, .. }) => {
                cancelled.store(true, Ordering::Release);
                Some(done.clone())
            }
            Some(State::FailedAt(_)) => {
                map.remove(&key);
                None
            }
            Some(State::Manual) | None => None,
        }
    };
    pending_handovers().remove(&key);
    wait
}

/// Dispara o auto-link das máquinas online da conta que ainda não estão no `peers.json`.
pub fn spawn(st: &Arc<AppState>, machines: Option<Vec<AccountMachine>>) {
    tokio::spawn(run(st.clone(), machines));
}

async fn run(st: Arc<AppState>, machines: Option<Vec<AccountMachine>>) {
    let Ok(service) = Service::from_state(&st) else { return };
    let Ok(Some(linked)) = st.connect_supervisor.read_linked().await else { return };
    let server_id = st.current_server_id();
    if server_id.is_empty() {
        return;
    }
    let machines = match machines {
        Some(machines) => machines,
        None => match account_machines(&linked).await {
            Ok(machines) => machines,
            Err(_) => return,
        },
    };
    let store = service.store.clone();
    reconcile_pending_handovers(&st, &linked, &store).await;
    let (read_store, read_linked, read_id, read_machines) = (store.clone(), linked.clone(), server_id.clone(), machines);
    let pending = match tokio::task::spawn_blocking(move || {
        retry_pending_rollbacks(&read_store);
        // Ilegível nunca vira lista vazia: não grava por cima de um `peers.json` quebrado.
        let book = read_store.read().ok()?;
        Some(candidates(&book, &read_store, &read_linked, &read_id, &read_machines))
    }).await {
        Ok(Some(list)) => list,
        _ => return,
    };
    let ui_links = st.connect_supervisor.peer_links();
    for machine in pending {
        let Some(slot) = Slot::claim(&store.path, &machine.machine_id, &ui_links) else { continue };
        let (st, linked, store) = (st.clone(), linked.clone(), store.clone());
        tokio::spawn(async move {
            let cancelled = slot.cancelled.clone();
            let mut linker = crate::connect::routes::peer_linker(&st, linked, store.clone(), None, true).await;
            // O auto-link não polui a tabela de cliques manuais da tela do Connect quando falha em segundo plano.
            linker.links = Links::default();
            linker.cancel = Some(cancelled.clone());
            let (save_st, save_store, save_cancelled) = (st.clone(), store.clone(), cancelled.clone());
            linker.save = Arc::new(move |entry: &Value| {
                if save_cancelled.load(Ordering::Acquire) {
                    return Err(ConnectError::new(StatusCode::CONFLICT, "connect_peer_cancelled", "a ligação automática foi cancelada"));
                }
                let mut asked = entry.clone();
                asked["auto"] = json!(true);
                save_store.put_if_absent(&asked, entry["connect_return_device"].as_str()).map(|_| ()).map_err(|failure| {
                    // Em Unix, `atomic_write` pode falhar no `sync_all` do diretório depois de já ter publicado o arquivo.
                    if failure.code != "peers_already_exists" && failure.code != "peers_removed"
                        && let (Some(id), Some(token)) = (entry["id"].as_str(), entry["token"].as_str())
                    {
                        rollback_local(&save_st, &save_store, id, token);
                    }
                    ConnectError::new(StatusCode::from_u16(failure.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), failure.code, failure.msg)
                })
            });
            let (rollback_st, rollback_store) = (st.clone(), store.clone());
            linker.rollback = Some(Arc::new(move |entry: &Value| {
                if let (Some(id), Some(token)) = (entry["id"].as_str(), entry["token"].as_str()) {
                    rollback_local(&rollback_st, &rollback_store, id, token);
                }
            }));
            let (pending_path, pending_id, pending_cancelled) = (store.path.clone(), machine.machine_id.clone(), cancelled.clone());
            linker.on_ambiguous_handover = Some(Arc::new(move |pending| {
                let mut map = pending_handovers();
                if !pending_cancelled.load(Ordering::Acquire) {
                    map.insert((pending_path.clone(), pending_id.clone()), pending);
                }
            }));
            let id = machine.machine_id.clone();
            match linker.link_machine(&machine).await {
                Ok(_) => {
                    slot.finish(false);
                    tracing::info!(code = "connect.peer_auto_linked", peer = %id, "máquina '{id}' da conta ligada automaticamente");
                }
                Err(failure) if cancelled.load(Ordering::Acquire) => {
                    pending_handovers().remove(&(store.path.clone(), id));
                    drop(slot);
                    let _ = failure;
                }
                Err(failure) => {
                    slot.finish(true);
                    tracing::warn!(code = "connect.peer_auto_link_failed", reason = failure.code, peer = %id, "auto-link com '{id}' não concluiu: {}", failure.msg);
                    st.diag.report_with("connect.peer_auto_link_failed", "", failure.code, "auto-link da máquina da conta não concluiu", json!({"peer": id}));
                }
            }
        });
    }
}

/// Reconcilia entregas cuja resposta se perdeu antes de selecionar candidatos novos.
/// Serializado por `Slot` para não competir com outro `run` nem com `cancel`/ligação manual.
async fn reconcile_pending_handovers(st: &Arc<AppState>, linked: &Linked, store: &Store) {
    let items: Vec<(String, PendingHandover)> = pending_handovers().iter()
        .filter(|((path, _), _)| *path == store.path)
        .map(|((_, id), pending)| (id.clone(), pending.clone()))
        .collect();
    let ui_links = st.connect_supervisor.peer_links();
    for (id, pending) in items {
        let Some(slot) = Slot::claim_reconcile(&store.path, &id, &ui_links) else { continue };
        let key = (store.path.clone(), id.clone());
        let (check_store, peer_id, expected_token) = (
            store.clone(),
            pending.entry["id"].as_str().unwrap_or(&id).to_owned(),
            pending.token.clone(),
        );
        let still_matches = tokio::task::spawn_blocking(move || {
            check_store.read().ok().map(|book| {
                book.get(&peer_id).and_then(|v| v["token"].as_str()) == Some(expected_token.as_str())
            })
        }).await.ok().flatten();
        match still_matches {
            None => { drop(slot); continue; }
            Some(false) => {
                let mut map = pending_handovers();
                if map.get(&key).is_some_and(|cur| cur.token == pending.token) {
                    map.remove(&key);
                }
                drop(slot);
                continue;
            }
            Some(true) => {}
        }
        let cancelled = slot.cancelled.clone();
        let mut linker = crate::connect::routes::peer_linker(st, linked.clone(), store.clone(), None, true).await;
        linker.links = Links::default();
        linker.cancel = Some(cancelled.clone());
        let (rollback_st, rollback_store) = (st.clone(), store.clone());
        linker.rollback = Some(Arc::new(move |entry: &Value| {
            if let (Some(peer_id), Some(token)) = (entry["id"].as_str(), entry["token"].as_str()) {
                rollback_local(&rollback_st, &rollback_store, peer_id, token);
            }
        }));
        match linker.reconcile_handover(&pending).await {
            HandoverOutcome::Done => {
                let mut map = pending_handovers();
                if map.get(&key).is_some_and(|cur| cur.token == pending.token) {
                    map.remove(&key);
                }
                slot.finish(false);
            }
            HandoverOutcome::RolledBack => {
                let mut map = pending_handovers();
                if map.get(&key).is_some_and(|cur| cur.token == pending.token) {
                    map.remove(&key);
                }
                if cancelled.load(Ordering::Acquire) {
                    drop(slot);
                } else {
                    slot.finish(true);
                }
            }
            HandoverOutcome::StillUnreachable => {
                drop(slot);
            }
        }
    }
}

/// Máquinas online da conta que ainda não constam no `peers.json` (incluindo `enabled: false`) nem em `peers-removed.json`.
fn candidates(book: &Book, store: &Store, linked: &Linked, server_id: &str, machines: &[AccountMachine]) -> Vec<AccountMachine> {
    machines.iter().filter(|machine| {
        if !machine.online || machine.machine_id == linked.machine_id || machine.machine_id == server_id {
            return false;
        }
        if !valid_label(&machine.machine_id) || valid_id(&json!(machine.machine_id)).is_err() {
            return false;
        }
        let address = format!("https://{}", machine.host);
        let already = book.into_iter().any(|(key, entry)| {
            *key == machine.machine_id
                || ["base_url", "connect_url"].iter().any(|field| {
                    entry[*field].as_str().is_some_and(|url| url.trim_end_matches('/').eq_ignore_ascii_case(&address))
                })
        });
        !already && !store.kept_out(&machine.machine_id, Some(&address))
    }).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn sample_linked(service_url: &str, machine_id: &str) -> Linked {
        let linked = Linked {
            service_url: service_url.into(),
            account: "ana".into(),
            machine_id: machine_id.into(),
            machine_key: "chave-de-maquina-de-teste".into(),
            host: format!("{machine_id}.ana.hangar.dev.br"),
            guest_host: format!("{machine_id}--guest.ana.hangar.dev.br"),
            preview_host: format!("{machine_id}--preview.ana.hangar.dev.br"),
            hook_host: None,
            frps_addr: "frps.hangar.dev.br:443".into(),
            frps_token: "token-do-frps-de-teste".into(),
            service_public_key: base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
            guest_published: false,
            preview_published: false,
            hook_published: false,
        };
        linked.validate().unwrap();
        linked
    }

    fn machine(id: &str, online: bool) -> AccountMachine {
        AccountMachine {
            machine_id: id.into(),
            name: id.into(),
            host: format!("{id}.acme.hangar.dev.br"),
            online,
            last_seen: None,
            city: None,
            device_status: None,
        }
    }

    #[test]
    fn candidates_skip_offline_own_existing_disabled_and_removed_machines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.json");
        std::fs::write(&path, json!({
            "already-id": {"base_url": "https://other.tail.ts.net", "token": "t"},
            "disabled-one": {"base_url": "https://disabled-one.acme.hangar.dev.br", "token": "t", "enabled": false},
            "custom-name": {"base_url": "https://by-url.acme.hangar.dev.br/", "token": "t"},
            "via-route": {"base_url": "http://100.64.0.2:8765", "token": "t", "connect_url": "https://via-route.acme.hangar.dev.br"},
        }).to_string()).unwrap();
        std::fs::write(dir.path().join("peers-removed.json"), json!({"removed-one": ["https://removed-one.acme.hangar.dev.br"]}).to_string()).unwrap();
        let store = Store::new(path);
        let book = store.read().unwrap();
        let linked = sample_linked("https://connect.hangar.dev.br", "pc-a");
        let list = vec![
            machine("pc-a", true),
            machine("server-a", true),
            machine("offline-one", false),
            machine("already-id", true),
            machine("disabled-one", true),
            machine("by-url", true),
            machine("via-route", true),
            machine("removed-one", true),
            machine("fresh-one", true),
        ];
        let picked: Vec<String> = candidates(&book, &store, &linked, "server-a", &list).into_iter().map(|m| m.machine_id).collect();
        assert_eq!(picked, vec!["fresh-one"]);
    }

    #[tokio::test]
    async fn failed_slot_holds_cooldown_and_acquire_manual_blocks_auto_link_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.json");
        let ui_links = Links::default();
        let slot = Slot::claim(&path, "m1", &ui_links).unwrap();
        assert!(Slot::claim(&path, "m1", &ui_links).is_none(), "em curso não duplica");
        slot.finish(true);
        assert!(Slot::claim(&path, "m1", &ui_links).is_none(), "falha segura pelo cooldown");
        let guard = acquire_manual(&path, "m1").await.expect("reserva manual limpa cooldown");
        assert!(Slot::claim(&path, "m1", &ui_links).is_none(), "reserva manual bloqueia auto-link");
        assert!(Slot::claim_reconcile(&path, "m1", &ui_links).is_none(), "reserva manual bloqueia reconciliação");
        assert!(acquire_manual(&path, "m1").await.is_none(), "segunda reserva manual concorrente é recusada");
        drop(guard);
        let ok = Slot::claim(&path, "m1", &ui_links).unwrap();
        ok.finish(false);
        assert!(Slot::claim(&path, "m1", &ui_links).is_some(), "sucesso solta sem cooldown");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn run_auto_links_online_account_machine_into_peers_json() {
        use axum::routing::{get, post};
        let (handed_tx, mut handed_rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let reach = format!("http://{addr}");
        let ticket = json!({"account": "ana", "preapproved": true}).to_string();
        let app = axum::Router::new()
            .route("/v1/machines", get(|| async {
                json!([
                    {"machine_id": "pc-a", "name": "pc-a", "host": "pc-a.ana.hangar.dev.br", "online": true},
                    {"machine_id": "pc-b", "name": "pc-b", "host": "pc-b.ana.hangar.dev.br", "online": true},
                    {"machine_id": "pc-off", "name": "pc-off", "host": "pc-off.ana.hangar.dev.br", "online": false}
                ]).to_string()
            }))
            .route("/v1/machines/pc-b/devices", post(move || {
                let (url, ticket) = (reach.clone(), ticket.clone());
                async move { json!({"url": url, "ticket": ticket, "signature": "sig"}).to_string() }
            }))
            .route("/api/connect/redeem", post(|| async { json!({"device_id": "dev-b", "status": "approved"}).to_string() }))
            .route("/api/connect/redeem/status", post(|| async { json!({"status": "approved", "token": "tok-b"}).to_string() }))
            .route("/api/peers/identificador", get(|| async { json!({"identificador": "pc-b"}).to_string() }))
            .route("/api/peers", post(move |body: String| {
                let handed_tx = handed_tx.clone();
                async move {
                    if let Ok(v) = serde_json::from_str::<Value>(&body) {
                        let _ = handed_tx.send(v);
                    }
                    "[]"
                }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(".env"), "CP_SERVER_ID=pc-a\n").unwrap();
        std::fs::write(config.join("peers.json"), "{}\n").unwrap();
        let mut state = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let home_text = home.path().to_string_lossy().into_owned();
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into(),
        ));
        state.set_server_id("pc-a".into());
        let connect_dir = home.path().join("connect");
        let linked = sample_linked(&format!("http://{addr}"), "pc-a");
        hangar_connect::state::write(&connect_dir, &linked).unwrap();
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        state.connect_devices = devices.clone();
        state.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices, 0));
        let st = Arc::new(state);
        run(st, None).await;
        // Espera o último passo (`POST /api/peers` de volta) antes de encerrar o servidor falso.
        let back = tokio::time::timeout(Duration::from_secs(10), handed_rx.recv()).await
            .expect("credencial de volta não chegou a pc-b")
            .expect("canal fechado");
        server.abort();
        let store = Store::new(config.join("peers.json"));
        let saved = store.tolerant().get("pc-b").cloned().expect("pc-b não entrou no peers.json");
        assert_eq!(saved["base_url"], "https://pc-b.ana.hangar.dev.br");
        assert_eq!(saved["token"], "tok-b");
        assert_eq!(saved["connect"], true);
        assert_eq!(back["id"], "pc-a");
        assert_eq!(back["auto"], true);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_handover_rolls_back_local_entry_and_revokes_credentials() {
        use axum::routing::{delete, get, post};
        let (revoked_tx, mut revoked_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let reach = format!("http://{addr}");
        let ticket = json!({"account": "ana", "preapproved": true}).to_string();
        let app = axum::Router::new()
            .route("/v1/machines", get(|| async {
                json!([
                    {"machine_id": "pc-a", "name": "pc-a", "host": "pc-a.ana.hangar.dev.br", "online": true},
                    {"machine_id": "pc-b", "name": "pc-b", "host": "pc-b.ana.hangar.dev.br", "online": true}
                ]).to_string()
            }))
            .route("/v1/machines/pc-b/devices", post(move || {
                let (url, ticket) = (reach.clone(), ticket.clone());
                async move { json!({"url": url, "ticket": ticket, "signature": "sig"}).to_string() }
            }))
            .route("/api/connect/redeem", post(|| async { json!({"device_id": "dev-b", "status": "approved"}).to_string() }))
            .route("/api/connect/redeem/status", post(|| async { json!({"status": "approved", "token": "tok-b"}).to_string() }))
            .route("/api/peers/identificador", get(|| async { json!({"identificador": "pc-b"}).to_string() }))
            .route("/api/peers", post(|| async { StatusCode::SERVICE_UNAVAILABLE }))
            .route("/api/connect/devices/{id}", delete(move |axum::extract::Path(id): axum::extract::Path<String>| {
                let revoked_tx = revoked_tx.clone();
                async move {
                    let _ = revoked_tx.send(id);
                    StatusCode::NO_CONTENT
                }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(".env"), "CP_SERVER_ID=pc-a\n").unwrap();
        std::fs::write(config.join("peers.json"), "{}\n").unwrap();
        let mut state = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let home_text = home.path().to_string_lossy().into_owned();
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into(),
        ));
        state.set_server_id("pc-a".into());
        let connect_dir = home.path().join("connect");
        let linked = sample_linked(&format!("http://{addr}"), "pc-a");
        hangar_connect::state::write(&connect_dir, &linked).unwrap();
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        state.connect_devices = devices.clone();
        state.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices.clone(), 0));
        let st = Arc::new(state);
        run(st, None).await;
        let revoked = tokio::time::timeout(Duration::from_secs(10), revoked_rx.recv()).await
            .expect("credencial em pc-b não foi revogada")
            .expect("canal fechado");
        server.abort();
        assert_eq!(revoked, "dev-b");
        let store = Store::new(config.join("peers.json"));
        assert!(store.tolerant().get("pc-b").is_none(), "entrada local desfeita permite nova tentativa");
        assert!(devices.list().is_empty(), "aparelho de volta removido");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_during_handover_waits_and_undoes_auto_link_credentials() {
        use axum::routing::{delete, get, post};
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
        let release_rx = Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
        let (revoked_tx, mut revoked_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let reach = format!("http://{addr}");
        let ticket = json!({"account": "ana", "preapproved": true}).to_string();
        let app = axum::Router::new()
            .route("/v1/machines", get(|| async {
                json!([
                    {"machine_id": "pc-a", "name": "pc-a", "host": "pc-a.ana.hangar.dev.br", "online": true},
                    {"machine_id": "pc-b", "name": "pc-b", "host": "pc-b.ana.hangar.dev.br", "online": true}
                ]).to_string()
            }))
            .route("/v1/machines/pc-b/devices", post(move || {
                let (url, ticket) = (reach.clone(), ticket.clone());
                async move { json!({"url": url, "ticket": ticket, "signature": "sig"}).to_string() }
            }))
            .route("/api/connect/redeem", post(|| async { json!({"device_id": "dev-b", "status": "approved"}).to_string() }))
            .route("/api/connect/redeem/status", post(|| async { json!({"status": "approved", "token": "tok-b"}).to_string() }))
            .route("/api/peers/identificador", get(|| async { json!({"identificador": "pc-b"}).to_string() }))
            .route("/api/peers", post(move || {
                let (entered_tx, release_rx) = (entered_tx.clone(), release_rx.clone());
                async move {
                    if let Some(tx) = entered_tx.lock().unwrap().take() { let _ = tx.send(()); }
                    if let Some(rx) = release_rx.lock().await.take() { let _ = rx.await; }
                    "[]"
                }
            }))
            .route("/api/connect/devices/{id}", delete(move |axum::extract::Path(id): axum::extract::Path<String>| {
                let revoked_tx = revoked_tx.clone();
                async move {
                    let _ = revoked_tx.send(id);
                    StatusCode::NO_CONTENT
                }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(".env"), "CP_SERVER_ID=pc-a\n").unwrap();
        std::fs::write(config.join("peers.json"), "{}\n").unwrap();
        let mut state = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let home_text = home.path().to_string_lossy().into_owned();
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into(),
        ));
        state.set_server_id("pc-a".into());
        let connect_dir = home.path().join("connect");
        let linked = sample_linked(&format!("http://{addr}"), "pc-a");
        hangar_connect::state::write(&connect_dir, &linked).unwrap();
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        state.connect_devices = devices.clone();
        state.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices.clone(), 0));
        let st = Arc::new(state);
        run(st, None).await;
        tokio::time::timeout(Duration::from_secs(10), entered_rx).await.expect("hand_over não começou").unwrap();
        let peers_path = config.join("peers.json");
        let mut done = start_cancel(&peers_path, "pc-b").expect("auto-link em curso");
        let _ = release_tx.send(());
        tokio::time::timeout(Duration::from_secs(10), done.wait_for(|finished| *finished)).await
            .expect("cancel não aguardou término")
            .unwrap();
        let revoked = tokio::time::timeout(Duration::from_secs(5), revoked_rx.recv()).await
            .expect("credencial em pc-b não foi revogada")
            .expect("canal fechado");
        server.abort();
        assert_eq!(revoked, "dev-b");
        assert!(Store::new(peers_path).tolerant().get("pc-b").is_none(), "entrada cancelada desfeita antes do link manual");
        assert!(devices.list().is_empty(), "aparelho de volta removido");
    }

    #[test]
    fn failed_local_rollback_is_retried_on_next_pass() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.json");
        std::fs::write(&path, "{broken").unwrap();
        let store = Store::new(path.clone());
        let st = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        rollback_local(&st, &store, "pc-b", "tok-stale");
        assert_eq!(pending_rollbacks().get(&(path.clone(), "pc-b".into())).map(String::as_str), Some("tok-stale"));
        std::fs::write(&path, json!({"pc-b": {"base_url": "https://pc-b.ana.hangar.dev.br", "token": "tok-stale"}}).to_string()).unwrap();
        retry_pending_rollbacks(&store);
        assert!(store.tolerant().get("pc-b").is_none(), "entrada obsoleta removida na nova tentativa");
        assert!(!pending_rollbacks().contains_key(&(path, "pc-b".into())));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn handover_lost_response_reconciles_without_revoking_delivered_token() {
        use axum::routing::{get, post};
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Servidor cru para simular B gravando o `POST /api/peers` e derrubando a conexão antes da resposta nas 2 primeiras tentativas.
        let attempts = Arc::new(AtomicUsize::new(0));
        let delivered = Arc::new(Mutex::new(Vec::<Value>::new()));
        let revoked = Arc::new(AtomicBool::new(false));
        let peer_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer_addr = peer_listener.local_addr().unwrap();
        let (attempts_srv, delivered_srv, revoked_srv) = (attempts.clone(), delivered.clone(), revoked.clone());
        let peer_server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = peer_listener.accept().await else { break };
                let (attempts, delivered, revoked) = (attempts_srv.clone(), delivered_srv.clone(), revoked_srv.clone());
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let body_start = loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { return; }
                        raw.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&raw[..body_start]).into_owned();
                    let expected: usize = head.lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()))
                        .unwrap_or(0);
                    while raw.len() < body_start + expected {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { break; }
                        raw.extend_from_slice(&tmp[..n]);
                    }
                    let first = head.lines().next().unwrap_or("");
                    let body = String::from_utf8_lossy(&raw[body_start..raw.len().min(body_start + expected)]);
                    let reply = |status: &str, payload: &str| {
                        format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}", payload.len())
                    };
                    if first.starts_with("POST /api/connect/redeem/status ") {
                        let _ = stream.write_all(reply("200 OK", r#"{"status":"approved","token":"tok-b"}"#).as_bytes()).await;
                    } else if first.starts_with("POST /api/connect/redeem ") {
                        let _ = stream.write_all(reply("200 OK", r#"{"device_id":"dev-b","status":"approved"}"#).as_bytes()).await;
                    } else if first.starts_with("GET /api/peers/identificador ") {
                        let _ = stream.write_all(reply("200 OK", r#"{"identificador":"pc-b"}"#).as_bytes()).await;
                    } else if first.starts_with("POST /api/peers ") {
                        if let Ok(v) = serde_json::from_str::<Value>(&body) {
                            delivered.lock().unwrap().push(v);
                        }
                        if attempts.fetch_add(1, Ordering::SeqCst) < 2 {
                            // B gravou a entrada, mas a resposta se perde no caminho.
                            return;
                        }
                        let _ = stream.write_all(reply("200 OK", "[]").as_bytes()).await;
                    } else if first.starts_with("DELETE /api/connect/devices/") {
                        revoked.store(true, Ordering::SeqCst);
                        let _ = stream.write_all(reply("204 No Content", "").as_bytes()).await;
                    }
                });
            }
        });
        let svc_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let svc_addr = svc_listener.local_addr().unwrap();
        let peer_reach = format!("http://{peer_addr}");
        let ticket = json!({"account": "ana", "preapproved": true}).to_string();
        let svc_app = axum::Router::new()
            .route("/v1/machines", get(|| async {
                json!([
                    {"machine_id": "pc-a", "name": "pc-a", "host": "pc-a.ana.hangar.dev.br", "online": true},
                    {"machine_id": "pc-b", "name": "pc-b", "host": "pc-b.ana.hangar.dev.br", "online": true}
                ]).to_string()
            }))
            .route("/v1/machines/pc-b/devices", post(move || {
                let (url, ticket) = (peer_reach.clone(), ticket.clone());
                async move { json!({"url": url, "ticket": ticket, "signature": "sig"}).to_string() }
            }));
        let svc_server = tokio::spawn(async move { axum::serve(svc_listener, svc_app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(".env"), "CP_SERVER_ID=pc-a\n").unwrap();
        std::fs::write(config.join("peers.json"), "{}\n").unwrap();
        let mut state = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let home_text = home.path().to_string_lossy().into_owned();
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into(),
        ));
        state.set_server_id("pc-a".into());
        let connect_dir = home.path().join("connect");
        let linked = sample_linked(&format!("http://{svc_addr}"), "pc-a");
        hangar_connect::state::write(&connect_dir, &linked).unwrap();
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        state.connect_devices = devices.clone();
        state.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices.clone(), 0));
        let st = Arc::new(state);
        run(st.clone(), None).await;
        let peers_path = config.join("peers.json");
        let wait = match states().get(&(peers_path.clone(), "pc-b".into())) {
            Some(State::Running { done, .. }) => Some(done.clone()),
            _ => None,
        };
        if let Some(mut done) = wait {
            tokio::time::timeout(Duration::from_secs(10), done.wait_for(|f| *f)).await.expect("auto-link não concluiu").unwrap();
        }
        assert!(pending_handovers().contains_key(&(peers_path.clone(), "pc-b".into())), "entrega ambígua fica pendente para reconciliação");
        assert!(!revoked.load(Ordering::SeqCst), "não revoga em B antes de reconciliar");
        assert_eq!(devices.list().len(), 1, "aparelho de volta permanece vivo para B");
        // Segunda execução reconcilia a entrega com B sem revogar a credencial já entregue.
        run(st, None).await;
        svc_server.abort();
        peer_server.abort();
        assert!(!pending_handovers().contains_key(&(peers_path.clone(), "pc-b".into())));
        assert!(!revoked.load(Ordering::SeqCst));
        assert_eq!(devices.list().len(), 1);
        let tokens: Vec<String> = delivered.lock().unwrap().iter().filter_map(|v| v["token"].as_str().map(str::to_owned)).collect();
        assert!(tokens.len() >= 3 && tokens.iter().all(|t| t == &tokens[0]), "a reconciliação reenvia o mesmo token");
        assert!(devices.verify(tokens[0].as_bytes()).is_some(), "o token entregue a B segue válido");
    }
}
