//! Linux: `bwrap` com a raiz da máquina como está, `/tmp`, `/var/tmp` e `/dev/shm` próprios, processos de fora
//! sumidos (PID próprio, `/proc` novo) e pasta vazia por cima do que some. Só a cópia e as pastas da execução voltam.
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

use crate::{Envelope, text};

const BASE: [&str; 13] = [
    "bwrap", "--die-with-parent", "--unshare-pid", "--bind", "/", "/", "--dev-bind", "/dev", "/dev", "--proc", "/proc",
    "--tmpfs", "/dev/shm",
];

pub(crate) fn probe_argv() -> Vec<String> {
    let mut argv: Vec<String> = BASE.map(str::to_owned).into();
    argv.extend(["--tmpfs", "/tmp", "--", "true"].map(str::to_owned));
    argv
}

pub(crate) fn mounted(argv: &[OsString]) -> bool {
    let Some(rest) = argv.get(BASE.len()..) else { return false };
    let at = |index: usize, value: &str| rest.get(index).is_some_and(|found| found == value);
    argv[1..BASE.len()].iter().zip(&BASE[1..]).all(|(found, base)| found == base)
        && at(0, "--bind") && at(2, "/tmp") && at(3, "--bind") && at(5, "/var/tmp")
        && rest.windows(3).any(|args| args[0] == "--chdir" && args[2] == "--")
}

pub(crate) fn argv(envelope: &Envelope, hidden: &[PathBuf], program: &[String]) -> io::Result<Vec<String>> {
    let scratch = &envelope.request.scratch;
    let (tmp, var_tmp, blanks) = (scratch.join("tmp"), scratch.join("var-tmp"), scratch.join("blank"));
    for dir in [&tmp, &var_tmp, &blanks] {
        std::fs::create_dir_all(dir)?;
    }
    let mut argv: Vec<String> = BASE.map(str::to_owned).into();
    let mut push = |args: &[String]| argv.extend_from_slice(args);
    push(&["--bind".into(), text(&tmp), "/tmp".into(), "--bind".into(), text(&var_tmp), "/var/tmp".into()]);
    for (index, path) in hidden.iter().enumerate() {
        if path.is_dir() {
            push(&["--tmpfs".into(), text(path)]);
        } else {
            // Arquivo de histórico que o harness também grava (`history.jsonl`): um vazio da execução no lugar.
            let blank = blanks.join(index.to_string());
            std::fs::write(&blank, b"")?;
            push(&["--bind".into(), text(&blank), text(path)]);
        }
    }
    for path in envelope.visible()? {
        push(&["--bind".into(), text(&path), text(&path)]);
    }
    for (key, value) in &envelope.env {
        push(&["--setenv".into(), key.clone(), value.clone()]);
    }
    push(&["--chdir".into(), text(&envelope.request.copy), "--".into()]);
    push(program);
    Ok(argv)
}
