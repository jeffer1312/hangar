//! Entrada do Connect pelo listener de verdade, contra o Python falso.
use crate::fake;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fake::*;
use hangar_server::accounts::{AccountService, environment::AccountEnvironment};
use hangar_server::config::connect_listen;
use hangar_server::login_guests::{Service, Settings};
use hangar_server::routes::{AppState, front_address, serve_connect};

pub(crate) const GUEST: &str = "convidado-token";

/// No Linux a porta fica presa até o fim do processo por um socket sem `listen`: o servidor a abre por cima com
/// `SO_REUSEADDR`, e nenhum outro bind na porta 0 a recebe. Nos outros sistemas esse truque não vale.
pub(crate) fn free_port() -> SocketAddr {
    #[cfg(target_os = "linux")]
    {
        static RESERVED: Mutex<Vec<socket2::Socket>> = Mutex::new(Vec::new());
        let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        socket.set_reuse_address(true).unwrap();
        socket.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into()).unwrap();
        let addr = socket.local_addr().unwrap().as_socket().unwrap();
        RESERVED.lock().unwrap().push(socket);
        addr
    }
    #[cfg(not(target_os = "linux"))]
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
}

/// Entre o `free_port` e o servidor abrir a porta, outro teste em paralelo não pode pegá-la: o `wait_up` falaria
/// com o servidor dele.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_free_port_stays_reserved_for_the_server_that_opens_it() {
    let addr = free_port();
    // O `TcpListener` da std já liga SO_REUSEADDR no Unix; quem não liga só fica com a porta se ninguém a segura.
    let other = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    assert!(other.bind(&addr.into()).is_err(), "outro bind sem SO_REUSEADDR pegou a porta");
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_reuseaddr(true).unwrap();
    socket.bind(addr).unwrap();
    socket.listen(16).unwrap();
}

pub(crate) async fn wait_up(addr: SocketAddr) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while client().get(format!("http://{addr}/__hangar_server/health")).send().await.is_err() {
        assert!(tokio::time::Instant::now() < deadline, "a entrada {addr} não abriu");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Pela entrada só passa aparelho: a pasta fica de pé até o fim do processo, junto com a loja.
pub(crate) fn device(state: &mut AppState) -> String {
    let dir: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let store = hangar_server::connect::devices::Store::new(dir.path().to_path_buf(), None);
    let token = store.enroll("teste").unwrap().1;
    state.connect_devices = Arc::new(store);
    token
}

async fn start(addr: SocketAddr, trusted: &str) -> (Arc<Fake>, SocketAddr, String) {
    let (python, _) = spawn_fake().await;
    let mut state = AppState::new(config(trusted));
    let home = Arc::new(tempfile::tempdir().unwrap());
    let generated = home.path().join(".local/state/quickshell/user/generated");
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(generated.join("material_colors.scss"), include_str!("../../../hangar-desktop-theme/tests/fixtures/blue.scss")).unwrap();
    state.desktop_theme = Arc::new(hangar_desktop_theme::DesktopTheme::new(
        Arc::new(move || Ok(home.path().to_path_buf())),
        Arc::new(|| Err(std::io::ErrorKind::NotFound.into())),
        Arc::new(|_| {}),
    ));
    state.connect = Some(addr);
    let token = device(&mut state);
    let addr = spawn_state_for(&python, state).await;
    (python, addr, token)
}

/// Python falso, porta principal, entrada do Connect já aberta, servidas pelo `select!` do `serve`, e uma credencial de aparelho.
async fn server(trusted: &str) -> (Arc<Fake>, SocketAddr, SocketAddr, String) {
    let connect = free_port();
    let (python, main, token) = start(connect, trusted).await;
    wait_up(connect).await;
    (python, main, connect, token)
}

pub(crate) fn get(addr: SocketAddr, path: &str) -> reqwest::RequestBuilder {
    client().get(format!("http://{addr}{path}"))
}

fn mcp(addr: SocketAddr, token: &str) -> reqwest::RequestBuilder {
    client().post(format!("http://{addr}/mcp")).bearer_auth(token).header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream").body("{}")
}

#[tokio::test]
async fn local_only_route_is_refused_through_connect() {
    let (_python, main, connect, device) = server("127.0.0.1").await;
    let path = "/api/desktop/palette";
    assert_eq!(get(main, path).bearer_auth(OWNER).send().await.unwrap().status(), 200, "na máquina a rota responde");
    let refused = get(connect, path).bearer_auth(&device).send().await.unwrap();
    assert_eq!(refused.status(), 403);
    assert!(refused.text().await.unwrap().contains("erro_so_loopback"));
}

#[tokio::test]
async fn forged_forwarded_for_does_not_become_local() {
    // `*` é o pior caso: com ele o vizinho de qualquer endereço reescreve o cliente.
    for trusted in ["127.0.0.1", "*"] {
        let (_python, _main, connect, device) = server(trusted).await;
        let forged = get(connect, "/api/desktop/palette").bearer_auth(&device).header("x-forwarded-for", "127.0.0.1");
        let refused = forged.send().await.unwrap();
        assert_eq!(refused.status(), 403, "{trusted}");
        assert_eq!(refused.json::<serde_json::Value>().await.unwrap()["detail"]["code"], "erro_so_loopback", "{trusted}");
        assert_eq!(mcp(connect, &device).header("x-forwarded-for", "127.0.0.1").send().await.unwrap().status(), 403, "{trusted}");
    }
}

#[tokio::test]
async fn connect_requests_count_as_https() {
    let (_python, main, connect, device) = server("127.0.0.1").await;
    let with_cookie = |addr, cookie: &str| get(addr, "/api/client-api").header("cookie", cookie.to_owned());
    let host = format!("__Host-cp_token={device}");
    let plain = format!("cp_token={device}");
    assert_eq!(with_cookie(connect, &host).send().await.unwrap().status(), 200);
    // O esquema sai da porta: forjar `http` não devolve o cookie sem prefixo.
    let forged = with_cookie(connect, &plain).header("x-forwarded-proto", "http");
    assert_eq!(forged.send().await.unwrap().status(), 401, "em https o cookie sem prefixo não vale");
    assert_eq!(with_cookie(main, &plain).send().await.unwrap().status(), 200, "na porta principal é http");
}

#[tokio::test]
async fn mcp_is_refused_through_connect() {
    let (_python, main, connect, device) = server("127.0.0.1").await;
    assert_ne!(mcp(main, OWNER).send().await.unwrap().status(), 403, "na máquina o MCP atende");
    let refused = mcp(connect, &device).send().await.unwrap();
    assert_eq!(refused.status(), 403);
    assert!(refused.text().await.unwrap().contains("so na maquina do backend"));
}

/// Entrada do Connect com um convidado de login (`GUEST`) que vê as sessões sem dono.
pub(crate) async fn guest_server() -> (tempfile::TempDir, Arc<Fake>, SocketAddr) {
    let home = crate::physical_tempdir();
    let (python, _) = spawn_fake().await;
    let mut state = AppState::new(config("127.0.0.1"));
    let root = home.path().to_str().unwrap();
    state.accounts = AccountService::new(AccountEnvironment::from_pairs([("HOME", root), ("USERPROFILE", root)]));
    let service = Service::new(Settings { guests: home.path().join("guests.json"), vault: home.path().join("vault.json"),
        runtime_config: home.path().join("config.json"), sync_enabled: false, bootstrap: String::new(),
        secret: b"fixture".to_vec(), secure: false, rate_max: 10.into(), rate_window: 300.into() });
    service.store.create("Ana", root, true, true, "ana".into(), GUEST.into()).unwrap();
    state.share = None;
    state.login_guests = Arc::new(service);
    let connect = free_port();
    state.connect = Some(connect);
    spawn_state_for(&python, state).await;
    wait_up(connect).await;
    (home, python, connect)
}

/// O convidado vai como loopback, que não conta tentativa: acertar a senha do dono não pode mudar a resposta.
#[tokio::test]
async fn login_guest_cannot_probe_the_owner_password_through_the_terminal() {
    let (_home, _python, connect) = guest_server().await;
    let attempt = |token: &str| get(connect, &format!("/api/sessions/conexao-teste/term?token={token}")).bearer_auth(GUEST)
        .header("origin", "https://evil.example").header("connection", "upgrade").header("upgrade", "websocket")
        .header("sec-websocket-version", "13").header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
    let wrong = attempt("errado").send().await.unwrap();
    let right = attempt(OWNER).send().await.unwrap();
    assert_eq!(wrong.status(), 403);
    assert_eq!(right.status(), 403);
    let (wrong, right) = (wrong.text().await.unwrap(), right.text().await.unwrap());
    assert_eq!(wrong, "origem não autorizada");
    assert_eq!(right, wrong);
}

/// T-24: GET sem aperto de mão do convidado com login no terminal é o caminho sem rota: 404 do Rust.
#[tokio::test]
async fn login_guest_plain_get_on_the_terminal_is_the_rust_404() {
    let (_home, _python, connect) = guest_server().await;
    let passed = get(connect, "/api/sessions/conexao-teste/term").bearer_auth(GUEST);
    assert_eq!(passed.send().await.unwrap().status(), 404);
}

#[test]
fn front_port_never_takes_the_connect_port() {
    let home = tempfile::tempdir().unwrap();
    let hangar = home.path().join(".hangar");
    std::fs::create_dir_all(hangar.join("config")).unwrap();
    std::fs::create_dir(hangar.join("current")).unwrap();
    let listen = "127.0.0.1:8765".parse().unwrap();
    std::fs::write(hangar.join("config/.env"), "CP_FRONT_PORT=5173\n").unwrap();
    assert_eq!(front_address(home.path(), listen), Some("127.0.0.1:5173".parse().unwrap()));
    std::fs::remove_dir(hangar.join("current")).unwrap();
    assert_eq!(front_address(home.path(), listen), Some("127.0.0.1:5173".parse().unwrap()), "o checkout sem migrar também atende a porta");
    std::fs::write(hangar.join("config/.env"), "CP_FRONT_PORT=8768\n").unwrap();
    assert_eq!(front_address(home.path(), listen), None);
}

/// O `vite` atendia sempre a 5173, e o `CP_FRONT_PORT` de quem tinha um proxy na frente era a porta do proxy.
#[test]
fn a_checkout_with_the_old_front_service_answers_the_vite_port() {
    let home = tempfile::tempdir().unwrap();
    let hangar = home.path().join(".hangar");
    std::fs::create_dir_all(hangar.join("config")).unwrap();
    let (service, aside) = if cfg!(windows) { ("AppData/Local/hangar/hangar-frontend.vbs", "hangar-frontend.task.xml") }
        else { (".config/systemd/user/hangar-frontend.service", "hangar-frontend.service.pre-pacote") };
    let (service, aside) = (home.path().join(service), hangar.join(aside));
    std::fs::create_dir_all(service.parent().unwrap()).unwrap();
    std::fs::write(&service, "").unwrap();
    let front = |env: &str| {
        std::fs::write(hangar.join("config/.env"), env).unwrap();
        front_address(home.path(), "127.0.0.1:8765".parse().unwrap()).map(|addr| addr.port())
    };
    for env in ["CP_FRONT_PORT=8080\n", ""] { assert_eq!(front(env), Some(5173), "{env:?}"); }
    for env in ["CP_FRONT_PORT=\n", "CP_FRONT_PORT=0\n"] { assert_eq!(front(env), None, "desligada à mão: {env:?}"); }
    std::fs::rename(&service, &aside).unwrap();
    assert_eq!(front("CP_FRONT_PORT=8080\n"), Some(5173), "aposentado, o serviço ainda diz qual era a porta");
    std::fs::create_dir(hangar.join("current")).unwrap();
    assert_eq!(front("CP_FRONT_PORT=8080\n"), Some(8080), "a máquina migrada segue na porta do .env");
    std::fs::remove_dir(hangar.join("current")).unwrap();
    std::fs::remove_file(&aside).unwrap();
    assert_eq!((front("CP_FRONT_PORT=8080\n"), front("")), (Some(8080), None), "sem o serviço antigo vale o .env");
}

/// O segundo servidor aberto à mão na mesma HOME: sem a porta do front, ele também não aposenta o serviço.
#[test]
fn only_the_installed_server_takes_the_front_port() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".hangar/config")).unwrap();
    let front = |env: &str, port: u16| {
        std::fs::write(home.path().join(".hangar/config/.env"), env).unwrap();
        front_address(home.path(), SocketAddr::from(([127, 0, 0, 1], port))).map(|addr| addr.port())
    };
    assert_eq!(front("CP_FRONT_PORT=5173\n", 8765), Some(5173));
    assert_eq!(front("CP_FRONT_PORT=5173\n", 8799), None);
    assert_eq!(front("CP_PORT=8799\nCP_FRONT_PORT=5173\n", 8799), Some(5173));
    assert_eq!(front("CP_PORT=8799\nCP_FRONT_PORT=5173\n", 8765), None);
    assert_eq!(front("CP_PORT=5173\nCP_FRONT_PORT=5173\n", 5173), None, "a porta do front igual à principal não abre duas vezes");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[tokio::test]
async fn busy_connect_port_keeps_the_owner_listeners_up() {
    let log = Log::default();
    let writer = log.clone();
    // O teste roda numa thread só: as tarefas do servidor veem este assinante.
    let _log = tracing::subscriber::set_default(tracing_subscriber::fmt().with_writer(move || writer.clone()).finish());
    // Reservada: solta no meio do teste, ela não pode cair com o servidor de outro.
    let connect = free_port();
    let busy = std::net::TcpListener::bind(connect).unwrap();
    let (_python, main, device) = start(connect, "127.0.0.1").await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&log.0.lock().unwrap()).contains("connect_port_failed") {
        assert!(tokio::time::Instant::now() < deadline, "a falha da porta não foi registrada");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(get(main, "/api/client-api").bearer_auth(OWNER).send().await.unwrap().status(), 200);
    drop(busy);
    wait_up(connect).await;
    assert_eq!(get(connect, "/api/desktop/palette").bearer_auth(&device).send().await.unwrap().status(), 403, "a porta solta abre já como Connect");
    assert_eq!(get(main, "/api/client-api").bearer_auth(OWNER).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn connect_entrance_opens_only_on_loopback() {
    let state = Arc::new(AppState::new(config("127.0.0.1")));
    let refused = serve_connect("0.0.0.0:0".parse().unwrap(), state, None).await.unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(connect_listen("0.0.0.0:8765".parse().unwrap()), Some("127.0.0.1:8768".parse().unwrap()));
}

#[test]
fn main_port_on_8768_leaves_connect_off() {
    assert_eq!(connect_listen("0.0.0.0:8768".parse().unwrap()), None);
}
