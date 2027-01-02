//! O que vai ao disco (`~/.hangar/outside-apps.json`). Da credencial só fica o resumo.
use std::io;
use std::path::Path;

use hangar_core::credentials;
use serde::{Deserialize, Serialize};

pub(crate) const MAX_NOTES: usize = 50;
const MAX_OPENED: usize = 40;

/// Um recado deixado para o app, que ele lê quando se conecta.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    /// Sessão que deixou o recado; ausente quando foi a pessoa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<u64>,
}

/// Uma sessão que o app abriu, ou para a qual escreveu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// `servidor::nome` quando é de outra máquina.
    pub session: String,
    pub at: u64,
    /// Aberta por ele, e não só procurada.
    pub created: bool,
    /// A resposta que já existia quando ele mandou a última mensagem: não é a desta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// A última resposta que ele recebeu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Access { pub hash: String, pub until: u64 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct App {
    pub id: String,
    /// `muse`, `chatgpt`, `claude`, `grok` ou `other`.
    pub kind: String,
    pub name: String,
    /// Como as sessões o chamam, depois de `app:`.
    pub handle: String,
    pub client_id: String,
    #[serde(default)]
    pub last_seen: Option<u64>,
    #[serde(skip)]
    pub last_seen_saved: Option<u64>,
    /// O aparelho que aprovou pela internet: revogado, leva o app junto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    pub access: Vec<Access>,
    pub refresh: String,
    /// As renovações entregues e ainda não usadas: a anterior vale até lá, porque a resposta pode ter se perdido, e dois processos do
    /// app podem renovar juntos.
    #[serde(default)]
    pub next_refresh: Vec<String>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub opened: Vec<Opened>,
}

impl App {
    /// O aparelho que aprovou, revogado, leva o app junto.
    pub fn valid(&self, device_active: impl Fn(&str) -> bool) -> bool { self.approved_by.as_deref().is_none_or(device_active) }

    /// Cabem `MAX_NOTES`: sai primeiro o lido mais antigo.
    pub fn leave(&mut self, note: Note) {
        while self.notes.len() >= MAX_NOTES {
            let at = self.notes.iter().position(|n| n.read_at.is_some()).unwrap_or(0);
            self.notes.remove(at);
        }
        self.notes.push(note);
    }

    pub fn touch(&mut self, session: &str, now: u64, created: bool, before: Option<String>) {
        let known = self.opened.iter().position(|o| o.session == session).map(|at| self.opened.remove(at));
        let kept = known.filter(|_| !created);
        self.opened.push(Opened { session: session.to_owned(), at: now, created: created || kept.as_ref().is_some_and(|o| o.created), before,
            delivered: kept.and_then(|o| o.delivered) });
        if self.opened.len() > MAX_OPENED { self.opened.remove(0); }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    /// Assina os cadastros (`oauth::Client`).
    pub key: String,
    #[serde(default)]
    pub apps: Vec<App>,
}

impl Default for State {
    fn default() -> Self { Self { key: credentials::token(), apps: Vec::new() } }
}

/// O estado e, quando o arquivo existe e não se leu, o motivo: gravar por cima perderia os apps que ele guarda.
pub(crate) fn load(path: &Path) -> (State, Option<String>) {
    match hangar_core::fs::read_replaced(path) {
        Ok(raw) => match serde_json::from_slice(&raw) {
            Ok(state) => (state, None),
            Err(error) => (State::default(), Some(format!("outside-apps.json ilegível: {error}"))),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => (State::default(), None),
        Err(error) => (State::default(), Some(format!("outside-apps.json não abriu: {error}"))),
    }
}

pub(crate) fn save(path: &Path, state: &State) -> io::Result<()> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    hangar_core::fs::atomic_write(path, &serde_json::to_vec_pretty(state).map_err(io::Error::other)?)
}
