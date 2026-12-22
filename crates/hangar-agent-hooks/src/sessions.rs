//! A lista das sessões vivas no contexto de cada prompt, dentro do `nav-hook`. O `ListAgents` nativo
//! batiza as sessões pelo diretório (`hangar-2f`, `tmp-03`), nomes que a pessoa nunca vê; com os nomes
//! reais no prompt, o recado vai para a sessão que ela citou. Tudo local (sidecars e a listagem do
//! `tmux`): servidor fora do ar não atrasa prompt nenhum.
//!
//! No Claude a lista inteira vai uma vez por conversa e de novo depois de compactar; nos outros prompts vai só
//! o que mudou, porque cada cópia fica no contexto e é relida a cada resposta.
use crate::nav::{self, Panes};
use crate::{Context, input};
use hangar_core::pycompat::{py, truthy};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;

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
    let lines: BTreeMap<String, String> = live.into_iter().map(|(name, cwd)| {
        let you = if me.as_deref() == Some(name.as_str()) { " (você)" } else { "" };
        let cwd = if cwd.is_empty() { String::new() } else { format!(" — {cwd}") };
        let line = format!("- {name}{you}{cwd}");
        (name, line)
    }).collect();
    unsent(stdin, context, crate::ROSTER, &lines, full, changes)
}

fn full(lines: &Lines) -> String {
    format!("{HEADER}\n{}", lines.values().map(String::as_str).collect::<Vec<_>>().join("\n"))
}

type Lines = BTreeMap<String, String>;

/// O que esta conversa ainda não recebeu de `lines`, com a marca em `~/.hangar/<folder>/`. Só no Claude, que avisa a
/// compactação (`forget`): nos outros o texto inteiro vai sempre, senão sumiria com o resumo. Lista vazia sem nada
/// enviado antes não diz nada.
pub(crate) fn unsent(
    stdin: &[u8], context: &Context, folder: &str, lines: &Lines, full: fn(&Lines) -> String, changes: fn(&Lines, &Lines) -> String,
) -> Option<String> {
    let whole = || (!lines.is_empty()).then(|| full(lines));
    let event = input::parse(&input::decode(stdin))?;
    let sid = event.get("session_id").filter(|_| context.var("CP_PROVIDER") == Some("claude"));
    let (Some(sid), Some(base)) = (sid, roster_base(context)) else { return whole() };
    let Some(key) = input::file_key(sid) else { return whole() };
    let sent: Option<Lines> = hangar_core::fs::read_replaced(&base.join(folder).join(format!("{key}.json"))).ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if sent.as_ref().map_or(lines.is_empty(), |sent| sent == lines) {
        return None;
    }
    // Sem a marca nova, a velha sai junto: a próxima diferença sairia contra uma lista que a conversa já não tem. Só a
    // desta linha: a outra segue valendo.
    if crate::state::marker(context, &base, folder, sid, &serde_json::json!(lines)).is_none() {
        remove_marker(context, &base, folder, key);
        return whole();
    }
    match (sent.filter(|sent| !sent.is_empty()), whole()) {
        (Some(sent), Some(all)) => Some(Some(changes(&sent, lines)).filter(|text| text.len() < all.len()).unwrap_or(all)),
        (Some(sent), None) => Some(changes(&sent, lines)),
        (None, whole) => whole,
    }
}

fn changes(sent: &Lines, lines: &Lines) -> String {
    let mut text = "[hangar] Mudou na lista de sessões vivas (o resto dela segue igual):".to_owned();
    for (_, line) in lines.iter().filter(|(name, line)| sent.get(*name) != Some(*line)) {
        text.push('\n');
        text.push_str(line);
    }
    let closed: Vec<&str> = sent.keys().filter(|name| !lines.contains_key(*name)).map(String::as_str).collect();
    if !closed.is_empty() {
        text.push_str(&format!("\nSaíram: {}", closed.join(", ")));
    }
    text
}

/// O contexto da conversa recomeçou (compactação, `/clear`, abertura): o próximo prompt leva a lista de sessões e a
/// linha de integrações inteiras.
pub(crate) fn forget(context: &Context, sid: &Value) {
    let (Some(base), Some(key)) = (roster_base(context), input::file_key(sid)) else { return };
    for folder in [crate::ROSTER, crate::INTEGRATIONS_SENT, crate::NIGHT_SENT] {
        remove_marker(context, &base, folder, key);
    }
}

fn remove_marker(context: &Context, base: &std::path::Path, folder: &str, key: &str) {
    if let Err(error) = std::fs::remove_file(base.join(folder).join(format!("{key}.json")))
        && error.kind() != ErrorKind::NotFound
    {
        crate::log::record(context, crate::state::LOG, &format!("{folder} não apagado ({error})"));
    }
}

fn roster_base(context: &Context) -> Option<PathBuf> {
    context.home.as_ref().map(|home| home.join(".hangar"))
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
