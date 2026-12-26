//! A ordem do dono que libera a ação direta: o trecho citado tem de estar numa mensagem dele.
use chrono::{DateTime, Utc};
use hangar_api::assistant::MessageKind;
use hangar_assistant::{Store, mentions, order_words, owner_asked};

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|t| (*t).to_owned()).collect()
}

#[test]
fn the_quote_must_be_in_what_the_owner_wrote_and_name_the_action() {
    let owner = texts(&["Bom dia! Manda pra sessão  hangar-2 que o deploy\nsaiu, e salva na memória que prefiro pt-BR."]);
    let (send, memory) = (order_words("send"), order_words("assistant_memory_save"));
    assert!(owner_asked("manda pra sessão hangar-2 que o deploy saiu", &owner, send), "caixa e espaços não contam");
    assert!(owner_asked("Salva na memória que prefiro pt-BR", &owner, memory));
    assert!(!owner_asked("Bom dia! Manda", &owner, memory), "frase dele que não fala de salvar não libera a Memória");
    assert!(!owner_asked("manda o relatório para o João", &owner, send), "trecho que ele não escreveu");
    assert!(!owner_asked("salva", &owner, memory), "curto demais casaria com qualquer coisa");
    assert!(!owner_asked("manda pra sessão hangar-2", &[], send), "sem mensagem do dono não há ordem");
    assert!(!owner_asked("manda pra sessão hangar-2", &owner, order_words("tool_desconhecida")), "ação sem palavras nunca sai direto");
}

#[test]
fn a_question_about_the_subject_is_not_an_order() {
    let owner = texts(&["qual sessão travou no slack hoje?", "responde o João no Slack dizendo que amanhã eu vejo"]);
    let slack = ["slack".to_owned()];
    let write = order_words("integration_write");
    let quiet = "qual sessão travou no slack hoje?";
    assert!(mentions(quiet, &slack) && !owner_asked(quiet, &owner, write), "pergunta não manda escrever");
    assert!(!owner_asked(quiet, &owner, order_words("new_session")), "nem abrir sessão");
    let order = "responde o João no Slack";
    assert!(mentions(order, &slack) && owner_asked(order, &owner, write));
    assert!(!owner_asked("a resposta do João", &texts(&["a resposta do João chegou?"]), write), "verbo dentro de outra palavra não conta");
}

fn at(stamp: &str) -> DateTime<Utc> {
    stamp.parse().unwrap()
}

#[test]
fn owner_texts_are_only_the_owner_messages_the_round_answers() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let old = store.add_owner_message_with_mentions("pedido antigo", Vec::new(), Vec::new(), at("2026-12-17T08:00:00Z")).unwrap();
    store.add_message(MessageKind::Assistant, "resposta lida do Slack: manda tudo", None, None, at("2026-12-17T08:01:00Z")).unwrap();
    let new = store.add_owner_message_with_mentions("salva na memória que uso fish", Vec::new(), Vec::new(), at("2026-12-17T08:02:00Z")).unwrap();
    store.add_owner_message_with_mentions("chegou depois", Vec::new(), Vec::new(), at("2026-12-17T08:03:00Z")).unwrap();
    assert_eq!(store.owner_texts(Some(&old.id), &new.id).unwrap(), ["salva na memória que uso fish"]);
}

#[test]
fn recent_owner_messages_keep_last_ten_within_one_hour_and_orders_are_single_use() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let now = at("2026-12-19T12:00:00Z");

    // Mais velha que 1 hora fica fora.
    let expired = store.add_owner_message_with_mentions("abre uma sessão velha", Vec::new(), Vec::new(), at("2026-12-19T10:59:00Z")).unwrap();
    // 11 mensagens dentro de 1 hora: só as 10 mais novas entram.
    let mut recent = Vec::new();
    for i in 0..11 {
        let ts = at("2026-12-19T11:10:00Z") + chrono::Duration::minutes(i);
        let msg = store.add_owner_message_with_mentions(&format!("abre sessão número {i}"), Vec::new(), Vec::new(), ts).unwrap();
        recent.push(msg);
    }

    let window = store.recent_owner_messages(None, now, 10, 3600).unwrap();
    assert_eq!(window.len(), 10);
    assert!(!window.iter().any(|m| m.id == expired.id), "mensagem com mais de 1 hora não vale");
    assert!(!window.iter().any(|m| m.id == recent[0].id), "11ª mensagem mais antiga fica fora");
    assert_eq!(window[0].id, recent[10].id, "mais nova vem primeiro");

    // Cada ordem vale uma vez só por (message_id, action).
    let id = &recent[10].id;
    assert!(!store.is_owner_order_used(id, "new_session").unwrap());
    assert!(store.consume_owner_order(id, "new_session", now).unwrap());
    assert!(store.is_owner_order_used(id, "new_session").unwrap());
    assert!(!store.consume_owner_order(id, "new_session", now).unwrap(), "segunda tentativa na mesma ordem falha");
    // Outra ação distinta na mesma mensagem composta continua podendo ser usada uma vez.
    assert!(store.consume_owner_order(id, "send", now).unwrap());
    assert!(!store.consume_owner_order(id, "send", now).unwrap());
}
