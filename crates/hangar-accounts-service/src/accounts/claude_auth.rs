//! Identidade nativa e cache invalidado pela credencial, sem renovar autenticação.
use super::{
    AccountKey, GuardMode, Provider,
    catalog::{Account, AccountError, AccountService},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::AsyncReadExt;

type CacheEntry = (tokio::time::Instant, Option<Vec<u8>>, u64, Value);
#[derive(Clone, Default)]
pub struct AuthCache {
    entries: Arc<Mutex<HashMap<AccountKey, CacheEntry>>>,
    generations: Arc<Mutex<HashMap<AccountKey, u64>>>,
    gates: super::locks::KeyedGates,
    /// Prazo da CLI do Claude; `None` = o de produção (10 s, 20 s no `mcp list`). Teste que mede outro prazo
    /// injeta um que a subida da CLI falsa nunca alcança.
    pub cli_timeout: Option<Duration>,
}
impl AuthCache {
    pub fn invalidate(&self, key: &AccountKey) {
        let mut generations = self.generations.lock().unwrap();
        *generations.entry(key.clone()).or_default() += 1;
        self.entries.lock().unwrap().remove(key);
    }
}
pub fn unavailable(reason: &str) -> Value {
    json!({"estado":"indisponivel","loggedIn":null,"email":null,"plano":null,"motivo":reason,"refreshExpiresAt":null})
}
pub fn auth_public(raw: Option<Value>) -> Value {
    let Some(raw) = raw else {
        return unavailable("cli-indisponivel");
    };
    let Some(logged) = raw["loggedIn"].as_bool() else {
        return unavailable("formato-desconhecido");
    };
    let text = |key: &str| {
        raw[key]
            .as_str()
            .filter(|s| !s.contains('\u{fffd}'))
            .map(str::to_owned)
    };
    let mut state = json!({"estado":"ok","loggedIn":logged,"email":text("email"),"plano":text("subscriptionType"),"motivo":null,"refreshExpiresAt":null});
    // Só quando cobra por uso: o login de assinatura continua com os campos de sempre.
    if logged && matches!(raw["authMethod"].as_str(), Some("api_key" | "api_key_helper" | "third_party")) {
        state["by_key"] = json!(true);
    }
    state
}
pub fn token_signature(path: &Path, strict: bool) -> Result<Option<Vec<u8>>, AccountError> {
    let bytes = match fs::read(path.join(".credentials.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) if !strict => return Ok(None),
        Err(_) => return Err(credential_error()),
    };
    let raw: Value = match serde_json::from_slice(&bytes) {
        Ok(Value::Object(object)) => Value::Object(object),
        _ if !strict => return Ok(None),
        _ => return Err(credential_error()),
    };
    let oauth = &raw["claudeAiOauth"];
    if strict && !oauth.is_null() && !oauth.is_object() {
        return Err(credential_error());
    }
    Ok(oauth["accessToken"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|token| {
            ring::digest::digest(&ring::digest::SHA256, token.as_bytes())
                .as_ref()
                .to_vec()
        }))
}
pub fn credential_error() -> AccountError {
    AccountError::new(
        409,
        "erro_login_credencial_ilegivel",
        "Não foi possível ler a credencial da conta. Tente novamente.",
        json!({}),
    )
}
impl AccountService {
    pub fn claude_by_label(&self, label: &str) -> Result<Account, AccountError> {
        catalog_account(self.claude_catalog()?.as_array().unwrap_or(&vec![]), label)
    }
    /// Uma leitura do catálogo para o laço inteiro; cada linha resolve como `claude_by_label`.
    pub fn claude_accounts(&self) -> Result<Vec<(Value, Account)>, AccountError> {
        let catalog = self.claude_catalog()?;
        let rows = catalog.as_array().ok_or_else(AccountError::io)?;
        rows.iter()
            .map(|row| {
                let label = row["label"].as_str().ok_or_else(AccountError::io)?;
                Ok((row.clone(), catalog_account(rows, label)?))
            })
            .collect()
    }
    pub fn validate_claude(&self, account: &Account, key: &AccountKey) -> Result<(), AccountError> {
        let current = self.claude_by_label(&account.id)?;
        if AccountKey::new(Provider::Claude, &current.home)
            .ok()
            .as_ref()
            != Some(key)
        {
            return Err(AccountError::io());
        }
        Ok(())
    }
    pub fn claude_command(&self) -> Option<tokio::process::Command> {
        let program = self.claude_program()?;
        let mut command = tokio::process::Command::new(&program[0]);
        command.args(&program[1..]);
        Some(command)
    }
    /// O `claude` do `PATH` da conta como argv. No Windows a instalação pelo npm deixa no `PATH`
    /// só o `claude.cmd`: o executável fica no pacote (`bin/claude.exe`; antigo, `node` + `cli.js`).
    pub fn claude_program(&self) -> Option<Vec<std::path::PathBuf>> {
        let path = &self
            .env
            .base
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))?
            .1;
        for dir in std::env::split_paths(path) {
            if cfg!(windows) {
                let exe = dir.join("claude.exe");
                if exe.is_file() {
                    return Some(vec![exe]);
                }
                // O pacote npm fica em `node_modules` (global) ou ao lado da `.bin` (local). Rodar o
                // executável dele evita o `cmd.exe` e as aspas do `claude.cmd`.
                let package = if dir.file_name().is_some_and(|n| n == ".bin") {
                    dir.with_file_name("@anthropic-ai/claude-code")
                } else {
                    dir.join("node_modules/@anthropic-ai/claude-code")
                };
                let shim = dir.join("claude.cmd").is_file();
                let exe = package.join("bin/claude.exe");
                if shim && native_executable(&exe) {
                    return Some(vec![exe]);
                }
                let script = package.join("cli.js");
                if script.is_file() {
                    let node = std::env::split_paths(path)
                        .map(|dir| dir.join("node.exe"))
                        .find(|p| p.is_file())?;
                    return Some(vec![node, script]);
                }
                // A pasta do `claude.cmd` é a que o terminal rodaria: sem executável nela, outra
                // instalação mais adiante no `PATH` seria outro `claude`.
                if shim {
                    return None;
                }
            } else if dir.join("claude").is_file() {
                return Some(vec![dir.join("claude")]);
            }
        }
        None
    }
    pub(super) async fn claude_cli(
        &self,
        account: &Account,
        args: &[&str],
    ) -> Result<(bool, Vec<u8>), &'static str> {
        let Some(mut command) = self.claude_command() else {
            return Err("cli_missing");
        };
        let mut environment = self.env.base.clone();
        environment.retain(|key, _| {
            !matches!(
                key.to_ascii_uppercase().as_str(),
                "CP_AUTH_TOKEN"
                    | "HANGAR_INTERNAL_SECRET"
                    | "HANGAR_RUNTIME_INSTANCE" | "HANGAR_AUTH_CONTEXT"
                    | "HANGAR_SERVER_LISTEN"
            ) && !key.to_ascii_uppercase().starts_with("ANTHROPIC_")
                && !matches!(
                    key.to_ascii_uppercase().as_str(),
                    "CLAUDE_CODE_OAUTH_TOKEN" | "CLAUDE_CODE_OAUTH_TOKEN_FILE"
                )
        });
        environment.insert(
            "CLAUDE_CONFIG_DIR".into(),
            account.home.to_string_lossy().into(),
        );
        command
            .args(args)
            .env_clear()
            .envs(environment)
            .current_dir(&self.env.home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut tree = hangar_core::terminal_process::CommandTree::configure(&mut command)
            .map_err(|_| "cli_not_started")?;
        let mut child = command.spawn().map_err(|_| "cli_not_started")?;
        if tree.attach(&child).is_err() {
            hangar_core::terminal_process::finish(&mut tree).await;
            let _ = child.wait().await;
            // O processo já existiu: conta como CLI que rodou.
            return Err("cli_failed");
        }
        let mut stdout = child.stdout.take().unwrap().take(65537);
        // Cancelar quem espera (a renovação que cede a vez) não mata o CLI no meio da renovação.
        let mut process = super::refresh_guard::SettlingChild::new(tree, child);
        let timeout = self.claude_auth.cli_timeout
            .unwrap_or(Duration::from_secs(if args == ["mcp", "list"] {20} else {10}));
        let result = tokio::time::timeout(timeout, async {
            let mut bytes = vec![];
            stdout
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| "cli_failed")?;
            let status = process.child().wait().await.map_err(|_| "cli_failed")?;
            if bytes.len() > 65536 {
                return Err("cli_invalid");
            }
            Ok((status.success(), bytes))
        })
        .await
        .unwrap_or(Err("cli_timeout"));
        process.stop().await;
        result
    }
    // O chamador conserva a guarda da tentativa; nunca readquirir uma shared aqui.
    pub async fn claude_auth_guarded(&self, account: &Account) -> Value {
        let raw = self
            .claude_cli(account, &["auth", "status", "--json"])
            .await
            .ok()
            .and_then(|(_, bytes)| {
                serde_json::from_str::<Value>(&String::from_utf8_lossy(&bytes)).ok()
            })
            .filter(Value::is_object);
        let mut state = auth_public(raw);
        if state["loggedIn"] == true {
            state["refreshExpiresAt"] = fs::read(account.home.join(".credentials.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|raw| raw["claudeAiOauth"]["refreshTokenExpiresAt"].as_f64())
                .map(|ms| json!(ms / 1000.0))
                .unwrap_or(Value::Null);
        }
        state
    }
    pub async fn read_claude_auth(&self, account: &Account) -> Value {
        let service = self.clone();
        let account = account.clone();
        tokio::spawn(async move {
            let Ok(key) = AccountKey::new(Provider::Claude, &account.home) else {
                return unavailable("cli-indisponivel");
            };
            let Ok(_guard) = service.locks.try_acquire(&key, GuardMode::Shared) else {
                return unavailable("cli-indisponivel");
            };
            if service.validate_claude(&account, &key).is_err() {
                return unavailable("cli-indisponivel");
            }
            let signature = fs::read(account.home.join(".credentials.json"))
                .ok()
                .map(|bytes| {
                    ring::digest::digest(&ring::digest::SHA256, &bytes)
                        .as_ref()
                        .to_vec()
                });
            let generation = *service
                .claude_auth
                .generations
                .lock()
                .unwrap()
                .get(&key)
                .unwrap_or(&0);
            let cached = || {
                let entries = service.claude_auth.entries.lock().unwrap();
                let (at, old, epoch, value) = entries.get(&key)?;
                (old == &signature
                    && *epoch == generation
                    && at.elapsed() < Duration::from_secs(if signature.is_some() { 120 } else { 30 }))
                .then(|| value.clone())
            };
            if let Some(value) = cached() {
                return value;
            }
            // Uma CLI por conta: quem chega junto espera e lê o que a primeira guardou.
            let gate = service.claude_auth.gates.gate(&key);
            let _reading = gate.lock().await;
            if let Some(value) = cached() {
                return value;
            }
            let state = service.claude_auth_guarded(&account).await;
            // Com a guarda da conta: gravado depois dela, o email poderia cair numa conta recriada com o mesmo nome.
            if state["loggedIn"] == true && let Some(email) = state["email"].as_str().filter(|email| !email.is_empty()) {
                service.remember_email(&account, email);
            }
            let generations = service.claude_auth.generations.lock().unwrap();
            if *generations.get(&key).unwrap_or(&0) == generation {
                service.claude_auth.entries.lock().unwrap().insert(
                    key,
                    (
                        tokio::time::Instant::now(),
                        signature,
                        generation,
                        state.clone(),
                    ),
                );
            }
            state
        })
        .await
        .unwrap_or_else(|_| unavailable("cli-indisponivel"))
    }
    pub async fn claude_logout_guarded(&self, account: &Account) -> Result<(), AccountError> {
        let key =
            AccountKey::new(Provider::Claude, &account.home).map_err(|_| AccountError::io())?;
        // Login trocado no terminal desde a última lista: o logout apaga o perfil, e o guardado seria o anterior.
        if let Some(email) = self.last_email(account) {
            self.remember_email(account, &email);
        }
        let result = self.claude_cli(account, &["auth", "logout"]).await;
        self.claude_auth.invalidate(&key);
        self.quick_renewals.clear(&key);
        self.login_needed.clear(&key);
        if !matches!(result, Ok((true, _)))
            || self.claude_auth_guarded(account).await["loggedIn"] != false
        {
            return Err(AccountError::new(
                502,
                "erro_logout_nao_confirmado",
                "a conta não apareceu deslogada depois do logout",
                json!({}),
            ));
        }
        Ok(())
    }
    /// Último email conhecido da conta sem login, para a tela de conexão dizer qual login ela espera: o do perfil (que
    /// sobra quando o login vence) ou o guardado enquanto ela estava conectada (o logout da CLI apaga o do perfil).
    /// Na padrão vale primeiro o perfil que ela lê, que pode ficar fora da pasta.
    fn last_email(&self, account: &Account) -> Option<String> {
        // Só o campo: o arquivo tem centenas de KB de estado da CLI.
        #[derive(serde::Deserialize)]
        struct Profile {
            #[serde(rename = "oauthAccount")]
            account: Option<ProfileAccount>,
        }
        #[derive(serde::Deserialize)]
        struct ProfileAccount {
            #[serde(rename = "emailAddress")]
            email: Option<String>,
        }
        let saved = || {
            let key = AccountKey::new(Provider::Claude, &account.home).ok()?;
            fs::read_to_string(self.email_file(&key).ok()?).ok()
        };
        let profile = |path: &Path| {
            let raw: Profile = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            raw.account?.email.filter(|email| !email.is_empty())
        };
        account.is_default.then(|| profile(&self.env.default_claude_json())).flatten()
            .or_else(|| profile(&account.home.join(".claude.json")))
            .or_else(saved)
    }
    pub(super) fn email_file(&self, key: &AccountKey) -> Result<std::path::PathBuf, AccountError> {
        self.sidecar(key, "claude-last-email")
    }
    pub(super) fn remember_email(&self, account: &Account, email: &str) {
        let Ok(key) = AccountKey::new(Provider::Claude, &account.home) else { return };
        let Ok(file) = self.email_file(&key) else { return };
        if fs::read_to_string(&file).is_ok_and(|saved| saved == email) {
            return;
        }
        if let Err(error) = hangar_core::fs::atomic_write(&file, email.as_bytes()) {
            tracing::warn!(code = "claude_last_email_unsaved", %error, "email da conta não foi guardado");
        }
    }
    pub fn complete_claude_onboarding(&self, account: &Account) {
        let mut paths = vec![account.home.join(".claude.json")];
        if AccountKey::new(Provider::Claude, &account.home)
            .ok()
            .zip(AccountKey::new(Provider::Claude, &self.env.home.join(".claude")).ok())
            .is_some_and(|(account, default)| account == default)
        {
            paths.push(self.env.home.join(".claude.json"));
        }
        for path in paths {
            let result = (|| -> std::io::Result<()> {
                let mut data = match fs::read(&path) {
                    Ok(bytes) => {
                        serde_json::from_slice::<Value>(&bytes).map_err(std::io::Error::other)?
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
                    Err(e) => return Err(e),
                };
                if !data.is_object() {
                    return Err(std::io::Error::other("configuração ilegível"));
                }
                if data["hasCompletedOnboarding"] == true {
                    return Ok(());
                }
                data["hasCompletedOnboarding"] = json!(true);
                let tmp = path.with_extension(format!(
                    "hangar-onboarding-{}",
                    super::claude_login::nonce()?
                ));
                fs::write(
                    &tmp,
                    serde_json::to_vec_pretty(&data).map_err(std::io::Error::other)?,
                )?;
                let result = hangar_core::fs::replace(&tmp, &path);
                if result.is_err() {
                    let _ = fs::remove_file(tmp);
                }
                result
            })();
            if result.is_err() {
                tracing::warn!(
                    code = "claude_onboarding_failed",
                    "não foi possível marcar as boas-vindas"
                );
            }
        }
    }
    /// Contas Claude que as telas mostram: a padrão e as marcadas.
    pub fn claude_listed(&self) -> Result<Vec<(Value, Account)>, AccountError> {
        Ok(self.claude_accounts()?.into_iter().filter(|(_, account)| {
            account.is_default
                || super::storage::real_file(&account.home.join(super::storage::CLAUDE_MARKER))
        }).collect())
    }
    pub async fn claude_states(&self) -> Result<Value, AccountError> {
        Ok(json!(self.claude_states_of(self.claude_listed()?).await))
    }
    /// Login de cada conta dada, na mesma ordem. Sem login confirmado, `email` é o último conhecido.
    pub async fn claude_states_of(&self, accounts: Vec<(Value, Account)>) -> Vec<Value> {
        use futures_util::StreamExt;
        // Cada leitura pode subir a CLI: algumas em paralelo poupam a soma sem subir uma por conta de uma vez.
        futures_util::stream::iter(accounts)
            .map(|(mut row, account)| async move {
                let mut login = self.read_claude_auth(&account).await;
                if login["loggedIn"] != true {
                    login["email"] = json!(self.last_email(&account));
                }
                row["login"] = login;
                row
            })
            .buffered(4)
            .collect()
            .await
    }
}

/// Rótulo repetido resolve para a primeira linha, como sempre fez a busca por rótulo.
pub fn catalog_account(rows: &[Value], label: &str) -> Result<Account, AccountError> {
    rows.iter()
        .find(|row| row["label"] == label)
        .and_then(|row| {
            row["path"].as_str().map(|path| Account {
                id: label.into(),
                home: path.into(),
                is_default: row["active"] == true,
            })
        })
        .ok_or_else(|| {
            AccountError::new(
                404,
                "erro_conta_inexistente",
                format!("conta {label} não existe"),
                json!({"nome":label}),
            )
        })
}

/// Sem o postinstall, o `bin/claude.exe` do pacote npm é um script de aviso, não um executável.
fn native_executable(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0; 2];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok_and(|()| &magic == b"MZ")
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::environment::AccountEnvironment;
    use super::*;

    fn program(path: &[&Path]) -> Option<Vec<std::path::PathBuf>> {
        let path = std::env::join_paths(path).unwrap().to_string_lossy().into_owned();
        AccountService::new(AccountEnvironment::from_map(
            [("HOME".into(), "C:\\".into()), ("PATH".into(), path)].into_iter().collect(),
        ))
        .claude_program()
    }

    #[test]
    fn npm_install_runs_the_package_exe_from_the_dir_with_claude_cmd() {
        let root = tempfile::tempdir().unwrap();
        let global = root.path().join("npm");
        let local = root.path().join("proj/node_modules/.bin");
        let stale = root.path().join("stale");
        for (bin, package) in [
            (&global, global.join("node_modules/@anthropic-ai/claude-code")),
            (&local, root.path().join("proj/node_modules/@anthropic-ai/claude-code")),
        ] {
            fs::create_dir_all(package.join("bin")).unwrap();
            fs::create_dir_all(bin).unwrap();
            fs::write(bin.join("claude.cmd"), "@echo off").unwrap();
            fs::write(package.join("bin/claude.exe"), b"MZ native").unwrap();
        }
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("claude.exe"), b"MZ old").unwrap();
        let exe = |dir: &Path| dir.join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");

        assert_eq!(program(&[&global, &stale]), Some(vec![exe(&global)]));
        assert_eq!(program(&[&local]), Some(vec![exe(&root.path().join("proj"))]));

        fs::write(exe(&global), "echo Error: claude native binary not installed.").unwrap();
        assert_eq!(program(&[&global, &stale]), None, "o aviso não roda nem cede a outro claude");
    }
}

#[cfg(test)]
mod last_email_tests {
    use super::super::environment::AccountEnvironment;
    use super::*;

    #[tokio::test]
    async fn signed_out_account_keeps_its_last_email_until_it_is_created_again() {
        let root = tempfile::tempdir().unwrap();
        let native = root.path().join("native");
        let script = native.join("node_modules/@anthropic-ai/claude-code/cli.js");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        // Como a CLI: o email só sai com login, e o logout apaga a credencial e o perfil.
        let source = "const fs=require('fs'),d=process.env.CLAUDE_CONFIG_DIR,c=d+'/.credentials.json';\
            if(process.argv.includes('logout')){fs.rmSync(c,{force:true});fs.writeFileSync(d+'/.claude.json','{}');}\
            else process.stdout.write(JSON.stringify(fs.existsSync(c)?{loggedIn:true,email:'work@example.test'}:{loggedIn:false}));";
        fs::write(script, source).unwrap();
        #[cfg(unix)]
        hangar_core::terminal_process::write_test_executable(&native.join("claude"), format!("#!/usr/bin/env node\n{source}"));
        #[cfg(windows)]
        fs::write(native.join("claude.cmd"), "@echo off").unwrap();
        let path = std::env::join_paths(
            std::iter::once(native.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        ).unwrap().to_string_lossy().into_owned();
        let home = root.path().to_string_lossy().into_owned();
        let mut service = AccountService::new(AccountEnvironment::from_map(
            [("HOME".into(), home.clone()), ("USERPROFILE".into(), home), ("PATH".into(), path)]
                .into_iter()
                .chain(std::env::vars().filter(|(key, _)| cfg!(windows) && key.eq_ignore_ascii_case("SystemRoot")))
                .collect(),
        ));
        service.claude_auth.cli_timeout = Some(Duration::from_secs(3600));
        let account = service.create(Provider::Claude, "work", |_| Ok(())).unwrap();
        async fn login(service: &AccountService, account: &Account) -> Value {
            service.claude_states_of(vec![(json!({}), account.clone())]).await.remove(0)["login"].clone()
        }
        assert_eq!(login(&service, &account).await["email"], Value::Null, "conta que nunca entrou");

        // Login vencido: a credencial sai e o perfil fica.
        fs::write(account.home.join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"work@example.test"}}"#).unwrap();
        let expired = login(&service, &account).await;
        assert_eq!((&expired["loggedIn"], &expired["email"]), (&json!(false), &json!("work@example.test")));

        fs::write(account.home.join(".credentials.json"), "{}").unwrap();
        assert_eq!(login(&service, &account).await["loggedIn"], json!(true));
        // Saída feita no terminal, sem passar pelo Hangar.
        service.claude_cli(&account, &["auth", "logout"]).await.unwrap();
        let signed_out = login(&service, &account).await;
        assert_eq!((&signed_out["loggedIn"], &signed_out["email"]), (&json!(false), &json!("work@example.test")));

        // Outro login feito no terminal, que nenhuma lista leu antes de a pessoa sair pelo Hangar.
        fs::write(account.home.join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"other@example.test"}}"#).unwrap();
        fs::write(account.home.join(".credentials.json"), "{}").unwrap();
        service.claude_logout_guarded(&account).await.unwrap();
        assert_eq!(login(&service, &account).await["email"], json!("other@example.test"));

        fs::remove_dir_all(&account.home).unwrap();
        let again = service.create(Provider::Claude, "work", |_| Ok(())).unwrap();
        assert_eq!(login(&service, &again).await["email"], Value::Null, "conta nova não herda o email da apagada");

        // A padrão lê o perfil ao lado da pasta; o de dentro é de um login antigo.
        let default = Account { id: "default".into(), home: root.path().join(".claude"), is_default: true };
        fs::create_dir_all(&default.home).unwrap();
        fs::write(default.home.join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"old@example.test"}}"#).unwrap();
        fs::write(root.path().join(".claude.json"), r#"{"oauthAccount":{"emailAddress":"current@example.test"}}"#).unwrap();
        assert_eq!(service.last_email(&default).as_deref(), Some("current@example.test"));
    }
}
