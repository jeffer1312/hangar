//! Liga o cofre à lista de sessões, aos lançadores das sessões sem terminal e ao aviso no celular.
use std::{path::PathBuf, sync::Arc};

use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use serde_json::Value;

use crate::routes::AppState;
use crate::runtime::{antigravity_launch, claude_launch, codex_launch, codex_sidecar};
use crate::vault::{Env, Host, ListUnavailable, requests::Card};

pub(crate) struct ServerHost(pub(crate) Arc<AppState>);

impl Host for ServerHost {
    fn home(&self) -> PathBuf { self.0.accounts.env.home.clone() }

    fn session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<(SessionRow, Option<u32>)>, ListUnavailable>> {
        Box::pin(async move { self.0.list.fresh_session(name).await.map_err(|_| ListUnavailable) })
    }

    fn live_rows(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>> {
        Box::pin(async move { self.0.list.snapshot().await.ok().filter(|p| !p.facts.unknown).map(|p| p.rows) })
    }

    fn sidecar(&self, provider: &str, name: &str) -> Option<Value> {
        let dir = self.0.accounts.env.home.join(".hangar").join(match provider { "codex" => "codex-sessions", "antigravity" => "antigravity-sessions", "opencode" => "opencode-sessions", _ => "claude-headless" });
        codex_sidecar::load(&codex_sidecar::path(&dir, name)).map(Value::Object)
    }

    fn launch_env(&self, provider: &str, name: &str, meta: &Value) -> Option<Env> {
        let base = &self.0.accounts.env;
        let map = match provider {
            "codex" => codex_launch::launch_env(base, &codex_sidecar::dir(&base.home), meta).ok()?.env,
            "antigravity" => antigravity_launch::launch_env(base, meta).ok()?.env,
            "opencode" => crate::runtime::opencode_launch::session_env(base, meta).ok()?,
            "claude" => {
                let spec = crate::session_open::record::claude_live(&base.home, meta, name).ok()?;
                let facts = crate::session_open::facts::LocalFacts::new(base.clone(), tokio::runtime::Handle::try_current().ok()?);
                claude_launch::plan_for(base, None, &spec, meta, &facts).ok()?.env
            }
            _ => return None,
        };
        Some(map.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }

    fn announce(&self, session: &str, card: &Card, label: String) {
        // Teste nunca manda aviso real ao celular do dono.
        if cfg!(test) { return; }
        let st = &self.0;
        let sender = match crate::push::send::Sender::from_state(st.clone()) {
            Ok(sender) => sender,
            Err(code) => { st.diag.report("rust.push_config_failed", session, code, "configuração inválida impediu o aviso do cofre"); return; }
        };
        sender.vault_request(session, card.id.clone(), card.origin.clone(), label);
    }
}

/// O turno que o agente da sessão roda agora, para a aprovação valer até ele acabar. `None`: desconhecido, e cada uso
/// pede. A marca do servidor entra porque a dona, noutra máquina, guarda a liberação quando este reinicia e as
/// contagens daqui recomeçam.
pub(crate) async fn turn(st: &AppState, name: &str) -> Option<String> {
    static BOOT: std::sync::LazyLock<i64> = std::sync::LazyLock::new(|| chrono::Utc::now().timestamp_micros());
    let target = st.state.runtime.get()?.writable(name).await?;
    let snapshot = tokio::time::timeout(std::time::Duration::from_secs(1), target.handle.snapshot()).await.ok()?.ok()?;
    turn_id(*BOOT, target.generation, &snapshot["view"])
}

fn turn_id(boot: i64, generation: u64, view: &Value) -> Option<String> {
    // Com terminal só o Claude diz onde o turno começa e acaba, pelo plugin. Nos outros o estado vem da tela, e dois
    // turnos emendados parecem um só.
    let turn = if view["terminal"] == true { view["open_turn"].as_u64()?.to_string() }
        else { crate::runtime::protocol::turn_marker(view)?.to_string() };
    Some(format!("{boot}:{generation}:{turn}"))
}

#[cfg(test)]
mod tests;
