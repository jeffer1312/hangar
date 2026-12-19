//! O painel do meio do explorador: o título do lugar com a quantidade, a frase do que vale, a pasta dos .md, a busca, a
//! ordem, o filtro por tipo, a caixa "Ensinar algo" e a lista com o uso de cada nota, de 30 em 30.
use super::*;
use super::super::page_kit::{Day, Look, day_label, parse_local, press, s2, s3, svg_icon, toggle};
use super::explorer::{Busy, KINDS, PlaceKey, Sort};
use super::places::{ICON_FOLDER, home_short};

const ICON_SEARCH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>"#;
const ICON_CHEVRON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 6" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M1 1l4 4 4-4"/></svg>"#;

/// O anel de 1 px que o desenho põe no lugar da borda, sem mexer no tamanho.
pub(super) fn ring(color: Hsla) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false }
}

/// O anel do campo com foco: o destaque em volta e o halo de 4 px.
pub(super) fn focus_ring(focused: bool) -> Vec<BoxShadow> {
    if !focused { return vec![ring(theme::border_strong())]; }
    let accent = theme::accent();
    vec![ring(accent), BoxShadow { color: accent.opacity(0.18), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(4.), inset: false }]
}

/// O campo de busca com a lupa e o anel de foco; `compact` é o menor, da lista do Sonho.
pub(super) fn search_field(input: &Entity<InputState>, aria: String, compact: bool, window: &mut Window, cx: &App) -> Div {
    let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
    let (min_w, gap, py, radius, text) = if compact { (140., 6., 5., 9., 12.5) } else { (180., 8., 6., 10., 13.) };
    div().flex_1().min_w(px(min_w)).flex().items_center().gap(px(gap)).px(px(10.)).py(px(py)).rounded(px(radius)).bg(theme::page_backdrop())
        .shadow(focus_ring(focused))
        .child(svg_icon(ICON_SEARCH, 14., theme::faint()))
        .child(div().flex_1().min_w_0().text_size(px(text)).child(Input::new(input).appearance(false).xsmall().aria_label(aria)))
}

/// A chave de tradução do tipo da nota, no singular; a conversa usa a mesma no cartão da memória.
pub(in crate::app) fn kind_key(kind: &str) -> &'static str {
    match kind {
        "decision" => "memory_page_kind_decision",
        "solution" => "memory_page_kind_solution",
        "summary" => "memory_page_kind_summary",
        _ => "memory_page_kind_note",
    }
}

/// A etiqueta do tipo da nota, com a cor de cada tipo.
pub(super) fn kind_chip(kind: &str) -> Div {
    let tint = match kind {
        "decision" => Some((theme::accent(), theme::accent_text(), 0.16)),
        "solution" => Some((theme::success(), theme::success_text(), 0.14)),
        "summary" => Some((theme::warning(), theme::warning_text(), 0.14)),
        _ => None,
    };
    let (bg, fg) = tint.map_or((s3(), theme::muted()), |(base, text, alpha)| (s3().blend(base.opacity(alpha)), text));
    div().flex_shrink_0().min_w(px(64.)).px(px(8.)).py(px(1.)).rounded_full().bg(bg).text_color(fg).text_size(px(11.))
        .flex().justify_center().child(tr(kind_key(kind)))
}

/// A etiqueta pequena (`Fixada`, `Rascunho`): no destaque quando `lit`.
pub(super) fn tag(text: String, lit: bool) -> Div {
    let line = theme::settings_card_border();
    div().flex_shrink_0().px(px(7.)).py(px(1.)).rounded_full().bg(s3()).border_1().text_size(px(11.))
        .border_color(if lit { line.blend(theme::accent().opacity(0.4)) } else { line })
        .text_color(if lit { theme::accent_text() } else { theme::muted() }).child(text)
}

/// Uma linha da lista de notas, igual para nota e decisão da equipe.
pub(super) struct Row {
    pub(super) id: SharedString,
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) excerpt: String,
    pub(super) draft: bool,
    pub(super) pinned: bool,
    /// Quantas vezes os agentes leram; equipe não conta.
    pub(super) uses: Option<u64>,
    pub(super) when: String,
    pub(super) selected: bool,
    /// Entrando (0 a 1) ou saindo (1 a 0).
    pub(super) shown: f32,
}

pub(super) fn note_row(row: Row) -> Stateful<Div> {
    let accent = theme::accent();
    let line = theme::settings_card_border();
    let excerpt = plain_preview(&row.excerpt);
    let meta = div().flex_shrink_0().ml_auto().flex().flex_col().items_end().text_size(px(11.5)).line_height(relative(1.5)).text_color(theme::faint())
        .children(row.uses.map(|n| div().id(SharedString::from(format!("{}-uses", row.id))).text_size(px(11.))
            .text_color(if n > 0 { theme::accent_text() } else { theme::faint() })
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("memory_page_uses_tip")).build(window, cx))
            .child(if n > 0 { tr("memory_page_uses").replace("{n}", &n.to_string()) } else { tr("memory_page_never_used") })))
        .child(row.when);
    div().id(row.id).w_full().flex().items_start().gap(px(10.)).p(px(10.)).rounded(px(10.)).cursor_pointer()
        .opacity(row.shown).when(row.shown < 1., |el| el.relative().left(px(-6. * (1. - row.shown))))
        .map(|el| if row.selected { el.bg(s2().blend(accent.opacity(0.10))).shadow(vec![ring(line.blend(accent.opacity(0.35)))]) } else { el.hover(|s| s.bg(s2())) })
        .child(div().mt(px(1.)).child(kind_chip(&row.kind)))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().flex().items_start().gap(px(6.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).line_height(relative(1.35)).text_color(theme::text())
                .when(row.draft, |el| el.child(div().mt(px(1.)).child(tag(tr("memory_page_team_draft_tag"), true))))
                .when(row.pinned, |el| el.child(div().id("pin").flex_shrink_0().mt(px(7.)).size(px(6.)).rounded_full().bg(theme::accent_text())
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("memory_page_pinned")).build(window, cx))))
                .child(div().flex_1().min_w_0().whitespace_normal().child(row.title)))
            .child(div().mt(px(2.)).text_size(px(12.)).text_color(theme::faint()).truncate().child(excerpt)))
        .child(meta)
}

/// Caracteres da linha que a prévia analisa: ela ocupa uma linha da lista, e o corpo pode ter 64 KiB numa linha só.
const PREVIEW_CHARS: usize = 400;

/// A primeira linha com texto, sem as marcas do markdown (títulos, negrito, crases, marcadores de lista, citação e
/// link), para a prévia de uma linha da lista.
pub(super) fn plain_preview(text: &str) -> String {
    let mut fenced = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") { fenced = !fenced; continue; }
        if fenced { continue; }
        let line = line.char_indices().nth(PREVIEW_CHARS).map_or(line, |(at, _)| &line[..at]);
        let plain = plain_line(line);
        if !plain.is_empty() { return plain; }
    }
    String::new()
}

fn plain_line(line: &str) -> String {
    if matches!(line, "---" | "***" | "___") { return String::new(); }
    let mut s = line;
    let hashes = s.len() - s.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && (s.len() == hashes || s[hashes..].starts_with(' ')) { s = s[hashes..].trim_start(); }
    while let Some(rest) = s.strip_prefix('>') { s = rest.trim_start(); }
    for bullet in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(bullet) { s = rest.trim_start(); break; }
    }
    if let Some((number, rest)) = s.split_once(". ") && !number.is_empty() && number.len() <= 3 && number.chars().all(|c| c.is_ascii_digit()) {
        s = rest.trim_start();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let (bytes, mut brackets, mut parens) = (s.as_bytes(), (usize::MAX, None), (usize::MAX, None));
    while let Some(c) = rest.chars().next() {
        // [texto](url) e ![alt](url) ficam só com o texto: o primeiro `]` depois do `[` precisa vir colado no `(`.
        let at = s.len() - rest.len();
        let link_at = if rest.starts_with("![") { Some(2) } else if c == '[' { Some(1) } else { None };
        if let Some(skip) = link_at && let Some(close) = next_byte(bytes, b']', at + skip, &mut brackets)
            && bytes.get(close + 1) == Some(&b'(') && let Some(end) = next_byte(bytes, b')', close + 2, &mut parens) {
            out.push_str(&s[at + skip..close]);
            rest = &s[end + 1..];
            continue;
        }
        if let Some(after) = ["**", "__", "~~"].iter().find_map(|m| rest.strip_prefix(m)) { rest = after; continue; }
        if c == '`' { rest = &rest[1..]; continue; }
        // _ênfase_ e *ênfase* de um caractere só saem quando abrem ou fecham palavra; o _ de snake_case fica.
        if c == '_' || c == '*' {
            let before = s[..s.len() - rest.len()].chars().next_back();
            let after = rest[1..].chars().next();
            let opens = !before.is_some_and(char::is_alphanumeric) && after.is_some_and(|a| !a.is_whitespace());
            let closes = before.is_some_and(|b| !b.is_whitespace()) && !after.is_some_and(char::is_alphanumeric);
            if opens || closes { rest = &rest[1..]; continue; }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.trim().to_owned()
}

/// A posição de `byte` a partir de `from`, guardando a última busca em `seen` (de onde, o que achou): as buscas só
/// andam para a frente, então cada trecho da linha é lido uma vez, por mais `[` que ela tenha. `usize::MAX` = nada lido.
fn next_byte(bytes: &[u8], byte: u8, from: usize, seen: &mut (usize, Option<usize>)) -> Option<usize> {
    let (start, found) = *seen;
    if from >= start && found.is_none_or(|f| f >= from) { return found; }
    let hit = bytes.get(from..).and_then(|tail| tail.iter().position(|b| *b == byte)).map(|p| from + p);
    *seen = (from, hit);
    hit
}

/// "N de M · as mais recentes primeiro", ou "N de pelo menos M" quando a busca parou no teto.
pub(super) fn shown_line(shown: usize, total: u64, capped: bool, sort: Sort) -> String {
    let key = if capped { "memory_page_shown_capped" } else {
        match sort { Sort::Recent => "memory_page_shown_recent", Sort::Used => "memory_page_shown_used", Sort::Never => "memory_page_shown_never" }
    };
    tr(key).replace("{n}", &shown.to_string()).replace("{total}", &total.to_string())
}

/// "1 nota" ou "N notas", pelas chaves do singular e do plural.
pub(super) fn counted(n: u64, one: &str, many: &str) -> String {
    if n == 1 { tr(one) } else { tr(many).replace("{n}", &n.to_string()) }
}

impl Hangar {
    pub(super) fn render_memory_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let place = self.settings_ui.memory_page.explorer.place.clone();
        let project = match &place { Some(PlaceKey::Project(id)) => self.settings_ui.memory_page.explorer.project(id).cloned(), _ => None };
        let label = project.as_ref().map(|p| p.label.clone()).unwrap_or_default();
        let teach_hint = match &place {
            Some(PlaceKey::Team) => tr("memory_page_teach_team"),
            Some(PlaceKey::Project(_)) => tr("memory_page_teach_project").replace("{projeto}", &label),
            Some(PlaceKey::Knowledge) => tr("memory_page_teach_knowledge"),
            _ => tr("memory_page_teach_personal"),
        };
        self.memory_hint(1, teach_hint, window, cx);
        let ex = &self.settings_ui.memory_page.explorer;
        let Some((search_in, teach_in, topic_in, teach_aria)) = ex.inputs.as_ref()
            .map(|i| (i.search.clone(), i.teach.clone(), i.topic.clone(), i.hints[1].clone())) else { return div() };
        let team = place == Some(PlaceKey::Team);
        let storage = ex.places.ok().map(|p| p.storage_dir.trim_end_matches('/').to_owned()).unwrap_or_default();
        let orgs = ex.places.ok().map(|p| p.team.orgs.clone()).unwrap_or_default();
        let (title, count, why, folder) = match &place {
            Some(PlaceKey::Project(_)) => (label.clone(), counted(project.as_ref().map_or(ex.list.total, |p| p.count), "memory_page_count_one", "memory_page_count"),
                tr("memory_page_why_project").replace("{pasta}", &project.as_ref().and_then(|p| p.path.as_deref()).map(home_short).unwrap_or_else(|| label.clone())),
                project.as_ref().map(|p| p.dir.clone())),
            Some(PlaceKey::Knowledge) => (tr("memory_page_place_knowledge"), counted(ex.layer_count("conhecimento").unwrap_or(0), "memory_page_count_one", "memory_page_count"),
                tr("memory_page_why_knowledge"), Some(format!("{storage}/_conhecimento"))),
            Some(PlaceKey::Team) => (tr("memory_page_place_team"), counted(ex.team.count().unwrap_or(0), "memory_page_team_count_one", "memory_page_team_count"),
                match orgs.as_slice() {
                    [one] => tr("memory_page_why_team").replace("{equipe}", &one.name).replace("{empresa}", &one.org_name),
                    _ => tr("memory_page_why_team_any"),
                }, None),
            _ => (tr("memory_page_place_personal"), counted(ex.layer_count("pessoal").unwrap_or(0), "memory_page_count_one", "memory_page_count"),
                tr("memory_page_why_personal"), Some(format!("{storage}/_pessoal"))),
        };
        let paused = ex.list.paused == Some(true);
        let pausing = ex.busy == Some(Busy::Pause);
        let anotando = project.as_ref().map(|p| {
            let weak = cx.entity().downgrade();
            let name = p.label.clone();
            let switch = toggle("memory-explorer-pause".into(), !paused, pausing, tr("memory_page_pause_label"), window, cx, move |on, _, cx| {
                let name = name.clone();
                let _ = weak.update(cx, |this, cx| this.memory_set_paused(!on, name, cx));
            });
            div().ml_auto().flex().items_center().gap(px(8.))
                .child(div().text_size(px(12.)).text_color(theme::faint()).whitespace_nowrap().child(tr(if paused { "memory_page_paused" } else { "memory_page_capturing" })))
                .child(switch)
        });
        let local = folder.as_deref().and_then(|f| self.memory_local_path(f)).is_some();
        let files = folder.map(|dir| {
            let shown = format!("{}/", home_short(&dir));
            div().mt(px(6.)).flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::faint())
                .child(svg_icon(ICON_FOLDER, 13., theme::faint()))
                .child(tr("memory_page_files_in"))
                .child(div().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(s2()).font_family(theme::MONO).text_size(px(11.5)).text_color(theme::body_text()).child(shown))
                .child(div().id("memory-explorer-open-folder").px(px(2.)).text_size(px(12.)).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline())
                    .child(tr(if local { "memory_page_open_folder" } else { "memory_page_copy_path" }))
                    .on_click(cx.listener(move |this, _, _, cx| this.memory_open_or_copy(dir.clone(), cx))))
        });
        let team_tools = team.then(|| self.render_memory_team_tools(cx));
        let ex = &self.settings_ui.memory_page.explorer;
        let search = search_field(&search_in, tr("memory_page_search"), false, window, cx);
        let sort = ex.sort;
        let weak = cx.entity().downgrade();
        let sorter = Button::new("memory-explorer-sort").ghost().small()
            .bg(theme::page_backdrop()).border_1().border_color(theme::border_strong()).rounded(px(8.)).px(px(10.)).py(px(5.)).text_size(px(12.5)).text_color(theme::text())
            .accessibility_label(tr("memory_page_sort"))
            .child(div().flex().items_center().gap(px(12.)).child(sort.label()).child(svg_icon(ICON_CHEVRON, 10., theme::muted())))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(160.));
                for choice in Sort::ALL {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(choice.label()).checked(choice == sort).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.memory_set_sort(choice, cx));
                    }));
                }
                menu
            });
        let kinds = div().flex().flex_wrap().gap(px(4.)).children(KINDS.into_iter().map(|(kind, label, tip)| {
            let on = ex.kind == kind;
            div().id(SharedString::from(format!("memory-explorer-kind-{}", kind.unwrap_or("all")))).px(px(10.)).py(px(3.)).rounded_full().cursor_pointer()
                .text_size(px(12.)).text_color(if on { theme::text() } else { theme::muted() })
                .when(on, |el| el.bg(s3())).shadow(vec![ring(if on { theme::border_strong() } else { theme::settings_card_border() })])
                .when(!on, |el| el.hover(|s| s.text_color(theme::text())))
                .when_some(tip, |el, tip| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tr(tip)).build(window, cx)))
                .child(tr(label))
                .on_click(cx.listener(move |this, _, _, cx| this.memory_set_kind(kind, cx)))
        }));
        let head = div().px(px(20.)).pt(px(18.)).pb(px(12.)).border_b_1().border_color(theme::settings_card_border())
            .child(div().flex().items_center().gap(px(10.))
                .child(div().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .child(div().flex_shrink_0().px(px(12.)).py(px(5.)).rounded_full().bg(s2()).shadow(vec![ring(theme::settings_card_border())])
                    .text_size(px(12.5)).text_color(theme::body_text()).whitespace_nowrap().child(count))
                .children(anotando))
            .child(div().mt(px(4.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(why))
            .children(files)
            .children(team_tools)
            .child(div().mt(px(12.)).flex().flex_wrap().items_center().gap(px(8.)).child(search).child(sorter).child(kinds));
        let knowledge = place == Some(PlaceKey::Knowledge);
        let teaching = ex.busy == Some(Busy::Teach);
        let empty = teach_in.read(cx).value().trim().is_empty();
        let teach_focused = teach_in.read(cx).focus_handle(cx).contains_focused(window, cx)
            || topic_in.read(cx).focus_handle(cx).contains_focused(window, cx);
        let teach = div().mx(px(8.)).mt(px(10.)).mb(px(6.)).flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(6.)).py(px(6.)).rounded(px(12.))
            .bg(theme::page_backdrop()).shadow(focus_ring(teach_focused))
            .when(knowledge, |el| el.child(div().w(px(110.)).flex_shrink_0().pr(px(8.)).border_r_1().border_color(theme::settings_card_border()).text_size(px(13.))
                .child(Input::new(&topic_in).appearance(false).xsmall().aria_label(tr("memory_page_teach_topic")))))
            .child(div().flex_1().min_w_0().text_size(px(13.)).child(Input::new(&teach_in).appearance(false).xsmall().aria_label(teach_aria)))
            .child(press("memory-explorer-teach", Look::Primary).px(px(11.)).py(px(5.)).rounded_full().text_size(px(12.5))
                .disabled(empty || teaching).when(empty || teaching, |el| el.opacity(0.45))
                .child(tr(if teaching { "memory_page_teach_saving" } else { "memory_page_teach_save" }))
                .on_click(cx.listener(|this, _, window, cx| this.memory_teach(window, cx))));
        let hint_key = match &place {
            Some(PlaceKey::Team) => tr("memory_page_teach_hint_team"),
            Some(PlaceKey::Project(_)) => tr("memory_page_teach_hint_project").replace("{projeto}", &label),
            Some(PlaceKey::Knowledge) => tr("memory_page_teach_hint_knowledge"),
            _ => tr("memory_page_teach_hint_personal"),
        };
        let failure = ex.teach_failure.clone();
        let hint = div().mx(px(10.)).mb(px(6.)).text_size(px(11.5)).text_color(theme::faint()).whitespace_normal().child(hint_key);
        let body = if team { self.render_memory_team_list(window, cx) } else { self.render_memory_note_list(window, cx) };
        let ex = &self.settings_ui.memory_page.explorer;
        let (head_scroll, list_scroll) = (ex.notes_head_scroll.clone(), ex.notes_list_scroll.clone());
        // O cabeçalho (título, busca, filtros e "Ensinar algo") fica parado e só a lista rola; em coluna baixa o
        // cabeçalho encolhe e rola sozinho, para a lista nunca sumir.
        div().flex().flex_col().min_w_0().min_h_0()
            .child(div().relative().flex_shrink(1.).min_h_0().flex().flex_col()
                .child(crate::app::nested_scroll::stop_wheel_when_scrollable(div().id("memory-notes-head").flex_shrink(1.).min_h_0().overflow_y_scroll().track_scroll(&head_scroll)
                    .flex().flex_col().child(head).child(teach).child(hint)
                    .children(failure.map(|f| div().mx(px(10.)).mb(px(6.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(f))),
                    head_scroll.clone()))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&head_scroll).mode(ScrollbarMode::Always))))
            .child(div().relative().flex_1().min_h(px(120.)).flex().flex_col()
                .child(crate::app::nested_scroll::stop_wheel_when_scrollable(div().id("memory-notes-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&list_scroll)
                    .px(px(12.)).pt(px(6.)).pb(px(12.)).child(body), list_scroll.clone()))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&list_scroll).mode(ScrollbarMode::Always))))
    }

    fn render_memory_note_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ex = &self.settings_ui.memory_page.explorer;
        let list = &ex.list;
        if let Some(error) = &list.error {
            return div().py(px(22.)).flex().flex_col().items_center().gap(px(10.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal()
                .child(tr("memory_page_list_failed").replace("{erro}", error))
                .child(press("memory-explorer-list-retry", Look::Plain).px(px(11.)).py(px(5.)).rounded_full().text_size(px(12.5)).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_memory_list(false, cx))));
        }
        if !list.loaded {
            return div().py(px(22.)).flex().justify_center().text_size(px(13.)).text_color(theme::faint()).child(tr("loading"));
        }
        if list.notes.is_empty() {
            let key = if !ex.query.is_empty() || ex.kind.is_some() { "memory_page_empty_filter" }
                else if matches!(ex.place, Some(PlaceKey::Project(_))) { "memory_page_empty_project" } else { "memory_page_empty_layer" };
            return div().py(px(22.)).px(px(10.)).flex().justify_center().text_size(px(13.)).text_color(theme::faint()).whitespace_normal().text_center().child(tr(key));
        }
        let now = chrono::Local::now();
        let (fresh, leaving) = (ex.fresh.clone(), ex.leaving.clone());
        let mut rows = Vec::new();
        for (n, item) in list.notes.iter().enumerate() {
            let id = item.note.id.clone();
            let mut shown = 1.;
            if let Some((fid, at)) = &fresh && *fid == id && !cx.reduce_motion() {
                let t = motion::PAGE_TOGGLE.ease(((at.elapsed().as_secs_f32()) / 0.3).min(1.));
                if t < 1. { motion::request_frame(window, cx); }
                shown = t;
            }
            if let Some((lid, at)) = &leaving && *lid == id {
                let t = if cx.reduce_motion() { 1. } else { motion::PAGE_TOGGLE.ease((at.elapsed().as_secs_f32() / 0.2).min(1.)) };
                if t < 1. { motion::request_frame(window, cx); }
                shown = 1. - t;
            }
            let row = note_row(Row {
                id: SharedString::from(format!("memory-note-{n}")),
                kind: item.note.kind.clone(),
                title: item.note.title.clone(),
                excerpt: item.note.body.clone(),
                draft: false,
                pinned: item.note.pinned,
                uses: Some(item.uses.reads),
                when: parse_local(&item.note.updated_at).map(|at| day_label(at, now, Day::Ago)).unwrap_or_default(),
                selected: ex.selected.as_deref() == Some(id.as_str()),
                shown,
            }).on_click(cx.listener(move |this, _, _, cx| this.load_memory_note(id.clone(), cx)));
            rows.push(row);
        }
        let more = list.next.map(|_| {
            let loading = list.more;
            div().flex().flex_col()
                .child(div().px(px(10.)).pt(px(8.)).text_size(px(12.5)).text_color(theme::faint())
                    .child(shown_line(list.notes.len(), list.total, list.capped, ex.sort)))
                .child(div().mx(px(10.)).mt(px(6.)).mb(px(4.)).flex().child(press("memory-explorer-more", Look::Plain).w_full().px(px(11.)).py(px(5.)).rounded_full()
                    .text_size(px(12.5)).disabled(loading)
                    .child(tr(if loading { "loading" } else { "memory_page_more" }))
                    .on_click(cx.listener(|this, _, _, cx| this.load_memory_list(true, cx)))))
        });
        div().flex().flex_col().children(rows).children(more)
    }
}

#[cfg(test)]
mod tests {
    use super::{Sort, plain_preview, shown_line};

    #[test]
    fn the_line_under_the_list_says_how_many_and_in_which_order() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(shown_line(30, 318, false, Sort::Recent), "30 de 318 · as mais recentes primeiro");
        assert_eq!(shown_line(30, 100, true, Sort::Recent), "30 de pelo menos 100");
    }

    #[test]
    fn the_list_preview_is_plain_text() {
        assert_eq!(plain_preview("## Build pesado\nresto"), "Build pesado");
        assert_eq!(plain_preview("\n\n- **Um** por vez, `cargo build`"), "Um por vez, cargo build");
        assert_eq!(plain_preview("```rust
let x = 1;
```\n1. Veja [o guia](https://x.dev) e ![fig](a.png)"), "Veja o guia e fig");
        assert_eq!(plain_preview("> citado ~~velho~~"), "citado velho");
        assert_eq!(plain_preview("#tag e snake_case_name"), "#tag e snake_case_name");
        assert_eq!(plain_preview("Um _itálico_ e *outro*, com my_var e 2 * 3"), "Um itálico e outro, com my_var e 2 * 3");
        assert_eq!(plain_preview("- [x] feito"), "feito");
        assert_eq!(plain_preview("---\n  "), "");
    }

    #[test]
    fn many_brackets_keep_the_link_label_and_stop_at_the_cap() {
        let open = "[".repeat(50);
        assert_eq!(plain_preview(&format!("{open}a](b) fim")), format!("{}a fim", &open[1..]));
        assert_eq!(plain_preview("[a] [b](c) e [d]"), "[a] b e [d]");
        let long = format!("{}](x)", "[".repeat(64 * 1024));
        assert_eq!(plain_preview(&long), "[".repeat(super::PREVIEW_CHARS));
    }
}
