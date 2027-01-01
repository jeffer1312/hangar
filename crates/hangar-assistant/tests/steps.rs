//! As linhas de "O que ele conferiu" montadas das chamadas da rodada.
use std::collections::HashMap;

use hangar_api::assistant::{IntegrationLogo, RoundCall, RoundStep, RoundStepApp};
use hangar_api::assistant::{RoundStatus, RoundTrigger};
use hangar_assistant::{RoundOutcome, Store, reading_source, round_steps};
use serde_json::{Value, json};

/// Numa máquina em São Paulo, sem integração configurada com id fora do preset.
fn steps(calls: &[RoundCall], actions: &[RoundCall]) -> Vec<RoundStep> {
    round_steps(calls, actions, chrono_tz::America::Sao_Paulo, &HashMap::new())
}

fn call(tool: &str, arguments: Value) -> RoundCall {
    RoundCall { tool: tool.into(), arguments, failed: false, unread: false, file: None }
}

fn failed(tool: &str, arguments: Value) -> RoundCall {
    RoundCall { failed: true, ..call(tool, arguments) }
}

fn integration(id: &str, tool: &str, arguments: Value) -> RoundCall {
    call("integration_call", json!({"integration": id, "tool": tool, "arguments": arguments}))
}

fn line(app: RoundStepApp, title: &str, detail: Option<&str>) -> RoundStep {
    RoundStep { app, title: title.into(), detail: detail.map(str::to_owned), look_undo: None }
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
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Hangar, "Sessões abertas", Some("em todas as máquinas")),
        line(RoundStepApp::Hangar, "Máquinas", None),
        line(RoundStepApp::Hangar, "Tarefas agendadas", None),
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("depois de 15/12 · e as que você mandou")),
        line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", Some("principal, desde 15/12 · com remetentes excluídos")),
    ]);
}

/// As tools `assistant_*` não aparecem; a mudança de aparência, sim, com o Desfazer da última.
#[test]
fn the_look_the_round_changed_is_one_line_with_the_last_undo() {
    let change = |undo: &str| call("assistant_look", json!({"look_undo": undo}));
    let calls = [call("assistant_look", json!({"action": "get"})), call("assistant_look", json!({"action": "set", "accent": "#112233"}))];
    assert_eq!(steps(&calls, &[]), Vec::new(), "ler ou ser recusada não muda nada");
    let changed = RoundStep { look_undo: Some("2-b".into()), ..line(RoundStepApp::Hangar, "Mudou a aparência", None) };
    assert_eq!(steps(&calls, &[change("1-a"), change("2-b")]), vec![changed.clone()]);

    assert_eq!(serde_json::to_value(&changed).unwrap()["look_undo"], "2-b");
    let plain = serde_json::to_value(line(RoundStepApp::Hangar, "Máquinas", None)).unwrap();
    assert!(plain.get("look_undo").is_none(), "o app antigo não vê campo novo: {plain}");
    assert_eq!(serde_json::from_value::<RoundStep>(plain).unwrap().look_undo, None);
}

#[test]
fn only_what_the_owner_sent_and_the_calendar_period() {
    let calls = vec![
        integration("slack-app", "search_messages", json!({"query": "from:me after:2026-12-14"})),
        integration("google-calendar-app", "list_events",
            json!({"timeMin": "2026-12-16T00:00:00-03:00", "timeMax": "2026-12-17T23:59:00-03:00"})),
        // O começo do dia em São Paulo escrito em UTC continua no mesmo dia de lá.
        integration("google-calendar-app", "list_events", json!({"timeMin": "2026-12-16T03:00:00Z"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens que você mandou no Slack", Some("depois de 14/12")),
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
    assert_eq!(steps(&calls, &[]), vec![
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
    assert_eq!(steps(&calls, &actions), vec![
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
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Other, "List issues", Some("linear")),
        line(RoundStepApp::Other, "Consulta numa integração", None),
        line(RoundStepApp::Other, "Some new tool", None),
        line(RoundStepApp::Hangar, "Sessões abertas", None),
    ]);
}

#[test]
fn a_cut_agenda_call_is_only_a_proposal_when_its_action_shows_it() {
    let long = "x".repeat(2100);
    // Como o store corta: o começo do JSON compacto, na ordem em que o modelo mandou as chaves.
    let cut = |arguments: Value| call("scheduled_tasks", Value::String(arguments.to_string()[..2048].to_owned()));
    let calls = vec![
        cut(json!({"action": "list", "request_id": long})),
        cut(json!({"prompt": long, "action": "create"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Hangar, "Tarefas agendadas", None)]);
    let create = vec![cut(json!({"action": "create", "prompt": long}))];
    assert_eq!(steps(&create, &[]), vec![line(RoundStepApp::Hangar, "Propôs 1 ação", None)]);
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
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None)]);
}

#[test]
fn a_read_that_failed_stays_as_a_line_of_its_app() {
    let calls = vec![
        call("whatsapp_read", json!({"chat": "Sandy"})),
        call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})),
        failed("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/b.ogg"})),
        failed("whatsapp_search", json!({"query": "preço"})),
        failed("integration_call", json!({"integration": "slack-app", "tool": "search_messages", "arguments": {"query": "to:me after:2026-12-15"}})),
        failed("integration_call", json!({"integration": "google-gmail-app", "tool": "get_thread", "arguments": {}})),
        failed("session_read", json!({"alvo": "hangar-voz"})),
        failed("fleet_search", json!({"query": "x"})),
        // Não é leitura: segue fora.
        failed("machines", json!({})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        // Só o áudio que deu certo conta.
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("não conseguiu ler")),
        line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", Some("não conseguiu ler")),
        line(RoundStepApp::Hangar, "Sessões abertas", Some("não conseguiu ler")),
    ]);
}

#[test]
fn an_audio_the_transcription_did_not_hear_is_unread_and_a_refused_path_is_not() {
    let unheard = RoundCall { unread: true, ..failed("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})) };
    let calls = vec![call("whatsapp_read", json!({"chat": "Sandy"})), unheard];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
    ]);
    let refused = vec![call("whatsapp_read", json!({"chat": "Sandy"})), failed("assistant_media", json!({"path": "/etc/passwd"}))];
    assert_eq!(steps(&refused, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None)]);
}

#[test]
fn an_audio_heard_on_a_later_try_clears_the_unheard_line() {
    let unheard = || RoundCall { unread: true, ..failed("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})) };
    let photo = call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/c.jpg"}));
    let heard = call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"}));
    let retried = vec![call("whatsapp_read", json!({"chat": "Sandy"})), unheard(), photo.clone(), heard.clone()];
    assert_eq!(steps(&retried, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio · viu 1 foto"))]);
    // Só a foto depois, ou o áudio antes da falha, não ouvem o áudio que faltou.
    let not_retried = vec![call("whatsapp_read", json!({"chat": "Sandy"})), heard, unheard(), photo];
    assert_eq!(steps(&not_retried, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio · viu 1 foto")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
    ]);
}

#[test]
fn the_integration_app_comes_from_its_preset_id() {
    let calls = vec![
        integration("slack-app-2", "search_messages", json!({"query": "to:me"})),
        integration("google-gmail", "get_thread", json!({})),
        // Um id que só contém o nome do serviço não é o preset dele.
        integration("meu-slack", "search_messages", json!({"query": "to:me"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens no Slack para você", None),
        line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", Some("abriu 1 conversa")),
        line(RoundStepApp::Other, "Search messages", Some("meu-slack")),
    ]);
}

#[test]
fn the_store_keeps_only_the_calls_and_never_builds_steps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&path).unwrap();
    let start = chrono::DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z").unwrap().to_utc();
    let round = store.start_round_from(RoundTrigger::Schedule, None, None, start).unwrap();
    let done = store.finish_round_with(&round.id, RoundStatus::Done, None, vec![call("machines", json!({}))], RoundOutcome::default(), start).unwrap();
    // Quem serve a rodada monta as linhas com o fuso e as integrações de agora; a leitura em lote (visão geral) não paga.
    assert!(done.steps.is_empty());
    assert!(store.rounds_since(start).unwrap()[0].steps.is_empty());
    assert_eq!(steps(&done.calls, &done.actions), vec![line(RoundStepApp::Hangar, "Máquinas", None)]);
    let connection = rusqlite::Connection::open(&path).unwrap();
    let stored: Option<String> = connection
        .query_row("SELECT json_extract(body, '$.steps') FROM rounds WHERE id = ?1", [&round.id], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, None, "o banco guarda só as chamadas: a regra de hoje vale para a rodada antiga");
}

#[test]
fn calendar_days_are_the_machine_zone_days() {
    let calls = vec![
        // Perto da meia-noite, o dia em UTC e o de São Paulo diferem, para os dois lados.
        integration("google-calendar-app", "list_events", json!({"timeMin": "2026-12-16T01:30:00Z", "timeMax": "2026-12-18T02:00:00Z"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Calendar, "Agenda", Some("de 15/12 a 17/12"))]);
    let utc = round_steps(&calls, &[], chrono_tz::UTC, &HashMap::new());
    assert_eq!(utc, vec![line(RoundStepApp::Calendar, "Agenda", Some("de 16/12 a 18/12"))]);
    let day_only = vec![integration("google-calendar-app", "list_events", json!({"timeMin": "2026-12-16", "timeMax": "2026-12-16"}))];
    assert_eq!(steps(&day_only, &[]), vec![line(RoundStepApp::Calendar, "Agenda", Some("dia 16/12"))]);
}

#[test]
fn repeated_direct_actions_are_counted_not_dropped() {
    let actions = vec![
        call("scheduled_tasks", json!({"action": "create", "name": "a"})),
        call("send", json!({"alvo": "x", "texto": "1"})),
        call("scheduled_tasks", json!({"action": "create", "name": "b"})),
        call("send", json!({"alvo": "x", "texto": "2"})),
        call("send", json!({"alvo": "y", "texto": "3"})),
        call("new_session", json!({"nome": "revisar"})),
        call("new_session", json!({"nome": "revisar"})),
    ];
    assert_eq!(steps(&[], &actions), vec![
        line(RoundStepApp::Hangar, "Agendou 2 tarefas", None),
        line(RoundStepApp::Hangar, "Mandou 2 recados para x", None),
        line(RoundStepApp::Hangar, "Mandou recado para y", None),
        line(RoundStepApp::Hangar, "Abriu a sessão revisar (2 vezes)", None),
    ]);
}

#[test]
fn an_integration_id_off_the_preset_takes_the_logo_of_its_configured_preset() {
    let calls = vec![integration("trabalho", "search_messages", json!({"query": "to:me after:2026-12-15"}))];
    let logos = HashMap::from([("trabalho".to_owned(), Some(IntegrationLogo::Slack))]);
    assert_eq!(round_steps(&calls, &[], chrono_tz::America::Sao_Paulo, &logos), vec![
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("depois de 15/12")),
    ]);
    // Sem o mapa, o id que não é do preset fica como integração qualquer.
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Other, "Search messages", Some("trabalho"))]);
}

#[test]
fn another_audio_heard_does_not_clear_the_one_that_was_not() {
    let unheard = RoundCall { unread: true, ..failed("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/a.ogg"})) };
    let other = call("assistant_media", json!({"path": "/home/x/.hangar/whatsapp/media/b.ogg"}));
    let calls = vec![call("whatsapp_read", json!({"chat": "Sandy"})), unheard, other];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
    ]);
}

#[test]
fn a_read_that_failed_and_then_worked_is_not_unread() {
    let slack = |query: &str| json!({"integration": "slack-app", "tool": "search_messages", "arguments": {"query": query}});
    let calls = vec![
        failed("integration_call", slack("to:me after:2026-12-15")),
        call("integration_call", slack("to:me after:2026-12-15")),
        failed("whatsapp_read", json!({"chat": "Sandy"})),
        call("whatsapp_read", json!({"chat": "Sandy", "limit": 20})),
        failed("session_read", json!({"alvo": "hangar-voz"})),
        call("session_read", json!({"alvo": "hangar-voz"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("depois de 15/12")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None),
        line(RoundStepApp::Hangar, "Sessões abertas", Some("leu a conversa de hangar-voz")),
    ]);
    // Outra consulta, outra conversa ou a mesma que falhou de novo não leem o que faltou.
    let other = vec![
        failed("integration_call", slack("to:me after:2026-12-15")),
        call("integration_call", slack("from:me after:2026-12-15")),
        failed("whatsapp_read", json!({"chat": "Sandy"})),
        call("whatsapp_read", json!({"chat": "Beto"})),
        failed("whatsapp_read", json!({"chat": "Sandy"})),
    ];
    assert_eq!(steps(&other, &[]), vec![
        line(RoundStepApp::Slack, "Mensagens que você mandou no Slack", Some("depois de 15/12")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None),
        line(RoundStepApp::Slack, "Mensagens no Slack para você", Some("não conseguiu ler")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
    ]);
}

#[test]
fn a_read_of_another_window_does_not_clear_the_failed_one_and_another_page_size_does() {
    let linear = |arguments: Value| json!({"integration": "linear", "tool": "list_issues", "arguments": arguments});
    let other_window = vec![
        failed("whatsapp_read", json!({"chat": "Sandy", "since": "2026-12-16"})),
        call("whatsapp_read", json!({"chat": "Sandy", "since": "2026-12-17"})),
        failed("whatsapp_read", json!({"chat": "Beto", "before_id": "m1"})),
        call("whatsapp_read", json!({"chat": "Beto", "before_id": "m9"})),
        failed("integration_call", linear(json!({"updatedAfter": "2026-12-16"}))),
        call("integration_call", linear(json!({"updatedAfter": "2026-12-17"}))),
    ];
    assert_eq!(steps(&other_window, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None),
        line(RoundStepApp::Other, "List issues", Some("linear")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
        line(RoundStepApp::Other, "List issues", Some("não conseguiu ler")),
    ]);
    let other_size = vec![
        failed("whatsapp_read", json!({"chat": "Sandy", "since": "2026-12-16", "limit": 50})),
        call("whatsapp_read", json!({"chat": "Sandy", "since": "2026-12-16", "limit": 20})),
        failed("integration_call", linear(json!({"updatedAfter": "2026-12-16", "limit": 50}))),
        call("integration_call", linear(json!({"updatedAfter": "2026-12-16", "limit": 20}))),
    ];
    assert_eq!(steps(&other_size, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", None),
        line(RoundStepApp::Other, "List issues", Some("linear")),
    ]);
}

#[test]
fn a_media_file_reached_by_another_path_is_the_same_file() {
    let real = "/home/x/.hangar/whatsapp/media/a.ogg";
    let media = |path: &str| RoundCall { file: Some(real.into()), ..call("assistant_media", json!({"path": path})) };
    let unheard = RoundCall { unread: true, failed: true, ..media("a.ogg") };
    let calls = vec![call("whatsapp_read", json!({"chat": "Sandy"})), unheard, media("./a.ogg"), media(real)];
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio"))]);
    // Na rodada gravada sem o arquivo resolvido, o caminho pedido é o que se compara.
    let old = vec![RoundCall { unread: true, ..failed("assistant_media", json!({"path": "a.ogg"})) }, call("assistant_media", json!({"path": "./a.ogg"}))];
    assert_eq!(steps(&old, &[]), vec![
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 1 áudio")),
        line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("não conseguiu ler")),
    ]);
}

#[test]
fn a_remote_read_that_failed_is_unread() {
    let calls = vec![
        call("remote_list", json!({"machine": "lab", "path": "~/a"})),
        failed("remote_read", json!({"machine": "lab", "path": "~/a/x.md"})),
        failed("remote_status", json!({"machine": "notebook"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Hangar, "Arquivos de outra máquina", Some("lab")),
        line(RoundStepApp::Hangar, "Arquivos de outra máquina", Some("não conseguiu ler")),
    ]);
}

#[test]
fn the_same_file_opened_twice_counts_once() {
    let media = |name: &str| call("assistant_media", json!({"path": format!("/home/x/.hangar/whatsapp/media/{name}")}));
    let calls = vec![media("a.ogg"), media("a.ogg"), media("b.ogg"), media("c.jpg"), media("c.jpg")];
    assert_eq!(steps(&calls, &[]), vec![line(RoundStepApp::Whatsapp, "Conversas do WhatsApp", Some("ouviu 2 áudios · viu 1 foto"))]);
}

#[test]
fn a_configured_id_that_looks_like_another_service_keeps_its_own_preset() {
    let calls = vec![integration("slack-export", "search_messages", json!({"query": "to:me"}))];
    // `slack-export` de um preset sem logo: o nome não faz dele o Slack.
    let logos = HashMap::from([("slack-export".to_owned(), None)]);
    assert_eq!(round_steps(&calls, &[], chrono_tz::America::Sao_Paulo, &logos), vec![
        line(RoundStepApp::Other, "Search messages", Some("slack-export")),
    ]);
    let gmail = HashMap::from([("slack-export".to_owned(), Some(IntegrationLogo::Gmail))]);
    assert_eq!(round_steps(&calls, &[], chrono_tz::America::Sao_Paulo, &gmail), vec![line(RoundStepApp::Gmail, "Caixa de entrada do Gmail", None)]);
}

#[test]
fn an_owner_ordered_send_is_a_done_line_not_a_proposal() {
    let calls = vec![call("assistant_propose_action", json!({"integration": "slack-app", "tool": "send_message", "arguments": {}}))];
    let actions = vec![call("integration_send", json!({"app": "Slack", "integration": "slack-app", "tool": "send_message", "arguments": {}}))];
    let titles: Vec<String> = steps(&calls, &actions).into_iter().map(|s| s.title).collect();
    assert!(titles.contains(&"Fez em Slack: send message".to_owned()), "{titles:?}");
    assert!(!titles.iter().any(|t| t.starts_with("Propôs")), "{titles:?}");
}

#[test]
fn the_running_round_names_what_it_reads_now() {
    let names = HashMap::from([("trabalho".to_owned(), "Slack da empresa".to_owned())]);
    let source = |c: RoundCall| reading_source(&c, &names);
    assert_eq!(source(integration("trabalho", "search_messages", json!({}))).as_deref(), Some("Slack da empresa"));
    assert_eq!(source(integration("sem-cadastro", "list", json!({}))).as_deref(), Some("sem-cadastro"));
    assert_eq!(source(call("assistant_media", json!({"path": "a.ogg"}))).as_deref(), Some("WhatsApp"));
    assert_eq!(source(call("session_read", json!({"alvo": "x"}))).as_deref(), Some("suas sessões"));
    assert_eq!(source(call("scheduled_tasks", json!({"action": "list"}))).as_deref(), Some("suas tarefas agendadas"));
    for quiet in [call("integrations_list", json!({})), call("assistant_remember", json!({})), call("scheduled_tasks", json!({"action": "create"}))] {
        assert_eq!(source(quiet), None);
    }
}

#[test]
fn the_memory_and_a_web_page_read_like_the_owner_would_say_it() {
    let calls = vec![
        call("assistant_memory_search", json!({"query": "emojis"})),
        call("assistant_memory_read", json!({"id": "pessoal:decisions/sem-emojis"})),
        call("assistant_web_read", json!({"url": "https://www.x.com/claudedevs/status/1?s=46"})),
        failed("assistant_web_read", json!({"url": "https://exemplo.com.br/pagina"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Hangar, "Memória do Hangar", None),
        line(RoundStepApp::Other, "Página x.com", None),
        line(RoundStepApp::Other, "Página exemplo.com.br", Some("não conseguiu ler")),
    ]);
    let names = HashMap::new();
    assert_eq!(reading_source(&calls[0], &names).as_deref(), Some("sua memória"));
    assert_eq!(reading_source(&calls[2], &names).as_deref(), Some("x.com"));
}

#[test]
fn a_slack_attachment_is_a_slack_read_not_whatsapp() {
    let photo = call("assistant_media", json!({"integration": "slack-app", "file_id": "F1"}));
    let lost = RoundCall { unread: true, ..failed("assistant_media", json!({"integration": "slack-app", "file_id": "F2"})) };
    assert_eq!(steps(&[photo.clone(), lost], &[]), vec![
        line(RoundStepApp::Slack, "Anexos no Slack", None),
        line(RoundStepApp::Slack, "Anexos no Slack", Some("não conseguiu ler")),
    ]);
    let names = HashMap::from([("slack-app".to_owned(), "Slack".to_owned())]);
    assert_eq!(reading_source(&photo, &names).as_deref(), Some("Slack"));
    let other = call("assistant_media", json!({"integration": "notion", "file_id": "F1"}));
    assert_eq!(steps(&[other], &[]), vec![line(RoundStepApp::Other, "Anexos em Notion", None)], "fora do Slack, o nome da integração");
}

#[test]
fn journal_read_key_keeps_distinct_ids_and_queries_separate() {
    let calls = vec![
        failed("assistant_journal_read", json!({"id": "j-a"})),
        call("assistant_journal_read", json!({"id": "j-b"})),
    ];
    assert_eq!(steps(&calls, &[]), vec![
        line(RoundStepApp::Hangar, "Diário do Assistente", None),
        line(RoundStepApp::Hangar, "Diário do Assistente", Some("não conseguiu ler")),
    ], "ler j-b não apaga a falha ao ler j-a");

    let retried = vec![
        failed("assistant_journal_read", json!({"id": "j-a"})),
        call("assistant_journal_read", json!({"id": "j-a"})),
    ];
    assert_eq!(steps(&retried, &[]), vec![line(RoundStepApp::Hangar, "Diário do Assistente", None)], "repetir j-a limpa a falha");

    let names = HashMap::new();
    assert_eq!(reading_source(&calls[1], &names).as_deref(), Some("seu diário"));
}
