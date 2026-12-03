//! O que a abertura do Codex esperava: catálogos, integração e herança, ao fundo.
use super::service::Service;
use crate::accounts::{AccountKey, AccountService, Provider, bridge::AccountsBridge};
use crate::routes::AppState;
use hangar_codex_account_sync::{marketplaces, schedule};
use std::{collections::HashMap, sync::{Arc, atomic::Ordering}};
use tokio::time::{Instant, sleep};

/// Só com o servidor pronto; a tarefa do preparo não é desta, e parar esta não a corta no meio de uma escrita.
pub(crate) async fn run(state: Arc<AppState>) {
    state.startup.clone().wait().await;
    let (Ok(service), Ok(bridge)) = (state.codex_setup_service(), crate::accounts::http::bridge(&state)) else {
        tracing::warn!(code = "codex_maintenance_unavailable", "manutenção do Codex não começou");
        return;
    };
    let mut waiting = HashMap::new();
    loop {
        pass(&service, &bridge, &mut waiting).await;
        tokio::select! {
            () = sleep(schedule::EVERY) => {}
            () = async { sleep(schedule::MIN_GAP).await; service.wake.notified().await } => {}
        }
    }
}

async fn pass(service: &Arc<Service>, bridge: &AccountsBridge, waiting: &mut HashMap<AccountKey, Instant>) {
    let Ok(mut accounts) = service.accounts.snapshot(Provider::Codex) else {
        tracing::warn!(code = "codex_maintenance_accounts", "contas Codex ilegíveis; manutenção adiada");
        return;
    };
    accounts.sort_by_key(|account| !account.is_default);
    let mut default_waits = false;
    let hooks = service.hooks_changed.swap(false, Ordering::SeqCst);
    let mut missed = false;
    // A rodada em curso pode ter lido a escolha anterior; as adicionais copiam o que a padrão gravou.
    if hooks && let Err(error) = service.round_after_current("personal_hooks").await {
        tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha dos hooks não chegou à conta padrão");
        service.hooks_changed.store(true, Ordering::SeqCst);
        return;
    }
    for account in accounts {
        // A primeira vez de uma conta é da abertura, que a espera.
        if !AccountService::prepared(&account) { continue; }
        let Ok(key) = AccountKey::new(Provider::Codex, &account.home) else {
            tracing::warn!(code = "codex_maintenance_key", account = %account.id, "pasta da conta Codex ilegível; manutenção pulada");
            continue;
        };
        let busy = match &service.runtime { Some(runtime) => runtime.codex_working(&key).await, None => false };
        if busy {
            let since = *waiting.entry(key.clone()).or_insert_with(Instant::now);
            if schedule::defer(busy, since.elapsed()) {
                default_waits |= account.is_default;
                missed = true;
                continue;
            }
        }
        waiting.remove(&key);
        let mut env = service.accounts.env.codex(&account);
        env.insert("CODEX_HOME".into(), account.home.to_string_lossy().into_owned());
        // Independe da sincronização: sem isto o app-server da sessão reinstalaria o plugin com ela aberta.
        marketplaces::refresh(&account.home, &env).await;
        // Refazer a adicional começa pela rodada da padrão, que está em uso.
        if !(service.sync_enabled() || hooks) || default_waits { continue; }
        match service.accounts.refresh(&account, bridge.clone()).await {
            // Parcial pode ser justo a cópia dos hooks: a escolha espera a próxima passada.
            Ok(status) => {
                missed |= status["status"] != "ready";
                if status["status"] == "error" {
                    tracing::warn!(code = "codex_maintenance_failed", account = %account.id, "conta Codex não foi atualizada ao fundo");
                }
            }
            Err(error) => {
                missed = true;
                tracing::warn!(code = error.code, account = %account.id, "conta Codex não foi atualizada ao fundo");
            }
        }
    }
    if hooks && missed { service.hooks_changed.store(true, Ordering::SeqCst); }
}
