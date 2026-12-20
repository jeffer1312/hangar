//! Provas do que não passa pelo gerenciador de serviços: a linha de comando da conta e do serviço, a conta de
//! agente lida do disco e a parada ordenada do Windows.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::*;
#[cfg(unix)]
use crate::release::tests::exec_script;

fn ctx(home: &Path) -> Context {
    Context {
        paths: Paths::new(home),
        platform: Platform { os: "linux", arch: "x86_64" },
        // Nenhuma prova destas vai à rede: a porta 9 recusa.
        github: Github { api: "http://127.0.0.1:9".into(), download: "http://127.0.0.1:9".into() },
        binary: release::BINARY,
        prerelease: false,
    }
}

fn agent_file(data: &Path, name: &str, body: &str) {
    let dir = data.join("contas").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("conta.toml"), body).unwrap();
}

/// A conta nasce de agente, sem o zap mexer no systemd e com os dados na pasta do Hangar.
#[cfg(unix)]
#[tokio::test]
async fn the_agent_account_is_created_without_a_service_in_the_hangar_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (program, seen, data) = (dir.path().join("zap"), dir.path().join("seen"), dir.path().join("dados zap"));
    exec_script(&program, &format!("#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> '{}'; done\n", seen.display()));
    run_account_command(&program, &account_args("hangar", "+55 11 99999-0002", &data)).await.unwrap();
    let args: Vec<String> = std::fs::read_to_string(&seen).unwrap().lines().map(str::to_owned).collect();
    assert_eq!(args, ["contas", "adicionar", "hangar", "--agente", "--dono", "+55 11 99999-0002", "--sem-servico", "--data",
        &data.display().to_string()]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_zap_refusal_comes_back_with_its_message() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("zap");
    exec_script(&program, "#!/bin/sh\necho 'dono inválido: 123' >&2; exit 1\n");
    let refused = run_account_command(&program, &account_args("hangar", "123", dir.path())).await.unwrap_err();
    assert_eq!((refused.code, refused.detail.as_str()), ("zap_account_refused", "dono inválido: 123"));
}

/// Com uma conta de agente na pasta, criar outra é recusado antes de rodar o zap.
#[cfg(unix)]
#[tokio::test]
async fn a_second_agent_account_is_refused_before_running_the_zap() {
    let home = tempfile::tempdir().unwrap();
    let ctx = ctx(home.path());
    let program = ctx.paths.service.join("bin/0.3.1/zap");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    let ran = home.path().join("rodou");
    exec_script(&program, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    record::write(&ctx.paths.record(), "v0.3.1", &program).unwrap();
    agent_file(&ctx.paths.data, "outra", "tipo = \"agente\"\ndono = \"5511999990002@s.whatsapp.net\"\n");
    let refused = create_account(&ctx, "5511999990002", &|_| {}).await.unwrap_err();
    assert_eq!(refused.code, "zap_account_exists");
    assert!(!ran.exists(), "o zap não rodou");
}

#[tokio::test]
async fn without_an_install_there_is_no_account_to_create() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(create_account(&ctx(home.path()), "5511999990002", &|_| {}).await.unwrap_err().code, "zap_not_installed");
}

/// Fora de Linux e Windows x86_64 a instalação para antes do GitHub.
#[tokio::test]
async fn an_unsupported_platform_does_not_download() {
    let home = tempfile::tempdir().unwrap();
    let mut ctx = ctx(home.path());
    for platform in [Platform { os: "macos", arch: "aarch64" }, Platform { os: "linux", arch: "aarch64" }] {
        ctx.platform = platform;
        assert_eq!(install(&ctx, &|_| {}).await.unwrap_err().code, "zap_unsupported", "{platform:?}");
    }
    assert!(!ctx.paths.service.exists(), "nada baixado nem gravado");
}

/// O serviço roda o `zap serve` da conta de agente com os dados do Hangar.
#[test]
fn the_service_serves_the_agent_account_with_the_hangar_data() {
    let home = Path::new("/casa");
    let unit = service::systemd_unit(&ctx(home).service(Path::new("/casa/.hangar/zap-service/bin/0.3.1/zap"), "hangar"));
    assert!(unit.contains("ExecStart=\"/casa/.hangar/zap-service/bin/0.3.1/zap\" serve --conta hangar --data \"/casa/.hangar/zap\"\n"), "{unit}");
    assert_eq!(SERVICE.unit, "hangar-zap.service");
}

#[test]
fn the_agent_account_is_the_first_one_marked_as_agent() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    assert_eq!(local_agent(data), None, "sem pasta de contas");
    agent_file(data, "comum", "");
    agent_file(data, "zeta", "tipo = \"agente\"\n");
    agent_file(data, "Errada", "tipo = \"agente\"\n");
    assert_eq!(local_agent(data).map(|a| a.name).as_deref(), Some("zeta"));
    agent_file(data, "hangar", "tipo = \"agente\"\ndono = \"5511999990002@s.whatsapp.net\"\n");
    let account = local_agent(data).unwrap();
    assert_eq!(account.name, "hangar", "ordem alfabética");
    assert_eq!(account.endpoint, Endpoint::for_account(data, "hangar"));
}

/// No Windows o `zap.parar` vem antes de o gerenciador matar o processo, e a parada espera ele sair.
#[tokio::test]
async fn on_windows_the_stop_file_comes_before_the_kill() {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join("contas/hangar");
    std::fs::create_dir_all(&account).unwrap();
    let request = account.join(STOP_FILE);
    // O processo de mentira sai quando acha o pedido, como o `zap serve`.
    let alive = || !request.exists();
    let killed_after_request = Arc::new(AtomicBool::new(false));
    let seen = killed_after_request.clone();
    let probe = request.clone();
    stop_then(&account, alive, Duration::from_secs(20), || async move {
        seen.store(probe.exists(), Ordering::SeqCst);
        Ok(())
    }).await.unwrap();
    assert!(killed_after_request.load(Ordering::SeqCst), "matou sem pedir o encerramento ordenado");
}

/// O processo que não sai no prazo ainda é morto; sem processo, nada se pede.
#[tokio::test]
async fn a_process_that_ignores_the_request_is_still_killed() {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join("contas/hangar");
    std::fs::create_dir_all(&account).unwrap();
    let killed = Arc::new(AtomicBool::new(false));
    let k = killed.clone();
    stop_then(&account, || true, Duration::ZERO, || async move { k.store(true, Ordering::SeqCst); Ok(()) }).await.unwrap();
    assert!(killed.load(Ordering::SeqCst));
    let quiet = dir.path().join("contas/parada");
    std::fs::create_dir_all(&quiet).unwrap();
    stop_then(&quiet, || false, Duration::ZERO, || async { Ok(()) }).await.unwrap();
    assert!(!quiet.join(STOP_FILE).exists(), "sem processo vivo não há o que pedir");
}

/// No Linux a parada é do `systemctl` (SIGTERM): nenhum arquivo é gravado.
#[tokio::test]
async fn on_linux_no_stop_file_is_written() {
    let home = tempfile::tempdir().unwrap();
    let ctx = ctx(home.path());
    let account = ctx.paths.data.join("contas/hangar");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::write(account.join(PID_FILE), std::process::id().to_string()).unwrap();
    orderly_stop(&ctx, "hangar").await.unwrap();
    assert!(!account.join(STOP_FILE).exists());
}
