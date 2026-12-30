//! O controle de mídia do sistema: MPRIS no Linux, SMTC no Windows, atrás de um trait.

use std::sync::Arc;

use futures_util::future::BoxFuture;

use crate::clock::Clock;
use crate::model::{Art, Command, MusicError, Player, PlayerId};

#[cfg(any(target_os = "linux", windows, test))]
pub(crate) mod art;
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(any(windows, test))]
mod smtc;

/// Os players de mídia do sistema; um por sistema, dublê nos testes.
pub trait SystemPlayers: Send + Sync {
    /// Os players do sistema, ordenados por `id` para o ativo não alternar pela ordem do sistema.
    fn list(&self) -> BoxFuture<'_, Result<Vec<Player>, MusicError>>;
    fn send(&self, id: &PlayerId, command: &Command) -> BoxFuture<'_, Result<(), MusicError>>;
    /// A capa atual; `None` quando o player não tem, ela sumiu ou já é outra que não a de `key` (o `art_key` da leitura).
    fn art(&self, id: &PlayerId, key: Option<String>) -> BoxFuture<'_, Result<Option<Art>, MusicError>>;
}

/// O leitor desta plataforma; `None` onde o Hangar não lê o controle de mídia (macOS).
pub fn local(clock: Arc<dyn Clock>) -> Option<Arc<dyn SystemPlayers>> {
    #[cfg(target_os = "linux")]
    return Some(Arc::new(mpris::MprisPlayers::new(clock)));
    #[cfg(windows)]
    return Some(Arc::new(smtc::SmtcPlayers::new(clock)));
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = clock;
        None
    }
}
