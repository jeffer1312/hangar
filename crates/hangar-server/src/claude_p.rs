//! `claude -p` efêmero (sonnet), sem ferramenta nem MCP (os do perfil e os dos plugins): o texto vem
//! do usuário e roda com o perfil da máquina. A conta é a de mais folga; bateu o limite, relê as cotas e tenta UMA vez a
//! próxima. Usado pelo refino do loop e pelo Perguntar.
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(60);
const LIMIT_EXIT0_MAX: usize = 300;

static LIMIT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)hit your .*limit|usage limit|rate limit").unwrap());
/// Com exit 0 só é limite se a saída inteira FOR o aviso: resposta que cita "limit" fica.
static LIMIT_EXIT0: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
    r"(?i)^\s*(?:you'?ve hit your \w+ limit|claude ai usage limit reached|usage limit reached)").unwrap());

#[derive(Clone, Debug)]
pub struct Output { pub code: i64, pub stdout: String, pub stderr: String }

pub fn limited(o: &Output) -> bool {
    if o.code != 0 { return LIMIT.is_match(&format!("{}\n{}", o.stdout, o.stderr)); }
    let out = o.stdout.trim_matches(crate::loops::check::py_space);
    out.chars().count() <= LIMIT_EXIT0_MAX && LIMIT_EXIT0.is_match(out)
}

pub(crate) fn last_chars(s: &str, n: usize) -> String {
    let total = s.chars().count();
    s.chars().skip(total.saturating_sub(n)).collect()
}

/// Sem stderr (caso do limite), a causa está no stdout.
fn reason(o: &Output) -> String {
    let err = o.stderr.trim_matches(crate::loops::check::py_space);
    last_chars(if err.is_empty() { o.stdout.trim_matches(crate::loops::check::py_space) } else { err }, 500)
}

pub(crate) fn exhausted(row: &Value) -> bool {
    row["janelas"].as_array().is_some_and(|w| w.iter().any(|j| j["por_modelo"] != true && j["pct"].as_f64().is_some_and(|p| p >= 100.0)))
}

/// Pastas de config na ordem de tentativa; `None` é a conta padrão (o ambiente do servidor). A
/// padrão vai primeiro salvo leitura dela esgotada; as outras só com leitura boa e folga, pela
/// menor semana gasta. Conta Pro abaixo do limite, a padrão inclusive, vai depois das maiores abaixo dele.
pub fn order(rows: &[Value]) -> Vec<Option<String>> {
    let claude: Vec<&Value> = rows.iter().filter(|r| r["provedor"] == "claude").collect();
    let default = claude.iter().find(|r| r["ativa"] == true);
    let mut others: Vec<&Value> = claude.iter().copied().filter(|r| r["ativa"] != true && r["estado"] == "lida"
        && r["janelas"].as_array().is_some_and(|w| !w.is_empty()) && !exhausted(r)).collect();
    let week = |r: &Value| r["janelas"].as_array().into_iter().flatten().filter(|j| j["rotulo"] == "7d")
        .filter_map(|j| j["pct"].as_f64()).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p)))).unwrap_or(0.0);
    let now = crate::accounts::quotas::now();
    let below = |r: &Value| r["janelas"].as_array().and_then(|w| hangar_quota_priority::general_usage(w, now))
        .is_none_or(|u| u < hangar_quota_priority::QUOTA_LIMIT);
    // A ordem de `Priority::for_plan`: abaixo do limite primeiro, e ali a Pro atrás; acima dele, só a semana.
    let small = |r: &Value| hangar_quota_priority::is_small_plan_row(r) && below(r);
    others.sort_by(|a, b| (!below(a), small(a)).cmp(&(!below(b), small(b))).then(week(a).total_cmp(&week(b))));
    let mut out: Vec<Option<String>> = others.iter().map(|r| {
        let id = r["id"].as_str().unwrap_or("");
        Some(id.strip_prefix("claude:").unwrap_or(id).to_owned())
    }).collect();
    if !default.is_some_and(|r| exhausted(r)) {
        out.insert(if default.is_some_and(|r| small(r)) { others.partition_point(|r| below(r) && !small(r)) } else { 0 }, None);
    }
    if out.is_empty() { out.push(None); }
    out
}

fn account_name(account: &Option<String>) -> &str { account.as_deref().unwrap_or("padrão") }

/// `_avisar_leituras`: a escolha da conta feita sem dado confiável, como (é aviso, linha do log).
fn reading_warnings(rows: &[Value], now: f64) -> Vec<(bool, String)> {
    let claude: Vec<&Value> = rows.iter().filter(|r| r["provedor"] == "claude").collect();
    let mut out = Vec::new();
    if !claude.iter().any(|r| r["ativa"] == true && r["estado"] == "lida" && r["janelas"].as_array().is_some_and(|w| !w.is_empty())) {
        out.push((true, format!("claude -p: sem leitura de cota da conta padrão ({} leituras no cache); escolha caiu na padrão sem dados", claude.len())));
    }
    let old: Vec<String> = claude.iter().filter_map(|r| {
        let age = now - r["ts"].as_f64()?;
        (age > crate::accounts::quotas::cache::TTL).then(|| format!("{} ({}s)", r["label"].as_str().unwrap_or(""), age as i64))
    }).collect();
    if !old.is_empty() { out.push((false, format!("claude -p: escolhendo com leitura de cota velha: {}", old.join(", ")))); }
    out
}

/// O CLI e as cotas; o teste troca os dois.
pub trait Runner: Send + Sync {
    fn run<'a>(&'a self, prompt: &'a str, account: Option<&'a str>) -> BoxFuture<'a, Result<Output, String>>;
    /// Linhas de cota Claude; `fresh` relê em vez de usar o cache.
    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>>;
}

/// O stdout aparado, ou a frase da falha (vira 502).
pub async fn claude_p(prompt: &str, runner: &dyn Runner) -> Result<String, String> {
    let rows = match runner.quotas(false).await {
        Ok(rows) => {
            for (warn, line) in reading_warnings(&rows, crate::accounts::quotas::now()) {
                if warn { tracing::warn!(code = "loop_refine_quotas_unread", "{line}") } else { tracing::info!(code = "loop_refine_quotas_old", "{line}") }
            }
            rows
        }
        Err(e) => {
            tracing::warn!(code = "loop_refine_quotas_failed", "claude -p: cotas ilegíveis ({e}); vai na conta padrão");
            Vec::new()
        }
    };
    let mut account = order(&rows).swap_remove(0);
    let mut out = runner.run(prompt, account.as_deref()).await?;
    if limited(&out) {
        let first = format!("claude -p: conta {} bateu o limite: {}", account_name(&account), reason(&out));
        // A saída do `claude -p` pode trazer texto da conversa: vai num campo que o relatório não leva.
        tracing::warn!(code = "loop_refine_limit", output = %reason(&out), "claude -p: conta {} bateu o limite", account_name(&account));
        // A leitura em cache pode ser velha: relê antes de escolher a próxima.
        let rows = runner.quotas(true).await.map_err(|_| first.clone())?;
        let Some(next) = order(&rows).into_iter().find(|a| *a != account) else { return Err(first) };
        account = next;
        out = runner.run(prompt, account.as_deref()).await?;
        if out.code != 0 || limited(&out) {
            return Err(format!("{first}; segunda tentativa na conta {} falhou (exit {}): {}", account_name(&account), out.code, reason(&out)));
        }
    }
    if out.code != 0 { return Err(format!("claude -p falhou (exit {}): {}", out.code, reason(&out))); }
    tracing::info!(conta = account_name(&account), "claude -p atendido");
    let text = out.stdout.trim_matches(crate::loops::check::py_space);
    if text.is_empty() { return Err("claude -p devolveu saída vazia".into()); }
    Ok(text.to_owned())
}

/// O `claude` do PATH do servidor, sem a autoridade dele no ambiente.
pub struct Cli { pub accounts: crate::accounts::AccountService, pub bridge: Option<crate::accounts::bridge::AccountsBridge> }

impl Cli {
    /// `run` com o teto de tempo dado.
    pub(crate) fn run_within<'a>(&'a self, prompt: &'a str, account: Option<&'a str>, limit: Duration) -> BoxFuture<'a, Result<Output, String>> {
        Box::pin(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let Some(mut command) = self.accounts.claude_command() else { return Err("claude CLI não encontrado".into()) };
            let failed = |e: std::io::Error| format!("claude -p falhou ao iniciar: {}", e.kind());
            command.args(["-p", "--model", "sonnet", "--no-session-persistence", "--tools", "", "--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#])
                .current_dir(std::env::temp_dir()).stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
            for key in crate::terminal_process::PRIVATE_ENV_KEYS { command.env_remove(key); }
            if let Some(dir) = account { command.env("CLAUDE_CONFIG_DIR", dir); }
            let mut tree = crate::terminal_process::CommandTree::configure(&mut command).map_err(failed)?;
            let mut child = command.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "claude CLI não encontrado".into() } else { failed(e) })?;
            if let Err(e) = tree.attach(&child) {
                crate::terminal_process::finish(&mut tree).await;
                let _ = child.wait().await;
                return Err(failed(e));
            }
            let (mut stdin, mut out, mut err) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
            // Pedido cancelado ou prazo estourado não matam o Claude no meio da renovação do token.
            let mut process = crate::accounts::refresh_guard::SettlingChild::new(tree, child);
            let input = crate::orchestration::codec::encode_utf8_replace(prompt);
            let done = tokio::time::timeout(limit, async {
                let write = async { let r = stdin.write_all(&input).await; drop(stdin); r };
                let (mut o, mut e) = (Vec::new(), Vec::new());
                let (w, ro, re) = tokio::join!(write, out.read_to_end(&mut o), err.read_to_end(&mut e));
                // Pipe fechado cedo pelo CLI não é falha: o código de saída diz.
                let _ = w;
                let status = process.child().wait().await;
                (ro.and(re).and(status), o, e)
            }).await;
            process.stop().await;
            match done {
                Ok((Ok(status), o, e)) => Ok(Output {
                    code: status.code().map_or(-1, i64::from),
                    stdout: String::from_utf8_lossy(&o).replace("\r\n", "\n").replace('\r', "\n"),
                    stderr: String::from_utf8_lossy(&e).replace("\r\n", "\n").replace('\r', "\n"),
                }),
                Ok((Err(e), _, _)) => Err(format!("claude -p falhou ao ler a saída: {}", e.kind())),
                Err(_) => Err(format!("claude -p excedeu o tempo ({} s)", limit.as_secs())),
            }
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

#[cfg(test)]
mod reading_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pro_account_goes_after_the_larger_ones() {
        let row = |id: &str, active: bool, plan: &str, week: f64| json!({"id": format!("claude:{id}"), "provedor": "claude",
            "estado": "lida", "ativa": active, "plano": plan, "janelas": [{"rotulo": "5h", "pct": 10.0}, {"rotulo": "7d", "pct": week}]});
        let some = |id: &str| Some(id.to_owned());
        assert_eq!(order(&[row("/pro", true, "pro", 5.0), row("/max", false, "max", 60.0)]), [some("/max"), None]);
        assert_eq!(order(&[row("/max", true, "max", 60.0), row("/pro", false, "pro", 5.0), row("/b", false, "max", 70.0)]),
            [None, some("/b"), some("/pro")]);
        assert_eq!(order(&[row("/pro", true, "pro", 5.0)]), [None], "só a Pro: ela continua valendo");
        let full = |id: &str, plan: &str, five: f64| json!({"id": format!("claude:{id}"), "provedor": "claude", "estado": "lida",
            "ativa": false, "plano": plan, "janelas": [{"rotulo": "5h", "pct": five}, {"rotulo": "7d", "pct": 40.0}]});
        assert_eq!(order(&[row("/pro", true, "pro", 5.0), full("/max", "max", 98.0)]), [None, some("/max")],
            "Max a 98% não passa na frente da Pro com folga");
        assert_eq!(order(&[row("/max", true, "max", 60.0), full("/b", "max", 98.0), full("/pro", "pro", 10.0)]),
            [None, some("/pro"), some("/b")]);
    }

    #[test]
    fn choice_without_a_default_reading_or_with_an_old_one_is_logged() {
        // ASK-27 (`_avisar_leituras`): sem leitura boa da padrão é aviso; leitura mais velha que o
        // TTL do cache é informação, com o rótulo e a idade. Só as linhas Claude contam.
        let now = 10_000.0;
        let good = json!({"provedor": "claude", "ativa": true, "estado": "lida", "janelas": [{"pct": 1}], "ts": now - 10.0, "label": "padrão"});
        let old = json!({"provedor": "claude", "ativa": false, "estado": "lida", "janelas": [{"pct": 1}], "ts": now - 301.4, "label": "b"});
        let codex = json!({"provedor": "codex", "ativa": true, "estado": "lida", "janelas": [{"pct": 1}], "ts": now - 900.0, "label": "Codex"});
        assert_eq!(reading_warnings(&[good.clone(), codex.clone()], now), vec![]);
        assert_eq!(reading_warnings(&[good, old.clone()], now),
            vec![(false, "claude -p: escolhendo com leitura de cota velha: b (301s)".to_owned())]);
        let unread = json!({"provedor": "claude", "ativa": true, "estado": "indisponivel", "janelas": [], "ts": null, "label": "padrão"});
        assert_eq!(reading_warnings(&[unread, old, codex], now), vec![
            (true, "claude -p: sem leitura de cota da conta padrão (2 leituras no cache); escolha caiu na padrão sem dados".to_owned()),
            (false, "claude -p: escolhendo com leitura de cota velha: b (301s)".to_owned())]);
        let empty_windows = json!({"provedor": "claude", "ativa": true, "estado": "lida", "janelas": [], "ts": now, "label": "padrão"});
        assert_eq!(reading_warnings(&[empty_windows], now).len(), 1, "leitura sem janelas não é dado");
    }

    struct Once(std::sync::Mutex<Option<Output>>);

    impl Runner for Once {
        fn run<'a>(&'a self, _prompt: &'a str, _account: Option<&'a str>) -> BoxFuture<'a, Result<Output, String>> {
            Box::pin(async move { Ok(self.0.lock().unwrap().take().unwrap()) })
        }
        fn quotas(&self, _fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> { Box::pin(async { Ok(Vec::new()) }) }
    }

    #[tokio::test]
    async fn failure_reason_keeps_the_last_500_characters() {
        // ASK-31 (`_motivo`): stderr, senão stdout, aparado, últimos 500 caracteres (não bytes).
        let fail = |stdout: &str, stderr: &str| Once(std::sync::Mutex::new(Some(Output { code: 1, stdout: stdout.into(), stderr: stderr.into() })));
        let long = format!("{}{}", "x".repeat(100), "é".repeat(500));
        assert_eq!(claude_p("p", &fail("", &format!("{long}\n"))).await, Err(format!("claude -p falhou (exit 1): {}", "é".repeat(500))));
        assert_eq!(claude_p("p", &fail(&long, "  ")).await, Err(format!("claude -p falhou (exit 1): {}", "é".repeat(500))));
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
