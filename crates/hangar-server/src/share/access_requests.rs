//! Pedido de acesso completo de quem está do outro lado de um par de fora, por raiz do par e sessão.
//! Só na memória do processo: reiniciar esquece o pedido para o dono e para o colega ao mesmo tempo,
//! e o colega pode pedir de novo. O par acabar apaga os pedidos dele.
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Pending,
    Declined,
}

impl Request {
    pub fn wire(self) -> &'static str {
        match self { Request::Pending => "pending", Request::Declined => "declined" }
    }
}

/// raiz do par → sessão → pedido.
#[derive(Default)]
pub struct AccessRequests(Mutex<HashMap<String, HashMap<String, Request>>>);

impl AccessRequests {
    fn map(&self) -> MutexGuard<'_, HashMap<String, HashMap<String, Request>>> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn get(&self, root: &str, session: &str) -> Option<Request> { self.map().get(root)?.get(session).copied() }

    pub fn set(&self, root: &str, session: &str, request: Request) {
        self.map().entry(root.to_owned()).or_default().insert(session.to_owned(), request);
    }

    pub fn clear(&self, root: &str, session: &str) {
        let mut map = self.map();
        if let Some(sessions) = map.get_mut(root) {
            sessions.remove(session);
            if sessions.is_empty() { map.remove(root); }
        }
    }

    /// O dono recusou: só o pedido em aberto vira recusa; `false` = não havia pedido.
    pub fn decline(&self, root: &str, session: &str) -> bool {
        match self.map().get_mut(root).and_then(|s| s.get_mut(session)) {
            Some(r @ Request::Pending) => { *r = Request::Declined; true }
            _ => false,
        }
    }

    pub fn forget_root(&self, root: &str) { self.map().remove(root); }
}
