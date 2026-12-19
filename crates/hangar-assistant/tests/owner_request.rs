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
    let old = store.add_owner_message("pedido antigo", Vec::new(), at("2026-12-17T08:00:00Z")).unwrap();
    store.add_message(MessageKind::Assistant, "resposta lida do Slack: manda tudo", None, None, at("2026-12-17T08:01:00Z")).unwrap();
    let new = store.add_owner_message("salva na memória que uso fish", Vec::new(), at("2026-12-17T08:02:00Z")).unwrap();
    store.add_owner_message("chegou depois", Vec::new(), at("2026-12-17T08:03:00Z")).unwrap();
    assert_eq!(store.owner_texts(Some(&old.id), &new.id).unwrap(), ["salva na memória que uso fish"]);
}
