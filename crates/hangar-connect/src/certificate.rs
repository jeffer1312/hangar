//! Por que um site do Connect ainda está sem certificado. O Caddy roda com `admin off`: só o log dele diz.
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use serde::Deserialize;

/// Fim do log que vale ler: o Caddy chega a esperar horas entre duas tentativas, e o log enche de conexões cortadas.
const TAIL: u64 = 1024 * 1024;

/// A última recusa ao pedido do certificado.
#[derive(Debug, PartialEq, Eq)]
pub struct CertificateFailure {
    pub code: &'static str,
    /// O texto do Caddy, para o diário.
    pub detail: String,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    logger: String,
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    error: String,
}

pub(crate) fn last_failure(log: &Path, host: &str) -> Option<CertificateFailure> {
    let text = match tail(log) {
        Ok(text) => text,
        Err(error) => {
            if error.kind() != ErrorKind::NotFound {
                tracing::warn!(code = "connect_caddy_log_unreadable", kind = ?error.kind(), "log do Caddy não foi lido");
            }
            return None;
        }
    };
    text.lines().rev().filter(|line| line.contains("tls.obtain") && line.contains(host))
        .filter_map(|line| serde_json::from_str::<Line>(line).ok())
        .find(|line| line.logger == "tls.obtain" && line.identifier == host)
        .map(|line| CertificateFailure { code: code_of(&line.error), detail: line.error })
}

fn code_of(error: &str) -> &'static str {
    let has = |parts: &[&str]| parts.iter().any(|part| error.contains(part));
    if has(&["rateLimited", "HTTP 429"]) {
        "connect_certificate_rate_limited"
    } else if has(&["dial tcp", "i/o timeout", "no such host", "connection reset"]) {
        "connect_certificate_network"
    } else {
        "connect_certificate_refused"
    }
}

fn tail(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "pc1--guest.acme.hangar.dev.br";

    fn refused(host: &str, error: &str) -> String {
        serde_json::json!({"level": "error", "ts": 100.5, "logger": "tls.obtain", "msg": "could not get certificate from issuer",
            "identifier": host, "issuer": "acme-v02.api.letsencrypt.org-directory", "error": error}).to_string()
    }

    fn retry(host: &str) -> String {
        serde_json::json!({"level": "error", "ts": 100.5, "logger": "tls.obtain", "msg": "will retry",
            "error": format!("[{host}] Obtain: [{host}] recusado"), "attempt": 1}).to_string()
    }

    fn failure_in(lines: &[String]) -> Option<CertificateFailure> {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("connect-caddy.log");
        std::fs::write(&log, lines.join("\n")).unwrap();
        last_failure(&log, HOST)
    }

    #[test]
    fn the_last_refusal_of_the_site_wins() {
        let found = failure_in(&[
            refused(HOST, "HTTP 429 urn:ietf:params:acme:error:rateLimited - too many certificates"),
            retry(HOST),
            "linha solta de outro programa".to_owned(),
            refused(HOST, "HTTP 403 urn:ietf:params:acme:error:unauthorized - authorizations not found"),
            retry(HOST),
            refused("pc1.acme.hangar.dev.br", "HTTP 429 urn:ietf:params:acme:error:rateLimited - de outro site"),
        ]).unwrap();
        assert_eq!(found.code, "connect_certificate_refused");
        assert!(found.detail.contains("authorizations not found"), "{}", found.detail);
    }

    #[test]
    fn the_cause_tells_limit_and_network_apart() {
        let code = |error: &str| failure_in(&[refused(HOST, error)]).unwrap().code;
        assert_eq!(code("HTTP 429 urn:ietf:params:acme:error:rateLimited - too many certificates"), "connect_certificate_rate_limited");
        assert_eq!(code("performing request: Get \"https://acme\": dial tcp: lookup acme: i/o timeout"), "connect_certificate_network");
        assert_eq!(code("order pending, authorizations remaining"), "connect_certificate_refused");
    }

    #[test]
    fn no_refusal_and_no_log_mean_no_cause() {
        assert_eq!(failure_in(&[refused("pc1.acme.hangar.dev.br", "HTTP 429")]), None);
        assert_eq!(last_failure(Path::new("/nao/existe/connect-caddy.log"), HOST), None);
    }
}
