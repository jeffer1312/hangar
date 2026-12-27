//! O serviço do OpenCode desta conta de usuário: um processo só, o mesmo que o terminal da pessoa usa. O Hangar
//! o acha pelo arquivo que ele publica, confere e só o sobe quando uma sessão precisa.

use crate::client::{CallError, Client};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// Primeira versão com a API que o Hangar usa.
pub const MIN_VERSION: [u64; 3] = [2, 0, 18];
const VERSION_WAIT: Duration = Duration::from_secs(15);
const START_WAIT: Duration = Duration::from_secs(30);
const READY_TRIES: u32 = 40;
const READY_STEP: Duration = Duration::from_millis(250);
/// Variáveis que prendem um processo a uma sessão do Hangar: com elas, o serviço agiria como aquela sessão.
const SESSION_VARS: [&str; 2] = ["CP_SESSION_KEY", "HANGAR_CANO_KEY"];

/// Como subir o serviço: ambiente sem sessão, prefixo que o tira do cgroup do servidor e o arquivo do erro.
#[derive(Clone)]
pub struct Launch { pub env: BTreeMap<String, String>, pub home: PathBuf, pub prefix: Vec<OsString>, pub log: PathBuf }

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub code: &'static str,
    pub detail: String,
    /// O detalhe para o registro, sem o texto que veio do OpenCode.
    pub cause: String,
}

impl Failure {
    pub(crate) fn new(code: &'static str, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self { code, cause: detail.clone(), detail }
    }

    pub(crate) fn because(self, cause: impl Into<String>) -> Self { Self { cause: cause.into(), ..self } }
}

/// O serviço no ar, subindo-o quando `start`. `None`: parado, e ninguém pediu para subir.
pub async fn connect(launch: &Launch, start: bool) -> Result<Option<Client>, Failure> {
    if let Some(client) = running(launch).await? { return Ok(Some(client)); }
    if !start { return Ok(None); }
    let program = usable(launch).await?;
    spawn(launch, &program).await?;
    for _ in 0..READY_TRIES {
        if let Some(client) = running(launch).await? { return Ok(Some(client)); }
        tokio::time::sleep(READY_STEP).await;
    }
    Err(Failure::new("opencode_service_failed", "o serviço do OpenCode subiu, mas não respondeu"))
}

/// O executável instalado, recusado com o motivo quando falta ou é antigo demais.
pub async fn usable(launch: &Launch) -> Result<PathBuf, Failure> {
    let program = hangar_core::process::resolve_program("opencode", launch.env.iter())
        .ok_or_else(|| Failure::new("opencode_missing", "OpenCode não encontrado nesta máquina"))?;
    let mut command = tokio::process::Command::new(&program);
    command.arg("--version").env_clear().envs(&launch.env).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(VERSION_WAIT, command.output()).await
        .map_err(|_| Failure::new("opencode_missing", "o OpenCode não respondeu à consulta de versão"))?
        .map_err(|error| Failure::new("opencode_missing", format!("o OpenCode não abriu: {error}")))?;
    let text = String::from_utf8_lossy(&output.stdout);
    match parse_version(&text) {
        Some(found) if found >= MIN_VERSION => Ok(program),
        Some(found) => Err(Failure::new("opencode_old_version", format!("OpenCode {} instalado; o Hangar precisa do {} ou mais novo", dotted(found), dotted(MIN_VERSION)))),
        None => Err(Failure::new("opencode_old_version", "não deu para ler a versão do OpenCode instalado")),
    }
}

pub fn dotted(version: [u64; 3]) -> String { version.map(|part| part.to_string()).join(".") }

pub fn parse_version(text: &str) -> Option<[u64; 3]> {
    text.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').split(['.', '-', '+']).map(|part| part.parse().ok());
        Some([parts.next()??, parts.next()??, parts.next()??])
    })
}

/// O erro vai para arquivo, não para um cano: o serviço que fica no ar herda a saída deste comando.
async fn spawn(launch: &Launch, program: &Path) -> Result<(), Failure> {
    let failed = |detail: String| Failure::new("opencode_service_failed", detail);
    if let Some(dir) = launch.log.parent() { std::fs::create_dir_all(dir).map_err(|error| failed(format!("registro do OpenCode: {error}")))?; }
    let log = std::fs::File::create(&launch.log).map_err(|error| failed(format!("registro do OpenCode: {error}")))?;
    let mut argv = launch.prefix.iter().cloned().chain([program.into(), "service".into(), "start".into()]);
    let mut command = tokio::process::Command::new(argv.next().unwrap_or_default());
    command.args(argv).env_clear().envs(&launch.env).current_dir(&launch.home).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).kill_on_drop(true);
    let status = tokio::time::timeout(START_WAIT, command.status()).await
        .map_err(|_| failed("o serviço do OpenCode não subiu a tempo".into()))?
        .map_err(|error| failed(format!("o serviço do OpenCode não abriu: {error}")))?;
    if status.success() { return Ok(()); }
    let text = std::fs::read(&launch.log).unwrap_or_default();
    let reason = String::from_utf8_lossy(&text).lines().map(str::trim).find(|line| !line.is_empty())
        .map_or_else(|| status.to_string(), |line| line.chars().take(200).collect());
    Err(failed(format!("o serviço do OpenCode não subiu: {reason}")).because(format!("o comando de subida saiu com {status}")))
}

struct Descriptor { url: String, pid: u32, password: String }

async fn running(launch: &Launch) -> Result<Option<Client>, Failure> {
    let refused = |detail: String| Failure::new("opencode_service_refused", detail);
    let Some(found) = descriptor(launch)? else { return Ok(None) };
    if !belongs(found.pid, &launch.home)? { return Ok(None); }
    let client = Client::new(&found.url, &found.password).map_err(refused)?.of(found.pid);
    let info = match client.call_within(Duration::from_secs(5), "GET", "/api/info", None).await {
        Ok(info) => info,
        Err(CallError::NotSent(_)) => return Ok(None),
        // É o serviço que o Hangar usa: um turno daqui pode estar rodando nele.
        Err(error) => return Err(Failure::new("opencode_service_failed", format!("o serviço do OpenCode não respondeu: {error}")).because(error.cause())),
    };
    let info = if info["data"].is_object() { &info["data"] } else { &info };
    if info["pid"].as_u64() != Some(found.pid.into()) { return Err(refused("o serviço do OpenCode que respondeu não é o que ele anunciou".into())); }
    match info["version"].as_str().and_then(parse_version) {
        Some(version) if version >= MIN_VERSION => Ok(Some(client)),
        _ => Err(Failure::new("opencode_service_old", format!("o serviço do OpenCode no ar é antigo; feche-o com `opencode service stop` para o Hangar usar o {} ou mais novo", dotted(MIN_VERSION)))),
    }
}

/// O arquivo traz a senha do serviço: só vale o que é da própria pessoa e que ninguém mais lê.
fn descriptor(launch: &Launch) -> Result<Option<Descriptor>, Failure> {
    let refused = |detail: String| Failure::new("opencode_service_refused", detail);
    let state = launch.env.get("XDG_STATE_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()).unwrap_or_else(|| launch.home.join(".local/state"));
    let mut file = match std::fs::File::open(state.join("opencode/service.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(refused(format!("arquivo do serviço do OpenCode: {error}"))),
    };
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        let (found, home) = (file.metadata(), std::fs::metadata(&launch.home));
        let private = matches!((found, home), (Ok(found), Ok(home)) if found.uid() == home.uid() && found.mode() & 0o077 == 0);
        if !private { return Err(refused("o arquivo do serviço do OpenCode pode ser lido por outra pessoa; o Hangar não o usa".into())); }
    }
    let mut raw = String::new();
    std::io::Read::read_to_string(&mut file, &mut raw).map_err(|error| refused(format!("arquivo do serviço do OpenCode: {error}")))?;
    // Lido no meio da escrita: conta como parado, e a próxima volta o acha inteiro.
    let Ok(json) = serde_json::from_str::<Value>(&raw) else { return Ok(None) };
    let (Some(url), Some(pid), Some(password)) = (json["url"].as_str(), json["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()), json["password"].as_str())
    else { return Ok(None) };
    let url = loopback(url).ok_or_else(|| refused("o serviço do OpenCode anuncia um endereço fora desta máquina".into()))?;
    Ok(Some(Descriptor { url, pid, password: password.into() }))
}

fn loopback(text: &str) -> Option<String> {
    let url = reqwest::Url::parse(text).ok()?;
    let host = url.host_str()?;
    let local = host == "localhost" || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    (url.scheme() == "http" && local && url.username().is_empty() && url.password().is_none()).then(|| format!("http://{host}:{}", url.port().unwrap_or(80)))
}

/// `false`: o processo anunciado morreu, ou o número dele hoje é de outra pessoa.
#[cfg(target_os = "linux")]
fn belongs(pid: u32, home: &Path) -> Result<bool, Failure> {
    use std::os::unix::fs::MetadataExt;
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let (Ok(process), Ok(home)) = (std::fs::metadata(&dir), std::fs::metadata(home)) else { return Ok(false) };
    if process.uid() != home.uid() { return Ok(false); }
    match std::fs::read(dir.join("environ")) {
        Ok(environ) if carries_session(&environ) => Err(Failure::new("opencode_service_in_session",
            "o serviço do OpenCode no ar nasceu dentro de uma sessão do Hangar e agiria como ela; feche-o com `opencode service stop` e tente de novo")),
        Ok(_) => Ok(true),
        Err(error) if hangar_core::process::vanished(&error) => Ok(false),
        Err(error) => Err(Failure::new("opencode_service_refused", format!("processo do serviço do OpenCode: {error}"))),
    }
}

/// Fora do Linux a resposta da API com o mesmo pid é a única prova.
#[cfg(not(target_os = "linux"))]
fn belongs(_pid: u32, _home: &Path) -> Result<bool, Failure> { Ok(true) }

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn carries_session(environ: &[u8]) -> bool {
    environ.split(|byte| *byte == 0).any(|pair| {
        SESSION_VARS.iter().any(|name| pair.strip_prefix(name.as_bytes()).is_some_and(|rest| rest.len() > 1 && rest[0] == b'='))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(home: &Path) -> Launch {
        Launch { env: BTreeMap::from([("PATH".to_owned(), String::new())]), home: home.into(), prefix: Vec::new(), log: home.join("log") }
    }

    fn publish(home: &Path, url: &str, mode: u32) {
        let file = home.join(".local/state/opencode/service.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::json!({"url": url, "pid": 1, "password": "senha-de-teste"}).to_string()).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))] let _ = mode;
    }

    #[test]
    fn versions_are_read_as_the_two_lines_print_them() {
        assert_eq!(parse_version("opencode v2.6.7\n"), Some([2, 6, 7]));
        assert_eq!(parse_version("1.19.6"), Some([1, 19, 6]));
        assert_eq!(parse_version("2.0.18-beta.1"), Some([2, 0, 18]));
        assert_eq!(parse_version("sem versão"), None);
        assert!(parse_version("2.0.9").unwrap() < MIN_VERSION);
    }

    #[test]
    fn the_password_only_goes_to_this_machine() {
        assert_eq!(loopback("http://127.0.0.1:49374").as_deref(), Some("http://127.0.0.1:49374"));
        assert_eq!(loopback("http://[::1]:80/").as_deref(), Some("http://[::1]:80"));
        for bad in ["http://10.0.0.2:4096", "https://127.0.0.1:1", "http://127.0.0.1.example.com:1", "http://a:b@127.0.0.1:1", "ftp://localhost"] {
            assert_eq!(loopback(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_descriptor_open_to_others_or_pointing_outside_is_refused() {
        let home = tempfile::tempdir().unwrap();
        assert!(descriptor(&launch(home.path())).unwrap().is_none());
        publish(home.path(), "http://127.0.0.1:4096", 0o600);
        assert_eq!(descriptor(&launch(home.path())).unwrap().unwrap().url, "http://127.0.0.1:4096");
        publish(home.path(), "http://10.0.0.2:4096", 0o600);
        assert_eq!(descriptor(&launch(home.path())).err().unwrap().code, "opencode_service_refused");
        #[cfg(unix)] {
            publish(home.path(), "http://127.0.0.1:4096", 0o644);
            assert_eq!(descriptor(&launch(home.path())).err().unwrap().code, "opencode_service_refused");
        }
    }

    #[test]
    fn a_service_born_inside_a_session_is_recognized() {
        assert!(carries_session(b"PATH=/bin\0CP_SESSION_KEY=abc\0"));
        assert!(!carries_session(b"PATH=/bin\0CP_SESSION_KEY=\0XCP_SESSION_KEY=a\0CP_SESSION_KEYS=a\0"));
    }

    #[tokio::test]
    async fn a_missing_program_is_told_and_nothing_is_started_without_a_request() {
        let home = tempfile::tempdir().unwrap();
        assert!(connect(&launch(home.path()), false).await.unwrap().is_none());
        assert_eq!(connect(&launch(home.path()), true).await.err().unwrap().code, "opencode_missing");
    }
}
