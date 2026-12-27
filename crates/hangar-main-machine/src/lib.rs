//! A máquina principal: quem comanda a configuração das outras e, a cada rodada, o que vai de um lado para o outro.
//! Só decide e guarda o que precisa para decidir; ler, gravar e transportar a configuração é de quem chama.

mod choice;
mod plan;
mod state;

pub use choice::{Choice, Role, choose, choice_path, load_choice, receive_choice, rename};
pub use plan::{Difference, Kind, MainView, Plan, ReleaseAction, Side, Sides, follow, is_automatic, plan};
pub use state::{Agreed, Conflict, Entry, Pair, Reason, Release, State, load_state, state_path, update_state};
