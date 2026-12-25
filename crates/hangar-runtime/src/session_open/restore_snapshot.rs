//! A fotografia das sessões abertas (`~/.hangar/session-restore.json`) e o fechamento de propósito, que a tira
//! dela na hora. Quem grava o laço e reabre as sessões é o `restore`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::AgentProvider;

pub const FILE: &str = "session-restore.json";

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

fn path(home: &Path) -> PathBuf { home.join(".hangar").join(FILE) }

/// Ausente = vazia; ilegível também, com aviso: a próxima fotografia a refaz.
pub fn read(home: &Path) -> Snapshot { load(home).unwrap_or_default() }

/// `None`: ausente, ou ilegível com aviso. Quem acrescenta ao arquivo não parte daí: gravaria só o que acrescentou.
fn load(home: &Path) -> Option<Snapshot> {
    match std::fs::read(path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).inspect_err(|error| {
            tracing::warn!(code = "session_restore_unreadable", error = error as &dyn std::error::Error, "fotografia das sessões ilegível; o restore desta subida não tem o que reabrir");
        }).ok(),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "session_restore_unreadable", kind = ?error.kind(), "fotografia das sessões ilegível");
            }
            None
        }
    }
}

pub fn write(home: &Path, snap: &Snapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(home.join(".hangar"))?;
    crate::runtime::queue::atomic_write(&path(home), &serde_json::to_vec_pretty(snap)?)
}

/// O que mudou no arquivo de cada home por fora do laço desde a última fotografia. Ele leva à que tem na memória
/// antes de gravar ou de decidir o restore, sob esta mesma trava: nem regrava a que `forget` tirou, nem perde a que
/// voltou. Por home porque os testes sobem vários servidores no mesmo processo.
static CLOSED: std::sync::Mutex<BTreeMap<PathBuf, Closed>> = std::sync::Mutex::new(BTreeMap::new());

/// `CLOSED` travada.
pub fn closed() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, Closed>> {
    CLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
pub struct Closed {
    /// Os nomes fechados de propósito.
    pub names: Vec<String>,
    /// As entradas de quem não chegou a fechar (`Parting::undo`): um tique no meio as tirou da memória.
    kept: Vec<(String, Entry)>,
}

impl Closed {
    /// As devolvidas primeiro: a que fechou depois de voltar sai.
    pub fn apply(&self, snap: &mut Snapshot) {
        for (key, entry) in &self.kept { snap.sessions.entry(key.clone()).or_insert_with(|| entry.clone()); }
        drop_names(snap, &self.names);
    }
}

/// A sessão fechada de propósito (o `DELETE`) sai da fotografia na hora: não volta no próximo reboot.
pub fn forget(home: &Path, name: &str) { forget_before_stop(home, name); }

/// `forget` de quem ainda vai parar a sessão. Se o terminal seguir de pé, `Parting::undo`: marcada como fechada, a
/// que caísse com o servidor antes da próxima fotografia não voltaria. Terminal fechado com o processo antigo ainda
/// vivo fica marcado: reaberta, a sessão teria dois agentes na mesma conversa.
pub fn forget_before_stop(home: &Path, name: &str) -> Parting {
    let mut all = closed();
    all.entry(home.to_owned()).or_default().names.push(name.to_owned());
    let mut snap = read(home);
    let before = snap.clone();
    drop_names(&mut snap, &[name.to_owned()]);
    if snap != before && let Err(error) = write(home, &snap) {
        tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "a sessão fechada ficou na fotografia até o próximo tique");
    }
    drop(all);
    super::fallen_store::mark_forgotten(name);
    super::fallen_store::remove(home, name);
    let entries = before.sessions.into_iter().filter(|(_, entry)| entry.name == name).collect();
    Parting { home: home.to_owned(), name: name.to_owned(), entries }
}

/// A marca de fechada e o que ela tirou da fotografia.
pub struct Parting { home: PathBuf, name: String, entries: BTreeMap<String, Entry> }

impl Parting {
    /// O terminal segue de pé: tira a marca e devolve a entrada dela. Chamar com a porta da sessão ainda fechada: a
    /// marca tirada é a última com o nome, que depois da porta pode ser a de outro fechamento.
    pub fn undo(self) {
        let mut all = closed();
        let closed = all.entry(self.home.clone()).or_default();
        if let Some(at) = closed.names.iter().rposition(|name| *name == self.name) { closed.names.remove(at); }
        closed.kept.extend(self.entries.clone());
        let Some(mut snap) = load(&self.home) else { return };
        let before = snap.clone();
        for (key, entry) in self.entries { snap.sessions.entry(key).or_insert(entry); }
        if snap != before && let Err(error) = write(&self.home, &snap) {
            tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "a sessão que seguiu viva ficou fora da fotografia até o próximo tique");
        }
    }

    /// `forget_before_stop` fora do runtime; `None`: a tarefa não rodou.
    pub async fn start(home: PathBuf, name: &str) -> Option<Self> {
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || forget_before_stop(&home, &name)).await.ok()
    }

    /// `undo` fora do runtime.
    pub async fn keep(parting: Option<Self>) {
        if let Some(parting) = parting { let _ = tokio::task::spawn_blocking(move || parting.undo()).await; }
    }
}

fn drop_names(snap: &mut Snapshot, names: &[String]) {
    snap.sessions.retain(|_, entry| !names.contains(&entry.name));
    for old in &mut snap.stranded { old.sessions.retain(|_, entry| !names.contains(&entry.name)); }
    snap.stranded.retain(|old| !old.sessions.is_empty());
}
