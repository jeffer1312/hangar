//! O painel da esquerda do explorador: os projetos, do mexido por último ao mais velho, com filtro, os 6 primeiros e
//! "Mostrar todos", as camadas que valem em todo lugar e a empresa com os rascunhos esperando.
use super::*;
use super::super::page_kit::{s2, s3, thousands};
use super::explorer::PlaceKey;

pub(super) const ICON_USER: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/></svg>"#;
pub(super) const ICON_BULB: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18h6M10 22h4"/><path d="M12 2a7 7 0 0 0-4 12.7V16h8v-1.3A7 7 0 0 0 12 2z"/></svg>"#;
pub(super) const ICON_TEAM: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="9" cy="8" r="3.5"/><circle cx="17" cy="9" r="2.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0M15 14.5a5 5 0 0 1 6.5 5"/></svg>"#;
pub(super) const ICON_FOLDER: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>"#;

/// Quantos projetos aparecem antes do "Mostrar todos".
const FIRST_PROJECTS: usize = 6;

/// O caminho com a pasta pessoal desta máquina trocada por "~".
pub(super) fn home_short(path: &str) -> String {
    shorten(&std::env::var("HOME").unwrap_or_default(), path)
}

/// O `home_short` com a pasta pessoal já lida, para quem encurta muitas de uma vez.
pub(super) fn shorten(home: &str, path: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// Os projetos que o filtro deixa e quantos ficaram escondidos atrás do "Mostrar todos".
fn visible_projects<'a>(projects: &'a [super::api::Project], filter: &str, all: bool) -> (Vec<&'a super::api::Project>, usize) {
    let needle = filter.trim().to_lowercase();
    let found: Vec<_> = projects.iter().filter(|p| needle.is_empty() || p.label.to_lowercase().contains(&needle)).collect();
    if all || !needle.is_empty() || found.len() <= FIRST_PROJECTS { return (found, 0); }
    let hidden = found.len() - FIRST_PROJECTS;
    (found.into_iter().take(FIRST_PROJECTS).collect(), hidden)
}

/// "PMédico · equipe Web", ou a primeira empresa e quantas mais.
fn team_line(orgs: &[super::api::TeamOrg]) -> String {
    match orgs {
        [] => tr("memory_page_team_unbound"),
        [one] => tr("memory_page_team_line").replace("{empresa}", &one.org_name).replace("{equipe}", &one.name),
        [first, rest @ ..] => tr("memory_page_team_line_more").replace("{empresa}", &first.org_name).replace("{equipe}", &first.name)
            .replace("{n}", &rest.len().to_string()),
    }
}

/// "1 nota não pôde ser lida: notes/x"; `None` sem nenhuma.
fn unreadable_line(notes: &[super::api::Unreadable]) -> Option<String> {
    if notes.is_empty() { return None; }
    let mut names = notes.iter().take(3).map(|note| note.id.as_str()).collect::<Vec<_>>().join(", ");
    if notes.len() > 3 { names.push('…'); }
    let n = notes.len().to_string();
    let key = if notes.len() == 1 { "memory_unreadable_one" } else { "memory_unreadable_many" };
    Some(crate::i18n::tr_shared(key, &[("n", &n), ("notes", &names)]))
}

/// "A versão de outra máquina não entrou: notes/x (motivo)"; `None` sem nenhuma.
fn refused_line(notes: &[super::api::Refused]) -> Option<String> {
    if notes.is_empty() { return None; }
    let mut names = notes.iter().take(3).map(|note| {
        let reason = match note.reason.as_str() {
            "bad_content" => "memory_refused_bad_content",
            "bad_id" => "memory_refused_bad_id",
            "taken" => "memory_refused_taken",
            "folder" | "not_a_file" => "memory_refused_folder",
            "io" => "memory_refused_io",
            _ => "memory_refused_other",
        };
        format!("{} ({})", note.id, crate::i18n::tr_shared(reason, &[]))
    }).collect::<Vec<_>>().join(", ");
    if notes.len() > 3 { names.push('…'); }
    let n = notes.len().to_string();
    let key = if notes.len() == 1 { "memory_refused_one" } else { "memory_refused_many" };
    Some(crate::i18n::tr_shared(key, &[("n", &n), ("notes", &names)]))
}

/// Um lugar da lista: nome, as linhas de baixo e a quantidade (ou o selo dos rascunhos) à direita.
fn place_row(id: SharedString, name: String, sub: impl IntoIterator<Item = (String, bool)>, right: AnyElement, current: bool) -> Stateful<Div> {
    div().id(id).w_full().flex().items_center().gap(px(10.)).px(px(10.)).py(px(7.)).rounded(px(9.)).cursor_pointer()
        .text_color(if current { theme::text() } else { theme::body_text() })
        .map(|el| if current { el.bg(s3()) } else { el.hover(|s| s.bg(s2())) })
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.25)).truncate().child(name))
            .children(sub.into_iter().map(|(text, path)| div().mt(px(1.)).text_size(px(if path { 10.5 } else { 11. })).line_height(relative(1.35))
                // Cortado no fim, o aviso de uma nota perderia justamente o motivo.
                .text_color(theme::faint()).map(|el| if path { el.truncate().font_family(theme::MONO) } else { el.whitespace_normal() }).child(text))))
        .child(right)
}

fn count_label(n: u64) -> AnyElement {
    div().ml_auto().flex_shrink_0().text_size(px(11.5)).text_color(theme::faint())
        .child(if n == 0 { tr("memory_page_place_empty") } else { thousands(n) }).into_any_element()
}

/// O nome do grupo; o que ele quer dizer fica na dica.
fn group_head(id: &'static str, title: String, text: String) -> Stateful<Div> {
    div().id(id).px(px(10.)).pt(px(12.)).pb(px(4.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(title)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx))
}

impl Hangar {
    /// Com mais de uma coluna, o painel enche a altura da faixa e rola; empilhado, rola a partir de `cap`.
    pub(super) fn render_memory_places(&mut self, columns: u16, cap: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = self.settings_ui.memory_page.explorer.places.ok().map(|p| p.projects.len());
        if let Some(n) = count { self.memory_hint(0, tr("memory_page_places_filter").replace("{n}", &n.to_string()), window, cx); }
        let ex = &self.settings_ui.memory_page.explorer;
        let current = ex.place.clone();
        let filter_text = ex.inputs.as_ref().map(|i| i.filter.read(cx).value().to_string()).unwrap_or_default();
        let mut list = div().flex().flex_col();
        if let Some(places) = ex.places.ok() {
            let pick = |key: PlaceKey| cx.listener(move |this: &mut Hangar, _, window, cx| this.memory_choose_place(key.clone(), window, cx));
            list = list.child(group_head("memory-places-projects", tr("memory_page_places_projects"), tr("memory_page_places_projects_hint")));
            if let Some(inputs) = &ex.inputs {
                let focused = inputs.filter.read(cx).focus_handle(cx).contains_focused(window, cx);
                list = list.child(div().mx(px(6.)).mt(px(2.)).mb(px(6.)).px(px(10.)).py(px(6.)).rounded(px(8.)).bg(theme::page_backdrop())
                    .shadow(super::notes::focus_ring(focused)).text_size(px(12.5))
                    .child(Input::new(&inputs.filter).appearance(false).xsmall().aria_label(inputs.hints[0].clone())));
            }
            let (shown, hidden) = visible_projects(&places.projects, &filter_text, ex.show_all);
            let none = shown.is_empty() && !filter_text.trim().is_empty();
            for project in shown {
                let key = PlaceKey::Project(project.id.clone());
                let on = current.as_ref() == Some(&key);
                // O caminho fica: é ele que separa dois projetos de mesmo nome.
                let sub = [project.path.as_deref().map(|p| (home_short(p), true)), unreadable_line(&project.unreadable).map(|line| (line, false)),
                    refused_line(&project.refused).map(|line| (line, false))]
                    .into_iter().flatten();
                list = list.child(place_row(SharedString::from(format!("memory-place-{}", project.id)), project.label.clone(), sub,
                    count_label(project.count), on).on_click(pick(key)));
            }
            if hidden > 0 {
                list = list.child(div().id("memory-places-more").mx(px(6.)).mt(px(2.)).mb(px(4.)).px(px(10.)).py(px(6.)).rounded(px(8.)).cursor_pointer()
                    .text_size(px(12.5)).text_color(theme::accent_text()).hover(|s| s.bg(s2()))
                    .child(tr("memory_page_places_all").replace("{n}", &hidden.to_string()))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.explorer.show_all = true; cx.notify(); })));
            }
            if none {
                list = list.child(div().px(px(10.)).py(px(6.)).text_size(px(11.5)).text_color(theme::faint()).child(tr("memory_page_places_none")));
            }
            list = list.child(group_head("memory-places-everywhere", tr("memory_page_places_everywhere"), tr("memory_page_places_everywhere_hint")));
            for (key, id, name, sub) in [
                (PlaceKey::Personal, "pessoal", "memory_page_place_personal", "memory_page_place_personal_sub"),
                (PlaceKey::Knowledge, "conhecimento", "memory_page_place_knowledge", "memory_page_place_knowledge_sub"),
            ] {
                let layer = places.layers.iter().find(|l| l.id == id);
                let count = layer.map_or(0, |l| l.count);
                let mut lines: Vec<(String, bool)> = layer.into_iter()
                    .flat_map(|l| [unreadable_line(&l.unreadable), refused_line(&l.refused)]).flatten().map(|line| (line, false)).collect();
                if lines.is_empty() { lines.push((tr(sub), false)); }
                let on = current.as_ref() == Some(&key);
                list = list.child(place_row(SharedString::from(format!("memory-place-{id}")), tr(name), lines, count_label(count), on)
                    .on_click(pick(key)));
            }
            if places.team_supported {
                list = list.child(group_head("memory-places-team", tr("memory_page_places_team"), tr("memory_page_places_team_hint")));
                let drafts = places.team.drafts;
                let right = if drafts > 0 {
                    div().id("memory-place-team-badge").ml_auto().flex_shrink_0().min_w(px(20.)).h(px(20.)).px(px(6.)).rounded_full().bg(theme::accent())
                        .flex().items_center().justify_center().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::on_accent())
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("memory_page_team_badge_tip")).build(window, cx))
                        .child(drafts.to_string()).into_any_element()
                } else {
                    let count = ex.team.count();
                    count.map_or_else(|| div().into_any_element(), count_label)
                };
                let on = current == Some(PlaceKey::Team);
                let row = place_row("memory-place-team".into(), tr("memory_page_place_team"), Some((team_line(&places.team.orgs), false)), right, on)
                    .on_click(pick(PlaceKey::Team));
                list = list.child(popup::anchor(div().child(row), crate::tour::anchors::MEMORY_TEAM));
            }
        } else if let Some(Err(error)) = &ex.places.value {
            let error = error.clone();
            list = list.child(div().p(px(10.)).flex().flex_col().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                .child(tr("memory_page_places_failed").replace("{erro}", &error))
                .child(div().flex().child(super::super::page_kit::press("memory-places-retry", super::super::page_kit::Look::Plain)
                    .px(px(11.)).py(px(5.)).text_size(px(12.5)).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_memory_places(cx))))));
        } else {
            list = list.child(div().p(px(10.)).text_size(px(12.5)).text_color(theme::faint()).child(tr("loading")));
        }
        let places_scroll = self.settings_ui.memory_page.explorer.places_scroll.clone();
        let pane = crate::app::nested_scroll::stop_wheel_when_scrollable(div().id("memory-places").flex().flex_col().px(px(10.)).py(px(14.)).overflow_y_scroll().track_scroll(&places_scroll)
            .bg(theme::page_backdrop().blend(theme::settings_card().opacity(0.55))).child(list), places_scroll.clone());
        let pane = match columns {
            3 => pane.flex_1().min_h_0().rounded_l(px(12.)),
            2 => pane.flex_1().min_h_0().rounded_tl(px(12.)),
            _ => pane.max_h(px(cap)).rounded_t(px(12.)),
        };
        div().relative().flex().flex_col().min_h_0().child(pane)
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&places_scroll).mode(ScrollbarMode::Always)))
    }
}

#[cfg(test)]
mod tests {
    use super::{home_short, refused_line, unreadable_line, visible_projects};
    use super::super::api::{Project, Refused, Unreadable};

    fn project(label: &str) -> Project {
        Project { id: label.into(), label: label.into(), path: None, dir: String::new(), count: 0, unreadable: Vec::new(), refused: Vec::new() }
    }

    #[test]
    fn unreadable_notes_are_named_up_to_three() {
        let line = |ids: &[&str]| unreadable_line(&ids.iter().map(|id| Unreadable { id: (*id).into() }).collect::<Vec<_>>());
        assert_eq!(line(&[]), None);
        assert!(line(&["notes/x"]).is_some_and(|text| text.contains("notes/x")));
        let many = line(&["a", "b", "c", "d"]).unwrap();
        assert!(many.contains('4') && many.contains("a, b, c…") && !many.contains("{n"), "{many}");
    }

    #[test]
    fn a_refused_version_is_named_with_its_reason() {
        let line = |reasons: &[&str]| refused_line(&reasons.iter().map(|reason| Refused { id: "notes/x".into(), reason: (*reason).into() }).collect::<Vec<_>>());
        assert_eq!(line(&[]), None);
        for reason in ["bad_content", "bad_id", "taken", "folder", "io", "motivo_novo"] {
            let text = line(&[reason]).unwrap();
            assert!(text.contains("notes/x (") && !text.contains("memory_refused") && !text.contains("{notes}"), "{text}");
        }
        assert!(line(&["io", "io"]).is_some_and(|text| text.contains('2')));
    }

    #[test]
    fn six_projects_first_and_the_filter_shows_every_match() {
        let all: Vec<Project> = (0..9).map(|n| project(&format!("p{n}"))).collect();
        let (shown, hidden) = visible_projects(&all, "", false);
        assert_eq!((shown.len(), hidden), (6, 3));
        assert_eq!(visible_projects(&all, "", true).0.len(), 9);
        let (shown, hidden) = visible_projects(&all, "P", false);
        assert_eq!((shown.len(), hidden), (9, 0));
        assert!(visible_projects(&all, "x", false).0.is_empty());
    }

    #[test]
    fn the_home_folder_turns_into_a_tilde() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() { return; }
        assert_eq!(home_short(&format!("{home}/pessoal/hangar")), "~/pessoal/hangar");
        assert_eq!(home_short("/srv/x"), "/srv/x");
        assert_eq!(home_short(&format!("{home}x/y")), format!("{home}x/y"));
    }
}
