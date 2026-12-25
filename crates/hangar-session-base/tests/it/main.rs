//! Testes de integração da entrada do terminal, com multiplexador falso e de verdade, e do executor de comandos.
mod terminal_input;
mod terminal_input_process;
mod terminal_input_tmux;
mod update_process;

/// Nome para `--exact` neste executável: o caminho do módulo sem o prefixo do crate de teste.
pub fn exact_name(module: &str, test: &str) -> String {
    match module.split_once("::") {
        Some((_, path)) => format!("{path}::{test}"),
        None => test.to_string(),
    }
}

/// Saída de um teste que reexecuta este executável com `--exact`: exatamente um teste rodou. Nome que
/// não casa não acha teste nenhum, e o filho sai com sucesso sem ter testado nada.
#[track_caller]
pub fn assert_ran_one(stdout: &[u8]) {
    let stdout = String::from_utf8_lossy(stdout);
    assert!(stdout.contains("running 1 test\n"), "o filho não rodou exatamente um teste:\n{stdout}");
}
