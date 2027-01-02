//! Quais comandos podem rodar em outra máquina. Na dúvida, fica na origem.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hangar_machine_move::git;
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
pub fn toolchain_arg(argv: &[String]) -> Option<&str> { argv.get(1).map(String::as_str).filter(|arg| arg.starts_with('+')) }

/// O canal que o projeto pede no arquivo do rustup, da pasta do comando até a raiz. Na mesma pasta vale o de nome antigo.
pub fn project_channel(root: &Path, folder: &Path) -> Option<String> {
    let (name, text) = folder.ancestors().take_while(|folder| folder.starts_with(root)).flat_map(|folder| ["rust-toolchain", "rust-toolchain.toml"].map(|name| (name, folder.join(name))))
        .find_map(|(name, path)| Some((name, std::fs::read_to_string(path).ok()?)))?;
    match text.parse::<toml::Table>() {
        Ok(file) => Some(file.get("toolchain")?.get("channel")?.as_str()?.to_owned()),
        // O antigo pode ter só o nome.
        Err(_) => Some(text.trim().to_owned()).filter(|channel| name == "rust-toolchain" && !channel.is_empty() && !channel.contains('\n')),
    }
}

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
/// `install`: o rustup pode baixar a que falta.
pub fn cargo_version(toolchain: Option<&str>, folder: &Path, path: &std::ffi::OsStr, install: bool) -> std::io::Result<String> {
    let mut command = std::process::Command::new("cargo");
    if !install { command.env("RUSTUP_AUTO_INSTALL", "0"); }
    let out = command.args(toolchain).arg("-vV").current_dir(folder).env("PATH", path).stdin(std::process::Stdio::null()).output()?;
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
    local_packages(metadata).filter_map(|package| package["manifest_path"].as_str())
        .find(|manifest| !Path::new(manifest).starts_with(root)).map(|manifest| Stay::OutsidePath(manifest.to_owned()))
}

/// O `cargo metadata` do mesmo projeto que o comando compila, com o cargo rodando em `folder`.
pub fn metadata_command(argv: &[String], folder: &Path) -> std::process::Command {
    let own = || argv.iter().take_while(|arg| *arg != "--");
    let manifest = own().skip_while(|arg| *arg != "--manifest-path").nth(1).map(String::as_str)
        .or_else(|| own().find_map(|arg| arg.strip_prefix("--manifest-path=")));
    let mut command = std::process::Command::new("cargo");
    command.args(toolchain_arg(argv)).args(["metadata", "--format-version", "1"])
        // Sem elas, o metadata atualizaria o Cargo.lock que o comando exige intacto.
        .args(own().filter(|arg| matches!(arg.as_str(), "--locked" | "--frozen" | "--offline"))).current_dir(folder).stdin(std::process::Stdio::null());
    if let Some(manifest) = manifest { command.args(["--manifest-path", manifest]); }
    command
}

/// O que o `metadata_command` responde.
pub fn read_metadata(mut command: std::process::Command) -> std::io::Result<Value> {
    let out = command.output().map_err(|error| std::io::Error::other(format!("cargo metadata: {error}")))?;
    if !out.status.success() { return Err(std::io::Error::other("o cargo metadata falhou")); }
    serde_json::from_slice(&out.stdout).map_err(|error| std::io::Error::other(format!("cargo metadata: {error}")))
}

/// As pastas em que o cargo compila.
pub fn build_folders(metadata: &Value) -> Vec<PathBuf> {
    ["target_directory", "build_directory"].iter().filter_map(|name| metadata[*name].as_str()).map(PathBuf::from).collect()
}

/// Os executáveis do projeto que o comando refaria aqui: só o teste de integração os compila. Sem conferir se existem.
pub fn programs(metadata: &Value, argv: &[String]) -> Vec<PathBuf> {
    let args: Vec<&str> = argv.iter().map(String::as_str).take_while(|arg| *arg != "--").collect();
    let has = |names: &[&str]| args.iter().any(|arg| names.contains(&arg.split('=').next().unwrap_or_default()));
    let without = ["--lib", "--doc", "--bin", "--bins", "--example", "--examples", "--bench", "--benches"];
    let tests = matches!(&*label(argv), "cargo test" | "cargo nextest") && (has(&["--test", "--tests", "--all-targets"]) || !has(&without));
    let Some(target) = metadata["target_directory"].as_str().filter(|_| tests) else { return Vec::new() };
    let profile = option_values(&args, "--profile", "").into_iter().chain(option_values(&args, "--cargo-profile", "")).last();
    let profile = match profile {
        _ if has(&["-r", "--release"]) => "release",
        None | Some("dev" | "test") => "debug",
        Some("bench") => "release",
        Some(other) => other,
    };
    let folder = Path::new(target).join(option_values(&args, "--target", "").first().copied().unwrap_or_default()).join(profile);
    let (packages, whole, root) = (option_values(&args, "--package", "-p"), has(&["--workspace", "--all"]), metadata["resolve"]["root"].as_str());
    let excluded = option_values(&args, "--exclude", "");
    let among = |names: &[&str], package: &Value| names.iter().any(|name| package["name"].as_str() == name.split('@').next());
    let asked = |package: &Value| match packages.is_empty() {
        true => (whole || root.is_none() || package["id"].as_str() == root) && !among(&excluded, package),
        false => among(&packages, package),
    };
    let of_kind = |package: &Value, kind: &str| -> Vec<String> {
        package["targets"].as_array().into_iter().flatten().filter(|target| target["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|known| known == kind)))
            .filter_map(|target| target["name"].as_str()).map(str::to_owned).collect()
    };
    local_packages(metadata).filter(|&package| asked(package) && !of_kind(package, "test").is_empty())
        .flat_map(|package| of_kind(package, "bin")).map(|name| folder.join(name)).collect()
}

/// Os valores de uma opção, separados, com `=` ou colados na forma curta. `short` vazio: ela não tem.
fn option_values<'a>(args: &[&'a str], long: &str, short: &str) -> Vec<&'a str> {
    args.iter().enumerate().filter_map(|(at, arg)| {
        let arg: &'a str = arg;
        if arg == long || (arg == short && !short.is_empty()) { return args.get(at + 1).copied(); }
        arg.strip_prefix(long).and_then(|rest| rest.strip_prefix('=')).or_else(|| arg.strip_prefix(short).filter(|_| !short.is_empty()))
    }).collect()
}

/// O código cita um arquivo que existe aqui e não vai: um que o git ignora ou um de `left`, relativo ao primeiro de `repos`. Sem
/// ele, o teste poderia passar lá sem testar nada.
pub fn cites_what_stays(repos: &[PathBuf], left: &[String], metadata: &Value) -> Result<bool, git::GitError> {
    /// Um programa refaz a pasta inteira, e nenhum teste depende do que já estava nela.
    const REMADE: [&str; 3] = ["node_modules", "target", "__pycache__"];
    let builds = build_folders(metadata);
    let packages: Vec<&Path> = local_packages(metadata).filter_map(|package| Path::new(package["manifest_path"].as_str()?).parent()).collect();
    let remade = |folder: &Path| builds.iter().any(|build| build == folder) || folder.file_name().is_some_and(|name| REMADE.iter().any(|known| name == *known))
        || folder.join("CACHEDIR.TAG").exists();
    let mut stays: Vec<(&PathBuf, String)> = repos.iter().take(1).flat_map(|root| left.iter().map(move |path| (root, path.clone()))).collect();
    let mut sent = std::collections::HashSet::new();
    for repo in repos {
        sent.extend(git::listed(repo)?.iter().filter_map(|path| path.rsplit('/').next()).map(str::to_owned));
        // Registro só se escreve.
        stays.extend(git::all_ignored(repo)?.into_iter().filter(|path| !path.ends_with(".log")
            && !repo.join(path).ancestors().take_while(|folder| folder != repo).any(remade)).map(|path| (repo, path)));
    }
    // O que procurar em cada pacote; sem pacote, no projeto todo.
    let mut wanted: BTreeMap<Option<&Path>, BTreeSet<String>> = BTreeMap::new();
    for (repo, path) in &stays {
        let whole = path.trim_end_matches('/');
        let (above, name) = whole.rsplit_once('/').unwrap_or(("", whole));
        let up = above.rsplit('/').next().unwrap_or_default();
        let under = |name: &str| if up.is_empty() { name.to_owned() } else { format!("{up}/{name}") };
        let here = repo.join(whole);
        let package = packages.iter().copied().filter(|folder| here != *folder && here.starts_with(folder)).max_by_key(|folder| folder.components().count());
        // Uma pasta, ou um nome que outro arquivo do projeto também tem, só se reconhece com a pasta de cima. O pacote, que roda
        // na pasta dele, chama o que é seu sem ela.
        let mut names = if path.ends_with('/') {
            vec![(None, under(name)), (package, if package.is_some() { name.to_owned() } else { under(name) })]
        } else if sent.contains(name) {
            let own = package.and_then(|package| here.strip_prefix(package).ok()?.to_str());
            vec![(None, under(name)), (package, own.map_or_else(|| under(name), str::to_owned))]
        } else { vec![(None, name.to_owned())] };
        // Quem lê configuração completa a extensão sozinho.
        if let Some((stem, "json" | "toml" | "yaml" | "yml")) = name.rsplit_once('.') {
            if !up.is_empty() { names.push((None, under(stem))); }
            if up.is_empty() || package == here.parent() { names.push((package, stem.to_owned())); }
        }
        for (package, name) in names { wanted.entry(package).or_default().insert(literal(&name)); }
    }
    // O pacote lê o `.env` sem que o projeto diga o nome.
    let by_package = if stays.iter().any(|(_, path)| path.rsplit('/').next().is_some_and(|name| name.starts_with(".env"))) { "|dotenv" } else { "" };
    for (package, names) in &wanted {
        // Uma expressão só: o git percorre tudo de novo para cada uma.
        let names = names.iter().map(String::as_str).collect::<Vec<_>>().join("|");
        // Antes, também o `:` de `sqlite:dev.db`; depois, o começo das opções de um endereço.
        let expression = format!("[\"'/:]({names})[\"'/?#]{by_package}");
        let folders = package.map_or_else(|| repos.to_vec(), |folder| vec![folder.to_owned()]);
        for folder in folders { if git::matches(&folder, &expression, &["*.rs", "*.toml"])? { return Ok(true); } }
    }
    Ok(false)
}

/// O texto como expressão que só casa com ele.
fn literal(text: &str) -> String { text.chars().flat_map(|c| r"\.+*?()|[]{}^$".contains(c).then_some('\\').into_iter().chain([c])).collect() }

/// Os pacotes desta máquina, de dentro e de fora do checkout.
fn local_packages(metadata: &Value) -> impl Iterator<Item = &Value> {
    metadata["packages"].as_array().into_iter().flatten().filter(|package| package["source"].is_null())
}

/// O projeto pode consultar o `.git`, que não vai na lista de arquivos: sem ele, o comando daria outro resultado sem acusar
/// erro. Na dúvida, sim.
pub fn reads_git(repos: &[PathBuf], metadata: &Value) -> bool {
    /// Gravam no programa o commit ou a versão. Os que têm `git` no nome entram pelo nome.
    const READERS: [&str; 6] = ["build-data", "build-info", "built", "rustc-tools-util", "shadow-rs", "vergen"];
    /// O que nenhum programa do projeto executa. Um `package.json` ou `Makefile.toml` tem comandos, e um script se chama de muitos jeitos.
    const NOT_RUN: [&str; 8] = [":(exclude)*.md", ":(exclude)*.lock", ":(exclude,glob)**/Cargo.toml", ":(exclude,glob)**/.gitignore",
        ":(exclude,glob)**/.gitattributes", ":(exclude,glob)**/.gitmodules", ":(exclude,glob)**/.github/**/*.yml", ":(exclude,glob)**/.github/**/*.yaml"];
    let reader = |name: &str| {
        let name = name.replace('_', "-");
        READERS.iter().any(|known| name.starts_with(known)) || name.split('-').any(|part| ["git", "gix", "libgit2"].iter().any(|known| part.starts_with(known)))
    };
    let cites = |word: &str, files: &[&str]| repos.iter().any(|repo| git::mentions(repo, word, files).unwrap_or(true));
    // Os exemplos de um `.md` que o código inclui na documentação rodam como teste.
    let not_run = if cites("md", &["*.rs"]) { &NOT_RUN[1..] } else { &NOT_RUN[..] };
    local_packages(metadata).filter_map(|package| package["dependencies"].as_array()).flatten().filter_map(|used| used["name"].as_str()).any(reader)
        || ["git", "Git"].iter().any(|word| cites(word, not_run))
}

/// A pasta do cargo desta máquina.
pub fn cargo_home(home: &Path) -> std::path::PathBuf { std::env::var_os("CARGO_HOME").filter(|dir| !dir.is_empty()).map_or_else(|| home.join(".cargo"), Into::into) }

fn config_files(folder: std::path::PathBuf) -> [std::path::PathBuf; 2] { [folder.join("config.toml"), folder.join("config")] }

/// A configuração do cargo de fora de `root`: a da pessoa e as das pastas acima.
fn configs_outside(cargo_home: &Path, root: &Path) -> impl Iterator<Item = std::path::PathBuf> {
    std::iter::once(cargo_home.to_owned()).chain(root.ancestors().skip(1).map(|folder| folder.join(".cargo"))).flat_map(config_files)
}

/// Configuração do cargo que muda o resultado e não vai com o código: a de fora do checkout e a de dentro, da raiz até
/// `folder`, que o git ignora.
pub fn outside_config(cargo_home: &Path, root: &Path, folder: &Path, ignored: impl Fn(&Path) -> bool) -> Option<Stay> {
    let inside = folder.ancestors().take_while(|folder| folder.starts_with(root)).map(|folder| folder.join(".cargo"))
        .flat_map(config_files).filter(|path| path.exists() && ignored(path));
    configs_outside(cargo_home, root).chain(inside).find(|path| {
        match std::fs::read_to_string(path) {
            Ok(text) => text.parse::<toml::Table>().map_or(true, |config| changes_result(&config)),
            Err(error) => !matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory),
        }
    }).map(|path| Stay::OutsideConfig(path.to_string_lossy().into_owned()))
}

/// A máquina manda compilar fora da pasta do projeto: o cargo trava aquela pasta, e um comando esperaria todos os outros.
pub fn shares_build_folder(cargo_home: &Path, root: &Path) -> bool {
    configs_outside(cargo_home, root).filter_map(|path| std::fs::read_to_string(path).ok()?.parse::<toml::Table>().ok())
        .filter_map(|config| config.get("build")?.as_table().cloned()).any(|build| build.contains_key("target-dir") || build.contains_key("build-dir"))
}

/// O `cargo-pinned` da cópia aceita o escopo e a vez de quem o chama. O de um código mais antigo abre outro escopo, onde
/// o uso de memória não aparece, e solta a fila do `hangar_server` junto com a trava.
pub fn follows_caller(script: &Path, root: &Path) -> bool {
    let knows = |path: &Path, name: &str| std::fs::read_to_string(path).is_ok_and(|text| text.contains(name));
    knows(script, "HANGAR_BUILD_SCOPED") && knows(&root.join("scripts/cargo-worktree-rustc"), "HANGAR_BUILD_SERVER_LOCK")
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
    fn the_channel_is_the_one_of_the_nearest_file_of_the_project() {
        let home = tempfile::tempdir().unwrap();
        let (root, folder) = (home.path().join("app"), home.path().join("app/crates/a"));
        std::fs::create_dir_all(&folder).unwrap();
        let put = |path: &str, text: &str| std::fs::write(home.path().join(path), text).unwrap();
        let channel = || project_channel(&root, &folder);
        // De fora do projeto não viaja.
        put("rust-toolchain", "nightly\n");
        assert_eq!(channel(), None);
        put("app/rust-toolchain.toml", "[toolchain]\nchannel = \"1.90.0\"\n");
        assert_eq!(channel().as_deref(), Some("1.90.0"));
        put("app/crates/rust-toolchain.toml", "[toolchain]\nchannel = \"1.91.0\"\n");
        assert_eq!(channel().as_deref(), Some("1.91.0"));
        put("app/crates/rust-toolchain", "1.92.0\n");
        assert_eq!(channel().as_deref(), Some("1.92.0"));
        put("app/crates/a/rust-toolchain.toml", "[toolchain]\ncomponents = [\"clippy\"]\n");
        assert_eq!(channel(), None);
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
    fn only_a_build_folder_set_by_the_machine_is_replaced() {
        let home = tempfile::tempdir().unwrap();
        let (cargo, root) = (home.path().join(".cargo"), home.path().join("work/app"));
        for folder in [&cargo, &root.join(".cargo")] { std::fs::create_dir_all(folder).unwrap(); }
        // A que veio com o código já é de cada cópia.
        std::fs::write(root.join(".cargo/config.toml"), "[build]\ntarget-dir = \"out\"\n").unwrap();
        for (text, shared) in [("[build]\njobs = 4\n", false), ("[build]\ntarget-dir = \"/t\"\n", true), ("[build]\nbuild-dir = \"/b\"\n", true)] {
            std::fs::write(cargo.join("config.toml"), text).unwrap();
            assert_eq!(shares_build_folder(&cargo, &root), shared, "{text}");
        }
    }

    #[test]
    fn the_scripts_of_this_repository_follow_the_caller_and_older_ones_do_not() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(follows_caller(&repo.join(PINNED), &repo));
        let old = tempfile::tempdir().unwrap();
        std::fs::create_dir(old.path().join("scripts")).unwrap();
        let script = old.path().join(PINNED);
        assert!(!follows_caller(&script, old.path()));
        // Só metade dos dois scripts ainda é a versão antiga.
        std::fs::write(&script, "HANGAR_BUILD_SCOPED").unwrap();
        std::fs::write(old.path().join("scripts/cargo-worktree-rustc"), "HANGAR_BUILD_LOCK").unwrap();
        assert!(!follows_caller(&script, old.path()));
    }

    #[test]
    fn a_project_that_may_read_its_repository_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new("git").arg("-C").arg(dir.path()).args(["init", "-q"]).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(out.status.success());
        let put = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let meta = |used: &str| serde_json::json!({"packages": [
            {"source": null, "dependencies": [{"name": used}]}, {"source": "registry", "dependencies": [{"name": "git2"}]}]});
        let reads = |used: &str| reads_git(&[dir.path().to_owned()], &meta(used));
        put("main.rs", "fn main() {}");
        for path in ["README.md", "docs/a.md", "Cargo.lock", "Cargo.toml", "crates/a/Cargo.toml", ".gitignore", "crates/a/.gitignore", ".gitmodules", ".github/workflows/ci.yml"] { put(path, "git clone"); }
        assert!(!reads("serde") && !reads("digest"));
        for name in ["git2", "git-version", "vergen-gitcl", "shadow-rs", "rustc_tools_util"] { assert!(reads(name), "{name}"); }
        // Quem o chama pode ser qualquer um: basta existir.
        for path in ["version", "main.rs", "package.json", "crates/a/Makefile.toml", ".github/scripts/version", "ci.yml"] {
            put(path, "git describe || echo unknown");
            assert!(reads("serde"), "{path}");
            put(path, "");
        }
        put("main.rs", "#![doc = include_str!(\"../README.md\")]");
        assert!(reads("serde"), "o exemplo do README roda");
        put("main.rs", "");
        put("version.py", "from git import Git");
        assert!(reads("serde"));
    }

    #[test]
    fn an_ignored_file_that_the_code_names_keeps_the_command_here() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let put = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&root).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        put(".gitignore", ".env\nout\nnode_modules\nlocal\n*.log\n/cache\n");
        put("README.md", "leia");
        git(&["init", "-q"]);
        git(&["add", "."]);
        let metadata = serde_json::json!({"target_directory": root.join("out"), "packages": []});
        let stays = |left: &[&str]| cites_what_stays(&[root.clone()], &left.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>(), &metadata).unwrap();
        for path in [".env", "out/debug/x", "node_modules/a/b.js", "local/data.json", "run.log", "cache/CACHEDIR.TAG"] { put(path, "x"); }
        // O método com o mesmo nome não é o arquivo.
        put("a.rs", "Command::new(\"x\")\n    .env(\"A\", \"1\")\n    .arg(\"out/debug\").arg(\"node_modules\").arg(\"run.log\").arg(\"cache/x\");");
        assert!(!stays(&[]) && !stays(&["certs/site.key"]));
        for text in ["read(\".env\")", "format!(\"{dir}/.env\")", "dotenvy::dotenv()", "root.join(\"local\").join(name)", "\"../local/data.json\""] {
            put("b.rs", text);
            assert!(stays(&[]), "{text}");
        }
        put("b.rs", "include_str!(\"site.key\")");
        assert!(stays(&["certs/site.key"]) && !stays(&["certs/siteXkey"]) && !stays(&[]));
        // O projeto tem outro `README.md`, e é dele que o código fala.
        put("b.rs", "include_str!(\"../README.md\")");
        assert!(!stays(&["notes/README.md"]));
        put("b.rs", "include_str!(\"../notes/README.md\")");
        assert!(stays(&["notes/README.md"]));
    }

    #[test]
    fn a_package_names_what_is_its_own_without_the_folder_above() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let put = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&root).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        put(".gitignore", "testdata\n/crates/api/tests/config.json\n/config/local.toml\n/crates/api/own.yaml\ndev.db\n");
        put("web/config.json", "{}");
        git(&["init", "-q"]);
        git(&["add", "."]);
        for path in ["crates/api/testdata/big.bin", "crates/api/tests/config.json", "config/local.toml", "crates/api/own.yaml", "dev.db"] { put(path, "x"); }
        let package = |name: &str| serde_json::json!({"source": null, "manifest_path": root.join("crates").join(name).join("Cargo.toml")});
        let metadata = serde_json::json!({"target_directory": root.join("target"), "packages": [package("api"), package("web")]});
        for (text, in_api, in_web) in [
            ("Path::new(\"testdata/big.bin\")", true, false),
            ("Path::new(\"testdata\")", true, false),
            ("root.join(\"crates/api/testdata\")", true, true),
            ("File::open(\"tests/config.json\")", true, true),
            ("File::open(\"config.json\")", false, false),
            ("File::with_name(\"own\")", true, false),
            ("File::with_name(\"config/local\")", true, true),
            ("File::with_name(\"local\")", false, false),
            ("connect(\"sqlite:dev.db?mode=rwc\")", true, true),
            ("connect(\"sqlite:dev.dbx\")", false, false),
        ] {
            for (name, wanted) in [("api", in_api), ("web", in_web)] {
                let path = format!("crates/{name}/src/lib.rs");
                put(&path, text);
                assert_eq!(cites_what_stays(&[root.clone()], &[], &metadata).unwrap(), wanted, "{name}: {text}");
                put(&path, "");
            }
        }
    }

    #[test]
    fn only_an_integration_test_remakes_the_programs_of_its_package() {
        let package = |name: &str, kinds: &[&str]| serde_json::json!({"source": null, "id": name, "name": name,
            "targets": kinds.iter().map(|kind| serde_json::json!({"kind": [kind], "name": format!("{name}-{kind}")})).collect::<Vec<_>>()});
        let metadata = serde_json::json!({"target_directory": "/t", "packages": [package("a", &["bin", "test"]), package("b", &["bin"]), package("c", &["bin", "test"])]});
        let of = |text: &str| programs(&metadata, &text.split(' ').map(str::to_owned).collect::<Vec<_>>()).iter().map(|path| path.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(of("cargo test"), ["/t/debug/a-bin", "/t/debug/c-bin"]);
        assert_eq!(of("cargo test --workspace --exclude a"), ["/t/debug/c-bin"]);
        for text in ["cargo test -p a", "cargo nextest run --package=a@1.0.0", "cargo t -pa --test it", "cargo test --profile dev -p a -- -p c"] { assert_eq!(of(text), ["/t/debug/a-bin"], "{text}"); }
        assert_eq!((of("cargo test -p a -r"), of("cargo test -p a --profile=ci --target x")), (vec!["/t/release/a-bin".to_owned()], vec!["/t/x/ci/a-bin".to_owned()]));
        for text in ["cargo check -p a", "cargo test -p b", "cargo test -p a --lib"] { assert!(of(text).is_empty(), "{text}"); }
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
