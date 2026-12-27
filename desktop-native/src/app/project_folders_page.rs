//! Pastas de projetos: as que a nova conversa lista, as que sumiram do disco e as achadas no computador do servidor.
use super::*;
use super::device::Remote;
use super::settings::{Page, PageHeader, SettingsPage, settings_alert_banner};
use crate::motion;
use hangar_workspace::project_folders::{ProjectFolder, ProjectFolders};

const LEAVE: Duration = Duration::from_millis(340);
const ENTER: Duration = Duration::from_millis(2000);
const CARD_HEIGHT: f32 = 64.;
const CARD_GAP: f32 = 8.;

#[derive(Default)]
pub(super) struct FoldersPage {
    connection: u64,
    load: Remote<ProjectFolders>,
    /// A pasta com pedido em voo, até a lista relida chegar: o caminho ao entrar, o texto gravado ao sair.
    busy: Option<String>,
    choosing: bool,
    error: Option<String>,
    /// O campo do endereço, quando aberto.
    typed: Option<(Entity<InputState>, Subscription)>,
    /// A que acabou de entrar leva a borda acesa, que some.
    entered: Option<String>,
    leaving: Option<String>,
    /// O servidor já respondeu ao pedido: a próxima leitura traz a lista com ele. Reabrir a página lê sem encerrar o pedido em voo.
    settled: bool,
}

pub(super) enum FoldersReply {
    Read(u64, Result<ProjectFolders, String>),
    Added(Result<String, String>),
    Removed(String, Result<(), String>),
}

/// O que há dentro de uma pasta: "4 pastas, 3 com git".
pub(super) fn contents(folders: usize, repos: usize, own: bool) -> String {
    if own { return tr("setup_folders_own"); }
    let count = match folders { 0 => tr("setup_folders_empty"), 1 => tr("setup_folders_one"), n => tr("setup_folders_many").replace("{n}", &n.to_string()) };
    if repos == 0 { count } else { count + &tr("setup_folders_git").replace("{n}", &repos.to_string()) }
}

/// A segunda linha do cartão. `place`: a outra máquina, quando a pasta não é deste computador.
fn detail(folder: &ProjectFolder, place: Option<&str>) -> String {
    let text = match place {
        _ if folder.exists => contents(folder.folders, folder.repos, folder.own),
        None => tr("project_folders_missing"),
        Some(place) => tr("project_folders_missing_on").replace("{maquina}", place),
    };
    format!("{} · {text}", folder.shown)
}

fn failure(error: &Failure) -> String {
    // 404 e 405: o servidor de antes destas rotas.
    if matches!(error.status, Some(404 | 405)) { tr("create_add_root_old_server") } else { Hangar::fetch_failure(error) }
}

impl Hangar {
    pub(super) fn project_folders_opened(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.folders_page;
        // Outra conexão: lista, campo e pedidos eram da máquina anterior.
        if page.connection != self.connection {
            page.load.reset();
            (page.connection, page.busy, page.typed, page.error) = (self.connection, None, None, None);
        }
        page.entered = None;
        self.load_project_folders(cx);
    }

    fn load_project_folders(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.folders_page.load.start();
        self.send_project_folders(async move {
            FoldersReply::Read(seq, api.server_read(&["fs", "project-folders"], &[], 30).await.map_err(|error| failure(&error))
                .and_then(|value| serde_json::from_value(value).map_err(|_| tr("invalid_response"))))
        });
        cx.notify();
    }

    fn send_project_folders(&self, reply: impl Future<Output = FoldersReply> + Send + 'static) {
        let (tx, connection) = (self.tx.clone(), self.connection);
        self.runtime.spawn(async move {
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::ProjectFolders(connection, reply.await) }).await;
        });
    }

    fn add_project_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let path = path.trim().to_owned();
        if self.folders_page.busy.is_some() || path.is_empty() { return; }
        (self.folders_page.busy, self.folders_page.error) = (Some(path.clone()), None);
        self.send_project_folders(async move {
            FoldersReply::Added(folder_picker::send_root(&api, &path).await.map_err(|error| folder_picker::add_root_failure(&error))
                .and_then(|listed| listed.ok_or_else(|| tr("invalid_response"))))
        });
        cx.notify();
    }

    fn remove_project_folder(&mut self, entry: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.folders_page.busy.is_some() { return; }
        (self.folders_page.busy, self.folders_page.error) = (Some(entry.clone()), None);
        self.send_project_folders(async move {
            let removed = api.server_send_query(reqwest::Method::DELETE, &["fs", "roots"], &[("entry", &entry)], None, 20).await;
            FoldersReply::Removed(entry, removed.map(drop).map_err(|error| failure(&error)))
        });
        cx.notify();
    }

    pub(super) fn receive_project_folders(&mut self, connection: u64, reply: FoldersReply, window: &mut Window, cx: &mut Context<Self>) {
        let page = &mut self.folders_page;
        if connection != self.connection || page.connection != connection { return; }
        match reply {
            FoldersReply::Read(seq, list) => if page.load.finish(seq, list) && std::mem::take(&mut page.settled) { (page.busy, page.leaving) = (None, None); },
            FoldersReply::Added(Ok(path)) => {
                (page.entered, page.typed, page.settled) = (Some(path), None, true);
                self.load_project_folders(cx);
                self.reload_new_chat_roots(cx);
            }
            FoldersReply::Removed(entry, Ok(())) => {
                (page.leaving, page.entered, page.settled) = (Some(entry), None, true);
                self.reload_new_chat_roots(cx);
                let wait = if cx.reduce_motion() { Duration::ZERO } else { LEAVE };
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| if this.connection == connection { this.load_project_folders(cx) });
                }).detach();
            }
            FoldersReply::Added(Err(why)) | FoldersReply::Removed(_, Err(why)) => (page.busy, page.error) = (None, Some(why)),
        }
        cx.notify();
    }

    /// Neste computador abre o seletor do sistema; noutra máquina ele mostraria as pastas erradas, e a pessoa digita o endereço.
    fn choose_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.api.as_ref().is_some_and(Api::is_loopback) { return self.type_project_folder(window, cx); }
        if self.folders_page.choosing || self.folders_page.busy.is_some() { return; }
        (self.folders_page.choosing, self.folders_page.error) = (true, None);
        let connection = self.connection;
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.folders_page.choosing = false;
                // Trocou de servidor com o seletor aberto: a pasta era para a lista do anterior.
                if this.connection == connection {
                    match chosen {
                        Ok(Ok(paths)) => if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                            this.add_project_folder(path.to_string_lossy().into_owned(), cx);
                        },
                        Ok(Err(error)) => this.folders_page.error = Some(error.to_string()),
                        Err(_) => this.folders_page.error = Some(tr("picker_failed")),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn type_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folders_page.typed.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("server_root_placeholder")));
            let subscription = cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => { let path = input.read(cx).value().to_string(); this.add_project_folder(path, cx) }
                InputEvent::Change => { this.folders_page.error = None; cx.notify() }
                _ => {}
            });
            self.folders_page.typed = Some((input, subscription));
        }
        if let Some((input, _)) = &self.folders_page.typed { input.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    fn project_folder_card(&self, folder: &ProjectFolder, listed: bool, place: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.folders_page;
        let key = if listed { &folder.entry } else { &folder.path };
        let (loading, off) = (page.busy.as_ref() == Some(key), page.busy.is_some());
        let missing = !folder.exists;
        let (fill, line, ink) = theme::alert_surface(theme::Alert::Warning);
        let border = if missing { line } else { theme::settings_card_border() };
        let icon = if missing { IconName::TriangleAlert } else if listed { IconName::Folder } else { IconName::FolderPlus };
        let id = SharedString::from(format!("project-folder-{}-{key}", if listed { "remove" } else { "add" }));
        let owned = key.clone();
        let button = Button::new(id.clone()).small().loading(loading).disabled(off);
        let button = if !listed {
            button.outline().icon(IconName::Plus).label(tr("server_root_add")).accessibility_label(format!("{}: {}", tr("server_root_add"), folder.name))
                .on_click(cx.listener(move |this, _, _, cx| this.add_project_folder(owned.clone(), cx)))
        } else {
            button.map(|el| if missing { el.outline() } else { el.ghost().icon(IconName::Close) })
                .label(tr("server_remove")).accessibility_label(tr("server_root_remove").replace("{p}", &folder.name))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_project_folder(owned.clone(), cx)))
        };
        let card = div().w_full().min_h(px(CARD_HEIGHT)).flex().items_center().gap(px(13.)).px(px(15.)).py(px(9.)).rounded(px(12.))
            .border_1().border_color(border).bg(if missing { fill } else { theme::boxed() })
            .child(div().size(px(38.)).flex_shrink_0().rounded(px(9.)).flex().items_center().justify_center()
                .bg(if missing { theme::warning().opacity(0.16) } else { theme::raised() })
                .child(chrome::small_icon(icon, 19., if missing { ink } else { theme::text() })))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                .child(div().truncate().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child(folder.name.clone()))
                .child(div().text_size(px(12.5)).text_color(if missing { ink } else { theme::muted() }).whitespace_normal().child(detail(folder, place))))
            .child(div().flex_shrink_0().child(button));
        if cx.reduce_motion() || !listed { return card.into_any_element(); }
        if page.leaving.as_ref() == Some(key) {
            return div().w_full().overflow_hidden().child(card)
                .with_animation(SharedString::from(format!("{id}-leave")), Animation::new(LEAVE).with_easing(motion::ease_out),
                    |el, t| el.h(px(CARD_HEIGHT * (1. - t))).mb(px(-CARD_GAP * t)).opacity(1. - t)).into_any_element();
        }
        if page.entered.as_ref() == Some(&folder.path) {
            let glow = Page::ProjectFolders.area().list_color();
            return card.with_animation(SharedString::from(format!("{id}-enter")), Animation::new(ENTER),
                move |el, t| el.opacity((t * 6.).min(1.)).border_color(border.blend(glow.opacity(0.8 * (1. - ((t - 0.4) / 0.6).max(0.)))))).into_any_element();
        }
        card.into_any_element()
    }

    pub(super) fn render_project_folders(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let header = PageHeader::new(Page::ProjectFolders.title()).lead(tr("project_folders_lead"));
        let body = div().flex().flex_col();
        let muted = |text: String| div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text);
        let Some(here) = self.api.as_ref().map(Api::is_loopback) else { return SettingsPage::new(header, body.child(muted(tr("settings_offline")))) };
        let page = &self.folders_page;
        let folders = match &page.load.value {
            Some(Ok(folders)) => folders,
            Some(Err(why)) if !page.load.loading => return SettingsPage::new(header, body.items_start().gap(px(10.))
                .child(settings_alert_banner(theme::Alert::Danger, why.clone()).id("project-folders-failed").role(Role::Alert))
                .child(Button::new("project-folders-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_project_folders(cx))))),
            _ => return SettingsPage::new(header, body.child(muted(tr("loading")).id("project-folders-loading").role(Role::Status))),
        };
        let place = (!here).then(|| self.settings_server_label(cx));
        let place = place.as_deref();
        let off = page.busy.is_some() || page.choosing;
        let add = Button::new("project-folders-add").icon(IconName::FolderPlus).label(tr("project_folders_add"))
            .custom(ButtonCustomVariant::new(cx).color(theme::text()).foreground(theme::background())
                .hover(theme::text().opacity(0.88)).active(theme::text().opacity(0.8)))
            .h(px(36.)).px(px(15.)).rounded(px(9.)).font_weight(FontWeight::SEMIBOLD).loading(page.choosing).disabled(off)
            .on_click(cx.listener(|this, _, window, cx| this.choose_project_folder(window, cx)));
        let section = |key: &str, text: String| self.mark(div().mb(px(9.)).ml(px(2.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted()).child(text), key);
        let cards = |list: &[ProjectFolder], listed: bool, cx: &mut Context<Self>| div().flex().flex_col().gap(px(CARD_GAP))
            .children(list.iter().map(|folder| self.project_folder_card(folder, listed, place, cx)).collect::<Vec<_>>());
        let found = match place {
            None => tr("project_folders_found"),
            Some(place) => tr("project_folders_found_on").replace("{maquina}", place),
        };
        let typed = match &page.typed {
            Some((input, _)) => div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().child(Input::new(input).font_family(theme::MONO).disabled(page.busy.is_some()).aria_label(tr("server_root_new"))))
                .child(Button::new("project-folders-type-add").outline().label(tr("server_root_add"))
                    .disabled(off || input.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some(path) = this.folders_page.typed.as_ref().map(|(input, _)| input.read(cx).value().to_string()) else { return };
                        this.add_project_folder(path, cx);
                    }))),
            None => div().flex().flex_wrap().items_center().gap(px(5.)).ml(px(2.)).text_size(px(13.)).text_color(theme::muted())
                .child(tr("project_folders_type_ask"))
                .child(Button::new("project-folders-type").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                        .hover(theme::hover()).active(theme::hover()))
                    .h_auto().px(px(3.)).child(div().text_size(px(13.)).underline().child(tr("project_folders_type")))
                    .on_click(cx.listener(|this, _, window, cx| this.type_project_folder(window, cx)))),
        };
        let body = body
            .children(page.error.clone().map(|why| settings_alert_banner(theme::Alert::Danger, why).mb(px(16.)).id("project-folders-error").role(Role::Alert)))
            .child(section("project_folders_listed", tr("project_folders_listed")))
            .child(if folders.listed.is_empty() { muted(tr("project_folders_none")).ml(px(2.)) } else { cards(&folders.listed, true, cx) })
            .when(!folders.found.is_empty(), |el| el.child(section("project_folders_found", found).mt(px(24.))).child(cards(&folders.found, false, cx)))
            .child(self.mark(typed.mt(px(20.)), "project_folders_type"));
        SettingsPage::new(header.action(add), body)
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectFolder, contents, detail};
    use crate::i18n::tr;

    fn folder(exists: bool) -> ProjectFolder {
        ProjectFolder { entry: "~/x".into(), path: "/h/x".into(), shown: "~/x".into(), name: "x".into(), exists, folders: 4, repos: 3, own: false }
    }

    #[test]
    fn a_missing_folder_says_so_instead_of_counting_what_is_inside() {
        assert!(detail(&folder(true), None).ends_with(&contents(4, 3, false)));
        assert!(detail(&folder(false), None).ends_with(&tr("project_folders_missing")));
        assert!(detail(&folder(false), Some("notebook")).contains("notebook"));
    }
}
