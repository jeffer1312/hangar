//! Registro durável de uma mudança de máquina, dos dois lados, e as fases dela.
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Tempo que uma oferta (ou o pacote recebido sem `open`) segura o nome em B.
pub const OFFER_TTL_SECS: f64 = 3600.0;

/// Fases na máquina de origem (A).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutgoingPhase { Checking, WaitingIdle, Parked, Packed, Sent, Opening, ClosingSource, Complete, Restoring, RolledBack, Failed }

/// Fases na máquina de destino (B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncomingPhase { Offered, Received, Opening, Opened, Committed, Undone }

/// O que a subida do servidor faz com um registro de A que ficou no meio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery { Nothing, Cancel, ReopenHere, AbortThenReopen, AskTarget, FinishClosing }

impl OutgoingPhase {
    pub fn can_go_to(self, next: Self) -> bool {
        use OutgoingPhase::*;
        // Depois de B abrir (`closing_source`) só se anda para frente: nunca de volta a `restoring`.
        matches!((self, next),
            (Checking, WaitingIdle | Parked | Failed)
            | (WaitingIdle, Parked | RolledBack | Failed)
            | (Parked, Packed) | (Packed, Sent) | (Sent, Opening) | (Opening, ClosingSource)
            | (Parked | Packed | Sent | Opening, Restoring)
            | (ClosingSource, Complete)
            | (Restoring, RolledBack | Failed))
    }

    /// Concluída, desfeita ou falha: nada mais anda.
    pub fn is_final(self) -> bool { matches!(self, Self::Complete | Self::RolledBack | Self::Failed) }

    /// A sessão pode estar viva em B: nada a revive aqui.
    pub fn blocks_revival(self) -> bool {
        use OutgoingPhase::*;
        matches!(self, Parked | Packed | Sent | Opening | ClosingSource)
    }

    pub fn recovery_action(self) -> Recovery {
        use OutgoingPhase::*;
        match self {
            Checking | WaitingIdle => Recovery::Cancel,
            Parked | Packed | Restoring => Recovery::ReopenHere,
            Sent => Recovery::AbortThenReopen,
            // "Desconhecido" em B nunca vale como desfeito: pergunta antes de decidir.
            Opening => Recovery::AskTarget,
            ClosingSource => Recovery::FinishClosing,
            Complete | RolledBack | Failed => Recovery::Nothing,
        }
    }
}

impl IncomingPhase {
    pub fn can_go_to(self, next: Self) -> bool {
        use IncomingPhase::*;
        matches!((self, next),
            (Offered, Received | Undone) | (Received, Opening | Undone) | (Opening, Opened | Undone) | (Opened, Committed))
    }
}

/// Falha com a etapa em que aconteceu e o que não voltou.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub stage: String,
    pub code: String,
    #[serde(default)]
    pub not_undone: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutgoingRecord {
    pub id: String,
    pub session: String,
    pub target: String,
    pub phase: OutgoingPhase,
    pub phase_at: f64,
    #[serde(default)]
    pub error: Option<Failure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IncomingRecord {
    pub id: String,
    pub session: String,
    pub source: String,
    pub phase: IncomingPhase,
    pub phase_at: f64,
    #[serde(default)]
    pub error: Option<Failure>,
}

impl OutgoingRecord {
    pub fn new(id: &str, session: &str, target: &str, now: f64) -> Self {
        Self { id: id.into(), session: session.into(), target: target.into(), phase: OutgoingPhase::Checking, phase_at: now, error: None }
    }

    pub fn advance(&mut self, next: OutgoingPhase, now: f64) -> Result<(), RecordError> {
        if !self.phase.can_go_to(next) { return Err(RecordError::transition(self.phase, next)); }
        self.phase = next;
        self.phase_at = now;
        Ok(())
    }
}

impl IncomingRecord {
    pub fn new(id: &str, session: &str, source: &str, now: f64) -> Self {
        Self { id: id.into(), session: session.into(), source: source.into(), phase: IncomingPhase::Offered, phase_at: now, error: None }
    }

    pub fn advance(&mut self, next: IncomingPhase, now: f64) -> Result<(), RecordError> {
        if !self.phase.can_go_to(next) { return Err(RecordError::transition(self.phase, next)); }
        self.phase = next;
        self.phase_at = now;
        Ok(())
    }

    /// Oferta ou pacote sem `open` há uma hora: o nome deixa de estar reservado.
    pub fn expired(&self, now: f64) -> bool {
        matches!(self.phase, IncomingPhase::Offered | IncomingPhase::Received) && now - self.phase_at >= OFFER_TTL_SECS
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("identificador de mudança inválido")]
    BadId,
    #[error("registro {id} ilegível: {source}")]
    Unreadable { id: String, source: serde_json::Error },
    #[error("registro {id}: {source}")]
    Io { id: String, source: io::Error },
    #[error("transição {from} -> {to} recusada")]
    Transition { from: String, to: String },
}

impl RecordError {
    fn transition(from: impl std::fmt::Debug, to: impl std::fmt::Debug) -> Self {
        Self::Transition { from: format!("{from:?}"), to: format!("{to:?}") }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadId => "machine_move_bad_id",
            Self::Unreadable { .. } => "machine_move_record_unreadable",
            Self::Io { .. } => "machine_move_record_io",
            Self::Transition { .. } => "machine_move_bad_transition",
        }
    }
}

/// Uma pasta de registros `<id>.json`: a de A é a base, a de B é `<base>/incoming`.
#[derive(Clone, Debug)]
pub struct Store { dir: PathBuf }

impl Store {
    pub fn outgoing(base: &Path) -> Self { Self { dir: base.to_path_buf() } }
    pub fn incoming(base: &Path) -> Self { Self { dir: base.join("incoming") } }

    pub fn path(&self, id: &str) -> Result<PathBuf, RecordError> {
        let valid = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !valid { return Err(RecordError::BadId); }
        Ok(self.dir.join(format!("{id}.json")))
    }

    pub fn save<T: Serialize>(&self, id: &str, record: &T) -> Result<(), RecordError> {
        let path = self.path(id)?;
        let io = |source| RecordError::Io { id: id.into(), source };
        let raw = serde_json::to_vec_pretty(record).map_err(|source| RecordError::Unreadable { id: id.into(), source })?;
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        hangar_core::fs::atomic_write(&path, &raw).map_err(io)
    }

    /// Ausente é `None`; ilegível é erro, nunca registro vazio.
    pub fn load<T: DeserializeOwned>(&self, id: &str) -> Result<Option<T>, RecordError> {
        let path = self.path(id)?;
        let raw = match hangar_core::fs::read_replaced(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(RecordError::Io { id: id.into(), source }),
        };
        serde_json::from_slice(&raw).map(Some).map_err(|source| RecordError::Unreadable { id: id.into(), source })
    }

    pub fn remove(&self, id: &str) -> Result<(), RecordError> {
        match std::fs::remove_file(self.path(id)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(RecordError::Io { id: id.into(), source: error }),
            _ => Ok(()),
        }
    }

    /// Todos os registros, em ordem de id; o ilegível vem como erro para quem chama decidir.
    pub fn list<T: DeserializeOwned>(&self) -> Result<Vec<Result<T, RecordError>>, RecordError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(RecordError::Io { id: String::new(), source }),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| RecordError::Io { id: String::new(), source })?;
            if let Some(id) = entry.file_name().to_str().and_then(|name| name.strip_suffix(".json")) {
                if self.path(id).is_ok() { ids.push(id.to_string()); }
            }
        }
        ids.sort();
        // Apagado entre a listagem e a leitura: some da lista.
        Ok(ids.iter().filter_map(|id| self.load(id).transpose()).collect())
    }
}
