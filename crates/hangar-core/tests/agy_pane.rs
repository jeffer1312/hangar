//! A tela do `agy` capturada de verdade (agy 1.5.15, 23/11/2026).
use hangar_core::terminal_state::{AGY_TERMS_OPTIONS, AgyQuestion, AgyTerms, AgyTermsFocus, AgyTermsKey, agy_analyze, agy_login_screen, agy_onboarding_list, agy_question, agy_terms, agy_terms_key};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy").join(name)).unwrap()
}

#[test]
fn the_permission_prompt_is_a_question_with_its_four_options() {
    let analysis = agy_analyze(&fixture("permission.txt"));
    assert_eq!(analysis.state, "awaiting_input");
    let question = analysis.question.unwrap();
    assert!(question.starts_with("Run this command?"), "{question}");
    assert!(question.contains("rm -rf /tmp/agy-prova/apagar-me3"), "{question}");
    let options = analysis.options.unwrap();
    assert_eq!(options.len(), 4);
    assert_eq!(options[0], "Yes, run command");
    assert_eq!(options[3], "No, cancel");
}

#[test]
fn a_running_command_is_working_with_the_spinner_label() {
    let analysis = agy_analyze(&fixture("working.txt"));
    assert_eq!(analysis.state, "working");
    assert_eq!(analysis.label.as_deref(), Some("Running command..."));
}

#[test]
fn the_idle_footer_is_idle() {
    let analysis = agy_analyze(&fixture("idle.txt"));
    assert_eq!(analysis.state, "idle");
    assert!(analysis.options.is_none());
}

// Os rodapés abaixo são os medidos no agy 1.5.15; o resto da tela é o de `idle.txt`.
use hangar_core::terminal_state::{agy_footer, agy_model_key, agy_model_set};

#[test]
fn the_footer_gives_the_mode_in_claude_names_and_the_model() {
    for (name, mode, model, effort) in [
        ("idle.txt", "auto", "Gemini 3.8 Flash", "low"),
        ("working.txt", "auto", "Gemini 3.8 Flash", "low"),
        ("footer_plan.txt", "plan", "Gemini 4 Neon", "medium"),
        ("footer_accept_edits.txt", "acceptEdits", "Gemini 4 Neon", "medium"),
        ("draft.txt", "auto", "Gemini 4 Neon", "low"),
    ] {
        let footer = agy_footer(&fixture(name)).unwrap_or_else(|| panic!("{name}: sem rodapé"));
        assert_eq!((footer.mode, footer.model.as_str(), footer.effort.as_deref()), (Some(mode), model, Some(effort)), "{name}");
    }
}

/// O modo padrão (o que pergunta) não tem rótulo: é o `manual`, inclusive com o pedido de permissão aberto.
#[test]
fn the_footer_without_a_label_is_the_default_mode() {
    for name in ["footer_default.txt", "permission.txt"] {
        assert_eq!(agy_footer(&fixture(name)).and_then(|footer| footer.mode), Some("manual"), "{name}");
    }
}

#[test]
fn an_unknown_label_is_no_mode_and_a_line_without_the_separator_is_no_footer() {
    let footer = agy_footer("texto\n? for shortcuts      yolo · Gemini 4 Neon · high\n").unwrap();
    assert_eq!((footer.mode, footer.model.as_str()), (None, "Gemini 4 Neon"));
    assert_eq!(agy_footer("texto\nRode Isto Agora\n"), None);
    assert_eq!(agy_footer("x · y · z · w\n"), None);
    assert_eq!(agy_footer(""), None);
}

#[test]
fn the_footer_model_is_compared_with_the_agy_ids() {
    let footer = agy_footer(&fixture("footer_plan.txt")).unwrap();
    assert_eq!(footer.model_id(), "gemini-4-neon-medium");
    assert!(footer.is_model("gemini-4-neon-medium"));
    assert!(!footer.is_model("gemini-4-neon-low"));
    let flash = agy_footer(&fixture("idle.txt")).unwrap();
    assert!(flash.is_model("gemini-3.8-flash-low") && flash.is_model("gemini-3-8-flash-low"));
    assert_eq!(agy_model_key(" Gemini 4_Neon "), "gemini-4-neon");
}

#[test]
fn the_model_set_line_is_read_from_the_screen() {
    assert_eq!(agy_model_set(&fixture("model_set.txt")), ["Gemini 4 Neon (Medium)"]);
    assert!(agy_model_set(&fixture("idle.txt")).is_empty());
}

/// A dica do modo na caixa vazia e o rodapé não mudam o estado: parado continua parado.
#[test]
fn the_mode_hint_and_footers_keep_the_idle_state() {
    for name in ["footer_plan.txt", "footer_accept_edits.txt", "footer_default.txt", "model_set.txt"] {
        assert_eq!(agy_analyze(&fixture(name)).state, "idle", "{name}");
    }
}

/// A tela dos Termos do Google no primeiro uso da conta (agy 1.5.16, HOME vazio, 24/11/2026; nada foi aceito).
#[test]
fn the_terms_screen_is_a_question_and_the_hangar_reads_the_checkbox_and_the_focus() {
    let analysis = agy_analyze(&fixture("terms.txt"));
    assert_eq!(analysis.state, "awaiting_input");
    let question = analysis.question.unwrap();
    assert!(question.starts_with("Terms of Service & Data Use\nAI coding agents are known"), "{question}");
    assert!(question.contains("[x] Yes, I agree to help improve Antigravity CLI"), "{question}");
    assert!(question.contains("https://antigravity.google/terms"), "{question}");
    assert_eq!(analysis.options.unwrap(), AGY_TERMS_OPTIONS);
    assert_eq!(agy_terms(&fixture("terms.txt")), Some(AgyTerms { checked: true, focus: AgyTermsFocus::Checkbox }));
    // O foco no Done foi medido na mesma tela (setas, sem Enter).
    assert_eq!(agy_terms(&fixture("terms-done.txt")), Some(AgyTerms { checked: true, focus: AgyTermsFocus::Done }));
    assert_eq!(agy_terms(&fixture("idle.txt")), None);
    assert_eq!(agy_terms(&fixture("permission.txt")), None);
}

#[test]
fn agy_question_separates_ask_question_from_permissions_and_extracts_other() {
    assert_eq!(agy_question(&fixture("permission.txt")), None);
    assert_eq!(agy_question(&fixture("terms.txt")), None);
    assert_eq!(agy_question(&fixture("onboarding-colors.txt")), None);
    assert_eq!(agy_question("Qual?\n> 4. A\n  5. B\n  6. Other\n\n  ↑/↓ Navigate · Enter Select\n"), None, "lista rolada");
    assert_eq!(agy_question("Qual?\n> 1. A\n  3. B\n  4. Other\n\n  ↑/↓ Navigate · Enter Select\n"), None, "numeração com buraco");
    let allow = agy_question("Allow the cache to be cleared?\n> 1. Yes\n  2. No, cancel\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n");
    assert_eq!(allow.map(|q| q.options), Some(vec!["Yes".to_owned(), "No, cancel".to_owned()]), "título com Allow sem o marcador é pergunta");
    let wrapped = agy_question("saída anterior\n\nWhich database should we use for the audit logs\nin production?\n> 1. Postgres\n  2. SQLite\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n");
    assert_eq!(wrapped.map(|q| q.question).as_deref(), Some("Which database should we use for the audit logs in production?"));

    let single = "Requesting permission for:\n  old command\n────────────────────\nQual banco de dados prefere?\n> 1. (Recommended) Postgres\n  2. SQLite\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    assert_eq!(agy_question(single), Some(AgyQuestion {
        question: "Qual banco de dados prefere?".into(),
        options: vec!["(Recommended) Postgres".into(), "SQLite".into()],
        checked: vec![false, false],
        other_option: Some(3),
        multi_select: false,
    }));

    let multi = "Quais módulos incluir?\n> 1. [x] Backend\n  2. [ ] Frontend\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle · Enter Submit\n";
    assert_eq!(agy_question(multi), Some(AgyQuestion {
        question: "Quais módulos incluir?".into(),
        options: vec!["Backend".into(), "Frontend".into()],
        checked: vec![true, false],
        other_option: Some(3),
        multi_select: true,
    }));

    // Captura real do agy: a opção de texto livre é "Write-in..." e há o cabeçalho "Question" acima do separador.
    let write_in = "Question\n────────────────────────────────────────────────────────────\n\nQuestion 1/2: Quantos Story Points gravar na PM-19474?\n\n> 1. 2 (Recomendado)\n  2. 1\n  3. 3\n  4. 5\n  5. Write-in...\n\n  ↑/↓ Navigate · → Next · enter Select · esc Skip\n";
    assert_eq!(agy_question(write_in), Some(AgyQuestion {
        question: "Question 1/2: Quantos Story Points gravar na PM-19474?".into(),
        options: vec!["2 (Recomendado)".into(), "1".into(), "3".into(), "5".into()],
        checked: vec![false, false, false, false],
        other_option: Some(5),
        multi_select: false,
    }));

    // Banner "Question" acima do separador identifica pergunta mesmo sem opção Write-in/Other.
    let banner_only = "Question\n────────────────────\n\nContinuar com o plano?\n\n> 1. Sim\n  2. Não\n\n  ↑/↓ Navigate · enter Select\n";
    assert_eq!(agy_question(banner_only), Some(AgyQuestion {
        question: "Continuar com o plano?".into(),
        options: vec!["Sim".into(), "Não".into()],
        checked: vec![false, false],
        other_option: None,
        multi_select: false,
    }));

    // Um banner "Question" antigo no scrollback não pode contaminar um menu comum sem separador próprio,
    // mesmo quando o menu novo começa colado ao rodapé do menu anterior sem linha em branco.
    let stale_banner_in_scrollback = "Question\n────────────────────\n\nPergunta anterior?\nRespondida.\n\nChoose a model\n\n> 1. Fast\n  2. Pro\n\n  ↑/↓ Navigate · enter Select\n";
    assert_eq!(agy_question(stale_banner_in_scrollback), None);
    let stale_banner_no_blank = "Question\n────────────────────\nPergunta anterior?\n> 1. Sim\n  2. Não\n  ↑/↓ Navigate · enter Select\nChoose a model\n> 1. Fast\n  2. Pro\n  ↑/↓ Navigate · enter Select\n";
    assert_eq!(agy_question(stale_banner_no_blank), None);
}

/// Antes dos Termos, o primeiro uso pede o esquema de cores: as opções vêm da coluna da esquerda, sem a amostra.
#[test]
fn the_color_scheme_screen_of_the_first_use_is_a_question_too() {
    let (title, options, cursor) = agy_onboarding_list(&fixture("onboarding-colors.txt")).unwrap();
    assert_eq!(title, "Choose your color scheme:");
    assert_eq!(options.first().map(String::as_str), Some("terminal"));
    assert_eq!(options.last().map(String::as_str), Some("tokyo night"));
    assert_eq!(options.len(), 8);
    assert_eq!(cursor, 0);
    let analysis = agy_analyze(&fixture("onboarding-colors.txt"));
    assert_eq!((analysis.state.as_str(), analysis.options.map(|o| o.len())), ("awaiting_input", Some(8)));
    assert_eq!(agy_onboarding_list(&fixture("terms.txt")), None);
    // Marcadores fora de ordem numa conversa: nada de pânico, e não é a tela.
    assert_eq!(agy_onboarding_list("[Next]\nChoose your color scheme:\n"), None);
    agy_analyze("[Next]\nChoose your color scheme:\n");
}

/// A tecla de cada volta, por caixa, foco e opção tocada: 1 = Done com a caixa marcada, 2 = Done desmarcada, 3 = Previous.
#[test]
fn the_terms_key_fixes_the_checkbox_first_and_then_walks_to_the_button() {
    use AgyTermsFocus::{Checkbox, Done, Previous};
    use AgyTermsKey::{Down, Enter, Left, Right, Up};
    for (option, checked, focus, key) in [
        (1, true, Checkbox, Down), (1, true, Previous, Right), (1, true, Done, Enter),
        (1, false, Checkbox, Enter), (1, false, Previous, Up), (1, false, Done, Up),
        (2, false, Checkbox, Down), (2, false, Previous, Right), (2, false, Done, Enter),
        (2, true, Checkbox, Enter), (2, true, Previous, Up), (2, true, Done, Up),
        (3, true, Checkbox, Down), (3, true, Previous, Enter), (3, true, Done, Left),
        (3, false, Checkbox, Down), (3, false, Previous, Enter), (3, false, Done, Left),
    ] {
        assert_eq!(agy_terms_key(AgyTerms { checked, focus }, option), Some(key), "opção {option}, caixa {checked}, foco {focus:?}");
    }
    for option in [0, 4] {
        assert_eq!(agy_terms_key(AgyTerms { checked: true, focus: Checkbox }, option), None, "opção {option}");
    }
}

/// A tela de entrar do agy sem login.
#[test]
fn the_login_screen_is_recognized_and_the_first_use_screens_are_not() {
    assert!(agy_login_screen(&fixture("login.txt")));
    for name in ["terms.txt", "terms-done.txt", "onboarding-colors.txt", "idle.txt", "permission.txt"] {
        assert!(!agy_login_screen(&fixture(name)), "{name}");
    }
}

// Capturas reais do agy 1.5.28 (11/12/2026), pane de 60 colunas: a opção longa quebra sem recuo.
#[test]
fn agy_question_joins_options_that_wrap_without_indentation() {
    assert_eq!(agy_question(&fixture("question-wrapped.txt")), Some(AgyQuestion {
        question: "Question 1/2: Dois túneis salvos do mesmo analista podem usar a mesma porta local?".into(),
        options: vec![
            "(Recomendado) Permitir porta local repetida entre túneis manuais, mas impedir conflito entre dois túneis automáticos ou ligados ao mesmo tempo".into(),
            "Porta local única por analista entre todos os túneis salvos, cada túnel com sua porta exclusiva".into(),
        ],
        checked: vec![false, false],
        other_option: Some(3),
        multi_select: false,
    }));
    let second = agy_question(&fixture("question-multi-step2.txt")).expect("segunda etapa");
    assert_eq!((second.question.as_str(), second.options.len(), second.multi_select, second.other_option),
        ("Question 2/2: Frutas?", 3, true, Some(4)));
}
