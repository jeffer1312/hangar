//! O Assistente neste servidor: o banco (`hangar-assistant`), as rodadas em curso, o MCP delas e o
//! despachante.
pub mod enable;
pub mod http;
pub mod mcp;
pub mod round;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use hangar_api::assistant::RoundTrigger;
use hangar_assistant::{DispatchHandle, Error, Store, store_path};
use hangar_integrations::{IntegrationConfig, config_fingerprint};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use crate::routes::AppState;

pub use round::spawn;

/// Roda o acesso ao banco (SQLite, disco) fora do executor; a tarefa que cai vira `assistant_unavailable`.
pub(crate) async fn blocking<T: Send + 'static>(run: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
    tokio::task::spawn_blocking(run).await.map_err(|_| Error::unavailable())?
}

/// O banco do Assistente desta máquina (aberto no primeiro uso) dentro de `blocking`.
pub(crate) async fn with_store<T: Send + 'static>(
    st: &Arc<AppState>,
    run: impl FnOnce(&Arc<Store>) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let st = st.clone();
    blocking(move || run(&st.assistant.store(&st.hangar_dir)?)).await
}

/// O `config_fingerprint` em hex, como o cartão de ação o guarda.
pub(crate) fn fingerprint_hex(config: &IntegrationConfig) -> String {
    config_fingerprint(config).iter().map(|b| format!("{b:02x}")).collect()
}

/// Recusa da gravação que chegou depois do fim da rodada.
pub(crate) const ROUND_CLOSED: &str = "assistant_round_closed: a rodada terminou";

/// A rodada em curso, como o MCP a vê.
#[derive(Clone, Debug)]
pub struct ActiveRound {
    pub id: String,
    pub trigger: RoundTrigger,
}

/// O que a rodada gravou pelo MCP: o fim dela decide entre a linha `quiet` e o push.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundWrites {
    /// Gravações aceitas: mensagens, cartões e notas.
    pub messages: usize,
    /// Id e texto da última mensagem gravada com `notify`: o push da rodada.
    pub notify: Option<(String, String)>,
}

struct Grant {
    token: String,
    trigger: RoundTrigger,
    writes: RoundWrites,
}

pub struct Assistant {
    store: OnceLock<Arc<Store>>,
    rounds: Mutex<HashMap<String, Grant>>,
    changed: watch::Sender<u64>,
    /// Muda a cada `stop_round`; a rodada em curso para quando ele muda.
    stop: watch::Sender<u64>,
    dispatch: OnceLock<DispatchHandle>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            store: OnceLock::new(),
            rounds: Mutex::default(),
            changed: watch::Sender::new(0),
            stop: watch::Sender::new(0),
            dispatch: OnceLock::new(),
        }
    }
}

impl Assistant {
    /// Muda a cada gravação do `/mcp/assistant/` e a cada fim de rodada; o valor só conta as mudanças.
    pub fn changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Avisa quem segue `changed`; as rotas que gravam no Assistente também chamam.
    pub fn mark_changed(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Para a rodada em curso (desligar o Assistente): ela termina `failed`, sem push. A seguinte roda normal.
    pub fn stop_round(&self) {
        self.stop.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// O sinal de parada visto a partir de agora: `changed()` só acorda num `stop_round` posterior.
    pub(crate) fn stop_signal(&self) -> watch::Receiver<u64> {
        self.stop.subscribe()
    }

    /// O despachante desta máquina, depois da subida (`spawn`): `settings_changed` e `request`.
    pub fn dispatch(&self) -> Option<&DispatchHandle> {
        self.dispatch.get()
    }

    /// O banco em `store_path(hangar_dir)`, aberto no primeiro uso; falha de abertura não fica guardada.
    /// Abre e lê o disco: no async, só dentro de `blocking`.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco não abre.
    pub fn store(&self, hangar_dir: &Path) -> Result<Arc<Store>, Error> {
        if let Some(store) = self.store.get() {
            return Ok(store.clone());
        }
        let opened = Arc::new(Store::open(&store_path(hangar_dir))?);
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

    /// O que a rodada aberta já gravou.
    pub(crate) fn writes(&self, round_id: &str) -> Option<RoundWrites> {
        self.rounds().get(round_id).map(|grant| grant.writes.clone())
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

    /// Grava pela rodada só enquanto ela está aberta. O registro fica preso durante a gravação: o
    /// `end_round` espera a que está em curso, e depois dele nada entra (Parar ou prazo no meio de uma
    /// chamada).
    ///
    /// # Errors
    ///
    /// `ROUND_CLOSED` com a rodada fechada, ou o erro da própria gravação.
    pub fn write<T>(&self, round_id: &str, write: impl FnOnce(&mut RoundWrites) -> Result<T, String>) -> Result<T, String> {
        let mut rounds = self.rounds();
        let grant = rounds.get_mut(round_id).ok_or_else(|| ROUND_CLOSED.to_owned())?;
        let out = write(&mut grant.writes)?;
        grant.writes.messages += 1;
        drop(rounds);
        self.mark_changed();
        Ok(out)
    }

    fn rounds(&self) -> MutexGuard<'_, HashMap<String, Grant>> {
        self.rounds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
