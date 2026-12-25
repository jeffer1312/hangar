//! Testes de integração das contas: chave e travas, apelidos, leitores de cota e descoberta dos agentes.
mod accounts_lifecycle;
mod contract_quotas_other;
mod engine_aliases;
mod provider_discovery;

/// Endereço TCP que recusa conexão: a porta 1, que o kernel nunca sorteia num bind em `:0`. Conferida uma vez
/// por processo; se algo escutar nela, os testes que dependem da recusa param aqui, com o motivo.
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

/// Reexecuta este executável com `--exact` num processo isolado, para o teste que altera estado global (TZ).
/// Retorna `true` no processo pai após validar o filho e `false` no processo filho.
#[track_caller]
pub fn run_in_isolated_process(module: &str, test: &str, env_key: &str) -> bool {
    if std::env::var_os(env_key).is_some() {
        return false;
    }
    // O libtest mostra o caminho do módulo sem o prefixo do crate de teste.
    let name = module.split_once("::").map_or_else(|| test.to_owned(), |(_, path)| format!("{path}::{test}"));
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--test-threads=1", "--nocapture"])
        .env(env_key, "1")
        .output()
        .unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "teste isolado {test} falhou:\nstdout:\n{stdout}\nstderr:\n{stderr}");
    // Nome que não casa não acha teste nenhum, e o filho sai com sucesso sem ter testado nada.
    assert!(stdout.contains("running 1 test\n"), "o filho não rodou exatamente um teste:\n{stdout}");
    true
}
