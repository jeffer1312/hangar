//! O Assistente neste servidor: o banco (`hangar-assistant`), as rodadas em curso e o MCP delas.
pub mod mcp;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use hangar_api::assistant::RoundTrigger;
use hangar_assistant::{Error, Store};
use subtle::ConstantTimeEq;

/// A rodada em curso, como o MCP a vê.
#[derive(Clone, Debug)]
pub struct ActiveRound {
    pub id: String,
    pub trigger: RoundTrigger,
}

/// O que a rodada gravou pelo MCP: o fim dela decide entre a linha `quiet` e o push.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundWrites {
    /// Mensagens e cartões gravados.
    pub messages: usize,
    /// Ids das mensagens gravadas com `notify`, na ordem.
    pub notify: Vec<String>,
}

struct Grant {
    token: String,
    trigger: RoundTrigger,
    writes: RoundWrites,
}

#[derive(Default)]
pub struct Assistant {
    store: OnceLock<Arc<Store>>,
    rounds: Mutex<HashMap<String, Grant>>,
}

impl Assistant {
    /// O banco em `<hangar_dir>/assistant/assistant.sqlite3` (o `store_path` da pasta pessoal),
    /// aberto no primeiro uso; falha de abertura não fica guardada.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco não abre.
    pub fn store(&self, hangar_dir: &Path) -> Result<Arc<Store>, Error> {
        if let Some(store) = self.store.get() {
            return Ok(store.clone());
        }
        let opened = Arc::new(Store::open(&hangar_dir.join("assistant").join("assistant.sqlite3"))?);
        Ok(self.store.get_or_init(|| opened).clone())
    }

    /// Abre o MCP para a rodada e devolve o token dela: 32 bytes aleatórios em hex, que valem até o
    /// `end_round`.
    pub fn begin_round(&self, round_id: &str, trigger: RoundTrigger) -> String {
        let token = hangar_core::ids::random_hex(32);
        self.rounds().insert(round_id.to_owned(), Grant { token: token.clone(), trigger, writes: RoundWrites::default() });
        token
    }

    /// Fecha o MCP da rodada: o token deixa de valer no pedido seguinte. `None` = rodada desconhecida.
    pub fn end_round(&self, round_id: &str) -> Option<RoundWrites> {
        self.rounds().remove(round_id).map(|grant| grant.writes)
    }

    pub(crate) fn round_for_token(&self, token: &[u8]) -> Option<ActiveRound> {
        if token.is_empty() {
            return None;
        }
        // Confere todas sem parar na primeira: o tempo da resposta não diz qual rodada casou.
        let mut found = None;
        for (id, grant) in self.rounds().iter() {
            if bool::from(grant.token.as_bytes().ct_eq(token)) {
                found = Some(ActiveRound { id: id.clone(), trigger: grant.trigger });
            }
        }
        found
    }

    pub(crate) fn record(&self, round_id: &str, message_id: &str, notify: bool) {
        if let Some(grant) = self.rounds().get_mut(round_id) {
            grant.writes.messages += 1;
            if notify {
                grant.writes.notify.push(message_id.to_owned());
            }
        }
    }

    fn rounds(&self) -> MutexGuard<'_, HashMap<String, Grant>> {
        self.rounds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
