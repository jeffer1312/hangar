//! Pedido de acesso completo de quem está do outro lado de um par de fora, por raiz do par e sessão.
//! Só na memória do processo: reiniciar esquece o pedido para o dono e para o colega ao mesmo tempo,
//! e o colega pode pedir de novo. O par acabar apaga os pedidos dele.
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Depois de uma recusa, o colega só pede de novo passado este tempo: senão cada clique tocaria o aviso do dono.
pub const DECLINE_HOLD: Duration = Duration::from_secs(600);
/// Intervalo mínimo entre dois pedidos da mesma sessão: pedir e cancelar em sequência não vira alarme no dono.
pub const ASK_HOLD: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Pending,
    Declined(Instant),
}

impl Request {
    pub fn wire(self) -> &'static str {
        match self { Request::Pending => "pending", Request::Declined(_) => "declined" }
    }
}

/// Por que um pedido novo é recusado agora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold { Declined, TooSoon }

type Key = (String, String);

#[derive(Default)]
struct State {
    requests: HashMap<Key, Request>,
    /// Quando cada sessão pediu pela última vez; sobrevive ao cancelamento.
    asked: HashMap<Key, Instant>,
}

#[derive(Default)]
pub struct AccessRequests(Mutex<State>);

fn key(root: &str, session: &str) -> Key { (root.to_owned(), session.to_owned()) }

impl AccessRequests {
    fn state(&self) -> MutexGuard<'_, State> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }

    /// A recusa vence depois de `DECLINE_HOLD`: o colega volta a poder pedir.
    pub fn get(&self, root: &str, session: &str) -> Option<Request> {
        self.state().requests.get(&key(root, session)).copied()
            .filter(|r| !matches!(r, Request::Declined(at) if at.elapsed() >= DECLINE_HOLD))
    }

    /// O colega pede: recusado se o dono recusou há pouco ou se o último pedido foi agora há pouco.
    pub fn ask(&self, root: &str, session: &str) -> Result<(), Hold> {
        let id = key(root, session);
        let mut state = self.state();
        // Toque duplo ou repetição da rede: o pedido já está em aberto, então não é erro.
        if state.requests.get(&id) == Some(&Request::Pending) { return Ok(()) }
        if matches!(state.requests.get(&id), Some(Request::Declined(at)) if at.elapsed() < DECLINE_HOLD) { return Err(Hold::Declined) }
        if state.asked.get(&id).is_some_and(|at| at.elapsed() < ASK_HOLD) { return Err(Hold::TooSoon) }
        state.asked.insert(id.clone(), Instant::now());
        state.requests.insert(id, Request::Pending);
        Ok(())
    }

    pub fn clear(&self, root: &str, session: &str) { self.state().requests.remove(&key(root, session)); }

    /// O colega desiste: só o pedido em aberto sai; a recusa fica até vencer.
    pub fn cancel(&self, root: &str, session: &str) {
        let mut state = self.state();
        let id = key(root, session);
        if state.requests.get(&id) == Some(&Request::Pending) { state.requests.remove(&id); }
    }

    /// O dono recusou: só o pedido em aberto vira recusa; `false` = não havia pedido.
    pub fn decline(&self, root: &str, session: &str) -> bool {
        match self.state().requests.get_mut(&key(root, session)) {
            Some(r @ Request::Pending) => { *r = Request::Declined(Instant::now()); true }
            _ => false,
        }
    }

    pub fn forget_root(&self, root: &str) {
        let mut state = self.state();
        state.requests.retain(|(r, _), _| r != root);
        state.asked.retain(|(r, _), _| r != root);
    }
}
