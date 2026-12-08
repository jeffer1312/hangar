//! O que se sabe de uma conta sem ler o token: o próprio agy responde se há login (agy models), o arquivo de
//! primeiro uso diz se os Termos já foram aceitos, e o logout do ACP encerra o login.
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::env::ProcessEnv;
use crate::Account;

const SIGNED_OUT: &str = "sign in";
/// Com o login perdido o `agy` começa o login do Google e imprime o link em vez de responder.
const LOGIN_PROMPT: &str = "log in with google";

pub(crate) fn signed_out(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains(SIGNED_OUT) || text.contains(LOGIN_PROMPT)
}

fn command(program: &Path, cwd: &Path, env: &ProcessEnv) -> Command {
    let env = env.clone().without_browser();
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for key in &env.unset { cmd.env_remove(key); }
    for (key, value) in &env.set { cmd.env(key, value); }
    cmd
}

/// Roda o agy com os argumentos e devolve (saiu com sucesso, stdout+stderr); None se passou do prazo.
pub(crate) fn run(program: &Path, cwd: &Path, env: &ProcessEnv, args: &[&str], limit: Duration) -> std::io::Result<Option<(bool, String)>> {
    let mut child = command(program, cwd, env).args(args).spawn()?;
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    std::thread::spawn(move || {
        let mut text = String::new();
        for stream in [stdout.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), stderr.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
            let _ = std::io::Read::read_to_string(&mut BufReader::new(stream), &mut text);
        }
        let _ = tx.send(text);
    });
    // Um prazo só para ler e sair: um filho que fecha a saída e não termina não segura quem chamou.
    let deadline = std::time::Instant::now() + limit;
    let text = match rx.recv_timeout(limit) {
        Ok(text) => text,
        Err(_) => { let _ = child.kill(); let _ = child.wait(); return Ok(None) }
    };
    loop {
        if let Some(status) = child.try_wait()? { return Ok(Some((status.success(), text))); }
        if std::time::Instant::now() >= deadline { let _ = child.kill(); let _ = child.wait(); return Ok(None); }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A versão do `agy` instalado (`agy --version`); None sem resposta no prazo ou sem versão na saída.
pub fn version(program: &Path, cwd: &Path, env: &ProcessEnv, limit: Duration) -> std::io::Result<Option<(u32, u32, u32)>> {
    Ok(run(program, cwd, env, &["--version"], limit)?.and_then(|(ok, text)| ok.then(|| crate::version::parse(&text)).flatten()))
}

/// Some(true) com login, Some(false) sem; None quando o agy não respondeu no prazo ou falhou de outro jeito.
pub fn signed_in(program: &Path, cwd: &Path, env: &ProcessEnv, limit: Duration) -> std::io::Result<Option<bool>> {
    Ok(run(program, cwd, env, &["models"], limit)?.and_then(|(ok, text)| answer(ok, &text)))
}

/// Os modelos que a conta pode usar, como o agy models lista (id, nome). O esforço vem no id
/// (gemini-4-neon-high). None sem login, no prazo estourado ou com saída que não é a lista.
pub fn models(program: &Path, cwd: &Path, env: &ProcessEnv, limit: Duration) -> std::io::Result<Option<Vec<(String, String)>>> {
    Ok(run(program, cwd, env, &["models"], limit)?.and_then(|(ok, text)| ok.then(|| model_lines(&text)).filter(|m| !m.is_empty())))
}

fn model_lines(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|line| {
        let (id, name) = line.split_once('\t')?;
        let id = id.trim();
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))).then(|| (id.to_owned(), name.trim().to_owned()))
    }).collect()
}

fn answer(success: bool, text: &str) -> Option<bool> {
    if signed_out(text) { return Some(false); }
    (success && text.lines().any(|l| l.contains('\t'))).then_some(true)
}

/// O e-mail com que o `agy` da conta entrou, pelo log que ele mesmo grava (`authenticated successfully as …`) no
/// `agy` sem `acp` aberto por último na pasta: é o do `agy models` que confere o login. Só o log, nunca o token.
pub fn signed_email(account: &Account, home: &Path) -> Option<String> {
    use std::io::Read;
    const MARK: &str = "authenticated successfully as ";
    const HEAD: u64 = 512 * 1024;
    // O nome traz a hora em que o `agy` abriu: uma sessão longa segue escrevendo no log dela, que fica com a data
    // de alteração mais nova sem ser a conferência de agora.
    // Entrada ilegível deixa a lista incompleta, e o mais novo dela podia ser um log antigo: sem e-mail.
    let mut newest = None;
    for entry in std::fs::read_dir(account.data_dir(home).join("log")).ok()? {
        let path = entry.ok()?.path();
        let cli = path.file_name().and_then(|n| n.to_str()).is_some_and(|name| name.starts_with("cli-") && name.ends_with(".log"));
        if cli && path.is_file() && newest.as_ref().is_none_or(|best| path > *best) { newest = Some(path); }
    }
    let newest = newest?;
    let mut bytes = Vec::new();
    std::fs::File::open(newest).ok()?.take(HEAD).read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes).lines().rev().find_map(|line| {
        let email = line.split_once(MARK)?.1.split_whitespace().next()?;
        let valid = email.contains('@') && email.chars().all(|c| c.is_ascii_alphanumeric() || "@._%+-".contains(c));
        valid.then(|| email.to_owned())
    })
}

/// Os Termos do Google aceitos nesta pasta (cache/onboarding.json). Pasta nova abre a tela de aceite na
/// primeira sessão com terminal; quem aceita é a pessoa, nunca o Hangar.
pub fn onboarding_complete(account: &Account, home: &Path) -> bool {
    std::fs::read_to_string(account.data_dir(home).join("cache").join("onboarding.json")).ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|value| value["onboardingComplete"] == true)
}

/// Encerra o login da conta pelo método logout do ACP. Ok(false) quando o agy recusou ou não respondeu.
pub fn logout(program: &Path, cwd: &Path, account: &Account, env: &ProcessEnv, limit: Duration) -> std::io::Result<bool> {
    let mut cmd = command(program, cwd, env);
    cmd.arg("acp").args(account.acp_args()).stdin(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("stdout"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() { break; }
        }
    });
    let send = |stdin: &mut std::process::ChildStdin, value: serde_json::Value| writeln!(stdin, "{value}").and_then(|_| stdin.flush());
    send(&mut stdin, serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": crate::acp::PROTOCOL_VERSION,
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}, "clientInfo": {"name": "hangar"}}}))?;
    let deadline = std::time::Instant::now() + limit;
    let (mut asked, mut done) = (false, false);
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(line) = rx.recv_timeout(left) else { break };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        match value["id"].as_u64() {
            Some(1) if !asked => { send(&mut stdin, serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "logout", "params": {}}))?; asked = true; }
            Some(2) => { done = value.get("error").is_none(); break; }
            _ => {}
        }
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signed_email_comes_from_the_newest_cli_log_of_the_account() {
        let home = tempfile::tempdir().unwrap();
        let account = Account::extra(home.path().join(".antigravity-x"));
        let log = account.data_dir(home.path()).join("log");
        std::fs::create_dir_all(&log).unwrap();
        assert_eq!(signed_email(&account, home.path()), None, "sem log não há e-mail");
        let line = |email: &str| format!("I1204 19:24:34.190579 1 server_oauth.go:226] OAuth: authenticated successfully as {email}\n");
        let put = |name: &str, text: &str, secs: u64| {
            let path = log.join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
        };
        put("cli-20261204_190000.log", &line("antiga@example.com"), 1_000);
        put("cli-20261204_200000.log", &format!("começo\n{}", line("nova@example.com")), 2_000);
        put("acp-server-20261204_210000-1.log", &line("sessao@example.com"), 3_000);
        assert_eq!(signed_email(&account, home.path()).as_deref(), Some("nova@example.com"));
        put("cli-20261204_190000.log", &line("antiga@example.com"), 5_000);
        assert_eq!(signed_email(&account, home.path()).as_deref(), Some("nova@example.com"),
            "a sessão longa que segue escrevendo no log antigo não vence a conferência aberta depois");
        std::fs::write(log.join("cli-20261204_210000.log"), [line("nova@example.com").as_bytes(), &[0xff, 0xfe]].concat()).unwrap();
        assert_eq!(signed_email(&account, home.path()).as_deref(), Some("nova@example.com"), "byte fora do UTF-8 não apaga o e-mail");
        put("cli-20261204_220000.log", "You are not logged into Antigravity.\n", 4_000);
        assert_eq!(signed_email(&account, home.path()), None, "o log mais novo sem login não herda o e-mail de antes");
    }

    #[test]
    fn the_models_answer_says_if_there_is_a_login() {
        assert_eq!(answer(true, "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\n"), Some(true));
        assert_eq!(answer(false, "Fetching available models...\nError: Please sign in to view available models."), Some(false));
        assert_eq!(answer(false, "Open this link in a browser to log in with Google:\nhttps://accounts.google.com/o/oauth2/auth?x"), Some(false));
        assert_eq!(answer(false, "boom"), None);
    }

    #[test]
    fn the_model_list_keeps_only_tab_separated_ids() {
        let text = "Fetching available models...
gemini-4-neon-high	Gemini 4 Neon (High)
gemini-3.8-flash-low	Gemini 3.8 Flash (Low)
";
        assert_eq!(model_lines(text), [("gemini-4-neon-high".to_owned(), "Gemini 4 Neon (High)".to_owned()), ("gemini-3.8-flash-low".to_owned(), "Gemini 3.8 Flash (Low)".to_owned())]);
    }

    #[test]
    fn the_onboarding_file_says_if_the_terms_were_accepted() {
        let home = tempfile::tempdir().unwrap();
        let account = Account::default();
        assert!(!onboarding_complete(&account, home.path()));
        let cache = account.data_dir(home.path()).join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("onboarding.json"), r#"{"consumerOnboardingComplete":true,"onboardingComplete":true}"#).unwrap();
        assert!(onboarding_complete(&account, home.path()));
    }
}
