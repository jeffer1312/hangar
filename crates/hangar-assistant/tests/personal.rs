//! O WhatsApp pessoal: o que conta como mensagem nova, a fila das conversas vigiadas e o cartão da resposta.
use chrono::{DateTime, Utc};
use hangar_api::assistant::{CardBody, CardState, MessageKind, RoundOrigin, RoundStatus, RoundTrigger, WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use hangar_assistant::personal::{ChatRead, Look, Mark, ReplyBlock, WHATSAPP_REPLY, headline, is_about, look, reply_block, shown_name};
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

/// A conversa entrou na lista às 09:00.
fn mark(at_: &str, ids: &[&str]) -> Mark {
    Mark { entered: at("2026-12-31T09:00:00Z"), at: at(at_), ids: ids.iter().map(|id| (*id).to_owned()).collect() }
}

fn waiting(look: &Look) -> Option<DateTime<Utc>> {
    look.news.as_ref().and_then(|(_, since)| *since)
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
    assert_eq!(running, Look { chat: ANA.into(), answered: None, news: None }, "ainda chegam mensagens");
    let settled = look(&read, &seen, at("2026-12-31T10:06:30Z"));
    assert_eq!(waiting(&settled), Some(at("2026-12-31T10:05:00Z")), "as duas viram um pedido só");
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
    assert_eq!(answered.answered, Some((at("2026-12-31T10:06:00Z"), None)));
    assert_eq!((answered.news.is_some(), waiting(&answered)), (true, None), "o que o dono respondeu ele já viu");
    let after = look(&page(vec![message("A2", "2026-12-31T10:06:00Z", true, "text"), message("A3", "2026-12-31T10:07:00Z", false, "text")]), &seen, now);
    assert_eq!(waiting(&after), Some(at("2026-12-31T10:07:00Z")), "só o que veio depois dele");
    let reaction = look(&page(vec![message("R1", "2026-12-31T10:05:00Z", false, "reaction")]), &seen, now);
    assert_eq!((reaction.answered, reaction.news), (None, None));
}

/// A mensagem que o serviço recebe depois, com a hora de antes da última vista, acorda uma vez; a vista não repete, e nada de
/// antes de a conversa entrar na lista conta.
#[test]
fn a_late_message_counts_once() {
    let now = at("2026-12-31T10:30:00Z");
    let first = look(&page(vec![message("A2", "2026-12-31T10:10:00Z", false, "text")]), &mark("2026-12-31T10:00:00Z", &[]), now);
    let (seen, _) = first.news.expect("a primeira é nova");
    let read = page(vec![message("A1", "2026-12-31T10:08:00Z", false, "text"), message("A2", "2026-12-31T10:10:00Z", false, "text")]);
    let late = look(&read, &seen, now);
    assert_eq!(waiting(&late), Some(at("2026-12-31T10:08:00Z")));
    let (seen, _) = late.news.unwrap();
    assert_eq!(look(&read, &seen, now).news, None);
    let entered = look(&page(vec![message("A0", "2026-12-31T08:59:00Z", false, "text")]), &mark("2026-12-31T09:00:00Z", &[]), now);
    assert_eq!(entered.news, None, "a de antes da lista não conta");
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
    assert_eq!(marks, [(ANA.to_owned(), Mark { entered: now, at: now, ids: Vec::new() })], "quem entra agora começa daqui");
    let seen = look(&page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]), &marks[0].1, at("2026-12-31T10:10:00Z"));
    assert!(store.personal_looked(ANA, &marks[0].1, &seen).unwrap());
    drop(store);

    let store = Store::open(&dir.path().join("assistant/assistant.sqlite3")).unwrap();
    let queued = store.queued_personal().unwrap();
    assert_eq!(queued, [WatchedChat { jid: ANA.into(), name: "Ana".into(), mode: WatchMode::Draft, since: "2026-12-31T10:05:00Z".into() }]);
    let kept = Mark { entered: now, ..mark("2026-12-31T10:05:00Z", &["A1"]) };
    assert_eq!(store.personal_marks(&[ANA.to_owned()], now).unwrap()[0].1, kept);
    store.take_personal(&queued).unwrap();
    assert!(store.queued_personal().unwrap().is_empty(), "a rodada levou");
    store.requeue_personal(&queued).unwrap();
    assert_eq!(store.queued_personal().unwrap(), queued, "a rodada que não abriu devolve");

    let own = |hour: &str, after: Option<&str>| Look { chat: ANA.into(), answered: Some((at(hour), after.map(at))), news: None };
    assert!(store.personal_looked(ANA, &kept, &own("2026-12-31T10:04:00Z", None)).unwrap(), "a resposta de antes da mensagem não a tira da fila");
    assert!(store.personal_looked(ANA, &kept, &own("2026-12-31T10:06:00Z", Some("2026-12-31T10:07:00Z"))).unwrap());
    assert_eq!(store.queued_personal().unwrap()[0].since, "2026-12-31T10:07:00Z", "o que veio depois da resposta ainda espera");
    assert!(!store.personal_looked(ANA, &kept, &own("2026-12-31T10:08:00Z", None)).unwrap(), "o dono respondeu antes da rodada");
    assert!(store.queued_personal().unwrap().is_empty());
}

/// Uma conversa na fila desde 10:05, com a última mensagem vista às 10:10.
fn queued(store: &Store) {
    let now = at("2026-12-31T10:00:00Z");
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Draft)], now).unwrap();
    let marks = store.personal_marks(&[ANA.to_owned()], now).unwrap();
    let news = page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text"), message("A2", "2026-12-31T10:10:00Z", false, "text")]);
    assert!(store.personal_looked(ANA, &marks[0].1, &look(&news, &marks[0].1, at("2026-12-31T10:20:00Z"))).unwrap());
}

/// A rodada terminou entre a leitura do vigia e a gravação dela: o vigia não repõe na fila o que a rodada já leu.
#[test]
fn a_look_older_than_the_round_is_dropped() {
    let now = at("2026-12-31T10:00:00Z");
    let (_dir, store) = open();
    // Com fração de segundo, como o relógio de verdade: a marca volta igual à gravada.
    let marks = store.personal_marks(&[ANA.to_owned()], now + chrono::Duration::milliseconds(400)).unwrap();
    let news = page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]);
    let seen = look(&news, &marks[0].1, at("2026-12-31T10:10:00Z"));
    store.personal_read(&[ChatRead::of(&news, &json!({})).unwrap()]).unwrap();
    assert!(!store.personal_looked(ANA, &marks[0].1, &seen).unwrap());
    let next = store.personal_marks(&[ANA.to_owned()], now).unwrap().remove(0).1;
    assert_eq!(next.ids, ["A1"]);
    let later = page(vec![message("A2", "2026-12-31T10:20:00Z", false, "text")]);
    assert!(store.personal_looked(ANA, &next, &look(&later, &next, at("2026-12-31T10:30:00Z"))).unwrap(), "com a marca de agora, vale");
}

/// A rodada que leu a conversa inteira tira o pedido e avança a marca: o vigia não acorda outra pelo mesmo.
#[test]
fn a_round_that_read_the_chat_settles_the_queue() {
    let read = |messages: Vec<Value>, asked: Value| ChatRead::of(&page(messages), &asked).unwrap();
    let all = || vec![message("A1", "2026-12-31T10:05:00Z", false, "text"), message("A2", "2026-12-31T10:10:00Z", false, "text"),
        message("A3", "2026-12-31T10:12:00Z", false, "text")];
    let (_dir, store) = open();
    queued(&store);
    store.personal_read(&[read(all(), json!({}))]).unwrap();
    assert!(store.queued_personal().unwrap().is_empty());
    let mark = store.personal_marks(&[ANA.to_owned()], at("2026-12-31T10:20:00Z")).unwrap().remove(0).1;
    assert_eq!(look(&page(all()), &mark, at("2026-12-31T10:30:00Z")).news, None, "o que a rodada leu não volta");

    // Lida só até a primeira: a segunda, que o vigia já tinha visto, segue esperando.
    let (_dir, store) = open();
    queued(&store);
    store.personal_read(&[read(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")], json!({"until": "2026-12-31T10:06:00Z"}))]).unwrap();
    assert_eq!(store.queued_personal().unwrap().len(), 1);

    // Lida só a ponta, cortada: o que ficou de fora segue esperando.
    let (_dir, store) = open();
    queued(&store);
    let mut cut = page(vec![message("A2", "2026-12-31T10:10:00Z", false, "text")]);
    cut["more"] = json!(true);
    let mut partial = ChatRead::of(&cut, &json!({})).unwrap();
    store.personal_read(&[partial.clone()]).unwrap();
    assert_eq!(store.queued_personal().unwrap()[0].since, "2026-12-31T10:05:00Z");
    // Um trecho mais velho que não encosta nela não cobre o que ficou no meio.
    for apart in [json!({"until": "2026-12-31T10:06:00Z"}), json!({"before_id": "A1b"})] {
        partial.join(read(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")], apart));
    }
    store.personal_read(&[partial.clone()]).unwrap();
    assert_eq!(store.queued_personal().unwrap()[0].since, "2026-12-31T10:05:00Z");
    // A página anterior completa a leitura.
    partial.join(read(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")], json!({"before_id": "A2"})));
    store.personal_read(&[partial]).unwrap();
    assert!(store.queued_personal().unwrap().is_empty());
}

/// O contato digitado com o nono dígito acha a conversa que existe sem ele, e é por ela que a rodada lê.
#[test]
fn a_contact_typed_with_the_ninth_digit_follows_the_real_chat() {
    let real = "551199990012@s.whatsapp.net";
    let now = at("2026-12-31T10:00:00Z");
    let (_dir, store) = open();
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Notify)], now).unwrap();
    let marks = store.personal_marks(&[ANA.to_owned()], now).unwrap();
    let mut news = page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]);
    news["chat"] = json!(real);
    store.personal_looked(ANA, &marks[0].1, &look(&news, &marks[0].1, at("2026-12-31T10:10:00Z"))).unwrap();
    let chats = store.queued_personal().unwrap();
    assert_eq!((chats[0].jid.as_str(), chats[0].name.as_str()), (real, "Ana"));
    assert!(is_about(&format!("owed:whatsapp:{ANA}:A1"), real) && !is_about(&format!("whatsapp:{BRUNO}:A1"), real));
    assert_eq!(reply_block(&store.settings().unwrap().watched_contacts, real), Some(ReplyBlock::NotifyOnly));
    store.take_personal(&chats).unwrap();
    assert!(store.queued_personal().unwrap().is_empty());
}

/// Um cartão de resposta em `chat`, escrito às 10:05 por uma rodada que leu até as 10:00.
fn propose(store: &Store, chat: &str) -> String {
    let arguments = json!({"chat": chat, "name": "Ana", "text": "Chego às 15h.", "read_at": "2026-12-31T10:00:00Z", "message_id": "A1"});
    let body = CardBody::Action { integration: "Hangar".into(), tool: WHATSAPP_REPLY.into(), preview: "Responder a Ana".into(), arguments, config_fingerprint: "Hangar".into() };
    store.add_message(MessageKind::Assistant, "", None, Some(body), at("2026-12-31T10:05:00Z")).unwrap().card.unwrap().id
}

/// O dono respondeu pelo celular depois do que a rodada tinha lido, mesmo antes de o cartão nascer: ele fecha. O que ela já
/// tinha visto e o cartão de outra conversa não contam.
#[test]
fn the_owner_reply_closes_the_open_card() {
    let (_dir, store) = open();
    let (ana, bruno) = (propose(&store, ANA), propose(&store, BRUNO));
    let mut open = store.open_replies().unwrap();
    open.sort();
    let read_at = at("2026-12-31T10:00:00Z");
    assert_eq!(open, [(ANA.to_owned(), read_at), (BRUNO.to_owned(), read_at)]);
    let now = at("2026-12-31T10:20:00Z");
    let close = |at_: &str| store.close_answered_replies(ANA, &page(vec![message("A2", at_, true, "text")]), now).unwrap();
    assert_eq!(close("2026-12-31T10:00:00Z"), 0, "a rodada já a tinha lido");
    assert_eq!(close("2026-12-31T10:03:00Z"), 1);
    let closed = store.card(&ana).unwrap();
    assert_eq!((closed.state, closed.is_superseded()), (CardState::Hidden, true));
    assert_eq!(store.card(&bruno).unwrap().state, CardState::Open);
}

/// No grupo o dono fala de tudo: só a mensagem dele que cita a respondida fecha o cartão.
#[test]
fn in_a_group_only_the_reply_that_quotes_closes_the_card() {
    let (_dir, store) = open();
    let card = propose(&store, MESA);
    let now = at("2026-12-31T10:20:00Z");
    let said = |reply_to: Value| {
        let mut own = message("A2", "2026-12-31T10:10:00Z", true, "text");
        own["reply_to"] = reply_to;
        page(vec![own])
    };
    for other in [Value::Null, json!("A0")] {
        assert_eq!(store.close_answered_replies(MESA, &said(other), now).unwrap(), 0);
    }
    assert_eq!(store.close_answered_replies(MESA, &said(json!("A1")), now).unwrap(), 1);
    assert_eq!(store.card(&card).unwrap().state, CardState::Hidden);
}

/// O envio que certamente não saiu volta a aberto com o motivo, e o dono aprova de novo.
#[test]
fn a_reply_that_did_not_leave_can_be_approved_again() {
    let (_dir, store) = open();
    let card = propose(&store, ANA);
    store.set_card_state(&card, CardState::Approved, None).unwrap();
    let back = store.set_card_state(&card, CardState::Open, Some("limite de envios atingido")).unwrap();
    assert_eq!((back.state, back.error.as_deref()), (CardState::Open, Some("limite de envios atingido")));
    store.set_card_state(&card, CardState::Approved, None).unwrap();
    store.set_card_state(&card, CardState::Sent, None).unwrap();
    assert_eq!(store.set_card_state(&card, CardState::Open, None).unwrap_err().code, "assistant_card_not_dismissed", "a enviada não volta");
}

/// Outra resposta à mesma conversa nasceu durante o envio: a que não saiu não reabre ao lado dela.
#[test]
fn a_reply_that_did_not_leave_gives_way_to_a_newer_card() {
    let (_dir, store) = open();
    let old = propose(&store, ANA);
    store.set_card_state(&old, CardState::Approved, None).unwrap();
    let new = propose(&store, ANA);
    let back = store.set_card_state(&old, CardState::Open, Some("limite de envios atingido")).unwrap();
    assert_eq!((back.state, back.superseded_by.as_deref()), (CardState::Hidden, Some(new.as_str())));
    assert_eq!(store.card(&new).unwrap().state, CardState::Open);
}

#[test]
fn the_last_whatsapp_read_is_kept() {
    let (_dir, store) = open();
    assert_eq!(store.whatsapp_read_at().unwrap(), None);
    let read = at("2026-12-31T10:00:00Z");
    store.set_whatsapp_read_at(read).unwrap();
    assert_eq!(store.whatsapp_read_at().unwrap(), Some(read));
}

#[test]
fn a_chat_out_of_the_list_leaves_the_queue() {
    let now = at("2026-12-31T10:00:00Z");
    let (_dir, store) = open();
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(WhatsappNumber::Personal, ANA, "Ana", WatchMode::Notify)], now).unwrap();
    let marks = store.personal_marks(&[ANA.to_owned()], now).unwrap();
    let news = page(vec![message("A1", "2026-12-31T10:05:00Z", false, "text")]);
    store.personal_looked(ANA, &marks[0].1, &look(&news, &marks[0].1, at("2026-12-31T10:10:00Z"))).unwrap();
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
