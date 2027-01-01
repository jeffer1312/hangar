//! As variáveis que acompanham o comando: só as que mudam compilação ou teste, e nunca uma com cara de senha.
const PREFIXES: [&str; 5] = ["CARGO_", "RUST_", "NEXTEST_", "PROPTEST_", "LC_"];
const NAMES: [&str; 9] = ["TZ", "RUSTFLAGS", "RUSTDOCFLAGS", "CI", "LANG", "CLAUDECODE", "CP_SESSION_NAME", "HANGAR_TEST_TIMEOUT", "HANGAR_CHECK_AUTORIZADO"];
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

/// O próprio shell muda.
const SHELL: [&str; 8] = ["PATH", "PWD", "OLDPWD", "SHLVL", "_", "TERM", "COLUMNS", "LINES"];
/// Mudam o resultado mesmo que o projeto não as cite: quem as lê é o compilador ou uma dependência.
const ALWAYS_READ: [&str; 8] = ["HOME", "CC", "CXX", "AR", "CFLAGS", "CXXFLAGS", "LDFLAGS", "DATABASE_URL"];
const ALWAYS_READ_PREFIXES: [&str; 6] = ["XDG_", "RUSTC", "SQLX_", "LD_", "PKG_CONFIG", "OPENSSL_"];

/// A variável posta para este comando (diferente em algum ambiente de `bases`) que não iria: o teste que depende dela
/// passaria lá sem testar nada. `read`: o projeto a cita.
pub fn left_behind(mine: &[(String, String)], bases: &[Vec<(String, String)>], read: impl Fn(&str) -> bool) -> Option<String> {
    // O `insta` grava arquivos do projeto, que não voltam de lá: com opção dele, mesmo herdada, o comando fica.
    if let Some((name, _)) = mine.iter().find(|(name, _)| name.starts_with("INSTA_")) { return Some(name.clone()); }
    mine.iter().filter(|pair| bases.iter().any(|base| !base.contains(pair))).find(|(name, value)| {
        let name = name.as_str();
        let sent = travels(name) && !with_password(value);
        let known = ALWAYS_READ.contains(&name) || ALWAYS_READ_PREFIXES.iter().any(|prefix| name.starts_with(prefix));
        !sent && !HERE.contains(&name) && !SHELL.contains(&name) && (known || read(name))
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
        let base = vars(&[("CP_SESSION_KEY", "k"), ("DB", "a"), ("HOME", "/h")]);
        let bases = [base.clone()];
        let with = |name: &str, value: &str| [base.clone(), vars(&[(name, value)])].concat();
        let read = |name: &str| name != "FNM_DIR";
        for (name, value) in [("RUST_LOG", "debug"), ("PWD", "/h/app"), ("TZ", "UTC"), ("CARGO_BUILD_JOBS", "2"), ("FNM_DIR", "/h/fnm")] {
            assert_eq!(left_behind(&with(name, value), &bases, read), None, "{name}");
        }
        for (name, value) in [("RUN_DB_TESTS", "1"), ("HANGAR_CANO_BIN", "/x"), ("DB", "b"), ("HOME", "/vazia"), ("CARGO_REGISTRY_TOKEN", "x"), ("CARGO_HTTP_PROXY", "http://a:b@p")] {
            assert_eq!(left_behind(&with(name, value), &bases, read).as_deref(), Some(name));
        }
        let inherited = vars(&[("INSTA_UPDATE", "always")]);
        assert!(left_behind(&inherited, &[inherited.clone()], read).is_some());
        // Um script no meio já nasceu com ela; o shell de antes, não.
        let mine = with("RUN_DB_TESTS", "1");
        assert!(left_behind(&mine, &[mine.clone(), base.clone()], read).is_some());
        assert!(left_behind(&mine, &[mine.clone()], read).is_none());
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
