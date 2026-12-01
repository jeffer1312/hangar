//! Programas que o condutor chama: git, a checagem do plano em shell e o `hangar-send`.
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use hangar_core::pycompat::py;

use super::Failure;

pub(crate) enum Ended {
    Exited(ExitStatus),
    TimedOut,
}

/// O processo e tudo o que ele abriu, para o prazo levar a árvore inteira: filho de hook que
/// segura a saída não prende a espera.
struct Group {
    #[cfg(unix)]
    leader: libc::pid_t,
    #[cfg(windows)]
    tree: hangar_core::terminal_process::CommandTree,
}

impl Group {
    fn configure(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            Ok(Self { leader: 0 })
        }
        #[cfg(windows)]
        {
            Ok(Self { tree: hangar_core::terminal_process::CommandTree::configure_std(command)? })
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = command;
            Ok(Self {})
        }
    }

    fn attach(&mut self, child: &mut Child) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.leader = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
        }
        #[cfg(windows)]
        if let Err(error) = self.tree.attach_std(child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let _ = child;
        Ok(())
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        if self.leader > 0 {
            // SAFETY: kill só recebe números; o grupo é o do filho, criado com process_group(0).
            unsafe { libc::kill(-self.leader, libc::SIGKILL) };
        }
        #[cfg(windows)]
        {
            use hangar_core::terminal_process::OwnedTree;
            let _ = self.tree.terminate();
        }
    }
}

/// Roda com as saídas já escolhidas por quem chama; no fim do prazo mata o grupo.
pub(crate) fn run_bounded(command: &mut Command, timeout: Duration) -> io::Result<Ended> {
    let mut group = Group::configure(command)?;
    let mut child = command.spawn()?;
    group.attach(&mut child)?;
    let (sender, receiver) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let _ = sender.send(child.wait());
    });
    let ended = match receiver.recv_timeout(timeout) {
        Ok(status) => Ended::Exited(status?),
        Err(_) => {
            group.kill();
            // O líder já recebeu o sinal: a espera acaba e recolhe o processo.
            let _ = receiver.recv();
            Ended::TimedOut
        }
    };
    let _ = waiter.join();
    Ok(ended)
}

/// As saídas vão a arquivos temporários, não a canos: neto vivo com o cano aberto não segura a leitura.
pub(crate) fn captured(command: &mut Command, timeout: Duration) -> io::Result<(Ended, String, String)> {
    let mut out = tempfile::tempfile()?;
    let mut err = tempfile::tempfile()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone()?))
        .stderr(Stdio::from(err.try_clone()?));
    let ended = run_bounded(command, timeout)?;
    Ok((ended, read_back(&mut out)?, read_back(&mut err)?))
}

fn read_back(file: &mut File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// O `returncode` do Python: morto por sinal é o sinal negativo.
pub(crate) fn return_code(status: ExitStatus) -> i32 {
    hangar_core::terminal_process::exit_code(status).unwrap_or(-1)
}

/// `texto.strip()[:200]`.
pub(crate) fn head(text: &str) -> String {
    py::strip(text).chars().take(200).collect()
}

/// `git -c core.quotePath=false -C <repo> …`: caminho acentuado sem escape, senão escaparia do glob
/// dos intocáveis. Falha vira erro do orq com o começo do stderr.
pub(crate) fn git(repo: &str, args: &[&str]) -> Result<String, Failure> {
    let output = Command::new("git")
        .args(["-c", "core.quotePath=false", "-C", repo])
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(Failure::Orq(format!(
            "git {}: {}",
            args.join(" "),
            head(&String::from_utf8_lossy(&output.stderr))
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `git -C <repo> …` que só responde sim ou não pelo código de saída.
pub(crate) fn git_succeeds(repo: &str, args: &[&str]) -> Result<bool, Failure> {
    let status = Command::new("git")
        .args(["-C", repo])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    Ok(status.success())
}

/// `shell=True` do Python: `/bin/sh -c` no Unix, `cmd /c "…"` no Windows.
pub(crate) fn shell(line: &str, cwd: &Path) -> Command {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let program = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
        let mut command = Command::new(program);
        command.raw_arg(format!("/c \"{line}\""));
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", line]);
        command
    };
    command.current_dir(cwd);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_command_past_the_deadline_is_killed_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        // O neto segura a saída: sem matar o grupo, a leitura do arquivo ainda veria o "depois".
        let line = "(sleep 30; echo depois) & sleep 30";
        let (ended, out, _) = captured(&mut shell(line, dir.path()), Duration::from_millis(100)).unwrap();
        assert!(matches!(ended, Ended::TimedOut));
        assert_eq!(out, "");
    }

    #[test]
    fn captured_output_and_python_return_code() {
        let dir = tempfile::tempdir().unwrap();
        let (ended, out, err) =
            captured(&mut shell("echo fora; echo dentro >&2; exit 3", dir.path()), Duration::from_secs(60)).unwrap();
        let Ended::Exited(status) = ended else { panic!("o comando acabou antes do prazo") };
        assert_eq!((return_code(status), out.as_str(), err.as_str()), (3, "fora\n", "dentro\n"));
    }
}
