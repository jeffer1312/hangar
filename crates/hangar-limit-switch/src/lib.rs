//! Configuração, persistência e decisão de troca automática de conta e harness ao atingir limite, as contas que já o
//! bateram e a leitura do aviso no fim da conversa. O vigia que reabre a sessão é do servidor.
#![forbid(unsafe_code)]

mod config;
mod decide;
mod kimi;
mod order;
mod spent;
mod stop;
mod store;

pub use config::{DEFAULT_ORDER, Harness, LimitSwitchConfig, LimitSwitchError, validate};
pub use decide::{Candidate, Decision, decide};
pub use kimi::{kimi_alias_for, kimi_provider_for_alias};
pub use order::{AccountOrder, AccountOrderError, AccountOrderStore};
pub use spent::{claude_dir_of_key, expose_claude_paths, latest_at, read_spent, resolved_path, spent_key, without_relogged};
pub use stop::{file_auth_error_at, file_limit, file_limit_at, file_tail, is_main_line, last_main_line, limit_menu_open, line_at};
pub use store::Store;
