use super::*;
use hangar_mcp_stdio::call::ANSWER_MAX;
use hangar_voice::organizer;
use serde_json::json;

fn open() -> (Arc<Door>, async_channel::Receiver<ToolRequest>) {
    let (door, tools, _) = door(Served::default());
    door.offer(organizer::tools());
    (door, tools)
}

#[test]
fn the_call_folder_holds_the_bridge_the_rules_and_the_opening_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join(FOLDER);
    let (door, _tools) = open();
    let files = Files::write(&root, 8765, Path::new("/opt/hangar-server"), door.token(), &door.names(), "Regras \"da voz\"").unwrap();
    let credential = Credential::read(&credential_path(&root)).unwrap();
    assert_eq!(credential.token, door.token());
    assert!(credential.url.ends_with(mcp::PATH), "{}", credential.url);
    let agent = std::fs::read_to_string(agent_path(&files.workspace)).unwrap();
    assert!(agent.contains("mcp-stdio") && agent.contains("send_to_session"), "{agent}");
    assert!(!agent.contains(door.token()), "o token fica fora da pasta de trabalho");
    assert_eq!(std::fs::read_to_string(&files.opening).unwrap(), "Regras \"da voz\"");
    assert_eq!(std::fs::read_to_string(&files.settings).unwrap(), settings());
    forget_files(&root);
    for file in [credential_path(&root), agent_path(&files.workspace), files.opening, files.settings] { assert!(!file.exists(), "{}", file.display()); }
}

#[test]
fn the_next_server_cleans_only_the_call_of_its_own_port() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join(FOLDER);
    let (door, _tools) = open();
    let files = Files::write(&root, 1, Path::new("/opt/hangar-server"), door.token(), &door.names(), "Regras").unwrap();
    sweep_folder(&root, 2);
    assert!(files.opening.exists(), "a chamada é de outro servidor");
    sweep_folder(&root, 1);
    assert!(!files.opening.exists() && !credential_path(&root).exists());
}

#[test]
fn an_opening_too_big_loses_the_middle_and_keeps_the_rules_and_the_tools() {
    let text = format!("REGRAS {} FERRAMENTAS", "é".repeat(OPENING_MAX));
    let cut = fit_opening(&text);
    assert!(cut.len() <= OPENING_MAX + 16 && cut.starts_with("REGRAS") && cut.ends_with("FERRAMENTAS"), "{}", cut.len());
    assert_eq!(fit_opening("curta"), "curta");
}

#[test]
fn only_a_known_problem_refuses_the_call() {
    assert_eq!(Reach::Ready.refusal(), None);
    assert_ne!(Reach::NoAgy.refusal(), Reach::SignedOut.refusal());
}

#[tokio::test]
async fn a_tool_waits_for_the_call_and_the_end_of_the_call_frees_it() {
    let (door, tools) = open();
    let asking = tokio::spawn({ let door = door.clone(); async move { door.ask("list_sessions", json!({})).await } });
    let request = tools.recv().await.unwrap();
    assert_eq!(request.tool, "list_sessions");
    request.reply.send(organizer::tool_reply("hangar, parada", true)).unwrap();
    let answer = serde_json::to_value(asking.await.unwrap()).unwrap();
    assert_eq!(answer["content"][0]["text"], "hangar, parada");
    assert_ne!(answer["isError"], true);

    let waiting = tokio::spawn({ let door = door.clone(); async move { door.ask("list_sessions", json!({})).await } });
    let _held = tools.recv().await.unwrap();
    assert!(door.admits(door.token().as_bytes()));
    door.shut();
    assert_eq!(waiting.await.unwrap().is_error, Some(true), "o fim da chamada solta quem esperava");
    assert_eq!(door.ask("list_sessions", json!({})).await.is_error, Some(true));
    assert!(!door.admits(door.token().as_bytes()), "o token cai com a chamada");
}

#[test]
fn an_answer_fits_what_the_agy_reads_inline() {
    let long = rmcp::model::CallToolResult::success(vec![rmcp::model::ContentBlock::text("a ".repeat(ANSWER_MAX))]);
    let fitted = serde_json::to_value(mcp::fitted("read_session", &long)).unwrap();
    let texts: Vec<&str> = fitted["content"].as_array().unwrap().iter().filter_map(|block| block["text"].as_str()).collect();
    assert!(texts[0].len() <= ANSWER_MAX && texts.len() == 2, "cortada e com o aviso do corte");
    let failed = rmcp::model::CallToolResult::error(vec![rmcp::model::ContentBlock::text("não achei")]);
    let failed = mcp::fitted("read_session", &failed);
    assert_eq!(failed.is_error, Some(true), "a falha continua falha");
}

#[test]
fn outside_his_speech_only_readings_pass() {
    let args = |value: Value| value.as_object().cloned().unwrap();
    assert!(mcp::reads("scheduled_tasks", &args(json!({"action": "list"}))) && !mcp::reads("scheduled_tasks", &args(json!({"action": "create"}))));
    assert!(mcp::reads("assistant_journal_read", &args(json!({}))) && !mcp::reads("assistant_pending_resolve", &args(json!({}))));
}

/// O transcript cresce durante a chamada: cada linha sai uma vez, a metade espera o resto, e a abertura fica fora.
#[test]
fn the_talk_is_read_while_the_agy_writes_it() {
    const TALK: &str = "904fd70e-847b-49ed-9999-a13d7a4d9a98";
    let home = tempfile::tempdir().unwrap();
    let (data, workspace) = (home.path().join(".gemini/antigravity-cli"), home.path().join(WORKSPACE));
    let logs = data.join("brain").join(TALK).join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let mut tail = talk::Tail::new(home.path().to_path_buf(), workspace.clone(), 4_000);
    assert!(tail.read().unwrap().is_empty(), "a conversa ainda não nasceu");

    let typed = json!({"display": "/voice live", "timestamp": 5_000, "workspace": workspace.to_string_lossy(), "conversationId": TALK});
    std::fs::write(data.join("history.jsonl"), format!("{typed}\n")).unwrap();
    let answer = |text: &str| json!({"type": "PLANNER_RESPONSE", "created_at": "2026-12-31T15:28:28Z", "content": text}).to_string();
    let request = json!({"type": "USER_INPUT", "content": "<talker_agent_context>\n[2026-12-31T07:28:20-08:00] user: \"Fecha a teste.\"\n</talker_agent_context>"}).to_string();
    let (half, rest) = request.split_at(request.len() / 2);
    let file = logs.join("transcript_full.jsonl");
    std::fs::write(&file, format!("{}\n{half}", answer("pronto"))).unwrap();
    assert!(tail.read().unwrap().is_empty(), "só a resposta à abertura e meia linha");
    std::fs::write(&file, format!("{}\n{half}{rest}\n{}\n", answer("pronto"), answer("Fechei a teste."))).unwrap();
    let said: Vec<_> = tail.read().unwrap().into_iter().map(|line| (line.who, line.text)).collect();
    assert_eq!(said, [(hangar_voice::google::Talker::Person, "Fecha a teste.".to_owned()), (hangar_voice::google::Talker::Agent, "Fechei a teste.".to_owned())]);
    assert!(tail.read().unwrap().is_empty(), "cada linha sai uma vez");
}

#[test]
fn the_answer_goes_to_the_dictation_as_plain_pcm() {
    let wav = wav(&[1, -2]);
    assert!(wav.starts_with(b"RIFF") && &wav[8..16] == b"WAVEfmt " && wav[24..28] == RATE.to_le_bytes());
    assert_eq!((wav.len(), &wav[44..]), (48, &[1, 0, 0xfe, 0xff][..]));
    assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 4);
}
