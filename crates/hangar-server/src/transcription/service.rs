use super::model::{ConfigSnapshot, Profile, Transcription, TranscriptionError};
use super::{cloud::{self, AttemptFailure}, quota::{self, Quota, Verdict}};
use super::local::LocalWhisper;
use bytes::Bytes;
use tokio::sync::{RwLock, Mutex};
use std::time::Duration;

pub struct TranscriptionService {
    snapshot: RwLock<ConfigSnapshot>,
    client: reqwest::Client,
    quota: Mutex<Quota>,
    local: LocalWhisper,
    refused_formats: cloud::RefusedFormats,
}

impl Default for TranscriptionService {
    fn default() -> Self {
        Self { snapshot: RwLock::new(ConfigSnapshot::default()), quota: Mutex::new(Quota::default()), local: LocalWhisper::default(),
            refused_formats: Default::default(),
            client: crate::http_client().redirect(reqwest::redirect::Policy::none())
                .user_agent("hangar/1.0").connect_timeout(Duration::from_secs(10))
                .build().expect("Cliente HTTP de transcrição com parâmetros válidos") }
    }
}

impl TranscriptionService {
    pub(super) fn client(&self) -> &reqwest::Client { &self.client }

    /// Recupera a posse antes de atender pedidos, inclusive em um servidor sem atividade.
    pub async fn recover_on_startup(&self, home: &std::path::Path) {
        self.local.recover_registered(&home.join(".hangar/transcription-wait.json").to_string_lossy()).await;
    }

    pub async fn configure(&self, mut snapshot: ConfigSnapshot) {
        if let Some(extra) = snapshot.user_vocabulary.take() {
            snapshot.vocabulary = super::vocabulary::assemble(&extra);
        }
        self.local.reconcile(&snapshot.providers).await;
        self.local.recover_registered(&snapshot.state_path).await;
        self.quota.lock().await.load(&snapshot.state_path);
        *self.snapshot.write().await = snapshot;
    }

    pub async fn transcribe(&self, content: Bytes, filename: Option<String>, profile: Profile)
        -> Result<Transcription, TranscriptionError> {
        let snapshot = self.snapshot.read().await.clone();
        self.run(snapshot, content, filename, profile).await
    }

    pub async fn transcribe_provider(&self, id: &str, content: Bytes, filename: Option<String>)
        -> Result<Transcription, TranscriptionError> {
        let mut snapshot = self.snapshot.read().await.clone();
        snapshot.providers.retain(|p| p.id == id);
        snapshot.legacy = None;
        if snapshot.providers.is_empty() {
            return Err(TranscriptionError { status: 404, code: "transcription_provider_missing".into(),
                detail: "Serviço de transcrição não encontrado.".into() });
        }
        self.run(snapshot, content, filename, Profile::Dictation).await
    }

    async fn run(&self, snapshot: ConfigSnapshot, content: Bytes, filename: Option<String>, profile: Profile)
        -> Result<Transcription, TranscriptionError> {
        if content.is_empty() {
            return Err(TranscriptionError { status: 400, code: "transcription_audio_empty".into(),
                detail: "A gravação não contém áudio.".into() });
        }
        let (per_provider, budget) = match profile {
            Profile::Dictation => super::model::dictation_limits(snapshot.dictation_max_minutes),
            _ => profile.limits(),
        };
        let legacy = snapshot.providers.is_empty();
        // O antigo tinha 120 s fixos; o ditado longo precisa do prazo dele também ali.
        let (per_provider, budget) = if legacy && !matches!(profile, Profile::Dictation) { (120, 120) } else { (per_provider, budget) };
        let providers = if legacy { snapshot.legacy.into_iter().collect::<Vec<_>>() } else { snapshot.providers };
        if providers.is_empty() {
            return Err(TranscriptionError { status: 503, code: "transcription_not_configured".into(),
                detail: "Nenhum serviço de transcrição está configurado.".into() });
        }
        let free: Vec<_> = {
            let quota = self.quota.lock().await;
            providers.iter().filter(|p| quota.wait(&p.id).is_none()).cloned().collect()
        };
        let queue = if free.is_empty() { providers } else { free };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(budget);
        let mut first: Option<TranscriptionError> = None;
        let mut reasons = Vec::new();
        for provider in queue {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining < Duration::from_secs(5) { break; }
            let timeout = remaining.min(Duration::from_secs(per_provider));
            let name = cloud::display_name(&provider);
            let result = if matches!(provider.kind.as_str(), "openai" | "elevenlabs") {
                cloud::transcribe(&self.client, &self.refused_formats, &provider, content.clone(), filename.as_deref(), &snapshot.vocabulary, timeout).await
            } else if provider.kind == "whisper_cpp" {
                self.local.transcribe(&provider, content.clone(), filename.as_deref(), &snapshot.vocabulary, &snapshot.state_path, timeout).await
            } else {
                Err(AttemptFailure::unavailable("transcription_local_unavailable", "O serviço local de transcrição não está disponível."))
            };
            match result {
                Ok(text) => {
                    self.quota.lock().await.update(&provider.id, None, None);
                    let aviso = if reasons.is_empty() { None } else {
                        Some(format!("Transcrito pelo {name}: {}", reasons.join("; ")))
                    };
                    return Ok(Transcription { text, provider: name, kind: telemetry_kind(&provider), aviso });
                }
                Err(failure) => {
                    if failure.error.code == "whisper_stopping" { return Err(failure.error); }
                    if first.is_none() {
                        first = Some(TranscriptionError { detail: format!("{name}: {}", failure.error.detail), ..failure.error.clone() });
                    }
                    let (verdict, until) = quota::classify(&provider.kind, &failure);
                    if matches!(verdict, Verdict::Quota) {
                        self.quota.lock().await.update(&provider.id, until,
                            Some(format!("sem cota ({})", failure.status.unwrap_or_default())));
                    }
                    reasons.push(quota::reason(&name, &verdict, &failure));
                }
            }
        }
        let mut error = first.unwrap_or_else(|| TranscriptionError { status: 504,
            code: "transcription_timeout".into(), detail: "Nenhum serviço de transcrição respondeu a tempo.".into() });
        if reasons.len() > 1 { error.detail.push_str(&format!(" (depois: {})", reasons[1..].join("; "))); }
        Err(error)
    }

    pub async fn status(&self) -> Vec<serde_json::Value> {
        let snapshot = self.snapshot.read().await;
        let quota = self.quota.lock().await;
        snapshot.providers.iter().map(|p| {
            let wait = quota.wait(&p.id);
            let (state, error) = self.local.status(&p.id);
            serde_json::json!({"id":p.id,"kind":p.kind,"name":cloud::display_name(p),
                "waiting_until":wait.as_ref().map(|w| w.until), "reason":wait.and_then(|w| w.reason),
                "state":if p.kind == "whisper_cpp" {Some(state)} else {None}, "error":error})
        }).collect()
    }

    pub async fn shutdown(&self) {
        self.local.shutdown().await;
    }
}

/// O serviço nas listas da telemetria: o Groq usa o formato da OpenAI e se distingue pelo endereço.
fn telemetry_kind(provider: &super::model::ProviderConfig) -> &'static str {
    let groq = reqwest::Url::parse(provider.base_url.trim()).ok()
        .and_then(|url| url.host_str().map(|host| host == "groq.com" || host.ends_with(".groq.com"))).unwrap_or(false);
    if provider.kind == "openai" && groq { return "groq"; }
    hangar_telemetry::events::Code::known(&provider.kind, hangar_telemetry::events::DICTATION_PROVIDERS).as_str()
}

#[cfg(test)]
#[path = "status_deadline_tests.rs"]
mod public_status_deadline_tests;
