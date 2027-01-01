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

/// O que o shell e os agentes mudam sozinhos.
const SHELL: [&str; 11] = ["PATH", "PWD", "OLDPWD", "SHLVL", "_", "TERM", "COLORTERM", "GIT_EDITOR", "COLUMNS", "LINES", "COREPACK_ENABLE_AUTO_PIN"];
const AGENT: [&str; 6] = ["CLAUDE", "CODEX_", "TMUX", "CP_", "HANGAR_", "OTEL_"];

/// A variável posta para este comando que não iria: o teste que depende dela passaria lá sem testar nada.
pub fn left_behind(mine: &[(String, String)], parent: &[(String, String)]) -> Option<String> {
    mine.iter().find(|pair| {
        let (name, value) = (pair.0.as_str(), &pair.1);
        let sent = travels(name) && !with_password(value);
        !parent.contains(pair) && !sent && !HERE.contains(&name) && !SHELL.contains(&name) && !AGENT.iter().any(|prefix| name.starts_with(prefix))
    }).map(|(name, _)| name.clone())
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
    fn a_variable_set_for_the_command_that_would_not_travel_keeps_it_here() {
        let vars = |list: &[(&str, &str)]| list.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect::<Vec<_>>();
        let parent = vars(&[("HOME", "/h"), ("EDITOR", "vi"), ("DB", "a")]);
        let with = |name: &str, value: &str| [parent.clone(), vars(&[(name, value)])].concat();
        for (name, value) in [("RUST_LOG", "debug"), ("PWD", "/h/app"), ("CLAUDECODE", "1"), ("CARGO_BUILD_JOBS", "2")] {
            assert_eq!(left_behind(&with(name, value), &parent), None, "{name}");
        }
        for (name, value) in [("RUN_DB_TESTS", "1"), ("DB", "b"), ("CARGO_REGISTRY_TOKEN", "x"), ("CARGO_HTTP_PROXY", "http://a:b@p")] {
            assert_eq!(left_behind(&with(name, value), &parent).as_deref(), Some(name));
        }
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
