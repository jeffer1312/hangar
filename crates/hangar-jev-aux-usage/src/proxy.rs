//! Como a sessão e o Computer Use chegam ao proxy: o endereço do servidor desta máquina e uma senha
//! interna, derivada do token do servidor. A chave do provedor fica só no servidor.

use subtle::ConstantTimeEq;

/// O caminho que o proxy atende; quem chama acrescenta `/chat/completions` à base.
pub const ROUTE: &str = "/api/jev/aux/proxy/chat/completions";
const BASE: &str = "/api/jev/aux/proxy";

/// HMAC do token do servidor: trocar o token troca a senha, e ela não abre nenhuma outra rota.
pub fn proxy_token(auth_token: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, auth_token.as_bytes());
    crate::hex(ring::hmac::sign(&key, b"hangar:jev-aux-proxy").as_ref())
}

/// Servidor sem token não tem senha: nada confere.
pub fn token_matches(auth_token: &str, presented: &str) -> bool {
    !auth_token.is_empty() && bool::from(proxy_token(auth_token).as_bytes().ct_eq(presented.as_bytes()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyAccess {
    /// Base no formato do provedor: `<base>/chat/completions` é o proxy.
    pub base_url: String,
    pub token: String,
}

impl ProxyAccess {
    pub fn new(port: u16, auth_token: &str) -> Option<Self> {
        let token = auth_token.trim();
        (!token.is_empty()).then(|| Self { base_url: format!("http://127.0.0.1:{port}{BASE}"), token: proxy_token(token) })
    }

    /// Pelo ambiente do servidor (o processo ou o `.env` dele): `CP_AUTH_TOKEN` e a porta de
    /// `HANGAR_SERVER_LISTEN`, senão `CP_PORT`, senão 8765.
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let listen = get("HANGAR_SERVER_LISTEN").and_then(|addr| addr.trim().parse::<std::net::SocketAddr>().ok()).map(|addr| addr.port());
        let port = listen.or_else(|| get("CP_PORT").and_then(|port| port.trim().parse().ok())).unwrap_or(8765);
        Self::new(port, &get("CP_AUTH_TOKEN").unwrap_or_default())
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }
}

/// Endereço do próprio proxy: quem lê o `LLM_*` do Computer Use como auxiliar antigo não o toma pelo do provedor.
pub fn is_proxy_url(url: &str) -> bool {
    url.contains(BASE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_stable_per_server_token_and_never_the_token_itself() {
        assert_eq!(proxy_token("abc"), proxy_token("abc"));
        assert_ne!(proxy_token("abc"), proxy_token("abd"));
        assert!(!proxy_token("abc").contains("abc"));
        assert!(token_matches("abc", &proxy_token("abc")));
        assert!(!token_matches("abc", "abc"));
        assert!(!token_matches("", &proxy_token("")), "servidor sem token não aceita ninguém");
    }

    #[test]
    fn access_comes_from_the_listen_address_then_the_port_setting() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |key: &str| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned());
        let access = ProxyAccess::from_env(env(&[("CP_AUTH_TOKEN", "t"), ("HANGAR_SERVER_LISTEN", "0.0.0.0:9100"), ("CP_PORT", "9200")])).unwrap();
        assert_eq!(access.chat_completions_url(), format!("http://127.0.0.1:9100{ROUTE}"));
        assert_eq!(access.token, proxy_token("t"));
        assert_eq!(ProxyAccess::from_env(env(&[("CP_AUTH_TOKEN", "t"), ("CP_PORT", "9200")])).unwrap().base_url, "http://127.0.0.1:9200/api/jev/aux/proxy");
        assert_eq!(ProxyAccess::from_env(env(&[("CP_AUTH_TOKEN", "t")])).unwrap().base_url, "http://127.0.0.1:8765/api/jev/aux/proxy");
        assert_eq!(ProxyAccess::from_env(env(&[("CP_PORT", "9200")])), None, "sem o token do servidor não há senha");
        assert!(is_proxy_url(&access.chat_completions_url()));
        assert!(!is_proxy_url("https://openrouter.ai/api/v1/chat/completions"));
    }
}
