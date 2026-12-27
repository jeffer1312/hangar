//! Fila das falhas vistas pela lista em código síncrono, a caminho do diário.
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

/// Falha vista em código síncrono (arquivo lido dentro do `spawn_blocking`) a caminho do diário:
/// a produção esvazia e manda pelo `diag`. Uma por minuto por (sessão, código); fila com teto.
/// `fields`: o que diagnostica a falha (`Value::Null` sem nada); com ele a nota vai por `report_with`.
pub struct Note { pub event: &'static str, pub session: String, pub code: String, pub reason: &'static str, pub fields: Value }

#[cfg(not(any(test, feature = "test-support")))]
const MAX_NOTES: usize = 64;
// Nos testes ninguém esvazia a fila.
#[cfg(any(test, feature = "test-support"))]
const MAX_NOTES: usize = 100_000;
static NOTES: LazyLock<Mutex<Vec<Note>>> = LazyLock::new(Default::default);
/// Nos testes, tudo o que entrou na fila: a rodada da lista de outro teste a esvazia em paralelo.
#[cfg(any(test, feature = "test-support"))]
static NOTED: LazyLock<Mutex<Vec<(String, String)>>> = LazyLock::new(Default::default);

pub fn note(event: &'static str, session: &str, code: String, reason: &'static str) { note_with(event, session, code, reason, Value::Null) }

pub fn note_with(event: &'static str, session: &str, code: String, reason: &'static str, fields: Value) {
    let mut q = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    // Cheia (ninguém produzindo para esvaziar): o aviso vai ao log, e o teto por minuto não é gasto.
    if q.len() >= MAX_NOTES {
        if crate::warn_limit::allow(None, "list_notes_full") {
            // O aviso segue contado como da lista na telemetria.
            tracing::warn!(target: "hangar_server::list::facts", event, code, reason, "fila do diário da lista cheia; esta falha fica só no log");
        }
        return;
    }
    if crate::warn_limit::allow(Some(session), &format!("note:{event}:{code}")) {
        #[cfg(any(test, feature = "test-support"))]
        NOTED.lock().unwrap_or_else(|e| e.into_inner()).push((session.to_owned(), code.clone()));
        q.push(Note { event, session: session.to_owned(), code, reason, fields });
    }
}

pub fn take_notes() -> Vec<Note> { std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner())) }

#[cfg(any(test, feature = "test-support"))]
pub fn notes_for(session: &str) -> Vec<String> {
    NOTED.lock().unwrap().iter().filter(|(noted, _)| noted == session).map(|(_, code)| code.clone()).collect()
}
