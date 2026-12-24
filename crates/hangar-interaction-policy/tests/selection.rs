use std::path::Path;

use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interaction_policy::selection::*;
use hangar_interactions::{
    ExpectedInteraction, InteractionBinding, InteractionKind, plugin_target,
};

const OP: &str = "OP";

fn golden() -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../backend/tests/fixtures/contract/session_write/control.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A resposta do ator no golden: `{disposition,payload}`, `!unknown` (resultado incerto), ou
/// `!erro: codigo: mensagem` (falha do runtime antes da entrega).
fn reply(v: &Value) -> Result<RuntimeReply, RuntimeError> {
    let text = v.as_str();
    if text == Some("!no_pending") {
        return Err(RuntimeError::new(
            "no_pending_permission",
            "nenhuma permissão pendente",
        ));
    }
    if text == Some("!unknown") {
        return Ok(RuntimeReply {
            operation_id: OP.into(),
            disposition: Disposition::Unknown,
            payload: json!({}),
        });
    }
    if let Some(text) = text {
        let (code, message) = text.trim_start_matches("!erro: ").split_once(": ").unwrap();
        return Err(RuntimeError::new(code, message));
    }
    Ok(RuntimeReply {
        operation_id: OP.into(),
        disposition: serde_json::from_value(v["disposition"].clone()).unwrap(),
        payload: v["payload"].clone(),
    })
}

/// O que o Rust recebe do ator: o `rust_reply` do caso, quando o Python decidiu antes de perguntar.
fn rust_reply(case: &Value) -> Result<RuntimeReply, RuntimeError> {
    reply(if case["rust_reply"].is_null() {
        &case["reply"]
    } else {
        &case["rust_reply"]
    })
}

/// O `detalhe` é o texto da falha de cada lado (Python e Rust escrevem diferente).
fn plain(mut body: Value) -> Value {
    if let Some(params) = body
        .pointer_mut("/detail/params")
        .and_then(Value::as_object_mut)
    {
        params.remove("detalhe");
    }
    body
}

fn check(name: &str, got: (StatusCode, Value), case: &Value) {
    let want = (
        case["expect"]["status"].as_u64().unwrap() as u16,
        plain(case["expect"]["body"].clone()),
    );
    assert_eq!((got.0.as_u16(), plain(got.1)), want, "{name}");
}

fn events(case: &Value) -> Vec<&str> {
    case["diary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap())
        .collect()
}

fn check_diary(name: &str, diary: &Option<(&'static str, String)>, case: &Value) {
    assert_eq!(
        diary.iter().map(|d| d.0).collect::<Vec<_>>(),
        events(case),
        "{name}: diário"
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
        check_diary(name, &diary, &case);
    }
}

#[test]
fn opencode_refusals_keep_their_own_code_instead_of_a_failure_to_answer() {
    for (code, status) in [
        ("opencode_answer_invalid", StatusCode::CONFLICT),
        ("erro_convidado_modo_permissao", StatusCode::FORBIDDEN),
    ] {
        let (answered, body) = select_headless_answer(&Err(RuntimeError::new(code, "motivo")));
        assert_eq!((answered, body["detail"]["code"].as_str()), (status, Some(code)));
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

#[test]
fn plan_interaction_accepts_both_terminal_plugin_and_headless_exit_plan_mode() {
    let make = |target, semantic| ExpectedInteraction {
        binding: InteractionBinding {
            key: "k".into(),
            conversation: "sid".into(),
            generation: 1,
        },
        target,
        interaction_id: "shown-1".into(),
        semantic,
        source_revision: None,
    };
    assert!(plan_interaction(
        &make(plugin_target(InteractionKind::Approval, "plan:toolu_1"), json!({})),
        false,
    ));
    assert!(plan_interaction(
        &make(
            hangar_interactions::native_target(InteractionKind::Approval, "sid", &json!("req-1")),
            json!({"tool_name": "ExitPlanMode"}),
        ),
        true,
    ));
    assert!(!plan_interaction(
        &make(
            hangar_interactions::native_target(InteractionKind::Approval, "sid", &json!("req-1")),
            json!({"tool_name": "ExitPlanMode"}),
        ),
        false,
    ));
    assert!(!plan_interaction(
        &make(
            hangar_interactions::native_target(InteractionKind::Approval, "sid", &json!("req-2")),
            json!({"tool_name": "Bash"}),
        ),
        true,
    ));

    let b = |s: &'static str| bytes::Bytes::from_static(s.as_bytes());
    assert_eq!(
        parse_option(&b(r#"{"option":2,"interaction_id":"p","text":"ajuste"}"#)),
        Some((2, Some("p".into()), Some("ajuste".into())))
    );
    assert_eq!(
        parse_option(&b(r#"{"option":3,"interaction_id":"p","text":"ajuste"}"#)),
        Some((3, Some("p".into()), Some("ajuste".into())))
    );
    assert_eq!(
        parse_option(&b(r#"{"option":1,"interaction_id":"p","text":"ajuste"}"#)),
        None
    );
    assert_eq!(
        parse_option(&b(r#"{"option":2,"interaction_id":"p","text":"   "}"#)),
        Some((2, Some("p".into()), None))
    );
}
