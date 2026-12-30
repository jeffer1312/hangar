// crates/hangar-server/tests/conversations.rs
//! Histórico e chat ao vivo servidos pelo hangar-server, com o Python falso no lugar do backend.
use crate::fake;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fake::*;
use hangar_server::transcript::{InternalInfo, merged_history};
use serde_json::{Value, json};

async fn setup(lines: std::ops::Range<usize>, stem: &str) -> (tempfile::TempDir, PathBuf, Vec<u64>, Arc<Fake>, SocketAddr) {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join(format!("{stem}.jsonl"));
    let offs = append_lines(&jsonl, lines);
    let (fake, _) = spawn_fake().await;
    fake.set_info(info_json("claude", &jsonl));
    let srv = spawn_server_with_diary(config("127.0.0.1"), &fake).await;
    (dir, jsonl, offs, fake, srv)
}

#[tokio::test]
async fn events_open_with_ping_headers_and_backfill_of_200() {
    let (_dir, jsonl, offs, _fake, srv) = setup(0..250, "sess-a").await;

    let mut raw = open_events(srv, "s", "", &[("origin", "http://outra")]).await;
    assert_eq!(raw.headers()["content-type"], "text/event-stream; charset=utf-8");
    assert_eq!(raw.headers()["cache-control"], "no-store");
    assert_eq!(raw.headers()["x-accel-buffering"], "no");
    assert_eq!(raw.headers()["access-control-allow-origin"], "*");
    let first = tokio::time::timeout(Duration::from_secs(5), raw.chunk()).await.unwrap().unwrap().unwrap();
    assert!(first.starts_with(b"event: ping\r\ndata: {}\r\n\r\n"), "{:?}", first);
    assert!(!String::from_utf8_lossy(&first).contains("retry:"));
    drop(raw);

    let mut es = sse(open_events(srv, "s", "", &[]).await);
    assert_eq!(next_any(&mut es).await.event, "ping");
    let msgs = messages(&mut es, 200).await;
    assert_eq!(msgs[0].id, format!("sess-a:{}", offs[50]));
    assert_eq!(id_of(&msgs[0]), "u50");
    assert_eq!(id_of(&msgs[199]), "u249");

    let more = append_lines(&jsonl, 250..251);
    let live = messages(&mut es, 1).await;
    assert_eq!(live[0].id, format!("sess-a:{}", more[0]));
    assert_eq!(id_of(&live[0]), "u250");
}

#[tokio::test]
async fn events_resume_header_beats_query_and_bad_cursor_falls_back_to_tail() {
    let (_dir, _jsonl, offs, _fake, srv) = setup(0..250, "sess-b").await;

    // A reconexão automática do EventSource repete a URL de quando nasceu e manda o id novo no cabeçalho.
    let q = format!("last_event_id=sess-b:{}", offs[10]);
    let header = format!("sess-b:{}", offs[240]);
    let mut es = sse(open_events(srv, "s", &q, &[("last-event-id", header.as_str())]).await);
    let msgs = messages(&mut es, 10).await;
    assert_eq!(id_of(&msgs[0]), "u240");
    assert_eq!(id_of(&msgs[9]), "u249");

    let mut so_query = sse(open_events(srv, "s", &q, &[]).await);
    assert_eq!(id_of(&messages(&mut so_query, 1).await[0]), "u10");

    let mut outro = sse(open_events(srv, "s", "last_event_id=outro:0", &[]).await);
    assert_eq!(id_of(&messages(&mut outro, 1).await[0]), "u50");

    let mut alem = sse(open_events(srv, "s", "last_event_id=sess-b:999999999", &[]).await);
    assert_eq!(id_of(&messages(&mut alem, 1).await[0]), "u50");
}

#[tokio::test]
async fn partial_line_is_delivered_once_when_completed() {
    let (_dir, jsonl, _offs, _fake, srv) = setup(0..3, "sess-c").await;
    let off3 = std::fs::metadata(&jsonl).unwrap().len();
    let line3 = claude_line(3);
    let (head, tail) = line3.split_at(20);
    append_raw(&jsonl, head);

    let mut a = sse(open_events(srv, "s", "", &[]).await);
    let got = messages(&mut a, 3).await;
    assert_eq!(id_of(&got[2]), "u2");

    // Reconecta no meio da gravação, retomando da última mensagem recebida.
    let mut b = sse(open_events(srv, "s", &format!("last_event_id={}", got[2].id), &[]).await);
    assert_eq!(id_of(&messages(&mut b, 1).await[0]), "u2");

    append_raw(&jsonl, tail);
    for es in [&mut a, &mut b] {
        let m = messages(es, 1).await;
        assert_eq!(id_of(&m[0]), "u3");
        assert_eq!(m[0].id, format!("sess-c:{off3}"));
    }
    append_lines(&jsonl, 4..5);
    assert_eq!(id_of(&messages(&mut a, 1).await[0]), "u4", "a linha 3 não pode vir de novo");
}

#[tokio::test]
async fn devices_share_one_hub_and_late_one_gets_snapshot() {
    let (_dir, _jsonl, _offs, _, srv) = setup(0..1, "sess-d").await;
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut a, 1).await;

    // A faixa sai do produtor do hub, lendo o transcript (ST-24/ST-30): quem entra depois recebe o retrato.
    let mut file = std::fs::OpenOptions::new().append(true).open(&_jsonl).unwrap();
    std::io::Write::write_all(&mut file, br#"{"type":"assistant","timestamp":"2026-10-23T12:00:02Z","message":{"id":"m1","usage":{"input_tokens":4,"output_tokens":6}}}
"#).unwrap();
    let stats = next_named(&mut a, "stats").await.data;
    assert_eq!(serde_json::from_str::<Value>(&stats).unwrap()["out_tok"], 6);

    let mut b = sse(open_events(srv, "s", "", &[]).await);
    assert_eq!(id_of(&messages(&mut b, 1).await[0]), "u0");
    assert_eq!(next_named(&mut b, "stats").await.data, stats);
}

/// Um Write de dezenas de MB travava a abertura da conversa no celular.
#[tokio::test]
async fn giant_tool_input_is_cut_for_devices_and_stays_whole_on_disk() {
    let (_dir, jsonl, _offs, _fake, srv) = setup(0..1, "sess-giant").await;
    let content = "x".repeat(3 * 1024 * 1024);
    append_raw(&jsonl, &format!("{}\n", json!({"type":"assistant","uuid":"w1","timestamp":"2026-10-23T12:00:02Z","message":{"id":"m1","role":"assistant",
        "content":[{"type":"tool_use","id":"t1","name":"Write","input":{"file_path":"/a.txt","content":content}}]}})));

    let r = client().get(format!("http://{srv}/api/sessions/s/history?limit=400")).bearer_auth(OWNER).send().await.unwrap();
    let history: Vec<Value> = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    let mut es = sse(open_events(srv, "s", "", &[]).await);
    let live: Value = serde_json::from_str(&messages(&mut es, 2).await[1].data).unwrap();
    for event in [history.last().unwrap(), &live] {
        assert_eq!(event["tool_input"]["file_path"], "/a.txt");
        let sent = event["tool_input"]["content"].as_str().unwrap();
        assert!(sent.len() < 200 * 1024 && sent.starts_with("xxx") && sent.contains("[cortado pelo Hangar"), "{} bytes", sent.len());
    }

    let info: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let whole = merged_history(&info.history_request(None).unwrap()).unwrap();
    assert_eq!(whole.last().unwrap().tool_input.as_ref().unwrap()["content"].as_str().unwrap().len(), content.len());
}

/// Lê até a mensagem marcadora (linha `id` do transcript) e falha se no caminho vier outro `reset`.
async fn no_reset_until_line(es: &mut Events, id: &str) {
    loop {
        let ev = next_any(es).await;
        assert_ne!(ev.event, "reset", "um reset só por troca");
        if ev.event == "message" && id_of(&ev) == id {
            return;
        }
    }
}

#[tokio::test]
async fn transcript_read_twice_resets_every_device_and_follows_new_file() {
    let (dir, _a_path, _offs, fake, srv) = setup(0..2, "sess-e").await;
    let b_path = dir.path().join("sess-e2.jsonl");
    append_lines(&b_path, 100..102);

    let mut devices = Vec::new();
    for _ in 0..3 {
        let mut es = sse(open_events(srv, "s", "", &[]).await);
        messages(&mut es, 2).await;
        devices.push(es);
    }

    fake.set_info(info_json("claude", &b_path));
    readings(&fake, 1).await;
    for es in &mut devices {
        next_named(es, "reset").await;
        let m = messages(es, 2).await;
        assert_eq!(id_of(&m[0]), "u100");
        assert!(m[0].id.starts_with("sess-e2:"));
    }
    // O hub segue o transcript novo, sem outro reset.
    append_lines(&b_path, 102..103);
    for es in &mut devices {
        no_reset_until_line(es, "u102").await;
    }
}

#[tokio::test]
async fn codex_clear_resets_history_before_the_new_rollout_exists() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("codex-before.jsonl");
    let new = dir.path().join("codex-after.jsonl");
    let message = |text:&str|format!("{}\n",json!({"type":"response_item","payload":{"type":"message","role":"user",
        "content":[{"type":"input_text","text":text}]}}));
    std::fs::write(&old,message("mensagem anterior")).unwrap();
    let (fake,_) = spawn_fake().await;
    fake.set_info(info_json("codex",&old));
    let srv = spawn_server_for(&fake, config("127.0.0.1")).await;
    let mut events = sse(open_events(srv,"s","",&[]).await);
    assert!(messages(&mut events,1).await[0].data.contains("mensagem anterior"));
    fake.set_info(info_json("codex",&new));
    next_named(&mut events,"reset").await;
    assert!(!new.exists(),"o Codex só cria o rollout depois do primeiro turno");
    let history = client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(history.status().as_u16(),200);
    assert_eq!(serde_json::from_str::<Value>(&history.text().await.unwrap()).unwrap(),json!([]));
    std::fs::write(&new,message("mensagem nova")).unwrap();
    let received = messages(&mut events,1).await;
    assert!(received[0].data.contains("mensagem nova") && !received[0].data.contains("mensagem anterior"));
}

/// O Codex sem terminal só diz onde fica a conversa depois de aberto: até lá a tela fica ligada, sem 404.
#[tokio::test]
async fn codex_opened_before_its_transcript_follows_it_without_a_404() {
    let dir = tempfile::tempdir().unwrap();
    let rollout = dir.path().join("rollout.jsonl");
    std::fs::write(&rollout, format!("{}\n", json!({"type":"response_item","payload":{"type":"message","role":"user",
        "content":[{"type":"input_text","text":"primeira mensagem"}]}}))).unwrap();
    let (fake, _) = spawn_fake().await;
    fake.set_info(json!({"provider": "codex", "session_key": "", "history": {}, "headless": true}));
    let srv = spawn_server_for(&fake, config("127.0.0.1")).await;
    let opened = open_events(srv, "s", "", &[]).await;
    assert_eq!(opened.status(), 200);
    let mut events = sse(opened);
    let history = || async { client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER).send().await.unwrap() };
    let empty = history().await;
    assert_eq!(empty.status().as_u16(), 200);
    assert_eq!(empty.json::<Value>().await.unwrap(), json!([]));

    let mut ready = info_json("codex", &rollout);
    ready["headless"] = json!(true);
    fake.set_info(ready);
    // O hub ainda pode estar ligado ao vazio: vale o arquivo que a descoberta já conhece.
    assert!(history().await.text().await.unwrap().contains("primeira mensagem"));
    next_named(&mut events, "reset").await;
    assert!(messages(&mut events, 1).await[0].data.contains("primeira mensagem"));
}

/// A descoberta apontou outro arquivo por uma leitura só: ninguém perde a conversa da tela.
#[tokio::test]
async fn transcript_read_once_keeps_the_conversation() {
    let (dir, a_path, _offs, fake, srv) = setup(0..2, "sess-flap").await;
    let other = dir.path().join("sess-outra.jsonl");
    append_lines(&other, 100..101);
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut a, 2).await;

    fake.set_info(info_json("claude", &other));
    readings(&fake, 1).await;
    fake.set_info(info_json("claude", &a_path));
    readings(&fake, 2).await;
    append_lines(&a_path, 2..3);
    no_reset_until_line(&mut a, "u2").await;
    // Um aparelho que entra com a leitura solta também não troca nada.
    fake.set_info(info_json("claude", &other));
    let mut b = sse(open_events(srv, "s", "", &[]).await);
    assert_eq!(id_of(&messages(&mut b, 2).await[0]), "u0");
    fake.set_info(info_json("claude", &a_path));
    let r = client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER).send().await.unwrap();
    let evs: Vec<Value> = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    let ids: Vec<String> = evs.iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(ids, ["u0", "u1", "u2"]);
}

/// Linha da descoberta ainda sem transcript (sessão nascendo, troca em curso) não fecha o hub.
#[tokio::test]
async fn reading_without_transcript_keeps_the_conversation() {
    let (_dir, jsonl, _offs, fake, srv) = setup(0..1, "sess-sem").await;
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut a, 1).await;
    fake.set_info(json!({"provider": "claude", "session_key": "", "history": {}}));
    readings(&fake, 2).await;
    append_lines(&jsonl, 1..2);
    no_reset_until_line(&mut a, "u1").await;
}

#[tokio::test]
async fn a_codex_reading_without_transcript_keeps_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let rollout = dir.path().join("rollout.jsonl");
    let message = |text: &str| format!("{}\n", json!({"type":"response_item","payload":{"type":"message","role":"user",
        "content":[{"type":"input_text","text":text}]}}));
    std::fs::write(&rollout, message("antes")).unwrap();
    let (fake, _) = spawn_fake().await;
    fake.set_info(info_json("codex", &rollout));
    let srv = spawn_server_for(&fake, config("127.0.0.1")).await;
    let mut events = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut events, 1).await;
    fake.set_info(json!({"provider": "codex", "session_key": "", "history": {}}));
    readings(&fake, 2).await;
    // Acrescenta: reescrever o arquivo passaria por ele vazio, que é truncamento e reinicia a conversa.
    std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&rollout).unwrap(), message("depois").as_bytes()).unwrap();
    loop {
        let event = next_non_ping(&mut events).await;
        assert_ne!(event.event, "reset", "a leitura sem arquivo apagou a conversa");
        if event.data.contains("depois") { break; }
    }
}

#[tokio::test]
async fn provider_outside_rust_resets_and_next_connection_is_not_found() {
    let (_dir, jsonl, _offs, fake, srv) = setup(0..1, "sess-f").await;
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut a, 1).await;

    let unsupported = json!({"provider": "unsupported", "jsonl": jsonl, "session_key": "sess-f", "history": {}});
    fake.set_info(unsupported.clone());
    readings(&fake, 1).await;
    next_named(&mut a, "reset").await;
    assert!(stream_ends(&mut a).await);

    // O Python não tem `/events`: provedor que o Rust não liga é sessão que não existe.
    let r = open_events(srv, "s", "", &[]).await;
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap()["detail"]["code"], "erro_sessao_inexistente");
}

#[tokio::test]
async fn truncated_transcript_resets_and_rereads_from_start() {
    let (_dir, jsonl, _offs, _fake, srv) = setup(0..3, "sess-g").await;
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    messages(&mut a, 3).await;

    std::fs::write(&jsonl, claude_line(9)).unwrap();
    next_named(&mut a, "reset").await;
    let m = messages(&mut a, 1).await;
    assert_eq!(id_of(&m[0]), "u9");
    assert_eq!(m[0].id, "sess-g:0");
}

#[tokio::test]
async fn same_name_with_new_transcript_never_serves_the_dead_one() {
    let (dir, a_path, _offs, fake, srv) = setup(0..1, "sess-morta").await;
    let with_life = |path: &std::path::Path, life: &str| {
        let mut v = info_json("claude", path);
        v["lifecycle_id"] = json!(life);
        v
    };
    fake.set_info(with_life(&a_path, "b:1"));
    let mut a = sse(open_events(srv, "s", "", &[]).await);
    assert_eq!(id_of(&messages(&mut a, 1).await[0]), "u0");

    // A sessão morreu e nasceu outra com o mesmo nome: outra vida, troca na hora, sem confirmação.
    let nova = dir.path().join("sess-nova.jsonl");
    append_lines(&nova, 100..101);
    fake.set_info(with_life(&nova, "b:2"));

    let mut b = sse(open_events(srv, "s", "", &[]).await);
    let first = next_non_ping(&mut b).await;
    assert_eq!(first.event, "message");
    assert_eq!(id_of(&first), "u100");
    assert!(first.id.starts_with("sess-nova:"));

    next_named(&mut a, "reset").await;
    assert_eq!(id_of(&messages(&mut a, 1).await[0]), "u100");

    // A vigia lê a mesma conversa nova: nenhum reset a mais.
    readings(&fake, 2).await;
    append_lines(&nova, 101..102);
    no_reset_until_line(&mut a, "u101").await;
    no_reset_until_line(&mut b, "u101").await;
}

#[tokio::test]
async fn events_without_owner_token_is_refused_by_rust() {
    let (_dir, _jsonl, _offs, fake, srv) = setup(0..1, "sess-h").await;
    let r = client()
        .get(format!("http://{srv}/api/sessions/s/events?token=errado"))
        .send()
        .await
        .unwrap();
    // O Python não tem `/events`: o 401 com código, e a falha contada, saem do Rust.
    assert_eq!(r.status(), 401);
    assert_eq!(r.json::<Value>().await.unwrap()["detail"]["code"], "erro_nao_autorizado");
    assert_eq!(fake.info_calls(), 0);

    // Controle: o token do dono abre o stream no Rust, que consulta a rota interna.
    let r = open_events(srv, "s", "", &[]).await;
    assert_eq!(r.headers()["content-type"], "text/event-stream; charset=utf-8");
    assert_eq!(fake.info_calls(), 1);
}

#[tokio::test]
async fn history_is_served_by_rust_with_etag_limit_gzip_and_cors() {
    let (_dir, jsonl, _offs, _, srv) = setup(0..40, "sess-i").await;
    let info: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let req = info.history_request(None).expect("history_field tem de casar com o formato da Task 9");
    let expected = serde_json::to_value(merged_history(&req).unwrap()).unwrap();
    let url = format!("http://{srv}/api/sessions/s/history");

    let r = client().get(&url).bearer_auth(OWNER).header("origin", "http://outra").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/json");
    assert_eq!(r.headers()["access-control-allow-origin"], "*");
    assert_eq!(r.headers()["access-control-expose-headers"], "ETag, X-Hangar-History-Cursor");
    let etag = r.headers().get("etag").expect("etag").to_str().unwrap().to_owned();
    let got: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(got, expected);

    let r304 = client().get(&url).bearer_auth(OWNER).header("if-none-match", &etag).send().await.unwrap();
    assert_eq!(r304.status(), 304);
    assert_eq!(r304.headers()["etag"], etag.as_str());

    let rz = client().get(&url).bearer_auth(OWNER).header("accept-encoding", "gzip").send().await.unwrap();
    assert_eq!(rz.headers()["content-encoding"], "gzip");

    let rl = client().get(format!("{url}?limit=5")).bearer_auth(OWNER).send().await.unwrap();
    let tail: Value = serde_json::from_str(&rl.text().await.unwrap()).unwrap();
    let all = expected.as_array().unwrap();
    assert_eq!(tail.as_array().unwrap().as_slice(), &all[all.len() - 5..]);
}

/// A cauda `lite` traz os mesmos eventos sem o texto que a linha fechada não mostra, e a chamada inteira vem pelo id dela.
#[tokio::test]
async fn lite_tail_leaves_tool_output_behind_and_the_plain_one_does_not_change() {
    let (_dir, jsonl, _offs, _, srv) = setup(0..3, "sess-lite").await;
    let output = "linha de saída\n".repeat(200);
    for i in 0..12 {
        append_raw(&jsonl, &format!("{}\n{}\n",
            json!({"type": "assistant", "uuid": format!("c{i}"), "timestamp": format!("2026-10-23T12:01:{:02}Z", i * 2), "message": {"id": format!("m{i}"), "role": "assistant",
                "content": [{"type": "tool_use", "id": format!("t{i}"), "name": "Bash", "input": {"command": "cargo check"}}]}}),
            json!({"type": "user", "uuid": format!("r{i}"), "timestamp": format!("2026-10-23T12:01:{:02}Z", i * 2 + 1), "message": {"role": "user",
                "content": [{"type": "tool_result", "tool_use_id": format!("t{i}"), "content": output}]}})));
    }
    let info: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let whole = merged_history(&info.history_request(Some(400)).unwrap()).unwrap();
    let get = |query: &str, etag: Option<String>| {
        let request = client().get(format!("http://{srv}/api/sessions/s/history?{query}")).bearer_auth(OWNER).header("origin", "http://outra");
        let request = if let Some(etag) = etag { request.header("if-none-match", etag) } else { request };
        request.send()
    };

    let plain = get("limit=400", None).await.unwrap();
    let plain_etag = plain.headers()["etag"].to_str().unwrap().to_owned();
    let cursor = plain.headers()["x-hangar-history-cursor"].clone();
    assert_eq!(plain.text().await.unwrap(), serde_json::to_string(&whole).unwrap(), "sem o parâmetro, byte a byte");

    // O validador da resposta inteira não vale para a cortada, nem o contrário.
    let lite = get("limit=400&lite=1", Some(plain_etag.clone())).await.unwrap();
    assert_eq!(lite.status(), 200);
    assert_eq!(lite.headers()["x-hangar-history-cursor"], cursor);
    let lite_etag = lite.headers()["etag"].to_str().unwrap().to_owned();
    assert_ne!(lite_etag, plain_etag);
    assert_eq!(get("limit=400&lite=1", Some(lite_etag.clone())).await.unwrap().status(), 304);
    assert_eq!(get("limit=400", Some(lite_etag)).await.unwrap().status(), 200);

    let events: Vec<Value> = serde_json::from_str(&lite.text().await.unwrap()).unwrap();
    assert_eq!(events.iter().map(|event| event["id"].as_str().unwrap()).collect::<Vec<_>>(), whole.iter().map(|event| event.id.as_str()).collect::<Vec<_>>());
    let cut: Vec<&Value> = events.iter().filter(|event| event.get("lite").is_some()).collect();
    assert_eq!(cut.len(), 4, "das 12 chamadas, as 8 últimas vão inteiras");
    assert!(cut.iter().all(|event| event["result"].is_null() && event["lite"]["result_lines"] == 200), "{cut:?}");

    // A linha aberta pede a chamada pelas duas pontas iguais.
    let call = events.iter().find(|event| event["kind"] == "tool_use").unwrap();
    let id: String = form_urlencoded::byte_serialize(call["id"].as_str().unwrap().as_bytes()).collect();
    let detail = get(&format!("work_from={id}&work_to={id}&limit=1&lite=1"), None).await.unwrap();
    assert_eq!(detail.headers()["x-hangar-history-page"], "work");
    let detail: Vec<Value> = serde_json::from_str(&detail.text().await.unwrap()).unwrap();
    assert_eq!((detail.len(), &detail[0]["id"], &detail[1]["id"]), (2, &call["id"], &cut[0]["id"]));
    assert_eq!(detail[1]["result"].as_str().unwrap().lines().count(), 200);
}

async fn history_tail(srv: SocketAddr) -> (Option<String>, Vec<String>) {
    let r = client().get(format!("http://{srv}/api/sessions/s/history?limit=400")).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let cursor = r.headers().get("x-hangar-history-cursor").map(|v| v.to_str().unwrap().to_owned());
    let events: Vec<Value> = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    (cursor, events.iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect())
}

#[tokio::test]
async fn history_cursor_resumes_the_stream_with_only_the_last_line_repeated() {
    let (_dir, jsonl, offs, _, srv) = setup(0..250, "sess-cur").await;
    let (cursor, shown) = history_tail(srv).await;
    let cursor = cursor.expect("cursor do histórico");
    assert_eq!(cursor, format!("sess-cur:{}", offs[249]));
    assert_eq!(shown.len(), 250);

    // Gravadas entre a leitura e a conexão.
    append_lines(&jsonl, 250..253);
    let mut es = sse(open_events(srv, "s", &format!("last_event_id={cursor}&settled=1"), &[]).await);
    let mut sent = Vec::new();
    loop {
        let ev = next_any(&mut es).await;
        match ev.event.as_str() {
            "message" => sent.push(id_of(&ev)),
            "caught_up" => break,
            other => assert_ne!(other, "reset"),
        }
    }
    assert_eq!(sent, ["u249", "u250", "u251", "u252"]);
    append_lines(&jsonl, 253..254);
    assert_eq!(id_of(&messages(&mut es, 1).await[0]), "u253");
}

#[tokio::test]
async fn history_cursor_of_the_conversation_before_clear_falls_back_to_the_new_tail() {
    let (dir, _jsonl, _offs, fake, srv) = setup(0..10, "sess-antes").await;
    let cursor = history_tail(srv).await.0.expect("cursor da conversa antiga");
    let nova = dir.path().join("sess-depois.jsonl");
    append_lines(&nova, 100..130);
    fake.set_info(info_json("claude", &nova));

    let mut es = sse(open_events(srv, "s", &format!("last_event_id={cursor}"), &[]).await);
    let first = messages(&mut es, 1).await.remove(0);
    assert_eq!((id_of(&first).as_str(), first.id.as_str()), ("u100", "sess-depois:0"));
    let (cursor, _) = history_tail(srv).await;
    assert!(cursor.is_some_and(|cursor| cursor.starts_with("sess-depois:")));
}

#[tokio::test]
async fn history_without_a_provable_position_offers_no_cursor() {
    let (dir, _jsonl, _offs, fake, srv) = setup(0..1, "sess-x").await;
    let vazio = dir.path().join("sess-vazio.jsonl");
    std::fs::write(&vazio, "").unwrap();
    fake.set_info(info_json("claude", &vazio));
    assert_eq!(history_tail(srv).await, (None, Vec::new()));

    let regravado = dir.path().join("sess-regravado.jsonl");
    let line = |id: &str, minute: u32, text: &str| format!("{}\n", json!({"type": "user", "uuid": id,
        "timestamp": format!("2026-10-02T10:{minute:02}:00.000Z"), "message": {"role": "user", "content": text}}));
    append_raw(&regravado, &(line("a", 0, "um") + &line("b", 10, "dois") + &line("copia", 0, "um")));
    fake.set_info(info_json("claude", &regravado));
    assert_eq!(history_tail(srv).await, (None, vec!["a".to_owned(), "b".to_owned()]));
}

/// A conversa que veio de outro agente junta dois arquivos: nenhuma posição de um deles vale pela resposta.
#[tokio::test]
async fn composed_history_offers_no_cursor() {
    use hangar_conversation_transfer::{ConversationSource, ImportBoundary, Store, TransferPhase, TransferRecord, digest};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let origin = home.join("origem.jsonl");
    let origin_row = format!("{}\n", json!({"uuid": "u1", "parentUuid": null, "type": "user", "timestamp": "2026-12-02T10:00:00Z",
        "message": {"role": "user", "content": [{"type": "text", "text": "Pedido na origem"}]}}));
    std::fs::write(&origin, &origin_row).unwrap();
    let key = "session_12345678-1234-4234-8234-123456789abc";
    let main = home.join("kimi").join(key).join("agents/main");
    std::fs::create_dir_all(&main).unwrap();
    let wire = main.join("wire.jsonl");
    append_raw(&wire, &format!("{}\n", json!({"type": "context.append_message", "time": 1_796_205_700_000_i64,
        "message": {"id": "m1", "role": "user", "origin": {"kind": "user"}, "content": [{"type": "text", "text": "Continue"}]}})));
    let (fake, _) = spawn_fake().await;
    fake.set_info(json!({"provider": "kimi", "jsonl": wire, "session_key": key, "history": {}, "lifecycle_id": "k:key"}));
    let env = hangar_server::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(), home.to_string_lossy().into_owned())].into());
    let state = hangar_server::routes::AppState::new(config("127.0.0.1"));
    assert!(state.state.runtime.set(Arc::new(hangar_server::runtime::gateway::RuntimeRegistry::new("i".into()).with_codex_environment(env))).is_ok());
    let srv = spawn_state_for(&fake, state).await;
    let (cursor, shown) = history_tail(srv).await;
    assert!(cursor.is_some_and(|cursor| cursor.starts_with(key)), "sem transferência, a mesma conversa tem cursor");
    assert_eq!(shown, ["m1"]);

    Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {
        id: "33333333-3333-4333-8333-333333333333".into(), name: "s".into(), source_life: "k:key".into(), phase: TransferPhase::Complete,
        source: Some(ConversationSource { path: origin.to_string_lossy().into_owned(), provider: "claude".into(),
            digest: digest(origin_row.as_bytes()), selected_uuids: vec!["u1".into()] }),
        origin_meta: json!({"provider": "claude", "key": "key"}),
        destination_meta: Some(json!({"provider": "kimi", "key": "key", "lifecycle_id": "k:key"})),
        boundary: Some(ImportBoundary { thread_id: key.into(), rollout_path: wire.to_string_lossy().into_owned(), min_offset: 0,
            imported_item_ids: Vec::new(), prefix_digest: None }),
        error_code: None, inline_pending: None,
    }).unwrap();
    let (cursor, shown) = history_tail(srv).await;
    assert_eq!(shown.len(), 3, "origem, divisor e destino: {shown:?}");
    assert_eq!(cursor, None);
}

#[tokio::test]
async fn history_before_pages_back_from_an_event_without_etag() {
    let (_dir, jsonl, _offs, _, srv) = setup(0..40, "sess-p").await;
    let info: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let expected = serde_json::to_value(merged_history(&info.history_request(None).unwrap()).unwrap()).unwrap();
    let all = expected.as_array().unwrap();
    let page = |before: &str| {
        let encoded: String = form_urlencoded::byte_serialize(before.as_bytes()).collect();
        client().get(format!("http://{srv}/api/sessions/s/history?limit=5&before={encoded}")).bearer_auth(OWNER)
            .header("origin", "http://outra").send()
    };

    let r = page(all[20]["id"].as_str().unwrap()).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-hangar-history-page"], "before");
    assert_eq!(r.headers()["access-control-expose-headers"], "ETag, X-Hangar-History-Page");
    assert!(r.headers().get("etag").is_none(), "a página depende do cursor, que o ETag não cobre");
    assert!(r.headers().get("x-hangar-history-cursor").is_none(), "a página antiga não diz onde o chat ao vivo está");
    let got: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(got.as_array().unwrap().as_slice(), &all[15..20]);

    let r = page(all[2]["id"].as_str().unwrap()).await.unwrap();
    let start: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(start.as_array().unwrap().as_slice(), &all[..2]);

    let r = page("evento-que-nao-existe").await.unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["detail"]["code"], "history_cursor_missing");
}

#[tokio::test]
async fn history_negative_limit_is_the_whole_history_like_python() {
    let (_dir, jsonl, _offs, _, srv) = setup(0..40, "sess-k").await;
    let info: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let expected = serde_json::to_value(merged_history(&info.history_request(None).unwrap()).unwrap()).unwrap();
    let r = client()
        .get(format!("http://{srv}/api/sessions/s/history?limit=-5"))
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let got: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(got, expected);
}

#[tokio::test]
async fn history_without_owner_is_401_and_bad_limit_and_unknown_provider_stay_in_rust() {
    let (_dir, jsonl, _offs, fake, srv) = setup(0..2, "sess-j").await;
    let url = format!("http://{srv}/api/sessions/s/history");

    // R5 (decisão 5): sem o dono, o 401 sai do Rust.
    let r = client().get(&url).bearer_auth("convidado").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401);
    assert_eq!(fake.info_calls(), 0);

    // O 422 do FastAPI (`limit: int | None`), antes de procurar a sessão.
    let r = client().get(format!("{url}?limit=abc")).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 422);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"detail": [{"type": "int_parsing", "loc": ["query", "limit"],
        "msg": "Input should be a valid integer, unable to parse string as an integer", "input": "abc"}]}));
    assert_eq!(fake.info_calls(), 0, "o limite é validado antes da sessão");

    // Provedor desconhecido: o `merged_history` do Python lia com o leitor do Claude.
    let claude: InternalInfo = serde_json::from_value(info_json("claude", &jsonl)).unwrap();
    let expected = serde_json::to_value(merged_history(&claude.history_request(None).unwrap()).unwrap()).unwrap();
    fake.set_info(json!({"provider": "unsupported", "jsonl": jsonl, "session_key": "sess-j", "history": {}}));
    let r = client().get(&url).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), expected);
}

#[tokio::test]
async fn history_never_serves_a_dead_transcript_from_the_info_cache() {
    let (dir, _jsonl, _offs, fake, srv) = setup(0..2, "sess-velha").await;
    let url = format!("http://{srv}/api/sessions/s/history");
    let ids = |v: Value| v.as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();

    let r = client().get(&url).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(ids(serde_json::from_str(&r.text().await.unwrap()).unwrap()), ["u0", "u1"]);

    // Fechada e recriada com o mesmo nome dentro do TTL do cache.
    let nova = dir.path().join("sess-nova2.jsonl");
    append_lines(&nova, 100..101);
    fake.set_info(info_json("claude", &nova));
    let r = client().get(&url).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(ids(serde_json::from_str(&r.text().await.unwrap()).unwrap()), ["u100"]);
    assert_eq!(fake.info_calls(), 2);
}

/// 503 do próprio Rust: o código no envelope do canal privado e no `detail` que o app lê.
async fn assert_503(r: reqwest::Response, code: &str) {
    assert_eq!(r.status(), 503);
    assert_eq!(r.headers()["content-type"], "application/json");
    assert_eq!(r.headers()["access-control-allow-origin"], "*");
    let body: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
    assert_eq!(body["ok"], false);
    assert_eq!(body["error_code"], code);
    assert_eq!(body["detail"]["code"], code);
    let message = body["message"].as_str().unwrap();
    assert!(!message.is_empty());
    assert_eq!(body["detail"]["params"]["motivo"], message, "mesmo envelope do Git/arquivos");
    assert!(body["detail"]["msg"].as_str().unwrap().contains(code), "a tela mostra o código: {body}");
}

#[tokio::test]
async fn history_io_error_answers_503_with_code() {
    let (dir, _jsonl, _offs, fake, srv) = setup(0..2, "sess-io").await;
    // Diretório no lugar do transcript: a leitura falha com E/S, não com "ausente".
    let broken = dir.path().join("sess-io-dir.jsonl");
    std::fs::create_dir(&broken).unwrap();
    fake.set_info(info_json("claude", &broken));
    let r = client().get(format!("http://{srv}/api/sessions/s-io/history")).bearer_auth(OWNER)
        .header("origin", "http://outra").send().await.unwrap();
    assert_503(r, "history_io").await;
    // O 503 também grava a linha `api.servidor`, que pode chegar antes desta.
    let failed = |line: &Value| line["evento"] == "rust.history_failed";
    let line = wait_diary(fake.diary_dir(), failed).await.into_iter().find(failed).unwrap();
    assert_eq!(line["sessao"], "s-io");
    assert_eq!(line["codigo"], "history_io");
    assert_eq!(line["detalhe"], "a leitura do histórico falhou");
    assert_eq!(line["nivel"], "erro");
    assert_eq!(line["origem"], "servidor");
}

#[tokio::test]
async fn events_without_info_answers_503() {
    let (_dir, _jsonl, _offs, fake, srv) = setup(0..2, "sess-noinfo").await;
    fake.fail_info(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_503(open_events(srv, "s", "", &[("origin", "http://outra")]).await, "internal_info").await;
    let r = client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER)
        .header("origin", "http://outra").send().await.unwrap();
    assert_503(r, "internal_info").await;
}

#[tokio::test]
async fn missing_session_is_the_rust_404() {
    let (_dir, _jsonl, _offs, fake, srv) = setup(0..2, "sess-missing").await;
    fake.set_info(Value::Null);
    // O corpo que o `history` do Python dava.
    let r = client().get(format!("http://{srv}/api/sessions/s/history")).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap(),
        json!({"detail": {"code": "erro_sessao_inexistente", "params": {}, "msg": "session or transcript not found"}}));
    let r = open_events(srv, "s", "", &[]).await;
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap()["detail"]["code"], "erro_sessao_inexistente");
    assert!(fake.diag().is_empty(), "sessão inexistente não é falha");
}

#[tokio::test]
async fn route_failure_is_sent_to_diary() {
    let (_dir, _jsonl, _offs, fake, srv) = setup(0..2, "sess-diario").await;
    fake.fail_info(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    client().get(format!("http://{srv}/api/sessions/diario-h/history")).bearer_auth(OWNER).send().await.unwrap();
    drop(open_events(srv, "diario-e", "", &[]).await);
    // Decisão 18: cada 503 ganha também a linha geral `api.servidor`, além da falha da rota.
    let lines = |access: bool| fake.diag().into_iter().filter(|v| (v["evento"] == "api.servidor") == access).collect::<Vec<_>>();
    wait_until(|| lines(false).len() == 2 && lines(true).len() == 2).await;
    let mut got = lines(false);
    got.sort_by_key(|v| v["evento"].as_str().unwrap().to_owned());
    assert_eq!(got[0]["evento"], "rust.events_failed");
    assert_eq!(got[0]["sessao"], "diario-e");
    assert_eq!(got[0]["codigo"], "internal_info");
    assert_eq!(got[1]["evento"], "rust.history_failed");
    assert_eq!(got[1]["sessao"], "diario-h");
    assert_eq!(got[1]["codigo"], "internal_info");
    let mut access = lines(true);
    access.sort_by_key(|v| v["detalhe"].as_str().unwrap().to_owned());
    for (line, route) in access.iter().zip(["GET /api/sessions/*/events", "GET /api/sessions/*/history"]) {
        assert_eq!((&line["codigo"], &line["detalhe"], &line["causa"]), (&serde_json::json!("503"), &serde_json::json!(route), &serde_json::json!("internal_info")));
        assert!(!line.to_string().contains("diario-"), "nome de sessão no diário: {line}");
    }
}
