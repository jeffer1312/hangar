//! Ambiente do processo `agy` de uma conta. O tmux não tira variável do ambiente dele por `-e`, então quem lança
//! o pane aplica `unset` com `env -u`.
use crate::Account;

/// O `agy` 1.5 guarda o login da pessoa num item só do chaveiro do sistema, igual para toda pasta, e todo processo
/// vivo o regrava ao renovar o token: uma sessão antiga trocava a conta das novas. Com `SSH_CONNECTION` presente ele
/// grava no arquivo da pasta, e cada conta do Hangar, a padrão também, fica com o login dela.
pub const SEPARATE_LOGIN: &str = "127.0.0.1 0 127.0.0.1 0";

/// Credenciais e escolhas herdadas que trocariam a conta ou o modo de autenticação por baixo do Hangar.
const INHERITED: [&str; 12] = [
    "GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT", "GOOGLE_GENAI_USE_VERTEXAI", "GCLOUD_PROJECT", "GEMINI_HOME", "AGY_ACP_FORCE_FILE_STORAGE",
    "AGY_ADC_AUTH", "BROWSER",
];
const INHERITED_PREFIXES: [&str; 2] = ["GOOGLE_CLOUD_", "AGY_ACP_"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessEnv {
    pub set: Vec<(String, String)>,
    pub unset: Vec<String>,
}

impl ProcessEnv {
    /// `env -u A -u B` na frente do comando do pane.
    pub fn env_prefix(&self) -> Vec<String> {
        if self.unset.is_empty() { return Vec::new(); }
        let mut argv = vec!["env".to_owned()];
        for key in &self.unset { argv.extend(["-u".to_owned(), key.clone()]); }
        argv
    }

    /// O argv do pane com o `env -u` na frente. O psmux não tem `env`: no Windows o pane herda de quem chama.
    pub fn command(&self, windows: bool, argv: Vec<String>) -> Vec<String> {
        if windows { return argv; }
        let mut command = self.env_prefix();
        command.extend(argv);
        command
    }

    /// Sem tela e com `BROWSER` mudo: sem login guardado o `agy` abre sozinho o navegador da máquina, e o login
    /// é a pessoa quem pede, pela tela de contas.
    pub fn without_browser(mut self) -> Self {
        for key in ["DISPLAY", "WAYLAND_DISPLAY"] {
            if !self.unset.iter().any(|k| k == key) { self.unset.push(key.to_owned()); }
        }
        self.unset.retain(|k| k != "BROWSER");
        self.set.retain(|(k, _)| k != "BROWSER");
        self.set.push(("BROWSER".to_owned(), "true".to_owned()));
        self
    }
}

/// `inherited` são os nomes do ambiente de quem lança: entram no `unset` os que casam com os prefixos.
pub fn process_env(account: &Account, inherited: impl IntoIterator<Item = String>) -> ProcessEnv {
    let mut unset: Vec<String> = INHERITED.iter().map(|k| (*k).to_owned()).collect();
    for key in inherited {
        if INHERITED_PREFIXES.iter().any(|p| key.starts_with(p)) && !unset.contains(&key) { unset.push(key); }
    }
    let mut set = vec![
        ("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "1".to_owned()),
        ("SSH_CONNECTION".to_owned(), SEPARATE_LOGIN.to_owned()),
        ("AGY_ACP_FORCE_FILE_STORAGE".to_owned(), "1".to_owned()),
    ];
    if let Some(dir) = &account.gemini_home {
        set.push(("GEMINI_HOME".to_owned(), dir.to_string_lossy().into_owned()));
    }
    unset.retain(|key| !set.iter().any(|(k, _)| k == key));
    ProcessEnv { set, unset }
}

/// O ambiente do `agy` chamado sem `acp` (`models`, `/usage`): a conta adicional roda com o HOME de
/// `Account::cli_home`, onde `.gemini` aponta para a pasta dela.
pub fn cli_env(account: &Account, home: &std::path::Path, inherited: impl IntoIterator<Item = String>) -> std::io::Result<ProcessEnv> {
    let mut env = process_env(account, inherited);
    let (Some(cli_home), Some(dir)) = (account.cli_home(home), account.gemini_home.as_ref()) else { return Ok(env) };
    link_gemini(&cli_home.join(".gemini"), dir)?;
    // No Windows a casa do `agy` vem do USERPROFILE.
    let keys: &[&str] = if cfg!(windows) { &["HOME", "USERPROFILE"] } else { &["HOME"] };
    env.unset.retain(|key| !keys.contains(&key.as_str()));
    env.set.retain(|(key, _)| !keys.contains(&key.as_str()));
    env.set.extend(keys.iter().map(|key| ((*key).to_owned(), cli_home.to_string_lossy().into_owned())));
    Ok(env)
}

fn link_gemini(link: &std::path::Path, dir: &std::path::Path) -> std::io::Result<()> {
    if std::fs::read_link(link).is_ok_and(|target| target == dir) { return Ok(()) }
    if let Some(parent) = link.parent() { std::fs::create_dir_all(parent)?; }
    // Atalho num nome próprio e troca por rename: lista, catálogo e cota leem a mesma conta ao mesmo tempo, e
    // `.gemini` faltando um instante faria o `agy` criar ali uma pasta de verdade.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staged = link.with_file_name(format!(".gemini.{}.{seq}", std::process::id()));
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir, &staged)?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(dir, &staged)?;
    // O Windows não troca por cima de um atalho de pasta: o velho sai antes, com `remove_dir`.
    #[cfg(windows)]
    if let Err(error) = std::fs::remove_dir(link) && error.kind() != std::io::ErrorKind::NotFound {
        let _ = remove_link(&staged);
        return Err(error);
    }
    std::fs::rename(&staged, link).or_else(|error| {
        let _ = remove_link(&staged);
        if std::fs::read_link(link).is_ok_and(|target| target == dir) { Ok(()) } else { Err(error) }
    })
}

fn remove_link(link: &std::path::Path) -> std::io::Result<()> {
    if cfg!(windows) { std::fs::remove_dir(link) } else { std::fs::remove_file(link) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn value<'a>(env: &'a ProcessEnv, key: &str) -> Option<&'a str> {
        env.set.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_default_account_keeps_its_login_in_its_own_file_and_never_sets_a_home() {
        let env = process_env(&Account::default(), ["GOOGLE_CLOUD_REGION".to_owned(), "PATH".to_owned()]);
        assert_eq!(value(&env, "AGY_CLI_DISABLE_AUTO_UPDATE"), Some("1"));
        assert_eq!(value(&env, "GEMINI_HOME"), None);
        assert_eq!(value(&env, "SSH_CONNECTION"), Some(SEPARATE_LOGIN), "o chaveiro é uma vaga só para todas as contas");
        assert_eq!(value(&env, "AGY_ACP_FORCE_FILE_STORAGE"), Some("1"));
        assert!(!env.unset.contains(&"SSH_CONNECTION".to_owned()));
        assert!(env.unset.contains(&"GEMINI_HOME".to_owned()));
        assert!(env.unset.contains(&"GOOGLE_CLOUD_REGION".to_owned()));
        assert!(!env.unset.contains(&"PATH".to_owned()));
    }

    #[test]
    fn an_extra_account_gets_its_folder_and_a_separate_login() {
        let env = process_env(&Account::extra(PathBuf::from("/h/.antigravity-x")), []);
        assert_eq!(value(&env, "GEMINI_HOME"), Some("/h/.antigravity-x"));
        assert_eq!(value(&env, "SSH_CONNECTION"), Some(SEPARATE_LOGIN));
        assert_eq!(value(&env, "AGY_ACP_FORCE_FILE_STORAGE"), Some("1"));
        assert!(!env.unset.iter().any(|k| k == "GEMINI_HOME" || k == "SSH_CONNECTION" || k == "AGY_ACP_FORCE_FILE_STORAGE"));
    }

    #[test]
    fn the_cli_of_an_extra_account_runs_with_a_home_whose_gemini_is_the_account_folder() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".antigravity-x");
        std::fs::create_dir_all(&dir).unwrap();
        let account = Account::extra(dir.clone());
        let env = cli_env(&account, home.path(), ["HOME".to_owned()]).unwrap();
        let cli_home = home.path().join(".hangar").join("antigravity-home").join("x");
        assert_eq!(value(&env, "HOME"), Some(&*cli_home.to_string_lossy()));
        assert!(!env.unset.contains(&"HOME".to_owned()));
        assert_eq!(std::fs::read_link(cli_home.join(".gemini")).unwrap(), dir);
        assert_eq!(cli_env(&account, home.path(), []).unwrap(), env, "a segunda chamada reaproveita o atalho");
        assert_eq!(value(&cli_env(&Account::default(), home.path(), []).unwrap(), "HOME"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_gemini_link_to_another_folder_is_swapped_for_the_account_folder() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".antigravity-x");
        std::fs::create_dir_all(&dir).unwrap();
        let link = home.path().join(".hangar/antigravity-home/x/.gemini");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.path(), &link).unwrap();
        cli_env(&Account::extra(dir.clone()), home.path(), []).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), dir);
        assert_eq!(std::fs::read_dir(link.parent().unwrap()).unwrap().count(), 1, "nenhum atalho provisório sobra");
    }

    #[test]
    fn without_browser_drops_the_display_and_mutes_browser() {
        let env = process_env(&Account::default(), []).without_browser();
        assert_eq!(env.set.iter().filter(|(k, _)| k == "BROWSER").map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["true"]);
        assert!(!env.unset.contains(&"BROWSER".to_owned()));
        assert!(env.unset.contains(&"DISPLAY".to_owned()) && env.unset.contains(&"WAYLAND_DISPLAY".to_owned()));
        assert_eq!(value(&env, "AGY_CLI_DISABLE_AUTO_UPDATE"), Some("1"));
    }

    #[test]
    fn the_prefix_unsets_each_variable() {
        let env = ProcessEnv { set: vec![], unset: vec!["A".into(), "B".into()] };
        assert_eq!(env.env_prefix(), ["env", "-u", "A", "-u", "B"]);
        assert!(ProcessEnv::default().env_prefix().is_empty());
        assert_eq!(env.command(false, vec!["agy".into()]), ["env", "-u", "A", "-u", "B", "agy"]);
        assert_eq!(env.command(true, vec!["agy".into()]), ["agy"]);
    }
}
