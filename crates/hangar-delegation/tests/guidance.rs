//! A linha que abre o primeiro prompt da filha ligada. A marca nas superfícies do pai é conferida no
//! `hangar-server` (`tests/it/delegation_guidance.rs`): elas moram em crates acima deste, e só lá a
//! seleção do CI por dependentes alcança a mudança delas.
use hangar_delegation::guidance::{child_prefix, unlinked_notice, with_child_prefix_for, without_child_prefix, CHILD};

/// Os apps reconhecem a linha pelos mesmos casos: mudou o texto aqui, o arquivo muda e os testes deles dizem se ainda leem.
#[test]
fn guidance_child_line_matches_the_cases_the_apps_read() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../packages/core/src/childRequest.fixtures.json")).unwrap();
    for case in &cases {
        let message = case["message"].as_str().unwrap();
        match (case["parent"].as_str(), case["request"].as_str()) {
            (Some(parent), Some(request)) => assert_eq!(with_child_prefix_for(parent, request, case["verified"] == true), message),
            _ => assert_eq!(without_child_prefix(message), message),
        }
    }
}

#[test]
fn guidance_child_prefix_is_one_line_naming_the_parent() {
    let line = child_prefix("hangar-pai");
    assert!(line.contains("'hangar-pai'"), "{line}");
    assert!(line.ends_with(CHILD), "{line}");
    assert!(!line.contains('\n'), "{line}");
}

#[test]
fn guidance_without_child_prefix_leaves_only_the_request() {
    assert_eq!(without_child_prefix(&format!("{} faz a busca", child_prefix("hangar-pai"))), "faz a busca");
    assert_eq!(without_child_prefix("faz a busca"), "faz a busca");
    // Começo parecido sem a linha inteira não é a linha: o texto fica como veio.
    let lookalike = "Você é filha ligada de 'x': outra coisa";
    assert_eq!(without_child_prefix(lookalike), lookalike);
}

#[test]
fn guidance_unlinked_notice_tells_the_child_to_send_the_answer_by_hand() {
    let refused = unlinked_notice("hangar-pai", false);
    assert!(!refused.starts_with("[painel:") && refused.contains("não foi feita") && refused.contains("hangar-send hangar-pai"), "{refused}");
    assert!(unlinked_notice("hangar-pai", true).contains("não se confirmou"));
    assert!(!refused.contains('\n'), "{refused}");
}
