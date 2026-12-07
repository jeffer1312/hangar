//! Ciclo de modo do Antigravity pelo rodapé, com telas medidas.
use super::drive::control;
use super::{OtherFrame, OtherIo, OtherTarget, OtherWriteGuard};
use hangar_interactions::InteractionStore;
use hangar_core::runtime_reply::{Disposition as RuntimeDisposition, RuntimeError, RuntimeReply};
use serde_json::{Value, json};
use futures_util::future::BoxFuture;
use std::{collections::VecDeque, sync::Mutex};

fn screen(name: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-core/tests/fixtures/agy").join(name)).unwrap()
}
/// Devolve as telas em ordem e repete a última; guarda as teclas.
struct Screens { frames: Mutex<VecDeque<String>>, keys: Mutex<Vec<String>>, modes: Mutex<VecDeque<String>> }
impl Screens {
    fn new(names: &[&str]) -> Self {
        Self { frames: Mutex::new(names.iter().map(|name| screen(name)).collect()), keys: Mutex::default(), modes: Mutex::default() }
    }
    fn with_modes(self, modes: &[&str]) -> Self {
        *self.modes.lock().unwrap() = modes.iter().map(|mode| (*mode).to_owned()).collect();
        self
    }
    fn keys(&self) -> Vec<String> { self.keys.lock().unwrap().clone() }
    fn texts(texts: &[&str]) -> Self {
        Self { frames: Mutex::new(texts.iter().map(|text| (*text).to_owned()).collect()), keys: Mutex::default(), modes: Mutex::default() }
    }
}
impl OtherIo for Screens {
    fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> { Box::pin(async { Ok(true) }) }
    fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
        Box::pin(async {
            let mut frames = self.frames.lock().unwrap();
            let text = if frames.len() > 1 { frames.pop_front().unwrap() } else { frames.front().cloned().unwrap_or_default() };
            Ok(OtherFrame { text, typed: None, styled: None, editor: None })
        })
    }
    fn write<'a>(&'a self, _: &'a OtherTarget, value: &'a str, _: bool, _: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(async move { self.keys.lock().unwrap().push(value.to_owned()); Ok(()) })
    }
    fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
        Box::pin(async {
            let mut modes = self.modes.lock().unwrap();
            Ok(if modes.len() > 1 { modes.pop_front() } else { modes.front().cloned() })
        })
    }
    fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
}
fn target() -> OtherTarget {
    let mut target = super::drive_tests::target(std::path::Path::new("home"));
    target.provider = hangar_transcript::Provider::Antigravity;
    target
}
async fn run(io: &Screens, kind: &str, payload: Value) -> RuntimeReply {
    let store = InteractionStore::default();
    control(&target(), io, &store, "op", kind, &payload, None).await.unwrap().reply
}

#[tokio::test(start_paused = true)]
async fn the_modes_read_comes_from_the_footer_in_the_cycle_order() {
    let io = Screens::new(&["footer_default.txt"]);
    let reply = run(&io, "permission_modes", json!({"probe": false})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted);
    assert_eq!(reply.payload["current"], "manual");
    assert_eq!(reply.payload["modes"], json!(["auto", "plan", "manual", "acceptEdits", "bypassPermissions"]));
    assert!(io.keys().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_switch_presses_shift_tab_until_the_footer_shows_the_mode() {
    let io = Screens::new(&["idle.txt", "footer_plan.txt", "footer_default.txt", "footer_accept_edits.txt"]);
    let reply = run(&io, "set_permission_mode", json!({"mode": "acceptEdits"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["current"], "acceptEdits");
    assert_eq!(io.keys(), ["BTab", "BTab", "BTab"]);
}

/// Sem rodapé novo depois da tecla, outra tecla giraria às cegas: a resposta é incerta.
#[tokio::test(start_paused = true)]
async fn a_key_without_a_new_footer_stops_uncertain() {
    let io = Screens::new(&["idle.txt"]);
    let reply = run(&io, "set_permission_mode", json!({"mode": "plan"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Unknown);
    assert_eq!(reply.payload["error_code"], "permission_key_timeout");
    assert_eq!(io.keys(), ["BTab"]);
}

#[tokio::test(start_paused = true)]
async fn draft_turn_menu_and_bypass_are_refused_without_a_key() {
    for (name, mode, code) in [
        ("draft.txt", "plan", "erro_caixa_com_rascunho"),
        ("working.txt", "plan", "erro_sessao_trabalhando"),
        ("permission.txt", "plan", "permission_menu_open"),
        ("idle.txt", "bypassPermissions", "erro_permissao_so_na_abertura"),
        ("idle.txt", "dontAsk", "erro_permissao_invalida"),
    ] {
        let io = Screens::new(&[name]);
        let reply = run(&io, "set_permission_mode", json!({"mode": mode})).await;
        assert_eq!((reply.disposition, reply.payload["error_code"].as_str()), (RuntimeDisposition::Rejected, Some(code)), "{name}");
        assert!(io.keys().is_empty(), "{name}");
    }
}

/// Entrar ou sair do bypass reabre o pane pela rota: aqui só a tela é conferida, sem tecla.
#[tokio::test(start_paused = true)]
async fn the_bypass_reopen_check_refuses_a_draft_and_presses_nothing() {
    for (name, mode, code) in [
        ("draft.txt", "bypassPermissions", Some("erro_caixa_com_rascunho")),
        ("working.txt", "plan", Some("erro_sessao_trabalhando")),
        ("permission.txt", "bypassPermissions", Some("permission_menu_open")),
        ("idle.txt", "bypassPermissions", None),
        ("idle.txt", "auto", None),
    ] {
        let io = Screens::new(&[name]);
        let reply = run(&io, "set_permission_mode", json!({"mode": mode, "reopen": true})).await;
        match code {
            Some(code) => assert_eq!((reply.disposition, reply.payload["error_code"].as_str()), (RuntimeDisposition::Rejected, Some(code)), "{name}"),
            None => assert_eq!((reply.disposition, reply.payload["requires_reopen"].as_bool()), (RuntimeDisposition::Accepted, Some(true)), "{name}"),
        }
        assert!(io.keys().is_empty(), "{name}");
    }
}

/// Os Termos do Google: o Hangar só aperta as teclas da opção que a pessoa tocou, relendo a tela a cada uma.
#[tokio::test(start_paused = true)]
async fn the_terms_card_unchecks_the_data_box_and_presses_done_only_for_the_chosen_option() {
    let io = Screens::new(&["terms.txt", "terms.txt", "terms-unchecked.txt", "terms-unchecked-previous.txt", "terms-unchecked-done.txt", "idle.txt"]);
    let store = InteractionStore::default();
    let target = target();
    let binding = hangar_interactions::InteractionBinding { key: target.key.clone(), conversation: target.binding.conversation.clone(), generation: target.generation };
    store.bind(&binding).unwrap();
    let analysis = hangar_core::terminal_state::agy_analyze(&screen("terms.txt"));
    let pending = super::menu_interaction(analysis.question, analysis.options.unwrap());
    let id = store.observe(&binding, &pending.target, Some(pending.semantic)).unwrap().unwrap();
    let reply = control(&target, &io, &store, "op", "select", &json!({"option": 2, "interaction_id": id}), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Enter", "Down", "Right", "Enter"]);
}

/// O quadro guardado pode ser de antes de a mensagem entrar na fila da TUI do Kimi: o Ctrl+S espera a dica aparecer.
#[tokio::test(start_paused = true)]
async fn kimi_steer_waits_for_the_queued_hint_before_giving_up() {
    let mut kimi = super::drive_tests::target(std::path::Path::new("home"));
    kimi.provider = hangar_transcript::Provider::Kimi;
    let io = Screens::texts(&[
        "  ⠋ Working for 6s\n ╭──╮\n │ > │\n ╰──╯\n",
        "  ⠋ Working for 6s\n   ❯ pare\n   ↑ to edit · ctrl-s to steer immediately\n ╭──╮\n │ > │\n ╰──╯\n",
        "  🌕 · Tip\n ❯ pare\n ╭──╮\n │ > │\n ╰──╯\n",
    ]);
    let store = InteractionStore::default();
    let reply = control(&kimi, &io, &store, "op", "steer_queue", &json!({}), None).await.unwrap().reply;
    assert_eq!(reply.payload["steered"], true, "{}", reply.payload);
    assert_eq!(io.keys(), ["C-s"]);
}


/// A mensagem digitada no meio do turno fica na fila da TUI com a dica do Alt+M, e a tecla a manda ao turno em curso
/// ("Sending to agent...").
#[tokio::test(start_paused = true)]
async fn agy_steer_presses_alt_m_when_the_tui_queued_the_message() {
    let mut agy = target();
    agy.provider = hangar_transcript::Provider::Antigravity;
    let io = Screens::texts(&[
        "⣯  Running command... 4s\n▸ e responda também: ok3 (alt+m to send immediately)\n────\n>\n────\n  Press up to edit queued messages      auto · Gemini 3.8 Flash · low\n",
        "⣽  Running command... 6s\n▸ e responda também: ok3\n  ⎿  Sending to agent...\n────\n>\n────\n  Press up to edit queued messages      auto · Gemini 3.8 Flash · low\n",
    ]);
    let store = InteractionStore::default();
    let reply = control(&agy, &io, &store, "op", "steer_queue", &json!({}), None).await.unwrap().reply;
    assert_eq!(reply.payload["steered"], true, "{}", reply.payload);
    assert_eq!(io.keys(), ["M-m"], "nunca o Ctrl+S do Kimi");
}

/// Pane estreito quebra a dica em duas linhas: ela ainda vale.
#[tokio::test(start_paused = true)]
async fn agy_steer_reads_the_hint_wrapped_on_a_narrow_pane() {
    let mut agy = target();
    agy.provider = hangar_transcript::Provider::Antigravity;
    let io = Screens::texts(&[
        "⣯  Running command... 4s\n▸ e responda também: ok3 (alt+m to send\nimmediately)\n────\n>\n",
        "⣽  Running command... 6s\n▸ e responda também: ok3\n  ⎿  Sending to agent...\n────\n>\n",
    ]);
    let store = InteractionStore::default();
    let reply = control(&agy, &io, &store, "op", "steer_queue", &json!({}), None).await.unwrap().reply;
    assert_eq!(reply.payload["steered"], true, "{}", reply.payload);
    assert_eq!(io.keys(), ["M-m"]);
}

#[tokio::test(start_paused = true)]
async fn agy_steer_without_the_queued_hint_presses_nothing() {
    let mut agy = target();
    agy.provider = hangar_transcript::Provider::Antigravity;
    let io = Screens::texts(&["⣯  Running command... 4s\n────\n>\n────\nesc to cancel      auto · Gemini 3.8 Flash · low\n"]);
    let store = InteractionStore::default();
    let reply = control(&agy, &io, &store, "op", "steer_queue", &json!({}), None).await.unwrap().reply;
    assert_eq!(reply.payload["sem_fila"], true, "{}", reply.payload);
    assert!(io.keys().is_empty());
}

#[tokio::test(start_paused = true)]
async fn agy_question_answer_drives_option_and_other_text() {
    let screen_1 = "Qual banco usar?\n> 1. Postgres\n  2. SQLite\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let screen_2 = "Qual banco usar?\n  1. Postgres\n> 2. SQLite\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let screen_3 = "Qual banco usar?\n  1. Postgres\n  2. SQLite\n> 3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let done = &screen("idle.txt");

    let t = target();
    let binding = hangar_interactions::InteractionBinding {
        key: t.key.clone(),
        conversation: t.binding.conversation.clone(),
        generation: t.generation,
    };
    let q = hangar_core::terminal_state::agy_question(screen_1).unwrap();
    let pending = super::agy_question_interaction(&q);

    // Escolha de opção numerada (SQLite = índice 1 -> linha 2).
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic.clone())).unwrap().unwrap();
    // A primeira leitura pode ser o quadro guardado; cursor e caixas vêm da segunda.
    let io = Screens::texts(&[screen_1, screen_1, screen_2, done]);
    let reply = control(&t, &io, &store, "op1", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "option", "indices": [1], "multi": false, "labels": ["SQLite"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Down", "Enter"]);

    // Texto livre na opção "Other" (linha 3).
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic.clone())).unwrap().unwrap();
    let editor = "Qual banco usar?\n  1. Postgres\n  2. SQLite\n> 3. Other: \n\n  Enter Submit · Esc Cancel\n";
    let io = Screens::texts(&[screen_1, screen_1, screen_3, editor, done]);
    let reply = control(&t, &io, &store, "op2", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "text", "value": "Firebird", "labels": ["Firebird"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Down", "Down", "Enter", "Firebird", "Enter"]);

    // O Enter no "Other" não abriu o campo (tela igual): nada é digitado e o resultado fica incerto.
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic.clone())).unwrap().unwrap();
    let io = Screens::texts(&[screen_1, screen_1, screen_3, screen_3]);
    let reply = control(&t, &io, &store, "op2b", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "text", "value": "Firebird", "labels": ["Firebird"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Unknown, "{}", reply.payload);
    assert_eq!(io.keys(), ["Down", "Down", "Enter"]);

    // Avanço imediato para uma segunda pergunta confirma a entrega da primeira.
    let next_question = "Qual tema prefere?\n> 1. Escuro\n  2. Claro\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic.clone())).unwrap().unwrap();
    let io = Screens::texts(&[screen_1, screen_1, next_question]);
    let reply = control(&t, &io, &store, "op3", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "option", "indices": [0], "multi": false, "labels": ["Postgres"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);

    // `/select` também responde pergunta `agy_question` sem cair em `erro_sem_pergunta_kimi`.
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic)).unwrap().unwrap();
    let io = Screens::texts(&[screen_1, screen_1, screen_2, done]);
    let reply = control(&t, &io, &store, "op4", "select", &json!({
        "interaction_id": id,
        "option": 2
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Down", "Enter"]);

    // Em múltipla escolha, `/select` só alterna (`Space`, sem enviar) e `/select_submit` envia (`Enter`).
    let multi_1 = "Quais módulos?\n> 1. [ ] Back\n  2. [ ] Front\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle\n";
    let multi_2 = "Quais módulos?\n  1. [ ] Back\n> 2. [ ] Front\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle\n";
    let multi_q = hangar_core::terminal_state::agy_question(multi_1).unwrap();
    let multi_pending = super::agy_question_interaction(&multi_q);
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &multi_pending.target, Some(multi_pending.semantic)).unwrap().unwrap();
    let multi_2_marked = "Quais módulos?\n  1. [ ] Back\n> 2. [x] Front\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle\n";
    let io = Screens::texts(&[multi_1, multi_1, multi_2, multi_2_marked]);
    let reply = control(&t, &io, &store, "op5", "select", &json!({
        "interaction_id": id,
        "option": 2
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["submitted"], false);
    assert_eq!(io.keys(), ["Down", "Space"]);

    let io = Screens::texts(&[multi_2, done]);
    let reply = control(&t, &io, &store, "op6", "select_submit", &json!({
        "interaction_id": id
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Enter"]);
}

#[tokio::test(start_paused = true)]
async fn agy_question_multi_answer_left_open_is_not_accepted_and_other_text_is_one_line() {
    let t = target();
    let binding = hangar_interactions::InteractionBinding {
        key: t.key.clone(),
        conversation: t.binding.conversation.clone(),
        generation: t.generation,
    };

    // A marcação muda a tela; o Enter que o agy não consumiu deixa a mesma pergunta aberta, só com [x].
    let multi = "Quais módulos?\n> 1. [ ] Back\n  2. [ ] Front\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle\n";
    let marked = "Quais módulos?\n> 1. [x] Back\n  2. [ ] Front\n  3. Other\n\n  ↑/↓ Navigate · Space Toggle\n";
    let pending_multi = super::agy_question_interaction(&hangar_core::terminal_state::agy_question(multi).unwrap());
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending_multi.target, Some(pending_multi.semantic.clone())).unwrap().unwrap();
    let io = Screens::texts(&[multi, multi, marked]);
    let reply = control(&t, &io, &store, "op1", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "option", "indices": [0], "multi": true, "labels": ["Back"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Unknown, "{}", reply.payload);
    assert_eq!(io.keys(), ["Space", "Enter"]);

    // A caixa já marcada por um `/select` aparece na tela de agora, mesmo que o primeiro quadro seja o de antes.
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending_multi.target, Some(pending_multi.semantic.clone())).unwrap().unwrap();
    let io = Screens::texts(&[multi, marked, &screen("idle.txt")]);
    let reply = control(&t, &io, &store, "op1b", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "option", "indices": [0], "multi": true, "labels": ["Back"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Enter"]);

    // Texto livre numa múltipla escolha não aperta nada: Enter no "Other" enviaria o menu.
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending_multi.target, Some(pending_multi.semantic.clone())).unwrap().unwrap();
    let io = Screens::texts(&[multi]);
    let result = control(&t, &io, &store, "op1c", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "text", "value": "Mobile", "labels": ["Mobile"]}]
    }), None).await;
    assert!(result.is_err());
    assert!(io.keys().is_empty());

    // O campo da resposta é multilinha; o "Other" do agy recebe uma linha só.
    let single = "Qual banco usar?\n> 1. Postgres\n  2. SQLite\n  3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let on_other = "Qual banco usar?\n  1. Postgres\n  2. SQLite\n> 3. Other\n\n  ↑/↓ Navigate · Enter Select\n";
    let pending = super::agy_question_interaction(&hangar_core::terminal_state::agy_question(single).unwrap());
    let store = InteractionStore::default();
    store.bind(&binding).unwrap();
    let id = store.observe(&binding, &pending.target, Some(pending.semantic)).unwrap().unwrap();
    let editor = "Qual banco usar?\n  1. Postgres\n  2. SQLite\n> 3. Other: \n\n  Enter Submit · Esc Cancel\n";
    let io = Screens::texts(&[single, single, on_other, editor, &screen("idle.txt")]);
    let reply = control(&t, &io, &store, "op2", "answer_questions", &json!({
        "interaction_id": id,
        "answers": [{"kind": "text", "value": "Firebird\ncom réplica", "labels": ["Firebird"]}]
    }), None).await.unwrap().reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io.keys(), ["Down", "Down", "Enter", "Firebird com réplica", "Enter"]);
}

async fn run_kimi(io: &Screens, kind: &str, payload: Value) -> RuntimeReply {
    let mut target = target();
    target.provider = hangar_transcript::Provider::Kimi;
    let store = InteractionStore::default();
    { let result = control(&target, io, &store, "op", kind, &payload, None).await;
    assert!(result.is_ok(), "o controle do Kimi precisa atender {kind}: {:?}", result.as_ref().err());
    result.unwrap().reply }
}
const KIMI_APPROVAL: &str = include_str!("../../hangar-other-terminal-policy/tests/fixtures/kimi_approval.txt");
const KIMI_IDLE: &str = include_str!("../../hangar-other-terminal-policy/tests/fixtures/kimi_idle.txt");
const KIMI_MENU: &str = " ────────────────────────────────────\nSelect permission mode\n   Always Ask\n   Auto-read only; everything else needs your approval first.\n ❯ Ask When Needed ← current\n   Routine edits and commands run automatically.\n   Never Ask\n   Everything runs and is decided automatically.\n ↑/↓ navigate · ↵ choose · esc cancel\n ────────────────────────────────────";

#[tokio::test(start_paused = true)]
async fn kimi_permissions_read_without_typing_and_switch_with_confirmation() {
    let custom = KIMI_IDLE.replace("Never Ask  K3.1 Pro", "K3.1 Pro Never Ask");
    let io = Screens::texts(&[&custom]).with_modes(&["auto"]);
    let reply = run_kimi(&io, "permission_modes", json!({})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["current"], "auto");
    assert_eq!(reply.payload["modes"], json!(["manual", "yolo", "auto"]));
    assert!(io.keys().is_empty());

    let manual = KIMI_IDLE.replace("Never Ask  ", "");
    let io = Screens::texts(&[KIMI_IDLE, &format!(" ❯ pedido anterior\n{KIMI_MENU}"), &manual]).with_modes(&["auto", "manual"]);
    let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"manual"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["current"], "manual");
    assert_eq!(io.keys(), ["/permission", "Enter", "Up", "Enter"]);
}

#[tokio::test(start_paused = true)]
async fn kimi_permissions_preserve_drafts_and_refuse_unknown_modes() {
    for (screen, mode, code) in [
        (KIMI_IDLE.replace("│ > ", "│ > rascunho "), "manual", "erro_caixa_com_rascunho"),
        (KIMI_IDLE.into(), "bypassPermissions", "erro_permissao_invalida"),
        (KIMI_MENU.into(), "manual", "permission_menu_open"),
    ] {
        let io = Screens::texts(&[&screen]);
        let reply = run_kimi(&io, "set_permission_mode", json!({"mode":mode})).await;
        assert_eq!(reply.disposition, RuntimeDisposition::Rejected);
        assert_eq!(reply.payload["error_code"], code);
        assert!(io.keys().is_empty());
    }
}


#[tokio::test(start_paused = true)]
async fn kimi_permissions_steer_waits_for_the_tui_to_finish_without_pressing_twice() {
    let io = Screens::texts(&["ctrl-s to steer immediately", "ctrl-s to steer immediately", "Working for 1m"]);
    let reply = run_kimi(&io, "steer_queue", json!({})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["steered"], true);
    assert_eq!(io.keys(), ["C-s"]);
}


#[tokio::test(start_paused = true)]
async fn kimi_permissions_ignore_a_title_mentioned_in_the_conversation() {
    let io = Screens::texts(&[&format!("● Abra Select permission mode para escolher.\n{KIMI_IDLE}")]).with_modes(&["auto"]);
    let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"auto"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted);
    assert_eq!(reply.payload["changed"], false);
    assert!(io.keys().is_empty());
}

#[tokio::test(start_paused = true)]
async fn kimi_permissions_without_a_wire_confirm_the_current_tick_and_close_the_menu() {
    let manual = KIMI_IDLE.replace("Never Ask  ", "");
    let menu = KIMI_MENU.replace(" ❯ Ask When Needed ← current", "   Ask When Needed")
        .replace("   Always Ask", " ❯ Always Ask ← current");
    let io = Screens::texts(&[KIMI_IDLE, KIMI_MENU, &manual, &menu, &manual]);
    let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"manual"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(reply.payload["current"], "manual");
    assert_eq!(io.keys(), ["/permission", "Enter", "Up", "Enter", "/permission", "Enter", "Escape"]);
}


/// O pedido do modo atual não depende da tela: com rascunho ou turno em voo, nada a trocar e nenhuma tecla.
#[tokio::test(start_paused = true)]
async fn kimi_permissions_answer_the_current_mode_without_checking_the_screen() {
    for screen in [KIMI_IDLE.replace("│ > ", "│ > rascunho "), "  ⠋ Working for 6s\n".to_owned() + KIMI_IDLE] {
        let io = Screens::texts(&[&screen]).with_modes(&["manual"]);
        let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"manual"})).await;
        assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
        assert_eq!(reply.payload["changed"], false);
        assert!(io.keys().is_empty());
    }
}

/// O seletor que não abre não deixa o comando na caixa nem uma tela desconhecida aberta.
#[tokio::test(start_paused = true)]
async fn kimi_permissions_clean_up_when_the_selector_never_opens() {
    let typed = KIMI_IDLE.replace("│ > ", "│ > /permission ");
    let approval = KIMI_APPROVAL;
    for (after, cleanup) in [(typed.as_str(), Some("C-u")), ("  Something else entirely\n", Some("Escape")), (approval, None)] {
        let io = Screens::texts(&[KIMI_IDLE, after]);
        let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"manual"})).await;
        assert_eq!((reply.disposition, reply.payload["error_code"].as_str()), (RuntimeDisposition::Unknown, Some("erro_permissao_leitura")), "{after}");
        let expected: Vec<&str> = ["/permission", "Enter"].into_iter().chain(cleanup).collect();
        assert_eq!(io.keys(), expected, "uma aprovação aberta não recebe Escape: {after}");
    }
}

#[tokio::test(start_paused = true)]
async fn kimi_permissions_do_not_reopen_over_a_new_draft_after_selection() {
    let draft = KIMI_IDLE.replace("│ > ", "│ > novo rascunho ");
    let io = Screens::texts(&[KIMI_IDLE, KIMI_MENU, &draft]);
    let reply = run_kimi(&io, "set_permission_mode", json!({"mode":"manual"})).await;
    assert_eq!(reply.disposition, RuntimeDisposition::Unknown);
    assert_eq!(io.keys(), ["/permission", "Enter", "Up", "Enter"]);
}

/// TUI do Antigravity sem prontidão/caixa de digitação adia sem digitar às cegas.
#[tokio::test(start_paused = true)]
async fn agy_prompt_defers_instead_of_typing_blindly_when_not_ready() {
    let mut agy = target();
    agy.provider = hangar_transcript::Provider::Antigravity;
    let io = Screens::texts(&["Carregando Antigravity..."]);
    let initial = OtherFrame { text: "Carregando Antigravity...".into(), typed: None, styled: None, editor: None };
    let res = crate::drive::prompt(&agy, &io, "teste", Some(&initial)).await;
    assert_eq!(res.disposition, hangar_core::terminal_delivery::Disposition::Deferred);
    assert_eq!(res.code, "input_unavailable");
    assert!(io.keys().is_empty(), "não deve digitar sem caixa de texto pronta");
}

#[test]
fn agy_question_recognizes_numbered_banner_and_other_variants() {
    let numbered = "Question 1/2\n──────────────────────────────\nQual ambiente?\n> 1. Produção\n  2. Homologação\n\n  ↑/↓ Navigate · Enter Select\n";
    let q = hangar_core::terminal_state::agy_question(numbered).expect("banner Question 1/2 reconhecido");
    assert_eq!(q.question, "Qual ambiente?");
    assert_eq!(q.options, vec!["Produção", "Homologação"]);
    assert_eq!(q.other_option, None);

    let custom = "Qual estratégia?\n> 1. Opção A\n  2. Type your own answer\n\n  ↑/↓ Navigate · Enter Select\n";
    let q2 = hangar_core::terminal_state::agy_question(custom).expect("Type your own answer reconhecido");
    assert_eq!(q2.options, vec!["Opção A"]);
    assert_eq!(q2.other_option, Some(2));
}

#[tokio::test(start_paused = true)]
async fn agy_prompt_avoids_redundant_prove_calls() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counted { inner: Screens, proves: AtomicUsize }
    impl OtherIo for Counted {
        fn prove<'a>(&'a self, t: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            self.proves.fetch_add(1, Ordering::SeqCst);
            self.inner.prove(t)
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> { self.inner.capture() }
        fn write<'a>(&'a self, t: &'a OtherTarget, v: &'a str, l: bool, g: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
            self.inner.write(t, v, l, g)
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> { self.inner.kimi_permission() }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { self.inner.release() }
    }
    let draft = screen("draft.txt");
    let idle = draft.replace("> arrumar o teste do login", "> ");
    let typed = draft.replace("> arrumar o teste do login", "> olá mundo");
    let io = Counted { inner: Screens::texts(&[&typed, &idle]), proves: AtomicUsize::new(0) };
    let initial = OtherFrame::from_styled(idle);
    let agy = target();
    let res = crate::drive::prompt(&agy, &io, "olá mundo", Some(&initial)).await;
    assert_eq!(res.disposition, hangar_core::terminal_delivery::Disposition::Accepted, "{res:?}");
    assert_eq!(io.inner.keys(), ["olá mundo", "Enter"]);
    // 1 prova inicial + 1 na captura de prova de entrada + 1 na captura de prova de envio = 3 no driver
    // (as provas de escrita ficam no `GuardedIo::command` do `ProcessOtherIo`).
    assert_eq!(io.proves.load(Ordering::SeqCst), 3, "provas redundantes no driver");
}

#[test]
fn agy_feedback_survey_matches_only_active_survey_and_never_false_positives() {
    let step1 = concat!(
        "● Resposta normal da sessão\n",
        "────────────────────────────────────────────────────────────\n",
        "How's the CLI experience so far? Help us improve:\n",
        "> 1. Good\n",
        "  2. Fine\n",
        "  3. Bad\n",
        "\n",
        "  ↑/↓ navigate · 1-3 select · enter confirm · esc dismiss\n",
        "auto · Gemini 4 Neon · high\n",
    );
    let step1_wrapped = concat!(
        "──────────────────────────\n",
        "How's the CLI experience\n",
        "so far? Help us improve:\n",
        "> 1. Good\n",
        "  2. Fine\n",
        "  3. Bad\n",
        "↑/↓ navigate · 1-3 select\n",
        "· enter confirm · esc dismiss\n",
    );
    let step1_with_bg_task = concat!(
        "● Resposta normal da sessão\n",
        "────────────────────────────────────────────────────────────\n",
        "How's the CLI experience so far? Help us improve:\n",
        "> 1. Good\n",
        "  2. Fine\n",
        "  3. Bad\n",
        "  ↑/↓ navigate · 1-3 select · enter confirm · esc dismiss\n",
        "────────────────────────────────────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "────────────────────────────────────────────────────────────\n",
        "? for shortcuts   auto · Gemini 4 Neon · high · 1 task(s) · /tasks\n",
    );
    let step2 = concat!(
        "────────────────────────────────────────────────────────────\n",
        "What went wrong? Select a category to assist your report:\n",
        "> 1. Repeated itself (e.g., stuck running the\n",
        "     same tool over again)\n",
        "  2. Got stuck (e.g., unable to recover from\n",
        "     an error)\n",
        "  3. Other\n",
        "  ↑/↓ navigate · 1-3 select · enter confirm · esc dismiss\n",
    );
    let quoted_above_composer = format!("{step1}{}", screen("idle.txt"));
    let ask_q = "Question\n────────────────────\nQual banco?\n> 1. Postgres\n  2. Outro\n↑/↓ Navigate · Enter Select\n";
    let ask_q_in_scrollback = format!("{ask_q}{}", screen("idle.txt"));

    assert!(hangar_core::terminal_state::agy_feedback_survey(step1));
    assert!(hangar_core::terminal_state::agy_feedback_survey(step1_wrapped));
    assert!(hangar_core::terminal_state::agy_feedback_survey(step1_with_bg_task));
    assert!(hangar_core::terminal_state::agy_feedback_survey(step2));

    // Nunca vira formulário ask_question; se o Escape falhar, cai no menu comum de fallback.
    assert!(hangar_core::terminal_state::agy_question(step1).is_none());
    assert!(hangar_core::terminal_state::agy_question(step2).is_none());
    assert!(hangar_core::terminal_state::agy_question(&ask_q_in_scrollback).is_none());
    let fallback = hangar_core::terminal_state::agy_analyze(step1);
    assert_eq!(fallback.state, "awaiting_input");
    assert_eq!(fallback.options, Some(vec!["Good".into(), "Fine".into(), "Bad".into()]));
    let fallback_step2 = hangar_core::terminal_state::agy_analyze(step2);
    assert_eq!(fallback_step2.state, "awaiting_input");
    assert_eq!(fallback_step2.options.as_ref().map(Vec::len), Some(3));

    // Nunca dispara em permissão, Termos, idle, ask_question nem citação no histórico acima do composer.
    assert!(!hangar_core::terminal_state::agy_feedback_survey(&screen("permission.txt")));
    assert!(!hangar_core::terminal_state::agy_feedback_survey(&screen("terms.txt")));
    assert!(!hangar_core::terminal_state::agy_feedback_survey(&screen("idle.txt")));
    assert!(!hangar_core::terminal_state::agy_feedback_survey(ask_q));
    assert!(!hangar_core::terminal_state::agy_feedback_survey(&quoted_above_composer));
    assert_eq!(hangar_core::terminal_state::agy_analyze(&quoted_above_composer).state, "idle");
}

#[tokio::test(start_paused = true)]
async fn agy_dismiss_feedback_sends_escape_only_when_fresh_frame_still_shows_survey() {
    let survey = concat!(
        "────────────────────────────────────────────────────────────\n",
        "How's the CLI experience so far? Help us improve:\n",
        "> 1. Good\n",
        "  2. Fine\n",
        "  3. Bad\n",
        "  ↑/↓ navigate · 1-3 select · enter confirm · esc dismiss\n",
    );
    let idle = screen("idle.txt");
    let agy = target();

    // Pesquisa aberta no quadro fresco: envia um Escape, ignora captura vazia transitória e comprova fechamento.
    let io_ok = Screens::texts(&[survey, "", &idle]);
    let dismissed = crate::drive::dismiss_agy_feedback(&agy, &io_ok).await.unwrap();
    assert!(dismissed.as_ref().is_some_and(|f| !f.text.trim().is_empty()));
    assert_eq!(io_ok.keys(), ["Escape"]);

    // Captura inicial vazia durante redesenho: não aperta tecla nem declara fechamento.
    let io_empty = Screens::texts(&["   \n"]);
    let empty_res = crate::drive::dismiss_agy_feedback(&agy, &io_empty).await.unwrap();
    assert!(empty_res.is_none());
    assert!(io_empty.keys().is_empty());

    // Pesquisa já fechou ou virou permissão antes do envio: não aperta nenhuma tecla.
    let perm = screen("permission.txt");
    let io_gone = Screens::texts(&[&perm]);
    let already_gone = crate::drive::dismiss_agy_feedback(&agy, &io_gone).await.unwrap();
    assert!(already_gone.is_some());
    assert!(io_gone.keys().is_empty(), "nunca pode apertar Escape quando a pesquisa já saiu");

    // Se o Escape não fechar a pesquisa, devolve None após enviar um único Escape.
    let io_stuck = Screens::texts(&[survey]);
    let stuck = crate::drive::dismiss_agy_feedback(&agy, &io_stuck).await.unwrap();
    assert!(stuck.is_none());
    assert_eq!(io_stuck.keys(), ["Escape"]);
}

#[test]
fn agy_inline_feedback_survey_matches_real_screen_and_never_false_positives() {
    let inline = concat!(
        "  Encerrando o turno para aguardar os avisos.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "\n",
        "? for shortcuts\n",
    );
    let inline_wrapped = concat!(
        "How's the CLI experience\n",
        "so far? Help us improve:\n",
        "[1] Good  [2] Fine\n",
        "[3] Bad  [0] Skip\n",
        "\n",
        "? for shortcuts\n",
        "auto · Gemini 4 Neon · high\n",
    );
    let inline_with_bg_task = concat!(
        "● Resposta concluída.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "────────────────────────────────────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "────────────────────────────────────────────────────────────\n",
        "? for shortcuts   auto · Gemini 4 Neon · high · 1 task(s) · /tasks\n",
    );
    let inline_text_only_turn_with_bg_task = concat!(
        "────────────────────────────────────────────────────────────\n",
        "> explique X\n",
        "\n",
        "  A resposta em prosa sem chamada de ferramenta.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "────────────────────────────────────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "────────────────────────────────────────────────────────────\n",
        "? for shortcuts   auto · Gemini 4 Neon · high · 1 task(s) · /tasks\n",
    );
    let draft_three_paragraphs_with_bg_task = concat!(
        "────────────────────────────────────────────────────────────\n",
        "> Olha o que apareceu:\n",
        "\n",
        "  Segundo parágrafo do rascunho.\n",
        "\n",
        "  How's the CLI experience so far? Help us improve:\n",
        "  [1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "────────────────────────────────────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "────────────────────────────────────────────────────────────\n",
        "? for shortcuts   auto · Gemini 4 Neon · high · 1 task(s) · /tasks\n",
    );
    let inline_above_composer = format!(
        "● Citação da tela:\n  How's the CLI experience so far? Help us improve:\n  [1] Good  [2] Fine  [3] Bad  [0] Skip\n{}",
        screen("idle.txt")
    );
    let inline_while_working = concat!(
        "  How's the CLI experience so far? Help us improve:\n",
        "  [1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "\n",
        "esc to cancel                            auto · Gemini 4 Neon · high\n",
    );
    let draft_inside_composer = concat!(
        "────────────────────────────────────────────────────────────\n",
        "> Olha o que apareceu:\n",
        "  How's the CLI experience so far? Help us improve:\n",
        "  [1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "────────────────────────────────────────────────────────────\n",
        "auto · Gemini 4 Neon · low\n",
    );
    let draft_inside_composer_with_bg_task = concat!(
        "────────────────────────────────────────────────────────────\n",
        "> Olha o que apareceu:\n",
        "\n",
        "  How's the CLI experience so far? Help us improve:\n",
        "  [1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "────────────────────────────────────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "────────────────────────────────────────────────────────────\n",
        "? for shortcuts   auto · Gemini 4 Neon · high · 1 task(s) · /tasks\n",
    );
    let inline_without_footer = concat!(
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
    );
    let inline_narrow_three_line_footer = concat!(
        "● Resposta concluída.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "──────────────────────────────\n",
        "  ● [08:01:33] npm run dev ... running\n",
        "──────────────────────────────\n",
        "? for shortcuts\n",
        "auto · Gemini 4 Neon · high ·\n",
        "1 task(s) · /tasks\n",
    );
    let inline_after_old_menu_in_scrollback = concat!(
        "● Exemplo citado no histórico:\n",
        "Qual banco?\n",
        "> 1. Postgres\n",
        "  2. Outro\n",
        "  ↑/↓ Navigate · Enter Select\n",
        "\n",
        "● Turno encerrado.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "\n",
        "? for shortcuts\n",
    );

    assert!(hangar_core::terminal_state::agy_feedback_survey(inline));
    assert!(hangar_core::terminal_state::agy_feedback_survey(inline_wrapped));
    assert!(hangar_core::terminal_state::agy_feedback_survey(inline_with_bg_task));
    assert!(hangar_core::terminal_state::agy_feedback_survey(inline_text_only_turn_with_bg_task));
    assert!(hangar_core::terminal_state::agy_feedback_survey(inline_narrow_three_line_footer));

    let parsed = hangar_core::terminal_state::agy_inline_feedback_survey(inline).unwrap();
    assert_eq!(parsed.question, "How's the CLI experience so far? Help us improve:");
    assert_eq!(
        parsed.options,
        vec![
            ('1', "Good".into()),
            ('2', "Fine".into()),
            ('3', "Bad".into()),
            ('0', "Skip".into()),
        ]
    );

    // Nunca vira ask_question; se o Escape falhar, bloqueia digitação e expõe opções no fallback.
    assert!(hangar_core::terminal_state::agy_question(inline).is_none());
    let analysis = hangar_core::terminal_state::agy_analyze(inline);
    assert_eq!(analysis.state, "awaiting_input");
    assert_eq!(
        analysis.options,
        Some(vec!["Good".into(), "Fine".into(), "Bad".into(), "Skip".into()])
    );
    // Pesquisa inline ativa vence qualquer menu antigo citado no histórico acima.
    let over_history = hangar_core::terminal_state::agy_analyze(inline_after_old_menu_in_scrollback);
    assert_eq!(over_history.state, "awaiting_input");
    assert_eq!(
        over_history.options,
        Some(vec!["Good".into(), "Fine".into(), "Bad".into(), "Skip".into()])
    );

    // Citação acima do composer, rascunho multilinha no composer (com ou sem bg task),
    // captura sem rodapé ou turno em andamento (`esc to cancel`) nunca disparam.
    assert!(!hangar_core::terminal_state::agy_feedback_survey(&inline_above_composer));
    assert_eq!(hangar_core::terminal_state::agy_analyze(&inline_above_composer).state, "idle");
    assert!(!hangar_core::terminal_state::agy_feedback_survey(draft_inside_composer));
    assert_eq!(hangar_core::terminal_state::agy_analyze(draft_inside_composer).state, "idle");
    assert!(!hangar_core::terminal_state::agy_feedback_survey(draft_inside_composer_with_bg_task));
    assert_eq!(hangar_core::terminal_state::agy_analyze(draft_inside_composer_with_bg_task).state, "idle");
    assert!(!hangar_core::terminal_state::agy_feedback_survey(draft_three_paragraphs_with_bg_task));
    assert_eq!(hangar_core::terminal_state::agy_analyze(draft_three_paragraphs_with_bg_task).state, "idle");
    assert!(!hangar_core::terminal_state::agy_feedback_survey(inline_without_footer));
    assert!(!hangar_core::terminal_state::agy_feedback_survey(inline_while_working));
    assert_eq!(hangar_core::terminal_state::agy_analyze(inline_while_working).state, "working");
}

#[tokio::test(start_paused = true)]
async fn agy_dismiss_and_select_work_on_inline_feedback_survey() {
    let inline = concat!(
        "  Encerrando o turno.\n",
        "\n",
        "How's the CLI experience so far? Help us improve:\n",
        "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
        "\n",
        "? for shortcuts\n",
    );
    let idle = screen("idle.txt");
    let agy = target();

    let io_dismiss = Screens::texts(&[inline, &idle]);
    let dismissed = crate::drive::dismiss_agy_feedback(&agy, &io_dismiss).await.unwrap();
    assert!(dismissed.is_some());
    assert_eq!(io_dismiss.keys(), ["Escape"]);

    // Se a pessoa clicar em Skip (4ª opção) no cartão de fallback, envia o atalho '0'.
    let io_select = Screens::texts(&[inline, &idle]);
    let store = InteractionStore::default();
    let binding = hangar_interactions::InteractionBinding {
        key: agy.key.clone(),
        conversation: agy.binding.conversation.clone(),
        generation: agy.generation,
    };
    store.bind(&binding).unwrap();
    let analysis = hangar_core::terminal_state::agy_analyze(inline);
    let pending = super::menu_interaction(analysis.question, analysis.options.unwrap());
    let id = store.observe(&binding, &pending.target, Some(pending.semantic)).unwrap().unwrap();
    let reply = control(&agy, &io_select, &store, "op", "select", &json!({"option": 4, "interaction_id": id}), None)
        .await
        .unwrap()
        .reply;
    assert_eq!(reply.disposition, RuntimeDisposition::Accepted, "{}", reply.payload);
    assert_eq!(io_select.keys(), ["0"]);
}

#[tokio::test(start_paused = true)]
async fn agy_prompt_life_change_before_write_returns_deferred_identity() {
    struct FailWrite { code: &'static str }
    impl OtherIo for FailWrite {
        fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            Box::pin(async { Ok(true) })
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            Box::pin(async { Ok(OtherFrame::from_styled(screen("idle.txt"))) })
        }
        fn write<'a>(&'a self, _: &'a OtherTarget, _: &'a str, _: bool, _: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
            let code = self.code;
            Box::pin(async move { Err(RuntimeError::new(code, "vida trocada")) })
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
            Box::pin(async { Ok(None) })
        }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    }
    let idle = OtherFrame::from_styled(screen("draft.txt").replace("> arrumar o teste do login", "> "));
    let agy = target();
    let deferred = crate::drive::prompt(&agy, &FailWrite { code: "other_terminal_life_changed" }, "oi", Some(&idle)).await;
    assert_eq!(deferred.disposition, hangar_core::terminal_delivery::Disposition::Deferred);
    assert_eq!(deferred.stage, hangar_core::terminal_delivery::DeliveryStage::Identity);
    assert_eq!(deferred.code, "other_terminal_life_changed");

    let unknown = crate::drive::prompt(&agy, &FailWrite { code: "other_terminal_delivery_unconfirmed" }, "oi", Some(&idle)).await;
    assert_eq!(unknown.disposition, hangar_core::terminal_delivery::Disposition::Unknown);
    assert_eq!(unknown.code, "other_terminal_delivery_unconfirmed");
}

#[tokio::test(start_paused = true)]
async fn agy_prompt_uses_shadow_capture_and_wakes_immediately_on_change() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct ShadowIo {
        frames: std::sync::Mutex<std::collections::VecDeque<String>>,
        shadow_reads: AtomicUsize,
        full_reads: AtomicUsize,
        waits: AtomicUsize,
    }
    impl OtherIo for ShadowIo {
        fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            Box::pin(async { Ok(true) })
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            self.full_reads.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(OtherFrame::from_styled(screen("idle.txt"))) })
        }
        fn capture_shadow<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            self.shadow_reads.fetch_add(1, Ordering::SeqCst);
            let next = self.frames.lock().unwrap().pop_front().unwrap_or_else(|| screen("idle.txt"));
            Box::pin(async move { Ok(OtherFrame::from_styled(next)) })
        }
        fn wait_change<'a>(&'a self, _: std::time::Duration) -> BoxFuture<'a, ()> {
            self.waits.fetch_add(1, Ordering::SeqCst);
            // Simula evento de `%output` chegando imediatamente, sem dormir o teto.
            Box::pin(async {})
        }
        fn write<'a>(&'a self, _: &'a OtherTarget, _: &'a str, _: bool, _: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
            Box::pin(async { Ok(()) })
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
            Box::pin(async { Ok(None) })
        }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    }
    let idle_text = screen("draft.txt").replace("> arrumar o teste do login", "> ");
    let typed_text = screen("draft.txt").replace("> arrumar o teste do login", "> oi");
    let initial = OtherFrame::from_styled(idle_text.clone());
    let io = ShadowIo {
        frames: std::sync::Mutex::new([typed_text, idle_text].into()),
        shadow_reads: AtomicUsize::new(0),
        full_reads: AtomicUsize::new(0),
        waits: AtomicUsize::new(0),
    };
    let start = tokio::time::Instant::now();
    let res = crate::drive::prompt(&target(), &io, "oi", Some(&initial)).await;
    assert_eq!(res.disposition, hangar_core::terminal_delivery::Disposition::Accepted);
    assert_eq!(res.code, "submit_proved");
    assert_eq!(start.elapsed(), std::time::Duration::ZERO, "acordou pelo evento da sombra sem esperar timeout fixo");
    assert_eq!(io.full_reads.load(Ordering::SeqCst), 0, "laços de prova usam capture_shadow");
    assert!(io.shadow_reads.load(Ordering::SeqCst) >= 2);
    assert!(io.waits.load(Ordering::SeqCst) >= 2);
}

#[tokio::test]
async fn prompt_defers_without_writing_when_fifo_capture_fails_after_fast_ready() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct FailingBarrierIo {
        writes: AtomicUsize,
        full_reads: AtomicUsize,
    }
    impl OtherIo for FailingBarrierIo {
        fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            Box::pin(async { Ok(true) })
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            self.full_reads.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(crate::terminal::failed("capture_failed")) })
        }
        fn capture_shadow<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            let idle = screen("draft.txt").replace("> arrumar o teste do login", "> ");
            Box::pin(async move { Ok(OtherFrame::from_styled(idle)) })
        }
        fn wait_change<'a>(&'a self, _: std::time::Duration) -> BoxFuture<'a, ()> {
            Box::pin(async {})
        }
        fn write<'a>(&'a self, _: &'a OtherTarget, _: &'a str, _: bool, _: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
            Box::pin(async { Ok(None) })
        }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    }
    // Quadro inicial ainda carregando força o laço de prontidão com `capture_fast`.
    let booting = OtherFrame::from_styled("Iniciando...".into());
    let io = FailingBarrierIo {
        writes: AtomicUsize::new(0),
        full_reads: AtomicUsize::new(0),
    };
    let mut kimi_target = target();
    kimi_target.provider = hangar_transcript::Provider::Kimi;
    let res = crate::drive::prompt(&kimi_target, &io, "oi", Some(&booting)).await;
    assert_eq!(res.disposition, hangar_core::terminal_delivery::Disposition::Deferred);
    assert_eq!(res.code, "input_unavailable");
    assert_eq!(io.full_reads.load(Ordering::SeqCst), 1, "exige uma captura FIFO antes da escrita");
    assert_eq!(io.writes.load(Ordering::SeqCst), 0, "falha na captura FIFO não pode escrever às cegas");
}

#[tokio::test]
async fn prompt_resumes_waiting_when_fifo_capture_shows_not_ready_yet() {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct RetryBarrierIo {
        full_frames: Mutex<VecDeque<String>>,
        shadow_frames: Mutex<VecDeque<String>>,
        full_reads: AtomicUsize,
        writes: AtomicUsize,
    }
    impl OtherIo for RetryBarrierIo {
        fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            Box::pin(async { Ok(true) })
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            self.full_reads.fetch_add(1, Ordering::SeqCst);
            let next = self.full_frames.lock().unwrap().pop_front().unwrap_or_default();
            Box::pin(async move { Ok(OtherFrame::from_styled(next)) })
        }
        fn capture_shadow<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            let next = self.shadow_frames.lock().unwrap().pop_front().unwrap_or_default();
            Box::pin(async move { Ok(OtherFrame::from_styled(next)) })
        }
        fn wait_change<'a>(&'a self, _: std::time::Duration) -> BoxFuture<'a, ()> {
            Box::pin(async {})
        }
        fn write<'a>(&'a self, _: &'a OtherTarget, _: &'a str, _: bool, _: Option<&'a OtherWriteGuard>) -> BoxFuture<'a, Result<(), RuntimeError>> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
            Box::pin(async { Ok(None) })
        }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    }
    let not_ready = "Iniciando Kimi...".to_string();
    let ready_idle = screen("draft.txt").replace("> arrumar o teste do login", "> ");
    let typed = screen("draft.txt").replace("> arrumar o teste do login", "> oi");
    let io = RetryBarrierIo {
        // 1.ª captura FIFO ainda não está pronta -> deve retomar a espera e só escrever após a 2.ª FIFO pronta.
        full_frames: Mutex::new([not_ready.clone(), ready_idle.clone()].into()),
        shadow_frames: Mutex::new([ready_idle.clone(), ready_idle.clone(), typed, ready_idle.clone()].into()),
        full_reads: AtomicUsize::new(0),
        writes: AtomicUsize::new(0),
    };
    let mut kimi_target = target();
    kimi_target.provider = hangar_transcript::Provider::Kimi;
    let initial = OtherFrame::from_styled(not_ready);
    let res = crate::drive::prompt(&kimi_target, &io, "oi", Some(&initial)).await;
    assert_eq!(res.disposition, hangar_core::terminal_delivery::Disposition::Accepted);
    assert_eq!(io.full_reads.load(Ordering::SeqCst), 2, "retoma espera quando a 1.ª barreira FIFO não está pronta");
    assert!(io.writes.load(Ordering::SeqCst) >= 1);
}
