//! Estado das interações, publicações e recibos do plugin de agentes.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

mod store;
pub use store::{
    AGENT_MESSAGE_MODE, AgentLife, AgentSend, AgentState, Ask, PermissionGate, PlanNotice,
    PluginQuestion, Poll, Pull, PullStatus, Receipt, STOP_TASK_FRESH, Store, TaskStop,
};

#[derive(Clone, Copy, Debug)]
pub struct ServiceError(pub &'static str);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// `Focus` não entrega texto: o plugin devolve o teclado ao prompt, de onde estiver nos mods, sem mexer no
/// rascunho nem na aba que a pessoa vê.
pub enum PluginMode {
    Fill,
    User,
    Focus,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginRequest {
    pub id: String,
    pub text: String,
    pub mode: PluginMode,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginReply {
    Unavailable,
    NotWritten,
    Filled,
    Accepted,
    Unknown,
}
