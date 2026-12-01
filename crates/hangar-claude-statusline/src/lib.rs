//! A statusline do Claude Code como subcomando do `hangar-server` (`claude-statusline`): lê o JSON do
//! render no stdin e imprime a barra, sem servidor, sem interpretador e sem rede. O que custaria
//! processo ou rede (cota de motor, `*` do git) vem de caches em `$TMPDIR`, renovados por cópias
//! destacadas deste mesmo comando (`--refresh-usage <motor>`, `--refresh-git <pasta>`).
#![deny(unsafe_code)]

mod context;
mod files;
mod git;
mod js;
mod kube;
mod mux;
mod render;
mod sidecar;
// `setsid` entre o fork e o exec da cópia destacada.
#[allow(unsafe_code)]
mod spawn;
mod transcript;
mod usage;
mod width;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use crate::context::Context;

/// O subcomando, na forma gravada no `statusLine` do `settings.json`.
pub const MODE: &str = "claude-statusline";

/// O Claude Code fecha o stdin; sem isso, a barra não fica pendurada.
const STDIN_TIMEOUT: Duration = Duration::from_secs(3);

/// Roda o modo com os argumentos depois de `claude-statusline`. Sai sempre 0: a barra nunca derruba
/// o Claude Code, e falha só deixa a linha vazia.
pub fn run(args: &[OsString]) -> ExitCode {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("--refresh-usage"), Some(engine)) => usage::refresh(&Context::from_process(), engine),
        (Some("--refresh-git"), Some(dir)) => git::refresh(&Context::from_process(), Path::new(dir)),
        (Some("--refresh-usage" | "--refresh-git"), None) => {}
        _ => {
            let Some(input) = read_stdin() else { return ExitCode::SUCCESS };
            if let Some(text) = render::render(&Context::from_process(), &input) {
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(text.as_bytes());
                let _ = stdout.flush();
            }
        }
    }
    ExitCode::SUCCESS
}

fn read_stdin() -> Option<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::stdin().lock().read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let bytes = receiver.recv_timeout(STDIN_TIMEOUT).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests;
