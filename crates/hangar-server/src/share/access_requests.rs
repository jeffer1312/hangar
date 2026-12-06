//! Pedido de acesso completo de quem está do outro lado de um par de fora, por (raiz do par, sessão).
//! Só na memória do processo: reiniciar esquece o pedido para o dono e para o colega ao mesmo tempo,
//! e o colega pode pedir de novo.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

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

// ponytail: mapa do processo sem poda; uma entrada por (par, sessão), que o dono ou o colega apagam.
fn requests() -> MutexGuard<'static, HashMap<(String, String), Request>> {
    static REQUESTS: LazyLock<Mutex<HashMap<(String, String), Request>>> = LazyLock::new(Mutex::default);
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(root: &str, session: &str) -> (String, String) { (root.to_owned(), session.to_owned()) }

pub fn get(root: &str, session: &str) -> Option<Request> { requests().get(&key(root, session)).copied() }

pub fn set(root: &str, session: &str, request: Request) { requests().insert(key(root, session), request); }

pub fn clear(root: &str, session: &str) { requests().remove(&key(root, session)); }

/// O dono recusou: só o pedido em aberto vira recusa; `false` = não havia pedido.
pub fn decline(root: &str, session: &str) -> bool {
    match requests().get_mut(&key(root, session)) {
        Some(r @ Request::Pending) => { *r = Request::Declined; true }
        _ => false,
    }
}
