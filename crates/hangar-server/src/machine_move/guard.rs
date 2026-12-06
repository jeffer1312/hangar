//! A trava única: com a mudança entre `parked` e `closing_source`, nada revive a sessão aqui.
use std::path::Path;

use crate::session_open::OpenError;

pub const BUSY: &str = "session_machine_move_busy";

/// A sessão pode estar viva na outra máquina. Registro ilegível trava tudo: na dúvida, ela não revive aqui.
pub fn blocks(home: &Path, name: &str) -> bool {
    let records = match super::outgoing::store(home).list::<super::outgoing::Outgoing>() {
        Ok(records) => records,
        Err(error) => {
            tracing::error!(kind = error.code(), "registros das mudanças de máquina ilegíveis: nenhuma sessão revive");
            return true;
        }
    };
    records.iter().any(|record| match record {
        Ok(record) => record.record.session == name && record.record.phase.blocks_revival(),
        Err(error) => {
            tracing::error!(kind = error.code(), "registro de mudança de máquina ilegível: nenhuma sessão revive");
            true
        }
    })
}

pub fn refusal(name: &str) -> OpenError {
    OpenError::new(409, BUSY, format!("a sessão {name} está mudando de máquina"))
}

/// O mesmo, para quem recusa com `Result`.
pub fn check(home: &Path, name: &str) -> Result<(), OpenError> {
    if blocks(home, name) { Err(refusal(name)) } else { Ok(()) }
}
