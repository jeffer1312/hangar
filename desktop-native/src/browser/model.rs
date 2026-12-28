//! Estado da página e regras de endereço, sem nada nativo. Portado do Zeron (MIT).
use std::net::IpAddr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageState {
    /// O documento à vista é a página de erro do navegador, também quando a própria página se recarregou.
    pub unreachable: bool,
    pub url: Option<String>,
    pub title: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub error: Option<String>,
    /// Aviso do que o navegador fez sozinho (diálogo recusado, download negado); some ao navegar.
    pub notice: Option<String>,
    /// Sobe a cada aviso novo: o mesmo texto de novo é outro aviso, e o × fecha só o que a pessoa viu.
    pub notice_seq: u32,
    /// `alert`/`confirm`/`prompt` aberto, esperando o agente (verbo `dialog`) ou a pessoa (caixa do painel).
    pub dialog: Option<Dialog>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dialog {
    /// `alert`, `confirm` ou `prompt`.
    pub kind: String,
    pub message: String,
    /// Texto sugerido do `prompt`.
    pub default: String,
}

/// Resposta ao diálogo que a página da conversa abre antes de o documento dela assentar, quando o cartão que mostraria a
/// caixa ainda não existe: `alert` (e `beforeunload`) passa, `confirm` e `prompt` voltam cancelados (`false` e
/// `null`), para nenhuma ação destrutiva rodar sem alguém escolher.
pub fn loading_dialog_answer(kind: &str) -> serde_json::Value {
    serde_json::json!({"accept": matches!(kind, "alert" | "beforeunload")})
}

/// Um download da página, do pedido ao fim. `guid` é o do motor e não se repete na vida do app.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub struct Download {
    pub guid: String,
    /// Nome com que o arquivo é (ou foi) gravado, já limpo.
    pub file: String,
    pub url: String,
    pub received: u64,
    pub total: Option<u64>,
    pub state: DownloadState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DownloadState {
    InProgress,
    Completed { path: std::path::PathBuf },
    Canceled,
    Failed { reason: String },
}

pub fn loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host == "localhost" || host.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        None => false,
    }
}

/// Falha de carga do Chromium (`net::ERR_…`) em frase de gente, com o endereço que não abriu. Código sem frase própria
/// vai cru dentro da frase genérica: é o que permite procurar o motivo.
pub fn load_error(raw: &str, url: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| Some(match u.port() {
        Some(port) => format!("{}:{port}", u.host_str()?),
        None => u.host_str()?.to_owned(),
    })).unwrap_or_else(|| url.to_owned());
    let key = match raw.trim_start_matches("net::") {
        "ERR_CONNECTION_REFUSED" => "browser_err_refused",
        "ERR_NAME_NOT_RESOLVED" => "browser_err_name",
        "ERR_CONNECTION_TIMED_OUT" | "ERR_TIMED_OUT" => "browser_err_timeout",
        "ERR_INTERNET_DISCONNECTED" => "browser_err_offline",
        _ => "browser_err_other",
    };
    crate::i18n::tr(key).replace("{host}", &host).replace("{error}", raw)
}

/// O erro é o sufixo da chave de tradução (`crate::i18n::tr`), para o teste não depender do idioma.
pub fn normalize_address(input: &str) -> Result<String, &'static str> {
    let text = input.trim();
    if text.is_empty() {
        return Err("browser_address_empty");
    }
    if text.chars().any(|c| c.is_control()) {
        return Err("browser_address_invalid_chars");
    }
    // `host:porta` parece esquema para o parser de URL; identifica esquema explícito somente antes de `/`, `?` ou `#`.
    let authority = text.split(['/', '?', '#']).next().unwrap_or(text);
    let host_port = authority
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()));
    let explicit = !authority.starts_with('[') && authority.contains(':') && !host_port;
    let mut parsed = url::Url::parse(&if explicit { text.to_owned() } else { format!("https://{text}") })
        .map_err(|_| "browser_address_invalid")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("browser_address_scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("browser_address_credentials");
    }
    if !explicit && loopback(&parsed) {
        let _ = parsed.set_scheme("http");
    }
    Ok(parsed.into())
}

pub fn allowed_navigation(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none()
    })
}

/// Filtro do handler de navegação do motor. No WKWebView ele também vê os iframes, e o handler só recebe a URL:
/// `about:`/`blob:`/`data:` passam para não quebrar frames; o navegador já barra `data:` no nível de cima.
pub fn allowed_request(address: &str) -> bool {
    allowed_navigation(address) || ["about:", "blob:", "data:"].iter().any(|p| address.starts_with(p))
}

/// Função da página: o texto marcado no campo dado ou, fora de campo, na página; nunca o de senha.
#[cfg(not(target_os = "macos"))]
pub const SELECTED_TEXT: &str = "(a=>{if(a&&a.type==='password')return '';if(a&&(a.tagName==='INPUT'||a.tagName==='TEXTAREA')&&a.selectionStart!=null)return a.value.slice(a.selectionStart,a.selectionEnd);return String(getSelection())})";

/// Esquemas que ficam no navegador: web, documentos dele e páginas internas. O script da página usa a mesma lista.
pub const BROWSER_SCHEMES: [&str; 16] = ["http", "https", "about", "data", "blob", "file", "javascript", "ws", "wss", "filesystem",
    "view-source", "devtools", "chrome", "chrome-extension", "chrome-untrusted", "edge"];

/// Esquemas que uma página manda ao sistema: apps de conversa, reunião, mídia e editor. O resto fora do navegador
/// (`ms-msdt:`, `smb:`, `jnlp:`, a letra de disco `c:/…` que o ShellExecute rodaria) é cancelado e não vai a lugar nenhum.
const SYSTEM_SCHEMES: [&str; 20] = ["mailto", "tel", "sms", "callto", "facetime", "facetime-audio", "slack", "zoommtg", "zoomus",
    "msteams", "discord", "spotify", "vscode", "vscode-insiders", "whatsapp", "tg", "skype", "webcal", "magnet", "hangar"];

/// Endereço que o navegador não abre sozinho (nem web, nem página dele): vai ao sistema ou é recusado, nunca navega.
pub fn outside_browser(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| !BROWSER_SCHEMES.contains(&url.scheme()))
}

/// Endereço de um app da máquina (`slack://…`, `mailto:…`, `zoommtg://…`), que vai ao sistema em vez de navegar;
/// `None` para web, página interna do navegador, esquema fora de `SYSTEM_SCHEMES` ou endereço ilegível.
pub fn external_url(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    SYSTEM_SCHEMES.contains(&url.scheme()).then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_web_addresses_and_loopback_ports() {
        for (input, expected) in [
            ("localhost:3000", "http://localhost:3000/"),
            ("127.0.0.1:5173/a?x=1", "http://127.0.0.1:5173/a?x=1"),
            ("[::1]:8080", "http://[::1]:8080/"),
            ("[::1]", "http://[::1]/"),
            (" app.localhost:3000 ", "http://app.localhost:3000/"),
            ("example.com/path", "https://example.com/path"),
            ("example.com/login?next=https://app.com", "https://example.com/login?next=https://app.com"),
            ("https://localhost:3000", "https://localhost:3000/"),
            ("http://example.com", "http://example.com/"),
        ] {
            assert_eq!(normalize_address(input), Ok(expected.into()), "{input}");
        }
    }
    #[test]
    fn rejects_non_web_schemes_credentials_and_bad_input() {
        for (input, key) in [
            ("", "browser_address_empty"),
            ("javascript:alert(1)", "browser_address_scheme"),
            ("file:///tmp/a", "browser_address_scheme"),
            ("data:text/html,hi", "browser_address_scheme"),
            ("zeron://open/chat/a", "browser_address_scheme"),
            ("https://user:pass@example.com", "browser_address_credentials"),
            ("https://", "browser_address_invalid"),
            ("two words", "browser_address_invalid"),
            ("https://example.com/\nsecret", "browser_address_invalid_chars"),
        ] {
            assert_eq!(normalize_address(input), Err(key), "{input}");
        }
        assert!(!allowed_navigation("javascript:alert(1)"));
        assert!(!allowed_navigation("https://user@example.com/"));
    }
    #[test]
    fn request_filter_blocks_script_and_file_but_keeps_frames() {
        for ok in ["https://example.com/", "about:blank", "about:srcdoc", "blob:https://a.com/x"] {
            assert!(allowed_request(ok), "{ok}");
        }
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "hangar://x", "https://u:p@a.com/"] {
            assert!(!allowed_request(bad), "{bad}");
        }
    }
    #[test]
    fn only_addresses_of_a_machine_app_go_to_the_system() {
        for (address, expected) in [
            ("slack://T1/magic-login/abc?id=1", "slack://T1/magic-login/abc?id=1"),
            ("mailto:x@y.z", "mailto:x@y.z"),
            ("tel:123", "tel:123"),
            ("zoommtg://zoom.us/join?confno=1", "zoommtg://zoom.us/join?confno=1"),
        ] {
            assert_eq!(external_url(address).as_deref(), Some(expected), "{address}");
        }
        for address in ["https://slack.com/", "http://127.0.0.1:8765/", "about:blank", "data:text/html,x", "blob:https://a.com/x",
            "file:///tmp/a", "javascript:alert(1)", "chrome://settings", "devtools://devtools/x", "sem esquema", "",
            "ms-msdt:/id PCWDiagnostic", "search-ms:query=x&crumb=location:\\\\host\\share", "ms-officecmd:{}", "smb://host/share",
            "c:/Windows/System32/calc.exe", "C:\\Users\\x\\Downloads\\a.exe", "jnlp://h/a.jnlp", "afp://h/share", "app-desconhecido://x"] {
            assert_eq!(external_url(address), None, "{address}");
        }
    }
    #[test]
    fn a_dialog_while_the_document_loads_passes_the_alert_and_cancels_the_rest() {
        assert_eq!(loading_dialog_answer("alert"), serde_json::json!({"accept": true}));
        assert_eq!(loading_dialog_answer("beforeunload"), serde_json::json!({"accept": true}));
        for kind in ["confirm", "prompt", ""] {
            assert_eq!(loading_dialog_answer(kind), serde_json::json!({"accept": false}), "{kind}");
        }
    }
    #[test]
    fn every_error_key_has_both_translations() {
        let pt: serde_json::Value = serde_json::from_str(include_str!("../../../messages/pt.json")).unwrap();
        let en: serde_json::Value = serde_json::from_str(include_str!("../../../messages/en.json")).unwrap();
        for key in ["err_refused", "err_name", "err_timeout", "err_offline", "err_other", "err_closed", "err_crashed", "retry"] {
            let key = format!("native_browser_{key}");
            assert!(pt[&key].is_string() && en[&key].is_string(), "{key}");
        }
        for key in ["empty", "invalid_chars", "invalid", "scheme", "credentials"] {
            let key = format!("native_browser_address_{key}");
            assert!(pt[&key].is_string() && en[&key].is_string(), "{key}");
        }
        // O motor do Linux troca `{url}` no aviso de navegação bloqueada.
        for messages in [&pt, &en] {
            assert!(messages["native_browser_blocked"].as_str().is_some_and(|s| s.contains("{url}")));
        }
    }
}
