//! O script de instalação roda destacado do app e escreve num arquivo que o app acompanha (spec "Destacado do app"):
//! fechar o app não mata a instalação, e reabrir lê o arquivo do começo e retoma. O `state.json` guarda a pasta, as escolhas
//! e as execuções; nunca senha.
use std::{ffi::OsString, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};
use serde::{Deserialize, Serialize};
use super::local::Mode;
use super::system::refreshed_path;

pub(crate) const REPO: &str = "jeffer1312/hangar";
/// Commit em que este app foi compilado (`build.rs`).
pub(crate) const COMMIT: &str = env!("HANGAR_NATIVE_COMMIT");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Kind { Check, Install }

impl Kind { fn name(self) -> &'static str { match self { Kind::Check => "check", Kind::Install => "install" } } }

/// Como a pessoa chega ao Hangar fora do Wi-Fi de casa. O Connect é ligado pelo app depois da instalação; o script só
/// mexe na Tailscale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Access { Home, #[default] Connect, Tailscale }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredOptions", into = "StoredOptions")]
pub(crate) struct Options {
    pub agents: Vec<String>,
    pub access: Access,
    /// `-ConsertarRoda` (Windows, só a instalação): reinicia o psmux e fecha as sessões; só depois de a pessoa confirmar.
    pub fix_mouse_wheel: bool,
}

/// Forma gravada no `state.json`: o `outside` continua indo para o app de antes do `access` retomar depois de voltar de
/// versão, e um `state.json` que só tem ele vira Tailscale ou Wi-Fi de casa.
#[derive(Serialize, Deserialize)]
struct StoredOptions {
    agents: Vec<String>,
    #[serde(default)]
    access: Option<Access>,
    #[serde(default)]
    outside: bool,
    #[serde(default)]
    fix_mouse_wheel: bool,
}

impl From<StoredOptions> for Options {
    fn from(s: StoredOptions) -> Self {
        let access = s.access.unwrap_or(if s.outside { Access::Tailscale } else { Access::Home });
        Options { agents: s.agents, access, fix_mouse_wheel: s.fix_mouse_wheel }
    }
}

impl From<Options> for StoredOptions {
    fn from(o: Options) -> Self {
        StoredOptions { agents: o.agents, access: Some(o.access), outside: o.access == Access::Tailscale, fix_mouse_wheel: o.fix_mouse_wheel }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct RunRecord {
    pub kind: Kind,
    pub log: PathBuf,
    pub pid: u32,
    /// Hora de início do processo (`identity`): sem ela, um pid reaproveitado depois de reiniciar passaria pelo script.
    /// Ausente num `state.json` antigo = não está vivo.
    #[serde(default)]
    pub started: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SetupState {
    /// Decidido no começo; a retomada de uma instalação começada não o muda.
    #[serde(default)]
    pub mode: Mode,
    pub dest: PathBuf,
    pub options: Options,
    /// O script que ainda roda pede senha com este código; reabrir o app tem de aceitá-lo.
    pub askpass_code: String,
    pub check: Option<RunRecord>,
    pub install: Option<RunRecord>,
}

pub(crate) struct Launch {
    pub kind: Kind,
    pub bootstrap: PathBuf,
    pub mode: Mode,
    pub dest: PathBuf,
    pub options: Options,
    pub log: PathBuf,
    pub token: Option<String>,
    pub askpass: Option<(PathBuf, String)>,
}

pub(crate) fn bootstrap_name(windows: bool) -> &'static str { if windows { "bootstrap.ps1" } else { "bootstrap.sh" } }

pub(crate) fn bootstrap_url(commit: &str, windows: bool) -> String {
    format!("https://raw.githubusercontent.com/{REPO}/{commit}/{}", bootstrap_name(windows))
}

/// O app da `beta` instala o pacote da `beta`; qualquer outro canal, o `latest`.
pub(crate) fn is_beta(built: Option<&str>) -> bool { built == Some("beta") }

/// Spec "Opções novas". A conferência leva as mesmas escolhas: ela lista os agentes escolhidos na tela 2.
/// Pasta no bootstrap = clone: o pacote não leva pasta nenhuma. Só a Tailscale liga o `tailscale serve` no script.
pub(crate) fn script_args(kind: Kind, options: &Options, mode: Mode, dest: &Path, windows: bool, beta: bool) -> Vec<String> {
    let agents = options.agents.join(",");
    let tailscale = if options.access == Access::Tailscale { "sim" } else { "nao" };
    let mut args = if windows {
        vec!["-App".to_owned(), "-Agentes".into(), agents, "-Tailscale".into(), tailscale.into(), "-SemNativo".into()]
    } else {
        let folder = (mode == Mode::Git).then(|| dest.to_string_lossy().into_owned());
        folder.into_iter().chain(["--app".into(), format!("--agentes={agents}"), format!("--tailscale={tailscale}"), "--sem-nativo".into()]).collect()
    };
    if kind == Kind::Check { args.push(if windows { "-SoChecar" } else { "--check" }.into()); }
    if windows && kind == Kind::Install && options.fix_mouse_wheel { args.push("-ConsertarRoda".into()); }
    if !windows && mode == Mode::Package && beta { args.push("--beta".into()); }
    args
}

/// Ambiente do script que depende do modo. No Windows a pasta do clone vai em `CP_DESTINO` e o canal do pacote em `CP_CANAL`.
pub(crate) fn script_env(mode: Mode, dest: &Path, windows: bool, beta: bool) -> Vec<(&'static str, OsString)> {
    match (windows, mode) {
        (false, _) => Vec::new(),
        (true, Mode::Git) => vec![("CP_DESTINO", dest.as_os_str().to_owned())],
        (true, Mode::Package) => if beta { vec![("CP_CANAL", "beta".into())] } else { Vec::new() },
    }
}

/// O ambiente que só o script recebe. O agente do plano 3 nunca recebe `HANGAR_TOKEN` nem o askpass.
pub(crate) fn child_env(token: Option<&str>, askpass: Option<(&Path, &str)>, path: &str) -> Vec<(String, String)> {
    let mut env = vec![("PATH".to_owned(), path.to_owned())];
    if let Some(token) = token { env.push(("HANGAR_TOKEN".into(), token.into())); }
    if let Some((wrapper, code)) = askpass {
        env.push(("HANGAR_ASKPASS".into(), wrapper.to_string_lossy().into_owned()));
        env.push((crate::app::ASKPASS_CODE_ENV.into(), code.into()));
    }
    env
}

pub(crate) fn spawn(launch: &Launch) -> Result<u32, String> {
    if let Some(dir) = launch.log.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
    let out = std::fs::File::create(&launch.log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut command = command_for(launch);
    command.stdin(Stdio::null()).stdout(out).stderr(err);
    let askpass = launch.askpass.as_ref().map(|(wrapper, code)| (wrapper.as_path(), code.as_str()));
    for (key, value) in child_env(launch.token.as_deref(), askpass, &refreshed_path()) { command.env(key, value); }
    detach(&mut command);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    // Sem o `wait`, o filho que acaba vira zumbi enquanto o app estiver aberto.
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(pid)
}

#[cfg(windows)]
fn command_for(launch: &Launch) -> Command {
    let mut command = Command::new(super::system::powershell_exe());
    command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&launch.bootstrap);
    with_script(command, launch, true)
}

#[cfg(not(windows))]
fn command_for(launch: &Launch) -> Command {
    let mut command = Command::new("bash");
    command.arg(&launch.bootstrap);
    with_script(command, launch, false)
}

fn with_script(mut command: Command, launch: &Launch, windows: bool) -> Command {
    let beta = is_beta(crate::update::built_channel());
    command.args(script_args(launch.kind, &launch.options, launch.mode, &launch.dest, windows, beta));
    // Herdados do ambiente do app: `CP_DESTINO`/`CP_DEV` mandariam o bootstrap para o clone, e `CP_CANAL` trocaria o canal.
    if launch.mode == Mode::Package { for key in ["CP_DESTINO", "CP_DEV", "CP_CANAL"] { command.env_remove(key); } }
    command.envs(script_env(launch.mode, &launch.dest, windows, beta));
    command
}

/// Sessão nova: sem terminal de controle, o script nunca acha o terminal de onde o app foi aberto (`/dev/tty`).
#[cfg(target_os = "linux")]
pub(crate) fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    unsafe { command.pre_exec(|| { libc::setsid(); Ok(()) }); }
}

#[cfg(windows)]
pub(crate) fn detach(command: &mut Command) { super::system::hidden(command); }

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn detach(_: &mut Command) {}

/// Só para provar telas: `HANGAR_SETUP_BOOTSTRAP=<script>` usa este arquivo e o app pula a própria cópia.
pub(crate) fn test_bootstrap() -> Option<PathBuf> { std::env::var_os("HANGAR_SETUP_BOOTSTRAP").map(PathBuf::from).filter(|p| p.is_file()) }

pub(crate) async fn fetch_bootstrap(dir: &Path, windows: bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let target = dir.join(bootstrap_name(windows));
    if let Some(local) = test_bootstrap() {
        std::fs::copy(&local, &target).map_err(|e| e.to_string())?;
        return Ok(target);
    }
    if COMMIT.is_empty() { return Err("HANGAR_NATIVE_COMMIT".into()); }
    let url = bootstrap_url(COMMIT, windows);
    let client = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    let bytes = client.get(&url).send().await.and_then(reqwest::Response::error_for_status).map_err(|e| format!("{url}: {e}"))?
        .bytes().await.map_err(|e| e.to_string())?;
    std::fs::write(&target, &bytes).map_err(|e| e.to_string())?;
    Ok(target)
}

pub(crate) fn state_dir() -> Option<PathBuf> { Some(crate::appearance::dir()?.join("setup")) }

/// Saída de cada execução na pasta de logs do Hangar (`crate::log_dir()`), uma por execução.
pub(crate) fn log_path(kind: Kind) -> PathBuf {
    crate::log_dir().join("setup").join(format!("{}-{}.log", chrono::Local::now().format("%Y%m%d-%H%M%S"), kind.name()))
}

pub(crate) fn load_state() -> Option<SetupState> { load_state_at(&state_dir()?) }

pub(crate) fn load_state_at(dir: &Path) -> Option<SetupState> { serde_json::from_slice(&std::fs::read(dir.join("state.json")).ok()?).ok() }

pub(crate) fn save_state(state: &SetupState) -> std::io::Result<()> {
    save_state_at(&state_dir().ok_or_else(|| std::io::Error::other("sem pasta de configuração"))?, state)
}

pub(crate) fn save_state_at(dir: &Path, state: &SetupState) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("state.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)] {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(&tmp)?, serde_json::to_string(state).map_err(std::io::Error::other)?.as_bytes())?;
    std::fs::rename(tmp, dir.join("state.json"))
}

pub(crate) fn clear_state() {
    if let Some(dir) = state_dir() { let _ = std::fs::remove_file(dir.join("state.json")); }
}

/// O que se sabe do processo: a hora de início, a prova de que não existe mais, ou nada (leitura falhou).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Identity { Known(String), Gone, Unknown }

/// Identifica o processo além do número: o pid volta a ser usado, a hora de início não.
pub(crate) fn identity(pid: u32) -> Option<String> {
    match read_identity(pid) { Identity::Known(started) => Some(started), _ => None }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_identity(pid: u32) -> Identity {
    if pid == 0 || pid > i32::MAX as u32 { return Identity::Gone; }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(text) => parse_start(&text).map_or(Identity::Unknown, Identity::Known),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Identity::Gone,
        Err(_) => Identity::Unknown,
    }
}

/// Campo 22 de `/proc/<pid>/stat`; o nome (campo 2) pode ter espaço e parêntese, então conta depois do último `)`.
#[cfg(any(target_os = "linux", test))]
fn parse_start(stat: &str) -> Option<String> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(19).map(str::to_owned)
}

/// Sentinela impressa pelo script, nunca o texto de erro (localizado) do PowerShell.
#[cfg(any(windows, test))]
fn parse_windows_identity(out: &str) -> Identity {
    match out.trim() {
        "gone" => Identity::Gone,
        number if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => Identity::Known(number.to_owned()),
        _ => Identity::Unknown,
    }
}

#[cfg(windows)]
pub(crate) fn read_identity(pid: u32) -> Identity {
    if pid == 0 || pid > i32::MAX as u32 { return Identity::Gone; }
    let script = format!("$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p) {{ $p.StartTime.ToFileTimeUtc() }} else {{ 'gone' }}");
    super::system::powershell(&script).map_or(Identity::Unknown, |out| parse_windows_identity(&out))
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_identity(_: u32) -> Identity { Identity::Unknown }

/// O pid só vale se for o mesmo processo que o app iniciou; pid 0 e fora da faixa do sistema nunca valem.
fn same_process(pid: u32, started: &str) -> bool {
    pid != 0 && pid <= i32::MAX as u32 && !started.is_empty() && identity(pid).as_deref() == Some(started)
}

/// Só a prova conta como morto: o pid sumiu ou já é de outro processo. Leitura que falhou (`Unknown`) não é morte, e
/// registro sem hora de início nunca é adotado.
pub(crate) fn is_gone(started: &str, now: &Identity) -> bool {
    match now {
        _ if started.is_empty() => true,
        Identity::Gone => true,
        Identity::Known(id) => id != started,
        Identity::Unknown => false,
    }
}

pub(crate) fn gone(pid: u32, started: &str) -> bool { is_gone(started, &read_identity(pid)) }

/// O `Eleva-E-Roda` do `install.ps1` grava aqui o pid do processo elevado enquanto ele roda e o apaga ao terminar: o
/// `taskkill /T` sem administrador não alcança esse processo.
pub(crate) fn elevated_pid_file() -> PathBuf { crate::log_dir().join("setup").join("elevado.pid") }

/// A conferência do elevado imprime o pid vivo ou `none`.
#[cfg(any(windows, test))]
fn parse_elevated(out: &str) -> Option<u32> { out.trim().parse().ok().filter(|pid| *pid != 0) }

/// O pid elevado ainda vivo desta execução. Vale só arquivo gravado depois do início do script (`since`, a hora de
/// início dele) e processo que não nasceu depois do arquivo: um pid reaproveitado nunca recebe o UAC de encerrar. O que
/// não vale é apagado. `Err`: a conferência não respondeu, e isso não prova que ele saiu.
#[cfg(windows)]
pub(crate) fn elevated_alive(since: &str) -> Result<Option<u32>, String> {
    let file = elevated_pid_file().to_string_lossy().replace('\'', "''");
    let since: u64 = since.parse().unwrap_or(0);
    let script = format!(concat!(
        "$f = '{file}'; if (-not (Test-Path -LiteralPath $f)) {{ 'none'; exit }}; $i = Get-Item -LiteralPath $f; ",
        "$t = \"$(Get-Content -LiteralPath $f -TotalCount 1)\".Trim(); $id = 0; $p = $null; ",
        "if ([int]::TryParse($t, [ref]$id) -and $id -gt 0 -and $i.LastWriteTime.ToFileTimeUtc() -ge {since}) ",
        "{{ $p = Get-Process -Id $id -ErrorAction SilentlyContinue }}; ",
        // Processo elevado pode negar a hora de início a quem não é administrador: sem ela, vale o arquivo.
        "$s = $null; if ($p) {{ try {{ $s = $p.StartTime }} catch {{}} }}; ",
        "if ($p -and -not ($s -and $s -gt $i.LastWriteTime.AddSeconds(5))) {{ $id }} ",
        "else {{ Remove-Item -LiteralPath $f -ErrorAction SilentlyContinue; 'none' }}"), file = file, since = since);
    super::system::powershell(&script).map(|out| parse_elevated(&out))
        .inspect_err(|why| crate::log_line(&format!("assistente: elevado não conferido: {why}")))
}

#[cfg(not(windows))]
pub(crate) fn elevated_alive(_: &str) -> Result<Option<u32>, String> { Ok(None) }

/// O número gravado no arquivo, sem conferir o processo: só mantém a trava quando a conferência não respondeu.
pub(crate) fn elevated_recorded() -> Option<u32> {
    std::fs::read_to_string(elevated_pid_file()).ok()?.trim().parse().ok().filter(|pid| *pid != 0)
}

/// "Encerrar com permissão de administrador": um UAC para um PowerShell elevado que confere o processo e só então roda o
/// `taskkill` da árvore, com prazo (UAC sem resposta não pode prender a tela).
#[cfg(windows)]
pub(crate) fn stop_elevated(pid: u32) -> Result<(), String> {
    let file = elevated_pid_file().to_string_lossy().replace('\'', "''");
    // Como administrador a hora de início é legível: processo nascido depois da gravação do arquivo é outro com o mesmo
    // número e não morre. A folga de 5 s é a mesma de `elevated_alive`.
    let elevated = format!(concat!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if (-not $p) {{ exit 0 }}; ",
        "if ($p.StartTime.ToFileTimeUtc() -gt (WRITTEN + 50000000)) {{ exit 3 }}; ",
        "& \"$env:SystemRoot\\System32\\taskkill.exe\" /PID {pid} /T /F | Out-Null; exit $LASTEXITCODE"), pid = pid);
    let script = format!(concat!(
        "$f = '{file}'; if (-not (Test-Path -LiteralPath $f)) {{ 'gone'; exit }}; ",
        "$w = (Get-Item -LiteralPath $f).LastWriteTime.ToFileTimeUtc(); ",
        "$c = '{elevated}' -replace 'WRITTEN', $w; ",
        "$e = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($c)); ",
        "try {{ $p = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\\WindowsPowerShell\\v1.0\\powershell.exe') ",
        "-ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand',$e -Verb RunAs -WindowStyle Hidden -PassThru; ",
        // Sem guardar o handle, o PowerShell 5.1 devolve o ExitCode vazio.
        "$null = $p.Handle; if ($p.WaitForExit(120000)) {{ \"exit $($p.ExitCode)\" }} else {{ 'timeout' }} }} catch {{ 'cancelled' }}"),
        file = file, elevated = elevated.replace('\'', "''"));
    match super::system::powershell_within(&script, Duration::from_secs(150))?.trim() {
        "exit 0" | "gone" => Ok(()),
        other => Err(other.to_owned()),
    }
}

#[cfg(not(windows))]
pub(crate) fn stop_elevated(_: u32) -> Result<(), String> { Ok(()) }

/// Pára a execução inteira: no Linux o `setsid` fez do script o líder do grupo; no Windows vai a árvore.
pub(crate) fn stop(pid: u32, started: &str) { signal(pid, started, false) }

/// Como `stop`, sem dar escolha ao processo (SIGKILL); no Windows o `taskkill /F` já é isso.
pub(crate) fn kill(pid: u32, started: &str) { signal(pid, started, true) }

/// Linux: algum processo ainda no grupo `pgid` ou na sessão de mesmo número. O `setsid` fez do agente (e do script) o líder
/// dos dois; um comando dele em andamento sobrevive ao líder e segue no grupo, e o `timeout` dos prazos abre outro grupo
/// dentro da sessão. No Windows o `taskkill /T` já leva a árvore: sempre `false`.
pub(crate) fn group_alive(pgid: u32) -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        return entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .any(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| parse_pgrp(&s) == Some(pgid) || parse_session(&s) == Some(pgid)));
    }
    let _ = pgid;
    false
}

/// SIGKILL ao grupo inteiro e ao resto da sessão dele. Só para um grupo que já se sabe ser do app (o líder foi conferido
/// pela identidade); enquanto a sessão tem membros, o número dela não volta a ser usado.
pub(crate) fn kill_group(pgid: u32) {
    #[cfg(target_os = "linux")]
    if pgid > 1 && pgid <= i32::MAX as u32 {
        unsafe { libc::kill(-(pgid as i32), libc::SIGKILL); }
        for member in session_members(pgid) { unsafe { libc::kill(member, libc::SIGKILL); } }
    }
    let _ = pgid;
}

/// Linux: os processos da sessão `sid` (os grupos que os prazos do script abriram dentro dela).
#[cfg(target_os = "linux")]
fn session_members(sid: u32) -> Vec<i32> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_session(&s)) == Some(sid)).collect()
}

/// Campo 5 de `/proc/<pid>/stat` (o grupo), contado depois do último `)` como em `parse_start`.
#[cfg(any(target_os = "linux", test))]
fn parse_pgrp(stat: &str) -> Option<u32> { stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok() }

/// Campo 6 (a sessão), contado como o do grupo.
#[cfg(any(target_os = "linux", test))]
fn parse_session(stat: &str) -> Option<u32> { stat.rsplit_once(')')?.1.split_whitespace().nth(3)?.parse().ok() }

fn signal(pid: u32, started: &str, force: bool) {
    let _ = force;
    if !same_process(pid, started) { return; }
    #[cfg(target_os = "linux")]
    {
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        unsafe { libc::kill(-(pid as i32), sig); }
        // O `timeout` de cada prazo roda noutro grupo, ainda na sessão do script: o "Parar" também chega a ele.
        for member in session_members(pid) { unsafe { libc::kill(member, sig); } }
    }
    #[cfg(windows)]
    { let _ = super::system::hidden(&mut Command::new("taskkill")).args(["/PID", &pid.to_string(), "/T", "/F"]).output(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options { Options { agents: vec!["claude".into(), "codex".into()], access: Access::Tailscale, fix_mouse_wheel: false } }

    #[test]
    fn mouse_wheel_fix_only_on_the_windows_install() {
        let on = Options { fix_mouse_wheel: true, ..options() };
        let dest = Path::new(r"C:\Users\dev\hangar");
        assert_eq!(script_args(Kind::Install, &on, Mode::Git, dest, true, false).last().map(String::as_str), Some("-ConsertarRoda"));
        assert!(!script_args(Kind::Check, &on, Mode::Git, dest, true, false).contains(&"-ConsertarRoda".to_owned()));
        assert!(!script_args(Kind::Install, &on, Mode::Git, dest, false, false).contains(&"-ConsertarRoda".to_owned()));
        assert!(!script_args(Kind::Install, &options(), Mode::Git, dest, true, false).contains(&"-ConsertarRoda".to_owned()));
        // `state.json` de antes da opção continua lendo.
        let old: Options = serde_json::from_str(r#"{"agents":["claude"],"outside":false}"#).unwrap();
        assert!(!old.fix_mouse_wheel);
    }

    #[test]
    fn bootstrap_comes_from_the_build_commit() {
        assert_eq!(bootstrap_url("abc123", false), "https://raw.githubusercontent.com/jeffer1312/hangar/abc123/bootstrap.sh");
        assert_eq!(bootstrap_url("abc123", true), "https://raw.githubusercontent.com/jeffer1312/hangar/abc123/bootstrap.ps1");
    }

    #[test]
    fn linux_args_put_the_folder_first() {
        let dest = Path::new("/home/dev/Projetos/hangar");
        assert_eq!(script_args(Kind::Install, &options(), Mode::Git, dest, false, false),
            vec!["/home/dev/Projetos/hangar", "--app", "--agentes=claude,codex", "--tailscale=sim", "--sem-nativo"]);
        assert_eq!(script_args(Kind::Check, &Options { access: Access::Home, ..options() }, Mode::Git, dest, false, false).last().map(String::as_str), Some("--check"));
        assert!(script_args(Kind::Check, &Options { access: Access::Home, ..options() }, Mode::Git, dest, false, false).contains(&"--tailscale=nao".to_owned()));
        // O clone fica como hoje: o canal não entra.
        assert_eq!(script_args(Kind::Install, &options(), Mode::Git, dest, false, true), script_args(Kind::Install, &options(), Mode::Git, dest, false, false));
    }

    #[test]
    fn windows_args_use_powershell_switches() {
        assert_eq!(script_args(Kind::Install, &options(), Mode::Git, Path::new(r"C:\Users\dev\hangar"), true, false),
            vec!["-App", "-Agentes", "claude,codex", "-Tailscale", "sim", "-SemNativo"]);
        assert_eq!(script_args(Kind::Check, &options(), Mode::Git, Path::new(r"C:\Users\dev\hangar"), true, true).last().map(String::as_str), Some("-SoChecar"));
    }

    #[test]
    fn package_args_carry_no_folder_and_the_linux_channel() {
        let dest = Path::new("/home/dev/.hangar");
        let base = ["--app", "--agentes=claude,codex", "--tailscale=sim", "--sem-nativo"];
        assert_eq!(script_args(Kind::Install, &options(), Mode::Package, dest, false, false), base);
        assert_eq!(script_args(Kind::Install, &options(), Mode::Package, dest, false, true), [&base[..], &["--beta"]].concat());
        assert_eq!(script_args(Kind::Check, &options(), Mode::Package, dest, false, false), [&base[..], &["--check"]].concat());
        assert_eq!(script_args(Kind::Check, &options(), Mode::Package, dest, false, true), [&base[..], &["--check", "--beta"]].concat());
        // Windows: o canal vai no ambiente (`script_env`), não nos argumentos.
        let win = ["-App", "-Agentes", "claude,codex", "-Tailscale", "sim", "-SemNativo"];
        let on = Options { fix_mouse_wheel: true, ..options() };
        assert_eq!(script_args(Kind::Install, &options(), Mode::Package, dest, true, true), win);
        assert_eq!(script_args(Kind::Install, &on, Mode::Package, dest, true, false), [&win[..], &["-ConsertarRoda"]].concat());
        assert_eq!(script_args(Kind::Check, &on, Mode::Package, dest, true, true), [&win[..], &["-SoChecar"]].concat());
    }

    #[test]
    fn only_tailscale_access_turns_tailscale_on_in_the_script() {
        let dest = Path::new("/home/dev/hangar");
        for (access, answer) in [(Access::Home, "nao"), (Access::Connect, "nao"), (Access::Tailscale, "sim")] {
            let chosen = Options { access, ..options() };
            assert!(script_args(Kind::Install, &chosen, Mode::Git, dest, false, false).contains(&format!("--tailscale={answer}")), "{access:?}");
            let windows = script_args(Kind::Install, &chosen, Mode::Package, dest, true, false);
            let at = windows.iter().position(|a| a == "-Tailscale").unwrap();
            assert_eq!(windows[at + 1], answer, "{access:?}");
        }
    }

    #[test]
    fn new_install_defaults_to_connect() {
        assert_eq!(Access::default(), Access::Connect);
        assert_eq!(Options::default().access, Access::Connect);
    }

    #[test]
    fn old_state_with_only_outside_reads_as_tailscale_or_home() {
        let read = |json: &str| serde_json::from_str::<Options>(json).unwrap().access;
        assert_eq!(read(r#"{"agents":["claude"],"outside":true}"#), Access::Tailscale);
        assert_eq!(read(r#"{"agents":["claude"],"outside":false}"#), Access::Home);
        // Com os dois, vale o `access`.
        assert_eq!(read(r#"{"agents":["claude"],"access":"connect","outside":true}"#), Access::Connect);
    }

    #[test]
    fn state_writes_access_and_outside_for_the_older_app() {
        // O app de antes do `access` só conhece estes campos e ignora o resto.
        #[derive(Deserialize)]
        struct OlderOptions { outside: bool }
        for (access, name, outside) in [(Access::Home, "home", false), (Access::Connect, "connect", false), (Access::Tailscale, "tailscale", true)] {
            let chosen = Options { access, ..options() };
            let json = serde_json::to_value(&chosen).unwrap();
            assert_eq!(json["access"], name, "{access:?}");
            assert_eq!(json["outside"], outside, "{access:?}");
            assert_eq!(serde_json::from_value::<Options>(json.clone()).unwrap(), chosen);
            assert_eq!(serde_json::from_value::<OlderOptions>(json).unwrap().outside, outside);
        }
    }

    #[test]
    fn script_env_folder_only_for_the_windows_clone_and_channel_only_for_the_beta_package() {
        let dest = Path::new(r"C:\Users\dev\hangar");
        assert_eq!(script_env(Mode::Git, dest, true, true), vec![("CP_DESTINO", OsString::from(dest))]);
        assert_eq!(script_env(Mode::Git, dest, false, true), vec![]);
        assert_eq!(script_env(Mode::Package, dest, true, true), vec![("CP_CANAL", OsString::from("beta"))]);
        assert_eq!(script_env(Mode::Package, dest, true, false), vec![]);
        assert_eq!(script_env(Mode::Package, dest, false, true), vec![]);
    }

    #[test]
    fn package_never_inherits_the_variables_that_send_bootstrap_to_git() {
        let launch = |mode| Launch { kind: Kind::Install, bootstrap: "/cfg/bootstrap.sh".into(), mode, dest: "/home/dev/.hangar".into(),
            options: options(), log: "/logs/a.log".into(), token: None, askpass: None };
        let envs = |mode, windows| -> Vec<(String, Option<String>)> {
            with_script(Command::new("bash"), &launch(mode), windows).get_envs()
                .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect()
        };
        let package = envs(Mode::Package, false);
        for key in ["CP_DESTINO", "CP_DEV", "CP_CANAL"] { assert!(package.contains(&(key.into(), None)), "{key}: {package:?}"); }
        // O clone fica como hoje: nada removido.
        assert_eq!(envs(Mode::Git, false), vec![]);
        assert_eq!(envs(Mode::Git, true), vec![("CP_DESTINO".into(), Some("/home/dev/.hangar".into()))]);
    }

    #[test]
    fn only_the_beta_build_installs_the_beta_package() {
        assert!(is_beta(Some("beta")));
        assert!(!is_beta(Some("main")));
        assert!(!is_beta(Some("latest")));
        assert!(!is_beta(None));
    }

    #[test]
    fn child_env_carries_the_secrets_only_when_given() {
        let env = child_env(Some("t0ken"), Some((Path::new("/cfg/askpass.sh"), "c0de")), "/usr/bin");
        assert!(env.contains(&("PATH".into(), "/usr/bin".into())));
        assert!(env.contains(&("HANGAR_TOKEN".into(), "t0ken".into())));
        assert!(env.contains(&("HANGAR_ASKPASS".into(), "/cfg/askpass.sh".into())));
        // Nunca o SUDO_ASKPASS: o sudo-rs o ignora, e o script entrega a senha ao `sudo -S`.
        assert!(!env.iter().any(|(key, _)| key == "SUDO_ASKPASS"));
        assert!(env.contains(&("HANGAR_ASKPASS_CODE".into(), "c0de".into())));
        assert_eq!(child_env(None, None, "/usr/bin"), vec![("PATH".to_owned(), "/usr/bin".to_owned())]);
    }

    #[test]
    fn state_round_trip_keeps_runs_and_never_a_password() {
        let dir = std::env::temp_dir().join(format!("hangar-run-state-{}", std::process::id()));
        let state = SetupState { mode: Mode::Package, dest: "/home/dev/.hangar".into(), options: options(), askpass_code: "c0de".into(),
            check: Some(RunRecord { kind: Kind::Check, log: "/logs/a.log".into(), pid: 41, started: "100".into() }),
            install: Some(RunRecord { kind: Kind::Install, log: "/logs/b.log".into(), pid: 42, started: "200".into() }) };
        save_state_at(&dir, &state).unwrap();
        assert_eq!(load_state_at(&dir), Some(state));
        let text = std::fs::read_to_string(dir.join("state.json")).unwrap();
        let mut keys: Vec<String> = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text).unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, vec!["askpass_code", "check", "dest", "install", "mode", "options"]);
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("state.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn state_from_before_the_package_resumes_as_the_clone() {
        let old: SetupState = serde_json::from_str(r#"{"dest":"/home/dev/hangar","options":{"agents":["claude"],"outside":false},
            "askpass_code":"c","check":null,"install":null}"#).unwrap();
        assert_eq!((old.mode, old.dest, old.options.access), (Mode::Git, PathBuf::from("/home/dev/hangar"), Access::Home));
    }

    #[test]
    fn start_time_is_field_22_even_with_a_tricky_name() {
        let tail = (4..=21).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(parse_start(&format!("7 (a b) c) S {tail} 9876 0")), Some("9876".to_owned()));
        assert_eq!(parse_start("garbage"), None);
        assert_eq!(parse_pgrp(&format!("7 (a b) c) S 1 4321 {tail}")), Some(4321));
        assert_eq!(parse_pgrp("garbage"), None);
        assert_eq!(parse_session(&format!("7 (a b) c) S 1 4321 8765 {tail}")), Some(8765));
        assert_eq!(parse_session("garbage"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stopping_the_script_reaches_the_group_a_deadline_opened() {
        use std::io::{BufRead, Read};
        // O `timeout` dos prazos abre outro grupo na sessão do script: o sinal só ao grupo do script o deixaria vivo, segurando
        // o cano até o prazo dele.
        let mut command = Command::new("sh");
        command.args(["-c", "timeout 600 sh -c 'echo $$; exec sleep 600' & wait"]).stdout(std::process::Stdio::piped());
        detach(&mut command);
        let mut child = command.spawn().unwrap();
        let script = child.id();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", line.trim())).unwrap();
        assert_ne!(parse_pgrp(&stat), Some(script), "o comando do prazo devia estar noutro grupo");
        assert_eq!(parse_session(&stat), Some(script));
        kill_group(script);
        // O cano só fecha quando sai o último processo que o herdou, o do prazo inclusive.
        let mut rest = Vec::new();
        out.read_to_end(&mut rest).unwrap();
        let _ = child.wait();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn group_of_this_test_is_alive() {
        let own = std::fs::read_to_string("/proc/self/stat").ok().and_then(|s| parse_pgrp(&s)).unwrap();
        assert!(group_alive(own));
    }

    #[test]
    fn a_pid_is_the_same_process_only_with_the_same_identity() {
        assert!(!same_process(0, "1"));
        assert!(!same_process(u32::MAX, "1"));
        assert!(!same_process(std::process::id(), ""));
        assert!(!same_process(std::process::id(), "not-the-start-time"));
        #[cfg(any(target_os = "linux", windows))] {
            let own = identity(std::process::id()).unwrap();
            assert!(same_process(std::process::id(), &own));
            assert!(!gone(std::process::id(), &own));
        }
    }

    #[test]
    fn only_proof_counts_as_gone() {
        let known = |id: &str| Identity::Known(id.to_owned());
        assert!(!is_gone("100", &known("100")));
        // A leitura falhou (PowerShell lento, /proc ilegível): o script segue vivo para a tela.
        assert!(!is_gone("100", &Identity::Unknown));
        assert!(is_gone("100", &Identity::Gone));
        // O número já é de outro processo: o do script acabou.
        assert!(is_gone("100", &known("200")));
        // Sem hora de início gravada o pid nunca é adotado.
        assert!(is_gone("", &known("100")));
        assert!(is_gone("", &Identity::Unknown));
    }

    #[test]
    fn elevated_check_reads_only_a_pid() {
        assert_eq!(parse_elevated("4321\r\n"), Some(4321));
        assert_eq!(parse_elevated("none"), None);
        assert_eq!(parse_elevated("0"), None);
        assert_eq!(parse_elevated(""), None);
        assert!(elevated_pid_file().ends_with("setup/elevado.pid"));
    }

    #[test]
    fn identity_is_gone_for_pid_zero_and_missing_pids() {
        assert_eq!(read_identity(0), Identity::Gone);
        assert_eq!(read_identity(u32::MAX), Identity::Gone);
        #[cfg(target_os = "linux")]
        assert_eq!(read_identity(i32::MAX as u32), Identity::Gone);
        #[cfg(any(target_os = "linux", windows))]
        assert!(matches!(read_identity(std::process::id()), Identity::Known(_)));
    }

    #[test]
    fn windows_identity_reads_the_sentinel_not_the_error_text() {
        assert_eq!(parse_windows_identity("gone\r\n"), Identity::Gone);
        assert_eq!(parse_windows_identity("133456789012345678\r\n"), Identity::Known("133456789012345678".into()));
        assert_eq!(parse_windows_identity(""), Identity::Unknown);
        assert_eq!(parse_windows_identity("Get-Process : Não foi possível"), Identity::Unknown);
    }

    #[test]
    fn log_name_says_which_run() {
        assert!(log_path(Kind::Check).to_string_lossy().ends_with("-check.log"));
        assert!(log_path(Kind::Install).to_string_lossy().ends_with("-install.log"));
    }
}
