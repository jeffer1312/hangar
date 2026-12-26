//! O que das preferências, motores e chaves vai para as outras máquinas, e o que fica nesta.
use std::collections::BTreeSet;

use hangar_config_bundle::{
    bundle::{self, Bundle},
    source::{canon, uncanon},
};
use hangar_core::path_markers::Roots;
use serde_json::{Map, Value, json};

use super::{preferences, runtime::SECRETS};

/// Preferências que descrevem esta máquina: pastas, programas e a última escolha feita nela.
const MACHINE_PREFS: [&str; 7] =
    ["sync", "term_origins", "scan_roots", "editor", "tts_local_cmd", "jev_texto_cmd", "last_session_provider"];
const QUEUE: &str = "transcription_providers";

/// Os campos de um serviço externo. Endereço, chave e modelo mudam juntos: metade de cada máquina mandaria a chave
/// de um provedor para o endereço de outro.
pub struct Service {
    pub name: &'static str,
    pub fields: &'static [&'static str],
    url: &'static str,
    /// O recurso do cadastro de chaves cujo vínculo vai junto.
    pub feature: Option<&'static str>,
}

pub const SERVICES: [Service; 7] = [
    Service {
        name: "transcription",
        fields: &["transcription_base_url", "transcription_model", "groq_api_key", QUEUE],
        url: "transcription_base_url",
        feature: Some("voice_transcription"),
    },
    Service {
        name: "organization",
        // O modo entra porque vincular a chave o troca para `external_api`.
        fields: &["llm_base_url", "llm_api_key", "llm_model", "llm_reasoning_effort", "dictation_organization_mode"],
        url: "llm_base_url",
        feature: Some("voice_org"),
    },
    Service {
        name: "briefing",
        fields: &["llm_briefing_base_url", "llm_briefing_api_key", "llm_briefing_model"],
        url: "llm_briefing_base_url",
        feature: Some("voice_briefing"),
    },
    Service {
        name: "jev",
        fields: &["jev_endpoint", "jev_api_key", "jev_model"],
        url: "jev_endpoint",
        feature: Some("jev_main"),
    },
    Service {
        name: "jev_text",
        fields: &["jev_texto_base_url", "jev_texto_api_key", "jev_texto_modelo"],
        url: "jev_texto_base_url",
        feature: None,
    },
    Service {
        name: "jev_aux",
        fields: &["jev_aux_base_url", "jev_aux_api_key", "jev_aux_modelo", "jev_aux_esforco", "jev_aux_mode"],
        url: "jev_aux_base_url",
        feature: Some("jev_aux"),
    },
    Service {
        name: "elevenlabs",
        fields: &["elevenlabs_api_key", "elevenlabs_voice_id"],
        url: "",
        feature: Some("voice_tts"),
    },
];

pub fn service(name: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|service| service.name == name)
}

/// Preferência que viaja sozinha, uma entrada por chave.
pub fn plain_pref(key: &str) -> bool {
    preferences::editable(key)
        && !MACHINE_PREFS.contains(&key)
        && !SERVICES.iter().any(|service| service.fields.contains(&key))
}

/// Todo campo de preferência que esta versão guarda e manda, os dos serviços incluídos.
pub fn known_prefs() -> impl Iterator<Item = &'static str> {
    preferences::BOOLEAN
        .iter()
        .chain(preferences::INTEGER)
        .chain(preferences::TEXT)
        .copied()
        .chain([QUEUE, "worktrees", "placement"])
        .filter(|key| !MACHINE_PREFS.contains(key))
}

pub fn local_url(url: &str) -> bool {
    reqwest::Url::parse(url.trim())
        .is_ok_and(|url| url.host_str().is_some_and(hangar_core::net::local_host))
}

fn local_row(row: &Value) -> bool {
    row["kind"] == "whisper_cpp" || row["base_url"].as_str().is_some_and(local_url)
}

/// Entrada de um item `chave → valor` que só vale nesta máquina.
pub fn stays(item: &str, key: &str, value: &Value) -> bool {
    match item {
        "engines" | "api_keys" => value["base_url"].as_str().is_some_and(local_url),
        // O padrão preso a uma conta do proxy: as contas são de cada máquina.
        "hangar_settings" => key.strip_prefix("defaults:").is_some_and(|scope| {
            serde_json::from_str::<(String, String, String)>(scope).is_ok_and(|(_, _, account)| !account.is_empty())
        }),
        _ => false,
    }
}

/// A lista de atalhos é JSON dentro de um texto: a troca vale em cada texto dela, onde a barra ainda não é escape.
fn map_pref(key: &str, value: &Value, change: &impl Fn(&Value) -> Value) -> Value {
    if key == "shortcuts"
        && let Some(text) = value.as_str()
        && let Ok(list) = serde_json::from_str::<Value>(text)
    {
        let changed = change(&list);
        return if changed == list { value.clone() } else { json!(changed.to_string()) };
    }
    change(value)
}
fn map_prefs(values: &Value, change: &impl Fn(&Value) -> Value) -> Value {
    let values = values.as_object().into_iter().flatten();
    Value::Object(values.map(|(key, value)| (key.clone(), map_pref(key, value, change))).collect())
}
pub fn canon_pref(key: &str, value: &Value, roots: &Roots) -> Value {
    map_pref(key, value, &|value| canon(value, roots))
}
pub fn uncanon_pref(key: &str, value: &Value, roots: &Roots) -> Value {
    map_pref(key, value, &|value| uncanon(value, roots))
}
pub fn canon_prefs(values: &Value, roots: &Roots) -> Value {
    map_prefs(values, &|value| canon(value, roots))
}
pub fn uncanon_prefs(values: &Value, roots: &Roots) -> Value {
    map_prefs(values, &|value| uncanon(value, roots))
}

/// Os recursos do cadastro cujo serviço vem, ou é apagado, neste pacote.
pub fn arriving(bundle: &Bundle) -> BTreeSet<&'static str> {
    let empty = Value::Null;
    let data = bundle.items.get("hangar_prefs").unwrap_or(&empty);
    let removed = bundle.removed.get("hangar_prefs");
    SERVICES
        .iter()
        .filter(|service| {
            data["services"].get(service.name).is_some()
                || removed.is_some_and(|keys| keys.contains(&format!("service:{}", service.name)))
                || service
                    .fields
                    .iter()
                    .any(|field| (*field == QUEUE || SECRETS.contains(field)) && data["prefs"].get(*field).is_some())
        })
        .filter_map(|service| service.feature)
        .collect()
}

/// Um serviço como as outras máquinas o recebem.
#[derive(Debug, PartialEq)]
pub enum Portable {
    Absent,
    /// Endereço local, ou fila só com transcritores daqui.
    Stays,
    Value(Value),
}

impl Portable {
    pub fn hash(&self) -> Option<String> {
        match self {
            Self::Value(value) => Some(bundle::hash(value)),
            Self::Absent | Self::Stays => None,
        }
    }
}

pub fn portable(service: &Service, current: &Map<String, Value>, binding: Option<&str>, roots: &Roots) -> Portable {
    let mut fields = Map::new();
    for field in service.fields {
        let Some(value) = current.get(*field) else { continue };
        if *field == service.url && value.as_str().is_some_and(local_url) {
            return Portable::Stays;
        }
        let mut value = value.clone();
        if *field == QUEUE
            && let Some(rows) = value.as_array_mut()
            && !rows.is_empty()
        {
            rows.retain(|row| !local_row(row));
            if rows.is_empty() {
                return Portable::Stays;
            }
        }
        fields.insert((*field).to_owned(), value);
    }
    if fields.is_empty() {
        return Portable::Absent;
    }
    let mut value = json!({"fields": fields});
    if let Some(binding) = binding {
        value["binding"] = json!(binding);
    }
    Portable::Value(canon(&value, roots))
}

/// O serviço dos campos de antes da fila, como linha dela.
fn legacy_row(fields: &Map<String, Value>, binding: Option<&str>) -> Option<Value> {
    let text = |field: &str| fields.get(field).and_then(Value::as_str).unwrap_or("").trim();
    let key = text("groq_api_key");
    if key.is_empty() {
        return None;
    }
    let mut row = json!({
        "id": binding.map_or_else(|| "legacy".to_owned(), |id| format!("key-{id}")),
        "kind": "openai",
        "name": "",
        "base_url": text("transcription_base_url"),
        "api_key": key,
        "model": text("transcription_model"),
    });
    if let Some(id) = binding {
        row["api_key_id"] = json!(id);
    }
    Some(row)
}

/// A mudança que troca o serviço inteiro pelo que veio e devolve à fila, na mesma posição, os transcritores daqui.
pub fn overlay(
    service: &Service,
    current: &Map<String, Value>,
    incoming: &Map<String, Value>,
    binding: Option<&str>,
) -> (Map<String, Value>, BTreeSet<String>) {
    let mut changes = incoming.clone();
    if service.fields.contains(&QUEUE)
        && let Some(rows) = current.get(QUEUE).and_then(Value::as_array)
        && rows.iter().any(local_row)
    {
        let mut queue = incoming.get(QUEUE).and_then(Value::as_array).cloned().unwrap_or_default();
        // Fila com linha vence os campos antigos: só com o transcritor daqui, o serviço que veio nunca seria usado.
        if queue.is_empty() {
            queue.extend(legacy_row(incoming, binding));
        }
        for (at, row) in rows.iter().enumerate().filter(|(_, row)| local_row(row)) {
            queue.insert(at.min(queue.len()), row.clone());
        }
        changes.insert(QUEUE.to_owned(), Value::Array(queue));
    }
    // Todos saem antes de entrar o que veio: segredo vazio não apaga o gravado, e campo que não veio não pode sobrar.
    (changes, service.fields.iter().map(|field| (*field).to_owned()).collect())
}

/// A chave `id` do cadastro é a que o serviço usa.
pub fn uses_key(fields: &Map<String, Value>, entries: &Map<String, Value>, id: &str) -> bool {
    let Some(secret) = entries.get(id).and_then(|entry| entry["secret"].as_str()).map(str::trim).filter(|secret| !secret.is_empty()) else {
        return false;
    };
    let same = |value: &Value| value.as_str().is_some_and(|value| value.trim() == secret);
    fields.iter().any(|(field, value)| SECRETS.contains(&field.as_str()) && same(value))
        || fields.get(QUEUE).and_then(Value::as_array).into_iter().flatten().any(|row| same(&row["api_key"]))
}

/// Preferência devolvida ao padrão: um valor que nenhuma preferência grava.
pub fn reset_hash() -> String {
    bundle::hash(&Value::Null)
}

/// Os campos gravados de cada serviço que viaja, para a comparação saber se o outro lado os conhece.
pub fn recorded_fields(value: &Value) -> BTreeSet<String> {
    value["fields"].as_object().into_iter().flatten().map(|(field, _)| format!("hangar_prefs/{field}")).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn roots() -> Roots {
        Roots { hangar: "/h/.hangar/current".into(), claude: "/h/.claude".into(), codex: "/h/.codex".into(), home: "/h".into() }
    }
    fn map(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn every_secret_travels_inside_a_service_and_nothing_travels_twice() {
        let mut seen = BTreeMap::new();
        for service in &SERVICES {
            for field in service.fields {
                assert!(preferences::editable(field), "{field}");
                assert_eq!(seen.insert(*field, service.name), None, "{field}");
            }
        }
        for secret in SECRETS {
            assert!(seen.contains_key(secret), "{secret} fora de grupo");
        }
        assert!(known_prefs().all(|key| seen.contains_key(key) || plain_pref(key) || ["worktrees", "placement"].contains(&key)));
        assert!(["editor", "scan_roots", "groq_api_key"].iter().all(|key| !plain_pref(key)));
    }

    #[test]
    fn a_local_row_of_the_queue_stays_in_its_place() {
        let service = service("transcription").unwrap();
        let row = |id: &str| json!({"id": id, "kind": "openai", "base_url": "https://api.groq.com/openai/v1", "api_key": id});
        let whisper = json!({"id": "w", "kind": "whisper_cpp"});
        let nearby = json!({"id": "n", "kind": "openai", "base_url": "http://192.168.0.9:9000/v1"});
        let here = map(json!({QUEUE: [whisper, row("a"), nearby], "groq_api_key": "a"}));
        let Portable::Value(sent) = portable(service, &here, Some("ak_1"), &roots()) else { panic!("devia viajar") };
        assert_eq!(sent, json!({"fields": {QUEUE: [row("a")], "groq_api_key": "a"}, "binding": "ak_1"}));
        let (changes, remove) = overlay(service, &here, &map(json!({QUEUE: [row("b"), row("c")]})), None);
        assert_eq!(changes[QUEUE], json!([whisper, row("b"), nearby, row("c")]));
        assert!(remove.contains("groq_api_key"), "o que não veio sai");
        let legacy = map(json!({"groq_api_key": "z", "transcription_model": "m"}));
        let (changes, _) = overlay(service, &here, &legacy, Some("ak_9"));
        let converted = json!({"id": "key-ak_9", "kind": "openai", "name": "", "base_url": "", "api_key": "z", "model": "m", "api_key_id": "ak_9"});
        assert_eq!(changes[QUEUE], json!([whisper, converted, nearby]));
        assert_eq!(changes["groq_api_key"], "z");
        for only_here in [json!({QUEUE: [whisper]}), json!({QUEUE: [row("a")], "transcription_base_url": "http://localhost:1/v1"})] {
            assert_eq!(portable(service, &map(only_here), None, &roots()), Portable::Stays);
        }
        assert_eq!(portable(service, &Map::new(), Some("ak_1"), &roots()), Portable::Absent);
    }

    #[test]
    fn the_paths_of_the_shortcuts_are_swapped_inside_each_text() {
        let there = Roots { hangar: "/b/hangar".into(), claude: "/b/.claude".into(), codex: "/b/.codex".into(), home: "/b".into() };
        let list = |home: &str| json!([{"command": format!("cat \"{home}/x\"")}, {"text": format!("leia {home}/x\nresuma")}]);
        let sent = canon_pref("shortcuts", &json!(list("/h").to_string()), &roots());
        assert_eq!(sent, json!(list("⟦HOME⟧").to_string()));
        let received = uncanon_pref("shortcuts", &sent, &there);
        assert_eq!(serde_json::from_str::<Value>(received.as_str().unwrap()).unwrap(), list("/b"));
        assert_eq!(canon_pref("shortcuts", &received, &there), sent, "o hash continua o mesmo");
        let spaced = json!("[ {\"text\": \"oi\"} ]");
        assert_eq!(canon_pref("shortcuts", &spaced, &roots()), spaced);
    }
}
