//! Motor de eventos e comandos do Claude sem terminal e superfície remota dos mods.
#![forbid(unsafe_code)]

mod claude;
pub mod live_buffer;
pub mod model;
pub mod protocol;
pub mod surface;
pub mod tree;

pub use claude::{AUTH_ERRORS, ClaudeEngine, POLICY_UNREAD, auth_error, crash_refusal, policy_unread, refuses_login};
