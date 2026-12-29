//! As pastas em que a pessoa guarda projetos: o padrão da lista, o que há em cada uma e as achadas na home.
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

/// Nomes que quase sempre guardam projetos, em minúsculas.
const PROJECT_NAMES: [&str; 18] = ["projetos", "projects", "projeto", "project", "dev", "code", "codigo", "código", "src", "source", "repos", "git", "github",
    "workspace", "sistemas", "work", "trabalho", "developer"];
const DOCUMENT_NAMES: [&str; 2] = ["documentos", "documents"];
/// Pastas que o macOS só deixa ler depois de perguntar à pessoa: a sugestão não vale um pedido de permissão.
const MAC_PROTECTED: [&str; 3] = ["documents", "desktop", "downloads"];
/// Quantas sugestões uma tela mostra.
pub const MAX_SUGGESTIONS: usize = 6;
/// Numa pasta enorme a contagem é só uma dica.
const MAX_ENTRIES: usize = 2000;

/// O `scan_roots` de quem nunca escolheu pastas. Fora do Windows só entram as que existem: gravadas às cegas, a tela
/// mostraria pastas que a pessoa nunca teve.
pub fn default_roots(home: &Path) -> String {
    if cfg!(windows) { return "~,~/Documents,~/Desktop".into(); }
    ["pessoal", "sistemas"].into_iter().filter(|name| home.join(name).is_dir()).map(|name| format!("~/{name}")).collect::<Vec<_>>().join(",")
}

/// Das pastas listadas, a que guarda os projetos: a de nome mais provável, senão a primeira da lista.
pub fn main_root(roots: &[String]) -> Option<&String> {
    let rank = |root: &&String| PROJECT_NAMES.iter().position(|name| lower_name(Path::new(root.as_str())) == *name).unwrap_or(PROJECT_NAMES.len());
    roots.iter().min_by_key(rank)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub path: PathBuf,
    pub folders: usize,
    pub repos: usize,
    /// A própria pasta é um projeto.
    pub own: bool,
    /// O sistema recusou a leitura: as contagens não dizem nada.
    pub unreadable: bool,
}

fn visible_folders(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().take(MAX_ENTRIES)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')).map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

fn lower_name(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default() }

pub fn summary(path: PathBuf) -> Summary {
    let inside = visible_folders(&path);
    let repos = inside.iter().filter(|p| p.join(".git").exists()).count();
    Summary { own: path.join(".git").exists(), folders: inside.len(), repos, unreadable: path.is_dir() && std::fs::read_dir(&path).is_err(), path }
}

/// As pastas da home que parecem guardar projetos (`true`) e Documentos (`false`), as mais prováveis na frente.
/// `skip`: as que não são sugestão, como as já listadas e a cópia do próprio Hangar; não chegam a ser lidas.
pub fn suggestions(home: &Path, skip: impl Fn(&Path) -> bool) -> Vec<(Summary, bool)> {
    let protected = |path: &Path| cfg!(target_os = "macos") && MAC_PROTECTED.contains(&lower_name(path).as_str());
    let mut found = Vec::new();
    for path in visible_folders(home).into_iter().filter(|p| !protected(p)) {
        let name = lower_name(&path);
        let documents = DOCUMENT_NAMES.contains(&name.as_str());
        if documents {
            found.extend(visible_folders(&path).into_iter().filter(|p| PROJECT_NAMES.contains(&lower_name(p).as_str()) && !skip(p)).map(|p| (summary(p), true)));
        }
        if skip(&path) { continue; }
        let folder = summary(path);
        let projects = PROJECT_NAMES.contains(&name.as_str()) || folder.own || folder.repos > 0;
        if projects || documents { found.push((folder, projects)); }
    }
    found.sort_by_key(|(folder, likely)| (Reverse(*likely), Reverse(folder.repos), folder.path.clone()));
    found
}

/// O caminho para ler, com `~` no lugar de `home`.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(inside) if inside.as_os_str().is_empty() => "~".into(),
        Ok(inside) => format!("~{MAIN_SEPARATOR}{}", inside.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Uma pasta como a página "Pastas de projetos" a mostra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectFolder {
    /// O texto gravado no `scan_roots`: é por ele que a pasta sai da lista.
    pub entry: String,
    pub path: String,
    /// O caminho para ler, com `~` no lugar da home do servidor.
    pub shown: String,
    pub name: String,
    pub exists: bool,
    pub folders: usize,
    pub repos: usize,
    pub own: bool,
    pub unreadable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectFolders { pub listed: Vec<ProjectFolder>, pub found: Vec<ProjectFolder> }

impl ProjectFolder {
    /// `home` já no caminho real, como `folder`.
    pub fn new(entry: Option<&str>, folder: Summary, home: &Path) -> Self {
        let path = folder.path.to_string_lossy().into_owned();
        Self {
            entry: entry.map_or_else(|| path.clone(), str::to_owned),
            name: folder.path.file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
            exists: folder.path.is_dir(), folders: folder.folders, repos: folder.repos, own: folder.own, unreadable: folder.unreadable,
            shown: shown(&folder.path, home), path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectFolder, Summary, default_roots, main_root, suggestions, summary};
    use std::path::Path;

    fn home(folders: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for folder in folders { std::fs::create_dir_all(dir.path().join(folder)).unwrap(); }
        dir
    }

    fn names(home: &Path, list: &[(Summary, bool)]) -> Vec<(String, bool)> {
        list.iter().map(|(f, likely)| (f.path.strip_prefix(home).unwrap().to_string_lossy().replace('\\', "/"), *likely)).collect()
    }

    #[test]
    fn project_folders_come_first_and_the_rest_of_the_home_stays_out() {
        let home = home(&["Projetos/site/.git", "Projetos/api/.git", "Projetos/notas", "Clientes/loja/.git", "Downloads/fotos", ".cache/x/.git", "hangar/.git"]);
        let list = suggestions(home.path(), |path| path == home.path().join("hangar"));
        assert_eq!(names(home.path(), &list), vec![("Projetos".into(), true), ("Clientes".into(), true)]);
        assert_eq!((list[0].0.folders, list[0].0.repos), (3, 2));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn documents_is_not_a_likely_one_and_a_project_folder_inside_it_is_found() {
        let home = home(&["Documentos/GitHub/app/.git", "Documentos/contas"]);
        assert_eq!(names(home.path(), &suggestions(home.path(), |_| false)), vec![("Documentos/GitHub".into(), true), ("Documentos".into(), false)]);
        let listed = suggestions(home.path(), |path| path.ends_with("Documentos"));
        assert_eq!(names(home.path(), &listed), vec![("Documentos/GitHub".into(), true)], "Documentos já na lista não esconde a de dentro");
    }

    #[cfg(not(windows))]
    #[test]
    fn the_default_list_only_has_folders_that_exist() {
        assert_eq!(default_roots(home(&["Projetos"]).path()), "");
        assert_eq!(default_roots(home(&["sistemas"]).path()), "~/sistemas");
        assert_eq!(default_roots(home(&["pessoal", "sistemas"]).path()), "~/pessoal,~/sistemas");
    }

    #[test]
    fn the_main_root_is_the_one_named_like_projects() {
        let main = |roots: &[&str]| main_root(&roots.iter().map(|root| (*root).to_owned()).collect::<Vec<_>>()).cloned();
        assert_eq!(main(&["/h/sistemas", "/h/Projetos", "/h/x"]).as_deref(), Some("/h/Projetos"));
        assert_eq!(main(&["/h/x", "/h/y"]).as_deref(), Some("/h/x"));
        assert_eq!(main(&[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_the_system_refuses_to_read_is_not_an_empty_one() {
        use std::os::unix::fs::PermissionsExt;
        let home = home(&["fechada/site", "aberta"]);
        let closed = home.path().join("fechada");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        // O root lê mesmo sem permissão: ali a pasta conta o que tem.
        let refused = std::fs::read_dir(&closed).is_err();
        let read = summary(closed.clone());
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!((read.unreadable, read.folders), (refused, usize::from(!refused)));
        assert!(!summary(home.path().join("aberta")).unreadable);
        assert!(!summary(home.path().join("sumiu")).unreadable);
    }

    #[test]
    fn a_folder_that_is_gone_keeps_the_saved_text_and_says_so() {
        let home = home(&["Projetos/site/.git"]);
        let gone = ProjectFolder::new(Some("~/sumiu"), summary(home.path().join("sumiu")), home.path());
        assert_eq!((gone.entry.as_str(), gone.name.as_str(), gone.exists), ("~/sumiu", "sumiu", false));
        assert_eq!(gone.shown, format!("~{}sumiu", std::path::MAIN_SEPARATOR));
        let found = ProjectFolder::new(None, summary(home.path().join("Projetos")), home.path());
        assert_eq!((found.entry == found.path, found.exists, found.folders, found.repos), (true, true, 1, 1));
    }
}
