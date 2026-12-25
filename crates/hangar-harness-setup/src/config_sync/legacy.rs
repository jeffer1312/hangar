//! Escolha indivisível do modelo auxiliar anterior à configuração compartilhada.
use super::runtime::RuntimeConfig;
use hangar_core::pycompat::truthy;
use hangar_core::llm_url::base_url;
use hangar_core::warn_cause::WarnCause;
use serde_json::{Map, Value, json};
use std::path::Path;

pub const AUX: [&str;4] = ["jev_aux_base_url","jev_aux_api_key","jev_aux_modelo","jev_aux_esforco"];

pub fn read_object(path:&Path)->Result<Map<String,Value>,String> {
    read_object_typed(path).map_err(|(_, msg)| msg)
}

pub(super) fn read_object_typed(path:&Path)->Result<Map<String,Value>,(WarnCause, String)> {
    let raw=match std::fs::read(path) {
        Ok(raw)=>raw,
        Err(error) if error.kind()==std::io::ErrorKind::NotFound=>return Ok(Map::new()),
        Err(error)=>return Err((WarnCause::from_io_kind(error.kind()), format!("não consegui ler {}: {}",path.display(),error))),
    };
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Err((WarnCause::new("empty_file"), format!("não consegui ler {}: JSON ou encoding inválido",path.display())));
    }
    let value:Value=serde_json::from_slice(&raw)
        .map_err(|_|(WarnCause::new("json_invalid"), format!("não consegui ler {}: JSON ou encoding inválido",path.display())))?;
    value.as_object().cloned().ok_or_else(||(WarnCause::new("json_invalid"), format!("{} não é um objeto JSON",path.display())))
}

pub(super) fn text(value:Option<&Value>)->String {
    match value.filter(|v|truthy(v)) {
        Some(Value::String(value))=>value.trim().into(),
        Some(value)=>hangar_core::orq_codec::codec::python_string(value).trim().into(),
        None=>String::new(),
    }
}

fn values(url:String,key:String,model:String,effort:String)->Map<String,Value> {
    AUX.into_iter().zip([base_url(&url),key,model,effort]).map(|(k,v)|(k.into(),json!(v))).collect()
}

impl RuntimeConfig {
    pub fn legacy_aux(&self,current:&Map<String,Value>,strict:bool)->Result<Map<String,Value>,String> {
        self.legacy_aux_typed(current, strict).map_err(|(_, msg)| msg)
    }

    pub(super) fn legacy_aux_typed(&self,current:&Map<String,Value>,strict:bool)->Result<Map<String,Value>,(WarnCause, String)> {
        let url=text(current.get("jev_texto_base_url"));
        let browser=if url.is_empty(){Map::new()}else{values(url,text(current.get("jev_texto_api_key")),text(current.get("jev_texto_modelo")),String::new())};
        // O leitor do Computer Use aceita o surrogate solto que o Claude Code grava no `.claude.json`.
        let paths=hangar_computer_control_setup::Paths::new(self.env.home.clone(),Vec::new());
        let known=hangar_computer_control_setup::known_entry(&paths).map(Option::unwrap_or_default);
        let known=match known {
            Ok(entry)=>entry,
            Err(error) if strict=>return Err((error.warn_cause(), format!("jev_aux: não consegui ler o modelo antigo do Computer Use ({}); tente de novo", error.msg))),
            Err(error)=>{tracing::warn!(error = %error.msg,"Modelo auxiliar antigo ilegível");Map::new()},
        };
        let env=known.get("env").and_then(Value::as_object);
        let get=|key|text(env.and_then(|env|env.get(key)));
        let url=get("LLM_PROXY_URL");
        // O proxy do servidor não é um auxiliar antigo: tomá-lo como tal faria o proxy chamar a si mesmo.
        let computer=if url.is_empty()||hangar_jev_aux_usage::is_proxy_url(&url){Map::new()}else{values(url,get("LLM_PROXY_KEY"),get("LLM_MODEL"),get("LLM_EFFORT"))};
        if browser.is_empty(){return Ok(computer);}
        if computer.is_empty(){return Ok(browser);}
        let same=browser[AUX[0]]==computer[AUX[0]]&&browser[AUX[2]]==computer[AUX[2]]&&(!truthy(&browser[AUX[1]])||!truthy(&computer[AUX[1]])||browser[AUX[1]]==computer[AUX[1]]);
        if same {return Ok(AUX.into_iter().map(|key|(key.into(),if truthy(&browser[key]){browser[key].clone()}else{computer[key].clone()})).collect());}
        let score=|entry:&Map<String,Value>|entry.values().filter(|v|truthy(v)).count();
        tracing::warn!("Modelos auxiliares antigos diferentes; selecionada a origem mais completa");
        Ok(if score(&browser)>=score(&computer){browser}else{computer})
    }
}
