//! A lista das sessões vivas no contexto de cada prompt, dentro do `nav-hook`. O `ListAgents` nativo
//! batiza as sessões pelo diretório (`hangar-2f`, `tmp-03`), nomes que a pessoa nunca vê; com os nomes
//! reais no prompt, o recado vai para a sessão que ela citou. Tudo local (sidecars e a listagem do
//! `tmux`): servidor fora do ar não atrasa prompt nenhum.
use crate::nav::{self, Panes};
use crate::{Context, input};
use hangar_core::pycompat::{py, truthy};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const HEADER: &str = "[hangar] Nomes REAIS das sessões vivas — são estes que o usuário vê e cita. O ListAgents mostra apelidos inventados a partir do diretório (a sessão `hangar-2` aparece lá como `hangar-2f`, `/tmp` vira `tmp-03`). Para falar com uma destas sessões use `hangar-send <nome> \"...\"` com o nome desta lista: o SendMessage só aceita os apelidos e recusa o nome real.";
/// Sessões de terminal do próprio Hangar, que a pessoa não abriu.
const INTERNAL: &str = "term-cp-";
/// Sessões sem terminal: Claude, Codex e Antigravity.
const SIDECARS: [&str; 3] = ["claude-headless", "codex-sessions", "antigravity-sessions"];

/// O texto da lista; `None` fora do `UserPromptSubmit`, em aviso do sistema ou sem sessão nenhuma.
pub(crate) fn text(stdin: &[u8], context: &Context, panes: &Panes<'_>) -> Option<String> {
    person_prompt(stdin)?;
    let (mut live, keys) = sidecars(context);
    let listing = panes.listing();
    let terminal = listing.into_iter().flat_map(nav::rows)
        .filter(|(_, _, hidden)| !hidden)
        .map(|(_, name, _)| py::strip(name))
        .filter(|name| !name.is_empty() && !name.starts_with(INTERNAL));
    for name in terminal {
        live.entry(name.to_owned()).or_default();
    }
    if live.is_empty() {
        return None;
    }
    let me = me(context, &keys, listing);
    let lines: Vec<String> = live.iter().map(|(name, cwd)| {
        let you = if me.as_deref() == Some(name.as_str()) { " (você)" } else { "" };
        let cwd = if cwd.is_empty() { String::new() } else { format!(" — {cwd}") };
        format!("- {name}{you}{cwd}")
    }).collect();
    Some(format!("{HEADER}\n{}", lines.join("\n")))
}

/// O prompt da pessoa; `None` fora do `UserPromptSubmit` e em aviso automático (fim de subagente, tarefa em
/// segundo plano), que não é a pessoa falando.
pub(crate) fn person_prompt(stdin: &[u8]) -> Option<String> {
    let event = input::parse(&input::decode(stdin))?;
    if event.get("hook_event_name").and_then(Value::as_str) != Some("UserPromptSubmit") {
        return None;
    }
    let prompt = nav::prompt(stdin);
    (!nav::notification(&prompt)).then_some(prompt)
}

/// O nome atual desta sessão, pela mesma regra da lista.
pub(crate) fn own_name(context: &Context, panes: &Panes<'_>) -> Option<String> {
    let (_, keys) = sidecars(context);
    me(context, &keys, panes.listing())
}

/// Nome → cwd e chave → nome das sessões sem terminal. Sidecar em escrita ou torto fica fora sem
/// esconder os outros.
fn sidecars(context: &Context) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let (mut live, mut keys) = (BTreeMap::new(), BTreeMap::new());
    let Some(home) = context.home.as_ref() else { return (live, keys) };
    for dir in SIDECARS {
        let Ok(entries) = std::fs::read_dir(home.join(".hangar").join(dir)) else { continue };
        for entry in entries.flatten() {
            let file = entry.file_name();
            let file = file.to_string_lossy();
            if !file.ends_with(".json") || file.starts_with('.') {
                continue;
            }
            let Some(Value::Object(meta)) = std::fs::read(entry.path()).ok()
                .and_then(|bytes| input::parse(std::str::from_utf8(&bytes).ok()?)) else { continue };
            let name = py::strip(&field(&meta, "name")).to_owned();
            if name.is_empty() {
                continue;
            }
            live.insert(name.clone(), field(&meta, "cwd"));
            let key = field(&meta, "key");
            if !key.is_empty() {
                keys.insert(key, name);
            }
        }
    }
    (live, keys)
}

/// O nome em `~/.hangar/session-specs/<chave>.json`; chave com outro caractere nunca vira caminho.
fn spec_name(context: &Context, key: &str) -> Option<String> {
    if !key.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_') {
        return None;
    }
    let path = context.home.as_ref()?.join(".hangar").join("session-specs").join(format!("{key}.json"));
    let Value::Object(spec) = input::parse(std::str::from_utf8(&std::fs::read(path).ok()?).ok()?)? else { return None };
    Some(py::strip(&field(&spec, "name")).to_owned()).filter(|name| !name.is_empty())
}

fn field(meta: &Map<String, Value>, name: &str) -> String {
    meta.get(name).filter(|value| truthy(value)).map(py::py_str).unwrap_or_default()
}

/// O nome ATUAL desta sessão: a chave não muda no rename, o `CP_SESSION_NAME` do nascimento sim. Chave
/// num sidecar; senão o pane único, conferido pela chave quando há uma (pelo spec da abertura e, sem
/// ele bater, pelo ambiente da sessão); pane repetido, pelo servidor do psmux. Nada resolvido: ninguém
/// é "você".
fn me(context: &Context, keys: &BTreeMap<String, String>, listing: Option<&str>) -> Option<String> {
    let key = context.var("CP_SESSION_KEY").or_else(|| context.var("HANGAR_CANO_KEY"));
    if let Some(name) = key.and_then(|key| keys.get(key)) {
        return Some(name.clone());
    }
    let listing = listing?;
    let Some(owner) = nav::pane_owner(listing, context.var("TMUX_PANE")?) else {
        // O psmux repete `%1` em toda sessão, mas cada uma tem servidor próprio: o pid dele no `TMUX`.
        let pid = psmux_pid(context.var("TMUX")?)?;
        let sessions = nav::tmux(context, &["list-sessions", "-F", "#{pid}\t#{session_name}"])?;
        return sessions.lines().filter_map(|line| line.split_once('\t'))
            .find(|(found, _)| *found == pid).map(|(_, name)| py::strip(name).to_owned());
    };
    let name = py::strip(&owner).to_owned();
    let Some(key) = key else { return Some(name) };
    // O spec da abertura acompanha o rename; confirmando o nome, poupa a segunda chamada ao `tmux`.
    if spec_name(context, key).as_deref() == Some(name.as_str()) {
        return Some(name);
    }
    let expected = format!("CP_SESSION_KEY={key}");
    let shown = nav::tmux(context, &["show-environment", "-t", &format!("={name}"), "CP_SESSION_KEY"])?;
    // Só a linha conta: o psmux ignora o alvo e lista o ambiente de todas as sessões.
    shown.lines().any(|line| line == expected).then_some(name)
}

/// `<pasta>/psmux-<pid>/<socket>,0,0`; o tmux de verdade não tem esse pedaço.
fn psmux_pid(tmux: &str) -> Option<&str> {
    let (_, tail) = tmux.split(',').next()?.rsplit_once("psmux-")?;
    let pid = tail.split(['/', '\\']).next()?;
    (!pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit())).then_some(pid)
}
