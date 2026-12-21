use chrono::{DateTime, Utc};
use hangar_api::assistant::{AgentMessage, CardBody, CardState, MessageKind, RoundCall, Settings};
use hangar_assistant::{Store, proposal_preview, round_steps};
use hangar_assistant::zap::{
    Decision, ReplyRoute, approval_code, approval_index, approval_prompt, approval_reply, from_third_party, notify_key, reads_owner_data, reply_key,
    reply_preview, reply_route, ZAP_NOTIFY, ZAP_REPLY,
};

fn message(owner: bool, group: bool) -> AgentMessage {
    AgentMessage { seq: 18, id: "H1".into(), contact: "5511999990012@s.whatsapp.net".into(), text: "oi".into(), owner, group, kind: None, watch: None }
}

/// D1 e D6: ao dono na conversa direta a resposta sai sempre; a quem não é o dono, e a qualquer um no grupo, sai direto
/// só enquanto a rodada não leu dado do dono.
#[test]
fn zap_reply_route_goes_to_a_card_only_for_others_after_owner_data() {
    let cases = [
        ("dono na conversa direta", message(true, false), false, ReplyRoute::Direct),
        ("dono na conversa direta depois de ler dado dele", message(true, false), true, ReplyRoute::Direct),
        ("autorizado sem leitura de dado do dono", message(false, false), false, ReplyRoute::Direct),
        ("autorizado depois de ler dado do dono", message(false, false), true, ReplyRoute::Card),
        ("dono num grupo sem leitura", message(true, true), false, ReplyRoute::Direct),
        ("dono num grupo depois de ler dado dele", message(true, true), true, ReplyRoute::Card),
        ("autorizado num grupo depois de ler", message(false, true), true, ReplyRoute::Card),
    ];
    for (case, message, read, route) in cases {
        assert_eq!(reply_route(&message, read), route, "{case}");
    }
}

/// O que traz dado do dono (e-mail e agenda pelas integrações, Memória, diário, sessões, máquinas, tarefas, o WhatsApp
/// pessoal) marca a rodada; o que só escreve ou prepara não. Ferramenta que esta lista não conhece conta como leitura.
#[test]
fn zap_owner_data_reads_are_the_tools_that_bring_the_owner_s_data_back() {
    let reads = [
        ("integration_call", None), ("assistant_memory_search", None), ("assistant_memory_read", None),
        ("assistant_journal_search", None), ("assistant_journal_read", None), ("assistant_media", None),
        ("sessions", None), ("machines", None), ("accounts", None), ("session_read", None), ("fleet_search", None),
        ("remote_read", None), ("whatsapp_read", None), ("help_get", None), ("scheduled_tasks", Some("list")),
        ("ferramenta_nova", None), ("assistant_suggest_task", None), ("integrations_list", None),
    ];
    for (tool, action) in reads {
        assert!(reads_owner_data(tool, action), "{tool} lê dado do dono");
    }
    let quiet = [
        ("assistant_post", None), ("assistant_pending_track", None), ("assistant_pending_resolve", None),
        ("assistant_propose_action", None), ("assistant_remember", None),
        ("assistant_memory_save", None), ("assistant_journal_update", None), ("integration_tools", None), ("hangar_help", None), ("assistant_web_read", None), ("zap_reply", None),
        ("zap_notify", None), ("new_session", None), ("send", None), ("scheduled_tasks", Some("create")),
    ];
    for (tool, action) in quiet {
        assert!(!reads_owner_data(tool, action), "{tool} não traz dado do dono");
    }
}

/// O código não usa 0, O, 1 nem I, nunca repete (o índice vem de uma sequência que só cresce) e volta ao índice com
/// qualquer caixa; os primeiros cabem em duas letras.
#[test]
fn zap_approval_codes_are_short_unique_and_unambiguous() {
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..5000_u64 {
        let code = approval_code(index);
        assert!(code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()), "{code}");
        assert!(!code.contains(['0', 'O', '1', 'I']), "{code} tem caractere ambíguo");
        assert!(seen.insert(code.clone()), "{code} repetido");
        assert_eq!(approval_index(&code), Some(index), "{code}");
        assert_eq!(approval_index(&code.to_lowercase()), Some(index), "{code} em minúsculas");
        if index < 192 {
            assert_eq!(code.chars().count(), 2, "{code}");
        }
    }
    for code in ["", "A", "7A", "A0", "O7", "I7", "A1", "AA", "A7?"] {
        assert_eq!(approval_index(code), None, "{code:?} não é código");
    }
}

/// Só "1 <código>" aprova e "2 <código>" recusa; sem código, com outra palavra ou outro número, a mensagem não decide.
#[test]
fn zap_owner_reply_decides_only_with_a_known_shape_and_a_code() {
    let code = approval_code(7);
    let lower = code.to_lowercase();
    assert_eq!(approval_reply(&format!("1 {code}")), Some((Decision::Approve, code.clone())));
    assert_eq!(approval_reply(&format!("  2   {lower} ")), Some((Decision::Dismiss, code.clone())));
    for text in ["1".to_owned(), "2".to_owned(), format!("1 {code} obrigado"), format!("3 {code}"), format!("{code} 1"),
        "1 A0".to_owned(), "sim".to_owned(), format!("1{code}"), String::new()] {
        assert_eq!(approval_reply(&text), None, "{text:?} não decide");
    }
}

/// A chave do envio diz a rodada, o pedido e a mensagem, e cabe nos 200 bytes do zap; o aviso repete a chave para o
/// mesmo texto na mesma rodada.
#[test]
fn zap_send_keys_fit_the_zap_and_repeat_for_the_same_send() {
    assert_eq!(reply_key("r1", 18, "H1"), "hangar-r1-18-H1");
    let long = reply_key("r1", 18, &"é".repeat(300));
    assert!(long.len() <= 200 && long.starts_with("hangar-r1-18-"), "{long}");
    assert_eq!(notify_key("r1", "PR aprovado"), notify_key("r1", "PR aprovado"));
    assert_ne!(notify_key("r1", "PR aprovado"), notify_key("r1", "PR reprovado"));
    assert_ne!(notify_key("r1", "PR aprovado"), notify_key("r2", "PR aprovado"));
    assert!(notify_key("r1", &"x".repeat(5000)).len() <= 200);
}

/// O cartão da resposta e o pedido de aprovação ao dono dizem para quem vai, o texto inteiro e as duas respostas.
#[test]
fn zap_reply_card_and_owner_prompt_say_who_what_and_how_to_answer() {
    let direct = serde_json::json!({"seq": 18, "id": "H1", "chat": "5511999990012@s.whatsapp.net", "contact": "5511999990012@s.whatsapp.net",
        "author": "Bruno Exemplo", "group": false, "text": "A reunião ficou para as 15h."});
    let preview = reply_preview(&direct).expect("frase do cartão");
    assert!(preview.contains("Bruno Exemplo") && preview.contains("A reunião ficou para as 15h."), "{preview}");
    let group = serde_json::json!({"seq": 21, "id": "HG1", "chat": "120363000000000077@g.us", "contact": "5511999990002@s.whatsapp.net",
        "author": "", "group": true, "text": "Resumo enviado."});
    let preview = reply_preview(&group).expect("frase do cartão");
    assert!(preview.contains("grupo") && preview.contains("5511999990002") && preview.contains("Resumo enviado."), "{preview}");
    assert_eq!(reply_preview(&serde_json::json!({"seq": 18})), None, "sem texto não há frase");
    let prompt = approval_prompt("Abrir a sessão docs", "A7");
    assert!(prompt.contains("Abrir a sessão docs") && prompt.contains("1 A7") && prompt.contains("2 A7"), "{prompt}");
}

fn action(tool: &str) -> CardBody {
    CardBody::Action { integration: "Hangar".into(), tool: tool.into(), arguments: serde_json::json!({"alvo": "docs", "texto": "oi"}),
        preview: "Recado para docs".into(), config_fingerprint: "Hangar".into() }
}

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-20T10:00:00-03:00").unwrap().with_timezone(&Utc)
}

fn open_card(store: &Store, tool: &str) -> String {
    store.add_message(MessageKind::Assistant, "", Some("r1"), Some(action(tool)), now()).unwrap().card.unwrap().id
}

/// O código fica com o cartão, o mesmo cartão guarda o mesmo código e o código nunca volta noutro cartão, nem depois de
/// reabrir o banco; só o cartão aberto responde pelo código.
#[test]
fn zap_approval_code_stays_with_its_card_and_only_opens_an_open_card() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&path).unwrap();
    let (first, second) = (open_card(&store, "send"), open_card(&store, "close_session"));
    let code = store.approval_code(&first).unwrap();
    assert_eq!(code, approval_code(0));
    assert_eq!(store.approval_code(&first).unwrap(), code, "o mesmo cartão guarda o mesmo código");
    let other = store.approval_code(&second).unwrap();
    assert_eq!(other, approval_code(1));
    assert_eq!(store.open_card_by_code(&code.to_lowercase(), now()).unwrap().map(|card| card.id), Some(first.clone()));
    store.set_card_state(&first, CardState::Approved, None).unwrap();
    assert_eq!(store.open_card_by_code(&code, now()).unwrap(), None, "o cartão já usado não decide de novo");
    assert_eq!(store.open_card_by_code(&other, now()).unwrap().map(|card| card.id), Some(second));
    assert_eq!(store.open_card_by_code(&approval_code(2), now()).unwrap(), None, "código que nenhum cartão recebeu");
    assert_eq!(store.open_card_by_code("A0", now()).unwrap(), None);
    assert_eq!(store.approval_code("nao-existe").unwrap_err().code, "assistant_not_found");
    drop(store);
    let store = Store::open(&path).unwrap();
    let third = open_card(&store, "send");
    assert_eq!(store.approval_code(&third).unwrap(), approval_code(2), "o código do cartão antigo não volta");
}

/// O aviso pelo WhatsApp começa desligado, inclusive na configuração gravada antes do campo, e fica gravado ligado.
#[test]
fn zap_whatsapp_notify_starts_off_and_is_saved() {
    let old: Settings = serde_json::from_value(serde_json::json!({"enabled": true})).unwrap();
    assert!(!old.whatsapp_notify);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    assert!(!store.settings().unwrap().whatsapp_notify);
    store.save_settings(Settings { whatsapp_notify: true, ..Settings::default() }, now()).unwrap();
    assert!(store.settings().unwrap().whatsapp_notify);
}

/// Ligar para o dono no urgente começa desligado, inclusive na configuração gravada antes do campo, e fica gravado ligado.
#[test]
fn zap_call_owner_urgent_starts_off_and_is_saved() {
    let old: Settings = serde_json::from_value(serde_json::json!({"enabled": true, "whatsapp_notify": true})).unwrap();
    assert!(!old.call_owner_urgent);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    assert!(!store.settings().unwrap().call_owner_urgent);
    store.save_settings(Settings { call_owner_urgent: true, ..Settings::default() }, now()).unwrap();
    assert!(store.settings().unwrap().call_owner_urgent);
}

/// O cartão de resposta do WhatsApp se lê como frase também na prévia do Hangar (a do cartão e a da tela depois do Editar).
#[test]
fn zap_reply_card_preview_is_the_reply_sentence() {
    let args = serde_json::json!({"seq": 18, "id": "H1", "chat": "5511999990012@s.whatsapp.net", "contact": "5511999990012@s.whatsapp.net",
        "author": "", "group": false, "text": "Já te mando."});
    assert_eq!(proposal_preview(ZAP_REPLY, &args, None), reply_preview(&args));
}

/// A resposta e o aviso pelo WhatsApp do agente contam como o que a rodada fez, em frase do dia a dia.
#[test]
fn zap_round_steps_tell_the_whatsapp_replies_and_notices() {
    let action = |tool: &str| RoundCall { tool: tool.into(), arguments: serde_json::json!({"seq": 18}), failed: false, unread: false, file: None };
    let actions = [action(ZAP_REPLY), action(ZAP_REPLY), action(ZAP_NOTIFY)];
    let titles: Vec<String> = round_steps(&[], &actions, chrono_tz::Tz::UTC, &std::collections::HashMap::new()).into_iter().map(|s| s.title).collect();
    assert_eq!(titles, ["Respondeu no WhatsApp do agente (2 vezes)", "Avisou você pelo WhatsApp do agente"]);
}

/// O cartão de resposta num grupo diz qual grupo: o pedido não traz o nome dele, então vai o id.
#[test]
fn zap_group_reply_card_says_which_group() {
    let group = serde_json::json!({"seq": 21, "id": "HG1", "chat": "120363000000000077@g.us", "contact": "5511999990002@s.whatsapp.net",
        "author": "Bruno Exemplo", "group": true, "text": "Resumo enviado."});
    let preview = reply_preview(&group).expect("frase do cartão");
    assert!(preview.contains("grupo 120363000000000077"), "{preview}");
}

/// Decisão 3: é de terceiro a mensagem de quem não é o dono e a de grupo, mesmo do dono.
#[test]
fn zap_third_party_message_is_anyone_else_or_any_group() {
    assert!(!from_third_party(&message(true, false)));
    assert!(from_third_party(&message(false, false)));
    assert!(from_third_party(&message(true, true)));
    assert!(from_third_party(&message(false, true)));
}

/// O pedido de decisão que ainda não chegou ao dono (horário de silêncio, zap fora) fica no banco até sair: lista só os
/// cartões abertos com código e sem a marca de avisado, e a marca sobrevive a reabrir o banco.
#[test]
fn zap_unasked_approvals_are_the_open_cards_not_yet_told_to_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&path).unwrap();
    let (first, second, third) = (open_card(&store, "send"), open_card(&store, "close_session"), open_card(&store, "session_rename"));
    assert!(first != third, "cartões diferentes");
    let (first_code, second_code) = (store.approval_code(&first).unwrap(), store.approval_code(&second).unwrap());
    store.approval_code(&third).unwrap();
    store.set_card_state(&third, CardState::Hidden, None).unwrap();
    let unasked = |store: &Store| -> Vec<(String, String)> {
        store.unasked_approvals(now()).unwrap().into_iter().map(|(code, card)| (code, card.id)).collect()
    };
    assert_eq!(unasked(&store), [(first_code, first.clone()), (second_code.clone(), second.clone())], "o fechado não pede decisão");
    store.mark_approval_asked(&first).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(unasked(&store), [(second_code, second)], "o avisado não volta depois de reabrir");
}
