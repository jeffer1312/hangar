//! Quais comandos podem rodar em outra máquina. Na dúvida, fica na origem.
use std::path::Path;

use serde_json::Value;

/// Como o comando chama o cargo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Cargo,
    /// O `scripts/cargo-pinned` do próprio repositório, que pega sozinho a vez de compilar.
    Pinned,
}

impl Tool {
    /// De onde o cargo roda: o `cargo-pinned` entra em `crates/` antes de chamá-lo.
    pub fn folder(self, root: &Path, cwd: &Path) -> std::path::PathBuf {
        if self == Self::Pinned { root.join("crates") } else { cwd.to_owned() }
    }
}

/// O `+toolchain` do comando.
pub fn toolchain_arg(argv: &[String]) -> Option<&String> { argv.get(1).filter(|arg| arg.starts_with('+')) }

/// Por que o comando fica na origem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stay {
    Program,
    Subcommand(String),
    Flag(String),
    OutsidePath(String),
    OutsideConfig(String),
}

impl std::fmt::Display for Stay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Program => f.write_str("só o cargo roda em outra máquina"),
            Self::Subcommand(name) => write!(f, "`cargo {name}` depende desta máquina"),
            Self::Flag(flag) => write!(f, "`{flag}` depende desta máquina"),
            Self::OutsideConfig(path) => write!(f, "{path} muda o resultado e não vai para outra máquina"),
            Self::OutsidePath(path) => write!(f, "{path} fica fora do projeto"),
        }
    }
}

const PINNED: &str = "scripts/cargo-pinned";
const SUBCOMMANDS: [&str; 6] = ["check", "c", "clippy", "test", "t", "nextest"];

/// Opções que imprimem, corrigem ou deixam arquivo que só serve aqui.
const LOCAL_FLAGS: [&str; 13] = ["-h", "--help", "-V", "--version", "--fix", "--no-run", "--target-dir", "--artifact-dir", "--out-dir",
    "--timings", "--config", "--message-format", "--compile-time-deps"];

/// Conferido na origem e de novo na executora.
pub fn portable(argv: &[String]) -> Result<Tool, Stay> {
    let (program, rest) = argv.split_first().ok_or(Stay::Program)?;
    let tool = match program.as_str() {
        "cargo" => Tool::Cargo,
        path if crate::paths::inside(path.trim_start_matches("../")) && (path == PINNED || path.ends_with("/scripts/cargo-pinned")) => Tool::Pinned,
        _ => return Err(Stay::Program),
    };
    let rest = if rest.first().is_some_and(|arg| arg.starts_with('+')) { &rest[1..] } else { rest };
    let sub = rest.first().map(String::as_str).unwrap_or_default();
    match sub {
        "nextest" if !rest.get(1).is_some_and(|arg| arg == "run" || arg == "r") => return Err(Stay::Subcommand(sub.to_owned())),
        known if SUBCOMMANDS.contains(&known) => {}
        other => return Err(Stay::Subcommand(other.to_owned())),
    }
    for arg in rest.iter().take_while(|arg| *arg != "--") {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if LOCAL_FLAGS.contains(&name) { return Err(Stay::Flag(name.to_owned())); }
    }
    Ok(tool)
}

/// O comando como a tela o mostra: `cargo test`, sem opções nem nomes de teste.
pub fn label(argv: &[String]) -> String {
    let sub = match argv.get(1 + usize::from(toolchain_arg(argv).is_some())).map(String::as_str).unwrap_or_default() {
        "c" => "check",
        "t" => "test",
        other => other,
    };
    format!("cargo {sub}")
}

/// A versão e a arquitetura do cargo que o comando usaria: o `rust-toolchain.toml` da pasta e o `+toolchain` decidem.
pub fn cargo_version(argv: &[String], folder: &Path, path: &std::ffi::OsStr) -> std::io::Result<String> {
    let out = std::process::Command::new("cargo").args(toolchain_arg(argv)).arg("-vV")
        .current_dir(folder).env("PATH", path).stdin(std::process::Stdio::null()).output()?;
    if !out.status.success() { return Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned())); }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let host = text.lines().find_map(|line| line.strip_prefix("host: ")).unwrap_or_default();
    Ok(format!("{} {host}", text.lines().next().unwrap_or_default()))
}

/// O PATH com o cargo do rustup na frente: um serviço não herda o do terminal.
pub fn cargo_path(home: &Path) -> std::ffi::OsString {
    let own = home.join(".cargo/bin");
    let current = std::env::var_os("PATH").unwrap_or_default();
    let all = std::iter::once(own.clone()).chain(std::env::split_paths(&current).filter(|folder| *folder != own));
    std::env::join_paths(all).unwrap_or(current)
}

/// Caminho absoluto de fora do checkout num argumento.
pub fn outside_path(argv: &[String], root: &Path) -> Option<Stay> {
    argv.iter().map(|arg| arg.split_once('=').map_or(arg.as_str(), |(_, value)| value))
        .find(|value| value.starts_with('/') && !Path::new(value).starts_with(root)).map(|value| Stay::OutsidePath(value.to_owned()))
}

/// Pacote local de fora do checkout no `cargo metadata`: lá ele não existe.
pub fn outside_package(metadata: &Value, root: &Path) -> Option<Stay> {
    metadata["packages"].as_array()?.iter().filter(|package| package["source"].is_null())
        .filter_map(|package| package["manifest_path"].as_str())
        .find(|manifest| !Path::new(manifest).starts_with(root)).map(|manifest| Stay::OutsidePath(manifest.to_owned()))
}

/// A pasta do cargo desta máquina.
pub fn cargo_home(home: &Path) -> std::path::PathBuf { std::env::var_os("CARGO_HOME").filter(|dir| !dir.is_empty()).map_or_else(|| home.join(".cargo"), Into::into) }

/// Configuração do cargo que muda o resultado e não vai com o código: a de fora do checkout e a de dentro, da raiz até
/// `folder`, que o git ignora.
pub fn outside_config(cargo_home: &Path, root: &Path, folder: &Path, ignored: impl Fn(&Path) -> bool) -> Option<Stay> {
    let files = |folder: std::path::PathBuf| [folder.join("config.toml"), folder.join("config")];
    let above = root.ancestors().skip(1).map(|folder| folder.join(".cargo"));
    let inside = folder.ancestors().take_while(|folder| folder.starts_with(root)).map(|folder| folder.join(".cargo"))
        .flat_map(files).filter(|path| path.exists() && ignored(path));
    std::iter::once(cargo_home.to_owned()).chain(above).flat_map(files).chain(inside).find(|path| {
        match std::fs::read_to_string(path) {
            Ok(text) => text.parse::<toml::Table>().map_or(true, |config| changes_result(&config)),
            Err(error) => !matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory),
        }
    }).map(|path| Stay::OutsideConfig(path.to_string_lossy().into_owned()))
}

/// Só o que fala de rede, de tela, de pastas ou de qual programa liga o executável não muda.
fn changes_result(config: &toml::Table) -> bool {
    const HARMLESS: [&str; 9] = ["cache", "cargo-new", "credential-alias", "future-incompat-report", "http", "install", "net", "registry", "term"];
    const HARMLESS_BUILD: [&str; 6] = ["build-dir", "incremental", "jobs", "rustc-wrapper", "rustc-workspace-wrapper", "target-dir"];
    let only_linker = |flags: &toml::Value| {
        let flags: Vec<&str> = match flags {
            toml::Value::String(text) => text.split_whitespace().collect(),
            toml::Value::Array(list) => list.iter().filter_map(toml::Value::as_str).collect(),
            _ => return false,
        };
        flags.iter().map(|flag| flag.trim_start_matches("-C"))
            .all(|flag| flag.is_empty() || ["link-arg=-fuse-ld=", "linker=", "linker-flavor="].iter().any(|known| flag.starts_with(known)))
    };
    let links = |table: &toml::Value, harmless: &[&str]| table.as_table().is_some_and(|table| {
        table.iter().all(|(key, value)| harmless.contains(&key.as_str()) || (key == "rustflags" && only_linker(value)))
    });
    !config.iter().all(|(key, value)| match key.as_str() {
        "build" => links(value, &HARMLESS_BUILD),
        // Atalho que troca um dos subcomandos que saem daqui.
        "alias" => value.as_table().is_some_and(|names| !SUBCOMMANDS.iter().any(|name| names.contains_key(*name))),
        "target" => value.as_table().is_some_and(|targets| targets.values().all(|target| links(target, &["linker"]))),
        key => HARMLESS.contains(&key),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Result<Tool, Stay> { portable(&text.split(' ').map(str::to_owned).collect::<Vec<_>>()) }

    #[test]
    fn checks_and_tests_leave_and_the_rest_stays() {
        for text in ["cargo test -p a -- --help", "cargo +nightly clippy", "cargo nextest run", "cargo check --all-features"] {
            assert_eq!(of(text), Ok(Tool::Cargo), "{text}");
        }
        for text in ["scripts/cargo-pinned test -p a", "../scripts/cargo-pinned check", "./scripts/cargo-pinned check"] {
            assert_eq!(of(text), Ok(Tool::Pinned), "{text}");
        }
        for text in ["cargo build", "cargo fmt", "cargo run", "cargo install x", "cargo", "cargo nextest list", "cargo clippy --fix",
            "cargo test --no-run", "cargo check --config=/x", "bash -c x", "/tmp/scripts/cargo-pinned test", "a/../../scripts/cargo-pinned test"] {
            assert!(of(text).is_err(), "{text}");
        }
    }

    #[test]
    fn cargo_settings_outside_the_project_keep_it_here_only_when_they_change_the_result() {
        let home = tempfile::tempdir().unwrap();
        let (cargo, root) = (home.path().join(".cargo"), home.path().join("work/app"));
        std::fs::create_dir_all(&cargo).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let found = || outside_config(&cargo, &root, &root.join("crates"), |path| path.ends_with("crates/.cargo/config.toml")).is_some();
        assert!(!found());
        for (text, stays) in [
            ("[net]\ngit-fetch-with-cli = true\n[build]\njobs = 4\n", false),
            ("[target.x86_64-unknown-linux-gnu]\nlinker = \"clang\"\nrustflags = [\"-C\", \"link-arg=-fuse-ld=mold\"]\n", false),
            ("[build]\nrustflags = [\"-D\", \"warnings\"]\n", true),
            ("[build]\nrustflags = [\"-C\", \"link-arg=-Wl,--require-defined=x\"]\n", true),
            ("[alias]\nb = \"build\"\n", false),
            ("[alias]\nt = \"test --all-features\"\n", true),
            ("[env]\nRUN_DB_TESTS = \"1\"\n", true),
            ("isto não é toml", true),
        ] {
            std::fs::write(cargo.join("config.toml"), text).unwrap();
            assert_eq!(found(), stays, "{text}");
        }
        std::fs::remove_file(cargo.join("config.toml")).unwrap();
        // A da raiz vai com o código; a de `crates`, ignorada pelo git, não.
        for (folder, stays) in [("work/app", false), ("work/app/crates", true), ("work", true)] {
            let folder = home.path().join(folder).join(".cargo");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("config.toml"), "[build]\ntarget = \"wasm32-wasip1\"\n").unwrap();
            assert_eq!(found(), stays, "{folder:?}");
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn whatever_points_outside_the_project_stays() {
        let root = Path::new("/h/app");
        let argv = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert!(outside_path(&argv("cargo test --manifest-path /h/app/x/Cargo.toml"), root).is_none());
        assert!(outside_path(&argv("cargo test --manifest-path=/h/app-2/Cargo.toml"), root).is_some());
        let meta = |path: &str| serde_json::json!({"packages": [
            {"source": "registry", "manifest_path": "/h/.cargo/x/Cargo.toml"}, {"source": null, "manifest_path": path}]});
        assert!(outside_package(&meta("/h/app/a/Cargo.toml"), root).is_none());
        assert!(outside_package(&meta("/h/lib/Cargo.toml"), root).is_some());
    }
}
