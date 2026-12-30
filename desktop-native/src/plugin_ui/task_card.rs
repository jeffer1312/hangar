//! Cartão de passos que o mod põe no próprio lugar da faixa (`hangar:card:v1:`): o bloco que leva o marcador vira o
//! cartão nativo em qualquer estado (rodando, pronto ou com falha), sem subir para a barra do rodapé como o
//! `hangar:tasks:v1:`. Cada passo pode trazer subitens, que abrem com um clique, e um link.
use super::*;
use crate::app::{chrome, counted, steps_progress_ring, task_columns, task_glyph, task_grid, task_state_label, task_title_color};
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

/// Quantos passos terminaram bem, quantos ainda andam ou esperam e quantos falharam.
#[derive(Debug, PartialEq)]
struct Counts { done: usize, left: usize, failed: usize }

impl Card {
    fn is_error(&self) -> bool { status_is_error(self.status.as_deref()) }

    fn counts(&self) -> Counts {
        let of = |wanted: &[TaskStatus]| self.steps.iter().filter(|s| wanted.contains(&s.status)).count();
        Counts {
            done: of(&[TaskStatus::Completed, TaskStatus::Skipped]),
            left: of(&[TaskStatus::Pending, TaskStatus::InProgress]),
            failed: of(&[TaskStatus::Failed]),
        }
    }

    /// Sem nada a acompanhar e sem falha, o cartão nasce recolhido numa linha.
    fn minimized_by_default(&self) -> bool {
        let counts = self.counts();
        !self.is_error() && counts.left == 0 && counts.failed == 0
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

/// Aberto ou fechado como a pessoa escolheu (guardado no app); sem escolha, vale o padrão do estado. A escolha fica
/// gravada como tal, não como inversão do padrão: quando o padrão muda (o build termina), ela continua valendo igual.
fn chosen(view: &View, key: &str) -> Option<bool> {
    if view.open_steps.contains(&format!("{key}=open")) { Some(true) }
    else if view.open_steps.contains(&format!("{key}=closed")) { Some(false) }
    else { None }
}

fn choose(toggle: &Hover, key: &str, open: bool, window: &mut Window, cx: &mut App) {
    toggle(&format!("{key}=open"), open, window, cx);
    toggle(&format!("{key}=closed"), !open, window, cx);
}

fn open_link(id: String, url: String) -> AnyElement {
    Button::new(SharedString::from(id)).ghost().xsmall()
        .label(crate::i18n::tr("card_open"))
        .icon(chrome::small_icon(IconName::ExternalLink, 12., theme::muted()))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .into_any_element()
}

fn count_label(counts: &Counts) -> String {
    if counts.left > 0 { counted("tasks_left", counts.left) }
    else if counts.failed > 0 { counted("card_failed", counts.failed) }
    else { crate::i18n::tr("tasks_all_done") }
}

pub fn render(card: &Card, view: &View, width: Option<f32>) -> AnyElement {
    let compact = width.is_some_and(|w| w < 540.);
    let base = format!("plg-card-{}", card.id);
    let counts = card.counts();
    let ring = if card.is_error() || counts.failed > 0 { theme::warning() } else if counts.left == 0 { theme::success() } else { theme::accent() };
    let min_key = format!("card:{}", card.id);
    let expanded = chosen(view, &min_key).unwrap_or(!card.minimized_by_default());
    let heading = div().flex_1().min_w_0().flex().items_center().gap(px(8.))
        .when(compact, |el| el.flex_wrap().gap_y(px(2.)))
        .when(!card.title.is_empty(), |el| el.child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM)
            .text_color(theme::text()).child(card.title.clone())))
        .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).child(format!("· {}", count_label(&counts))))
        .children(card.note.clone().map(|note| div().min_w_0().truncate().text_size(px(12.5))
            .text_color(if status_is_alert(card.status.as_deref()) { theme::warning() } else { theme::muted() }).child(format!("· {note}"))));
    let minimize = view.toggle_steps.clone().map(|toggle| {
        let tip = crate::i18n::tr(if expanded { "tasks_minimize" } else { "tasks_expand" });
        Button::new(SharedString::from(format!("{base}-min"))).ghost().xsmall()
            .icon(chrome::small_icon(if expanded { IconName::Minus } else { IconName::ChevronDown }, 14., theme::muted()))
            .tooltip(tip.clone()).accessibility_label(tip)
            .on_click(move |_, window, cx| choose(&toggle, &min_key, !expanded, window, cx))
    });
    let header = div().flex().items_center().gap(px(10.))
        .child(steps_progress_ring(format!("{base}-ring"), 16., ring, counts.done, card.steps.len()))
        .child(heading)
        .children(card.url.clone().map(|url| open_link(format!("{base}-open"), url)))
        .children(minimize);
    let body = expanded.then(|| {
        let cells = card.steps.iter().map(|step| step_cell(card, step, view, &base)).collect();
        task_grid(cells, task_columns(width.unwrap_or_else(|| view.columns.map_or(0., |c| c as f32 * CELL_W)), card.steps.len()))
    });
    div().w_full().min_w_0().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(12.))
        .when(compact, |el| el.px(px(6.)).py(px(4.)))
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
    if step.status == TaskStatus::Completed || step.items.len() <= ITEMS_UNFOLDED {
        (step.items.iter().collect(), 0)
    } else {
        (step.items.iter().filter(|item| !done(item)).collect(), step.items.iter().filter(done).count())
    }
}

fn step_cell(card: &Card, step: &CardStep, view: &View, base: &str) -> AnyElement {
    let id = format!("{base}-step-{}", step.key);
    let key = format!("card:{}:{}", card.id, step.key);
    let opens = !step.items.is_empty() || step.url.is_some();
    let open = opens && chosen(view, &key).unwrap_or(step.open_by_default());
    let active = step.status == TaskStatus::InProgress;
    // Botão, não `div`: a linha que abre os jobs também se alcança pelo Tab e abre com Enter ou Espaço.
    let row = Button::new(SharedString::from(id.clone())).ghost().w_full().h(px(28.)).px(px(6.)).rounded(px(6.))
        .when(active, |el| el.bg(theme::accent_dim()))
        .accessibility_label(format!("{}: {}", step.title, task_state_label(step.status)))
        .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.))
            .child(task_glyph(format!("{id}-spin"), step.status, 14.))
            .child(div().flex_1().min_w_0().truncate().text_color(task_title_color(step.status))
                .when(step.status == TaskStatus::Skipped, |el| el.line_through()).child(step.title.clone()))
            .children(step.note.clone().map(|note| div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(note))));
    let row = match view.toggle_steps.clone().filter(|_| opens) {
        Some(toggle) => row.on_click(move |_, window, cx| choose(&toggle, &key, !open, window, cx)),
        None => row,
    };
    let (items, folded) = visible_items(step);
    let detail = open.then(|| div().pl(px(28.)).pr(px(6.)).pb(px(4.)).flex().flex_col().gap(px(1.))
        .when(folded > 0, |el| el.child(div().h(px(22.)).flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::CircleCheck, 12., theme::success()))
            .child(counted("card_items_done", folded))))
        .children(items.into_iter().enumerate().map(|(i, item)| div().h(px(22.)).flex().items_center().gap(px(8.)).text_size(px(12.5))
            .child(task_glyph(format!("{id}-item-{i}"), item.status, 12.))
            .child(div().min_w_0().truncate().text_color(task_title_color(item.status))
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
    fn finished_card_with_a_failure_counts_it_as_failed_not_as_left() {
        let step = |status| CardStep { key: "k".into(), title: "t".into(), status, note: None, url: None, items: Vec::new() };
        let card = Card { id: "c".into(), title: String::new(), status: Some("error".into()), note: None, url: None,
            steps: vec![step(TaskStatus::Completed), step(TaskStatus::Failed), step(TaskStatus::Skipped)] };
        assert_eq!(card.counts(), super::Counts { done: 2, left: 0, failed: 1 });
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
