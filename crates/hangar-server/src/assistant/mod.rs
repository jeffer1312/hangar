//! O Assistente neste servidor: as rotas, o MCP das rodadas, os motores e o que o serviço
//! (`hangar-assistant-service`) usa daqui.
mod agenda;
pub mod background;
mod call;
pub mod drawing;
pub mod enable;
mod help;
mod host;
pub mod http;
mod integration_page;
pub(crate) mod look;
pub mod mcp;
mod media;
mod memory;
pub(crate) mod owner_context;
pub mod round;
pub mod suggest;
mod web;
pub mod zap;

use std::sync::Arc;

use hangar_assistant::{Error, Store};
use hangar_assistant_service as service;
use hangar_integrations::{IntegrationConfig, config_fingerprint};

use crate::routes::AppState;

pub(crate) use call::{VOICE_LIVE, turn_on};
pub use round::spawn;
pub use service::{ActiveRound, Assistant, RoundWrites, engine};
pub(crate) use service::{ROUND_CLOSED, SharedHost, blocking, followup, lock};

/// O estado como o `Host` do serviço do Assistente.
pub(crate) fn shared(st: &Arc<AppState>) -> SharedHost {
    st.clone()
}

/// O banco do Assistente desta máquina (aberto no primeiro uso) dentro de `blocking`.
pub(crate) async fn with_store<T: Send + 'static>(
    st: &Arc<AppState>,
    run: impl FnOnce(&Arc<Store>) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    service::with_store(&shared(st), run).await
}

/// O `config_fingerprint` em hex, como o cartão de ação o guarda.
pub(crate) fn fingerprint_hex(config: &IntegrationConfig) -> String {
    config_fingerprint(config).iter().map(|b| format!("{b:02x}")).collect()
}

/// Os anexos do dono ficam no cofre dos anexos das sessões (`~/.hangar/uploads`), numa pasta só do Assistente: a
/// chave de projeto das sessões sempre termina em hash (`uploads::store::project_key`) e nunca dá este nome.
pub(crate) const UPLOADS_PROJECT: &str = "assistant";
pub(crate) const UPLOADS_FOLDER: &str = "conversation";

/// O cofre dos anexos, com o relógio e o sufixo dos nomes que as sessões usam.
pub(crate) fn uploads(st: &AppState) -> std::io::Result<crate::uploads::store::UploadStore> {
    Ok(crate::uploads::store::UploadStore::new(&st.hangar_dir.join("uploads"))?.with_naming(st.upload_naming.clone()))
}
