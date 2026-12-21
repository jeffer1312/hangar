//! O que o assistente pede ao sistema: o PATH refeito antes de cada chamada (spec "PATH"), achar programa nele e rodar sem
//! janela. O PATH do próprio app nunca muda: cada `Command` recebe o seu.
use std::{path::{Path, PathBuf}, process::{Command, Output, Stdio}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

/// Agentes que o instalador conhece (`TODOS_AGENTES` do `install.sh`, `$todosAgentes` do `install.ps1`): id e nome.
pub(crate) const AGENTS: [(&str, &str); 6] = [("claude", "Claude Code"), ("codex", "Codex"), ("pi", "Pi"), ("omp", "omp"), ("kimi", "Kimi Code"),
    ("antigravity", "Antigravity")];

/// O comando de cada id: o Antigravity se chama pelo produto e o binário é `agy` (`programa_agente` dos instaladores).
pub(crate) fn agent_program(id: &str) -> &str {
    match id {
        "antigravity" => "agy",
        other => other,
    }
}

/// Sem isto o Windows abre um console preto por comando.
pub(crate) fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)] { use std::os::windows::process::CommandExt; command.creation_flags(0x0800_0000); }
    command
}

/// `extra` entra no fim, sem repetir; no Windows sem diferenciar maiúsculas (`windows.md`: expandir e acrescentar).
pub(crate) fn merge_path(current: &str, extra: &[String], windows: bool) -> String {
    let sep = if windows { ';' } else { ':' };
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<&str> = Vec::new();
    for entry in current.split(sep).chain(extra.iter().flat_map(|e| e.split(sep))) {
        let entry = entry.trim();
        if entry.is_empty() { continue; }
        if seen.insert(if windows { entry.to_lowercase() } else { entry.to_owned() }) { out.push(entry); }
    }
    out.join(&sep.to_string())
}

pub(crate) fn refreshed_path() -> String {
    merge_path(&std::env::var("PATH").unwrap_or_default(), &extra_path_entries(), cfg!(windows))
}

/// O PATH do registro, expandido: o winget e os instaladores gravam lá, e o app aberto antes segue com o antigo.
#[cfg(windows)]
fn extra_path_entries() -> Vec<String> {
    powershell("[Environment]::ExpandEnvironmentVariables([Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User'))")
        .map(|path| vec![path]).unwrap_or_default()
}

/// `~/.local/bin`, o fnm e o prefixo do npm: onde o instalador põe uv, Node e os agentes.
#[cfg(not(windows))]
fn extra_path_entries() -> Vec<String> {
    let Some(home) = std::env::home_dir() else { return Vec::new() };
    let fnm = std::env::var_os("FNM_DIR").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share/fnm"));
    let mut entries: Vec<String> = [home.join(".local/bin"), fnm.join("aliases/default/bin")].iter()
        .map(|p| p.to_string_lossy().into_owned()).collect();
    let partial = merge_path(&std::env::var("PATH").unwrap_or_default(), &entries, false);
    if let Some(npm) = find_program("npm", &partial)
        && let Ok(out) = hidden(&mut Command::new(npm)).args(["prefix", "-g"]).env("PATH", &partial).output()
        && out.status.success() {
        let prefix = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !prefix.is_empty() { entries.push(Path::new(&prefix).join("bin").to_string_lossy().into_owned()); }
    }
    entries
}

/// Acha `name` no PATH dado. No Windows procura `.exe`, `.cmd` e `.bat` (os atalhos do npm são `.cmd`).
pub(crate) fn find_program(name: &str, path: &str) -> Option<PathBuf> {
    let (sep, names): (char, Vec<String>) = if cfg!(windows) { (';', [".exe", ".cmd", ".bat"].iter().map(|ext| format!("{name}{ext}")).collect()) }
        else { (':', vec![name.to_owned()]) };
    path.split(sep).filter(|dir| !dir.is_empty())
        .find_map(|dir| names.iter().map(|n| Path::new(dir).join(n)).find(|candidate| candidate.is_file()))
}

pub(crate) fn installed_agents(path: &str) -> Vec<&'static str> {
    AGENTS.iter().filter(|(id, _)| find_program(agent_program(id), path).is_some()).map(|(id, _)| *id).collect()
}

/// O 5.1 de todo Windows, pelo caminho fixo: o PATH do app pode não alcançá-lo.
#[cfg(windows)]
pub(crate) fn powershell_exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// Prazo de uma linha de PowerShell: o 5.1 recém-aberto pode passar de 5 s só para subir (`windows.md`).
#[cfg(windows)]
const POWERSHELL_LIMIT: Duration = Duration::from_secs(30);

/// Uma linha de PowerShell sem janela; a saída sai em UTF-8 (caminho com acento no nome do usuário).
#[cfg(windows)]
pub(crate) fn powershell(script: &str) -> Result<String, String> { powershell_within(script, POWERSHELL_LIMIT) }

#[cfg(windows)]
pub(crate) fn powershell_within(script: &str, limit: Duration) -> Result<String, String> {
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}");
    let out = output_within(hidden(&mut Command::new(powershell_exe()))
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]), limit)?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()); }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// A saída do comando, com prazo. Passou dele, a árvore inteira morre (no Windows o filho de um lançador seguraria o cano,
/// `windows.md`; no Linux vai o grupo do filho) e volta erro. A leitura dos canos também tem prazo: um neto que os herdou
/// não prende quem chamou.
pub(crate) fn output_within(command: &mut Command, limit: Duration) -> Result<Output, String> {
    output_within_input(command, None, limit)
}

/// O `output_within` com uma entrada (a senha do `sudo -S`), escrita e fechada antes da espera.
pub(crate) fn output_within_input(command: &mut Command, input: Option<&[u8]>, limit: Duration) -> Result<Output, String> {
    let ran = bounded(command, input, limit)?;
    let status = ran.status.ok_or_else(|| crate::i18n::tr("setup_command_timeout").replace("{s}", &limit.as_secs().to_string()))?;
    Ok(Output { status, stdout: ran.stdout, stderr: ran.stderr })
}

/// O que `bounded_output` colheu. `status` `None`: o prazo estourou e a árvore morreu; a saída é a de até ali. `cut`: um neto
/// segurou um cano depois do fim e a leitura parou no prazo dela.
pub(crate) struct Bounded { pub status: Option<std::process::ExitStatus>, pub stdout: Vec<u8>, pub stderr: Vec<u8>, pub cut: bool }

/// O `output_within` que também devolve a saída de quem estourou o prazo: o relatório mostra até onde o doctor chegou.
pub(crate) fn bounded_output(command: &mut Command, limit: Duration) -> Result<Bounded, String> { bounded(command, None, limit) }

fn bounded(command: &mut Command, input: Option<&[u8]>, limit: Duration) -> Result<Bounded, String> {
    #[cfg(target_os = "linux")]
    { use std::os::unix::process::CommandExt; command.process_group(0); }
    let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
    let mut child = command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    // Entrada pequena: cabe no cano sem esperar leitura. Fechada logo, o filho vê o fim dela.
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) { let _ = std::io::Write::write_all(&mut pipe, input); }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => { kill_tree(&mut child); break None; }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(error.to_string()),
        }
    };
    let ((stdout, out_cut), (stderr, err_cut)) = (collect(out), collect(err));
    Ok(Bounded { status, stdout, stderr, cut: out_cut || err_cut })
}

type Drained = (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<()>, Arc<AtomicBool>);

/// Um fio por cano: encher um deles sem ninguém ler travaria o filho antes do prazo.
fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> Drained {
    let (buf, (tx, rx), stop) = (Arc::new(Mutex::new(Vec::new())), mpsc::channel(), Arc::new(AtomicBool::new(false)));
    let (shared, stopped) = (Arc::clone(&buf), Arc::clone(&stop));
    std::thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                // Depois do corte ninguém mais lê o buffer: o fio sai na próxima leitura e fecha o cano. Um neto calado que
                // segura o cano deixa o fio parado no `read` até ele morrer; o comando principal já voltou, e é só esse fio.
                if n == 0 || stopped.load(Ordering::SeqCst) { break; }
                shared.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]);
            }
        }
        let _ = tx.send(());
    });
    (buf, rx, stop)
}

/// O que o cano deu; `true` quando a leitura não terminou no prazo (um neto ainda o segura) e foi cortada ali.
fn collect((buf, done, stop): Drained) -> (Vec<u8>, bool) {
    let cut = done.recv_timeout(Duration::from_secs(2)).is_err();
    if cut { stop.store(true, Ordering::SeqCst); }
    (std::mem::take(&mut *buf.lock().unwrap_or_else(|e| e.into_inner())), cut)
}

/// Fora do Linux e do Windows só o filho direto morre.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    { let _ = hidden(&mut Command::new("taskkill")).args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status(); }
    // O filho lidera o próprio grupo (`process_group(0)`). O SIGTERM vem antes: o `sudo` o repassa ao comando que roda como
    // root, que o SIGKILL do usuário não alcança; o SIGKILL depois leva o que ficou do usuário.
    #[cfg(target_os = "linux")]
    if let Ok(pgid) = i32::try_from(child.id()) && pgid > 1 {
        unsafe { libc::kill(-pgid, libc::SIGTERM); }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) { std::thread::sleep(Duration::from_millis(50)); }
        unsafe { libc::kill(-pgid, libc::SIGKILL); }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_command_leads_its_own_group_so_the_limit_reaches_the_grandchildren() {
        // Sem o grupo próprio, o sinal ao grupo do prazo não teria a quem chegar além do filho.
        let out = output_within(Command::new("sh").args(["-c", "echo $$; cat /proc/$$/stat"]), Duration::from_secs(120)).unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (pid, stat) = text.split_once('\n').unwrap();
        let group = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(2)).unwrap();
        assert_eq!(group, pid.trim());
    }

    #[cfg(unix)]
    #[test]
    fn command_past_its_limit_is_stopped_and_one_in_time_keeps_its_output() {
        assert!(output_within(Command::new("sh").args(["-c", "sleep 600"]), Duration::from_millis(300)).is_err());
        let out = output_within(Command::new("sh").args(["-c", "echo ok; echo erro >&2"]), Duration::from_secs(120)).unwrap();
        assert!(out.status.success());
        assert_eq!((out.stdout.as_slice(), out.stderr.as_slice()), (&b"ok\n"[..], &b"erro\n"[..]));
    }

    #[cfg(unix)]
    #[test]
    fn the_input_reaches_the_command_and_ends_there() {
        // A senha do `sudo -S -v` vai pela entrada, e o fim dela não deixa o comando esperando mais.
        let out = output_within_input(&mut Command::new("cat"), Some(b"s3nha\n"), Duration::from_secs(120)).unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"s3nha\n");
    }

    #[test]
    fn merge_appends_without_repeating() {
        assert_eq!(merge_path("/usr/bin:/bin", &["/home/dev/.local/bin".into(), "/usr/bin".into(), "".into()], false),
            "/usr/bin:/bin:/home/dev/.local/bin");
        // No Windows a comparação ignora maiúsculas e o separador é `;`.
        assert_eq!(merge_path(r"C:\Windows;C:\Git\cmd", &[r"c:\git\CMD;C:\Users\dev\.local\bin".into()], true),
            r"C:\Windows;C:\Git\cmd;C:\Users\dev\.local\bin");
        assert_eq!(merge_path("", &[], false), "");
    }

    #[test]
    fn finds_programs_and_agents_in_the_given_path() {
        let dir = std::env::temp_dir().join(format!("hangar-system-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = |n: &str| if cfg!(windows) { format!("{n}.cmd") } else { n.to_owned() };
        std::fs::write(dir.join(name("codex")), "").unwrap();
        std::fs::write(dir.join(name("kimi")), "").unwrap();
        std::fs::write(dir.join(name("agy")), "").unwrap();
        let path = dir.to_string_lossy().into_owned();
        assert_eq!(find_program("codex", &path), Some(dir.join(name("codex"))));
        assert_eq!(find_program("claude", &path), None);
        // O `agy` no PATH conta como o id que o instalador aceita.
        assert_eq!(installed_agents(&path), vec!["codex", "kimi", "antigravity"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
