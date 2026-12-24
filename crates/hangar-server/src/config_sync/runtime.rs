//! Preferências do servidor e campos externos, com leitura independente das contas do agente.
use super::preferences;
use crate::orchestration::truthy;
use crate::accounts::{AccountService, claude_config::{self, Wait}, environment::AccountEnvironment};
use hangar_api::session::{AUTO_COMPACT_FLOOR, AUTO_COMPACT_KEY, compact_point};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap,BTreeSet}, path::PathBuf, sync::{Arc, LazyLock, Mutex}, time::SystemTime};
use crate::machine_peers::dotenv::{SettingsEnvironment, SettingsSnapshot};
use super::runtime_values::{Values, ValueGuard};
use crate::orchestration::codec;
use super::runtime_error::{RuntimeError, StorageOperation};

pub const SECRETS: &[&str] = &["groq_api_key","elevenlabs_api_key","llm_api_key","llm_briefing_api_key","jev_api_key","jev_texto_api_key","jev_aux_api_key"];
type Cache = BTreeMap<PathBuf, (SystemTime,u64,Values)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(||Mutex::new(BTreeMap::new()));
static WRITES: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct RuntimeConfig {
    pub env: AccountEnvironment,
    pub path: PathBuf,
    pub settings: Arc<SettingsSnapshot>,
    defaults: Map<String,Value>,
}
impl RuntimeConfig {
    pub fn new(env: AccountEnvironment) -> Result<Self,String> {
        let backend=crate::install_root::root(&env.home).map(|root|root.join("backend"));
        let snapshot=SettingsSnapshot::capture(&env.home,backend.as_deref(),SettingsEnvironment::from_pairs(env.ordered_pairs()))?;
        Self::from_snapshot(env,Arc::new(snapshot))
    }
    pub fn from_snapshot(env: AccountEnvironment,settings:Arc<SettingsSnapshot>)->Result<Self,String> {
        let defaults=super::runtime_defaults::load(&settings)?;
        Ok(Self {path:env.claude_base.join("runtime-config.json"),env,settings,defaults})
    }
    pub fn from_state(state:&crate::routes::AppState)->Result<Self,String> {
        Self::from_snapshot(state.accounts.env.clone(),state.settings_snapshot()?)
    }
    pub fn read(&self) -> Map<String,Value> {
        read_at(&self.path)
    }
    fn environment(&self, key:&str) -> Value {
        self.defaults.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn get(&self,key:&str)->Value {
        let current=Values(self.read());
        self.effective(key,&current)
    }
    /// O `get` que devolve o erro do arquivo ilegível em vez de lê-lo como vazio.
    pub fn get_checked(&self,key:&str)->Result<Value,RuntimeError> {
        let current=read_for_write(&self.path)?;
        Ok(self.effective(key,&current))
    }
    /// Troca o `scan_roots` pelo que `change` devolver a partir do valor efetivo, sob a trava das outras escritas: duas
    /// inclusões ao mesmo tempo não apagam uma à outra. `Ok(None)` e o erro de `change` não gravam nada.
    pub(crate) fn update_scan_roots<T, E>(&self, change: impl FnOnce(&str) -> Result<(String, T), E>) -> Result<Result<T, E>, RuntimeError> {
        let _guard=WRITES.lock().unwrap_or_else(|e|e.into_inner());
        let mut current=read_for_write(&self.path)?;
        let value=ValueGuard(self.effective("scan_roots",&current));
        let (next, answer) = match change(value.as_str().unwrap_or("")) { Ok(next) => next, Err(error) => return Ok(Err(error)) };
        current.insert("scan_roots".into(), json!(next));
        write_values(&self.path,&current)?;
        Ok(Ok(answer))
    }
    /// Configuração efetiva compartilhada pela transcrição e pela organização do ditado.
    pub(crate) fn transcription_snapshot(&self) -> ValueGuard {
        // Uma leitura só: uma escrita no meio não mistura duas versões do arquivo.
        let current = Values(self.read());
        let get = |key: &str| self.effective(key, &current);
        let value_or = |key: &str, default: Value| {
            let value = get(key);
            if truthy(&value) { value } else { default }
        };
        let mut providers = ValueGuard(value_or("transcription_providers", json!([])));
        let key = ValueGuard(get("groq_api_key"));
        let key = crate::transcript::py::strip(key.as_str().unwrap_or(""));
        let legacy = if !truthy(&providers) && !key.is_empty() {
            json!({"id":"legacy", "kind":"openai", "api_key":key,
                "base_url":value_or("transcription_base_url",json!("")),
                "model":value_or("transcription_model",json!(""))})
        } else { Value::Null };
        let mut organization = ValueGuard(json!({"dictation_include_recent_messages":
            truthy(&get("dictation_include_recent_messages"))}));
        for field in ["dictation_organization_mode", "dictation_claude_model", "dictation_codex_model",
            "ditado_estilo", "llm_base_url", "llm_api_key", "llm_model", "llm_reasoning_effort",
            "llm_briefing_base_url", "llm_briefing_api_key", "llm_briefing_model"] {
            organization[field] = value_or(field,json!(""));
        }
        if organization["dictation_organization_mode"] != "external_api" {
            for field in ["llm_base_url", "llm_api_key", "llm_briefing_base_url", "llm_briefing_api_key"] {
                organization[field] = json!("");
            }
        }
        // Mesma conversão do `int()` da rota Python: "12" salvo como texto vale 12.
        let max_minutes = value_or("dictation_max_minutes", json!(0));
        let max_minutes = crate::value_coercion::integer(&max_minutes).unwrap_or(max_minutes);
        ValueGuard(json!({"providers":providers.take(), "legacy":legacy,
            "organization":organization.take(),
            "user_vocabulary":value_or("ditado_vocabulario",json!("")),
            "dictation_max_minutes":max_minutes,
            "state_path":self.env.home.join(".hangar/transcription-wait.json").to_string_lossy()}))
    }
    fn effective(&self,key:&str,current:&Map<String,Value>)->Value {
        if preferences::editable(key) {
            if let Some(value)=current.get(key) {return codec::clone_value(value);}
            if super::legacy::AUX.contains(&key) && !super::legacy::AUX.iter().any(|k|current.contains_key(*k)) {
                return self.legacy_aux(current,false).ok().and_then(|values|values.get(key).cloned()).unwrap_or_else(||json!(""));
            }
        }
        self.environment(key)
    }
    fn thinking(&self)->Option<Values> {
        main_claude_settings(&self.env.home).map(Values)
    }
    pub(crate) fn read_strict(&self) -> Result<Map<String, Value>, RuntimeError> {
        read_for_write(&self.path).map(Values::into_map)
    }
    pub fn state(&self)->Result<Value,String> {
        let current=Values(self.read());
        let mut result=Values(Map::new());
        for key in preferences::BOOLEAN.iter().chain(preferences::INTEGER).chain(preferences::TEXT).copied().chain(["transcription_providers"]) {
            let mut value=ValueGuard(self.effective(key,&current));
            let origin=if current.contains_key(key){"app"}else{"env"};
            let (value,defined)=if key=="transcription_providers" {
                let mut list=Vec::new();
                for provider in value.as_array().into_iter().flatten().filter(|p|p.is_object()) {
                    let masked=match mask_value(&provider["api_key"]) {
                        Ok(masked)=>masked,
                        Err(error)=>{ for item in list {codec::discard(item);} return Err(error.message); }
                    };
                    let mut provider=Values::copied(provider.as_object().unwrap());
                    provider.insert("api_key".into(),json!(masked));
                    list.push(Value::Object(provider.into_map()));
                }
                let defined=!list.is_empty();(Value::Array(list),defined)
            }else if SECRETS.contains(&key) {(json!(mask_value(&value).map_err(|error|error.message)?),truthy(&value))}
            else {let defined=!value.is_null();(std::mem::replace(&mut value.0,Value::Null),defined)};
            let mut field=json!({"valor":null,"definido":defined,"origem":origin});
            field["valor"]=value;
            result.insert(key.into(),field);
        }
        let thinking=self.thinking();
        let value=thinking.as_ref().and_then(|m|m.get("showThinkingSummaries"));
        result.insert("mostrar_pensamento".into(),json!({"valor":value.is_some_and(truthy),"definido":true,"origem":if value.is_some(){"app"}else{"env"}}));
        if let Some(settings)=thinking.as_ref() {
            let idle=settings.get("idleCompaction");
            result.insert("compactar_parada".into(),json!({"valor":idle.is_none_or(truthy),"definido":true,"origem":if idle.is_some(){"app"}else{"env"}}));
            let min=settings.get("env").and_then(|env|env.get(IDLE_COMPACT_MIN_ENV));
            result.insert("compactar_parada_min_mil".into(),json!({"valor":idle_compact_min_tokens(settings)/1000,"definido":true,"origem":if min.is_some(){"app"}else{"env"}}));
            let limit=settings.get("env").and_then(|env|env.get(AUTO_COMPACT_ENV)).and_then(compact_window_tokens);
            result.insert(AUTO_COMPACT_KEY.into(),json!({"valor":limit.map(|tokens|tokens/1000),"definido":limit.is_some(),"origem":if limit.is_some(){"app"}else{"env"}}));
        } else {
            result.insert(AUTO_COMPACT_KEY.into(),json!({"valor":null,"definido":false,"origem":"env",
                "erro":"Não consegui ler o settings.json principal do Claude neste servidor."}));
        }
        Ok(Value::Object(result.into_map()))
    }
    pub fn apply(&self, changes:&Map<String,Value>, remove:&BTreeSet<String>)->Result<Map<String,Value>,String> {
        self.apply_checked(changes, remove).map_err(|error|error.message)
    }
    pub fn apply_checked(&self, changes:&Map<String,Value>, remove:&BTreeSet<String>)->Result<Map<String,Value>,RuntimeError> {
        self.apply_checked_inner(changes, remove, true)
    }
    pub(crate) fn apply_from_api_keys(&self, changes:&Map<String,Value>, remove:&BTreeSet<String>)->Result<Map<String,Value>,RuntimeError> {
        self.apply_checked_inner(changes, remove, false)
    }
    fn apply_checked_inner(&self, changes:&Map<String,Value>, remove:&BTreeSet<String>, strip_changed_api_key_id: bool)->Result<Map<String,Value>,RuntimeError> {
        let _guard=WRITES.lock().unwrap_or_else(|e|e.into_inner());
        let mut current=read_for_write(&self.path)?;
        let mut requested=Values::copied(changes);
        let proxy = requested.shift_remove("jev_aux_cliproxy").unwrap_or(Value::Null);
        let import_proxy = proxy == Value::Bool(true);
        codec::discard(proxy);
        if import_proxy {
            let key=crate::cliproxy_config::client_key(&self.env)
                .ok_or("jev_aux_cliproxy: o ~/.cli-proxy-api/config.yaml não tem nenhuma api-key")?;
            requested.insert("jev_aux_api_key".into(),json!(key));
        }
        let changes=&requested;
        let touches_aux=super::legacy::AUX.iter().chain(&["jev_aux_mode"]).any(|key|changes.contains_key(*key)||remove.contains(*key));
        if touches_aux&&!super::legacy::AUX.iter().any(|key|current.contains_key(*key)) {
            let legacy=self.legacy_aux(&current,true)?;
            current.extend(legacy.into_iter().filter(|(_,value)|truthy(value)));
        }
        if changes.get("jev_windows_api_key").and_then(Value::as_str).is_some_and(|s|!crate::transcript::py::strip(s).is_empty()&&!s.contains('•')) {
            return Err("jev_windows_api_key: a chave do Computer Use agora é a da página Jev".into());
        }
        for key in remove {if preferences::editable(key) && let Some(value)=current.shift_remove(key){codec::discard(value);}}
        let mut thinking=None;
        let mut idle=None;
        let mut idle_min=None;
        // `Some(None)` = tirar o limite e deixar o Claude escolher.
        let mut limit=remove.contains(AUTO_COMPACT_KEY).then_some(None);
        for (key,value) in changes.iter() {
            if key=="mostrar_pensamento" {
                thinking=Some(ValueGuard(codec::clone_value(value)));
                continue;
            }
            if key=="compactar_parada" {
                idle=Some(value.as_bool().ok_or("compactar_parada: esperado true/false")?);
                continue;
            }
            if key=="compactar_parada_min_mil" {
                let thousands=whole(value).ok_or("compactar_parada_min_mil: esperado um número inteiro")?;
                if thousands < IDLE_COMPACT_FLOOR/1000 {
                    return Err(format!("compactar_parada_min_mil: o Claude não compacta abaixo de {} mil tokens",IDLE_COMPACT_FLOOR/1000).into());
                }
                idle_min=Some(thousands.saturating_mul(1000));
                continue;
            }
            if key==AUTO_COMPACT_KEY {
                let thousands=whole(value).ok_or_else(||format!("{AUTO_COMPACT_KEY}: esperado um número inteiro"))?;
                if thousands < AUTO_COMPACT_FLOOR/1000 {
                    return Err(format!("{AUTO_COMPACT_KEY}: o Claude ignora limite abaixo de {} mil tokens",AUTO_COMPACT_FLOOR/1000).into());
                }
                limit=Some(Some(thousands.saturating_mul(1000)));
                continue;
            }
            if !preferences::editable(key) {continue;}
            let mut value=ValueGuard(codec::clone_value(value));
            if key=="transcription_providers" {
                if let Some(items)=value.as_array_mut() {
                    let old=current.get(key).and_then(Value::as_array);
                    for (index,item) in items.iter_mut().enumerate() {
                        if let Some(incoming)=item.get("api_key").and_then(Value::as_str) {
                            let previous=old.into_iter().flatten().filter(|p|p.is_object()).rev().find(|p|p.get("id")==item.get("id"));
                            if let Some(previous)=previous {
                                let secret=previous["api_key"].as_str().unwrap_or("");
                                if !secret.is_empty() && incoming.trim()==crate::engines::store::mask(secret) {
                                    let kind=item["kind"].as_str().unwrap_or("").trim();
                                    if previous["kind"].as_str()!=Some(kind) || (kind!="elevenlabs" && item["base_url"].as_str().unwrap_or("").trim()!=previous["base_url"].as_str().unwrap_or("")) {
                                        return Err(format!("transcription_providers: item {} mudou de tipo ou endpoint; digite a chave de novo",index+1).into());
                                    }
                                    item["api_key"]=json!(secret);
                                    if item.get("api_key_id").and_then(Value::as_str).is_none_or(|s| s.trim().is_empty()) {
                                        if let Some(id) = previous.get("api_key_id").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                                            item["api_key_id"] = json!(id);
                                        }
                                    }
                                } else if strip_changed_api_key_id {
                                    let kind = item["kind"].as_str().unwrap_or("").trim();
                                    let endpoint_changed = previous["kind"].as_str() != Some(kind)
                                        || (kind != "elevenlabs"
                                            && item["base_url"].as_str().unwrap_or("").trim()
                                                != previous["base_url"].as_str().unwrap_or(""));
                                    if incoming.trim() != secret || endpoint_changed {
                                        if let Some(obj) = item.as_object_mut() {
                                            obj.remove("api_key_id");
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if SECRETS.contains(&key.as_str()) {
                let effective=ValueGuard(self.effective(key,&current));
                if let Some(incoming)=value.as_str().filter(|_|!codec::contains_nonfinite(&value)) {
                    let masked=mask_value(&effective)?;
                    let incoming=crate::transcript::py::strip(incoming);
                    if truthy(&effective) && (incoming.is_empty()||incoming==masked) {continue;}
                }
            }
            if preferences::INTEGER.contains(&key.as_str()) && codec::infinite(&value) {
                return Err(RuntimeError::new("OverflowError","cannot convert float infinity to integer"));
            }
            current.insert(key.clone(),preferences::coerce(key,&value)?);
        }
        let thinking=thinking.map(|value|value.as_bool().ok_or("mostrar_pensamento: esperado true/false")).transpose()?;
        write_values(&self.path, &current)?;
        // O settings.json do Claude vem depois: falhou, a resposta diz que o resto ficou gravado.
        let rest_saved=|error:RuntimeError|format!("demais ajustes salvos; {}",error.message);
        if let Some(value)=thinking {
            self.write_thinking(value).map_err(rest_saved)?;
        }
        if idle.is_some() || idle_min.is_some() || limit.is_some() {
            self.write_compaction(idle,idle_min,limit).map_err(rest_saved)?;
        }
        let missed=limit.map(|limit|self.share_limit(limit)).unwrap_or_default().join("; ");
        if !missed.is_empty() { tracing::warn!("limite do autocompact não chegou a todas as contas: {missed}"); }
        if touches_aux||["jev_api_key","jev_endpoint","jev_model","jev_aux_mode"].iter().any(|key|changes.contains_key(*key)||remove.contains(*key)) {
            self.sync_jev_typed().map_err(|error| RuntimeError::new(
                "ValueError",
                format!("jev: salvo, mas o Computer Use não recebeu a configuração: {}", error.msg),
            ).with_cause(error.warn_cause()))?;
        }
        if !missed.is_empty() {
            return Err(format!("{AUTO_COMPACT_KEY}: limite salvo, mas não chegou a todas as contas: {missed}").into());
        }
        Ok(current.into_map())
    }
    /// Lê o valor efetivo de `shortcuts`, passa a `change` e grava o texto devolvido, tudo sob a
    /// trava de escrita: outra gravação no meio não se perde. Devolve o valor de `shortcuts` no
    /// arquivo antes da gravação, o modo do arquivo (`None` = não existia) e se a pasta existia.
    /// `Ok(Err(_))` = `change` recusou e nada foi gravado.
    pub fn update_shortcuts<E>(&self, change:impl FnOnce(&Value)->Result<String,E>)->Result<Result<(Option<Value>,Option<u32>,bool),E>,RuntimeError> {
        let _guard=WRITES.lock().unwrap_or_else(|e|e.into_inner());
        let parent_existed=self.path.parent().is_some_and(std::path::Path::exists);
        let mode=match std::fs::metadata(&self.path) {
            Ok(_)=>Some(super::files::mode(&self.path).map_err(|e|RuntimeError::io(&e,StorageOperation::Read))?),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,
            Err(e)=>return Err(RuntimeError::io(&e,StorageOperation::Read)),
        };
        let mut current=read_for_write(&self.path)?;
        let before=current.get("shortcuts").map(codec::clone_value);
        let effective=ValueGuard(self.effective("shortcuts",&current));
        let serialized=match change(&effective.0) { Ok(text)=>text, Err(refused)=>return Ok(Err(refused)) };
        current.insert("shortcuts".into(),preferences::coerce("shortcuts",&json!(serialized))?);
        write_values(&self.path,&current)?;
        Ok(Ok((before,mode,parent_existed)))
    }
    /// Desfaz a gravação de `shortcuts` de uma importação, só se a chave ainda é a que ela gravou:
    /// outro campo ou gravação posterior permanece. O arquivo volta ao modo de antes; se não existia
    /// e ficou vazio, sai (e a pasta, se esta gravação a criou).
    pub fn undo_shortcuts(&self, serialized:&str, before:Option<&Value>, mode:Option<u32>, parent_existed:bool)->Result<(),RuntimeError> {
        let _guard=WRITES.lock().unwrap_or_else(|e|e.into_inner());
        // Ilegível não dá para conferir nem restaurar: a falha vai para a mensagem do import.
        let mut current=read_for_write(&self.path)?;
        let ours=json!(serialized);
        if current.get("shortcuts")!=Some(&ours) || before==Some(&ours) { return Ok(()); }
        match before {
            Some(value)=>current.insert("shortcuts".into(),codec::clone_value(value)),
            None=>{ if let Some(value)=current.shift_remove("shortcuts"){codec::discard(value);} }
        }
        if mode.is_none() && current.is_empty() {
            std::fs::remove_file(&self.path).map_err(|e|RuntimeError::io(&e,StorageOperation::Write))?;
            CACHE.lock().unwrap_or_else(|e|e.into_inner()).remove(&self.path);
            if !parent_existed && let Some(parent)=self.path.parent() { let _=std::fs::remove_dir(parent); }
            return Ok(());
        }
        write_values(&self.path,&current)?;
        if let Some(mode)=mode {
            super::files::chmod(&self.path,mode).map_err(|e|RuntimeError::io(&e,StorageOperation::Write))?;
        }
        Ok(())
    }
    fn write_thinking(&self,value:bool)->Result<(),RuntimeError> {
        let mut data=self.thinking().ok_or("mostrar_pensamento: settings.json ilegível — não mexi nele")?;
        if data.get("showThinkingSummaries").is_some_and(|v|truthy(v)==value) {return Ok(());}
        data.insert("showThinkingSummaries".into(),json!(value));
        self.write_claude_settings(data,"mostrar_pensamento")
    }
    /// O ajuste é o do próprio Claude Code: o Hangar só o escreve e o segue ao compactar a sessão sem terminal.
    fn write_compaction(&self,enabled:Option<bool>,min_tokens:Option<u64>,limit:Option<Option<u64>>)->Result<(),RuntimeError> {
        let mut data=self.thinking().ok_or("compactação: settings.json ilegível — não mexi nele")?;
        if let Some(enabled)=enabled { data.insert("idleCompaction".into(),json!(enabled)); }
        if let Some(min)=min_tokens { set_claude_env(&mut data,IDLE_COMPACT_MIN_ENV,(min!=IDLE_COMPACT_DEFAULT).then_some(min))?; }
        if let Some(limit)=limit { set_claude_env(&mut data,AUTO_COMPACT_ENV,limit)?; }
        self.write_claude_settings(data,"compactação")
    }
    fn write_claude_settings(&self,data:Values,field:&str)->Result<(),RuntimeError> {
        write_settings_at(&self.env.home.join(".claude/settings.json"),data,field)
    }
    /// Leva o limite às contas sem esperar a próxima sessão de cada uma. As criadas pelo Hangar recebem o settings.json
    /// principal, como na abertura; as outras (`CP_CLAUDE_CONFIG_DIRS` e as antigas sem marcador) não o espelham e recebem
    /// só o limite. Devolve as que ficaram sem ele, com o motivo.
    fn share_limit(&self,limit:Option<u64>)->Vec<String> {
        let mut missed=claude_config::mirror_to_accounts(&self.env.home,Wait::within(MIRROR_LIMIT));
        let catalog=AccountService::new(self.env.clone()).claude_catalog().unwrap_or_else(|error|{ missed.push(error.message); Value::Null });
        let resolved=|path:PathBuf|std::fs::canonicalize(&path).unwrap_or(path);
        let (home,main)=(resolved(self.env.home.clone()),resolved(self.env.home.join(".claude/settings.json")));
        let dirs:BTreeSet<PathBuf>=catalog.as_array().into_iter().flatten().filter_map(|row|row["path"].as_str().map(PathBuf::from))
            .chain([self.env.claude_base.clone()]).map(resolved).collect();
        for dir in dirs {
            let path=resolved(dir.join("settings.json"));
            let mirrored=dir.parent()==Some(home.as_path())&&claude_config::is_account(&dir);
            if mirrored||path==main||!dir.is_dir() {continue;}
            if let Err(error)=set_limit_at(&path,limit) { missed.push(format!("{}: {}",dir.display(),error.message)); }
        }
        missed
    }
}

fn write_settings_at(path:&std::path::Path,data:Values,field:&str)->Result<(),RuntimeError> {
    let document=ValueGuard(Value::Object(data.into_map()));
    let text=codec::dumps_indented_utf8(&document,2).map_err(|_|RuntimeError::new(
        "UnicodeEncodeError","settings.json contém surrogate Unicode isolado; arquivo preservado"))?;
    let mode=super::files::mode(path).unwrap_or(0o600);
    super::files::write_file(path,&super::bundle::Blob {
        data:format!("{text}\n").into_bytes(),mode,
    }).map_err(|e|RuntimeError::from(format!("{field}: {e}")))
}

fn set_limit_at(path:&std::path::Path,limit:Option<u64>)->Result<(),RuntimeError> {
    let mut data=claude_settings_at(path).map(Values).ok_or("settings.json ilegível — não mexi nele")?;
    let before=data.get("env").cloned();
    set_claude_env(&mut data,AUTO_COMPACT_ENV,limit)?;
    if data.get("env")==before.as_ref() {return Ok(());}
    write_settings_at(path,data,"settings.json")
}

/// Põe ou tira a variável do `env` do settings.json. O `env` que esvazia continua no arquivo: o espelho das contas só
/// leva chave presente, e sem ela a cópia guardaria o valor tirado.
fn set_claude_env(settings:&mut Map<String,Value>,key:&str,value:Option<u64>)->Result<(),RuntimeError> {
    if value.is_none() && !settings.contains_key("env") {return Ok(());}
    let env=settings.entry("env").or_insert_with(||json!({}));
    let env=env.as_object_mut().ok_or("compactação: o `env` do settings.json não é um objeto — não mexi nele")?;
    match value {
        Some(tokens)=>{ env.insert(key.into(),json!(tokens.to_string())); }
        None=>{ env.shift_remove(key); }
    }
    Ok(())
}

/// Inteiro que pode vir como texto, como os campos numéricos dos apps e as variáveis do `env` mandam.
fn whole(value:&Value)->Option<u64> { value.as_u64().or_else(||value.as_str().and_then(|s|s.trim().parse().ok())) }

const AUTO_COMPACT_ENV:&str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
/// O Salvar do app espera a resposta por poucos segundos: conta presa vira aviso antes disso.
const MIRROR_LIMIT:std::time::Duration = std::time::Duration::from_secs(5);

pub const IDLE_COMPACT_MIN_ENV:&str = "CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS";
/// Mínimo e piso do próprio Claude Code para a compactação da sessão parada.
pub const IDLE_COMPACT_DEFAULT:u64 = 200_000;
pub const IDLE_COMPACT_FLOOR:u64 = 100_000;

pub fn idle_compact_min_tokens(settings:&Map<String,Value>) -> u64 {
    settings.get("env").and_then(|env|env.get(IDLE_COMPACT_MIN_ENV))
        .and_then(whole)
        .unwrap_or(IDLE_COMPACT_DEFAULT).max(IDLE_COMPACT_FLOOR)
}

/// Mínimo de tokens para compactar a sessão parada; `None` = o Claude não compactaria (desligado ou sem autocompact).
pub fn idle_compaction(settings:&Map<String,Value>) -> Option<u64> {
    if setting_off(settings,"idleCompaction") || auto_compact_off(settings) { return None; }
    Some(idle_compact_min_tokens(settings))
}

fn setting_off(settings:&Map<String,Value>,key:&str) -> bool { settings.get(key).is_some_and(|v|!truthy(v)) }

fn auto_compact_off(settings:&Map<String,Value>) -> bool {
    setting_off(settings,"autoCompactEnabled") || setting_off(settings,"autoCompact")
        || env_on(settings,"DISABLE_AUTO_COMPACT") || env_on(settings,"DISABLE_COMPACT")
}

/// Tokens em que o Claude compacta sozinho, só com o limite configurado: sem ele o ponto depende do modelo e da conta.
pub fn auto_compact_at(settings:&Map<String,Value>,model:Option<&str>,window:u64) -> Option<u64> {
    if auto_compact_off(settings) { return None; }
    Some(compact_point(auto_compact_window(settings,base_model(model))?,Some(window)))
}

/// Autocompact ligado e sem limite escolhido: quem decide o ponto é o Claude.
pub fn claude_picks_compaction(settings:&Map<String,Value>,model:Option<&str>) -> bool {
    !auto_compact_off(settings) && !compact_pct_set(settings) && auto_compact_window(settings,base_model(model)).is_none()
}

fn base_model(model:Option<&str>) -> Option<&str> { model.map(|m|m.strip_suffix("[1m]").unwrap_or(m)) }

fn compact_pct_set(settings:&Map<String,Value>) -> bool {
    settings.get("env").and_then(|env|env.get("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE")).is_some_and(|v|v.as_str().is_none_or(|s|!s.trim().is_empty()))
}

/// Limite do autocompact configurado, em tokens, na precedência do Claude: a variável, o do modelo e o geral. `None`
/// também com `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`, que desloca o ponto dentro do limite.
fn auto_compact_window(settings:&Map<String,Value>,model:Option<&str>) -> Option<u64> {
    if compact_pct_set(settings) { return None; }
    if let Some(limit)=settings.get("env").and_then(|env|env.get(AUTO_COMPACT_ENV)).and_then(compact_window_tokens) { return Some(limit); }
    // "auto" no modelo é a janela ajustada pelo Claude, que ele não publica: não cai no geral.
    let of_model=model.and_then(|m|settings.get("modelSettings")?.get(m)?.get("autoCompactWindow"));
    of_model.or_else(||settings.get("autoCompactWindow")).and_then(compact_window_tokens)
}

/// Número, texto numérico ou com sufixo `k`/`M`; abaixo do mínimo dele o Claude ignora.
fn compact_window_tokens(value:&Value) -> Option<u64> {
    let tokens=match value {
        Value::String(text)=>{
            let text=text.trim().to_ascii_lowercase();
            let (digits,unit)=match text.as_bytes().last()? { b'k'=>(&text[..text.len()-1],1_000), b'm'=>(&text[..text.len()-1],1_000_000), _=>(text.as_str(),1) };
            digits.parse::<u64>().ok()?.checked_mul(unit)?
        }
        other=>other.as_u64()?,
    };
    (tokens>=AUTO_COMPACT_FLOOR).then_some(tokens)
}

/// Como o Claude lê uma variável booleana: só 1/true/yes/on liga; "0" e "false" não ligam.
pub fn env_value_on(value:&Value) -> bool {
    match value {
        Value::String(s)=>["1","true","yes","on"].contains(&s.trim().to_ascii_lowercase().as_str()),
        other=>other.as_u64()==Some(1) || other.as_bool()==Some(true),
    }
}

/// A variável ligada no `env` do settings.json, lida como o Claude a lê.
pub fn env_on(settings:&Map<String,Value>, key:&str) -> bool {
    settings.get("env").and_then(|env|env.get(key)).is_some_and(env_value_on)
}

/// O `settings.json` principal, de onde o espelho das contas copia: ilegível = `None`.
pub fn main_claude_settings(home:&std::path::Path) -> Option<Map<String,Value>> {
    claude_settings_at(&home.join(".claude/settings.json"))
}
fn claude_settings_at(path:&std::path::Path) -> Option<Map<String,Value>> {
    match std::fs::read_to_string(path) {
        Ok(raw) if crate::transcript::py::strip(&raw).is_empty()=>Some(Map::new()),
        Ok(raw)=>Values::read(crate::transcript::py::strip(&raw).as_bytes()).map(Values::into_map),
        Err(error) if error.kind()==std::io::ErrorKind::NotFound=>Some(Map::new()),
        Err(_)=>None,
    }
}
fn read_at(path: &std::path::Path) -> Map<String, Value> {
    let read = || -> Option<Map<String,Value>> {
        let version = path.metadata().ok().and_then(|metadata|metadata.modified().ok().map(|modified|(modified,metadata.len())));
        if let Some(version) = version {
            if let Some((modified,size,data)) = CACHE.lock().unwrap_or_else(|e|e.into_inner()).get(path) {
                if (*modified,*size) == version {return Some(data.clone().into_map());}
            }
        }
        // A troca no Windows pode esconder o caminho antes mesmo de obter metadata.
        let raw = crate::runtime::queue::read_replaced(path).ok()?;
        let value = codec::loads(std::str::from_utf8(&raw).ok()?)?;
        let data = match value {Value::Object(data)=>Values(data),other=>{codec::discard(other);Values(Map::new())}};
        if let Some(version) = version {
            CACHE.lock().unwrap_or_else(|e|e.into_inner()).insert(path.to_owned(),(version.0,version.1,data.clone()));
        }
        Some(data.into_map())
    };
    read().unwrap_or_default()
}
fn read_for_write(path: &std::path::Path) -> Result<Values, RuntimeError> {
    match crate::runtime::queue::read_replaced(path) {
        Ok(raw) => Values::read(&raw).ok_or_else(|| RuntimeError::new("ValueError", "runtime-config.json ilegível; arquivo preservado")
            .storage(StorageOperation::Read)
            .with_cause(hangar_core::warn_cause::WarnCause::new("json_invalid"))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Values(Map::new())),
        Err(error) => Err(RuntimeError::io(&error, StorageOperation::Read)),
    }
}
fn write_values(path: &std::path::Path, current: &Values) -> Result<(), RuntimeError> {
    let document = ValueGuard(Value::Object(current.clone().into_map()));
    let encoded = codec::dumps_indented_utf8(&document, 2).map_err(|_| RuntimeError::new(
        "UnicodeEncodeError", "runtime-config.json contém surrogate Unicode isolado; arquivo preservado"
    ).storage(StorageOperation::Write))?;
    super::files::write_file(path, &super::bundle::Blob { data: encoded.into_bytes(), mode: 0o600 })
        .map_err(|error| RuntimeError {
            kind: "OSError",
            message: error.to_string(),
            os_error: error.os_error,
            operation: Some(StorageOperation::Write),
            cause: Some(error.os_error.map_or_else(
                || hangar_core::warn_cause::WarnCause::new("io_error"),
                |raw| hangar_core::warn_cause::WarnCause::from_io_kind(std::io::Error::from_raw_os_error(raw).kind()),
            )),
        })?;
    CACHE.lock().unwrap_or_else(|e|e.into_inner()).remove(path);
    Ok(())
}
pub(crate) fn set_sync(path: &std::path::Path, enabled: bool) -> Result<(), RuntimeError> {
    let _guard = WRITES.lock().unwrap_or_else(|e|e.into_inner());
    let mut current = read_for_write(path)?;
    current.insert("sync".into(), json!(enabled));
    write_values(path, &current)
}
pub(crate) fn sync_enabled(path: &std::path::Path, fallback: bool) -> bool {
    Values(read_at(path)).get("sync").map_or(fallback, truthy)
}
fn mask_value(value:&Value)->Result<String,RuntimeError> {
    if !truthy(value) {return Ok(String::new());}
    match value {
        Value::String(text) if !codec::contains_nonfinite(value)=>Ok(crate::engines::store::mask(text)),
        Value::Array(values) if values.len()<=8=>Ok("•".repeat(values.len())),
        Value::Object(values) if values.len()<=8=>Ok("•".repeat(values.len())),
        Value::Array(values)=>{
            let first=ValueGuard(Value::Array(values[..4].iter().map(codec::clone_value).collect()));
            let last=ValueGuard(Value::Array(values[values.len()-4..].iter().map(codec::clone_value).collect()));
            Ok(format!("{}••••••••{}",codec::python_string(&first),codec::python_string(&last)))
        },
        Value::Object(_)=>Err(RuntimeError::new("KeyError","slice(None, 4, None)")),
        _=>{
            let kind=match value {
                Value::Bool(_)=>"bool",
                Value::Number(number) if !number.is_f64()=>"int",
                _=>"float",
            };
            Err(RuntimeError::new("TypeError",format!("object of type '{kind}' has no len()")))
        }
    }
}

#[cfg(test)]
mod idle_compaction_tests {
    use super::*;

    fn settings(value:Value) -> Map<String,Value> { value.as_object().unwrap().clone() }

    #[test]
    fn follows_the_claude_setting_and_floor() {
        assert_eq!(idle_compaction(&settings(json!({}))),Some(IDLE_COMPACT_DEFAULT));
        assert_eq!(idle_compaction(&settings(json!({"idleCompaction":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"autoCompact":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"autoCompactEnabled":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"env":{"DISABLE_AUTO_COMPACT":"1"}}))),None);
        assert_eq!(idle_compaction(&settings(json!({"env":{"DISABLE_AUTO_COMPACT":"0","DISABLE_COMPACT":"false"}}))),Some(IDLE_COMPACT_DEFAULT));
        assert_eq!(idle_compaction(&settings(json!({"env":{"CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS":"150000"}}))),Some(150_000));
        assert_eq!(idle_compaction(&settings(json!({"env":{"CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS":"5000"}}))),Some(IDLE_COMPACT_FLOOR));
    }

    #[test]
    fn the_limit_is_written_read_back_and_removed_in_every_account() {
        let tmp=tempfile::tempdir().unwrap();
        let home=tmp.path();
        for (path,text) in [(".claude/settings.json",r#"{"model":"opus"}"#),(".claude-a/.hangar-conta",""),(".claude-a/settings.json","{}"),("fora/settings.json",r#"{"tema":"escuro"}"#)] {
            std::fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            std::fs::write(home.join(path),text).unwrap();
        }
        let path=home.to_string_lossy().into_owned();
        let config=RuntimeConfig::new(AccountEnvironment::from_pairs([("HOME",path.clone()),("USERPROFILE",path),
            ("CP_CLAUDE_CONFIG_DIRS",format!("fora:{}",home.join("fora").display()))])).unwrap();
        let saved=|dir:&str|->Value { serde_json::from_str(&std::fs::read_to_string(home.join(dir).join("settings.json")).unwrap()).unwrap() };
        let shown=||config.state().unwrap()[AUTO_COMPACT_KEY]["valor"].clone();
        assert_eq!(shown(),Value::Null);
        config.apply_checked(&settings(json!({AUTO_COMPACT_KEY:600})),&BTreeSet::new()).unwrap();
        assert_eq!(shown(),json!(600));
        for dir in [".claude",".claude-a","fora"] { assert_eq!(saved(dir)["env"][AUTO_COMPACT_ENV],"600000","{dir}"); }
        assert_eq!(saved("fora")["model"],Value::Null,"a conta que não espelha o principal recebe só o limite");
        assert!(config.apply_checked(&settings(json!({AUTO_COMPACT_KEY:50})),&BTreeSet::new()).is_err());
        assert_eq!(shown(),json!(600));
        config.apply_checked(&Map::new(),&BTreeSet::from([AUTO_COMPACT_KEY.to_owned()])).unwrap();
        assert_eq!(shown(),Value::Null);
        for dir in [".claude",".claude-a","fora"] { assert_eq!(saved(dir)["env"],json!({}),"{dir}"); }
        std::fs::write(home.join(".claude/settings.json"),"{").unwrap();
        assert!(config.state().unwrap()[AUTO_COMPACT_KEY]["erro"].is_string());
    }

    #[test]
    fn auto_compact_window_follows_the_claude_precedence() {
        let window=|value:Value|auto_compact_window(&settings(value),Some("claude-opus-5-5"));
        assert_eq!(window(json!({})),None);
        assert_eq!(window(json!({"autoCompactWindow":500000})),Some(500_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":700000}}})),Some(700_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-sonnet-5-5":{"autoCompactWindow":700000}}})),Some(500_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":"auto"}}})),None);
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550000"},"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":1000000}}})),Some(550_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550k"}})),Some(550_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"5000"},"autoCompactWindow":500000})),Some(500_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550000","CLAUDE_AUTOCOMPACT_PCT_OVERRIDE":"80"}})),None);
    }
}
