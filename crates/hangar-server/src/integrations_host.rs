//! Liga as integrações MCP a este servidor: identidade, frota, compartilhamento, modo noite e Assistente.
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::http::HeaderMap;
use futures_util::future::BoxFuture;
use hangar_account_catalog::AccountError;
use hangar_core::account_env::AccountEnvironment;
use hangar_core::edge::Edge;
use hangar_peer_store::client::PeerClient;

use crate::fleet::FleetMachine;
use crate::integrations::IntegrationsService;
use crate::integrations::host::{CallOrigin, Host, ListUnavailable, Machine, SessionPlace};
use crate::mcp::identity::{self, Local, Origin};
use crate::mcp::shared_guard;
use crate::routes::AppState;

impl From<Origin> for CallOrigin {
    fn from(origin: Origin) -> Self {
        match origin {
            Origin::Assistant => Self::Assistant,
            Origin::Voice => Self::Voice,
            Origin::App => Self::App,
            Origin::Key | Origin::Pane | Origin::Name => Self::Session,
        }
    }
}

impl From<&FleetMachine> for Machine {
    fn from(machine: &FleetMachine) -> Self {
        Self {
            id: machine.id.clone(),
            server_id: machine.server_id.clone(),
            this_machine: machine.this_machine,
            online: machine.online,
        }
    }
}

impl Host for AppState {
    fn integrations(&self) -> &IntegrationsService {
        &self.integrations
    }

    fn hangar_dir(&self) -> &Path {
        &self.hangar_dir
    }

    fn current_server_id(&self) -> String {
        AppState::current_server_id(self)
    }

    fn peers(&self) -> &PeerClient {
        &self.peers
    }

    fn edge(&self) -> Edge {
        AppState::edge(self)
    }

    fn listen_port(&self) -> u16 {
        self.cfg.listen.port()
    }

    fn account_env(&self) -> &AccountEnvironment {
        &self.accounts.env
    }

    fn is_login_guest(&self, request: &Request) -> bool {
        crate::login_guests::gate::login(request).is_some()
    }

    fn machines(&self) -> BoxFuture<'_, Vec<Machine>> {
        Box::pin(async move {
            let snapshot = self.fleet.cached(&self.hangar_dir).await;
            snapshot.map(|snapshot| snapshot.machines.iter().map(Machine::from).collect()).unwrap_or_default()
        })
    }

    fn caller<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Result<(String, CallOrigin), String>> {
        Box::pin(async move {
            let env = self.list.env();
            let home = env.dirs.as_ref().map(|dirs| dirs.home.clone()).or_else(std::env::home_dir).unwrap_or_default();
            let local = Local { home: &home, mux: &env.mux };
            let (name, origin) = identity::resolve(headers, &local, &self.cfg.internal_secret).await?;
            Ok((name, origin.into()))
        })
    }

    fn session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionPlace>, ListUnavailable>> {
        Box::pin(async move {
            let snapshot = self.list.snapshot().await.map_err(|_| ListUnavailable)?;
            Ok(snapshot.rows.iter().find(|row| row.name == name).map(|row| SessionPlace {
                cwd: row.cwd.clone(),
                git_cwd: row.git_cwd.clone(),
                lifecycle_id: row.lifecycle_id.clone(),
            }))
        })
    }

    fn ensure_unshared<'a>(&'a self, api: &'a Router, session: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(shared_guard::ensure_unshared(self, api, session, shared_guard::INTEGRATIONS))
    }

    fn night_includes<'a>(&'a self, session: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(crate::night::includes(self, session))
    }

    fn night_refuse<'a>(&'a self, session: &'a str, detail: String) -> BoxFuture<'a, Option<String>> {
        Box::pin(crate::night::refuse(self, session, "message", detail))
    }

    fn voice_in_spoken_turn(&self) -> bool {
        self.voice.spoken_turn().load(std::sync::atomic::Ordering::Acquire)
    }

    fn voice_call(&self) -> Option<u64> {
        self.voice.owner_call()
    }

    fn voice_wrote(&self, call: u64, integration: &str, tool: &str) {
        self.voice.tell(call, crate::voice::protocol::ToController::WroteOutside(format!("Fez no {integration}: {}", tool.replace('_', " "))));
    }

    fn open_browser<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<(), AccountError>> {
        Box::pin(self.login_browser.open_default_url(url))
    }

    fn integrations_changing(&self) {
        crate::assistant::enable::integrations_changing();
    }

    fn integrations_changed(self: Arc<Self>) {
        crate::assistant::enable::integrations_changed(self);
    }
}
