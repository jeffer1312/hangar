//! O OAuth que os apps usam, sem estado: cadastro do cliente, endereço de retorno e PKCE.
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

const MAX_REDIRECTS: usize = 10;
const MAX_REDIRECT_CHARS: usize = 512;
const MAX_NAME_CHARS: usize = 40;
const PREFIX: &str = "hg1";

/// Erro com o nome que o RFC 6749/7591 dá a ele.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OauthError(pub &'static str, pub &'static str);

/// O cadastro vai inteiro no `client_id`, assinado: cadastro anônimo pela internet não ocupa lugar aqui.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "r")]
    pub redirects: Vec<String>,
}

impl Client {
    /// # Errors
    ///
    /// Cadastro sem endereço de retorno que sirva.
    pub fn register(body: &Value) -> Result<Self, OauthError> {
        const BAD: OauthError = OauthError("invalid_redirect_uri", "redirect_uris precisa de um endereço https, de loopback ou de app");
        let redirects: Vec<String> = body["redirect_uris"].as_array().ok_or(BAD)?.iter()
            .map(|uri| uri.as_str().map(str::to_owned).ok_or(BAD)).collect::<Result<_, _>>()?;
        if redirects.is_empty() || redirects.len() > MAX_REDIRECTS || !redirects.iter().all(|uri| redirect_allowed(uri)) {
            return Err(BAD);
        }
        Ok(Self { name: clean_name(body["client_name"].as_str().unwrap_or_default()), redirects })
    }

    pub fn seal(&self, key: &[u8]) -> String {
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default());
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), body.as_bytes());
        format!("{PREFIX}.{body}.{}", URL_SAFE_NO_PAD.encode(tag))
    }

    pub fn open(key: &[u8], client_id: &str) -> Option<Self> {
        let (body, tag) = client_id.strip_prefix(PREFIX)?.strip_prefix('.')?.split_once('.')?;
        let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
        hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, key), body.as_bytes(), &tag).ok()?;
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).ok()?).ok()
    }

    /// Igual ao cadastrado; em loopback a porta é a que o app conseguiu na hora (RFC 8252).
    pub fn allows(&self, asked: &str) -> bool {
        self.redirects.iter().any(|known| known == asked || matches!((loopback(known), loopback(asked)), (Some(a), Some(b)) if a == b))
    }
}

/// O nome vem de fora e vai à tela: uma linha só, curta.
pub fn clean_name(raw: &str) -> String {
    let flat: String = raw.chars().map(|c| if c.is_control() || is_direction_mark(c) { ' ' } else { c }).collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NAME_CHARS).collect::<String>().trim().to_owned()
}

/// Marca de direção de texto: inverteria o nome na tela de aprovação.
fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// O endereço de loopback sem a porta.
fn loopback(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok().filter(|url| url.scheme() == "http" && is_loopback(url))?;
    url.set_port(None).ok()?;
    Some(url.into())
}

/// `https`, `http` de loopback ou o esquema próprio de um app (`cursor://`); nunca um que o navegador execute.
pub fn redirect_allowed(raw: &str) -> bool {
    if raw.len() > MAX_REDIRECT_CHARS || raw.chars().any(|c| c.is_control() || c.is_whitespace()) { return false; }
    let Ok(url) = Url::parse(raw) else { return false };
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() { return false; }
    match url.scheme() {
        "https" => url.host().is_some(),
        "http" => is_loopback(&url),
        "javascript" | "data" | "file" | "blob" | "about" | "vbscript" | "view-source" | "filesystem" | "ws" | "wss" | "ftp" => false,
        _ => true,
    }
}

/// De quem é o endereço de retorno, para a pessoa ler.
pub fn returns_to(redirect: &str) -> String {
    Url::parse(redirect).ok().map(|url| url.host_str().map_or_else(|| url.scheme().to_owned(), str::to_owned)).unwrap_or_default()
}

/// O endereço de retorno com os parâmetros da resposta.
pub fn with_params(redirect: &str, params: &[(&str, &str)]) -> String {
    let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
    let joint = if redirect.contains('?') { '&' } else { '?' };
    format!("{redirect}{joint}{query}")
}

/// 43 a 128 caracteres não reservados (RFC 7636).
fn verifier_ok(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len()) && verifier.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// SHA-256 em base64url, sem preenchimento.
pub fn challenge_ok(challenge: &str) -> bool {
    challenge.len() == 43 && URL_SAFE_NO_PAD.decode(challenge).is_ok_and(|raw| raw.len() == 32)
}

pub fn proves(verifier: &str, challenge: &str) -> bool {
    use subtle::ConstantTimeEq;
    let sum = URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
    verifier_ok(verifier) && bool::from(sum.as_bytes().ct_eq(challenge.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_client_comes_back_only_from_its_own_signature() {
        let client = Client::register(&json!({"client_name": " Muse\n\u{202e}Agent ", "redirect_uris": ["https://muse.ai/cb"]})).unwrap();
        assert_eq!(client.name, "Muse Agent");
        let id = client.seal(b"chave");
        assert_eq!(Client::open(b"chave", &id), Some(client));
        assert_eq!(Client::open(b"outra", &id), None);
        let (head, tag) = id.rsplit_once('.').unwrap();
        assert_eq!(Client::open(b"chave", &format!("{head}A.{tag}")), None);
    }

    #[test]
    fn the_way_back_never_runs_code_nor_leaks_in_the_clear() {
        for ok in ["https://muse.ai/cb?x=1", "http://127.0.0.1:9000/cb", "http://localhost/cb", "http://[::1]:1/cb", "cursor://anysphere/cb"] {
            assert!(redirect_allowed(ok), "{ok}");
        }
        for bad in ["http://muse.ai/cb", "javascript:alert(1)", "data:text/html,x", "https://a@b.c/", "https://muse.ai/#x", "/cb", "file:///etc/x"] {
            assert!(!redirect_allowed(bad), "{bad}");
            assert!(Client::register(&json!({"redirect_uris": [bad]})).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_loopback_port_may_change() {
        let client = Client { name: String::new(), redirects: vec!["http://127.0.0.1:1/cb".into(), "https://muse.ai/cb".into()] };
        assert!(client.allows("http://127.0.0.1:5555/cb") && client.allows("https://muse.ai/cb"));
        for other in ["http://127.0.0.1:1/outro", "https://muse.ai/cb2", "https://muse.ai:444/cb"] { assert!(!client.allows(other), "{other}"); }
    }

    #[test]
    fn the_proof_key_matches_the_rfc_vector() {
        let (verifier, challenge) = ("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(challenge_ok(challenge) && proves(verifier, challenge));
        assert!(!proves(&verifier.replace('d', "e"), challenge) && !proves("curto", challenge));
    }

    #[test]
    fn the_answer_keeps_the_query_the_app_already_had() {
        assert_eq!(with_params("https://a.b/cb?x=1", &[("code", "c d")]), "https://a.b/cb?x=1&code=c+d");
        assert_eq!(with_params("https://a.b/cb", &[("code", "1")]), "https://a.b/cb?code=1");
    }
}
