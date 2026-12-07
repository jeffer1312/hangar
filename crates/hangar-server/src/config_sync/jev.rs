//! Publicação do Jev nos registros ativos e guardados do Computer Use. A escrita é a do escritor único
//! da entrada (`hangar_computer_control_setup`); aqui ficam o env do Jev e as contas.
use super::{
    legacy::{AUX, text},
    runtime::RuntimeConfig,
};
use crate::orchestration::truthy;
use hangar_core::llm_url::base_url;
use hangar_computer_control_setup as setup;
use serde_json::{Map, Value, json};
use std::path::Path;
const LLM: [&str; 4] = ["LLM_PROXY_URL", "LLM_MODEL", "LLM_EFFORT", "LLM_PROXY_KEY"];

pub(super) fn env_of(entry: &Map<String, Value>, path: &Path) -> Result<Map<String, Value>, String> {
    match entry.get("env").filter(|v| truthy(v)) {
        None => Ok(Map::new()),
        Some(Value::Object(env)) => Ok(env.clone()),
        _ => Err(format!("env em {} não é um objeto JSON", path.display())),
    }
}
pub(super) fn write_typed(
    path: &Path,
    data: Map<String, Value>,
    private: bool,
    expected: Option<&[u8]>,
    link: Option<&Path>,
) -> Result<(), setup::Error> {
    setup::write_json(path, data, private, expected, link)
}
impl RuntimeConfig {
    /// O env do Jev que vai ao MCP do Computer Use: o auxiliar pelo proxy do servidor, que soma os tokens.
    pub(crate) fn jev_env(&self) -> Map<String, Value> {
        self.jev_vars(true)
    }

    /// O mesmo env com o auxiliar como está gravado (endereço e chave do provedor): só para a página do
    /// Computer Use mostrar, nunca para gravar no MCP.
    pub(crate) fn jev_shown(&self) -> Map<String, Value> {
        self.jev_vars(false)
    }

    fn jev_vars(&self, proxied: bool) -> Map<String, Value> {
        let mut output = Map::new();
        let key = self
            .get("jev_api_key")
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned();
        if !key.is_empty() {
            let endpoint = self.get("jev_endpoint");
            let model = self.get("jev_model");
            let (endpoint, model) =
                crate::voice::jev::destination(&key, endpoint.as_str(), model.as_str());
            output.insert("TYPESAFE_API_KEY".into(), json!(key));
            output.insert(
                "JEV_ENDPOINT".into(),
                json!(endpoint.unwrap_or_else(|| "https://api.typesafe.ai/v1/systemone".into())),
            );
            output.insert(
                "JEV_MODEL".into(),
                json!(model.unwrap_or_else(|| "jev-latest".into())),
            );
        }
        // Ajuda pela sessão, ou sem como chegar ao proxy: sem `LLM_*`, o Computer Use não manda a tela a
        // nenhum modelo e devolve a dúvida. Com o proxy, endereço e senha são dele: a chave fica no servidor.
        if crate::jev_aux::session_helps(|key| self.get(key)) {
            return output;
        }
        let saved = |key: &str| self.get(key).as_str().unwrap_or("").trim().to_owned();
        let (url, key) = if proxied {
            let Some(proxy) = hangar_jev_aux_usage::ProxyAccess::from_env(|key| self.env.base.get(key).cloned()) else { return output };
            (proxy.chat_completions_url(), proxy.token)
        } else {
            let base = saved(AUX[0]);
            let url = if base.is_empty() {
                base
            } else {
                let base = base_url(&base);
                let split = base.find(['?', '#']).unwrap_or(base.len());
                format!("{}/chat/completions{}", &base[..split], &base[split..])
            };
            (url, saved(AUX[1]))
        };
        for (target, value) in LLM.into_iter().zip([url, saved(AUX[2]), saved(AUX[3]), key]) {
            if !value.is_empty() {
                output.insert(target.into(), json!(value));
            }
        }
        output
    }
    /// O auxiliar como o `jev_aux()` do Python: os `jev_aux_*` aparados.
    pub(crate) fn jev_aux(&self) -> setup::Aux {
        let value = |key: &str| text(Some(&self.get(key)));
        setup::Aux {
            base_url: value(AUX[0]),
            api_key: value(AUX[1]),
            model: value(AUX[2]),
            effort: value(AUX[3]),
        }
    }
    /// `~/.claude.json` e o de cada outra conta Claude.
    pub(super) fn computer_use_paths(&self) -> Result<setup::Paths, String> {
        crate::computer_control::account_paths(&crate::accounts::AccountService::new(self.env.clone()))
    }
    pub fn sync_jev_typed(&self) -> Result<(), setup::Error> {
        let paths = self.computer_use_paths()
            .map_err(|e| setup::Error::io_caused(hangar_core::warn_cause::WarnCause::new("accounts_unavailable"), e))?;
        setup::sync_jev(&paths, &self.jev_env())
    }
    pub fn sync_jev(&self) -> Result<(), String> {
        self.sync_jev_typed().map_err(|e| e.msg)
    }
}
