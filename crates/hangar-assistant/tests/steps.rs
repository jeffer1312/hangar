//! As linhas de "O que ele conferiu" montadas das chamadas da rodada.
use hangar_api::assistant::{RoundCall, RoundStep, RoundStepApp};
use hangar_api::assistant::{RoundStatus, RoundTrigger};
use hangar_assistant::{Store, round_steps};
use serde_json::{Value, json};

fn call(tool: &str, arguments: Value) -> RoundCall {
    RoundCall { tool: tool.into(), arguments, failed: false }
}

fn failed(tool: &str, arguments: Value) -> RoundCall {
    RoundCall { failed: true, ..call(tool, arguments) }
}

fn integration(id: &str, tool: &str, arguments: Value) -> RoundCall {
    call("integration_call", json!({"integration": id, "tool": tool, "arguments": arguments}))
}

fn line(app: RoundStepApp, title: &str, detail: Option<&str>) -> RoundStep {
    RoundStep { app, title: title.into(), detail: detail.map(str::to_owned) }
}

#[test]
fn a_quiet_round_reads_like_the_owner_would_say_it() {
    let calls = vec![
        call("integrations_list", json!({})),
        call("sessions", json!({"all_machines": true})),
        call("machines", json!({})),
        call("scheduled_tasks", json!({"action": "list"})),
        integration("slack-app", "search_messages", json!({"query": "to:me after:2026-12-15"})),
        integration("slack-app", "search_messages", json!({"query": "from:me after:2026-12-15"})),
        integration("google-gmail-app", "search_threads",
            json!({"query": "in:inbox category:primary after:2026/12/15 -from:notifications@github.com"})),
        call("hangar_help", json!({"topic": "app"})),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![
        line(RoundStepApp::Hangar, "Sessões abertas", Some("em todas as máquinas")),
        line(RoundStepApp::Hangar, "Máquinas", None),
        line(RoundStepApp::Hangar, "Tarefas agendadas", None),
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("desde 15/12 · e as que você mandou")),
        line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", Some("principal, desde 15/12 · sem avisos automáticos")),
    ]);
}

#[test]
fn only_what_the_owner_sent_and_the_calendar_period() {
    let calls = vec![
        integration("slack-app", "search_messages", json!({"query": "from:me after:2026-12-14"})),
        integration("google-calendar-app", "list_events",
            json!({"timeMin": "2026-12-16T00:00:00-03:00", "timeMax": "2026-12-17T23:59:00-03:00"})),
        integration("google-calendar-app", "list_events", json!({"timeMin": "2026-12-16T00:00:00Z"})),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens que você mandou no Slack", Some("desde 14/12")),
        line(RoundStepApp::Calendar, "Agenda", Some("de 16/12 a 17/12")),
    ]);
}

#[test]
fn whatsapp_counts_what_it_heard_and_saw() {
    let calls = vec![
        call("whatsapp_chats", json!({})),
        call("whatsapp_read", json!({"chat": "Sandy"})),
        call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})),
        call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/b.OPUS"})),
        call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/c.jpg"})),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 2 áudios · viu 1 foto")),
    ]);
}

#[test]
fn writes_become_results_and_direct_actions_say_what_happened() {
    let calls = vec![
        call("session_read", json!({"alvo": "hangar-voz"})),
        call("session_read", json!({"alvo": "hangar-voz"})),
        call("assistant_pending_track", json!({"key": "a"})),
        call("assistant_pending_track", json!({"key": "b"})),
        call("assistant_suggest_task", json!({"title": "t"})),
        call("assistant_post", json!({"text": "oi"})),
        call("new_session", json!({"nome": "revisar"})),
        // Esta não agiu: virou cartão.
        call("send", json!({"alvo": "x", "texto": "y"})),
    ];
    let actions = vec![call("new_session", json!({"nome": "revisar"}))];
    assert_eq!(round_steps(&calls, &actions), vec![
        line(RoundStepApp::Hangar, "Sessões abertas", Some("leu a conversa de hangar-voz")),
        line(RoundStepApp::Hangar, "Abriu a sessão revisar", None),
        line(RoundStepApp::Hangar, "Anotou 2 pendências", None),
        line(RoundStepApp::Hangar, "Sugeriu 1 tarefa", None),
        line(RoundStepApp::Hangar, "Propôs 1 ação", None),
    ]);
}

#[test]
fn unknown_tools_get_a_human_name_and_cut_arguments_do_not_break() {
    let calls = vec![
        integration("linear", "list_issues", json!({})),
        integration("linear", "list_issues", json!({})),
        call("integration_call", Value::String("{\"integration\":\"slack-app\",\"tool\":\"search_mess".into())),
        call("some_new_tool", Value::String("cortado".into())),
        call("sessions", Value::String("cortado".into())),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![
        line(RoundStepApp::Other, "List issues", Some("linear")),
        line(RoundStepApp::Other, "Consulta numa integração", None),
        line(RoundStepApp::Other, "Some new tool", None),
        line(RoundStepApp::Hangar, "Sessões abertas", None),
    ]);
}

#[test]
fn the_step_json_is_the_contract_the_apps_read() {
    let step = line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None);
    assert_eq!(serde_json::to_value(&step).unwrap(), json!({"app": "whatsapp", "title": "Conversas do WhatsApp", "detail": null}));
    let old: hangar_api::assistant::Round = serde_json::from_value(json!({"id": "r", "trigger": "schedule", "started_at": "2026-12-16T00:00:00Z",
        "status": "done"})).unwrap();
    assert!(old.steps.is_empty(), "rodada antiga sem o campo lê como vazia");
}

#[test]
fn a_call_that_failed_is_not_told_as_done() {
    let calls = vec![
        call("whatsapp_read", json!({"chat": "Sandy"})),
        // Transcrição não configurada: não ouviu.
        failed("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})),
        failed("send", json!({"alvo": "x", "texto": "y"})),
        failed("assistant_propose_action", json!({"integration": "slack-app"})),
        failed("machines", json!({})),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None)]);
}

#[test]
fn the_integration_app_comes_from_its_preset_id() {
    let calls = vec![
        integration("slack-app-2", "search_messages", json!({"query": "to:me"})),
        integration("google-gmail", "get_thread", json!({})),
        // Um id que só contém o nome do serviço não é o preset dele.
        integration("meu-slack", "search_messages", json!({"query": "to:me"})),
    ];
    assert_eq!(round_steps(&calls, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens no Slack para você", None),
        line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", Some("abriu 1 conversa")),
        line(RoundStepApp::Other, "Search messages", Some("meu-slack")),
    ]);
}

#[test]
fn steps_are_built_when_the_round_is_read_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&path).unwrap();
    let start = chrono::DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z").unwrap().to_utc();
    let round = store.start_round(RoundTrigger::Schedule, None, start).unwrap();
    let done = store.finish_round(&round.id, RoundStatus::Done, None, vec![call("machines", json!({}))], start).unwrap();
    let machines = vec![line(RoundStepApp::Hangar, "Máquinas", None)];
    assert_eq!(done.steps, machines);
    assert_eq!(store.round(&round.id).unwrap().steps, machines);
    assert_eq!(store.last_round().unwrap().unwrap().steps, machines);
    assert_eq!(store.rounds_since(start).unwrap()[0].steps, machines);
    let connection = rusqlite::Connection::open(&path).unwrap();
    let stored: Option<String> = connection
        .query_row("SELECT json_extract(body, '$.steps') FROM rounds WHERE id = ?1", [&round.id], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, None, "o banco guarda só as chamadas: a regra de hoje vale para a rodada antiga");
}
