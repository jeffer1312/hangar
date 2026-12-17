use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct ProviderConfig {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub executable_path: String,
    pub model_path: String,
    pub language: String,
    pub converter_path: String,
}

#[derive(Clone, Deserialize, Default)]
#[serde(default)]
pub struct ConfigSnapshot {
    pub providers: Vec<ProviderConfig>,
    pub legacy: Option<ProviderConfig>,
    pub vocabulary: String,
    pub user_vocabulary: Option<String>,
    pub state_path: String,
    pub dictation_max_minutes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transcription {
    pub text: String,
    pub provider: String,
    /// O tipo do serviço para a telemetria (`events::DICTATION_PROVIDERS`); o nome exibido pode ser escolha da pessoa.
    #[serde(skip)]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aviso: Option<String>,
}

/// Todo código que a transcrição devolve em `TranscriptionError::code`, inclusive os do Whisper local e da conversão
/// do áudio, que não começam por `transcription_`.
pub const ERROR_CODES: [&str; 23] = [
    "audio_conversion_failed", "audio_converter_missing", "audio_scratch_failed",
    "transcription_audio_empty", "transcription_busy", "transcription_config_unavailable", "transcription_empty",
    "transcription_local_unavailable", "transcription_network_failed", "transcription_not_configured",
    "transcription_provider_failed", "transcription_provider_missing", "transcription_response_invalid", "transcription_timeout",
    "whisper_executable_missing", "whisper_identity_failed", "whisper_model_missing", "whisper_port_failed",
    "whisper_port_not_owned", "whisper_recovery_failed", "whisper_start_failed", "whisper_stopping", "whisper_timeout",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranscriptionError {
    pub status: u16,
    pub code: String,
    pub detail: String,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Dictation,
    File,
    Video,
}

/// (por serviço, total) do ditado: áudio mais longo leva mais num Whisper local.
pub fn dictation_limits(minutes: u64) -> (u64, u64) {
    let recording = if minutes == 0 { 5 } else { minutes.min(30) } * 60;
    ((recording / 3).max(60), recording.max(150))
}

impl Profile {
    pub fn limits(self) -> (u64, u64) {
        match self {
            Self::Dictation => (60, 150),
            Self::File => (120, 240),
            Self::Video => (60, 120),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dictation_deadline_follows_the_recording_ceiling() {
        assert_eq!(dictation_limits(0), (100, 300), "sem escolha: 5 min");
        assert_eq!(dictation_limits(5), (100, 300));
        assert_eq!(dictation_limits(2), (60, 150), "gravação curta mantém o piso de antes");
        assert_eq!(dictation_limits(30), (600, 1800));
        assert_eq!(dictation_limits(90), (600, 1800), "acima de 30 não passa do teto");
    }

    /// Código novo na transcrição sem entrar em `ERROR_CODES` deixaria o áudio não ouvido do Assistente como lido.
    #[test]
    fn error_codes_are_every_code_the_transcription_returns() {
        // Nome de provedor, código de log e o aviso da reserva que transcreveu: não são erro devolvido.
        const NOT_ERRORS: [&str; 3] = ["whisper_cpp", "transcription_quota_persist_failed", "transcription_fallback"];
        let sources = [include_str!("audio.rs"), include_str!("cloud.rs"), include_str!("local.rs"), include_str!("process.rs"),
            include_str!("quota.rs"), include_str!("routes.rs"), include_str!("service.rs")];
        let mut found = std::collections::BTreeSet::new();
        for source in sources {
            let code = source.split("#[cfg(test)]").next().unwrap_or_default();
            for (start, _) in code.match_indices('"') {
                let rest = &code[start + 1..];
                let Some(end) = rest.find('"') else { continue };
                let literal = &rest[..end];
                let is_code = ["audio_", "whisper_", "transcription_"].iter().any(|p| literal.starts_with(p))
                    && literal.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
                if is_code && !NOT_ERRORS.contains(&literal) {
                    found.insert(literal);
                }
            }
        }
        assert_eq!(found, ERROR_CODES.into_iter().collect());
    }
}
