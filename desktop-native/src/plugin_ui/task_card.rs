//! Cartão de passos que o mod põe no próprio lugar da faixa (`hangar:card:v1:`): o bloco que leva o marcador vira o
//! cartão nativo em qualquer estado (rodando, pronto ou com falha), sem subir para a barra do rodapé como o
//! `hangar:tasks:v1:`. Cada passo pode trazer subitens, que abrem com um clique, e um link.
use super::*;
use crate::app::{chrome, rows};
use gpui_kit::component::button::*;

pub const CARD_PREFIX: &str = "hangar:card:v1:";

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub note: Option<String>,
    pub url: Option<String>,
    pub steps: Vec<CardStep>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardStep {
    pub key: String,
    pub title: String,
    pub status: TaskStatus,
    pub note: Option<String>,
    pub url: Option<String>,
    pub items: Vec<CardItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardItem {
    pub title: String,
    pub status: TaskStatus,
    pub note: Option<String>,
}

impl Card {
    fn is_error(&self) -> bool { matches!(self.status.as_deref(), Some("error" | "failed")) }
    fn is_alert(&self) -> bool { matches!(self.status.as_deref(), Some("error" | "failed" | "waiting")) }

    /// Sem nada a acompanhar e sem falha, o cartão nasce recolhido numa linha.
    fn minimized_by_default(&self) -> bool {
        !self.is_error() && self.steps.iter().all(|s| matches!(s.status, TaskStatus::Completed | TaskStatus::Skipped))
    }
}

impl CardStep {
    /// O passo que roda ou falhou nasce aberto: é ali que está o que interessa.
    fn open_by_default(&self) -> bool { matches!(self.status, TaskStatus::InProgress | TaskStatus::Failed) }
}

fn field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn status_of(v: &Value) -> TaskStatus { parse_task_status(v.get("status").and_then(Value::as_str)) }

/// O cartão de um marcador `<Box key="hangar:card:v1:<json>" display="none" />`; sem passo válido, nada.
pub fn parse(node: &Value) -> Option<Card> {
    if node["type"] != "Box" || node["props"]["display"] != "none" { return None; }
    let raw = node["props"]["key"].as_str()?.strip_prefix(CARD_PREFIX)?;
    let v: Value = serde_json::from_str(raw).ok()?;
    let mut used = HashSet::new();
    let steps: Vec<CardStep> = v.get("steps")?.as_array()?.iter().enumerate().filter_map(|(i, s)| {
        let title = field(s, "title")?;
        let items = s.get("items").and_then(Value::as_array).map(|items| items.iter().filter_map(|item| Some(CardItem {
            title: field(item, "title")?, status: status_of(item), note: field(item, "note"),
        })).collect()).unwrap_or_default();
        let key = unique_key(field(s, "id").unwrap_or_else(|| i.to_string()), &mut used);
        Some(CardStep { key, title, status: status_of(s), note: field(s, "note"), url: safe_href(&s["url"]), items })
    }).collect();
    if steps.is_empty() { return None; }
    let id = field(&v, "id").unwrap_or_else(|| "card".to_owned()).replace([':', '#'], "-");
    Some(Card { id, title: field(&v, "title").unwrap_or_default(), status: field(&v, "status"), note: field(&v, "note"),
        url: safe_href(&v["url"]), steps })
}

/// O bloco que leva o marcador entre os filhos diretos é trocado pelo cartão.
pub fn in_host(v: &Value) -> Option<Card> { children(v).iter().find_map(parse) }

/// Chave do estado aberto/fechado, guardada no app; o valor conta como "mudado em relação ao padrão".
fn toggle_key(card: &Card, step: Option<&CardStep>) -> String {
    match step { Some(step) => format!("card:{}:{}", card.id, step.key), None => format!("card:{}", card.id) }
}

fn glyph(id: String, status: TaskStatus, size: f32) -> AnyElement {
    match status {
        TaskStatus::Pending => chrome::small_icon(IconName::CircleDashed, size, theme::faint()).into_any_element(),
        TaskStatus::InProgress => chrome::Spinner::new(SharedString::from(id), IconName::LoaderCircle, px(size), theme::accent()).into_any_element(),
        TaskStatus::Completed => chrome::small_icon(IconName::CircleCheck, size, theme::success()).into_any_element(),
        TaskStatus::Skipped => chrome::small_icon(IconName::Minus, size, theme::faint()).into_any_element(),
        TaskStatus::Failed => chrome::small_icon(IconName::CircleX, size, theme::warning()).into_any_element(),
    }
}

fn title_color(status: TaskStatus) -> Hsla {
    match status {
        TaskStatus::Completed | TaskStatus::Skipped => theme::muted(),
        TaskStatus::InProgress => theme::accent_text(),
        TaskStatus::Failed => theme::warning(),
        TaskStatus::Pending => theme::text(),
    }
}

fn open_link(id: String, url: String) -> AnyElement {
    Button::new(SharedString::from(id)).ghost().xsmall()
        .label(crate::i18n::tr("card_open"))
        .icon(chrome::small_icon(IconName::ExternalLink, 12., theme::muted()))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .into_any_element()
}

pub fn render(card: &Card, view: &View) -> AnyElement {
    let base = format!("plg-card-{}", card.id);
    let done = card.steps.iter().filter(|s| matches!(s.status, TaskStatus::Completed | TaskStatus::Skipped)).count();
    let left = card.steps.len() - done;
    let count = if left == 0 { crate::i18n::tr("tasks_all_done") } else { rows::counted("tasks_left", left) };
    let failed = card.is_error() || card.steps.iter().any(|s| s.status == TaskStatus::Failed);
    let ring = if failed { theme::warning() } else if left == 0 { theme::success() } else { theme::accent() };
    let min_key = toggle_key(card, None);
    let min_toggled = view.open_steps.contains(&min_key);
    let minimized = card.minimized_by_default() != min_toggled;
    let heading = div().flex_1().min_w_0().flex().items_center().gap(px(8.))
        .when(!card.title.is_empty(), |el| el.child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM)
            .text_color(theme::text()).child(card.title.clone())))
        .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).child(format!("· {count}")))
        .children(card.note.clone().map(|note| div().min_w_0().truncate().text_size(px(12.5))
            .text_color(if card.is_alert() { theme::warning() } else { theme::muted() }).child(format!("· {note}"))));
    let minimize = view.toggle_steps.clone().map(|toggle| {
        let tip = crate::i18n::tr(if minimized { "tasks_expand" } else { "tasks_minimize" });
        Button::new(SharedString::from(format!("{base}-min"))).ghost().xsmall()
            .icon(chrome::small_icon(if minimized { IconName::ChevronDown } else { IconName::Minus }, 14., theme::muted()))
            .tooltip(tip.clone()).accessibility_label(tip)
            .on_click(move |_, window, cx| toggle(&min_key, !min_toggled, window, cx))
    });
    let header = div().flex().items_center().gap(px(10.))
        .child(rows::steps_progress_ring(format!("{base}-ring"), 16., ring, done, card.steps.len()))
        .child(heading)
        .children(card.url.clone().map(|url| open_link(format!("{base}-open"), url)))
        .children(minimize);
    let body = (!minimized).then(|| steps_grid(card, view, &base));
    div().w_full().min_w_0().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(12.))
        .border_1().border_color(theme::border()).bg(theme::boxed())
        .child(header)
        .children(body)
        .into_any_element()
}

/// Acima disso, os subitens prontos de um passo que ainda roda ou falhou viram uma linha só: o que importa fica à vista.
const ITEMS_UNFOLDED: usize = 5;

/// Os subitens a mostrar e quantos prontos ficaram resumidos numa linha.
fn visible_items(step: &CardStep) -> (Vec<&CardItem>, usize) {
    let done = |item: &&CardItem| matches!(item.status, TaskStatus::Completed | TaskStatus::Skipped);
    if step.status == TaskStatus::Completed || step.items.len() <= ITEMS_UNFOLDED { return (step.items.iter().collect(), 0); }
    let folded = step.items.iter().filter(done).count();
    (step.items.iter().filter(|item| !done(item)).collect(), folded)
}

fn steps_grid(card: &Card, view: &View, base: &str) -> AnyElement {
    let cells: Vec<AnyElement> = card.steps.iter().map(|step| step_cell(card, step, view, base)).collect();
    let width = view.columns.map_or(0., |c| c as f32 * CELL_W);
    let cols = rows::task_columns(width, cells.len());
    let mut iter = cells.into_iter();
    let mut lines = Vec::new();
    loop {
        let chunk: Vec<AnyElement> = iter.by_ref().take(cols).collect();
        if chunk.is_empty() { break; }
        let pad = cols - chunk.len();
        lines.push(div().w_full().flex().items_start().gap(px(8.))
            .children(chunk.into_iter().map(|cell| div().flex_1().min_w_0().child(cell)))
            .children((0..pad).map(|_| div().flex_1().min_w_0())));
    }
    div().w_full().flex().flex_col().gap(px(2.)).children(lines).into_any_element()
}

fn step_cell(card: &Card, step: &CardStep, view: &View, base: &str) -> AnyElement {
    let id = format!("{base}-step-{}", step.key);
    let key = toggle_key(card, Some(step));
    let toggled = view.open_steps.contains(&key);
    let opens = !step.items.is_empty() || step.url.is_some();
    let open = opens && step.open_by_default() != toggled;
    let active = step.status == TaskStatus::InProgress;
    let row = div().id(SharedString::from(id.clone())).w_full().h(px(28.)).px(px(6.)).rounded(px(6.))
        .flex().items_center().gap(px(8.)).text_size(px(13.))
        .when(active, |el| el.bg(theme::accent_dim()))
        .child(glyph(format!("{id}-spin"), step.status, 14.))
        .child(div().flex_1().min_w_0().truncate().text_color(title_color(step.status))
            .when(step.status == TaskStatus::Skipped, |el| el.line_through()).child(step.title.clone()))
        .children(step.note.clone().map(|note| div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(note)));
    let row = match view.toggle_steps.clone().filter(|_| opens) {
        Some(toggle) => row.cursor_pointer().hover(|el| el.bg(theme::hover()))
            .on_click(move |_, window, cx| toggle(&key, !toggled, window, cx)).into_any_element(),
        None => row.into_any_element(),
    };
    let (items, folded) = visible_items(step);
    let detail = open.then(|| div().pl(px(28.)).pr(px(6.)).pb(px(4.)).flex().flex_col().gap(px(1.))
        .when(folded > 0, |el| el.child(div().h(px(22.)).flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::CircleCheck, 12., theme::success()))
            .child(rows::counted("card_items_done", folded))))
        .children(items.into_iter().enumerate().map(|(i, item)| div().h(px(22.)).flex().items_center().gap(px(8.)).text_size(px(12.5))
            .child(glyph(format!("{id}-item-{i}"), item.status, 12.))
            .child(div().min_w_0().truncate().text_color(title_color(item.status))
                .when(item.status == TaskStatus::Skipped, |el| el.line_through()).child(item.title.clone()))
            .children(item.note.clone().map(|note| div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(format!("· {note}"))))))
        .children(step.url.clone().map(|url| div().pt(px(2.)).child(open_link(format!("{id}-open"), url)))));
    div().w_full().min_w_0().flex().flex_col().child(row).children(detail).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{in_host, parse, Card, CardItem, CardStep, CARD_PREFIX};
    use crate::conversation::TaskStatus;
    use serde_json::{json, Value};

    fn marker(payload: Value) -> Value {
        json!({ "type": "Box", "props": { "key": format!("{CARD_PREFIX}{payload}"), "display": "none" } })
    }

    #[test]
    fn parse_reads_steps_items_notes_and_only_safe_links() {
        // Em partes: um `json!` só estoura o limite de recursão das macros do crate.
        let ci_items = json!([{ "title": "lint", "status": "completed" }, { "title": "" }]);
        let ci = json!({ "id": "ci", "title": "CI", "status": "completed", "note": "10/10", "url": "javascript:alert(1)", "items": ci_items });
        let win_items = json!([{ "title": "testes", "status": "in_progress", "note": "cargo test" }]);
        let win = json!({ "title": "Server Windows", "status": "in_progress", "url": "https://github.com/a/b/actions/runs/9", "items": win_items });
        let mut payload = json!({ "id": "wf:main", "title": "⎇ main 7a44dd8", "status": "in_progress", "note": "2/4 jobs" });
        payload["url"] = json!("https://github.com/a/b/pull/1");
        payload["steps"] = json!([ci, win, { "title": "  " }]);
        let card = parse(&marker(payload)).expect("cartão válido");
        assert_eq!(card.id, "wf-main");
        assert_eq!(card.url.as_deref(), Some("https://github.com/a/b/pull/1"));
        assert_eq!(card.steps.len(), 2, "passo sem título fica de fora");
        assert_eq!(card.steps[0].url, None, "link que não é http(s) não abre");
        assert_eq!(card.steps[0].items, vec![CardItem { title: "lint".into(), status: TaskStatus::Completed, note: None }]);
        assert_eq!(card.steps[1].key, "1");
        assert_eq!(card.steps[1].items[0].note.as_deref(), Some("cargo test"));
    }

    #[test]
    fn parse_refuses_markers_that_are_not_a_card() {
        assert!(parse(&marker(json!({ "steps": [] }))).is_none());
        assert!(parse(&json!({ "type": "Box", "props": { "key": format!("{CARD_PREFIX}não-json"), "display": "none" } })).is_none());
        let visible = json!({ "type": "Box", "props": { "key": format!("{CARD_PREFIX}{}", json!({ "steps": [{ "title": "a" }] })) } });
        assert!(parse(&visible).is_none(), "o marcador é sempre oculto");
    }

    #[test]
    fn host_with_card_marker_is_found_and_not_promoted_to_the_footer() {
        let host = json!({ "type": "Box", "props": {}, "children": [
            marker(json!({ "id": "c", "steps": [{ "title": "CI", "status": "completed" }] })),
            { "type": "Text", "props": {}, "children": ["✓ CI"] },
        ] });
        assert_eq!(in_host(&host).map(|c| c.id), Some("c".to_owned()));
        assert!(super::super::extract_task_lists(&host).is_empty(), "o cartão da faixa não vira lista do rodapé");
        assert_eq!(super::super::strip_task_hosts(&host), Some(host.clone()), "o bloco do cartão não sai da faixa");
    }

    #[test]
    fn long_unfinished_step_folds_its_done_items_into_one_line() {
        let item = |status| CardItem { title: "j".into(), status, note: None };
        let step = |status, items| CardStep { key: "k".into(), title: "t".into(), status, note: None, url: None, items };
        let mut jobs = vec![item(TaskStatus::Completed); 11];
        jobs.push(item(TaskStatus::Failed));
        let failed = step(TaskStatus::Failed, jobs.clone());
        let (shown, folded) = super::visible_items(&failed);
        assert_eq!((shown.len(), folded), (1, 11));
        assert_eq!(shown[0].status, TaskStatus::Failed);
        assert_eq!(super::visible_items(&step(TaskStatus::Completed, jobs)).1, 0, "workflow pronto aberto mostra todos");
        let few = vec![item(TaskStatus::Completed), item(TaskStatus::InProgress)];
        assert_eq!(super::visible_items(&step(TaskStatus::InProgress, few)).0.len(), 2, "poucos jobs ficam todos");
    }

    #[test]
    fn finished_card_starts_minimized_and_running_or_failed_steps_start_open() {
        let step = |status| CardStep { key: "k".into(), title: "t".into(), status, note: None, url: None, items: Vec::new() };
        let card = |status: Option<&str>, steps| Card { id: "c".into(), title: String::new(), status: status.map(str::to_owned), note: None, url: None, steps };
        assert!(card(None, vec![step(TaskStatus::Completed), step(TaskStatus::Skipped)]).minimized_by_default());
        assert!(!card(Some("error"), vec![step(TaskStatus::Completed)]).minimized_by_default(), "falha fica à vista");
        assert!(!card(None, vec![step(TaskStatus::InProgress)]).minimized_by_default());
        assert!(step(TaskStatus::InProgress).open_by_default());
        assert!(step(TaskStatus::Failed).open_by_default());
        assert!(!step(TaskStatus::Completed).open_by_default());
    }
}
