//! O que o cofre pede ao servidor ([`Host`]) e o estado que as rotas, as tools e a cópia diária dividem.
use std::{ffi::OsString, path::PathBuf, sync::Arc};

use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use hangar_core::edge::Edge;
use hangar_peer_store::client::PeerClient;
use serde_json::Value;

use super::{Vault, requests::{Card, Requests}};

/// O ambiente de uma sessão. Pode levar credencial dela: nunca vai a log nem a texto de erro.
pub type Env = Vec<(OsString, OsString)>;

/// A lista de sessões não respondeu.
pub struct ListUnavailable;

/// O servidor visto pelo cofre: a lista, os lançadores das sessões sem terminal e o aviso no celular.
pub trait Host: Send + Sync {
    /// A pasta do usuário, onde moram as contas dos agentes.
    fn home(&self) -> PathBuf;
    /// A linha da sessão numa descoberta feita agora, com o pid do agente.
    fn session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<(SessionRow, Option<u32>)>, ListUnavailable>>;
    /// As sessões vivas; `None` quando a lista não responde ou não tem os fatos.
    fn live_rows(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>>;
    /// O registro durável da sessão sem terminal. Lê disco: chamar fora do executor.
    fn sidecar(&self, provider: &str, name: &str) -> Option<Value>;
    /// O ambiente que o lançador daria a esta sessão sem terminal agora (Windows, cano ilegível). Lê disco.
    fn launch_env(&self, provider: &str, name: &str, meta: &Value) -> Option<Env>;
    /// Avisa o celular do dono do pedido aberto; `label` é o nome da senha, nunca o valor.
    fn announce(&self, session: &str, card: &Card, label: String);
}

pub struct Service {
    pub edge: Edge,
    pub vault: Arc<Vault>,
    pub vault_requests: Arc<Requests>,
    pub peers: Arc<PeerClient>,
    /// `~/.hangar`.
    pub hangar_dir: PathBuf,
    pub server_id: String,
    pub host: Arc<dyn Host>,
}
