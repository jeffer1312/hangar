//! A sessão vem dos cabeçalhos. O servidor resolve o projeto em cada operação.
use std::io::{Read, Write};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::{Ctx, http, identity_headers};

const ROUTE: &str = "/api/memory";
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[[:xdigit:]]{8}-(?:[[:xdigit:]]{4}-){3}[[:xdigit:]]{12}\z").unwrap()
});
const USAGE: &str = "uso: hangar-send --memory brief | search <consulta> | read <id> | history <id> | save [--kind note|decision|solution|inbox] <título> <texto> | edit <id> <revisão> [--kind note|decision|solution|inbox] <título> <texto> | forget <id> <revisão>";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut headers = identity_headers(cx);
    let body = if words == ["recall-stdin"] {
        let Some(sid) = cx.var("CP_PI_SESSION").filter(|id| UUID.is_match(id)) else {
            return 1;
        };
        if cx.var("HANGAR_MEMORY_BETA") != Some("1")
            || !matches!(cx.var("CP_PROVIDER"), Some("pi" | "omp"))
            || !matches!(cx.var("PI_SUBAGENT_DEPTH"), None | Some("0"))
            || cx.var("CP_SESSION_KEY").is_none_or(|v| v.trim().is_empty())
            || cx.var("CP_SESSION_NAME").is_none_or(|v| v.trim().is_empty())
        {
            return 1;
        }
        headers.push(("x-hangar-conversation", sid.to_owned()));
        recall_request(std::io::stdin().lock())
    } else {
        request(&words)
    };
    let Some(body) = body else {
        let _ = writeln!(err, "{USAGE}");
        return 2;
    };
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
    let valid = match body["action"].as_str().unwrap_or_default() {
        "recall_start" | "recall_stop" => reply["accepted"].is_boolean(),
        "recall_take" => reply["context"].is_string() && reply["pending"].is_boolean(),
        "brief" => reply["context"].is_string(),
        "search" | "history" => reply["notes"].is_array(),
        "read" | "save" => reply["note"].is_object(),
        "forget" => reply["deleted"] == true,
        _ => false,
    };
    if !valid {
        return crate::unreadable(err, ROUTE);
    }
    let _ = writeln!(out, "{reply}");
    0
}

// Só a ponte usa esta entrada. O prompt nunca passa pela lista de processos.
fn recall_request(input: impl Read) -> Option<Value> {
    let mut bytes = Vec::new();
    input.take(8193).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 8192 {
        return None;
    }
    let body: Value = serde_json::from_slice(&bytes).ok()?;
    let fields = body.as_object()?.len();
    if !UUID.is_match(body["turn_id"].as_str()?) {
        return None;
    }
    match body["action"].as_str()? {
        "recall_start" if fields == 3 => {
            let query = body["query"].as_str()?;
            if query.trim().is_empty() || query.len() > 1024 || query.contains('\0') {
                return None;
            }
        }
        "recall_take" | "recall_stop" if fields == 2 => {}
        _ => return None,
    }
    Some(body)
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
        ["save", "--kind", kind, title, body]
            if matches!(*kind, "note" | "decision" | "solution" | "inbox") =>
        {
            json!({"action":"save", "note":{"kind":kind, "title":title, "body":body}})
        }
        ["edit", id, revision, title, body] => {
            let revision = revision.parse::<std::num::NonZeroU64>().ok()?;
            json!({"action":"save", "note":{"id":id, "expected_revision":revision, "title":title, "body":body}})
        }
        ["edit", id, revision, "--kind", kind, title, body]
            if matches!(*kind, "note" | "decision" | "solution" | "inbox") =>
        {
            let revision = revision.parse::<std::num::NonZeroU64>().ok()?;
            json!({"action":"save", "note":{"id":id, "expected_revision":revision, "kind":kind, "title":title, "body":body}})
        }
        ["forget", id, revision] => {
            let revision = revision.parse::<std::num::NonZeroU64>().ok()?;
            json!({"action":"forget", "id":id, "expected_revision":revision, "confirm":true})
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_recall_stdin_only_accepts_the_turn_contract() {
        let id = "00000000-0000-4000-8000-000000000080";
        let parse = |body: &Value| recall_request(body.to_string().as_bytes());
        for body in [
            json!({"action":"recall_start","turn_id":id,"query":"Troca de conta\nno terminal"}),
            json!({"action":"recall_take","turn_id":id}),
            json!({"action":"recall_stop","turn_id":id}),
        ] {
            assert_eq!(parse(&body), Some(body));
        }
        for body in [
            json!({"action":"recall_start","turn_id":id,"query":"á".repeat(513)}),
            json!({"action":"recall_start","turn_id":id,"query":" "}),
            json!({"action":"recall_take","turn_id":"inválido"}),
            json!({"action":"recall_take","turn_id":id,"project":"outro"}),
            json!({"action":"recall_stop","turn_id":id,"query":"indevido"}),
            json!({"action":"save","turn_id":id}),
        ] {
            assert!(parse(&body).is_none());
        }
        assert!(request(&["recall-stdin", "privado"]).is_none());
    }
}
