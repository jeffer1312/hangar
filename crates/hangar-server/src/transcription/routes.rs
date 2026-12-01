use crate::routes::AppState;
use crate::dictation::timing::{Step, timed};
use super::model::{ConfigSnapshot, Profile, TranscriptionError};

/// A leitura de disco fica fora do laço assíncrono.
pub(crate) async fn configuration_snapshot(state: &AppState) -> Result<crate::config_sync::runtime_values::ValueGuard, ()> {
    let config = crate::config_sync::runtime::RuntimeConfig::from_state(state).map_err(|error| {
        tracing::warn!(code = "transcription_config_unavailable", %error, "configuração de transcrição indisponível");
    })?;
    tokio::task::spawn_blocking(move || config.transcription_snapshot()).await.map_err(|error| {
        tracing::warn!(code = "transcription_config_unavailable", error = &error as &dyn std::error::Error, "leitura da configuração de transcrição falhou");
    })
}

pub(crate) async fn configuration(state: &AppState) -> Result<ConfigSnapshot, TranscriptionError> {
    let failed = || TranscriptionError { status: 503, code: "transcription_config_unavailable".into(),
        detail: "A configuração de transcrição não está disponível.".into() };
    let mut snapshot = configuration_snapshot(state).await.map_err(|_| failed())?;
    serde_json::from_value(snapshot.take()).map_err(|error| {
        // Só a categoria: a mensagem do serde pode citar o valor, e ali há chaves.
        tracing::warn!(code = "transcription_config_unavailable", kind = ?error.classify(), "configuração de transcrição com formato inválido");
        failed()
    })
}

/// Transcrição pedida dentro do próprio servidor (ditado, anexo, vídeo), sem passar pelo Python.
pub(crate) async fn transcribe_here(state: &AppState, content: bytes::Bytes, filename: Option<String>, profile: Profile)
    -> Result<super::model::Transcription, TranscriptionError> {
    let (started, bytes) = (std::time::Instant::now(), content.len());
    crate::dictation::timing::received(bytes, crate::dictation::timing::audio_duration(&content));
    // Os provedores configurados (tipo:modelo), nunca chave nem endereço: o erro não diz qual foi tentado.
    let mut providers = String::new();
    let result = match state.transcription_slots.clone().try_acquire_owned() {
        Err(_) => Err(TranscriptionError { status: 503, code: "transcription_busy".into(), detail: "As vagas de transcrição estão ocupadas. Tente novamente.".into() }),
        Ok(_slot) => match timed(Step::Config, configuration(state)).await {
            Ok(snapshot) => {
                providers = snapshot.providers.iter().chain(snapshot.legacy.iter())
                    .map(|p| format!("{}:{}", p.kind, if p.model.is_empty() { "-" } else { &p.model })).collect::<Vec<_>>().join(",");
                timed(Step::Config, state.transcription.configure(snapshot)).await;
                timed(Step::Stt, state.transcription.transcribe(content, filename, profile)).await
            }
            Err(error) => Err(error),
        },
    };
    // O aviso só existe quando um provedor anterior falhou e a reserva transcreveu.
    let code = match &result {
        Ok(t) if t.aviso.as_deref().is_some_and(|a| !a.is_empty()) => Some("transcription_fallback"),
        Ok(_) => None,
        Err(e) => Some(e.code.as_str()),
    };
    crate::dictation::timing::transcribed(result.as_ref().ok().map(|t| (t.provider.as_str(), t.kind)), code);
    if let Err(error) = &result {
        state.diag.report_with("transcription.failed", "", &error.code, "A transcrição falhou.",
            serde_json::json!({"status": error.status, "detalhe": error.detail, "provedores": providers,
                "perfil": serde_json::to_value(profile).ok(), "bytes": bytes, "ms": started.elapsed().as_millis() as u64}));
    }
    result
}
