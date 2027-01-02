//! O que aconteceu com cada comando, na origem: é daqui que sai quem termina antes. Sem os argumentos em texto.
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::eligible::{self, Tool};
use crate::protocol::{FailReason, RunRequest};

/// Acima disto o arquivo perde a metade mais velha.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
// Linha de uma versão anterior não tem os campos novos.
#[serde(default)]
pub struct Entry {
    /// Segundos desde 1970.
    pub at: f64,
    /// Vazio: o comando ficou em casa.
    pub machine: String,
    /// Resumo do projeto e do comando: o mesmo comando dá o mesmo valor.
    pub command: String,
    /// Houve filtro de teste: a rodada não diz o tempo da suíte. O filtro em si não se guarda.
    pub filtered: bool,
    /// A espera por uma cópia, pela memória ou pela vez, fora dos dois tempos seguintes. `None`: não deu para separar.
    pub waited_secs: Option<f64>,
    /// Do pedido até o pacote chegar.
    pub sent_secs: f64,
    /// Do pacote ao resultado; em casa, o comando inteiro.
    pub ran_secs: f64,
    /// O comando nunca tinha compilado inteiro na cópia de lá.
    pub cold: bool,
    /// Nenhum comando tinha.
    pub empty: bool,
    pub there: Option<i32>,
    /// Quando o comando ficou em casa ou se repetiu aqui.
    pub here: Option<i32>,
    pub reason: Option<FailReason>,
    /// O que a máquina instalou para o comando rodar.
    pub installed: Vec<String>,
    /// O código mudou na origem enquanto rodava.
    pub changed: bool,
}

/// O mesmo valor para os comandos que pedem a mesma memória: projeto, pasta, subcomando, pacotes, perfil,
/// features e alvos. O filtro de teste e o que vem depois do `--` não contam.
pub fn command_key(request: &RunRequest, tool: Tool) -> String {
    let skip = 1 + usize::from(eligible::toolchain_arg(&request.argv).is_some());
    let mut args = request.argv.iter().skip(skip).map(String::as_str).take_while(|arg| *arg != "--");
    let command = match args.next().unwrap_or_default() { "c" => "check", "t" => "test", other => other };
    let mut parts = BTreeSet::new();
    while let Some(arg) = args.next() {
        let (name, value) = arg.split_once('=').map_or((arg, None), |(name, value)| (name, Some(value)));
        let part = match name {
            "-p" | "--package" => "-p",
            "-F" | "--features" => "--features",
            "--exclude" | "--manifest-path" | "--test" | "--bin" | "--example" | "--bench" | "--target" => name,
            "--profile" | "--cargo-profile" => "--profile",
            "-r" | "--release" => { parts.insert(("--profile", "release")); continue; }
            "--workspace" | "--all" => { parts.insert(("--workspace", "")); continue; }
            // Mudam o que se compila do pacote.
            "--lib" | "--doc" | "--bins" | "--examples" | "--benches" | "--tests" | "--all-targets" | "--all-features" | "--no-default-features" => { parts.insert((name, "")); continue; }
            _ => {
                if let Some(package) = arg.strip_prefix("-p") { parts.insert(("-p", package)); }
                if let Some(features) = arg.strip_prefix("-F") { parts.insert(("--features", features)); }
                continue;
            }
        };
        parts.insert((part, value.or_else(|| args.next()).unwrap_or_default()));
    }
    let folder = tool.folder(Path::new(""), Path::new(&request.cwd_rel));
    let text = serde_json::to_string(&(crate::copies::name_of(&request.project_id()), folder, command, parts)).unwrap_or_default();
    hangar_core::ids::sha256_hex(text.as_bytes())[..16].to_owned()
}

/// O comando escolhe quais testes rodar, ou só os lista.
pub fn filtered(argv: &[String]) -> bool {
    /// As opções comuns cujo valor vem no argumento seguinte, e não é filtro.
    const WITH_VALUE: [&str; 21] = ["-p", "--package", "--exclude", "-F", "--features", "--bin", "--example", "--test", "--bench", "--target", "--manifest-path",
        "--profile", "--cargo-profile", "-j", "--jobs", "--build-jobs", "--color", "-Z", "--test-threads", "--format", "--retries"];
    const FILTERS: [&str; 9] = ["--list", "-E", "--filterset", "--filter-expr", "--partition", "--skip", "--ignored", "--include-ignored", "--run-ignored"];
    let mut args = argv.iter().skip(1 + usize::from(eligible::toolchain_arg(argv).is_some())).map(String::as_str);
    match args.next() {
        Some("t" | "test") => {}
        Some("nextest") => { args.next(); }
        _ => return false,
    }
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') || FILTERS.contains(&arg.split('=').next().unwrap_or_default()) { return true; }
        if WITH_VALUE.contains(&arg) { args.next(); }
    }
    false
}

/// As linhas que se leem; sem arquivo, nenhuma.
pub fn read(home: &Path) -> io::Result<Vec<Entry>> { read_where(home, |_| true) }

/// Só as do comando com esta chave: interpretar o arquivo todo atrasaria um comando curto.
pub fn read_of(home: &Path, command: &str) -> io::Result<Vec<Entry>> { read_where(home, |line| line.contains(command)) }

fn read_where(home: &Path, wanted: impl Fn(&str) -> bool) -> io::Result<Vec<Entry>> {
    match std::fs::read_to_string(path(home)) {
        Ok(text) => Ok(text.lines().filter(|line| wanted(line)).filter_map(|line| serde_json::from_str(line).ok()).collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn path(home: &Path) -> std::path::PathBuf { crate::base_dir(home).join("history.jsonl") }

pub fn append(home: &Path, entry: &Entry) -> io::Result<()> {
    let path = path(home);
    let _lock = hangar_core::fs::lock_file_with_parent(&path.with_extension("lock"))?;
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        let text = std::fs::read_to_string(&path)?;
        let lines: Vec<&str> = text.lines().collect();
        let kept: String = lines[lines.len() / 2..].iter().map(|line| format!("{line}\n")).collect();
        hangar_core::fs::atomic_write(&path, kept.as_bytes())?;
    }
    let mut line = serde_json::to_vec(entry).map_err(io::Error::other)?;
    line.push(b'\n');
    std::fs::File::options().create(true).append(true).open(&path)?.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(argv: &str, cwd_rel: &str) -> String {
        let request = RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: argv.split(' ').map(str::to_owned).collect(), cwd_rel: cwd_rel.into(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
        };
        command_key(&request, if argv.starts_with("cargo") { Tool::Cargo } else { Tool::Pinned })
    }

    #[test]
    fn what_is_written_has_no_argument_and_is_read_back() {
        let home = tempfile::tempdir().unwrap();
        assert!(read(home.path()).unwrap().is_empty());
        let entry = Entry { machine: "b".into(), command: key("cargo test segredo", ""), filtered: true, there: Some(0), waited_secs: Some(1.0), ..Entry::default() };
        for _ in 0..2 { append(home.path(), &entry).unwrap(); }
        assert!(!std::fs::read_to_string(path(home.path())).unwrap().contains("segredo"));
        append(home.path(), &Entry { command: key("cargo check", ""), ..Entry::default() }).unwrap();
        assert_eq!(read(home.path()).unwrap().len(), 3);
        assert_eq!(read_of(home.path(), &entry.command).unwrap(), [entry.clone(), entry]);
    }

    #[test]
    fn a_line_of_the_previous_version_is_still_read_and_a_broken_one_is_skipped() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(crate::base_dir(home.path())).unwrap();
        let old = r#"{"at":1700000000.5,"machine":"b","command":"0011","sent_secs":3.0,"ran_secs":9.0,"there":101,"here":0,"reason":null,"installed":[],"changed":false}"#;
        std::fs::write(path(home.path()), format!("{old}\n{{\"at\":\n")).unwrap();
        let wanted = Entry { at: 1_700_000_000.5, machine: "b".into(), command: "0011".into(), sent_secs: 3.0, ran_secs: 9.0, there: Some(101), here: Some(0), ..Entry::default() };
        assert_eq!(read(home.path()).unwrap(), [wanted]);
    }

    #[test]
    fn a_test_filter_is_told_from_the_value_of_an_option() {
        let of = |text: &str| filtered(&text.split(' ').map(str::to_owned).collect::<Vec<_>>());
        for whole in ["cargo test -p a --test it -j 4", "cargo t -- --nocapture --test-threads 1", "cargo nextest run -p a --no-fail-fast", "cargo check -p a", "cargo clippy -- -D warnings"] {
            assert!(!of(whole), "{whole}");
        }
        for some in ["cargo test um::teste", "cargo +stable test -p a -- --exact x", "cargo test -- --skip x", "cargo test -- --ignored", "cargo test -- --list", "cargo nextest run -E test(x)", "cargo nextest run x"] {
            assert!(of(some), "{some}");
        }
    }

    #[test]
    fn the_same_work_has_the_same_key_whatever_the_test_filter() {
        let base = key("cargo test -p a", "crates");
        for same in ["cargo +stable test -p a um::teste", "cargo t --package=a -- --exact x -p z", "cargo test -pa --no-fail-fast"] {
            assert_eq!(key(same, "crates"), base, "{same}");
        }
        for other in ["cargo check -p a", "cargo test -p b", "cargo test -p a -p b", "cargo test", "cargo test -p a --release", "cargo test -p a --manifest-path x/Cargo.toml",
            "cargo test -p a --lib", "cargo test -p a --test it", "cargo test -p a --features x", "cargo test -p a --all-features",
            "cargo test -p a --doc", "cargo test -p a --bins", "cargo test -p a --bin x", "cargo test -p a --example x", "cargo test -p a --bench x", "cargo test -p a --target x"] {
            assert_ne!(key(other, "crates"), base, "{other}");
        }
        assert_ne!(key("cargo test", "a"), key("cargo test", "b"));
        assert_ne!(key("cargo test --test um", ""), key("cargo test --test dois", ""));
        for same in ["cargo test -F x", "cargo test -Fx", "cargo test --features=x"] { assert_eq!(key(same, ""), key("cargo test --features x", ""), "{same}"); }
        assert_eq!(key("cargo check -r --all", ""), key("cargo c --profile release --workspace", ""));
        assert_eq!(key("scripts/cargo-pinned check -p a", ""), key("../scripts/cargo-pinned check -p a", "crates"));
    }
}
