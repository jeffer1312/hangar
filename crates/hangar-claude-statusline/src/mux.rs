//! A sessão do multiplexador (= endereço no hangar-send) e o chip de pareamento. O nome atual sai
//! do spec da sessão (`~/.hangar/session-specs/<CP_SESSION_KEY>.json`), que a troca de nome
//! regrava; sem chave ou sem spec, do próprio multiplexador.
use serde_json::Value;

use crate::context::Context;
use crate::{files, js};

/// ` 📟 sessão` e, pareada, ` 🤝 pares`; vazio fora do multiplexador.
pub(crate) fn segment(ctx: &Context) -> String {
    if ctx.var("TMUX").is_none() || ctx.var("TMUX_PANE").is_none() {
        return String::new();
    }
    let Some(name) = session_name(ctx) else { return String::new() };
    let mut segment = format!(" \x1b[95m📟 {name}\x1b[0m");
    if let Some(peers) = peers(ctx, &name) {
        segment.push_str(&format!(" \x1b[93m🤝 {peers}\x1b[0m"));
    }
    segment
}

fn session_name(ctx: &Context) -> Option<String> {
    spec_name(ctx).or_else(|| multiplexer_name(ctx)).map(|name| name.trim().to_owned()).filter(|name| !name.is_empty())
}

fn spec_name(ctx: &Context) -> Option<String> {
    let key = ctx.var("CP_SESSION_KEY").filter(|key| key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))?;
    let spec = files::read_json(&ctx.home.as_ref()?.join(".hangar").join("session-specs").join(format!("{key}.json")))?;
    spec.get("name")?.as_str().map(str::to_owned)
}

#[cfg(not(windows))]
fn multiplexer_name(ctx: &Context) -> Option<String> {
    let mut command = std::process::Command::new("tmux");
    command.args(["display-message", "-p", "-t", ctx.var("TMUX_PANE")?, "#S"]);
    crate::spawn::output(command, std::time::Duration::from_secs(1))
}

/// No psmux cada sessão tem o seu servidor, cujo pid está no `TMUX`; a lista dos servidores liga
/// pid a nome sem abrir `tmux.exe`.
#[cfg(windows)]
fn multiplexer_name(ctx: &Context) -> Option<String> {
    let pid = hangar_psmux::pane_server_pid(ctx.var("TMUX")?)?;
    let dir = hangar_psmux::data_dir(|key| ctx.var(key).map(std::ffi::OsString::from))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let listing = hangar_psmux::list_panes(&dir, "#{pid} #{session_name}", deadline).ok()?;
    session_of_server(&listing.text, pid)
}

#[cfg(any(windows, test))]
pub(crate) fn session_of_server(listing: &str, pid: u32) -> Option<String> {
    listing.lines().find_map(|line| {
        let (server, name) = line.trim_end().split_once(' ')?;
        (server.parse::<u32>().ok()? == pid).then(|| name.to_owned())
    })
}

/// `<config>/.hangar-pair/<sessão>.json`: grupo `{peers: [...]}`, legado 1:1 `{peer}`.
fn peers(ctx: &Context, name: &str) -> Option<String> {
    if name.contains(['/', '\\']) {
        return None;
    }
    let pair = files::read_json(&ctx.config_dir()?.join(".hangar-pair").join(format!("{name}.json")))?;
    let list = match pair.get("peers").filter(|peers| js::truthy(peers)) {
        Some(Value::Array(peers)) => peers.clone(),
        Some(_) => return None,
        None => pair.get("peer").filter(|peer| js::truthy(peer)).map(|peer| vec![peer.clone()]).unwrap_or_default(),
    };
    (!list.is_empty()).then(|| js::join(&list, ","))
}
