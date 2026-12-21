//! Quem ainda não está na lista do número de agente: só o texto novo de outra pessoa numa conversa direta conta, e o
//! aceite grava no `/conta` só quem pediu.
use hangar_zap::{AgentAccount, ChatMessage};
use serde_json::{Value, json};

use crate::fake::fixture;

const STRANGER: &str = "5511999990077@s.whatsapp.net";

/// A mensagem do evento do zap (fixture `sse-mensagem.json`) como texto novo de quem não é a conta.
fn incoming() -> Value {
    let mut message = fixture("sse-mensagem.json");
    let fields = message.as_object_mut().expect("objeto");
    fields.insert("conversa".into(), json!(STRANGER));
    fields.insert("remetente".into(), json!(STRANGER));
    fields.insert("deMim".into(), json!(false));
    fields.insert("estado".into(), json!(""));
    fields.remove("reacoes");
    fields.remove("cita");
    message
}

fn read(value: Value) -> ChatMessage {
    serde_json::from_value(value).expect("mensagem do zap")
}

#[test]
fn only_a_new_direct_text_from_someone_else_counts() {
    let fresh = read(incoming());
    assert_eq!((fresh.at, fresh.state.as_str()), (1_796_655_660, ""), "a hora e o estado vêm do evento");
    assert!(fresh.is_new_direct_text(), "texto novo de outra pessoa");
    let changed = |key: &str, value: Value| {
        let mut message = incoming();
        message[key] = value;
        read(message)
    };
    let cases = [
        ("da própria conta", changed("deMim", json!(true))),
        ("editada", changed("editada", json!(true))),
        ("apagada", changed("apagada", json!(true))),
        ("com reação", changed("reacoes", json!([{"remetente": STRANGER, "emoji": "👍", "em": 1}]))),
        ("com voto", changed("votos", json!([{"votante": STRANGER, "opcoes": ["a"], "em": 1}]))),
        ("com estado de envio", changed("estado", json!("lida"))),
        ("áudio", changed("tipo", json!("audio"))),
        ("sem texto", changed("texto", json!("  "))),
        ("de grupo", changed("conversa", json!("120363000000000077@g.us"))),
        ("de @lid, que o zap não autoriza", changed("conversa", json!("123456789@lid"))),
    ];
    for (case, message) in cases {
        assert!(!message.is_new_direct_text(), "{case} não é pessoa nova");
    }
}

#[test]
fn the_accepted_contact_joins_the_list_alone() {
    let account: AgentAccount = serde_json::from_value(fixture("agente-configuracao.json")).expect("conta");
    assert!(account.allows("5511999990002@s.whatsapp.net"), "o dono");
    assert!(account.allows("5511999990012@s.whatsapp.net"), "o autorizado");
    assert!(!account.allows(STRANGER));
    let next = account.with_allowed(STRANGER).expect("entra na lista");
    assert_eq!(next.owner, account.owner);
    assert_eq!(next.groups, account.groups);
    let mut expected = account.allowed.clone();
    expected.push(STRANGER.to_owned());
    assert_eq!(next.allowed, expected, "só quem pediu entra, e ninguém sai");
    assert_eq!(account.with_allowed("5511999990012@s.whatsapp.net"), None, "quem já está não muda a lista");
    assert_eq!(account.with_allowed("120363000000000077@g.us"), None, "grupo não entra pelo aceite");
    assert_eq!(account.with_allowed("abc@s.whatsapp.net"), None);
}
