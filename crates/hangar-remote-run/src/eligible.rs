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
}

impl std::fmt::Display for Stay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Program => f.write_str("só o cargo roda em outra máquina"),
            Self::Subcommand(name) => write!(f, "`cargo {name}` depende desta máquina"),
            Self::Flag(flag) => write!(f, "`{flag}` depende desta máquina"),
            Self::OutsidePath(path) => write!(f, "{path} fica fora do projeto"),
        }
    }
}

const PINNED: &str = "scripts/cargo-pinned";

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
        "check" | "c" | "clippy" | "test" | "t" => {}
        "nextest" if rest.get(1).is_some_and(|arg| arg == "run" || arg == "r") => {}
        other => return Err(Stay::Subcommand(other.to_owned())),
    }
    for arg in rest.iter().take_while(|arg| *arg != "--") {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if LOCAL_FLAGS.contains(&name) { return Err(Stay::Flag(name.to_owned())); }
    }
    Ok(tool)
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
