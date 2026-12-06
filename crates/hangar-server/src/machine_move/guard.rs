//! A trava única: com a mudança entre `parked` e `closing_source`, nada revive a sessão aqui.
use std::path::Path;

use crate::session_open::OpenError;

pub const BUSY: &str = "session_machine_move_busy";
/// A sessão já foi para outra máquina: escrever aqui no nome dela não teria quem levasse o texto.
pub const MOVED: &str = "session_moved";

/// A sessão pode estar viva na outra máquina. Registro ilegível trava tudo: na dúvida, ela não revive aqui.
pub fn blocks(home: &Path, name: &str) -> bool { blocking(home, name).is_some() }

/// `Some` = travada, com a chave da fila dela quando o registro a diz (o texto que chega vai nela e segue no
/// pacote ou no repasse do fechamento).
pub fn blocking(home: &Path, name: &str) -> Option<Option<String>> {
    let records = match super::outgoing::store(home).list::<super::outgoing::Outgoing>() {
        Ok(records) => records,
        Err(error) => {
            tracing::error!(kind = error.code(), "registros das mudanças de máquina ilegíveis: nenhuma sessão revive");
            return Some(None);
        }
    };
    let mut unreadable = false;
    for record in records {
        match record {
            Ok(record) if record.record.session == name && record.record.phase.blocks_revival() => return Some(Some(record.origin.key)),
            Ok(_) => {}
            Err(error) => {
                tracing::error!(kind = error.code(), "registro de mudança de máquina ilegível: nenhuma sessão revive");
                unreadable = true;
            }
        }
    }
    unreadable.then_some(None)
}

pub fn refusal(name: &str) -> OpenError {
    OpenError::new(409, BUSY, format!("a sessão {name} está mudando de máquina"))
}

/// O mesmo, para quem recusa com `Result`.
pub fn check(home: &Path, name: &str) -> Result<(), OpenError> {
    if blocks(home, name) { Err(refusal(name)) } else { Ok(()) }
}

/// Para onde a sessão foi (`máquina::nome`), enquanto o registro da mudança existir: concluída, ou fechando
/// com as mensagens atrasadas já lidas (o que chega depois disso ficaria numa fila que ninguém repassa).
pub fn moved(home: &Path, name: &str) -> Option<String> {
    use hangar_machine_move::record::OutgoingPhase;
    let records = super::outgoing::store(home).list::<super::outgoing::Outgoing>().ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    records.into_iter().flatten().filter(|r| r.record.session == name).find(|r| match r.record.phase {
        OutgoingPhase::Complete => now - r.record.phase_at < super::outgoing::KEEP_SECS,
        OutgoingPhase::ClosingSource => r.late.is_some(),
        _ => false,
    }).map(|r| format!("{}::{}", r.record.target, r.record.session))
}
