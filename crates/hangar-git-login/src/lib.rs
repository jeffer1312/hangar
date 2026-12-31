//! O login que o Git desta máquina tem num site: ler, conferir e guardar. Quem o leva de uma máquina a outra é o servidor.
//! O valor nunca sai em texto de erro, em log nem no `Debug`.
use std::{
    fmt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::{io::AsyncWriteExt, process::Command};
use zeroize::Zeroizing;

/// Um ajudante preso esperando uma janela não segura quem perguntou.
const DEADLINE: Duration = Duration::from_secs(10);
/// Mais que isto não é um login.
const MAX_FIELD: usize = 16 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    pub username: String,
    pub password: Zeroizing<String>,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Login(..)")
    }
}

impl Login {
    /// Uma quebra de linha criaria outro campo no que o Git lê.
    fn whole(&self) -> bool {
        let clean = |text: &str| text.len() <= MAX_FIELD && !text.contains(['\n', '\r', '\0']);
        !self.password.is_empty() && clean(&self.username) && clean(&self.password)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// O Git daqui não tem login no site.
    Missing,
    /// Vence logo e só se renova aqui: em outra máquina deixaria de valer.
    Temporary,
    /// Nenhum ajudante do Git guardou.
    NotKept,
    /// Sem Git, ajudante preso ou site que não é um.
    Unavailable,
}

impl Refused {
    pub fn code(self) -> &'static str {
        match self {
            Self::Missing => "main_machine_git_login_missing",
            Self::Temporary => "main_machine_git_login_temporary",
            Self::NotKept => "main_machine_git_login_not_kept",
            Self::Unavailable => "main_machine_git_login_unavailable",
        }
    }
}

/// `nome` ou `nome:porta`, em minúsculas.
pub fn valid_site(site: &str) -> bool {
    let (host, port) = site.split_once(':').map_or((site, None), |(host, port)| (host, Some(port)));
    let named = !host.is_empty() && host.len() <= 253 && !host.starts_with(['-', '.'])
        && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.');
    named && port.is_none_or(|port| port.parse::<u16>().is_ok_and(|port| port > 0) && port.bytes().all(|byte| byte.is_ascii_digit()))
}

/// O site de um endereço HTTPS. Por SSH o login é a chave da máquina, que não se copia.
pub fn site_of(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let place = rest.split(['/', '?', '#']).next()?;
    let site = place.rsplit_once('@').map_or(place, |(_, site)| site).to_ascii_lowercase();
    let site = site.strip_suffix(":443").unwrap_or(&site).to_owned();
    valid_site(&site).then_some(site)
}

/// O Git com a casa e a configuração de `home`.
pub struct Git {
    home: PathBuf,
    /// A casa não é a de quem roda o servidor: nada da configuração dele entra.
    apart: bool,
}

impl Git {
    pub fn new(home: &Path) -> Self {
        Self { apart: std::env::home_dir().is_none_or(|own| own != home), home: home.to_owned() }
    }

    pub async fn has(&self, site: &str) -> bool {
        self.read(site).await.is_ok()
    }

    pub async fn read(&self, site: &str) -> Result<Login, Refused> {
        if !valid_site(site) {
            return Err(Refused::Unavailable);
        }
        let asked = Zeroizing::new(format!("protocol=https\nhost={site}\n\n"));
        let (ok, answer) = self.run(&["credential", "fill"], &asked).await?;
        if !ok {
            return Err(Refused::Missing);
        }
        let field = |name: &str| answer.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        let login = Login { username: field("username").unwrap_or_default().to_owned(), password: Zeroizing::new(field("password").unwrap_or_default().to_owned()) };
        if field("password_expiry_utc").is_some() || field("oauth_refresh_token").is_some() {
            return Err(Refused::Temporary);
        }
        if login.whole() { Ok(login) } else { Err(Refused::Missing) }
    }

    /// Guarda e confere lendo de volta. Sem ajudante que guarde, o `store` do Git entra só para este site.
    pub async fn store(&self, site: &str, login: &Login) -> Result<(), Refused> {
        if !valid_site(site) || !login.whole() {
            return Err(Refused::Unavailable);
        }
        if !self.forgets().await? && self.keep(site, login).await? {
            return Ok(());
        }
        let key = format!("credential.https://{site}.helper");
        let (_, before) = self.run(&["config", "--global", "--get-all", &key], "").await?;
        // O valor vazio tira da vez os ajudantes gerais, que responderiam antes com o login velho.
        let kept = match self.helpers(&key, &["", "store"]).await {
            Ok(()) => self.keep(site, login).await,
            Err(refused) => Err(refused),
        };
        if kept == Ok(true) {
            tracing::info!(site, "login do Git: guardado pelo store, só para este site");
            return Ok(());
        }
        self.helpers(&key, &before.lines().collect::<Vec<_>>()).await?;
        kept?;
        Err(Refused::NotKept)
    }

    async fn keep(&self, site: &str, login: &Login) -> Result<bool, Refused> {
        let told = |login: &Login| Zeroizing::new(format!("protocol=https\nhost={site}\nusername={}\npassword={}\n\n", login.username, login.password.as_str()));
        let old = self.read(site).await.ok().filter(|old| old != login);
        // O de outro usuário não dá lugar ao novo: os dois ficariam, e o velho responde antes.
        if let Some(old) = &old {
            self.run(&["credential", "reject"], &told(old)).await?;
        }
        let kept = match self.run(&["credential", "approve"], &told(login)).await {
            Ok(_) => Ok(self.read(site).await.is_ok_and(|kept| kept == *login)),
            Err(refused) => Err(refused),
        };
        // O que não ficou inteiro não pode custar o login que esta máquina já tinha. A falha daqui já está no log de `run`.
        if kept != Ok(true) {
            let _ = self.run(&["credential", "reject"], &told(login)).await;
            if let Some(old) = &old {
                let _ = self.run(&["credential", "approve"], &told(old)).await;
            }
        }
        kept
    }

    /// O único ajudante daqui é o `cache`, que esquece em minutos.
    async fn forgets(&self) -> Result<bool, Refused> {
        let (_, helpers) = self.run(&["config", "--get-all", "credential.helper"], "").await?;
        let mut helpers = helpers.lines().filter(|helper| !helper.is_empty()).peekable();
        Ok(helpers.peek().is_some() && helpers.all(|helper| helper.split(' ').next() == Some("cache")))
    }

    async fn helpers(&self, key: &str, values: &[&str]) -> Result<(), Refused> {
        // Sai com erro quando não havia nenhum.
        self.run(&["config", "--global", "--unset-all", key], "").await?;
        for value in values {
            if !self.run(&["config", "--global", "--add", key, value], "").await?.0 {
                return Err(Refused::NotKept);
            }
        }
        Ok(())
    }

    async fn run(&self, args: &[&str], input: &str) -> Result<(bool, Zeroizing<String>), Refused> {
        let mut command = Command::new("git");
        command.args(args).current_dir(&self.home).env("HOME", &self.home)
            .env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "").env("GCM_INTERACTIVE", "never").env("LC_ALL", "C")
            .env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_CONFIG_PARAMETERS").env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_TRACE").env_remove("GIT_TRACE_SETUP").env_remove("GCM_TRACE").env_remove("GCM_TRACE_SECRETS")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        if self.apart {
            command.env("GIT_CONFIG_NOSYSTEM", "1").env("XDG_CONFIG_HOME", self.home.join(".config")).env_remove("GIT_CONFIG_GLOBAL");
        }
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let failed = |what: &'static str| {
            tracing::warn!(code = "main_machine_git_login_unavailable", operation = args[..2].join(" "), what, "login do Git: o comando não terminou");
            Refused::Unavailable
        };
        let mut child = command.spawn().map_err(|_| failed("não rodou"))?;
        let mut stdin = child.stdin.take();
        let work = async {
            if let Some(stdin) = &mut stdin {
                // Quem não lê a entrada fecha antes: o resultado dele é que conta.
                let _ = stdin.write_all(input.as_bytes()).await;
            }
            drop(stdin);
            child.wait_with_output().await
        };
        let output = tokio::time::timeout(DEADLINE, work).await.map_err(|_| failed("passou do prazo"))?.map_err(|_| failed("não respondeu"))?;
        let raw = Zeroizing::new(output.stdout);
        let text = std::str::from_utf8(&raw).map_err(|_| Refused::Unavailable)?;
        Ok((output.status.success(), Zeroizing::new(text.to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "git.example";

    fn login(password: &str) -> Login {
        Login { username: "dona".into(), password: Zeroizing::new(password.into()) }
    }

    fn config(home: &Path, text: &str) {
        std::fs::write(home.join(".gitconfig"), text).unwrap();
    }

    #[tokio::test]
    async fn a_login_kept_is_read_back_and_a_new_one_takes_its_place() {
        let home = tempfile::tempdir().unwrap();
        config(home.path(), "[credential]\n\thelper = store\n");
        let git = Git::new(home.path());
        assert_eq!(git.read(SITE).await, Err(Refused::Missing));
        for password in ["um", "dois"] {
            git.store(SITE, &login(password)).await.unwrap();
            assert_eq!(git.read(SITE).await, Ok(login(password)));
        }
        assert!(!git.has("outro.example").await);
    }

    #[tokio::test]
    async fn without_a_helper_only_this_site_gets_one() {
        let home = tempfile::tempdir().unwrap();
        let git = Git::new(home.path());
        git.store(SITE, &login("um")).await.unwrap();
        assert!(git.has(SITE).await && !git.has("outro.example").await);
        let kept = std::fs::read_to_string(home.path().join(".gitconfig")).unwrap();
        assert!(kept.contains("https://git.example"));
        assert!(!kept.contains("[credential]"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_helper_that_answers_with_an_old_login_gives_way_on_this_site() {
        let home = tempfile::tempdir().unwrap();
        config(home.path(), "[credential]\n\thelper = \"!f() { test \\\"$1\\\" = get && echo username=velha && echo password=velha; }; f\"\n");
        let git = Git::new(home.path());
        assert!(git.has(SITE).await);
        git.store(SITE, &login("novo")).await.unwrap();
        assert_eq!(git.read(SITE).await, Ok(login("novo")));
        assert_eq!(git.read("outro.example").await.unwrap().username, "velha");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_login_that_is_not_kept_gives_the_old_one_back() {
        let home = tempfile::tempdir().unwrap();
        // Guarda qualquer um, menos o novo.
        let helper = "case $1 in\nget) cat kept 2>/dev/null ;;\nerase) rm -f kept ;;\nstore) cat > told; grep -q password=novo told || cp told kept ;;\nesac\n";
        std::fs::write(home.path().join("helper.sh"), helper).unwrap();
        config(home.path(), "[credential]\n\thelper = \"!sh helper.sh\"\n");
        let git = Git::new(home.path());
        assert_eq!(git.keep(SITE, &login("velho")).await, Ok(true));
        assert_eq!(git.keep(SITE, &login("novo")).await, Ok(false));
        assert_eq!(git.read(SITE).await, Ok(login("velho")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_login_that_expires_stays_where_it_renews() {
        let home = tempfile::tempdir().unwrap();
        config(home.path(), "[credential]\n\thelper = \"!f() { test \\\"$1\\\" = get && echo username=dona && echo password=x && echo password_expiry_utc=99999999999; }; f\"\n");
        assert_eq!(Git::new(home.path()).read(SITE).await, Err(Refused::Temporary));
    }

    #[tokio::test]
    async fn a_field_with_a_line_break_never_reaches_git() {
        let home = tempfile::tempdir().unwrap();
        let git = Git::new(home.path());
        assert_eq!(git.store(SITE, &login("a\nhost=mau.example")).await, Err(Refused::Unavailable));
        assert_eq!(git.read("git.example\nhost=mau.example").await, Err(Refused::Unavailable));
    }

    #[test]
    fn only_an_https_address_names_a_site() {
        assert_eq!(site_of(&format!("https://{}:{}@Git.Example:8443/loja.git", "dona", "senha")).as_deref(), Some("git.example:8443"));
        assert_eq!(site_of("https://git.example:443/loja").as_deref(), Some("git.example"));
        for other in ["git@git.example:loja.git", "ssh://git@git.example/loja", "http://git.example/loja", "https://-x/loja", "https:///loja"] {
            assert_eq!(site_of(other), None, "{other}");
        }
        assert!(!format!("{:?}", login("segredo")).contains("segredo"));
    }
}
