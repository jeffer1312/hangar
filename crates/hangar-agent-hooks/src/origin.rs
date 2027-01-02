//! De onde o dono mandou cada mensagem: o servidor grava no `/input` (`record`) e o `nav-hook` põe uma linha
//! no contexto do prompt (`text`). A linha vai só ao agente, como a lista de sessões; a conversa não a mostra.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Mensagens lembradas: a fila entrega bem antes de 40 mensagens novas do dono chegarem.
const KEEP: usize = 40;
/// O começo da mensagem que a identifica no prompt que o agente recebe.
const START_CHARS: usize = 80;
/// Mensagem do dono casa com registro de até um dia (a fila pode segurar uma mensagem por horas).
const MATCH_SECS: f64 = 24.0 * 3600.0;
/// Recado de outra sessão diz onde o dono falou por último, se foi há menos disso.
const LAST_SEEN_SECS: f64 = 6.0 * 3600.0;
/// As ferramentas confiam no aparelho guardado por menos tempo: o dono que volta ao terminal não passa pelo `/input`,
/// e dizer "celular" a quem está no PC custa mais que não dizer nada.
const DEVICE_SECS: f64 = 3600.0;
const FAR: &str = "Lá endereço local desta máquina (127.0.0.1, localhost) só abre pelo túnel de portas do app, e só porta que a \
    sessão listou: página, e também mockup, vai pelo `html_render`; imagem vai pelo caminho absoluto numa linha de texto da resposta.";
const OTHER_DESKTOP: &str = "Lá, endereço local desta máquina (127.0.0.1, localhost) abre pelo túnel de portas do app, \
    menos a porta do servidor do Hangar, e IP de rede não abre: mockup abre \
    no navegador da sessão pelo caminho do `.html`, e site de projeto, servido em 127.0.0.1 por um processo da sessão. Link solto na resposta não abre.";

/// Recado de outra sessão ou aviso do app (`[de: …]`, `[grupo: …]`, `[de fora: …]`, `[painel: …]`); o servidor usa a mesma.
pub use hangar_delegation::coord_marker::RELAY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client { Phone, Desktop }

impl Client {
    fn as_str(self) -> &'static str {
        match self { Self::Phone => "celular", Self::Desktop => "desktop" }
    }

    fn parse(value: &str) -> Option<Self> {
        match value { "celular" => Some(Self::Phone), "desktop" => Some(Self::Desktop), _ => None }
    }
}

fn file(home: &Path) -> PathBuf { home.join(".hangar").join("origem-mensagens.json") }

/// A última origem de cada sessão, que não se consome: as ferramentas a consultam no meio do turno.
fn last_file(home: &Path) -> PathBuf { home.join(".hangar").join("origem-ultima.json") }

/// Um por vez entre o servidor, que grava, e os hooks, que consomem: ninguém perde a linha do outro.
fn lock(home: &Path) -> std::io::Result<std::fs::File> {
    hangar_core::fs::lock_file_with_parent(&home.join(".hangar").join("origem-mensagens.lock"))
}

/// Dica de poucas horas: sem fsync, que pesaria em toda mensagem; a troca por rename basta para ninguém ler pela metade.
fn save(path: &Path, value: Value) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&value).map_err(std::io::Error::other)?)?;
    hangar_core::fs::replace(&tmp, path)
}

fn start(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(START_CHARS).collect() }

fn read_value(path: &Path) -> Value {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn read(path: &Path) -> Vec<Value> {
    match read_value(path) { Value::Array(entries) => entries, _ => Vec::new() }
}

fn read_map(path: &Path) -> serde_json::Map<String, Value> {
    match read_value(path) { Value::Object(map) => map, _ => serde_json::Map::new() }
}

/// Grava a mensagem do dono à sessão `session`; `local` = o app está na máquina da sessão; `machine` = o nome do
/// computador que o app desktop diz.
pub fn record(home: &Path, session: &str, client: Client, local: bool, machine: Option<&str>, text: &str, now: f64) -> std::io::Result<()> {
    let _one = lock(home)?;
    let path = file(home);
    let mut entries = read(&path);
    let entry = json!({"sessao": session, "cliente": client.as_str(), "local": local, "maquina": machine, "inicio": start(text), "ts": now});
    // O aparelho antes: se a segunda gravação falhar, não sobra registro de mensagem sem o `forget` de quem chama.
    let last = last_file(home);
    let before = read_map(&last);
    let mut by_session = before.clone();
    // Sessão que o dono não usa há horas sai: o arquivo não cresce com as sessões que já fecharam.
    by_session.retain(|_, seen| now - ts(seen) < LAST_SEEN_SECS);
    by_session.insert(session.to_owned(), entry.clone());
    save(&last, Value::Object(by_session))?;
    entries.push(entry);
    save(&path, Value::Array(entries.split_off(entries.len().saturating_sub(KEEP)))).inspect_err(|_| {
        // Quem chama não fica com a hora para o `forget`: o aparelho de uma mensagem que não ficou registrada sai já.
        let _ = save(&last, Value::Object(before));
    })
}

/// Onde o dono está, pela última mensagem dele à sessão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Device { Phone, ThisDesktop, OtherDesktop(Option<String>) }

/// O aparelho da última mensagem do dono a `session`, se veio há menos de uma hora.
pub fn last_device(home: &Path, session: &str, now: f64) -> Option<Device> {
    read_map(&last_file(home)).remove(session).filter(|entry| now - ts(entry) < DEVICE_SECS).and_then(|entry| origin(&entry))
}

/// Tira o aparelho guardado de `session`: o dono escreveu por um caminho que não diz o aparelho.
pub fn clear_last(home: &Path, session: &str) -> std::io::Result<()> {
    let _one = lock(home)?;
    let path = last_file(home);
    let mut by_session = read_map(&path);
    if by_session.remove(session).is_some() { save(&path, Value::Object(by_session))?; }
    Ok(())
}

/// Tira o registro gravado em `now` para `session`: a mensagem não chegou, e um texto igual digitado depois não é dela.
pub fn forget(home: &Path, session: &str, now: f64) -> std::io::Result<()> {
    let _one = lock(home)?;
    let path = file(home);
    let mut entries = read(&path);
    entries.retain(|entry| !(entry["sessao"].as_str() == Some(session) && ts(entry) == now));
    let message = save(&path, Value::Array(entries));
    let last = last_file(home);
    let mut by_session = read_map(&last);
    // O aparelho sai mesmo se a fila não regravou; só o desta mensagem, nunca o de uma posterior.
    if by_session.get(session).is_some_and(|seen| ts(seen) == now) {
        by_session.remove(session);
        save(&last, Value::Object(by_session))?;
    }
    message
}

/// Mensagem curta casa inteira ("sim" não casa com "sim, pode"); a longa, pelo começo gravado.
fn same_message(wanted: &str, start: &str) -> bool {
    !start.is_empty() && if start.chars().count() < START_CHARS { wanted == start } else { wanted.starts_with(start) }
}

fn ts(entry: &Value) -> f64 { entry["ts"].as_f64().unwrap_or(0.0) }

fn origin(entry: &Value) -> Option<Device> {
    Some(match (Client::parse(entry["cliente"].as_str()?)?, entry["local"].as_bool().unwrap_or(false)) {
        (Client::Phone, _) => Device::Phone,
        (Client::Desktop, true) => Device::ThisDesktop,
        (Client::Desktop, false) => Device::OtherDesktop(entry["maquina"].as_str().map(str::to_owned)),
    })
}

fn describe(device: &Device) -> (String, Option<&'static str>) {
    match device {
        Device::Phone => ("pelo celular".into(), Some(FAR)),
        Device::ThisDesktop => ("pelo app desktop desta máquina".into(), None),
        Device::OtherDesktop(machine) => (match machine {
            Some(machine) => format!("pelo app desktop de outra máquina ({machine})"),
            None => "pelo app desktop de outra máquina".into(),
        }, Some(OTHER_DESKTOP)),
    }
}

fn line(head: String, advice: Option<&str>) -> String {
    match advice { Some(advice) => format!("{head} {advice}"), None => head }
}

/// O app de fora (`[de: app:muse]`, ou `[de: servidor::app:muse]` de outra máquina) que escreveu em nome do dono.
fn outside_app(prompt: &str) -> Option<&str> {
    let (sender, _) = hangar_delegation::coord_marker::parse_peer_header(prompt)?;
    sender.rsplit("::").next()?.strip_prefix("app:")
}

/// A linha do contexto para o prompt `prompt` da sessão `me`; `None` sem registro que diga a origem.
pub(crate) fn text(prompt: &str, me: impl FnOnce() -> Option<String>, home: &Path, now: f64) -> Option<String> {
    if let Some(app) = outside_app(prompt) { return Some(format!("[hangar] Pedido do dono pelo app {app}, e não de outra sessão.")); }
    if RELAY.is_match(prompt) {
        // Pelo registro que não se consome: o da mensagem o gancho da outra sessão já levou.
        let seen = read_map(&last_file(home));
        let last = seen.values().filter(|entry| now - ts(entry) < LAST_SEEN_SECS).max_by(|a, b| ts(a).total_cmp(&ts(b)))?;
        let (how, advice) = describe(&origin(last)?);
        let minutes = ((now - ts(last)) / 60.0).round().max(0.0) as u64;
        return Some(line(format!("[hangar] Recado de sessão, não do dono. O dono falou por último {how}, há {minutes} min."), advice));
    }
    // Os avisos guardados foram no fim da mensagem depois de ela ser registrada.
    let wanted = start(&hangar_core::handoff::strip_notices(prompt));
    if wanted.is_empty() { return None; }
    let entries = read(&file(home));
    let matches = |entry: &Value| now - ts(entry) < MATCH_SECS
        && entry["inicio"].as_str().is_some_and(|start| same_message(&wanted, start));
    if !entries.iter().any(matches) { return None; }
    // O nome desta sessão custa ler os sidecars e talvez chamar o tmux: só quando algum registro casa. Sem ele não
    // há como saber que o registro é desta sessão.
    let me = me()?;
    let held = lock(home);
    let path = file(home);
    let mut entries = read(&path);
    let index = entries.iter().rposition(|entry| matches(entry) && entry["sessao"].as_str() == Some(me.as_str()))?;
    let found = entries.remove(index);
    // Consumido: um texto igual digitado depois no terminal não herda esta origem. Sem a trava, só não consome.
    if held.is_ok() { let _ = save(&path, Value::Array(entries)); }
    let (how, advice) = describe(&origin(&found)?);
    Some(line(format!("[hangar] O dono mandou esta mensagem {how}."), advice))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(name: &str) -> impl FnOnce() -> Option<String> + '_ { move || Some(name.to_owned()) }

    #[test]
    fn phone_message_gets_the_far_advice_and_desktop_here_gets_none() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), "s1", Client::Phone, false, None, "faz o mock   da tela", 100.0).unwrap();
        record(home.path(), "s2", Client::Desktop, true, Some("pc"), "outra coisa", 110.0).unwrap();
        record(home.path(), "s3", Client::Desktop, false, Some("notebook"), "de longe", 110.0).unwrap();
        assert_eq!(text("faz o mock da tela", || None, home.path(), 120.0), None, "sem o próprio nome não diz nada");
        let phone = text("faz o mock da tela", me("s1"), home.path(), 120.0).unwrap();
        assert!(phone.contains("pelo celular") && phone.contains("127.0.0.1"), "{phone}");
        assert_eq!(text("faz o mock da tela", me("s1"), home.path(), 130.0), None, "o registro vale para uma mensagem só");
        let carried = format!("outra coisa{}", hangar_core::handoff::notices_block(&["[24/12 14:03] [grupo: api] terminei".into()]));
        assert_eq!(text(&carried, me("s2"), home.path(), 120.0).as_deref(),
            Some("[hangar] O dono mandou esta mensagem pelo app desktop desta máquina."));
        assert_eq!(text("faz o mock da tela", me("s2"), home.path(), 120.0), None, "registro de outra sessão não vale");
        let far = text("de longe", me("s3"), home.path(), 120.0).unwrap();
        assert!(far.starts_with("[hangar] O dono mandou esta mensagem pelo app desktop de outra máquina (notebook)."), "{far}");
        assert_eq!(text("digitada no terminal", me("s1"), home.path(), 120.0), None);
    }

    #[test]
    fn relay_says_where_the_owner_spoke_last() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), "pai", Client::Phone, false, None, "oi", 0.0).unwrap();
        let relay = text("[de: pai] faça X", me("filha"), home.path(), 600.0).unwrap();
        assert!(relay.starts_with("[hangar] Recado de sessão, não do dono. O dono falou por último pelo celular, há 10 min."), "{relay}");
        assert_eq!(text("[de: pai] faça X", me("filha"), home.path(), LAST_SEEN_SECS + 1.0), None);
    }

    #[test]
    fn what_an_outside_app_asks_counts_as_the_owner() {
        let home = tempfile::tempdir().unwrap();
        for prompt in ["[de: app:muse] posta a novidade", "[de: casa::app:muse] posta a novidade"] {
            let line = text(prompt, me("s"), home.path(), 10.0).unwrap();
            assert!(line.contains("dono") && line.contains("muse") && !line.contains("Recado de sessão"), "{line}");
        }
    }

    #[test]
    fn a_message_that_was_not_delivered_leaves_no_origin() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), "s", Client::Phone, false, None, "sim", 10.0).unwrap();
        forget(home.path(), "s", 10.0).unwrap();
        assert_eq!(text("sim", me("s"), home.path(), 20.0), None);
        assert_eq!(last_device(home.path(), "s", 20.0), None, "a mensagem não chegou: o aparelho dela também não vale");
    }

    #[test]
    fn the_last_device_survives_the_hook_and_expires() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), "s", Client::Desktop, false, Some("notebook"), "a", 0.0).unwrap();
        record(home.path(), "s", Client::Phone, false, None, "b", 10.0).unwrap();
        assert!(text("b", me("s"), home.path(), 20.0).is_some());
        assert_eq!(last_device(home.path(), "s", 20.0), Some(Device::Phone), "o gancho consome a mensagem, não o aparelho");
        record(home.path(), "t", Client::Desktop, false, Some("notebook"), "c", 30.0).unwrap();
        assert_eq!(last_device(home.path(), "t", 40.0), Some(Device::OtherDesktop(Some("notebook".into()))));
        assert_eq!(last_device(home.path(), "s", 10.0 + DEVICE_SECS), None);
        clear_last(home.path(), "t").unwrap();
        assert_eq!(last_device(home.path(), "t", 40.0), None, "mensagem que não diz o aparelho o tira");
    }

    #[test]
    fn only_the_last_entries_are_kept() {
        let home = tempfile::tempdir().unwrap();
        for n in 0..KEEP + 5 { record(home.path(), "s", Client::Desktop, false, None, &format!("m{n}"), n as f64).unwrap(); }
        assert_eq!(read(&file(home.path())).len(), KEEP);
        assert_eq!(text("m0", me("s"), home.path(), 50.0), None);
    }
}
