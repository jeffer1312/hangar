//! O que as integrações pedem ao servidor que as hospeda.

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
use serde::{Deserialize, Serialize};

use super::IntegrationsService;

/// Uma máquina do dono no último retrato da frota.
#[derive(Clone, Debug)]
pub struct Machine {
    /// Apelido no `peers.json`.
    pub id: String,
    pub server_id: Option<String>,
    pub this_machine: bool,
    pub online: bool,
}

/// Quem pediu a chamada. O Assistente só lê; a voz escreve no pedido falado do dono; o app de fora escreve com a aprovação
/// dele, como uma sessão.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CallOrigin {
    #[default]
    Session,
    Assistant,
    Voice,
    App,
}

impl CallOrigin {
    /// A voz, o Assistente e o app de fora não são sessão: agem como o dono.
    pub(crate) fn is_session(self) -> bool {
        self == Self::Session
    }

    /// Sem sessão por trás: o projeto só vale quando a chamada diz qual.
    pub(crate) fn is_outside_sessions(self) -> bool {
        matches!(self, Self::Voice | Self::App)
    }

    /// Como a outra máquina o lê: um Hangar anterior não conhece o app de fora, e a sessão pede a mesma aprovação.
    pub(crate) fn on_the_wire(self) -> Self {
        if self == Self::App { Self::Session } else { self }
    }
}

/// Onde uma sessão viva desta máquina está.
#[derive(Clone, Debug, Default)]
pub struct SessionPlace {
    pub cwd: Option<String>,
    pub git_cwd: Option<String>,
    pub lifecycle_id: Option<String>,
}

/// A lista de sessões não se leu: não é o mesmo que a sessão não existir.
#[derive(Clone, Copy, Debug)]
pub struct ListUnavailable;

/// O servidor visto daqui. Cada método lê o estado de agora: nada fica copiado neste lado.
pub trait Host: Send + Sync {
    fn integrations(&self) -> &IntegrationsService;
    /// `~/.hangar`.
    fn hangar_dir(&self) -> &Path;
    /// `CP_SERVER_ID` desta máquina; vazio = sem id.
    fn current_server_id(&self) -> String;
    fn peers(&self) -> &PeerClient;
    fn edge(&self) -> Edge;
    /// A porta configurada, para o retorno do OAuth quando a real ainda não se sabe.
    fn listen_port(&self) -> u16;
    fn account_env(&self) -> &AccountEnvironment;
    /// O pedido é de um convidado com login.
    fn is_login_guest(&self, request: &Request) -> bool;
    /// As máquinas do último retrato da frota, sem rede; vazio sem retrato.
    fn machines(&self) -> BoxFuture<'_, Vec<Machine>>;
    /// Nome e origem de quem chama o MCP, pelos cabeçalhos; `Err` é a frase de por que nada resolveu.
    fn caller<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Result<(String, CallOrigin), String>>;
    fn session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionPlace>, ListUnavailable>>;
    /// Recusa a sessão que um convidado ou par de fora vê, e também quando não deu para saber.
    fn ensure_unshared<'a>(&'a self, api: &'a Router, session: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// A sessão está no modo noite.
    fn night_includes<'a>(&'a self, session: &'a str) -> BoxFuture<'a, bool>;
    /// A recusa do modo noite para uma escrita da sessão, já anotada no diário dele; `None` fora do modo.
    fn night_refuse<'a>(&'a self, session: &'a str, detail: String) -> BoxFuture<'a, Option<String>>;
    /// A voz do dono está no turno de uma fala dele: só aí ela escreve num serviço externo.
    fn voice_in_spoken_turn(&self) -> bool;
    /// A chamada de voz aberta do dono.
    fn voice_call(&self) -> Option<u64>;
    /// A voz escreveu num serviço externo pela chamada `call` e deu certo.
    fn voice_wrote(&self, call: u64, integration: &str, tool: &str);
    /// Abre o endereço no navegador padrão desta máquina.
    fn open_browser<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<(), AccountError>>;
    /// Antes de gravar uma mudança de integração.
    fn integrations_changing(&self);
    /// Depois de uma mudança de integração que deu certo.
    fn integrations_changed(self: Arc<Self>);
}

/// Quem guarda o servidor num `Arc` o passa direto onde se pede `&dyn Host`.
impl<T: Host + ?Sized> Host for Arc<T> {
    fn integrations(&self) -> &IntegrationsService {
        (**self).integrations()
    }

    fn hangar_dir(&self) -> &Path {
        (**self).hangar_dir()
    }

    fn current_server_id(&self) -> String {
        (**self).current_server_id()
    }

    fn peers(&self) -> &PeerClient {
        (**self).peers()
    }

    fn edge(&self) -> Edge {
        (**self).edge()
    }

    fn listen_port(&self) -> u16 {
        (**self).listen_port()
    }

    fn account_env(&self) -> &AccountEnvironment {
        (**self).account_env()
    }

    fn is_login_guest(&self, request: &Request) -> bool {
        (**self).is_login_guest(request)
    }

    fn machines(&self) -> BoxFuture<'_, Vec<Machine>> {
        (**self).machines()
    }

    fn caller<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Result<(String, CallOrigin), String>> {
        (**self).caller(headers)
    }

    fn session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionPlace>, ListUnavailable>> {
        (**self).session(name)
    }

    fn ensure_unshared<'a>(&'a self, api: &'a Router, session: &'a str) -> BoxFuture<'a, Result<(), String>> {
        (**self).ensure_unshared(api, session)
    }

    fn night_includes<'a>(&'a self, session: &'a str) -> BoxFuture<'a, bool> {
        (**self).night_includes(session)
    }

    fn night_refuse<'a>(&'a self, session: &'a str, detail: String) -> BoxFuture<'a, Option<String>> {
        (**self).night_refuse(session, detail)
    }

    fn voice_in_spoken_turn(&self) -> bool {
        (**self).voice_in_spoken_turn()
    }

    fn voice_call(&self) -> Option<u64> {
        (**self).voice_call()
    }

    fn voice_wrote(&self, call: u64, integration: &str, tool: &str) {
        (**self).voice_wrote(call, integration, tool)
    }

    fn open_browser<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<(), AccountError>> {
        (**self).open_browser(url)
    }

    fn integrations_changing(&self) {
        (**self).integrations_changing();
    }

    fn integrations_changed(self: Arc<Self>) {
        T::integrations_changed((*self).clone());
    }
}
