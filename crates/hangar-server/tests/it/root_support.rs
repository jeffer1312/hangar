//! Helpers comuns na raiz dos executáveis de integração (`it`, `it_surface`, `it_domain`).
#![allow(dead_code, unused_imports)]

pub use hangar_core::test_support::{assert_ran_one, exact_name, refused_address, run_exact, run_in_isolated_process};

/// Pedido de uma rota do app num servidor falso. Qualquer processo da máquina pode sondar uma porta de
/// loopback nova (um detector de servidor local manda `HEAD /`): o falso não conta o que não é rota.
pub fn app_route(path: &str) -> bool { path.starts_with("/api/") || path.starts_with("/internal/") }

/// O `hangar-cano` do mesmo target e perfil do servidor, fixado sem mexer no ambiente do processo.
pub fn use_cano_bin() {
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_hangar-server"))
        .with_file_name(format!("hangar-cano{}", std::env::consts::EXE_SUFFIX));
    assert!(bin.is_file(), "compile `hangar-cano` no mesmo target e perfil: {}", bin.display());
    if let Err(other) = hangar_server::runtime::process::use_cano_binary(bin) {
        panic!("o cano já tinha sido resolvido para {}", other.display());
    }
    // Um `systemd-run` falso, que só executa o resto: nenhum escopo no systemd da máquina, e o relançamento,
    // que recusa subir sem escopo, passa igual com ou sem o barramento do usuário (o `verificar-local` não tem).
    #[cfg(unix)] {
        static FAKE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let fake = FAKE.get_or_init(|| {
            let exe = std::env::current_exe().expect("executável de testes");
            let fake = exe.with_file_name("fake-systemd-run");
            write_executable(&fake, "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done; shift\nexec \"$@\"\n");
            fake
        });
        let prefix = std::iter::once(fake.clone().into_os_string()).chain(["--user", "--scope", "--collect", "-q", "--"].map(Into::into)).collect();
        // Já sondado por quem subiu antes sem este passo: só fica gravado o escopo provado, que também serve.
        let _ = hangar_server::runtime::process::use_scope_prefix(prefix);
    }
}

/// No filho de um `fork` feito por teste: fecha o que herdou do processo de testes, menos `keep` e a
/// entrada e saída padrão. Os testes rodam juntos, e o filho seguraria o pipe ou socket que outro teste
/// já fechou. Depois do fork só cabem chamadas seguras: ordena na pilha e usa `close_range`.
#[cfg(target_os = "linux")]
pub unsafe fn close_inherited_fds<const N: usize>(mut keep: [libc::c_int; N]) {
    let close = |first: u32, last: u32| unsafe { libc::syscall(libc::SYS_close_range, first, last, 0) };
    keep.sort_unstable();
    let mut first = 3u32;
    for fd in keep {
        let Ok(fd) = u32::try_from(fd) else { continue };
        if fd < first { continue; }
        if fd > first { close(first, fd - 1); }
        first = fd + 1;
    }
    close(first, u32::MAX);
}

/// O processo `pid` acabou (sumiu ou virou zumbi). `ps` e não `/proc`: o macOS não tem `/proc`, e ali
/// todo pid parecia morto.
#[cfg(unix)]
pub fn gone(pid: &str) -> bool {
    let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    stat.trim().is_empty() || stat.trim_start().starts_with('Z')
}

/// A porta fechou: conexão recusada dentro do prazo. Um filho de outro teste, entre o fork e o exec, pode
/// carregar por instantes a cópia do socket que o servidor acabou de fechar.
/// Espera pela condição; se a porta nunca fechar, o teste trava e o prazo do executor de testes aponta.
pub async fn assert_closed(address: std::net::SocketAddr, what: &str) {
    while tokio::net::TcpStream::connect(address).await.is_ok() {
        tracing::debug!("{what} ainda aceita conexão em {address}");
        tokio::task::yield_now().await;
    }
}

/// O lease, esperando a cópia que um filho de outro teste carrega entre o fork e o exec: a trava do
/// flock é da descrição aberta, e o exec a solta em instantes. Dono de verdade segura além do prazo.
pub fn lease_when_free(path: &std::path::Path) -> std::sync::Arc<hangar_server::runtime::queue::Lease> {
    loop {
        match hangar_server::runtime::queue::acquire_lease(path) {
            Ok(lease) => return lease,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::yield_now(),
            Err(error) => panic!("lease ocupado: {error}"),
        }
    }
}

/// Grava um executável sem abrir o arquivo para escrita neste processo: quem grava é um `install` à
/// parte. Gravado aqui, um filho de outro teste nascido nesse instante herdaria o descritor de escrita, e
/// rodar o arquivo daria "Text file busy" (ETXTBSY).
#[cfg(unix)]
pub fn write_executable(path: &std::path::Path, content: impl AsRef<[u8]>) {
    let source = path.with_extension("conteudo");
    std::fs::write(&source, content).unwrap();
    // Teste que roda sem programas no `PATH` também grava executável.
    let programs = format!("{}:/usr/bin:/bin", std::env::var("PATH").unwrap_or_default());
    let status = std::process::Command::new("install").env("PATH", programs).arg("-m").arg("755").arg(&source).arg(path).status().unwrap();
    assert!(status.success(), "install não gravou {}", path.display());
    std::fs::remove_file(&source).unwrap();
}

/// Copia um executável sem reabrir para escrita neste processo (evita ETXTBSY no Unix).
/// Tenta `hard_link` primeiro: O(1), zero bytes copiados e `canonicalize()` preserva o caminho novo.
pub fn copy_executable(source: &std::path::Path, path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    if std::fs::hard_link(source, path).is_ok() {
        return;
    }
    if cfg!(windows) {
        std::fs::copy(source, path).unwrap();
        return;
    }
    #[cfg(target_os = "linux")]
    if std::process::Command::new("cp")
        .args(["--reflink=auto", "-p"])
        .arg(source)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }
    let status = std::process::Command::new("install").arg("-m").arg("755").arg(source).arg(path).status().unwrap();
    assert!(status.success(), "install não copiou {}", path.display());
}

#[track_caller]
pub fn run_in_isolated_home(module: &str, test: &str) -> bool {
    const CHILD: &str = "HANGAR_TEST_ISOLATED_HOME";
    if std::env::var_os(CHILD).is_some() {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    run_exact(std::process::Command::new(std::env::current_exe().unwrap()).env(CHILD, "1")
        .env("HOME", home.path()).env("USERPROFILE", home.path())
        .env("CODEX_HOME", home.path().join(".codex")).env("CLAUDE_CONFIG_DIR", home.path().join(".claude")), &exact_name(module, test));
    true
}

/// Reexecuta o teste `name` (com o módulo) sem o ambiente e a sonda systemd da máquina do programador.
#[cfg(unix)]
#[track_caller]
pub fn run_in_clean_process(name: &str) -> bool {
    const CHILD: &str = "HANGAR_TEST_CLEAN_PROCESS";
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    run_exact(std::process::Command::new(std::env::current_exe().unwrap()).env_clear().env(CHILD, name)
        .env("HOME", home.path()).env("USERPROFILE", home.path()).env("TMPDIR", home.path()).env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
        .envs(std::env::var_os("LD_LIBRARY_PATH").map(|value| ("LD_LIBRARY_PATH", value))), name);
    true
}

pub fn physical_tempdir() -> tempfile::TempDir {
    let parent = std::env::temp_dir().canonicalize().unwrap();
    #[cfg(windows)]
    let parent = {
        let text = parent.to_str().unwrap();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            std::path::PathBuf::from(format!(r"\\{rest}"))
        } else {
            std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
        }
    };
    tempfile::tempdir_in(parent).unwrap()
}
