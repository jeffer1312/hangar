//! As variáveis que acompanham o comando: só as que mudam compilação ou teste, e nunca uma com cara de senha.
const PREFIXES: [&str; 4] = ["CARGO_", "RUST_", "NEXTEST_", "LC_"];
const NAMES: [&str; 8] = ["RUSTFLAGS", "RUSTDOCFLAGS", "CI", "LANG", "CLAUDECODE", "CP_SESSION_NAME", "HANGAR_TEST_TIMEOUT", "HANGAR_CHECK_AUTORIZADO"];
/// Falam das pastas, dos programas ou do tamanho desta máquina.
const HERE: [&str; 8] = ["CARGO_BUILD_JOBS", "CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "CARGO_MANIFEST_DIR"];
const SECRET: [&str; 5] = ["TOKEN", "SECRET", "PASS", "KEY", "CREDENTIAL"];
/// O cargo roda o programa que o valor diz, e ele é desta máquina.
const PROGRAMS: [&str; 4] = ["_RUNNER", "_LINKER", "_WRAPPER", "_PROVIDER"];

pub fn travels(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    (NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
        && !HERE.contains(&name) && !SECRET.iter().any(|word| upper.contains(word)) && !PROGRAMS.iter().any(|end| upper.ends_with(end))
}

/// As que vão. Valor que cita o checkout é trocado lá, como os argumentos.
pub fn select(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    let mut chosen: Vec<_> = vars.filter(|(name, value)| travels(name) && !with_password(value)).collect();
    chosen.sort();
    chosen
}

/// Arquivo novo que não sai desta máquina, mesmo sem estar no `.gitignore`.
pub fn secret_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let example = ["example", "sample", "template"].iter().any(|end| name.ends_with(end));
    (!example && (name == ".env" || name.starts_with(".env."))) || [".pem", ".key", ".pfx", ".p12"].iter().any(|end| name.ends_with(end))
}

/// `esquema://usuario:senha@host`.
fn with_password(value: &str) -> bool {
    value.split_once("://").and_then(|(_, rest)| rest.split('/').next()).and_then(|host| host.rsplit_once('@'))
        .is_some_and(|(user, _)| user.contains(':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_with_credentials_stays() {
        for path in [".env", "api/.env.local", "certs/Site.PEM", "a.key"] { assert!(secret_file(path), "{path}"); }
        for path in [".env.example", "src/env.rs", "key.rs", ".envrc"] { assert!(!secret_file(path), "{path}"); }
    }

    #[test]
    fn secrets_and_local_folders_stay() {
        let vars = [("RUSTFLAGS", "-Dwarnings"), ("RUST_LOG", "debug"), ("CARGO_REGISTRY_TOKEN", "x"), ("CARGO_HOME", "/h/.cargo"),
            ("DATABASE_URL", "postgres://a:b@c/d"), ("CARGO_HTTP_PROXY", "http://a:b@proxy"), ("PATH", "/bin"), ("HOME", "/h"),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER", "/h/run.sh")];
        let chosen = select(vars.into_iter().map(|(name, value)| (name.to_owned(), value.to_owned())));
        assert_eq!(chosen.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["RUSTFLAGS", "RUST_LOG"]);
    }
}
