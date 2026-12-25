//! Regressões de leitura coerente, topologia compacta e identidade dos eventos importados.
use super::*;
use serde_json::json;
use std::{fs::OpenOptions, io::Write};

fn sha(bytes: &[u8]) -> String {
    hex_digest(ring::digest::digest(&ring::digest::SHA256, bytes))
}

fn encoded(rows: &[Value]) -> Vec<u8> {
    rows.iter()
        .map(|row| format!("{row}\n"))
        .collect::<String>()
        .into_bytes()
}

#[test]
fn append_during_read_retries_and_returns_only_a_stable_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("active.jsonl");
    std::fs::write(&path, b"primeira\n").unwrap();
    let mut attempts = 0;
    let bytes = stable_read(&path, |reader, length| {
        attempts += 1;
        let mut bytes = Vec::new();
        reader.take(length).read_to_end(&mut bytes)?;
        if attempts == 1 {
            OpenOptions::new()
                .append(true)
                .open(&path)?
                .write_all(b"segunda\n")?;
        }
        Ok(bytes)
    })
    .unwrap();
    assert_eq!(attempts, 2);
    assert_eq!(bytes, b"primeira\nsegunda\n");
}

#[test]
fn continuously_changing_source_stops_after_three_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("active.jsonl");
    std::fs::write(&path, b"inicio\n").unwrap();
    let mut attempts = 0;
    let result = stable_read(&path, |reader, length| {
        attempts += 1;
        let n = io::copy(&mut reader.take(length), &mut io::sink())?;
        OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"novo\n")?;
        Ok(n)
    });
    assert_eq!(attempts, 3);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn stable_parse_and_io_failures_are_not_hidden_by_retries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("invalid.jsonl");
    std::fs::write(&path, b"invalido\n").unwrap();
    let mut attempts = 0;
    let result: io::Result<()> = stable_read(&path, |_, _| {
        attempts += 1;
        Err(invalid("Falha de parsing estável."))
    });
    assert_eq!(attempts, 1);
    assert_eq!(result.unwrap_err().to_string(), "Falha de parsing estável.");
    std::fs::remove_file(&path).unwrap();
    let result = stable_read(&path, |_, _| Ok(()));
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
}

#[test]
fn queue_change_rebuilds_the_commit_projection_before_returning() {
    let directory = tempfile::tempdir().unwrap();
    let queue = directory.path().join("queue.jsonl");
    std::fs::write(&queue, b"{\"id\":\"first\",\"text\":\"primeira\"}\n").unwrap();
    let info =
        serde_json::from_value(json!({"provider":"codex","history":{"queue":queue}})).unwrap();
    let mut attempts = 0;
    let entries = with_stable_queue(&info, || {
        attempts += 1;
        let entries = super::super::load_queue(&queue)?;
        if attempts == 1 {
            OpenOptions::new()
                .append(true)
                .open(&queue)?
                .write_all(b"{\"id\":\"second\",\"text\":\"segunda\"}\n")?;
        }
        Ok(entries)
    })
    .unwrap();
    assert_eq!(attempts, 2);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["id"], "second");
}

#[test]
fn source_index_retains_topology_without_large_discarded_payloads() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source.jsonl");
    let rows = [
        json!({"type":"user","uuid":"root","parentUuid":null,"message":{"role":"user","content":"origem"}}),
        json!({"type":"assistant","uuid":"fork","parentUuid":"root","isSidechain":true,
            "message":{"role":"assistant","content":"x".repeat(8 * 1024 * 1024)}}),
        json!({"type":"assistant","uuid":"leaf","parentUuid":"root","message":{"role":"assistant","content":"fim"}}),
    ];
    let bytes = encoded(&rows);
    std::fs::write(&path, &bytes).unwrap();
    let (metadata, offsets) = stable_read(&path, |reader, length| {
        source_index(reader, length, &sha(&bytes))
    })
    .unwrap();
    assert_eq!(metadata.len(), rows.len());
    assert!(metadata.iter().all(|row| row.get("message").is_none()));
    assert!(serde_json::to_vec(&metadata).unwrap().len() < 1024);
    assert_eq!(chain(&metadata).unwrap(), vec![0, 2]);
    assert_eq!(offsets[2], encoded(&rows[..2]).len() as u64);
    let source = json!({"path":path,"digest":sha(&bytes),"selected_uuids":["root","leaf"]});
    let (events, _, _) = source_events(&source, "fixture", 30).unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|event| event.text.as_deref())
            .collect::<Vec<_>>(),
        ["origem", "fim"]
    );
}

#[test]
fn imported_held_and_delivery_ids_keep_first_occurrence_before_prefixing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source.jsonl");
    let held =
        "UserPromptSubmit operation blocked by hook: bloqueio\nOriginal prompt: mensagem barrada";
    let rows = [
        json!({"type":"user","uuid":"root","parentUuid":null,"message":{"role":"user","content":"repetida"}}),
        json!({"type":"system","uuid":"held-first","parentUuid":"root","timestamp":"2026-01-01T00:00:01Z","content":held}),
        json!({"type":"system","uuid":"held-retry","parentUuid":"held-first","timestamp":"2026-01-01T00:00:02Z","content":held}),
        json!({"type":"attachment","uuid":"attached","parentUuid":"held-retry","timestamp":"2026-01-01T00:00:03Z",
            "attachment":{"type":"queued_command","delivery_id":"same","prompt":[{"type":"text","text":"primeira entrega"}]}}),
        json!({"type":"queue-operation","uuid":"removed","parentUuid":"attached","timestamp":"2026-01-01T00:00:04Z",
            "operation":"remove","deliveryId":"same","content":"segunda entrega"}),
        json!({"type":"user","uuid":"leaf","parentUuid":"removed","message":{"role":"user","content":"repetida"}}),
    ];
    let bytes = encoded(&rows);
    std::fs::write(&path, &bytes).unwrap();
    let source = json!({"path":path,"digest":sha(&bytes),"selected_uuids":rows.iter().map(|row|row["uuid"].clone()).collect::<Vec<_>>()});
    let (events, _, _) = source_events(&source, "fixture", 30).unwrap();
    assert_eq!(events.len(), 4);
    assert_eq!(
        events
            .iter()
            .filter_map(|event| event.text.as_deref())
            .collect::<Vec<_>>(),
        [
            "repetida",
            "mensagem barrada",
            "primeira entrega",
            "repetida"
        ]
    );
    assert!(events[1].id.starts_with("transfer:fixture:claude:held:"));
    assert_eq!(events[1].ts, Some(1767225601.));
    assert_eq!(events[2].id, "transfer:fixture:claude:delivery:same");
    assert_eq!(events[2].ts, Some(1767225603.));
    assert_ne!(events[0].id, events[3].id);
}

fn expand(value: &Value, home: &Path) -> Value {
    match value {
        Value::String(value) => {
            let file = match value.as_str() {
                "@SOURCE@" => Some("snapshot.jsonl"),
                "@ROLLOUT@" => Some("rollout.jsonl"),
                "@CODEX@" => Some("codex"),
                "@HOME@" => Some(""),
                "@ORIGIN@" => Some("original.jsonl"),
                _ => None,
            };
            file.map(|file| json!(home.join(file)))
                .unwrap_or_else(|| json!(value))
        }
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), expand(value, home)))
                .collect(),
        ),
        Value::Array(values) => {
            Value::Array(values.iter().map(|value| expand(value, home)).collect())
        }
        value => value.clone(),
    }
}

fn setup(case: &Value, home: &Path) -> (SessionRow, InternalInfo) {
    std::fs::write(
        home.join("snapshot.jsonl"),
        case["source_bytes"].as_str().unwrap(),
    )
    .unwrap();
    std::fs::write(
        home.join("rollout.jsonl"),
        case["rollout_bytes"].as_str().unwrap(),
    )
    .unwrap();
    let record = expand(&case["record"], home);
    let id = record["id"].as_str().unwrap();
    let records = home.join(".hangar/conversation-transfers");
    std::fs::create_dir_all(&records).unwrap();
    std::fs::write(records.join(format!("{id}.json")), record.to_string()).unwrap();
    let row =
        serde_json::from_value(json!({"name":"s","provider":"codex","transfer_id":id})).unwrap();
    let info = serde_json::from_value(
        json!({"provider":"codex","jsonl":home.join("rollout.jsonl"),
        "history":{"queue":home.join("queue.jsonl")}}),
    )
    .unwrap();
    (row, info)
}

#[test]
fn absent_last_prompt_matches_the_independent_original_python_capture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/speech/http_transfer_history_review.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let directory = tempfile::tempdir().unwrap();
        let (row, info) = setup(case, directory.path());
        let events = read(&row, directory.path(), &info, 30).unwrap().unwrap();
        let actual: Vec<_> = events
            .iter()
            .map(|event| json!({"kind":event.kind,"text":event.text,"ts":event.ts}))
            .collect();
        assert_eq!(json!(actual), case["events"], "{}", case["name"]);
    }
}

#[test]
fn streamed_active_tail_keeps_old_queue_commits_and_timestamp_order() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/speech/http_transfer_history_review.json"
    ))
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let (row, info) = setup(&fixture["cases"][0], home);
    let mut rollout = OpenOptions::new()
        .append(true)
        .open(home.join("rollout.jsonl"))
        .unwrap();
    for index in (0..120).rev() {
        let text = if index == 0 {
            "confirmação antiga".to_owned()
        } else {
            format!("nova-{index}")
        };
        let value = json!({"timestamp":format!("2026-02-02T00:{:02}:{:02}Z",index / 60,index % 60),
            "type":"response_item","payload":{"type":"message","id":format!("active-{index}"),"role":"user",
            "content":[{"type":"input_text","text":text}]}});
        writeln!(rollout, "{value}").unwrap();
    }
    drop(rollout);
    std::fs::write(
        home.join("queue.jsonl"),
        format!(
            "{}\n",
            json!({"id":"q-old","text":"confirmação antiga","ts":1769990399.,"delivered":true})
        ),
    )
    .unwrap();
    let events = read(&row, home, &info, 30).unwrap().unwrap();
    assert_eq!(events.len(), 30);
    assert_eq!(events.first().unwrap().text.as_deref(), Some("nova-90"));
    assert_eq!(events.last().unwrap().text.as_deref(), Some("nova-119"));
    assert!(events.iter().all(|event| event.id.starts_with("transfer:")));
    assert!(events.windows(2).all(|pair| pair[0].ts <= pair[1].ts));
}

#[test]
fn prefix_digest_is_streamed_without_consuming_the_active_suffix() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rollout.jsonl");
    let header = json!({"type":"session_meta","payload":{"id":"thread"}});
    let mut bytes = encoded(&[header.clone()]);
    bytes.extend_from_slice(&vec![b'x'; 1024 * 1024]);
    bytes.push(b'\n');
    let offset = bytes.len();
    let expected = sha(&bytes);
    bytes.extend_from_slice(b"ativo\n");
    std::fs::write(&path, bytes).unwrap();
    stable_read(&path, |reader, _| {
        assert_eq!(prefix(reader, offset as u64, &expected)?, header);
        assert_eq!(reader.stream_position()?, offset as u64);
        let mut suffix = String::new();
        reader.read_to_string(&mut suffix)?;
        assert_eq!(suffix, "ativo\n");
        Ok(())
    })
    .unwrap();
}

#[test]
fn historical_image_serves_only_raster_media_types() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source.jsonl");
    let image = |media: &str| json!({"type":"image","source":{"type":"base64","media_type":media,"data":"PGI+"}});
    let rows = [json!({"type":"user","uuid":"root","parentUuid":null,"message":{"role":"user","content":[
        image("text/html"), image("image/svg+xml"), image("image/JPEG"),
    ]}})];
    let bytes = encoded(&rows);
    std::fs::write(&path, &bytes).unwrap();
    let record = json!({"id":"fixture","source":{"path":path,"digest":sha(&bytes),"selected_uuids":["root"]}});
    let media = |index| historical_image(&record, "transfer:fixture:claude:root", index).unwrap().unwrap().1;
    assert_eq!(media(0), "application/octet-stream");
    assert_eq!(media(1), "application/octet-stream");
    assert_eq!(media(2), "image/jpeg");
}

#[test]
fn baton_window_keeps_a_last_line_bigger_than_the_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.jsonl");
    let first = json!({"type":"user","uuid":"u1","timestamp":"2026-11-08T12:00:01Z","message":{"role":"user","content":"pedido 1"}});
    let big = json!({"type":"user","uuid":"u2","timestamp":"2026-11-08T12:00:02Z",
        "message":{"role":"user","content":format!("pedido grande {}", "x".repeat(9 * 1024 * 1024))}});
    std::fs::write(&path, format!("{first}\n{big}\n")).unwrap();
    let mut row = crate::list::links::blank_row("s");
    row.provider = "claude".into();
    row.jsonl = Some(path.to_string_lossy().into_owned());
    let Ok(window) = baton_window(&row, dir.path(), dir.path()) else { panic!("leitura do bastão falhou") };
    let said: Vec<_> = window.events.iter().filter_map(|e| e.text.as_deref()).map(|t| &t[..t.len().min(13)]).collect();
    assert_eq!(said, ["pedido 1", "pedido grande"]);
}

#[test]
fn baton_window_reads_only_the_tail_of_a_large_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.jsonl");
    let mut text = format!("{{\"type\":\"user\",\"pad\":\"{}\"}}\n", "x".repeat(9 * 1024 * 1024));
    for i in 1..=3 {
        text += &format!("{}\n", json!({"type":"user","uuid":format!("u{i}"),"timestamp":format!("2026-11-08T12:00:0{i}Z"),
            "message":{"role":"user","content":format!("pedido {i}")}}));
    }
    std::fs::write(&path, text).unwrap();
    let mut row = crate::list::links::blank_row("s");
    row.provider = "claude".into();
    row.jsonl = Some(path.to_string_lossy().into_owned());
    let Ok(window) = baton_window(&row, dir.path(), dir.path()) else { panic!("leitura do bastão falhou") };
    let read: usize = window.rows.iter().map(String::len).sum();
    assert!(read <= 8 * 1024 * 1024, "leu {read} bytes");
    let said: Vec<_> = window.events.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(said, ["pedido 1", "pedido 2", "pedido 3"]);
}

fn transferred_session(home: &Path) -> (PathBuf, u64) {
    let owner = home.join("account");
    std::fs::create_dir_all(&owner).unwrap();
    let path = owner.join("thread.jsonl");
    let id = "51234567-89ab-4cde-8fab-0123456789ab";
    let imported = json!({"type":"response_item","payload":{"id":"imported","type":"message","role":"user","content":[{"type":"input_text","text":"origem"}]}});
    let prefix = format!("{}\n{imported}\n", json!({"type":"session_meta","payload":{"id":"thread"}}));
    std::fs::write(&path, &prefix).unwrap();
    let source = home.join("source.jsonl");
    std::fs::write(&source, b"{}\n").unwrap();
    let record = json!({"id":id,"name":"session","phase":"complete","source":{"provider":"claude","path":source},
        "origin_meta":{"model":"claude-opus-5-5"},
        "destination_meta":{"codex_home":owner,"model":"gpt-6.2-sol","effort":"low"},"boundary":{"thread_id":"thread","rollout_path":path,"min_offset":prefix.len(),
        "prefix_digest":hangar_conversation_transfer::digest(prefix.as_bytes()),"imported_item_ids":["imported"]}});
    let base = home.join(".hangar/conversation-transfers");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join(format!("{id}.json")), record.to_string()).unwrap();
    let sidecars = crate::runtime::codex_sidecar::dir(home);
    crate::runtime::codex_sidecar::put(&sidecars, "session",
        json!({"name":"session","codex_home":owner,"thread_id":"thread","transfer_id":id}).as_object().unwrap()).unwrap();
    (path, prefix.len() as u64)
}

fn event(kind: &str, offset: u64, ts: f64) -> ChatEvent {
    ChatEvent { kind: ChatKind::from(kind), id: format!("e{offset}"), offset: Some(offset), ts: Some(ts), ..ChatEvent::default() }
}

/// O `/history` de verdade: offsets vêm do leitor, não do teste.
fn real_history(path: &Path) -> Vec<ChatEvent> {
    hangar_transcript::merged_history_with_notices(&hangar_transcript::HistoryRequest { provider: Provider::Codex, jsonl: path.to_owned(),
        queue: None, limit: None, tail_window: hangar_transcript::TAIL_WINDOW }).unwrap()
}

#[test]
fn handoff_divider_sits_between_the_imported_history_and_the_first_new_turn() {
    let directory = tempfile::tempdir().unwrap();
    let (path, _) = transferred_session(directory.path());
    let turn = |role: &str, kind: &str, text: &str| json!({"timestamp":"2026-11-20T10:00:00Z","type":"response_item",
        "payload":{"type":"message","role":role,"content":[{"type":kind,"text":text}]}});
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(file, "{}\n{}", turn("user", "input_text", "novo"), turn("assistant", "output_text", "resposta")).unwrap();
    let mut events = real_history(&path);
    insert_handoff_divider(directory.path(), "session", &path, &mut events);
    let kinds: Vec<_> = events.iter().map(|e| e.kind.as_str().to_owned()).collect();
    assert_eq!(kinds, ["user_msg", "handoff", "user_msg", "assistant_msg"]);
    let divider = &events[1];
    assert_eq!(divider.id, "transfer:51234567-89ab-4cde-8fab-0123456789ab:handoff");
    let handoff = divider.handoff.as_ref().unwrap();
    assert_eq!((handoff.from_provider.as_deref(), handoff.from_model.as_deref()), (Some("claude"), Some("claude-opus-5-5")));
    assert_eq!((handoff.to_provider.as_deref(), handoff.to_model.as_deref(), handoff.to_effort.as_deref()), (Some("codex"), Some("gpt-6.2-sol"), Some("low")));
    let wire = serde_json::to_value(divider).unwrap();
    assert_eq!((wire["kind"].as_str(), wire["handoff"]["to_model"].as_str()), (Some("handoff"), Some("gpt-6.2-sol")));
}

#[test]
fn handoff_divider_closes_the_history_before_any_new_turn_and_skips_other_conversations() {
    let directory = tempfile::tempdir().unwrap();
    let (path, boundary) = transferred_session(directory.path());
    let mut events = real_history(&path);
    insert_handoff_divider(directory.path(), "session", &path, &mut events);
    assert_eq!(events.last().map(|e| e.kind.as_str()), Some("handoff"));
    let mut later = vec![event("user_msg", boundary, 2.), event("assistant_msg", boundary + 90, 3.)];
    insert_handoff_divider(directory.path(), "session", &path, &mut later);
    assert_eq!(later.len(), 2, "página só com turnos do Codex não leva o divisor");
    let mut untouched = vec![event("user_msg", 10, 1.)];
    insert_handoff_divider(directory.path(), "other", &path, &mut untouched);
    assert_eq!(untouched.len(), 1, "conversa sem transferência fica igual");
    let wire = serde_json::to_value(&untouched[0]).unwrap();
    assert!(wire.get("handoff").is_none(), "evento comum não leva o campo");
}

#[test]
fn portable_claude_history_keeps_the_full_source_and_hides_the_injected_copy() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.jsonl");
    let source_bytes = encoded(&[
        json!({"uuid":"user","parentUuid":null,"type":"user","timestamp":"2026-11-29T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Histórico completo"}]}}),
        json!({"uuid":"answer","parentUuid":"user","type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Resposta da origem"}]}}),
    ]);
    std::fs::write(&source,&source_bytes).unwrap();
    let destination = dir.path().join("destination.jsonl");
    let prefix = encoded(&[json!({"uuid":"context","parentUuid":null,"sessionId":"destination","type":"user","message":{"role":"user","content":"cópia injetada"}})]);
    let mut native = prefix.clone();
    native.extend(encoded(&[json!({"uuid":"new","parentUuid":"context","sessionId":"destination","type":"assistant","timestamp":"2026-11-29T11:00:00Z","message":{"role":"assistant","content":[{"type":"text","text":"Continuação no Claude"}]}})]));
    std::fs::write(&destination,native).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let record = hangar_conversation_transfer::TransferRecord {id:id.into(),name:"conversation".into(),source_life:"k:key".into(),
        phase:hangar_conversation_transfer::TransferPhase::Complete,
        source:Some(hangar_conversation_transfer::ConversationSource {path:source.to_string_lossy().into_owned(),provider:"claude".into(),digest:sha(&source_bytes),selected_uuids:vec!["user".into(),"answer".into()]}),
        origin_meta:json!({"provider":"antigravity","key":"key"}),destination_meta:Some(json!({"provider":"claude","jsonl":destination,"session_id":"destination","key":"key","lifecycle_id":"k:key"})),
        boundary:Some(hangar_conversation_transfer::ImportBoundary {thread_id:"destination".into(),rollout_path:destination.to_string_lossy().into_owned(),min_offset:prefix.len() as u64,imported_item_ids:Vec::new(),prefix_digest:Some(sha(&prefix))}),error_code:None,inline_pending:None};
    hangar_conversation_transfer::Store::new(dir.path().join(".hangar/conversation-transfers")).save(&record).unwrap();
    let mut row:SessionRow = serde_json::from_value(json!({"name":"conversation","provider":"claude","jsonl":destination,"conta":"claude:/old-account","transfer_id":id})).unwrap();
    let mut info = InternalInfo {provider:"claude".into(),jsonl:Some(destination.clone()),session_key:"destination".into(),history:json!({}),headless:true,lifecycle_id:Some("k:key".into()),cwd:None};
    let events = read(&row,dir.path(),&info,20).unwrap().expect("histórico composto");
    let expected = ["Histórico completo","Resposta da origem","Continuação no Claude"];
    assert_eq!(events.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),expected);
    let published = published_history(dir.path(),"conversation",&info,20).unwrap().expect("Claude com terminal não tem sidecar");
    assert_eq!(published.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),expected);
    let moved = dir.path().join("other-account/destination.jsonl");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&destination,&moved).unwrap();
    info.jsonl = Some(moved.clone());row.jsonl = Some(moved.to_string_lossy().into_owned());row.conta = Some("claude:/other-account".into());
    let published = published_history(dir.path(),"renamed",&info,20).unwrap().expect("troca de conta e nome mantém a conversa");
    assert_eq!(published.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),expected);
    let filter = LiveContext::new(dir.path().into(),"conversation".into()).filter(&moved).unwrap().expect("SSE usa a mesma fronteira sem sidecar");
    assert!(!filter.includes(&prefix,0).unwrap());
    let active = std::fs::read(&moved).unwrap();
    assert!(filter.includes(&active[prefix.len()..],prefix.len() as u64).unwrap());
    let mut next = ChatEvent {id:"new".into(),..ChatEvent::default()};filter.decorate(&mut next);
    assert_eq!(published.last().map(|event|event.id.as_str()),Some(next.id.as_str()));
    assert_eq!(next.id,"new","mensagem nova conserva o UUID nativo para imagens e citações");
    let archived = archived_history(&native_record(dir.path(),"claude","destination").unwrap().unwrap(),&moved,dir.path()).unwrap();
    assert_eq!(archived.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),expected);
    let mut terminal_row = row.clone();terminal_row.transfer_id = None;terminal_row.name = "renamed".into();terminal_row.lifecycle_id = Some("t:new-birth".into());
    assert_eq!(crate::list::local_transfers::session_transfer_id(dir.path(),&terminal_row).unwrap().as_deref(),Some(id));
    assert_eq!(crate::list::local_transfers::session_phase(dir.path(),"renamed",Some(&terminal_row),Some("t:new-birth")).unwrap().as_deref(),Some("complete"));
    let rows = portable_source_rows(&row,dir.path()).unwrap().expect("fonte da próxima troca");
    let raw = hangar_conversation_transfer::compose_snapshot(&rows).unwrap();
    let context = hangar_conversation_transfer::portable_context(&raw,"/archive/next-switch.jsonl",16000).unwrap();
    let serialized = serde_json::to_string(&context.items).unwrap();
    assert!(serialized.contains("Histórico completo") && serialized.contains("Continuação no Claude"));
    assert!(!serialized.contains("cópia injetada"));
}

#[test]
fn transferred_codex_history_survives_a_session_rename() {
    use hangar_conversation_transfer::{ConversationSource,ImportBoundary,Store,TransferPhase,TransferRecord};
    let dir=tempfile::tempdir().unwrap();let home=dir.path();let owner=home.join("account");std::fs::create_dir_all(&owner).unwrap();
    let source=home.join("source.jsonl");let raw=encoded(&[json!({"uuid":"root","parentUuid":null,"type":"user","message":{"role":"user","content":"Pedido na origem"}})]);std::fs::write(&source,&raw).unwrap();
    let path=owner.join("thread.jsonl");
    let prefix=encoded(&[json!({"type":"session_meta","payload":{"id":"thread"}}),json!({"type":"response_item","payload":{"id":"seed","type":"message","role":"user","content":[{"type":"input_text","text":"cópia injetada"}]}})]);
    let mut native=prefix.clone();native.extend(encoded(&[json!({"type":"response_item","payload":{"id":"new","type":"message","role":"assistant","content":[{"type":"output_text","text":"Continuação no Codex"}]}})]));std::fs::write(&path,native).unwrap();
    let id="11111111-1111-4111-8111-111111111111";
    Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {id:id.into(),name:"original".into(),source_life:"k:key".into(),phase:TransferPhase::Complete,
        source:Some(ConversationSource {path:source.to_string_lossy().into_owned(),provider:"claude".into(),digest:sha(&raw),selected_uuids:vec!["root".into()]}),
        origin_meta:json!({"provider":"claude","key":"key"}),destination_meta:Some(json!({"provider":"codex","codex_home":owner,"thread_id":"thread"})),
        boundary:Some(ImportBoundary {thread_id:"thread".into(),rollout_path:path.to_string_lossy().into_owned(),min_offset:prefix.len() as u64,imported_item_ids:vec!["seed".into()],prefix_digest:Some(sha(&prefix))}),error_code:None,inline_pending:None}).unwrap();
    let info:InternalInfo=serde_json::from_value(json!({"provider":"codex","jsonl":path,"session_key":"thread","history":{}})).unwrap();
    let events=published_history(home,"renamed",&info,20).unwrap().unwrap();
    assert_eq!(events.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),["Pedido na origem","Continuação no Codex"]);
}

#[test]
fn transferred_history_is_composed_while_the_destination_is_publishing() {
    use hangar_conversation_transfer::{ConversationSource,ImportBoundary,Store,TransferPhase,TransferRecord};
    let dir=tempfile::tempdir().unwrap();let home=dir.path();let owner=home.join("account");std::fs::create_dir_all(&owner).unwrap();
    let source=home.join("source.jsonl");let raw=encoded(&[json!({"uuid":"root","parentUuid":null,"type":"user","message":{"role":"user","content":"Pedido na origem"}})]);std::fs::write(&source,&raw).unwrap();
    let path=owner.join("thread.jsonl");
    let prefix=encoded(&[json!({"type":"session_meta","payload":{"id":"thread"}}),json!({"type":"response_item","payload":{"id":"seed","type":"message","role":"user","content":[{"type":"input_text","text":"cópia injetada"}]}})]);
    let mut native=prefix.clone();native.extend(encoded(&[json!({"type":"response_item","payload":{"id":"new","type":"message","role":"assistant","content":[{"type":"output_text","text":"Continuação no Codex"}]}})]));std::fs::write(&path,native).unwrap();
    let id="11111111-1111-4111-8111-111111111111";
    Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {id:id.into(),name:"original".into(),source_life:"k:key".into(),phase:TransferPhase::Publishing,
        source:Some(ConversationSource {path:source.to_string_lossy().into_owned(),provider:"claude".into(),digest:sha(&raw),selected_uuids:vec!["root".into()]}),
        origin_meta:json!({"provider":"claude","key":"key"}),destination_meta:Some(json!({"provider":"codex","codex_home":owner,"thread_id":"thread"})),
        boundary:Some(ImportBoundary {thread_id:"thread".into(),rollout_path:path.to_string_lossy().into_owned(),min_offset:prefix.len() as u64,imported_item_ids:vec!["seed".into()],prefix_digest:Some(sha(&prefix))}),error_code:None,inline_pending:None}).unwrap();
    let info:InternalInfo=serde_json::from_value(json!({"provider":"codex","jsonl":path,"session_key":"thread","history":{}})).unwrap();
    let events=published_history(home,"original",&info,20).unwrap().expect("a publicação já tem a fronteira");
    assert_eq!(events.iter().filter_map(|event|event.text.as_deref()).collect::<Vec<_>>(),["Pedido na origem","Continuação no Codex"]);
}

#[test]
fn handoff_divider_says_when_the_images_stayed_behind() {
    let with = json!({"origin_meta":{"provider":"claude"},"destination_meta":{"provider":"codex","images_omitted":true}});
    assert!(handoff_divider(&with,"id").handoff.unwrap().images_omitted);
    let without = json!({"origin_meta":{"provider":"claude"},"destination_meta":{"provider":"codex"}});
    let divider = handoff_divider(&without,"id");
    assert!(!divider.handoff.as_ref().unwrap().images_omitted);
    assert!(serde_json::to_value(&divider).unwrap()["handoff"].get("images_omitted").is_none(),"divisor sem imagens fica com o formato de antes");
}

#[test]
fn published_history_and_live_context_compose_and_strip_inline_dossier_for_antigravity_and_kimi() {
    use hangar_conversation_transfer::{
        ConversationSource, ImportBoundary, Store, TransferPhase, TransferRecord,
    };

    // Caso 1: origem Codex -> destino Antigravity
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source_codex.jsonl");
    let source_bytes = encoded(&[
        json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Pedido no Codex"}]}}),
        json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta no Codex"}]}}),
    ]);
    std::fs::write(&source, &source_bytes).unwrap();

    let agy_conv = "904fd70e-847b-49ed-9999-a13d7a4d9a98";
    let agy_dir = home.join(agy_conv).join(".system_generated/logs");
    std::fs::create_dir_all(&agy_dir).unwrap();
    let agy_path = agy_dir.join("transcript_full.jsonl");
    let inline_prompt = "<hangar-handoff-context transfer_id=\"22222222-2222-4222-8222-222222222222\">\nContexto interno da troca\n</hangar-handoff-context>\n\nContinue o módulo B";
    let agy_bytes = encoded(&[
        json!({"step_index":0,"type":"USER_INPUT","created_at":"2026-12-02T10:01:00Z","content":format!("<USER_REQUEST>{inline_prompt}</USER_REQUEST>")}),
        json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-02T10:01:05Z","content":"Seguindo no Antigravity"}),
    ]);
    std::fs::write(&agy_path, &agy_bytes).unwrap();

    let agy_id = "22222222-2222-4222-8222-222222222222";
    Store::new(home.join(".hangar/conversation-transfers"))
        .save(&TransferRecord {
            id: agy_id.into(),
            name: "sess-agy".into(),
            source_life: "k:key1".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: source.to_string_lossy().into_owned(),
                provider: "codex".into(),
                digest: sha(&source_bytes),
                selected_uuids: vec!["u1".into(), "a1".into()],
            }),
            origin_meta: json!({"provider":"codex","model":"gpt-6.2-sol","key":"key1"}),
            destination_meta: Some(json!({"provider":"antigravity","model":"gemini-4-neon","key":"key1","lifecycle_id":"k:key1"})),
            boundary: Some(ImportBoundary {
                thread_id: agy_conv.into(),
                rollout_path: agy_path.to_string_lossy().into_owned(),
                min_offset: 0,
                imported_item_ids: Vec::new(),
                prefix_digest: None,
            }),
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    let agy_info = InternalInfo {
        provider: "antigravity".into(),
        jsonl: Some(agy_path.clone()),
        session_key: agy_conv.into(),
        history: json!({}),
        headless: true,
        lifecycle_id: Some("k:key1".into()),
        cwd: None,
    };
    let events = published_history(home, "sess-agy", &agy_info, 20)
        .unwrap()
        .expect("histórico composto do Antigravity");
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["user_msg", "assistant_msg", "handoff", "user_msg", "assistant_msg"]);
    let texts: Vec<&str> = events.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, ["Pedido no Codex", "Resposta no Codex", "Continue o módulo B", "Seguindo no Antigravity"]);
    let divider = events[2].handoff.as_ref().expect("divisor handoff");
    assert_eq!(divider.from_provider.as_deref(), Some("codex"));
    assert_eq!(divider.to_provider.as_deref(), Some("antigravity"));

    // SSE ao vivo (LiveContext) também limpa o dossiê inline do evento UserMsg
    let live_filter = LiveContext::new(home.into(), "sess-agy".into())
        .filter(&agy_path)
        .unwrap()
        .expect("LiveFilter do Antigravity");
    let mut live_user = ChatEvent {
        kind: ChatKind::UserMsg,
        id: "u-live".into(),
        text: Some(inline_prompt.into()),
        ..ChatEvent::default()
    };
    live_filter.decorate(&mut live_user);
    assert_eq!(live_user.text.as_deref(), Some("Continue o módulo B"));

    // Caso 2: origem Antigravity -> destino Kimi (sem boundary, achado pela sessão/vida)
    let kimi_dir = home.join("kimi-sessions/hash/session_12345678-1234-4234-8234-123456789abc/agents/main");
    std::fs::create_dir_all(&kimi_dir).unwrap();
    let kimi_path = kimi_dir.join("wire.jsonl");
    let kimi_prompt = "<hangar-handoff-context transfer_id=\"33333333-3333-4333-8333-333333333333\">\nDossiê Kimi\n</hangar-handoff-context>\n\nRode os testes";
    let kimi_bytes = encoded(&[
        json!({"type":"context.append_message","time":1767225700000_i64,"message":{"id":"m1","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":kimi_prompt}]}}),
        json!({"type":"context.append_loop_event","time":1767225705000_i64,"event":{"uuid":"e1","type":"content.part","part":{"type":"text","text":"Testes rodando no Kimi"}}}),
    ]);
    std::fs::write(&kimi_path, &kimi_bytes).unwrap();
    let kimi_id = "33333333-3333-4333-8333-333333333333";
    Store::new(home.join(".hangar/conversation-transfers"))
        .save(&TransferRecord {
            id: kimi_id.into(),
            name: "sess-kimi".into(),
            source_life: "k:key2".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: source.to_string_lossy().into_owned(),
                provider: "antigravity".into(),
                digest: sha(&source_bytes),
                selected_uuids: vec!["u1".into(), "a1".into()],
            }),
            origin_meta: json!({"provider":"antigravity","model":"gemini-4-neon","key":"key2"}),
            destination_meta: Some(json!({"provider":"kimi","model":"kimi-k3.1","key":"key2","lifecycle_id":"k:key2"})),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    let kimi_info = InternalInfo {
        provider: "kimi".into(),
        jsonl: Some(kimi_path.clone()),
        session_key: "session_12345678-1234-4234-8234-123456789abc".into(),
        history: json!({}),
        headless: false,
        lifecycle_id: Some("k:key2".into()),
        cwd: None,
    };
    let kimi_events = published_history(home, "sess-kimi", &kimi_info, 20)
        .unwrap()
        .expect("histórico composto do Kimi");
    let kimi_kinds: Vec<&str> = kimi_events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kimi_kinds, ["user_msg", "assistant_msg", "handoff", "user_msg", "assistant_msg"]);
    let kimi_texts: Vec<&str> = kimi_events.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(kimi_texts, ["Pedido no Codex", "Resposta no Codex", "Rode os testes", "Testes rodando no Kimi"]);

    let kimi_live = LiveContext::new(home.into(), "sess-kimi".into())
        .filter(&kimi_path)
        .unwrap()
        .expect("LiveFilter do Kimi");
    let mut kimi_user = ChatEvent {
        kind: ChatKind::UserMsg,
        id: "k-live".into(),
        text: Some(kimi_prompt.into()),
        ..ChatEvent::default()
    };
    kimi_live.decorate(&mut kimi_user);
    assert_eq!(kimi_user.text.as_deref(), Some("Rode os testes"));
}

#[test]
fn codex_transfer_history_accepts_codex_antigravity_and_kimi_sources() {
    use hangar_conversation_transfer::{
        ConversationSource, ImportBoundary, Store, TransferPhase, TransferRecord,
    };
    for source_provider in ["antigravity", "kimi", "codex"] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let owner = home.join("account");
        std::fs::create_dir_all(&owner).unwrap();
        let source = home.join("source.jsonl");
        let raw = encoded(&[json!({"uuid":"root","parentUuid":null,"type":"user","message":{"role":"user","content":"Pedido na origem"}})]);
        std::fs::write(&source, &raw).unwrap();
        let path = owner.join("thread.jsonl");
        let prefix = encoded(&[
            json!({"type":"session_meta","payload":{"id":"thread"}}),
            json!({"type":"response_item","payload":{"id":"seed","type":"message","role":"user","content":[{"type":"input_text","text":"cópia injetada"}]}}),
        ]);
        let mut native = prefix.clone();
        native.extend(encoded(&[
            json!({"type":"response_item","payload":{"id":"new","type":"message","role":"assistant","content":[{"type":"output_text","text":"Continuação no Codex"}]}}),
        ]));
        std::fs::write(&path, native).unwrap();
        let id = "44444444-4444-4444-8444-444444444444";
        Store::new(home.join(".hangar/conversation-transfers"))
            .save(&TransferRecord {
                id: id.into(),
                name: "original".into(),
                source_life: "k:key".into(),
                phase: TransferPhase::Complete,
                source: Some(ConversationSource {
                    path: source.to_string_lossy().into_owned(),
                    provider: source_provider.into(),
                    digest: sha(&raw),
                    selected_uuids: vec!["root".into()],
                }),
                origin_meta: json!({"provider":source_provider,"key":"key"}),
                destination_meta: Some(json!({"provider":"codex","codex_home":owner,"thread_id":"thread"})),
                boundary: Some(ImportBoundary {
                    thread_id: "thread".into(),
                    rollout_path: path.to_string_lossy().into_owned(),
                    min_offset: prefix.len() as u64,
                    imported_item_ids: vec!["seed".into()],
                    prefix_digest: Some(sha(&prefix)),
                }),
                error_code: None,
                inline_pending: None,
            })
            .unwrap();
        let info: InternalInfo = serde_json::from_value(json!({"provider":"codex","jsonl":path,"session_key":"thread","history":{}})).unwrap();
        let events = published_history(home, "original", &info, 20)
            .unwrap()
            .unwrap_or_else(|| panic!("histórico composto para origem {source_provider}"));
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["user_msg", "handoff", "assistant_msg"], "origem {source_provider}");
        let texts: Vec<&str> = events.iter().filter_map(|e| e.text.as_deref()).collect();
        assert_eq!(texts, ["Pedido na origem", "Continuação no Codex"], "origem {source_provider}");
    }
}

#[test]
fn inline_transfer_validates_lifecycle_and_binds_boundary_against_recreated_session_and_clear() {
    use hangar_conversation_transfer::{
        ConversationSource, Store, TransferPhase, TransferRecord,
    };

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source.jsonl");
    let source_bytes = encoded(&[
        json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Antes da troca"}]}}),
        json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta antiga"}]}}),
    ]);
    std::fs::write(&source, &source_bytes).unwrap();

    let id = "44444444-4444-4444-8444-444444444444";
    let dst_key = "0123456789abcdef0123456789abcdef";
    let store = Store::new(home.join(".hangar/conversation-transfers"));
    store
        .save(&TransferRecord {
            id: id.into(),
            name: "sess-recreate".into(),
            source_life: "k:src-old".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: source.to_string_lossy().into_owned(),
                provider: "claude".into(),
                digest: sha(&source_bytes),
                selected_uuids: vec!["u1".into(), "a1".into()],
            }),
            origin_meta: json!({"provider":"claude","model":"opus","key":"src-old"}),
            destination_meta: Some(json!({
                "provider": "kimi",
                "model": "kimi-k3.1",
                "key": dst_key,
                "lifecycle_id": format!("k:{dst_key}"),
                "images_omitted": true
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    let hangar = home.join(".hangar");
    let enabled = hangar_memory::settings::set(&hangar, true).unwrap();
    hangar_memory::settings::with_enabled(&hangar, enabled.generation, |_| {
        hangar_memory::privacy::disclose(&hangar, hangar_memory::privacy::Identity {
            name: "sess-recreate", life: "t:17", key: Some(dst_key), sid: Some("source"),
        })
    }).unwrap();
    hangar_memory::settings::set(&hangar, false).unwrap();

    let conv1_dir = home.join("kimi-sessions/h/session_11111111-1111-4111-8111-111111111111/agents/main");
    std::fs::create_dir_all(&conv1_dir).unwrap();
    let conv1_path = conv1_dir.join("wire.jsonl");
    std::fs::write(
        &conv1_path,
        encoded(&[
            json!({"type":"context.append_message","time":1767225700000_i64,"message":{"id":"m1","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"Novo turno"}]}}),
        ]),
    )
    .unwrap();

    // Sessão recriada com o mesmo nome, mas outra lifecycle_id/key, NUNCA pode herdar histórico antigo.
    let recreated_info = InternalInfo {
        provider: "kimi".into(),
        jsonl: Some(conv1_path.clone()),
        session_key: "session_11111111-1111-4111-8111-111111111111".into(),
        history: json!({}),
        headless: false,
        lifecycle_id: Some("k:fedcba9876543210fedcba9876543210:g:1".into()),
        cwd: None,
    };
    assert!(
        published_history(home, "sess-recreate", &recreated_info, 20)
            .unwrap()
            .is_none(),
        "sessão recriada com outra lifecycle_id não pode casar com transferência antiga"
    );
    assert!(
        LiveContext::new(home.into(), "sess-recreate".into())
            .with_lifecycle(Some("k:fedcba9876543210fedcba9876543210:g:1".into()))
            .filter(&conv1_path)
            .unwrap()
            .is_none(),
        "LiveContext com outra lifecycle_id não pode casar com transferência antiga"
    );

    assert!(!hangar_memory::privacy::private_conversation(&hangar, &recreated_info.session_key));

    // A sessão real (lifecycle compatível com geração) casa, expõe images_omitted no divisor e fixa boundary.thread_id.
    let real_life = format!("k:{dst_key}:g:1");
    let real_info = InternalInfo {
        lifecycle_id: Some(real_life.clone()),
        ..recreated_info.clone()
    };
    let events = published_history(home, "sess-recreate", &real_info, 20)
        .unwrap()
        .expect("sessão real com mesma chave deve compor histórico");
    let divider = events.iter().find_map(|e| e.handoff.as_ref()).expect("divisor handoff");
    assert!(divider.images_omitted, "HandoffDivider deve propagar images_omitted");

    assert!(hangar_memory::privacy::private_conversation(&hangar, &real_info.session_key));
    let saved = store.load(id).unwrap().unwrap();
    assert_eq!(
        saved.boundary.as_ref().map(|b| b.thread_id.as_str()),
        Some("session_11111111-1111-4111-8111-111111111111"),
        "boundary.thread_id deve ser persistido assim que a conversa real for descoberta"
    );

    // Após /clear na mesma vida, surge uma conversa nova que NÃO pode herdar o histórico antigo.
    let conv2_dir = home.join("kimi-sessions/h/session_22222222-2222-4222-8222-222222222222/agents/main");
    std::fs::create_dir_all(&conv2_dir).unwrap();
    let conv2_path = conv2_dir.join("wire.jsonl");
    std::fs::write(
        &conv2_path,
        encoded(&[
            json!({"type":"context.append_message","time":1767225800000_i64,"message":{"id":"m2","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"Depois do clear"}]}}),
        ]),
    )
    .unwrap();
    let after_clear = InternalInfo {
        jsonl: Some(conv2_path.clone()),
        session_key: "session_22222222-2222-4222-8222-222222222222".into(),
        ..real_info
    };
    assert!(
        published_history(home, "sess-recreate", &after_clear, 20)
            .unwrap()
            .is_none(),
        "conversa pós-/clear não pode herdar histórico da transferência anterior"
    );
    assert!(
        LiveContext::new(home.into(), "sess-recreate".into())
            .with_lifecycle(Some(real_life))
            .filter(&conv2_path)
            .unwrap()
            .is_none(),
        "LiveContext pós-/clear não pode herdar filtro da transferência anterior"
    );
    assert!(!hangar_memory::privacy::private_conversation(&hangar, &after_clear.session_key));
}

#[test]
fn queued_rows_of_an_inline_transfer_hide_the_dossier_and_match_the_stripped_transcript() {
    use hangar_conversation_transfer::{ConversationSource, Store, TransferPhase, TransferRecord};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source.jsonl");
    let source_bytes = encoded(&[
        // A origem começa antes do destino e da fila: linha da fila mais antiga que a origem é de outra sessão e some.
        json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Antes da troca"}]}}),
    ]);
    std::fs::write(&source, &source_bytes).unwrap();
    let kimi_dir = home.join("kimi-sessions/h/session_99999999-9999-4999-8999-999999999999/agents/main");
    std::fs::create_dir_all(&kimi_dir).unwrap();
    let kimi_path = kimi_dir.join("wire.jsonl");
    let dossier = "<hangar-handoff-context transfer_id=\"55555555-5555-4555-8555-555555555555\">\nDossiê da fila\n</hangar-handoff-context>";
    let delivered = format!("{dossier}\n\nRode os testes");
    std::fs::write(
        &kimi_path,
        encoded(&[
            json!({"type":"context.append_message","time":1767225700000_i64,"message":{"id":"m1","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":delivered}]}}),
        ]),
    )
    .unwrap();
    let id = "55555555-5555-4555-8555-555555555555";
    Store::new(home.join(".hangar/conversation-transfers"))
        .save(&TransferRecord {
            id: id.into(),
            name: "sess-fila".into(),
            source_life: "k:key-fila".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: source.to_string_lossy().into_owned(),
                provider: "claude".into(),
                digest: sha(&source_bytes),
                selected_uuids: vec!["u1".into()],
            }),
            origin_meta: json!({"provider":"claude","key":"key-fila"}),
            destination_meta: Some(json!({"provider":"kimi","key":"key-fila","lifecycle_id":"k:key-fila"})),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();
    // Uma linha já entregue (o transcript a confirma, sem `confirmed` na fila) e outra ainda esperando.
    let queue = home.join("queue.jsonl");
    std::fs::write(
        &queue,
        encoded(&[
            json!({"id":"q1","text":delivered,"ts":1767225690.0,"delivered":true}),
            json!({"id":"q2","text":format!("{dossier}\n\nOutro pedido"),"ts":1767225800.0,"delivered":false}),
        ]),
    )
    .unwrap();
    let info = InternalInfo {
        provider: "kimi".into(),
        jsonl: Some(kimi_path),
        session_key: "session_99999999-9999-4999-8999-999999999999".into(),
        history: json!({"queue": queue}),
        headless: false,
        lifecycle_id: Some("k:key-fila".into()),
        cwd: None,
    };
    let events = published_history(home, "sess-fila", &info, 20).unwrap().expect("histórico composto do Kimi");
    let texts: Vec<&str> = events.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, ["Antes da troca", "Rode os testes", "Outro pedido"]);
    assert_eq!(events.last().map(|e| e.id.as_str()), Some("queued-q2"));
}

#[test]
fn machine_move_record_only_strips_the_envelope_and_never_adds_a_handoff_divider() {
    use hangar_conversation_transfer::{MACHINE_MOVE_LIFE, Store, TransferPhase, TransferRecord};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let note = "<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nVeio de outra máquina\n</hangar-handoff-context>";
    let save = |id: &str, name: &str, provider: &str, key: &str| {
        Store::new(home.join(".hangar/conversation-transfers"))
            .save(&TransferRecord {
                id: id.into(),
                name: name.into(),
                source_life: format!("{MACHINE_MOVE_LIFE}{id}"),
                phase: TransferPhase::Complete,
                source: None,
                origin_meta: json!({"provider": provider, "key": key}),
                destination_meta: Some(json!({"provider": provider, "key": key})),
                boundary: None,
                error_code: None,
                inline_pending: None,
            })
            .unwrap();
    };
    let user = || ChatEvent { kind: ChatKind::UserMsg, id: "u1".into(), text: Some(format!("{note}\n\nContinue")), offset: Some(0), ..ChatEvent::default() };

    // Claude com a conversa inteira: o /history do leitor comum só perde o envelope.
    let claude_path = home.join("conversa.jsonl");
    std::fs::write(&claude_path, b"{}\n").unwrap();
    save("66666666-6666-4666-8666-666666666666", "sess-claude", "claude", "key-c");
    let mut events = vec![user(), ChatEvent { kind: ChatKind::AssistantMsg, id: "a1".into(), text: Some("Ok".into()), offset: Some(10), ..ChatEvent::default() }];
    assert!(insert_handoff_divider(home, "sess-claude", &claude_path, &mut events));
    let texts: Vec<&str> = events.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, ["Continue", "Ok"], "sem divisor de troca de agente");

    // Pi ao vivo: achado pela sessão, não pelo nome do arquivo.
    let pi_path = home.join("2026-12-06T10-00-00-000Z_abc.jsonl");
    std::fs::write(&pi_path, b"{}\n").unwrap();
    save("77777777-7777-4777-8777-777777777777", "sess-pi", "pi", "key-p");
    let filter = LiveContext::new(home.into(), "sess-pi".into())
        .with_lifecycle(Some("k:key-p".into()))
        .filter(&pi_path)
        .unwrap()
        .expect("filtro da mudança de máquina");
    assert!(filter.includes(b"{}\n", 0).unwrap());
    let mut live = user();
    filter.decorate(&mut live);
    assert_eq!(live.text.as_deref(), Some("Continue"));

    // Kimi: o registro sem origem não vira histórico composto de troca de agente.
    let kimi_path = home.join("wire.jsonl");
    std::fs::write(&kimi_path, b"").unwrap();
    save("88888888-8888-4888-8888-888888888888", "sess-kimi", "kimi", "key-k");
    let info = InternalInfo {
        provider: "kimi".into(),
        jsonl: Some(kimi_path),
        session_key: "session_99999999-9999-4999-8999-999999999990".into(),
        history: json!({}),
        headless: false,
        lifecycle_id: Some("k:key-k".into()),
        cwd: None,
    };
    assert!(published_history(home, "sess-kimi", &info, 20).unwrap().is_none());
}

/// A mudança de máquina de uma vida antiga com o mesmo nome não vale para a sessão de agora.
#[test]
fn a_machine_move_of_another_life_with_the_name_is_not_this_session() {
    use hangar_conversation_transfer::{MACHINE_MOVE_LIFE, Store, TransferPhase, TransferRecord};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join("session.jsonl");
    std::fs::write(&path, b"{}\n").unwrap();
    let id = "66666666-6666-4666-8666-666666666666";
    Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {
        id: id.into(), name: "chegou".into(), source_life: format!("{MACHINE_MOVE_LIFE}{id}"), phase: TransferPhase::Complete, source: None,
        origin_meta: json!({"provider": "pi"}), destination_meta: Some(json!({"provider": "pi", "key": "key-velha"})),
        boundary: None, error_code: None, inline_pending: None,
    }).unwrap();
    let other = LiveContext::new(home.to_owned(), "chegou".into()).with_lifecycle(Some("k:key-nova".into()));
    assert!(other.filter(&path).unwrap().is_none(), "outra vida com o nome");
    let same = LiveContext::new(home.to_owned(), "chegou".into()).with_lifecycle(Some("k:key-velha".into()));
    assert!(same.filter(&path).unwrap().is_some());
}

#[test]
fn live_context_keeps_the_absence_only_until_a_transfer_is_written() {
    use hangar_conversation_transfer::{MACHINE_MOVE_LIFE, Store, TransferPhase, TransferRecord};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join("session.jsonl");
    std::fs::write(&path, b"{}\n").unwrap();
    let context = LiveContext::new(home.to_owned(), "chegou".into());
    assert!(context.filter(&path).unwrap().is_none());
    let id = "66666666-6666-4666-8666-666666666666";
    Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {
        id: id.into(),
        name: "chegou".into(),
        source_life: format!("{MACHINE_MOVE_LIFE}{id}"),
        phase: TransferPhase::Complete,
        source: None,
        origin_meta: json!({"provider": "pi"}),
        destination_meta: Some(json!({"provider": "pi", "key": "k"})),
        boundary: None,
        error_code: None,
        inline_pending: Some("<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nveio\n</hangar-handoff-context>".into()),
    }).unwrap();
    let filter = context.filter(&path).unwrap().expect("a gravação derruba a ausência guardada");
    assert!(filter.strip_inline);
}

#[test]
fn empty_context_transfer_record_publishes_native_history_without_divider_or_errors() {
    use hangar_conversation_transfer::{Store, TransferPhase, TransferRecord};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let codex_home = home.join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    let store = Store::new(home.join(".hangar/conversation-transfers"));

    for phase in [TransferPhase::Imported, TransferPhase::Publishing, TransferPhase::Complete] {
        for (index, provider) in ["claude", "codex", "antigravity", "kimi"].into_iter().enumerate() {
            let name = format!("sess-empty-{provider}-{phase:?}");
            let id = format!("8888888{index}-8888-4888-8888-888888888888");
            let jsonl = home.join(match provider {
                "antigravity" => "transcript_full.jsonl".to_owned(),
                "kimi" => "wire.jsonl".to_owned(),
                _ => format!("{provider}-{index}.jsonl"),
            });
            std::fs::write(&jsonl, b"{}\n").unwrap();
            let mut dest = json!({
                "name": name,
                "provider": provider,
                "key": format!("k{index}"),
                "lifecycle_id": format!("k:k{index}"),
                "transfer_id": id,
            });
            if provider == "codex" {
                dest["codex_home"] = json!(codex_home);
                dest["thread_id"] = json!("thread-empty");
                dest["rollout_path"] = json!(jsonl);
                let sidecar_dir = crate::runtime::codex_sidecar::dir(home);
                let mut sidecar = serde_json::Map::new();
                sidecar.insert("name".into(), json!(name));
                sidecar.insert("provider".into(), json!("codex"));
                sidecar.insert("codex_home".into(), json!(codex_home));
                sidecar.insert("thread_id".into(), json!("thread-empty"));
                sidecar.insert("transfer_id".into(), json!(id));
                crate::runtime::codex_sidecar::put(&sidecar_dir, &name, &sidecar).unwrap();
            }
            store.save(&TransferRecord {
                id: id.clone(),
                name: name.clone(),
                source_life: format!("k:k{index}"),
                phase,
                source: None,
                origin_meta: json!({"provider": "claude", "key": format!("k{index}")}),
                destination_meta: Some(dest),
                boundary: None,
                error_code: None,
                inline_pending: None,
            }).unwrap();

            let info = InternalInfo {
                provider: provider.into(),
                jsonl: Some(jsonl.clone()),
                session_key: if provider == "codex" { "thread-empty".into() } else { format!("conv-{index}") },
                history: json!({}),
                headless: false,
                lifecycle_id: Some(format!("k:k{index}")),
                cwd: Some(home.to_path_buf()),
            };
            assert!(published_history(home, &name, &info, 100).unwrap().is_none(), "{provider}/{phase:?}: published_history");
            let ctx = LiveContext::new(home.to_owned(), name.clone()).with_lifecycle(Some(format!("k:k{index}")));
            assert!(ctx.filter(&jsonl).unwrap().is_none(), "{provider}/{phase:?}: LiveContext::filter");
            if phase == TransferPhase::Complete {
                let row: SessionRow = serde_json::from_value(json!({
                    "name": name,
                    "provider": provider,
                    "jsonl": jsonl,
                    "codex_home": (provider == "codex").then_some(&codex_home),
                    "transfer_id": id,
                    "lifecycle_id": format!("k:k{index}"),
                })).unwrap();
                assert!(citation_rows(&row, home).unwrap().is_none(), "{provider}: citation_rows");
                assert!(native_record(home, provider, &info.session_key).unwrap().is_none(), "{provider}: native_record");
                if provider == "codex" {
                    assert!(archive_record(home, &codex_home, "thread-empty").unwrap().is_none(), "codex: archive_record");
                }
            }
        }
    }
}

#[test]
fn newer_empty_inline_transfer_blocks_older_unbound_context_on_same_key() {
    use hangar_conversation_transfer::{ConversationSource, Store, TransferPhase, TransferRecord};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let store = Store::new(home.join(".hangar/conversation-transfers"));

    let old_source = home.join("old-claude.jsonl");
    let old_bytes = encoded(&[
        json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Histórico pré-clear"}]}}),
    ]);
    std::fs::write(&old_source, &old_bytes).unwrap();
    let old_id = "11111111-1111-4111-8111-111111111111";
    store
        .save(&TransferRecord {
            id: old_id.into(),
            name: "sess-revisit".into(),
            source_life: "k:same-key:g:1".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: old_source.to_string_lossy().into_owned(),
                provider: "claude".into(),
                digest: sha(&old_bytes),
                selected_uuids: vec!["u1".into()],
            }),
            origin_meta: json!({"provider": "claude", "key": "same-key"}),
            destination_meta: Some(json!({
                "provider": "antigravity",
                "key": "same-key",
                "lifecycle_id": "k:same-key:g:2",
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    // Transferência vazia mais recente na mesma chave e provedor (ex.: após voltar ao Claude e rodar /clear).
    let empty_id = "22222222-2222-4222-8222-222222222222";
    store
        .save(&TransferRecord {
            id: empty_id.into(),
            name: "sess-revisit".into(),
            source_life: "k:same-key:g:3".into(),
            phase: TransferPhase::Complete,
            source: None,
            origin_meta: json!({"provider": "claude", "key": "same-key"}),
            destination_meta: Some(json!({
                "provider": "antigravity",
                "key": "same-key",
                "lifecycle_id": "k:same-key:g:4",
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    let agy_path = home.join("transcript_full.jsonl");
    std::fs::write(&agy_path, b"{}\n").unwrap();
    let info = InternalInfo {
        provider: "antigravity".into(),
        jsonl: Some(agy_path.clone()),
        session_key: "conv-after-clear".into(),
        history: json!({}),
        headless: false,
        lifecycle_id: Some("k:same-key:g:4".into()),
        cwd: Some(home.to_path_buf()),
    };
    assert!(published_history(home, "sess-revisit", &info, 100).unwrap().is_none());
    let ctx = LiveContext::new(home.to_owned(), "sess-revisit".into())
        .with_lifecycle(Some("k:same-key:g:4".into()));
    assert!(ctx.filter(&agy_path).unwrap().is_none());
    // O registro antigo não pode ter recebido boundary vinculado à conversa nova.
    let old_saved = store.load(old_id).unwrap().unwrap();
    assert!(old_saved.boundary.is_none());
}

#[test]
fn source_snapshot_cache_reuses_unchanged_snapshot_and_detects_tampering() {
    use hangar_conversation_transfer::{ConversationSource, Store, TransferPhase, TransferRecord};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source-cache.jsonl");
    let source_bytes = encoded(&[
        json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Primeira pergunta"}]}}),
        json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-01-01T00:00:01Z","message":{"role":"assistant","content":[{"type":"text","text":"Primeira resposta"}]}}),
    ]);
    std::fs::write(&source, &source_bytes).unwrap();
    let dest = home.join("wire.jsonl");
    std::fs::write(&dest, b"").unwrap();

    let id = "99999999-9999-4999-8999-999999999991";
    Store::new(home.join(".hangar/conversation-transfers"))
        .save(&TransferRecord {
            id: id.into(),
            name: "sess-cache".into(),
            source_life: "k:key-cache".into(),
            phase: TransferPhase::Complete,
            source: Some(ConversationSource {
                path: source.to_string_lossy().into_owned(),
                provider: "claude".into(),
                digest: sha(&source_bytes),
                selected_uuids: vec!["u1".into(), "a1".into()],
            }),
            origin_meta: json!({"provider": "claude", "key": "key-cache"}),
            destination_meta: Some(json!({"provider": "kimi", "key": "key-cache", "lifecycle_id": "k:key-cache"})),
            boundary: None,
            error_code: None,
            inline_pending: None,
        })
        .unwrap();

    let info = InternalInfo {
        provider: "kimi".into(),
        jsonl: Some(dest),
        session_key: "session_99999999-9999-4999-8999-999999999991".into(),
        history: json!({}),
        headless: false,
        lifecycle_id: Some("k:key-cache".into()),
        cwd: None,
    };

    // Sonda `limit = 1` funciona sem poluir o cache; leituras subsequentes populam e acertam o cache.
    let probe = published_history(home, "sess-cache", &info, 1).unwrap().expect("sonda");
    assert_eq!(probe.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(), ["Primeira resposta"]);
    let first = published_history(home, "sess-cache", &info, 20).unwrap().expect("primeira leitura");
    let second = published_history(home, "sess-cache", &info, 20).unwrap().expect("segunda leitura em cache");
    assert_eq!(
        first.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(),
        second.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>()
    );
    assert_eq!(second.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(), ["Primeira pergunta", "Primeira resposta"]);

    // Alterar o arquivo de origem muda a assinatura (`len`/mtime) e invalida a entrada, falhando na conferência de digest.
    let mut tampered = source_bytes.clone();
    tampered.extend_from_slice(b"\n");
    std::fs::write(&source, &tampered).unwrap();
    assert!(published_history(home, "sess-cache", &info, 20).is_err());
}

#[test]
fn approx_event_bytes_counts_background_agent_and_handoff_text() {
    let base = ChatEvent { id: "e1".into(), ..Default::default() };
    let mut heavy = base.clone();
    heavy.bg_agent_id = Some("a".repeat(1000));
    heavy.handoff = Some(HandoffDivider { from_model: Some("m".repeat(300)), to_provider: Some("p".repeat(200)), ..Default::default() });
    assert_eq!(approx_event_bytes(&heavy), approx_event_bytes(&base) + 1500);
}
