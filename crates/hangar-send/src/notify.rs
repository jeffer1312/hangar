//! `--avisar` / `--notify`: revela esta sessão oculta na lista do dono e envia push, reserva da tool `notify_owner`.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, parse, path_segment, unreadable};

const USAGE: &str = "uso: hangar-send --avisar [\"<motivo>\"]  (revela esta sessão oculta e avisa o dono)";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let reason = match args {
        [] => None,
        [reason] => Some(reason.as_str()),
        _ => {
            let _ = writeln!(err, "{USAGE}");
            return 2;
        }
    };
    let session = match identity::local_session(cx, None, "--avisar", USAGE, err) {
        Ok(session) => session,
        Err(code) => return code,
    };
    let route = format!("/api/sessions/{}/notify-owner", path_segment(&session));
    let body = match reason {
        Some(reason) => json!({"reason": reason}).to_string(),
        None => "{}".to_owned(),
    };
    let raw = match cx.api(&cx.local(), "POST", &route, Some(&body), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(Value::Object(_)) = parse(&raw) else {
        return unreadable(err, &route);
    };
    let _ = writeln!(out, "dono avisado: {session}");
    0
}
