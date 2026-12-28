//! Os dois caminhos de um verbo: o `/cmd` do app desktop desta máquina (porta e token em `~/.hangar/nav/_srv.json`) ou a
//! rota `browser-cmd` do servidor daqui, que o repassa ao app de outra máquina onde a sessão está aberta.
use std::error::Error as _;
use std::time::Duration;

use hangar_nav_client as nav;
use percent_encoding::utf8_percent_encode;
use serde_json::{Value, json};

use crate::text::{COMPONENT, js_str, without_token};
use crate::{Cx, Fail};

/// O que o app (ou o servidor) respondeu, com o código de saída que o script dá a essa resposta.
pub(crate) struct Reply {
    pub text: String,
    pub code: u8,
}

/// A recusa local quando o app desta máquina não atende.
pub(crate) fn app_gone(cx: &Cx<'_>) -> Fail {
    Fail::new(if cx.external.is_empty() {
        "o app desktop do Hangar nao esta rodando nesta maquina. Se ele estava reiniciando (atualizacao), tente uma vez daqui a 15 s; \
         falhou de novo, repetir nao adianta: avise o usuario que ele precisa abrir o app e siga sem o navegador embutido (agent-browser so se ele autorizar)"
    } else {
        "erro: --cdp roda dentro do app desktop do Hangar, e ele nao esta aberto nesta maquina (ou esta reiniciando): abra o app e repita"
    })
}

pub(crate) fn backend(cx: &Cx<'_>) -> String { format!("http://127.0.0.1:{}", cx.var("PORT").unwrap_or("8765")) }

pub(crate) fn segment(name: &str) -> String { utf8_percent_encode(name, COMPONENT).to_string() }

/// `CP_AUTH_TOKEN` do `~/.hangar/config/.env` ou, sem ele, do `backend/.env` da cópia do atalho. Lido uma vez: um
/// `batch` chama o servidor a cada linha.
pub(crate) fn owner_token(cx: &Cx<'_>) -> Option<String> {
    cx.token.get_or_init(|| {
        let new = cx.inv.home.join(".hangar").join("config").join(".env");
        let path = if new.exists() { new } else { cx.inv.root.as_ref()?.join("backend").join(".env") };
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        text.split('\n').find_map(|line| line.strip_prefix("CP_AUTH_TOKEN=").filter(|value| !value.is_empty()))
            .map(|value| value.trim().to_owned()).filter(|token| !token.is_empty())
    }).clone()
}

pub(crate) fn require_token(cx: &Cx<'_>) -> Result<String, Fail> {
    owner_token(cx).ok_or_else(|| Fail::new("não achei CP_AUTH_TOKEN no ~/.hangar/config/.env nem no backend/.env do repo"))
}

/// Há app desktop nesta máquina: só a falta do `_srv.json` manda o verbo a outra máquina; ilegível é recusa daqui.
pub(crate) fn local_app(cx: &Cx<'_>) -> Result<bool, Fail> {
    nav::registration(&cx.inv.home).map(|found| found.is_some()).map_err(|unreadable| Fail::new(unreadable.0))
}

/// O app de outra máquina mostrou a sessão por último (`host`: hora em ms e se ele segue ligado). Sem nome, sem token ou
/// sem resposta clara, fica o app daqui.
pub(crate) async fn last_seen_elsewhere(cx: &Cx<'_>, name: Option<&str>) -> Option<(u64, bool)> {
    let name = name?;
    let token = owner_token(cx)?;
    let unanswered = |reason: String| -> Option<(u64, bool)> {
        cx.warn(&format!("aviso: não deu para saber se o app de outra máquina mostrou a sessão ({reason}); usando o navegador desta máquina\n"));
        None
    };
    let sent = cx.http.post(format!("{}/api/sessions/{}/browser-cmd", backend(cx), segment(name))).bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json").body(json!({"verbo": "host", "args": [], "deadline_ms": 1500}).to_string())
        .timeout(Duration::from_secs(2)).send().await;
    let response = match sent {
        Ok(response) => response,
        Err(error) => return unanswered(cause(&error)),
    };
    let status = response.status().as_u16();
    if status == 409 { return None; }
    if !response.status().is_success() { return unanswered(format!("servidor respondeu {status}")); }
    let text = match response.text().await {
        Ok(text) => text,
        Err(error) => return unanswered(cause(&error)),
    };
    // A troca de navegador que o agente ainda não soube vem na linha seguinte.
    let (first, moved) = text.split_once('\n').unwrap_or((&text, ""));
    if first.starts_with("ok: host ") && !moved.trim().is_empty() { cx.warn(&format!("aviso: {}\n", moved.trim())); }
    // Servidor sem o verbo o repassa ao app de lá e volta `erro:`: sem hora, fica o app daqui. Presa ao navegador daqui
    // (`session`), também.
    let rest = first.strip_prefix("ok: host ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let ms = digits.parse().ok()?;
    Some((ms, !rest[digits.len()..].starts_with(" detached")))
}

/// O navegador fica no app que mostrou a sessão por último. App daqui caído e outro ligado com a sessão: o de lá serve; a
/// hora de um app que já desligou não substitui o daqui.
pub(crate) fn remote_from(seen: Option<(u64, bool)>, local_app: bool, local_dead: impl Fn() -> bool,
    local_focus: impl FnOnce() -> Option<u64>) -> bool {
    if !local_app { return true; }
    let Some((ms, attached)) = seen else { return false };
    (attached && local_dead()) || (ms > local_focus().unwrap_or(0) && (attached || !local_dead()))
}

/// O verbo pelo servidor desta máquina (`browser-cmd`). Uma linha no stderr por comando: quem lê sabe que o navegador
/// não é o desta máquina.
pub(crate) async fn call_server(cx: &Cx<'_>, name: &str, verb: &str, args: &[String], tab: Option<i64>) -> Result<Reply, Fail> {
    if !cx.warned_remote.replace(true) {
        cx.warn("usando o navegador do app desktop de outra máquina, onde a sessão está aberta\n");
    }
    // O prazo que o servidor espera o app; o `open` espera o navegador ficar pronto, o `login` espera a pessoa.
    let deadline = Duration::from_millis(match verb { "login" => 110_000, "open" => 20_000, _ => 45_000 });
    let token = require_token(cx)?;
    let sent = cx.http.post(format!("{}/api/sessions/{}/browser-cmd", backend(cx), segment(name))).bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json").body(nav::host_body(verb, args, tab, deadline).to_string())
        .timeout(deadline + Duration::from_secs(15)).send().await;
    let unanswered = |error: &reqwest::Error| Fail::new(format!("o servidor do Hangar desta máquina não respondeu ({})", cause(error)));
    let response = sent.map_err(|e| unanswered(&e))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| unanswered(&e))?;
    if status.is_success() {
        let code = u8::from(text.starts_with("erro:"));
        return Ok(Reply { text, code });
    }
    let detail = serde_json::from_str::<Value>(&text).ok().map(|body| body["detail"].clone()).unwrap_or(Value::Null);
    Err(Fail::new(match (status.as_u16(), detail["code"].as_str()) {
        (409, Some("browser_host_none")) => (if local_app(cx)? { nav::STALE_HOST } else { nav::NO_HOST }).to_owned(),
        (403, Some("browser_host_not_allowed")) => "o app desktop recusou usar o navegador dele".to_owned(),
        _ => match detail["msg"].as_str().filter(|msg| !msg.is_empty()) {
            Some(msg) => without_token(msg),
            None => format!("o servidor recusou: {} {}", status.as_u16(), without_token(&text)),
        },
    }))
}

/// Um verbo ao navegador: o do app daqui pelo `/cmd`, ou pelo servidor quando a sessão está em outra máquina. `key` é
/// a chave do sidecar (o nome, quando remoto); `None` com `--cdp`.
pub(crate) async fn call(cx: &Cx<'_>, key: Option<&str>, verb: &str, args: &[String], tab: Option<i64>) -> Result<Reply, Fail> {
    if cx.remote.get() { return call_server(cx, key.unwrap_or_default(), verb, args, tab).await; }
    let (port, token) = app_address(cx)?;
    let mut body = if cx.external.is_empty() {
        json!({"chave": key})
    } else {
        // O token vai só ao app local; o CDP de fora quem abre é o app, sem credencial.
        let mut body = json!({"cdp": cx.external});
        if let Some(target) = &cx.flags.target { body["alvo"] = json!(target); }
        body
    };
    body["verbo"] = json!(verb);
    body["args"] = json!(args);
    if let Some(tab) = tab { body["aba"] = json!(tab); }
    body["changes"] = json!(true);
    let sent = cx.http.post(format!("http://127.0.0.1:{port}/cmd")).bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json").body(body.to_string()).send().await;
    let reply = match sent {
        Ok(response) => {
            let ok = response.status().is_success();
            response.text().await.map(|text| (ok, text))
        }
        Err(error) => Err(error),
    };
    match reply {
        // O app responde a recusa em texto (`erro: …`); o status sozinho não basta.
        Ok((ok, text)) => {
            let code = u8::from(!ok || text.starts_with("erro:"));
            Ok(Reply { text, code })
        }
        Err(error) => {
            let why = cause(&error);
            // Porta recusada com o app de fato fora (sem `_srv.json`): o pedido não chegou a lugar nenhum e vai pelo
            // servidor. Com o arquivo presente é o app daqui reiniciando: nunca vai para outra máquina.
            if cx.external.is_empty() && why == "ECONNREFUSED" && !local_app(cx)? {
                let name = key.unwrap_or_default().rsplit("::").next().unwrap_or_default();
                return call_server(cx, name, verb, args, tab).await;
            }
            if !cx.external.is_empty() {
                return Err(Fail::new(format!("o app desktop fechou ou reiniciou no meio do comando ({why}). Espere ele voltar e repita")));
            }
            let open = cx.open_url.borrow();
            let reopen = if open.is_empty() { "hangar-preview open <url>".to_owned() } else { format!("hangar-preview open '{}'", without_token(&open)) };
            Err(Fail::new(format!("o app desktop fechou ou reiniciou no meio do comando ({why}). Espere ele voltar e reabra o navegador com: {reopen}")))
        }
    }
}

/// Porta e token do app desta máquina. Pid sem processo é recusa: a porta pode ter sido reciclada por outro programa.
fn app_address(cx: &Cx<'_>) -> Result<(String, String), Fail> {
    let record = nav::registration(&cx.inv.home).ok().flatten().filter(|record| !nav::dead_pid(record));
    let record = record.ok_or_else(|| app_gone(cx))?;
    Ok((js_str(&record["porta"]), js_str(&record["token"])))
}

/// A causa curta de uma falha de rede, no formato do Node (`ECONNREFUSED`, `TimeoutError`).
pub(crate) fn cause(error: &reqwest::Error) -> String {
    let mut source = error.source();
    while let Some(inner) = source {
        if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            return match io.kind() {
                std::io::ErrorKind::ConnectionRefused => "ECONNREFUSED".into(),
                std::io::ErrorKind::ConnectionReset => "ECONNRESET".into(),
                std::io::ErrorKind::TimedOut => "ETIMEDOUT".into(),
                _ => io.to_string(),
            };
        }
        source = inner.source();
    }
    if error.is_timeout() { "TimeoutError".into() } else { error.to_string() }
}

#[cfg(test)]
mod tests {
    use super::remote_from;

    /// Os casos do `test-hangar-preview-host.mjs` e do `list`, pela fórmula só.
    #[test]
    fn the_browser_follows_the_app_that_showed_the_session_last() {
        let dead = || true;
        let alive = || false;
        assert!(remote_from(None, false, alive, || None), "sem app aqui");
        assert!(!remote_from(None, true, dead, || None), "ninguém lá: fica a recusa daqui");
        assert!(remote_from(Some((0, true)), true, dead, || Some(10)), "daqui caído, de lá ligado mesmo sem clique");
        assert!(!remote_from(Some((1, false)), true, dead, || Some(10)), "de lá desligado não substitui o caído");
        assert!(!remote_from(Some((99, false)), true, dead, || Some(10)), "nem com uso mais novo");
        assert!(remote_from(Some((20, false)), true, alive, || Some(10)), "mostrou depois do daqui vivo");
        assert!(!remote_from(Some((5, true)), true, alive, || Some(10)), "o daqui mostrou depois");
    }
}
