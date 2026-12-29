//! "Pastas de projetos" da aba Projetos: a faixa com as pastas escolhidas na máquina que sonha, o seletor que acrescenta uma
//! e o cartão dos projetos que ficam fora delas. Sem pasta escolhida, ninguém fica fora.
use super::*;
use super::super::memory_dream as mem;
use super::super::page_kit::{Look, press, s2};
use super::detail::small;
use super::parts::{names_line, panel, ruled};
use super::projects::folder_line;
use crate::app::{folder_dialog::FolderAsk, folder_picker::folder_key};

/// Quantos nomes a linha de "Fora destas pastas" mostra.
const OUTSIDE_NAMES: usize = 3;

/// A lista principal e os de fora: projeto ligado fica na principal mesmo fora das pastas.
pub(super) fn split_outside(projects: &[mem::Project]) -> (Vec<&mem::Project>, Vec<&mem::Project>) {
    projects.iter().partition(|p| !p.outside || p.enabled)
}

/// Quantos projetos moram na pasta escolhida.
fn folder_count(projects: &[mem::Project], folder: &str) -> usize {
    projects.iter().filter(|p| p.folder.as_deref() == Some(folder)).count()
}

/// O que fazer com a pasta escolhida no seletor.
#[derive(Debug, PartialEq)]
enum Pick {
    Save(Vec<String>),
    AlreadyThere,
    /// Não se sabe mais a lista gravada: mandar só a nova apagaria as outras.
    Unknown,
}

/// `folders`: a lista gravada; a nova entra no fim.
fn with_folder(folders: Option<&[String]>, path: &str) -> Pick {
    let Some(folders) = folders else { return Pick::Unknown };
    let key = folder_key(path);
    if folders.iter().any(|f| folder_key(f) == key) { return Pick::AlreadyThere; }
    Pick::Save(folders.iter().cloned().chain([path.to_owned()]).collect())
}

impl Hangar {
    /// A faixa das pastas, uma ficha por pasta; servidor que não as guarda não a mostra.
    pub(super) fn render_dream_folders(&self, dream: &Entity<DreamPage>, status: &mem::Status, cx: &mut Context<Self>) -> Option<Div> {
        let d = dream.read(cx);
        let folders = d.config()?.project_folders.clone()?;
        let off = d.busy.contains("config") || d.busy.contains(mem::NEW_PROJECTS);
        let chips = folders.iter().map(|folder| {
            let (name, count) = (folder_line(folder), folder_count(&status.projects, folder));
            let spoken = if count == 1 { tr_shared("dream_folders_count_one", &[("folder", &name)]) }
                else { tr_shared("dream_folders_count", &[("folder", &name), ("n", &count.to_string())]) };
            let (dream, rest) = (dream.clone(), folders.iter().filter(|f| *f != folder).cloned().collect::<Vec<_>>());
            let remove = press(SharedString::from(format!("memory-dream-folder-x-{folder}")), Look::Ghost).size(px(24.)).p_0().border_0()
                .accessibility_label(tr_shared("dream_folders_remove_label", &[("folder", &name)])).disabled(off).when(off, |el| el.opacity(0.45)).child("×")
                .on_click(cx.listener(move |this, _, window, cx| this.change_dream_folders(&dream, rest.clone(), window, cx)));
            div().id(SharedString::from(format!("memory-dream-folder-{folder}"))).role(Role::Group).aria_label(spoken)
                .flex().items_center().gap(px(8.)).h(px(32.)).max_w_full().pl(px(12.)).pr(px(4.)).rounded(px(8.)).bg(s2()).border_1().border_color(theme::border_strong())
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr_shared("dream_folders_keep", &[])).build(window, cx))
                // O fim do caminho é o que separa as pastas: corta no começo.
                .child(div().min_w_0().max_w(px(360.)).overflow_hidden().whitespace_nowrap().text_ellipsis_start().text_size(px(13.)).text_color(theme::text()).child(name))
                .child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(count.to_string()))
                .child(remove)
        }).collect::<Vec<_>>();
        let none = folders.is_empty().then(|| div().text_size(px(12.5)).text_color(theme::muted()).child(tr_shared("dream_folders_none", &[])));
        let add_dream = dream.clone();
        let add = small("memory-dream-folder-add", Look::Plain).disabled(off).when(off, |el| el.opacity(0.45)).child(tr_shared("dream_folders_add", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.open_dream_folder_dialog(&add_dream, window, cx)));
        Some(panel().child(div().flex().flex_wrap().items_center().gap(px(10.)).px(px(16.)).py(px(11.))
            .child(div().mr(px(6.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr_shared("dream_folders_title", &[])))
            .children(none).children(chips).child(add)))
    }

    /// "Fora destas pastas": os primeiros nomes e o botão que abre as linhas ali mesmo.
    pub(super) fn render_outside_projects(&self, outside: &[&mem::Project], rows: Vec<Div>, cx: &mut Context<Self>) -> Div {
        let open = self.settings_ui.memory_page.dream.outside;
        let sub = if open { tr_shared("dream_folders_outside_foot", &[]) } else {
            let names: Vec<&str> = outside.iter().map(|p| p.name.as_str()).collect();
            names_line(&names, names.len(), OUTSIDE_NAMES)
        };
        let label = if open { tr("show_less") } else { tr_shared("dream_folders_outside_show", &[("n", &outside.len().to_string())]) };
        panel().child(div().flex().items_center().gap(px(14.)).px(px(16.)).py(px(11.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr_shared("dream_folders_outside", &[])))
                .child(div().whitespace_normal().text_size(px(12.5)).text_color(theme::muted()).child(sub)))
            .child(small("memory-dream-outside", Look::Plain).child(label).on_click(cx.listener(move |this, _, _, cx| {
                this.settings_ui.memory_page.dream.outside = !open;
                cx.notify();
            }))))
            .children(rows.into_iter().map(ruled))
    }

    fn change_dream_folders(&mut self, dream: &Entity<DreamPage>, folders: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.memory_dream_change(dream, "config", tr_shared("dream_folders_saved", &[]), window, cx,
            move |d, window, cx| d.save_folders(folders, window, cx));
    }

    fn open_dream_folder_dialog(&mut self, dream: &Entity<DreamPage>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = dream.read(cx).dreamer() else { return };
        let (dream, opened) = (dream.clone(), api.identity());
        let ask = FolderAsk { title: tr_shared("dream_folders_add", &[]), hint: tr_shared("dream_folders_hint", &[]), machine: dream.read(cx).dreamer_label() };
        self.open_folder_dialog(api, ask, window, cx, move |this, path, window, cx| {
            let d = dream.read(cx);
            // A máquina que sonha pode ter saído do ar com o seletor aberto: aí a configuração à mão é a de outra.
            let folders = d.config().filter(|_| d.dreamer().is_some_and(|api| api.identity() == opened)).and_then(|c| c.project_folders.as_deref());
            match with_folder(folders, &path) {
                Pick::Save(folders) => this.change_dream_folders(&dream, folders, window, cx),
                Pick::AlreadyThere => {}
                Pick::Unknown => this.memory_page_toast(tr("memory_page_not_saved_toast"), cx),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Pick, folder_count, split_outside, with_folder};
    use super::super::super::memory_dream::Project;

    fn project(name: &str, enabled: bool, extra: serde_json::Value) -> Project {
        let mut body = serde_json::json!({"id": name, "name": name, "enabled": enabled, "mode": "key",
            "last_dream_at": null, "last_run_id": null, "last_error": null});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(body).unwrap()
    }

    fn names(projects: &[&Project]) -> Vec<String> { projects.iter().map(|p| p.name.clone()).collect() }

    #[test]
    fn a_project_that_dreams_stays_in_the_main_list_even_outside_the_folders() {
        let all = [
            project("hangar", false, serde_json::json!({"folder": "/srv/a", "outside": false})),
            project("portal", false, serde_json::json!({"folder": null, "outside": true})),
            project("laudo", true, serde_json::json!({"folder": null, "outside": true})),
        ];
        let (main, outside) = split_outside(&all);
        assert_eq!((names(&main), names(&outside)), (vec!["hangar".to_owned(), "laudo".to_owned()], vec!["portal".to_owned()]));
    }

    #[test]
    fn an_older_server_leaves_nobody_outside() {
        let all = [project("hangar", false, serde_json::json!({})), project("portal", true, serde_json::json!({}))];
        let (main, outside) = split_outside(&all);
        assert_eq!((main.len(), outside.len()), (2, 0));
        assert_eq!(folder_count(&all, "/srv/a"), 0);
    }

    #[test]
    fn each_folder_counts_only_its_projects() {
        let all = [
            project("a", false, serde_json::json!({"folder": "/srv/a"})),
            project("b", true, serde_json::json!({"folder": "/srv/a"})),
            project("c", false, serde_json::json!({"folder": "/srv/ab"})),
            project("d", false, serde_json::json!({"folder": null, "outside": true})),
        ];
        assert_eq!((folder_count(&all, "/srv/a"), folder_count(&all, "/srv/ab")), (2, 1));
    }

    #[test]
    fn a_folder_already_chosen_is_not_added_again() {
        let chosen = ["/srv/a".to_owned()];
        assert_eq!(with_folder(Some(&chosen), "/srv/a/"), Pick::AlreadyThere);
        assert_eq!(with_folder(Some(&chosen), "/srv/a/b"), Pick::Save(vec!["/srv/a".to_owned(), "/srv/a/b".to_owned()]));
        assert_eq!(with_folder(Some(&[]), "/srv/a"), Pick::Save(vec!["/srv/a".to_owned()]));
    }

    #[test]
    fn without_the_saved_list_the_new_folder_does_not_replace_it() {
        assert_eq!(with_folder(None, "/srv/a"), Pick::Unknown);
    }
}
