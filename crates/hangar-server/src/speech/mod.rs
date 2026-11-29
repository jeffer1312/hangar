//! Leitura em voz alta, narração e os consumidores do cliente externo de texto.
pub use hangar_speech::{SpeechError, config, tts};
pub mod http;
mod body;
pub(crate) mod history;
pub mod text_client;
pub mod narration;
pub mod thought;
pub mod translations;
pub mod suggestion;

#[derive(Default)]
pub struct Service {
    pub tts: tts::Service,
    pub thought: thought::Service,
    pub translations: translations::Service,
}

pub async fn configuration(state: &crate::routes::AppState) -> Result<config::SpeechConfig, SpeechError> {
    let home = state.accounts.env.home.clone();
    let claude = state.accounts.env.claude_base.clone();
    let backend = crate::install_root::root(&home).map(|root| root.join("backend"));
    tokio::task::spawn_blocking(move || config::SpeechConfig::load(&home, &claude, backend.as_deref()))
        .await.map_err(|_| SpeechError::new(503, "Não foi possível carregar a configuração de voz."))?
}
