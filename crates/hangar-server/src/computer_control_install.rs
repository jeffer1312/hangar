//! O hcu (`hangar-computer-control-setup`) sem pedido: instala na subida se faltar e, de hora em hora,
//! instala de novo se falhou ou atualiza sob os portões do Hangar. Relógio próprio: o `tick_inner` da
//! atualização do Hangar sai cedo quando ele está em dia. Toda passada termina no registro do MCP.
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use hangar_computer_control_setup as setup;
use hangar_core::config_lock::{WAIT, contended};
use serde_json::json;

use crate::config_sync::jev_startup::NOT_MIGRATED;
use crate::config_sync::runtime::RuntimeConfig;
use crate::routes::AppState;
use crate::update::auto_gate::{Gate, clock, guarded, policy};
use crate::update::periodic::INTERVAL;

const GATE: Gate = Gate {
    event: "computer_control.atualizar",
    config_failed: "computer_control_config_failed",
    panicked: "computer_control_task_panicked",
    what: "computer control",
};

/// Esperas da subida quando um `.claude.json` está travado: as sessões restauradas o seguram em
/// seguida, e sem isto a próxima tentativa seria a do relógio, 1 h depois.
const BUSY_RETRY: [Duration; 7] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// Só a subida liga; nunca segura a subida. Falha já foi ao diário pelo crate.
pub(crate) fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let diary = crate::diag::diary_dir_in(&state.accounts.env);
        guarded(diary.clone(), &GATE, "computer_control.subida", pass(state.clone(), true)).await;
        clock(diary, &GATE, "computer_control.passada", INTERVAL, || pass(state.clone(), false)).await;
    });
}

/// A subida migra o Jev e só instala; o relógio também atualiza. O cliente http é refeito a cada
/// passada: uma falha dele não deixa o relógio sem instalar até o próximo reinício.
async fn pass(state: Arc<AppState>, startup: bool) {
    let diary = crate::diag::diary_dir_in(&state.accounts.env);
    if startup {
        // Tarefa à parte: a trava ocupada que a faz esperar não atrasa a instalação nem o registro, que
        // espera por ela só quando acha a chave antiga ainda por migrar.
        let migration = state.clone();
        let work = async move { while_busy(|last| migrate_jev(migration.clone(), last), tokio::time::sleep).await };
        tokio::spawn(guarded(diary.clone(), &GATE, "computer_control.migracao_jev", work));
    }
    let paths = setup::Paths::new(state.accounts.env.home.clone(), Vec::new());
    let outcome = match crate::http_client().build() {
        Ok(http) => {
            let github = setup::Github::default();
            match setup::install_if_missing(&paths, &http, &github, diary.as_deref()).await {
                Ok(setup::Swapped::No) if !startup => {
                    setup::update_tick(&paths, &http, &github, &policy(&state, &GATE, diary.as_deref()), diary.as_deref()).await
                }
                other => other,
            }
        }
        // Sem cliente http não instala nem atualiza, mas o registro segue.
        Err(error) => {
            setup::client_failed(&paths, &error.to_string(), diary.as_deref());
            Ok(setup::Swapped::No)
        }
    };
    swapped(&state, outcome, startup).await;
}

/// Repete `attempt` enquanto ele diz que parou na trava de outro processo, com as esperas de
/// `BUSY_RETRY`; só a última tentativa recebe `true` e leva essa falha ao diário.
async fn while_busy<A, F, S, W>(mut attempt: A, mut sleep: S)
where
    A: FnMut(bool) -> F,
    F: Future<Output = bool>,
    S: FnMut(Duration) -> W,
    W: Future<Output = ()>,
{
    for delay in BUSY_RETRY {
        if !attempt(false).await {
            return;
        }
        sleep(delay).await;
    }
    attempt(true).await;
}

/// Uma tentativa da migração do Jev; diz se parou na trava.
async fn migrate_jev(state: Arc<AppState>, last: bool) -> bool {
    let diary = crate::diag::diary_dir_in(&state.accounts.env);
    let migrated = tokio::task::spawn_blocking(move || match RuntimeConfig::from_state(&state) {
        Ok(runtime) => runtime.startup_jev_migration(last),
        Err(error) => {
            crate::config_sync::jev_startup::report(
                &state.accounts.env,
                "configuracao",
                hangar_core::warn_cause::WarnCause::new("config_unreadable"),
                &error,
            );
            false
        }
    })
    .await;
    migrated.unwrap_or_else(|error| {
        crate::update::auto_gate::panicked(diary.as_deref(), &GATE, "computer_control.migracao_jev", &error);
        false
    })
}

/// Toda passada da subida e do relógio passa aqui, com binário novo ou não: o registro roda em todas
/// (o servidor pode subir antes do login gráfico) e refaz a entrada depois de cada troca. Na subida ele
/// tenta de novo enquanto um `.claude.json` está travado.
async fn swapped(state: &Arc<AppState>, outcome: Result<setup::Swapped, setup::Error>, startup: bool) {
    if let Ok(setup::Swapped::Yes { tag }) = outcome {
        tracing::info!(tag = %tag, "Computer Use: binário do pacote em {tag}");
    }
    if startup {
        while_busy(|last| register_task(state.clone(), last, WAIT), tokio::time::sleep).await;
    } else {
        register_task(state.clone(), true, WAIT).await;
    }
}

/// Uma tentativa do registro fora das threads do runtime, esperando cada trava até `lock_wait`; diz se
/// parou na trava ou na migração do Jev ainda em curso.
async fn register_task(state: Arc<AppState>, last: bool, lock_wait: Duration) -> bool {
    let diary = crate::diag::diary_dir_in(&state.accounts.env);
    tokio::task::spawn_blocking(move || register(&state, last, lock_wait)).await.unwrap_or_else(|error| {
        crate::update::auto_gate::panicked(diary.as_deref(), &GATE, "computer_control.registrar", &error);
        false
    })
}

/// O registro sozinho com as contas do catálogo. Falha vai ao diário, nunca à tela.
fn register(state: &AppState, last: bool, lock_wait: Duration) -> bool {
    match crate::computer_control::paths(state) {
        Ok(paths) => register_with(state, &setup::Paths { lock_wait, ..paths }, last),
        Err(error) => {
            let cause = error.warn_cause();
            tracing::warn!(
                code = "computer_control_register_failed",
                cause = &cause as &dyn std::error::Error,
                msg = %error.msg,
                "Computer Use: sem a lista de contas"
            );
            let line = json!({"evento": "computer_control.registrar", "nivel": "erro",
                "codigo": "computer_control_register_failed", "erro": error.code, "causa": cause.as_str(), "detalhe": error.msg});
            crate::diag::record_blocking(crate::diag::diary_dir_in(&state.accounts.env).as_deref(), &[line], "computer control");
            false
        }
    }
}

/// Com os caminhos já resolvidos (a rota de alvos os tem); a falha vai ao diário.
pub(crate) fn register_in(state: &AppState, paths: &setup::Paths) {
    register_with(state, paths, true);
}

/// Fora da última tentativa (`last`), a falha na trava de outro processo ou pela migração do Jev ainda em
/// curso não vai ao diário e volta `true`.
fn register_with(state: &AppState, paths: &setup::Paths, last: bool) -> bool {
    let diary = crate::diag::diary_dir_in(&state.accounts.env);
    // O env do Jev relido sob a trava, como no PUT; só é pedido quando alguma entrada vai ser reescrita.
    let jev = || -> Result<_, setup::Error> {
        let runtime = RuntimeConfig::from_state(state)
            .map_err(|e| setup::Error::io_caused(hangar_core::warn_cause::WarnCause::new("config_unreadable"), e))?;
        runtime
            .keep_keys_before_register()
            .map_err(|e| setup::Error::io_caused(e.cause, e.message))?;
        Ok(runtime.jev_env())
    };
    match setup::try_register(paths, setup::hyprland_found, jev) {
        Ok(setup::Registered::Written) => {
            tracing::info!("Computer Use: MCP registrado");
            false
        }
        Ok(_) => false,
        Err(error) if !last && (contended(&error.msg) || error.msg == NOT_MIGRATED) => true,
        Err(error) => {
            setup::register_failed(&error, diary.as_deref());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use hangar_core::config_lock::{ConfigLock, lock_config};
    use serde_json::Value;

    use super::*;
    use crate::accounts::{AccountService, environment::AccountEnvironment};
    use crate::{auth::TrustedHosts, config::Config};

    fn state(home: &std::path::Path) -> Arc<AppState> {
        // Sem isto a configuração vem do `backend/.env` do checkout acima do binário de teste.
        std::fs::create_dir_all(home.join(".hangar/current")).unwrap();
        let address = "127.0.0.1:0".parse().unwrap();
        let mut state = AppState::new(Config { listen: address, internal_secret: "s".into(),
            auth_token: "owner".into(), log_path: None, trusted: TrustedHosts::parse("127.0.0.1") });
        state.accounts = AccountService::new(AccountEnvironment::from_map(BTreeMap::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
        ])));
        Arc::new(state)
    }

    /// R3 → R4: o binário trocado passa pelo registro, que liga o MCP com o alvo cadastrado.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "o Computer Use não existe no macOS")]
    async fn a_swapped_binary_registers_the_mcp() {
        let home = tempfile::tempdir().unwrap();
        let paths = setup::Paths::new(home.path().to_owned(), Vec::new());
        std::fs::create_dir_all(paths.targets_dir()).unwrap();
        std::fs::write(paths.binary(), b"\x7fELF").unwrap();
        std::fs::write(paths.install_json(), br#"{"tag": "v2.0.0"}"#).unwrap();
        let target = paths.targets_dir().join("vm-agent.json");
        std::fs::write(&target, br#"{"transport": "ssh", "host": "vm"}"#).unwrap();
        swapped(&state(home.path()), Ok(setup::Swapped::Yes { tag: "v2.0.0".into() }), false).await;
        let data: Value = serde_json::from_str(&std::fs::read_to_string(paths.main_file()).unwrap()).unwrap();
        let entry = &data["mcpServers"][setup::NAME];
        assert_eq!(entry["command"], json!(paths.binary().to_string_lossy()));
        assert_eq!(entry["env"]["HCC_AGENT_CONFIG"], json!(target.to_string_lossy()));
    }

    /// Pacote instalado com um alvo cadastrado: o registro grava a entrada no `~/.claude.json`.
    fn installed(home: &std::path::Path) -> setup::Paths {
        let paths = setup::Paths::new(home.to_owned(), Vec::new());
        std::fs::create_dir_all(paths.targets_dir()).unwrap();
        std::fs::write(paths.binary(), b"\x7fELF").unwrap();
        std::fs::write(paths.install_json(), br#"{"tag": "v2.0.0"}"#).unwrap();
        std::fs::write(paths.targets_dir().join("vm-agent.json"), br#"{"transport": "ssh", "host": "vm"}"#).unwrap();
        std::fs::write(paths.main_file(), b"{}").unwrap();
        paths
    }

    /// Relógio falso: anota cada espera e roda `meanwhile`, o que acontece no mundo durante ela.
    fn fake_sleep(slept: Arc<Mutex<Vec<Duration>>>, mut meanwhile: impl FnMut()) -> impl FnMut(Duration) -> std::future::Ready<()> {
        move |delay| {
            slept.lock().unwrap().push(delay);
            meanwhile();
            std::future::ready(())
        }
    }

    /// Outra sessão que segura a trava e a solta na primeira espera.
    fn released(lock: ConfigLock) -> impl FnMut() {
        let mut lock = Some(lock);
        move || drop(lock.take())
    }

    fn diary_count(state: &AppState, code: &str) -> usize {
        let Some(dir) = crate::diag::diary_dir_in(&state.accounts.env) else { return 0 };
        let Ok(files) = std::fs::read_dir(dir) else { return 0 };
        files.map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap().matches(code).count()).sum()
    }

    fn entry(paths: &setup::Paths) -> Option<Value> {
        let data: Value = serde_json::from_str(&std::fs::read_to_string(paths.main_file()).unwrap()).unwrap();
        data["mcpServers"].get(setup::NAME).cloned()
    }

    /// Subida com o `.claude.json` travado por uma sessão: o registro tenta de novo em 2 s, não 1 h
    /// depois, e a tentativa que parou na trava não vai ao diário.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "o Computer Use não existe no macOS")]
    async fn a_busy_claude_json_at_startup_registers_after_a_short_wait() {
        let home = tempfile::tempdir().unwrap();
        let paths = installed(home.path());
        let state = state(home.path());
        let slept = Arc::new(Mutex::new(Vec::new()));
        let lock = lock_config(&paths.main_file()).unwrap();
        let sleep = fake_sleep(slept.clone(), released(lock));
        while_busy(|last| register_task(state.clone(), last, Duration::ZERO), sleep).await;
        assert_eq!(*slept.lock().unwrap(), [Duration::from_secs(2)]);
        assert_eq!(entry(&paths).unwrap()["command"], json!(paths.binary().to_string_lossy()));
        assert_eq!(diary_count(&state, "computer_control_register_failed"), 0);
    }

    /// A trava que nunca sai: as esperas sobem até 5 min, e só a última tentativa vai ao diário.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "o Computer Use não existe no macOS")]
    async fn a_claude_json_that_stays_busy_gives_up_with_one_diary_line() {
        let home = tempfile::tempdir().unwrap();
        let paths = installed(home.path());
        let state = state(home.path());
        let slept = Arc::new(Mutex::new(Vec::new()));
        let lock = lock_config(&paths.main_file()).unwrap();
        while_busy(|last| register_task(state.clone(), last, Duration::ZERO), fake_sleep(slept.clone(), || ())).await;
        drop(lock);
        let seconds: Vec<u64> = slept.lock().unwrap().iter().map(Duration::as_secs).collect();
        assert_eq!(seconds, [2, 5, 10, 30, 60, 120, 300]);
        assert_eq!(entry(&paths), None);
        assert_eq!(diary_count(&state, "computer_control_register_failed"), 1);
    }

    /// A migração do Jev da subida com o `.claude.json` travado também tenta de novo em 2 s, sem diário.
    #[tokio::test]
    async fn a_busy_claude_json_at_startup_migrates_the_jev_after_a_short_wait() {
        let home = tempfile::tempdir().unwrap();
        let paths = installed(home.path());
        let state = state(home.path());
        let slept = Arc::new(Mutex::new(Vec::new()));
        let lock = lock_config(&paths.main_file()).unwrap();
        while_busy(|last| migrate_jev(state.clone(), last), fake_sleep(slept.clone(), released(lock))).await;
        assert_eq!(*slept.lock().unwrap(), [Duration::from_secs(2)]);
        assert_eq!(diary_count(&state, crate::config_sync::jev_startup::FAILURE), 0);
    }

    /// O auxiliar antigo preso na trava segura também a etapa da chave: o repasse dela reescreveria o
    /// `LLM_*` que a nova tentativa do auxiliar ainda vai ler.
    #[test]
    fn a_busy_aux_step_holds_the_key_step_until_the_retry() {
        let home = tempfile::tempdir().unwrap();
        let paths = installed(home.path());
        let old = json!({"mcpServers": {(setup::NAME): {"command": "uvx", "args": [], "env": {
            "TYPESAFE_API_KEY": "chave-antiga", "LLM_PROXY_URL": "http://127.0.0.1:9/v1", "LLM_MODEL": "modelo-antigo"}}}});
        std::fs::write(paths.main_file(), old.to_string()).unwrap();
        let state = state(home.path());
        let marker = home.path().join(".hangar/jev-migrated");
        let lock = lock_config(&paths.main_file()).unwrap();
        assert!(RuntimeConfig::from_state(&state).unwrap().startup_jev_migration(false), "o auxiliar parou na trava");
        assert!(!marker.exists(), "a etapa da chave não rodou antes do auxiliar");
        drop(lock);
        assert!(!RuntimeConfig::from_state(&state).unwrap().startup_jev_migration(true));
        assert!(marker.exists());
        assert_eq!(diary_count(&state, crate::config_sync::jev_startup::FAILURE), 0);
    }

    /// O registro corre sem esperar a migração do Jev: achando a chave antiga ainda no MCP, tenta de novo
    /// depois que ela termina, sem ir ao diário, e a entrada sai com a chave já migrada.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "o Computer Use não existe no macOS")]
    async fn the_startup_register_waits_for_the_jev_key_still_migrating() {
        let home = tempfile::tempdir().unwrap();
        let paths = installed(home.path());
        let old = json!({"mcpServers": {(setup::NAME): {"command": "uvx", "args": [],
            "env": {"TYPESAFE_API_KEY": "chave-antiga"}}}});
        std::fs::write(paths.main_file(), old.to_string()).unwrap();
        let state = state(home.path());
        let slept = Arc::new(Mutex::new(Vec::new()));
        let mut migration = Some(state.clone());
        let migrate = move || {
            if let Some(state) = migration.take() {
                RuntimeConfig::from_state(&state).unwrap().startup_jev_migration(true);
            }
        };
        while_busy(|last| register_task(state.clone(), last, Duration::ZERO), fake_sleep(slept.clone(), migrate)).await;
        assert_eq!(*slept.lock().unwrap(), [Duration::from_secs(2)]);
        let entry = entry(&paths).unwrap();
        assert_eq!(entry["command"], json!(paths.binary().to_string_lossy()));
        assert_eq!(entry["env"]["TYPESAFE_API_KEY"], json!("chave-antiga"));
        assert_eq!(diary_count(&state, "computer_control_register_failed"), 0);
    }

    /// Sem binário a passada não grava nada.
    #[tokio::test]
    async fn without_the_binary_the_pass_writes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let paths = setup::Paths::new(home.path().to_owned(), Vec::new());
        std::fs::create_dir_all(paths.targets_dir()).unwrap();
        std::fs::write(paths.targets_dir().join("vm-agent.json"), b"{}").unwrap();
        swapped(&state(home.path()), Ok(setup::Swapped::No), false).await;
        assert!(!paths.main_file().exists());
    }
}
