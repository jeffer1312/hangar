//! Modelos do serviço de transcrição em uso: a lista do provedor, o preço conhecido e o tempo medido neste servidor.
use super::{cloud, model::{ConfigSnapshot, ProviderConfig, TranscriptionError}, routes::configuration};
use crate::{config_sync::runtime::RuntimeConfig, routes::AppState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, path::Path, sync::Mutex, time::{Duration, Instant}};

const FILE_NAME: &str = "transcription-models.json";
const LIST_TIMEOUT: Duration = Duration::from_secs(8);
const MEASURE_TIMEOUT: Duration = Duration::from_secs(20);
const FRESH_SECONDS: i64 = 6 * 60 * 60;
static MEASURE_AUDIO: &[u8] = include_bytes!("measure.wav");
static WRITES: Mutex<()> = Mutex::new(());

const SUGGESTED: [&str; 4] = ["cohere/transcribe-2", "mistralai/voxtral-mini-transcribe-3-1",
    "openai/whisper-large-v3-turbo", "mistralai/voxtral-mini-transcribe"];

/// Modelos do ElevenLabs que transcrevem gravação; os de tempo real usam outra rota.
const ELEVENLABS: [(&str, &str); 3] = [("scribe_v3", "Scribe v3"), ("scribe_v2", "Scribe v2"), ("scribe_v2_medical", "Scribe v2 Medical")];

/// A API do OpenRouter não diz se o preço é por segundo, hora ou token. Aqui só entra o modelo cuja página diz "/second".
const PRICED_PER_SECOND: &[&str] = &[
    "assemblyai/universal-3-5-pro", "assemblyai/universal-3-6-pro", "cohere/transcribe-2", "cohere/transcribe-2-nano",
    "deepgram/nova-3", "elevenlabs/scribe-v2", "elevenlabs/scribe-v2-medical", "elevenlabs/scribe-v3",
    "fish-audio/transcribe-1", "fish-audio/transcribe-1-pro", "google/chirp-3", "inworld/inworld-stt-1.5",
    "meta/muse-voice-transcribe-1.0", "mistralai/voxtral-mini-3b-2507", "mistralai/voxtral-mini-transcribe",
    "mistralai/voxtral-mini-transcribe-3-0", "mistralai/voxtral-mini-transcribe-3-1", "mistralai/voxtral-small-24b-2507-stt",
    "mistralai/voxtral-small-transcribe-3-0", "mistralai/voxtral-small-transcribe-3-1", "moondream/parakeet-ultra",
    "nvidia/nemotron-3.5-asr-streaming-multilingual-0.6b", "nvidia/nemotron-3.5-transcribe", "nvidia/parakeet-tdt-0.6b-v3",
    "openai/gpt-transcribe", "openai/whisper-1", "openai/whisper-large-v3", "openai/whisper-large-v3-turbo",
    "qwen/qwen3-asr-0.6b", "qwen/qwen3-asr-1.7b", "stepfun/stepaudio-3-asr-max", "x-ai/grok-stt-2.0",
];

/// Famílias conhecidas pelo próprio nome, que dispensam a marca na frente.
const SELF_NAMED: [&str; 6] = ["voxtral", "whisper", "gpt", "gemini", "grok", "qwen"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Model {
    pub id: String,
    pub name: String,
    pub suggested: bool,
    pub price_per_hour: Option<f64>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Measured { ms: u64, at: i64 }

/// O que fica em disco de cada serviço.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// 0 = a lista nunca foi buscada.
    at: i64,
    listed: bool,
    /// Por que a última busca falhou; `None` = a lista é a de agora.
    stale_code: Option<String>,
    models: Vec<Model>,
    measured: BTreeMap<String, Measured>,
}

/// A busca que falhou. `network` = o serviço nem respondeu; `service` = respondeu o que não serve.
struct Failure { code: &'static str, detail: String }

type Store = BTreeMap<String, Saved>;

fn error(status: u16, code: &str, detail: &str) -> TranscriptionError {
    TranscriptionError { status, code: code.into(), detail: detail.into() }
}

fn now() -> i64 { chrono::Utc::now().timestamp() }

fn active(snapshot: ConfigSnapshot) -> Option<ProviderConfig> { snapshot.providers.into_iter().next().or(snapshot.legacy) }

/// O serviço que a medida e a troca aceitam: o Whisper local usa o arquivo da configuração, não um nome.
fn remote(snapshot: ConfigSnapshot) -> Result<ProviderConfig, TranscriptionError> {
    match active(snapshot) {
        None => Err(error(503, "transcription_not_configured", "Nenhum serviço de transcrição está configurado.")),
        Some(provider) if provider.kind == "whisper_cpp" => Err(error(400, "transcription_local_unavailable",
            "O Whisper local usa o arquivo de modelo da configuração dele.")),
        Some(provider) => Ok(provider),
    }
}

fn base(provider: &ProviderConfig) -> &str {
    let base = provider.base_url.trim();
    if base.is_empty() { cloud::OPENAI_BASE } else { base.trim_end_matches('/') }
}

/// A chave do arquivo: só o endereço, sem usuário nem consulta, onde pode haver segredo.
fn address(provider: &ProviderConfig) -> String {
    if provider.kind == "elevenlabs" { return "https://api.elevenlabs.io".into(); }
    reqwest::Url::parse(base(provider)).map(|url| {
        let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
        format!("{}://{}{port}{}", url.scheme(), url.host_str().unwrap_or(""), url.path().trim_end_matches('/'))
    }).unwrap_or_default()
}

fn read_store(path: &Path) -> io::Result<Store> {
    match hangar_core::fs::read_replaced(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw).unwrap_or_else(|cause| {
            tracing::warn!(%cause, "{FILE_NAME} ilegível; as medidas recomeçam");
            Store::default()
        })),
        Err(cause) if cause.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
        Err(cause) => Err(cause),
    }
}

async fn on_disk<T: Send + 'static>(work: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(io::Error::other)?
}

async fn read_saved(state: &AppState, address: String) -> io::Result<Saved> {
    let path = state.hangar_dir.join(FILE_NAME);
    on_disk(move || Ok(read_store(&path)?.remove(&address).unwrap_or_default())).await
}

async fn change_saved(state: &AppState, address: String, change: impl FnOnce(&mut Saved) + Send + 'static) -> io::Result<()> {
    let path = state.hangar_dir.join(FILE_NAME);
    on_disk(move || {
        let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = read_store(&path)?;
        change(store.entry(address).or_default());
        hangar_core::fs::atomic_write(&path, &serde_json::to_vec_pretty(&store)?)
    }).await
}

/// A resposta do contrato. O modelo em uso entra mesmo fora da lista, para levar a medida dele.
fn reply(provider: &ProviderConfig, saved: &Saved) -> Value {
    let local = provider.kind == "whisper_cpp";
    let selected = if local { "" } else { cloud::effective_model(provider) };
    let mut models = saved.models.clone();
    if !local && !models.iter().any(|m| m.id == selected) {
        models.push(Model { id: selected.into(), name: selected.into(), suggested: false, price_per_hour: None });
    }
    let models: Vec<Value> = models.into_iter().map(|m| json!({"measured": saved.measured.get(&m.id), "id": m.id, "name": m.name,
        "suggested": m.suggested, "price_per_hour": m.price_per_hour})).collect();
    let mut body = json!({"provider": {"id": provider.id, "kind": provider.kind, "name": cloud::display_name(provider)},
        "selected": selected, "listed": saved.listed, "stale": saved.stale_code.is_some(), "models": models});
    if let Some(code) = &saved.stale_code { body["stale_code"] = json!(code); }
    body
}

pub(crate) async fn list(state: &AppState, refresh: bool) -> Result<Value, TranscriptionError> {
    let Some(provider) = active(configuration(state).await?) else {
        return Ok(json!({"provider": null, "selected": "", "listed": false, "stale": false, "models": []}));
    };
    if provider.kind == "whisper_cpp" { return Ok(reply(&provider, &Saved::default())); }
    let address = address(&provider);
    let mut saved = read_saved(state, address.clone()).await.unwrap_or_else(|cause| {
        tracing::warn!(%cause, "{FILE_NAME} não pôde ser lido");
        Saved::default()
    });
    // Sem lista não se guarda: a chave ou o serviço pode ter mudado no mesmo endereço.
    if !refresh && saved.listed && saved.stale_code.is_none() && now() - saved.at < FRESH_SECONDS { return Ok(reply(&provider, &saved)); }
    match fetch(state.transcription.client(), &provider).await {
        Ok(models) => {
            saved.at = now();
            saved.stale_code = None;
            saved.listed = models.is_some();
            saved.models = models.unwrap_or_default();
        }
        Err(Failure { code, detail }) => {
            tracing::warn!(cause = %detail, "a lista de modelos de transcrição não carregou");
            if saved.at == 0 {
                return Err(error(502, "erro_transcription_models", &format!("A lista de modelos não carregou: {detail}")));
            }
            saved.stale_code = saved.listed.then(|| code.to_owned());
        }
    }
    let fresh = saved.clone();
    // Só a lista: uma medida pode ter terminado durante a busca.
    if let Err(cause) = change_saved(state, address, move |disk| *disk = Saved { measured: std::mem::take(&mut disk.measured), ..fresh }).await {
        tracing::warn!(%cause, "a lista de modelos de transcrição não foi gravada");
    }
    Ok(reply(&provider, &saved))
}

/// `expected` é o serviço que a tela mostrava: outro aparelho pode ter trocado a fila.
pub(crate) async fn select(state: &AppState, expected: Option<String>, model: String) -> Result<Value, TranscriptionError> {
    let changed = || error(409, "erro_transcription_provider_changed", "O serviço de transcrição mudou. Atualize a lista e escolha de novo.");
    let snapshot = configuration(state).await?;
    let current = snapshot.providers.first().or(snapshot.legacy.as_ref()).map(|p| p.id.as_str());
    if expected.is_some() && expected.as_deref() != current { return Err(changed()); }
    remote(snapshot)?;
    let failed = |cause: String| {
        tracing::warn!(%cause, "o modelo de transcrição não foi gravado");
        error(500, "transcription_config_unavailable", "Não foi possível gravar o modelo de transcrição.")
    };
    let config = RuntimeConfig::from_state(state).map_err(failed)?;
    let saved = tokio::task::spawn_blocking(move || config.set_transcription_model(expected.as_deref(), &model)).await
        .map_err(|cause| failed(cause.to_string()))?.map_err(|cause| failed(cause.message))?;
    if !saved { return Err(changed()); }
    let provider = remote(configuration(state).await?)?;
    let saved = read_saved(state, address(&provider)).await.unwrap_or_else(|cause| {
        tracing::warn!(%cause, "{FILE_NAME} não pôde ser lido");
        Saved::default()
    });
    Ok(reply(&provider, &saved))
}

/// Uma chamada direta: fora da fila de serviços, para a falha de um modelo não pôr o serviço em espera de cota.
pub(crate) async fn measure(state: &AppState, model: String) -> Result<Value, TranscriptionError> {
    let _slot = state.transcription_slots.clone().try_acquire_owned().map_err(|_| error(503, "transcription_busy",
        "As vagas de transcrição estão ocupadas. Tente novamente."))?;
    let snapshot = configuration(state).await?;
    let vocabulary = super::vocabulary::assemble(snapshot.user_vocabulary.as_deref().unwrap_or(""));
    let mut provider = remote(snapshot)?;
    provider.model = model.clone();
    let started = Instant::now();
    cloud::transcribe(state.transcription.client(), &Default::default(), &provider, bytes::Bytes::from_static(MEASURE_AUDIO), Some("audio.wav"),
        &vocabulary, MEASURE_TIMEOUT).await.map_err(|failure| failure.error)?;
    let measured = Measured { ms: started.elapsed().as_millis() as u64, at: now() };
    let id = model.clone();
    change_saved(state, address(&provider), move |saved| { saved.measured.insert(id, measured); }).await.map_err(|cause| {
        tracing::warn!(%cause, "a medida do modelo de transcrição não foi gravada");
        error(500, "transcription_config_unavailable", "O modelo respondeu, mas a medida não foi gravada.")
    })?;
    Ok(json!({"model": model, "ms": measured.ms, "at": measured.at}))
}

/// `None` = o serviço não mostra a lista dele; erro = a busca falhou agora.
async fn fetch(client: &reqwest::Client, provider: &ProviderConfig) -> Result<Option<Vec<Model>>, Failure> {
    if provider.kind == "elevenlabs" {
        return Ok(Some(ELEVENLABS.iter().map(|(id, name)| Model { id: (*id).into(), name: (*name).into(), suggested: true,
            price_per_hour: None }).collect()));
    }
    let base = base(provider);
    let openrouter = cloud::is_openrouter(base);
    let key = provider.api_key.trim();
    let mut request = client.get(format!("{base}/models{}", if openrouter { "?output_modalities=transcription" } else { "" })).timeout(LIST_TIMEOUT);
    // A lista do OpenRouter é pública: a chave não precisa viajar.
    if !openrouter && !key.is_empty() { request = request.bearer_auth(key); }
    let network = |e: reqwest::Error| Failure { code: "network", detail: crate::jev_aux::without_key(&e.without_url().to_string(), key) };
    let service = |detail: String| Failure { code: "service", detail };
    let response = request.send().await.map_err(network)?;
    let status = response.status().as_u16();
    let raw = cloud::response_bytes(response).await
        .map_err(|cause| cause.map_or_else(|| service("resposta grande demais".into()), network))?;
    match status {
        200..=299 => match parse(&raw, openrouter) {
            Some(models) => Ok((!models.is_empty()).then_some(models)),
            None => Err(service("a resposta não é uma lista de modelos".into())),
        },
        404 | 405 => Ok(None),
        // Chave restrita pode transcrever sem poder listar.
        401 | 403 if crate::api_keys::check::lacks_permission(&String::from_utf8_lossy(&raw)) => Ok(None),
        _ => Err(service(format!("o serviço respondeu HTTP {status}"))),
    }
}

/// `None` = não é uma lista de modelos; vazia = nenhum deles transcreve.
pub(super) fn parse(raw: &[u8], openrouter: bool) -> Option<Vec<Model>> {
    let body: Value = serde_json::from_slice(raw).ok()?;
    Some(body["data"].as_array()?.iter().filter_map(|item| {
        let id = item["id"].as_str()?;
        if openrouter {
            // As variantes `:batch` respondem depois, por outra rota.
            return (!id.ends_with(":batch")).then(|| Model { id: id.into(), name: title(item["name"].as_str().unwrap_or(id)),
                suggested: SUGGESTED.contains(&id), price_per_hour: price_per_hour(id, &item["pricing"]) });
        }
        let lower = id.to_ascii_lowercase();
        // A OpenAI e o Groq devolvem todos os modelos, sem dizer quais ouvem; os de tempo real usam outra rota.
        ((lower.contains("whisper") || lower.contains("transcribe")) && !lower.contains("realtime"))
            .then(|| Model { id: id.into(), name: id.into(), suggested: true, price_per_hour: None })
    }).collect())
}

/// "Cohere: Transcribe 2" vira "Cohere Transcribe 2"; "Mistral: Voxtral Mini" vira "Voxtral Mini".
fn title(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches("(free)").trim_end();
    let Some((brand, name)) = raw.split_once(": ") else { return raw.into() };
    let lower = name.to_lowercase();
    if lower.starts_with(&brand.to_lowercase()) || SELF_NAMED.iter().any(|family| lower.starts_with(family)) { return name.into(); }
    format!("{brand} {name}")
}

fn price_per_hour(id: &str, pricing: &Value) -> Option<f64> {
    let amount = |field: &str| pricing[field].as_str()?.parse::<f64>().ok();
    let (prompt, completion) = (amount("prompt")?, amount("completion")?);
    if prompt == 0.0 && completion == 0.0 { return Some(0.0); }
    if completion != 0.0 || !PRICED_PER_SECOND.contains(&id) { return None; }
    Some((prompt * 3600.0 * 10_000.0).round() / 10_000.0)
}
