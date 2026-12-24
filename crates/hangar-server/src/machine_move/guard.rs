//! A trava única: com a mudança entre `parked` e `closing_source`, nada revive a sessão aqui. A tabela dos
//! registros mora no crate (`hangar_machine_move::guard`); aqui ficam a recusa e o que só o servidor sabe.
use std::path::Path;

pub use hangar_machine_move::guard::{active, blocking, blocks, load, moving};

use crate::runtime::protocol::RuntimeError;
use crate::session_open::OpenError;

pub const BUSY: &str = "session_machine_move_busy";
/// A sessão já foi para outra máquina: escrever aqui no nome dela não teria quem levasse o texto.
pub const MOVED: &str = "session_moved";

/// Para onde a sessão foi (`máquina::nome`); a concluída não vale com sessão viva aqui de novo com o nome
/// (voltou ou nasceu sem passar pela abertura do Hangar).
pub fn moved(home: &Path, name: &str) -> Option<String> {
    let (to, complete) = hangar_machine_move::guard::moved(home, name)?;
    if complete && crate::session_open::record::live(home, name).ok().flatten().is_some() { return None; }
    Some(to)
}

/// A recusa de quem tentaria reviver a sessão travada.
pub(crate) fn busy() -> RuntimeError { RuntimeError::new(BUSY, "a sessão está mudando de máquina") }

pub fn refusal(name: &str) -> OpenError {
    OpenError::new(409, BUSY, format!("a sessão {name} está mudando de máquina"))
}
