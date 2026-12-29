//! Rotas da lista do dono no Rust (`GET /api/sessions` e `/api/sessions/events`): um produtor por
//! servidor, `list_error` uma vez na transição, `nav` uma vez por cliente, retrato de até 2 s fresco
//! depois de invalidação, 503 com código e convidado com o Python. O multiplexador é um script que
//! conta as chamadas e recusa enquanto existir o arquivo `fail`.
#![cfg(unix)]
use crate::fake;
use crate::list_support;

use fake::{Events, OWNER, client, next_named};
use hangar_server::list::hub::HeadlessSource;
use list_support::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Cinco listas abertas pagam a varredura de uma: o produtor é do servidor, não da conexão.
#[tokio::test(flavor = "multi_thread")]
async fn one_producer_for_many_clients() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    srv.list.set_tick(Duration::from_millis(80));
    let mut streams = Vec::new();
    for _ in 0..5 {
        streams.push(open(srv.addr).await);
    }
    for es in &mut streams {
        let ev = next_named(es, "sessions").await;
        assert_eq!(names(&serde_json::from_str(&ev.data).unwrap()), ["s0", "s1"]);
    }
    let root = dir.path().to_path_buf();
    fake::wait_until(move || calls(&root, "list-panes") >= 3).await;
    let scans = calls(dir.path(), "list-panes");
    assert!((3..=10).contains(&scans), "uma varredura por tique, não por cliente: {scans}");
    drop(streams);
    let list = srv.list.clone();
    fake::wait_until(move || list.owner_clients_count() == 0).await;
    let after = calls(dir.path(), "list-panes");
    // Aguarda um tique completo sem clientes (usando o próprio `timeout` sobre pending) e confere 0 varreduras extras.
    let _ = tokio::time::timeout(Duration::from_millis(250), std::future::pending::<()>()).await;
    assert_eq!(calls(dir.path(), "list-panes"), after, "sem cliente, o produtor para");
}

/// Aplica o quadro `sessions` seguinte como o app: a diferença vale sobre o retrato que ele tem. Devolve o `base`.
async fn apply_next(es: &mut Events, seq: &mut String, rows: &mut Vec<Value>) -> Option<String> {
    let frame: Value = serde_json::from_str(&next_named(es, "sessions").await.data).unwrap();
    let sent = frame["rows"].as_array().unwrap();
    let base = frame["base"].as_str().map(str::to_owned);
    if let Some(base) = &base {
        assert_eq!(base, seq, "diferença sobre outro retrato");
        assert_eq!(frame["removed"], json!([]));
        for row in sent {
            *rows.iter_mut().find(|old| old["name"] == row["name"]).unwrap() = row.clone();
        }
    } else {
        *rows = sent.clone();
    }
    *seq = frame["seq"].as_str().unwrap().to_owned();
    base
}

/// A lista ao vivo parte do retrato que o `GET` entregou e, com `list_delta=1`, segue só com o que muda.
#[tokio::test(flavor = "multi_thread")]
async fn the_live_list_continues_from_the_get() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    // Sem tela nem transcript, estas linhas não mudam entre uma rodada e outra: só a `s0` pode vir na diferença.
    let hl = dir.path().join("home/.hangar/claude-headless");
    std::fs::create_dir_all(&hl).unwrap();
    let still = ["h0", "h1", "h2", "h3"];
    for name in still {
        std::fs::write(hl.join(format!("{name}.json")), json!({"name": name, "session_id": format!("sid-{name}"),
            "cwd": dir.path(), "key": format!("k{name}")}).to_string()).unwrap();
    }
    srv.list.set_runtime(Arc::new(Runtime(still.iter().map(|name| (format!("k{name}"),
        json!({"view": {"alive": true, "public_state": {"state": "idle"}}}))).collect())));
    let read = |query: &str| client().get(format!("http://{}/api/sessions{query}", srv.addr)).bearer_auth(OWNER).send();
    assert!(!read("").await.unwrap().headers().contains_key("x-hangar-list-rev"), "quem não pede não ocupa vaga");
    let got = read("?list_delta=1").await.unwrap();
    let mut seq = got.headers()["x-hangar-list-rev"].to_str().unwrap().to_owned();
    let mut rows: Vec<Value> = serde_json::from_str(&got.text().await.unwrap()).unwrap();
    let url = format!("http://{}/api/sessions/events?token={OWNER}&list_delta=1&list_rev={seq}", srv.addr);
    let mut es = fake::sse(client().get(url).send().await.unwrap());
    let rev = seq.clone();
    assert_eq!(apply_next(&mut es, &mut seq, &mut rows).await, Some(rev), "o primeiro quadro continua o retrato do GET");
    let changed = rows.iter().position(|row| row["name"] == "s0").unwrap();
    write_marker(dir.path(), 0, "working");
    tokio::time::timeout(Duration::from_secs(15), async {
        while rows[changed]["state"] != "working" { apply_next(&mut es, &mut seq, &mut rows).await; }
    }).await.expect("a mudança não chegou em 15 s");
    let mut listed = names(&json!(rows)).into_iter().map(str::to_owned).collect::<Vec<_>>();
    listed.sort();
    assert_eq!(listed, ["h0", "h1", "h2", "h3", "s0"]);
    let mut whole = open(srv.addr).await;
    let whole: Value = serde_json::from_str(&next_named(&mut whole, "sessions").await.data).unwrap();
    assert_eq!(names(&whole), names(&json!(rows)), "quem não anuncia recebe o array inteiro");
}

/// Falha vira `list_error` uma vez; a volta reemite a mesma lista para limpar o erro na tela.
#[tokio::test(flavor = "multi_thread")]
async fn error_then_recovery_reemits_same_list() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let mut es = open(srv.addr).await;
    let mut first = next_named(&mut es, "sessions").await.data;
    std::fs::write(dir.path().join("fail"), "").unwrap();
    // Sob carga a captura do pane chega depois da primeira lista e a reemite com a linha de status:
    // a comparação é com a última lista antes do erro.
    let err = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let ev = fake::next_any(&mut es).await;
            match ev.event.as_str() {
                "sessions" => first = ev.data,
                "list_error" => break ev,
                _ => {}
            }
        }
    }).await.expect("list_error não chegou em 15 s");
    assert_eq!(serde_json::from_str::<Value>(&err.data).unwrap()["code"], "mux_unavailable");
    std::fs::remove_file(dir.path().join("fail")).unwrap();
    let again = tokio::time::timeout(Duration::from_secs(15), next_named(&mut es, "sessions"))
        .await.expect("lista recuperada não chegou em 15 s").data;
    // A captura assíncrona de `status_line` pode terminar só depois da recuperação sob carga.
    let without_status_line = |raw: &str| {
        let mut v: Value = serde_json::from_str(raw).unwrap();
        if let Some(items) = v.as_array_mut() {
            for item in items {
                if let Some(obj) = item.as_object_mut() {
                    obj.remove("status_line");
                }
            }
        }
        v
    };
    assert_eq!(without_status_line(&again), without_status_line(&first), "mesma lista, reemitida depois do erro");
    let python = srv.python.clone();
    fake::wait_until(move || python.diag().iter().any(|d| d["evento"] == "rust.list_failed" && d["codigo"] == "mux_unavailable")).await;
}

/// O Python não tem mais `/nav`: token errado recebe o 401 do Rust, que conta a falha.
#[tokio::test(flavor = "multi_thread")]
async fn nav_without_owner_token_is_refused_by_rust() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    for method in [reqwest::Method::POST, reqwest::Method::DELETE] {
        let r = client().request(method.clone(), format!("http://{}/api/sessions/s0/nav", srv.addr)).bearer_auth("errado")
            .json(&json!({"url": "127.0.0.1:5173/"})).send().await.unwrap();
        assert_eq!(r.status(), 401, "{method}");
        assert_eq!(r.json::<Value>().await.unwrap()["detail"]["code"], "erro_nao_autorizado", "{method}");
    }
}

/// O navegador pedido sai uma vez em cada lista aberta, nunca de novo no tique seguinte.
#[tokio::test(flavor = "multi_thread")]
async fn nav_once_per_client() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let mut a = open(srv.addr).await;
    // O pedido nasce no Rust, sem ir ao Python, e a lista aberta o recebe sem esperar o tique.
    let r = client().post(format!("http://{}/api/sessions/s0/nav", srv.addr)).bearer_auth(OWNER)
        .json(&json!({"url": "127.0.0.1:5173/"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let nav = next_named(&mut a, "nav").await;
    assert_eq!(serde_json::from_str::<Value>(&nav.data).unwrap(), json!({"name": "s0", "url": "http://127.0.0.1:5173/"}));
    let mut b = open(srv.addr).await;
    next_named(&mut b, "nav").await;
    let more = tokio::time::timeout(Duration::from_millis(3500), next_named(&mut a, "nav")).await;
    assert!(more.is_err(), "o mesmo pedido não sai duas vezes na mesma lista");
}

/// `GET` dentro de 2 s reaproveita o retrato; depois de invalidar, produz de novo.
#[tokio::test(flavor = "multi_thread")]
async fn get_after_invalidate_is_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!((status, names(&body)), (200, vec!["s0"]));
    get(srv.addr, OWNER).await;
    assert_eq!(calls(dir.path(), "list-panes"), 1, "retrato de até 2 s");
    srv.list.invalidate();
    get(srv.addr, OWNER).await;
    assert_eq!(calls(dir.path(), "list-panes"), 2, "invalidado não serve o de antes");
}

#[tokio::test(flavor = "multi_thread")]
async fn mux_unavailable_is_503() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    std::fs::write(dir.path().join("fail"), "").unwrap();
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!(status, 503);
    assert_eq!(body["detail"]["code"], "erro_mux_indisponivel");
    assert_eq!(body["detail"]["params"]["detalhe"], "mux_refused");
    let python = srv.python.clone();
    fake::wait_until(move || python.diag().iter().any(|d| d["evento"] == "rust.list_route_failed" && d["codigo"] == "mux_unavailable")).await;
}

/// Um registro de transferência que ninguém lê: `GET` e SSE servem a lista inteira, sem marcar quem não é dono dele.
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_transfer_record_does_not_take_the_list_down() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let store = dir.path().join("home/.hangar/conversation-transfers");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("11111111-1111-4111-8111-111111111111.json"), "{").unwrap();
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!((status, names(&body)), (200, vec!["s0"]));
    assert_eq!(body[0]["problema"], Value::Null);
    let mut es = open(srv.addr).await;
    let sent = next_named(&mut es, "sessions").await;
    assert_eq!(names(&serde_json::from_str(&sent.data).unwrap()), ["s0"]);
}

/// A pasta das transferências nunca lida depois da subida: a lista sai com o resto e o diário diz por quê.
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_transfer_dir_still_serves_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    std::fs::create_dir_all(dir.path().join("home/.hangar")).unwrap();
    // Arquivo no lugar da pasta: a leitura do diretório falha em qualquer sistema e usuário.
    std::fs::write(dir.path().join("home/.hangar/conversation-transfers"), "").unwrap();
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!((status, names(&body)), (200, vec!["s0"]));
    let python = srv.python.clone();
    fake::wait_until(move || python.diag().iter().any(|d| d["evento"] == "rust.list_transfers_unavailable" && d["codigo"] == "transfer_dir_unreadable")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_token_is_refused_without_python() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let refused = json!({"detail": {"code": "erro_nao_autorizado", "params": {}, "msg": "unauthorized"}});
    assert_eq!(get(srv.addr, "convidado").await, (401, refused.clone()));
    let resp = client().get(format!("http://{}/api/sessions/events?token=convidado", srv.addr)).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 401);
    assert_eq!(resp.json::<Value>().await.unwrap(), refused);
    let resp = client().post(format!("http://{}/api/sessions", srv.addr)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 422, "criar sessão sem corpo é recusado no Rust");
    assert_eq!(calls(dir.path(), "list-panes"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_from_owner_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    std::fs::write(dir.path().join("home/.claude/guests.json"), json!({"guests": [{"id": "g", "name": "ana", "token_hash": "h",
        "root": "/", "owner_sees": false}], "sessions": {"s1": {"guest": "g", "life": null}}}).to_string()).unwrap();
    let (_, body) = get(srv.addr, OWNER).await;
    assert_eq!(names(&body), ["s0"]);
    let mut es = open(srv.addr).await;
    let ev = next_named(&mut es, "sessions").await;
    assert_eq!(names(&serde_json::from_str(&ev.data).unwrap()), ["s0"]);
}

/// A lista de Claude sai servida e sem aviso na linha.
#[tokio::test(flavor = "multi_thread")]
async fn facts_down_keeps_the_list_without_a_row_warning() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let mut es = open(srv.addr).await;
    let ok: Value = serde_json::from_str(&next_named(&mut es, "sessions").await.data).unwrap();
    assert_eq!(ok[0]["problema"], Value::Null);
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!((status, names(&body)), (200, vec!["s0"]));
    assert_eq!(body[0]["problema"], Value::Null, "sem aviso na linha");
}

struct Runtime(BTreeMap<String, Value>);

impl HeadlessSource for Runtime {
    fn snapshots(&self) -> futures_util::future::BoxFuture<'_, BTreeMap<String, Value>> {
        Box::pin(async move { self.0.clone() })
    }
}

/// Sessão sem terminal: com o runtime de pé, o estado vem do retrato dele (pela chave da sessão),
/// sem `list_runtime_absent`; erro durável do ator aparece na linha como `runtime_falhou`, como no chat; o
/// retrato que não veio marca `list_runtime_unavailable`, que é diagnóstico e não sai na lista.
#[tokio::test(flavor = "multi_thread")]
async fn headless_rows_take_the_runtime_state() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 0).await;
    let hl = dir.path().join("home/.hangar/claude-headless");
    std::fs::create_dir_all(&hl).unwrap();
    for (name, key) in [("h0", "kh0"), ("h1", "kh1"), ("h2", "kh2")] {
        std::fs::write(hl.join(format!("{name}.json")), json!({"name": name, "session_id": format!("sid-{name}"),
            "cwd": dir.path(), "key": key}).to_string()).unwrap();
    }
    srv.list.set_runtime(Arc::new(Runtime(BTreeMap::from([
        ("kh0".into(), json!({"view": {"alive": true, "public_state": {"state": "working", "label": "pensando"}}})),
        ("kh1".into(), json!({"error": "queue_io"})),
        ("kh2".into(), json!({"error": "runtime_live_unavailable"})),
    ]))));
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!(status, 200);
    let row = |n: &str| body.as_array().unwrap().iter().find(|r| r["name"] == n).unwrap().clone();
    assert_eq!((row("h0")["state"].clone(), row("h0")["problema"].clone()), (json!("working"), Value::Null));
    assert_eq!(row("h1")["problema"], "runtime_falhou");
    assert_eq!(row("h2")["problema"], Value::Null);
}

/// Marcador escrito sai na lista sem esperar o tique, e sem rodar nova descoberta.
#[tokio::test(flavor = "multi_thread")]
async fn marker_change_publishes_without_tick() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    // Tique de 30 s: qualquer resposta dentro do teto de 5 s prova publicação pelo observador de arquivo.
    srv.list.set_tick(Duration::from_secs(30));
    let mut es = open(srv.addr).await;
    next_named(&mut es, "sessions").await;
    let scans = calls(dir.path(), "list-panes");
    for state in ["working", "idle", "working", "idle", "working"] {
        write_marker(dir.path(), 0, state);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let rows: Value = serde_json::from_str(&next_named(&mut es, "sessions").await.data).unwrap();
                if rows.as_array().unwrap().iter().any(|r| r["name"] == "s0" && r["state"] == state) {
                    break;
                }
            }
        }).await.unwrap_or_else(|_| panic!("marcador '{state}' não publicou sem esperar o tique de 30 s"));
    }
    assert_eq!(calls(dir.path(), "list-panes"), scans, "a escrita não roda a descoberta");
}

/// Rajada de escritas vira menos publicações que arquivos, sem esperar o tique nem re-varrer panes.
#[tokio::test(flavor = "multi_thread")]
async fn burst_of_writes_coalesces() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 10).await;
    srv.list.set_tick(Duration::from_secs(30));
    let mut es = open(srv.addr).await;
    next_named(&mut es, "sessions").await;
    let scans = calls(dir.path(), "list-panes");
    for state in ["working", "idle", "working"] {
        write_markers(dir.path(), 10, state);
        let published = tokio::time::timeout(Duration::from_secs(5), async {
            let mut count = 0usize;
            loop {
                let rows: Value = serde_json::from_str(&next_named(&mut es, "sessions").await.data).unwrap();
                count += 1;
                if rows.as_array().unwrap().iter().all(|r| r["state"] == state) { break count; }
            }
        }).await.unwrap_or_else(|_| panic!("rajada '{state}' não publicou sem esperar o tique de 30 s"));
        assert!(published < 10, "rajada saiu em {published} publicações (uma por arquivo seriam 10)");
    }
    assert_eq!(calls(dir.path(), "list-panes"), scans, "a rajada não roda a descoberta");
}

/// Só o sidecar de grupo de `s1` muda: sem o `pair_*` na assinatura a lista ficava com o selo velho.
#[tokio::test(flavor = "multi_thread")]
async fn pair_change_alone_reemits_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let mut es = open(srv.addr).await;
    let first: Value = serde_json::from_str(&next_named(&mut es, "sessions").await.data).unwrap();
    assert_eq!(first[1]["pair_peers"], Value::Null);
    let pair = dir.path().join("home/.claude/.hangar-pair");
    std::fs::create_dir_all(&pair).unwrap();
    std::fs::write(pair.join("s1.json"), json!({"peers": ["s0"], "task": "T", "gid": "g1"}).to_string()).unwrap();
    let again: Value = tokio::time::timeout(Duration::from_millis(3500), next_named(&mut es, "sessions")).await
        .map(|ev| serde_json::from_str(&ev.data).unwrap()).expect("a lista não reemitiu");
    assert_eq!((again[1]["pair_peers"].clone(), again[1]["pair_gid"].clone()), (json!(["s0"]), json!("g1")));
    std::fs::remove_file(pair.join("s1.json")).unwrap();
    let gone: Value = tokio::time::timeout(Duration::from_millis(3500), next_named(&mut es, "sessions")).await
        .map(|ev| serde_json::from_str(&ev.data).unwrap()).expect("a lista não reemitiu a saída");
    assert_eq!(gone[1]["pair_peers"], Value::Null);
}


/// Grupo `s0`+`s1` com dois pares de fora ancorados em `s0`: o de `ana` em acesso completo, o de
/// `bia` em ver e recado. `s1` entrou depois (agente): ganhou só "ver" do par de `ana`.
fn two_outside_pairs(srv: &Server) -> (Arc<hangar_server::share::ShareState>, String) {
    use hangar_server::share::{pairs::ExternalPair, store::Kind};
    let dirs = srv.list.env().dirs.clone().unwrap();
    let share = hangar_server::share::from_env(Some(dirs.home.join("shares.json")), Some(&dirs), "tmux".into(), None).unwrap();
    let pair = dirs.claude.join(".hangar-pair");
    std::fs::create_dir_all(&pair).unwrap();
    let peers = ["s0", "s1", "ana::X", "bia::Y"];
    for me in ["s0", "s1"] {
        let others: Vec<&str> = peers.iter().copied().filter(|p| *p != me).collect();
        std::fs::write(pair.join(format!("{me}.json")), json!({"peers": others, "gid": "g1", "task": "T"}).to_string()).unwrap();
    }
    let mut roots = Vec::new();
    for (alias, session, anchor) in [("ana", "X", Kind::Share), ("bia", "Y", Kind::Pair)] {
        let (root, _) = share.store.create_redeemed("s0", Some("k:s0".into()), Kind::Pair).unwrap();
        share.store.grant(&root.id, "s0", Some("k:s0".into()), anchor).unwrap();
        share.store.grant(&root.id, "s1", Some("k:s1".into()), Kind::Pair).unwrap();
        share.pairs.add(ExternalPair { share_id: root.id.clone(), local_session: "s0".into(), alias: alias.into(),
            peer_owner: alias.to_uppercase(), peer_session: session.into(), peer_address: format!("https://{alias}.ts.net:8443"),
            peer_token: "tok".into(), created_at: 1.0 }).unwrap();
        roots.push(root.id);
    }
    srv.list.set_shares(share.clone());
    (share, roots.remove(0))
}

fn outside(alias: &str, session: &str, level: &str, pending: bool) -> Value {
    json!({"alias": alias, "owner": alias.to_uppercase(), "session": session,
        "address": format!("https://{alias}.ts.net:8443"), "level": level, "pending": pending, "requested": false})
}

/// Todo membro local leva todos os pares de fora do grupo, cada um com o nível dele; o membro posto
/// por agente sob um par em acesso completo fica pendente até o "Liberar", que reemite a lista.
#[tokio::test(flavor = "multi_thread")]
async fn rows_carry_every_outside_pair_with_level_and_pending() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    let (share, ana) = two_outside_pairs(&srv);
    let mut es = open(srv.addr).await;
    let rows: Value = serde_json::from_str(&next_named(&mut es, "sessions").await.data).unwrap();
    assert_eq!(rows[0]["pair_externals"], json!([outside("ana", "X", "full", false), outside("bia", "Y", "view", false)]));
    assert_eq!(rows[1]["pair_externals"], json!([outside("ana", "X", "view", true), outside("bia", "Y", "view", false)]));
    // O campo antigo continua com o primeiro par, no formato de antes.
    for i in 0..2 {
        assert_eq!(rows[i]["pair_external"], json!({"alias": "ana", "owner": "ANA", "session": "X"}));
    }
    share.store.grant(&ana, "s1", Some("k:s1".into()), hangar_server::share::store::Kind::Share).unwrap();
    let again: Value = tokio::time::timeout(Duration::from_millis(3500), next_named(&mut es, "sessions")).await
        .map(|ev| serde_json::from_str(&ev.data).unwrap()).expect("o Liberar não reemitiu a lista");
    assert_eq!(again[1]["pair_externals"][0], outside("ana", "X", "full", false));
}

/// O histórico sai da descoberta do Rust, sem perguntar ao Python qual é a conversa nem pedir a ele a
/// reabertura da sessão em erro (é do registro do Rust).
#[tokio::test(flavor = "multi_thread")]
async fn history_comes_from_the_rust_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 1).await;
    let r = client().get(format!("http://{}/api/sessions/s0/history", srv.addr)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let evs: Vec<Value> = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(evs.iter().map(|e| e["text"].as_str().unwrap_or_default()).collect::<Vec<_>>(), ["linha 0"]);
    assert_eq!(srv.python.info_calls(), 0);
}

fn write_fed_sidecar(home: &std::path::Path, owner: &str) {
    let pair = home.join("home/.claude/.hangar-pair");
    std::fs::create_dir_all(&pair).unwrap();
    let sidecar = json!({"peers": ["s0"], "task": "T", "gid": "g1", "fed": {"owner": owner, "local": false, "version": 1}});
    std::fs::write(pair.join("s1.json"), sidecar.to_string()).unwrap();
}

/// A máquina dona do grupo vem do `fed.owner` do sidecar; sem grupo entre máquinas, o campo não vai.
#[tokio::test(flavor = "multi_thread")]
async fn row_carries_pair_owner() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    write_fed_sidecar(dir.path(), "casa");
    srv.list.invalidate();
    let (status, body) = get(srv.addr, OWNER).await;
    assert_eq!(status, 200);
    let row = |n: &str| body.as_array().unwrap().iter().find(|r| r["name"] == n).unwrap().clone();
    assert_eq!(row("s1")["pair_owner"], "casa");
    assert!(row("s0").get("pair_owner").is_none(), "sem `fed`, sem campo: {}", row("s0"));
}

/// Só a dona muda: sem `pair_owner` na assinatura a lista ficava com a máquina velha.
#[tokio::test(flavor = "multi_thread")]
async fn list_reemits_when_only_the_owner_changes() {
    let dir = tempfile::tempdir().unwrap();
    let srv = server(dir.path(), 2).await;
    write_fed_sidecar(dir.path(), "casa");
    let mut es = open(srv.addr).await;
    let mut next = async || -> Value {
        tokio::time::timeout(Duration::from_secs(15), next_named(&mut es, "sessions")).await
            .map(|ev| serde_json::from_str(&ev.data).unwrap()).expect("a lista não reemitiu")
    };
    let mut rows = next().await;
    while rows[1]["pair_owner"] != "casa" { rows = next().await; }
    write_fed_sidecar(dir.path(), "lab");
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if next().await[1]["pair_owner"] == "lab" { break; }
        }
    }).await.expect("a lista não reemitiu com pair_owner = lab");
}
