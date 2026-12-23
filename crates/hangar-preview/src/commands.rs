//! Cada verbo do script: `open`, `list`, `tab`, os verbos do app, `batch`, `folha` e o repasse do Jev ao Node.
use std::io::Read;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use hangar_nav_client as nav;
use regex::Regex;
use serde_json::{Value, json};

use crate::identity::session_name;
use crate::text::{absolute, js_str, parse_batch, tab_verb, without_token};
use crate::transport::{self, Reply, app_gone, backend, call, call_server, cause, local_app, require_token, segment};
use crate::{Cx, Fail, HELP, sheet};

/// Os verbos que só o Node atende: o laço do Jev mora em `shell/jev_objetivo.cjs`.
const JEV_VERBS: [&str; 2] = ["objetivo", "confere"];
const CDP: &str = "http://127.0.0.1:9223";

static UNSAFE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}_]+").expect("expressão fixa"));
static SHOT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+\.png$").expect("expressão fixa"));
static FILE_FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([/~]|[A-Za-z]:[\\/]|\\\\)").expect("expressão fixa"));

pub(crate) fn run(cx: &Cx<'_>, input: &mut dyn Read) -> Result<u8, Fail> {
    crate::args::check(&cx.flags, &cx.external)?;
    let Some(verb) = cx.pos.first().map(String::as_str).filter(|verb| !verb.is_empty() && !matches!(*verb, "help" | "--help")) else {
        cx.say(HELP.trim_end_matches('\n'));
        return Ok(0);
    };
    if JEV_VERBS.contains(&verb) { return jev(cx); }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()
        .map_err(|e| Fail::new(format!("não consegui preparar o cliente HTTP: {e}")))?;
    runtime.block_on(async {
        match verb {
            "open" => open(cx).await,
            "list" => list(cx).await,
            "tab" => {
                prepare(cx).await?;
                let key = target_key(cx)?;
                let (verb, args) = tab_verb(&cx.pos[1..]);
                command(cx, key.as_deref(), &verb, &args, cx.flags.tab()).await
            }
            "batch" => batch(cx, input).await,
            "folha" => sheet(cx),
            _ if server_verb(verb) => app_verb(cx, verb).await,
            _ => Err(Fail::new(format!("comando desconhecido: {verb} (vale open|list|snapshot|click|fill|type|press|hover|wait|goto|back|\
                reload|dialog|eval|tema|layout|console|network|text|url|shot|folha|tab|downloads|confere|objetivo|close|batch)"))),
        }
    })
}

/// Os verbos que o app atende direto; os `tab-*` só chegam pelo `tab`.
fn server_verb(verb: &str) -> bool { nav::VERBS.iter().any(|known| *known == verb && !known.starts_with("tab-")) }

/// Antes de um verbo do navegador: em qual app ele roda. Lido uma vez: o app que abre no meio do comando não rouba um
/// `batch` em curso.
async fn prepare(cx: &Cx<'_>) -> Result<(), Fail> {
    if !cx.external.is_empty() { return Ok(()); }
    let name = session_name(cx);
    let seen = transport::last_seen_elsewhere(cx, name.as_deref()).await;
    let home = &cx.inv.home;
    let remote = transport::remote_from(seen, local_app(cx)?, || nav::local_app_dead(home),
        || nav::local_focus(home, name.as_deref().unwrap_or("null")));
    cx.remote.set(remote);
    Ok(())
}

/// A chave do navegador: a do sidecar desta máquina, o nome quando ele está em outra, nenhuma com `--cdp`.
fn target_key(cx: &Cx<'_>) -> Result<Option<String>, Fail> {
    if !cx.external.is_empty() { return Ok(None); }
    let name = session_name(cx);
    if cx.remote.get() {
        return name.map(Some).ok_or_else(|| Fail::new("não deu para identificar esta sessão — use --sessao <nome>"));
    }
    let all = nav::sidecars(&cx.inv.home);
    if all.is_empty() { return Err(Fail::new("nenhum navegador aberto em nenhuma sessão (abra o seu com: hangar-preview open <url>)")); }
    let alive = || all.iter().map(|sc| format!("  {}  {}", js_str(&sc["chave"]), without_token(&js_str(&sc["url"])))).collect::<Vec<_>>().join("\n");
    let Some(name) = name else {
        return Err(Fail::new(format!("não deu para identificar esta sessão — use --sessao <nome>. Vivos:\n{}", alive())));
    };
    let found: Vec<&Value> = all.iter().filter(|sc| sc["chave"].as_str().is_some_and(|k| k == name || k.ends_with(&format!("::{name}")))).collect();
    match found.as_slice() {
        [one] => {
            *cx.open_url.borrow_mut() = js_str(&one["url"]);
            Ok(one["chave"].as_str().map(str::to_owned))
        }
        [] => Err(Fail::new(format!("a sessão \"{name}\" não tem navegador aberto (abra com: hangar-preview open <url>). Vivos:\n{}", alive()))),
        many => Err(Fail::new(format!("\"{name}\" existe em mais de um servidor — use a chave completa:\n{}",
            many.iter().map(|sc| format!("  {}", js_str(&sc["chave"]))).collect::<Vec<_>>().join("\n")))),
    }
}

async fn command(cx: &Cx<'_>, key: Option<&str>, verb: &str, args: &[String], tab: Option<i64>) -> Result<u8, Fail> {
    if matches!(verb, "goto" | "tab-new") && let Some(file) = args.first().and_then(|arg| html_file(cx, arg)) {
        return Err(Fail::new(format!("arquivo .html abre na aba ativa, fora do batch: hangar-preview open {file}")));
    }
    let Reply { text, code } = call(cx, key, verb, args, tab).await?;
    cx.say(&without_token(&text));
    Ok(code)
}

/// `goto` que o `open` atende: arquivo `.html`, ou sessão conhecida sem navegador aberto nesta máquina.
fn goto_opens(cx: &Cx<'_>) -> bool {
    if !cx.external.is_empty() || cx.flags.tab().is_some() { return false; }
    let Some(url) = cx.pos.get(1).filter(|url| !url.is_empty()) else { return false };
    html_file(cx, url).is_some() || (!cx.remote.get() && session_name(cx).is_some_and(|name| nav::goto_opens(&cx.inv.home, &name)))
}

/// O arquivo `.html` citado no `open`, absoluto contra a pasta do agente; `None` para endereço.
fn html_file(cx: &Cx<'_>, arg: &str) -> Option<String> {
    let path = absolute(&cx.inv.cwd, arg);
    (nav::is_html(&path) && path.is_file()).then(|| path.to_string_lossy().into_owned())
}

async fn app_verb(cx: &Cx<'_>, verb: &str) -> Result<u8, Fail> {
    let first = cx.pos.get(1).filter(|arg| !arg.is_empty());
    if verb == "eval" && first.is_none() { return Err(Fail::new("eval precisa de um trecho JS: hangar-preview eval 'document.title'")); }
    if verb == "upload" && first.is_none() { return Err(Fail::new("upload precisa de arquivo: hangar-preview upload <alvo> <arquivo...>")); }
    prepare(cx).await?;
    if verb == "goto" && goto_opens(cx) { return open(cx).await; }
    let key = target_key(cx)?;
    let mut args = cx.pos[1..].to_vec();
    // Sempre absoluto, contra a pasta do agente: relativo gravaria onde o app subiu, não onde o agente vai procurar.
    if verb == "shot" {
        // Um arquivo por shot: a `folha` precisa da sequência. `shot --max 1568` sem caminho: o caminho padrão entra na frente.
        if args.first().is_none_or(|arg| arg.is_empty() || arg.starts_with("--")) {
            let dir = shots_dir(cx);
            std::fs::create_dir_all(&dir).map_err(|e| Fail::new(format!("pasta dos prints {}: {e}", dir.display())))?;
            args.insert(0, dir.join(format!("{}.png", now_ms())).to_string_lossy().into_owned());
        } else {
            args[0] = absolute(&cx.inv.cwd, &args[0]).to_string_lossy().into_owned();
        }
    }
    if verb == "upload" { resolve_upload(cx, &mut args); }
    command(cx, key.as_deref(), verb, &args, cx.flags.tab()).await
}

/// Arquivo relativo do `upload` vale contra a pasta do agente; o alvo vai como veio. `@eN` e `css=` são sempre alvo;
/// fora deles, o primeiro é arquivo quando é absoluto, quando é o único ou quando existe aqui.
fn resolve_upload(cx: &Cx<'_>, args: &mut [String]) {
    let Some(first) = args.first() else { return };
    let is_target = first.starts_with("@e") && first.len() > 2 && first[2..].bytes().all(|b| b.is_ascii_digit()) || first.starts_with("css=");
    let no_target = !is_target && (args.len() == 1 || FILE_FIRST.is_match(first) || absolute(&cx.inv.cwd, first).is_file());
    for arg in args.iter_mut().skip(usize::from(!no_target)) {
        if !arg.starts_with('~') { *arg = absolute(&cx.inv.cwd, arg).to_string_lossy().into_owned(); }
    }
}

/// A mesma pasta da tool `browser` do MCP: um lugar só de prints por sessão, que o app do celular serve.
fn shots_dir(cx: &Cx<'_>) -> PathBuf {
    let name = session_name(cx).unwrap_or_else(|| "nav".into());
    nav::nav_dir(&cx.inv.home).join("shots").join(UNSAFE_NAME.replace_all(&name, "-").as_ref())
}

async fn open(cx: &Cx<'_>) -> Result<u8, Fail> {
    if !cx.external.is_empty() { return Err(Fail::new("open nao vale com --cdp: a pagina ja esta aberta no app de fora; navegue com goto <url>")); }
    let Some(url) = cx.pos.get(1).filter(|url| !url.is_empty()) else {
        return Err(Fail::new("open precisa de uma url: hangar-preview open localhost:3000"));
    };
    let file = html_file(cx, url);
    let url = file.as_ref().unwrap_or(url);
    let Some(name) = session_name(cx) else { return Err(Fail::new("não deu para identificar esta sessão — use --sessao <nome>")) };
    prepare(cx).await?;
    if cx.remote.get() {
        // O app de quem usa a sessão só responde com o navegador pronto: a espera é a resposta do servidor.
        let Reply { text, code } = call_server(cx, &name, "open", std::slice::from_ref(url), cx.flags.tab()).await?;
        if code != 0 { return Err(Fail::new(without_token(text.strip_prefix("erro: ").unwrap_or(&text)))); }
        let ready = parsed(text.strip_prefix("ok: ").unwrap_or(&text));
        cx.say(&format!("ok: navegador de \"{name}\" pronto em {} (no app desktop de quem usa a sessão, em outra máquina)", without_token(&ready)));
        return Ok(0);
    }
    let token = require_token(cx)?;
    let since = now_ms();
    let before = nav::url_before(&cx.inv.home, &name);
    let sent = cx.http.post(format!("{}/api/sessions/{}/nav", backend(cx), segment(&name))).bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json").body(json!({"url": url}).to_string()).send().await
        .map_err(|e| Fail::new(format!("o servidor do Hangar desta máquina não respondeu ({})", cause(&e))))?;
    let status = sent.status().as_u16();
    if status == 404 { return Err(Fail::new(format!("a sessão \"{name}\" não existe no backend"))); }
    if !sent.status().is_success() {
        return Err(Fail::new(format!("o backend recusou: {status} {}", sent.text().await.unwrap_or_default())));
    }
    // Volta só com o navegador pronto: o verbo seguinte ao `open` falhava com "nenhum navegador aberto".
    match nav::wait_ready(&cx.http, &cx.inv.home, &name, since, before.as_deref(), url).await {
        Ok(ready) => {
            cx.say(&format!("ok: navegador de \"{name}\" pronto em {} (o painel só aparece na tela do usuário quando ele abrir esta sessão)",
                without_token(&ready)));
            Ok(0)
        }
        Err(nav::Unavailable(_, Some("desktop_app_closed" | "desktop_app_dead"))) => Err(app_gone(cx)),
        // O texto do MCP não diz a sessão; o do CLI dizia.
        Err(nav::Unavailable(text, Some("browser_not_ready_no_record" | "browser_not_ready_stale_record" | "browser_not_ready_url_failed"))) => Err(Fail::new(without_token(
            &text.replacen("o navegador não ficou pronto", &format!("o navegador de \"{name}\" não ficou pronto"), 1)))),
        Err(nav::Unavailable(text, _)) => Err(Fail::new(without_token(&text))),
    }
}

async fn list(cx: &Cx<'_>) -> Result<u8, Fail> {
    if cx.external.is_empty() && !local_app(cx)? {
        // Os navegadores emprestados pelo app de outra máquina: quem guarda o estado deles é o servidor.
        cx.remote.set(true);
        let name = session_name(cx).unwrap_or_else(|| "list".into());
        let Reply { text, .. } = call_server(cx, &name, "list", &[], cx.flags.tab()).await?;
        cx.say(&without_token(&text));
        return Ok(0);
    }
    let sidecars = nav::sidecars(&cx.inv.home);
    // O app nativo grava o pid do dono no sidecar; o do Electron só se confere pelo alvo na porta 9223.
    let targets = if sidecars.iter().any(|sc| !truthy_pid(&sc["pid"])) { electron_targets(cx).await? } else { Vec::new() };
    let lines: Vec<String> = sidecars.iter().map(|sc| {
        let alive = if truthy_pid(&sc["pid"]) {
            sc["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok())
                .is_some_and(|pid| hangar_core::terminal_process::pid_alive(pid).unwrap_or(false))
        } else {
            targets.iter().any(|t| (truthy_pid(&sc["targetId"]) && t["id"] == sc["targetId"]) || t["url"] == sc["url"])
        };
        let url = without_token(&js_str(&sc["url"]));
        let tabs = sc["abas"].as_array().filter(|tabs| tabs.len() > 1)
            .map(|tabs| format!("  (aba {} de {})", js_str_or_undefined(&sc["ativa"]), tabs.len())).unwrap_or_default();
        let state = if alive { "vivo".to_owned() } else { format!("MORTO (reabra com: hangar-preview open {url})") };
        format!("{}  {url}  {state}{tabs}", js_str(&sc["chave"]))
    }).collect();
    cx.say(&if lines.is_empty() { "nenhum navegador registrado".to_owned() } else { lines.join("\n") });
    Ok(0)
}

async fn electron_targets(cx: &Cx<'_>) -> Result<Vec<Value>, Fail> {
    let gone = || Fail::new("o shell do hangar não está no ar (9223 não responde). O navegador embutido vive no app desktop.");
    let response = cx.http.get(format!("{CDP}/json/list")).send().await.map_err(|_| gone())?;
    let list: Value = serde_json::from_str(&response.text().await.map_err(|_| gone())?).map_err(|_| gone())?;
    Ok(list.as_array().cloned().unwrap_or_default())
}

async fn batch(cx: &Cx<'_>, input: &mut dyn Read) -> Result<u8, Fail> {
    prepare(cx).await?;
    let key = target_key(cx)?;
    let mut raw = Vec::new();
    input.read_to_end(&mut raw).map_err(|e| Fail::new(format!("não deu para ler o stdin: {e}")))?;
    // Para na PRIMEIRA linha que falhar: seguir depois de um `click` que não achou o alvo faz o próximo `type` (ex.:
    // senha) digitar no que estiver com foco.
    for (i, line) in parse_batch(&String::from_utf8_lossy(&raw)).into_iter().enumerate() {
        // `--aba` sem número cairia calado na aba ativa, que é o desastre que este batch evita.
        let tab = match line.tab {
            None => cx.flags.tab(),
            Some(Some(tab)) => Some(tab),
            Some(None) => return Err(Fail::new(format!("--aba precisa do numero da aba (linha {}: {})", i + 1, line.verb))),
        };
        let mut args = line.args;
        if line.verb == "upload" { resolve_upload(cx, &mut args); }
        let code = command(cx, key.as_deref(), &line.verb, &args, tab).await?;
        if code != 0 {
            cx.warn(&format!("hangar-preview: batch parou na linha {} ({})\n", i + 1, line.verb));
            return Ok(code);
        }
    }
    Ok(0)
}

/// Os shots sem nome desde a última folha, numa grade. O marcador guarda o carimbo do último shot incluído: mtime de
/// baixa resolução perderia shots.
fn sheet(cx: &Cx<'_>) -> Result<u8, Fail> {
    let dir = shots_dir(cx);
    let mark = dir.join(".ultima-folha");
    let since: f64 = std::fs::read_to_string(&mark).ok().and_then(|t| t.trim().parse().ok()).filter(|n: &f64| n.is_finite()).unwrap_or(0.0);
    let mut shots: Vec<(u128, String)> = std::fs::read_dir(&dir).map(|entries| entries.flatten()
        .filter_map(|e| e.file_name().into_string().ok()).filter(|name| SHOT_NAME.is_match(name))
        .filter_map(|name| Some((name.trim_end_matches(".png").parse::<u128>().ok()?, name)))
        .filter(|(stamp, _)| (*stamp as f64) > since).collect()).unwrap_or_default();
    shots.sort();
    let Some((last, _)) = shots.last().cloned() else {
        return Err(Fail::new("nenhum shot novo desde a última folha (tire com: hangar-preview shot)"));
    };
    let files: Vec<PathBuf> = shots.iter().map(|(_, name)| dir.join(name)).collect();
    for out in sheet::build(&files, &dir, &cx.inv.cwd).map_err(Fail::new)? {
        cx.say(&format!("ok: {}", out.display()));
    }
    std::fs::write(&mark, last.to_string()).map_err(|e| Fail::new(format!("não deu para gravar {}: {e}", mark.display())))?;
    Ok(0)
}

/// `objetivo` e `confere` pelo Node, com os mesmos argumentos, a mesma saída e o mesmo código.
fn jev(cx: &Cx<'_>) -> Result<u8, Fail> {
    let Some(root) = &cx.inv.root else {
        return Err(Fail::new("objetivo e confere rodam pelo scripts/hangar-preview-jev.cjs, e a raiz do Hangar não veio (o atalho passa --root)"));
    };
    let mut script = root.join("scripts").join("hangar-preview-jev.cjs");
    // Volta de versão: a raiz anterior ainda tem o script Node inteiro no lugar do atalho.
    let old = root.join("scripts").join("hangar-preview");
    if !script.is_file() && std::fs::read(&old).is_ok_and(|raw| raw.starts_with(b"#!/usr/bin/env node")) { script = old; }
    match cx.host.node(&script, &cx.inv.args) {
        Ok(code) => Ok(u8::try_from(code).unwrap_or(1)),
        Err(error) => Err(Fail::new(format!("o Node não rodou ({error}): objetivo e confere precisam do node no PATH"))),
    }
}

/// O texto depois de `ok: `, sem as aspas quando o app o manda como JSON.
fn parsed(text: &str) -> String { serde_json::from_str::<Value>(text).map_or_else(|_| text.to_owned(), |value| js_str(&value)) }

/// `!pid` do script: ausente, nulo, zero e texto vazio não valem.
fn truthy_pid(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Campo ausente sai como o template do JS o escreve.
fn js_str_or_undefined(value: &Value) -> String { if value.is_null() { "undefined".into() } else { js_str(value) } }

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)) }
