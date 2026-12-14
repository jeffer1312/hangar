//! `--api`: uma rota do servidor desta máquina, com porta, token e identidade da sessão já postos, e a
//! resposta crua no stdout. É o caminho do que o app faz e nenhum comando cobre (`hangar_help` topic `app`).
use std::io::Write;

use crate::{Ctx, identity_headers};

const USAGE: &str = "uso: hangar-send --api <GET|POST|PUT|PATCH|DELETE> </api/...> ['<json>']";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (method, path, body) = match args {
        [method, path] => (method.to_ascii_uppercase(), path, None),
        [method, path, body] => (method.to_ascii_uppercase(), path, Some(body.as_str())),
        _ => return usage(err),
    };
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") || !path.starts_with("/api/") {
        return usage(err);
    }
    if body.is_some_and(|body| serde_json::from_str::<serde_json::Value>(body).is_err()) {
        let _ = writeln!(err, "erro: o corpo não é JSON");
        return 2;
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

fn usage(err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "{USAGE}");
    2
}
