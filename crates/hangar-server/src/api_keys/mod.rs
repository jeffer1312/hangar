//! Cadastro central de chaves de API por provedor e vínculos com os recursos do servidor.
//! Cada entrada guarda o provedor, o rótulo, o segredo e (só em `custom`) a URL base;
//! as telas filtram por compatibilidade de provedor e apontam para a entrada pelo `id`.

pub mod routes;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use hangar_core::fs::{atomic_write, read_replaced};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::config_sync::runtime::RuntimeConfig;
use crate::routes::AppState;

const FILE_NAME: &str = "api-keys.json";
const VERSION: u32 = 1;
const MAX_KEYS: usize = 64;
const MAX_NAME_CHARS: usize = 80;

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Provedor reconhecido pelo cadastro central.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Openrouter,
    Openai,
    Anthropic,
    Groq,
    Elevenlabs,
    Typesafe,
    Custom,
}

impl Provider {
    pub const ALL: [Self; 7] = [
        Self::Openrouter,
        Self::Openai,
        Self::Anthropic,
        Self::Groq,
        Self::Elevenlabs,
        Self::Typesafe,
        Self::Custom,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Openrouter => "openrouter",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Groq => "groq",
            Self::Elevenlabs => "elevenlabs",
            Self::Typesafe => "typesafe",
            Self::Custom => "custom",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Openrouter => "OpenRouter",
            Self::Openai => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Groq => "Groq",
            Self::Elevenlabs => "ElevenLabs",
            Self::Typesafe => "TypeSafe (Jev)",
            Self::Custom => "Compatível com OpenAI",
        }
    }

    pub const fn default_base_url(self) -> &'static str {
        match self {
            Self::Openrouter => "https://openrouter.ai/api/v1",
            Self::Openai => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::Elevenlabs => "https://api.elevenlabs.io",
            Self::Typesafe => "https://api.typesafe.ai/v1/systemone",
            Self::Custom => "",
        }
    }

    pub fn effective_base_url(self, custom_url: &str) -> String {
        match self {
            Self::Custom => normalize_url(custom_url),
            other => other.default_base_url().to_owned(),
        }
    }
}

/// Funcionalidade do servidor que consome uma chave de API vinculada por `id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    MemorySemantic,
    MemoryDream,
    JevMain,
    JevAux,
    VoiceTranscription,
    VoiceOrg,
    VoiceBriefing,
    VoiceTts,
}

impl Feature {
    pub const ALL: [Self; 8] = [
        Self::MemorySemantic,
        Self::MemoryDream,
        Self::JevMain,
        Self::JevAux,
        Self::VoiceTranscription,
        Self::VoiceOrg,
        Self::VoiceBriefing,
        Self::VoiceTts,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MemorySemantic => "memory_semantic",
            Self::MemoryDream => "memory_dream",
            Self::JevMain => "jev_main",
            Self::JevAux => "jev_aux",
            Self::VoiceTranscription => "voice_transcription",
            Self::VoiceOrg => "voice_org",
            Self::VoiceBriefing => "voice_briefing",
            Self::VoiceTts => "voice_tts",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "memory_semantic" => Some(Self::MemorySemantic),
            "memory_dream" => Some(Self::MemoryDream),
            "jev_main" => Some(Self::JevMain),
            "jev_aux" => Some(Self::JevAux),
            "voice_transcription" => Some(Self::VoiceTranscription),
            "voice_org" => Some(Self::VoiceOrg),
            "voice_briefing" => Some(Self::VoiceBriefing),
            "voice_tts" => Some(Self::VoiceTts),
            _ => None,
        }
    }

    /// Provedores aceitos por cada recurso; os combos das telas filtram por esta lista.
    pub const fn allowed_providers(self) -> &'static [Provider] {
        match self {
            Self::MemorySemantic => &[Provider::Openrouter],
            Self::MemoryDream => &[Provider::Anthropic],
            Self::JevMain => &[Provider::Typesafe, Provider::Openrouter],
            Self::JevAux | Self::VoiceOrg | Self::VoiceBriefing => &[
                Provider::Openrouter,
                Provider::Openai,
                Provider::Groq,
                Provider::Custom,
            ],
            Self::VoiceTranscription => &[
                Provider::Groq,
                Provider::Openai,
                Provider::Elevenlabs,
                Provider::Custom,
            ],
            Self::VoiceTts => &[Provider::Elevenlabs],
        }
    }

    pub fn accepts(self, provider: Provider) -> bool {
        self.allowed_providers().contains(&provider)
    }
}

/// Entrada persistida no arquivo `api-keys.json` (0600).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiKeyEntry {
    pub id: String,
    pub provider: Provider,
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    pub secret: String,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
}

impl ApiKeyEntry {
    pub fn tail(&self) -> String {
        let chars: Vec<char> = self.secret.chars().collect();
        let start = chars.len().saturating_sub(4);
        chars[start..].iter().collect()
    }

    pub fn masked(&self) -> String {
        crate::engines::store::mask(&self.secret)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ApiKeysDoc {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub migrated: bool,
    #[serde(default)]
    pub keys: Vec<ApiKeyEntry>,
    #[serde(default)]
    pub bindings: BTreeMap<Feature, String>,
}

const fn default_version() -> u32 {
    VERSION
}

/// Erro de domínio das operações de chaves de API.
#[derive(Debug)]
pub enum Error {
    Invalid(&'static str, String),
    NotFound,
    Incompatible,
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(_, msg) | Self::Io(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("chave não encontrada"),
            Self::Incompatible => f.write_str("provedor incompatível com este recurso"),
        }
    }
}

impl std::error::Error for Error {}

/// Chave resolvida em memória para a busca por significado da memória privada.
pub(crate) struct ResolvedSemanticKey {
    pub id: String,
    pub updated_at: f64,
    pub secret: Zeroizing<String>,
}

pub fn path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join(FILE_NAME)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn normalize_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_owned()
}

fn valid_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && trimmed.len() > 8
        && !trimmed.chars().any(char::is_whitespace)
}

fn new_id() -> String {
    format!("ak_{}", hangar_core::ids::random_hex(8))
}

fn default_name(existing: &[ApiKeyEntry], provider: Provider) -> String {
    let base = provider.display_name();
    let count = existing.iter().filter(|k| k.provider == provider).count();
    if count == 0 {
        base.to_owned()
    } else {
        format!("{base} ({})", count + 1)
    }
}

fn infer_llm_provider(base_url: &str, secret: &str) -> (Provider, String) {
    let url = normalize_url(base_url);
    let lower = url.to_ascii_lowercase();
    if lower.contains("openrouter.ai") || (url.is_empty() && secret.starts_with("sk-or-")) {
        (Provider::Openrouter, String::new())
    } else if lower.contains("api.openai.com") {
        (Provider::Openai, String::new())
    } else if lower.contains("api.groq.com") || (url.is_empty() && secret.starts_with("gsk_")) {
        (Provider::Groq, String::new())
    } else if lower.contains("api.anthropic.com") || (url.is_empty() && secret.starts_with("sk-ant-")) {
        (Provider::Anthropic, String::new())
    } else if !url.is_empty() {
        (Provider::Custom, url)
    } else {
        (Provider::Openai, String::new())
    }
}

fn infer_jev_provider(base_url: &str, secret: &str) -> (Provider, String) {
    let lower = base_url.trim().to_ascii_lowercase();
    if secret.starts_with("sk-or-") || lower.contains("openrouter.ai") {
        (Provider::Openrouter, String::new())
    } else {
        (Provider::Typesafe, String::new())
    }
}

fn infer_stt_provider(kind: &str, base_url: &str, secret: &str) -> (Provider, String) {
    if kind.eq_ignore_ascii_case("elevenlabs") {
        return (Provider::Elevenlabs, String::new());
    }
    let url = normalize_url(base_url);
    let lower = url.to_ascii_lowercase();
    if url.is_empty() || lower.contains("api.groq.com") || secret.starts_with("gsk_") {
        (Provider::Groq, String::new())
    } else if lower.contains("api.openai.com") {
        (Provider::Openai, String::new())
    } else {
        (Provider::Custom, url)
    }
}

fn load_raw(hangar_dir: &Path) -> Result<ApiKeysDoc, Error> {
    let file = path(hangar_dir);
    match read_replaced(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| Error::Io(format!("api-keys.json ilegível: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ApiKeysDoc::default()),
        Err(e) => Err(Error::Io(e.to_string())),
    }
}

fn save_raw(hangar_dir: &Path, doc: &ApiKeysDoc) -> Result<(), Error> {
    let file = path(hangar_dir);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::Io(e.to_string()))?;
    }
    let bytes = serde_json::to_vec_pretty(doc).map_err(|e| Error::Io(e.to_string()))?;
    atomic_write(&file, &bytes).map_err(|e| Error::Io(e.to_string()))
}

fn upsert_migrated_key(
    doc: &mut ApiKeysDoc,
    provider: Provider,
    base_url: String,
    secret: &str,
    now: f64,
) -> Option<String> {
    let secret = secret.trim();
    if secret.is_empty() || secret.contains('•') {
        return None;
    }
    let normalized_url = if provider == Provider::Custom {
        normalize_url(&base_url)
    } else {
        String::new()
    };
    if provider == Provider::Custom && !valid_http_url(&normalized_url) {
        return None;
    }
    if let Some(existing) = doc.keys.iter().find(|k| {
        k.provider == provider
            && normalize_url(&k.base_url) == normalized_url
            && k.secret == secret
    }) {
        return Some(existing.id.clone());
    }
    let id = new_id();
    let name = default_name(&doc.keys, provider);
    doc.keys.push(ApiKeyEntry {
        id: id.clone(),
        provider,
        name,
        base_url: normalized_url,
        secret: secret.to_owned(),
        created_at: now,
        updated_at: now,
    });
    Some(id)
}

/// Migra uma vez as chaves já gravadas em `runtime-config.json` e `dream/config.json`,
/// deduplicando entradas idênticas e preservando a compatibilidade com os campos existentes.
fn migrate_existing_locked(st: &AppState, doc: &mut ApiKeysDoc) -> bool {
    if doc.migrated {
        return false;
    }
    let now = now_secs();

    if let Ok(rt) = RuntimeConfig::from_state(st) {
        let values = rt.read();
        let text = |k: &str| values.get(k).and_then(Value::as_str).unwrap_or("").trim().to_owned();

        let jev_key = text("jev_api_key");
        if !jev_key.is_empty() {
            let (prov, url) = infer_jev_provider(&text("jev_endpoint"), &jev_key);
            if let Some(id) = upsert_migrated_key(doc, prov, url, &jev_key, now) {
                doc.bindings.entry(Feature::JevMain).or_insert(id);
            }
        }

        let aux_key = text("jev_aux_api_key");
        if !aux_key.is_empty() {
            let (prov, url) = infer_llm_provider(&text("jev_aux_base_url"), &aux_key);
            if Feature::JevAux.accepts(prov) {
                if let Some(id) = upsert_migrated_key(doc, prov, url, &aux_key, now) {
                    doc.bindings.entry(Feature::JevAux).or_insert(id);
                }
            }
        }

        let llm_key = text("llm_api_key");
        if !llm_key.is_empty() {
            let (prov, url) = infer_llm_provider(&text("llm_base_url"), &llm_key);
            if Feature::VoiceOrg.accepts(prov) {
                if let Some(id) = upsert_migrated_key(doc, prov, url, &llm_key, now) {
                    doc.bindings.entry(Feature::VoiceOrg).or_insert(id);
                }
            }
        }

        let brief_key = text("llm_briefing_api_key");
        if !brief_key.is_empty() {
            let (prov, url) = infer_llm_provider(&text("llm_briefing_base_url"), &brief_key);
            if Feature::VoiceBriefing.accepts(prov) {
                if let Some(id) = upsert_migrated_key(doc, prov, url, &brief_key, now) {
                    doc.bindings.entry(Feature::VoiceBriefing).or_insert(id);
                }
            }
        }

        let tts_key = text("elevenlabs_api_key");
        if !tts_key.is_empty() {
            if let Some(id) = upsert_migrated_key(doc, Provider::Elevenlabs, String::new(), &tts_key, now) {
                doc.bindings.entry(Feature::VoiceTts).or_insert(id);
            }
        }

        let groq_key = text("groq_api_key");
        if !groq_key.is_empty() {
            let (prov, url) = infer_stt_provider("openai", &text("transcription_base_url"), &groq_key);
            if Feature::VoiceTranscription.accepts(prov) {
                if let Some(id) = upsert_migrated_key(doc, prov, url, &groq_key, now) {
                    doc.bindings.entry(Feature::VoiceTranscription).or_insert(id);
                }
            }
        }

        if let Some(items) = values.get("transcription_providers").and_then(Value::as_array) {
            for item in items {
                let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
                if kind == "whisper_cpp" {
                    continue;
                }
                let secret = item.get("api_key").and_then(Value::as_str).unwrap_or("");
                let base_url = item.get("base_url").and_then(Value::as_str).unwrap_or("");
                if !secret.trim().is_empty() {
                    let (prov, url) = infer_stt_provider(kind, base_url, secret);
                    if let Some(id) = upsert_migrated_key(doc, prov, url, secret, now) {
                        doc.bindings.entry(Feature::VoiceTranscription).or_insert(id);
                    }
                }
            }
        }
    }

    if let Ok(dream_cfg) = crate::dream::load_config(st) {
        let dream_key = dream_cfg.api_key.trim();
        if !dream_key.is_empty() {
            if let Some(id) = upsert_migrated_key(doc, Provider::Anthropic, String::new(), dream_key, now) {
                doc.bindings.entry(Feature::MemoryDream).or_insert(id);
            }
        }
    }

    doc.migrated = true;
    true
}

fn load_migrated_locked(st: &AppState) -> Result<ApiKeysDoc, Error> {
    let mut doc = load_raw(&st.hangar_dir)?;
    let had_file = path(&st.hangar_dir).exists();
    if migrate_existing_locked(st, &mut doc) && (!doc.keys.is_empty() || had_file) {
        save_raw(&st.hangar_dir, &doc)?;
    }
    // Remove vínculos órfãos caso o arquivo tenha sido editado à mão.
    let ids: BTreeSet<&str> = doc.keys.iter().map(|k| k.id.as_str()).collect();
    doc.bindings.retain(|_, id| ids.contains(id.as_str()));
    Ok(doc)
}

/// Carrega o estado público (sem segredos) das chaves e vínculos.
pub fn snapshot(st: &AppState) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let doc = load_migrated_locked(st)?;
    Ok(serialize_snapshot(&doc))
}

fn serialize_snapshot(doc: &ApiKeysDoc) -> Value {
    let keys: Vec<Value> = doc
        .keys
        .iter()
        .map(|entry| {
            let usages: Vec<&str> = doc
                .bindings
                .iter()
                .filter(|(_, id)| *id == &entry.id)
                .map(|(feature, _)| feature.as_str())
                .collect();
            json!({
                "id": entry.id,
                "provider": entry.provider.as_str(),
                "name": entry.name,
                "base_url": entry.base_url,
                "tail": entry.tail(),
                "masked": entry.masked(),
                "usages": usages,
                "created_at": entry.created_at,
                "updated_at": entry.updated_at,
            })
        })
        .collect();

    let mut bindings = Map::new();
    for feature in Feature::ALL {
        let value = doc
            .bindings
            .get(&feature)
            .cloned()
            .map(Value::String)
            .unwrap_or(Value::Null);
        bindings.insert(feature.as_str().to_owned(), value);
    }

    let providers: Vec<Value> = Provider::ALL
        .iter()
        .map(|p| {
            json!({
                "id": p.as_str(),
                "label": p.display_name(),
                "default_base_url": p.default_base_url(),
                "requires_base_url": *p == Provider::Custom,
            })
        })
        .collect();

    let mut compatibility = Map::new();
    for feature in Feature::ALL {
        let allowed: Vec<&str> = feature
            .allowed_providers()
            .iter()
            .map(|p| p.as_str())
            .collect();
        compatibility.insert(feature.as_str().to_owned(), json!(allowed));
    }

    json!({
        "keys": keys,
        "bindings": bindings,
        "providers": providers,
        "compatibility": compatibility,
    })
}

fn valid_semantic_secret(secret: &str) -> bool {
    secret.starts_with("sk-or-")
        && secret.len() > 10
        && secret.bytes().all(|b| b.is_ascii_graphic())
}

/// Chave OpenRouter vinculada à busca por significado da memória privada (sem exigir Cofre).
pub(crate) fn semantic_key(st: &AppState) -> Option<ResolvedSemanticKey> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let doc = load_raw(&st.hangar_dir).ok()?;
    let key_id = doc.bindings.get(&Feature::MemorySemantic)?;
    let entry = doc.keys.iter().find(|k| &k.id == key_id)?;
    if entry.provider != Provider::Openrouter {
        return None;
    }
    let token = entry.secret.trim();
    valid_semantic_secret(token).then(|| ResolvedSemanticKey {
        id: entry.id.clone(),
        updated_at: entry.updated_at,
        secret: Zeroizing::new(token.to_owned()),
    })
}

/// Aplica nos consumidores reais (RuntimeConfig, Dream, Embeddings) os vínculos afetados.
fn propagate_features(
    st: &AppState,
    doc: &ApiKeysDoc,
    features: &[Feature],
) -> Result<(), Error> {
    let mut rt_changes = Map::new();
    let mut rt_remove = BTreeSet::new();
    let mut wake_embeddings = false;
    let mut update_dream: Option<String> = None;

    for &feature in features {
        let bound = doc
            .bindings
            .get(&feature)
            .and_then(|id| doc.keys.iter().find(|k| &k.id == id));

        match feature {
            Feature::MemorySemantic => {
                wake_embeddings = true;
            }
            Feature::MemoryDream => {
                update_dream = Some(bound.map(|k| k.secret.clone()).unwrap_or_default());
            }
            Feature::JevMain => {
                if let Some(entry) = bound {
                    rt_changes.insert("jev_api_key".into(), json!(entry.secret));
                    // Limpa endpoint customizado antigo quando troca entre TypeSafe e OpenRouter.
                    rt_remove.insert("jev_endpoint".into());
                } else {
                    rt_remove.insert("jev_api_key".into());
                    rt_remove.insert("jev_endpoint".into());
                }
            }
            Feature::JevAux => {
                if let Some(entry) = bound {
                    rt_changes.insert("jev_aux_api_key".into(), json!(entry.secret));
                    rt_changes.insert(
                        "jev_aux_base_url".into(),
                        json!(entry.provider.effective_base_url(&entry.base_url)),
                    );
                    rt_changes.insert("jev_aux_mode".into(), json!("api"));
                } else {
                    rt_remove.insert("jev_aux_api_key".into());
                    rt_remove.insert("jev_aux_base_url".into());
                    rt_changes.insert("jev_aux_mode".into(), json!("session"));
                }
            }
            Feature::VoiceTranscription => {
                if let Some(entry) = bound {
                    match entry.provider {
                        Provider::Groq => {
                            rt_changes.insert("groq_api_key".into(), json!(entry.secret));
                            rt_remove.insert("transcription_base_url".into());
                        }
                        Provider::Openai | Provider::Custom => {
                            rt_changes.insert("groq_api_key".into(), json!(entry.secret));
                            rt_changes.insert(
                                "transcription_base_url".into(),
                                json!(entry.provider.effective_base_url(&entry.base_url)),
                            );
                        }
                        Provider::Elevenlabs => {
                            // Para ElevenLabs STT, atualiza ou insere item compatível em `transcription_providers`.
                            if let Ok(rt) = RuntimeConfig::from_state(st) {
                                let values = rt.read();
                                let mut list = values
                                    .get("transcription_providers")
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default();
                                if let Some(item) = list.iter_mut().find(|p| {
                                    p.get("api_key_id").and_then(Value::as_str) == Some(&entry.id)
                                        || p.get("kind").and_then(Value::as_str) == Some("elevenlabs")
                                }) {
                                    item["api_key"] = json!(entry.secret);
                                    item["api_key_id"] = json!(entry.id);
                                } else {
                                    list.push(json!({
                                        "id": format!("key-{}", entry.id),
                                        "kind": "elevenlabs",
                                        "name": entry.name,
                                        "base_url": "",
                                        "api_key": entry.secret,
                                        "api_key_id": entry.id,
                                        "model": "scribe_v1",
                                    }));
                                }
                                rt_changes.insert("transcription_providers".into(), Value::Array(list));
                            }
                        }
                        _ => {}
                    }
                } else {
                    rt_remove.insert("groq_api_key".into());
                    rt_remove.insert("transcription_base_url".into());
                }
            }
            Feature::VoiceOrg => {
                if let Some(entry) = bound {
                    rt_changes.insert("llm_api_key".into(), json!(entry.secret));
                    rt_changes.insert(
                        "llm_base_url".into(),
                        json!(entry.provider.effective_base_url(&entry.base_url)),
                    );
                    rt_changes.insert("dictation_organization_mode".into(), json!("external_api"));
                } else {
                    rt_remove.insert("llm_api_key".into());
                    rt_remove.insert("llm_base_url".into());
                }
            }
            Feature::VoiceBriefing => {
                if let Some(entry) = bound {
                    rt_changes.insert("llm_briefing_api_key".into(), json!(entry.secret));
                    rt_changes.insert(
                        "llm_briefing_base_url".into(),
                        json!(entry.provider.effective_base_url(&entry.base_url)),
                    );
                } else {
                    rt_remove.insert("llm_briefing_api_key".into());
                    rt_remove.insert("llm_briefing_base_url".into());
                }
            }
            Feature::VoiceTts => {
                if let Some(entry) = bound {
                    rt_changes.insert("elevenlabs_api_key".into(), json!(entry.secret));
                } else {
                    rt_remove.insert("elevenlabs_api_key".into());
                }
            }
        }
    }

    if !rt_changes.is_empty() || !rt_remove.is_empty() {
        let rt = RuntimeConfig::from_state(st).map_err(Error::Io)?;
        rt.apply_checked(&rt_changes, &rt_remove)
            .map_err(|e| Error::Io(e.message))?;
    }

    if let Some(secret) = update_dream {
        let mut cfg = crate::dream::load_config(st).map_err(Error::Io)?;
        cfg.api_key = secret;
        cfg.save(&crate::dream::Paths::of(st).config())
            .map_err(|e| Error::Io(format!("dream_io: {e}")))?;
        crate::dream::WAKE.notify_one();
    }

    if wake_embeddings {
        st.embeddings.changed();
    }

    Ok(())
}

/// Atualiza itens de `transcription_providers` que referenciam `key_id` quando uma chave muda ou é excluída.
fn sync_stt_items_for_key(st: &AppState, key_id: &str, updated: Option<&ApiKeyEntry>) -> Result<(), Error> {
    let Ok(rt) = RuntimeConfig::from_state(st) else {
        return Ok(());
    };
    let values = rt.read();
    let Some(items) = values.get("transcription_providers").and_then(Value::as_array) else {
        return Ok(());
    };
    let mut changed = false;
    let mut next = Vec::with_capacity(items.len());
    for item in items {
        if item.get("api_key_id").and_then(Value::as_str) == Some(key_id) {
            changed = true;
            if let Some(entry) = updated {
                let mut cloned = item.clone();
                cloned["api_key"] = json!(entry.secret);
                if entry.provider != Provider::Elevenlabs {
                    cloned["base_url"] = json!(entry.provider.effective_base_url(&entry.base_url));
                }
                next.push(cloned);
            }
            // Se a chave foi excluída, o item vinculado a ela é removido da fila de transcrição.
        } else {
            next.push(item.clone());
        }
    }
    if changed {
        let mut changes = Map::new();
        changes.insert("transcription_providers".into(), Value::Array(next));
        rt.apply_checked(&changes, &BTreeSet::new())
            .map_err(|e| Error::Io(e.message))?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct CreateRequest {
    pub provider: Provider,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    pub secret: String,
    #[serde(default)]
    pub bind_feature: Option<Feature>,
}

pub fn create(st: &AppState, req: CreateRequest) -> Result<(String, Value), Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;

    if doc.keys.len() >= MAX_KEYS {
        return Err(Error::Invalid("api_keys_limit", "limite máximo de chaves atingido".into()));
    }
    let secret = req.secret.trim();
    if secret.is_empty() || secret.contains('•') || secret.chars().any(char::is_whitespace) {
        return Err(Error::Invalid("api_key_invalid_secret", "informe uma chave de API válida".into()));
    }
    if req.provider == Provider::Openrouter && req.bind_feature == Some(Feature::MemorySemantic) && !valid_semantic_secret(secret) {
        return Err(Error::Invalid("api_key_invalid_openrouter", "a chave do OpenRouter deve começar com sk-or-".into()));
    }
    let base_url = if req.provider == Provider::Custom {
        let url = normalize_url(&req.base_url);
        if !valid_http_url(&url) {
            return Err(Error::Invalid("api_key_invalid_url", "informe uma URL base http:// ou https://".into()));
        }
        url
    } else {
        String::new()
    };

    if let Some(feature) = req.bind_feature {
        if !feature.accepts(req.provider) {
            return Err(Error::Incompatible);
        }
    }

    let raw_name = req.name.trim();
    if raw_name.chars().count() > MAX_NAME_CHARS {
        return Err(Error::Invalid("api_key_name_too_long", "nome muito longo".into()));
    }
    let name = if raw_name.is_empty() {
        default_name(&doc.keys, req.provider)
    } else {
        raw_name.to_owned()
    };

    let now = now_secs();
    let id = new_id();
    doc.keys.push(ApiKeyEntry {
        id: id.clone(),
        provider: req.provider,
        name,
        base_url,
        secret: secret.to_owned(),
        created_at: now,
        updated_at: now,
    });

    if let Some(feature) = req.bind_feature {
        doc.bindings.insert(feature, id.clone());
    }

    save_raw(&st.hangar_dir, &doc)?;
    if let Some(feature) = req.bind_feature {
        propagate_features(st, &doc, &[feature])?;
    }
    Ok((id, serialize_snapshot(&doc)))
}

#[derive(Deserialize)]
pub struct UpdateRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
}

pub fn update(st: &AppState, id: &str, req: UpdateRequest) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;

    let idx = doc.keys.iter().position(|k| k.id == id).ok_or(Error::NotFound)?;
    let mut entry = doc.keys[idx].clone();
    let mut secret_or_url_changed = false;

    if let Some(name) = req.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("api_key_empty_name", "o nome não pode ficar vazio".into()));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(Error::Invalid("api_key_name_too_long", "nome muito longo".into()));
        }
        entry.name = name.to_owned();
    }

    if let Some(url) = req.base_url {
        if entry.provider == Provider::Custom {
            let url = normalize_url(&url);
            if !valid_http_url(&url) {
                return Err(Error::Invalid("api_key_invalid_url", "informe uma URL base http:// ou https://".into()));
            }
            if url != entry.base_url {
                entry.base_url = url;
                secret_or_url_changed = true;
            }
        }
    }

    if let Some(secret) = req.secret {
        let secret = secret.trim();
        if !secret.is_empty() && secret != entry.masked() {
            if secret.contains('•') || secret.chars().any(char::is_whitespace) {
                return Err(Error::Invalid("api_key_invalid_secret", "informe uma chave de API válida".into()));
            }
            let bound_to_semantic = doc
                .bindings
                .get(&Feature::MemorySemantic)
                .is_some_and(|bound_id| bound_id == id);
            if bound_to_semantic && !valid_semantic_secret(secret) {
                return Err(Error::Invalid(
                    "api_key_invalid_openrouter",
                    "a chave do OpenRouter deve começar com sk-or-".into(),
                ));
            }
            if secret != entry.secret {
                entry.secret = secret.to_owned();
                secret_or_url_changed = true;
            }
        }
    }

    entry.updated_at = now_secs();
    doc.keys[idx] = entry.clone();
    save_raw(&st.hangar_dir, &doc)?;

    if secret_or_url_changed {
        let affected: Vec<Feature> = doc
            .bindings
            .iter()
            .filter(|(_, bound_id)| bound_id.as_str() == id)
            .map(|(f, _)| *f)
            .collect();
        if !affected.is_empty() {
            propagate_features(st, &doc, &affected)?;
        }
        sync_stt_items_for_key(st, id, Some(&entry))?;
    }

    Ok(serialize_snapshot(&doc))
}

pub fn delete(st: &AppState, id: &str) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;

    let before = doc.keys.len();
    doc.keys.retain(|k| k.id != id);
    if doc.keys.len() == before {
        return Err(Error::NotFound);
    }

    let affected: Vec<Feature> = doc
        .bindings
        .iter()
        .filter(|(_, bound_id)| bound_id.as_str() == id)
        .map(|(f, _)| *f)
        .collect();
    doc.bindings.retain(|_, bound_id| bound_id.as_str() != id);

    save_raw(&st.hangar_dir, &doc)?;
    if !affected.is_empty() {
        propagate_features(st, &doc, &affected)?;
    }
    sync_stt_items_for_key(st, id, None)?;
    Ok(serialize_snapshot(&doc))
}

pub fn bind(st: &AppState, feature: Feature, key_id: Option<&str>) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;
    let previous_id = doc.bindings.get(&feature).cloned();
    let next_id = key_id.map(str::trim).filter(|s| !s.is_empty());

    match next_id {
        Some(id) => {
            let entry = doc.keys.iter().find(|k| k.id == id).ok_or(Error::NotFound)?;
            if !feature.accepts(entry.provider) {
                return Err(Error::Incompatible);
            }
            if feature == Feature::MemorySemantic && !valid_semantic_secret(entry.secret.trim()) {
                return Err(Error::Invalid("api_key_invalid_openrouter", "a chave do OpenRouter deve começar com sk-or-".into()));
            }
            doc.bindings.insert(feature, id.to_owned());
        }
        None => {
            doc.bindings.remove(&feature);
        }
    }

    save_raw(&st.hangar_dir, &doc)?;
    if feature == Feature::VoiceTranscription {
        if let Some(old_id) = previous_id.as_deref() {
            if Some(old_id) != next_id {
                sync_stt_items_for_key(st, old_id, None)?;
            }
        }
    }
    propagate_features(st, &doc, &[feature])?;
    Ok(serialize_snapshot(&doc))
}
