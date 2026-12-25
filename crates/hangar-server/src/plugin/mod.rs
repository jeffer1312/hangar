//! Memória e rotas da ponte do plugin do Claude.
pub use hangar_runtime::plugin::{context, rate_store};
pub mod routes;
pub mod sources;
pub use hangar_plugin_state::{
    AGENT_MESSAGE_MODE, AgentLife, AgentSend, AgentState, Ask, PermissionGate, PlanNotice,
    PluginMode, PluginQuestion, PluginReply, PluginRequest, Poll, Pull, PullStatus, Receipt,
    STOP_TASK_FRESH, ServiceError, Store, TaskStop,
};
