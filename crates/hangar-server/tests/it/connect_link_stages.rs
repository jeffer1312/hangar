//! Passos da ligação ao Connect (`stage`): a resposta sai depois da conta, e o resto vem pelo `GET /api/connect`.
//! Conta, pacote do Caddy e `frps` são falsos; as rotas são chamadas pelo roteador, sem servidor na frente.
use crate::connect_supervisor::{frps, package, spawn_service, supervisor_with, tar_gz};
use crate::fake::{OWNER, config};

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::Request;
use hangar_api::status::{ConnectStage, ConnectStep};
use hangar_connect::tunnel::Dialer;
use hangar_server::connect::devices::Store;
use hangar_server::connect::supervisor::{ReachCheck, Supervisor};
use hangar_server::routes::AppState;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, watch};
use tower::ServiceExt;

const HOST: &str = "pc1.acme.hangar.dev.br";
const PASSWORD: &str = "senha-da-conta-de-teste";
/// Teto que só estoura com o código travado.
const PATIENCE: Duration = Duration::from_secs(20);

/// Como o servidor do pacote responde.
enum Serve {
    /// A primeira metade, e a segunda só depois do `Notify`.
    Halves(Vec<u8>, Arc<Notify>),
    NotFound,
}

async fn serve_package(serve: Serve) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/caddy.tar.gz", listener.local_addr().unwrap());
    let serve = Arc::new(serve);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let serve = serve.clone();
            tokio::spawn(async move {
                let mut request = [0u8; 4096];
                let _ = socket.read(&mut request).await;
                match &*serve {
                    Serve::NotFound => {
                        let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    }
                    Serve::Halves(data, release) => {
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
                        let half = data.len() / 2;
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(&data[..half]).await;
                        let _ = socket.flush().await;
                        release.notified().await;
                        let _ = socket.write_all(&data[half..]).await;
                    }
                }
            });
        }
    });
    url
}

/// Túnel que nunca chega ao `frps`: a ligação para em `tunnel_login`.
fn unreachable_frps() -> Dialer {
    Dialer::custom(std::future::pending)
}

fn answering(answer: Result<(), String>) -> ReachCheck {
    Arc::new(move |_, _| {
        let answer = answer.clone();
        Box::pin(async move { answer })
    })
}

struct Machine {
    dir: tempfile::TempDir,
    st: Arc<AppState>,
    supervisor: Arc<Supervisor>,
}

fn machine_with(dir: tempfile::TempDir, supervisor: Supervisor, devices: Arc<Store>) -> Machine {
    supervisor.port_opened();
    let supervisor = Arc::new(supervisor);
    let mut state = AppState::new(config("127.0.0.1"));
    state.connect_devices = devices;
    state.connect_supervisor = supervisor.clone();
    Machine { dir, st: Arc::new(state), supervisor }
}

/// O Caddy sai do pacote em `url`, e o túnel nunca entra.
fn downloading_machine(url: String, data: &[u8]) -> Machine {
    let dir = tempfile::tempdir().unwrap();
    let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
    let supervisor = Supervisor::new(dir.path().to_path_buf(), dir.path().join("logs"), devices.clone(), 8765)
        .with_programs(dir.path().join("sem-caddy-local"), unreachable_frps()).with_caddy_package(package(url, data, "caddy"));
    machine_with(dir, supervisor, devices)
}

async fn call(machine: &Machine, request: axum::http::request::Builder, body: Body) -> (u16, Value) {
    let mut request = request.header("authorization", format!("Bearer {OWNER}")).header("content-type", "application/json").body(body).unwrap();
    request.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
    let response = hangar_server::routes::router(machine.st.clone()).oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn link(machine: &Machine, service: SocketAddr) -> (u16, Value) {
    let body = json!({"service_url": format!("http://{service}"), "account": "acme", "password": PASSWORD, "machine_name": "pc1"});
    call(machine, Request::post("/api/connect/link"), Body::from(body.to_string())).await
}

async fn retry(machine: &Machine) -> (u16, Value) {
    call(machine, Request::post("/api/connect/retry"), Body::empty()).await
}

async fn connect_state(machine: &Machine) -> Value {
    call(machine, Request::get("/api/connect"), Body::empty()).await.1
}

/// Espera o passo que `wanted` aceita, pelo sinal do supervisor.
async fn until_stage(stages: &mut watch::Receiver<Option<ConnectStage>>, what: &str, wanted: impl Fn(&ConnectStage) -> bool) -> ConnectStage {
    let seen = tokio::time::timeout(PATIENCE, stages.wait_for(|stage| stage.as_ref().is_some_and(&wanted))).await
        .map(|stage| stage.unwrap().clone());
    seen.unwrap_or_else(|_| panic!("{what}: {:?}", stages.borrow().clone())).unwrap()
}

fn certificate(dir: &Path) {
    let crt = dir.join("caddy/certificates/acme-v02.api.letsencrypt.org-directory").join(HOST);
    std::fs::create_dir_all(&crt).unwrap();
    std::fs::write(crt.join(format!("{HOST}.crt")), "certificado").unwrap();
}

#[tokio::test]
async fn link_answers_with_the_host_and_the_download_step() {
    let (_service, address) = spawn_service(false).await;
    let data = tar_gz("caddy", b"programa");
    let release = Arc::new(Notify::new());
    let url = serve_package(Serve::Halves(data.clone(), release.clone())).await;
    let machine = downloading_machine(url, &data);

    let (status, body) = link(&machine, address).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["host"], json!(HOST));
    assert_eq!(body["running"], json!(true), "o desktop trata a ligação parada como nada a fazer");
    assert_eq!(body["stage"]["step"], json!("downloading_caddy"), "{body}");
    assert!(body["stage"].get("code").is_none(), "{body}");
    release.notify_one();
    machine.supervisor.stop().await;
}

#[tokio::test]
async fn the_download_shows_its_bytes_and_then_the_tunnel_login() {
    let (_service, address) = spawn_service(false).await;
    let data = tar_gz("caddy", b"programa do caddy de teste");
    let release = Arc::new(Notify::new());
    let url = serve_package(Serve::Halves(data.clone(), release.clone())).await;
    let machine = downloading_machine(url, &data);
    let mut stages = machine.supervisor.stages();
    assert_eq!(link(&machine, address).await.0, 200);

    let (half, total) = ((data.len() / 2) as u64, data.len() as u64);
    let midway = until_stage(&mut stages, "a metade do download não apareceu",
        |stage| stage.done_bytes == Some(half)).await;
    assert_eq!(midway, ConnectStage { step: ConnectStep::DownloadingCaddy, done_bytes: Some(half), total_bytes: Some(total), code: None, at: None });
    let read = connect_state(&machine).await;
    assert_eq!(read["stage"], json!({"step": "downloading_caddy", "done_bytes": half, "total_bytes": total}), "{read}");

    release.notify_one();
    let next = until_stage(&mut stages, "o túnel não começou depois do download", |stage| stage.step != ConnectStep::DownloadingCaddy).await;
    assert_eq!(next, ConnectStage::at(ConnectStep::TunnelLogin));
    assert_eq!(connect_state(&machine).await["stage"], json!({"step": "tunnel_login"}));
    machine.supervisor.stop().await;
}

#[tokio::test]
async fn a_download_that_fails_ends_in_failed_with_its_code() {
    let (_service, address) = spawn_service(false).await;
    let data = tar_gz("caddy", b"programa");
    let url = serve_package(Serve::NotFound).await;
    let machine = downloading_machine(url, &data);
    let mut stages = machine.supervisor.stages();
    assert_eq!(link(&machine, address).await.0, 200, "a conta passou: o download falha depois da resposta");

    let failed = until_stage(&mut stages, "o download que falhou não virou falha", |stage| stage.step == ConnectStep::Failed).await;
    assert_eq!(failed, ConnectStage { at: Some(ConnectStep::DownloadingCaddy), ..ConnectStage::failed("connect_download_failed") });
    let read = connect_state(&machine).await;
    assert_eq!(read["stage"], json!({"step": "failed", "code": "connect_download_failed", "at": "downloading_caddy"}), "{read}");
    assert_eq!(machine.supervisor.reached(), Some(ConnectStep::DownloadingCaddy));
    assert!(read["error"].is_string(), "{read}");

    let (status, body) = retry(&machine).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["stage"], json!({"step": "downloading_caddy"}), "{body}");
    assert_eq!(body["error"], Value::Null, "a resposta não leva o erro da tentativa anterior");
    machine.supervisor.stop().await;
}

#[tokio::test]
async fn no_certificate_in_time_fails_with_the_tunnel_and_the_caddy_still_up() {
    let (_service, address) = spawn_service(false).await;
    let dir = tempfile::tempdir().unwrap();
    let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
    let frps = frps();
    let supervisor = supervisor_with(dir.path(), devices.clone(), 8765, &frps).with_reach(answering(Ok(())));
    let machine = machine_with(dir, supervisor, devices);
    let mut stages = machine.supervisor.stages();
    assert_eq!(link(&machine, address).await.0, 200);
    until_stage(&mut stages, "o Caddy não subiu", |stage| stage.step == ConnectStep::Certificate).await;

    // Daqui em diante só o prazo de 3 min corre: o relógio parado o percorre sem esperar, com teto bem acima dele.
    tokio::time::pause();
    let waited = tokio::time::timeout(Duration::from_secs(600), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == ConnectStep::Failed))).await;
    let failed = waited.expect("o prazo do certificado não estourou").unwrap().clone();
    assert_eq!(failed, Some(ConnectStage { at: Some(ConnectStep::Certificate), ..ConnectStage::failed("connect_certificate_timeout") }));
    tokio::time::resume();
    assert!(machine.supervisor.status().enabled, "o túnel e o Caddy seguem de pé: pedir de novo gastaria o limite semanal");
    machine.supervisor.stop().await;
}

#[tokio::test]
async fn a_certificate_after_the_deadline_still_takes_the_link_to_ready() {
    let (_service, address) = spawn_service(false).await;
    let dir = tempfile::tempdir().unwrap();
    let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
    let frps = frps();
    let supervisor = supervisor_with(dir.path(), devices.clone(), 8765, &frps).with_reach(answering(Ok(())));
    let machine = machine_with(dir, supervisor, devices);
    let mut stages = machine.supervisor.stages();
    assert_eq!(link(&machine, address).await.0, 200);
    until_stage(&mut stages, "o Caddy não subiu", |stage| stage.step == ConnectStep::Certificate).await;

    // Relógio parado: o prazo de 3 min e as conferências de 30 s depois dele correm sem esperar, com teto bem acima.
    tokio::time::pause();
    let waited = tokio::time::timeout(Duration::from_secs(600), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == ConnectStep::Failed))).await;
    assert_eq!(waited.expect("o prazo do certificado não estourou").unwrap().clone().and_then(|stage| stage.code), Some("connect_certificate_timeout".to_owned()));
    certificate(machine.dir.path());
    let ready = tokio::time::timeout(Duration::from_secs(600), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == ConnectStep::Ready))).await;
    ready.expect("o certificado que chegou tarde não levou a ligação a ready").unwrap();
    tokio::time::resume();
    assert_eq!(connect_state(&machine).await["stage"], json!({"step": "ready"}));
    machine.supervisor.stop().await;
}

#[tokio::test]
async fn retry_starts_again_from_the_download_and_keeps_the_saved_link() {
    let (service, address) = spawn_service(false).await;
    let dir = tempfile::tempdir().unwrap();
    let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
    let frps = frps();
    let supervisor = supervisor_with(dir.path(), devices.clone(), 8765, &frps).with_reach(answering(Ok(())));
    let machine = machine_with(dir, supervisor, devices);
    let dir = machine.dir.path();
    assert_eq!(retry(&machine).await.1["detail"]["code"], json!("connect_not_linked"), "sem ligação não há o que tentar de novo");

    let mut stages = machine.supervisor.stages();
    assert_eq!(link(&machine, address).await.0, 200);
    until_stage(&mut stages, "o Caddy não subiu", |stage| stage.step == ConnectStep::Certificate).await;
    // A tentativa anterior acaba em falha, um passo que a nova nunca mostra: o prazo do certificado corre com o relógio parado.
    tokio::time::pause();
    let failed = tokio::time::timeout(Duration::from_secs(600), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == ConnectStep::Failed))).await;
    failed.expect("o prazo do certificado não estourou").unwrap();
    tokio::time::resume();
    certificate(dir);
    let saved = std::fs::read(dir.join("connect.json")).unwrap();

    let (status, body) = retry(&machine).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["host"], json!(HOST));
    // Sem pacote a baixar, o download passa num instante: a resposta pode já trazer um passo seguinte, nunca o fim da anterior.
    assert!(body["stage"]["step"].is_string(), "{body}");
    assert_ne!(body["stage"]["step"], json!("failed"), "a resposta traz o passo desta tentativa, não o da anterior");
    until_stage(&mut stages, "a nova tentativa não chegou ao fim", |stage| stage.step == ConnectStep::Ready).await;
    assert_eq!(std::fs::read(dir.join("connect.json")).unwrap(), saved, "a ligação gravada ficou como estava");
    assert!(dir.join("caddy/certificates/acme-v02.api.letsencrypt.org-directory").join(HOST).join(format!("{HOST}.crt")).is_file(),
        "o certificado ficou: pedir outro gastaria o limite semanal");
    assert_eq!(service.machines.lock().unwrap().len(), 1, "tentar de novo não registra a máquina outra vez");
    machine.supervisor.stop().await;
}
