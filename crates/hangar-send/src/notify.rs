//! `--avisar` / `--notify`: o pedido desta sessão ao dono, ou a revelação da sessão oculta; reserva da tool `notify_owner`.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, parse, path_segment, unreadable};

const USAGE: &str = "uso: hangar-send --avisar [--kind needs_you|done|resolved] [--reply \"<resposta pronta>\"]... [\"<motivo>\"]  (--reply, até 3 e só com needs_you, vira botão; com --kind, marca a sessão e mostra o pedido ao dono; sem ele, revela esta sessão oculta e avisa o celular)";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (mut kind, mut reason, mut replies) = (None, None, Vec::new());
    let mut rest = args;
    let understood = loop {
        rest = match rest {
            [] => break replies.is_empty() || kind == Some("needs_you"),
            [flag, value, tail @ ..] if flag == "--kind" && kind.is_none() => { kind = Some(value.as_str()); tail }
            [flag, value, tail @ ..] if flag == "--reply" => { replies.push(value.as_str()); tail }
            [text, tail @ ..] if reason.is_none() && !matches!(text.as_str(), "--kind" | "--reply") => { reason = Some(text.as_str()); tail }
            _ => break false,
        };
    };
    if !understood {
        let _ = writeln!(err, "{USAGE}");
        return 2;
    }
    let session = match identity::local_session(cx, None, "--avisar", USAGE, err) {
        Ok(session) => session,
        Err(code) => return code,
    };
    let route = format!("/api/sessions/{}/notify-owner", path_segment(&session));
    let mut body = json!({});
    for (key, value) in [("reason", reason), ("kind", kind)] {
        if let Some(value) = value { body[key] = json!(value); }
    }
    if !replies.is_empty() { body["replies"] = json!(replies); }
    let body = body.to_string();
    let raw = match cx.api(&cx.local(), "POST", &route, Some(&body), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(Value::Object(reply)) = parse(&raw) else {
        return unreadable(err, &route);
    };
    let done = if kind.is_none() { "dono avisado" } else { "registrado" };
    let view = reply.get("owner_view").and_then(Value::as_str).map(|view| format!(" (owner_view: {view})")).unwrap_or_default();
    let _ = writeln!(out, "{done}: {session}{view}");
    if let Some(hint) = reply.get("hint").and_then(Value::as_str) { let _ = writeln!(out, "{hint}"); }
    0
}
