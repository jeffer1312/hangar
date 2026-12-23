//! O que o Hangar entrega ao OpenCode: o ambiente do serviço, o de cada sessão e a conversa a criar.
use super::opencode_link::Setup;
use super::protocol::RuntimeError;
use crate::accounts::environment::AccountEnvironment;
use crate::session_open::terminal::NOT_INHERITED;
use hangar_core::terminal_process::PRIVATE_ENV_KEYS;
use hangar_opencode::{client::valid_id,modes,service::Launch};
use serde_json::{Value,json};
use std::collections::BTreeMap;

/// Id próprio: a conversa já nasce com o espelho e o arquivo da sessão apontando para ela.
pub fn new_conversation() -> String { format!("ses_{}",crate::mods::state::random_hex(16)) }

pub use hangar_opencode::mirror::file as mirror_path;

/// Ambiente do servidor sem pane, sem sessão e sem a autoridade dele: o serviço é de todas, vive mais que qualquer uma
/// e o repassa às ferramentas.
fn clean(base:&AccountEnvironment) -> BTreeMap<String,String> {
    let mut env = base.base.clone();
    for var in ["TMUX","TMUX_PANE","CP_SESSION_NAME","CP_SESSION_KEY"].iter().chain(&NOT_INHERITED).chain(&PRIVATE_ENV_KEYS) { env.remove(*var); }
    env
}

pub fn service(base:&AccountEnvironment) -> Launch {
    #[cfg(unix)] let prefix = super::process::scope_prefix().to_vec();
    #[cfg(not(unix))] let prefix = Vec::new();
    Launch { env:clean(base),home:base.home.clone(),prefix,log:base.home.join(".hangar/logs/opencode-service.log") }
}

/// Ambiente das ferramentas e do terminal da sessão.
pub fn session_env(base:&AccountEnvironment,meta:&Value) -> Result<BTreeMap<String,String>,RuntimeError> {
    let mut env = clean(base);
    for (var,name) in [("CP_SESSION_NAME","name"),("CP_SESSION_KEY","key")] { env.insert(var.into(),field(meta,name)?.into()); }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key|base.base.get(key).cloned());
    env.extend(super::codex_launch::jev_env(meta["jev"].as_bool() == Some(true),&super::codex_launch::runtime_config(base),proxy.as_ref()));
    Ok(env)
}

fn field<'a>(meta:&'a Value,name:&str) -> Result<&'a str,RuntimeError> {
    meta[name].as_str().filter(|value|!value.is_empty()).ok_or_else(||RuntimeError::new("launch_meta",&format!("sidecar sem `{name}`")))
}

/// Modo gravado: ausente deixa as regras do próprio OpenCode; nome desconhecido recusa, para nunca abrir com outra regra.
pub fn stored_mode(meta:&Value) -> Result<Option<&str>,RuntimeError> {
    let mode = meta["permission_mode"].as_str().map(str::trim).filter(|mode|!mode.is_empty());
    if meta["permission_mode"].is_null() || (mode.is_some() && modes::rules(mode).is_some()) { return Ok(mode); }
    Err(RuntimeError::new("launch_permission_mode",&format!("modo de permissão desconhecido no sidecar: {}; a sessão não foi aberta",meta["permission_mode"])))
}

/// `provedor/modelo` como a API o recebe; o id do modelo pode ter barra.
pub fn model_ref(model:&str,effort:Option<&str>) -> Option<Value> {
    let (provider,id) = model.split_once('/').filter(|(provider,id)|!provider.is_empty() && !id.is_empty())?;
    let mut out = json!({"providerID":provider,"id":id});
    if let Some(effort) = effort.filter(|effort|!effort.is_empty()) { out["variant"] = json!(effort); }
    Some(out)
}

pub fn setup(base:&AccountEnvironment,meta:&Value,start:bool) -> Result<Setup,RuntimeError> {
    let conversation = field(meta,"conversation_id")?;
    if !valid_id("ses_",conversation) { return Err(RuntimeError::new("launch_meta","conversa do OpenCode fora do formato no sidecar")); }
    let cwd = field(meta,"cwd")?;
    let rules = modes::rules(stored_mode(meta)?).ok_or_else(||RuntimeError::new("launch_permission_mode","modo de permissão desconhecido"))?;
    let mut create = json!({"id":conversation,"agent":rules.agent,"location":{"directory":cwd},"permissions":rules.permissions});
    if let Some(model) = meta["model"].as_str().and_then(|model|model_ref(model,meta["effort"].as_str())) { create["model"] = model; }
    Ok(Setup { conversation:conversation.into(),cwd:cwd.into(),mirror:mirror_path(&base.home,conversation),create,environment:session_env(base,meta)?,start })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn base() -> AccountEnvironment {
        AccountEnvironment::from_pairs([("HOME","/h"),("PATH","/bin"),("TMUX","/tmp/t,1,0"),("CP_SESSION_KEY","de-outra"),("HANGAR_CANO_KEY","de-outra"),
            ("CP_AUTH_TOKEN","do-servidor"),("HANGAR_INTERNAL_SECRET","do-servidor")])
    }

    #[test]
    fn the_shared_service_never_carries_a_session_and_each_session_carries_its_own() {
        let service = clean(&base());
        for gone in ["TMUX","CP_SESSION_KEY","HANGAR_CANO_KEY"] { assert!(!service.contains_key(gone),"{gone} herdado"); }
        let env = session_env(&base(),&json!({"name":"oc","key":"k1"})).unwrap();
        assert_eq!((env["CP_SESSION_NAME"].as_str(),env["CP_SESSION_KEY"].as_str(),env["PATH"].as_str()),("oc","k1","/bin"));
        for gone in ["HANGAR_CANO_KEY","CP_AUTH_TOKEN","HANGAR_INTERNAL_SECRET"] { assert!(!env.contains_key(gone) && !service.contains_key(gone),"{gone} herdado"); }
    }

    #[test]
    fn a_new_conversation_is_created_with_the_chosen_model_and_rules() {
        let meta = json!({"name":"oc","key":"k1","cwd":"/w","conversation_id":"ses_a1","model":"openrouter/vendor/x","effort":"high","permission_mode":"plan"});
        let setup = setup(&base(),&meta,true).unwrap();
        assert_eq!(setup.create["model"],json!({"providerID":"openrouter","id":"vendor/x","variant":"high"}));
        assert_eq!((setup.create["agent"].as_str(),setup.create["location"]["directory"].as_str()),(Some("plan"),Some("/w")));
        assert_eq!(setup.mirror,Path::new("/h").join(".hangar/opencode-transcripts").join("ses_a1.jsonl"));
    }

    #[test]
    fn an_unknown_mode_or_a_conversation_out_of_shape_does_not_open() {
        let meta = |mode:Value,id:&str|json!({"name":"oc","key":"k1","cwd":"/w","conversation_id":id,"permission_mode":mode});
        assert!(setup(&base(),&meta(json!("auto"),"ses_a1"),true).is_err());
        assert!(setup(&base(),&meta(json!(3),"ses_a1"),true).is_err());
        assert!(setup(&base(),&meta(Value::Null,"../x"),true).is_err());
        assert_eq!(setup(&base(),&meta(Value::Null,"ses_a1"),true).unwrap().create["permissions"],json!([]));
    }
}
