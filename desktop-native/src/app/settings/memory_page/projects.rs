//! A aba Projetos: "Todos os projetos" muda de uma vez o que o filtro e a busca deixam à vista, "Projetos novos" diz como
//! entra o projeto que aparecer depois, e a tabela mostra quem sonha, quem paga e o último sonho de cada um; a linha abre
//! com o motivo da falha e o que dá para fazer com o projeto. Com pastas escolhidas, a lista é só a delas e o resto fica num
//! cartão embaixo.
use super::*;
use super::super::memory_dream as mem;
use super::super::page_kit::{Day, Look, day_label, money, parse_local, s2, seg, seg_option, svg_icon, thousands, toggle_scaled, toggle_tri};
use super::detail::small;
use super::folders::split_outside;
use super::notes::search_field;
use super::parts::{dream_outdated, dream_ready, panel, quiet, rich, ruled, set_hint, stacked, status_missing};
use super::places::{home_short, shorten};
use super::settings::ICON_CHEVRON;
use chrono::Local;
use serde_json::json;

const ICON_CLOSED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M3 1l4 4-4 4"/></svg>"#;
/// Quantas linhas aparecem antes do "Mostrar mais".
const FIRST_ROWS: usize = 12;
/// O prefixo que o Sonho põe no id da memória do projeto.
const DREAM_ID: &str = "memory:";

// As larguras da tabela, iguais no cabeçalho e nas linhas.
const W_ARROW: f32 = 18.;
const W_NOTES: f32 = 64.;
const W_MODE: f32 = 176.;
const W_SWITCH: f32 = 46.;

/// Quantas notas cada projeto do Sonho guarda.
fn notes_by_project(places: &api::Places) -> HashMap<String, u64> {
    places.projects.iter().map(|p| (format!("{DREAM_ID}{}", p.id), p.count)).collect()
}

/// O que a coluna "Último sonho" diz de uma falha; o motivo inteiro fica na linha aberta.
fn failure_label(error: &str) -> String {
    tr(match error.split(':').next().unwrap_or_default().trim() {
        "dream_rejected" => "memory_page_dream_last_refused",
        "dream_stopped" => "memory_page_dream_last_stopped",
        _ => "memory_page_dream_last_failed",
    })
}

/// A coluna "Último sonho": durante a rodada, o que ela faz com o projeto; depois, a falha, a data ou que ainda não sonhou.
fn last_dream(project: &mem::Project, live: Option<&mem::ProjectProgress>, error: Option<&str>) -> (String, Hsla) {
    if let Some(p) = live {
        if p.status == "queued" { return (tr_shared("dream_row_queued", &[]), theme::muted()); }
        if mem::is_active(&p.status) { return (mem::row_activity(p), theme::accent_text()); }
        if p.status == "done" {
            return (tr_shared("dream_row_done", &[("notes", &mem::notes_summary(p.notes)), ("cost", &money(p.cost_usd))]), theme::muted());
        }
    }
    if let Some(error) = error { return (failure_label(error), theme::danger_text()); }
    let when = project.last_dream_at.as_deref().and_then(parse_local).map(|at| day_label(at, Local::now(), Day::Ago));
    match (when, project.mode.as_str()) {
        (None, _) if project.enabled => (tr("memory_page_dream_next_night"), theme::success_text()),
        (None, _) => (tr("memory_page_dream_project_never"), theme::muted()),
        (Some(when), "account") => (tr("memory_page_dream_project_account").replace("{quando}", &when), theme::muted()),
        (Some(when), _) => (tr("memory_page_dream_project_last").replace("{quando}", &when).replace("{valor}", &money(project.last_cost_usd)), theme::muted()),
    }
}

/// O cartão de "Todos os projetos" e de "Projetos novos": título, a linha de baixo, quem paga e o interruptor.
fn bulk_card(title: String, sub: String, seg: Div, switch: AnyElement) -> Div {
    panel().child(div().flex().items_center().gap(px(14.)).px(px(16.)).py(px(11.))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
            .child(div().whitespace_normal().text_size(px(12.5)).text_color(theme::muted()).child(sub)))
        .child(seg)
        .child(switch))
}

impl Hangar {
    pub(super) fn render_memory_projects_tab(&mut self, dream: Option<&Entity<DreamPage>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (dream, _, status) = match dream_ready(dream, cx) {
            Ok(ready) => ready,
            Err(instead) => return div().child(instead),
        };
        let busy = dream.read(cx).busy.clone();
        let Some(status) = status else {
            // "Projetos novos" é da configuração: segue valendo sem a lista.
            let new_card = self.render_new_projects(&dream, &busy, window, cx);
            return div().flex().flex_col().gap(px(14.)).children(dream_outdated(&dream, cx)).child(new_card).child(status_missing(&dream, cx));
        };
        let notes = self.settings_ui.memory_page.explorer.places.ok().map(notes_by_project).unwrap_or_default();
        let search = dream.read(cx).search.clone();
        let query = search.read(cx).value().trim().to_lowercase();
        let ui = &self.settings_ui.memory_page.dream;
        let (filter, show_all, outside_open) = (ui.filter, ui.all_projects, ui.outside);
        let (main, outside) = split_outside(&status.projects);
        let hint = if main.len() < 2 { tr("memory_page_dream_filter") } else { tr("memory_page_places_filter").replace("{n}", &main.len().to_string()) };
        dream.update(cx, |d, cx| set_hint(&d.search, &mut d.search_hint, hint, window, cx));
        let visible = visible_projects(main, &notes, &query, filter);
        let outside = visible_projects(outside, &notes, &query, DreamFilter::All);
        let filtered = !query.is_empty() || filter != DreamFilter::All;
        let bulk_busy = busy.contains("projects");
        let folders = self.render_dream_folders(&dream, &status, cx);
        let all_card = self.render_all_projects(&dream, &visible, filtered, bulk_busy, window, cx);
        let new_card = self.render_new_projects(&dream, &busy, window, cx);
        let bulk = div().flex().gap(px(16.));
        let bulk = if stacked(window) { bulk.flex_col().child(all_card).child(new_card) } else { bulk.child(all_card.flex_1()).child(new_card.flex_1()) };
        let search_box = search_field(&search, tr("memory_page_dream_filter"), false, window, cx);
        let filters = seg([(DreamFilter::All, "memory_page_dream_filter_all"), (DreamFilter::On, "memory_page_dream_filter_on"), (DreamFilter::Off, "memory_page_dream_filter_off")]
            .into_iter().map(|(choice, label)| {
                let pressed = filter == choice;
                seg_option(SharedString::from(format!("memory-dream-filter-{choice:?}")), tr(label), pressed, false, window, cx)
                    .when(!pressed, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_ui.memory_page.dream.filter = choice;
                        cx.notify();
                    })))
                    .into_any_element()
            }).collect::<Vec<_>>());
        let tools = div().flex().flex_wrap().items_center().gap(px(12.))
            .child(div().flex().w(px(280.)).child(search_box)).child(filters)
            .child(div().flex_1().min_w(px(280.)).flex().justify_end().text_size(px(12.5)).text_color(theme::muted())
                .child(div().min_w_0().whitespace_normal().child(rich(&tr("memory_page_dream_pay_hint")))));
        let head = |label: &str| div().child(tr(label));
        let header = div().flex().items_center().gap(px(14.)).px(px(16.)).min_h(px(36.)).text_size(px(12.)).text_color(theme::faint())
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(14.))
                .child(div().w(px(W_ARROW)).flex_shrink_0())
                .child(head("memory_page_table_project").flex_1().min_w(px(150.)))
                .child(head("memory_page_table_notes").w(px(W_NOTES)).flex_shrink_0().text_right())
                .child(head("memory_page_table_last").flex_1().min_w(px(190.))))
            .child(head("memory_page_table_payer").w(px(W_MODE)).flex_shrink_0())
            .child(head("memory_page_table_dreams").w(px(W_SWITCH)).flex_shrink_0());
        let repeated = repeated_names(&status.projects);
        let shown = if filtered || show_all { visible.len() } else { visible.len().min(FIRST_ROWS) };
        let row = |this: &mut Self, project: &mem::Project, window: &mut Window, cx: &mut Context<Self>| {
            let path = repeated.contains(project.name.as_str()).then(|| project.path.as_deref().map(folder_line)).flatten();
            this.render_project_row(&dream, &status, project, notes.get(&project.id).copied(), path, &busy, bulk_busy, window, cx)
        };
        let rows: Vec<Div> = visible.iter().take(shown).map(|project| row(self, project, window, cx)).collect();
        let outside_rows: Vec<Div> = outside.iter().filter(|_| outside_open).map(|project| row(self, project, window, cx)).collect();
        let hidden = visible.len() - shown;
        let more = (hidden > 0).then(|| ruled(div().px(px(9.)).py(px(7.)).child(quiet("memory-dream-more", tr("memory_page_table_more").replace("{n}", &hidden.to_string()))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.dream.all_projects = true; cx.notify(); })))));
        let empty = visible.is_empty().then(|| {
            let text = if !filtered && !outside.is_empty() { tr_shared("dream_folders_none_inside", &[]) }
                else if query.is_empty() && filter == DreamFilter::On { tr("memory_page_dream_empty_on") }
                else { tr("memory_page_dream_empty") };
            ruled(div().py(px(22.)).text_center().text_size(px(13.)).text_color(theme::faint()).child(text))
        });
        let outside_card = (!outside.is_empty()).then(|| self.render_outside_projects(&outside, outside_rows, cx));
        div().flex().flex_col().gap(px(14.)).children(dream_outdated(&dream, cx)).children(folders).child(bulk).child(tools)
            .child(panel().child(header).children(rows.into_iter().map(ruled)).children(empty).children(more))
            .children(outside_card)
    }

    /// "Todos os projetos": o interruptor de três estados liga tudo o que está à vista, menos quando já está tudo ligado.
    fn render_all_projects(&mut self, dream: &Entity<DreamPage>, visible: &[&mem::Project], filtered: bool, busy: bool, window: &mut Window,
        cx: &mut Context<Self>) -> Div {
        let ids: Rc<[String]> = visible.iter().map(|p| p.id.clone()).collect();
        let count = ids.len();
        let on = visible.iter().filter(|p| p.enabled).count();
        let shared = shared_mode(visible).map(str::to_owned);
        let (weak, all_dream, all_ids) = (cx.entity().downgrade(), dream.clone(), ids.clone());
        let switch = toggle_tri("memory-dream-all".into(), all_state(visible), busy || count == 0, tr("memory_page_dream_all_switch"), 0.85, window, cx,
            move |next, window, cx| {
                let (dream, ids) = (all_dream.clone(), all_ids.to_vec());
                let done = tr(if next { "memory_page_dream_done_all_on" } else { "memory_page_dream_done_all_off" }).replace("{n}", &ids.len().to_string());
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "projects", done, window, cx,
                    move |d, window, cx| d.update_projects("projects".into(), ids, Some(next), None, window, cx)));
            });
        let modes = seg(MODES.into_iter().map(|(mode, label, _)| {
            let pressed = count > 0 && shared.as_deref() == Some(mode);
            let (dream, ids) = (dream.clone(), ids.clone());
            seg_option(SharedString::from(format!("memory-dream-all-{mode}")), tr(label), pressed, busy || count == 0, window, cx)
                .when(!pressed, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    let ids = ids.to_vec();
                    let key = if mode == "key" { "memory_page_dream_done_all_key" } else { "memory_page_dream_done_all_account" };
                    let done = tr(key).replace("{n}", &ids.len().to_string());
                    this.memory_dream_change(&dream, "projects", done, window, cx,
                        move |d, window, cx| d.update_projects("projects".into(), ids, None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let title = match (filtered, count) {
            (false, _) => tr("memory_page_dream_all_title"),
            (true, 1) => tr("memory_page_dream_all_filtered_one"),
            (true, n) => tr("memory_page_dream_all_filtered").replace("{n}", &n.to_string()),
        };
        let sub = tr("memory_page_dream_all_sub").replace("{on}", &on.to_string()).replace("{total}", &count.to_string());
        bulk_card(title, sub, modes, switch)
    }

    /// "Projetos novos": os dois campos da configuração da máquina que sonha, para o projeto que aparecer sem escolha gravada.
    /// Servidor que não os manda também não os guarda: o cartão fica apagado.
    fn render_new_projects(&mut self, dream: &Entity<DreamPage>, busy: &HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let config = dream.read(cx).config();
        let saved = config.and_then(|c| c.new_projects().map(|(on, mode)| (on, mode.to_owned())));
        let only_folders = config.and_then(|c| c.project_folders.as_ref()).is_some_and(|f| !f.is_empty());
        let supported = saved.is_some();
        let (on, current) = saved.unwrap_or((false, "key".to_owned()));
        let off = !supported || busy.contains(mem::NEW_PROJECTS) || busy.contains("config");
        let (weak, new_dream) = (cx.entity().downgrade(), dream.clone());
        let switch = toggle_scaled("memory-dream-new".into(), on, off, tr("memory_page_dream_new_switch"), 0.85, window, cx,
            move |next, window, cx| {
                let dream = new_dream.clone();
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, mem::NEW_PROJECTS, tr("memory_page_saved_toast"), window, cx,
                    move |d, window, cx| d.save_new_projects(Some(next), None, window, cx)));
            });
        let modes = seg(MODES.into_iter().map(|(mode, label, _)| {
            let pressed = current == mode;
            let dream = dream.clone();
            seg_option(SharedString::from(format!("memory-dream-new-{mode}")), tr(label), pressed, off, window, cx)
                .when(!pressed && !off, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    this.memory_dream_change(&dream, mem::NEW_PROJECTS, tr("memory_page_saved_toast"), window, cx,
                        move |d, window, cx| d.save_new_projects(None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let sub = tr(match (on, current.as_str()) {
            (false, _) => "memory_page_dream_new_sub_off",
            (true, "account") => "memory_page_dream_new_sub_account",
            _ => "memory_page_dream_new_sub_key",
        });
        let sub = if only_folders { tr_shared("dream_folders_new_only", &[("state", &sub)]) } else { sub };
        bulk_card(tr("memory_page_dream_new_title"), sub, modes, switch).when(!supported, |el| el.opacity(0.45))
    }

    /// Uma linha da tabela: o nome (com a pasta quando ele se repete), as notas, o último sonho, quem paga e o interruptor; o
    /// clique fora dos controles abre e fecha.
    #[allow(clippy::too_many_arguments)]
    fn render_project_row(&mut self, dream: &Entity<DreamPage>, status: &mem::Status, project: &mem::Project, notes: Option<u64>, path: Option<String>,
        busy: &HashSet<String>, bulk_busy: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = format!("project:{}", project.id);
        let row_busy = bulk_busy || busy.contains(&key);
        let live = dream.read(cx).row_state(&project.id).cloned();
        let error = match &live { Some(p) => p.error.clone(), None => project.last_error.clone() };
        let (last, color) = last_dream(project, live.as_ref(), error.as_deref());
        let open = self.settings_ui.memory_page.dream.open.as_deref() == Some(project.id.as_str());
        let modes = seg(MODES.into_iter().map(|(mode, label, done)| {
            let pressed = project.mode == mode;
            let (dream, id, key) = (dream.clone(), project.id.clone(), key.clone());
            seg_option(SharedString::from(format!("memory-dream-mode-{}-{mode}", project.id)), tr(label), pressed, row_busy, window, cx)
                .when(!pressed, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    let (id, key) = (id.clone(), key.clone());
                    this.memory_dream_change(&dream, &key.clone(), tr(done), window, cx,
                        move |d, window, cx| d.update_projects(key, vec![id], None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let (weak, switch_dream, id, name) = (cx.entity().downgrade(), dream.clone(), project.id.clone(), project.name.clone());
        let switch = toggle_scaled(SharedString::from(format!("memory-dream-project-{}", project.id)), project.enabled, row_busy,
            format!("{}, {}", tr("memory_page_dream_switch"), project.name), 0.85, window, cx, move |next, window, cx| {
                let (dream, id, key) = (switch_dream.clone(), id.clone(), key.clone());
                let done = tr(if next { "memory_page_dream_project_on" } else { "memory_page_dream_project_off" }).replace("{projeto}", &name);
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, &key.clone(), done, window, cx,
                    move |d, window, cx| d.update_projects(key, vec![id], Some(next), None, window, cx)));
            });
        let toggled = project.id.clone();
        let label = gpui_kit::base::Button::new(SharedString::from(format!("memory-dream-row-{}", project.id))).accessibility_label(format!("{}, {last}", project.name))
            .flex().flex_1().min_w_0().items_center().gap(px(14.)).min_h(px(44.)).cursor_pointer().focus_visible(|s| s.underline())
            .child(div().w(px(W_ARROW)).flex_shrink_0().flex().justify_center().child(svg_icon(if open { ICON_CHEVRON } else { ICON_CLOSED }, 10., theme::faint())))
            .child(div().flex_1().min_w(px(150.)).flex().flex_col()
                .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(project.name.clone()))
                // O fim da pasta é o que separa dois projetos de mesmo nome: corta no começo.
                .children(path.map(|p| div().overflow_hidden().whitespace_nowrap().text_ellipsis_start().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::faint()).child(p))))
            .child(div().w(px(W_NOTES)).flex_shrink_0().text_right().text_size(px(13.5)).text_color(theme::muted()).child(notes.map_or_else(|| "—".to_owned(), thousands)))
            .child(div().flex_1().min_w(px(190.)).truncate().text_size(px(12.5)).text_color(color).child(last))
            .on_click(cx.listener(move |this, _, _, cx| {
                let ui = &mut this.settings_ui.memory_page.dream;
                ui.open = if ui.open.as_ref() == Some(&toggled) { None } else { Some(toggled.clone()) };
                cx.notify();
            }));
        let row = div().flex().items_center().gap(px(14.)).px(px(16.)).child(label)
            .child(div().w(px(W_MODE)).flex_shrink_0().flex().child(modes))
            .child(div().w(px(W_SWITCH)).flex_shrink_0().flex().child(switch));
        div().flex().flex_col().when(!open, |el| el.hover(|s| s.bg(s2().opacity(0.4)))).when(open, |el| el.bg(s2().opacity(0.55)))
            .child(row)
            .when(open, |el| el.child(self.render_open_project(dream, status, project, live.as_ref(), error, cx)))
    }

    /// Embaixo da linha aberta: por que falhou (ou se entra na próxima noite) e o que dá para fazer com o projeto.
    fn render_open_project(&self, dream: &Entity<DreamPage>, status: &mem::Status, project: &mem::Project, live: Option<&mem::ProjectProgress>,
        error: Option<String>, cx: &App) -> Div {
        let d = dream.read(cx);
        let running = d.dreaming();
        let text = match error {
            Some(error) => mem::error_text(&error),
            None if project.enabled => tr("memory_page_dream_open_on"),
            None => tr("memory_page_dream_open_off"),
        };
        let id = |what: &str| SharedString::from(format!("memory-dream-{what}-{}", project.id));
        let mut links: Vec<AnyElement> = Vec::new();
        if let Some(run) = project.last_run_id.clone() {
            let (dream, project) = (dream.clone(), project.id.clone());
            links.push(quiet(id("changes"), tr("memory_page_dream_changes"))
                .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.open_changes(run.clone(), Some(project.clone()), window, cx))).into_any_element());
        }
        let calls_run = match live {
            Some(p) if p.status != "queued" && p.status != "skipped" => d.progress.as_ref().or(d.finished.as_ref()).map(|r| r.run_id.clone()),
            _ => project.last_run_id.clone(),
        };
        if let Some(run) = calls_run {
            let (dream, project, name) = (dream.clone(), project.id.clone(), project.name.clone());
            links.push(quiet(id("calls"), tr("memory_page_dream_calls"))
                .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.open_calls(run.clone(), project.clone(), name.clone(), window, cx))).into_any_element());
        }
        if let Some(run) = project.last_run_id.clone() && !d.undoing(&run, &project.id) {
            let (dream, project) = (dream.clone(), project.id.clone());
            links.push(quiet(id("undo"), tr("memory_page_dream_undo"))
                .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.undo(run.clone(), project.clone(), window, cx))).into_any_element());
        }
        let alone = {
            let (dream, project_id) = (dream.clone(), project.id.clone());
            let off = !project.enabled || running;
            small(id("run"), Look::Plain).disabled(off).when(off, |el| el.opacity(0.45)).child(tr("memory_page_dream_run_one"))
                .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.run_now(Some(project_id.clone()), window, cx)))
        };
        let pair = project.needs_confirm.then(|| {
            let others: Vec<(String, String)> = status.projects.iter().filter(|p| p.id != project.id && p.id.starts_with("dir:"))
                .map(|p| (p.id.clone(), format!("{} · {}", p.name, p.machines.iter().map(|m| d.machine_label(m)).collect::<Vec<_>>().join(", ")))).collect();
            let (dream, project) = (dream.clone(), project.id.clone());
            Button::new(id("pair")).ghost().small().h_auto().px(px(11.)).py(px(5.)).rounded(px(8.)).bg(s2()).border_1().border_color(theme::border_strong())
                .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).disabled(others.is_empty()).child(tr("memory_page_dream_pair"))
                .tooltip(tr_shared("dream_confirm_pair_hint", &[]))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let mut menu = sidebar::menu_style(menu).min_w(px(240.));
                    for (other, label) in others.clone() {
                        let (dream, project) = (dream.clone(), project.clone());
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            dream.update(cx, |d, cx| d.update_project(&project, json!({ "alias_of": other }), window, cx));
                        }));
                    }
                    menu
                })
        });
        div().flex().flex_wrap().items_center().gap_x(px(12.)).gap_y(px(6.)).pl(px(48.)).pr(px(16.)).pt(px(2.)).pb(px(12.))
            .child(div().flex_1().min_w(px(260.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text))
            .child(div().flex().items_center().children(links))
            .child(alone)
            .children(pair)
    }
}

/// Quem paga: o valor do servidor, o rótulo e o aviso depois de trocar um projeto.
const MODES: [(&str, &str, &str); 2] = [("key", "memory_page_dream_mode_key", "memory_page_dream_paid_key"),
    ("account", "memory_page_dream_mode_account", "memory_page_dream_paid_account")];

/// O filtro da lista de projetos.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum DreamFilter { #[default] All, On, Off }

/// Os projetos que o filtro e a busca deixam, procurando no nome e na pasta: os com mais notas primeiro (`notes`, pelo id),
/// e entre iguais a ordem do nome e da pasta; `query` já vem aparada e em minúsculas.
fn visible_projects<'a>(projects: impl IntoIterator<Item = &'a mem::Project>, notes: &HashMap<String, u64>, query: &str, filter: DreamFilter)
    -> Vec<&'a mem::Project> {
    let home = if query.is_empty() { String::new() } else { std::env::var("HOME").unwrap_or_default() };
    let mut out: Vec<_> = projects.into_iter()
        .filter(|p| match filter { DreamFilter::All => true, DreamFilter::On => p.enabled, DreamFilter::Off => !p.enabled })
        .filter(|p| query.is_empty() || p.name.to_lowercase().contains(query)
            || p.path.as_deref().is_some_and(|path| shorten(&home, path).to_lowercase().contains(query)))
        .collect();
    out.sort_by_cached_key(|p| (std::cmp::Reverse(notes.get(&p.id).copied().unwrap_or(0)), p.name.to_lowercase(), p.path.clone()));
    out
}

/// A pasta com a pasta pessoal trocada por "~"; a do projeto pode ser de outra máquina, então vale qualquer
/// `/home/<pessoa>`, `/Users/<pessoa>` ou `C:\Users\<pessoa>`, como no `tildePath` do core.
pub(super) fn folder_line(path: &str) -> String {
    let short = home_short(path);
    if short != path { return short; }
    let windows = path.len() > 9 && path.as_bytes()[0].is_ascii_alphabetic() && path[1..].to_ascii_lowercase().starts_with(":\\users\\");
    let (rest, sep) = match (path.strip_prefix("/home/").or_else(|| path.strip_prefix("/Users/")), windows) {
        (Some(rest), _) => (rest, '/'),
        (None, true) => (&path[9..], '\\'),
        _ => return path.to_owned(),
    };
    match rest.find(sep) {
        Some(0) => path.to_owned(),
        Some(at) => format!("~{}", &rest[at..]),
        None if !rest.is_empty() => "~".to_owned(),
        None => path.to_owned(),
    }
}

/// "Sonhar todos": desligado quando nenhum à vista sonha, ligado quando todos sonham, misto (None) no meio.
fn all_state(visible: &[&mem::Project]) -> Option<bool> {
    let on = visible.iter().filter(|p| p.enabled).count();
    if on == 0 { Some(false) } else if on == visible.len() { Some(true) } else { None }
}

/// Quem paga, quando todos os projetos à vista pagam do mesmo jeito.
fn shared_mode<'a>(visible: &[&'a mem::Project]) -> Option<&'a str> {
    let first = visible.first()?.mode.as_str();
    visible.iter().all(|p| p.mode == first).then_some(first)
}

/// Os nomes que mais de um projeto usa: só neles a pasta aparece embaixo do nome.
fn repeated_names(projects: &[mem::Project]) -> HashSet<&str> {
    let mut seen = HashSet::new();
    projects.iter().filter(|p| !seen.insert(p.name.as_str())).map(|p| p.name.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::{DreamFilter, all_state, folder_line, notes_by_project, repeated_names, shared_mode, visible_projects};
    use super::super::api::Places;
    use super::super::super::memory_dream::{Project, patch_projects, restore_projects};
    use std::collections::HashMap;

    fn project(id: &str, name: &str, enabled: bool, mode: &str, path: Option<&str>) -> Project {
        serde_json::from_value(serde_json::json!({"id": id, "name": name, "enabled": enabled, "mode": mode,
            "last_dream_at": null, "last_run_id": null, "last_error": null, "path": path})).unwrap()
    }

    fn sample() -> Vec<Project> {
        vec![
            project("a", "hangar", true, "key", None),
            project("b", "promedico", false, "key", Some("/srv/sistemas/promedico")),
            project("c", "promedico", false, "account", Some("/srv/Projetos/promedico")),
            project("d", "laudo-ia", true, "account", None),
        ]
    }

    #[test]
    fn the_filter_and_the_search_decide_what_all_projects_changes() {
        let all = sample();
        let ids = |v: Vec<&Project>| v.into_iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        // Ordem do nome, sem olhar maiúscula, e a pasta desempata os nomes iguais.
        assert_eq!(ids(visible_projects(&all, &HashMap::new(), "", DreamFilter::All)), ["a", "d", "c", "b"]);
        assert_eq!(ids(visible_projects(&all, &HashMap::new(), "", DreamFilter::On)), ["a", "d"]);
        assert_eq!(ids(visible_projects(&all, &HashMap::new(), "", DreamFilter::Off)), ["c", "b"]);
        assert_eq!(ids(visible_projects(&all, &HashMap::new(), "promed", DreamFilter::All)), ["c", "b"]);
        // A pasta também conta na busca, para separar os dois "promedico".
        assert_eq!(ids(visible_projects(&all, &HashMap::new(), "projetos", DreamFilter::All)), ["c"]);
        assert!(visible_projects(&all, &HashMap::new(), "promedico", DreamFilter::On).is_empty());
    }

    #[test]
    fn the_all_switch_has_three_states_and_the_mode_shows_only_when_shared() {
        let all = sample();
        let pick = |ids: &[&str]| all.iter().filter(|p| ids.contains(&p.id.as_str())).collect::<Vec<_>>();
        assert_eq!(all_state(&pick(&["a", "d"])), Some(true));
        assert_eq!(all_state(&pick(&["b", "c"])), Some(false));
        assert_eq!(all_state(&pick(&["a", "b"])), None);
        assert_eq!(all_state(&[]), Some(false));
        assert_eq!(shared_mode(&pick(&["a", "b"])), Some("key"));
        assert_eq!(shared_mode(&pick(&["a", "c"])), None);
        assert_eq!(shared_mode(&[]), None);
    }

    #[test]
    fn the_name_order_ignores_case() {
        let all = vec![project("a", "zeta", true, "key", None), project("b", "Alfa", true, "key", None), project("c", "beta", true, "key", None)];
        let names: Vec<_> = visible_projects(&all, &HashMap::new(), "", DreamFilter::All).into_iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Alfa", "beta", "zeta"]);
    }

    #[test]
    fn the_folder_line_trades_any_home_for_a_tilde() {
        assert_eq!(folder_line("/home/ana/sistemas/legado/promedico"), "~/sistemas/legado/promedico");
        assert_eq!(folder_line("/Users/ana/promedico"), "~/promedico");
        assert_eq!(folder_line("C:\\Users\\ana\\promedico"), "~\\promedico");
        assert_eq!(folder_line("/home/ana"), "~");
        assert_eq!(folder_line("/srv/promedico"), "/srv/promedico");
        assert_eq!(folder_line("/home/"), "/home/");
    }

    #[test]
    fn only_a_repeated_name_shows_the_folder() {
        let all = sample();
        let repeated = repeated_names(&all);
        assert!(repeated.contains("promedico"));
        assert!(!repeated.contains("hangar"));
        assert_eq!(repeated.len(), 1);
    }

    #[test]
    fn a_refused_batch_puts_every_project_back() {
        let mut all = sample();
        let ids = vec!["b".to_owned(), "c".to_owned()];
        let before = patch_projects(&mut all, &ids, Some(true), Some("key"));
        assert!(all.iter().all(|p| p.enabled));
        assert!(all.iter().filter(|p| ids.contains(&p.id)).all(|p| p.mode == "key"));
        restore_projects(&mut all, before);
        let state: Vec<(bool, &str)> = all.iter().map(|p| (p.enabled, p.mode.as_str())).collect();
        assert_eq!(state, [(true, "key"), (false, "key"), (false, "account"), (true, "account")]);
    }

    #[test]
    fn the_projects_with_more_notes_come_first() {
        let all = sample();
        let notes = HashMap::from([("b".to_owned(), 65), ("d".to_owned(), 31)]);
        let ids: Vec<_> = visible_projects(&all, &notes, "", DreamFilter::All).into_iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["b", "d", "a", "c"]);
    }

    #[test]
    fn the_notes_of_a_dream_project_are_found_by_the_id_of_the_place() {
        let places: Places = serde_json::from_value(serde_json::json!({"layers": [], "storage_dir": "/m",
            "projects": [{"id": "abc", "label": "hangar", "dir": "/m/abc", "count": 318}]})).unwrap();
        assert_eq!(notes_by_project(&places), HashMap::from([("memory:abc".to_owned(), 318)]));
    }
}
