use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interaction_policy::selection::*;
use hangar_interactions::{
    ExpectedInteraction, InteractionBinding, InteractionKind, plugin_target,
};

fn golden() -> Vec<Value> {
    let cases = include_str!("../../../backend/tests/fixtures/contract/session_write/control.json");
    serde_json::from_str(cases).unwrap()
}

fn rust_reply(case: &Value) -> Result<RuntimeReply, RuntimeError> {
    let reply = &case["reply"];
    if let Some(failure) = reply.as_str() {
        let (code, message) = failure
            .strip_prefix("!erro: ")
            .unwrap()
            .split_once(": ")
            .unwrap();
        return Err(RuntimeError::new(code, message));
    }
    Ok(RuntimeReply {
        operation_id: "OP".into(),
        disposition: serde_json::from_value(reply["disposition"].clone()).unwrap(),
        payload: reply["payload"].clone(),
    })
}

fn check(name: &str, got: (StatusCode, Value), case: &Value) {
    assert_eq!(
        json!({"status": got.0.as_u16(), "body": got.1}),
        case["expect"],
        "{name}"
    );
}

#[test]
fn selection_plan_uses_the_supplied_target_not_the_first_pending_question() {
    let mut expected = ExpectedInteraction {
        binding: InteractionBinding {
            key: "k".into(),
            conversation: "sid".into(),
            generation: 1,
        },
        target: plugin_target(InteractionKind::Approval, "perm:a"),
        interaction_id: "shown-a".into(),
        semantic: json!({}),
        source_revision: Some("a".into()),
    };
    assert_eq!(
        select_plan(&expected, 1, true).unwrap(),
        json!({"option":1,"interaction_id":"shown-a"})
    );
    assert!(select_plan(&expected, 3, false).is_err());
    expected.target = plugin_target(InteractionKind::Question, "ask:a");
    assert_eq!(
        select_plan(&expected, 1, false).unwrap_err().1["detail"]["code"],
        "erro_interacao_desatualizada"
    );
    expected.target.kind = InteractionKind::Menu;
    assert_eq!(
        select_plan(&expected, 1, true).unwrap_err().1["detail"]["code"],
        "erro_terminal_aberto"
    );
    assert_eq!(
        select_plan(&expected, 2, false).unwrap()["interaction_id"],
        "shown-a"
    );
}

#[test]
fn select_that_the_actor_refused_is_the_drive_error_of_python() {
    let case = golden()
        .into_iter()
        .find(|c| c["name"] == "select_refused")
        .unwrap();
    let (answer, diary) = select_terminal_answer(&rust_reply(&case));
    check("select_refused", answer, &case);
    assert_eq!(diary.map(|d| d.0), Some("opcao.nao_convergiu"));
}

#[test]
fn submit_answers_match_the_python_golden() {
    for case in golden()
        .into_iter()
        .filter(|c| c["route"] == "select_submit")
    {
        let name = case["name"].as_str().unwrap();
        if case["panel_open"].as_bool().unwrap() {
            check(name, panel_open_refusal(), &case);
            continue;
        }
        let sent = rust_reply(&case);
        let (answer, diary) = submit_answer(&sent);
        if sent
            .as_ref()
            .is_ok_and(|reply| reply.disposition == Disposition::Unknown)
        {
            assert_eq!(answer.1["detail"]["code"], "erro_sem_confirmacao_resposta");
            continue;
        }
        check(name, answer, &case);
        let events: Vec<_> = diary.iter().map(|(event, _)| *event).collect();
        assert_eq!(json!(events), case["diary"], "{name}");
    }
}

#[test]
fn invalid_codex_option_is_a_bad_answer_not_a_failure_to_answer() {
    let invalid = Err(RuntimeError::new(
        hangar_interaction_policy::reply::INVALID_ANSWER,
        "opção inválida",
    ));
    let (status, body) = select_headless_answer(&invalid);
    assert_eq!(
        (status, body["detail"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("erro_codex_resposta_invalida"))
    );
    let (status, _) = select_headless_answer(&Err(RuntimeError::new(
        "codex_command",
        "runtime sem terminal indisponível",
    )));
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "falha de envio continua 503"
    );
}
