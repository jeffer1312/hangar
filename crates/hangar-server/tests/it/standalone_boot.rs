//! O `hangar-server` sem o Python na frente: configuração pelo `.env`, parada por sinal, vida do
//! servidor e aviso ao systemd. Sobe o binário de verdade, com HOME e portas próprias e sem tmux no
//! PATH (o servidor de quem roda os testes fica de fora).
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn free_port() -> u16 { crate::connect_port::free_port().port() }

fn write_env(home: &Path, text: &str) {
    let dir = home.join(".hangar").join("config");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".env"), text).unwrap();
}

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hangar-server"));
    command.env_clear().env("HOME", home).env("USERPROFILE", home).env("PATH", home)
        .env("CP_RUST_NO_ORPHAN_SWEEP", "1")
        // A 8766 de verdade é do servidor de quem roda os testes; só com a chave dos testes a porta
        // trazida vence o que a subida monta.
        .env("HANGAR_SERVER_GUEST_LISTEN", "127.0.0.1:0").env(hangar_boot::settings::KEEP_INHERITED, "1")
        .current_dir(home).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Num aborto dos testes o `Drop` que o mata não roda, e ele seguia segurando as portas da máquina.
    hangar_core::terminal_process::die_with_parent_std(&mut command);
    if cfg!(windows) {
        for key in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(key) { command.env(key, value); }
        }
    }
    command
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

fn health(port: u16) -> bool {
    let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    if stream.write_all(b"GET /__hangar_server/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").is_err() { return false; }
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).is_ok() && head.starts_with(b"HTTP/1.1 200")
}

fn start(home: &Path, port: u16) -> Server { start_with(command(home), port) }

fn start_with(mut command: Command, port: u16) -> Server {
    let mut server = Server(command.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(60);
    while !health(port) {
        if let Some(status) = server.0.try_wait().unwrap() {
            let mut stderr = String::new();
            if let Some(mut err) = server.0.stderr.take() {
                let _ = err.read_to_string(&mut stderr);
            }
            panic!("o servidor saiu ({status}) antes de subir: {stderr}");
        }
        assert!(Instant::now() < deadline, "o servidor não abriu a porta {port}");
        std::thread::sleep(Duration::from_millis(50));
    }
    server
}

fn wait_exit(server: &mut Server, limit: Duration) -> std::process::ExitStatus {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = server.0.try_wait().unwrap() { return status; }
        assert!(Instant::now() < deadline, "o servidor não saiu em {limit:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(unix)]
#[track_caller]
fn assert_clean_exit(server: &mut Server) {
    let status = wait_exit(server, Duration::from_secs(120));
    assert!(status.success(), "o servidor saiu com {status}");
}

/// Pela regra do servidor, com o ambiente que o `command` monta: no Windows os logs ficam em
/// `AppData\Local`, não em `.hangar`.
fn diary(home: &Path) -> Vec<Value> {
    let env = hangar_server::accounts::environment::AccountEnvironment::for_home(home);
    let Some(base) = hangar_core::paths::log_base_in(&env) else { return Vec::new() };
    let Ok(dir) = std::fs::read_dir(base.join("diario").join("servidor-rust")) else { return Vec::new() };
    let mut files: Vec<_> = dir.flatten().map(|entry| entry.path()).collect();
    files.sort();
    files.iter().flat_map(|file| std::fs::read_to_string(file).unwrap().lines()
        .filter_map(|line| serde_json::from_str(line).ok()).collect::<Vec<Value>>()).collect()
}

fn events<'a>(lines: &'a [Value], name: &str) -> Vec<&'a Value> {
    lines.iter().filter(|line| line["evento"] == name).collect()
}

fn life(home: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(home.join(".hangar").join(hangar_boot::life::FILE)).unwrap()).unwrap()
}

/// A marca de pé sai quando a porta pública atende a saúde, sem esperar a preparação das sessões.
fn wait_running(home: &Path) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while std::fs::read(home.join(".hangar").join(hangar_boot::life::FILE)).ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()).is_none_or(|life| life["running"] != true) {
        assert!(Instant::now() < deadline, "a vida não se marcou de pé");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(unix)]
fn terminate(server: &Server) {
    assert!(Command::new("kill").args(["-TERM", &server.0.id().to_string()]).status().unwrap().success());
}

#[tokio::test]
async fn b01_b05_b13_b29_serves_from_the_env_file_without_python_and_ignores_stdin() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=\"proof\" # do .env\n"));
    let mut server = start(home.path(), port);
    // B-05: o token vem do `.env`; B-01: a porta também.
    let client = reqwest::Client::new();
    // Rota só do dono, sem repasse: o token certo abre, o errado é recusado.
    let url = format!("http://127.0.0.1:{port}/api/auto-report");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = client.get(&url).bearer_auth("proof").send().await.unwrap();
        if response.status() == 200 { break; }
        assert!(Instant::now() < deadline, "rota do dono não respondeu: {}", response.status());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(client.get(&url).bearer_auth("errado").send().await.unwrap().status(), 403);
    // B-13: o registro de sessões nasce sem o Python; sem ele a escrita seria 503 `runtime_unavailable`.
    let steer = client.post(format!("http://127.0.0.1:{port}/api/sessions/nada/queue/nada/steer")).bearer_auth("proof").send().await.unwrap();
    let body: Value = serde_json::from_str(&steer.text().await.unwrap()).unwrap();
    assert_ne!(body["detail"]["code"].as_str().unwrap_or_else(|| panic!("recusa sem código: {body}")), "runtime_unavailable");
    // B-29: sem o Python o stdin é /dev/null (systemd) e o servidor segue de pé.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(server.0.try_wait().unwrap().is_none() && health(port));
}

#[cfg(unix)]
#[test]
fn b25_b26_sigterm_stops_in_order_and_the_next_boot_counts_nothing() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let mut server = start(home.path(), port);
    wait_running(home.path());
    terminate(&server);
    assert_clean_exit(&mut server);
    assert_eq!(life(home.path())["running"], false);
    let lines = diary(home.path());
    assert_eq!(events(&lines, "backend.inicio").len(), 1);
    assert_eq!(events(&lines, "backend.encerrando")[0]["causa"], "SIGTERM");
    drop(server);
    let mut again = start(home.path(), port);
    assert!(events(&diary(home.path()), "hangar_server.caiu").is_empty(), "parada limpa não é queda");
    wait_running(home.path());
    terminate(&again);
    assert_clean_exit(&mut again);
    assert_eq!(life(home.path())["unclean_exits"], 0);
}

/// Encerramento da libc com threads vivas aborta o processo no meio de uma conexão TLS.
#[cfg(unix)]
#[test]
fn leaving_does_not_run_the_exit_handlers() {
    if crate::run_in_isolated_process(module_path!(), "leaving_does_not_run_the_exit_handlers", "HANGAR_ISOLATED_LEAVE") { return; }
    extern "C" fn handler() { unsafe { libc::_exit(3) } }
    assert_eq!(unsafe { libc::atexit(handler) }, 0);
    hangar_server::leave(0);
}

#[test]
fn b24_a_killed_life_is_counted_on_the_next_boot() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let mut server = start(home.path(), port);
    wait_running(home.path());
    server.0.kill().unwrap();
    server.0.wait().unwrap();
    drop(server);
    let _again = start(home.path(), port);
    let lines = diary(home.path());
    let fall = events(&lines, "hangar_server.caiu");
    assert_eq!(fall.len(), 1, "{lines:?}");
    assert_eq!(fall[0]["saidas_nao_limpas"], 1);
    assert!(fall[0]["saida"].is_string());
    wait_running(home.path());
    assert_eq!(life(home.path())["unclean_exits"], 1);
}

/// O systemd religa quem sai com a porta tomada: cada tentativa diz por quê no diário e nenhuma conta queda.
#[test]
fn b07_port_taken_retries_are_not_falls() {
    let home = tempfile::tempdir().unwrap();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    write_env(home.path(), &format!("CP_PORT={}\nCP_AUTH_TOKEN=proof\n", taken.local_addr().unwrap().port()));
    for _ in 0..3 {
        assert_eq!(command(home.path()).output().unwrap().status.code(), Some(1));
    }
    let lines = diary(home.path());
    assert_eq!(events(&lines, "hangar_server.partida").iter().filter(|line| line["codigo"] == "port_unavailable").count(), 3);
    assert!(events(&lines, "hangar_server.caiu").is_empty(), "{lines:?}");
}

#[test]
fn b04_change_me_off_loopback_refuses_to_start() {
    let home = tempfile::tempdir().unwrap();
    write_env(home.path(), &format!("CP_LAN_BIND_IP=0.0.0.0\nCP_PORT={}\n", free_port()));
    let out = command(home.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Refusing to start: CP_AUTH_TOKEN is still the default 'change-me' while binding 0.0.0.0."));
    let lines = diary(home.path());
    assert_eq!(events(&lines, "hangar_server.partida")[0]["codigo"], "startup_refused");
}

/// Decisão 27: o Python subia com `CP_AUTH_TOKEN=` vazio; o Rust recusa e diz por quê.
#[test]
fn d27_empty_token_refuses_to_start() {
    let home = tempfile::tempdir().unwrap();
    write_env(home.path(), &format!("CP_AUTH_TOKEN=\nCP_PORT={}\n", free_port()));
    let out = command(home.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Refusing to start: CP_AUTH_TOKEN is empty."));
    assert_eq!(events(&diary(home.path()), "hangar_server.partida")[0]["codigo"], "startup_refused");
}

/// Com `CP_RUST_NO_ORPHAN_SWEEP=1` (o `command` daqui), o servidor de ensaio não apaga o que o da máquina está usando.
#[test]
fn a_rehearsal_boot_leaves_the_drawing_folder_alone() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let request = home.path().join(".hangar/assistant/drawing/request-1");
    std::fs::create_dir_all(&request).unwrap();
    let _server = start(home.path(), port);
    assert!(request.exists());
}

#[test]
fn b04_change_me_on_loopback_warns_and_serves() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\n"));
    let mut server = start(home.path(), port);
    let mut stdout = std::io::BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "WARNING: using the default 'change-me' token on loopback. Set CP_AUTH_TOKEN before exposing this on your LAN.");
}

#[test]
fn b01_bad_port_refuses_with_a_code() {
    let home = tempfile::tempdir().unwrap();
    write_env(home.path(), "CP_PORT=abc\nCP_AUTH_TOKEN=proof\n");
    let out = command(home.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("configuração inválida: CP_PORT inválido"));
    assert_eq!(events(&diary(home.path()), "hangar_server.partida")[0]["codigo"], "config_invalid");
}

#[cfg(target_os = "linux")]
#[test]
fn p2_ready_watchdog_and_stopping_reach_the_systemd_socket() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let socket_path = home.path().join("notify.sock");
    let socket = std::os::unix::net::UnixDatagram::bind(&socket_path).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    // READY=1 vem com a porta atendendo; nos primeiros 180 s o WATCHDOG=1 sai sem julgar as provas.
    let mut server = Server(command(home.path()).env("NOTIFY_SOCKET", &socket_path).env("WATCHDOG_USEC", "400000").spawn().unwrap());
    let mut seen = Vec::new();
    let mut buffer = [0u8; 256];
    while !seen.iter().any(|message: &String| message == "WATCHDOG=1") {
        let read = socket.recv(&mut buffer).unwrap_or_else(|e| panic!("sem aviso ao systemd ({seen:?}): {e}"));
        seen.push(String::from_utf8_lossy(&buffer[..read]).into_owned());
    }
    assert_eq!(seen[0], "READY=1");
    terminate(&server);
    loop {
        let read = socket.recv(&mut buffer).unwrap();
        if &buffer[..read] == b"STOPPING=1" { break; }
    }
    assert_clean_exit(&mut server);
}

/// Pedido com `Connection: close` lido até o fim: quem fecha primeiro é o servidor, e a conexão fica
/// em TIME_WAIT do lado dele, presa à porta pública.
#[cfg(unix)]
fn answered_and_closed_by_the_server(port: u16) -> bool {
    let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    if stream.write_all(b"GET /__hangar_server/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").is_err() { return false; }
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).is_ok() && reply.starts_with(b"HTTP/1.1 ")
}

/// B-08: fora do Windows as duas portas públicas (dono e convidado) abrem com `SO_REUSEADDR`: a vida
/// seguinte sobe na mesma porta com as conexões da anterior ainda em TIME_WAIT. Sem a opção, a porta do
/// dono recusaria a subida (`port_unavailable`) e a do convidado só voltaria depois do TIME_WAIT.
/// No Windows a opção abriria uma segunda escuta na mesma porta: lá vale `b07_port_taken_retries_are_not_falls`.
#[cfg(unix)]
#[test]
fn b08_the_next_life_binds_both_public_ports_over_time_wait() {
    let home = tempfile::tempdir().unwrap();
    let (port, guest) = (free_port(), free_port());
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let boot = || {
        let mut command = command(home.path());
        command.env("HANGAR_SERVER_GUEST_LISTEN", format!("127.0.0.1:{guest}"));
        start_with(command, port)
    };
    let mut server = boot();
    wait_running(home.path());
    let deadline = Instant::now() + Duration::from_secs(30);
    while !answered_and_closed_by_the_server(guest) {
        assert!(Instant::now() < deadline, "a porta do convidado {guest} não abriu");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(answered_and_closed_by_the_server(port));
    terminate(&server);
    assert_clean_exit(&mut server);
    drop(server);
    let _again = boot();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !answered_and_closed_by_the_server(guest) {
        assert!(Instant::now() < deadline, "a porta do convidado {guest} não voltou sobre o TIME_WAIT");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// B-28: a parada por SIGTERM não espera a conversa ao vivo aberta (SSE da lista do dono): o processo
/// sai limpo dentro do prazo. O Python parava o uvicorn em até 5 s; o teto aqui é o do systemd de então, 10 s.
#[cfg(unix)]
#[tokio::test]
async fn b28_sigterm_with_an_open_sse_stops_within_the_deadline() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let out_path = home.path().join("server.log");
    let out_file = std::fs::File::create(&out_path).unwrap();
    let err_file = out_file.try_clone().unwrap();
    let mut cmd = command(home.path());
    cmd.stdout(Stdio::from(out_file)).stderr(Stdio::from(err_file));
    let mut server = start_with(cmd, port);
    wait_running(home.path());
    // A vida se marca de pé antes de a preparação acabar, e até lá a lista responde 503: espera a lista abrir.
    let client = reqwest::Client::new();
    let stream = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let response = client.get(format!("http://127.0.0.1:{port}/api/sessions/events")).bearer_auth("proof").send().await.unwrap();
            if response.status() == 200 { break response; }
            assert_eq!(response.status(), 503, "só a preparação faz esperar");
            tokio::task::yield_now().await;
        }
    }).await.expect("a lista não abriu em 30 s");
    assert!(stream.headers()["content-type"].to_str().unwrap().starts_with("text/event-stream"), "{:?}", stream.headers());
    terminate(&server);
    assert!(wait_exit(&mut server, Duration::from_secs(30)).success(), "log: {}", std::fs::read_to_string(&out_path).unwrap_or_default());
    drop(stream);
}

/// B-39: cliente que desiste no meio do aceite (conecta e manda RST na hora) não derruba a escuta: a
/// conexão seguinte é atendida. O risco era do Windows (o Python precisou do `resilient_accept`); o
/// teste roda em todo sistema.
#[test]
fn b39_clients_aborting_during_accept_do_not_stop_the_listener() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    write_env(home.path(), &format!("CP_PORT={port}\nCP_AUTH_TOKEN=proof\n"));
    let mut server = start(home.path(), port);
    for _ in 0..50 {
        let stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO)).unwrap();
        drop(stream);
    }
    assert!(health(port), "a escuta parou depois dos abortos");
    assert!(server.0.try_wait().unwrap().is_none(), "o servidor saiu");
}
