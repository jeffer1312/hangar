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

pub fn write(home: &Path, snap: &Snapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(home.join(".hangar"))?;
    crate::runtime::queue::atomic_write(&path(home), &serde_json::to_vec_pretty(snap)?)
}

/// Os nomes fechados de propósito desde a última fotografia: o laço os tira da que ele tem na memória antes
/// de gravar, sob esta mesma trava, para não regravar a entrada que `forget` acabou de tirar.
pub static CLOSED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A sessão fechada de propósito (o `DELETE`) sai da fotografia na hora: não volta no próximo reboot.
pub fn forget(home: &Path, name: &str) { forget_before_stop(home, name); }

/// `forget` de quem ainda vai parar a sessão. Se ela seguir viva, `Parting::undo`: marcada como fechada, a que
/// caísse com o servidor antes da próxima fotografia não voltaria.
pub fn forget_before_stop(home: &Path, name: &str) -> Parting {
    let mut closed = CLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    closed.push(name.to_owned());
    let mut snap = read(home);
    let before = snap.clone();
    drop_names(&mut snap, &[name.to_owned()]);
    if snap != before && let Err(error) = write(home, &snap) {
        tracing::warn!(code = "session_restore_unwritten", kind = ?error.kind(), "a sessão fechada ficou na fotografia até o próximo tique");
    }
    drop(closed);
    super::fallen_store::mark_forgotten(name);
    super::fallen_store::remove(home, name);
    let entries = before.sessions.into_iter().filter(|(_, entry)| entry.name == name).collect();
    Parting { home: home.to_owned(), name: name.to_owned(), entries }
}

/// A marca de fechada e o que ela tirou da fotografia.
pub struct Parting { home: PathBuf, name: String, entries: BTreeMap<String, Entry> }

impl Parting {
    /// A sessão segue viva: tira a marca e devolve a entrada dela.
    pub fn undo(self) {
        let mut closed = CLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = closed.iter().rposition(|name| *name == self.name) { closed.remove(at); }
        let mut snap = read(&self.home);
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

pub fn drop_names(snap: &mut Snapshot, names: &[String]) {
    snap.sessions.retain(|_, entry| !names.contains(&entry.name));
    for old in &mut snap.stranded { old.sessions.retain(|_, entry| !names.contains(&entry.name)); }
    snap.stranded.retain(|old| !old.sessions.is_empty());
}
