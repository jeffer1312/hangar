//! `--webhooks`: gerencia pontes de webhook pelo Hangar Connect (`list`, `create`, `pause`,
//! `resume`, `rotate`, `delete`, `requests`, `clear`, `replay`).
use std::io::Write;

use serde_json::{Value, json};

use crate::{Ctx, identity, parse, path_segment, unreadable};

const USAGE: &str = "uso: hangar-send --webhooks <list|create|pause|resume|rotate|delete|requests|clear|replay> [opções] [--json]";

pub(crate) fn run(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let as_json = args.iter().any(|a| a == "--json");
    let clean: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--json").collect();
    let sub = clean.first().copied().unwrap_or("list");

    let me = identity::me(cx, true, err);
    let session_headers: Vec<(&str, String)> = if me != "cli" {
        vec![("X-Hangar-Session", me.clone())]
    } else {
        Vec::new()
    };
    let local = cx.local();
    let call = |method: &str, path: &str, body: Option<Value>, err: &mut dyn Write| -> Result<Vec<u8>, u8> {
        let serialized = body.map(|v| v.to_string());
        if session_headers.is_empty() {
            cx.api(&local, method, path, serialized.as_deref(), err)
        } else {
            crate::http::report(&local, cx.fetch_with(&local, method, path, serialized.as_deref(), &session_headers), err)
        }
    };

    match sub {
        "list" => {
            let raw = match call("GET", "/api/webhooks", None, err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(val) = parse(&raw) else { return unreadable(err, "/api/webhooks"); };
            if as_json {
                let _ = writeln!(out, "{val}");
                return 0;
            }
            let hooks = val["webhooks"].as_array().cloned().unwrap_or_default();
            if hooks.is_empty() {
                let _ = writeln!(out, "Nenhuma ponte de webhook configurada.");
                return 0;
            }
            for h in hooks {
                let id = h["id"].as_str().unwrap_or("");
                let name = h["name"].as_str().unwrap_or("");
                let port = h["port"].as_u64().unwrap_or(0);
                let target_path = h["target_path"].as_str().unwrap_or("");
                let url = h["url"].as_str().unwrap_or("(Connect desligado)");
                let state = if h["paused"].as_bool().unwrap_or(false) { "pausada" } else { "ativa" };
                let reqs = h["request_count"].as_u64().unwrap_or(0);
                let _ = writeln!(out, "{id}\t{name}\t{state}\t127.0.0.1:{port}{target_path}\t{reqs} reqs\t{url}");
            }
            0
        }
        "create" => {
            let mut name: Option<String> = None;
            let mut port: Option<u16> = None;
            let mut target_path = String::new();
            let mut scope = if me == "cli" { "machine".to_owned() } else { "session".to_owned() };
            let mut methods: Vec<String> = Vec::new();
            let mut rate_limit: Option<u32> = None;
            let mut ips: Vec<String> = Vec::new();
            let mut i = 1;
            while i < clean.len() {
                match clean[i] {
                    "--name" => { i += 1; name = clean.get(i).map(|s| (*s).to_owned()); }
                    "--port" => { i += 1; port = clean.get(i).and_then(|s| s.parse().ok()); }
                    "--path" => { i += 1; target_path = clean.get(i).copied().unwrap_or("").to_owned(); }
                    "--scope" => { i += 1; scope = clean.get(i).copied().unwrap_or("machine").to_owned(); }
                    "--method" => { i += 1; if let Some(m) = clean.get(i) { methods.push((*m).to_owned()); } }
                    "--rate-limit" => { i += 1; rate_limit = clean.get(i).and_then(|s| s.parse().ok()); }
                    "--ip" => { i += 1; if let Some(ip) = clean.get(i) { ips.push((*ip).to_owned()); } }
                    other => {
                        let _ = writeln!(err, "erro: opção desconhecida '{other}'\n{USAGE}");
                        return 2;
                    }
                }
                i += 1;
            }
            let (Some(name), Some(port)) = (name, port) else {
                let _ = writeln!(err, "erro: informe --name <nome> e --port <porta>\n{USAGE}");
                return 2;
            };
            let mut body = json!({
                "name": name,
                "port": port,
                "target_path": target_path,
                "scope": scope,
            });
            if scope == "session" && me != "cli" {
                body["session_name"] = json!(me);
            }
            if !methods.is_empty() { body["allowed_methods"] = json!(methods); }
            if let Some(limit) = rate_limit { body["rate_limit_per_min"] = json!(limit); }
            if !ips.is_empty() { body["allowed_ips"] = json!(ips); }
            let raw = match call("POST", "/api/webhooks", Some(body), err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(val) = parse(&raw) else { return unreadable(err, "/api/webhooks"); };
            if as_json {
                let _ = writeln!(out, "{val}");
            } else {
                let wh = &val["webhook"];
                let _ = writeln!(
                    out,
                    "Webhook criado: {} ({})\nURL: {}",
                    wh["id"].as_str().unwrap_or(""),
                    wh["name"].as_str().unwrap_or(""),
                    wh["url"].as_str().unwrap_or("")
                );
            }
            0
        }
        "pause" | "resume" | "rotate" => {
            let Some(id) = clean.get(1) else {
                let _ = writeln!(err, "erro: informe o id do webhook\n{USAGE}");
                return 2;
            };
            let path = format!("/api/webhooks/{}/{sub}", path_segment(id));
            let raw = match call("POST", &path, Some(json!({})), err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(val) = parse(&raw) else { return unreadable(err, &path); };
            if as_json {
                let _ = writeln!(out, "{val}");
            } else {
                let wh = &val["webhook"];
                let _ = writeln!(out, "{} atualizado: {}", wh["id"].as_str().unwrap_or(id), wh["url"].as_str().unwrap_or(""));
            }
            0
        }
        "delete" => {
            let Some(id) = clean.get(1) else {
                let _ = writeln!(err, "erro: informe o id do webhook\n{USAGE}");
                return 2;
            };
            let path = format!("/api/webhooks/{}", path_segment(id));
            match call("DELETE", &path, None, err) {
                Ok(raw) => {
                    if as_json {
                        let _ = writeln!(out, "{}", String::from_utf8_lossy(&raw));
                    } else {
                        let _ = writeln!(out, "Webhook {id} removido.");
                    }
                    0
                }
                Err(code) => code,
            }
        }
        "requests" => {
            let Some(id) = clean.get(1) else {
                let _ = writeln!(err, "erro: informe o id do webhook\n{USAGE}");
                return 2;
            };
            let limit = clean.windows(2).find(|w| w[0] == "--limit").and_then(|w| w[1].parse::<usize>().ok());
            let path = match limit {
                Some(n) => format!("/api/webhooks/{}/requests?limit={n}", path_segment(id)),
                None => format!("/api/webhooks/{}/requests", path_segment(id)),
            };
            let raw = match call("GET", &path, None, err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(val) = parse(&raw) else { return unreadable(err, &path); };
            if as_json {
                let _ = writeln!(out, "{val}");
                return 0;
            }
            let reqs = val["requests"].as_array().cloned().unwrap_or_default();
            if reqs.is_empty() {
                let _ = writeln!(out, "Nenhuma requisição registrada nesta ponte.");
                return 0;
            }
            for r in reqs {
                let rid = r["id"].as_str().unwrap_or("");
                let method = r["method"].as_str().unwrap_or("");
                let subpath = r["subpath"].as_str().unwrap_or("/");
                let status = r["status"].as_u64().map_or_else(|| "---".to_owned(), |s| s.to_string());
                let ms = r["duration_ms"].as_u64().unwrap_or(0);
                let replay = if r["is_replay"].as_bool().unwrap_or(false) { " [reenvio]" } else { "" };
                let _ = writeln!(out, "{rid}\t{status}\t{method} {subpath}\t{ms}ms{replay}");
            }
            0
        }
        "clear" => {
            let Some(id) = clean.get(1) else {
                let _ = writeln!(err, "erro: informe o id do webhook\n{USAGE}");
                return 2;
            };
            let path = format!("/api/webhooks/{}/requests", path_segment(id));
            match call("DELETE", &path, None, err) {
                Ok(raw) => {
                    if as_json {
                        let _ = writeln!(out, "{}", String::from_utf8_lossy(&raw));
                    } else {
                        let _ = writeln!(out, "Inspetor do webhook {id} limpo.");
                    }
                    0
                }
                Err(code) => code,
            }
        }
        "replay" => {
            let (Some(id), Some(req_id)) = (clean.get(1), clean.get(2)) else {
                let _ = writeln!(err, "erro: informe <webhook_id> <request_id>\n{USAGE}");
                return 2;
            };
            let path = format!("/api/webhooks/{}/requests/{}/replay", path_segment(id), path_segment(req_id));
            let raw = match call("POST", &path, Some(json!({})), err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(val) = parse(&raw) else { return unreadable(err, &path); };
            if as_json {
                let _ = writeln!(out, "{val}");
            } else {
                let req = &val["request"];
                let _ = writeln!(
                    out,
                    "Reenviado como {} -> status {} ({} ms)",
                    req["id"].as_str().unwrap_or(""),
                    req["status"].as_u64().map_or_else(|| "---".to_owned(), |s| s.to_string()),
                    req["duration_ms"].as_u64().unwrap_or(0)
                );
            }
            0
        }
        other => {
            let _ = writeln!(err, "erro: subcomando desconhecido '{other}'\n{USAGE}");
            2
        }
    }
}
