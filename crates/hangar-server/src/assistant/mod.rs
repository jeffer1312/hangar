//! O Assistente neste servidor: o banco (`hangar-assistant`), as rodadas em curso, o MCP delas e o
//! despachante.
pub mod enable;
pub mod http;
pub mod mcp;
pub mod round;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Os anexos do dono ficam no cofre dos anexos das sessões (`~/.hangar/uploads`), numa pasta só do Assistente: a
/// chave de projeto das sessões sempre termina em hash (`uploads::store::project_key`) e nunca dá este nome.
pub(crate) const UPLOADS_PROJECT: &str = "assistant";
pub(crate) const UPLOADS_FOLDER: &str = "conversation";

/// O cofre dos anexos, com o relógio e o sufixo dos nomes que as sessões usam.
pub(crate) fn uploads(st: &AppState) -> std::io::Result<crate::uploads::store::UploadStore> {
    Ok(crate::uploads::store::UploadStore::new(&st.hangar_dir.join("uploads"))?.with_naming(st.upload_naming.clone()))
}

/// Recusa da gravação que chegou depois do fim da rodada.
pub(crate) const ROUND_CLOSED: &str = "assistant_round_closed: a rodada terminou";

/// A rodada em curso, como o MCP a vê.
#[derive(Clone, Debug)]
pub struct ActiveRound {
    pub id: String,
    pub trigger: RoundTrigger,
    /// Dividido por todos os pedidos da rodada: o token de cada um cai no mesmo `Grant`.
    guards: Arc<RoundGuards>,
}

/// O que a rodada acumula entre as chamadas do MCP para decidir se abre sessão.
#[derive(Debug, Default)]
struct RoundGuards {
    integration_read: AtomicBool,
    session_opened: AtomicBool,
    /// O texto da última mensagem do dono no pedido da rodada (`Assistant::set_owner_request`).
    owner_request: OnceLock<String>,
}

impl ActiveRound {
    /// A rodada leu uma integração (lista, ferramentas ou chamada): conteúdo de terceiros entrou no contexto dela.
    pub(crate) fn mark_integration_read(&self) {
        self.guards.integration_read.store(true, Ordering::SeqCst);
    }

    /// A rodada já leu alguma integração: o que ela pedir dali em diante pode ter vindo de terceiros.
    pub(crate) fn read_integrations(&self) -> bool {
        self.guards.integration_read.load(Ordering::SeqCst)
    }

    /// O pedido da sessão aberta pela rodada: o texto que o dono escreveu, nunca o do modelo.
    pub(crate) fn owner_request(&self) -> Option<&str> {
        self.guards.owner_request.get().map(String::as_str)
    }

    /// Reserva a única sessão da rodada; `false` = outra chamada já a abriu ou está abrindo.
    pub(crate) fn claim_session(&self) -> bool {
        self.guards.session_opened.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    /// Devolve a reserva da abertura recusada antes de a sessão existir: o modelo pode corrigir e tentar de novo.
    pub(crate) fn release_session(&self) {
        self.guards.session_opened.store(false, Ordering::SeqCst);
    }
}

/// O que a rodada gravou pelo MCP: o fim dela decide entre a linha `quiet` e o push.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundWrites {
    /// Gravações aceitas: mensagens, cartões e notas.
    pub messages: usize,
    /// Id e texto da última mensagem gravada com `notify`: o push da rodada.
    pub notify: Option<(String, String)>,
    /// As `integration_call` que falharam: (integração, motivo curto), uma por integração, a última vale.
    pub read_failures: Vec<(String, String)>,
}

struct Grant {
    token: String,
    trigger: RoundTrigger,
    guards: Arc<RoundGuards>,
    /// `None` depois do `end_round`. Presa durante a gravação da rodada: o fim dela espera a que está em curso.
    writes: Arc<Mutex<Option<RoundWrites>>>,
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
        let writes = Arc::new(Mutex::new(Some(RoundWrites::default())));
        let guards = Arc::default();
        self.rounds().insert(round_id.to_owned(), Grant { token: token.clone(), trigger, guards, writes });
        token
    }

    /// Fecha o MCP da rodada: o token deixa de valer no pedido seguinte, e a gravação em curso termina antes.
    /// `None` = rodada desconhecida.
    pub fn end_round(&self, round_id: &str) -> Option<RoundWrites> {
        let slot = self.rounds().remove(round_id)?.writes;
        lock(&slot).take()
    }

    /// Guarda o texto da última mensagem do dono que entrou no pedido da rodada: é o pedido da sessão que ela abrir.
    /// Vale o primeiro; rodada desconhecida ou já fechada não guarda nada.
    pub fn set_owner_request(&self, round_id: &str, text: &str) {
        if let Some(grant) = self.rounds().get(round_id) {
            let _ = grant.guards.owner_request.set(text.to_owned());
        }
    }

    /// O que a rodada aberta já gravou.
    pub(crate) fn writes(&self, round_id: &str) -> Option<RoundWrites> {
        let slot = self.slot(round_id)?;
        lock(&slot).clone()
    }

    pub(crate) fn round_for_token(&self, token: &[u8]) -> Option<ActiveRound> {
        if token.is_empty() {
            return None;
        }
        // Confere todas sem parar na primeira: o tempo da resposta não diz qual rodada casou.
        let mut found = None;
        for (id, grant) in self.rounds().iter() {
            if bool::from(grant.token.as_bytes().ct_eq(token)) {
                found = Some(ActiveRound { id: id.clone(), trigger: grant.trigger, guards: grant.guards.clone() });
            }
        }
        found
    }

    /// Grava pela rodada só enquanto ela está aberta. Fica presa só a desta rodada, não o registro de todas: o
    /// `end_round` espera a gravação em curso, e depois dele nada entra (Parar ou prazo no meio de uma chamada).
    ///
    /// # Errors
    ///
    /// `ROUND_CLOSED` com a rodada fechada, ou o erro da própria gravação.
    pub fn write<T>(&self, round_id: &str, write: impl FnOnce(&mut RoundWrites) -> Result<T, String>) -> Result<T, String> {
        let closed = || ROUND_CLOSED.to_owned();
        let slot = self.slot(round_id).ok_or_else(closed)?;
        let mut guard = lock(&slot);
        let writes = guard.as_mut().ok_or_else(closed)?;
        let out = write(writes)?;
        writes.messages += 1;
        drop(guard);
        self.mark_changed();
        Ok(out)
    }

    /// Grava o efeito que já aconteceu fora da rodada (a sessão aberta): entra mesmo com a rodada já fechada, porque
    /// a sessão existe e o cartão é o caminho do dono até ela; com a rodada aberta, conta como gravação dela.
    ///
    /// # Errors
    ///
    /// O erro da própria gravação.
    pub fn write_committed<T>(&self, round_id: &str, write: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let slot = self.slot(round_id);
        let mut guard = slot.as_deref().map(lock);
        let out = write()?;
        if let Some(writes) = guard.as_mut().and_then(|g| g.as_mut()) {
            writes.messages += 1;
        }
        drop(guard);
        self.mark_changed();
        Ok(out)
    }

    /// Uma `integration_call` da rodada falhou: o fim dela diz o que não leu no lugar do "Nada novo.".
    pub fn read_failed(&self, round_id: &str, integration: &str, reason: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.read_failures.retain(|(id, _)| id != integration);
            writes.read_failures.push((integration.to_owned(), reason.to_owned()));
        }
    }

    fn slot(&self, round_id: &str) -> Option<Arc<Mutex<Option<RoundWrites>>>> {
        self.rounds().get(round_id).map(|grant| grant.writes.clone())
    }

    fn rounds(&self) -> MutexGuard<'_, HashMap<String, Grant>> {
        lock(&self.rounds)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hangar_api::assistant::RoundTrigger;

    use super::{Assistant, ROUND_CLOSED};

    /// A gravação não prende o registro das rodadas: o token de outra rodada se confere no meio dela.
    #[test]
    fn write_leaves_the_round_registry_free() {
        let assistant = Assistant::default();
        assistant.begin_round("r1", RoundTrigger::Manual);
        let other = assistant.begin_round("r2", RoundTrigger::Owner);
        let seen = assistant.write("r1", |_| Ok(assistant.round_for_token(other.as_bytes()).map(|round| round.id))).unwrap();
        assert_eq!(seen.as_deref(), Some("r2"));
        assert_eq!(assistant.end_round("r1").map(|writes| writes.messages), Some(1));
        assert_eq!(assistant.write("r1", |_| Ok(())), Err(ROUND_CLOSED.to_owned()), "depois do fim nada entra");
    }

    /// O efeito já feito grava com a rodada fechada; com ela aberta, conta nela.
    #[test]
    fn committed_writes_land_after_the_round_ends() {
        let assistant = Assistant::default();
        assistant.begin_round("r1", RoundTrigger::Owner);
        assistant.write_committed("r1", || Ok(())).unwrap();
        assert_eq!(assistant.end_round("r1").map(|writes| writes.messages), Some(1));
        assert_eq!(assistant.write_committed("r1", || Ok(7)), Ok(7), "rodada fechada não barra o que já aconteceu");
    }

    /// Uma sessão por rodada: a segunda reserva recusa até a primeira ser devolvida.
    #[test]
    fn a_round_claims_one_session_at_a_time() {
        let assistant = Assistant::default();
        let token = assistant.begin_round("r1", RoundTrigger::Owner);
        assistant.set_owner_request("r1", "abre uma sessão");
        assistant.set_owner_request("r1", "outro");
        let round = assistant.round_for_token(token.as_bytes()).unwrap();
        assert_eq!(round.owner_request(), Some("abre uma sessão"), "vale o primeiro");
        assert!(round.claim_session());
        let same = assistant.round_for_token(token.as_bytes()).unwrap();
        assert!(!same.claim_session(), "o outro pedido da rodada vê a reserva");
        round.release_session();
        assert!(same.claim_session());
    }

    /// O fim da rodada que chega no meio de uma gravação espera por ela e a conta; a seguinte encontra a rodada fechada.
    #[test]
    fn end_round_waits_for_the_write_in_flight() {
        let assistant = Arc::new(Assistant::default());
        let token = assistant.begin_round("r1", RoundTrigger::Manual);
        let (entered, inside) = std::sync::mpsc::channel();
        let (go, release) = std::sync::mpsc::channel::<()>();
        let writer = {
            let assistant = assistant.clone();
            std::thread::spawn(move || assistant.write("r1", |_| {
                entered.send(()).unwrap();
                release.recv().unwrap();
                Ok(())
            }))
        };
        inside.recv().unwrap();
        let ender = {
            let assistant = assistant.clone();
            std::thread::spawn(move || assistant.end_round("r1"))
        };
        // O token sai antes de o fim esperar a gravação: daqui em diante ele está esperando.
        while assistant.round_for_token(token.as_bytes()).is_some() {
            std::thread::yield_now();
        }
        go.send(()).unwrap();
        assert_eq!(writer.join().unwrap(), Ok(()));
        assert_eq!(ender.join().unwrap().map(|writes| writes.messages), Some(1), "o fim contou a gravação em curso");
        assert_eq!(assistant.write("r1", |_| Ok(())), Err(ROUND_CLOSED.to_owned()));
    }
}
