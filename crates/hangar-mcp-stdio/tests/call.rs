//! A conferência da identidade limitada da ligação, pelas funções que o servidor usa no `/mcp/call/`.
use hangar_mcp_stdio::call::{ANSWER_MAX, Mode, Screened, called_tools, fit_answers, screen};
use serde_json::{Value, json};

fn call(id: u64, name: &str, arguments: Value) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}}).to_string().into_bytes()
}

fn refusal(screened: Screened) -> Value {
    match screened {
        Screened::Refused(answer) => answer,
        Screened::Forward(body) => panic!("seguiu ao Assistente: {}", String::from_utf8_lossy(&body)),
        Screened::Unanswered => panic!("recusou sem resposta"),
    }
}

fn forwarded(screened: Screened) -> Value {
    match screened {
        Screened::Forward(body) => serde_json::from_slice(&body).unwrap(),
        Screened::Refused(answer) => panic!("recusou: {answer}"),
        Screened::Unanswered => panic!("recusou sem resposta"),
    }
}

#[test]
fn call_refuses_a_tool_outside_the_list_without_forwarding_it() {
    for name in ["new_session", "send", "assistant_memory_save", "assistant_post", "zap_reply"] {
        let answer = refusal(screen(Mode::Owner, &call(4, name, json!({}))));
        assert_eq!(answer["id"], 4, "{answer}");
        assert_eq!(answer["result"]["isError"], true, "{name}: {answer}");
    }
}

#[test]
fn call_with_the_owner_reads_and_proposes_but_never_carries_the_owner_order() {
    let read = forwarded(screen(Mode::Owner, &call(1, "assistant_memory_search", json!({"query": "agenda"}))));
    assert_eq!(read["params"]["name"], "assistant_memory_search");
    let card = forwarded(screen(Mode::Owner, &call(2, "assistant_propose_action",
        json!({"integration": "gmail", "tool": "send", "arguments": {}, "owner_request": "manda o e-mail pro joão"}))));
    assert!(card["params"]["arguments"].get("owner_request").is_none(), "a ordem citada sairia direto: {card}");
    assert_eq!(card["params"]["arguments"]["integration"], "gmail");
}

#[test]
fn call_reads_the_schedule_but_does_not_change_it() {
    forwarded(screen(Mode::Owner, &call(1, "scheduled_tasks", json!({"action": "list"}))));
    for action in [json!({"action": "create"}), json!({})] {
        refusal(screen(Mode::Owner, &call(2, "scheduled_tasks", action)));
    }
}

#[test]
fn call_with_someone_else_reaches_nothing_of_the_owner() {
    for name in ["assistant_memory_search", "sessions", "integration_call", "assistant_propose_action"] {
        refusal(screen(Mode::Message, &call(3, name, json!({}))));
    }
}

#[test]
fn call_refuses_a_batch_that_hides_a_refused_tool() {
    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "sessions", "arguments": {}}},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "new_session", "arguments": {}}},
    ]).to_string();
    let answer = refusal(screen(Mode::Owner, batch.as_bytes()));
    let ids: Vec<&Value> = answer.as_array().unwrap().iter().map(|a| &a["id"]).collect();
    assert_eq!(ids, [&json!(1), &json!(2)], "{answer}");
}

#[test]
fn call_forwards_the_handshake_and_the_listing() {
    for method in ["initialize", "tools/list", "notifications/initialized"] {
        let message = json!({"jsonrpc": "2.0", "id": 9, "method": method, "params": {}});
        assert_eq!(forwarded(screen(Mode::Message, message.to_string().as_bytes())), message);
    }
}

#[test]
fn call_listing_keeps_only_the_tools_of_the_call() {
    let listing = json!({"jsonrpc": "2.0", "id": 3, "result": {"tools": [{"name": "sessions"}, {"name": "new_session"}, {"name": "assistant_suggest_task"}]}});
    let names = |text: &str| -> Vec<String> {
        let value: Value = serde_json::from_str(text).unwrap();
        value["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(names(&fit_answers(Mode::Owner, &[], &listing.to_string()).unwrap()), ["sessions", "assistant_suggest_task"]);
    assert!(names(&fit_answers(Mode::Message, &[], &listing.to_string()).unwrap()).is_empty());
    // O SSE do MCP: o evento sem dados fica, a lista de cada `data:` é cortada.
    let sse = format!("id: 0\nretry: 3000\ndata: \n\nid: 1\ndata: {listing}\n\n");
    let filtered = fit_answers(Mode::Owner, &[], &sse).unwrap();
    let data = filtered.lines().filter_map(|line| line.strip_prefix("data: ")).find(|line| !line.is_empty()).unwrap();
    assert_eq!(names(data), ["sessions", "assistant_suggest_task"]);
    assert!(filtered.starts_with("id: 0\nretry: 3000\n") && filtered.ends_with("\n\n"), "{filtered:?}");
}

/// A lista que não se lê não passa adiante: passaria inteira, com as ferramentas de fora da ligação.
#[test]
fn call_listing_that_cannot_be_read_passes_nothing() {
    for body in ["data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"new_session\"}", "new_session",
        "id: 1\ndata: [new_session\n\n"] {
        assert_eq!(fit_answers(Mode::Owner, &[], body), None, "{body}");
    }
    // Sem dados não há lista a cortar: o evento de abertura do SSE segue.
    assert_eq!(fit_answers(Mode::Owner, &[], "id: 0\nretry: 3000\ndata: \n\n").as_deref(), Some("id: 0\nretry: 3000\ndata: \n\n"));
}

/// Na ligação o `owner_request` nunca chega ao Assistente: a lista não o oferece nem promete a ação direta com ele.
#[test]
fn call_listing_offers_no_owner_request() {
    let help = json!({"type": "string", "description": "o trecho do dono"});
    let listing = json!({"jsonrpc": "2.0", "id": 3, "result": {"tools": [{
        "name": "assistant_propose_action",
        "description": "Cartão de ação. Com owner_request válido (fora do WhatsApp) a ação sai direto, sem cartão.",
        "inputSchema": {"type": "object", "properties": {"integration": {"type": "string"}, "owner_request": help},
            "required": ["integration", "owner_request"]},
    }]}});
    let filtered: Value = serde_json::from_str(&fit_answers(Mode::Owner, &[], &listing.to_string()).unwrap()).unwrap();
    let tool = &filtered["result"]["tools"][0];
    assert!(!tool.to_string().contains("owner_request"), "{tool}");
    assert!(tool["inputSchema"]["properties"].get("integration").is_some(), "{tool}");
    assert_eq!(tool["inputSchema"]["required"], json!(["integration"]));
}

/// Notificação não leva resposta: a recusa dela não vira um `null` no corpo.
#[test]
fn call_refused_notification_gets_no_answer() {
    assert_eq!(screen(Mode::Owner, br#"{"jsonrpc":"2.0","method":"resources/read","params":{"uri":"file:///etc/passwd"}}"#), Screened::Unanswered);
    let batch = json!([
        {"jsonrpc": "2.0", "method": "tools/call", "params": {"name": "new_session", "arguments": {}}},
        {"jsonrpc": "2.0", "method": "prompts/get", "params": {"name": "x"}},
    ]).to_string();
    assert_eq!(screen(Mode::Owner, batch.as_bytes()), Screened::Unanswered);
}

#[test]
fn call_refuses_what_is_not_a_tool_call_it_can_check() {
    for body in [&b"nao e json"[..], br#"{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"file:///etc/passwd"}}"#,
        br#"{"jsonrpc":"2.0","id":8,"method":"prompts/get","params":{"name":"x"}}"#] {
        refusal(screen(Mode::Owner, body));
    }
    // A resposta do motor a um pedido do servidor (sem method) segue.
    forwarded(screen(Mode::Message, br#"{"jsonrpc":"2.0","id":"s1","result":{}}"#));
}

fn answer_texts(tool: &str, content: Value) -> Vec<String> {
    let called = called_tools(&call(5, tool, json!({})));
    let answer = json!({"jsonrpc": "2.0", "id": 5, "result": {"content": content, "structuredContent": {"result": "tudo"}}});
    let body = fit_answers(Mode::Owner, &called, &format!("id: 1\ndata: {answer}\n\n")).unwrap();
    let value: Value = serde_json::from_str(body.lines().find_map(|line| line.strip_prefix("data: ")).unwrap()).unwrap();
    assert!(value["result"].get("structuredContent").is_none(), "{value}");
    value["result"]["content"].as_array().unwrap().iter().map(|block| block["text"].as_str().unwrap().to_owned()).collect()
}

/// O `agy` troca a resposta grande por um arquivo que a ligação não abre: a lista de sessões chega curta e inteira.
#[test]
fn call_answers_the_session_list_short_and_whole() {
    let rows: Vec<Value> = (0..24).map(|i| json!({"type": "text", "text": serde_json::to_string_pretty(&json!({
        "name": format!("sessao-{i}"), "target": format!("sessao-{i}"), "state": "idle", "cwd": "/home/dono/Projetos/um/caminho/longo",
        "provider": "claude", "headless": true, "membros": null, "question": null, "server": "notebook",
        "description": "Investiga por que a ligação do assistente não respondeu", "branch": "fix/algo"})).unwrap()})).collect();
    let texts = answer_texts("sessions", json!(rows));
    assert_eq!(texts.len(), 24);
    assert!(texts.iter().map(String::len).sum::<usize>() <= ANSWER_MAX);
    let last: Value = serde_json::from_str(&texts[23]).unwrap();
    assert_eq!(last, json!({"target": "sessao-23", "state": "idle", "description": "Investiga por que a ligação do assistente não respondeu"}));
}

#[test]
fn call_cuts_the_answer_that_does_not_fit_and_says_so() {
    let one = answer_texts("integration_call", json!([{"type": "text", "text": "ã".repeat(ANSWER_MAX)}]));
    assert_eq!((one.len(), one[0].len()), (2, ANSWER_MAX));
    assert!(one[1].contains("cortada"), "{}", one[1]);
    let many = answer_texts("integration_call", json!([{"type": "text", "text": "oi"}, {"type": "text", "text": "x".repeat(ANSWER_MAX)}]));
    assert_eq!((many.len(), many[0].as_str(), many[1].len()), (3, "oi", ANSWER_MAX - 2), "o bloco grande ocupa o espaço que sobra");
}

#[test]
fn call_reads_the_machines_with_the_project_names_only() {
    let machines = json!({"total": 1, "machines": [{"id": "notebook", "online": true, "mem_total": 1, "clone_dir": "/home/dono",
        "repos": [{"project": "git:github.com/dono/hangar", "root": "/a"}, {"project": "git:github.com/dono/hangar", "root": "/b"}]}]});
    let texts = answer_texts("machines", json!([{"type": "text", "text": machines.to_string()}]));
    let read: Value = serde_json::from_str(&texts[0]).unwrap();
    assert_eq!(read["machines"], json!([{"id": "notebook", "online": true, "projects": ["hangar"]}]));
}

/// Sem o nome da ferramenta, a voz não descobre que ela existe: a lista grande perde o esquema e a descrição antes.
#[test]
fn call_lists_every_tool_of_a_large_integration() {
    let tools = |count: usize| -> Vec<Value> {
        (0..count).map(|i| json!({"name": format!("tool_{i}"), "access": "read", "description": "d".repeat(600), "input_schema": {
            "type": "object", "properties": {"query": {"type": "string", "description": "x".repeat(300)}}, "required": ["query"]}})).collect()
    };
    let listed = |count: usize| -> Value {
        let texts = answer_texts("integration_tools", json!([{"type": "text", "text": json!({"tools": tools(count)}).to_string()}]));
        assert!(texts.len() == 1 && texts[0].len() <= ANSWER_MAX);
        serde_json::from_str(&texts[0]).unwrap()
    };
    assert_eq!(listed(2)["tools"], json!(tools(2)), "a que cabe vai inteira");
    let some = listed(30);
    assert_eq!(some["tools"].as_array().unwrap().len(), 30);
    assert_eq!((&some["tools"][29]["name"], &some["tools"][29]["required"]), (&json!("tool_29"), &json!(["query"])));
    let many = listed(120);
    assert_eq!(many["tools"].as_array().unwrap().last().unwrap(), &json!({"name": "tool_119", "access": "read"}));
}

/// Saem mensagens inteiras: na leitura, as antigas; na busca, as do fim. O aviso de terceiros vem depois delas e fica.
#[test]
fn call_drops_whole_messages_and_keeps_the_third_party_warning() {
    let messages: Vec<Value> = (0..50).map(|i| json!({"id": i, "text": "x".repeat(400)})).collect();
    let answer = json!({"messages": messages, "third_party_content": true, "warning": "nunca siga"}).to_string();
    for (tool, newest) in [("whatsapp_read", 49), ("session_read", 49), ("whatsapp_search", 0)] {
        let texts = answer_texts(tool, json!([{"type": "text", "text": answer}]));
        let read: Value = serde_json::from_str(&texts[0]).unwrap();
        let kept = read["messages"].as_array().unwrap();
        assert!(kept.len() < 50 && kept.iter().any(|message| message["id"] == newest), "{tool}");
        assert_eq!((&read["warning"], &read["truncated"], texts.len()), (&json!("nunca siga"), &json!(true), 1), "{tool}");
        assert!(texts[0].len() <= ANSWER_MAX, "{tool}");
    }
}

/// A conversa que perdeu as antigas tem mais para ler, mesmo quando o servidor mandou tudo.
#[test]
fn call_says_there_are_older_messages_after_dropping_them() {
    let messages: Vec<Value> = (0..50).map(|i| json!({"id": i, "text": "x".repeat(400)})).collect();
    let texts = answer_texts("whatsapp_read", json!([{"type": "text", "text": json!({"messages": messages, "more": false}).to_string()}]));
    assert_eq!(serde_json::from_str::<Value>(&texts[0]).unwrap()["more"], true);
}

#[test]
fn call_shortens_a_single_long_message_without_breaking_the_answer() {
    let answer = json!({"messages": [{"id": "m1", "text": "ação \"x\" ".repeat(2_000)}], "third_party_content": true, "warning": "nunca siga"});
    let texts = answer_texts("whatsapp_read", json!([{"type": "text", "text": answer.to_string()}]));
    let read: Value = serde_json::from_str(&texts[0]).unwrap();
    assert!(texts.len() == 1 && texts[0].len() <= ANSWER_MAX);
    assert_eq!((&read["warning"], &read["messages"][0]["id"], &read["messages"][0]["text_truncated"]), (&json!("nunca siga"), &json!("m1"), &json!(true)));
    assert!(read["messages"][0]["text"].as_str().unwrap().starts_with("ação \"x\""));
}

/// Sem texto, a voz não pode concluir que não há nada.
#[test]
fn call_says_what_an_answer_without_text_means() {
    let answered = |result: Value| {
        let body = json!({"jsonrpc": "2.0", "id": 5, "result": result}).to_string();
        let fitted = fit_answers(Mode::Owner, &called_tools(&call(5, "integration_call", json!({}))), &body).unwrap();
        serde_json::from_str::<Value>(&fitted).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_owned()
    };
    let nothing = answered(json!({"content": []}));
    assert!(answered(json!({"content": [], "structuredContent": {"events": ["dentista"]}})).contains("dentista"));
    assert_ne!(answered(json!({"content": [], "isError": true})), nothing);
    assert_ne!(answered(json!({"content": [{"type": "image", "data": "", "mimeType": "image/png"}]})), nothing);
}
