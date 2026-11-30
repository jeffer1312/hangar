use std::path::Path;

use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interaction_policy::answer::*;
use hangar_interactions::{
    ExpectedInteraction, InteractionBinding, InteractionError, InteractionKind, native_target,
};

fn binding() -> InteractionBinding {
    InteractionBinding {
        key: "k-s".into(),
        conversation: "sid".into(),
        generation: 1,
    }
}
fn expected(kind: InteractionKind) -> ExpectedInteraction {
    ExpectedInteraction {
        binding: binding(),
        target: native_target(kind, "sid", &json!(0)),
        interaction_id: "shown-a".into(),
        semantic: json!({}),
        source_revision: None,
    }
}
fn body(value: Value) -> Body {
    parse_body(&value.to_string().into()).unwrap()
}
fn option() -> Value {
    json!({"kind":"option","indices":[0],"labels":["first"]})
}

#[test]
fn chat_text_keeps_the_python_golden() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../backend/tests/fixtures/contract/session_write/askq_chat_text.json");
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(rows.len() >= 12);
    for row in rows {
        let questions: Vec<String> = row["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|q| q.as_str().unwrap().into())
            .collect();
        assert_eq!(
            chat_text(row["answers"].as_array().unwrap(), &questions),
            row["expect"].as_str().unwrap(),
            "{}",
            row["name"]
        );
    }
}

#[test]
fn terminal_plan_never_supplies_a_missing_public_id_from_the_pending_question() {
    let expected = expected(InteractionKind::Question);
    let missing = body(json!({"answers":[option()],"request_id":0}));
    let failed = terminal_plan(&missing, &expected, false).err().unwrap();
    assert_eq!(
        (failed.0, failed.1["detail"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("erro_interacao_sem_identidade"))
    );
    let old = body(json!({"answers":[option()],"interaction_id":"old"}));
    assert_eq!(
        terminal_plan(&old, &expected, false).err().unwrap().1["detail"]["code"],
        "erro_interacao_desatualizada"
    );
    let current = body(json!({"answers":[option()],"interaction_id":"shown-a"}));
    let Plan::Control(payload) = terminal_plan(&current, &expected, false).unwrap() else {
        panic!("controle")
    };
    assert_eq!(payload["interaction_id"], "shown-a");
    assert!(payload.get("request_id").is_none());
    let mut wrong_kind = expected.clone();
    wrong_kind.target.kind = InteractionKind::Approval;
    assert_eq!(
        terminal_plan(&current, &wrong_kind, false).err().unwrap().1["detail"]["code"],
        "erro_interacao_desatualizada"
    );
    assert_eq!(
        terminal_plan(&current, &expected, true).err().unwrap().1["detail"]["code"],
        "erro_terminal_aberto"
    );
}

/// A resposta livre do repasse (`type_index` = número de opções) passa pela rota em múltipla escolha, pelo plugin e
/// pelas teclas; quem digita é o motorista, que confere o rótulo "Type something" antes de escrever.
#[test]
fn terminal_plan_takes_the_relay_free_text_in_a_multi_select_question() {
    let relay = body(
        json!({"answers":[{"kind":"text","value":"Respondida pelo dono na filha f: a.","type_index":2}],"interaction_id":"shown-a"}),
    );
    let mut plugin = expected(InteractionKind::Question);
    plugin.target.request_key = "plugin:ask:1".into();
    plugin.semantic = json!({"questions":[{"question":"Quais?","multiSelect":true,"options":[{"label":"a"},{"label":"b"}]}]});
    for expected in [plugin, expected(InteractionKind::Question)] {
        let Plan::Control(payload) = terminal_plan(&relay, &expected, false).unwrap() else {
            panic!("controle")
        };
        assert_eq!(
            (
                payload["answers"][0]["kind"].as_str(),
                payload["answers"][0]["type_index"].as_i64()
            ),
            (Some("text"), Some(2))
        );
    }
}

/// Parágrafos: pelo plugin seguem inteiros (`\r\n` vira `\n`); digitados no terminal, inclusive no "Conversar", viram uma linha.
#[test]
fn terminal_plan_keeps_paragraphs_for_the_plugin_and_one_line_for_the_keys() {
    let text = |value: &str| json!({"kind":"text","value":value,"type_index":0});
    let mut plugin = expected(InteractionKind::Question);
    plugin.target.request_key = "plugin:ask:1".into();
    let answered =
        body(json!({"answers":[text("primeiro\r\nsegundo\rterceiro")],"interaction_id":"shown-a"}));
    let Plan::Control(payload) = terminal_plan(&answered, &plugin, false).unwrap() else {
        panic!("controle")
    };
    assert_eq!(
        payload["answers"][0]["value"],
        "primeiro\nsegundo\nterceiro"
    );
    let Plan::Control(payload) =
        terminal_plan(&answered, &expected(InteractionKind::Question), false).unwrap()
    else {
        panic!("controle")
    };
    assert_eq!(payload["answers"][0]["value"], "primeiro segundo terceiro");
    let chat = body(
        json!({"answers":[text("primeiro\nsegundo"),{"kind":"chat","chat_index":1}],"interaction_id":"shown-a"}),
    );
    let Plan::Chat(payload) =
        terminal_plan(&chat, &expected(InteractionKind::Question), false).unwrap()
    else {
        panic!("conversar")
    };
    assert_eq!(
        (
            payload["answers"][0]["value"].as_str(),
            payload["interaction_id"].as_str()
        ),
        (Some("primeiro segundo"), Some("shown-a"))
    );
}

#[test]
fn bodies_preserve_identity_and_native_zero_and_relay_only_normalization() {
    for invalid in [
        json!({"answers":[],"interaction_id":0}),
        json!({"answers":[],"interaction_id":true}),
        json!({"answers":[],"interaction_id":[],"request_id":0}),
        json!({"answers":[],"extra":1}),
        json!({"answers":[{"kind":"option","indices":["0"]}],"interaction_id":"old"}),
        json!({"answers":[],"request_id":1.5}),
        json!({"answers":[],"request_id":true}),
    ] {
        assert!(
            parse_body(&invalid.to_string().into()).is_none(),
            "{invalid}"
        );
    }
    let supplied = body(json!({"answers":[option()],"request_id":0,"interaction_id":"shown-a"}));
    assert_eq!(headless_command(&supplied)["request_id"], 0);
    assert_eq!(headless_command(&supplied)["interaction_id"], "shown-a");
    let wrong_native =
        body(json!({"answers":[option()],"request_id":"0","interaction_id":"shown-a"}));
    assert_eq!(
        terminal_plan(&wrong_native, &expected(InteractionKind::Question), false)
            .err()
            .unwrap()
            .1["detail"]["code"],
        "erro_interacao_desatualizada"
    );
}

#[test]
fn async_answer_delivery_preserves_the_explicit_checkbox_and_rejects_coercions() {
    let supplied = body(
        json!({"answers":[option()],"request_id":"async:t:q:0","interaction_id":"shown-a","steer":true}),
    );
    assert_eq!(headless_command(&supplied)["steer"], true);
    for invalid in [json!("true"), json!(1), Value::Null] {
        assert!(parse_body(&json!({"answers":[],"steer":invalid}).to_string().into()).is_none());
    }
}

#[test]
fn interaction_errors_keep_codes_and_unknown_never_becomes_success_or_not_sent() {
    for error in [
        InteractionError::Missing,
        InteractionError::Changed,
        InteractionError::Unavailable,
    ] {
        let failed = Err(RuntimeError::new(error.code(), error.message()));
        for answer in [
            control_answer(&failed),
            headless_answer(false, &failed),
            headless_answer(true, &failed),
        ] {
            assert_eq!(answer.0, error.status());
            assert_eq!(answer.1["detail"]["code"], error.code());
        }
    }
    let unknown = Ok(RuntimeReply {
        operation_id: "same-operation".into(),
        disposition: Disposition::Unknown,
        payload: json!({}),
    });
    for answer in [
        control_answer(&unknown),
        headless_answer(false, &unknown),
        headless_answer(true, &unknown),
    ] {
        assert_eq!(answer.1["detail"]["code"], "erro_sem_confirmacao_resposta");
        assert_ne!(answer.0, StatusCode::OK);
    }
    // Sem terminal nada é digitado: a frase é a do canal da CLI, não a do texto no pane.
    let headless = headless_answer(false, &unknown).1["detail"]["msg"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        headless.contains("A CLI não confirmou") && !headless.contains("por texto"),
        "{headless}"
    );
}

#[test]
fn text_fallback_answers_like_the_python() {
    let reply = |disposition, code: &str| -> Result<RuntimeReply, RuntimeError> {
        Ok(RuntimeReply {
            operation_id: "op".into(),
            disposition,
            payload: json!({"code":code}),
        })
    };
    // As teclas falharam e a resposta saiu por texto: 200 `fallback:true`.
    assert_eq!(
        control_answer(&reply(Disposition::Accepted, "answer_fallback_sent")),
        (StatusCode::OK, json!({"ok":true,"fallback":true}))
    );
    // O texto não saiu (o picker não fechou): nunca diz que respondeu.
    let (status, body) = control_answer(&reply(
        Disposition::Unknown,
        "answer_fallback_not_delivered",
    ));
    assert_eq!(
        (status, body["detail"]["code"].clone()),
        (StatusCode::CONFLICT, json!("erro_resposta_nao_entregue"))
    );
    let (status, body) = control_answer(&reply(Disposition::Unknown, "answer_fallback_unproved"));
    assert_eq!(
        (status, body["detail"]["code"].clone()),
        (StatusCode::CONFLICT, json!("erro_drive_fallback_falhou"))
    );
    // Texto da reserva: "pergunta → resposta", sem a linha do "conversar".
    let answers = vec![
        json!({"kind":"option","labels":["Sim"]}),
        json!({"kind":"text","value":"azul"}),
        json!({"kind":"chat"}),
    ];
    assert_eq!(
        fallback_text(&answers, &["Q1".into(), "Q2".into(), "Q3".into()]),
        "Respondendo as perguntas (o seletor de opções falhou, vai por texto):\n- Q1 → Sim\n- Q2 → azul"
    );
    assert_eq!(fallback_text(&[json!({"kind":"chat"})], &[]), "");
}

#[test]
fn invalid_codex_answer_is_a_bad_answer_not_a_send_failure() {
    // Como o `ValueError` do Python: resposta vazia, fora das opções ou de pergunta já respondida é 409
    // `erro_codex_resposta_invalida`; o 503 fica para o envio que falhou.
    let invalid = Err(RuntimeError::new(
        hangar_interaction_policy::reply::INVALID_ANSWER,
        "resposta vazia",
    ));
    let (status, body) = headless_answer(true, &invalid);
    assert_eq!(
        (status, body["detail"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("erro_codex_resposta_invalida"))
    );
    let (status, body) = headless_answer(
        true,
        &Err(RuntimeError::new(
            "codex_command",
            "runtime sem terminal indisponível",
        )),
    );
    assert_eq!(
        (status, body["detail"]["code"].as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("erro_codex_resposta_envio")
        )
    );
}
