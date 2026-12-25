//! O auxiliar do Jev no ambiente de uma sessão, sem o estado do servidor.
use serde_json::Value;

/// `session` dispensa o auxiliar por API; sem escolha, ele vale quando há endereço ou chave gravados
/// (pela mesma regra de `saved`; só a chave basta ao Computer Use, que cai no CLIProxy padrão),
/// senão a dúvida volta para a sessão.
pub fn session_helps(get: impl Fn(&str) -> Value) -> bool {
    let text = |key: &str| get(key).as_str().map(str::trim).unwrap_or_default().to_owned();
    match text("jev_aux_mode").as_str() {
        "session" => true,
        "api" => false,
        _ => {
            let aux = ["jev_aux_base_url", "jev_aux_api_key", "jev_aux_modelo", "jev_aux_esforco"].iter().any(|k| !get(k).is_null());
            let (url, key) = if aux { ("jev_aux_base_url", "jev_aux_api_key") } else { ("jev_texto_base_url", "jev_texto_api_key") };
            text(url).is_empty() && text(key).is_empty()
        }
    }
}

pub const AUX_FIELDS: [&str; 4] = ["jev_aux_base_url", "jev_aux_api_key", "jev_aux_modelo", "jev_aux_esforco"];

/// O auxiliar no ambiente de uma sessão: endereço e senha do proxy, com o modelo e o esforço gravados.
/// Ajuda pela sessão, ou sem como chegar ao proxy, leva só o marcador de que a dúvida volta à sessão.
pub fn session_env(runtime: &Value, proxy: Option<&hangar_jev_aux_usage::ProxyAccess>) -> Vec<(String, String)> {
    let Some(proxy) = proxy.filter(|_| !session_helps(|key| runtime[key].clone())) else {
        return vec![("JEV_AUX_MODE".into(), "session".into())];
    };
    let text = |field: &str| runtime[field].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let (model, effort) = if AUX_FIELDS.iter().any(|f| runtime.get(*f).is_some()) {
        (text("jev_aux_modelo"), text("jev_aux_esforco"))
    } else {
        (text("jev_texto_modelo"), None)
    };
    let mut out = vec![("JEV_AUX_BASE_URL".into(), proxy.base_url.clone()), ("JEV_AUX_API_KEY".into(), proxy.token.clone())];
    out.extend(model.map(|model| ("JEV_AUX_MODELO".into(), model)));
    out.extend(effort.map(|effort| ("JEV_AUX_ESFORCO".into(), effort)));
    out
}
