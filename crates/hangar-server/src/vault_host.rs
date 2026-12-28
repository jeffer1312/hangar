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

#[cfg(test)]
mod tests;
