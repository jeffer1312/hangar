//! `--tasks`: as tarefas agendadas desta máquina pela linha de comando, a reserva da tool `scheduled_tasks`. Cada
//! ação é uma rota de `/api/scheduled-tasks`; a resposta sai crua no stdout, para o agente ler o JSON.
use std::io::Write;

use serde_json::{Map, Value, json};

use crate::{Ctx, identity, path_segment};

const ROOT: &str = "/api/scheduled-tasks";
const USAGE: &str = "uso: hangar-send --tasks [list] | create '<json>' | update <id> <revision> '<json com os campos que mudam>' | \
enable <id> <revision> ['{\"confirm_paid\": true}'] | disable|delete <id> <revision> | run <id> | deliveries <id> | connect-github <id> <dono/repo> | connect-panel <id> <código>";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let request = match words.as_slice() {
        [] | ["list"] => Ok(("GET", format!("{ROOT}?webhooks=1"), None)),
        ["create", body] => object(body).and_then(|mut task| {
            let (me, attached) = identity::sender(cx, true, err);
            // Sem destino, o pedido vem para a sessão que chamou, como na tool.
            if !task.contains_key("target") {
                if me == "cli" {
                    return Err("erro: fora de uma sessão, informe \"target\" na tarefa".to_owned());
                }
                task.insert("target".into(), json!({"kind": "session", "name": me}));
            }
            task.entry("enabled").or_insert(json!(true));
            sign(&mut task, &me, attached);
            Ok(("POST", ROOT.to_owned(), Some(Value::Object(task))))
        }),
        ["update", id, revision, body] => revision_of(revision).and_then(|revision| {
            let mut task = object(body)?;
            task.insert("revision".into(), json!(revision));
            let (me, attached) = identity::sender(cx, true, err);
            sign(&mut task, &me, attached);
            Ok(("PUT", format!("{ROOT}/{}", path_segment(id)), Some(Value::Object(task))))
        }),
        ["enable", id, revision, confirm @ ..] if confirm.len() <= 1 => revision_of(revision).and_then(|revision| {
            let mut body = confirm.first().map_or_else(|| Ok(Map::new()), |body| object(body))?;
            body.insert("enabled".into(), json!(true));
            body.insert("revision".into(), json!(revision));
            let (me, attached) = identity::sender(cx, true, err);
            sign(&mut body, &me, attached);
            Ok(("PATCH", format!("{ROOT}/{}/enabled", path_segment(id)), Some(Value::Object(body))))
        }),
        ["disable", id, revision] => revision_of(revision).map(|revision| {
            let mut body = Map::from_iter([("enabled".to_owned(), json!(false)), ("revision".to_owned(), json!(revision))]);
            let (me, attached) = identity::sender(cx, true, err);
            sign(&mut body, &me, attached);
            ("PATCH", format!("{ROOT}/{}/enabled", path_segment(id)), Some(Value::Object(body)))
        }),
        ["delete", id, revision] => revision_of(revision).map(|revision| ("DELETE", format!("{ROOT}/{}?revision={revision}", path_segment(id)), None)),
        ["run", id] => Ok(("POST", format!("{ROOT}/{}/run", path_segment(id)), None)),
        ["deliveries", id] => Ok(("GET", format!("{ROOT}/{}/webhook/deliveries", path_segment(id)), None)),
        ["connect-github", id, repo] => Ok(("POST", format!("{ROOT}/{}/webhook/github", path_segment(id)), Some(json!({"repo": repo})))),
        ["connect-panel", id, code] => Ok(("POST", format!("{ROOT}/{}/webhook/panel", path_segment(id)), Some(json!({"code": code})))),
        _ => Err(USAGE.to_owned()),
    };
    let (method, path, body) = match request {
        Ok(request) => request,
        Err(message) => {
            let _ = writeln!(err, "{message}");
            return 2;
        }
    };
    let mut local = cx.local();
    let (listing, on_webhook) = (body.is_none() && method == "GET" && !path.contains("/webhook/"), path.contains("/webhook/"));
    let mut session = Vec::new();
    if listing || on_webhook {
        // O servidor recusa os avisos e o cadastro à sessão que outra pessoa vê: ele precisa saber qual é. A lista só
        // precisa saber que quem lê é um agente, mesmo sem sessão certa.
        let me = identity::me(cx, true, err);
        if listing || me != "cli" {
            session.push(("x-hangar-session", me));
        }
    }
    // Fala com o Connect, e o cadastro também com o GitHub ou o painel, antes de responder.
    if on_webhook || body.as_ref().is_some_and(|body| body["schedule"]["kind"] == "webhook") {
        local.total = local.total.max(150.0);
    }
    let body = body.map(|body| body.to_string());
    let answer = crate::http::report(&local, cx.fetch_with(&local, method, &path, body.as_deref(), &session), err);
    match answer {
        Ok(raw) => {
            let _ = out.write_all(&raw);
            if !raw.ends_with(b"\n") {
                let _ = out.write_all(b"\n");
            }
            0
        }
        Err(code) => code,
    }
}

/// A sessão que pede: dela o servidor herda o agente e cobra o sim do dono para o pago por chave.
/// Sem identidade certa (cliente anexado, OpenCode, fora de sessão), o pedido vai como de ninguém: cobra o sim do dono e
/// não empresta o agente de outra conversa.
fn sign(task: &mut Map<String, Value>, me: &str, attached: bool) {
    task.insert("creator".into(), if attached || me == "cli" { Value::Null } else { json!(me) });
}

fn object(raw: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(raw) {
        Ok(Value::Object(task)) => Ok(task),
        _ => Err("erro: a tarefa deve ser um objeto JSON".to_owned()),
    }
}

fn revision_of(raw: &str) -> Result<u64, String> {
    raw.parse().map_err(|_| format!("erro: revisão inválida: {raw}\n{USAGE}"))
}
