//! O cadastro como `chave → valor` para a configuração compartilhada: o id de cada chave, com o que muda junto dela, e
//! `binding/<recurso>`. As datas ficam: são de cada máquina.
use super::*;

const BINDING: &str = "binding/";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Portable {
    provider: Provider,
    name: String,
    #[serde(default)]
    base_url: String,
    secret: String,
}

impl Portable {
    fn same_key(&self, entry: &ApiKeyEntry) -> bool {
        self.provider == entry.provider
            && self.secret.trim() == entry.secret.trim()
            && (self.provider != Provider::Custom || normalize_url(&self.base_url) == normalize_url(&entry.base_url))
    }
}

fn entries_of(doc: &ApiKeysDoc) -> Map<String, Value> {
    let keys = doc.keys.iter().map(|key| {
        let value = json!({"provider": key.provider, "name": key.name, "base_url": key.base_url, "secret": key.secret});
        (key.id.clone(), value)
    });
    let bindings = doc.bindings.iter().map(|(feature, id)| (format!("{BINDING}{}", feature.as_str()), json!(id)));
    keys.chain(bindings).collect()
}

/// O segredo do vínculo de um recurso, para saber se a mudança chegou nele.
fn bound_secret(doc: &ApiKeysDoc, feature: Feature) -> Option<(String, String)> {
    let id = doc.bindings.get(&feature)?;
    doc.keys.iter().find(|key| key.id == *id).map(|key| (key.id.clone(), key.secret.clone()))
}

/// Tudo o que o cadastro tem, segredos inclusive. Faz a migração, se ela ainda não rodou.
pub fn entries(st: &MemoryState) -> Result<Map<String, Value>, Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Ok(entries_of(&load_migrated_locked(st)?))
}

fn address_field(feature: Feature) -> Option<&'static str> {
    match feature {
        Feature::JevMain => Some("jev_endpoint"),
        Feature::JevAux => Some("jev_aux_base_url"),
        Feature::VoiceTranscription => Some("transcription_base_url"),
        Feature::VoiceOrg => Some("llm_base_url"),
        Feature::VoiceBriefing => Some("llm_briefing_base_url"),
        Feature::MemoryDream | Feature::MemorySemantic | Feature::VoiceTts => None,
    }
}

/// O serviço que não vem no pacote acompanha a chave trocada, se ainda usa o segredo de antes: sem isso, a tela o mostra
/// vinculado e ele falha quando a chave velha é revogada.
fn follow_rotated(st: &MemoryState, doc: &mut ApiKeysDoc, rotated: &[ApiKeyEntry], arriving: &BTreeSet<Feature>) -> Result<(), Error> {
    if rotated.is_empty() {
        return Ok(());
    }
    let values = st.host.runtime_config().map_err(Error::Io)?;
    for old in rotated {
        let uses = |value: Option<&Value>| value.and_then(Value::as_str).is_some_and(|value| value.trim() == old.secret.trim());
        let local = |value: Option<&Value>| value.and_then(Value::as_str).is_some_and(hangar_core::net::local_url);
        let queued = values
            .get("transcription_providers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|row| row["api_key_id"].as_str() == Some(old.id.as_str()) && uses(row.get("api_key")) && !local(row.get("base_url")));
        for &(field, feature) in SECRET_FIELDS {
            let transcription = feature == Feature::VoiceTranscription;
            // Acompanhar a chave também regrava o endereço: o serviço que a pessoa pôs em casa iria para a nuvem.
            if address_field(feature).is_some_and(|field| local(values.get(field))) {
                continue;
            }
            if arriving.contains(&feature) || !(uses(values.get(field)) || transcription && queued) {
                continue;
            }
            let bound = doc.bindings.get(&feature) == Some(&old.id);
            if bound {
                doc.pending.features.insert(feature);
            }
            if transcription && (bound || queued) {
                doc.pending.updated_stt_keys.insert(old.id.clone());
            }
        }
    }
    Ok(())
}

/// Grava o que `change` deixar nas entradas, sob a trava do cadastro; `false` não grava. O serviço de `arriving` não é
/// tocado: ele vem no mesmo pacote com a chave dentro. Os outros, e o Sonho, acompanham a chave deles.
pub fn edit(
    st: &MemoryState,
    arriving: &BTreeSet<Feature>,
    change: impl FnOnce(&mut Map<String, Value>) -> bool,
) -> Result<(), Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;
    let before = entries_of(&doc);
    let mut next = before.clone();
    if !change(&mut next) || next == before {
        return Ok(());
    }
    let watched = [Feature::MemoryDream, Feature::MemorySemantic];
    let bound = watched.map(|feature| bound_secret(&doc, feature));
    let now = now_secs();
    let mut keys = Vec::new();
    let mut bindings = BTreeMap::new();
    for (key, value) in &next {
        if let Some(feature) = key.strip_prefix(BINDING) {
            let (Some(feature), Some(id)) = (Feature::parse(feature), value.as_str()) else { return Err(unreadable(key)) };
            bindings.insert(feature, id.to_owned());
            continue;
        }
        let portable = Portable::deserialize(value).map_err(|_| unreadable(key))?;
        let old = doc.keys.iter().find(|old| old.id == *key);
        let changed = before.get(key) != Some(value);
        let rotated = old.is_none_or(|old| old.secret != portable.secret);
        keys.push(ApiKeyEntry {
            id: key.clone(),
            provider: portable.provider,
            name: portable.name,
            base_url: portable.base_url,
            secret: portable.secret,
            created_at: old.map_or(now, |old| old.created_at),
            updated_at: old.filter(|_| !changed).map_or(now, |old| old.updated_at),
            secret_updated_at: old.filter(|_| !rotated).map_or(now, ApiKeyEntry::effective_secret_updated_at),
        });
    }
    bindings.retain(|_, id| keys.iter().any(|key| key.id == *id));
    let rotated: Vec<ApiKeyEntry> = doc
        .keys
        .iter()
        .filter(|old| {
            keys.iter().any(|new| {
                new.id == old.id && new.provider == old.provider && (new.secret != old.secret || new.base_url != old.base_url)
            })
        })
        .cloned()
        .collect();
    (doc.keys, doc.bindings) = (keys, bindings);
    follow_rotated(st, &mut doc, &rotated, arriving)?;
    for (feature, old) in watched.into_iter().zip(bound) {
        if bound_secret(&doc, feature) != old {
            doc.pending.features.insert(feature);
        }
    }
    preflight_propagation(st, &doc)?;
    save_raw(&st.hangar_dir, &doc)?;
    flush_pending_locked(st, &mut doc)
}

/// Só o nome da entrada: o valor tem o segredo.
fn unreadable(key: &str) -> Error {
    Error::Invalid("api_key_entry_invalid", format!("entrada inválida no cadastro de chaves: {key}"))
}

/// O valor como o cadastro o guarda, ou o código da recusa. `entries` são as que já estão aqui.
pub fn accept(key: &str, value: &Value, entries: &Map<String, Value>) -> Result<Value, &'static str> {
    if let Some(feature) = key.strip_prefix(BINDING) {
        let feature = Feature::parse(feature).ok_or("config_sync_pref_unknown")?;
        let provider = value
            .as_str()
            .and_then(|id| entries.get(id))
            .and_then(|entry| Portable::deserialize(entry).ok())
            .ok_or("config_sync_key_missing")?
            .provider;
        return if feature.accepts(provider) { Ok(value.clone()) } else { Err("config_sync_invalid_entry") };
    }
    let mut entry = Portable::deserialize(value).map_err(|_| "config_sync_pref_unknown")?;
    entry.secret = entry.secret.trim().to_owned();
    entry.name = entry.name.trim().chars().take(MAX_NAME_CHARS).collect();
    entry.base_url = if entry.provider == Provider::Custom { normalize_url(&entry.base_url) } else { String::new() };
    if key.trim().is_empty()
        || entry.name.is_empty()
        || !valid_secret(&entry.secret)
        || (entry.provider == Provider::Custom && !valid_http_url(&entry.base_url))
    {
        return Err("config_sync_invalid_entry");
    }
    if !entries.contains_key(key) && entries.keys().filter(|key| !key.starts_with(BINDING)).count() >= MAX_KEYS {
        return Err("api_keys_limit");
    }
    Ok(json!(entry))
}

/// Cada máquina deu à mesma chave um id próprio ao migrar. As daqui passam a usar o de `incoming`, no cadastro, nos
/// vínculos e na fila de transcrição, casando por provedor, endereço e segredo.
pub fn adopt_ids(st: &MemoryState, incoming: &Map<String, Value>) -> Result<(), Error> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load_migrated_locked(st)?;
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for (id, value) in incoming.iter().filter(|(id, _)| !id.starts_with(BINDING)) {
        let Ok(portable) = Portable::deserialize(value) else { continue };
        if doc.keys.iter().any(|key| key.id == *id) {
            continue;
        }
        let twin = doc.keys.iter().find(|key| {
            portable.same_key(key) && !incoming.contains_key(&key.id) && !renamed.contains_key(&key.id)
        });
        if let Some(twin) = twin {
            renamed.insert(twin.id.clone(), id.clone());
        }
    }
    if renamed.is_empty() {
        return Ok(());
    }
    // A fila vai antes: parado no meio, o cadastro ainda tem o id velho e a próxima vez termina o resto.
    let values = st.host.runtime_config().map_err(Error::Io)?;
    if let Some(items) = values.get("transcription_providers").and_then(Value::as_array) {
        let mut next = items.clone();
        for item in &mut next {
            let Some((old, new)) = item["api_key_id"].as_str().and_then(|id| renamed.get_key_value(id)) else { continue };
            item["api_key_id"] = json!(new);
            if item["id"].as_str() == Some(format!("key-{old}").as_str()) {
                item["id"] = json!(format!("key-{new}"));
            }
        }
        if next != *items {
            let changes = [("transcription_providers".to_owned(), Value::Array(next))].into_iter().collect();
            st.host.apply_runtime_config(&changes, &BTreeSet::new()).map_err(Error::Io)?;
        }
    }
    for id in doc.keys.iter_mut().map(|key| &mut key.id).chain(doc.bindings.values_mut()) {
        if let Some(new) = renamed.get(id.as_str()) {
            *id = new.clone();
        }
    }
    save_raw(&st.hangar_dir, &doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::testing;

    fn write(home: &Path, values: Value) {
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/runtime-config.json"), values.to_string()).unwrap();
    }

    fn runtime(home: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(home.join(".claude/runtime-config.json")).unwrap()).unwrap()
    }

    fn state(home: &Path) -> MemoryState {
        testing::state(home, "", testing::TestHost::new(home))
    }

    #[test]
    fn a_new_secret_lands_without_touching_the_arriving_service_and_the_dream_follows_its_key() {
        let home = tempfile::tempdir().unwrap();
        write(home.path(), json!({"jev_api_key": "first"}));
        let st = state(home.path());
        let dream = CreateRequest {
            provider: Provider::Anthropic,
            name: "Sonho".into(),
            base_url: String::new(),
            secret: "sk-ant-first".into(),
            bind_feature: Some(Feature::MemoryDream),
        };
        let (dream, _) = create(&st, dream).unwrap();
        let before = entries(&st).unwrap();
        let jev = before["binding/jev_main"].as_str().unwrap().to_owned();
        let arriving = [Feature::JevMain].into();
        edit(&st, &arriving, |entries| {
            entries[&jev]["secret"] = json!("second");
            entries[&jev]["name"] = json!("Outro nome");
            entries[&dream]["secret"] = json!("sk-ant-second");
            true
        })
        .unwrap();
        let after = entries(&st).unwrap();
        assert_eq!((&after[&jev]["secret"], &after[&jev]["name"]), (&json!("second"), &json!("Outro nome")));
        assert_eq!(after["binding/jev_main"], before["binding/jev_main"]);
        assert_eq!(runtime(home.path())["jev_api_key"], "first", "o serviço viaja com a chave dele");
        assert_eq!(crate::dream::load_config(&st).unwrap().api_key, "sk-ant-second");
        let none = BTreeSet::new();
        edit(&st, &none, |entries| {
            entries[&jev]["secret"] = json!("third");
            true
        })
        .unwrap();
        assert_eq!(runtime(home.path())["jev_api_key"], "first", "já não usava o segredo de antes");
        edit(&st, &none, |entries| entries.shift_remove(&jev).is_some()).unwrap();
        let after = entries(&st).unwrap();
        assert!(!after.contains_key(&jev) && !after.contains_key("binding/jev_main") && after.contains_key(&dream));
    }

    #[test]
    fn a_service_that_did_not_come_follows_its_key() {
        let home = tempfile::tempdir().unwrap();
        let whisper = json!({"id": "w", "kind": "whisper_cpp"});
        let row = json!({"id": "groq", "kind": "openai", "base_url": "https://api.groq.com/openai/v1", "api_key": "gsk_first", "model": "m"});
        write(home.path(), json!({"transcription_providers": [whisper, row], "jev_api_key": "other",
            "llm_base_url": "https://api.groq.com/openai/v1", "llm_api_key": "gsk_first", "llm_model": "um"}));
        let st = state(home.path());
        let id = entries(&st).unwrap()["binding/voice_org"].as_str().unwrap().to_owned();
        edit(&st, &BTreeSet::new(), |entries| {
            entries[&id]["secret"] = json!("gsk_second");
            true
        })
        .unwrap();
        let after = runtime(home.path());
        assert_eq!((&after["llm_api_key"], &after["llm_model"]), (&json!("gsk_second"), &json!("um")));
        let rows = after["transcription_providers"].as_array().unwrap();
        assert_eq!((rows.len(), &rows[0]["id"]), (2, &json!("w")));
        assert_eq!((&rows[1]["api_key"], &rows[1]["model"]), (&json!("gsk_second"), &json!("m")));
        assert_eq!(after["jev_api_key"], "other");
        assert_eq!(entries(&st).unwrap()["binding/voice_transcription"], json!(id));
    }

    #[test]
    fn a_service_moved_to_a_local_address_does_not_go_back_to_the_cloud() {
        let home = tempfile::tempdir().unwrap();
        write(home.path(), json!({"llm_base_url": "https://api.groq.com/openai/v1", "llm_api_key": "gsk_first"}));
        let st = state(home.path());
        let id = entries(&st).unwrap()["binding/voice_org"].as_str().unwrap().to_owned();
        write(home.path(), json!({"llm_base_url": "http://127.0.0.1:8080/v1", "llm_api_key": "gsk_first"}));
        edit(&st, &BTreeSet::new(), |entries| {
            entries[&id]["secret"] = json!("gsk_second");
            true
        })
        .unwrap();
        let after = runtime(home.path());
        assert_eq!((&after["llm_base_url"], &after["llm_api_key"]), (&json!("http://127.0.0.1:8080/v1"), &json!("gsk_first")));
    }

    #[test]
    fn two_machines_with_the_same_keys_end_with_one_of_each() {
        let queue = json!({"id": "groq", "kind": "openai", "base_url": "https://api.groq.com/openai/v1", "api_key": "gsk_same", "model": ""});
        let homes = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let [main, here] = homes.each_ref().map(|home| {
            write(home.path(), json!({"jev_api_key": "same", "transcription_providers": [queue]}));
            state(home.path())
        });
        let wanted = entries(&main).unwrap();
        let old = entries(&here).unwrap()["binding/voice_transcription"].as_str().unwrap().to_owned();
        assert!(!wanted.contains_key(&old), "cada máquina deu o seu id");
        let mut values = runtime(homes[1].path());
        values["transcription_providers"][0]["id"] = json!(format!("key-{old}"));
        write(homes[1].path(), values);
        adopt_ids(&here, &wanted).unwrap();
        assert_eq!(entries(&here).unwrap(), wanted);
        let new = wanted["binding/voice_transcription"].as_str().unwrap();
        let row = &runtime(homes[1].path())["transcription_providers"][0];
        assert_eq!((&row["api_key_id"], &row["id"]), (&json!(new), &json!(format!("key-{new}"))));
    }

    #[test]
    fn what_this_version_cannot_keep_is_refused_by_code() {
        let key = |provider: &str| json!({"provider": provider, "name": "A", "base_url": "", "secret": "sk-or-abcdefghij"});
        let here: Map<_, _> = [("ak_1".to_owned(), key("openrouter")), ("ak_2".to_owned(), key("groq"))].into_iter().collect();
        assert_eq!(accept("ak_3", &key("openai"), &here), Ok(key("openai")));
        assert_eq!(accept("binding/memory_semantic", &json!("ak_1"), &here), Ok(json!("ak_1")));
        let mut newer = key("openai");
        newer["region"] = json!("eu");
        for (name, value, code) in [
            ("ak_3", newer, "config_sync_pref_unknown"),
            ("ak_3", key("provedor-novo"), "config_sync_pref_unknown"),
            ("ak_3", key("custom"), "config_sync_invalid_entry"),
            ("binding/memory_semantic", json!("ak_9"), "config_sync_key_missing"),
            ("binding/memory_semantic", json!("ak_2"), "config_sync_invalid_entry"),
            ("binding/recurso_novo", json!("ak_1"), "config_sync_pref_unknown"),
        ] {
            assert_eq!(accept(name, &value, &here), Err(code), "{name}");
        }
        let full: Map<_, _> = (0..MAX_KEYS).map(|n| (format!("ak_{n}"), key("openai"))).collect();
        assert_eq!(accept("ak_novo", &key("openai"), &full), Err("api_keys_limit"));
    }
}
