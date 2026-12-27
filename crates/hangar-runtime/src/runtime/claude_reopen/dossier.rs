//! O cabeçalho do dossiê de transferência: o git e o plano que a conversa cita. O bastão usa o mesmo plano.
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// Coleta determinística do cabeçalho do dossiê de transferência (git + plano ativo), sem chamar LLM.
/// Tolera pastas fora de repositório git e arquivos ilegíveis sem falhar a transferência.
pub fn collect_dossier_header(
    cwd: &str,
    source_provider: &str,
    source_path: &str,
) -> hangar_conversation_transfer::DossierHeader {
    use hangar_workspace::{Operation, execute};
    use std::io::{Read, Seek, SeekFrom};

    let (git_branch, modified_files) = if cwd.trim().is_empty() {
        (None, Vec::new())
    } else {
        let branch = execute(Operation::HeadInfo {
            cwd: Some(cwd.to_owned()),
        })
        .ok()
        .and_then(|head| {
            let name = head[0].as_str().map(str::to_owned);
            let worktree = head[1] == true;
            if name.is_none() && !worktree {
                None
            } else {
                name.or_else(|| Some("HEAD destacado".to_owned()))
            }
        });
        let files = if branch.is_some() {
            execute(Operation::ChangedFiles {
                cwd: cwd.to_owned(),
            })
            .ok()
            .and_then(|changed| {
                changed.as_array().map(|rows| {
                    rows.iter()
                        .filter_map(|row| {
                            let path = row["path"].as_str().filter(|p| !p.is_empty())?;
                            let code = row["code"].as_str().unwrap_or("").trim();
                            if code.is_empty() {
                                Some(path.to_owned())
                            } else {
                                Some(format!("{code} {path}"))
                            }
                        })
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        (branch, files)
    };

    let active_plan = if source_path.trim().is_empty() {
        None
    } else {
        std::fs::File::open(source_path).ok().and_then(|mut file| {
            let len = file.metadata().ok()?.len();
            let base = len.saturating_sub(8 * 1024 * 1024);
            let _ = file.seek(SeekFrom::Start(base));
            let mut raw = Vec::new();
            file.take(len - base).read_to_end(&mut raw).ok()?;
            let text = String::from_utf8_lossy(&raw);
            let rows: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
            cited_plan(&rows, Path::new(cwd))
        })
    };

    hangar_conversation_transfer::DossierHeader {
        cwd: cwd.to_owned(),
        git_branch,
        modified_files,
        active_plan,
        source_provider: source_provider.to_owned(),
        source_path: source_path.to_owned(),
    }
}

static FILE_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""file_path":\s*"((?:[^"\\]|\\.)*)""#).unwrap());

pub fn cited_plan(rows: &[String], cwd: &Path) -> Option<String> {
    let mut bytes = 0;
    rows.iter().rev().take_while(|raw| {bytes += raw.len(); bytes <= 8*1024*1024})
        .find_map(|raw|FILE_PATH.captures_iter(raw).filter_map(|c|plan_path(&c[1], cwd)).last())
}

/// O trecho vem do JSON cru: no Windows a `\` chega escapada, então o plano só é reconhecido depois de decodificar.
fn plan_path(escaped: &str, cwd: &Path) -> Option<String> {
    let path = serde_json::from_str::<String>(&format!("\"{escaped}\"")).unwrap_or_else(|_| escaped.to_owned());
    let slashes = path.replace('\\', "/");
    let dirs = hangar_orq::plan::PLAN_DIRS;
    let (i, base, rest) = dirs.iter().enumerate().find_map(|(i, dir)| slashes.split_once(&format!("{dir}/")).map(|(b, r)| (i, b, r)))?;
    if rest.len() <= ".md".len() || !rest.ends_with(".md") {
        return None;
    }
    // Nome repetido vale o da pasta preferida, o mesmo plano que o painel e a orquestrar usam. A base
    // sai do caminho original (a troca de `\\` por `/` não muda os offsets) para manter o separador dele.
    // Caminho relativo vale a partir da pasta da sessão, nunca da do servidor; sem ela, fica como citado.
    // Pasta que não lista fica de fora, como no painel e na orquestrar.
    let root = cwd.join(&path[..base.len()]);
    let preferred = root.is_absolute().then(|| dirs[..i].iter()
        .map(|dir| dir.split('/').fold(root.clone(), |p, c| p.join(c)))
        .filter(|dir| std::fs::read_dir(dir).is_ok())
        .map(|dir| rest.split('/').fold(dir, |p, c| p.join(c)))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())).flatten();
    Some(preferred.unwrap_or(path))
}

#[cfg(test)]
mod tests {
    /// A transcrição é JSON: o caminho do Windows vem com `\` escapada e sai como caminho.
    #[test]
    fn the_cited_plan_path_is_decoded_from_the_json_line() {
        let line = r#"{"type":"tool_use","input":{"file_path":"C:\\Users\\u\\repo/docs/superpowers/plans/2026-09-02-x.md"}}"#;
        assert_eq!(super::cited_plan(&[line.to_owned()], std::path::Path::new("")).as_deref(), Some(r"C:\Users\u\repo/docs/superpowers/plans/2026-09-02-x.md"));
        let plain = r#"{"input":{"file_path":"/w/docs/superpowers/plans/a.md"}}"#;
        assert_eq!(super::cited_plan(&[plain.to_owned()], std::path::Path::new("")).as_deref(), Some("/w/docs/superpowers/plans/a.md"));
    }

    #[test]
    fn a_cited_legacy_plan_resolves_to_its_copy_in_the_hangar_plan_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        for folder in ["docs/planos", "docs/superpowers/plans"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join("p.md"), "- [ ] **Step 1: a**\n").unwrap();
        }
        let line = serde_json::json!({"input": {"file_path": format!("{root}/docs/superpowers/plans/p.md")}}).to_string();
        assert_eq!(super::cited_plan(&[line], std::path::Path::new("")).map(std::path::PathBuf::from), Some(dir.path().join("docs").join("planos").join("p.md")));
    }

    #[test]
    fn a_relative_cited_plan_resolves_from_the_session_folder() {
        let line = r#"{"input":{"file_path":"docs/superpowers/plans/p.md"}}"#;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(super::cited_plan(&[line.to_owned()], dir.path()).as_deref(), Some("docs/superpowers/plans/p.md"), "sem cópia na pasta nova");
        std::fs::create_dir_all(dir.path().join("docs/planos")).unwrap();
        std::fs::write(dir.path().join("docs/planos/p.md"), "- [ ] **Step 1: a**\n").unwrap();
        assert_eq!(super::cited_plan(&[line.to_owned()], dir.path()).map(std::path::PathBuf::from), Some(dir.path().join("docs").join("planos").join("p.md")));
        assert_eq!(super::cited_plan(&[line.to_owned()], std::path::Path::new("")).as_deref(), Some("docs/superpowers/plans/p.md"), "sem pasta da sessão, fica como citado");
    }

    #[test]
    fn a_plan_in_the_hangar_plan_folder_is_recognized() {
        let line = r#"{"input":{"file_path":"/w/docs/planos/a.md"}}"#;
        assert_eq!(super::cited_plan(&[line.to_owned()], std::path::Path::new("")).as_deref(), Some("/w/docs/planos/a.md"));
    }

    #[test]
    fn a_plan_path_with_backslashes_all_the_way_is_recognized() {
        let line = r#"{"type":"tool_use","input":{"file_path":"C:\\repo\\docs\\superpowers\\plans\\p.md"}}"#;
        assert_eq!(super::cited_plan(&[line.to_owned()], std::path::Path::new("")).as_deref(), Some(r"C:\repo\docs\superpowers\plans\p.md"));
        let other = r#"{"input":{"file_path":"C:\\repo\\docs\\notes\\p.md"}}"#;
        assert_eq!(super::cited_plan(&[other.to_owned()], std::path::Path::new("")), None);
        let folder = r#"{"input":{"file_path":"/w/docs/superpowers/plans/.md"}}"#;
        assert_eq!(super::cited_plan(&[folder.to_owned()], std::path::Path::new("")), None);
    }
}
