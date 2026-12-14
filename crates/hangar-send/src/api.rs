//! `--api`: uma rota de sessão do servidor desta máquina que o app usa e nenhum comando cobre
//! (`hangar_help` topic `app`), com porta, token e identidade já postos, e a resposta crua no stdout.
use std::io::Write;

use crate::{Ctx, identity_headers};

const USAGE: &str = "uso: hangar-send --api <GET|POST|PUT|DELETE> /api/sessions/<sessao>/<rota> ['<json>']  \
(rotas: model/options, model-effort, model, permission-modes, permission-mode, conta, modo-execucao, recarregar, \
resume, reopen, dismiss, move/preview, move, hidden, then)";

/// Só as rotas do tópico `app`: o token é o do dono, e o resto já tem comando próprio.
const ROUTES: [&str; 15] = ["model/options", "model-effort", "model", "permission-modes", "permission-mode", "conta",
    "modo-execucao", "recarregar", "resume", "reopen", "dismiss", "move/preview", "move", "hidden", "then"];

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (method, path, body) = match args {
        [method, path] => (method.to_ascii_uppercase(), path, None),
        [method, path, body] => (method.to_ascii_uppercase(), path, Some(body.as_str())),
        _ => return usage(err),
    };
    if !allowed(path) {
        return usage(err);
    }
    let endpoint = cx.local();
    match crate::http::report(&endpoint, cx.fetch_with(&endpoint, &method, path, body, &identity_headers(cx)), err) {
        Ok(raw) => {
            let _ = out.write_all(&raw);
            let _ = writeln!(out);
            0
        }
        Err(code) => code,
    }
}

/// `/api/sessions/<sessao>/<rota da lista>`, com query opcional; segmento vazio, `.` ou `..` (também
/// codificado) não passa.
fn allowed(path: &str) -> bool {
    // O cliente HTTP corta o fragmento e trata a barra invertida: o caminho enviado seria outro.
    if path.contains(['#', '\\']) || path.chars().any(char::is_whitespace) { return false; }
    let route = path.split_once('?').map_or(path, |(route, _)| route);
    let Some((session, tail)) = route.strip_prefix("/api/sessions/").and_then(|rest| rest.split_once('/')) else { return false };
    let dots = |s: &str| s.is_empty() || s.replace("%2e", ".").replace("%2E", ".").trim_matches('.').is_empty();
    !dots(session) && ROUTES.contains(&tail) && !route.split('/').skip(1).any(dots)
}

fn usage(err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "{USAGE}");
    2
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_session_routes_of_the_app_topic_pass() {
        for ok in ["/api/sessions/s1/move", "/api/sessions/a%20b/model-effort", "/api/sessions/s1/reopen?continue=1"] {
            assert!(super::allowed(ok), "{ok}");
        }
        for bad in ["/api/sessions/s1/../../x", "/api/sessions/../model", "/api/sessions/%2e%2e/move", "/api/sessions//move",
            "/api/sessions/s1/pair", "/api/x", "/api/sessions/s1/move/x", "/api/sessions/s1#x/model", "/api/sessions/s1\\..\\x/model"] {
            assert!(!super::allowed(bad), "{bad}");
        }
    }
}
