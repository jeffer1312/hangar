//! Referências a variável de ambiente nos valores de uma integração (`${NOME}`, `${env:NOME}`,
//! `${NOME:-padrão}`, sozinhas ou depois de `Bearer `/`Basic `/`Token `), resolvidas ao conectar.
//! Valor que não é só uma referência segue como está: pode ser a própria chave.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::agent_import::valid_var_name;

const SCHEMES: [&str; 3] = ["Bearer ", "Basic ", "Token "];
/// O shell de login muda pouco; reler a cada conexão custaria um processo por chamada.
const LOGIN_ENV_TTL: Duration = Duration::from_secs(60);
const LOGIN_ENV_TIMEOUT: Duration = Duration::from_secs(5);

/// A variável citada não está definida e a referência não tem padrão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingVariable(pub String);

/// Uma referência reconhecida: o esquema na frente, o nome e o padrão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference<'a> {
    pub scheme: &'a str,
    pub name: &'a str,
    pub default: Option<&'a str>,
}

/// Reconhece o valor que é só uma referência.
pub fn reference(value: &str) -> Option<Reference<'_>> {
    let scheme = SCHEMES.iter().copied().find(|scheme| value.starts_with(scheme)).unwrap_or("");
    let inner = value[scheme.len()..].strip_prefix("${")?.strip_suffix('}')?;
    let inner = inner.strip_prefix("env:").unwrap_or(inner);
    let (name, default) = match inner.split_once(":-") {
        Some((name, default)) => (name, Some(default)),
        None => (inner, None),
    };
    valid_var_name(name).then_some(Reference { scheme, name, default })
}

/// Resolve toda `${...}` dentro do texto (comando, argumento, pasta, URL), como o Claude Code faz.
/// Trecho que não é referência válida segue literal.
///
/// # Errors
///
/// [`MissingVariable`] quando uma variável citada não existe e não traz padrão.
pub fn expand_inline(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<String, MissingVariable> {
    expand_inline_with(text, lookup, false)
}

/// Como [`expand_inline`], mas a referência sem valor nem padrão fica como está: num comando
/// (`sh -c "… ${x}"`) ela pode ser do próprio shell, e o comando já salvo continua igual.
pub fn expand_inline_keeping_missing(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    expand_inline_with(text, lookup, true).unwrap_or_else(|_| text.to_owned())
}

fn expand_inline_with(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    keep_missing: bool,
) -> Result<String, MissingVariable> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match tail.find('}').and_then(|end| reference(&tail[..=end]).map(|found| (end, found))) {
            Some((end, found)) => {
                match (lookup(found.name), found.default) {
                    (Some(value), _) => out.push_str(&value),
                    (None, Some(default)) => out.push_str(default),
                    (None, None) if keep_missing => out.push_str(&tail[..=end]),
                    (None, None) => return Err(MissingVariable(found.name.to_owned())),
                }
                rest = &tail[end + 1..];
            }
            None => {
                out.push_str("${");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Nomes citados por `${...}` em qualquer ponto do texto.
pub fn names_inline(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let tail = &rest[start..];
        match tail.find('}') {
            Some(end) => {
                if let Some(found) = reference(&tail[..=end]) {
                    names.push(found.name);
                }
                rest = &tail[end + 1..];
            }
            None => break,
        }
    }
    names
}

/// `Ok(None)`: não é referência, usa-se o valor como está.
///
/// # Errors
///
/// [`MissingVariable`] quando a variável não existe e a referência não traz padrão.
pub fn expand(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>, MissingVariable> {
    let Some(found) = reference(value) else { return Ok(None) };
    let resolved = match (lookup(found.name), found.default) {
        (Some(value), _) => value,
        (None, Some(default)) => default.to_owned(),
        (None, None) => return Err(MissingVariable(found.name.to_owned())),
    };
    Ok(Some(format!("{}{resolved}", found.scheme)))
}

type LoginEnv = Arc<HashMap<String, Zeroizing<String>>>;

static LOGIN_ENV: Mutex<Option<(Instant, LoginEnv)>> = Mutex::new(None);
/// Uma leitura do shell por vez: várias integrações subindo juntas esperam a mesma.
static LOGIN_READ: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Ambiente do shell de login de quem roda o servidor: o serviço do sistema não vê o `export` do perfil.
pub async fn login_shell_env() -> LoginEnv {
    let _reading = LOGIN_READ.lock().await;
    if let Some((at, env)) = LOGIN_ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
        && at.elapsed() < LOGIN_ENV_TTL
    {
        return env.clone();
    }
    let env: LoginEnv = Arc::new(read_login_shell().await.unwrap_or_default());
    *LOGIN_ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), env.clone()));
    env
}

#[cfg(unix)]
async fn read_login_shell() -> Option<HashMap<String, Zeroizing<String>>> {
    let shell = std::env::var("SHELL").ok().filter(|shell| !shell.is_empty())?;
    let mut command = tokio::process::Command::new(shell);
    command
        .args(["-l", "-c", "env -0"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    for key in hangar_core::terminal_process::PRIVATE_ENV_KEYS {
        command.env_remove(key);
    }
    let output = tokio::time::timeout(LOGIN_ENV_TIMEOUT, command.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_env0(&output.stdout))
}

#[cfg(not(unix))]
async fn read_login_shell() -> Option<HashMap<String, Zeroizing<String>>> {
    None
}

fn parse_env0(bytes: &[u8]) -> HashMap<String, Zeroizing<String>> {
    bytes
        .split(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok()?.split_once('='))
        // O perfil do shell pode imprimir algo antes do primeiro par: fica a última linha do nome.
        .map(|(key, value)| (key.rsplit('\n').next().unwrap_or(key), value))
        .filter(|(key, _)| !hangar_core::terminal_process::PRIVATE_ENV_KEYS.contains(key))
        .map(|(key, value)| (key.to_owned(), Zeroizing::new(value.to_owned())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(name: &str) -> Option<String> {
        match name {
            "GITHUB_TOKEN" => Some("ghp-1".into()),
            "EMPTY" => Some(String::new()),
            _ => None,
        }
    }

    #[test]
    fn a_plain_reference_takes_the_variable_value() {
        assert_eq!(expand("${GITHUB_TOKEN}", &lookup), Ok(Some("ghp-1".into())));
        assert_eq!(expand("${env:GITHUB_TOKEN}", &lookup), Ok(Some("ghp-1".into())));
    }

    #[test]
    fn the_scheme_in_front_is_kept() {
        assert_eq!(expand("Bearer ${GITHUB_TOKEN}", &lookup), Ok(Some("Bearer ghp-1".into())));
    }

    #[test]
    fn a_missing_variable_uses_the_default_or_is_an_error() {
        assert_eq!(expand("${NOPE:-fallback}", &lookup), Ok(Some("fallback".into())));
        assert_eq!(expand("${NOPE:-}", &lookup), Ok(Some(String::new())));
        assert_eq!(expand("${NOPE}", &lookup), Err(MissingVariable("NOPE".into())));
    }

    #[test]
    fn a_set_but_empty_variable_is_used_as_is() {
        assert_eq!(expand("${EMPTY:-x}", &lookup), Ok(Some(String::new())));
    }

    #[test]
    fn a_written_value_is_not_expanded() {
        assert_eq!(expand("sk-live-123", &lookup), Ok(None));
        assert_eq!(expand("pre-${GITHUB_TOKEN}", &lookup), Ok(None));
        assert_eq!(expand("${1BAD}", &lookup), Ok(None));
    }

    #[test]
    fn the_login_shell_never_supplies_a_private_server_key() {
        let env = parse_env0(b"CP_AUTH_TOKEN=x\0OK=1\0");
        assert!(!env.contains_key("CP_AUTH_TOKEN"));
        assert!(env.contains_key("OK"));
    }

    #[test]
    fn inline_references_resolve_inside_arguments_and_urls() {
        assert_eq!(expand_inline("--token=${GITHUB_TOKEN}", &lookup), Ok("--token=ghp-1".into()));
        assert_eq!(expand_inline("https://x/mcp?key=${NOPE:-k}&a=1", &lookup), Ok("https://x/mcp?key=k&a=1".into()));
        assert_eq!(expand_inline("${1BAD} e ${", &lookup), Ok("${1BAD} e ${".into()));
        assert_eq!(expand_inline("a${NOPE}", &lookup), Err(MissingVariable("NOPE".into())));
        assert_eq!(names_inline("x ${A} y ${env:B:-z}"), vec!["A", "B"]);
        assert_eq!(expand_inline_keeping_missing("echo ${x} ${GITHUB_TOKEN}", &lookup), "echo ${x} ghp-1");
    }

    #[test]
    fn profile_output_before_the_first_pair_is_ignored() {
        let env = parse_env0(b"Bem-vindo\nPATH=/bin\0A=1\0");
        assert_eq!(env.get("PATH").map(|v| v.as_str()), Some("/bin"));
    }

    #[test]
    fn env0_output_is_split_on_nul() {
        let env = parse_env0(b"A=1\0B=x=y\0\0");
        assert_eq!(env.get("A").map(|v| v.as_str()), Some("1"));
        assert_eq!(env.get("B").map(|v| v.as_str()), Some("x=y"));
    }
}
