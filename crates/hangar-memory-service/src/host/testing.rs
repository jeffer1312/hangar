//! O servidor de mentira das provas daqui: as sessões saem dos sidecars gravados pela prova, e o cofre é uma entrada só.
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use futures_util::future::{BoxFuture, FutureExt, ready};
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_connect::{devices, supervisor::Supervisor};
use hangar_core::account_env::AccountEnvironment;
use hangar_core::auth::{Auth, TrustedHosts};
use hangar_core::diag::DiagClient;
use hangar_core::edge::Edge;
use hangar_peer_store::client::{PeerBook, PeerClient};
use hangar_transcript::InternalInfo;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::{AgentSession, Host, MemoryState, Services, SessionRecord, Transfer, VaultEntry, Writer, WriterConfig};

static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// A entrada livre do cofre; `None` = não há ou pede confirmação. Cada troca é uma revisão nova.
#[derive(Clone, Default)]
pub(crate) struct TestVault(Arc<tokio::sync::Mutex<(Option<String>, f64)>>);

impl TestVault {
    pub(crate) fn holding(password: &str) -> Self {
        Self(Arc::new(tokio::sync::Mutex::new((Some(password.to_owned()), 1.0))))
    }

    /// Espera quem ainda segura a entrada, como o cofre real.
    pub(crate) async fn put(&self, password: Option<&str>) {
        let mut entry = self.0.lock().await;
        *entry = (password.map(str::to_owned), entry.1 + 1.0);
    }
}

pub(crate) struct TestHost {
    pub(crate) home: PathBuf,
    pub(crate) server_id: String,
    pub(crate) vault: TestVault,
}

impl TestHost {
    pub(crate) fn new(home: &Path) -> Self {
        Self { home: home.to_owned(), server_id: String::new(), vault: TestVault::default() }
    }

    fn sidecars(&self) -> Vec<Value> {
        let Ok(entries) = fs::read_dir(self.home.join(".hangar/claude-headless")) else { return Vec::new() };
        entries.filter_map(|entry| serde_json::from_slice(&fs::read(entry.ok()?.path()).ok()?).ok()).collect()
    }

    fn rows(&self) -> Vec<SessionRow> {
        self.sidecars().iter().map(|sidecar| self.row(sidecar)).collect()
    }

    fn row(&self, sidecar: &Value) -> SessionRow {
        let text = |field: &str| sidecar[field].as_str().unwrap_or_default().to_owned();
        let folder = self.home.join(".claude/projects").join(hangar_dream::project::sanitize(&text("cwd")));
        serde_json::from_value(json!({
            "name": text("name"), "provider": text("provider"), "headless": true, "cwd": text("cwd"),
            "lifecycle_id": format!("k:{}", text("key")), "jsonl": folder.join(format!("{}.jsonl", text("session_id"))),
        }))
        .unwrap()
    }

    fn config_file(&self) -> PathBuf {
        self.home.join(".claude/runtime-config.json")
    }
}

impl Host for TestHost {
    fn ready(&self) -> BoxFuture<'_, ()> {
        ready(()).boxed()
    }

    fn server_id(&self) -> String {
        self.server_id.clone()
    }

    fn report_hidden(&self, _: &str, _: &str) {}

    fn sessions(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>> {
        ready(Some(Arc::new(self.rows()))).boxed()
    }

    fn fresh_session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, ()>> {
        ready(Ok(self.rows().into_iter().find(|row| row.name == name))).boxed()
    }

    fn session_key<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, Option<String>> {
        ready(hangar_api::session::runtime_key(row.lifecycle_id.as_deref()).map(str::to_owned)).boxed()
    }

    fn other_terminal<'a>(&'a self, _: &'a SessionRow) -> Option<BoxFuture<'a, Option<InternalInfo>>> {
        None
    }

    fn session_life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>> {
        ready(self.rows().into_iter().find(|row| row.name == name).and_then(|row| row.lifecycle_id)).boxed()
    }

    fn guest_opening(&self, _: &str) -> bool {
        false
    }

    fn agent_session<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Option<AgentSession>> {
        let key = headers.get("x-hangar-key").and_then(|value| value.to_str().ok());
        let found = self.sidecars().into_iter().find(|sidecar| key.is_some() && sidecar["key"].as_str() == key);
        let name = found.and_then(|sidecar| sidecar["name"].as_str().map(str::to_owned));
        ready(name.map(|name| AgentSession { name, by_key: true })).boxed()
    }

    fn bench_session(&self, _: &Path, _: &str) -> io::Result<bool> {
        Ok(false)
    }

    fn session_transfer(&self, _: &Path, _: &SessionRow) -> Result<Option<Transfer>, String> {
        Ok(None)
    }

    fn session_record(&self, _: &Path, _: &str) -> io::Result<Option<SessionRecord>> {
        Ok(None)
    }

    fn published_history(&self, _: &Path, _: &str, _: &InternalInfo) -> io::Result<Option<Vec<ChatEvent>>> {
        Ok(None)
    }

    fn scheduled_prompts(&self) -> Option<Vec<String>> {
        None
    }

    fn search_index(&self) -> PathBuf {
        self.home.join(".hangar/search.db")
    }

    fn internal_paths(&self) -> HashSet<String> {
        HashSet::new()
    }

    fn internal_prefixes(&self) -> Vec<String> {
        vec!["Pedido interno do servidor de mentira".into()]
    }

    fn runtime_config(&self) -> Result<Map<String, Value>, String> {
        match fs::read(self.config_file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn runtime_config_or_empty(&self) -> Option<Map<String, Value>> {
        Some(self.runtime_config().unwrap_or_default())
    }

    fn apply_runtime_config(&self, changes: &Map<String, Value>, remove: &BTreeSet<String>) -> Result<(), String> {
        let mut values = self.runtime_config()?;
        values.extend(changes.clone());
        values.retain(|key, _| !remove.contains(key));
        let path = self.config_file();
        fs::create_dir_all(path.parent().unwrap()).map_err(|error| error.to_string())?;
        fs::write(path, Value::Object(values).to_string()).map_err(|error| error.to_string())
    }

    fn vault_entry<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<VaultEntry>> {
        async move {
            let entry = self.vault.0.clone().lock_owned().await;
            let password = Zeroizing::new(entry.0.clone()?);
            Some(VaultEntry { id: "test".into(), updated_at: entry.1, password, lease: Box::new(entry) })
        }
        .boxed()
    }

    fn claude_command(&self) -> Option<tokio::process::Command> {
        None
    }

    fn has_cli(&self, _: &str) -> bool {
        false
    }

    fn account_homes(&self, _: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    fn quotas(&self, _: bool) -> BoxFuture<'_, Option<Value>> {
        ready(None).boxed()
    }

    fn claude_models(&self) -> Vec<Value> {
        Vec::new()
    }

    fn background_slot(&self) -> Option<tokio::sync::SemaphorePermit<'static>> {
        SLOTS.try_acquire().ok()
    }

    fn writer_config(&self) -> BoxFuture<'_, Result<WriterConfig, ()>> {
        ready(Ok(WriterConfig::default())).boxed()
    }

    fn account_writer(&self, _: &str, _: &Path) -> Result<Box<dyn Writer>, &'static str> {
        Err("dictation_target_missing")
    }

    fn session_writer(&self, _: &SessionRow) -> Result<Box<dyn Writer>, &'static str> {
        Err("dictation_target_missing")
    }

    fn external_prompt<'a>(&'a self, _: &'a WriterConfig, _: &'a str, _: &'a str, _: Duration) -> BoxFuture<'a, Result<String, &'static str>> {
        ready(Err("dictation_api_key_missing")).boxed()
    }
}

/// O estado do recurso numa pasta pessoal de prova; `token` é a senha do dono.
pub(crate) fn state(home: &Path, token: &str, host: TestHost) -> MemoryState {
    let path = home.to_str().unwrap();
    let hangar_dir = home.join(".hangar");
    let connect_devices = Arc::new(devices::Store::new(hangar_dir.join("connect"), None));
    let connect_supervisor =
        Arc::new(Supervisor::new(hangar_dir.join("connect"), hangar_dir.join("logs"), connect_devices.clone(), 0));
    let diag = DiagClient::new().with_diary(None);
    let services = Services::default();
    MemoryState {
        env: AccountEnvironment::from_pairs([("HOME", path), ("USERPROFILE", path)]),
        list_home: Some(home.to_owned()),
        edge: Edge { trusted: TrustedHosts::parse("127.0.0.1"), auth: Auth::new(token), diag: diag.clone() },
        diag,
        peers: Arc::new(PeerClient::new(PeerBook::new(Some(home.join("peers.json"))))),
        connect_devices,
        connect_supervisor,
        guest_connect: None,
        host: Arc::new(host),
        recall: services.recall,
        memory_sync: services.memory_sync,
        team_locks: services.team_locks,
        team_transport: services.team_transport,
        embeddings: services.embeddings,
        hangar_dir,
    }
}
