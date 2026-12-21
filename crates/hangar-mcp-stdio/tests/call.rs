//! A conferência da identidade limitada da ligação, pelas funções que o servidor usa no `/mcp/call/`.
use hangar_mcp_stdio::call::{Mode, Screened, screen};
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
    use hangar_mcp_stdio::call::{filter_listing, lists_tools};
    assert!(lists_tools(br#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#));
    assert!(!lists_tools(br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"tools/list"}}"#));
    let listing = json!({"jsonrpc": "2.0", "id": 3, "result": {"tools": [{"name": "sessions"}, {"name": "new_session"}, {"name": "assistant_suggest_task"}]}});
    let names = |text: &str| -> Vec<String> {
        let value: Value = serde_json::from_str(text).unwrap();
        value["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(names(&filter_listing(Mode::Owner, &listing.to_string()).unwrap()), ["sessions", "assistant_suggest_task"]);
    assert!(names(&filter_listing(Mode::Message, &listing.to_string()).unwrap()).is_empty());
    // O SSE do MCP: o evento sem dados fica, a lista de cada `data:` é cortada.
    let sse = format!("id: 0\nretry: 3000\ndata: \n\nid: 1\ndata: {listing}\n\n");
    let filtered = filter_listing(Mode::Owner, &sse).unwrap();
    let data = filtered.lines().filter_map(|line| line.strip_prefix("data: ")).find(|line| !line.is_empty()).unwrap();
    assert_eq!(names(data), ["sessions", "assistant_suggest_task"]);
    assert!(filtered.starts_with("id: 0\nretry: 3000\n") && filtered.ends_with("\n\n"), "{filtered:?}");
}

/// A lista que não se lê não passa adiante: passaria inteira, com as ferramentas de fora da ligação.
#[test]
fn call_listing_that_cannot_be_read_passes_nothing() {
    use hangar_mcp_stdio::call::filter_listing;
    for body in ["data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"new_session\"}", "new_session",
        "id: 1\ndata: [new_session\n\n"] {
        assert_eq!(filter_listing(Mode::Owner, body), None, "{body}");
    }
    // Sem dados não há lista a cortar: o evento de abertura do SSE segue.
    assert_eq!(filter_listing(Mode::Owner, "id: 0\nretry: 3000\ndata: \n\n").as_deref(), Some("id: 0\nretry: 3000\ndata: \n\n"));
}

/// Na ligação o `owner_request` nunca chega ao Assistente: a lista não o oferece nem promete a ação direta com ele.
#[test]
fn call_listing_offers_no_owner_request() {
    use hangar_mcp_stdio::call::filter_listing;
    let help = json!({"type": "string", "description": "o trecho do dono"});
    let listing = json!({"jsonrpc": "2.0", "id": 3, "result": {"tools": [{
        "name": "assistant_propose_action",
        "description": "Cartão de ação. Com owner_request válido (fora do WhatsApp) a ação sai direto, sem cartão.",
        "inputSchema": {"type": "object", "properties": {"integration": {"type": "string"}, "owner_request": help},
            "required": ["integration", "owner_request"]},
    }]}});
    let filtered: Value = serde_json::from_str(&filter_listing(Mode::Owner, &listing.to_string()).unwrap()).unwrap();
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
