use serde_json::json;

pub use hangar_claude_engine::model::{
    BAND_COLUMNS, BAND_SITE, CLIENT_ID, CLOSE_KEY, ModsCall, ModsError, PANE_COLUMNS, PLUGIN_MAX,
    PaneItem, SURFACE, SurfaceEffect, TOAST_DEFAULT_MS, close_refused, missing, no_answer,
    pane_missing, stale, viewport,
};

/// O pane não respondeu à operação (multiplexador, pane trocado, teclado emprestado ao Python, prazo
/// vencido na caixa do executor). O código vai nos parâmetros, para o log; o app recebe o mesmo
/// `erro_mod_clique_sem_resposta`.
pub fn pane_failed(code: &str) -> ModsError {
    let mut error = no_answer();
    error.params = json!({"causa": code});
    error
}

/// `plugin/input` numa sessão que o Rust não atende como superfície (Task 10): com terminal, ou sem
/// terminal fora da superfície (processo parado, antes do `initialize`, Codex, mods desligados). O
/// texto vale para as duas situações; é o de `messages/pt.json`.
pub fn no_typing() -> ModsError {
    ModsError::new("erro_mod_sem_digitacao", "Nesta sessão, o campo do mod só aceita digitação no terminal ou não está ligado ao app.")
}
/// `press`/`close` numa sessão sem a interface dos mods no Rust.
pub fn no_rust() -> ModsError {
    ModsError::new("mods_need_rust_server", "O clique do mod precisa do servidor Rust de pé e da sessão aberta nele.")
}
/// `show` numa sessão sem a interface dos mods no Rust: o app troca a aba sozinho.
pub fn tab_in_app_error() -> ModsError {
    ModsError::new("erro_mod_aba_no_app", "Nesta sessão a troca de aba do mod fica no app.")
}

// Recusas do clique com terminal (fase 3). Os textos são os de `messages/pt.json` (fase 1); o painel que
// fechou no meio do clique usa o `pane_missing` acima.
pub fn dialog_open() -> ModsError {
    ModsError::new("erro_mod_dialogo_aberto", "Há uma pergunta aberta no terminal da sessão; responda a ela antes.")
}
pub fn draft_in_prompt() -> ModsError {
    ModsError::new("erro_mod_rascunho_no_prompt", "Há texto digitado no prompt do terminal; envie ou apague antes de usar este botão pelo app.")
}
pub fn unreachable_pane() -> ModsError {
    ModsError::new("erro_mod_painel_nao_alcancavel", "O terminal da sessão está estreito ou baixo demais para alcançar esse painel; aumente a janela ou use o terminal.")
}
pub fn terminal_in_mode() -> ModsError {
    ModsError::new("erro_mod_terminal_em_modo", "O terminal da sessão está em modo de rolagem; saia dele e tente de novo.")
}
pub fn mouse_off() -> ModsError {
    ModsError::new("erro_mod_mouse_desligado", "O Claude Code da sessão não está em tela cheia, e só nela ele liga o mouse; clique pelo terminal.")
}
pub fn not_found(label: &str) -> ModsError {
    let mut error = ModsError::new("erro_mod_botao_nao_achado", &format!("Não achei “{label}” na tela do terminal."));
    error.params = json!({"rotulo": label});
    error
}
pub fn ambiguous(label: &str) -> ModsError {
    let mut error = ModsError::new("erro_mod_botao_ambiguo", &format!("“{label}” aparece mais de uma vez na tela; clique pelo terminal."));
    error.params = json!({"rotulo": label});
    error
}
