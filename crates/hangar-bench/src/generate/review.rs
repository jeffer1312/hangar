//! Revisão humana: listar, aprovar (para `cases/`) e descartar (lembrado em `drafts/discarded.toml`).
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::draft::{self, DRAFT_FILE, DraftInfo};
use super::scan::Known;
use crate::suite::{Category, Suite};

pub(crate) const DISCARDED: &str = "discarded.toml";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscardedFile {
    #[serde(default)]
    discarded: Vec<Discarded>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Discarded {
    commit: String,
    id: String,
    #[serde(default)]
    reason: Option<String>,
}

/// Os rascunhos de `drafts/`, em ordem de id; a pasta temporária de um `draft` em andamento fica de fora.
pub(crate) fn drafts(suite: &Suite) -> Vec<(String, Result<DraftInfo, String>)> {
    let Ok(entries) = std::fs::read_dir(draft::drafts_dir(suite)) else { return Vec::new() };
    let mut out: Vec<(String, Result<DraftInfo, String>)> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), draft::read_info(&entry.path())))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub(crate) fn list_text(suite: &Suite) -> String {
    let mut out = String::new();
    let items = drafts(suite);
    if items.is_empty() {
        let _ = writeln!(out, "nenhum rascunho em {}", draft::drafts_dir(suite).display());
    }
    for (id, info) in items {
        match info {
            Ok(info) => {
                let category = std::fs::read_to_string(draft::drafts_dir(suite).join(&id).join("case.toml"))
                    .ok()
                    .and_then(|text| text.parse::<toml::Table>().ok())
                    .and_then(|table| table.get("category").and_then(|value| value.as_str().map(str::to_owned)))
                    .unwrap_or_else(|| "-".to_owned());
                let interface = match &info.interface {
                    Some(interface) => interface.cost_usd.map_or_else(|| "interface sim".to_owned(), |usd| format!("interface US$ {usd:.2}")),
                    None => "sem interface".to_owned(),
                };
                let _ = writeln!(out, "{id}  {category}  novos {}  já passando {}  {interface}  {}", info.new, info.passing, info.subject);
                for warning in &info.warnings {
                    let _ = writeln!(out, "    aviso: {warning}");
                }
            }
            Err(error) => {
                let _ = writeln!(out, "{id}  ilegível: {error}");
            }
        }
    }
    out
}

/// Commits já tratados: casos, rascunhos e descartes.
///
/// # Errors
///
/// `discarded.toml` que existe e não lê: sem ele, o `scan` voltaria a propor o que foi descartado.
pub(crate) fn known(suite: &Suite) -> Result<Known, String> {
    let mut known = Known::new();
    if let Ok(entries) = std::fs::read_dir(suite.dir.join("cases")) {
        for entry in entries.flatten() {
            let file = entry.path().join("case.toml");
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            // Caso ilegível sumiria da lista e o scan voltaria a propor o commit dele.
            let table: toml::Table = text.parse().map_err(|error: toml::de::Error| format!("{}: {}", file.display(), error.to_string().trim_end()))?;
            if let Some(commit) = table.get("solution_commit").and_then(|value| value.as_str()) {
                known.insert(commit.to_ascii_lowercase(), format!("cases/{}", entry.file_name().to_string_lossy()));
            }
        }
    }
    for (id, info) in drafts(suite) {
        known.insert(info?.commit, format!("drafts/{id}"));
    }
    for item in read_discarded(suite)?.discarded {
        known.insert(item.commit, format!("drafts/{DISCARDED} ({})", item.id));
    }
    Ok(known)
}

fn read_discarded(suite: &Suite) -> Result<DiscardedFile, String> {
    let file = draft::drafts_dir(suite).join(DISCARDED);
    match std::fs::read_to_string(&file) {
        Ok(text) => toml::from_str(&text).map_err(|error| format!("{}: {}", file.display(), error.to_string().trim_end())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(DiscardedFile::default()),
        Err(error) => Err(format!("{}: {error}", file.display())),
    }
}

/// Apaga o rascunho e grava o commit em `discarded.toml`, para o `scan` não propô-lo de novo.
pub(crate) fn discard(suite: &Suite, dir: &Path, reason: Option<String>) -> Result<String, String> {
    let info = draft::read_info(dir)?;
    let id = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut file = read_discarded(suite)?;
    file.discarded.push(Discarded { commit: info.commit, id: id.clone(), reason });
    let path = draft::drafts_dir(suite).join(DISCARDED);
    let text = toml::to_string(&file).map_err(|error| format!("{}: {error}", path.display()))?;
    hangar_core::fs::atomic_write(&path, text.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))?;
    hangar_core::fs::remove_tree(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    Ok(id)
}

/// Troca (ou acrescenta) a categoria no `case.toml` do rascunho.
pub(crate) fn set_category(dir: &Path, category: Category) -> Result<(), String> {
    let file = dir.join("case.toml");
    let text = std::fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let line = format!("category = \"{}\"", category.as_str());
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if let Some(at) = lines.iter().position(|current| current.trim_start().starts_with("category =")) {
        lines[at] = line;
    } else {
        let at = lines.iter().position(|current| current.trim_start().starts_with("solution_commit =")).map_or(0, |at| at + 1);
        lines.insert(at, line);
    }
    hangar_core::fs::atomic_write(&file, format!("{}\n", lines.join("\n")).as_bytes()).map_err(|error| format!("{}: {error}", file.display()))
}

/// Move o rascunho já validado para `cases/<id>`, sem o `draft.toml`.
pub(crate) fn promote(suite: &Suite, dir: &Path) -> Result<std::path::PathBuf, String> {
    let id = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let cases = suite.dir.join("cases");
    let target = cases.join(&id);
    if target.exists() {
        return Err(format!("{} já existe", target.display()));
    }
    std::fs::create_dir_all(&cases).map_err(|error| format!("{}: {error}", cases.display()))?;
    std::fs::rename(dir, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    let info = target.join(DRAFT_FILE);
    std::fs::remove_file(&info).map_err(|error| format!("{}: {error}", info.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite_with_draft() -> (tempfile::TempDir, Suite, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let mut suite: Suite = toml::from_str("format = 1\nname = \"s\"\n[repos.app]\n").unwrap();
        suite.dir = root.path().to_owned();
        let dir = root.path().join("drafts").join("pr-7");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("case.toml"), "format = 1\nid = \"pr-7\"\nsolution_commit = \"abc\"\n[grade]\ncommand = \"x\"\n").unwrap();
        let info = DraftInfo {
            format: 1,
            commit: "c".repeat(40),
            start: "d".repeat(40),
            reference: Some("7".to_owned()),
            subject: "Merge pull request #7".to_owned(),
            date: 0,
            new: 2,
            passing: 3,
            warnings: Vec::new(),
            unstable: Vec::new(),
            interface: None,
        };
        draft::write_info(&dir, &info).unwrap();
        (root, suite, dir)
    }

    #[test]
    fn discarded_draft_is_gone_and_its_commit_stays_known() {
        let (_root, suite, dir) = suite_with_draft();
        assert_eq!(known(&suite).unwrap().get(&"c".repeat(40)).map(String::as_str), Some("drafts/pr-7"));
        assert_eq!(discard(&suite, &dir, Some("teste preso a detalhe".to_owned())).unwrap(), "pr-7");
        assert!(!dir.exists());
        assert_eq!(known(&suite).unwrap().get(&"c".repeat(40)).map(String::as_str), Some("drafts/discarded.toml (pr-7)"));
        let file = suite.dir.join("drafts").join(DISCARDED);
        std::fs::write(&file, "[[discarded]]\ncommit = \"x\"\nid = \"x\"\nnota = \"campo a mais\"\n").unwrap();
        assert!(known(&suite).unwrap_err().contains("nota"));
    }

    #[test]
    fn category_is_set_and_approved_draft_moves_without_draft_toml() {
        let (_root, suite, dir) = suite_with_draft();
        set_category(&dir, Category::Front).unwrap();
        let text = std::fs::read_to_string(dir.join("case.toml")).unwrap();
        assert!(text.contains("solution_commit = \"abc\"\ncategory = \"front\""), "{text}");
        set_category(&dir, Category::Back).unwrap();
        assert!(std::fs::read_to_string(dir.join("case.toml")).unwrap().contains("category = \"back\""));
        let target = promote(&suite, &dir).unwrap();
        assert!(target.join("case.toml").is_file() && !target.join(DRAFT_FILE).exists() && !dir.exists());
    }
}
