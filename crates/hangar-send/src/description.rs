//! `--descricao`: a descrição da sessão no cabeçalho do app, a reserva da tool `session_description`. Sem
//! sessão, a desta; quem normaliza e recusa o texto longo é a rota `PUT /description`.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, missing, parse, path_segment, text, unreadable};

const USAGE: &str = "uso: hangar-send --descricao \"<texto>\" [<sessao>]  (texto vazio apaga; sem sessão, a desta)";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (description, target) = match args {
        [description] => (description, None),
        [description, target] if !target.trim().is_empty() => (description, Some(target.trim())),
        _ => return usage(err),
    };
    let session = match local_session(cx, target, "--descricao", USAGE, err) {
        Ok(session) => session,
        Err(code) => return code,
    };
    let route = format!("/api/sessions/{}/description", path_segment(&session));
    let body = json!({"text": description}).to_string();
    let raw = match cx.api(&cx.local(), "PUT", &route, Some(&body), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(Value::Object(answer)) = parse(&raw) else { return unreadable(err, &route) };
    let _ = match answer.get("description") {
        None => return missing(err, &route, "description"),
        Some(Value::Null) => writeln!(out, "descrição apagada: {session}"),
        Some(saved) => writeln!(out, "descrição de {session}: {}", text(saved)),
    };
    0
}

/// A sessão desta máquina que o comando muda: a dita, ou a desta.
pub(crate) fn local_session(cx: &Ctx, target: Option<&str>, flag: &str, usage: &str, err: &mut dyn Write) -> Result<String, u8> {
    match target {
        Some(target) if target.contains("::") => {
            let _ = writeln!(err, "erro: {flag} só alcança sessão desta máquina");
            Err(2)
        }
        Some(target) => Ok(target.to_owned()),
        None => {
            // Sem sessão dita, vale a desta; o cliente anexado é palpite e não escreve por ninguém.
            let (me, attached) = identity::resolve(cx);
            if attached {
                let _ = writeln!(err, "erro: {flag} não usa a identidade do cliente tmux anexado ('{me}'); informe a sessão");
                return Err(2);
            }
            if me == "cli" {
                let _ = writeln!(err, "erro: fora de uma sessão, informe a sessão: {usage}");
                return Err(2);
            }
            Ok(me)
        }
    }
}

fn usage(err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "{USAGE}");
    2
}
