//! A trava da mudança de máquina; as rotas e a condução ficam no servidor e no `hangar-machine-move`.
pub use hangar_machine_move::{incoming, outgoing};
pub mod guard;
