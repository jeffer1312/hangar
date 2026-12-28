//! Cadastro central de chaves de API por provedor e vínculos com os recursos do servidor.
//! Cada entrada guarda o provedor, o rótulo, o segredo e (só em `custom`) a URL base;
//! as telas filtram por compatibilidade de provedor e apontam para a entrada pelo `id`.

pub mod check;
pub mod routes;
pub mod transfer;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use hangar_core::fs::{atomic_write, read_replaced};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::host::MemoryState;

const FILE_NAME: &str = "api-keys.json";
const VERSION: u32 = 1;
const MAX_KEYS: usize = 64;
const MAX_NAME_CHARS: usize = 80;
const MAX_STT_QUEUE: usize = 10;
/// O modelo da transcrição pelo OpenRouter enquanto ninguém escolheu outro.
pub const OPENROUTER_STT_MODEL: &str = "cohere/transcribe-2";

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// O campo das preferências em que cada recurso guarda o segredo.
const SECRET_FIELDS: &[(&str, Feature)] = &[
    ("jev_api_key", Feature::JevMain),
    ("jev_aux_api_key", Feature::JevAux),
    ("groq_api_key", Feature::VoiceTranscription),
    ("llm_api_key", Feature::VoiceOrg),
    ("llm_briefing_api_key", Feature::VoiceBriefing),
    ("elevenlabs_api_key", Feature::VoiceTts),
];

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
                Provider::Openrouter,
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
    /// Data da última alteração do segredo; renomear a chave não invalida bloqueios da busca semântica.
    #[serde(default)]
    pub secret_updated_at: f64,
}

impl ApiKeyEntry {
    pub fn effective_secret_updated_at(&self) -> f64 {
        if self.secret_updated_at > 0.0 {
            self.secret_updated_at
        } else {
            self.updated_at
        }
    }

    /// Sufixo seguro só quando a política de máscara já revela os 4 últimos caracteres.
    pub fn tail(&self) -> String {
        let masked = self.masked();
        if masked.is_empty() || masked.chars().all(|c| c == '•' || c == '*') {
            return String::new();
        }
        let chars: Vec<char> = self.secret.chars().collect();
        if chars.len() < 8 {
            return String::new();
        }
        let candidate: String = chars[chars.len() - 4..].iter().collect();
        if masked.ends_with(&candidate) {
            candidate
        } else {
            String::new()
        }
    }

    pub fn masked(&self) -> String {
        hangar_core::credentials::mask_token(&self.secret)
    }
}

/// Pendências de propagação salvas junto ao cadastro para retomar automaticamente após erro parcial.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PendingPropagation {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub features: BTreeSet<Feature>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clear_jev_endpoint: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub activate_voice_org: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced_stt_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub removed_stt_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub updated_stt_keys: BTreeSet<String>,
    /// O serviço desvinculado morava só na fila: os campos antigos guardam a chave de outro.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_legacy_stt: bool,
    /// A chave excluída ainda estava nos campos antigos, sem outra igual no cadastro.
    #[serde(default, skip_serializing_if = "is_false")]
    pub drop_legacy_stt: bool,
}

impl PendingPropagation {
    fn is_empty(&self) -> bool {
        self.features.is_empty()
            && !self.clear_jev_endpoint
            && !self.activate_voice_org
            && self.replaced_stt_keys.is_empty()
            && self.removed_stt_keys.is_empty()
            && self.updated_stt_keys.is_empty()
    }

    fn clear(&mut self) {
        self.features.clear();
        self.clear_jev_endpoint = false;
        self.activate_voice_org = false;
        self.replaced_stt_keys.clear();
        self.removed_stt_keys.clear();
        self.updated_stt_keys.clear();
        self.keep_legacy_stt = false;
        self.drop_legacy_stt = false;
    }
}

fn is_false(v: &bool) -> bool {
    !*v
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
    #[serde(default, skip_serializing_if = "PendingPropagation::is_empty")]
    pub pending: PendingPropagation,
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
    /// O provedor recusou a chave.
    Rejected,
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(_, msg) | Self::Io(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("chave não encontrada"),
            Self::Incompatible => f.write_str("provedor incompatível com este recurso"),
            Self::Rejected => f.write_str("o provedor recusou esta chave"),
        }
    }
}

impl std::error::Error for Error {}

/// Chave resolvida em memória para a busca por significado da memória privada.
pub struct ResolvedSemanticKey {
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
        secret_updated_at: now,
    });
    Some(id)
}

/// Migra uma vez as chaves já gravadas em `runtime-config.json` e `dream/config.json`,
/// deduplicando entradas idênticas, associando `api_key_id` na fila STT e preservando erros de leitura.
fn migrate_existing_locked(st: &MemoryState, doc: &mut ApiKeysDoc) -> Result<bool, Error> {
    if doc.migrated {
        return Ok(false);
    }
    let now = now_secs();

    let values = st.host.runtime_config().map_err(Error::Io)?;

    // Lê a configuração de Sonho com erro explícito (arquivo ausente continua válido; erro de permissão falha).
    let dream_cfg = crate::dream::with_config_lock(|| {
        let dream_path = crate::dream::Paths::of(st).config();
        match dream_path.try_exists() {
            Ok(false) => Ok(None),
            Ok(true) => crate::dream::load_config(st).map(Some).map_err(Error::Io),
            Err(e) => Err(Error::Io(format!("dream_config_unreadable: {e}"))),
        }
    })?;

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

    // Fila `transcription_providers` tem precedência sobre o campo legado `groq_api_key` quando ativa.
    let has_active_stt_queue = values
        .get("transcription_providers")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());

    if let Some(items) = values.get("transcription_providers").and_then(Value::as_array) {
        let mut updated_items = items.clone();
        let mut items_changed = false;
        for item in &mut updated_items {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind == "whisper_cpp" {
                continue;
            }
            let secret = item.get("api_key").and_then(Value::as_str).unwrap_or("").to_owned();
            let base_url = item.get("base_url").and_then(Value::as_str).unwrap_or("").to_owned();
            if !secret.trim().is_empty() {
                let (prov, url) = infer_stt_provider(kind, &base_url, &secret);
                if let Some(id) = upsert_migrated_key(doc, prov, url, &secret, now) {
                    doc.bindings.entry(Feature::VoiceTranscription).or_insert(id.clone());
                    if item.get("api_key_id").and_then(Value::as_str) != Some(id.as_str()) {
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("api_key_id".into(), json!(id));
                            items_changed = true;
                        }
                    }
                }
            }
        }
        if items_changed {
            let mut changes = Map::new();
            changes.insert("transcription_providers".into(), Value::Array(updated_items));
            st.host.apply_runtime_config(&changes, &BTreeSet::new()).map_err(Error::Io)?;
        }
    }

    let groq_key = text("groq_api_key");
    if !groq_key.is_empty() {
        let (prov, url) = infer_stt_provider("openai", &text("transcription_base_url"), &groq_key);
        if Feature::VoiceTranscription.accepts(prov) {
            if let Some(id) = upsert_migrated_key(doc, prov, url, &groq_key, now) {
                if !has_active_stt_queue {
                    doc.bindings.entry(Feature::VoiceTranscription).or_insert(id);
                }
            }
        }
    }

    if let Some(dream_cfg) = dream_cfg {
        let dream_key = dream_cfg.api_key.trim();
        if !dream_key.is_empty() {
            if let Some(id) = upsert_migrated_key(doc, Provider::Anthropic, String::new(), dream_key, now) {
                doc.bindings.entry(Feature::MemoryDream).or_insert(id);
            }
        }
    }

    doc.migrated = true;
    Ok(true)
}

fn flush_pending_locked(st: &MemoryState, doc: &mut ApiKeysDoc) -> Result<(), Error> {
    if doc.pending.is_empty() {
        return Ok(());
    }
    if !doc.pending.replaced_stt_keys.is_empty()
        || !doc.pending.removed_stt_keys.is_empty()
        || !doc.pending.updated_stt_keys.is_empty()
    {
        let values = st.host.runtime_config().map_err(Error::Io)?;
        if let Some(items) = values.get("transcription_providers").and_then(Value::as_array) {
            let mut next = items.clone();
            if apply_stt_queue_pending(&mut next, doc) {
                let mut changes = Map::new();
                changes.insert("transcription_providers".into(), Value::Array(next));
                st.host.apply_runtime_config(&changes, &BTreeSet::new()).map_err(Error::Io)?;
            }
        }
    }
    if !doc.pending.features.is_empty() {
        let features: Vec<Feature> = doc.pending.features.iter().copied().collect();
        propagate_features(
            st,
            doc,
            &features,
            doc.pending.clear_jev_endpoint,
            doc.pending.activate_voice_org,
        )?;
    }
    doc.pending.clear();
    save_raw(&st.hangar_dir, doc)?;
    Ok(())
}

fn load_migrated_locked(st: &MemoryState) -> Result<ApiKeysDoc, Error> {
    let mut doc = load_raw(&st.hangar_dir)?;
    let had_file = path(&st.hangar_dir).exists();
    if migrate_existing_locked(st, &mut doc)? && (!doc.keys.is_empty() || had_file) {
        save_raw(&st.hangar_dir, &doc)?;
    }
    // Remove vínculos órfãos caso o arquivo tenha sido editado à mão.
    let ids: BTreeSet<&str> = doc.keys.iter().map(|k| k.id.as_str()).collect();
    doc.bindings.retain(|_, id| ids.contains(id.as_str()));
    flush_pending_locked(st, &mut doc)?;
    Ok(doc)
}

/// Carrega o estado público (sem segredos) das chaves e vínculos.
pub fn snapshot(st: &MemoryState) -> Result<Value, Error> {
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

fn semantic_key_unlocked(st: &MemoryState) -> Option<ResolvedSemanticKey> {
    let doc = load_raw(&st.hangar_dir).ok()?;
    let key_id = doc.bindings.get(&Feature::MemorySemantic)?;
    let entry = doc.keys.iter().find(|k| &k.id == key_id)?;
    if entry.provider != Provider::Openrouter {
        return None;
    }
    let token = entry.secret.trim();
    valid_semantic_secret(token).then(|| ResolvedSemanticKey {
        id: entry.id.clone(),
        updated_at: entry.effective_secret_updated_at(),
        secret: Zeroizing::new(token.to_owned()),
    })
}

/// Chave OpenRouter vinculada à busca por significado da memória privada (sem exigir Cofre).
#[cfg(any(test, feature = "test-support"))]
pub fn semantic_key(st: &MemoryState) -> Option<ResolvedSemanticKey> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    semantic_key_unlocked(st)
}

/// Executa `f` com a chave semântica vigente sob a mesma trava de alterações de vínculo.
pub(crate) fn with_semantic_key_lock<R>(
    st: &MemoryState,
    f: impl FnOnce(Option<ResolvedSemanticKey>) -> R,
) -> R {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let key = semantic_key_unlocked(st);
    f(key)
}

/// Chave Anthropic disponível no catálogo central (prioriza o vínculo do Sonho).
pub(crate) fn anthropic_key(st: &MemoryState) -> Option<Zeroizing<String>> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let doc = load_raw(&st.hangar_dir).ok()?;
    let pick = |id: &str| {
        doc.keys
            .iter()
            .find(|k| k.id == id && k.provider == Provider::Anthropic)
            .map(|k| k.secret.trim())
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
            .map(|s| Zeroizing::new(s.to_owned()))
    };
    if let Some(bound_id) = doc.bindings.get(&Feature::MemoryDream)
        && let Some(key) = pick(bound_id)
    {
        return Some(key);
    }
    doc.keys
        .iter()
        .filter(|k| k.provider == Provider::Anthropic)
        .map(|k| k.secret.trim())
        .find(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
        .map(|s| Zeroizing::new(s.to_owned()))
}

/// Chave OpenRouter disponível no catálogo central (prioriza o vínculo da busca semântica).
pub(crate) fn openrouter_key(st: &MemoryState) -> Option<Zeroizing<String>> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(resolved) = semantic_key_unlocked(st) {
        return Some(resolved.secret);
    }
    let doc = load_raw(&st.hangar_dir).ok()?;
    doc.keys
        .iter()
        .filter(|k| k.provider == Provider::Openrouter)
        .map(|k| k.secret.trim())
        .find(|s| valid_semantic_secret(s))
        .map(|s| Zeroizing::new(s.to_owned()))
}

/// Reconcilia uma gravação manual em `dream/config.json`: relê o valor atual em disco sob `WRITE_LOCK` e desvincula se divergir.
pub(crate) fn reconcile_manual_secret(st: &MemoryState, feature: Feature) -> Result<(), Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_raw(&st.hangar_dir)?;
    let Some(bound_id) = doc.bindings.get(&feature) else {
        return Ok(());
    };
    let current_secret =
        crate::dream::with_config_lock(|| crate::dream::load_config(st)).map_err(Error::Io)?.api_key;
    let matches_bound = doc
        .keys
        .iter()
        .find(|k| &k.id == bound_id)
        .is_some_and(|k| k.secret.trim() == current_secret.trim());
    if !matches_bound {
        doc.bindings.remove(&feature);
        save_raw(&st.hangar_dir, &doc)?;
    }
    Ok(())
}

/// Reconcilia uma gravação manual em `POST /api/config`: relê o estado atual em disco sob `WRITE_LOCK` e desvincula campos divergentes.
pub fn reconcile_runtime_changes(
    st: &MemoryState,
    changes: &Map<String, Value>,
    remove: &BTreeSet<String>,
) -> Result<(), Error> {
    let cliproxy_aux = changes.get("jev_aux_cliproxy") == Some(&Value::Bool(true));
    let touched = cliproxy_aux
        || SECRET_FIELDS
            .iter()
            .any(|(k, _)| changes.contains_key(*k) || remove.contains(*k))
        || changes.contains_key("transcription_providers")
        || remove.contains("transcription_providers");
    if !touched {
        return Ok(());
    }
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_raw(&st.hangar_dir)?;
    let saved = st.host.runtime_config().map_err(Error::Io)?;
    let mut dirty = false;
    for &(field, feature) in SECRET_FIELDS {
        let field_touched = changes.contains_key(field)
            || remove.contains(field)
            || (field == "jev_aux_api_key" && cliproxy_aux);
        if !field_touched {
            continue;
        }
        let Some(bound_id) = doc.bindings.get(&feature) else {
            continue;
        };
        let Some(entry) = doc.keys.iter().find(|k| &k.id == bound_id) else {
            continue;
        };
        if feature == Feature::VoiceTranscription && queue_only(entry.provider) {
            continue;
        }
        let current = saved
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if current != entry.secret.trim() {
            doc.bindings.remove(&feature);
            dirty = true;
        }
    }
    if changes.contains_key("transcription_providers") || remove.contains("transcription_providers") {
        if let Some(bound_id) = doc.bindings.get(&Feature::VoiceTranscription).cloned() {
            if let Some(entry) = doc.keys.iter().find(|k| k.id == bound_id) {
                let items = saved
                    .get("transcription_providers")
                    .and_then(Value::as_array);
                let has_linked = items.is_some_and(|list| {
                    list.iter().any(|item| {
                        item.get("api_key_id").and_then(Value::as_str) == Some(bound_id.as_str())
                    })
                });
                let non_empty = items.is_some_and(|list| !list.is_empty());
                if (queue_only(entry.provider) || non_empty) && !has_linked {
                    doc.bindings.remove(&Feature::VoiceTranscription);
                    dirty = true;
                }
            }
        }
    }
    if dirty {
        save_raw(&st.hangar_dir, &doc)?;
    }
    Ok(())
}

/// Serviço que mora em `transcription_providers`: `groq_api_key` também serve à tradução, que é do Groq.
fn queue_only(provider: Provider) -> bool {
    matches!(provider, Provider::Elevenlabs | Provider::Openrouter)
}

fn default_stt_model(provider: Provider) -> &'static str {
    match provider {
        Provider::Openrouter => OPENROUTER_STT_MODEL,
        // O transcritor usa `whisper-large-v3` (Groq) quando `model` está vazio; OpenAI exige um modelo compatível.
        Provider::Openai => "whisper-1",
        _ => "",
    }
}

/// Aplica na fila `transcription_providers` as trocas no lugar, remoções e rotações pendentes.
fn apply_stt_queue_pending(list: &mut Vec<Value>, doc: &ApiKeysDoc) -> bool {
    let mut changed = false;
    let mut next = Vec::with_capacity(list.len());
    for item in list.iter() {
        let Some(key_id) = item.get("api_key_id").and_then(Value::as_str) else {
            next.push(item.clone());
            continue;
        };
        if let Some(new_id) = doc.pending.replaced_stt_keys.get(key_id) {
            if let Some(entry) = doc.keys.iter().find(|k| &k.id == new_id) {
                let mut cloned = item.clone();
                cloned["api_key_id"] = json!(entry.id);
                cloned["api_key"] = json!(entry.secret);
                if entry.provider != Provider::Elevenlabs {
                    cloned["base_url"] = json!(entry.provider.effective_base_url(&entry.base_url));
                }
                if matches!(entry.provider, Provider::Openai | Provider::Openrouter)
                    && cloned.get("model").and_then(Value::as_str).unwrap_or("").trim().is_empty()
                {
                    cloned["model"] = json!(default_stt_model(entry.provider));
                }
                next.push(cloned);
                changed = true;
                continue;
            }
        }
        if doc.pending.removed_stt_keys.contains(key_id) {
            changed = true;
            continue;
        }
        if doc.pending.updated_stt_keys.contains(key_id) {
            if let Some(entry) = doc.keys.iter().find(|k| k.id == key_id) {
                let mut cloned = item.clone();
                cloned["api_key"] = json!(entry.secret);
                if entry.provider != Provider::Elevenlabs {
                    cloned["base_url"] = json!(entry.provider.effective_base_url(&entry.base_url));
                }
                next.push(cloned);
                changed = true;
                continue;
            }
        }
        next.push(item.clone());
    }
    if changed {
        *list = next;
    }
    changed
}

/// Insere ou atualiza o item gerenciado na fila `transcription_providers`, preservando itens locais e modelos.
fn upsert_stt_queue_item(list: &mut Vec<Value>, entry: &ApiKeyEntry) {
    let kind = match entry.provider {
        Provider::Elevenlabs => "elevenlabs",
        _ => "openai",
    };
    let base_url = match entry.provider {
        Provider::Elevenlabs => String::new(),
        other => other.effective_base_url(&entry.base_url),
    };
    let managed_id = format!("key-{}", entry.id);
    if let Some(item) = list.iter_mut().find(|p| {
        p.get("api_key_id").and_then(Value::as_str) == Some(&entry.id)
            || p.get("id").and_then(Value::as_str) == Some(managed_id.as_str())
            || (entry.provider == Provider::Elevenlabs
                && p.get("kind").and_then(Value::as_str) == Some("elevenlabs")
                && p.get("api_key_id").is_none())
    }) {
        item["kind"] = json!(kind);
        item["base_url"] = json!(base_url);
        item["api_key"] = json!(entry.secret);
        item["api_key_id"] = json!(entry.id);
        if matches!(entry.provider, Provider::Openai | Provider::Openrouter)
            && item.get("model").and_then(Value::as_str).unwrap_or("").trim().is_empty()
        {
            item["model"] = json!(default_stt_model(entry.provider));
        }
    } else {
        list.push(json!({
            "id": managed_id,
            "kind": kind,
            "name": entry.name,
            "base_url": base_url,
            "api_key": entry.secret,
            "api_key_id": entry.id,
            "model": default_stt_model(entry.provider),
        }));
    }
}

/// Aplica nos consumidores reais (RuntimeConfig, Dream, Embeddings) os vínculos afetados.
fn propagate_features(
    st: &MemoryState,
    doc: &ApiKeysDoc,
    features: &[Feature],
    clear_jev_endpoint: bool,
    activate_voice_org: bool,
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
                    // Só limpa `jev_endpoint` quando o provedor muda, preservando URL personalizada na rotação.
                    if clear_jev_endpoint {
                        rt_remove.insert("jev_endpoint".into());
                    }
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
                let values = st.host.runtime_config().map_err(Error::Io)?;
                let mut list = values
                    .get("transcription_providers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let queue_active = !list.is_empty();
                // O modelo de um serviço não existe no outro; corrigir o endereço da mesma chave não é trocar de serviço.
                let groq = Provider::Groq.default_base_url();
                let saved_url = normalize_url(values.get("transcription_base_url").and_then(Value::as_str).unwrap_or(""));
                let saved_url = if saved_url.is_empty() { groq } else { saved_url.as_str() };
                let clear_legacy = match bound {
                    Some(entry) => doc.pending.drop_legacy_stt && queue_only(entry.provider),
                    None => doc.pending.drop_legacy_stt || !doc.pending.keep_legacy_stt,
                };
                let moved = match bound {
                    Some(entry) if !queue_only(entry.provider) => !doc.pending.updated_stt_keys.contains(&entry.id)
                        && entry.provider.effective_base_url(&entry.base_url) != saved_url,
                    _ => clear_legacy && saved_url != groq,
                };
                if moved {
                    rt_remove.insert("transcription_model".into());
                }

                if let Some(entry) = bound {
                    if queue_only(entry.provider) || queue_active {
                        upsert_stt_queue_item(&mut list, entry);
                        rt_changes.insert("transcription_providers".into(), Value::Array(list));
                    }
                    match entry.provider {
                        Provider::Groq => {
                            rt_changes.insert("groq_api_key".into(), json!(entry.secret));
                            rt_remove.insert("transcription_base_url".into());
                        }
                        Provider::Openai => {
                            rt_changes.insert("groq_api_key".into(), json!(entry.secret));
                            rt_changes.insert(
                                "transcription_base_url".into(),
                                json!(entry.provider.effective_base_url(&entry.base_url)),
                            );
                            let current_model = values
                                .get("transcription_model")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim();
                            if moved || current_model.is_empty() || current_model == "whisper-large-v3" {
                                rt_changes.insert(
                                    "transcription_model".into(),
                                    json!(default_stt_model(Provider::Openai)),
                                );
                            }
                        }
                        Provider::Custom => {
                            rt_changes.insert("groq_api_key".into(), json!(entry.secret));
                            rt_changes.insert(
                                "transcription_base_url".into(),
                                json!(entry.provider.effective_base_url(&entry.base_url)),
                            );
                        }
                        _ => {}
                    }
                }
                if clear_legacy {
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
                    if activate_voice_org {
                        rt_changes.insert("dictation_organization_mode".into(), json!("external_api"));
                    }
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
        st.host.apply_runtime_config(&rt_changes, &rt_remove).map_err(Error::Io)?;
    }

    if let Some(secret) = update_dream {
        crate::dream::with_config_lock(|| -> Result<(), Error> {
            let mut cfg = crate::dream::load_config(st).map_err(Error::Io)?;
            cfg.key_cleared = secret.is_empty();
            cfg.api_key = secret;
            cfg.save(&crate::dream::Paths::of(st).config())
                .map_err(|e| Error::Io(format!("dream_io: {e}")))?;
            Ok(())
        })?;
        crate::dream::WAKE.notify_one();
    }

    if wake_embeddings {
        st.embeddings.changed();
    }

    Ok(())
}

/// Valida previamente os destinos de propagação e o limite da fila STT antes de gravar `api-keys.json`.
fn preflight_propagation(st: &MemoryState, doc: &ApiKeysDoc) -> Result<(), Error> {
    let needs_runtime = !doc.pending.replaced_stt_keys.is_empty()
        || !doc.pending.removed_stt_keys.is_empty()
        || !doc.pending.updated_stt_keys.is_empty()
        || doc.pending.features.iter().any(|f| {
            matches!(
                f,
                Feature::JevMain
                    | Feature::JevAux
                    | Feature::VoiceTranscription
                    | Feature::VoiceOrg
                    | Feature::VoiceBriefing
                    | Feature::VoiceTts
            )
        });
    if needs_runtime {
        let values = st.host.runtime_config().map_err(Error::Io)?;
        if doc.pending.features.contains(&Feature::VoiceTranscription) {
            if let Some(entry) = doc
                .bindings
                .get(&Feature::VoiceTranscription)
                .and_then(|id| doc.keys.iter().find(|k| &k.id == id))
            {
                let mut simulated = values
                    .get("transcription_providers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                apply_stt_queue_pending(&mut simulated, doc);
                if queue_only(entry.provider) || !simulated.is_empty() {
                    upsert_stt_queue_item(&mut simulated, entry);
                    if simulated.len() > MAX_STT_QUEUE {
                        return Err(Error::Invalid(
                            "api_key_stt_queue_full",
                            "a fila de transcrição já está no limite de 10 serviços".into(),
                        ));
                    }
                }
            }
        }
    }
    if doc.pending.features.contains(&Feature::MemoryDream) {
        crate::dream::with_config_lock(|| {
            let dream_path = crate::dream::Paths::of(st).config();
            match dream_path.try_exists() {
                Ok(false) => Ok(()),
                Ok(true) => crate::dream::load_config(st).map(|_| ()).map_err(Error::Io),
                Err(e) => Err(Error::Io(format!("dream_config_unreadable: {e}"))),
            }
        })?;
    }
    Ok(())
}

/// Registra a transição de vínculo de um recurso em `doc` e nas pendências de propagação.
fn apply_binding_transition(
    doc: &mut ApiKeysDoc,
    feature: Feature,
    next_id: Option<&str>,
) {
    let previous_id = doc.bindings.get(&feature).cloned();
    let previous_provider = previous_id
        .as_deref()
        .and_then(|old| doc.keys.iter().find(|k| k.id == old))
        .map(|k| k.provider);
    let next_provider = next_id
        .and_then(|nid| doc.keys.iter().find(|k| k.id == nid))
        .map(|k| k.provider);

    match next_id {
        Some(id) => {
            doc.bindings.insert(feature, id.to_owned());
        }
        None => {
            doc.bindings.remove(&feature);
        }
    }

    doc.pending.features.insert(feature);
    if feature == Feature::JevMain && previous_provider != next_provider {
        doc.pending.clear_jev_endpoint = true;
    }
    if feature == Feature::VoiceOrg && next_id.is_some() {
        doc.pending.activate_voice_org = true;
    }
    if feature == Feature::VoiceTranscription {
        doc.pending.keep_legacy_stt = next_id.is_none() && previous_provider.is_some_and(queue_only);
        if let Some(old_id) = previous_id {
            if Some(old_id.as_str()) != next_id {
                if let Some(new_id) = next_id.filter(|_| previous_provider == next_provider) {
                    // Mesma família de provedor: troca a chave no lugar preservando ID, posição e modelo explícito.
                    doc.pending.replaced_stt_keys.insert(old_id, new_id.to_owned());
                } else {
                    doc.pending.removed_stt_keys.insert(old_id);
                }
            }
        }
    }
}

fn valid_secret(secret: &str) -> bool {
    !secret.is_empty() && !secret.contains('•') && !secret.chars().any(char::is_whitespace)
}

/// O segredo de uma edição, só quando ele de fato muda: é o que vale conferir no provedor.
fn changed_secret(st: &MemoryState, id: &str, secret: Option<&str>) -> Result<Option<(Provider, String)>, Error> {
    let Some(secret) = secret.map(str::trim).filter(|secret| valid_secret(secret)) else { return Ok(None) };
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let doc = load_migrated_locked(st)?;
    let entry = doc.keys.iter().find(|k| k.id == id).ok_or(Error::NotFound)?;
    Ok((secret != entry.masked() && secret != entry.secret).then(|| (entry.provider, secret.to_owned())))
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

pub fn create(st: &MemoryState, req: CreateRequest) -> Result<(String, Value), Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;

    if doc.keys.len() >= MAX_KEYS {
        return Err(Error::Invalid("api_keys_limit", "limite máximo de chaves atingido".into()));
    }
    let secret = req.secret.trim();
    if !valid_secret(secret) {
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
        secret_updated_at: now,
    });

    if let Some(feature) = req.bind_feature {
        apply_binding_transition(&mut doc, feature, Some(&id));
        preflight_propagation(st, &doc)?;
    }

    save_raw(&st.hangar_dir, &doc)?;
    flush_pending_locked(st, &mut doc)?;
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

pub fn update(st: &MemoryState, id: &str, req: UpdateRequest) -> Result<Value, Error> {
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

    let mut secret_changed = false;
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
                secret_changed = true;
            }
        }
    }

    let now = now_secs();
    entry.updated_at = now;
    if secret_changed {
        let prev = entry.effective_secret_updated_at();
        entry.secret_updated_at = if now > prev { now } else { prev + 1e-3 };
    }
    doc.keys[idx] = entry;

    if secret_or_url_changed {
        let affected: Vec<Feature> = doc
            .bindings
            .iter()
            .filter(|(_, bound_id)| bound_id.as_str() == id)
            .map(|(f, _)| *f)
            .collect();
        for f in affected {
            doc.pending.features.insert(f);
        }
        doc.pending.updated_stt_keys.insert(id.to_owned());
        preflight_propagation(st, &doc)?;
    }

    save_raw(&st.hangar_dir, &doc)?;
    flush_pending_locked(st, &mut doc)?;
    Ok(serialize_snapshot(&doc))
}

pub fn delete(st: &MemoryState, id: &str) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;

    let index = doc.keys.iter().position(|k| k.id == id).ok_or(Error::NotFound)?;
    let ApiKeyEntry { provider, secret, .. } = doc.keys.remove(index);
    let runtime = st.host.runtime_config().map_err(Error::Io)?;
    let legacy = runtime.get("groq_api_key").and_then(Value::as_str).unwrap_or("").trim();
    // Sem isto, o ditado voltaria a uma chave que a pessoa apagou.
    if !legacy.is_empty() && legacy == secret.trim() && !doc.keys.iter().any(|k| k.secret.trim() == legacy) {
        doc.pending.drop_legacy_stt = true;
        doc.pending.features.insert(Feature::VoiceTranscription);
    }

    let affected: Vec<Feature> = doc
        .bindings
        .iter()
        .filter(|(_, bound_id)| bound_id.as_str() == id)
        .map(|(f, _)| *f)
        .collect();
    doc.bindings.retain(|_, bound_id| bound_id.as_str() != id);

    for f in affected {
        doc.pending.features.insert(f);
        if f == Feature::JevMain {
            doc.pending.clear_jev_endpoint = true;
        }
        if f == Feature::VoiceTranscription {
            doc.pending.keep_legacy_stt = queue_only(provider);
        }
    }
    doc.pending.removed_stt_keys.insert(id.to_owned());
    preflight_propagation(st, &doc)?;

    save_raw(&st.hangar_dir, &doc)?;
    flush_pending_locked(st, &mut doc)?;
    Ok(serialize_snapshot(&doc))
}

pub fn bind(st: &MemoryState, feature: Feature, key_id: Option<&str>) -> Result<Value, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;
    let next_id = key_id.map(str::trim).filter(|s| !s.is_empty());

    if let Some(id) = next_id {
        let entry = doc.keys.iter().find(|k| k.id == id).ok_or(Error::NotFound)?;
        if !feature.accepts(entry.provider) {
            return Err(Error::Incompatible);
        }
        if feature == Feature::MemorySemantic && !valid_semantic_secret(entry.secret.trim()) {
            return Err(Error::Invalid("api_key_invalid_openrouter", "a chave do OpenRouter deve começar com sk-or-".into()));
        }
    }

    apply_binding_transition(&mut doc, feature, next_id);
    preflight_propagation(st, &doc)?;

    save_raw(&st.hangar_dir, &doc)?;
    flush_pending_locked(st, &mut doc)?;
    Ok(serialize_snapshot(&doc))
}
