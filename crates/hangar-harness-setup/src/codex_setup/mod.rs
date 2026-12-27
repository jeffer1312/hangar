//! Reconciliação nativa do Codex e escritas compartilhadas de configuração.
pub mod files;
pub mod native;
pub mod native_cli;
mod native_shutdown;
pub mod import_api;

pub mod ecc;
pub mod hooks;
pub mod maintenance;
pub mod instructions;
mod instructions_alias;
pub(crate) mod instructions_imports;
mod instructions_lock;
mod instructions_projects;
pub(crate) use hangar_codex_instructions::toml as instructions_toml;
pub mod normalize;
pub mod personal_hooks;
pub mod plugins;
pub mod plugin_selection;
pub mod plugin_sync;
pub mod trust;

/// Leitura demorada de disco sem prender a thread que atende o relógio e a rede do servidor.
fn off_runtime<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_work_leaves_the_runtime_answering() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (release, released) = std::sync::mpsc::channel();
        let answered = runtime.block_on(runtime.spawn(async move {
            // Na única thread do runtime, esta tarefa só roda se o trabalho demorado a soltar.
            tokio::spawn(async move { release.send(()).unwrap() });
            super::off_runtime(|| released.recv_timeout(std::time::Duration::from_secs(30)))
        }));
        assert_eq!(answered.unwrap(), Ok(()));
    }
}

pub fn sync_enabled(config: &crate::config_sync::runtime::RuntimeConfig) -> bool {
    if config
        .env
        .base
        .get("CP_CODEX_SYNC_ENABLED")
        .is_some_and(|value| matches!(value.to_lowercase().as_str(), "0" | "false" | "no"))
    {
        return false;
    }
    let sync = crate::config_sync::runtime_values::ValueGuard(config.get("codex_sync"));
    if !hangar_core::pycompat::truthy(&sync) {
        return false;
    }
    let automations = crate::config_sync::runtime_values::ValueGuard(config.get("automations"));
    hangar_core::pycompat::truthy(&automations)
}

pub mod repair;
pub mod status;
pub mod fragments;
pub mod messages;
pub mod service;
mod account_prepare;
pub mod hook_wrappers;
pub mod hook_command;
pub mod artifacts;
pub mod batch;
mod batch_native;
pub mod reload;

pub mod phase;

pub mod skills;

pub mod config_edits;

pub mod fingerprints;
pub mod stage_sources;

pub mod plugin_edits;

pub mod plugin_native;

pub mod stage_history;

pub mod stage_flow;

mod cancellation;
pub mod timestamp;
pub mod pipeline_hooks;
pub mod hook_files;

pub mod pipeline_round;

mod pipeline_native;
mod pipeline_fingerprint;
mod stage_native;
mod plugin_controlled;
mod reconcile;
mod legacy_instructions;

pub mod options;
