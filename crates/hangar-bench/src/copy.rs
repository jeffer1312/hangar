//! Cópia de partida: a árvore do commit (índice temporário + `checkout-index`), auxiliares por cima,
//! `git init` e o commit base gravado. Sem worktree: ela dividiria o banco de objetos do clone, e o
//! agente acharia o commit da solução. Sem `git archive`: ele tira o que é `export-ignore`.
use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use hangar_core::terminal_process::{CommandTree, OwnedTree, PRIVATE_ENV_KEYS, exit_code, finish, leader_exited};
use tokio::process::Command;

use crate::error::ExecError;
use crate::suite::Case;

/// Prazo do `setup` inteiro de uma cópia; o `case.toml` não tem campo para ele.
pub const SETUP_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// O `git` do bench é local: passar disso é processo preso.
const GIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const TAIL_LINES: usize = 40;
const TAIL_BYTES: u64 = 8 * 1024;

const IDENTITY_NAME: &str = "hangar-bench";
const IDENTITY_EMAIL: &str = "bench@hangar.invalid";
/// Data fixa: as duas cópias do mesmo caso nascem com o mesmo SHA base.
const FIXED_DATE: &str = "946684800 +0000";

/// Variáveis que levariam o `git` (o do bench ou o do `setup`) a outro repositório, índice ou configuração.
const GIT_LOCATION_KEYS: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ATTR_SOURCE",
];

/// Cópia montada. O diff do agente sai sempre contra `base_sha`, mesmo que ele commite ou mude de branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedCopy {
    pub dir: PathBuf,
    pub base_sha: String,
}

/// Fim de um comando com prazo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Finished {
    /// `None` no prazo estourado; morto por sinal é negativo.
    pub code: Option<i32>,
    pub timed_out: bool,
}

/// Monta em `dest` (inexistente ou vazia) a partida do caso: todos os arquivos da árvore do commit
/// (inclusive os `export-ignore`), os auxiliares por cima e um repositório novo com um commit só, cujo
/// SHA volta em [`PreparedCopy::base_sha`]. O clone só é lido: o índice temporário fica fora dele.
///
/// # Errors
///
/// Commit que não está no clone, `dest` com conteúdo, ou um passo de `git` que falhou.
pub async fn prepare(clone: &Path, case: &Case, dest: &Path) -> Result<PreparedCopy, ExecError> {
    let dest = std::path::absolute(dest).map_err(|source| io_error(dest, source))?;
    let (Some(parent), Some(name)) = (dest.parent(), dest.file_name()) else {
        return Err(ExecError::Copy { step: "cópia".to_owned(), detail: format!("{} não serve de pasta", dest.display()) });
    };
    new_dir(&dest)?;
    let commit = format!("{}^{{commit}}", case.commit);
    git(clone, ["cat-file", "-e", commit.as_str()]).await.map_err(|_| ExecError::Copy {
        step: "partida".to_owned(),
        detail: format!("o commit {} não está no clone {} (falta um git fetch?)", case.commit, clone.display()),
    })?;
    let mut index_name = name.to_os_string();
    index_name.push(".index");
    let index = parent.join(index_name);
    remove_entry(&index)?;
    let index_env = [("GIT_INDEX_FILE", index.as_os_str())];
    let tree = format!("{}^{{tree}}", case.commit);
    // A árvore de trabalho aponta para a cópia: assim o clone pode ser um espelho (`--mirror`, sem checkout).
    let checkout_env = [("GIT_INDEX_FILE", index.as_os_str()), ("GIT_WORK_TREE", dest.as_os_str())];
    let extracted = async {
        git_with_env(clone, ["read-tree", tree.as_str()], &index_env).await?;
        git_with_env(clone, ["checkout-index", "-a", "-f"], &checkout_env).await
    }
    .await;
    remove_entry(&index)?;
    extracted?;
    overlay(&case.dir.join("helpers"), &case.helpers, &dest)?;
    committed(dest).await
}

/// Uma partida sem nada: só o repositório novo com o commit base vazio, para quem cria do zero.
///
/// # Errors
///
/// `dest` com conteúdo, ou um passo de `git` que falhou.
pub(crate) async fn prepare_empty(dest: &Path) -> Result<PreparedCopy, ExecError> {
    let dest = std::path::absolute(dest).map_err(|source| io_error(dest, source))?;
    new_dir(&dest)?;
    committed(dest).await
}

/// Cria `dest`, que não pode ter nada dentro.
fn new_dir(dest: &Path) -> Result<(), ExecError> {
    match std::fs::read_dir(dest).map(|mut entries| entries.next().is_some()) {
        Ok(true) => {
            return Err(ExecError::Copy { step: "cópia".to_owned(), detail: format!("{} já existe e não está vazia", dest.display()) });
        }
        Ok(false) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(source) => return Err(io_error(dest, source)),
    }
    std::fs::create_dir_all(dest).map_err(|source| io_error(dest, source))
}

/// O repositório novo em `dest`, com o que houver nele no commit base.
async fn committed(dest: PathBuf) -> Result<PreparedCopy, ExecError> {
    git(&dest, ["init", "-q"]).await?;
    // `-f`: arquivo versionado que casa com o `.gitignore` também é da partida.
    git(&dest, ["add", "-A", "-f"]).await?;
    git(&dest, ["commit", "-q", "--no-verify", "--allow-empty", "-m", "partida"]).await?;
    let head = git(&dest, ["rev-parse", "HEAD"]).await?;
    let base_sha = String::from_utf8_lossy(&head).trim().to_owned();
    Ok(PreparedCopy { dir: dest, base_sha })
}

/// O que o agente mudou desde a partida, em formato que o `git apply --binary` aceita: arquivos novos
/// entram, o que ele commitou entra, pasta ignorada (`.venv`, `node_modules`) não.
///
/// # Errors
///
/// `git add` ou `git diff` que falhou (o agente apagou o `.git`, por exemplo).
pub async fn agent_diff(copy: &PreparedCopy) -> Result<Vec<u8>, ExecError> {
    git(&copy.dir, ["add", "-A"]).await?;
    git(&copy.dir, [
        "diff",
        "--binary",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        copy.base_sha.as_str(),
        "--",
    ])
    .await
}

/// Roda as linhas do `setup` na ordem, cada uma por shell em `dir`, com a saída em `log`. O prazo vale
/// para todas juntas. Quem grava o tempo mede em volta da chamada.
///
/// # Errors
///
/// `ExecError::Setup` na primeira linha que sai diferente de 0 ou estoura o prazo, com a cauda do log.
pub async fn run_setup(case: &Case, dir: &Path, log: &Path, timeout: Duration) -> Result<(), ExecError> {
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    for line in &case.setup {
        let outcome = match run_logged(line, dir, log, deadline.as_mut()).await? {
            Finished { timed_out: true, .. } => format!("passou do prazo de {} s", timeout.as_secs()),
            Finished { code: Some(0), .. } => continue,
            Finished { code: Some(code), .. } => format!("saiu com {code}"),
            Finished { code: None, .. } => "saiu sem código".to_owned(),
        };
        return Err(ExecError::Setup { command: line.clone(), outcome, log: log.to_owned(), tail: tail(log) });
    }
    Ok(())
}

/// Copia `files` (relativos a `from`) para `to`, por cima do que houver. Link simbólico no caminho
/// vira pasta de verdade antes: um diff com `tests -> /outro/lugar` não escreve fora da cópia.
pub(crate) fn overlay(from: &Path, files: &[PathBuf], to: &Path) -> Result<(), ExecError> {
    for relative in files {
        if let Some(parent) = relative.parent() {
            real_dirs(to, parent)?;
        }
        let target = to.join(relative);
        remove_entry(&target)?;
        std::fs::copy(from.join(relative), &target).map_err(|source| io_error(&target, source))?;
    }
    Ok(())
}

/// Uma linha por shell, com prazo e a saída anexada em `log`. Ao fim, o grupo inteiro cai: processo
/// deixado em segundo plano não continua mexendo numa cópia que vai ser apagada.
pub(crate) async fn run_logged(line: &str, dir: &Path, log: &Path, deadline: impl Future<Output = ()>) -> Result<Finished, ExecError> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent).map_err(|source| io_error(parent, source))?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(log).map_err(|source| io_error(log, source))?;
    writeln!(file, "$ {line}").map_err(|source| io_error(log, source))?;
    let stdout = file.try_clone().map_err(|source| io_error(log, source))?;
    let mut command = shell(line);
    command.current_dir(dir).stdout(Stdio::from(stdout)).stderr(Stdio::from(file));
    scrub(&mut command);
    contained(command, deadline).await.map_err(|source| io_error(dir, source))
}

/// Derruba a árvore quando o futuro que espera por ela é largado no meio (prazo de quem chama,
/// Ctrl+C): sem isso o líder morreria pelo `kill_on_drop` e o resto do grupo ficaria rodando.
struct KillOnDrop {
    tree: CommandTree,
    armed: bool,
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.tree.terminate();
        }
    }
}

/// Espera o líder até `deadline` terminar e depois derruba o grupo (no Windows, o Job) de qualquer jeito.
/// O prazo chega como futuro para várias linhas dividirem o mesmo `Sleep`.
pub(crate) async fn contained(mut command: Command, deadline: impl Future<Output = ()>) -> io::Result<Finished> {
    command.stdin(Stdio::null()).kill_on_drop(true);
    let mut guard = KillOnDrop { tree: CommandTree::configure(&mut command)?, armed: false };
    let mut child = command.spawn()?;
    if let Err(error) = guard.tree.attach(&child) {
        let _ = child.kill().await;
        return Err(error);
    }
    guard.armed = true;
    let exited = tokio::select! {
        result = leader_exited(&mut child) => Some(result),
        () = deadline => None,
    };
    finish(&mut guard.tree).await;
    // Grupo vazio: o líder ainda não recolhido segura o número dele até aqui.
    guard.armed = false;
    let status = child.wait().await?;
    match exited {
        Some(result) => result.map(|()| Finished { code: exit_code(status), timed_out: false }),
        None => Ok(Finished { code: None, timed_out: true }),
    }
}

/// `sh -c` no Unix; `cmd /D /S /C "…"` no Windows, que tira só as aspas de fora e roda o resto como veio.
pub(crate) fn shell(line: &str) -> Command {
    #[cfg(unix)]
    {
        let mut command = Command::new("sh");
        command.arg("-c").arg(line);
        command
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("cmd");
        command.args(["/D", "/S", "/C"]).raw_arg(format!("\"{line}\""));
        command
    }
}

/// Caminho como uma palavra só para o shell de [`shell`].
pub(crate) fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { format!("\"{text}\"") } else { format!("'{}'", text.replace('\'', r"'\''")) }
}

/// Cauda do log para a mensagem de erro; log ilegível vira o motivo.
pub(crate) fn tail(log: &Path) -> String {
    let read = || -> io::Result<String> {
        let mut file = std::fs::File::open(log)?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    match read() {
        Ok(text) => {
            let lines: Vec<&str> = text.trim_end().lines().collect();
            lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
        }
        Err(error) => format!("(log ilegível: {error})"),
    }
}

pub(crate) fn io_error(path: &Path, source: io::Error) -> ExecError {
    ExecError::Io { path: path.to_owned(), source }
}

/// Apaga arquivo, link ou pasta; o que não existe já está apagado.
pub(crate) fn remove_entry(path: &Path) -> Result<(), ExecError> {
    match hangar_core::fs::remove_tree(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_error(path, error)),
        _ => Ok(()),
    }
}

/// `git` do bench: sem a configuração global e do sistema, sem hooks, identidade e data fixas e o
/// ambiente sem a autoridade do servidor. Devolve a saída padrão.
pub(crate) async fn git<I, S>(dir: &Path, args: I) -> Result<Vec<u8>, ExecError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git_with_env(dir, args, &[]).await
}

/// [`git`] com variáveis a mais (o índice temporário da partida).
async fn git_with_env<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Result<Vec<u8>, ExecError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<OsString> = args.into_iter().map(|arg| arg.as_ref().to_owned()).collect();
    let step = format!("git {}", args.first().map(|arg| arg.to_string_lossy()).unwrap_or_default());
    let mut command = plain_command("git", dir);
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", IDENTITY_NAME)
        .env("GIT_AUTHOR_EMAIL", IDENTITY_EMAIL)
        .env("GIT_AUTHOR_DATE", FIXED_DATE)
        .env("GIT_COMMITTER_NAME", IDENTITY_NAME)
        .env("GIT_COMMITTER_EMAIL", IDENTITY_EMAIL)
        .env("GIT_COMMITTER_DATE", FIXED_DATE)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.autocrlf=false", "-c", "core.fsmonitor=false"])
        .args(["-c", "commit.gpgSign=false", "-c", "init.defaultBranch=main"])
        // O `~/.config/git/ignore` e os atributos de quem roda esconderiam arquivos novos do agente.
        .args(["-c", "core.excludesFile=/dev/null", "-c", "core.attributesFile=/dev/null"])
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .envs(env.iter().copied())
        .args(&args);
    captured(command, &step).await
}

/// O git lê a pasta e ela tem todos os `commits`; sem nenhum, basta ser um repositório. Bloqueia.
///
/// # Errors
///
/// O motivo que o git deu, ou o de ele não ter aberto.
pub(crate) fn has_commits(clone: &Path, commits: &[&str]) -> Result<(), String> {
    let mut command = std::process::Command::new("git");
    for key in PRIVATE_ENV_KEYS.iter().chain(GIT_LOCATION_KEYS.iter()) {
        command.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // Clone parcial buscaria no remoto o commit que falta.
    command.current_dir(clone).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_TERMINAL_PROMPT", "0").env("GIT_NO_LAZY_FETCH", "1");
    if commits.is_empty() {
        command.args(["rev-parse", "--git-dir"]);
    } else {
        command.args(["rev-list", "--no-walk", "--quiet"]).args(commits);
    }
    let output = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|error| format!("git: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(said.lines().find(|line| !line.trim().is_empty()).map_or_else(|| output.status.to_string(), |line| line.trim().to_owned()))
}

fn plain_command(program: &str, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(dir);
    scrub(&mut command);
    command
}

pub(crate) fn scrub(command: &mut Command) {
    for key in PRIVATE_ENV_KEYS.iter().chain(GIT_LOCATION_KEYS.iter()) {
        command.env_remove(key);
    }
}

/// Comando curto com a saída em memória e prazo de [`GIT_TIMEOUT`].
async fn captured(mut command: Command, step: &str) -> Result<Vec<u8>, ExecError> {
    let failed = |detail: String| ExecError::Copy { step: step.to_owned(), detail };
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let tree = CommandTree::configure(&mut command).map_err(|error| failed(error.to_string()))?;
    let mut guard = KillOnDrop { tree, armed: false };
    let child = command.spawn().map_err(|error| failed(error.to_string()))?;
    guard.tree.attach(&child).map_err(|error| failed(error.to_string()))?;
    guard.armed = true;
    let waited = tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output()).await;
    if waited.is_err() {
        finish(&mut guard.tree).await;
    }
    guard.armed = false;
    match waited {
        Ok(Ok(output)) if output.status.success() => Ok(output.stdout),
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let code = exit_code(output.status).map_or_else(|| "sem código".to_owned(), |code| code.to_string());
            Err(failed(if stderr.is_empty() { format!("saiu com {code}") } else { stderr }))
        }
        Ok(Err(error)) => Err(failed(error.to_string())),
        Err(_) => Err(failed(format!("passou do prazo de {} s", GIT_TIMEOUT.as_secs()))),
    }
}

/// Pastas de `relative` sob `root`, trocando link ou arquivo no caminho por pasta.
pub(crate) fn real_dirs(root: &Path, relative: &Path) -> Result<(), ExecError> {
    let mut current = root.to_owned();
    for part in relative.components() {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() => continue,
            Ok(_) => remove_entry(&current)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(io_error(&current, source)),
        }
        std::fs::create_dir(&current).map_err(|source| io_error(&current, source))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O `finish` só devolve com o grupo sem processo vivo: o que sobra é zumbi à espera do init, ou nada.
    #[cfg(target_os = "linux")]
    fn alive(pid: &str) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| !stat.rsplit(')').next().is_some_and(|rest| rest.trim_start().starts_with('Z')))
    }

    #[cfg(unix)]
    #[test]
    fn shell_quote_survives_a_single_quote() {
        assert_eq!(shell_quote(Path::new("/tmp/it's/junit.xml")), r"'/tmp/it'\''s/junit.xml'");
    }

    #[cfg(unix)]
    #[test]
    fn overlay_replaces_a_symlinked_folder_instead_of_writing_through_it() {
        let root = tempfile::tempdir().unwrap();
        let (from, to, outside) = (root.path().join("from"), root.path().join("to"), root.path().join("outside"));
        for dir in [from.join("tests"), to.clone(), outside.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(from.join("tests").join("conftest.py"), "novo\n").unwrap();
        std::os::unix::fs::symlink(&outside, to.join("tests")).unwrap();
        overlay(&from, &[PathBuf::from("tests").join("conftest.py")], &to).unwrap();
        assert!(std::fs::symlink_metadata(to.join("tests")).unwrap().is_dir());
        assert_eq!(std::fs::read_to_string(to.join("tests").join("conftest.py")).unwrap(), "novo\n");
        assert!(!outside.join("conftest.py").exists());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn deadline_kills_the_whole_group() {
        let root = tempfile::tempdir().unwrap();
        let fifo = root.path().join("pid");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let mut command = shell(&format!("sleep 30 & echo $! > {}; wait", shell_quote(&fifo)));
        command.current_dir(root.path());
        // O prazo vence quando o shell conta o pid do filho: nessa hora o grupo tem os dois vivos.
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let deadline = async move {
            let pid = tokio::fs::read_to_string(&fifo).await.unwrap();
            sender.send(pid.trim().to_owned()).unwrap();
        };
        let finished = contained(command, deadline).await.unwrap();
        assert_eq!(finished, Finished { code: None, timed_out: true });
        let pid = receiver.await.unwrap();
        assert!(!alive(&pid), "sleep {pid} continua vivo depois do prazo");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn leftover_background_process_dies_when_the_line_ends() {
        let root = tempfile::tempdir().unwrap();
        let pid_file = root.path().join("pid");
        let mut command = shell(&format!("sleep 30 & echo $! > {}", shell_quote(&pid_file)));
        command.current_dir(root.path());
        let finished = contained(command, std::future::pending::<()>()).await.unwrap();
        assert_eq!(finished, Finished { code: Some(0), timed_out: false });
        let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_owned();
        assert!(!alive(&pid), "sleep {pid} sobreviveu ao fim da linha");
    }
}
