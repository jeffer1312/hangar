//! macOS: `sandbox-exec` com tudo liberado menos o que some, e a cópia e as pastas da execução liberadas por
//! cima (no perfil, a última regra que casa vale). O `/tmp` e a lista de processos continuam os da máquina: o
//! `TMPDIR` vai para a pasta da execução.
use std::io;
use std::path::PathBuf;

use crate::{Envelope, text};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

pub(crate) fn probe_argv() -> Vec<String> {
    let profile = profile(&[PathBuf::from("/var/empty/hangar-bench-probe")], &[PathBuf::from("/var/empty")]);
    vec![SANDBOX_EXEC.to_owned(), "-p".to_owned(), profile, "/usr/bin/true".to_owned()]
}

pub(crate) fn argv(envelope: &Envelope, hidden: &[PathBuf], program: &[String]) -> io::Result<Vec<String>> {
    let tmp = envelope.request.scratch.join("tmp");
    std::fs::create_dir_all(&tmp)?;
    let visible: Vec<PathBuf> = envelope.visible().iter().map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.clone())).collect();
    let mut argv = vec![SANDBOX_EXEC.to_owned(), "-p".to_owned(), profile(hidden, &visible), "/usr/bin/env".to_owned()];
    argv.push(format!("TMPDIR={}", text(&tmp)));
    argv.extend(envelope.env.iter().map(|(key, value)| format!("{key}={value}")));
    argv.extend_from_slice(program);
    Ok(argv)
}

pub(crate) fn profile(hidden: &[PathBuf], visible: &[PathBuf]) -> String {
    let filters = |paths: &[PathBuf]| -> String {
        paths.iter().map(|path| {
            let kind = if path.is_file() { "literal" } else { "subpath" };
            format!(" ({kind} {})", quoted(&text(path)))
        }).collect()
    };
    let mut out = String::from("(version 1)\n(allow default)\n");
    if !hidden.is_empty() {
        out.push_str(&format!("(deny file-read* file-write*{})\n", filters(hidden)));
    }
    if !visible.is_empty() {
        out.push_str(&format!("(allow file-read* file-write*{})\n", filters(visible)));
    }
    out
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}
