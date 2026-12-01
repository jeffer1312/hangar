//! O pedaço do argparse que o contrato do `orq` segue: opções longas com abreviação, `--x=v`, `--` e posicionais.
use std::collections::HashMap;

use hangar_core::orq_codec::integers::{Integer, literal_integer};

use super::Failure;

/// Uma opção longa do subcomando, sem os `--`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Opt {
    Flag(&'static str),
    Value(&'static str),
    /// `action="append"`: cada ocorrência acrescenta um valor.
    Many(&'static str),
}

#[derive(Debug, Default)]
pub(crate) struct Parsed {
    values: HashMap<&'static str, String>,
    many: HashMap<&'static str, Vec<String>>,
    flags: Vec<&'static str>,
    positionals: Vec<String>,
}

impl Opt {
    fn name(self) -> &'static str {
        match self {
            Self::Flag(name) | Self::Value(name) | Self::Many(name) => name,
        }
    }
}

impl Parsed {
    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Os valores de uma opção `Many`, na ordem da linha.
    pub(crate) fn all(&self, name: &str) -> &[String] {
        self.many.get(name).map_or(&[], Vec::as_slice)
    }

    /// As obrigatórias que faltam, todas numa mensagem, como o argparse.
    pub(crate) fn require(&self, names: &[&str]) -> Result<(), Failure> {
        let missing: Vec<String> =
            names.iter().filter(|n| self.value(n).is_none()).map(|n| format!("--{n}")).collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(Failure::Usage(format!("the following arguments are required: {}", missing.join(", "))))
        }
    }

    /// Opção com `choices`.
    pub(crate) fn value_choice(&self, name: &str, choices: &[&str]) -> Result<Option<&str>, Failure> {
        match self.value(name) {
            Some(value) if !choices.contains(&value) => {
                let listed: Vec<String> = choices.iter().map(|c| format!("'{c}'")).collect();
                Err(Failure::Usage(format!(
                    "argument --{name}: invalid choice: '{value}' (choose from {})",
                    listed.join(", ")
                )))
            }
            value => Ok(value),
        }
    }

    pub(crate) fn required(&self, name: &str) -> Result<&str, Failure> {
        self.value(name)
            .ok_or_else(|| Failure::Usage(format!("the following arguments are required: --{name}")))
    }

    /// `type=int` do argparse: o `int(str)` do Python, com algarismos Unicode e `_`.
    pub(crate) fn int(&self, name: &str) -> Result<Option<Integer>, Failure> {
        self.value(name)
            .map(|raw| {
                literal_integer(raw).ok_or_else(|| {
                    Failure::Usage(format!("argument --{name}: invalid int value: '{raw}'"))
                })
            })
            .transpose()
    }

    /// `type=float` do argparse.
    pub(crate) fn float(&self, name: &str) -> Result<Option<f64>, Failure> {
        self.value(name)
            .map(|raw| {
                raw.trim().replace('_', "").parse::<f64>().map_err(|_| {
                    Failure::Usage(format!("argument --{name}: invalid float value: '{raw}'"))
                })
            })
            .transpose()
    }

    pub(crate) fn positionals(&self) -> &[String] {
        &self.positionals
    }

    pub(crate) fn positional(&self, index: usize) -> &str {
        self.positionals.get(index).map_or("", String::as_str)
    }

    /// Posicional com `choices`.
    pub(crate) fn choice(&self, index: usize, name: &str, choices: &[&str]) -> Result<&str, Failure> {
        let value = self.positional(index);
        if choices.contains(&value) {
            Ok(value)
        } else {
            let listed: Vec<String> = choices.iter().map(|c| format!("'{c}'")).collect();
            Err(Failure::Usage(format!(
                "argument {name}: invalid choice: '{value}' (choose from {})",
                listed.join(", ")
            )))
        }
    }
}

/// `None` quando pediram `-h`. `positionals = None` aceita qualquer número deles.
pub(crate) fn parse(
    args: &[String],
    options: &'static [Opt],
    positionals: Option<&'static [&'static str]>,
) -> Result<Option<Parsed>, Failure> {
    let mut parsed = Parsed::default();
    let mut unknown = Vec::new();
    let mut only_positionals = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if only_positionals || !looks_like_option(arg) {
            parsed.positionals.push(arg.clone());
            continue;
        }
        if arg == "--" {
            only_positionals = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Ok(None);
        }
        let (name, inline) = match arg.strip_prefix("--") {
            Some(body) => match body.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (body, None),
            },
            None => {
                unknown.push(arg.clone());
                continue;
            }
        };
        let option = match find(options, name)? {
            Some(option) => option,
            None => {
                unknown.push(arg.clone());
                continue;
            }
        };
        match (option, inline) {
            (Opt::Flag(flag), None) => parsed.flags.push(flag),
            (Opt::Flag(flag), Some(value)) => {
                return Err(Failure::Usage(format!(
                    "argument --{flag}: ignored explicit argument '{value}'"
                )));
            }
            (Opt::Value(key), Some(value)) => {
                parsed.values.insert(key, value.to_owned());
            }
            (Opt::Many(key), Some(value)) => parsed.many.entry(key).or_default().push(value.to_owned()),
            (Opt::Value(key) | Opt::Many(key), None) => {
                let value = args
                    .get(i)
                    .filter(|next| !looks_like_option(next))
                    .ok_or_else(|| Failure::Usage(format!("argument --{key}: expected one argument")))?;
                if matches!(option, Opt::Many(_)) {
                    parsed.many.entry(key).or_default().push(value.clone());
                } else {
                    parsed.values.insert(key, value.clone());
                }
                i += 1;
            }
        }
    }
    if let Some(names) = positionals {
        if parsed.positionals.len() < names.len() {
            let missing = names[parsed.positionals.len()..].join(", ");
            return Err(Failure::Usage(format!("the following arguments are required: {missing}")));
        }
        unknown.extend(parsed.positionals.drain(names.len()..));
    }
    if !unknown.is_empty() {
        return Err(Failure::Usage(format!("unrecognized arguments: {}", unknown.join(" "))));
    }
    exclusive(&parsed)?;
    Ok(Some(parsed))
}

/// `--dir=X` de `--dir` (ou abreviação única dele).
pub(crate) fn long_value<'a>(arg: &'a str, name: &str) -> Option<&'a str> {
    let (given, value) = arg.strip_prefix("--")?.split_once('=')?;
    (!given.is_empty() && name.starts_with(given)).then_some(value)
}

pub(crate) fn long_matches(arg: &str, name: &str) -> bool {
    arg.strip_prefix("--").is_some_and(|given| !given.is_empty() && name.starts_with(given))
}

/// Como o argparse separa opção de valor: `-` sozinho, número negativo e texto com espaço são valores.
pub(crate) fn looks_like_option(arg: &str) -> bool {
    if !arg.starts_with('-') || arg == "-" || negative_number(arg) {
        false
    } else if arg.contains(' ') {
        // `--opcao=valor com espaço` ainda é opção; outro texto com espaço é valor.
        arg.starts_with("--") && arg.split_once('=').is_some_and(|(name, _)| !name.contains(' '))
    } else {
        true
    }
}

/// `^-\d+$|^-\d*\.\d+$` do argparse.
fn negative_number(arg: &str) -> bool {
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    match arg.strip_prefix('-').map(|rest| (rest, rest.split_once('.'))) {
        Some((rest, None)) => !rest.is_empty() && digits(rest),
        Some((_, Some((whole, fraction)))) => digits(whole) && !fraction.is_empty() && digits(fraction),
        None => false,
    }
}

/// Nome exato vence; senão a abreviação precisa ser única, como no `allow_abbrev` do argparse.
fn find(options: &'static [Opt], name: &str) -> Result<Option<Opt>, Failure> {
    if let Some(exact) = options.iter().find(|o| o.name() == name) {
        return Ok(Some(*exact));
    }
    let matches: Vec<Opt> = options
        .iter()
        .filter(|o| !name.is_empty() && o.name().starts_with(name))
        .copied()
        .collect();
    match matches.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(*one)),
        many => {
            let names: Vec<String> = many.iter().map(|o| format!("--{}", o.name())).collect();
            Err(Failure::Usage(format!(
                "ambiguous option: --{name} could match {}",
                names.join(", ")
            )))
        }
    }
}

/// O grupo mutuamente exclusivo da poda.
fn exclusive(parsed: &Parsed) -> Result<(), Failure> {
    if parsed.flag("apply") && parsed.flag("check") {
        return Err(Failure::Usage("argument --check: not allowed with argument --apply".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &[Opt] = &[Opt::Value("owner"), Opt::Value("wait-min")];

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_accept_abbreviation_equals_and_any_position() {
        let parsed = parse(&strings(&["take", "--own=ana", "db", "--wait", "0.5"]), LOCK, Some(&["action", "resource"]))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.positionals(), ["take", "db"]);
        assert_eq!(parsed.value("owner"), Some("ana"));
        assert_eq!(parsed.float("wait-min").unwrap(), Some(0.5));
    }

    #[test]
    fn a_text_with_spaces_or_a_negative_number_is_a_value() {
        let parsed = parse(&strings(&["- item da lista", "--task", "-3"]), &[Opt::Value("task")], Some(&["text"]))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.positional(0), "- item da lista");
        assert_eq!(parsed.int("task").unwrap().unwrap().to_string(), "-3");
    }

    #[test]
    fn usage_errors_name_what_is_wrong() {
        let message = |args: &[&str]| match parse(&strings(args), LOCK, Some(&["action", "resource"])) {
            Err(Failure::Usage(message)) => message,
            other => panic!("esperava erro de uso: {other:?}"),
        };
        assert_eq!(message(&["take"]), "the following arguments are required: resource");
        assert_eq!(message(&["take", "db", "extra", "--nope"]), "unrecognized arguments: --nope extra");
        assert_eq!(message(&["take", "db", "--owner"]), "argument --owner: expected one argument");
    }

    #[test]
    fn help_and_double_dash() {
        assert!(parse(&strings(&["-h"]), LOCK, Some(&[])).unwrap().is_none());
        let parsed = parse(&strings(&["--", "--owner"]), LOCK, Some(&["text"])).unwrap().unwrap();
        assert_eq!(parsed.positional(0), "--owner");
    }

    #[test]
    fn append_options_keep_every_value_and_required_lists_all_missing() {
        let options = &[Opt::Many("untouchable"), Opt::Value("arbiter"), Opt::Value("repo"), Opt::Value("jev")];
        let parsed = parse(&strings(&["--untouchable", "a/*", "--untouchable=b", "--jev", "x"]), options, Some(&[]))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.all("untouchable"), ["a/*", "b"]);
        assert!(matches!(parsed.require(&["arbiter", "repo"]),
            Err(Failure::Usage(m)) if m == "the following arguments are required: --arbiter, --repo"));
        assert!(matches!(parsed.value_choice("jev", &["on", "shadow"]),
            Err(Failure::Usage(m)) if m == "argument --jev: invalid choice: 'x' (choose from 'on', 'shadow')"));
    }

    #[test]
    fn python_int_accepts_unicode_digits_and_underscores() {
        let parsed = parse(&strings(&["--task", "1_0"]), &[Opt::Value("task")], Some(&[])).unwrap().unwrap();
        assert_eq!(parsed.int("task").unwrap().unwrap().to_string(), "10");
        let parsed = parse(&strings(&["--task", "x"]), &[Opt::Value("task")], Some(&[])).unwrap().unwrap();
        assert!(matches!(parsed.int("task"), Err(Failure::Usage(m)) if m == "argument --task: invalid int value: 'x'"));
    }
}
