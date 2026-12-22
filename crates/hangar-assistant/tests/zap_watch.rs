//! Task 6: quem escreve ao número de agente sem estar na lista vira uma pergunta ao dono (uma por pessoa enquanto aberta;
//! recusada, não pergunta de novo), e os contatos vigiados de cada número mandam no que a resposta faz.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{
    AgentMessage, CardBody, CardState, DismissReason, Settings, WATCHED_CONTACTS_MAX, WatchMode, WatchedContact, WhatsappNumber,
};
use hangar_assistant::Store;
use hangar_assistant::zap::{NEWCOMER, ReplyRoute, approval_prompt, reply_route, watched_mode};

const STRANGER: &str = "5511999990077@s.whatsapp.net";
const OTHER: &str = "5511999990088@s.whatsapp.net";

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-20T10:00:00-03:00").unwrap().with_timezone(&Utc)
}

/// O Assistente ativo num banco novo.
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now()).unwrap();
    (dir, store)
}

/// A pergunta da mensagem que chegou agora.
fn ask(store: &Store, jid: &str) -> Option<String> {
    store.ask_newcomer(jid, "Fulano", "oi, quero falar com o assistente", now().timestamp(), now()).unwrap().map(|card| card.id)
}

fn message(owner: bool, group: bool, watch: Option<WatchMode>) -> AgentMessage {
    AgentMessage { seq: 18, id: "H1".into(), contact: OTHER.into(), text: "oi".into(), owner, group, kind: None, watch }
}

fn watched(number: WhatsappNumber, jid: &str, mode: WatchMode) -> WatchedContact {
    WatchedContact { number, jid: jid.into(), name: "Ana".into(), mode }
}

#[test]
fn zap_newcomer_asks_once_per_person_while_the_question_is_open() {
    let (_dir, store) = store();
    let card = ask(&store, STRANGER).expect("primeira mensagem pergunta");
    let saved = store.card(&card).unwrap();
    let CardBody::Action { integration, tool, arguments, preview, .. } = &saved.body else { panic!("cartão de ação") };
    assert_eq!((integration.as_str(), tool.as_str(), arguments["jid"].as_str()), ("Hangar", NEWCOMER, Some(STRANGER)));
    assert!(preview.contains("5511999990077") && preview.contains("oi, quero falar"), "{preview}");
    let code = store.approval_code(&card).unwrap();
    assert_eq!(store.unasked_approvals(now()).unwrap().into_iter().map(|(code, card)| (code, card.id)).collect::<Vec<_>>(), [(code.clone(), card.clone())]);
    assert!(approval_prompt(preview, &code).contains(&format!("1 {code}")), "o dono decide pelo código");
    assert_eq!(ask(&store, STRANGER), None, "a segunda mensagem com a pergunta aberta não pergunta de novo");
    assert!(ask(&store, OTHER).is_some(), "outra pessoa tem a pergunta dela");
}

#[test]
fn zap_newcomer_refused_is_ignored_and_never_asked_again_until_undone() {
    let (_dir, store) = store();
    let card = ask(&store, STRANGER).unwrap();
    store.dismiss_card(&card, DismissReason::Later, Some("d1"), now()).unwrap();
    let ignored = store.ignored_contacts().unwrap();
    assert_eq!(ignored.iter().map(|c| (c.jid.as_str(), c.name.as_str())).collect::<Vec<_>>(), [(STRANGER, "Fulano")]);
    assert_eq!(ask(&store, STRANGER), None, "recusado não pergunta de novo");
    store.restore_card(&card, "d1", now()).unwrap();
    assert!(store.ignored_contacts().unwrap().is_empty(), "o Desfazer tira dos recusados");
    store.dismiss_card(&card, DismissReason::Later, Some("d2"), now()).unwrap();
    assert!(store.unignore_contact(STRANGER).unwrap(), "o dono tira dos recusados pela tela");
    assert!(ask(&store, STRANGER).is_some(), "fora dos recusados, a mensagem nova pergunta de novo");
}

#[test]
fn zap_newcomer_approved_or_expired_question_does_not_ignore() {
    let (_dir, store) = store();
    let card = ask(&store, STRANGER).unwrap();
    store.set_card_state(&card, CardState::Approved, None).unwrap();
    store.set_card_state(&card, CardState::Sent, None).unwrap();
    assert!(store.ignored_contacts().unwrap().is_empty(), "aprovada não entra nos recusados");
    let expiring = ask(&store, OTHER).unwrap();
    let later = now() + Duration::seconds(hangar_assistant::ACTION_CARD_TTL_SECS + 1);
    let again = store.ask_newcomer(OTHER, "Outro", "oi de novo", later.timestamp(), later).unwrap().map(|card| card.id);
    assert!(again.is_some_and(|id| id != expiring), "a pergunta vencida não segura a próxima");
    assert!(store.ignored_contacts().unwrap().is_empty(), "vencida não é recusa");
}

#[test]
fn zap_newcomer_needs_a_fresh_message_and_the_assistant_on() {
    let (_dir, store) = store();
    let old = now() - Duration::seconds(hangar_assistant::NEWCOMER_FRESH_SECS + 1);
    assert_eq!(store.ask_newcomer(STRANGER, "", "oi", old.timestamp(), now()).unwrap(), None, "a mensagem antiga que o zap repetiu");
    store.save_settings(Settings::default(), now()).unwrap();
    assert_eq!(ask(&store, STRANGER), None, "com o Assistente desligado não pergunta");
}

#[test]
fn zap_watched_mode_limits_the_reply_but_never_the_owner_direct() {
    let cases = [
        ("dono direto vigiado em só avisar", message(true, false, Some(WatchMode::Notify)), false, ReplyRoute::Direct),
        ("só avisar", message(false, false, Some(WatchMode::Notify)), false, ReplyRoute::NotifyOnly),
        ("só avisar num grupo do dono", message(true, true, Some(WatchMode::Notify)), false, ReplyRoute::NotifyOnly),
        ("rascunho sem leitura do dono", message(false, false, Some(WatchMode::Draft)), false, ReplyRoute::Card),
        ("responder sem leitura", message(false, false, Some(WatchMode::Reply)), false, ReplyRoute::Direct),
        ("responder depois de ler dado do dono", message(false, false, Some(WatchMode::Reply)), true, ReplyRoute::Card),
        ("sem vigia, sem leitura", message(false, false, None), false, ReplyRoute::Direct),
    ];
    for (case, message, read, route) in cases {
        assert_eq!(reply_route(&message, read), route, "{case}");
    }
}

#[test]
fn zap_watched_contacts_are_per_number() {
    let (_dir, store) = store();
    let group = "120363000000000077@g.us";
    store.set_watched_contacts(WhatsappNumber::Agent, vec![watched(WhatsappNumber::Agent, OTHER, WatchMode::Reply), watched(WhatsappNumber::Agent, group, WatchMode::Notify)], now()).unwrap();
    // O número vem da rota, não do corpo: o mesmo contato no pessoal fica só no pessoal.
    store.set_watched_contacts(WhatsappNumber::Personal, vec![watched(WhatsappNumber::Agent, OTHER, WatchMode::Draft)], now()).unwrap();
    let contacts = store.settings().unwrap().watched_contacts;
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Agent, OTHER), Some(WatchMode::Reply));
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Personal, OTHER), Some(WatchMode::Draft));
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Agent, group), Some(WatchMode::Notify));
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Agent, STRANGER), None);
    store.set_watched_contacts(WhatsappNumber::Agent, Vec::new(), now()).unwrap();
    let contacts = store.settings().unwrap().watched_contacts;
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Agent, OTHER), None, "limpar o agente não mexe no pessoal");
    assert_eq!(watched_mode(&contacts, WhatsappNumber::Personal, OTHER), Some(WatchMode::Draft));
    assert_eq!(store.whatsapp_overview(now()).unwrap().watched_contacts, contacts);
}

#[test]
fn zap_watched_contacts_refuse_what_the_number_cannot_do() {
    let (_dir, store) = store();
    let refused = |number, contacts: Vec<WatchedContact>| store.set_watched_contacts(number, contacts, now()).unwrap_err().code;
    assert_eq!(refused(WhatsappNumber::Personal, vec![watched(WhatsappNumber::Personal, OTHER, WatchMode::Reply)]), "assistant_invalid", "pessoal não responde");
    assert_eq!(refused(WhatsappNumber::Agent, vec![watched(WhatsappNumber::Agent, "Ana", WatchMode::Notify)]), "assistant_invalid");
    assert_eq!(refused(WhatsappNumber::Agent, vec![watched(WhatsappNumber::Agent, OTHER, WatchMode::Notify), watched(WhatsappNumber::Agent, OTHER, WatchMode::Draft)]), "assistant_invalid", "repetido");
    let many = |n: usize| (0..n).map(|i| watched(WhatsappNumber::Agent, &format!("55119999900{i:02}@s.whatsapp.net"), WatchMode::Notify)).collect::<Vec<_>>();
    assert_eq!(refused(WhatsappNumber::Agent, many(WATCHED_CONTACTS_MAX + 1)), "assistant_invalid", "acima do teto");
    store.set_watched_contacts(WhatsappNumber::Agent, many(WATCHED_CONTACTS_MAX), now()).unwrap();
    assert!(store.settings().unwrap().watched_contacts.len() == WATCHED_CONTACTS_MAX, "no teto passa");
}

#[test]
fn zap_week_counts_each_request_once_and_each_text_decision_once() {
    let (_dir, store) = store();
    store.count_zap_request(18, "H1", now()).unwrap();
    store.count_zap_request(18, "H1", now()).unwrap();
    store.count_zap_request(18, "H2", now()).unwrap();
    store.count_zap_request(5, "OLD", now() - Duration::days(8)).unwrap();
    let card = ask(&store, STRANGER).unwrap();
    store.approval_code(&card).unwrap();
    store.mark_decided_by_text(&card, now()).unwrap();
    store.mark_decided_by_text(&card, now()).unwrap();
    let week = store.whatsapp_overview(now()).unwrap();
    assert_eq!((week.requests_week, week.text_decisions_week, week.calls_week), (2, 1, 0));
}

/// Cada ligação atendida conta uma vez pelo id dela; a de mais de 7 dias fica fora da semana.
#[test]
fn zap_week_counts_each_answered_call_once() {
    let (_dir, store) = store();
    store.count_zap_call("C1", now()).unwrap();
    store.count_zap_call("C1", now()).unwrap();
    store.count_zap_call("C2", now()).unwrap();
    store.count_zap_call("OLD", now() - Duration::days(8)).unwrap();
    assert_eq!(store.whatsapp_overview(now()).unwrap().calls_week, 2);
}
