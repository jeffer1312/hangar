//! Hooks autônomos: ponte fina para a crate `hangar-provider-hooks`.
use std::{path::{Path, PathBuf}, process::ExitCode};

pub use hangar_harness_hooks::program::hook_command as command;

struct ServerHost;

impl hangar_provider_hooks::Host for ServerHost {
    fn memory_brief(&self, context: &hangar_agent_hooks::Context, conversation: &str) -> Option<String> {
        hangar_agent_hooks::memory_brief(context, conversation, crate::connectors_cli::local_server)
    }
    fn memory_message(&self, context: &hangar_agent_hooks::Context, conversation: &str, prompt: &str) -> Option<String> {
        hangar_agent_hooks::memory_message_for(context, conversation, prompt, crate::connectors_cli::local_server)
    }
    fn log_base(&self) -> Option<PathBuf> {
        crate::runtime::local_policy::log_base()
    }
    fn group_protocol(&self, pair_dir: &Path) -> Option<String> {
        crate::groups::context_cmd::protocol_text(pair_dir, "antigravity")
    }
    fn provider_from_argv(&self, argv: &[String]) -> Option<&'static str> {
        crate::list::discover::provider_from_argv(argv)
    }
}

pub fn run(mode: &str) -> ExitCode {
    hangar_provider_hooks::run(mode, &ServerHost)
}
