//! Rotas de grupo de uma máquina (`/pair`, `DELETE /pair`, `/group-message`, `/pair/contract`). As
//! sessões são Claude de mentira (tmux falso da lista); o aviso vai ao `/input` do Python falso, porque
//! nenhuma delas tem entrada no runtime do Rust.
#![cfg(unix)]
use crate::common;
use crate::fake;
use crate::list_support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fake::{OWNER, client};
use hangar_server::groups::orq::OrqVault;
use hangar_server::groups::service::GroupService;
use hangar_server::groups::store::PairDir;
use hangar_server::list::bridge::{ListBridge, ListEnv, parse_dirs};
use hangar_server::list::facts::FactsClient;
use hangar_server::list::mux::Mux;
use hangar_server::routes::{AppState, router};
use hangar_server::runtime::gateway::RuntimeRegistry;
use serde_json::{Value, json};

/// Token do convidado com conta de `server_built`.
const GUEST: &str = "convidado-ana";

struct Server { addr: SocketAddr, python: Arc<fake::Fake>, groups: Arc<GroupService>, pair: PathBuf, runtime: Arc<RuntimeRegistry>,
    share: Arc<hangar_server::share::ShareState>, sink: crate::sink::Sink, list: Arc<ListBridge>, diag: hangar_server::diag::DiagClient }

/// `n` sessões Claude (`s0`..) e o roteador de grupo montado na frente do principal.
async fn server(root: &Path, n: usize) -> Server {
    server_with_orq(root, n, None).await
}

async fn server_with_orq(root: &Path, n: usize, orq: Option<Arc<dyn hangar_server::groups::service::OrqFacts>>) -> Server {
    server_built(root, n, orq, true).await
}

/// As mesmas `n` sessões, sem entrada aberta no Rust: panes Claude que ele não adotou.
async fn server_unowned(root: &Path, n: usize) -> Server {
    server_built(root, n, None, false).await
}

async fn server_built(root: &Path, n: usize, orq: Option<Arc<dyn hangar_server::groups::service::OrqFacts>>, owned: bool) -> Server {
    let script = list_support::sessions(root, n);
    let home = root.join("home");
    let dirs = parse_dirs(&json!({"home": home, "claude": home.join(".claude"), "codex_home": home.join(".codex"),
        "pi_sessions": home.join(".pi/agent/sessions"), "omp_config": home.join(".omp"),
        "omp_agent": home.join(".omp/agent"), "kimi_home": home.join(".kimi-code")}).to_string());
    let (python, _) = fake::spawn_fake().await;
    let mut state = AppState::new(fake::config(""));
    state.diag = python.bind_diary(state.diag.clone());
    state.accounts = hangar_server::accounts::AccountService::new(
        hangar_server::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned()),
             ("USERPROFILE".into(), home.to_string_lossy().into_owned())].into()));
    state.list = Arc::new(ListBridge::new(ListEnv { mux: Mux::with_program(&script, Duration::from_secs(5)),
        capture_program: script.into_os_string(), procs: Arc::new(hangar_server::list::procs::SystemProcs::default()), dirs },
        FactsClient::new()));
    let list = state.list.clone();
    let diag = state.diag.clone();
    // Convidado com conta que vê as sessões sem dono: o fechamento dele é o mesmo do dono.
    let guests = hangar_server::login_guests::Service::new(hangar_server::login_guests::Settings { guests: root.join("guests.json"),
        vault: root.join("vault.json"), runtime_config: root.join("runtime-config.json"), sync_enabled: false, bootstrap: String::new(),
        secret: vec![1], secure: false, rate_max: 10.into(), rate_window: 300.into() });
    guests.store.create("Ana", &root.to_string_lossy(), true, true, "ana".into(), GUEST.into()).unwrap();
    state.login_guests = Arc::new(guests);
    let pair = home.join(".claude/.hangar-pair");
    let groups = Arc::new(GroupService::new(PairDir::new(pair.clone(), root.join("arquivo")),
        orq.unwrap_or_else(|| Arc::new(OrqVault::from_state(&state).with_paths(home.clone(), pair.clone()))), "casa".into()).with_diary(state.diag.clone()));
    state.groups = Some(groups.clone());
    let share = crate::share_pair_routes::share_state(&root.join("shares.json"), &pair, Arc::new(std::sync::Mutex::new(1_000.0)));
    state.share = Some(share.clone());
    // Cada sessão é um Claude sem terminal do Rust: o recado chega ao cano falso dela. Sem `owned`, só a
    // porta de entrada de cada nome conta (a política nunca é chamada).
    let runtime = Arc::new(if owned { crate::sink::registry().await } else { RuntimeRegistry::new("i".into()) });
    let sink = crate::sink::Sink::default();
    std::fs::create_dir_all(root.join("rt")).unwrap();
    if owned { for i in 0..n { sink.open(&runtime, &root.join("rt"), &format!("s{i}")).await; } }
    assert!(state.state.runtime.set(runtime.clone()).is_ok());
    state.write_gate_wait = Duration::from_secs(10);
    state.hangar_dir = root.join("hangar");
    let state = Arc::new(state);
    let app = router(state)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { addr, python, groups, pair, runtime, share, sink, list, diag }
}

async fn call(addr: SocketAddr, method: &str, path: &str, body: Option<&Value>, token: &str) -> (u16, Value) {
    let mut req = client().request(method.parse().unwrap(), format!("http://{addr}/api/sessions/{path}")).bearer_auth(token);
    if let Some(body) = body { req = req.header("content-type", "application/json").body(body.to_string()); }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Espera as linhas de diário já pedidas; o teto só estoura se a gravação travar.
async fn flushed(diag: &hangar_server::diag::DiagClient) {
    tokio::time::timeout(Duration::from_secs(10), diag.flush()).await.expect("o diário não terminou de gravar");
}

fn input_hits(sink: &crate::sink::Sink, names: &[&str]) -> Vec<usize> {
    names.iter().map(|n| sink.count(n)).collect()
}

/// Avisos guardados para a sessão `name`, na ordem de chegada.
fn held(srv: &Server, name: &str) -> Vec<String> {
    let all: Value = std::fs::read(srv.pair.ancestors().nth(3).unwrap().join("hangar/child-holds.json")).ok()
        .map(|raw| serde_json::from_slice(&raw).unwrap()).unwrap_or_default();
    all[name].as_array().into_iter().flatten().map(|item| item["text"].as_str().unwrap().to_owned()).collect()
}

fn orchestrators(srv: &Server, names: &Value) {
    let home = srv.pair.parent().unwrap().parent().unwrap();
    let root = hangar_server::orchestration::runs::root(home);
    if root.exists() { std::fs::remove_dir_all(&root).unwrap(); }
    for name in names.as_array().unwrap() {
        let gid = name.as_str().unwrap().strip_suffix("-orq").unwrap();
        let run = root.join(gid);
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("orq.json"), "{\"auto\":true}").unwrap();
        std::fs::write(run.join("eventos.jsonl"), json!({"tipo":"execucao_inicio","gid":gid}).to_string()+"\n").unwrap();
        // Batimento fixo com intervalo enorme: a lista o lê fresco contra o relógio dela, sem o teste ler o relógio.
        std::fs::write(run.join("vigia.json"), json!({"ts":"2026-01-01T00:00:00+00:00","interval_s":1_000_000_000_i64,"pid":std::process::id()}).to_string()).unwrap();
    }
}

#[path = "groups_native.rs"]
mod native_contract;

#[path = "groups_routes_cases.rs"]
pub mod cases;

#[tokio::test(flavor = "multi_thread")]
async fn native_promotion_without_identity_keeps_the_group_and_warns() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"orq": true})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"]["code"], "erro_orq_promocao_sem_identidade");
    assert_eq!(body["warning"]["params"]["sessao"], "s0");
    assert_eq!(body["warning"]["params"]["grupo"], body["gid"]);
    assert!(srv.groups.link("s0").await.unwrap().unwrap().orq);
}

#[tokio::test(flavor = "multi_thread")]
async fn routes_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 4).await;
    let steps: Value = serde_json::from_str(cases::ROUTES).unwrap();
    assert_eq!(steps.as_array().unwrap().len(), 22);
    let table_gid = "9a9a9a9a";
    let names = ["s0", "s1", "s2", "s3"];
    let mut gid = String::new();
    for step in steps.as_array().unwrap() {
        let name = step["name"].as_str().unwrap();
        orchestrators(&srv, step.get("orchestrators").unwrap_or(&json!([])));
        if let Some(text) = step["contract"].as_str() {
            std::fs::write(srv.pair.join(format!("grupo-{gid}.md")), text).unwrap();
        }
        let before = input_hits(&srv.sink,&names);
        let held_before: std::collections::HashMap<&str, usize> = names.into_iter().map(|n| (n, held(&srv, n).len())).collect();
        let (status, body) = call(srv.addr, step["method"].as_str().unwrap(), step["path"].as_str().unwrap(), step.get("body"), OWNER).await;
        if step["body_refused"] == true {
            // O 422 é do Rust, com código.
            assert_eq!((status, body["detail"]["code"].clone()), (422, json!("erro_corpo_invalido")), "{name}");
            continue;
        }
        if gid.is_empty() && let Some(g) = body["gid"].as_str() {
            assert!(g.len() == 8 && g.bytes().all(|b| b.is_ascii_hexdigit()), "{name}: gid {g}");
            gid = g.to_owned();
        }
        // Dona e `mtime` (gravar exige o lido) variam por execução: conferidos aqui, fora da tabela.
        let mut body = body;
        if step["path"].as_str().unwrap().ends_with("/pair/contract") && status == 200 {
            let map = body.as_object_mut().unwrap();
            assert_eq!(map.remove("owner"), Some(json!("casa")), "{name}");
            assert!(map.remove("mtime").is_some_and(|m| m.is_string()), "{name}");
        }
        let actual = common::canon(&body).replace(&gid, table_gid).replace(srv.pair.to_str().unwrap(), "<pair>");
        assert_eq!((status as u64, actual), (step["status"].as_u64().unwrap(), common::canon(&step["response"])), "{name}");
        let after = input_hits(&srv.sink,&names);
        let delivered: Vec<&str> = names.iter().zip(before.iter().zip(&after)).filter(|(_, (b, a))| a > b).map(|(n, _)| *n).collect();
        // O aviso de grupo não abre turno: a tabela diz para quem ele ficou guardado.
        if name.starts_with("group_message") {
            assert_eq!(delivered, Vec::<&str>::new(), "{name}: aviso não acorda ninguém");
            let kept: Vec<&str> = names.into_iter().filter(|n| held(&srv, n).len() > held_before[*n]).collect();
            assert_eq!(json!(kept), step["delivered"], "{name}: quem ficou com o aviso");
            continue;
        }
        assert_eq!(json!(delivered), step["delivered"], "{name}: quem recebeu recado");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_delivers_protocol_only_to_newcomers() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 3).await;
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"], "task": "t"})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(input_hits(&srv.sink,&["s0", "s1", "s2"]), [1, 1, 0]);
    // O texto sai do Rust: o Python não é perguntado.
    let gid = body["gid"].as_str().unwrap();
    let contract = srv.pair.join(format!("grupo-{gid}.md")).to_str().unwrap().to_owned();
    let sent = srv.sink.last_any().unwrap();
    let text = sent.as_str();
    assert!(text.starts_with("[painel: grupo de trabalho] Você, 's1', está num grupo de trabalho na tarefa: t."), "{text}");
    assert!(text.contains(&format!("vão em {contract} ")) && text.contains("hangar-send s0 \"msg\""), "{text}");
    let (status, _) = call(srv.addr, "POST", "s2/pair", Some(&json!({"peer": "s0"})), OWNER).await;
    assert_eq!(status, 200);
    assert_eq!(input_hits(&srv.sink,&["s0", "s1", "s2"]), [1, 1, 1], "veterano não é acordado");
}

/// O pai que sai pelo `DELETE /pair` deixa a filha ligada sem pai como no fechamento: ela ganha a marca de órfã.
#[tokio::test(flavor = "multi_thread")]
async fn unpairing_a_parent_marks_its_linked_child_orphan() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 3).await;
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peer": "s1", "link": true})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = call(srv.addr, "POST", "s2/pair", Some(&json!({"peer": "s0"})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = call(srv.addr, "DELETE", "s0/pair", None, OWNER).await;
    assert_eq!((status, &body["warning"]), (200, &Value::Null), "{body}");
    let marks = hangar_delegation::orphans::read(&dir.path().join("hangar")).unwrap();
    assert_eq!(marks.get("s1").map(|o| o.parent.as_str()), Some("s0"), "{marks:?}");
    assert!(!marks.contains_key("s2") && !marks.contains_key("s0"), "só a filha ligada: {marks:?}");
    let child: Value = serde_json::from_str(&std::fs::read_to_string(srv.pair.join("s1.json")).unwrap()).unwrap();
    assert!(child.get("linked_by").is_none(), "sem pai no grupo: {child}");
}

#[tokio::test(flavor = "multi_thread")]
async fn linked_pair_marks_the_child_records_linked_at_and_sends_no_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 3).await;
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peer": "s1", "link": true})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(input_hits(&srv.sink,&["s0", "s1", "s2"]), [0, 0, 0], "ninguém recebe o protocolo");
    let child: Value = serde_json::from_str(&std::fs::read_to_string(srv.pair.join("s1.json")).unwrap()).unwrap();
    assert_eq!(child["linked_by"], "s0");
    let parent: Value = serde_json::from_str(&std::fs::read_to_string(srv.pair.join("s0.json")).unwrap()).unwrap();
    assert!(parent.get("linked_by").is_none());
    let returns = hangar_server::groups::link_state::read(&dir.path().join("hangar")).unwrap();
    assert!(returns["s1"].linked_at > 0.0 && returns["s1"].returned_at.is_none() && !returns.contains_key("s0"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_is_undone_when_no_notice_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    // O cano recusa a escrita: o envio do Rust responde a recusa com código.
    let rejected = "entrada recusada pelo runtime";
    let refusal = json!({"code": "erro_envio_falhou", "params": {"erro": rejected}, "msg": rejected});
    for name in ["s0", "s1"] { srv.sink.outcome(name, "not_written"); }
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["detail"], json!({"code": "erro_pareamento_desfeito",
        "params": {"avisos": [{"sessao": "s0", "erro": refusal}, {"sessao": "s1", "erro": refusal}]},
        "msg": format!("pareamento desfeito: falha ao avisar as sessões (s0: {rejected}; s1: {rejected})")}));
    let left: Vec<_> = std::fs::read_dir(&srv.pair).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "nenhum sidecar: {left:?}");
}

/// Ninguém avisado e a volta atrás que falha no disco: o 500 do Python (o `pair.restore` dele
/// levantava), nunca "pareamento desfeito".
#[tokio::test(flavor = "multi_thread")]
async fn pair_whose_undo_fails_is_500_not_undone() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    // O cano recusa depois de uma espera: o tempo de trocar o temporário por uma pasta.
    for name in ["s0", "s1"] { srv.sink.outcome(name, "not_written"); srv.sink.hold(name, Duration::from_secs(2)); }
    let addr = srv.addr;
    let pairing = tokio::spawn(async move { call(addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await });
    let (s0, s1) = (srv.pair.join("s0.json"), srv.pair.join("s1.json"));
    fake::wait_until(move || s0.is_file() && s1.is_file()).await;
    // O temporário de s0 vira pasta: a restauração não consegue apagá-lo.
    std::fs::create_dir(srv.pair.join("s0.json.tmp")).unwrap();
    assert_eq!(pairing.await.unwrap(), (500, json!("Internal Server Error")));
    let python = srv.python.clone();
    fake::wait_until(move || python.diag().iter().any(|d| d["evento"] == "rust.groups_restore_failed")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_notice_failure_is_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    srv.runtime.ingress().hold("s1", Duration::from_millis(10)).await.unwrap();
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"]["code"], "erro_pareamento_aviso_parcial");
    assert_eq!(body["warning"]["params"]["avisos"][0]["sessao"], "s1");
    assert_eq!(body["warning"]["params"]["avisos"][0]["erro"]["code"], "session_transfer_busy");
    assert!(body["warning"]["msg"].as_str().unwrap().starts_with("aviso falhou em: s1: "));
    assert!(srv.pair.join("s0.json").is_file() && srv.pair.join("s1.json").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn notice_waiting_on_closed_ingress_does_not_block_rename() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    srv.runtime.ingress().close("s1", Duration::from_millis(10)).await.unwrap();
    let addr = srv.addr;
    let pairing = tokio::spawn(async move { call(addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await });
    let s1 = srv.pair.join("s1.json");
    fake::wait_until(move || s1.is_file()).await;
    tokio::time::timeout(Duration::from_secs(2), srv.groups.rename("c", "c2")).await
        .expect("o grupo não fica preso na entrega").unwrap();
    assert!(!pairing.is_finished(), "o /pair ainda espera a porta de s1");
    srv.runtime.ingress().open("s1");
    let (status, body) = pairing.await.unwrap();
    assert_eq!((status, body["warning"].clone()), (200, Value::Null));
}

/// Um rename que fecha a porta de s0 enquanto o `/pair` dela está entre a conferência e a gravação
/// (preso na varredura da lista) espera a gravação: o grupo nunca fica com o nome velho por cima.
#[tokio::test(flavor = "multi_thread")]
async fn rename_closing_the_gate_waits_for_the_join_write() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    std::fs::write(dir.path().join("slow"), "").unwrap();
    let addr = srv.addr;
    let pairing = tokio::spawn(async move { call(addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await });
    let root = dir.path().to_owned();
    fake::wait_until(move || list_support::calls(&root, "list-panes") > 0).await;
    assert!(!srv.pair.join("s0.json").exists(), "o /pair ainda não gravou");
    srv.runtime.ingress().close("s0", Duration::from_secs(5)).await.expect("o /pair solta a porta depois de gravar");
    assert!(srv.pair.join("s0.json").is_file(), "o fechamento esperou o join gravar");
    srv.groups.rename("s0", "s0x").await.unwrap();
    srv.runtime.ingress().open("s0");
    let (status, body) = pairing.await.unwrap();
    assert_eq!(status, 200, "{body}");
    let s1: Value = serde_json::from_str(&std::fs::read_to_string(srv.pair.join("s1.json")).unwrap()).unwrap();
    assert_eq!(s1["peers"], json!(["s0x"]), "o companheiro aponta para o nome novo");
    assert!(!srv.pair.join("s0.json").exists() && srv.pair.join("s0x.json").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_ingress_of_the_caller_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    srv.runtime.ingress().hold("s0", Duration::from_millis(10)).await.unwrap();
    for (method, path, body) in [("POST", "s0/pair", Some(json!({"peers": ["s1"]}))), ("DELETE", "s0/pair", None),
                                 ("POST", "s0/group-message", Some(json!({"text": "oi"})))] {
        let (status, reply) = call(srv.addr, method, path, body.as_ref(), OWNER).await;
        assert_eq!((status, reply["detail"]["code"].clone()), (409, json!("session_transfer_busy")), "{method} {path}");
    }
    // O contrato não confere a troca, como no Python.
    assert_eq!(call(srv.addr, "GET", "s0/pair/contract", None, OWNER).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn stranger_gets_401_from_rust_and_cross_machine_stays_in_rust() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    // Decisão 5: token que ninguém reconhece leva o 401 do Rust, e nada vai ao Python.
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), "outro").await;
    assert_eq!((status, body), (401, json!({"detail": {"code": "erro_nao_autorizado", "params": {}, "msg": "unauthorized"}})));
    // Sem `peers.json`, a máquina `lab` é desconhecida: recusa limpa, nada gravado.
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["lab::x"]})), OWNER).await;
    assert_eq!((status, body["detail"]["code"].clone()), (409, json!("erro_grupo_peer_nao_registrado")));
    assert!(!srv.pair.join("s0.json").exists());
}

/// R4-15/R4-16 (contrato c): servidor sem pastas de grupo responde ao dono o corpo que a ponte do Python
/// devolvia (`test_route_bridge_failure_is_coded`): 503 `erro_grupo_indisponivel` com `detalhe:
/// groups_bridge_off`, em todas as rotas de grupo; quem não é o dono leva o 401 do Rust. Nada vai ao Python.
#[tokio::test(flavor = "multi_thread")]
async fn r4_15_without_group_folders_every_group_route_is_503_from_rust() {
    let mut state = AppState::new(fake::config(""));
    state.groups = None;
    let addr = fake::spawn_state(state).await;
    let off = json!({"detail": {"code": "erro_grupo_indisponivel", "params": {"detalhe": "groups_bridge_off"}, "msg": "os grupos estão indisponíveis agora"}});
    let routes = [("POST", "a/pair", Some(json!({"peer": "b"}))), ("DELETE", "a/pair", None), ("POST", "a/group-message", Some(json!({"text": "oi"}))),
        ("GET", "a/pair/contract", None), ("PUT", "a/pair/contract", Some(json!({"content": "x", "mtime": null}))),
        ("POST", "a/pair-remote", Some(json!({"initiator": "srv::x"}))), ("POST", "a/unpair-remote", Some(json!({"peer": "srv::x"})))];
    for (method, path, body) in &routes {
        assert_eq!(call(addr, method, path, body.as_ref(), OWNER).await, (503, off.clone()), "{method} {path}");
    }
    // Poucas tentativas erradas: o bloqueio da origem vem depois de oito.
    for (method, path, body) in &routes[..2] {
        let (status, refused) = call(addr, method, path, body.as_ref(), "outro").await;
        assert_eq!((status, refused["detail"]["code"].clone()), (401, json!("erro_nao_autorizado")), "{method} {path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn orchestrator_lookup_failure_is_503() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let root = dir.path().join("home/.hangar");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("orq"), "ilegível").unwrap();
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await;
    assert_eq!((status, body["detail"]["code"].clone()), (503, json!("erro_lista_indisponivel")));
    assert!(!srv.pair.join("s0.json").exists());
}

/// Grupo misto: sessão local entra no grupo que tem membro de fora; pedir o de fora pelo nome é
/// entrar no grupo da ponta daqui; máquina própria continua sem mistura.
#[tokio::test(flavor = "multi_thread")]
async fn local_session_joins_a_group_with_an_outside_member() {
    use hangar_server::share::pairs::ExternalPair;
    use hangar_server::share::store::Kind;
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 4).await;
    let (s, _) = srv.share.store.create_redeemed("s0", Some("t:1".into()), Kind::Pair).unwrap();
    srv.share.pairs.add(ExternalPair { share_id: s.id, local_session: "s0".into(), alias: "pc-ana".into(), peer_owner: "pc-ana".into(),
        peer_session: "Y".into(), peer_address: "https://a.tail.ts.net:8443".into(), peer_token: "t".repeat(32), created_at: 1.0 }).unwrap();
    srv.groups.external_link("s0", "pc-ana::Y", Default::default(), ["pc-ana::Y".to_owned()].into()).await.unwrap();

    let (status, body) = call(srv.addr, "POST", "s1/pair", Some(&json!({"peers": ["s0"]})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["members"], json!(["s1", "s0", "pc-ana::Y"]));
    assert_eq!(srv.groups.link("s1").await.unwrap().unwrap().peers, ["s0", "pc-ana::Y"]);

    let (status, body) = call(srv.addr, "POST", "s2/pair", Some(&json!({"peers": ["pc-ana::Y"]})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(srv.groups.link("s2").await.unwrap().unwrap().peers, ["s0", "s1", "pc-ana::Y"]);

    let (status, body) = call(srv.addr, "POST", "s3/pair", Some(&json!({"peers": ["s0"], "orq": true})), OWNER).await;
    assert_eq!((status, body["detail"]["code"].clone()), (409, json!("erro_grupo_orq_par_externo")));
    assert!(srv.groups.link("s3").await.unwrap().is_none());
    // Máquina própria agora entra pelo grupo entre máquinas; `lab` fora do peers.json recusa antes de gravar.
    for (name, peers) in [("s3", json!(["lab::x", "s0"])), ("s0", json!(["lab::x"]))] {
        let (status, body) = call(srv.addr, "POST", &format!("{name}/pair"), Some(&json!({"peers": peers})), OWNER).await;
        assert_eq!((status, body["detail"]["code"].clone()), (409, json!("erro_grupo_peer_nao_registrado")), "{name}");
    }
    assert!(srv.groups.link("s3").await.unwrap().is_none());
}

fn seed_outside(srv: &Server, local: &str, alias: &str, peer: &str, address: &str) {
    use hangar_server::share::pairs::ExternalPair;
    use hangar_server::share::store::Kind;
    let (s, _) = srv.share.store.create_redeemed(local, Some("t:1".into()), Kind::Pair).unwrap();
    srv.share.pairs.add(ExternalPair { share_id: s.id, local_session: local.into(), alias: alias.into(), peer_owner: alias.into(),
        peer_session: peer.into(), peer_address: address.into(), peer_token: format!("tok-{alias}-{}", "t".repeat(30)), created_at: 1.0 }).unwrap();
}

fn write_group(srv: &Server, name: &str, peers: &[&str]) {
    std::fs::create_dir_all(&srv.pair).unwrap();
    std::fs::write(srv.pair.join(format!("{name}.json")), json!({"peers": peers, "task": "t", "gid": "abababab", "harness": {}}).to_string()).unwrap();
}

/// Aviso local num grupo com dois pares de fora: cada máquina de fora recebe uma vez, pela chave
/// do próprio par, com `session` para o Hangar antigo; os locais recebem como antes.
#[tokio::test(flavor = "multi_thread")]
async fn group_notice_reaches_each_outside_pair_once() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 3).await;
    let (ana, ana_base) = crate::share_pair_routes::other_machine().await;
    let (bia, bia_base) = crate::share_pair_routes::other_machine().await;
    seed_outside(&srv, "s0", "pc-ana", "Y", &ana_base);
    seed_outside(&srv, "s1", "pc-bia", "W", &bia_base);
    write_group(&srv, "s0", &["s1", "pc-ana::Y", "pc-bia::W"]);
    write_group(&srv, "s1", &["s0", "pc-ana::Y", "pc-bia::W"]);
    let (status, body) = call(srv.addr, "POST", "s0/group-message", Some(&json!({"text": "oi"})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"], Value::Null, "{body}");
    assert_eq!(input_hits(&srv.sink,&["s0", "s1", "s2"]), [0, 0, 0], "o aviso não acorda os daqui");
    assert_eq!(["s0", "s1", "s2"].map(|name| held(&srv, name)), [vec![], vec!["[grupo: s0] oi".to_owned()], vec![]]);
    for (other, session, alias) in [(&ana, "Y", "pc-ana"), (&bia, "W", "pc-bia")] {
        let calls = other.calls();
        assert_eq!(calls.len(), 1, "{alias}: {calls:?}");
        assert_eq!(calls[0]["path"], "/api/pair/message");
        let mut body = calls[0]["body"].clone();
        assert!(body.as_object_mut().unwrap().remove("notice").is_some_and(|n| n.as_str().is_some_and(|n| !n.is_empty())), "{body}");
        assert_eq!(body, json!({"text": "oi", "from": "s0", "group": true, "session": session}));
        assert_eq!(calls[0]["auth"], json!(format!("Bearer tok-{alias}-{}", "t".repeat(30))));
    }
}

/// Dois pares com a mesma máquina: um POST por par (os grupos de lá podem ser outros), todos com
/// o mesmo `notice`, que o outro lado usa para não entregar duas vezes à mesma sessão.
#[tokio::test(flavor = "multi_thread")]
async fn group_notice_to_two_pairs_of_one_machine_carries_one_notice_id() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 3).await;
    let (ana, ana_base) = crate::share_pair_routes::other_machine().await;
    seed_outside(&srv, "s0", "pc-ana", "Y", &ana_base);
    seed_outside(&srv, "s1", "pc-ana", "Z", &ana_base);
    write_group(&srv, "s0", &["s1", "pc-ana::Y", "pc-ana::Z"]);
    write_group(&srv, "s1", &["s0", "pc-ana::Y", "pc-ana::Z"]);
    let (status, body) = call(srv.addr, "POST", "s0/group-message", Some(&json!({"text": "oi"})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    let calls = ana.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0]["body"]["notice"].is_string(), "{calls:?}");
    assert_eq!(calls[0]["body"]["notice"], calls[1]["body"]["notice"]);
}

/// Recado vindo de fora não volta a ser espalhado como aviso de grupo.
#[tokio::test(flavor = "multi_thread")]
async fn group_notice_refuses_outside_header() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let (ana, ana_base) = crate::share_pair_routes::other_machine().await;
    seed_outside(&srv, "s0", "pc-ana", "Y", &ana_base);
    write_group(&srv, "s0", &["s1", "pc-ana::Y"]);
    write_group(&srv, "s1", &["s0", "pc-ana::Y"]);
    let (status, body) = call(srv.addr, "POST", "s0/group-message", Some(&json!({"text": "  [de fora: pc-ana::Y] oi"})), OWNER).await;
    assert_eq!((status, body["detail"]["code"].clone()), (400, json!("erro_group_message_resposta")));
    assert!(ana.calls().is_empty());
    assert_eq!(input_hits(&srv.sink,&["s0", "s1"]), [0, 0]);
}

/// BRG-10/PAIR-12: corpo que o Rust não aceita é 422 com código daqui, nunca repasse ao Python.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_field_is_422_without_python() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    for (path, body) in [("s0/pair", json!({"peers": ["s1"], "bogus": 1})), ("s0/group-message", json!({"texto": "x"})),
        ("s0/pair-remote", json!({"initiator": 1})), ("s0/unpair-remote", json!({}))] {
        let (status, body) = call(srv.addr, "POST", path, Some(&body), OWNER).await;
        assert_eq!((status, body["detail"]["code"].clone()), (422, json!("erro_corpo_invalido")), "{path}");
    }
    assert!(!srv.pair.join("s0.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn surrogate_task_is_422() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let resp = client().post(format!("http://{}/api/sessions/s0/pair", srv.addr)).bearer_auth(OWNER)
        .header("content-type", "application/json").body(r#"{"peers": ["s1"], "task": "meio \ud83d emoji"}"#).send().await.unwrap();
    let status = resp.status().as_u16();
    let body: Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
    assert_eq!((status, body["detail"]["code"].clone()), (422, json!("erro_corpo_invalido")));
    assert!(!srv.pair.join("s0.json").exists());
}

/// R1-13 (`_forget` + `_invalidate_lists`): fechada pelo convidado com conta (antes ia ao Python), a lista
/// esquece a conversa que guardava para o nome; o pane de mesmo nome que segue no multiplexador falso
/// (uma sessão nova) não a herda.
#[tokio::test(flavor = "multi_thread")]
async fn delete_r1_13_the_list_forgets_the_closed_name() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server_unowned(dir.path(), 1).await;
    let old = dir.path().join("velha.jsonl");
    std::fs::write(&old, "").unwrap();
    let old = old.to_string_lossy().into_owned();
    srv.list.seed("s0", &old);
    let jsonl = |found: Option<(hangar_api::session::SessionRow, Option<u32>)>| found.and_then(|(row, _)| row.jsonl);
    assert_eq!(jsonl(srv.list.discovered_session("s0").await.ok().flatten()).as_deref(), Some(old.as_str()));
    crate::session_close_by_name::guest_owns(dir.path(), "s0");
    let (status, body) = call(srv.addr, "DELETE", "s0", None, GUEST).await;
    assert_eq!((status, body), (200, json!({"ok": true, "warning": null})));
    let after = jsonl(srv.list.discovered_session("s0").await.ok().flatten());
    assert!(after.is_some_and(|path| path != old), "a sessão nova com o nome não herda a conversa da fechada");
}

/// R1-18 (`test_orq_readonly.py`, `forwarded.rs`) e decisão 3: o orquestrador com execução viva não fecha
/// por `DELETE`, nem pelo dono nem pelo convidado com conta (antes o guarda só valia para o dono): 409
/// `erro_sessao_orq` com o texto do guarda, nada morre e o Python não recebe nada.
#[tokio::test(flavor = "multi_thread")]
async fn delete_r1_18_live_orchestrator_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server_unowned(dir.path(), 1).await;
    orchestrators(&srv, &json!(["g1-orq"]));
    crate::session_close_by_name::guest_owns(dir.path(), "g1-orq");
    for token in [GUEST, OWNER] {
        let (status, body) = call(srv.addr, "DELETE", "g1-orq", None, token).await;
        assert_eq!((status, body), (409, json!({"detail": {"code": "erro_sessao_orq", "params": {},
            "msg": "o orquestrador não recebe mensagens; fale com o árbitro"}})), "{token}");
    }
    assert_eq!(list_support::calls(dir.path(), "kill-session"), 0);
}

/// R1-11 (`test_close_with_an_unreadable_sidecar_still_leaves_and_journals`,
/// `test_close_of_a_session_without_group_never_asks_the_bridge`): o sidecar de grupo que existe e não se
/// lê não segura o fechamento (a saída roda e o trata como sem grupo) e vai ao diário
/// (`grupos.sidecar_ilegivel`); a sessão sem grupo fecha sem aviso, sem linha de grupo no diário e sem
/// arquivo de grupo novo.
#[tokio::test(flavor = "multi_thread")]
async fn delete_r1_11_an_unreadable_group_sidecar_still_closes_and_goes_to_the_diary() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server_unowned(dir.path(), 2).await;
    std::fs::create_dir_all(&srv.pair).unwrap();
    std::fs::write(srv.pair.join("s0.json"), "{torto").unwrap();
    let (status, body) = call(srv.addr, "DELETE", "s0", None, OWNER).await;
    assert_eq!((status, body), (200, json!({"ok": true, "warning": null})));
    let journaled = |name: &str| srv.python.diag().iter().any(|l| l["evento"] == "rust.grupos_sidecar_ilegivel" && l["sessao"] == name);
    // A linha é pedida antes da resposta e gravada em segundo plano: `flush` espera as gravações pedidas.
    flushed(&srv.diag).await;
    assert!(journaled("s0"), "{:?}", srv.python.diag());
    let (status, body) = call(srv.addr, "DELETE", "s1", None, OWNER).await;
    assert_eq!((status, body), (200, json!({"ok": true, "warning": null})));
    flushed(&srv.diag).await;
    assert!(!journaled("s1"), "sem grupo, nada de grupo no diário");
    assert!(!srv.pair.join("s1.json").exists(), "nenhum arquivo de grupo nasce");
    assert_eq!(list_support::calls(dir.path(), "kill-session"), 2, "as duas fecharam");
}

/// BRG-25, R1.3-7/8/10, R1-09/R1-10/R1-11: sessão sem entrada aqui (pane Claude que o Rust não adotou)
/// fecha no Rust pelo nome, sai do grupo daqui e guarda o nome fechado pela conversa da lista, sem passar
/// pelo Python; a pergunta aberta dela não fica para uma sessão futura com a mesma conversa.
#[tokio::test(flavor = "multi_thread")]
async fn repassed_close_leaves_the_group_r1_3() {
    let dir = tempfile::tempdir().unwrap();
    // Sem entrada no Rust: com o cano falso aberto, quem fecharia seria a sessão sem terminal do dublê.
    let srv = server_unowned(dir.path(), 3).await;
    write_group(&srv, "s0", &["s1", "s2"]);
    write_group(&srv, "s1", &["s0", "s2"]);
    write_group(&srv, "s2", &["s0", "s1"]);
    let claude = dir.path().join("home/.claude");
    let jsonl = claude.join("projects").join(hangar_workspace::worktrees::sanitize_cwd(dir.path().join("w0").to_str().unwrap()))
        .join("00000000-0000-0000-0000-000000000000.jsonl");
    let ask = claude.join(".hangar-askq/00000000-0000-0000-0000-000000000000.json");
    std::fs::create_dir_all(ask.parent().unwrap()).unwrap();
    std::fs::write(&ask, "{}").unwrap();
    let (status, _) = call(srv.addr, "DELETE", "s0", None, OWNER).await;
    assert_eq!(status, 200);
    assert_eq!(list_support::calls(dir.path(), "kill-session"), 1, "o Rust fecha o pane");
    let names = std::fs::read(claude.join("closed-sessions.json")).ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()).unwrap_or(Value::Null);
    let real = std::fs::canonicalize(&jsonl).map_or_else(|_| jsonl.to_string_lossy().into_owned(), |p| p.to_string_lossy().into_owned());
    assert_eq!(names[real.as_str()]["name"], "s0", "{names}");
    assert!(!ask.exists(), "pergunta aberta apagada");
    assert!(!srv.pair.join("s0.json").exists(), "quem fechou saiu");
    assert_eq!(srv.groups.link("s1").await.unwrap().unwrap().peers, ["s2"]);
    assert_eq!(srv.groups.link("s2").await.unwrap().unwrap().peers, ["s1"]);
}

/// PAIR-24/47: `orq` sem companheiro cria o grupo de um; quem entra depois herda a marca e o grupo
/// `orq` não recebe protocolo.
#[tokio::test(flavor = "multi_thread")]
async fn orq_pair_without_peer_creates_a_group_of_one_without_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let (status, body) = call(srv.addr, "POST", "s0/pair", Some(&json!({"orq": true})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    let arb = srv.groups.link("s0").await.unwrap().unwrap();
    assert!(arb.orq && arb.peers.is_empty());
    let (status, body) = call(srv.addr, "POST", "s1/pair", Some(&json!({"peer": "s0"})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert!(srv.groups.link("s1").await.unwrap().unwrap().orq);
    assert_eq!(input_hits(&srv.sink,&["s0", "s1"]), [0, 0]);
}

/// Contrato ausente é vazio (como no Python); ilegível é 500 com código, nunca "vazio".
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_contract_is_500_with_code() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    assert_eq!(call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await.0, 200);
    let (status, body) = call(srv.addr, "GET", "s0/pair/contract", None, OWNER).await;
    assert_eq!((status, body["content"].clone()), (200, json!("")), "{body}");
    let gid = srv.groups.link("s0").await.unwrap().unwrap().gid;
    std::fs::create_dir_all(srv.groups.contract_path(&gid)).unwrap();
    let (status, body) = call(srv.addr, "GET", "s0/pair/contract", None, OWNER).await;
    assert_eq!((status, body["detail"]["code"].clone(), body["detail"]["params"]["detalhe"].clone()),
        (500, json!("erro_grupo_indisponivel"), json!("groups_contract_unreadable")), "{body}");
}

/// O acesso de quem é de fora ao membro novo que não grava aparece na resposta, com código.
#[tokio::test(flavor = "multi_thread")]
async fn outside_grant_failure_is_a_coded_warning() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    seed_outside(&srv, "s0", "pc-ana", "Y", "https://a.tail.ts.net:8443");
    srv.groups.external_link("s0", "pc-ana::Y", Default::default(), ["pc-ana::Y".to_owned()].into()).await.unwrap();
    // Convite revogado com o registro do par ainda no disco: dar o acesso falha.
    let id = srv.share.pairs.all()[0].share_id.clone();
    srv.share.store.revoke(&id).unwrap();
    let (status, body) = call(srv.addr, "POST", "s1/pair", Some(&json!({"peers": ["s0"]})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"]["code"], "erro_grupo_acesso_externo_falhou", "{body}");
}

/// Grupo de uma máquina: a leitura traz o `mtime` e a dona, e gravar com esse `mtime` passa.
#[tokio::test(flavor = "multi_thread")]
async fn local_contract_read_then_write_with_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    assert_eq!(call(srv.addr, "POST", "s0/pair", Some(&json!({"peers": ["s1"]})), OWNER).await.0, 200);
    let gid = srv.groups.link("s0").await.unwrap().unwrap().gid;
    std::fs::write(srv.groups.contract_path(&gid), "antes\n").unwrap();
    let (status, read) = call(srv.addr, "GET", "s0/pair/contract", None, OWNER).await;
    assert_eq!((status, read["content"].clone(), read["owner"].clone()), (200, json!("antes\n"), json!("casa")), "{read}");
    assert!(read["mtime"].is_string(), "{read}");
    let (status, body) = call(srv.addr, "PUT", "s0/pair/contract", Some(&json!({"content": "depois\n", "mtime": read["mtime"]})), OWNER).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(std::fs::read_to_string(srv.groups.contract_path(&gid)).unwrap(), "depois\n");
}
