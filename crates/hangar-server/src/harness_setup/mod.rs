//! Instalação compartilhada dos recursos dos harnesses, sem processo auxiliar Python.
pub mod cli;
pub mod codex_hooks;
pub mod files;
pub mod hooks;
pub mod kimi_hooks;
pub mod agy_hooks;
pub mod claude_statusline;
pub mod persona;
pub mod skills;
use crate::accounts::{AccountService, environment::AccountEnvironment};
use serde_json::Value;
use std::path::Path;
pub fn sync_skills(env: &AccountEnvironment, repo: &Path) -> Value {
    skills::rebuild(env, repo, false)
}

static OPTIONAL_SKILLS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static OPTIONAL_SKILLS_ASYNC: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Alinha `~/.claude/skills/`, os agentes das skills e as pontes dos harnesses (Pi, Kimi, Antigravity)
/// com as opções ligadas nesta máquina (WhatsApp instalado, orquestração ativa).
pub fn sync_optional_skills_for_env(env: &AccountEnvironment, repo: &Path) {
    let _guard = OPTIONAL_SKILLS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(error) = hangar_optional_skills::sync_claude_skills(&env.home, repo) {
        tracing::warn!(code = "optional_skills_claude_failed", error = &error as &dyn std::error::Error, "skills do Claude não sincronizadas");
    }
    let invocation = hangar_registration::Invocation {
        home: env.home.clone(),
        root: Some(repo.to_path_buf()),
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    if hangar_registration::agents_install::sync(&invocation, &mut out, &mut err) != 0 {
        tracing::warn!(
            code = "optional_skills_agents_failed",
            stderr = %String::from_utf8_lossy(&err).trim(),
            "agentes das skills não sincronizados",
        );
    }
    let report = skills::rebuild_report(env, repo, false);
    if !report.errors.is_empty() {
        tracing::warn!(code = "optional_skills_bridge_failed", errors = ?report.errors, "ponte de skills não sincronizada");
    }
}

/// Atualiza skills/agentes locais em ordem (sem corrida entre alternâncias rápidas) e agenda
/// reconciliação do Codex apenas quando a sincronização dele estiver ligada.
pub fn sync_optional_skills_async(state: &crate::routes::AppState) {
    let env = state.accounts.env.clone();
    let codex = state.codex_setup.get().and_then(|r| r.as_ref().ok()).cloned();
    tokio::spawn(async move {
        let _guard = OPTIONAL_SKILLS_ASYNC.lock().await;
        let Some(repo) = crate::install_root::root(&env.home) else {
            return;
        };
        let _ = tokio::task::spawn_blocking(move || sync_optional_skills_for_env(&env, &repo)).await;
        if let Some(codex) = codex.filter(|service| service.sync_enabled()) {
            let _ = codex.update_and_wait("optional_skills", true).await;
        }
    });
}

/// A cada subida: versão nova de plugin muda o caminho do cache, e checkout ou pacote trocado muda o comando dos hooks.
pub fn sync_startup(service: &AccountService) {
    let Some(repo) = crate::install_root::root(&service.env.home) else {
        tracing::warn!(code = "harness_startup_no_root", "raiz da instalação não encontrada; hooks e skills não conferidos na subida");
        return;
    };
    sync_optional_skills_for_env(&service.env, &repo);
    // Os do pós-aplicar da configuração compartilhada, menos a instalação da trava do tmux, que não é
    // da subida (a que já existe é consertada pelo próprio `reconcile`).
    let names: Vec<&str> = crate::config_sync::after::HOOKS
        .iter()
        .copied()
        .filter(|name| *name != "ensure_guard_hooks_installed")
        .collect();
    if let Err(errors) = hooks::sync_installers(service, &repo, &names) {
        tracing::warn!(code = "harness_startup_hooks_failed", ?errors, "hooks do Claude não conferidos na subida");
    }
    for home in codex_homes(service) {
        if let Err(error) = codex_hooks::sync(&home, &service.env.home, cfg!(windows)) {
            tracing::warn!(code = "harness_startup_codex_hooks_failed", %error, "hooks do Codex não conferidos na subida");
        }
    }
    // As entradas antigas do Kimi (uma por raiz de venv) viram uma por evento já na subida; o que
    // não havia continua sendo do `harness-setup`.
    if let Err(error) = kimi_hooks::repair(&service.env) {
        tracing::warn!(code = "harness_startup_kimi_hooks_failed", %error, "hooks do Kimi não conferidos na subida");
    }
    persona::sync_kimi(&service.env.home, &files::directory(&service.env, "kimi"));
    // Versões antigas levavam os motores ao Kimi; o login dele recusa a configuração com eles.
    match crate::engines::mirrors::purge_kimi(&service.env) {
        Ok(names) if !names.is_empty() => tracing::info!(?names, "motores tirados do config do Kimi"),
        Ok(_) => {}
        Err(error) => tracing::warn!(code = "harness_startup_kimi_engines_failed", %error, "motores antigos do Kimi não conferidos na subida"),
    }
    // O hook do Antigravity é o que liga o pane à conversa: sem ele a sessão com terminal não acha o transcript.
    if let Err(error) = agy_hooks::sync(&service.env.home, agy_hooks::installed_version(&service.env)) {
        tracing::warn!(code = "harness_startup_agy_hooks_failed", %error, "hooks do Antigravity não conferidos na subida");
    }
    persona::sync_agy(&service.env.home);
    claude_statusline::reconcile(&service.env);
}

pub fn sync_hooks(service: &AccountService, repo: &Path) -> Value {
    let mut result = hooks::sync(service, repo);
    match kimi_hooks::sync(&service.env, repo) {
        Ok(paths) => result["kimi"] = serde_json::json!(paths),
        Err(error) => {
            tracing::warn!(%error,"Hooks Kimi não atualizados");
            result["kimi"] = serde_json::json!([]);
        }
    }
    match agy_hooks::sync(&service.env.home, agy_hooks::installed_version(&service.env)) {
        Ok(paths) => result["antigravity"] = serde_json::json!(paths),
        Err(error) => {
            tracing::warn!(%error, "Hooks Antigravity não atualizados");
            result["antigravity"] = serde_json::json!([]);
            result["antigravity_erro"] = serde_json::json!(error.to_string());
        }
    }
    let mut events = std::collections::BTreeSet::new();
    for home in codex_homes(service) {
        match codex_hooks::sync(&home, &service.env.home, cfg!(windows)) {
            Ok(touched) => events.extend(touched),
            Err(error) => tracing::warn!(%error,"Hooks Codex não atualizados"),
        }
    }
    result["codex"] = serde_json::json!(events);
    result
}

/// A conta padrão e as adicionais; catálogo ilegível deixa só a padrão.
fn codex_homes(service: &AccountService) -> Vec<std::path::PathBuf> {
    let mut homes = vec![service.env.codex_default.clone()];
    if let Ok(accounts) = service.snapshot(crate::accounts::Provider::Codex) {
        // Antes do primeiro preparo, um hooks.json nosso viraria conflito com o herdado.
        homes.extend(accounts.into_iter().filter(|account| !account.is_default && AccountService::prepared(account)).map(|account| account.home));
    }
    homes
}

pub mod health;

pub mod commands;
mod health_details;
pub mod service;
mod repair;
pub mod installer;
pub mod http;
pub mod routing;
