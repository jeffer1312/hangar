//! O histórico das outras conversas de todos os harnesses, e como a conversa desta execução continua gravando no
//! mesmo caminho que o servidor lê. O do Antigravity só some das outras sessões: o arquivo da conversa dele só ganha
//! nome depois que ela começa.
use std::io;
use std::path::{Path, PathBuf};

/// O que cada pasta de configuração do Claude guarda das conversas (todas as contas: `~/.claude` e `~/.claude-*`).
const CLAUDE_HISTORY: [&str; 8] =
    ["projects", "file-history", "todos", "shell-snapshots", "session-env", "plans", "debug", "history.jsonl"];

/// O que o Claude lê de volta do que grava (o snapshot do shell, as tarefas, as cópias de arquivo): sem pasta vazia
/// por cima, como no macOS, negar a leitura quebraria o próprio Claude.
pub(crate) fn claude_rereads(path: &Path) -> bool {
    path.file_name().is_some_and(|name| matches!(name.to_str(), Some("file-history" | "todos" | "shell-snapshots" | "session-env" | "plans" | "debug")))
}

/// As conversas do Antigravity em cada pasta de conta (`~/.gemini/antigravity-cli`, `~/.antigravity-*`).
const ANTIGRAVITY_HISTORY: [&str; 4] = ["conversations", "brain", "implicit", "annotations"];

/// Entrada do `CODEX_HOME` que é histórico de conversa: rollouts, índice e estado das threads, logs.
fn is_codex_history(name: &str) -> bool {
    matches!(name, "sessions" | "archived_sessions" | "history.jsonl" | "sqlite" | "shell_snapshots" | "log" | "logs")
        || name.ends_with(".sqlite")
        || name.contains(".sqlite-")
        || name.starts_with(".codex-global-state")
}

/// O histórico de conversa de todas as contas dos harnesses: as da pasta do usuário (`~/.claude*`, `~/.codex*`, as do
/// Antigravity) mais as pastas de conta dadas (a de config do Claude e o `CODEX_HOME` da sessão). Só o que existe.
///
/// # Errors
///
/// Pasta que existe e não se lê: o histórico dela ficaria visível sem ninguém saber.
pub fn history(home: &Path, claude_configs: &[PathBuf], codex_homes: &[PathBuf], antigravity: bool) -> io::Result<Vec<PathBuf>> {
    let (mut claude, mut codex, mut agy) = (claude_configs.to_vec(), codex_homes.to_vec(), Vec::new());
    for entry in entries(home)? {
        let (name, dir) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        let is_dir = match std::fs::metadata(&dir) {
            Ok(metadata) => metadata.is_dir(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(io::Error::new(error.kind(), format!("{}: {error}", dir.display()))),
        };
        if !is_dir {
            continue;
        }
        if name.starts_with(".claude") {
            claude.push(dir);
        } else if name.starts_with(".codex") {
            codex.push(dir);
        } else if name == ".gemini" {
            agy.push(dir.join("antigravity-cli"));
        } else if name.starts_with(".antigravity-") {
            agy.push(dir);
        }
    }
    let mut out: Vec<PathBuf> = claude.iter().flat_map(|dir| CLAUDE_HISTORY.map(|name| dir.join(name))).collect();
    for dir in &codex {
        out.extend(entries(dir)?.into_iter().filter(|entry| is_codex_history(&entry.file_name().to_string_lossy())).map(|entry| entry.path()));
    }
    if antigravity {
        out.extend(agy.iter().flat_map(|dir| ANTIGRAVITY_HISTORY.map(|name| dir.join(name))));
    }
    let mut existing = Vec::new();
    for path in out {
        if path.try_exists()? {
            existing.push(path);
        }
    }
    Ok(existing)
}

/// As entradas de uma pasta; a que não existe é vazia.
fn entries(dir: &Path) -> io::Result<Vec<std::fs::DirEntry>> {
    match std::fs::read_dir(dir) {
        Ok(list) => list.collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(io::Error::new(error.kind(), format!("{}: {error}", dir.display()))),
    }
}

/// A pasta da conversa desta execução no `projects` do Claude, criada para o transcript gravar onde o servidor procura;
/// volta por cima do histórico que some.
///
/// # Errors
///
/// A pasta que não cria.
pub fn claude_own_project(own_project: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(own_project)?;
    std::fs::canonicalize(own_project)
}

/// O Codex grava a conversa no `CODEX_HOME` com nome que só nasce com ela: esta execução ganha um `CODEX_HOME` próprio
/// (`own_home`), com atalho para o resto da conta. O `auth.json` é atalho: o Codex grava o temporário ao lado do alvo
/// e renomeia lá, e a renovação do token chega à conta. O `auth.lock` também, para a trava ser a mesma das outras
/// sessões. O histórico da conta não entra.
///
/// # Errors
///
/// Pasta ou atalho que não cria.
#[cfg(unix)]
pub fn codex_own_home(codex_home: &Path, own_home: &Path) -> io::Result<()> {
    std::fs::create_dir_all(own_home)?;
    std::fs::OpenOptions::new().create(true).append(true).open(codex_home.join("auth.lock"))?;
    for entry in std::fs::read_dir(codex_home)? {
        let entry = entry?;
        let name = entry.file_name();
        let link = own_home.join(&name);
        if is_codex_history(&name.to_string_lossy()) || link.symlink_metadata().is_ok() {
            continue;
        }
        std::os::unix::fs::symlink(entry.path(), link)?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn codex_own_home(_codex_home: &Path, _own_home: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "este sistema não tem envelope de leitura para a bancada"))
}
