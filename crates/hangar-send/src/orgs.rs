//! `--empresa` e `--pedir-par`: consulta colegas da empresa no Hangar Connect e envia pedido de
//! pareamento em modo só leitura (aceite sempre pelo colega no app).
use std::io::Write;

use serde_json::json;

use crate::{Ctx, identity, parse, path_segment, unreadable};

const LIST_USAGE: &str = "uso: hangar-send --empresa [--org <slug>] [--json]";
const PAIR_USAGE: &str = "uso: hangar-send --pedir-par <@conta> [--org <slug>] [nota...]";

struct ListArgs {
    org: Option<String>,
    as_json: bool,
}

struct PairRequestArgs {
    member: String,
    org: Option<String>,
    note: Option<String>,
}

fn parse_list_args(args: &[String]) -> Result<ListArgs, String> {
    let mut org = None;
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--org" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| format!("erro: --org precisa de um slug\n{LIST_USAGE}"))?;
                org = Some(value.trim().to_ascii_lowercase());
            }
            "--json" => as_json = true,
            other => return Err(format!("erro: argumento desconhecido '{other}'\n{LIST_USAGE}")),
        }
        i += 1;
    }
    Ok(ListArgs { org, as_json })
}

fn parse_pair_args(args: &[String]) -> Result<PairRequestArgs, String> {
    let mut member: Option<String> = None;
    let mut org: Option<String> = None;
    let mut note_parts: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--org" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| format!("erro: --org precisa de um slug\n{PAIR_USAGE}"))?;
                org = Some(value.trim().to_ascii_lowercase());
            }
            flag if flag.starts_with("--") && member.is_none() => {
                return Err(format!("erro: flag desconhecida '{flag}'\n{PAIR_USAGE}"));
            }
            token => {
                if member.is_none() {
                    member = Some(token.trim().to_owned());
                } else {
                    note_parts.push(token);
                }
            }
        }
        i += 1;
    }
    let member = member.filter(|m| !m.is_empty()).ok_or_else(|| PAIR_USAGE.to_owned())?;
    let note = (!note_parts.is_empty()).then(|| note_parts.join(" "));
    Ok(PairRequestArgs { member, org, note })
}

pub(crate) fn list(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let parsed = match parse_list_args(args) {
        Ok(v) => v,
        Err(msg) => {
            let _ = writeln!(err, "{msg}");
            return 2;
        }
    };
    let me = identity::me(cx, true, err);
    let session_headers: Vec<(&str, String)> = if me != "cli" {
        vec![("X-Hangar-Session", me)]
    } else {
        Vec::new()
    };
    let local = cx.local();
    let get = |path: &str, err: &mut dyn Write| -> Result<Vec<u8>, u8> {
        if session_headers.is_empty() {
            cx.api(&local, "GET", path, None, err)
        } else {
            crate::http::report(&local, cx.fetch_with(&local, "GET", path, None, &session_headers), err)
        }
    };
    let raw_profile = match get("/api/orgs/profile", err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(profile) = parse(&raw_profile) else {
        return unreadable(err, "/api/orgs/profile");
    };
    let my_account = profile["account"].as_str().unwrap_or("");
    let raw = match get("/api/orgs", err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(value) = parse(&raw) else {
        return unreadable(err, "/api/orgs");
    };
    let mut orgs = value["orgs"].as_array().cloned().unwrap_or_default();
    if let Some(slug) = parsed.org.as_deref() {
        orgs.retain(|o| o["slug"].as_str() == Some(slug));
        if orgs.is_empty() {
            let _ = writeln!(err, "erro: você não participa da empresa '{slug}'");
            return 1;
        }
    }
    let mut enriched = Vec::with_capacity(orgs.len());
    for mut org in orgs {
        if let Some(slug) = org["slug"].as_str() {
            let mpath = format!("/api/orgs/{}/members", path_segment(slug));
            let mraw = match get(&mpath, err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(mval) = parse(&mraw) else {
                return unreadable(err, &mpath);
            };
            let Some(members) = mval.get("members").cloned() else {
                return unreadable(err, &mpath);
            };
            org["members"] = members;
        }
        enriched.push(org);
    }
    if parsed.as_json {
        let out_val = json!({
            "account": my_account,
            "display_name": profile["display_name"].as_str(),
            "orgs": enriched,
        });
        let _ = writeln!(out, "{}", serde_json::to_string_pretty(&out_val).unwrap_or_default());
        return 0;
    }
    if enriched.is_empty() {
        let _ = writeln!(out, "Você ainda não participa de nenhuma empresa no Hangar Connect.");
        return 0;
    }
    for org in enriched {
        let name = org["name"].as_str().unwrap_or("");
        let slug = org["slug"].as_str().unwrap_or("");
        let role = org["role"].as_str().unwrap_or("member");
        let _ = writeln!(out, "{name} ({slug}) [{role}]");
        if let Some(members) = org["members"].as_array() {
            for m in members {
                let account = m["account"].as_str().unwrap_or("");
                let display = m["display_name"].as_str().map(str::trim).filter(|s| !s.is_empty());
                let online = m["online"].as_bool().unwrap_or(false);
                let is_self = !my_account.is_empty() && account == my_account;
                let status = if online { "online" } else { "offline" };
                let label = match display {
                    Some(d) => format!("{d} (@{account})"),
                    None => format!("@{account}"),
                };
                let me_tag = if is_self { " (você)" } else { "" };
                let _ = writeln!(out, "  - {label}{me_tag} — {status}");
            }
        }
    }
    0
}

pub(crate) fn pair_request(cx: &Ctx, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let parsed = match parse_pair_args(args) {
        Ok(v) => v,
        Err(msg) => {
            let _ = writeln!(err, "{msg}");
            return 2;
        }
    };
    let me = identity::me(cx, true, err);
    if me == "cli" {
        let _ = writeln!(err, "erro: --pedir-par precisa rodar dentro de uma sessão ativa do Hangar");
        return 1;
    }
    let org_slug = match parsed.org {
        Some(slug) => slug,
        None => {
            let session_headers = [("X-Hangar-Session", me.clone())];
            let local = cx.local();
            let raw = match crate::http::report(&local, cx.fetch_with(&local, "GET", "/api/orgs", None, &session_headers), err) {
                Ok(raw) => raw,
                Err(code) => return code,
            };
            let Some(value) = parse(&raw) else {
                return unreadable(err, "/api/orgs");
            };
            let slugs: Vec<String> = value["orgs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["slug"].as_str().map(str::to_owned))
                .collect();
            match hangar_org::select_org_slug(None, &slugs) {
                Ok(slug) => slug,
                Err(e) => {
                    let _ = writeln!(err, "erro: {e}");
                    return 1;
                }
            }
        }
    };
    let to_account = parsed.member.trim().trim_start_matches('@').to_ascii_lowercase();
    let mut body = json!({
        "org": org_slug,
        "to_account": to_account,
    });
    if let Some(note) = parsed.note {
        body["note"] = json!(note);
    }
    let path = format!("/api/sessions/{}/org-pair-request", path_segment(&me));
    let payload = body.to_string();
    let raw = match cx.api(&cx.local(), "POST", &path, Some(&payload), err) {
        Ok(raw) => raw,
        Err(code) => return code,
    };
    let Some(value) = parse(&raw) else {
        return unreadable(err, &path);
    };
    let id = value["id"].as_str().unwrap_or("");
    let _ = writeln!(out, "pedido de par (só leitura) enviado para @{to_account} (id: {id}); aguardando aceite no app");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_and_pair_args() {
        let list = parse_list_args(&["--org".into(), "ACME".into(), "--json".into()]).unwrap();
        assert_eq!(list.org.as_deref(), Some("acme"));
        assert!(list.as_json);

        let pair = parse_pair_args(&["@jefferson".into(), "--org".into(), "acme".into(), "revisar".into(), "contrato".into()]).unwrap();
        assert_eq!(pair.member, "@jefferson");
        assert_eq!(pair.org.as_deref(), Some("acme"));
        assert_eq!(pair.note.as_deref(), Some("revisar contrato"));
    }

    #[test]
    fn rejects_missing_member_for_pair_request() {
        assert!(parse_pair_args(&[]).is_err());
        assert!(parse_pair_args(&["--org".into(), "acme".into()]).is_err());
    }
}
