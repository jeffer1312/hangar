//! `--rename`: o nome da sessão, a reserva da tool `session_rename`. Sem sessão, a desta; quem confere o
//! nome novo é a rota `POST /rename`.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, missing, parse, path_segment, text, unreadable};

const USAGE: &str = "uso: hangar-send --rename \"<nome novo>\" [<sessao>]  (sem sessão, a desta)";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (new_name, target) = match args {
        [new_name] if !new_name.trim().is_empty() => (new_name, None),
        [new_name, target] if !new_name.trim().is_empty() && !target.trim().is_empty() => (new_name, Some(target.trim())),
        _ => return usage(err),
    };
    let session = match identity::local_session(cx, target, "--rename", USAGE, err) {
        Ok(session) => session,
        Err(code) => return code,
    };
    let route = format!("/api/sessions/{}/rename", path_segment(&session));
    let body = json!({"new": new_name}).to_string();
    let raw = match cx.api(&cx.local(), "POST", &route, Some(&body), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(Value::Object(answer)) = parse(&raw) else { return unreadable(err, &route) };
    let Some(name) = answer.get("name") else { return missing(err, &route, "name") };
    let _ = writeln!(out, "renomeada: {session} -> {}", text(name));
    0
}

fn usage(err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "{USAGE}");
    2
}
