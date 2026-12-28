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
use hangar_accounts_service::accounts::{AccountService, environment::AccountEnvironment};
use serde_json::Value;
use std::path::Path;
pub fn sync_skills(env: &AccountEnvironment, repo: &Path) -> Value {
    skills::rebuild(env, repo, false)
}

static OPTIONAL_SKILLS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static OPTIONAL_SKILLS_ASYNC: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Limite de contas Codex reconciliadas em paralelo na subida.
const MAX_CODEX_HOOK_WORKERS: usize = 4;

/// Alinha `~/.claude/skills/`, os agentes das skills e as pontes dos harnesses (Pi, Kimi, Antigravity)
/// com as opções ligadas nesta máquina (WhatsApp instalado, orquestração ativa).
pub fn sync_optional_skills_for_env(env: &AccountEnvironment, repo: &Path) {
    let _guard = OPTIONAL_SKILLS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::scope(|scope| {
        // `agents_install` toca apenas `~/.claude/agents/` e `~/.codex*/agents/`, disjuntos das skills e pontes.
        scope.spawn(|| {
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
        });
        // As pontes leem `~/.claude/skills/`, então a sincronização do Claude precisa concluir antes.
        if let Err(error) = hangar_optional_skills::sync_claude_skills(&env.home, repo) {
            tracing::warn!(code = "optional_skills_claude_failed", error = &error as &dyn std::error::Error, "skills do Claude não sincronizadas");
        }
        let report = skills::rebuild_report(env, repo, false);
        if !report.errors.is_empty() {
            tracing::warn!(code = "optional_skills_bridge_failed", errors = ?report.errors, "ponte de skills não sincronizada");
        }
    });
}

/// Atualiza skills/agentes locais em ordem (sem corrida entre alternâncias rápidas) e agenda
/// reconciliação do Codex apenas quando a sincronização dele estiver ligada.
pub fn spawn_optional_skills(env: AccountEnvironment, codex: Option<std::sync::Arc<crate::codex_setup::service::Service>>) {
    tokio::spawn(async move {
        let _guard = OPTIONAL_SKILLS_ASYNC.lock().await;
        let Some(repo) = hangar_core::install_root::root(&env.home) else {
            return;
        };
        let _ = tokio::task::spawn_blocking(move || sync_optional_skills_for_env(&env, &repo)).await;
        if let Some(codex) = codex.filter(|service| service.sync_enabled()) {
            let _ = codex.update_and_wait("optional_skills", true).await;
        }
    });
}

/// Executa `work` sobre `items` em paralelo com concorrência limitada a `limit`.
fn run_bounded<T, F>(items: &[T], limit: usize, work: F)
where
    T: Sync,
    F: Fn(&T) + Sync,
{
    let workers = limit.max(1).min(items.len());
    if workers <= 1 {
        for item in items {
            work(item);
        }
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    work(item);
                }
            });
        }
    });
}

/// A cada subida: versão nova de plugin muda o caminho do cache, e checkout ou pacote trocado muda o comando dos hooks.
/// Provedores independentes rodam em paralelo porque tocam arquivos disjuntos; tarefas sobre o mesmo arquivo
/// (hooks + statusline do Claude; hooks + purga do Kimi) permanecem em série no mesmo trabalhador.
pub fn sync_startup(service: &AccountService) {
    let Some(repo) = hangar_core::install_root::root(&service.env.home) else {
        tracing::warn!(code = "harness_startup_no_root", "raiz da instalação não encontrada; hooks e skills não conferidos na subida");
        return;
    };
    // Aquece e renova `~/.hangar/bin/hangar-hooks` uma vez antes das threads para evitar disputa de escrita/leitura.
    let _ = crate::codex_setup::hook_command::hook_server(&service.env.home);
    let homes = codex_homes(service);
    std::thread::scope(|scope| {
        // Kimi edita `.kimi-code/config.toml` antes de `rebuild_report` lê-lo em `bridge_configured`, evitando disputa no Windows.
        scope.spawn(|| {
            // As entradas antigas do Kimi (uma por raiz de venv) viram uma por evento já na subida; o que
            // não havia continua sendo do `harness-setup`.
            if let Err(error) = kimi_hooks::repair(&service.env) {
                tracing::warn!(code = "harness_startup_kimi_hooks_failed", %error, "hooks do Kimi não conferidos na subida");
            }
            // Versões antigas levavam os motores ao Kimi; o login dele recusa a configuração com eles.
            match hangar_accounts_service::engines::mirrors::purge_kimi(&service.env) {
                Ok(names) if !names.is_empty() => tracing::info!(?names, "motores tirados do config do Kimi"),
                Ok(_) => {}
                Err(error) => tracing::warn!(code = "harness_startup_kimi_engines_failed", %error, "motores antigos do Kimi não conferidos na subida"),
            }
            persona::sync_kimi(&service.env.home, &files::directory(&service.env, "kimi"));
            sync_optional_skills_for_env(&service.env, &repo);
        });
        // Hooks e statusline do Claude escrevem no mesmo `settings.json`: precisam rodar em série entre si.
        scope.spawn(|| {
            // Os do pós-aplicar da configuração compartilhada, menos a instalação da trava do tmux, que não é
            // da subida (a que já existe é consertada pelo próprio `reconcile`).
            let names: Vec<&str> = crate::config_sync::after::HOOKS
                .iter()
                .copied()
                .filter(|name| *name != "ensure_guard_hooks_installed")
                .collect();
            if let Err(errors) = hooks::sync_installers(service, &names) {
                tracing::warn!(code = "harness_startup_hooks_failed", ?errors, "hooks do Claude não conferidos na subida");
            }
            claude_statusline::reconcile(service);
        });
        // Cada conta Codex grava apenas o próprio `hooks.json`.
        scope.spawn(|| {
            run_bounded(&homes, MAX_CODEX_HOOK_WORKERS, |home| {
                if let Err(error) = codex_hooks::sync(home, &service.env.home, cfg!(windows)) {
                    tracing::warn!(code = "harness_startup_codex_hooks_failed", %error, "hooks do Codex não conferidos na subida");
                }
            });
        });
        // Hooks e regras do Antigravity são I/O puro; a sonda de versão do `statusLine` roda fora da barreira da subida.
        // O hook do Antigravity é o que liga o pane à conversa: sem ele a sessão com terminal não acha o transcript.
        if let Err(error) = agy_hooks::sync_hooks_only(&service.env.home) {
            tracing::warn!(code = "harness_startup_agy_hooks_failed", %error, "hooks do Antigravity não conferidos na subida");
        }
        persona::sync_agy(&service.env.home);
    });
}

/// Concilia o `statusLine` do Antigravity fora do caminho crítico da subida: envolve lançar `agy --version`.
pub fn sync_agy_statusline(env: &AccountEnvironment) {
    if let Err(error) = agy_hooks::sync_status_line(env) {
        let settings = hangar_antigravity::Account::default().settings_path(&env.home);
        tracing::warn!(
            code = "agy_statusline_not_written",
            file = %settings.display(),
            %error,
            "statusline do Antigravity não gravada; a cota da conta não atualiza",
        );
    }
}

/// A trava dos comandos em todos os agentes desta máquina; a subida só conserta a que já existe.
pub fn sync_guards(service: &AccountService) -> Result<(), Vec<String>> {
    let mut errors = hooks::sync_installers(service, &["ensure_guard_hooks_installed"]).map(hangar_core::orq_codec::codec::discard).err().unwrap_or_default();
    // `codex_homes` segue só com a conta padrão, e as sessões das outras ficariam sem a trava.
    if let Err(error) = service.snapshot(hangar_accounts_service::accounts::Provider::Codex) { errors.push(format!("Codex: {}", error.message)); }
    let mut check = |agent: &str, done: Result<Vec<String>, String>| if let Err(error) = done { errors.push(format!("{agent}: {error}")); };
    check("Kimi", kimi_hooks::sync(&service.env));
    check("Antigravity", agy_hooks::sync_hooks_only(&service.env.home));
    for home in codex_homes(service) { check("Codex", codex_hooks::sync_checked(&home, &service.env.home, cfg!(windows))); }
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

pub fn sync_hooks(service: &AccountService) -> Value {
    let mut result = hooks::sync(service);
    match kimi_hooks::sync(&service.env) {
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

/// A conta padrão e as adicionais com `hooks.json` próprio; catálogo ilegível deixa só a padrão.
fn codex_homes(service: &AccountService) -> Vec<std::path::PathBuf> {
    let mut homes = vec![service.env.codex_default.clone()];
    if let Ok(accounts) = service.snapshot(hangar_accounts_service::accounts::Provider::Codex) {
        // Antes do primeiro preparo, um hooks.json nosso viraria conflito com o herdado.
        homes.extend(accounts.into_iter().filter(|account| !account.is_default && AccountService::prepared(account)
            && !hangar_codex_account_sync::links::active(&account.home)).map(|account| account.home));
    }
    homes
}

pub mod health;

pub mod commands;
mod health_details;
mod opencode_data;
pub mod service;
mod repair;
pub mod installer;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    #[test]
    fn run_bounded_executes_in_parallel_without_exceeding_limit() {
        let items: Vec<usize> = (0..6).collect();
        let active = AtomicUsize::new(0);
        let max_active = AtomicUsize::new(0);
        let completed = AtomicUsize::new(0);
        let barrier = Barrier::new(2);
        let reached = AtomicUsize::new(0);

        run_bounded(&items, 2, |_| {
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            max_active.fetch_max(now, Ordering::SeqCst);
            // Os dois primeiros itens se encontram na barreira, provando execução paralela real.
            if reached.fetch_add(1, Ordering::SeqCst) < 2 {
                barrier.wait();
            }
            active.fetch_sub(1, Ordering::SeqCst);
            completed.fetch_add(1, Ordering::SeqCst);
        });

        assert_eq!(completed.load(Ordering::SeqCst), 6);
        assert_eq!(max_active.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn run_bounded_handles_empty_single_and_zero_limit() {
        let count = AtomicUsize::new(0);
        run_bounded::<usize, _>(&[], 4, |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(count.load(Ordering::SeqCst), 0);

        run_bounded(&[10], 4, |item| {
            count.fetch_add(*item, Ordering::SeqCst);
        });
        assert_eq!(count.load(Ordering::SeqCst), 10);

        run_bounded(&[1, 2, 3], 0, |item| {
            count.fetch_add(*item, Ordering::SeqCst);
        });
        assert_eq!(count.load(Ordering::SeqCst), 16);
    }

    #[cfg(unix)]
    #[test]
    fn sync_startup_updates_all_providers_without_running_agy_version_probe() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let version = home.join(".hangar/versions/1.0.0");
        std::fs::create_dir_all(version.join("skills/demo")).unwrap();
        std::fs::write(version.join("skills/demo/SKILL.md"), "demo").unwrap();
        std::os::unix::fs::symlink(&version, home.join(".hangar/current")).unwrap();
        let launcher = home.join(".hangar/bin/hangar-launcher");
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), &launcher).unwrap();

        // Claude com barra antiga do Hangar (ambos hooks e statusline escrevem no mesmo settings.json).
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/settings.json"),
            r#"{"statusLine":{"type":"command","command":"'/usr/bin/node' '/h/.hangar/current/scripts/omniroute-statusline.js'"}}"#,
        )
        .unwrap();
        // Conta fora da pasta principal, com a barra apontando para o script Node que saiu.
        let extra_claude = home.join(".claude-work");
        std::fs::create_dir_all(&extra_claude).unwrap();
        std::fs::copy(home.join(".claude/settings.json"), extra_claude.join("settings.json")).unwrap();
        std::fs::write(
            home.join(".claude/CLAUDE.md"),
            "<!-- claude-pocket:sessoes-irmas:start -->\nbloco\n<!-- claude-pocket:sessoes-irmas:end -->\n",
        )
        .unwrap();

        // Codex padrão + conta adicional preparada.
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        let extra_codex = home.join(".codex-extra");
        std::fs::create_dir_all(&extra_codex).unwrap();
        std::fs::write(extra_codex.join(".hangar-codex-conta"), r#"{"version":1,"id":"extra"}"#).unwrap();
        std::fs::write(extra_codex.join(hangar_accounts_service::accounts::preparation::PREPARED_MARKER), "{}").unwrap();
        std::fs::write(extra_codex.join("config.toml"), "").unwrap();

        // Kimi com hook aposentado + bloco legado de motor (ambos editam o mesmo config.toml).
        let kimi = home.join(".kimi-code");
        std::fs::create_dir_all(&kimi).unwrap();
        std::fs::write(
            kimi.join("config.toml"),
            "# >>> hangar: provedor astra (app/agentes_sync) — gerado, não editar à mão\n[providers.astra]\ntype = \"openai_legacy\"\n# <<< hangar: fim do provedor astra\n\n[[hooks]]\nevent = \"TurnStarted\"\ncommand = \"/old/hangar-server kimi-state-hook\"\n",
        )
        .unwrap();

        // Antigravity usado + executável falso de `agy` que falharia se sondado em `sync_startup`.
        std::fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
        let bin = home.join("fake-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let marker = home.join("agy-probed");
        hangar_core::terminal_process::write_test_executable(
            &bin.join("agy"),
            format!("#!/bin/sh\necho probed > \"{}\"\necho \"1.6.0\"\n", marker.display()),
        );

        let env = AccountEnvironment::from_pairs([
            ("HOME", home.to_string_lossy().into_owned()),
            ("PATH", bin.to_string_lossy().into_owned()),
            ("CP_CLAUDE_CONFIG_DIRS", format!("work:{}", extra_claude.display())),
        ]);
        let service = AccountService::new(env);
        sync_startup(&service);

        for account in [home.join(".claude"), extra_claude] {
            let claude: Value = serde_json::from_str(&std::fs::read_to_string(account.join("settings.json")).unwrap()).unwrap();
            assert!(claude["hooks"]["Stop"].is_array(), "hooks do Claude gravados: {}", account.display());
            assert!(
                claude["statusLine"]["command"].as_str().is_some_and(|c| c.contains("claude-statusline")),
                "statusline do Claude reconciliada sem conflito com hooks: {claude}",
            );
        }
        assert!(home.join(".codex/hooks.json").is_file(), "hooks da conta Codex padrão gravados");
        assert!(extra_codex.join("hooks.json").is_file(), "hooks da conta Codex adicional gravados");
        let kimi_cfg = std::fs::read_to_string(kimi.join("config.toml")).unwrap();
        assert!(!kimi_cfg.contains("TurnStarted"), "hook aposentado do Kimi removido: {kimi_cfg}");
        assert!(!kimi_cfg.contains("provedor astra"), "motor legado do Kimi purgado: {kimi_cfg}");
        assert!(kimi.join("AGENTS.md").is_symlink(), "persona do Kimi ligada");
        assert!(home.join(".gemini/config/hooks.json").is_file(), "hooks do Antigravity gravados");
        assert!(home.join(".gemini/config/AGENTS.md").is_symlink(), "persona do Antigravity ligada");
        assert!(home.join(".gemini/config/rules/hangar.md").is_file(), "regra do Antigravity gravada");
        assert!(!marker.exists(), "sync_startup não deve rodar a sonda externa agy --version");
    }
}
