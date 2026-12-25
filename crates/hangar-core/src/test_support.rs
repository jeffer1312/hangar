//! Ajudantes dos testes de integração, comuns aos crates do servidor.
use std::process::Command;

/// Endereço TCP que recusa conexão: a porta 1, que o kernel nunca sorteia num bind em `:0`. Conferida uma vez
/// por processo; se algo escutar nela, os testes que dependem da recusa param aqui, com o motivo. Soltar um
/// listener e usar a porta dele deixava outro teste ocupá-la, e um socket com `bind` e sem `listen` não
/// recusa no macOS (a conexão fica pendurada).
pub fn refused_address() -> std::net::SocketAddr {
    static CHECKED: std::sync::Once = std::sync::Once::new();
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
    CHECKED.call_once(|| {
        let refused = std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(5))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::ConnectionRefused);
        assert!(refused, "{address} não recusou conexão; estes testes precisam dela fechada");
    });
    address
}

/// Nome de um teste deste executável para o `--exact`: o caminho do módulo de `module_path!()` sem o
/// do crate, que o libtest não mostra.
pub fn exact_name(module: &str, test: &str) -> String {
    match module.split_once("::") {
        Some((_, path)) => format!("{path}::{test}"),
        None => test.to_string(),
    }
}

/// Saída de um teste que reexecuta este executável com `--exact`: exatamente um teste rodou. Nome que
/// não casa não acha teste nenhum, e o filho sai com sucesso sem ter testado nada.
#[track_caller]
pub fn assert_ran_one(stdout: &[u8]) {
    let stdout = String::from_utf8_lossy(stdout);
    assert!(stdout.contains("running 1 test\n"), "o filho não rodou exatamente um teste:\n{stdout}");
}

/// Reexecuta o próprio executável de integração com `--exact` num processo isolado para testes que alteram
/// estado global do processo (PATH, HOME, TZ, assinante global do tracing, gancho de pânico).
/// Retorna `true` no processo pai após validar o filho e `false` no processo filho.
#[track_caller]
pub fn run_in_isolated_process(module: &str, test: &str, env_key: &str) -> bool {
    if std::env::var_os(env_key).is_some() {
        return false;
    }
    run_exact(Command::new(std::env::current_exe().unwrap()).env(env_key, "1"), &exact_name(module, test));
    true
}

/// Roda só o teste `name` em `command`, este executável já com o ambiente do filho, e exige que ele passe.
#[track_caller]
pub fn run_exact(command: &mut Command, name: &str) {
    let output = command.args(["--exact", name, "--test-threads=1", "--nocapture"]).output().unwrap();
    assert!(
        output.status.success(),
        "teste isolado {name} falhou:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ran_one(&output.stdout);
}
