//! O WhatsApp pessoal: o que conta como mensagem nova, a fila das conversas vigiadas e o cartão da resposta.
use chrono::{DateTime, Utc};
use hangar_api::assistant::{RoundOrigin, RoundStatus, RoundTrigger, WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use hangar_assistant::personal::{Look, Mark, ReplyBlock, WHATSAPP_REPLY, headline, look, reply_block, shown_name};
use hangar_assistant::{RoundOutcome, Store, hangar_action_topic_key, proposal_preview};
use serde_json::{Value, json};

const ANA: &str = "5511999990012@s.whatsapp.net";
const BRUNO: &str = "5511999990013@s.whatsapp.net";
const MESA: &str = "120363000000000000@g.us";

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant/assistant.sqlite3")).unwrap();
    (dir, store)
}

fn message(id: &str, at: &str, from_me: bool, kind: &str) -> Value {
    json!({"id": id, "at": at, "from_me": from_me, "kind": kind, "text": "texto inventado"})
}

fn page(messages: Vec<Value>) -> Value {
    json!({"chat": ANA, "name": "Ana", "messages": messages, "more": false})
}

fn mark(at_: &str, ids: &[&str]) -> Mark {
    Mark { at: at(at_), ids: ids.iter().map(|id| (*id).to_owned()).collect() }
}

fn contact(number: WhatsappNumber, jid: &str, name: &str, mode: WatchMode) -> WatchedContact {
    WatchedContact { number, jid: jid.into(), name: name.into(), mode }
}

#[test]
fn a_message_counts_after_the_chat_goes_quiet() {
    let seen = mark("2026-12-31T10:00:00Z", &["A0"]);
    let read = page(vec![message("A0", "2026-12-31T10:00:00Z", false, "text"), message("A1", "2026-12-31T10:05:00Z", false, "text"),
        message("A2", "2026-12-31T10:05:30Z", false, "text")]);
    let running = look(&read, &seen, at("2026-12-31T10:06:00Z"));
    assert_eq!(running, Look { answered: false, news: None }, "ainda chegam mensagens");
    let settled = look(&read, &seen, at("2026-12-31T10:06:30Z"));
    assert_eq!(settled.news, Some((mark("2026-12-31T10:05:30Z", &["A2"]), Some(at("2026-12-31T10:05:00Z")))), "as duas viram um pedido só");
    let (next, _) = settled.news.unwrap();
    assert_eq!(look(&read, &next, at("2026-12-31T10:20:00Z")).news, None, "a mesma mensagem não volta");
}

#[test]
fn a_chat_that_never_stops_still_wakes_the_round() {
    let read = page((0..12).map(|minute| message(&format!("A{minute}"), &format!("2026-12-31T10:{minute:02}:00Z"), false, "text")).collect());
    let seen = look(&read, &mark("2026-12-31T09:00:00Z", &[]), at("2026-12-31T10:11:10Z"));
    assert_eq!(seen.news.and_then(|(_, since)| since), Some(at("2026-12-31T10:00:00Z")));
}

#[test]
fn the_owner_message_and_the_reaction_do_not_wake() {
    let seen = mark("2026-12-31T10:00:00Z", &[]);
    let now = at("2026-12-31T11:00:00Z");
    let answered = look(&page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text"), message("A2", "2026-12-31T10:06:00Z", true, "text")]), &seen, now);
    assert!(answered.answered);
    assert_eq!(answered.news, Some((mark("2026-12-31T10:06:00Z", &["A2"]), None)), "o que o dono respondeu ele já viu");
    let after = look(&page(vec![message("A2", "2026-12-31T10:06:00Z", true, "text"), message("A3", "2026-12-31T10:07:00Z", false, "text")]), &seen, now);
    assert_eq!(after.news.and_then(|(_, since)| since), Some(at("2026-12-31T10:07:00Z")), "só o que veio depois dele");
    let reaction = look(&page(vec![message("R1", "2026-12-31T10:05:00Z", false, "reaction")]), &seen, now);
    assert_eq!(reaction, Look { answered: false, news: None });
}

#[test]
fn two_messages_in_the_same_second_are_both_seen_once() {
    let read = page(vec![message("A1", "2026-12-31T10:00:00Z", false, "text"), message("A2", "2026-12-31T10:00:00Z", false, "text")]);
    let now = at("2026-12-31T10:10:00Z");
    let (next, since) = look(&read, &mark("2026-12-31T10:00:00Z", &["A1"]), now).news.expect("a segunda do mesmo segundo é nova");
    assert_eq!(since, Some(at("2026-12-31T10:00:00Z")));
    assert_eq!(look(&read, &next, now).news, None);
}

#[test]
fn the_queue_survives_a_restart_and_does_not_repeat() {
    let now = at("2026-12-31T10:00:00Z");
    let (dir, store) = open();
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Draft)], now).unwrap();
    let marks = store.personal_marks(&[ANA.to_owned()], now).unwrap();
    assert_eq!(marks, [(ANA.to_owned(), Mark { at: now, ids: Vec::new() })], "quem entra agora começa daqui");
    let seen = look(&page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]), &marks[0].1, at("2026-12-31T10:10:00Z"));
    assert!(store.personal_looked(ANA, &seen).unwrap());
    drop(store);

    let store = Store::open(&dir.path().join("assistant/assistant.sqlite3")).unwrap();
    let queued = store.queued_personal().unwrap();
    assert_eq!(queued, [WatchedChat { jid: ANA.into(), name: "Ana".into(), mode: WatchMode::Draft, since: "2026-12-31T10:05:00Z".into() }]);
    assert_eq!(store.personal_marks(&[ANA.to_owned()], now).unwrap()[0].1, mark("2026-12-31T10:05:00Z", &["A1"]));
    store.take_personal(&queued).unwrap();
    assert!(store.queued_personal().unwrap().is_empty(), "a rodada levou");
    store.requeue_personal(&queued).unwrap();
    assert_eq!(store.queued_personal().unwrap(), queued, "a rodada que não abriu devolve");

    assert!(!store.personal_looked(ANA, &Look { answered: true, news: None }).unwrap(), "o dono respondeu antes da rodada");
    assert!(store.queued_personal().unwrap().is_empty());
}

#[test]
fn a_chat_out_of_the_list_leaves_the_queue() {
    let now = at("2026-12-31T10:00:00Z");
    let (_dir, store) = open();
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Notify)], now).unwrap();
    let marks = store.personal_marks(&[ANA.to_owned()], now).unwrap();
    let news = page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]);
    store.personal_looked(ANA, &look(&news, &marks[0].1, at("2026-12-31T10:10:00Z"))).unwrap();
    store.personal_marks(&[BRUNO.to_owned()], now).unwrap();
    assert!(store.queued_personal().unwrap().is_empty());
    store.drop_personal().unwrap();
    let later = at("2026-12-31T12:00:00Z");
    assert_eq!(store.personal_marks(&[BRUNO.to_owned()], later).unwrap()[0].1.at, later, "religado, começa de novo");
}

#[test]
fn the_personal_round_does_not_count_as_the_last_that_read_the_news() {
    let (_dir, store) = open();
    let finish = |id: &str, end: &str| store.finish_round_with(id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at(end)).unwrap();
    let scheduled = store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-31T08:00:00Z")).unwrap();
    finish(&scheduled.id, "2026-12-31T08:05:00Z");
    let chats = vec![WatchedChat { jid: ANA.into(), name: "Ana".into(), mode: WatchMode::Draft, since: "2026-12-31T09:00:00Z".into() }];
    let personal = store.start_round_from(RoundTrigger::Manual, None, Some(RoundOrigin::PersonalWhatsapp { chats: chats.clone() }), at("2026-12-31T09:10:00Z")).unwrap();
    finish(&personal.id, "2026-12-31T09:11:00Z");
    assert_eq!(store.round(&personal.id).unwrap().origin, Some(RoundOrigin::PersonalWhatsapp { chats }));
    assert_eq!(store.last_news_round().unwrap().map(|round| round.id), Some(scheduled.id));
}

#[test]
fn the_owner_choice_decides_which_chats_get_a_draft() {
    let contacts = [contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Notify), contact(WhatsappNumber::Personal, MESA, "Mesa", WatchMode::Draft),
        contact(WhatsappNumber::Agent, BRUNO, "Bruno", WatchMode::Notify)];
    assert_eq!(reply_block(&contacts, ANA), Some(ReplyBlock::NotifyOnly));
    assert_eq!(reply_block(&contacts, MESA), None);
    assert_eq!(reply_block(&contacts, BRUNO), None, "a escolha do número de agente não vale aqui");
    assert_eq!(reply_block(&[], MESA), Some(ReplyBlock::GroupNotWatched));
}

#[test]
fn the_card_says_who_gets_the_whole_text() {
    let arguments = json!({"chat": ANA, "name": "Ana", "text": "Chego às 15h."});
    let preview = proposal_preview(WHATSAPP_REPLY, &arguments, None).unwrap();
    assert!(preview.contains("Ana") && preview.contains("5511999990012") && preview.contains("Chego às 15h."), "{preview}");
    let same = hangar_action_topic_key(WHATSAPP_REPLY, &json!({"chat": ANA, "text": "Outro"}));
    assert_eq!(hangar_action_topic_key(WHATSAPP_REPLY, &arguments), same, "um cartão aberto por conversa");
    assert_ne!(same, hangar_action_topic_key(WHATSAPP_REPLY, &json!({"chat": BRUNO, "text": "Outro"})));
    assert_eq!(shown_name("An\u{202e}a\n"), "Ana");
}

#[test]
fn the_headline_names_the_chats() {
    let chat = |jid: &str, name: &str| WatchedChat { jid: jid.into(), name: name.into(), mode: WatchMode::Notify, since: String::new() };
    let text = headline(&[chat(ANA, "Ana"), chat(MESA, "Mesa"), chat(BRUNO, "")]);
    assert!(text.contains("Ana") && text.contains("grupo Mesa") && text.contains("5511999990013"), "{text}");
}
