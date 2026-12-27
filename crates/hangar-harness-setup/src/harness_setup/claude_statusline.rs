//! `harness-setup statusline`: grava no `settings.json` do Claude Code a barra do Hangar, o subcomando
//! `claude-statusline` pela cópia dos hooks (a que a volta de versão não rebaixa). Os instaladores o chamam
//! com o backend parado; a subida do servidor reconcilia a barra que já é do Hangar (`reconcile`).
use std::{fs, io, path::Path, process::ExitCode};

use hangar_harness_hooks::status_line;
use serde_json::{Value, json};

use hangar_accounts_service::accounts::{AccountService, environment::AccountEnvironment};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A preferência da barra está desligada.
    Preserved,
    /// Só a barra do Hangar seria trocada, e a gravada é da pessoa (ou não há barra).
    NotOurs,
    Unchanged,
    Written,
}

/// `statusline`: grava como o instalador de antes, por cima do que houver.
pub fn cli(args: &[String]) -> ExitCode {
    if !args.is_empty() {
        eprintln!("uso: hangar-server harness-setup statusline");
        return ExitCode::from(2);
    }
    let env = AccountEnvironment::capture();
    let result = apply(&env, false);
    match result {
        Ok(Outcome::Preserved) => println!("Barra de status preservada conforme a preferência do Claude Code."),
        Ok(Outcome::NotOurs) => println!("Barra de status própria preservada."),
        Ok(Outcome::Unchanged) => println!("Barra de status já configurada."),
        Ok(Outcome::Written) => println!("Barra de status do Hangar configurada no Claude Code."),
        Err(error) => {
            eprintln!("Não foi possível configurar a barra de status ({error}); confira settings.json e runtime-config.json.");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn apply(env: &AccountEnvironment, only_ours: bool) -> Result<Outcome, String> {
    let path = env.claude_base.join("settings.json");
    // A barra que aponta para o script Node apagado some da tela: troca mesmo com a atualização desligada.
    if !legacy_script_gone(&path) && !enabled(env)? { return Ok(Outcome::Preserved); }
    let command = status_line_command(&env.home)?;
    configure(&path, &command, only_ours)
}

/// Arquivo ilegível conta como não: quem acusa a leitura é o `configure`.
fn legacy_script_gone(path: &Path) -> bool {
    fs::read_to_string(path).ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| status_line::command_of(&settings).and_then(status_line::legacy_script))
        .is_some_and(|script| Path::new(&script).is_absolute() && !Path::new(&script).exists())
}

/// Na subida, depois do lançador renovado: a barra que já é do Hangar (a do Node ou a do Rust por outro
/// caminho) passa a apontar para o programa dos hooks desta versão. Barra da pessoa fica; falha só vai ao
/// log, nunca segura a subida.
pub fn reconcile(service: &AccountService) {
    let env = &service.env;
    report(apply(env, true));
    let mut errors = Vec::new();
    // Nas outras contas só o script apagado: o resto do settings.json delas não é desta subida.
    for dir in super::hooks::account_dirs(service, &mut errors) {
        let settings = dir.join("settings.json");
        let path = fs::canonicalize(&settings).unwrap_or(settings);
        if legacy_script_gone(&path) {
            report(status_line_command(&env.home).and_then(|command| configure(&path, &command, true)));
        }
    }
    if !errors.is_empty() {
        tracing::warn!(code = "harness_startup_statusline_failed", ?errors, "contas Claude não conferidas para a barra de status");
    }
}

fn report(result: Result<Outcome, String>) {
    match result {
        Ok(Outcome::Written) => tracing::info!("barra de status do Claude Code apontada para o programa dos hooks"),
        Ok(_) => {}
        Err(error) => tracing::warn!(code = "harness_startup_statusline_failed", %error,
            "barra de status do Claude Code não conferida na subida"),
    }
}

/// O comando que esta máquina grava: `"<~/.hangar/bin/hangar-hooks>" claude-statusline`.
pub fn status_line_command(home: &Path) -> Result<String, String> {
    hangar_harness_hooks::program::hook_command(home, status_line::MODE)
}

/// `claude_statusline_update` do `runtime-config.json` (ou do ambiente); valor que não é booleano não
/// autoriza a escrita.
fn enabled(env: &AccountEnvironment) -> Result<bool, String> {
    let config = crate::config_sync::runtime::RuntimeConfig::new(env.clone())?;
    let value = config.get_checked("claude_statusline_update").map_err(|error| error.message)?;
    value.as_bool().ok_or_else(|| "Preferência inválida".to_owned())
}

/// Grava `command` no `statusLine` de `path`, com `.bak` do anterior; recusa quando o arquivo muda
/// durante a escrita.
pub fn configure(path: &Path, command: &str, only_ours: bool) -> Result<Outcome, String> {
    let before = match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let mut settings: Value = match before.as_deref() {
        None => json!({}),
        Some(text) => serde_json::from_str(text).map_err(|error| error.to_string())?,
    };
    if !settings.is_object() { return Err("Objeto esperado".into()); }
    if only_ours && !status_line::command_of(&settings).is_some_and(status_line::is_ours) {
        return Ok(Outcome::NotOurs);
    }
    if !status_line::set(&mut settings, command) { return Ok(Outcome::Unchanged); }
    if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|error| error.to_string())?; }
    if let Some(before) = &before { write_backup(&path.with_extension("json.bak"), before.as_bytes())?; }
    let text = format!("{}\n", hangar_core::pycompat::pyjson::dumps_indent(&settings, 2, false));
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let result = (|| {
        write_new(&tmp, text.as_bytes())?;
        let now = match fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        if now != before { return Err("Configuração alterada durante a instalação".into()); }
        fs::rename(&tmp, path).map_err(|error| error.to_string())
    })();
    let _ = fs::remove_file(&tmp);
    result.map(|()| Outcome::Written)
}

/// O `.bak` nasce novo e troca o antigo: reabrir o existente herdaria permissão aberta dele.
fn write_backup(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("bak.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let result = write_new(&tmp, bytes).and_then(|()| fs::rename(&tmp, path).map_err(|error| format!("{}: {error}", path.display())));
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result
}

/// Arquivo novo, só do dono (o `settings.json` pode ter chaves).
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    file.write_all(bytes).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = r#""/home/a/.hangar/bin/hangar-hooks" claude-statusline"#;

    #[test]
    fn the_mode_name_is_the_one_the_statusline_crate_answers() {
        assert_eq!(status_line::MODE, hangar_claude_statusline::MODE);
    }

    #[test]
    fn writes_the_bar_keeps_the_rest_and_leaves_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let old = r#"{"model":"opus","statusLine":{"type":"command","command":"bash ~/minha.sh"}}"#;
        fs::write(&path, old).unwrap();
        assert_eq!(configure(&path, OURS, false).unwrap(), Outcome::Written);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["statusLine"], json!({"type": "command", "command": OURS}));
        assert_eq!(doc["model"], "opus");
        assert_eq!(fs::read_to_string(dir.path().join("settings.json.bak")).unwrap(), old);
        assert_eq!(configure(&path, OURS, false).unwrap(), Outcome::Unchanged);
    }

    #[test]
    fn only_ours_replaces_only_the_bar_of_the_hangar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let own = r#"{"statusLine":{"type":"command","command":"bash ~/minha.sh"}}"#;
        fs::write(&path, own).unwrap();
        assert_eq!(configure(&path, OURS, true).unwrap(), Outcome::NotOurs);
        assert_eq!(fs::read_to_string(&path).unwrap(), own);
        let legacy = r#"{"statusLine":{"type":"command","command":"'/usr/bin/node' '/h/.hangar/current/scripts/omniroute-statusline.js'"}}"#;
        fs::write(&path, legacy).unwrap();
        assert_eq!(configure(&path, OURS, true).unwrap(), Outcome::Written);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["statusLine"]["command"], OURS);
        assert_eq!(configure(&dir.path().join("nada.json"), OURS, true).unwrap(), Outcome::NotOurs);
    }

    /// Atualização desligada preserva a barra, menos a que aponta para o script Node que saiu do Hangar.
    #[cfg(unix)]
    #[test]
    fn the_disabled_preference_keeps_every_bar_but_the_one_whose_script_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let claude = home.join(".claude");
        fs::create_dir_all(&claude).unwrap();
        fs::write(claude.join("runtime-config.json"), r#"{"claude_statusline_update":false}"#).unwrap();
        // O lançador é este mesmo binário: o comando gravado é o da cópia dos hooks.
        let launcher = home.join(".hangar/bin/hangar-launcher");
        fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &launcher).unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.to_string_lossy().into_owned())]);
        let settings = claude.join("settings.json");
        let bar = |command: &str| json!({"statusLine": {"type": "command", "command": command}}).to_string();

        fs::write(&settings, bar("bash ~/minha.sh")).unwrap();
        assert_eq!(apply(&env, true).unwrap(), Outcome::Preserved);
        let script = home.join("scripts").join(status_line::LEGACY_SCRIPT);
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        fs::write(&script, "").unwrap();
        fs::write(&settings, bar(&format!("'/usr/bin/node' '{}'", script.display()))).unwrap();
        assert_eq!(apply(&env, true).unwrap(), Outcome::Preserved, "o script ainda existe");
        fs::remove_file(&script).unwrap();
        assert_eq!(apply(&env, true).unwrap(), Outcome::Written);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(status_line::is_current(doc["statusLine"]["command"].as_str().unwrap()), "{doc}");
        assert_eq!(apply(&env, true).unwrap(), Outcome::Preserved);
    }

    #[test]
    fn a_new_file_is_created_and_a_broken_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("settings.json");
        assert_eq!(configure(&path, OURS, false).unwrap(), Outcome::Written);
        assert!(!path.with_extension("json.bak").exists());
        fs::write(&path, "{ quebrado").unwrap();
        assert!(configure(&path, OURS, false).is_err());
        fs::write(&path, "[]").unwrap();
        assert!(configure(&path, OURS, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
    }
}
