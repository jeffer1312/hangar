use std::path::Path;

use hangar_core::project::ProjectId;

use crate::{Error, fingerprint};

pub(super) fn key(root: &Path) -> Result<Option<String>, Error> {
    // O NUL distingue vários valores de uma única URL contendo quebra de linha.
    let result = super::git(root)
        .args([
            "config",
            "--local",
            "--includes",
            "--null",
            "--get-regexp",
            r"^remote\.origin\.(url|pushurl)$",
        ])
        .output()?;
    if result.status.code() == Some(1) && result.stdout.is_empty() && result.stderr.is_empty() {
        return Ok(None);
    }
    if !result.status.success() {
        return Err(Error::UnknownProject);
    }
    let output = std::str::from_utf8(&result.stdout).map_err(|_| Error::UnknownProject)?;
    Ok(output
        .strip_prefix("remote.origin.url\n")
        .and_then(|v| v.strip_suffix('\0'))
        .and_then(normalized_key))
}

fn normalized_key(url: &str) -> Option<String> {
    if url.contains(['?', '#', '\\']) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (authority, path, default_port, scp_user) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let port = match scheme.to_ascii_lowercase().as_str() {
                "https" => 443,
                "ssh" => 22,
                _ => return None,
            };
            let (authority, path) = rest.split_once('/')?;
            (authority, path, port, None)
        }
        None => {
            let (authority, path) = url.split_once(':')?;
            // SCP relativo resolve a partir da pasta pessoal. Só a conta convencional
            // git compartilha a identidade do transporte HTTPS.
            let (user, _) = authority.split_once('@')?;
            if user.is_empty() || user.contains(['/', ':']) {
                return None;
            }
            (authority, path, 22, (user != "git").then_some(user))
        }
    };
    let address = authority
        .split_once('@')
        .map_or(authority, |(_, address)| address);
    let (host, port) = match address.split_once(':') {
        None => (address, None),
        Some((host, raw)) => {
            let port = raw.parse::<u16>().ok()?;
            if port == 0 || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (host, (port != default_port).then_some(port))
        }
    };
    if host.len() <= 1
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return None;
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    if !path.contains('/')
        || path.contains(['%', '@', ':'])
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return None;
    }

    // O core unifica transportes, mas perde caixa do caminho e portas não padrão.
    let id = ProjectId::from_origin(url)?;
    let endpoint = match (scp_user, port) {
        (Some(user), _) => format!("scp:{user}"),
        (_, Some(port)) => format!("{default_port}:{port}"),
        _ => String::new(),
    };
    Some(fingerprint(
        format!("{}\0{path}\0{endpoint}", id.0).as_bytes(),
    ))
}
