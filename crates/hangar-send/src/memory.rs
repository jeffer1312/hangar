//! A sessão vem dos cabeçalhos. O servidor resolve o projeto em cada operação.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, http, identity_headers};

const ROUTE: &str = "/api/memory";
const USAGE: &str = "uso: hangar-send --memory brief | search <consulta> | read <id> | history <id> | save <título> <texto> | forget <id> <revisão>";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(body) = request(&words) else {
        let _ = writeln!(err, "{USAGE}");
        return 2;
    };
    let headers = identity_headers(cx);
    if !headers.iter().any(|(name, value)| {
        matches!(*name, "x-hangar-key" | "x-hangar-pane") && !value.trim().is_empty()
    }) {
        let _ = writeln!(
            err,
            "erro: a memória exige uma sessão identificada do Hangar"
        );
        return 1;
    }
    let endpoint = cx.local();
    let response = cx.fetch_with(&endpoint, "POST", ROUTE, Some(&body.to_string()), &headers);
    // A rota pode devolver parte do pedido ao recusar o JSON.
    if let Ok((status, _)) = &response
        && !(200..300).contains(status)
    {
        let _ = writeln!(err, "erro HTTP {status} ao acessar a memória");
        return 1;
    }
    let raw = match http::report(&endpoint, response, err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Ok(reply) = serde_json::from_slice::<Value>(&raw) else {
        return crate::unreadable(err, ROUTE);
    };
    let valid = match words[0] {
        "brief" => reply["context"].is_string(),
        "search" | "history" => reply["notes"].is_array(),
        "read" | "save" => reply["note"].is_object(),
        "forget" => reply["deleted"] == false && reply["confirmation_required"] == true,
        _ => false,
    };
    if !valid {
        return crate::unreadable(err, ROUTE);
    }
    let _ = writeln!(out, "{reply}");
    0
}

fn request(args: &[&str]) -> Option<Value> {
    if args.iter().any(|value| value.trim().is_empty()) {
        return None;
    }
    Some(match args {
        ["brief"] => json!({"action":"brief"}),
        ["search", query] => json!({"action":"search", "query":query}),
        [action @ ("read" | "history"), id] => json!({"action":action, "id":id}),
        ["save", title, body] => json!({"action":"save", "note":{"title":title, "body":body}}),
        ["forget", id, revision] => {
            let revision = revision.parse::<std::num::NonZeroU64>().ok()?;
            json!({"action":"forget", "id":id, "expected_revision":revision, "confirm":false})
        }
        _ => return None,
    })
}
