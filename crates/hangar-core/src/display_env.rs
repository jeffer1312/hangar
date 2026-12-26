//! Variáveis de tela para o que o servidor lança. O serviço do usuário pode subir antes de o compositor exportá-las, e aí o
//! processo filho nasce sem tela: o controle de tela recusa, programa gráfico não abre janela.
use std::path::{Path, PathBuf};

pub const KEYS: [&str; 4] = ["WAYLAND_DISPLAY", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "XDG_RUNTIME_DIR"];

/// As variáveis de `KEYS` que faltam em `current`, vindas do ambiente do gerenciador systemd do usuário (`systemd`, a saída
/// de `systemctl --user show-environment`) e, sem ele, da pasta de runtime: o primeiro socket `wayland-*` e a instância do
/// Hyprland mais recente em `hypr/`. O que o processo já tem só é trocado quando aponta para socket ou instância que não
/// existe mais.
pub fn missing(current: impl Fn(&str) -> Option<String>, systemd: &str, runtime: Option<&Path>) -> Vec<(String, String)> {
    // Valor (do processo ou do gerenciador) que aponta para socket ou instância que não existe mais (Hyprland reiniciado)
    // não vale.
    let alive = |key: &str, value: &str| match (key, runtime) {
        ("WAYLAND_DISPLAY", Some(run)) => run.join(value).exists(),
        ("HYPRLAND_INSTANCE_SIGNATURE", Some(run)) => run.join("hypr").join(value).exists(),
        _ => true,
    };
    let from_systemd = |key: &str| systemd.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).filter(|v| !v.is_empty())
        .filter(|v| alive(key, v)).map(str::to_owned);
    let from_runtime = |key: &str| match key {
        "WAYLAND_DISPLAY" => names(runtime?).into_iter().filter(|(n, _)| n.starts_with("wayland-") && !n.ends_with(".lock"))
            .map(|(n, _)| n).min(),
        "HYPRLAND_INSTANCE_SIGNATURE" => names(&runtime?.join("hypr")).into_iter().max_by_key(|(_, at)| *at).map(|(n, _)| n),
        _ => None,
    };
    KEYS.iter().filter(|key| current(key).filter(|v| alive(key, v)).is_none())
        .filter_map(|key| from_systemd(key).or_else(|| from_runtime(key)).map(|v| ((*key).to_owned(), v))).collect()
}

/// Nome e data de modificação de cada entrada de `dir`; pasta ilegível = nenhuma.
fn names(dir: &Path) -> Vec<(String, std::time::SystemTime)> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok()?.modified().ok()?))).collect()
}

/// Todas as de `KEYS` para o que se lança: as de `current` e, as que faltam ou morreram, as de `missing`.
pub fn complete(current: impl Fn(&str) -> Option<String>, systemd: &str, runtime: Option<&Path>) -> Vec<(String, String)> {
    let found = missing(&current, systemd, runtime);
    KEYS.iter().filter_map(|key| found.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).or_else(|| current(key))
        .map(|v| ((*key).to_owned(), v))).collect()
}

/// Prazo de cache do ambiente do gerenciador do usuário (`systemctl --user show-environment`)
/// no `for_launch`: evita disparar um subprocesso síncrono a cada abertura, pré-aquecimento ou
/// reabertura de sessão, acompanhando o mesmo prazo do `TerminalEnvCache`.
const SYSTEMD_ENV_TTL: std::time::Duration = std::time::Duration::from_secs(60);
/// Prazo curto quando o gerenciador ainda não tem tela (ex.: serviço subiu antes do compositor) ou
/// falhou a leitura: evita repetir a leitura bloqueante em sequência sem fixar a ausência de tela.
const SYSTEMD_EMPTY_TTL: std::time::Duration = std::time::Duration::from_secs(5);

struct CachedSystemdEnv {
    at: std::time::Instant,
    output: Option<String>,
}

struct SystemdEnvCache(std::sync::Mutex<Option<CachedSystemdEnv>>);

impl SystemdEnvCache {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    fn get_with(
        &self,
        now: impl Fn() -> std::time::Instant,
        ttl: std::time::Duration,
        empty_ttl: std::time::Duration,
        is_live: impl Fn(&str) -> bool,
        fetch: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let checked_at = now();
        {
            let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref() {
                let valid = match cached.output.as_deref() {
                    Some(out) if is_live(out) => checked_at.saturating_duration_since(cached.at) < ttl,
                    Some(out) if has_display_values(out) => false,
                    _ => checked_at.saturating_duration_since(cached.at) < empty_ttl,
                };
                if valid {
                    return cached.output.clone();
                }
            }
        }
        let output = fetch();
        let stored_at = now();
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(CachedSystemdEnv { at: stored_at, output: output.clone() });
        output
    }
}

/// `true` se a saída do systemd menciona ao menos uma variável de tela (`WAYLAND_DISPLAY`,
/// `HYPRLAND_INSTANCE_SIGNATURE` ou `DISPLAY`).
fn has_display_values(systemd: &str) -> bool {
    ["WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "DISPLAY"].iter().any(|key| {
        systemd.lines().any(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')).is_some_and(|v| !v.is_empty()))
    })
}

/// `true` quando a saída cacheada tem tela e todos os sockets/instâncias citados nela continuam vivos.
fn cached_display_alive(systemd: &str) -> bool {
    if !has_display(systemd) {
        return false;
    }
    let value = |key: &str| {
        systemd.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).filter(|v| !v.is_empty())
    };
    let runtime = value("XDG_RUNTIME_DIR").map(Path::new);
    if let Some(sig) = value("HYPRLAND_INSTANCE_SIGNATURE")
        && let Some(run) = runtime
        && !hyprland_socket_alive(&run.join("hypr").join(sig).join(".socket.sock"))
    {
        return false;
    }
    if let Some(wl) = value("WAYLAND_DISPLAY") {
        let path = match Path::new(wl) {
            p if p.is_absolute() => Some(p.to_path_buf()),
            _ => runtime.map(|run| run.join(wl)),
        };
        if path.is_some_and(|p| !p.exists()) {
            return false;
        }
    }
    if let Some(disp) = value("DISPLAY") && !x11_alive(disp) {
        return false;
    }
    true
}

static LAUNCH_SYSTEMD_CACHE: SystemdEnvCache = SystemdEnvCache::new();

/// `complete` no Linux, com o gerenciador do usuário lido só se faltar alguma chave e cacheado,
/// invalidado na hora se o compositor reiniciar e os sockets cacheados morrerem.
pub fn for_launch(current: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    if !cfg!(target_os = "linux") { return complete(current, "", None); }
    let (systemd, runtime) = if KEYS.iter().all(|key| current(key).is_some()) {
        (String::new(), current("XDG_RUNTIME_DIR").map(PathBuf::from))
    } else {
        sources_from(&current, || {
            LAUNCH_SYSTEMD_CACHE.get_with(
                std::time::Instant::now,
                SYSTEMD_ENV_TTL,
                SYSTEMD_EMPTY_TTL,
                cached_display_alive,
                systemd_environment,
            )
        })
    };
    complete(current, &systemd, runtime.as_deref())
}

/// `missing` com o ambiente deste processo; fora do Linux, nada.
pub fn fill() -> Vec<(String, String)> {
    if !cfg!(target_os = "linux") { return Vec::new(); }
    let current = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let (systemd, runtime) = sources(&current);
    missing(current, &systemd, runtime.as_deref())
}

fn sources(current: &impl Fn(&str) -> Option<String>) -> (String, Option<PathBuf>) {
    sources_from(current, systemd_environment)
}

fn sources_from(
    current: &impl Fn(&str) -> Option<String>,
    fetch_systemd: impl FnOnce() -> Option<String>,
) -> (String, Option<PathBuf>) {
    let systemd = fetch_systemd().unwrap_or_default();
    let runtime = current("XDG_RUNTIME_DIR").map(PathBuf::from)
        .or_else(|| systemd.lines().find_map(|l| l.strip_prefix("XDG_RUNTIME_DIR=")).map(PathBuf::from));
    (systemd, runtime)
}

/// Há tela no ambiente do gerenciador do usuário (`systemctl --user show-environment`), o que o barramento
/// passa a quem ele ativa. `WAYLAND_DISPLAY` de socket que não existe mais não conta.
pub fn has_display(systemd: &str) -> bool {
    let value = |key: &str| systemd.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).filter(|v| !v.is_empty());
    let runtime = value("XDG_RUNTIME_DIR").map(Path::new);
    let wayland = value("WAYLAND_DISPLAY").and_then(|name| match Path::new(name) {
        path if path.is_absolute() => Some(path.to_path_buf()),
        _ => runtime.map(|run| run.join(name)),
    });
    wayland.is_some_and(|path| is_socket(&path)) || value("DISPLAY").is_some_and(x11_alive)
}

/// `:N` local tem o socket em `/tmp/.X11-unix/XN`; X de outra máquina não se confere daqui.
fn x11_alive(display: &str) -> bool {
    match display.split_once(':') {
        Some(("" | "unix", rest)) => rest.split('.').next().and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|n| is_socket(Path::new(&format!("/tmp/.X11-unix/X{n}")))),
        Some(_) => true,
        None => false,
    }
}

fn is_socket(path: &Path) -> bool {
    #[cfg(unix)]
    { use std::os::unix::fs::FileTypeExt; std::fs::metadata(path).is_ok_and(|m| m.file_type().is_socket()) }
    #[cfg(not(unix))]
    { let _ = path; false }
}

/// A instância do Hyprland só continua viva se o `.socket.sock` dela aceitar conexão (pasta vazia ou
/// socket órfão deixado após reinício do compositor não valem).
fn hyprland_socket_alive(socket: &Path) -> bool {
    #[cfg(unix)]
    { std::os::unix::net::UnixStream::connect(socket).is_ok() }
    #[cfg(not(unix))]
    { let _ = socket; false }
}

/// `has_display` com o gerenciador lido agora; fora do Linux, não.
pub fn user_manager_has_display() -> bool {
    cfg!(target_os = "linux") && systemd_environment().is_some_and(|env| has_display(&env))
}

/// Com prazo: barramento do usuário quebrado não pode prender quem lança.
fn systemd_environment() -> Option<String> {
    systemd_environment_from("systemctl")
}

fn systemd_environment_from(program: &str) -> Option<String> {
    read_with_limit(std::process::Command::new(program).args(["--user", "show-environment"]), std::time::Duration::from_secs(3))
}

/// A saída é lida enquanto o filho roda (pipe cheio o prenderia); estourado o prazo, ele é morto e colhido.
/// Stdin nulo: o do servidor é o cano do Python, que filho nenhum pode herdar.
fn read_with_limit(command: &mut std::process::Command, limit: std::time::Duration) -> Option<String> {
    let mut child = command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()).spawn()
        .map_err(|e| tracing::info!(target: "voice", "display env: spawn failed kind={:?}", e.kind())).ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let mut out = String::new(); let _ = tx.send(std::io::Read::read_to_string(&mut stdout, &mut out).map(|_| out)); });
    let read = rx.recv_timeout(limit);
    if read.is_err() { let _ = child.kill(); }
    let _ = child.wait();
    match read {
        Ok(Ok(out)) => Some(out),
        _ => { tracing::info!(target: "voice", "display env: user manager environment unreadable in time"); None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| vars.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned())
    }

    #[test]
    fn takes_what_is_missing_from_the_user_manager_and_keeps_what_the_process_has() {
        let systemd = "PATH=/usr/bin\nWAYLAND_DISPLAY=wayland-1\nDISPLAY=:1\nHYPRLAND_INSTANCE_SIGNATURE=abc_1\nXDG_RUNTIME_DIR=/run/user/1000\n";
        let got = missing(env(&[("DISPLAY", ":0")]), systemd, None);
        assert_eq!(got, [("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("HYPRLAND_INSTANCE_SIGNATURE".into(), "abc_1".into()),
            ("XDG_RUNTIME_DIR".into(), "/run/user/1000".into())], "DISPLAY do processo fica; PATH não é de tela");
        assert!(missing(env(&[("WAYLAND_DISPLAY", "w"), ("DISPLAY", ":0"), ("HYPRLAND_INSTANCE_SIGNATURE", "s"), ("XDG_RUNTIME_DIR", "/r")]),
            systemd, None).is_empty());
    }

    #[test]
    fn without_the_user_manager_the_runtime_dir_still_tells_the_wayland_socket_and_the_newest_hyprland() {
        let run = tempfile::tempdir().unwrap();
        std::fs::write(run.path().join("wayland-1.lock"), "").unwrap();
        std::fs::write(run.path().join("wayland-1"), "").unwrap();
        let hypr = run.path().join("hypr");
        std::fs::create_dir_all(hypr.join("old_1")).unwrap();
        // estavel: o que se testa é a escolha da pasta de mtime mais novo; 20 ms passa da resolução de mtime dos sistemas suportados.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(hypr.join("new_2")).unwrap();
        let got = missing(env(&[("XDG_RUNTIME_DIR", "x")]), "", Some(run.path()));
        assert_eq!(got, [("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("HYPRLAND_INSTANCE_SIGNATURE".into(), "new_2".into())]);
    }

    #[test]
    fn a_stale_instance_from_the_user_manager_loses_to_the_one_that_exists() {
        let run = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(run.path().join("hypr").join("vivo_2")).unwrap();
        std::fs::write(run.path().join("wayland-1"), "").unwrap();
        let systemd = "WAYLAND_DISPLAY=wayland-0\nHYPRLAND_INSTANCE_SIGNATURE=morto_1\n";
        let got = missing(env(&[("DISPLAY", ":0"), ("XDG_RUNTIME_DIR", "x")]), systemd, Some(run.path()));
        assert_eq!(got, [("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("HYPRLAND_INSTANCE_SIGNATURE".into(), "vivo_2".into())]);
        std::fs::create_dir_all(run.path().join("hypr").join("morto_1")).unwrap();
        let got = missing(env(&[("DISPLAY", ":0"), ("XDG_RUNTIME_DIR", "x"), ("WAYLAND_DISPLAY", "wayland-1")]), systemd, Some(run.path()));
        assert_eq!(got, [("HYPRLAND_INSTANCE_SIGNATURE".into(), "morto_1".into())], "existindo, o do gerenciador vale");
    }

    #[test]
    fn a_dead_value_of_the_process_is_replaced_by_the_one_that_exists() {
        let run = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(run.path().join("hypr").join("vivo_2")).unwrap();
        std::fs::write(run.path().join("wayland-1"), "").unwrap();
        let current = env(&[("HYPRLAND_INSTANCE_SIGNATURE", "morto_1"), ("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0"), ("XDG_RUNTIME_DIR", "x")]);
        assert_eq!(complete(current, "", Some(run.path())), [("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("DISPLAY".into(), ":0".into()),
            ("HYPRLAND_INSTANCE_SIGNATURE".into(), "vivo_2".into()), ("XDG_RUNTIME_DIR".into(), "x".into())]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn with_every_value_present_the_dead_instance_is_still_replaced() {
        let run = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(run.path().join("hypr").join("vivo_2")).unwrap();
        std::fs::write(run.path().join("wayland-1"), "").unwrap();
        let dir = run.path().to_string_lossy().into_owned();
        let current = |key: &str| Some(match key { "HYPRLAND_INSTANCE_SIGNATURE" => "morto_1".to_owned(), "WAYLAND_DISPLAY" => "wayland-1".to_owned(),
            "DISPLAY" => ":0".to_owned(), _ => dir.clone() });
        assert_eq!(for_launch(current)[2], ("HYPRLAND_INSTANCE_SIGNATURE".into(), "vivo_2".into()));
    }

    /// O `systemctl` falso registra o próprio stdin: tem de ser /dev/null, nunca o do servidor.
    #[cfg(target_os = "linux")]
    #[test]
    fn systemctl_runs_with_null_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("stdin");
        let fake = dir.path().join("systemctl");
        crate::terminal_process::write_test_executable(&fake, format!("#!/bin/sh\nreadlink /proc/self/fd/0 > '{}'\necho DISPLAY=:7\n", record.display()));
        let out = systemd_environment_from(fake.to_str().unwrap()).unwrap();
        assert_eq!(out, "DISPLAY=:7\n");
        assert_eq!(std::fs::read_to_string(&record).unwrap().trim(), "/dev/null");
    }

    #[test]
    fn a_large_user_environment_is_read_whole() {
        let big = "head -c 200000 /dev/zero | tr '\\0' a; echo; echo WAYLAND_DISPLAY=wayland-9";
        assert!(read_with_limit(std::process::Command::new("sh").args(["-c", big]), std::time::Duration::from_secs(5))
            .is_some_and(|out| out.contains("WAYLAND_DISPLAY=wayland-9")), "pipe cheio não pode prender o filho");
        assert!(read_with_limit(std::process::Command::new("sh").args(["-c", "sleep 5"]), std::time::Duration::from_millis(200)).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_user_manager_has_a_display_only_with_a_live_socket() {
        let run = tempfile::tempdir().unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(run.path().join("wayland-1")).unwrap();
        std::fs::write(run.path().join("wayland-2"), "").unwrap();
        let dir = run.path().display();
        assert!(has_display(&format!("XDG_RUNTIME_DIR={dir}\nWAYLAND_DISPLAY=wayland-1\n")));
        assert!(has_display(&format!("WAYLAND_DISPLAY={dir}/wayland-1\n")), "caminho absoluto vale sem a pasta de runtime");
        assert!(!has_display(&format!("XDG_RUNTIME_DIR={dir}\nWAYLAND_DISPLAY=wayland-0\n")), "socket de um Hyprland que já saiu");
        assert!(!has_display(&format!("XDG_RUNTIME_DIR={dir}\nWAYLAND_DISPLAY=wayland-2\n")), "arquivo comum não é socket");
        assert!(!has_display("WAYLAND_DISPLAY=wayland-1\n"), "nome relativo sem a pasta de runtime não se confere");
        assert!(!has_display("DISPLAY=:987654\n"), "X local sem o socket em /tmp/.X11-unix");
        assert!(has_display("DISPLAY=outra-maquina:0\n"), "X remoto não se confere daqui");
        assert!(!has_display("HOME=/home/x\nDISPLAY=\nXDISPLAY=:0\n"));
    }

    #[test]
    fn nothing_found_is_nothing_filled() {
        let run = tempfile::tempdir().unwrap();
        assert!(missing(env(&[]), "garbage without equals\n", Some(run.path())).is_empty());
    }

    #[test]
    fn systemd_cache_reuses_within_ttl_invalidates_dead_socket_and_uses_short_ttl_for_empty() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let cache = SystemdEnvCache::new();
        let calls = AtomicUsize::new(0);
        let alive = AtomicBool::new(true);
        let t0 = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(60);
        let empty_ttl = std::time::Duration::from_secs(5);

        let first = cache.get_with(|| t0, ttl, empty_ttl, |_| alive.load(Ordering::Relaxed), || {
            calls.fetch_add(1, Ordering::Relaxed);
            Some("DISPLAY=:1\n".into())
        });
        let second = cache.get_with(|| t0 + std::time::Duration::from_secs(30), ttl, empty_ttl, |_| alive.load(Ordering::Relaxed), || {
            calls.fetch_add(1, Ordering::Relaxed);
            Some("DISPLAY=:2\n".into())
        });
        assert_eq!(first.as_deref(), Some("DISPLAY=:1\n"));
        assert_eq!(second.as_deref(), Some("DISPLAY=:1\n"));
        assert_eq!(calls.load(Ordering::Relaxed), 1, "dentro do TTL com tela viva não dispara novo subprocesso");

        // Se o compositor reiniciou e o socket morreu, invalida na hora mesmo dentro do prazo do cache.
        alive.store(false, Ordering::Relaxed);
        let reloaded = cache.get_with(|| t0 + std::time::Duration::from_secs(35), ttl, empty_ttl, |_| alive.load(Ordering::Relaxed), || {
            calls.fetch_add(1, Ordering::Relaxed);
            Some("DISPLAY=:3\n".into())
        });
        assert_eq!(reloaded.as_deref(), Some("DISPLAY=:3\n"));
        assert_eq!(calls.load(Ordering::Relaxed), 2, "socket morto deve invalidar o cache imediatamente");

        // Após o TTL completo, relê mesmo com tela viva.
        alive.store(true, Ordering::Relaxed);
        let refreshed = cache.get_with(|| t0 + std::time::Duration::from_secs(35) + ttl, ttl, empty_ttl, |_| true, || {
            calls.fetch_add(1, Ordering::Relaxed);
            Some("DISPLAY=:4\n".into())
        });
        assert_eq!(refreshed.as_deref(), Some("DISPLAY=:4\n"));
        assert_eq!(calls.load(Ordering::Relaxed), 3);

        // Falha (None) ou ambiente ainda sem tela usa o prazo curto, nunca o longo.
        let miss_cache = SystemdEnvCache::new();
        let miss_calls = AtomicUsize::new(0);
        assert_eq!(miss_cache.get_with(|| t0, ttl, empty_ttl, |_| false, || { miss_calls.fetch_add(1, Ordering::Relaxed); None }), None);
        assert_eq!(miss_cache.get_with(|| t0 + std::time::Duration::from_secs(2), ttl, empty_ttl, |_| false, || { miss_calls.fetch_add(1, Ordering::Relaxed); Some("DISPLAY=:1\n".into()) }), None);
        assert_eq!(miss_calls.load(Ordering::Relaxed), 1);
        assert_eq!(miss_cache.get_with(|| t0 + empty_ttl, ttl, empty_ttl, |_| false, || { miss_calls.fetch_add(1, Ordering::Relaxed); Some("DISPLAY=:1\n".into()) }).as_deref(), Some("DISPLAY=:1\n"));
        assert_eq!(miss_calls.load(Ordering::Relaxed), 2, "ausência de tela expira no TTL curto");
    }

    #[cfg(unix)]
    #[test]
    fn cached_display_alive_checks_hyprland_ipc_socket_not_only_directory() {
        let run = tempfile::tempdir().unwrap();
        let _wl = std::os::unix::net::UnixListener::bind(run.path().join("wayland-1")).unwrap();
        let hypr_dir = run.path().join("hypr").join("inst_a");
        std::fs::create_dir_all(&hypr_dir).unwrap();
        let env = format!(
            "XDG_RUNTIME_DIR={}\nWAYLAND_DISPLAY=wayland-1\nHYPRLAND_INSTANCE_SIGNATURE=inst_a\n",
            run.path().display()
        );
        // Só a pasta existir (sem `.socket.sock` atendendo) não basta.
        assert!(!cached_display_alive(&env));
        let path = hypr_dir.join(".socket.sock");
        let _live = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(cached_display_alive(&env));
        // Arquivo de socket órfão na pasta antiga após reinício do compositor também invalida o cache. Preso ao caminho sem
        // escutar: fechar o de cima não bastaria, porque um processo que outro teste está abrindo o segura até o exec.
        std::fs::remove_file(&path).unwrap();
        let orphan = tokio::net::UnixSocket::new_stream().unwrap();
        orphan.bind(&path).unwrap();
        assert!(!cached_display_alive(&env));
    }
}
