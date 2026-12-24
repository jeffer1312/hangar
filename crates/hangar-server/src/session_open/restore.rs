//! Restaurar as sessões com terminal depois do reboot: o Rust guarda, enquanto roda, quais sessões do
//! Hangar estão abertas e em que conversa (`~/.hangar/session-restore.json`), e na subida, quando o servidor
//! do multiplexador não é mais o da fotografia (reboot, queda ou `kill-server` do tmux), reabre cada uma pelo
//! spec gravado, retomando a conversa. O comando vai no `new-session`, nunca digitado num
//! shell. Não depende do tmux-resurrect, e vale no Windows (psmux).
//!
//! Uma sessão sai da fotografia só depois de ausente por `ABSENT` com o servidor de pé: o desligamento
//! derruba as sessões e o servidor em segundos, e fechar uma sessão de propósito a tira da próxima subida.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_auto_continue::{Facts, Ledger, Source, StopKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AgentProvider, OpenCaller, Surface};
use crate::auto_continue::EVENT as CONTINUE_EVENT;

pub const FILE: &str = "session-restore.json";
/// Ausente por mais que isto com o servidor de pé: fechada de propósito.
pub const ABSENT: f64 = 120.0;
const EVERY: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Quando o servidor do multiplexador subiu (segundos desde a época), na última vez que o Rust olhou.
    #[serde(default)]
    pub mux_started: Option<u64>,
    /// O pid desse servidor: acha o antigo vivo sem confundir com o de agora nem depender do relógio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mux_pid: Option<u32>,
    /// Pela chave do spec.
    pub sessions: BTreeMap<String, Entry>,
    /// Servidores antigos vivos fora do alcance, com outro já no socket: as sessões deles ficam à parte, fora
    /// da contagem de ausência, e voltam a ser restauradas quando ele acabar (`unstrand`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stranded: Vec<Stranded>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stranded {
    pub mux_started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mux_pid: Option<u32>,
    pub sessions: BTreeMap<String, Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub provider: AgentProvider,
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    /// O modo de permissão que o Rust viu por último (o Claude troca de modo por teclas, sem regravar o spec).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_since: Option<f64>,
    /// A unidade do systemd do pane (`tmux-spawn-….scope`): depois que ele morre, o journal dela diz se o
    /// systemd o derrubou (`fallen`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Trabalhando na última fotografia: o reboot pegou o turno no meio.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turn_open: bool,
    /// No Claude, a última linha da conversa principal vista com o turno aberto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    /// O convidado com login dono da sessão nesta vida: ela volta com ele, nunca com o dono.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<String>,
}

/// O spec com que a sessão volta: o gravado, com o modo da hora em que caiu. No Codex o modo
/// é o que a TUI gravou no sidecar (`record::live`); no Claude, o que a fotografia viu.
pub fn spec_for_restore(home: &Path, key: &str, entry: &Entry) -> Result<super::SessionSpec, &'static str> {
    let read = if entry.provider == AgentProvider::Codex { super::record::live(home, &entry.name) } else { super::record::read(home, key) };
    let mut spec = read.map_err(|_| "restore_spec_unreadable")?.filter(|s| s.key == key).ok_or("restore_no_spec")?;
    if spec.provider == AgentProvider::Claude && let Some(mode) = entry.permission_mode.as_deref().and_then(super::PermissionMode::claude) {
        spec.permission_mode = Some(mode);
    }
    Ok(spec)
}

/// A conversa que o transcript da lista prova: o id no nome do arquivo (Claude), depois do `_` (Pi, omp),
/// ou a pasta da sessão (Kimi, `…/<session_id>/agents/main/wire.jsonl`).
pub fn conversation_of(provider: AgentProvider, jsonl: &str) -> Option<String> {
    let path = Path::new(jsonl);
    let stem = path.file_stem()?.to_str()?;
    let id = match provider {
        AgentProvider::Claude => stem.to_owned(),
        AgentProvider::Pi | AgentProvider::Omp => stem.rsplit_once('_')?.1.to_owned(),
        AgentProvider::Kimi => path.parent()?.parent()?.parent()?.file_name()?.to_str()?.to_owned(),
        AgentProvider::Antigravity => hangar_antigravity::paths::conversation_of_transcript(path)?,
        AgentProvider::Codex | AgentProvider::OpenCode => return None,
    };
    (!id.is_empty()).then_some(id)
}

/// A fotografia seguinte: as vivas com a conversa de agora (a de antes, se a lista não provou); as ausentes
/// ficam até `ABSENT`.
pub fn observe(prev: &Snapshot, alive: &BTreeMap<String, Entry>, now: f64, mux_started: Option<u64>) -> Snapshot {
    let mut sessions = BTreeMap::new();
    for (key, entry) in alive {
        let was = prev.sessions.get(key);
        let conversation = entry.conversation.clone().or_else(|| was.and_then(|e| e.conversation.clone()));
        let unit = entry.unit.clone().or_else(|| was.and_then(|e| e.unit.clone()));
        sessions.insert(key.clone(), Entry { conversation, unit, missing_since: None, ..entry.clone() });
    }
    for (key, entry) in &prev.sessions {
        if alive.contains_key(key) { continue; }
        let since = entry.missing_since.unwrap_or(now);
        if now - since < ABSENT { sessions.insert(key.clone(), Entry { missing_since: Some(since), ..entry.clone() }); }
    }
    // A que voltou viva no servidor de agora (pela chave ou pelo nome) deixa de esperar pelo antigo.
    let stranded = prev.stranded.iter().map(|old| Stranded {
        mux_started: old.mux_started, mux_pid: old.mux_pid,
        sessions: old.sessions.iter().filter(|(key, e)| !alive.contains_key(*key) && !alive.values().any(|a| a.name == e.name))
            .map(|(key, e)| (key.clone(), e.clone())).collect(),
    }).filter(|old| !old.sessions.is_empty()).collect();
    Snapshot { mux_started, mux_pid: prev.mux_pid, sessions, stranded }
}

/// Outro servidor já atende e o da fotografia segue vivo: o de agora passa a ser o da fotografia, para as
/// sessões novas seguirem guardadas, e as do antigo ficam à parte até ele acabar.
fn strand(snap: &mut Snapshot, previous_pid: Option<u32>, at: u64, now_pid: Option<u32>) {
    // As já ausentes estavam de saída: não voltam quando ele acabar.
    let sessions: BTreeMap<String, Entry> = std::mem::take(&mut snap.sessions).into_iter().filter(|(_, e)| e.missing_since.is_none()).collect();
    if let Some(started) = snap.mux_started && !sessions.is_empty() {
        snap.stranded.push(Stranded { mux_started: started, mux_pid: previous_pid, sessions });
    }
    (snap.mux_started, snap.mux_pid) = (Some(at), now_pid);
}

/// O primeiro servidor antigo que acabou (`gone`, na ordem de `stranded`) volta a ser o da fotografia com as
/// sessões dele, e o caminho de sempre as restaura diante do de agora. As ausentes do de agora saem: já
/// estavam de saída, e o restore as reabriria.
fn unstrand(snap: &mut Snapshot, gone: &[bool]) -> bool {
    let Some(at) = gone.iter().position(|g| *g).filter(|at| *at < snap.stranded.len()) else { return false };
    let old = snap.stranded.remove(at);
    snap.sessions.retain(|_, e| e.missing_since.is_none());
    for (key, entry) in old.sessions { snap.sessions.entry(key).or_insert(entry); }
    (snap.mux_started, snap.mux_pid) = (Some(old.mux_started), old.mux_pid);
    true
}

/// O servidor do multiplexador agora: nenhum (as sessões morreram com ele), o horário em que subiu, ou
/// desconhecido (não respondeu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuxStart { NoServer, Started(u64), Unknown }

/// O que reabrir na subida: só com outro servidor que o da fotografia, e só o que não tem sessão com o nome.
/// `None`: o multiplexador não respondeu e não dá para decidir agora.
pub fn to_restore(snap: &Snapshot, current: MuxStart, live: &HashSet<String>) -> Option<Vec<(String, Entry)>> {
    match current {
        MuxStart::Unknown => return None,
        MuxStart::Started(at) if snap.mux_started == Some(at) => return Some(Vec::new()),
        _ => {}
    }
    Some(snap.sessions.iter().filter(|(_, e)| !live.contains(&e.name)).map(|(k, e)| (k.clone(), e.clone())).collect())
}

/// O que fazer quando o servidor do multiplexador não é o da fotografia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// O servidor da fotografia acabou (ou o de agora não respondeu): segue o caminho de sempre.
    Restore,
    /// Ele vive e o socket sumiu ou recusa: o tmux recria o socket com `SIGUSR1`.
    Revive(u32),
    /// Ele vive, ou não dá para saber, e reabrir por cima duplicaria os agentes dele.
    Leave,
}

/// O servidor da fotografia, procurado entre os processos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Previous { Gone, Alive(u32), Unsure }

/// O cliente do tmux diz "no server running" também quando a conexão é recusada, e um `new-session`
/// nessa hora apaga o socket e sobe outro servidor: os agentes do antigo seguem vivos, fora do alcance, e
/// a conversa fica com dois processos. Na dúvida sobre o antigo, nada é reaberto por cima.
pub fn on_lost(current: MuxStart, previous: Previous) -> Lost {
    match (previous, current) {
        (_, MuxStart::Unknown) | (Previous::Gone, _) => Lost::Restore,
        (Previous::Alive(pid), MuxStart::NoServer) => Lost::Revive(pid),
        _ => Lost::Leave,
    }
}

/// O servidor da fotografia vivo entre os processos tmux (pid, nascimento).
#[cfg(unix)]
fn previous_server(started: u64, recorded: Option<u32>, current: Option<u32>) -> Previous {
    let mut system = sysinfo::System::new();
    system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    let servers: Vec<(u32, u64)> = system.processes().iter()
        .filter(|(_, p)| p.thread_kind().is_none() && p.name().to_string_lossy().starts_with("tmux") && !p.name().to_string_lossy().contains("client"))
        .map(|(pid, p)| (pid.as_u32(), p.start_time())).collect();
    classify_previous(started, recorded, current, &servers)
}

/// Com o pid gravado, só ele, e não o reaproveitado depois de um reboot; fotografia antiga, sem pid, pelo
/// nascimento perto do `#{start_time}` (o do tmux e o do processo diferem por arredondamento). O servidor de
/// agora nunca conta.
fn classify_previous(started: u64, recorded: Option<u32>, current: Option<u32>, servers: &[(u32, u64)]) -> Previous {
    // Com o pid gravado basta não ter nascido depois do servidor da fotografia: o relógio ajustado pelo NTP
    // desloca o nascimento lido, e o pid reaproveitado nasceu depois.
    let born_then = |born: u64| match recorded { Some(_) => born <= started.saturating_add(BOOT_SLACK_S), None => born.abs_diff(started) <= 2 };
    let found: Vec<u32> = servers.iter()
        .filter(|(pid, born)| Some(*pid) != current && born_then(*born) && recorded.is_none_or(|r| r == *pid))
        .map(|(pid, _)| *pid).collect();
    match found.as_slice() {
        [] => Previous::Gone,
        [pid] => Previous::Alive(*pid),
        _ => Previous::Unsure,
    }
}

#[cfg(not(unix))]
fn previous_server(_started: u64, _recorded: Option<u32>, _current: Option<u32>) -> Previous { Previous::Gone }

/// Pede ao servidor vivo que recrie o socket (`SIGUSR1`, o caminho que o próprio tmux documenta).
#[cfg(unix)]
fn revive(pid: u32) -> bool {
    i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, libc::SIGUSR1) } == 0)
}

#[cfg(not(unix))]
fn revive(_pid: u32) -> bool { false }

/// Pedidos de `SIGUSR1` antes de desistir: o servidor que recria o socket noutro caminho (`-L`, `-S`)
/// nunca volta para o do Hangar.
const REVIVE_TRIES: u32 = 3;

/// O pid do servidor que responde agora.
async fn server_pid(program: &std::ffi::OsStr) -> Option<u32> {
    mux_format(program, "#{pid}").await.ok().flatten().and_then(|pid| pid.trim().parse().ok())
}

/// Uma linha no diário quando a restauração recua diante do servidor antigo vivo.
fn note_previous_alive(lost: Lost, signaled: bool, sessions: usize) {
    let (code, detail) = match lost {
        Lost::Revive(_) if signaled => ("mux_socket_revived", "o servidor do multiplexador seguia vivo sem socket; pedido para recriá-lo em vez de subir outro"),
        Lost::Revive(_) => ("mux_socket_revive_failed", "o servidor do multiplexador seguia vivo sem socket, e o pedido para recriá-lo não foi entregue"),
        _ => ("mux_previous_alive", "o servidor antigo do multiplexador segue vivo (ou não dá para saber); as sessões dele não são reabertas por cima"),
    };
    tracing::warn!(code, sessions, "{detail}");
    crate::diag::record_blocking(crate::diag::diary_dir().as_deref(),
        &[json!({"evento": "mux.previous_alive", "nivel": "aviso", "codigo": code, "signaled": signaled, "sessions": sessions, "detalhe": detail})],
        "multiplexador antigo vivo");
}

/// O psmux sobe um servidor por sessão (o `#{start_time}` é o da mais nova e `#{server_sessions}` vem
/// vazio), então fim normal e queda não se distinguem com o Rust de pé. A decisão é uma só, na subida:
/// `Some(true)` restaura, `Some(false)` só fotografa daí em diante, `None` = o psmux não respondeu ainda.
pub fn windows_startup(current: MuxStart, snap: &Snapshot) -> Option<bool> {
    match current {
        MuxStart::Unknown => None,
        MuxStart::NoServer => Some(!snap.sessions.is_empty()),
        MuxStart::Started(_) => Some(false),
    }
}

/// O servidor da fotografia acabou porque a única sessão dele terminou (o agente saiu, o tmux fecha a
/// sessão e sai junto): fechamento, não queda, e a fotografia esvazia. `last_count`: as sessões dele na
/// última volta desta execução. Com duas ou mais sumindo juntas, no desligamento do sistema ou sem a
/// contagem, é queda (reboot, `kill-server`). ponytail: a última sessão derrubada sozinha por
/// `kill-server` também conta como fechada; distinguir exige a ordem de saída de agente e servidor.
pub fn ended_by_itself(snap: &mut Snapshot, last_count: Option<u64>, stopping: bool) -> bool {
    if last_count != Some(1) || stopping { return false; }
    snap.sessions.clear();
    true
}

/// `systemctl is-system-running` (do sistema ou do usuário) em `stopping`: o desligamento derruba as
/// sessões uma a uma, e isso é queda.
async fn stopping() -> bool {
    if !cfg!(target_os = "linux") { return false; }
    for scope in [&[][..], &["--user"][..]] {
        let mut command = tokio::process::Command::new("systemctl");
        command.args(scope).arg("is-system-running").stdin(std::process::Stdio::null()).kill_on_drop(true);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(2), command.output()).await
            && String::from_utf8_lossy(&out.stdout).trim() == "stopping" { return true; }
    }
    false
}

/// Uma variável de formato do servidor (`display-message -p`); `Err` = sem servidor (`Ok(None)`) ou sem resposta.
async fn mux_format(program: &std::ffi::OsStr, format: &str) -> Result<Option<String>, ()> {
    let mut command = crate::terminal_input::child_command(program);
    command.args(["display-message", "-p", format]).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), command.output()).await.map_err(|_| ())?.map_err(|_| ())?;
    if out.status.success() { return Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())); }
    if crate::list::mux::is_absence(&String::from_utf8_lossy(&out.stderr)) { Ok(None) } else { Err(()) }
}

/// Quando o servidor do multiplexador subiu: o `#{start_time}` do tmux; sem ele (o psmux pode não ter), o
/// nascimento do processo do servidor (`#{pid}`); sem os dois, a subida da máquina.
pub async fn mux_start(program: &std::ffi::OsStr) -> MuxStart { mux_now(program).await.0 }

/// `mux_start` e o `#{server_sessions}` do mesmo servidor, numa consulta só.
async fn mux_now(program: &std::ffi::OsStr) -> (MuxStart, Option<u64>) {
    let (start, sessions) = match mux_format(program, "#{start_time}|#{server_sessions}").await {
        Err(()) => return (MuxStart::Unknown, None),
        Ok(None) => return (MuxStart::NoServer, None),
        Ok(Some(text)) => {
            let (start, sessions) = text.split_once('|').unwrap_or((&text, ""));
            (start.trim().parse::<u64>().ok(), sessions.trim().parse::<u64>().ok())
        }
    };
    if let Some(at) = start.filter(|at| *at > 0) { return (MuxStart::Started(at), sessions); }
    let pid = mux_format(program, "#{pid}").await.ok().flatten().and_then(|p| p.parse::<u32>().ok());
    let born = pid.and_then(|pid| {
        let mut system = sysinfo::System::new();
        let pid = sysinfo::Pid::from_u32(pid);
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        system.process(pid).map(sysinfo::Process::start_time)
    });
    (MuxStart::Started(born.unwrap_or_else(sysinfo::System::boot_time)), sessions)
}

fn path(home: &Path) -> PathBuf { home.join(".hangar").join(FILE) }

/// Ausente = vazia; ilegível também, com aviso: a próxima fotografia a refaz.
pub fn read(home: &Path) -> Snapshot {
    match std::fs::read(path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|error| {
            tracing::warn!(code = "session_restore_unreadable", error = &error as &dyn std::error::Error, "fotografia das sessões ilegível; o restore desta subida não tem o que reabrir");
            Snapshot::default()
        }),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "session_restore_unreadable", kind = ?error.kind(), "fotografia das sessões ilegível");
            }
            Snapshot::default()
        }
    }
}

fn write(home: &Path, snap: &Snapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(home.join(".hangar"))?;
    crate::runtime::queue::atomic_write(&path(home), &serde_json::to_vec_pretty(snap)?)
}

/// Os nomes fechados de propósito desde a última fotografia: o laço os tira da que ele tem na memória antes
/// de gravar, sob esta mesma trava, para não regravar a entrada que `forget` acabou de tirar.
static CLOSED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A sessão fechada de propósito (o `DELETE`) sai da fotografia na hora: não volta no próximo reboot.
pub fn forget(home: &Path, name: &str) {
    let mut closed = CLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    closed.push(name.to_owned());
    let mut snap = read(home);
    let before = snap.clone();
    drop_names(&mut snap, &[name.to_owned()]);
    if snap != before && let Err(error) = write(home, &snap) {
        tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "a sessão fechada ficou na fotografia até o próximo tique");
    }
    drop(closed);
    super::fallen::mark_forgotten(name);
    super::fallen::remove(home, name);
}

/// As que ficaram ausentes nesta fotografia sem terem sido fechadas pelo dono: chave e entrada.
fn vanished(prev: &Snapshot, next: &Snapshot, closed: &[String]) -> Vec<(String, Entry)> {
    next.sessions.iter()
        .filter(|(key, entry)| entry.missing_since.is_some() && prev.sessions.get(*key).is_some_and(|was| was.missing_since.is_none())
            && !closed.contains(&entry.name))
        .map(|(key, entry)| (key.clone(), entry.clone())).collect()
}

/// O instante em que o laço viu a sessão sumir: o fechamento de propósito depois dele vence a confirmação.
fn vanish_seen() -> std::time::Instant { std::time::Instant::now() }

/// A sessão sumida sem o fechamento pelo Hangar vira registro de caída, com o multiplexador confirmando que
/// ela não existe e a máquina de pé. A causa vem do journal da unidade (`Failed with result`); sem a linha,
/// ou sem a unidade, é `terminal_died`.
async fn confirm_fallen(home: PathBuf, program: std::ffi::OsString, key: String, entry: Entry, seen: std::time::Instant) {
    if super::fallen::left_by_user(&entry.name, entry.provider, &key) {
        tracing::info!(session = %entry.name, "a pessoa encerrou a sessão no próprio agente; não fica na lista");
        return;
    }
    // O servidor do psmux órfão segura o nome: só a busca dos órfãos, com o vínculo comprovado, o põe na lista.
    if super::orphans::holds(&entry.name) { return; }
    if stopping().await { return; }
    let mux = crate::state::capture::MuxProcess::new(&program, Duration::from_secs(5));
    match mux.has_session(&entry.name).await {
        Some(false) => {}
        Some(true) => return,
        None => {
            tracing::warn!(code = "fallen_mux_unknown", session = %entry.name, "o multiplexador não respondeu; a sessão sumida não fica na lista");
            return;
        }
    }
    let cause = match &entry.unit { Some(unit) => super::fallen::cause(unit).await, None => super::fallen::OTHER.to_owned() };
    // O aviso do `session.end` pode chegar depois de o laço ver a sessão sumir.
    if super::fallen::left_by_user(&entry.name, entry.provider, &key) {
        tracing::info!(session = %entry.name, "a pessoa encerrou a sessão no próprio agente; não fica na lista");
        return;
    }
    let cwd = super::record::read(&home, &key)
        .inspect_err(|error| tracing::warn!(code = "fallen_spec_unreadable", %error, session = %entry.name, "a pasta da sessão caída não foi lida"))
        .ok().flatten().map(|spec| spec.cwd);
    // Fechada de propósito enquanto o journal era lido (a sessão nova com o nome, ou dispensada): não caiu. A
    // que voltou viva sai pelo `forget_live` do próximo tique.
    let name = entry.name.clone();
    if super::fallen::insert_unless_forgotten(&home, &name, seen, super::fallen::Fallen { key, provider: entry.provider,
        conversation: entry.conversation, permission_mode: entry.permission_mode, cwd, died_at: now(), cause: cause.clone(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: None, guest: entry.guest }) {
        tracing::warn!(session = %name, %cause, unit = entry.unit.as_deref(), "a sessão sumiu sem ser fechada; ela fica na lista para reabrir");
    }
}

/// Tira da fotografia os nomes fechados desde a última; chamar com `CLOSED` travada.
fn drop_closed(snap: &mut Snapshot, closed: &mut Vec<String>) {
    drop_names(snap, closed);
    closed.clear();
}

fn drop_names(snap: &mut Snapshot, names: &[String]) {
    snap.sessions.retain(|_, entry| !names.contains(&entry.name));
    for old in &mut snap.stranded { old.sessions.retain(|_, entry| !names.contains(&entry.name)); }
    snap.stranded.retain(|old| !old.sessions.is_empty());
}

/// Os nomes que o restore ainda pode reabrir: a varredura de grupos os conta como vivos, senão tiraria os
/// membros do grupo antes de a sessão voltar.
static HELD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Segura os nomes da fotografia enquanto o servidor dela não é o de agora; solta quando é.
/// As do servidor antigo vivo ficam seguras sempre: os agentes delas seguem rodando.
fn hold(snap: &Snapshot, settled: bool) {
    *HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = held_names(snap, settled);
}

fn held_names(snap: &Snapshot, settled: bool) -> Vec<String> {
    let stranded = snap.stranded.iter().flat_map(|old| old.sessions.values());
    if settled { stranded.map(|e| e.name.clone()).collect() }
    else { snap.sessions.values().chain(stranded).map(|e| e.name.clone()).collect() }
}

/// Os nomes à espera do restore.
pub fn held() -> Vec<String> { HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() }

fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }

/// A chave do spec gravada no ambiente da sessão (`CP_SESSION_KEY`).
async fn session_key(program: &std::ffi::OsStr, name: &str) -> Option<String> {
    let target = if cfg!(windows) { name.to_owned() } else { format!("={name}") };
    let mut command = crate::terminal_input::child_command(program);
    command.args(["show-environment", "-t", &target, "CP_SESSION_KEY"]).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), command.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let key = text.lines().find_map(|l| l.trim().strip_prefix("CP_SESSION_KEY="))?;
    (key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| key.to_owned())
}

/// Chaves cujo spec ilegível já foi ao diário.
static UNREADABLE: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// As sessões do Hangar com terminal abertas agora: a chave, o nome, o agente e a conversa que a lista prova.
/// `known` guarda nome → (chave, agente) das sessões com terminal já provadas: só o nome novo paga a
/// consulta ao multiplexador e a leitura do spec.
// ponytail: o mesmo nome recriado com outra chave dentro de um tique segue com a chave antiga até sumir da lista.
async fn alive(st: &crate::routes::AppState, home: &Path, program: &std::ffi::OsStr,
               known: &mut HashMap<String, (String, AgentProvider)>, previous: &Snapshot) -> Option<BTreeMap<String, Entry>> {
    let rows = st.list.discover(None).await.ok()?;
    known.retain(|name, _| rows.iter().any(|r| !r.headless && r.name == *name));
    let mut units = super::fallen::pane_units(program).await;
    let mut out = BTreeMap::new();
    // A do OpenCode volta sozinha pelo sidecar; o pane dela é só um cliente da conversa.
    for row in rows.iter().filter(|r| !r.headless && r.provider != "opencode") {
        let Some(provider) = AgentProvider::parse(&row.provider) else { continue };
        let key = match known.get(&row.name).filter(|(_, p)| *p == provider) {
            Some((key, _)) => key.clone(),
            None => match proven(home, program, &row.name).await {
                Some(key) => { known.insert(row.name.clone(), (key.clone(), provider)); key }
                None => continue,
            },
        };
        let unit = units.remove(&row.name);
        let jsonl = row.jsonl.as_deref().filter(|_| row.tracked);
        let conversation = jsonl.and_then(|j| conversation_of(provider, j));
        let (turn_open, last_line) = turn_mark(provider, &row.state, jsonl);
        let permission_mode = match (provider, &conversation, st.state.runtime.get()) {
            (AgentProvider::Claude, Some(sid), Some(runtime)) => runtime.observed_claude_mode(sid),
            _ => None,
        };
        let transcript = row.jsonl.clone().filter(|_| row.tracked
            && hangar_api::session::runtime_key(row.lifecycle_id.as_deref()).is_none_or(|observed| observed == key));
        let guest = snapshot_guest(st, &row.name, previous.sessions.get(&key)).await;
        out.insert(key, Entry { name: row.name.clone(), provider, conversation, transcript, permission_mode, missing_since: None, unit, turn_open, last_line, guest });
    }
    Some(out)
}

/// O convidado dono da sessão para a fotografia. Sem saber agora, fica o que a entrada anterior dela dizia.
async fn snapshot_guest(st: &crate::routes::AppState, name: &str, previous: Option<&Entry>) -> Option<String> {
    match crate::login_guests::gate::current_guest(st, name).await {
        Ok(guest) => guest.map(|guest| guest.id),
        // O `current_guest` já registrou a causa.
        Err(_) => previous.and_then(|entry| entry.guest.clone()),
    }
}

/// As sessões que a fotografia pulou e o motivo já anotado: uma linha no diário por sessão e motivo.
static SKIPPED: std::sync::Mutex<BTreeMap<String, &'static str>> = std::sync::Mutex::new(BTreeMap::new());

/// `true` na primeira vez deste motivo para a sessão; `None` limpa (a sessão entrou na fotografia).
fn first_skip(name: &str, code: Option<&'static str>) -> bool {
    let mut skipped = SKIPPED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match code {
        Some(code) => skipped.insert(name.to_owned(), code) != Some(code),
        None => { skipped.remove(name); false }
    }
}

fn skip(name: &str, code: &'static str, detail: &str) {
    if !first_skip(name, Some(code)) { return; }
    crate::diag::record_blocking(crate::diag::diary_dir().as_deref(),
        &[json!({"evento": "sessao.restauro_pulada", "nivel": "aviso", "sessao": name, "codigo": code, "detalhe": detail})], "restore");
}

/// A chave da sessão `name` quando o spec dela é de uma sessão com terminal.
async fn proven(home: &Path, program: &std::ffi::OsStr, name: &str) -> Option<String> {
    let Some(key) = session_key(program, name).await else {
        skip(name, "session_restore_no_key", "a sessão não tem CP_SESSION_KEY: foi aberta fora do lançador e não volta pelo spec");
        return None;
    };
    let (spec, unreadable) = recorded(home, &key, name);
    if spec.is_none() && unreadable.is_none() {
        skip(name, "session_restore_no_spec", "a chave da sessão não tem spec gravado: ela não volta pelo spec");
    }
    if spec.is_some() { first_skip(name, None); }
    // Uma linha por spec ilegível, não uma a cada fotografia; volta a avisar depois de lido de novo.
    let first = {
        let mut reported = UNREADABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if unreadable.is_some() { reported.insert(key.clone()) } else { reported.remove(&key); false }
    };
    if first && let Some(line) = unreadable {
        tracing::warn!(session = %name, "spec ilegível; a sessão fica fora da fotografia");
        crate::diag::record_blocking(crate::diag::diary_dir().as_deref(), &[line], "spec ilegível");
    }
    (spec?.surface == Surface::Terminal).then_some(key)
}

/// O spec gravado da sessão viva; o ilegível devolve também a linha do diário (sem ela a sessão some da
/// fotografia sem rastro).
fn recorded(home: &Path, key: &str, name: &str) -> (Option<super::SessionSpec>, Option<serde_json::Value>) {
    match super::record::read(home, key) {
        Ok(spec) => (spec, None),
        Err(error) => (None, Some(json!({"evento": "sessao.restauro_spec_ilegivel", "nivel": "erro", "sessao": name,
            "codigo": "session_restore_spec_unreadable", "detalhe": error.to_string()}))),
    }
}

/// A conversa em que a sessão volta: a do Codex mora no sidecar dele (o lançador a atualiza).
fn restore_conversation(home: &Path, entry: &Entry) -> Option<String> {
    if entry.provider != AgentProvider::Codex { return entry.conversation.clone(); }
    let meta = crate::runtime::codex_sidecar::read(&crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(home), &entry.name)).ok()??;
    meta.get("thread_id").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).map(str::to_owned).or_else(|| entry.conversation.clone())
}

/// A abertura que traz a sessão de volta: o spec dela, na conversa em que estava, como a mesma sessão
/// (grupo, fila e par do nome ficam).
pub fn resolved_for(home: &Path, server_projects: &Path, key: &str, entry: &Entry) -> Result<super::Resolved, String> {
    let mut spec = spec_for_restore(home, key, entry)?;
    // A do OpenCode só chega aqui quando a mudança de máquina a parou: volta também sem terminal.
    if spec.surface != Surface::Terminal && spec.provider != AgentProvider::OpenCode { return Err("restore_no_spec".into()); }
    spec.name = entry.name.clone();
    let conversation = restore_conversation(home, entry).ok_or("restore_no_conversation")?;
    if spec.provider == AgentProvider::Claude && !super::claude::transcript(&spec, &conversation, server_projects).is_file() {
        return Err("restore_transcript_missing".into());
    }
    Ok(super::Resolved { spec, warnings: Vec::new(), provider_source: None, initial_prompt: None, remember_provider: false, previous_non_plan: None,
        resume: Some(conversation), fork: None, restore: true })
}

pub(super) fn resolve_orphan(home: &Path, projects: &Path, key: &str, entry: &Entry) -> Result<super::Resolved, String> {
    let mut resolved = resolved_for(home, projects, key, entry)?;
    // A fotografia de antes da atualização não tem o caminho: no Claude ele sai do spec e da conversa, que o
    // `resolved_for` já conferiu existir.
    let derived = (resolved.spec.provider == AgentProvider::Claude).then(|| resolved.resume.as_deref()
        .map(|conversation| super::claude::transcript(&resolved.spec, conversation, projects).to_string_lossy().into_owned())).flatten();
    let transcript = entry.transcript.clone().filter(|path| Path::new(path).is_file())
        .or(derived.filter(|path| Path::new(path).is_file())).ok_or("restore_transcript_missing")?;
    let transcript = transcript.as_str();
    match resolved.spec.provider {
        // O modo da fotografia pode ser velho: vale o último que a própria conversa gravou.
        AgentProvider::Claude => {
            let found = last_claude_mode(Path::new(transcript)).unwrap_or_else(|error| {
                tracing::warn!(code = "restore_mode_unreadable", kind = ?error.kind(), session = %entry.name, "o modo da conversa não foi lido");
                None
            });
            let mode = found.as_deref().and_then(super::PermissionMode::claude).ok_or("restore_permission_unconfirmed")?;
            resolved.spec.permission_mode = Some(mode);
        }
        AgentProvider::Codex => {
            let path = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(home), &entry.name);
            let meta = crate::runtime::codex_sidecar::read(&path).ok().flatten()
                .filter(|meta| meta.get("key").and_then(serde_json::Value::as_str) == Some(key)
                    && meta.get(crate::runtime::codex_sidecar::PERMISSION_UNKNOWN).is_none_or(serde_json::Value::is_null)
                    && meta.get("thread_id").and_then(serde_json::Value::as_str) == resolved.resume.as_deref()
                    && meta.get("rollout_path").and_then(serde_json::Value::as_str) == Some(transcript))
                .ok_or("restore_permission_unconfirmed")?;
            let stored = meta.get("permission_mode").and_then(serde_json::Value::as_str).ok_or("restore_permission_unconfirmed")?;
            let (turn, _) = crate::runtime::codex_relaunch::rollout_mode(Path::new(transcript)).ok().flatten()
                .ok_or("restore_permission_unconfirmed")?;
            if hangar_codex::permission::least(turn, stored) != Some("Ask for approval") {
                return Err("restore_permission_unconfirmed".into());
            }
            resolved.spec.permission_mode = Some(super::PermissionMode::AskForApproval);
        }
        AgentProvider::Antigravity | AgentProvider::OpenCode => return Err("restore_permission_unconfirmed".into()),
        _ => {}
    }
    Ok(resolved)
}

/// O último `permission-mode` que o Claude Code gravou na conversa.
/// Lido de trás para a frente em blocos: a conversa pode ter centenas de MB e o registro costuma estar no fim.
fn last_claude_mode(transcript: &Path) -> std::io::Result<Option<String>> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: u64 = 256 * 1024;
    let mut file = std::fs::File::open(transcript)?;
    let mut end = file.metadata()?.len();
    let mut tail: Vec<u8> = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        let mut chunk = vec![0; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&tail);
        // A primeira linha do bloco pode estar cortada: só é lida quando o bloco seguinte a completar.
        let cut = if start == 0 { 0 } else { chunk.iter().position(|b| *b == b'\n').map_or(chunk.len(), |i| i + 1) };
        let found = chunk[cut..].split(|b| *b == b'\n').rev().filter(|line| line.windows(17).any(|w| w == b"\"permission-mode\""))
            .find_map(|line| {
                let value: serde_json::Value = serde_json::from_slice(line).ok()?;
                (value["type"] == "permission-mode").then(|| value["permissionMode"].as_str().map(str::to_owned)).flatten()
            });
        if found.is_some() { return Ok(found); }
        tail = chunk[..cut].to_vec();
        end = start;
    }
    Ok(None)
}

/// Reabre uma sessão pelo spec gravado, na conversa dela; devolve o código da falha.
async fn reopen(host: &super::server::ServerHost, st: &crate::routes::AppState, key: &str, entry: &Entry, orphan: Option<&super::fallen::Fallen>) -> Result<(), String> {
    let (home, projects) = (super::open::OpenHost::home(host), super::open::OpenHost::server_projects(host));
    let mut resolved = if orphan.is_some() { resolve_orphan(home, &projects, key, entry) }
        else { resolved_for(home, &projects, key, entry) }?;
    let env = crate::accounts::environment::AccountEnvironment::from_map(super::open::OpenHost::env(host).clone());
    let runtime = tokio::runtime::Handle::current();
    let mut spec = resolved.spec;
    resolved.spec = tokio::task::spawn_blocking(move || {
        spec.refresh_engine_window(&super::facts::LocalFacts::new(env, runtime));
        spec
    }).await.map_err(|_| "restore_spec_job".to_owned())?;
    let cwd = resolved.spec.cwd.clone();
    let program = st.list.env().capture_program.clone();
    crate::login_guests::gate::reborn(st, &entry.name, entry.guest.as_deref(), Some(&cwd), |guest| async move {
        let caller = guest.map_or(OpenCaller::Owner, |guest| OpenCaller::Guest { root: guest.root, asks_approval: guest.asks_approval });
        match orphan {
            Some(fallen) => super::open::reopen_orphan(host, resolved, &caller, fallen).await,
            None => super::open::open_session(host, resolved, &caller).await,
        }.map(|_| ()).map_err(|e| e.code.unwrap_or("restore_open_failed").to_owned())
    }, || async move {
        crate::accounts::refresh_guard::settle().await;
        crate::state::capture::MuxProcess::new(&program, Duration::from_secs(5)).kill_session(&entry.name).await == Some(true)
    }).await
}

/// Até `wait`, o pane da sessão deixa o shell: o agente subiu. `None`: o multiplexador não respondeu.
async fn agent_up(program: &std::ffi::OsStr, name: &str, wait: Duration) -> Option<bool> {
    let deadline = tokio::time::Instant::now() + wait;
    let target = if cfg!(windows) { name.to_owned() } else { format!("={name}:") };
    loop {
        let mut command = crate::terminal_input::child_command(program);
        command.args(["display-message", "-p", "-t", &target, "#{pane_current_command}"]).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), command.output()).await.ok()?.ok()?;
        let current = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        // `tmux` é o filho antes do `exec`; `env`, o passo entre o `/bin/sh -c` e o `exec` do agente.
        let up = out.status.success() && !matches!(current.as_str(), "" | "tmux" | "env") && !super::legacy_restore::SHELLS.contains(&current.as_str());
        if up { return Some(true); }
        if !out.status.success() && !crate::list::mux::is_absence(&String::from_utf8_lossy(&out.stderr)) { return None; }
        if tokio::time::Instant::now() >= deadline { return Some(false); }
        tokio::time::sleep(Duration::from_millis(200).min(deadline - tokio::time::Instant::now())).await;
    }
}

/// Tentativas de uma sessão que falhou por um motivo passageiro (conta ocupada, multiplexador calado).
const TRIES: u32 = 3;

/// O que acontece depois de uma passada: a sessão que falhou por um motivo passageiro tenta de novo até
/// `TRIES`; a que nasceu, a que falhou de vez e a que esgotou as tentativas saem (`done`). `true` = nada
/// mais a tentar, e o servidor novo pode virar o da fotografia.
fn settle(results: &[(String, Result<(), String>)], attempts: &mut std::collections::HashMap<String, u32>, done: &mut HashSet<String>) -> bool {
    let passing = |code: &str| matches!(code, "account_busy" | "erro_mux_indisponivel" | "erro_lista_indisponivel" | "restore_spec_job"
        | "erro_grupo_limpeza_falhou" | "restore_procs_unreadable" | "restore_conversation_running" | "restore_guests_unreadable");
    let mut left = false;
    for (key, result) in results {
        match result {
            Err(code) if passing(code) => {
                let tried = attempts.entry(key.clone()).or_insert(0);
                *tried += 1;
                if *tried < TRIES { left = true; } else { done.insert(key.clone()); }
            }
            _ => { done.insert(key.clone()); }
        }
    }
    !left
}

/// Por que o multiplexador perdeu as sessões: a máquina reiniciou (o boot é depois do servidor
/// antigo) ou ele caiu ou foi trocado com ela de pé. No Linux, as linhas do journal do usuário
/// desde a subida do antigo que falam de OOM, tmux ou processo morto dizem quem o derrubou.
async fn mux_lost_event(previous: Option<u64>, current: MuxStart, sessions: usize) -> serde_json::Value {
    let boot = sysinfo::System::boot_time();
    let iso = |secs: u64| chrono::DateTime::from_timestamp(i64::try_from(secs).unwrap_or(0), 0)
        .map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%:z").to_string());
    let cause = match (previous, current) {
        (Some(before), _) if boot > before => "machine_rebooted",
        (None, _) => "no_previous_server_known",
        (_, MuxStart::NoServer) => "mux_died_machine_up",
        _ => "mux_replaced_machine_up",
    };
    let journal = match previous {
        Some(since) if cfg!(target_os = "linux") && cause != "machine_rebooted" => {
            let run = tokio::process::Command::new("journalctl")
                .args(["--user", "--since", &format!("@{since}"), "--no-pager", "-o", "short-iso", "-n", "12", "-g", "(?i)oom|tmux|killed|memory"])
                .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
            match tokio::time::timeout(Duration::from_secs(10), run).await {
                Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout).lines().map(|l| l.chars().take(220).collect::<String>()).collect::<Vec<_>>(),
                Ok(Err(e)) => vec![format!("journalctl não rodou: {e}")],
                Err(_) => vec!["journalctl passou de 10 s".to_owned()],
            }
        }
        _ => Vec::new(),
    };
    json!({"evento": "multiplexador.perdido", "nivel": "aviso", "codigo": cause, "sessoes": sessions,
        "servidor_anterior_desde": previous.and_then(iso), "boot": iso(boot),
        "servidor_atual": match current { MuxStart::Started(at) => iso(at), MuxStart::NoServer => Some("nenhum".to_owned()), MuxStart::Unknown => None },
        "journal": journal})
}

/// Folga do teste de reboot: no Windows o boot é "agora − tempo ligado" e varia um segundo entre leituras, e
/// o servidor sem hora própria é gravado com o boot.
const BOOT_SLACK_S: u64 = 60;

/// O boot desta subida quando a máquina reiniciou depois do servidor da fotografia, o teste do
/// `machine_rebooted` com folga. O multiplexador que caiu ou foi trocado com a máquina de pé dá `None`.
pub fn rebooted(mux_started: Option<u64>, boot: u64) -> Option<u64> {
    mux_started.filter(|before| boot > before.saturating_add(BOOT_SLACK_S)).map(|_| boot)
}

/// O turno da fotografia: aberto quando a sessão trabalhava. No Claude vai junto a última linha da conversa
/// principal, para saber depois do reboot se a resposta final chegou antes da queda.
fn turn_mark(provider: AgentProvider, state: &str, jsonl: Option<&str>) -> (bool, Option<String>) {
    if state != "working" { return (false, None); }
    let last = jsonl.filter(|_| provider == AgentProvider::Claude)
        .and_then(|j| crate::session_write::limit_switch::file_tail(Path::new(j)))
        .and_then(|tail| crate::session_write::limit_switch::last_main_line(&tail))
        .and_then(|line| line["uuid"].as_str().map(str::to_owned));
    (true, last)
}

/// A linha que fecha o turno: a resposta final, o erro da API, a resposta sintética da interrupção ou o
/// "[Request interrupted by user" da pessoa. A sintética com `tool_use` é chamada no meio do turno (o REPL grava
/// assim), não fim.
fn closes_turn(line: &Value) -> bool {
    let content = &line["message"]["content"];
    if line["type"] == "user" {
        let first = content.as_str().or_else(|| content.as_array().and_then(|parts| parts.iter().find_map(|p| p["text"].as_str())));
        return first.is_some_and(|t| t.starts_with("[Request interrupted by user"));
    }
    let tool_call = content.as_array().is_some_and(|parts| parts.iter().any(|p| p["type"] == "tool_use"));
    line["message"]["stop_reason"] == "end_turn" || line["isApiErrorMessage"] == true
        || (line["message"]["model"] == "<synthetic>" && !tool_call)
}

/// O turno do Claude segue aberto no fim do transcript: nada depois de `last_line` o fechou. Sem a linha no
/// fim lido (o turno escreveu muito depois dela), decide a última linha da conversa principal.
fn claude_turn_open(tail: &str, last_line: Option<&str>) -> bool {
    let main: Vec<Value> = tail.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(crate::session_write::limit_switch::is_main_line).collect();
    if main.is_empty() { return false; }
    let after = match last_line.and_then(|id| main.iter().rposition(|line| line["uuid"] == id)) {
        Some(at) => &main[at + 1..],
        None => &main[..],
    };
    after.last().is_none_or(|last| !closes_turn(last))
}

/// O que a continuação depois do reboot usa do servidor; nos testes, um falso.
pub(crate) trait Resume: Send + Sync {
    fn send<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// `id` é o `entry_id` da nota; `call`, o id da chamada na fila.
    fn note<'a>(&'a self, name: &'a str, id: &'a str, call: &'a str, text: String, meta: Value) -> BoxFuture<'a, Result<(), String>>;
    fn diary(&self, name: &str, code: &str, reason: &'static str);
    fn now(&self) -> f64;
    fn hhmm(&self, at: f64) -> String;
}

pub(crate) struct LiveResume<'s>(pub(crate) &'s crate::routes::AppState);

impl Resume for LiveResume<'_> {
    fn send<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { crate::session_write::input::send_text(self.0, name, text).await.map(|_| ()) })
    }

    fn note<'a>(&'a self, name: &'a str, id: &'a str, call: &'a str, text: String, meta: Value) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { crate::notice_actions::note(self.0, name, id, call, &text, meta).await })
    }

    fn diary(&self, name: &str, code: &str, reason: &'static str) { self.0.diag.report(CONTINUE_EVENT, name, code, reason); }

    fn now(&self) -> f64 { crate::state::monitor::wall_now() }

    fn hhmm(&self, at: f64) -> String { crate::auto_continue::hhmm(at) }
}

/// O turno cortado pelo reboot continua uma vez por boot: a chave do registro é o boot e os tetos valem.
/// A nota troca o texto da queda pelo do reboot (`cause`). `true`: o texto saiu.
pub(crate) async fn continue_after_reboot(resume: &dyn Resume, ledger: &std::sync::Mutex<Ledger>, name: &str, boot: u64) -> bool {
    let key = format!("boot:{boot}");
    let lock = || ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let allowed = lock().allow(name, Source::Reboot, &key, StopKind::Other, resume.now());
    if let Err(cap) = allowed {
        resume.diary(name, &format!("auto_continue_capped:{}", cap.code()), "continuar depois do reboot: um teto do registro barrou");
        return false;
    }
    let sent = resume.send(name, hangar_auto_continue::text::REBOOT).await;
    let at = resume.now();
    // A hora da parada não se sabe: a nota leva a do boot.
    let mut meta = json!({"kind": "auto_continue", "cause": hangar_auto_continue::CAUSE_REBOOT, "stopped_at": boot as f64, "count": 1});
    let (state, line) = match &sent {
        Ok(()) => {
            lock().record(name, Source::Reboot, &key, StopKind::Other, at);
            resume.diary(name, "auto_continue_sent", "continuar depois do reboot: o turno cortado seguiu");
            meta["continued_at"] = json!(at);
            ("continued", format!("O computador reiniciou no meio do turno; continuei às {}.", resume.hhmm(at)))
        }
        Err(code) => {
            resume.diary(name, &format!("auto_continue_failed:{code}"), "continuar depois do reboot: o envio do continue foi recusado");
            meta["code"] = json!(code);
            ("failed", format!("O computador reiniciou no meio do turno; não consegui continuar ({code})."))
        }
    };
    meta["state"] = json!(state);
    let id = format!("autocont:{key}");
    if let Err(code) = resume.note(name, &id, &format!("{id}:{state}"), line, meta).await {
        resume.diary(name, &format!("auto_continue_note_failed:{code}"), "continuar depois do reboot: a nota da conversa não foi escrita");
    }
    sent.is_ok()
}

/// Por que o turno aberto no reboot não continua, pelo que a agenda confere com o estado assentado (mensagem
/// da pessoa na fila ou depois do boot, pergunta aberta, orquestração, troca de agente, turno andando); `None`:
/// continua. Sessão fora da lista ou fatos que não se leem não provam nada e não continuam.
fn reboot_blocked(facts: &Result<Option<Facts>, String>) -> Option<String> {
    match facts {
        Err(code) => Some(format!("facts_unavailable:{code}")),
        Ok(None) => Some("not_listed".to_owned()),
        Ok(Some(facts)) => facts.blocker(true).map(str::to_owned),
    }
}

/// Lidos com o agente de pé. A linha da sessão recém-aberta pode faltar na lista de um tique atrás.
async fn restored_facts(auto: &crate::auto_continue::AutoContinue, name: &str, boot: u64) -> Result<Option<Facts>, String> {
    let mut facts = auto.restored_facts(name, boot as f64).await;
    for _ in 0..LISTED_TRIES {
        if !matches!(facts, Ok(None)) { break; }
        tokio::time::sleep(LISTED_WAIT).await;
        facts = auto.restored_facts(name, boot as f64).await;
    }
    facts
}

const LISTED_TRIES: u32 = 3;
const LISTED_WAIT: Duration = Duration::from_secs(2);

/// O agente subiu depois do reboot: confere o que a agenda conferiria e, sem nada barrando, continua.
async fn continue_restored(st: &crate::routes::AppState, name: &str, boot: u64) {
    let Some(auto) = st.auto_continue.get() else { return };
    if let Some(why) = reboot_blocked(&restored_facts(auto, name, boot).await) {
        st.diag.report(CONTINUE_EVENT, name, &format!("auto_continue_skipped:{why}"), "continuar depois do reboot: o turno não continua");
        return;
    }
    continue_after_reboot(&LiveResume(st), &auto.ledger, name, boot).await;
}

/// O boot cujo turno cortado continua quando o agente subir; `None`: só reabre. Lido antes de reabrir: a vida
/// nova escreve no mesmo transcript.
fn reboot_resume(host: &super::server::ServerHost, st: &crate::routes::AppState, key: &str, entry: &Entry, reboot: Option<u64>) -> Option<u64> {
    let boot = reboot.filter(|_| entry.turn_open)?;
    let why = reboot_skip(super::open::OpenHost::home(host), &super::open::OpenHost::server_projects(host), key, entry);
    if let Some(why) = why {
        st.diag.report(CONTINUE_EVENT, &entry.name, &format!("auto_continue_skipped:{why}"), "continuar depois do reboot: o turno não continua");
    }
    why.is_none().then_some(boot)
}

/// Por que o turno aberto no reboot não continua, pelo spec e pelo fim do transcript; `None`: continua.
fn reboot_skip(home: &Path, server_projects: &Path, key: &str, entry: &Entry) -> Option<&'static str> {
    if !matches!(entry.provider, AgentProvider::Claude | AgentProvider::Codex) { return Some("provider"); }
    let Ok(Some(spec)) = super::record::read(home, key) else { return Some("no_spec") };
    if spec.auto_continue_off { return Some("off"); }
    if entry.provider == AgentProvider::Claude {
        let Some(conversation) = entry.conversation.as_deref() else { return Some("no_conversation") };
        let tail = crate::session_write::limit_switch::file_tail(&super::claude::transcript(&spec, conversation, server_projects));
        if !tail.is_some_and(|tail| claude_turn_open(&tail, entry.last_line.as_deref())) { return Some("turn_ended"); }
    }
    None
}

/// Reabre uma sessão e grava o resultado no diário.
/// Quanto o restore espera o agente sair do shell depois de abrir.
const AGENT_WAIT: Duration = Duration::from_secs(20);
/// Passadas de reconferência de quem abriu e não mostrou o agente, antes de desistir.
const AGENT_TRIES: u32 = 20;
pub const AGENT_MISSING: &str = "restore_agent_not_started";
pub const MUX_SILENT: &str = "restore_mux_unavailable";

/// O problema na linha da sessão sem agente: o canal de status do terminal existe sem ator.
fn agent_problem(st: &crate::routes::AppState, name: &str, shown: bool) {
    let Some(runtime) = st.state.runtime.get() else { return };
    let sender = runtime.terminal_status_sender(name);
    if shown { crate::runtime::terminal_status::publish_problem(&sender, AGENT_MISSING, "a sessão reabriu e o agente não subiu no terminal"); }
    else { crate::runtime::terminal_status::clear_problem(&sender, AGENT_MISSING); }
}

/// Onde está um agente vivo da conversa que a restauração vai retomar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seat {
    /// Dentro do servidor de agora: a conversa já está aberta por outro caminho.
    Inside,
    /// Pane de um servidor tmux que já acabou: ninguém o alcança.
    DeadServer,
    /// Fora do tmux, ou noutro servidor vivo (`-L`, `-S`): pode ser o trabalho de alguém.
    Elsewhere,
}

#[derive(Debug, PartialEq, Eq)]
enum Holders {
    /// Ninguém: o `--resume` é o único processo nela.
    Free,
    /// Já aberta no servidor de agora: não há o que restaurar.
    AlreadyOpen,
    /// Algum agente de fora do Hangar: a restauração recua sem encerrar nada.
    Open,
    /// Só agentes de servidor tmux acabado: saem antes do `--resume`.
    Orphans(Vec<i64>),
}

fn verdict(holders: &[(i64, Seat)]) -> Holders {
    if holders.is_empty() { return Holders::Free; }
    if holders.iter().any(|(_, seat)| *seat == Seat::Elsewhere) { return Holders::Open; }
    if holders.iter().any(|(_, seat)| *seat == Seat::Inside) { return Holders::AlreadyOpen; }
    Holders::Orphans(holders.iter().map(|(pid, _)| *pid).collect())
}

/// O pid do servidor na variável `TMUX` de um pane (`<socket>,<pid do servidor>,<sessão>`).
fn tmux_server_of(value: &str) -> Option<i64> {
    value.split(',').nth(1)?.trim().parse().ok()
}

/// Quem herda o órfão cujo pai saiu: o init ou o gerenciador de serviços do usuário. O agente com pai vivo
/// noutro lugar (um terminal aberto de dentro do pane, com a `TMUX` herdada) não é órfão.
fn is_reaper(pid: i64, argv0: Option<&str>) -> bool {
    pid == 1 || argv0.is_some_and(|arg| Path::new(arg).file_name().is_some_and(|name| name == "systemd"))
}

/// Os processos abaixo de `root`.
fn descendants(children: &crate::list::procs::ChildrenMap, root: i64) -> HashSet<i64> {
    let mut seen = HashSet::new();
    let mut queue: Vec<i64> = children.get(&root).cloned().unwrap_or_default();
    while let Some(pid) = queue.pop() {
        if seen.insert(pid) { queue.extend(children.get(&pid).into_iter().flatten().copied()); }
    }
    seen
}

/// Prazo para o agente órfão sair depois do `SIGTERM`, e depois do `SIGKILL`.
const ORPHAN_EXIT: Duration = Duration::from_secs(5);
const ORPHAN_KILL: Duration = Duration::from_secs(2);

/// Encerra os processos (pid, nascimento) e espera saírem; `false` se algum seguiu vivo. Só recebe sinal quem
/// ainda tem o nascimento lido antes: o pid que saiu no meio e foi reaproveitado não é dele.
#[cfg(unix)]
async fn end_orphans(targets: &[(i64, f64)], born: impl Fn(i64) -> Option<f64>) -> bool {
    let alive = |(pid, at): (i64, f64)| born(pid).is_some_and(|now| (now - at).abs() < 1.0);
    let send = |signal: i32| for &target in targets {
        if alive(target) && let Ok(pid) = i32::try_from(target.0) { unsafe { libc::kill(pid, signal); } }
    };
    for (signal, wait) in [(libc::SIGTERM, ORPHAN_EXIT), (libc::SIGKILL, ORPHAN_KILL)] {
        send(signal);
        let deadline = tokio::time::Instant::now() + wait;
        while targets.iter().any(|&t| alive(t)) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !targets.iter().any(|&t| alive(t)) { return true; }
    }
    false
}

#[cfg(not(unix))]
async fn end_orphans(_targets: &[(i64, f64)], _born: impl Fn(i64) -> Option<f64>) -> bool { false }

/// Antes do `--resume`: a conversa presa num agente vivo não ganha um segundo processo. Só o agente cujo
/// servidor tmux já acabou sai; dentro do servidor de agora, ou fora do tmux, a restauração recua.
async fn release_conversation(st: &crate::routes::AppState, program: &std::ffi::OsStr, entry: &Entry) -> Result<(), String> {
    if entry.provider != AgentProvider::Claude || cfg!(windows) { return Ok(()); }
    let Some(sid) = entry.conversation.clone() else { return Ok(()) };
    let server = server_pid(program).await.map(i64::from);
    let list = st.list.clone();
    let looked_sid = sid.clone();
    let looked = tokio::task::spawn_blocking(move || {
        let (dirs, _) = list.state_dirs_blocking().map_err(|e| e.code.to_owned())?;
        let procs = list.env().procs.clone();
        // Pid reaproveitado por outro programa não é dono da conversa.
        let claude = |argv: &[String]| argv.iter().any(|arg| Path::new(arg).file_name().is_some_and(|n| n.to_string_lossy().starts_with("claude")));
        let pids: Vec<i64> = crate::list::facts_files::native_pids(&dirs, &looked_sid).into_iter()
            .filter(|pid| procs.start_time(*pid).is_some() && claude(&procs.argv(*pid))).collect();
        if pids.is_empty() { return Ok((dirs, Vec::new())); }
        let children = procs.children(Duration::ZERO).map_err(|_| "restore_procs_unreadable".to_owned())?;
        let inside = server.map(|pid| descendants(&children, pid)).unwrap_or_default();
        let parent = |pid: i64| children.iter().find(|(_, kids)| kids.contains(&pid)).map(|(parent, _)| *parent);
        let holders = pids.into_iter().map(|pid| {
            let seat = if inside.contains(&pid) { Seat::Inside } else {
                let dead = procs.env_var(pid, "TMUX").ok().flatten().and_then(|v| tmux_server_of(&v.to_string_lossy()))
                    .is_some_and(|owner| procs.start_time(owner).is_none());
                let reaped = parent(pid).is_some_and(|p| is_reaper(p, procs.argv(p).first().map(String::as_str)));
                if dead && reaped { Seat::DeadServer } else { Seat::Elsewhere }
            };
            let below: Vec<(i64, f64)> = descendants(&children, pid).into_iter().filter_map(|p| Some((p, procs.start_time(p)?))).collect();
            (pid, seat, procs.start_time(pid), below)
        }).collect::<Vec<_>>();
        Ok::<_, String>((dirs, holders))
    }).await.map_err(|_| "restore_spec_job".to_owned())?;
    let (dirs, holders) = looked?;
    let seats: Vec<(i64, Seat)> = holders.iter().map(|(pid, seat, _, _)| (*pid, *seat)).collect();
    match verdict(&seats) {
        Holders::Free => Ok(()),
        Holders::AlreadyOpen => Err(ALREADY_OPEN.into()),
        Holders::Open => Err("restore_conversation_open".into()),
        Holders::Orphans(pids) => {
            // As ferramentas e os servidores MCP do órfão saem junto: seguiriam mexendo na pasta da sessão retomada.
            let mut targets: Vec<(i64, f64)> = holders.iter().filter_map(|(pid, _, born, _)| Some((*pid, (*born)?))).collect();
            let below: Vec<(i64, f64)> = holders.into_iter().flat_map(|(_, _, _, below)| below).filter(|(pid, _)| !pids.contains(pid)).collect();
            targets.extend(below.iter().copied());
            let procs = st.list.env().procs.clone();
            let ended = end_orphans(&targets, |pid| procs.start_time(pid)).await;
            if ended {
                // O `SIGKILL` não deixa o agente apagar o registro nativo dele, e o pid reaproveitado o faria contar como vivo.
                let (dirs, sid, agents) = (dirs, sid, pids.clone());
                let _ = tokio::task::spawn_blocking(move || crate::list::facts_files::forget_native(&dirs, &sid, &agents)).await;
            }
            crate::diag::record_blocking(crate::diag::diary_dir().as_deref(), &[json!({"evento": "session.restore_orphans_ended",
                "nivel": if ended { "aviso" } else { "erro" }, "sessao": entry.name, "pids": pids, "descendants": below.len(), "ended": ended,
                "detalhe": "agentes da conversa de um servidor tmux acabado, encerrados antes de retomá-la"})], "restore");
            if ended { Ok(()) } else { Err("restore_conversation_running".into()) }
        }
    }
}

/// A conversa já está aberta no servidor de agora: a restauração é pulada, sem erro.
pub(crate) const ALREADY_OPEN: &str = "restore_already_open";

/// O agente que demora fica para a reconferência; a continuação do turno cortado é de quem chama (`continue_later`).
pub(crate) async fn restore_one(host: &super::server::ServerHost, st: &crate::routes::AppState, program: &std::ffi::OsStr, key: &str, entry: &Entry,
                                orphan: Option<&super::fallen::Fallen>) -> Result<(), String> {
    // A sessão pode estar viva na outra máquina: nunca as duas.
    if crate::machine_move::guard::blocks(super::open::OpenHost::home(host), &entry.name) {
        return Err(crate::machine_move::guard::BUSY.into());
    }
    let mut result = match release_conversation(st, program, entry).await {
        Ok(()) => reopen(host, st, key, entry, orphan).await,
        Err(code) => Err(code),
    };
    // Restaurada é o agente de pé: o `new-session` volta antes de o shell soltar o comando.
    // A conversa do OpenCode não mora no pane.
    if result.is_ok() && !matches!(entry.provider, AgentProvider::Codex | AgentProvider::OpenCode) {
        match agent_up(program, &entry.name, AGENT_WAIT).await {
            Some(true) => {}
            Some(false) => { agent_problem(st, &entry.name, true); result = Err(AGENT_MISSING.into()); }
            // O multiplexador calado não diz que o agente faltou: o código é dele, e a reconferência decide.
            None => result = Err(MUX_SILENT.into()),
        }
    }
    if result.is_ok() { super::fallen::remove(super::open::OpenHost::home(host), &entry.name); }
    let mut event = json!({"evento": "sessao.restaurada", "nivel": "ok", "sessao": entry.name, "provider": entry.provider.name()});
    if let Err(code) = &result && code == ALREADY_OPEN {
        event["evento"] = json!("sessao.restauro_pulada");
        event["nivel"] = json!("aviso");
        event["codigo"] = json!(code);
        event["detalhe"] = json!("a conversa já está aberta no servidor de agora");
    } else if let Err(code) = &result {
        tracing::warn!(session = %entry.name, code = %code, "sessão com terminal não restaurada");
        event["evento"] = json!("sessao.restauro_falhou");
        event["nivel"] = json!("erro");
        event["codigo"] = json!(code);
    }
    crate::diag::record_blocking(crate::diag::diary_dir().as_deref(), &[event], "restore");
    result
}

/// Em tarefa própria: os fatos esperam a lista e a adoção, e a sessão seguinte não espera por eles.
fn continue_later(st: &Arc<crate::routes::AppState>, name: &str, boot: u64) {
    let (st, name) = (st.clone(), name.to_owned());
    tokio::spawn(async move { continue_restored(&st, &name, boot).await });
}

/// Limite de sessões com terminal restauradas em paralelo após queda do multiplexador ou reboot.
const RESTORE_CONCURRENCY: usize = 4;

async fn run_bounded_async<T, R, F, Fut>(items: Vec<T>, limit: usize, work: F) -> Vec<R>
where
    F: Fn(T) -> Fut,
    Fut: std::future::Future<Output = R>,
{
    let semaphore = tokio::sync::Semaphore::new(limit.max(1));
    let work = &work;
    let semaphore = &semaphore;
    futures_util::future::join_all(items.into_iter().map(|item| async move {
        let _permit = semaphore.acquire().await.expect("semáforo aberto durante a execução");
        work(item).await
    }))
    .await
}

/// A cada `EVERY`: com outro servidor do multiplexador que o da fotografia (a subida depois do reboot, ou o
/// tmux que caiu com o Rust de pé), reabre o que ele perdeu; com o mesmo, fotografa. No Windows decide só
/// na subida (`windows_startup`).
pub async fn run(st: Arc<crate::routes::AppState>, home: PathBuf, program: std::ffi::OsString, readiness:crate::startup::Readiness) {
    let mut snap = read(&home);
    let (mut attempts, mut done) = (std::collections::HashMap::new(), HashSet::new());
    let mut last_count: Option<u64> = None;
    let mut known = HashMap::new();
    let mut windows: Option<bool> = None;
    // As sessões da versão antiga, sem spec, voltam uma vez por subida (`legacy_restore`).
    let mut legacy = false;
    // As que abriram sem o agente aparecer: reconferidas a cada passada, com o boot do turno a continuar.
    let mut waiting: Vec<LateAgent> = Vec::new();
    // A última recusa por servidor antigo vivo que foi ao diário: uma linha por situação, não uma por passada.
    let mut told: Option<Lost> = None;
    let mut revives = 0;
    // Sessões que voltaram nesta subida, para a etapa `restore` da telemetria.
    let mut restored = 0u64;
    loop {
        waiting = recheck(&st, &program, std::mem::take(&mut waiting)).await;
        let ((current, count), live, ()) = tokio::join!(
            mux_now(&program),
            async {
                st.list.discover(None).await.ok().map(|rows| rows.iter().map(|r| r.name.clone()).collect::<HashSet<String>>())
            },
            super::orphans::scan(&home, &snap),
        );
        if let Some(names) = &live { super::fallen::forget_live(&home, names); }
        if cfg!(windows) && windows.is_none() { windows = windows_startup(current, &snap); }
        if !cfg!(windows) && !snap.stranded.is_empty() {
            let now_pid = server_pid(&program).await;
            let servers: Vec<(u64, Option<u32>)> = snap.stranded.iter().map(|old| (old.mux_started, old.mux_pid)).collect();
            let gone = tokio::task::spawn_blocking(move || servers.into_iter()
                .map(|(started, pid)| previous_server(started, pid, now_pid) == Previous::Gone).collect::<Vec<_>>()).await.unwrap_or_default();
            if unstrand(&mut snap, &gone) {
                // A contagem era do servidor de agora: não diz que a última sessão do antigo terminou sozinha.
                last_count = None;
                tracing::info!(code = "mux_stranded_gone", "o servidor antigo do multiplexador acabou; as sessões dele voltam a ser restauradas");
                if let Err(error) = write(&home, &snap) {
                    tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "fotografia das sessões não gravada");
                }
            }
        }
        let discovered=live.is_some();
        let same = if cfg!(windows) { windows == Some(false) } else { matches!(current, MuxStart::Started(at) if snap.mux_started == Some(at)) };
        // Restaurando no Windows: volta tudo o que não está vivo, como na subida sem servidor.
        let current = if cfg!(windows) && windows == Some(true) { MuxStart::NoServer } else { current };
        hold(&snap, same);
        // O servidor da fotografia vivo nunca ganha outro por cima: os agentes dele ficariam órfãos e em dobro.
        if !same && !cfg!(windows) && let Some(started) = snap.mux_started {
            let now_pid = if matches!(current, MuxStart::Started(_)) { server_pid(&program).await } else { None };
            let recorded = snap.mux_pid;
            let previous = tokio::task::spawn_blocking(move || previous_server(started, recorded, now_pid)).await.unwrap_or(Previous::Unsure);
            let mut lost = on_lost(current, previous);
            if matches!(lost, Lost::Revive(_)) && revives >= REVIVE_TRIES { lost = Lost::Leave; }
            if lost != Lost::Restore {
                let signaled = matches!(lost, Lost::Revive(pid) if revive(pid));
                if matches!(lost, Lost::Revive(_)) { revives += 1; }
                if told != Some(lost) { note_previous_alive(lost, signaled, snap.sessions.len()); told = Some(lost); }
                finish(&readiness, restored);
                if lost == Lost::Leave && let MuxStart::Started(at) = current {
                    let old = match previous { Previous::Alive(pid) => Some(pid), _ => snap.mux_pid };
                    strand(&mut snap, old, at, now_pid);
                    if let Err(error) = write(&home, &snap) {
                        tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "fotografia das sessões não gravada");
                    }
                }
                tokio::time::sleep(if signaled { Duration::from_secs(1) } else { EVERY }).await;
                continue;
            }
        }
        (told, revives) = (None, 0);
        match (same, live.and_then(|live| to_restore(&snap, current, &live))) {
            (true, _) => {
                if discovered && waiting.is_empty() {finish(&readiness, restored);}
                last_count = count;
                if let Some(alive) = alive(&st, &home, &program, &mut known, &snap).await {
                    // O psmux não decide o restore pela hora do servidor; ela fica para dizer depois se a máquina reiniciou.
                    let started = match current { MuxStart::Started(at) if cfg!(windows) => Some(at), _ => snap.mux_started };
                    let mut next = observe(&snap, &alive, now(), started);
                    let mut closed = CLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let fell = vanished(&snap, &next, &closed);
                    let gone: Vec<serde_json::Value> = fell.iter().map(|(_, entry)| json!({
                        "evento": "sessao.sumiu", "nivel": "aviso", "sessao": entry.name, "codigo": "session_gone_without_close",
                        "conversa": entry.conversation, "detalhe": "a sessão saiu do multiplexador sem o fechamento pelo Hangar"})).collect();
                    if !gone.is_empty() { crate::diag::record_blocking(crate::diag::diary_dir().as_deref(), &gone, "sessão sumida"); }
                    for (key, entry) in fell {
                        tokio::spawn(confirm_fallen(home.clone(), program.clone(), key, entry, vanish_seen()));
                    }
                    drop_closed(&mut next, &mut closed);
                    if next != snap {
                        if let Err(error) = write(&home, &next) {
                            tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "fotografia das sessões não gravada");
                        }
                        snap = next;
                    }
                }
            }
            // Sem a lista ou sem o multiplexador não se sabe o que existe: nada é reaberto por cima.
            (false, None) => tracing::warn!(code = "session_restore_undecided", "sem a lista ou o multiplexador; o restore espera"),
            (false, Some(_)) if ended_by_itself(&mut snap, last_count.take(), stopping().await) => {
                finish(&readiness, restored);
                tracing::info!("a última sessão do multiplexador terminou sozinha; nada a restaurar");
                if let MuxStart::Started(at) = current { (snap.mux_started, snap.mux_pid) = (Some(at), server_pid(&program).await); }
                if let Err(error) = write(&home, &snap) {
                    tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "fotografia das sessões não gravada");
                }
            }
            (false, Some(pending)) => {
                let pending: Vec<(String, Entry)> = pending.into_iter().filter(|(key, _)| !done.contains(key)).collect();
                if !pending.is_empty() {
                    tracing::info!(count = pending.len(), "restaurando as sessões com terminal que o multiplexador perdeu");
                    if attempts.is_empty() {
                        let event = mux_lost_event(snap.mux_started, current, pending.len()).await;
                        crate::diag::record_blocking(crate::diag::diary_dir().as_deref(), &[event], "multiplexador perdido");
                    }
                }
                let mut results = Vec::new();
                // Só o reboot da máquina continua o turno cortado; o multiplexador que caiu com ela de pé só reabre.
                let reboot = rebooted(snap.mux_started, sysinfo::System::boot_time());
                if !pending.is_empty() {
                    let host = super::server::ServerHost::new(st.clone()).await;
                    let restore_entry = |(key, entry): (String, Entry)| {
                        let host = &host;
                        let st = &st;
                        let program = &program;
                        async move {
                            let resume = reboot_resume(host, st, &key, &entry, reboot);
                            let result = restore_one(host, st, program, &key, &entry, None).await;
                            (key, entry, resume, result)
                        }
                    };
                    // Sem servidor tmux no ar, restaura em série até que o servidor suba antes de paralelizar as demais.
                    let outcomes = if matches!(current, MuxStart::NoServer) && pending.len() > 1 {
                        let mut items = pending.into_iter();
                        let mut all = Vec::new();
                        while let Some(item) = items.next() {
                            let outcome = restore_entry(item).await;
                            let started = outcome.3.is_ok() || server_pid(&program).await.is_some();
                            all.push(outcome);
                            if started {
                                break;
                            }
                        }
                        let rest: Vec<_> = items.collect();
                        if !rest.is_empty() {
                            all.extend(run_bounded_async(rest, RESTORE_CONCURRENCY, restore_entry).await);
                        }
                        all
                    } else {
                        run_bounded_async(pending, RESTORE_CONCURRENCY, restore_entry).await
                    };
                    for (key, entry, resume, result) in outcomes {
                        if result.is_ok() && let Some(boot) = resume { continue_later(&st, &entry.name, boot); }
                        if result.as_ref().err().is_some_and(|code| code == AGENT_MISSING || code == MUX_SILENT) { waiting.push((entry, 0, resume)); }
                        results.push((key, result));
                    }
                }
                restored += results.iter().filter(|(_, result)| result.is_ok()).count() as u64;
                // Só com nada mais a tentar o servidor de agora (o restore pode tê-lo subido) passa a ser o da
                // fotografia; antes disso as entradas ficam, e um reinício só do Rust não reabre nada.
                if settle(&results, &mut attempts, &mut done) {
                    if cfg!(target_os = "linux") && !legacy {
                        legacy = true;
                        super::legacy_restore::after_restore(&st, &home, &program).await;
                    }
                    if waiting.is_empty() {finish(&readiness, restored);}
                    if cfg!(windows) {
                        windows = Some(false);
                        attempts.clear();
                        done.clear();
                    } else if let MuxStart::Started(at) = mux_start(&program).await {
                        (snap.mux_started, snap.mux_pid) = (Some(at), server_pid(&program).await);
                        attempts.clear();
                        done.clear();
                    }
                }
            }
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// A restauração da subida decidiu: libera quem espera e conta a etapa uma vez por vida.
fn finish(readiness: &hangar_core::startup::Readiness, restored: u64) {
    readiness.finish();
    crate::diag::count_restored(restored);
}

/// A sessão que abriu sem o agente aparecer, as passadas já feitas e o boot do turno a continuar.
type LateAgent = (Entry, u32, Option<u64>);

/// Reconfere quem abriu sem o agente: o que subiu vai ao diário como restaurada, perde o problema e continua o
/// turno do reboot; o que esgotou as passadas vai como falha definitiva; o resto espera a próxima.
async fn recheck(st: &Arc<crate::routes::AppState>, program: &std::ffi::OsStr, waiting: Vec<LateAgent>) -> Vec<LateAgent> {
    let mut left = Vec::new();
    for (entry, tries, resume) in waiting {
        let (event, code) = match agent_up(program, &entry.name, Duration::ZERO).await {
            Some(true) => { agent_problem(st, &entry.name, false); ("sessao.restaurada", "restore_agent_late") }
            _ if tries + 1 >= AGENT_TRIES => ("sessao.restauro_falhou", "restore_agent_never_started"),
            _ => { left.push((entry, tries + 1, resume)); continue; }
        };
        let nivel = if event == "sessao.restaurada" { "ok" } else { "erro" };
        crate::diag::record_blocking(crate::diag::diary_dir().as_deref(),
            &[json!({"evento": event, "nivel": nivel, "sessao": entry.name, "provider": entry.provider.name(), "codigo": code})], "restore");
        let Some(boot) = resume else { continue };
        if event == "sessao.restaurada" { continue_later(st, &entry.name, boot); }
        else { st.diag.report(CONTINUE_EVENT, &entry.name, "auto_continue_skipped:agent_never_started", "continuar depois do reboot: o agente não subiu"); }
    }
    left
}

/// A tarefa do restore, com o runtime e as pastas da lista de pé.
pub fn spawn(st: Arc<crate::routes::AppState>,readiness:crate::startup::Readiness) -> Option<tokio::task::JoinHandle<()>> {
    let dirs = st.list.env().dirs.clone()?;
    st.state.runtime.get()?;
    let program = st.list.env().capture_program.clone();
    // Antes da primeira rodada da varredura de grupos: até o restore decidir, a fotografia segura os nomes.
    hold(&read(&dirs.home), false);
    Some(tokio::spawn(run(st, dirs.home, program,readiness)))
}

#[cfg(test)]
mod tests {
    /// SF6: o spec ilegível de uma sessão viva vai ao diário; o ausente não.
    #[test]
    fn an_unreadable_spec_of_a_live_session_goes_to_the_diary() {
        let home = tempfile::tempdir().unwrap();
        let key = "ab".repeat(16);
        assert_eq!(super::recorded(home.path(), &key, "s1").1, None, "sem registro: nada a dizer");
        let dir = super::super::record::dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{key}.json")), "{torto").unwrap();
        let (spec, line) = super::recorded(home.path(), &key, "s1");
        assert!(spec.is_none());
        let line = line.expect("linha do diário");
        assert_eq!((line["codigo"].as_str(), line["sessao"].as_str()), (Some("session_restore_spec_unreadable"), Some("s1")));
    }

    use super::*;

    /// Cadastro ilegível não tira a sessão da fotografia: a do convidado fica com o convidado que a entrada tinha.
    #[tokio::test]
    async fn an_unreadable_guest_file_keeps_the_guest_the_entry_had() {
        let home = tempfile::tempdir().unwrap();
        let guests = home.path().join("guests.json");
        std::fs::write(&guests, "{ilegível").unwrap();
        let mut st = crate::routes::AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
            auth_token: "dono".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        st.login_guests = Arc::new(crate::login_guests::Service::new(crate::login_guests::Settings { guests, vault: home.path().join("vault.json"),
            runtime_config: home.path().join("config.json"), sync_enabled: false, bootstrap: String::new(), secret: b"fixture".to_vec(),
            secure: false, rate_max: 10.into(), rate_window: 300.into() }));
        let before = Entry { guest: Some("ana".into()), ..entry("dela", None) };
        assert_eq!(snapshot_guest(&st, "dela", Some(&before)).await.as_deref(), Some("ana"));
        assert_eq!(snapshot_guest(&st, "do-dono", None).await, None, "a do dono entra sem convidado");
    }

    fn entry(name: &str, conversation: Option<&str>) -> Entry {
        Entry { name: name.into(), provider: AgentProvider::Claude, conversation: conversation.map(str::to_owned), transcript: None, permission_mode: None,
            missing_since: None, unit: None, turn_open: false, last_line: None, guest: None }
    }

    fn recorded(home: &Path, key: &str, provider: AgentProvider, mode: super::super::PermissionMode) {
        let spec = super::super::SessionSpec { version: super::super::SPEC_VERSION, key: key.into(), name: "s1".into(), cwd: "/w".into(), provider,
            surface: Surface::Terminal, account: if provider == AgentProvider::Codex { super::super::Account::Codex { account_id: "default".into() } }
            else { super::super::Account::Default }, account_source: super::super::AccountSource::Default, model: None, effort: None,
            service_tier: None, permission_mode: Some(mode), subagent_model: None, customizations: None, jev: false, code_mode: false, read_only: false,
            worktree: None, creator: None, created_at: 1.0, conversation: Some("c1".into()),
            name_auto: None, rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, description: None, description_suggestion: None, description_auto_done: false, hooks_off: false,
            auto_continue_off: false, scheduled_task: None, bench_env: None, bench_isolation: None };
        super::super::record::write(home, &spec).unwrap();
    }

    /// A mudança de máquina que falhou deixa a do OpenCode sem sidecar: a linha caída a reabre também sem terminal.
    #[test]
    fn only_an_opencode_session_comes_back_without_a_terminal() {
        let home = tempfile::tempdir().unwrap();
        let resolve = |provider: AgentProvider, key: &str| {
            recorded(home.path(), key, provider, super::super::PermissionMode::Manual);
            let mut spec = super::super::record::read(home.path(), key).unwrap().unwrap();
            spec.surface = Surface::Headless;
            super::super::record::write(home.path(), &spec).unwrap();
            resolved_for(home.path(), home.path(), key, &Entry { provider, ..entry("s1", Some("ses_a1")) })
        };
        let back = resolve(AgentProvider::OpenCode, &"a".repeat(32)).unwrap();
        assert_eq!((back.resume.as_deref(), back.restore), (Some("ses_a1"), true));
        assert_eq!(resolve(AgentProvider::Pi, &"b".repeat(32)).err().as_deref(), Some("restore_no_spec"));
    }

    /// Servidor da fotografia vivo: nunca outro por cima. Sem servidor no socket, ele recria o socket; com
    /// outro já lá, ou na dúvida sobre qual é, fica como está. Só o acabado (ou o tmux calado) segue o caminho de sempre.
    #[test]
    fn a_live_previous_server_is_revived_never_replaced() {
        assert_eq!(on_lost(MuxStart::NoServer, Previous::Gone), Lost::Restore);
        assert_eq!(on_lost(MuxStart::Started(50), Previous::Gone), Lost::Restore);
        assert_eq!(on_lost(MuxStart::NoServer, Previous::Alive(1501)), Lost::Revive(1501));
        assert_eq!(on_lost(MuxStart::Started(50), Previous::Alive(1501)), Lost::Leave);
        assert_eq!(on_lost(MuxStart::NoServer, Previous::Unsure), Lost::Leave);
        assert_eq!(on_lost(MuxStart::Unknown, Previous::Alive(1501)), Lost::Restore, "tmux calado: o restore só espera, como antes");
    }

    /// Só o agente de servidor tmux acabado sai antes do `--resume`; dentro do servidor de agora ou fora
    /// do tmux, a restauração recua sem encerrar nada.
    #[test]
    fn the_conversation_is_resumed_only_when_no_reachable_agent_holds_it() {
        assert_eq!(verdict(&[]), Holders::Free);
        assert_eq!(verdict(&[(806_094, Seat::DeadServer)]), Holders::Orphans(vec![806_094]));
        assert_eq!(verdict(&[(806_094, Seat::DeadServer), (11, Seat::Inside)]), Holders::AlreadyOpen);
        assert_eq!(verdict(&[(11, Seat::Inside), (7, Seat::Elsewhere)]), Holders::Open);
        assert_eq!(verdict(&[(806_094, Seat::DeadServer), (7, Seat::Elsewhere)]), Holders::Open);
        assert_eq!(tmux_server_of("/tmp/tmux-1000/default,1501,6"), Some(1501));
        assert_eq!(tmux_server_of("lixo"), None);
        let children: crate::list::procs::ChildrenMap = [(1, vec![10]), (10, vec![11]), (2, vec![20])].into();
        assert_eq!(descendants(&children, 1), [10, 11].into());
        assert!(descendants(&children, 99).is_empty());
        assert!(is_reaper(1, Some("/sbin/init")));
        assert!(is_reaper(1500, Some("/usr/lib/systemd/systemd")));
        assert!(!is_reaper(4321, Some("/usr/bin/fish")), "pai vivo noutro terminal: o agente não é órfão");
        assert!(!is_reaper(4321, None));
    }

    /// Com o pid gravado, só ele e nascido perto da hora do servidor da fotografia; sem ele, pelo nascimento.
    /// O servidor de agora nunca conta.
    #[test]
    fn the_previous_server_is_the_recorded_pid_born_at_the_snapshot_time() {
        let servers = [(1501, 1000), (1502, 5000), (1503, 1001), (1504, 1030)];
        assert_eq!(classify_previous(1000, Some(1501), Some(1502), &servers), Previous::Alive(1501));
        assert_eq!(classify_previous(1000, Some(1504), None, &servers), Previous::Alive(1504), "o relógio andou depois que ele subiu");
        assert_eq!(classify_previous(1000, Some(1502), None, &servers), Previous::Gone, "pid reaproveitado depois do reboot");
        assert_eq!(classify_previous(1000, Some(1501), Some(1501), &servers), Previous::Gone, "o de agora");
        assert_eq!(classify_previous(1000, Some(9), None, &servers), Previous::Gone);
        assert_eq!(classify_previous(1000, None, None, &servers), Previous::Unsure);
        assert_eq!(classify_previous(1030, None, None, &servers), Previous::Alive(1504));
        assert_eq!(classify_previous(1000, None, Some(1503), &servers), Previous::Alive(1501));
        assert_eq!(classify_previous(3000, None, None, &servers), Previous::Gone);
    }

    /// O servidor antigo vivo com outro no socket: as sessões dele ficam à parte, seguras e fora da ausência, e
    /// voltam a ser restauradas quando ele acaba; a que reabriu no de agora deixa de esperar.
    #[test]
    fn the_sessions_of_a_live_previous_server_wait_for_it_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut snap = Snapshot { mux_started: Some(1000), mux_pid: Some(77), stranded: Vec::new(),
            sessions: [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", Some("c2"))),
                ("k0".into(), Entry { missing_since: Some(5.0), ..entry("z", Some("c0")) })].into() };
        strand(&mut snap, Some(77), 2000, Some(88));
        assert_eq!((snap.mux_started, snap.mux_pid), (Some(2000), Some(88)));
        assert!(snap.sessions.is_empty());
        let alive: BTreeMap<String, Entry> = [("k3".into(), entry("c", Some("c3")))].into();
        let next = observe(&snap, &alive, 10.0, Some(2000));
        let next = observe(&next, &alive, 10.0 + ABSENT * 2.0, Some(2000));
        assert!(vanished(&snap, &next, &[]).is_empty());
        assert_eq!(next.stranded[0].sessions.keys().collect::<Vec<_>>(), ["k1", "k2"]);
        assert!(next.stranded[0].sessions.values().all(|e| e.missing_since.is_none()));
        assert_eq!(held_names(&next, true), ["a", "b"]);
        let reopened: BTreeMap<String, Entry> = [("k3".into(), entry("c", Some("c3"))), ("k9".into(), entry("a", Some("c1")))].into();
        let mut next = observe(&next, &reopened, 20.0, Some(2000));
        assert_eq!(next.stranded[0].sessions.keys().collect::<Vec<_>>(), ["k2"]);
        write(dir.path(), &next).unwrap();
        assert_eq!(read(dir.path()), next, "a fotografia guarda as que esperam");
        assert!(!unstrand(&mut next, &[false]));
        next.sessions.get_mut("k3").unwrap().missing_since = Some(15.0);
        assert!(unstrand(&mut next, &[true]));
        assert!(next.stranded.is_empty());
        assert_eq!((next.mux_started, next.mux_pid), (Some(1000), Some(77)));
        let live: HashSet<String> = ["a".to_owned()].into();
        let keys = |p: Option<Vec<(String, Entry)>>| p.map(|v| v.into_iter().map(|(k, _)| k).collect::<Vec<_>>());
        assert_eq!(keys(to_restore(&next, MuxStart::Started(2000), &live)), Some(vec!["k2".to_owned()]));
    }

    /// Fechada de propósito, sai também da espera pelo servidor antigo.
    #[test]
    fn forget_drops_a_waiting_session() {
        let dir = tempfile::tempdir().unwrap();
        let stranded = vec![Stranded { mux_started: 1000, mux_pid: Some(77), sessions: [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", None))].into() }];
        write(dir.path(), &Snapshot { mux_started: Some(2000), mux_pid: None, stranded, sessions: BTreeMap::new() }).unwrap();
        forget(dir.path(), "a");
        assert_eq!(read(dir.path()).stranded[0].sessions.keys().collect::<Vec<_>>(), ["k2"]);
        forget(dir.path(), "b");
        assert!(read(dir.path()).stranded.is_empty());
    }

    /// O arquivo gravado antes destes campos lê como turno fechado: nada continua depois do reboot.
    #[test]
    fn an_old_snapshot_reads_without_turn_open() {
        let old = json!({"mux_started": 10, "sessions": {"k1": {"name": "a", "provider": "claude", "conversation": "c1", "unit": "tmux-spawn-x.scope"}}});
        let snap: Snapshot = serde_json::from_value(old).unwrap();
        let entry = &snap.sessions["k1"];
        assert!(!entry.turn_open);
        assert_eq!(entry.last_line, None);
        let written = serde_json::to_value(&snap).unwrap();
        assert!(written["sessions"]["k1"].get("turn_open").is_none() && written["sessions"]["k1"].get("last_line").is_none(),
            "turno fechado não engorda o arquivo");
    }

    fn line(kind: &str, uuid: &str, extra: Value) -> String {
        let mut line = json!({"type": kind, "isSidechain": false, "entrypoint": "cli", "uuid": uuid, "message": {"role": kind, "content": []}});
        for (key, value) in extra.as_object().unwrap() { line["message"][key] = value.clone(); }
        format!("{line}\n")
    }

    /// Trabalhando, a sessão entra na fotografia com o turno aberto e, no Claude, a última linha da conversa
    /// principal; parada, sem nenhum dos dois.
    #[test]
    fn a_working_session_is_recorded_with_its_last_line() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c1.jsonl");
        let side = json!({"type": "assistant", "isSidechain": true, "uuid": "side", "message": {"content": []}});
        std::fs::write(&jsonl, format!("{}{}{side}\n{}\n", line("assistant", "a1", json!({"stop_reason": "tool_use"})),
            line("user", "u1", json!({})), json!({"type": "mode", "mode": "x"}))).unwrap();
        let path = jsonl.to_str();
        assert_eq!(turn_mark(AgentProvider::Claude, "working", path), (true, Some("u1".to_owned())), "a linha do subagente e a de controle não contam");
        assert_eq!(turn_mark(AgentProvider::Claude, "idle", path), (false, None));
        assert_eq!(turn_mark(AgentProvider::Claude, "awaiting_input", path), (false, None));
        assert_eq!(turn_mark(AgentProvider::Codex, "working", None), (true, None), "o Codex não tem a linha");
        let observed = observe(&Snapshot::default(), &[("k1".into(), Entry { turn_open: true, last_line: Some("u1".into()), ..entry("a", Some("c1")) })].into(),
            1.0, Some(1));
        assert!(observed.sessions["k1"].turn_open);
        let gone = observe(&observed, &BTreeMap::new(), 2.0, Some(1));
        assert_eq!(gone.sessions["k1"].last_line.as_deref(), Some("u1"), "o desligamento derruba a sessão; a marca fica");
    }

    #[derive(Default)]
    struct FakeResume {
        sent: std::sync::Mutex<Vec<(String, String)>>,
        notes: std::sync::Mutex<Vec<(String, String, String, Value)>>,
        diary: std::sync::Mutex<Vec<String>>,
    }

    impl Resume for FakeResume {
        fn send<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>> {
            self.sent.lock().unwrap().push((name.to_owned(), text.to_owned()));
            Box::pin(async { Ok(()) })
        }
        fn note<'a>(&'a self, _name: &'a str, id: &'a str, call: &'a str, text: String, meta: Value) -> BoxFuture<'a, Result<(), String>> {
            self.notes.lock().unwrap().push((id.to_owned(), call.to_owned(), text, meta));
            Box::pin(async { Ok(()) })
        }
        fn diary(&self, _name: &str, code: &str, _reason: &'static str) { self.diary.lock().unwrap().push(code.to_owned()); }
        fn now(&self) -> f64 { 2_000_000.0 }
        fn hhmm(&self, _at: f64) -> String { "10:05".into() }
    }

    /// O turno que o reboot cortou continua uma vez por boot, com o texto do reboot e a nota trocada; o mesmo
    /// boot visto de novo (outra passada, servidor reiniciado) não manda de novo. O turno que fechou antes da
    /// queda não continua.
    #[tokio::test]
    async fn a_restored_turn_continues_once_per_boot() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = std::sync::Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(dir.path())));
        let fake = FakeResume::default();
        assert!(continue_after_reboot(&fake, &ledger, "s1", 1_999_000).await);
        assert!(!continue_after_reboot(&fake, &ledger, "s1", 1_999_000).await, "o mesmo boot");
        let reloaded = std::sync::Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(dir.path())));
        assert!(!continue_after_reboot(&fake, &reloaded, "s1", 1_999_000).await, "o registro em disco vale depois de reiniciar");
        assert_eq!(*fake.sent.lock().unwrap(), [("s1".to_owned(), hangar_auto_continue::text::REBOOT.to_owned())]);
        let notes = fake.notes.lock().unwrap();
        assert_eq!(notes.len(), 1);
        let (id, call, text, meta) = &notes[0];
        assert_eq!((id.as_str(), call.as_str()), ("autocont:boot:1999000", "autocont:boot:1999000:continued"));
        assert_eq!(text, "O computador reiniciou no meio do turno; continuei às 10:05.");
        assert_eq!(meta, &json!({"kind": "auto_continue", "cause": "reboot", "state": "continued", "stopped_at": 1_999_000.0,
            "continued_at": 2_000_000.0, "count": 1}));
        assert_eq!(*fake.diary.lock().unwrap(), ["auto_continue_sent", "auto_continue_capped:once", "auto_continue_capped:once"]);

        // O fim do transcript: aberto sem nada depois da linha vista, ou com o turno ainda andando; fechado pela
        // resposta final, pelo erro da API ou pela interrupção da pessoa.
        let tool = line("assistant", "a1", json!({"stop_reason": "tool_use"}));
        let result = line("user", "u1", json!({}));
        let done = line("assistant", "a2", json!({"stop_reason": "end_turn"}));
        assert!(claude_turn_open(&format!("{tool}{result}"), Some("u1")));
        assert!(claude_turn_open(&format!("{tool}{result}"), Some("a1")), "o turno andou depois da linha vista, sem fechar");
        assert!(!claude_turn_open(&format!("{tool}{result}{done}"), Some("u1")), "a resposta final chegou antes da queda");
        assert!(!claude_turn_open(&format!("{tool}{result}{done}"), Some("sumiu")), "sem a linha no fim lido, decide a última");
        let interrupted = format!("{}\n", json!({"type": "user", "isSidechain": false, "uuid": "u2",
            "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}}));
        assert!(!claude_turn_open(&format!("{tool}{interrupted}"), Some("a1")), "a pessoa interrompeu");
        let error = format!("{}\n", json!({"type": "assistant", "isSidechain": false, "uuid": "e1", "isApiErrorMessage": true,
            "message": {"model": "<synthetic>", "content": []}}));
        assert!(!claude_turn_open(&format!("{tool}{error}"), Some("a1")), "o erro da API é da agenda da queda");
        let synthetic_tool = line("assistant", "a3", json!({"model": "<synthetic>", "stop_reason": "stop_sequence",
            "content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {}}]}));
        assert!(claude_turn_open(&format!("{result}{synthetic_tool}"), Some("u1")), "a chamada sintética do REPL não fecha o turno");
        let no_response = line("assistant", "a4", json!({"model": "<synthetic>", "stop_reason": "stop_sequence",
            "content": [{"type": "text", "text": "No response requested."}]}));
        assert!(!claude_turn_open(&format!("{result}{no_response}"), Some("u1")), "a resposta sintética da interrupção fecha");
        assert!(!claude_turn_open("", None), "transcript vazio não prova turno aberto");
    }

    /// O multiplexador que caiu ou foi trocado com a máquina de pé reabre as sessões sem continuar o turno; só
    /// o boot depois do servidor da fotografia continua.
    #[test]
    fn a_mux_restart_with_the_machine_up_does_not_continue() {
        assert_eq!(rebooted(Some(1000), 900), None, "boot antes do servidor: o tmux caiu com a máquina de pé");
        assert_eq!(rebooted(Some(1000), 1000), None, "o servidor caiu e voltou pela hora do boot");
        assert_eq!(rebooted(None, 2000), None, "sem servidor conhecido não se prova o reboot");
        assert_eq!(rebooted(Some(1000), 1001), None, "o boot do Windows relido um segundo depois não é reboot");
        assert_eq!(rebooted(Some(1000), 2000), Some(2000));
    }

    /// Depois do agente de pé, o turno cortado só continua sem nada que a agenda também barraria: mensagem da
    /// pessoa esperando na fila ou escrita depois do boot, pergunta aberta, orquestração, troca de agente, turno
    /// já andando. Sessão fora da lista ou fatos ilegíveis não continuam.
    #[test]
    fn the_reboot_continue_checks_what_the_agenda_checks() {
        let idle = Facts { life: "k:a".into(), state: "idle".into(), ..Facts::default() };
        assert_eq!(reboot_blocked(&Ok(Some(idle.clone()))), None);
        for (facts, why) in [
            (Facts { queue_pending: true, ..idle.clone() }, "queue_pending"),
            (Facts { user_after_stop: true, ..idle.clone() }, "user_after_stop"),
            (Facts { question_open: true, ..idle.clone() }, "question_open"),
            (Facts { orq: true, ..idle.clone() }, "orq"),
            (Facts { handoff: true, ..idle.clone() }, "handoff"),
            (Facts { off: true, ..idle.clone() }, "off"),
            (Facts { state: "working".into(), ..idle.clone() }, "working"),
        ] {
            assert_eq!(reboot_blocked(&Ok(Some(facts))).as_deref(), Some(why));
        }
        assert_eq!(reboot_blocked(&Ok(None)).as_deref(), Some("not_listed"));
        assert_eq!(reboot_blocked(&Err("runtime_binding".into())).as_deref(), Some("facts_unavailable:runtime_binding"));
    }

    /// Antes de reabrir: sem registro, com o interruptor desligado ou com o turno fechado no transcript, não
    /// continua; o turno aberto continua. O Codex não tem a linha e decide só pelo registro.
    #[test]
    fn the_reboot_skip_reads_the_spec_and_the_transcript() {
        use super::super::PermissionMode;
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let (key, codex) = ("a".repeat(32), "b".repeat(32));
        let open = Entry { turn_open: true, last_line: Some("u1".into()), ..entry("s1", Some("c1")) };
        assert_eq!(reboot_skip(home.path(), &projects, &key, &open), Some("no_spec"));
        recorded(home.path(), &key, AgentProvider::Claude, PermissionMode::BypassPermissions);
        let dir = projects.join(hangar_workspace::worktrees::sanitize_cwd("/w"));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = line("assistant", "a1", json!({"stop_reason": "tool_use"}));
        let result = line("user", "u1", json!({}));
        std::fs::write(dir.join("c1.jsonl"), format!("{tool}{result}")).unwrap();
        assert_eq!(reboot_skip(home.path(), &projects, &key, &open), None, "o turno ficou aberto");
        std::fs::write(dir.join("c1.jsonl"), format!("{tool}{result}{}", line("assistant", "a2", json!({"stop_reason": "end_turn"})))).unwrap();
        assert_eq!(reboot_skip(home.path(), &projects, &key, &open), Some("turn_ended"));
        std::fs::write(dir.join("c1.jsonl"), format!("{tool}{result}")).unwrap();
        assert!(super::super::record::write_auto_continue(home.path(), &key, true).unwrap());
        assert_eq!(reboot_skip(home.path(), &projects, &key, &open), Some("off"));
        assert_eq!(reboot_skip(home.path(), &projects, &key, &Entry { provider: AgentProvider::Pi, ..open.clone() }), Some("provider"));
        recorded(home.path(), &codex, AgentProvider::Codex, PermissionMode::FullAccess);
        let codex_entry = Entry { provider: AgentProvider::Codex, conversation: None, last_line: None, ..open.clone() };
        assert_eq!(reboot_skip(home.path(), &projects, &codex, &codex_entry), None);
    }

    /// No Windows só a subida do Rust sem nenhum servidor psmux e com sessões na fotografia
    /// restaura; com servidor vivo nunca, e sem resposta do psmux a decisão espera.
    #[test]
    fn on_windows_only_a_start_without_any_psmux_server_restores() {
        let full = Snapshot { mux_started: Some(10), mux_pid: None, stranded: Vec::new(), sessions: BTreeMap::from([("k".repeat(32), entry("s1", Some("c1")))]) };
        let empty = Snapshot::default();
        assert_eq!(windows_startup(MuxStart::NoServer, &full), Some(true));
        assert_eq!(windows_startup(MuxStart::NoServer, &empty), Some(false));
        assert_eq!(windows_startup(MuxStart::Started(99), &full), Some(false), "servidor vivo: nada volta");
        assert_eq!(windows_startup(MuxStart::Started(10), &full), Some(false));
        assert_eq!(windows_startup(MuxStart::Unknown, &full), None);
    }

    /// O servidor que saiu porque a única sessão dele terminou (o agente saiu) não traz nada de
    /// volta; com mais sessões de uma vez, no desligamento ou sem a contagem vista nesta execução, é queda.
    #[test]
    fn a_server_that_ended_with_its_last_session_brings_nothing_back() {
        let snap = Snapshot { mux_started: Some(10), mux_pid: None, stranded: Vec::new(), sessions: BTreeMap::from([("k".repeat(32), entry("s1", Some("c1")))]) };
        for (count, stopping, ended) in [(Some(1), false, true), (Some(2), false, false), (Some(1), true, false), (None, false, false)] {
            let mut after = snap.clone();
            assert_eq!(ended_by_itself(&mut after, count, stopping), ended, "{count:?} {stopping}");
            assert_eq!(after.sessions.is_empty(), ended, "{count:?} {stopping}");
        }
    }

    #[test]
    fn the_restore_comes_back_in_the_mode_the_session_had_when_it_fell() {
        use super::super::PermissionMode;
        let dir = tempfile::tempdir().unwrap();
        let key = "ab".repeat(16);
        recorded(dir.path(), &key, AgentProvider::Claude, PermissionMode::BypassPermissions);
        let lowered = Entry { permission_mode: Some("acceptEdits".into()), ..entry("s1", Some("c1")) };
        assert_eq!(spec_for_restore(dir.path(), &key, &lowered).unwrap().permission_mode, Some(PermissionMode::AcceptEdits), "Claude baixado por teclas");
        assert_eq!(spec_for_restore(dir.path(), &key, &entry("s1", Some("c1"))).unwrap().permission_mode, Some(PermissionMode::BypassPermissions),
            "sem modo visto, o do spec");
        let codex = "cd".repeat(16);
        recorded(dir.path(), &codex, AgentProvider::Codex, PermissionMode::FullAccess);
        let sidecars = crate::runtime::codex_sidecar::dir(dir.path());
        std::fs::create_dir_all(&sidecars).unwrap();
        std::fs::write(crate::runtime::codex_sidecar::path(&sidecars, "s1"), json!({"name": "s1", "provider": "codex", "key": codex, "cwd": "/w",
            "thread_id": "t1", "permission_mode": "Ask for approval"}).to_string()).unwrap();
        let entry = Entry { provider: AgentProvider::Codex, ..entry("s1", None) };
        assert_eq!(spec_for_restore(dir.path(), &codex, &entry).unwrap().permission_mode, Some(PermissionMode::AskForApproval), "o modo que a TUI gravou");
    }

    #[test]
    fn a_session_leaves_the_snapshot_only_after_being_absent_with_the_server_up() {
        let alive: BTreeMap<String, Entry> = [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", None))].into();
        let first = observe(&Snapshot::default(), &alive, 1000.0, Some(7));
        assert_eq!(first.sessions.len(), 2);
        let only_a: BTreeMap<String, Entry> = [("k1".into(), entry("a", None))].into();
        let second = observe(&first, &only_a, 1010.0, Some(7));
        assert_eq!(second.sessions["k1"].conversation.as_deref(), Some("c1"), "a conversa provada antes fica quando a lista não a prova");
        assert_eq!(second.sessions["k2"].missing_since, Some(1010.0), "ausente fica, marcada");
        assert!(observe(&second, &only_a, 1010.0 + ABSENT - 1.0, Some(7)).sessions.contains_key("k2"), "o desligamento derruba tudo em segundos");
        assert!(!observe(&second, &only_a, 1010.0 + ABSENT, Some(7)).sessions.contains_key("k2"), "fechada de propósito sai");
        let back = observe(&second, &alive, 1020.0, Some(7));
        assert_eq!(back.sessions["k2"].missing_since, None, "voltou");
    }

    #[test]
    fn only_another_multiplexer_server_restores_and_never_over_a_live_name() {
        let snap = Snapshot { mux_started: Some(1000), mux_pid: None, stranded: Vec::new(), sessions: [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", Some("c2")))].into() };
        let keys = |p: Option<Vec<(String, Entry)>>| p.map(|v| v.into_iter().map(|(k, _)| k).collect::<Vec<_>>());
        assert_eq!(keys(to_restore(&snap, MuxStart::Started(1000), &HashSet::new())), Some(vec![]), "o mesmo servidor: só o Rust reiniciou");
        let live: HashSet<String> = ["a".to_owned()].into();
        assert_eq!(keys(to_restore(&snap, MuxStart::Started(5000), &live)), Some(vec!["k2".to_owned()]), "outro servidor (reboot, kill-server)");
        assert_eq!(keys(to_restore(&snap, MuxStart::NoServer, &HashSet::new())), Some(vec!["k1".to_owned(), "k2".to_owned()]), "nenhum servidor");
        assert_eq!(keys(to_restore(&snap, MuxStart::Unknown, &HashSet::new())), None, "multiplexador calado: decide depois");
    }

    #[test]
    fn a_passing_failure_is_tried_again_and_the_new_server_waits_for_it() {
        let (mut attempts, mut done) = (std::collections::HashMap::new(), HashSet::new());
        let results = |code: &str| vec![("ok".to_owned(), Ok(())), ("bad".to_owned(), Err("restore_no_spec".to_owned())), ("busy".to_owned(), Err(code.to_owned()))];
        assert!(!settle(&results("account_busy"), &mut attempts, &mut done), "a conta ocupada tenta de novo");
        assert!(done.contains("ok") && done.contains("bad") && !done.contains("busy"), "{done:?}");
        assert!(!settle(&[("busy".to_owned(), Err("erro_mux_indisponivel".to_owned()))], &mut attempts, &mut done));
        assert!(settle(&[("busy".to_owned(), Err("account_busy".to_owned()))], &mut attempts, &mut done), "esgotou: o servidor novo é adotado");
        assert!(done.contains("busy"));
    }

    /// A sessão que some do multiplexador sem o `DELETE` do dono vai ao diário uma vez, quando some.
    #[test]
    fn a_session_that_vanishes_without_a_close_is_named_once() {
        let prev = Snapshot { mux_started: Some(1), mux_pid: None, stranded: Vec::new(), sessions: [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", Some("c2"))),
            ("k3".into(), Entry { missing_since: Some(5.0), ..entry("c", None) })].into() };
        let next = observe(&prev, &BTreeMap::new(), 10.0, Some(1));
        let gone: Vec<(String, String, Option<String>)> = vanished(&prev, &next, &["b".to_owned()]).into_iter()
            .map(|(key, e)| (key, e.name, e.conversation)).collect();
        assert_eq!(gone, vec![("k1".to_owned(), "a".to_owned(), Some("c1".to_owned()))], "b foi fechada pelo dono; c já estava ausente");
    }

    /// A unidade do pane chega ao `vanished` da sessão que sumiu, mesmo com um tique sem leitura dela: sem
    /// ela o journal não diz se o systemd a derrubou.
    #[test]
    fn the_pane_unit_outlives_the_session_until_it_vanishes() {
        let unit = Some("tmux-spawn-x.scope".to_owned());
        let first = observe(&Snapshot::default(), &[("k1".into(), Entry { unit: unit.clone(), ..entry("a", Some("c1")) })].into(), 1.0, Some(1));
        let later = observe(&first, &[("k1".into(), entry("a", Some("c1")))].into(), 2.0, Some(1));
        let gone = observe(&later, &BTreeMap::new(), 3.0, Some(1));
        assert_eq!(vanished(&later, &gone, &[]).first().and_then(|(_, e)| e.unit.clone()), unit);
    }

    /// A sessão que sumiu sem o fechamento pelo Hangar fica na lista para reabrir, também sem a linha de falha no
    /// journal e sem a unidade do pane.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_session_gone_without_a_close_and_without_a_failure_is_fallen() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        // O multiplexador de pé, sem a sessão: `has-session` sai com 1.
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        confirm_fallen(dir.path().to_owned(), program.into(), "k1".into(), entry("caida-sem-linha", Some("c1")), vanish_seen()).await;
        let fallen = super::super::fallen::get(dir.path(), "caida-sem-linha").expect("a sumida fica na lista");
        assert_eq!((fallen.key.as_str(), fallen.conversation.as_deref(), fallen.problem()), ("k1", Some("c1"), super::super::fallen::OTHER));
    }

    /// Só a saída pedida pela pessoa (o `/exit`, que o plugin do Claude avisa no `session.end`) não fica na lista;
    /// o pane derrubado (SIGHUP, SIGTERM) chega como `other` e fica.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_session_the_person_left_is_not_fallen() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        super::super::fallen::note_state("saiu-pelo-exit", "k-saiu-pelo-exit", "fim", Some("prompt_input_exit"));
        super::super::fallen::note_state("derrubada", "k-derrubada", "fim", Some("other"));
        for name in ["saiu-pelo-exit", "derrubada"] {
            confirm_fallen(dir.path().to_owned(), program.clone().into(), format!("k-{name}"), entry(name, Some("c1")), vanish_seen()).await;
        }
        assert_eq!(super::super::fallen::get(dir.path(), "saiu-pelo-exit"), None, "/exit: a pessoa saiu");
        assert!(super::super::fallen::get(dir.path(), "derrubada").is_some(), "o pane derrubado fica");
    }

    /// A marca da saída pela pessoa não se gasta numa confirmação: a seguinte, com a sessão já fora do
    /// multiplexador, ainda a vê.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_exit_mark_outlives_a_check_that_did_not_decide() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        let gone = dir.path().join("gone");
        crate::write_test_executable(&program, format!("#!/bin/sh\n[ -e '{}' ] && exit 1\nexit 0\n", gone.display()));
        super::super::fallen::note_state("saiu-devagar", "k1", "fim", Some("prompt_input_exit"));
        confirm_fallen(dir.path().to_owned(), program.clone().into(), "k1".into(), entry("saiu-devagar", Some("c1")), vanish_seen()).await;
        std::fs::write(&gone, "").unwrap();
        confirm_fallen(dir.path().to_owned(), program.into(), "k1".into(), entry("saiu-devagar", Some("c1")), vanish_seen()).await;
        assert_eq!(super::super::fallen::get(dir.path(), "saiu-devagar"), None);
    }

    /// A saída pela pessoa vale só para a vida em que ela saiu: a sessão nova com o nome, que cai, fica na lista.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_exit_of_one_life_does_not_hide_another_with_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        super::super::fallen::note_state("reaberta-depois", "k-velha", "fim", Some("prompt_input_exit"));
        confirm_fallen(dir.path().to_owned(), program.into(), "k-nova".into(), entry("reaberta-depois", Some("c1")), vanish_seen()).await;
        assert!(super::super::fallen::get(dir.path(), "reaberta-depois").is_some());
    }

    /// O `/clear` logo antes do `/exit` troca a conversa sem a fotografia ver: a saída pelo Claude vale pela vida.
    /// A de outro agente com o nome, que não avisa a saída, não.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_exit_mark_follows_the_life_across_a_clear_and_counts_only_for_claude() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        super::super::fallen::note_state("saiu-depois-do-clear", "k1", "fim", Some("prompt_input_exit"));
        confirm_fallen(dir.path().to_owned(), program.clone().into(), "k1".into(), entry("saiu-depois-do-clear", Some("c-antes-do-clear")), vanish_seen()).await;
        assert_eq!(super::super::fallen::get(dir.path(), "saiu-depois-do-clear"), None, "o /exit depois do /clear");
        super::super::fallen::note_state("virou-codex", "k2", "fim", Some("prompt_input_exit"));
        let codex = Entry { provider: AgentProvider::Codex, ..entry("virou-codex", None) };
        confirm_fallen(dir.path().to_owned(), program.into(), "k2".into(), codex, vanish_seen()).await;
        assert!(super::super::fallen::get(dir.path(), "virou-codex").is_some(), "o Codex com o nome cai e fica na lista");
    }

    /// Fechada de propósito depois de o laço vê-la sumir, antes de a confirmação começar: não fica na lista.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_session_closed_after_it_vanished_is_not_fallen() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        let seen = vanish_seen();
        forget(dir.path(), "fechada-depois");
        confirm_fallen(dir.path().to_owned(), program.into(), "k1".into(), entry("fechada-depois", None), seen).await;
        assert_eq!(super::super::fallen::get(dir.path(), "fechada-depois"), None);
    }

    /// O nome que um servidor do psmux órfão segura não vira linha comum: só a busca dos órfãos, com o vínculo
    /// comprovado, o põe na lista.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_held_by_a_psmux_orphan_is_left_to_the_orphan_scan() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        crate::write_test_executable(&program, "#!/bin/sh\nexit 1\n");
        super::super::orphans::hold_for_test("orfa-sem-vinculo");
        confirm_fallen(dir.path().to_owned(), program.into(), "k1".into(), entry("orfa-sem-vinculo", None), vanish_seen()).await;
        assert_eq!(super::super::fallen::get(dir.path(), "orfa-sem-vinculo"), None);
    }

    /// Restaurada é o pane com o agente de pé: o shell parado (o `config.fish` travado) não conta.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_restored_pane_counts_only_once_it_left_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("tmux");
        let socket = format!("hangar-restore-agent-{}", std::process::id());
        crate::write_test_executable(&program, format!("#!/bin/sh\nSHELL=/bin/sh exec tmux -L {socket} -f /dev/null \"$@\"\n"));
        let run = |args: &[&str]| std::process::Command::new(&program).args(args).status().unwrap().success();
        // Em argumentos separados o tmux roda direto, como o lançamento: o `/bin/sh -c` do comando único fica
        // de pai no dash e se troca no bash.
        assert!(run(&["new-session", "-d", "-s", "parada", "sh", "-i"]) && run(&["new-session", "-d", "-s", "viva", "sleep", "60"]));
        let program = program.as_os_str();
        assert_eq!(agent_up(program, "viva", Duration::from_secs(5)).await, Some(true));
        assert_eq!(agent_up(program, "parada", Duration::from_millis(600)).await, Some(false), "shell parado");
        assert!(run(&["send-keys", "-t", "=parada:", "exec sleep 60", "Enter"]));
        assert_eq!(agent_up(program, "parada", Duration::from_secs(5)).await, Some(true), "o agente subiu depois");
        assert_eq!(agent_up(program, "nenhuma", Duration::from_millis(300)).await, Some(false), "sem a sessão");
        let _ = std::process::Command::new(dir.path().join("tmux")).arg("kill-server").status();
    }

    /// A sessão que a fotografia pula vai ao diário uma vez por motivo, e de novo depois de entrar nela.
    #[test]
    fn a_skipped_session_is_noted_once_per_reason() {
        assert!(first_skip("sk-a", Some("session_restore_no_key")) && !first_skip("sk-a", Some("session_restore_no_key")));
        assert!(first_skip("sk-a", Some("session_restore_no_spec")), "outro motivo");
        first_skip("sk-a", None);
        assert!(first_skip("sk-a", Some("session_restore_no_spec")), "depois de entrar na fotografia");
    }

    #[test]
    fn a_session_closed_on_purpose_leaves_the_snapshot_at_once() {
        let dir = tempfile::tempdir().unwrap();
        // Nomes só deste teste: `CLOSED` é do processo, e o `forget` de outro teste com o mesmo nome a tiraria daqui.
        let snap = Snapshot { mux_started: Some(1), mux_pid: None, stranded: Vec::new(),
            sessions: [("k1".into(), entry("fechada-agora", Some("c1"))), ("k2".into(), entry("segue-aberta", Some("c2")))].into() };
        write(dir.path(), &snap).unwrap();
        forget(dir.path(), "fechada-agora");
        assert_eq!(read(dir.path()).sessions.keys().collect::<Vec<_>>(), ["k2"], "o arquivo, já");
        let mut memory = snap.clone();
        let mut closed = CLOSED.lock().unwrap();
        drop_closed(&mut memory, &mut closed);
        assert!(!memory.sessions.contains_key("k1") && memory.sessions.contains_key("k2"), "a do laço também, antes de gravar");
        assert!(closed.is_empty());
    }

    #[test]
    fn the_names_waiting_for_the_restore_count_as_alive_until_it_settles() {
        let snap = Snapshot { mux_started: Some(1), mux_pid: None, stranded: Vec::new(), sessions: [("k1".into(), entry("a", Some("c1"))), ("k2".into(), entry("b", None))].into() };
        hold(&snap, false);
        assert_eq!(held(), ["a", "b"]);
        hold(&snap, true);
        assert!(held().is_empty());
    }

    #[test]
    fn the_conversation_comes_from_each_agent_transcript() {
        let id = "33333333-3333-4333-8333-333333333333";
        assert_eq!(conversation_of(AgentProvider::Claude, &format!("/h/.claude/projects/-w/{id}.jsonl")).as_deref(), Some(id));
        assert_eq!(conversation_of(AgentProvider::Pi, &format!("/h/.pi/agent/sessions/--w--/2026-10-01T00-00-00-000Z_{id}.jsonl")).as_deref(), Some(id));
        assert_eq!(conversation_of(AgentProvider::Omp, &format!("/h/.omp/agent/sessions/-/2026-10-01T00-00-00-000Z_{id}.jsonl")).as_deref(), Some(id));
        assert_eq!(conversation_of(AgentProvider::Kimi, &format!("/h/.kimi-code/sessions/w/session_{id}/agents/main/wire.jsonl")).as_deref(),
            Some(format!("session_{id}").as_str()));
        assert_eq!(conversation_of(AgentProvider::Codex, "/h/.codex/sessions/rollout-x.jsonl"), None, "o Codex volta pelo sidecar");
    }

    #[tokio::test]
    async fn run_bounded_async_overlaps_work_preserves_order_and_respects_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let items: Vec<usize> = (0..6).collect();
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let reached = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(2));

        let output = tokio::time::timeout(
            Duration::from_secs(5),
            run_bounded_async(items, 2, |item| {
                let active = active.clone();
                let max_active = max_active.clone();
                let reached = reached.clone();
                let barrier = barrier.clone();
                async move {
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(now, Ordering::SeqCst);
                    if reached.fetch_add(1, Ordering::SeqCst) < 2 {
                        barrier.wait().await;
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                    item * 10
                }
            }),
        )
        .await
        .expect("execução paralela limitada deve concluir sem deadlock");

        assert_eq!(output, vec![0, 10, 20, 30, 40, 50]);
        assert_eq!(max_active.load(Ordering::SeqCst), 2);
    }
}
