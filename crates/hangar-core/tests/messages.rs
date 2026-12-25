//! O que o servidor espera das frases do app (`messages/`). Fica aqui, e não no `hangar-server`, para uma
//! mudança só de texto não compilar o servidor no Portão.
use hangar_core::runtime_reply::{CLAUDE_MODE, CLAUDE_RELOAD, CLAUDE_RESUME};
use serde_json::Value;

fn locales() -> [(&'static str, Value); 2] {
    [
        ("pt", serde_json::from_str(include_str!("../../../messages/pt.json")).unwrap()),
        ("en", serde_json::from_str(include_str!("../../../messages/en.json")).unwrap()),
    ]
}

#[test]
fn every_claude_refusal_code_has_a_phrase() {
    for (locale, messages) in locales() {
        for (code, _) in [CLAUDE_MODE, CLAUDE_RELOAD, CLAUDE_RESUME] {
            assert!(messages[code].is_string(), "{code} sem frase em {locale}");
        }
    }
}

#[test]
fn share_texts_name_the_connect_entrance_too() {
    for (locale, messages) in locales() {
        for key in ["share_reach_failed_funnel", "erro_par_endereco_invalido", "native_par_placeholder"] {
            assert!(!messages[key].as_str().unwrap().contains("Funnel"), "{locale} {key}");
        }
        assert!(messages["erro_par_endereco_invalido"].as_str().unwrap().contains("hangar.dev.br"), "{locale}");
        assert!(!messages["native_par_placeholder"].as_str().unwrap().contains("ts.net"), "{locale}");
    }
}
