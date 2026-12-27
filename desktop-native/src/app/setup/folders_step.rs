//! A etapa "Suas pastas": acha as pastas de projeto deste computador e diz ao servidor quais mostrar na nova conversa.
use super::*;
use super::flow::{self, Screen, Status, StepOutcome};
use super::screens::{muted_line, pill_outline, step_row, step_text};
use super::wizard::SetupWizard;
use crate::api::{Api, Failure};
use std::cmp::Reverse;
use std::path::Path;

/// Nomes que quase sempre guardam projetos, em minúsculas.
const PROJECT_NAMES: [&str; 18] = ["projetos", "projects", "projeto", "project", "dev", "code", "codigo", "código", "src", "source", "repos", "git", "github",
    "workspace", "sistemas", "work", "trabalho", "developer"];
const DOCUMENT_NAMES: [&str; 2] = ["documentos", "documents"];
/// Pastas que o macOS só deixa ler depois de perguntar à pessoa: a sugestão não vale um pedido de permissão.
const MAC_PROTECTED: [&str; 3] = ["documents", "desktop", "downloads"];
const MAX_FOLDERS: usize = 6;
/// Numa pasta enorme a contagem é só uma dica.
const MAX_ENTRIES: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Folder {
    pub(super) path: PathBuf,
    folders: usize,
    repos: usize,
    /// A própria pasta é um projeto.
    own: bool,
    pub(super) on: bool,
    /// O servidor já a mostra: fica marcada, e tirar é em Pastas mapeadas.
    listed: bool,
}

#[derive(Default)]
pub(super) enum Listing { #[default] Idle, Reading, Ready(Vec<Folder>), Failed(String) }

/// O estado da etapa.
#[derive(Default)]
pub(super) struct Folders { pub(super) list: Listing, pub(super) saving: bool, error: Option<String> }

impl Folders {
    /// Há pasta marcada e nada em voo.
    pub(super) fn ready(&self) -> bool { !self.saving && matches!(&self.list, Listing::Ready(list) if list.iter().any(|f| f.on)) }
}

fn visible_folders(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().take(MAX_ENTRIES)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')).map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

fn lower_name(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default() }

fn read_folder(path: PathBuf, on: bool) -> Folder {
    let inside = visible_folders(&path);
    let repos = inside.iter().filter(|p| p.join(".git").exists()).count();
    Folder { own: path.join(".git").exists(), folders: inside.len(), repos, path, on, listed: false }
}

/// As pastas da home que parecem guardar projetos, já marcadas, e Documentos, para marcar à mão. `install`: a cópia do
/// próprio Hangar, que não é projeto da pessoa.
fn suggestions(home: &Path, install: &Path) -> Vec<Folder> {
    let protected = |path: &Path| cfg!(target_os = "macos") && MAC_PROTECTED.contains(&lower_name(path).as_str());
    let mut found = Vec::new();
    for path in visible_folders(home).into_iter().filter(|p| p != install && !protected(p)) {
        let name = lower_name(&path);
        let documents = DOCUMENT_NAMES.contains(&name.as_str());
        if documents {
            found.extend(visible_folders(&path).into_iter().filter(|p| PROJECT_NAMES.contains(&lower_name(p).as_str())).map(|p| read_folder(p, true)));
        }
        let folder = read_folder(path, false);
        let projects = PROJECT_NAMES.contains(&name.as_str()) || folder.own || folder.repos > 0;
        if projects || documents { found.push(Folder { on: projects, ..folder }); }
    }
    found.sort_by_key(|f| (Reverse(f.on), Reverse(f.repos), f.path.clone()));
    found.truncate(MAX_FOLDERS);
    found
}

/// As que o servidor já mostra vêm na frente, marcadas e travadas.
fn with_listed(found: Vec<Folder>, listed: Vec<Folder>) -> Vec<Folder> {
    let rest = found.into_iter().filter(|f| !listed.iter().any(|l| l.path == f.path)).collect::<Vec<_>>();
    listed.into_iter().map(|f| Folder { on: true, listed: true, ..f }).chain(rest).collect()
}

fn short(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(inside) if inside.as_os_str().is_empty() => "~".into(),
        Some(inside) => format!("~{}{}", std::path::MAIN_SEPARATOR, inside.display()),
        None => path.display().to_string(),
    }
}

fn detail(folder: &Folder) -> String {
    let count = match folder.folders { _ if folder.own => tr("setup_folders_own"), 0 => tr("setup_folders_empty"), 1 => tr("setup_folders_one"),
        n => tr("setup_folders_many").replace("{n}", &n.to_string()) };
    let git = if folder.own || folder.repos == 0 { String::new() } else { tr("setup_folders_git").replace("{n}", &folder.repos.to_string()) };
    format!("{} · {count}{git}", short(&folder.path))
}

fn folder_badge() -> Div {
    div().size(px(40.)).flex_shrink_0().rounded(px(10.)).bg(theme::raised()).flex().items_center().justify_center()
        .child(chrome::small_icon(IconName::Folder, 20., theme::text()))
}

async fn listed_roots(api: &Api) -> Result<Vec<PathBuf>, String> {
    let roots = api.server_read(&["fs", "roots"], &[], 15).await.map_err(|e| Hangar::fetch_failure(&e))?;
    let roots = roots.as_array().ok_or_else(|| tr("invalid_response"))?;
    Ok(roots.iter().filter_map(|root| root["path"].as_str()).map(PathBuf::from).collect())
}

/// Grava uma por vez, na ordem da tela, e devolve o que entrou, no caminho que o servidor lista, com a primeira recusa.
async fn add_roots(api: Api, wanted: Vec<PathBuf>) -> (Vec<(PathBuf, String)>, Option<String>) {
    let mut added = Vec::new();
    for path in wanted {
        let typed = path.to_string_lossy().into_owned();
        match folder_picker::send_root(&api, &typed).await {
            Ok(listed) => added.push((path, listed.unwrap_or(typed))),
            Err(Failure { status: Some(409), .. }) => added.push((path, typed)),
            Err(failure) => return (added, Some(folder_picker::add_root_failure(&failure))),
        }
    }
    (added, None)
}

impl SetupWizard {
    /// Procura uma vez por instalação; a que falhou volta pelo botão.
    pub(super) fn want_folders(&mut self, cx: &mut Context<Self>) {
        if self.viewing == Screen::Folders && self.finished && matches!(self.folder.list, Listing::Idle) { self.load_folders(cx); }
    }

    fn load_folders(&mut self, cx: &mut Context<Self>) {
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.folder.list = Listing::Failed(why); return cx.notify(); }
        };
        self.folder.list = Listing::Reading;
        let (install, generation) = (self.dest.clone(), self.run_gen);
        self.on_runtime(async move {
            let listed = listed_roots(&api).await?;
            tokio::task::spawn_blocking(move || {
                let found = std::env::home_dir().map(|home| suggestions(&home, &install)).unwrap_or_default();
                with_listed(found, listed.into_iter().map(|path| read_folder(path, true)).collect())
            }).await.map_err(|e| e.to_string())
        }, cx, move |w, list, cx| {
            if w.run_gen != generation { return; }
            w.folder.list = match list { Ok(list) => Listing::Ready(list), Err(why) => Listing::Failed(why) };
            cx.notify();
        });
        cx.notify();
    }

    fn toggle_folder(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.folder.saving { return; }
        if let Listing::Ready(list) = &mut self.folder.list && let Some(folder) = list.get_mut(ix).filter(|f| !f.listed) { folder.on = !folder.on; }
        self.folder.error = None;
        cx.notify();
    }

    fn browse_folder(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            let chosen = match prompt.await {
                Ok(Ok(paths)) => Ok(paths.unwrap_or_default()),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err(tr("picker_failed")),
            };
            let read = match chosen {
                Ok(paths) => Ok(cx.background_executor().spawn(async move { paths.into_iter().map(|p| read_folder(p, true)).collect::<Vec<_>>() }).await),
                Err(why) => Err(why),
            };
            let _ = this.update(cx, |w, cx| {
                w.folder.error = None;
                match (read, &mut w.folder.list) {
                    (Ok(new), Listing::Ready(list)) => for folder in new {
                        match list.iter_mut().find(|f| f.path == folder.path) { Some(known) => known.on = true, None => list.push(folder) }
                    },
                    (Err(why), _) => w.folder.error = Some(why),
                    _ => {}
                }
                cx.notify();
            });
        }).detach();
    }

    /// Continuar: grava as marcadas e só então segue; a recusa fica na tela, com o que já entrou travado.
    pub(super) fn save_folders(&mut self, cx: &mut Context<Self>) {
        if !self.folder.ready() { return; }
        let Listing::Ready(list) = &self.folder.list else { return };
        let wanted: Vec<PathBuf> = list.iter().filter(|f| f.on && !f.listed).map(|f| f.path.clone()).collect();
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.folder.error = Some(why); return cx.notify(); }
        };
        if wanted.is_empty() { return self.folders_done(None, cx); }
        (self.folder.saving, self.folder.error) = (true, None);
        let generation = self.run_gen;
        self.on_runtime(add_roots(api, wanted), cx, move |w, (added, error), cx| {
            if w.run_gen != generation { return; }
            w.folder.saving = false;
            if let Listing::Ready(list) = &mut w.folder.list {
                for folder in list.iter_mut().filter(|f| added.iter().any(|(path, _)| *path == f.path)) { folder.listed = true; }
            }
            match error {
                None => w.folders_done(added.into_iter().next().map(|(_, listed)| listed), cx),
                Some(why) => { w.folder.error = Some(why); cx.notify(); }
            }
        });
        cx.notify();
    }

    /// `first`: a pasta em que a nova conversa abre.
    fn folders_done(&mut self, first: Option<String>, cx: &mut Context<Self>) {
        self.folders = Some(StepOutcome::Done);
        if let Some(first) = first { let _ = self.hangar.update(cx, |hangar, cx| hangar.open_new_root(first, cx)); }
        // Quem já saiu da etapa enquanto gravava fica onde está.
        if self.viewing == Screen::Folders { self.go(flow::next(flow::screens(self.access), Screen::Folders), cx); } else { cx.notify(); }
    }

    fn folder_row(&self, ix: usize, folder: &Folder, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = folder.path.file_name().map_or_else(|| folder.path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let line = if folder.listed { format!("{} · {}", detail(folder), tr("setup_folders_listed")) } else { detail(folder) };
        let locked = folder.listed || self.folder.saving;
        step_row(SharedString::from(format!("setup-folder-{ix}")), folder.on)
            .when(!locked, |el| el.cursor_pointer().hover(|s| s.bg(theme::hover())).on_click(cx.listener(move |w, _, _, cx| w.toggle_folder(ix, cx))))
            // O clique na caixa não pode valer duas vezes, uma nela e outra na linha.
            .child(div().id(("setup-folder-box", ix)).on_click(|_, _, cx| cx.stop_propagation())
                .child(Checkbox::new(("setup-folder-check", ix)).checked(folder.on).disabled(locked).accessibility_label(format!("{name}: {line}"))
                    .on_change(cx.listener(move |w, _: &bool, _, cx| w.toggle_folder(ix, cx)))))
            .child(folder_badge())
            .child(step_text(name, line))
    }

    pub(super) fn render_folders(&self, cx: &mut Context<Self>) -> Div {
        let body = div().max_w(px(760.)).flex().flex_col().gap(px(14.));
        if flow::status(Screen::Folders, &self.view()) == Status::Pending {
            return body.child(muted_line("setup-folders-pending", false, tr("setup_folders_pending")));
        }
        let error = |text: String| div().id("setup-folders-error").role(Role::Alert).text_sm().text_color(theme::danger_text()).whitespace_normal().child(text);
        let list = match &self.folder.list {
            Listing::Idle | Listing::Reading => return body.child(muted_line("setup-folders-reading", true, tr("setup_folders_reading"))),
            Listing::Failed(why) => return body.child(error(why.clone())).child(div().child(pill_outline("setup-folders-retry", tr("retry"), cx).small()
                .on_click(cx.listener(|w, _, _, cx| w.load_folders(cx))))),
            Listing::Ready(list) => list,
        };
        let mut rows: Vec<Stateful<Div>> = list.iter().enumerate().map(|(ix, folder)| self.folder_row(ix, folder, cx)).collect();
        let other = Button::new("setup-folder-other").ghost().w_full().h_auto().p_0().disabled(self.folder.saving).accessibility_label(tr("setup_folders_other"))
            .child(step_row("setup-folder-other-row".into(), false).w_full()
                .child(div().w(px(18.)).flex().justify_center().child(chrome::small_icon(IconName::Plus, 18., theme::muted())))
                .child(folder_badge())
                .child(step_text(tr("setup_folders_other"), tr("setup_folders_other_hint")).items_start()))
            .on_click(cx.listener(|w, _, _, cx| w.browse_folder(cx)));
        rows.push(div().id("setup-folder-other-slot").child(other));
        body.when(list.is_empty(), |el| el.child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("setup_folders_none"))))
            .child(div().flex().flex_col().gap(px(10.)).children(rows))
            .children(self.folder.error.clone().map(error))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("setup_folders_later_hint")))
    }
}

#[cfg(test)]
mod tests {
    use super::{Folder, suggestions, with_listed};
    use std::path::{Path, PathBuf};

    struct Home(PathBuf);
    impl Home {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hangar-folders-step-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn with(self, folders: &[&str]) -> Self {
            for folder in folders { std::fs::create_dir_all(self.0.join(folder)).unwrap(); }
            self
        }
    }
    impl Drop for Home { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    fn names(home: &Path, list: &[Folder]) -> Vec<(String, bool)> {
        list.iter().map(|f| (f.path.strip_prefix(home).unwrap().to_string_lossy().replace('\\', "/"), f.on)).collect()
    }

    #[test]
    fn project_folders_come_marked_and_the_rest_of_the_home_stays_out() {
        let home = Home::new("found").with(&["Projetos/site/.git", "Projetos/api/.git", "Projetos/notas", "Clientes/loja/.git", "Downloads/fotos", ".cache/x/.git",
            "hangar/.git"]);
        let list = suggestions(&home.0, &home.0.join("hangar"));
        assert_eq!(names(&home.0, &list), vec![("Projetos".into(), true), ("Clientes".into(), true)]);
        assert_eq!((list[0].folders, list[0].repos), (3, 2));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn documents_is_offered_unmarked_and_a_project_folder_inside_it_is_found() {
        let home = Home::new("documents").with(&["Documentos/GitHub/app/.git", "Documentos/contas"]);
        let list = suggestions(&home.0, Path::new("/nada"));
        assert_eq!(names(&home.0, &list), vec![("Documentos/GitHub".into(), true), ("Documentos".into(), false)]);
    }

    #[test]
    fn what_the_server_already_shows_comes_first_and_is_not_repeated() {
        let folder = |path: &str, on| Folder { path: path.into(), folders: 0, repos: 0, own: false, on, listed: false };
        let list = with_listed(vec![folder("/h/a", true), folder("/h/b", false)], vec![folder("/h/b", false)]);
        assert_eq!(list.iter().map(|f| (f.path.to_str().unwrap(), f.on, f.listed)).collect::<Vec<_>>(), vec![("/h/b", true, true), ("/h/a", true, false)]);
    }
}
