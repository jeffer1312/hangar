//! O `claude -p` em uma chamada (`hangar-claude-p`) ligado às contas do servidor.
pub use hangar_claude_p::*;

use futures_util::future::BoxFuture;
use serde_json::Value;
use std::time::Duration;

/// O `claude` do PATH do servidor, sem a autoridade dele no ambiente.
pub struct Cli { pub accounts: crate::accounts::AccountService, pub bridge: Option<crate::accounts::bridge::AccountsBridge> }

impl Cli {
    /// `run` com o teto de tempo dado.
    pub(crate) fn run_within<'a>(&'a self, prompt: &'a str, account: Option<&'a str>, limit: Duration) -> BoxFuture<'a, Result<Output, String>> {
        Box::pin(async move {
            let Some(command) = self.accounts.claude_command() else { return Err(NOT_FOUND.into()) };
            run_command(command, prompt, account, limit).await
        })
    }
}

impl Runner for Cli {
    fn run<'a>(&'a self, prompt: &'a str, account: Option<&'a str>) -> BoxFuture<'a, Result<Output, String>> {
        self.run_within(prompt, account, TIMEOUT)
    }

    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let rows = self.accounts.quotas(self.bridge.clone(), false, !fresh).await.map_err(|e| e.code.to_owned())?;
            Ok(rows.as_array().cloned().unwrap_or_default())
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    fn cli(path: &Path) -> Cli {
        let text = path.to_string_lossy().into_owned();
        let env = crate::accounts::environment::AccountEnvironment::from_map(BTreeMap::from([
            ("PATH".to_owned(), text.clone()), ("HOME".to_owned(), text)]));
        Cli { accounts: crate::accounts::AccountService::new(env), bridge: None }
    }

    #[tokio::test]
    async fn cli_runs_the_claude_of_the_path_with_fixed_argv_and_the_prompt_on_stdin() {
        // ASK-18..23 e ASK-25: argv da captura (`loop.py:293-296`), prompt só no stdin, cwd na pasta
        // temporária, CLAUDE_CONFIG_DIR só fora da conta padrão, saída lida como UTF-8.
        let dir = tempfile::tempdir().unwrap();
        let o = dir.path().display();
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{o}/argv'\npwd -P > '{o}/cwd'\ncat > '{o}/stdin'\n\
            printf '%s' \"${{CLAUDE_CONFIG_DIR-unset}}\" > '{o}/env'\nprintf 'ol\\303\\241\\r\\n'\nprintf 'aviso' >&2\nexit 3\n");
        let source = dir.path().join("claude.conteudo");
        std::fs::write(&source, script).unwrap();
        // `install` grava e fecha noutro processo: sem ETXTBSY com os outros testes criando processos.
        assert!(std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(dir.path().join("claude")).status().unwrap().success());
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        let cli = cli(dir.path());
        let got = cli.run("pergunta\nlinha 2", None).await.unwrap();
        assert_eq!((got.code, got.stdout.as_str(), got.stderr.as_str()), (3, "olá\n", "aviso"));
        assert_eq!(read("argv").lines().collect::<Vec<_>>(), ["-p", "--model", "sonnet", "--no-session-persistence", "--tools", "",
            "--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#]);
        assert_eq!(read("stdin"), "pergunta\nlinha 2");
        assert_eq!(Path::new(read("cwd").trim_end()), std::env::temp_dir().canonicalize().unwrap());
        // Conta padrão: o ambiente do servidor como está (`env=None` no Python).
        assert_eq!(read("env"), std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_else(|_| "unset".into()));
        cli.run("p", Some("/conta/b")).await.unwrap();
        assert_eq!(read("env"), "/conta/b");
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(self::cli(empty.path()).run("p", None).await.unwrap_err(), "claude CLI não encontrado");
    }

    /// Um `claude` de mentira com `body` (sh) na pasta `dir`.
    fn fake(dir: &Path, body: &str) -> Cli {
        let source = dir.join("claude.conteudo");
        std::fs::write(&source, format!("#!/bin/sh\n{body}\n")).unwrap();
        assert!(std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(dir.join("claude")).status().unwrap().success());
        cli(dir)
    }

    #[tokio::test]
    async fn invalid_utf8_in_the_output_becomes_the_replacement_character() {
        // ASK-23 (`errors="replace"`): byte inválido vira U+FFFD, sem falhar a leitura.
        let dir = tempfile::tempdir().unwrap();
        let got = fake(dir.path(), "cat > /dev/null\nprintf 'a\\377b'\nprintf '\\376' >&2").run("p", None).await.unwrap();
        assert_eq!((got.code, got.stdout.as_str(), got.stderr.as_str()), (0, "a\u{FFFD}b", "\u{FFFD}"));
    }

    #[tokio::test]
    async fn cli_past_the_time_limit_is_stopped() {
        // ASK-24: o CLI que passa do teto é encerrado e a falha diz que excedeu o tempo.
        let dir = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let got = fake(dir.path(), "cat > /dev/null\nsleep 30").run_within("p", None, Duration::from_millis(300)).await;
        assert_eq!(got.unwrap_err(), "claude -p excedeu o tempo (0 s)");
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn cli_that_fails_to_start_says_the_kind_of_error() {
        // `claude` sem bit de execução: o 502 diz o motivo em vez de "excedeu o tempo ou falhou".
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("claude"), "#!/bin/sh\n").unwrap();
        assert_eq!(cli(dir.path()).run("p", None).await.unwrap_err(), "claude -p falhou ao iniciar: permission denied");
    }
}
