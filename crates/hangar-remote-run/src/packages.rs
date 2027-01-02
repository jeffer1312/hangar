//! O que falta na máquina para o comando rodar, e a instalação: só na que a pessoa marcou como "só para executar", e
//! pacote do sistema só depois de ela liberar uma vez com `allow`.
use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;

const WRAPPER: &str = "/usr/local/sbin/hangar-install-package";
const SUDOERS: &str = "/etc/sudoers.d/hangar-install-package";
/// Em segundos, para o `timeout`.
const DOWNLOAD_LIMIT: &str = "300";
const SEARCH_LIMIT: &str = "120";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind { PkgConfig, Library, SharedObject, Header, Program, Target, Component }

impl Kind {
    fn from_rustup(self) -> bool { matches!(self, Self::Target | Self::Component) }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Want { pub kind: Kind, pub name: String }

static KNOWN: LazyLock<Vec<(Kind, Regex)>> = LazyLock::new(|| {
    [
        (Kind::PkgConfig, r"The system library `([^`]+)` required by crate"),
        (Kind::PkgConfig, r"[Nn]o package '([^']+)' found"),
        (Kind::PkgConfig, r"Package '?([\w.+-]+)'?,? (?:required by .* )?(?:was )?not found"),
        (Kind::Library, r"(?:unable to find library|cannot find) -l([\w.+-]+)"),
        (Kind::Header, r"fatal error: '?([\w./+-]+\.h)'?(?: file not found|: No such file)"),
        (Kind::SharedObject, r"(?:^|[\s:])(lib[\w.+-]+\.so[\d.]*): cannot open shared object file"),
        (Kind::Program, r#"failed to find tool "([\w.+-]+)""#),
        (Kind::Program, r"is `([\w.+-]+)` not installed"),
        (Kind::Program, r"Could not find `(protoc)`"),
        (Kind::Target, r"the `([\w.-]+)` target may not be installed"),
        (Kind::Component, r"'cargo-(clippy)' is not installed for the toolchain"),
    ].into_iter().filter_map(|(kind, text)| Some((kind, Regex::new(text).ok()?))).collect()
});

/// O que a linha acusa faltar. O nome vira padrão de busca e argumento: só letras, números e pontuação de pacote.
pub fn wanted(line: &str, out: &mut BTreeSet<Want>) {
    for (kind, regex) in KNOWN.iter() {
        let Some(name) = regex.captures(line).and_then(|found| found.get(1)).map(|name| name.as_str()) else { continue };
        let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '/'));
        if plain && name.len() <= 80 && !name.starts_with(['-', '/', '.']) && !name.contains("..") {
            out.insert(Want { kind: *kind, name: name.to_owned() });
        }
    }
    if line.contains("Unable to find libclang") { out.insert(Want { kind: Kind::Library, name: "clang".into() }); }
}

/// Instala cada item e devolve o que entrou, até `keep_going` dizer que ninguém espera mais. Instalação do sistema que
/// começou vai até o fim: cortada, deixaria os pacotes pela metade. Sem `toolchain`, decide a pasta `cwd`.
pub fn install(items: &BTreeSet<Want>, toolchain: Option<&str>, cwd: &Path, path: &std::ffi::OsStr, keep_going: impl Fn() -> bool) -> Vec<String> {
    let manager = Manager::here();
    let mut done = Vec::new();
    let mut refreshed = false;
    for want in items {
        if !keep_going() { break; }
        let installed = if want.kind.from_rustup() {
            let what = if want.kind == Kind::Target { "target" } else { "component" };
            succeeds(Command::new("timeout").args([DOWNLOAD_LIMIT, "rustup", what, "add", &want.name])
                .args(toolchain.into_iter().flat_map(|name| ["--toolchain", name])).env("PATH", path).current_dir(cwd)).then(|| want.name.clone())
        } else {
            manager.and_then(|manager| {
                let attempt = || manager.find(want).filter(|package| privileged(&["install", package]));
                attempt().or_else(|| {
                    if refreshed { return None; }
                    refreshed = true;
                    manager.prepare();
                    attempt()
                })
            })
        };
        done.extend(installed);
    }
    done
}

/// Apaga os pacotes baixados que o sistema guarda.
pub fn clean() -> bool { privileged(&["clean"]) }

fn succeeds(command: &mut Command) -> bool {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}

fn privileged(args: &[&str]) -> bool { succeeds(Command::new("sudo").args(["-n", WRAPPER]).args(args)) }

/// A pessoa já liberou a instalação nesta máquina.
pub fn ready() -> bool { Path::new(WRAPPER).exists() && succeeds(Command::new("sudo").args(["-n", "-l", WRAPPER])) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Manager { Apt, Pacman }

impl Manager {
    fn here() -> Option<Self> {
        if Path::new("/usr/bin/apt-get").exists() { return Some(Self::Apt); }
        Path::new("/usr/bin/pacman").exists().then_some(Self::Pacman)
    }

    /// O índice de arquivos dos pacotes, que diz quem traz cada arquivo.
    fn prepare(self) {
        if self == Self::Apt && !Path::new("/usr/bin/apt-file").exists() { privileged(&["install", "apt-file"]); }
        privileged(&["refresh"]);
    }

    fn find(self, want: &Want) -> Option<String> {
        let pattern = file_pattern(want);
        let out = match self {
            Self::Apt => Command::new("timeout").args([SEARCH_LIMIT, "apt-file", "-x", "search", &pattern]).env("LC_ALL", "C").output(),
            Self::Pacman => Command::new("timeout").args([SEARCH_LIMIT, "pacman", "-Fxq", "--", pattern.trim_start_matches("^/").trim_start_matches('^')]).env("LC_ALL", "C").output(),
        }.ok()?;
        // Cortada pelo prazo, a lista pela metade esconderia que o arquivo está em pacotes demais.
        if !out.status.success() { return None; }
        pick(self, want.kind, &String::from_utf8_lossy(&out.stdout))
    }
}

/// O caminho, como expressão regular, do arquivo que o pacote traz.
fn file_pattern(want: &Want) -> String {
    let name = regex::escape(&want.name);
    let lib = "^/usr/(lib|lib64|lib/[a-z0-9_]+-linux-gnu)";
    match want.kind {
        Kind::PkgConfig => format!("^/usr/(lib|lib/[a-z0-9_]+-linux-gnu|share)/pkgconfig/{name}\\.pc$"),
        Kind::Library => format!("{lib}/lib{name}\\.so$"),
        Kind::SharedObject => format!("{lib}/{name}$"),
        Kind::Header => format!("^/usr/include/([^/]+/)?{name}$"),
        Kind::Program | Kind::Target | Kind::Component => format!("^/usr/s?bin/{name}$"),
    }
}

/// O pacote certo na resposta da busca. Arquivo comum demais (`config.h`) não diz de qual pacote é.
fn pick(manager: Manager, kind: Kind, found: &str) -> Option<String> {
    let names: BTreeSet<&str> = found.lines().filter_map(|line| match manager {
        Manager::Apt => line.split_once(": ").map(|(name, _)| name),
        Manager::Pacman => line.split_whitespace().next().map(|name| name.rsplit('/').next().unwrap_or(name)),
    }).filter(|name| manager == Manager::Pacman || match kind {
        Kind::SharedObject | Kind::Program => ![ "-dev", "-dbg", "-dbgsym" ].iter().any(|end| name.ends_with(end)),
        _ => name.ends_with("-dev"),
    }).collect();
    if names.len() > 4 { return None; }
    names.into_iter().min_by_key(|name| name.len()).map(str::to_owned)
}

/// `sudo hangar-server remote-run-allow-packages`: deixa o usuário do `sudo` instalar pacote, e só isso, sem senha.
pub fn allow(user: &str) -> io::Result<()> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    if user.is_empty() || user == "root" || user.starts_with('-') || !user.chars().all(plain) {
        return Err(io::Error::other("rode com sudo, pelo seu usuário"));
    }
    install_file(Path::new(WRAPPER), include_bytes!("install-package.sh"), 0o755)?;
    // Arquivo inválido em sudoers.d derruba o sudo inteiro: confere antes de publicar.
    let draft = Path::new("/etc/.hangar-sudoers");
    install_file(draft, format!("{user} ALL=(root) NOPASSWD: {WRAPPER}\n").as_bytes(), 0o440)?;
    if !succeeds(Command::new("visudo").args(["-cqf"]).arg(draft)) {
        let _ = std::fs::remove_file(draft);
        return Err(io::Error::other("o visudo recusou a regra"));
    }
    std::fs::rename(draft, SUDOERS)
}

fn install_file(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    hangar_core::fs::atomic_write(path, bytes)?;
    hangar_core::fs::chmod(path, mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(line: &str) -> Vec<(Kind, String)> {
        let mut out = BTreeSet::new();
        wanted(line, &mut out);
        out.into_iter().map(|want| (want.kind, want.name)).collect()
    }

    #[test]
    fn messages_say_what_is_missing() {
        for (line, kind, name) in [
            ("  The system library `libyuv` required by crate `scrap` was not found.", Kind::PkgConfig, "libyuv"),
            ("No package 'gtk4' found", Kind::PkgConfig, "gtk4"),
            ("Package libpipewire-0.3 was not found in the pkg-config search path.", Kind::PkgConfig, "libpipewire-0.3"),
            ("/usr/bin/ld: cannot find -lodbc: No such file or directory", Kind::Library, "odbc"),
            ("a.h:1:10: fatal error: 'pipewire/pipewire.h' file not found", Kind::Header, "pipewire/pipewire.h"),
            ("x: libodbc.so.2: cannot open shared object file: No such file", Kind::SharedObject, "libodbc.so.2"),
            ("error occurred in cc-rs: failed to find tool \"nasm\": No such file", Kind::Program, "nasm"),
            ("  = note: the `wasm32-unknown-unknown` target may not be installed", Kind::Target, "wasm32-unknown-unknown"),
            ("error: 'cargo-clippy' is not installed for the toolchain 'stable'.", Kind::Component, "clippy"),
            ("Unable to find libclang: \"couldn't find any valid shared libraries\"", Kind::Library, "clang"),
        ] {
            assert_eq!(of(line), [(kind, name.to_owned())], "{line}");
        }
    }

    #[test]
    fn code_errors_and_hostile_names_install_nothing() {
        for line in ["error[E0432]: unresolved import `gtk4`", "No package '$(rm -rf x)' found", "No package '--root=/x' found",
            "fatal error: ../../x.h: No such file or directory"] {
            assert!(of(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn the_package_is_the_shortest_that_brings_the_file_and_a_common_file_brings_none() {
        let apt = "libgtk-4-dev: /usr/lib/x86_64-linux-gnu/pkgconfig/gtk4.pc\nlibgtk-4-1: /usr/x\nlibgtk-4-dev-extra-dev: /usr/y\n";
        assert_eq!(pick(Manager::Apt, Kind::PkgConfig, apt).as_deref(), Some("libgtk-4-dev"));
        assert_eq!(pick(Manager::Apt, Kind::Program, "nasm: /usr/bin/nasm\nnasm-dbg: /usr/bin/nasm\n").as_deref(), Some("nasm"));
        assert_eq!(pick(Manager::Pacman, Kind::PkgConfig, "extra/gtk4\n").as_deref(), Some("gtk4"));
        let many: String = (0..5).map(|n| format!("lib{n}-dev: /usr/include/config.h\n")).collect();
        assert_eq!(pick(Manager::Apt, Kind::Header, &many), None);
    }
}
