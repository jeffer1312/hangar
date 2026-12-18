//! C6: `~/.hangar/integrations-index.json`, as integrações que os agentes podem chamar. O `nav-hook` lê só o arquivo,
//! então servidor fora do ar não atrasa prompt nenhum; o servidor regrava quando uma integração muda e a cada volta
//! da frota (estado das daqui e das outras máquinas).

use serde_json::{Value, json};

use super::remote;
use crate::routes::AppState;

/// Uma gravação por vez: a que calculou antes não sobrescreve a mais nova.
static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Conta as regravações terminadas: quem dispara em segundo plano (e o teste) espera por ela, não por tempo.
static ROUNDS: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> = std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

/// Avisa a cada regravação terminada, mudando o arquivo ou não.
pub fn subscribe() -> tokio::sync::watch::Receiver<u64> {
    ROUNDS.subscribe()
}

/// Regrava o índice, só quando o conteúdo mudou. Registro ilegível deixa o arquivo como está.
pub(crate) async fn write(st: &AppState) {
    let _guard = WRITE.lock().await;
    write_locked(st).await;
    ROUNDS.send_modify(|round| *round += 1);
}

async fn write_locked(st: &AppState) {
    let Some(entries) = entries(st).await else { return };
    let path = st.hangar_dir.join(hangar_agent_hooks::INTEGRATIONS_INDEX);
    let Ok(bytes) = serde_json::to_vec_pretty(&entries) else { return };
    if hangar_core::fs::read_replaced(&path).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Err(error) = hangar_core::fs::atomic_write(&path, &bytes) {
        tracing::warn!(code = "integrations_index_write_failed", %error, "não gravou o índice das integrações para os agentes");
    }
}

/// As ligadas e sem filtro de projeto, daqui e de outras máquinas: a linha vai a toda sessão, e a presa a projeto
/// segue no `integrations_list` de quem está nele.
async fn entries(st: &AppState) -> Option<Vec<Value>> {
    let configs = st
        .integrations
        .registry
        .list()
        .inspect_err(|error| tracing::warn!(code = "integrations_index_registry_unreadable", ?error, "registro ilegível"))
        .ok()?;
    let mut out = Vec::new();
    for config in configs.into_iter().filter(|config| config.enabled && config.projects.is_empty()) {
        let status = crate::mcp::integrations::integration_status(st, &config).await;
        let status = status.ok().and_then(|status| serde_json::to_value(status).ok()).unwrap_or_else(|| json!("error"));
        out.push(entry(&config.id, &config.name, "local", &status, &json!(config.policy)));
    }
    for item in remote::agent_entries(st).await.into_iter().filter(|item| item["project_bound"] != true) {
        let id = item["id"].as_str().unwrap_or_default();
        let name = item["name"].as_str().unwrap_or_default();
        let place = item["where"].as_str().unwrap_or_default();
        out.push(entry(id, name, place, &item["status"], &item["policy"]));
    }
    Some(out)
}

fn entry(id: &str, name: &str, place: &str, status: &Value, policy: &Value) -> Value {
    let state = match status.as_str() {
        Some("ready") => "ready",
        Some("auth_required" | "auth_expired") => "needs_login",
        Some("offline") => "offline",
        _ => "error",
    };
    let writes = match policy.as_str() {
        Some("allow_all") => "free",
        Some("read_only") => "blocked",
        _ => "ask",
    };
    json!({"id": id, "name": name, "where": place, "state": state, "writes": writes})
}
