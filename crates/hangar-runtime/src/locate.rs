// crates/hangar-runtime/src/locate.rs
//! Qual conversa é a de cada sessão: a descoberta do próprio Rust (a da lista do dono), sem ir ao
//! Python.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::list::bridge::ListBridge;
use crate::transcript::InternalInfo;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A descoberta não respondeu (multiplexador fora, pastas ausentes) ou não sabe dizer se a sessão
/// existe; o código diz qual. "Não existe" é `Ok(None)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfoFailed(pub &'static str);

pub trait Locate: Send + Sync {
    fn info<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>>;
}

/// Descoberta que nunca responde: o hub sem ela fica na ligação com que nasceu (testes do hub).
pub struct Unavailable;

impl Locate for Unavailable {
    fn info<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async { Err(InfoFailed("locate_unavailable")) })
    }
}

/// A mesma resposta sempre (testes de unidade).
#[cfg(any(test, feature = "test-support"))]
pub struct Fixed(pub Option<InternalInfo>);

#[cfg(any(test, feature = "test-support"))]
impl Locate for Fixed {
    fn info<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async { Ok(self.0.clone()) })
    }
}

pub struct ListLocate {
    pub list: Arc<ListBridge>,
}

/// Uma rodada da lista travada (multiplexador, fatos do Python) não pendura `/history` e `/events`.
pub const LOCATE_TIMEOUT: Duration = Duration::from_secs(10);

impl Locate for ListLocate {
    fn info<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async move {
            tokio::time::timeout(LOCATE_TIMEOUT, self.find(name)).await.unwrap_or(Err(InfoFailed("locate_timeout")))
        })
    }
}

impl ListLocate {
    async fn find(&self, name: &str) -> Result<Option<InternalInfo>, InfoFailed> {
        let claude = self.list.env().dirs.as_ref().map(|d| d.claude.clone()).ok_or(InfoFailed("list_dirs_missing"))?;
        let row = self.list.find_row(name).await.map_err(|e| InfoFailed(e.code))?;
        Ok(row.map(|row| info_of(&row, &claude)))
    }
}

pub use crate::list::info::info_of;
pub use hangar_transcript::location::{queue_path, session_key};
