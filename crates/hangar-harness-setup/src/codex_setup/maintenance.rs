//! O que a abertura do Codex esperava: catálogos, integração e herança, ao fundo.
use super::service::Service;
use hangar_accounts_service::accounts::{AccountKey, AccountService, Provider, bridge::AccountsBridge};
use hangar_codex_account_sync::{links, marketplaces, schedule};
use std::{collections::HashMap, sync::{Arc, atomic::Ordering}};
use tokio::time::{Instant, sleep};

/// Não termina sozinha; a tarefa do preparo não é desta, e parar esta não a corta no meio de uma escrita.
pub async fn run(service: Arc<Service>, bridge: AccountsBridge) {
    let mut waiting = HashMap::new();
    let mut retries = 0;
    loop {
        pass(&service, &bridge, &mut waiting, &mut retries).await;
        tokio::select! {
            () = sleep(schedule::EVERY) => {}
            () = async { sleep(schedule::MIN_GAP).await; service.wake.notified().await } => {}
        }
    }
}

/// Conta parcial que não sai disso não pede rodada nova para sempre.
const PARTIAL_RETRIES: u8 = 3;

/// `retries` = passadas seguidas em que só um resultado parcial segurou a escolha dos hooks.
async fn pass(service: &Arc<Service>, bridge: &AccountsBridge, waiting: &mut HashMap<AccountKey, Instant>, retries: &mut u8) {
    let Ok(mut accounts) = service.accounts.snapshot(Provider::Codex) else {
        tracing::warn!(code = "codex_maintenance_accounts", "contas Codex ilegíveis; manutenção adiada");
        return;
    };
    accounts.sort_by_key(|account| !account.is_default);
    let mut default_waits = false;
    let hooks = service.hooks_changed.swap(false, Ordering::SeqCst);
    let (mut missed, mut partial) = (false, false);
    // A rodada em curso pode ter lido a escolha anterior; as adicionais copiam o que a padrão gravou.
    if hooks && let Err(error) = service.round_after_current("personal_hooks").await {
        tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha dos hooks não chegou à conta padrão");
        default_waits = true;
        missed = true;
    }
    let linked: Vec<_> = accounts.iter().filter(|account| links::active(&account.home))
        .filter_map(|account| AccountKey::new(Provider::Codex, &account.home).ok()).collect();
    for account in accounts {
        let Ok(key) = AccountKey::new(Provider::Codex, &account.home) else {
            tracing::warn!(code = "codex_maintenance_key", account = %account.id, "pasta da conta Codex ilegível; manutenção pulada");
            continue;
        };
        // A primeira vez de uma conta é da abertura, que a pede; a que falhou ou foi cortada volta por aqui.
        if !AccountService::prepared(&account) && service.accounts.stored_status(&account, &key)["status"] == "idle" { continue; }
        let mut busy = false;
        if let Some(runtime) = &service.runtime {
            busy = runtime.codex_working(&key).await;
            // Os plugins da padrão são os que estas contas estão usando.
            if account.is_default { for key in &linked { busy |= runtime.codex_working(key).await; } }
        }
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
        let started = Instant::now();
        if !links::active(&account.home) { marketplaces::refresh(&account.home, &env).await; }
        let catalogs = started.elapsed();
        let finished = |status: &str| tracing::info!(code = "codex_maintenance_round", account = %account.id, status,
            catalogs_ms = catalogs.as_millis(), total_ms = started.elapsed().as_millis(), "manutenção da conta Codex terminou");
        // Refazer a adicional começa pela rodada da padrão, que está em uso.
        if !(service.sync_enabled() || hooks) || default_waits {
            finished("catalogs_only");
            continue;
        }
        match service.accounts.refresh(&account, bridge.clone()).await {
            // Parcial pode ser justo a cópia dos hooks: a escolha espera a próxima passada.
            Ok(status) => {
                partial |= status["status"] == "partial";
                finished(status["status"].as_str().unwrap_or_default());
                if status["status"] == "error" {
                    // O primeiro preparo que der certo já copia a escolha dos hooks: sem ele, repetir aqui não acabaria.
                    missed |= AccountService::prepared(&account);
                    tracing::warn!(code = "codex_maintenance_failed", account = %account.id, "conta Codex não foi atualizada ao fundo");
                }
            }
            Err(error) => {
                missed = true;
                finished("refused");
                tracing::warn!(code = error.code, account = %account.id, "conta Codex não foi atualizada ao fundo");
            }
        }
    }
    let retry = missed || (partial && *retries < PARTIAL_RETRIES);
    *retries = if hooks && retry && !missed { *retries + 1 } else { 0 };
    if hooks && retry { service.hooks_changed.store(true, Ordering::SeqCst); }
}
