//! `--continuar-em`: esta sessão continua noutra máquina do dono, a reserva da tool `continue_on_machine`.
//! A mudança espera o fim do turno; quem confere e recusa é a rota `POST /move`.
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, identity_headers, missing, parse, path_segment, text, unreadable};

const USAGE: &str = "uso: hangar-send --continuar-em <máquina>  (esta sessão; a máquina é o id do peers.json)";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let machine = match args {
        [machine] if !machine.trim().is_empty() && !machine.contains("::") => machine.trim(),
        _ => {
            let _ = writeln!(err, "{USAGE}");
            return 2;
        }
    };
    // Só a própria sessão: o cliente anexado é palpite e não muda ninguém de máquina.
    let (me, attached) = identity::resolve(cx);
    if attached {
        let _ = writeln!(err, "erro: --continuar-em não usa a identidade do cliente tmux anexado ('{me}'); rode dentro da sessão");
        return 2;
    }
    if me == "cli" {
        let _ = writeln!(err, "erro: fora de uma sessão: --continuar-em muda a sessão que chama");
        return 2;
    }
    let route = format!("/api/sessions/{}/move", path_segment(&me));
    let body = json!({"machine": machine}).to_string();
    // Quem pede é a sessão, não a tela do dono: a rota confere se ela é compartilhada antes de mudá-la.
    let mut headers = identity_headers(cx);
    headers.push(("user-agent", "hangar-send".to_owned()));
    let endpoint = cx.local();
    let raw = match crate::http::report(&endpoint, cx.fetch_with(&endpoint, "POST", &route, Some(&body), &headers), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(Value::Object(answer)) = parse(&raw) else { return unreadable(err, &route) };
    let Some(id) = answer.get("id") else { return missing(err, &route, "id") };
    let _ = writeln!(out, "mudança {} pedida: quando o turno atual terminar, a sessão {me} continua em {machine} ({machine}::{me})", text(id));
    0
}
