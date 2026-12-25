//! Os argumentos do lançador, os mesmos que o servidor monta (`session_open::codex::launcher_argv`),
//! com as recusas e o texto de uso que o pane mostrava.

/// O uso que acompanha toda recusa de argumento.
pub(crate) const USAGE: &str = "usage: hangar-codex-tui [-h] [--name NAME] [--cwd CWD] [--prompt PROMPT]
                        [--resume RESUME] [--model MODEL] [--effort EFFORT]
                        [--approval-policy {never,on-request}]
                        [--sandbox {read-only,workspace-write,danger-full-access}]
                        [--tool-output-token-limit TOOL_OUTPUT_TOKEN_LIMIT]
";

pub(crate) const HELP: &str = concat!("usage: hangar-codex-tui [-h] [--name NAME] [--cwd CWD] [--prompt PROMPT]
                        [--resume RESUME] [--model MODEL] [--effort EFFORT]
                        [--approval-policy {never,on-request}]
                        [--sandbox {read-only,workspace-write,danger-full-access}]
                        [--tool-output-token-limit TOOL_OUTPUT_TOKEN_LIMIT]

options:
  -h, --help            show this help message and exit
  --name NAME
  --cwd CWD
  --prompt PROMPT
  --resume RESUME       retoma a conversa deste id em vez de abrir uma nova
  --model MODEL         modelo do Codex (vira `-m` na TUI)
  --effort EFFORT       nivel de raciocinio; vira sobrescrita de config, nao flag
  --approval-policy {never,on-request}
  --sandbox {read-only,workspace-write,danger-full-access}
  --tool-output-token-limit TOOL_OUTPUT_TOKEN_LIMIT
");

const APPROVALS: [&str; 2] = ["never", "on-request"];
const SANDBOXES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];
const TIERS: [&str; 3] = crate::session_open::ServiceTier::NAMES;

/// O que o pane recebeu, sem interpretar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Args {
    pub name: String,
    pub cwd: Option<String>,
    pub prompt: Option<String>,
    pub resume: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub codex_home: Option<String>,
    pub codex_account: Option<String>,
    pub approval: Option<&'static str>,
    pub sandbox: Option<&'static str>,
    pub limit: Option<u64>,
    pub config: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
    Help,
    Run(Args),
}

/// Recusa antes de qualquer efeito; sai com 2.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Erro de uso: o uso e a frase, como o `argparse` mostrava.
    Usage(String),
    /// Sem nome da sessão: só a frase.
    NoName,
}

impl Refusal {
    pub fn render(&self) -> String {
        match self {
            Self::Usage(message) => format!("{USAGE}hangar-codex-tui: error: {message}\n"),
            Self::NoName => "hangar-codex-tui: --name (ou CP_SESSION_NAME) e obrigatorio\n".into(),
        }
    }
}

fn choice(flag: &str, value: &str, allowed: &[&'static str]) -> Result<&'static str, Refusal> {
    allowed.iter().copied().find(|item| *item == value).ok_or_else(|| {
        let list = allowed.iter().map(|item| format!("'{item}'")).collect::<Vec<_>>().join(", ");
        Refusal::Usage(format!("argument {flag}: invalid choice: '{value}' (choose from {list})"))
    })
}

/// O `int()` do Python: espaço nas pontas, sinal e `_` entre dígitos (`1_000`).
fn python_int(text: &str) -> Option<i128> {
    let text = text.trim();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let groups: Vec<&str> = digits.split('_').collect();
    if groups.iter().any(|group| group.is_empty() || !group.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let number: i128 = groups.concat().parse().ok()?;
    Some(if negative { -number } else { number })
}

/// Como o `argparse` decide que o próximo item é outra opção e não o valor: começa com `-`, não é só
/// `-`, não é número negativo e não tem espaço (`--prompt "- lista"` é valor; `--prompt -x`, não).
fn looks_like_option(token: &str) -> bool {
    let negative = token.strip_prefix('-').is_some_and(|rest| {
        let (whole, fraction) = rest.split_once('.').map_or((rest, None), |(w, f)| (w, Some(f)));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        match fraction {
            None => !whole.is_empty() && digits(whole),
            Some(fraction) => !fraction.is_empty() && digits(whole) && digits(fraction),
        }
    });
    token.starts_with('-') && token != "-" && !negative && !token.contains(' ')
}

/// `raw` sem o subcomando; `env_name` é o `CP_SESSION_NAME` que o tmux carimbou no pane.
pub(crate) fn parse(raw: &[String], env_name: Option<&str>) -> Result<Parsed, Refusal> {
    let mut args = Args::default();
    let mut name: Option<String> = env_name.map(str::to_owned);
    let mut limit: Option<(i128, String)> = None;
    let mut unknown: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < raw.len() {
        let token = raw[at].as_str();
        at += 1;
        if token == "-h" || token == "--help" {
            return Ok(Parsed::Help);
        }
        let (flag, inline) = match token.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (token, None),
        };
        const FLAGS: [&str; 14] = ["--name", "--cwd", "--prompt", "--prompt-b64", "--resume", "--model", "--effort", "--service-tier",
            "--codex-home", "--codex-account", "--approval-policy", "--sandbox", "--tool-output-token-limit", "--config"];
        if !FLAGS.contains(&flag) {
            unknown.push(token);
            continue;
        }
        let value = match inline {
            Some(value) => value,
            None if at < raw.len() && !looks_like_option(&raw[at]) => {
                at += 1;
                raw[at - 1].clone()
            }
            None => return Err(Refusal::Usage(format!("argument {flag}: expected one argument"))),
        };
        match flag {
            "--name" => name = Some(value),
            "--cwd" => args.cwd = Some(value),
            "--prompt" => args.prompt = Some(value),
            // Interna: o servidor manda assim a mensagem com quebra de linha (`session_open::codex::prompt_args`).
            "--prompt-b64" => {
                use base64::Engine;
                let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(value.as_bytes()).ok();
                let text = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
                args.prompt = Some(text.ok_or_else(|| Refusal::Usage(format!("argument {flag}: invalid base64 value: '{value}'")))?);
            }
            "--resume" => args.resume = Some(value),
            "--model" => args.model = Some(value),
            "--effort" => args.effort = Some(value),
            "--service-tier" => args.service_tier = Some(choice(flag, &value, &TIERS)?.to_owned()),
            "--codex-home" => args.codex_home = Some(value),
            "--codex-account" => args.codex_account = Some(value),
            "--approval-policy" => args.approval = Some(choice(flag, &value, &APPROVALS)?),
            "--sandbox" => args.sandbox = Some(choice(flag, &value, &SANDBOXES)?),
            "--tool-output-token-limit" => {
                let number = python_int(&value).ok_or_else(|| Refusal::Usage(format!("argument {flag}: invalid int value: '{value}'")))?;
                limit = Some((number, value));
            }
            _ => args.config.push(value),
        }
    }
    if !unknown.is_empty() {
        return Err(Refusal::Usage(format!("unrecognized arguments: {}", unknown.join(" "))));
    }
    match limit {
        Some((number, _)) if number <= 0 => return Err(Refusal::Usage("--tool-output-token-limit precisa ser positivo".into())),
        Some((number, text)) => args.limit = Some(u64::try_from(number)
            .map_err(|_| Refusal::Usage(format!("argument --tool-output-token-limit: invalid int value: '{text}'")))?),
        None => {}
    }
    // Retomar sem id é abrir conversa nova, como o `if args.resume` da TUI.
    if args.resume.as_deref() == Some("") {
        args.resume = None;
    }
    args.name = name.filter(|name| !name.is_empty()).ok_or(Refusal::NoName)?;
    Ok(Parsed::Run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_open::codex::{Launch, launcher_argv, pane, prompt_args};
    use serde_json::Value;
    use std::collections::BTreeMap;

    fn run(raw: &[&str], name: Option<&str>) -> Result<Parsed, Refusal> {
        parse(&raw.iter().map(|s| s.to_string()).collect::<Vec<_>>(), name)
    }

    /// A ordem e os nomes que o servidor manda (`launcher_argv`) chegam inteiros.
    #[test]
    fn the_server_argv_is_read_whole() {
        let Ok(Parsed::Run(args)) = run(&["--cwd", "/w", "--service-tier", "priority", "--codex-home", "/h/.codex", "--codex-account", "b",
            "--resume", "t-1", "--model", "gpt-6", "--effort", "high", "--approval-policy", "on-request", "--sandbox", "read-only",
            "--tool-output-token-limit", "9000", "--prompt", "começa", "--config", "a=1", "--config=b=2"], Some("cx")) else { panic!() };
        assert_eq!(args, Args { name: "cx".into(), cwd: Some("/w".into()), prompt: Some("começa".into()), resume: Some("t-1".into()),
            model: Some("gpt-6".into()), effort: Some("high".into()), service_tier: Some("priority".into()), codex_home: Some("/h/.codex".into()),
            codex_account: Some("b".into()), approval: Some("on-request"), sandbox: Some("read-only"), limit: Some(9000),
            config: vec!["a=1".into(), "b=2".into()] });
        // `--name` vence o do pane; prompt com hífen só como o argparse aceitava (espaço, número, `=`).
        for prompt in ["- lista", "-5", "-1.5", "-"] {
            let Ok(Parsed::Run(args)) = run(&["--name", "outra", "--prompt", prompt], Some("cx")) else { panic!("{prompt}") };
            assert_eq!((args.name.as_str(), args.prompt.as_deref()), ("outra", Some(prompt)));
        }
        let Ok(Parsed::Run(args)) = run(&["--prompt=-x"], Some("cx")) else { panic!() };
        assert_eq!(args.prompt.as_deref(), Some("-x"));
        assert_eq!(run(&["--prompt", "-x"], Some("cx")), Err(Refusal::Usage("argument --prompt: expected one argument".into())));
        assert_eq!(run(&["--help"], None), Ok(Parsed::Help));
    }

    /// A mensagem de várias linhas chega em base64 e sai inteira; valor que não decodifica é recusa de uso.
    #[test]
    fn the_base64_prompt_is_decoded_whole_and_a_bad_one_is_refused() {
        let Ok(Parsed::Run(args)) = run(&["--prompt-b64", "bGluaGEgMQpsaW5oYSAy"], Some("cx")) else { panic!() };
        assert_eq!(args.prompt.as_deref(), Some("linha 1\nlinha 2"));
        assert_eq!(run(&["--prompt-b64", "não é base64"], Some("cx")),
            Err(Refusal::Usage("argument --prompt-b64: invalid base64 value: 'não é base64'".into())));
        assert_eq!(run(&["--prompt-b64", "/w"], Some("cx")),
            Err(Refusal::Usage("argument --prompt-b64: invalid base64 value: '/w'".into())), "bytes que não são UTF-8");
    }

    #[test]
    fn a_missing_value_or_a_negative_limit_is_a_usage_error() {
        assert_eq!(run(&["--cwd"], Some("cx")), Err(Refusal::Usage("argument --cwd: expected one argument".into())));
        assert_eq!(run(&["--tool-output-token-limit", "-3"], Some("cx")), Err(Refusal::Usage("--tool-output-token-limit precisa ser positivo".into())));
        // O limite vem antes do nome, como no Python.
        assert_eq!(run(&["--tool-output-token-limit", "0"], None), Err(Refusal::Usage("--tool-output-token-limit precisa ser positivo".into())));
        assert_eq!(run(&["--resume", ""], Some("cx")).map(|p| matches!(p, Parsed::Run(Args { resume: None, .. }))), Ok(true));
        // O `int()` do Python: espaço, sinal e `_` entre dígitos.
        for (text, wanted) in [(" 9000 ", 9000), ("+5", 5), ("1_000", 1000)] {
            assert_eq!(run(&["--tool-output-token-limit", text], Some("cx")).map(|p| matches!(p, Parsed::Run(Args { limit: Some(n), .. }) if n == wanted)), Ok(true), "{text}");
        }
        for text in ["1__0", "_1", "1.5", "x"] {
            assert_eq!(run(&["--tool-output-token-limit", text], Some("cx")),
                Err(Refusal::Usage(format!("argument --tool-output-token-limit: invalid int value: '{text}'"))));
        }
    }

    fn launch() -> Launch {
        Launch { cwd: "/w".into(), codex_home: "/h/.codex".into(), account: "default".into(), mode: "Full Access".into(), ..Launch::default() }
    }

    /// A primeira mensagem com quebra de linha sai do comando do pane sem quebra; o lançador a lê inteira.
    #[test]
    fn a_multi_line_prompt_leaves_the_pane_command_without_a_line_break() {
        let text = "Primeira linha: responda apenas MULTI-OK.\r\nSegunda linha: confirme.\núltima";
        let argv = launcher_argv(&Launch { prompt: Some(text.into()), ..launch() }, false).unwrap();
        assert!(argv.iter().all(|arg| !arg.contains(['\r', '\n'])), "{argv:?}");
        let at = argv.iter().position(|arg| arg == "--prompt-b64").expect("--prompt-b64");
        assert!(!argv[at + 1].starts_with('-') && !argv[at + 1].contains(['=', ' ', '"', '\'']), "{}", argv[at + 1]);
        let raw: Vec<String> = argv[2..].to_vec();
        let Ok(Parsed::Run(args)) = parse(&raw, Some("cx")) else { panic!("{raw:?}") };
        assert_eq!(args.prompt.as_deref(), Some(text));
        assert_eq!(prompt_args("uma linha só", false), ["--prompt".to_owned(), "uma linha só".to_owned()]);
    }

    /// No Windows a primeira mensagem vai sempre em base64: o psmux roda o comando pelo PowerShell, que
    /// corta o argumento na primeira aspa dupla. No Linux a de uma linha segue crua.
    #[test]
    fn on_windows_the_prompt_never_reaches_the_pane_command_raw() {
        let line = r#"a folha "Mais ações" em C:\x\\y, do 'Expo' (`mobile/`)"#;
        let pane_of = |text: &str, windows: bool| pane("cx", "k", &Launch { prompt: Some(text.into()), ..launch() }, false, &Value::Null, None,
            windows, &BTreeMap::new()).unwrap().command;
        for text in [line.to_owned(), format!("{line}\nsegunda linha")] {
            let command = pane_of(&text, true);
            assert!(!command.iter().any(|arg| arg.contains("Mais") || arg == "--prompt"), "o prompt foi cru para o comando do pane: {command:?}");
            let at = command.iter().position(|arg| arg == "--prompt-b64").expect("--prompt-b64");
            let raw: Vec<String> = command[2..].to_vec();
            let Ok(Parsed::Run(args)) = parse(&raw, Some("cx")) else { panic!("{raw:?}") };
            assert_eq!(args.prompt.as_deref(), Some(text.as_str()), "{}", command[at + 1]);
        }
        assert!(pane_of(line, false).windows(2).any(|pair| pair[0] == "--prompt" && pair[1] == line));
    }

    proptest::proptest! {
        /// Qualquer argv chega a um desfecho: nunca pânico, e toda recusa leva o uso ou a frase do nome.
        #[test]
        fn any_argv_parses_or_refuses_with_the_usage(raw in proptest::collection::vec("[-a-z=0-9 ]{0,12}", 0..8), name in proptest::option::of("[a-z]{0,4}")) {
            match parse(&raw, name.as_deref()) {
                Ok(_) => {}
                Err(refusal) => {
                    let text = refusal.render();
                    proptest::prop_assert!(text.starts_with("usage: hangar-codex-tui") || text == Refusal::NoName.render(), "{text}");
                }
            }
        }
    }
}
