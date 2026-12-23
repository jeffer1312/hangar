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
        glibc: Some("2.39".into()),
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
// A unidade do systemd é só do Linux; no Windows o caminho de dados sairia com `\`.
#[cfg(unix)]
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


/// `install.json` apontando para o programa da `v0.3.1`, e a `v0.3.2` já na pasta (o GitHub de mentira não serve
/// download): a troca não passa pela rede.
#[cfg(unix)]
fn installed_with_next(ctx: &Context) {
    for version in ["0.3.1", "0.3.2"] {
        let program = ctx.paths.service.join(format!("bin/{version}/zap"));
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        exec_script(&program, &format!("#!/bin/sh\n[ \"$1\" = --version ] && echo 'zap {version} (api 2)'\n"));
    }
    record::write(&ctx.paths.record(), "v0.3.1", &ctx.paths.service.join("bin/0.3.1/zap")).unwrap();
}

/// A falha antes de o serviço passar para a nova (aqui o download, com o GitHub fora) não prende a tag: a passada
/// seguinte do relógio tenta de novo, em vez de pular a versão para sempre.
#[tokio::test]
async fn a_failure_before_switching_does_not_hold_the_tag() {
    let home = tempfile::tempdir().unwrap();
    let ctx = ctx(home.path());
    let program = ctx.paths.service.join("bin/0.3.1/zap");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, b"x").unwrap();
    record::write(&ctx.paths.record(), "v0.3.1", &program).unwrap();
    let latest = Release { tag: "v0.3.2".into() };
    for pass in 1..=2 {
        let got = update_to(&ctx, Mode::Auto, &latest, &|| false, &|_| {}).await;
        assert!(got.is_err(), "passada {pass}: {got:?}");
        assert_eq!(read_update_check(&ctx.paths).map(|c| c.failed), Some(None), "passada {pass}");
    }
}

/// Só a falha com o serviço já passando para a nova prende a tag; o adiamento e a falha de antes guardam o que a
/// mesma tag tinha, e outra tag ou uma troca que deu certo limpam.
#[test]
fn only_a_failure_while_switching_holds_the_tag() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::new(home.path());
    let failed = || read_update_check(&paths).and_then(|c| c.failed);
    let failure = || Err(Failure::new("zap_update_rolled_back", "a nova não subiu"));
    record_check(&paths, "v0.3.2", false, &failure());
    assert_eq!(failed(), None, "antes da troca");
    record_check(&paths, "v0.3.2", true, &failure());
    assert_eq!(failed().as_deref(), Some("v0.3.2"), "durante a troca");
    record_check(&paths, "v0.3.2", false, &failure());
    record_check(&paths, "v0.3.2", false, &Ok(Outcome::Skipped));
    assert_eq!(failed().as_deref(), Some("v0.3.2"), "a passada seguinte não esquece a falha da troca");
    record_check(&paths, "v0.3.3", false, &failure());
    assert_eq!(failed(), None, "outra tag");
    record_check(&paths, "v0.3.3", true, &failure());
    record_check(&paths, "v0.3.3", true, &Ok(Outcome::Updated));
    assert_eq!(failed(), None, "a troca que deu certo");
}

/// No relógio, o zap em uso (pedido do Assistente, ligação) adia a troca sem prender a tag; o botão do dono troca.
#[cfg(unix)]
#[tokio::test]
async fn the_clock_waits_while_the_zap_is_in_use() {
    let home = tempfile::tempdir().unwrap();
    let ctx = ctx(home.path());
    installed_with_next(&ctx);
    let latest = Release { tag: "v0.3.2".into() };
    assert_eq!(update_to(&ctx, Mode::Auto, &latest, &|| true, &|_| {}).await, Ok(Outcome::Skipped));
    assert_eq!(current(&ctx.paths).map(|i| i.tag).as_deref(), Some("v0.3.1"));
    assert!(ctx.paths.service.join("bin/0.3.2/zap").exists(), "o programa que já estava na pasta fica");
    assert_eq!(read_update_check(&ctx.paths).map(|c| c.failed), Some(None));
    assert_eq!(update_to(&ctx, Mode::Manual, &latest, &|| true, &|_| {}).await, Ok(Outcome::Updated));
    assert_eq!(current(&ctx.paths).map(|i| i.tag).as_deref(), Some("v0.3.2"));
}

/// O pareamento em curso é o do celular que ainda não confirmou: o QR ou o código na tela.
#[cfg(unix)]
#[tokio::test]
async fn pairing_is_the_one_the_phone_has_not_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    agent_file(data, "hangar", "tipo = \"agente\"\n");
    let account = local_agent(data).unwrap();
    let state = Arc::new(std::sync::Mutex::new(serde_json::Value::Null));
    let listener = tokio::net::UnixListener::bind(data.join("contas/hangar/zap.sock")).unwrap();
    let served = state.clone();
    let app = axum::Router::new().route("/api/estado", axum::routing::get(move || {
        let body = served.lock().unwrap().clone();
        async move { ([("content-type", "application/json")], body.to_string()) }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let pairing = |confirmed: bool| json!({"conectado": false, "eu": "", "pareamento": {"qr": "2@abc", "qrVencido": false,
        "codigo": null, "confirmado": confirmed, "desconectada": false, "erro": ""}});
    for (body, expected) in [(pairing(false), true), (pairing(true), false), (json!({"conectado": true, "eu": "5511999990001@s.whatsapp.net"}), false)] {
        *state.lock().unwrap() = body.clone();
        assert_eq!(pairing_now(Some(&account)).await, expected, "{body}");
    }
    server.abort();
    let _ = server.await;
    assert!(!pairing_now(Some(&account)).await, "zap fora do ar não segura a troca");
}

/// Pausado, o zap fica parado com a sessão: o relógio nem procura a versão nova, e o botão do dono pede religar antes.
#[tokio::test]
async fn a_paused_zap_is_not_updated_by_the_clock() {
    let home = tempfile::tempdir().unwrap();
    let ctx = ctx(home.path());
    let program = ctx.paths.service.join("bin/0.3.1/zap");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, b"x").unwrap();
    record::write(&ctx.paths.record(), "v0.3.1", &program).unwrap();
    assert_eq!(pause(&ctx).await.unwrap_err().code, "zap_no_account");
    agent_file(&ctx.paths.data, "hangar", "tipo = \"agente\"\n");
    pause(&ctx).await.unwrap();
    assert!(paused(&ctx.paths));
    let latest = Release { tag: "v0.3.2".into() };
    assert_eq!(update_to(&ctx, Mode::Auto, &latest, &|| false, &|_| {}).await, Ok(Outcome::Skipped));
    assert_eq!(update_to(&ctx, Mode::Manual, &latest, &|| false, &|_| {}).await.unwrap_err().code, "zap_paused");
    assert_eq!(read_update_check(&ctx.paths), None, "sem procura nem download");
}
