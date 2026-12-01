//! `hangar-server orq`: o condutor da orquestração, subcomando a subcomando, no lugar do `orq.py`.
//! Flags, saídas, códigos de saída e o prefixo `orq: ` no stderr são os do `orq.py`: o roteador
//! `skills/orquestrar/scripts/orq` manda para cá só o que está em [`PORTED`].
mod advance;
mod args;
mod batch;
mod check;
mod commit;
mod event;
mod events;
mod follow;
mod init;
mod jev;
mod lock;
mod notify;
mod patch;
mod process;
mod project;
mod read;
mod review;
mod roster;
mod rounds;
mod run;

use std::io::Write;
use std::process::ExitCode;

use args::{Opt, Parsed};

/// Subcomandos atendidos aqui; o roteador repete esta lista (o teste `router_routes_every_ported_subcommand` confere).
pub const PORTED: &[&str] = &[
    "readiness",
    "read",
    "ball",
    "done",
    "team",
    "log",
    "batch",
    "lock",
    "screen",
    "podar",
    "prune-archive",
    "proof",
    "validate-events",
    "init",
    "plan-check",
    "event",
    "check",
    "commit",
    "apply-patch",
    "review-package",
    "notify",
    "advance",
];

/// Os que ainda rodam no `orq.py`: nome conhecido, mas recusado aqui com o caminho certo.
const NOT_PORTED: &[&str] = &[];

const USAGE: &str = "usage: orq [-h] [--dir DIR] <command> ...";

/// O que um subcomando devolve: as saídas inteiras e o código, escritos só no fim.
#[derive(Debug, Default)]
pub(crate) struct Report {
    pub(crate) out: String,
    pub(crate) err: String,
    pub(crate) code: u8,
}

/// Falhas com o código do `orq.py`: `OrqError` e uso errado saem 2; exceção não prevista, 1.
#[derive(Debug)]
pub(crate) enum Failure {
    Orq(String),
    Usage(String),
    Unexpected(String),
}

impl Report {
    pub(crate) fn line(text: impl Into<String>) -> Self {
        let mut out = text.into();
        out.push('\n');
        Self { out, ..Self::default() }
    }

    pub(crate) fn with_code(mut self, code: u8) -> Self {
        self.code = code;
        self
    }
}

impl Failure {
    /// O texto que o `str(e)` do Python daria.
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Orq(message) | Self::Usage(message) | Self::Unexpected(message) => message,
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Unexpected(error.to_string())
    }
}

/// Entrada do subcomando `orq` do `hangar-server`; `args` vem sem o `orq`.
pub fn cli(args: &[String]) -> ExitCode {
    let report = match dispatch(args) {
        Ok(Command::Done(report)) => report,
        Ok(Command::Storage(storage)) => return crate::storage::cli(&storage),
        Err(failure) => failed(failure),
    };
    let _ = std::io::stdout().lock().write_all(report.out.as_bytes());
    let _ = std::io::stderr().lock().write_all(report.err.as_bytes());
    ExitCode::from(report.code)
}

enum Command {
    Done(Report),
    /// Argumentos já prontos para o `storage::cli`, que escreve a própria saída.
    Storage(Vec<String>),
}

fn failed(failure: Failure) -> Report {
    match failure {
        Failure::Orq(message) => Report { err: format!("orq: {message}\n"), code: 2, ..Report::default() },
        Failure::Usage(message) => Report { err: format!("{USAGE}\norq: error: {message}\n"), code: 2, ..Report::default() },
        Failure::Unexpected(message) => Report { err: format!("orq: {message}\n"), code: 1, ..Report::default() },
    }
}

fn dispatch(args: &[String]) -> Result<Command, Failure> {
    let (dir, sub, rest) = split_global(args)?;
    let Some(sub) = sub else {
        return Ok(Command::Done(Report::line(format!("{USAGE}\n\n{}", PORTED.join(", ")))));
    };
    if NOT_PORTED.contains(&sub.as_str()) {
        return Err(Failure::Orq(format!(
            "{sub} ainda roda no orq.py: chame pelo roteador skills/orquestrar/scripts/orq"
        )));
    }
    if !PORTED.contains(&sub.as_str()) {
        let choices: Vec<String> = PORTED.iter().chain(NOT_PORTED).map(|c| format!("'{c}'")).collect();
        return Err(Failure::Usage(format!(
            "argument command: invalid choice: '{sub}' (choose from {})",
            choices.join(", ")
        )));
    }
    if sub == "proof" {
        return storage_command(&sub, dir, Vec::new(), rest.to_vec());
    }
    let parsed = match args::parse(rest, options(&sub), positionals(&sub))? {
        Some(parsed) => parsed,
        None => return Ok(Command::Done(Report::line(help(&sub)))),
    };
    if matches!(sub.as_str(), "podar" | "prune-archive") {
        let flags = ["--apply", "--check", "--receipt"]
            .into_iter()
            .filter(|flag| parsed.flag(&flag[2..]))
            .map(str::to_owned)
            .collect();
        return storage_command(&sub, dir, flags, Vec::new());
    }
    let dir = dir.as_deref();
    let report = match sub.as_str() {
        "readiness" => readiness(&parsed)?,
        "read" => read::read(dir, &parsed)?,
        "ball" => roster::ball(dir, &parsed)?,
        "done" => roster::done(dir)?,
        "team" => roster::team(dir)?,
        "log" => log(dir, &parsed)?,
        "batch" => batch::take(dir, &parsed)?,
        "lock" | "screen" => lock::lock(dir, &parsed)?,
        "validate-events" => events::validate_files(parsed.positionals()),
        "init" => init::init(dir, &parsed)?,
        "plan-check" => project::plan_check(&parsed)?,
        "event" => event::event(dir, &parsed)?,
        "check" => check::check(dir, &parsed)?,
        "commit" => commit::commit(dir, &parsed)?,
        "apply-patch" => patch::apply_patch(dir, &parsed)?,
        "review-package" => review::review_package(dir, &parsed)?,
        "notify" => notify::notify(dir, &parsed)?,
        "advance" => advance::advance(dir, &parsed)?,
        _ => unreachable!("todo subcomando de PORTED tem ramo"),
    };
    Ok(Command::Done(report))
}

/// `--dir` só antes do subcomando, como no argparse do `orq.py`.
fn split_global(args: &[String]) -> Result<(Option<String>, Option<String>, &[String]), Failure> {
    let mut dir = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "-h" || arg == "--help" {
            return Ok((dir, None, &[]));
        }
        if let Some(value) = args::long_value(arg, "dir") {
            dir = Some(value.to_owned());
            i += 1;
            continue;
        }
        if args::long_matches(arg, "dir") {
            let value = args
                .get(i + 1)
                .filter(|next| !args::looks_like_option(next))
                .ok_or_else(|| Failure::Usage("argument --dir: expected one argument".into()))?;
            dir = Some(value.clone());
            i += 2;
            continue;
        }
        if args::looks_like_option(arg) {
            return Err(Failure::Usage(format!("unrecognized arguments: {arg}")));
        }
        return Ok((dir, Some(arg.clone()), &args[i + 1..]));
    }
    Err(Failure::Usage("the following arguments are required: command".into()))
}

fn options(sub: &str) -> &'static [Opt] {
    use args::Opt::{Flag, Many, Value};
    match sub {
        "readiness" => &[Value("repo")],
        "read" => &[Value("task"), Value("last")],
        "ball" => &[Flag("with-arbiter"), Flag("coverage")],
        "lock" | "screen" => &[Value("owner"), Value("wait-min")],
        "log" => &[Value("task")],
        "notify" => &[Flag("alarm")],
        "advance" => &[Flag("detach")],
        "podar" => &[Flag("apply"), Flag("check")],
        "init" => &[
            Value("arbiter"),
            Value("repo"),
            Value("contract"),
            Many("untouchable"),
            Value("plan"),
            Flag("auto"),
            Value("jev"),
            Value("regex"),
        ],
        "plan-check" => &[Value("repo"), Flag("stamp")],
        "event" => event::OPTIONS,
        "check" => &[Value("task"), Value("commit"), Value("repo")],
        "commit" => &[Value("task"), Value("hash"), Value("repo")],
        "apply-patch" => &[Value("task"), Value("repo")],
        "review-package" => &[Value("task"), Value("rodada"), Value("repo"), Value("report")],
        "prune-archive" => &[Flag("apply"), Flag("check"), Flag("receipt")],
        _ => &[],
    }
}

/// Quantos posicionais cada subcomando recebe; `None` aceita qualquer número.
fn positionals(sub: &str) -> Option<&'static [&'static str]> {
    match sub {
        "read" => Some(&["what"]),
        "lock" => Some(&["action", "resource"]),
        "screen" | "batch" => Some(&["action"]),
        "log" | "notify" => Some(&["text"]),
        "plan-check" => Some(&["plan"]),
        "event" => Some(&["tipo"]),
        "validate-events" => None,
        _ => Some(&[]),
    }
}

fn help(sub: &str) -> String {
    let mut usage = format!("usage: orq {sub}");
    for option in options(sub) {
        match option {
            Opt::Flag(name) => usage.push_str(&format!(" [--{name}]")),
            Opt::Value(name) | Opt::Many(name) => {
                usage.push_str(&format!(" [--{name} {}]", name.to_uppercase().replace('-', "_")));
            }
        }
    }
    match positionals(sub) {
        Some(names) => {
            for name in names {
                usage.push(' ');
                usage.push_str(name);
            }
        }
        None => usage.push_str(" file [file ...]"),
    }
    usage
}

fn storage_command(
    sub: &str,
    dir: Option<String>,
    flags: Vec<String>,
    command: Vec<String>,
) -> Result<Command, Failure> {
    let dir = dir.filter(|d| !d.is_empty());
    let directory = if sub == "prune-archive" {
        dir.map(|d| run::expand_user(&d))
            .unwrap_or_else(|| crate::common::home().join(".hangar").join("orq"))
    } else {
        let raw = dir
            .or_else(|| std::env::var("ORQ_DIR").ok())
            .filter(|d| !d.is_empty())
            .ok_or_else(|| Failure::Orq("informe --dir ou ORQ_DIR".into()))?;
        run::expand_user(&raw)
    };
    let mut args = vec![sub.to_owned(), directory.to_string_lossy().into_owned()];
    args.extend(flags);
    args.extend(command);
    Ok(Command::Storage(args))
}

fn readiness(parsed: &Parsed) -> Result<Report, Failure> {
    let repo = parsed.required("repo")?;
    let repo = run::resolve(&run::expand_user(repo));
    let found = crate::plan::find(&repo);
    Ok(Report::line(hangar_core::pycompat::pyjson::dumps_unicode(&found, false)))
}

fn log(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let d = run::base_dir(dir)?;
    let text = parsed.positional(0);
    let entry = match parsed.int("task")? {
        Some(task) => format!("T{task} {text}"),
        None => text.to_owned(),
    };
    run::journal_append(&d, &entry)?;
    Ok(Report::line("ok"))
}

#[cfg(test)]
mod tests;
