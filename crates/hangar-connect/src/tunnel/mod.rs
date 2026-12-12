//! Cliente do túnel do Connect falando o protocolo do `frpc` da `control::FRP_VERSION` com o `frps` da VPS.

pub mod codec;
pub mod control;
pub mod crypto;
#[cfg(any(test, feature = "test-frps"))]
pub mod fake_frps;
pub mod transport;
pub mod work;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use transport::{Endpoint, Mux, TransportError};
use work::LocalDialer;

/// O que o supervisor vê do túnel. Depois da primeira tentativa o último erro fica até o próximo
/// login dar certo, sem voltar a `Connecting`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelState {
    Connecting,
    /// `up`: hosts com o proxy aceito pelo `frps` nesta sessão; logado não quer dizer site no ar.
    LoggedIn { up: BTreeSet<String> },
    LoginRefused { reason: String },
    /// Logado, mas o `frps` recusou o proxy destes hosts (host → motivo); os de `up` seguem no ar.
    ProxyRefused { refused: BTreeMap<String, String>, up: BTreeSet<String> },
    Down { cause: String },
}

/// Host publicado: vira um proxy https com o mesmo nome e domínio.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub host: String,
}

/// Abre a sessão até o `frps`; os testes trocam a rede pelo `frps` falso.
#[derive(Clone)]
pub struct Dialer(Arc<dyn Fn() -> BoxFuture<'static, Result<Mux, TransportError>> + Send + Sync>);

impl Dialer {
    pub fn net(endpoint: Endpoint) -> Self {
        let endpoint = Arc::new(endpoint);
        Self::custom(move || {
            let endpoint = endpoint.clone();
            async move { transport::connect(&endpoint).await }
        })
    }

    pub fn custom<F, Fut>(dial: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Mux, TransportError>> + Send + 'static,
    {
        Self(Arc::new(move || Box::pin(dial())))
    }

    async fn dial(&self) -> Result<Mux, TransportError> {
        (self.0)().await
    }
}

pub struct TunnelConfig {
    pub dialer: Dialer,
    /// `auth.token` do `frps`.
    pub token: String,
    /// Vai em `metas.key` do Login: é por ela que o plugin do `frps` acha a máquina.
    pub machine_key: String,
    pub hostname: String,
    pub sites: Vec<Site>,
}

impl TunnelConfig {
    /// `endpoint.extra_root` segue para o TLS; o hostname é o do sistema, como o `frpc` mandava.
    pub fn new(endpoint: Endpoint, token: String, machine_key: String, sites: Vec<Site>) -> Self {
        let hostname = sysinfo::System::host_name().unwrap_or_default();
        Self { dialer: Dialer::net(endpoint), token, machine_key, hostname, sites }
    }
}

pub struct Tunnel;

impl Tunnel {
    /// Sobe a sessão de controle e a mantém de pé, refazendo o login a cada queda, até `stop`.
    /// Os visitantes vão para o Caddy desta máquina.
    pub fn start(config: TunnelConfig) -> TunnelHandle {
        Self::start_with_local(config, LocalDialer::caddy())
    }

    /// Como `start`, entregando os visitantes em `local`.
    pub fn start_with_local(config: TunnelConfig, local: LocalDialer) -> TunnelHandle {
        let (state_tx, state) = watch::channel(TunnelState::Connecting);
        let (sites, sites_rx) = watch::channel(config.sites.clone());
        let (stop, stop_rx) = watch::channel(false);
        let (work_tx, work_rx) = mpsc::unbounded_channel();
        let work_sites = sites_rx.clone();
        let task = tokio::spawn(async move {
            tokio::join!(
                control::run(config, state_tx, sites_rx, stop_rx, work_tx),
                work::serve(work_rx, work_sites, local),
            );
        });
        TunnelHandle { state, sites, stop, task }
    }
}

pub struct TunnelHandle {
    state: watch::Receiver<TunnelState>,
    sites: watch::Sender<Vec<Site>>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl TunnelHandle {
    pub fn events(&self) -> watch::Receiver<TunnelState> {
        self.state.clone()
    }

    /// Abre e fecha proxies na sessão viva, sem novo login.
    pub fn set_sites(&self, sites: Vec<Site>) {
        self.sites.send_replace(sites);
    }

    /// Fecha a sessão avisando o `frps` e espera a tarefa acabar.
    pub async fn stop(mut self) {
        self.stop.send_replace(true);
        let _ = (&mut self.task).await;
    }
}

impl Drop for TunnelHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}
