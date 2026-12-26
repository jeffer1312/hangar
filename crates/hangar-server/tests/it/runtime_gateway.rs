use hangar_server::runtime::gateway::RuntimeRegistry;
use std::sync::Arc;

#[tokio::test]
async fn terminal_opens_without_cano_and_fences_generation() {
    use hangar_server::{terminal_facts::{TerminalMetadata,TerminalTarget,agent_birth},terminal_input::TerminalBinding};
    let dir=tempfile::tempdir().unwrap();
    // Ligado aos hubs como o servidor monta: fechar a vida do terminal esquece a cota pelo hub.
    let registry=crate::runtime_open::with_hubs(RuntimeRegistry::new("instance-test".into()));
    let pid=std::process::id();
    let value=registry.open_terminal(TerminalTarget {key:"key".into(),generation:1,name:"session".into(),
        binding:TerminalBinding {name:"session".into(),pane:"%1".into(),conversation:"sid".into(),generation:1,created:1,mux_argv:vec!["fake".into()],windows:false,clipboard_lock_path:None},
        metadata:TerminalMetadata {config_dir:dir.path().into(),agent_pid:pid,agent_birth:agent_birth(pid).unwrap(),legacy_import_after:None,fingerprint:"fixture-life".into(),origin:"uds:fixture".into()},
        lease_path:dir.path().join("lease"),state_path:dir.path().join("state"),projection_dir:dir.path().join("projection"),transcript:dir.path().join("chat.jsonl"),created:0.0,plugin_key:None}).await.unwrap();
    assert_eq!(value["state"]["view"]["terminal"],true); assert!(value["state"]["view"].get("public_state").is_none());
    assert!(registry.handle("key",1).await.is_err());
    let readonly=registry.terminal_target("session").await.unwrap().unwrap();assert_eq!(readonly.binding.conversation,"sid");
    assert_eq!(registry.interaction_binding_readonly("session").await.unwrap().generation,1);
    assert_eq!(registry.claude_info("session").await.unwrap().session_key,"sid","chave do hub é a conversa, não a do runtime");
    assert_eq!(registry.list_snapshots_readonly().await["key"]["error"],"runtime_live_unavailable","sem Published não inventa estado parado");
    assert_eq!(registry.close("key",2).await.unwrap_err().code,"runtime_generation");
    assert!(hangar_server::runtime::queue::acquire_lease(&dir.path().join("lease")).is_err());
    registry.close("key",1).await.unwrap();
    drop(crate::lease_when_free(&dir.path().join("lease")));
}

/// Registro com um cano Claude falso que só aceita entradas; a política aponta para uma porta fechada.
async fn opened(dir:&std::path::Path) -> (Arc<RuntimeRegistry>,serde_json::Value,tokio::task::JoinHandle<()>) {
    opened_with(dir,"",tokio::sync::mpsc::unbounded_channel().0).await
}

/// O mesmo registro de `opened`, com o cano falso devolvendo cada linha que recebe.
async fn opened_recording(dir:&std::path::Path) -> (Arc<RuntimeRegistry>,tokio::sync::mpsc::UnboundedReceiver<String>,tokio::task::JoinHandle<()>) {
    let (lines,received) = tokio::sync::mpsc::unbounded_channel();
    let (registry,_,cano) = opened_with(dir,"",lines).await;
    (registry,received,cano)
}

/// `extra` sai logo depois do retrato, na mesma escrita; `lines` recebe o que o ator manda.
async fn opened_with(dir:&std::path::Path,extra:&str,lines:tokio::sync::mpsc::UnboundedSender<String>) -> (Arc<RuntimeRegistry>,serde_json::Value,tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let snapshot = serde_json::json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
        "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
    let greeting = format!("{snapshot}\n{extra}");
    let cano = tokio::spawn(async move {
        let (stream,_) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut header = String::new(); reader.read_line(&mut header).await.unwrap();
        reader.get_mut().write_all(greeting.as_bytes()).await.unwrap();
        let mut raw = String::new();
        while reader.read_line(&mut raw).await.unwrap_or(0) > 0 { let _ = lines.send(std::mem::take(&mut raw)); }
    });
    let registry = crate::runtime_open::registry().await;
    let ready = registry.open(crate::runtime_open::target(dir,format!("tcp:{address}"),true)).await.unwrap();
    (registry,ready,cano)
}

/// A primeira linha recebida pelo cano que traz um dos textos, até o prazo.
async fn first_written(lines:&mut tokio::sync::mpsc::UnboundedReceiver<String>,texts:&[&str],within:std::time::Duration) -> Option<String> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let line = tokio::time::timeout_at(deadline,lines.recv()).await.ok()??;
        // A fila entrega em lote: vários textos na mesma linha, e quem vem antes é o que aparece antes nela.
        if let Some((_,text)) = texts.iter().filter_map(|text|line.find(*text).map(|at|(at,*text))).min() { return Some(text.to_owned()); }
    }
}

#[tokio::test]
async fn a_queue_held_by_the_usage_limit_delivers_nothing_until_let_go() {
    use hangar_server::runtime::{gateway::LimitHit,protocol::UsageLimit,queue::Action};
    let dir = tempfile::tempdir().unwrap();
    let (registry,mut lines,cano) = opened_recording(dir.path()).await;
    let (sink,_hits) = tokio::sync::mpsc::unbounded_channel();
    registry.set_limit_sink(sink);
    registry.usage_limit(LimitHit { name:"session".into(),provider:"claude".into(),account:None,
        limit:UsageLimit { window:"five_hour".into(),resets_at:None } });
    registry.queue_action("session","q1".into(),Action::Append { text:"mensagem-na-fila".into(),delivered:false,ts:None,pre_transcript:false,entry_id:Some("q1".into()) }).await.unwrap();
    assert_eq!(first_written(&mut lines,&["mensagem-na-fila"],std::time::Duration::from_millis(500)).await,None,"a fila segurada entregou");
    registry.release_limit("session");
    assert_eq!(first_written(&mut lines,&["mensagem-na-fila"],std::time::Duration::from_secs(10)).await.as_deref(),Some("mensagem-na-fila"));
    registry.close("key",1).await.unwrap();
    cano.abort();
}

#[tokio::test]
async fn the_limit_switch_that_did_not_happen_shows_in_the_live_state() {
    let dir = tempfile::tempdir().unwrap();
    let (registry,_,cano) = opened(dir.path()).await;
    let mut live = registry.live("session");
    registry.show_limit_problem("session",Some(("limit_switch_no_room".into(),"17:30".into()))).await;
    let shown = tokio::time::timeout(std::time::Duration::from_secs(10),live.wait_for(|state|state.as_ref()
        .is_some_and(|state|state.public_state["problema"] == "limit_switch_no_room"))).await;
    let state = shown.expect("o estado ao vivo não mostrou o problema").unwrap().clone().unwrap();
    assert_eq!(state.public_state["problema_detalhe"],"17:30");
    registry.close("key",1).await.unwrap();
    cano.abort();
}

#[tokio::test]
async fn readonly_headless_binding_comes_from_the_owner_feed() {
    let dir=tempfile::tempdir().unwrap();let (registry,_,cano)=opened(dir.path()).await;
    let binding=registry.interaction_binding_readonly("session").await.unwrap();assert_eq!(binding.key,"key");assert_eq!(binding.generation,1);assert_eq!(binding.conversation,"sid-1");
    let live=registry.live("session");assert_eq!(live.borrow().as_ref().unwrap().binding.as_ref(),Some(&binding));
    assert!(registry.terminal_target("session").await.unwrap().is_none());
    let snapshots=registry.list_snapshots_readonly().await;assert_eq!(snapshots["key"]["key"],"key");assert_eq!(snapshots["key"]["view"]["headless"],true);
    registry.close("key",1).await.unwrap();assert!(registry.interaction_binding_readonly("session").await.is_err());cano.abort();
}
/// A chave do hub é a conversa (o feed e a taxa a comparam com `conversation`), nunca a chave do runtime.
#[tokio::test]
async fn headless_claude_info_keys_the_hub_by_conversation() {
    let dir=tempfile::tempdir().unwrap();let (registry,_,cano)=opened(dir.path()).await;
    let binding=registry.interaction_binding_readonly("session").await.unwrap();
    let info=registry.claude_info("session").await.unwrap();
    assert_eq!(info.session_key,binding.conversation);
    assert_eq!(info.jsonl.unwrap().file_name().unwrap(),"sid-1.jsonl");
    registry.close("key",1).await.unwrap();cano.abort();
}
#[tokio::test]
async fn a_failing_status_service_does_not_stop_the_session() {
    // O carimbo e a linha de status vêm do Python; sem ele a sessão perde só isso, não a posse.
    let dir = tempfile::tempdir().unwrap();
    let (registry,ready,cano) = opened(dir.path()).await;
    assert_eq!(ready["opened"],true);
    registry.close("key",1).await.unwrap();
    cano.abort();
}

#[tokio::test]
async fn an_actor_that_ended_with_an_error_is_released_and_leaves_the_others_alone() {
    // Antes, a entrada morta ficava registrada: o fechamento falhava para sempre, a sessão não
    // reabria e o retrato inicial de eventos (de todas as sessões) respondia erro.
    let dir = tempfile::tempdir().unwrap();
    let (registry,_,cano) = opened(dir.path()).await;
    // A parada falha ao reparar a projeção: o ator termina com erro. O ator ainda confere a projeção
    // sozinho depois de abrir, e no Windows o arquivo apagado com o leitor aberto segura a pasta até ele fechar.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while let Err(error) = std::fs::remove_dir_all(dir.path().join("projection")) {
        assert!(std::time::Instant::now() < deadline,"a projeção não foi liberada: {error}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    std::fs::write(dir.path().join("projection"),"").unwrap();
    let closed = registry.close("key",1).await.unwrap();
    assert_eq!(closed["closed"],true);
    assert!(registry.snapshots().await.unwrap().is_empty());
    let _lease = hangar_server::runtime::queue::acquire_lease(&dir.path().join("key.lock")).unwrap();
    cano.abort();
}

#[tokio::test]
async fn one_bad_message_from_the_cli_does_not_end_the_actor() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let bad = json!({"type":"cano_output","frame":json!({"type":"control_response","response":{"request_id":null}}).to_string()});
    let (registry,_,cano) = opened_with(dir.path(),&format!("{bad}\n"),tokio::sync::mpsc::unbounded_channel().0).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(registry.snapshots().await.unwrap().len(),1,"o ator segue vivo depois da mensagem ruim");
    registry.close("key",1).await.unwrap();
    cano.abort();
}

#[tokio::test]
async fn opening_refused_by_the_queue_says_why() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("key.queue-state.json"),"{}").unwrap();
    let registry = RuntimeRegistry::new("instance-test".into());
    let target = hangar_server::runtime::protocol::RuntimeTarget { key:"key".into(),generation:1,name:"session".into(),provider:"claude".into(),
        metadata:serde_json::json!({"name":"session","headless":true,"session_id":"sid-1","initialized":true}),
        binding:hangar_server::runtime::protocol::CanoBinding { pid:42,escuta:"tcp:127.0.0.1:9".into(),token:"secret-test".into(),versao:2 },
        lease_path:dir.path().join("key.lock"),state_path:dir.path().join("key.queue-state.json"),projection_dir:dir.path().join("projection"),
        transcript:dir.path().join("chat.jsonl"),created:0.0 };
    let error = registry.open(target).await.unwrap_err();
    assert!(error.message.contains("estado da fila inválido"),"{}",error.message);
    drop(crate::lease_when_free(&dir.path().join("key.lock"))); // a trava sai junto com a recusa
}

#[tokio::test]
async fn close_with_kill_that_cannot_kill_releases_and_says_not_killed() {
    // Sessão que o Rust não subiu: o `close` solta a posse e diz que não matou, para quem pediu decidir.
    let dir = tempfile::tempdir().unwrap();
    let (registry,_,cano) = opened(dir.path()).await;
    let closed = registry.close_with_kill("key",1).await.unwrap();
    assert_eq!(closed,serde_json::json!({"closed":true,"killed":false}));
    assert!(registry.snapshots().await.unwrap().is_empty(),"a sessão saiu do Rust");
    cano.abort();
}

#[tokio::test]
async fn a_managed_codex_reconnects_to_its_live_cano_without_launching() {
    use hangar_server::runtime::protocol::{CanoBinding,RuntimeTarget};
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
    let dir = tempfile::tempdir().unwrap();
    let cano_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cano_address = cano_listener.local_addr().unwrap();
    let cano = tokio::spawn(async move {
        let (stream,_) = cano_listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut header = String::new(); reader.read_line(&mut header).await.unwrap();
        let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
            "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
        reader.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
        let mut raw = String::new();
        while reader.read_line(&mut raw).await.unwrap_or(0) > 0 { raw.clear(); }
    });
    let registry=Arc::new(RuntimeRegistry::new("instance-test".into()));
    let escuta=format!("tcp:{cano_address}");
    let meta=json!({"name":"cx","key":"key","headless":true,"thread_id":"thread-1",
        "cano":{"pid":42,"escuta":escuta,"token":"secret-test","ts":1.0,"versao":2}});
    std::fs::write(dir.path().join("cx.json"),meta.to_string()).unwrap();
    let opened=registry.open_managed(RuntimeTarget {key:"key".into(),generation:1,name:"cx".into(),provider:"codex".into(),metadata:meta,
        binding:CanoBinding {pid:42,escuta,token:"secret-test".into(),versao:2},lease_path:dir.path().join("lease"),state_path:dir.path().join("state"),
        projection_dir:dir.path().join("projection"),transcript:dir.path().join("rollout.jsonl"),created:0.0},dir.path().into()).await.unwrap();
    assert_eq!(opened["opened"],true);
    registry.close("key",1).await.unwrap();
    cano.abort();
}
