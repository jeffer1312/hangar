//! O que o app fez pelo Hangar: as últimas, agrupadas por dia, e a lista inteira no mesmo cartão.
use super::*;
use super::page::{card, card_title};
use rules::{Action, Deed, DeedPage};

/// Quantas aparecem antes do "Ver tudo".
const BRIEF: usize = 5;
const PAD: f32 = 20.;

/// A ponta da lista que uma leitura traz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part { Newest, Older }

#[derive(Default)]
pub(super) struct History {
    deeds: Vec<Deed>,
    /// Há mais velhas que a última daqui.
    more: bool,
    loaded: bool,
    /// Servidor de antes deste histórico: o cartão não aparece.
    missing: bool,
    all: bool,
    /// O `last_deed` do app na última leitura das mais novas; `None` pede outra.
    seen: Option<Option<u64>>,
    failed: Option<Part>,
    newest: Option<Task<()>>,
    older: Option<Task<()>>,
}

impl History {
    #[cfg(any(test, debug_assertions))]
    pub(super) fn sample(read: DeedPage) -> Self { Self { deeds: read.items, more: read.more, loaded: true, ..Default::default() } }

    fn shown(&self) -> &[Deed] { &self.deeds[..if self.all { self.deeds.len() } else { self.deeds.len().min(BRIEF) }] }

    /// As mais novas chegaram: as páginas já abertas continuam embaixo delas.
    fn renew(&mut self, read: DeedPage) {
        let before = std::mem::replace(&mut self.deeds, read.items);
        let last = self.deeds.last().map(|deed| deed.id).filter(|_| read.more);
        let kept: Vec<Deed> = before.into_iter().filter(|deed| last.is_some_and(|last| deed.id < last)).collect();
        if kept.is_empty() { self.more = read.more; }
        self.deeds.extend(kept);
    }

    fn extend(&mut self, read: DeedPage) {
        let last = self.deeds.last().map(|deed| deed.id);
        self.deeds.extend(read.items.into_iter().filter(|deed| last.is_none_or(|last| deed.id < last)));
        self.more = read.more;
    }
}

/// Os mesmos do app do celular.
fn icon(action: Action) -> IconName {
    match action {
        Action::Listed => IconName::Monitor,
        Action::Opened => IconName::Terminal,
        Action::Sent => IconName::MessageCircle,
        Action::Answered => IconName::MessagesSquare,
        Action::Stopped => IconName::Square,
        Action::Closed => IconName::CircleX,
        Action::ReadSession => IconName::Eye,
        Action::Searched => IconName::Search,
        Action::MemoryRead | Action::MemorySaved => IconName::Bookmark,
        Action::MemoryRemoved => IconName::Trash,
        Action::Scheduled => IconName::Calendar,
        Action::Integration => IconName::Plug,
        Action::Browser => IconName::Globe,
        Action::Files => IconName::FileText,
        Action::Whatsapp => IconName::Smartphone,
        Action::Paused => IconName::Clock,
        Action::Other => IconName::Wrench,
    }
}

/// `app`: entra na chave do movimento, para trocar de app não herdar a entrada do outro.
fn row(app: &str, deed: &Deed, divided: bool, window: &mut Window, cx: &App) -> Stateful<Div> {
    let (title, detail) = rules::deed_text(deed);
    let time = clock(Some(deed.at as f64)).unwrap_or_default();
    let (ink, fill) = if deed.action == Action::Paused { (theme::warning_text(), theme::warning()) } else { (theme::accent_text(), theme::accent()) };
    let id = format!("outside-apps-deed-{app}-{}", deed.id);
    let enter = crate::motion::enter(SharedString::from(format!("{id}-in")), RISE, window, cx);
    let selector = format!("outside-apps-deed-{}", deed.id);
    let said = [title.as_str(), detail.as_str(), time.as_str()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(". ");
    div().id(SharedString::from(id)).debug_selector(move || selector).role(Role::ListItem).aria_label(said).relative().top(px((1. - enter) * 14.)).opacity(enter)
        .min_h(px(50.)).py(px(6.)).flex_shrink_0().flex().items_center().gap(px(12.)).when(divided, |el| el.border_t_1().border_color(theme::border()))
        .child(div().size(px(32.)).flex_shrink_0().rounded(px(9.)).bg(fill.opacity(0.15)).flex().items_center().justify_center().child(chrome::small_icon(icon(deed.action), 16., ink)))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(14.5)).line_height(px(19.)).font_weight(FontWeight::MEDIUM).child(title))
            .when(!detail.is_empty(), |el| el.child(div().truncate().text_size(px(13.)).line_height(px(18.)).text_color(theme::muted()).child(detail))))
        .child(div().flex_shrink_0().text_size(px(12.5)).font_features(chrome::tabular()).text_color(theme::faint()).child(time))
}

impl OutsidePage {
    /// Lê o que o app do cartão fez, se ainda não leu ou se ele fez algo desde então.
    pub(super) fn follow_history(&mut self, cx: &mut Context<Self>) {
        if let Some(app) = self.stale_history() { self.read_history(app, Part::Newest, cx); }
    }

    fn stale_history(&self) -> Option<String> {
        let app = self.shown()?;
        (self.histories.get(&app.id).and_then(|history| history.seen) != Some(app.last_deed)).then(|| app.id.clone())
    }

    fn read_history(&mut self, app: String, part: Part, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let last = self.view.as_ref().and_then(|view| view.apps.iter().find(|one| one.id == app)).and_then(|app| app.last_deed);
        let history = self.histories.entry(app.clone()).or_default();
        let edge = match part {
            Part::Newest => { history.seen = Some(last); history.deeds.first() }
            Part::Older if history.older.is_some() => return,
            Part::Older => history.deeds.last(),
        }.map(|deed| deed.id);
        let id = app.clone();
        let read = spawn_request(&self.runtime, async move {
            match part { Part::Newest => api.outside_history_since(&id, edge).await, Part::Older => api.outside_history(&id, edge).await }
        });
        let task = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| this.history_arrived(&app, part, read, cx));
        });
        match part { Part::Newest => history.newest = Some(task), Part::Older => history.older = Some(task) }
        cx.notify();
    }

    fn history_arrived(&mut self, app: &str, part: Part, read: Result<DeedPage, Failure>, cx: &mut Context<Self>) {
        let Some(history) = self.histories.get_mut(app) else { return };
        match part { Part::Newest => history.newest = None, Part::Older => history.older = None }
        match read {
            Ok(read) => {
                if history.failed == Some(part) { history.failed = None; }
                (history.loaded, history.missing) = (true, false);
                match part { Part::Newest => history.renew(read), Part::Older => history.extend(read) }
            }
            Err(error) if api::route_missing(&error) => history.missing = true,
            Err(error) => {
                if history.failed != Some(part) { crate::log_line(&format!("outside_apps: histórico não lido: {}", Hangar::fetch_failure(&error))); }
                history.failed = Some(part);
                // A próxima leitura da vista tenta de novo sozinha.
                if part == Part::Newest { history.seen = None; }
            }
        }
        cx.notify();
    }

    fn retry_history(&mut self, app: String, cx: &mut Context<Self>) {
        let Some(part) = self.histories.get_mut(&app).and_then(|history| history.failed.take()) else { return };
        self.read_history(app, part, cx);
        cx.notify();
    }

    fn toggle_history(&mut self, app: &str, cx: &mut Context<Self>) {
        if let Some(history) = self.histories.get_mut(app) { history.all = !history.all; }
        cx.notify();
    }

    pub(super) fn history(&self, app: &ConnectedApp, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let unread = History::default();
        let history = self.histories.get(&app.id).unwrap_or(&unread);
        if history.missing { return None; }
        let name = app.name();
        let toggle = (history.deeds.len() > BRIEF).then(|| {
            let (label, id) = (tr_shared(if history.all { "outside_apps_history_less" } else { "outside_apps_history_all" }, &[]), app.id.clone());
            div().id("outside-apps-history-all").debug_selector(|| "outside-apps-history-all".into()).role(Role::Button).aria_label(label.clone()).aria_expanded(history.all)
                .focusable().tab_stop(true).flex_shrink_0().px(px(6.)).py(px(3.)).mr(px(-6.)).rounded(px(6.)).border_1().border_color(transparent_black()).cursor_pointer()
                .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
                .text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_history(&id, cx)))
        });
        let mut el = card().debug_selector(|| "outside-apps-history".into()).px(px(PAD)).pt(px(16.)).pb(px(8.)).flex().flex_col()
            .child(div().min_h(px(26.)).flex().items_center().gap(px(12.))
                .child(card_title(tr_shared("outside_apps_history_title", &[("app", &name)]), 16.).flex_1().min_w_0()).children(toggle));
        let failed = history.failed.filter(|part| *part == Part::Newest || history.all);
        if history.deeds.is_empty() && failed.is_none() {
            let (empty, text) = (history.loaded, tr_shared("outside_apps_history_empty", &[]));
            return Some(el.child(div().id("outside-apps-history-status").role(Role::Status).aria_label(if empty { text.clone() } else { tr("loading") }).pt(px(6.)).pb(px(10.))
                .when(empty, |el| el.text_size(px(13.5)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(text))
                .when(!empty, |el| el.child(popup::skeleton("outside-apps-history-skeleton", 3)))));
        }
        let shown = history.shown();
        let days: Vec<_> = shown.iter().enumerate().map(|(index, deed)| (index, gallery::day_of(Some(deed.at as f64)))).collect();
        let today = chrono::Local::now().date_naive();
        for (group, (day, members)) in gallery::by_day(&days).into_iter().enumerate() {
            let title = day.map_or_else(|| tr("media_group_undated"), |day| gallery::day_text(gallery::day_name(day, today), true));
            el = el.child(div().debug_selector(move || format!("outside-apps-history-day-{group}")).mt(px(if group == 0 { 6. } else { 12. })).mb(px(2.))
                .text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(title));
            for (place, index) in members.into_iter().enumerate() { el = el.child(row(&app.id, &shown[index], place > 0, window, cx)); }
        }
        let id = app.id.clone();
        if failed.is_some() {
            return Some(el.child(div().pt(px(8.)).pb(px(10.)).flex().flex_wrap().items_center().gap(px(10.))
                .child(vault::field_error("outside-apps-history-error", tr_shared("outside_apps_history_failed", &[("app", &name)])))
                .child(div().debug_selector(|| "outside-apps-history-retry".into()).child(Button::new("outside-apps-history-retry").outline().small()
                    .label(tr_shared("outside_apps_retry", &[])).on_click(cx.listener(move |this, _, _, cx| this.retry_history(id.clone(), cx)))))));
        }
        let older = history.all && history.more;
        Some(el.when(older, |el| el.child(div().debug_selector(|| "outside-apps-history-older".into()).pt(px(6.)).pb(px(4.)).flex().justify_center()
            .child(Button::new("outside-apps-history-older").ghost().small().loading(history.older.is_some()).label(tr_shared("outside_apps_history_more", &[]))
                .on_click(cx.listener(move |this, _, _, cx| this.read_history(id.clone(), Part::Older, cx)))))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::page::tests::{draw, show};
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::{Modifiers, TestAppContext, VisualTestContext};

    const LONG_AGO: u64 = 1_700_000_000;

    /// De `newest` a `oldest`; as três mais novas são de dois dias depois das outras.
    fn read(newest: u64, oldest: u64, more: bool) -> DeedPage {
        let day = |id: u64| if newest - id < 3 { 2 * 86_400 } else { 0 };
        DeedPage { items: (oldest..=newest).rev().map(|id| Deed { id, at: LONG_AGO + day(id) + id, action: Action::Sent, target: Some("precos".into()), ok: true }).collect(), more }
    }

    fn ids(history: &History) -> Vec<u64> { history.deeds.iter().map(|deed| deed.id).collect() }

    /// A página do Muse com este histórico.
    fn open(history: History, cx: &mut TestAppContext) -> (Entity<OutsidePage>, &mut VisualTestContext) {
        let (page, cx) = show(preview::view(&[Kind::Muse], None), cx);
        page.update(cx, |page, cx| { page.histories.insert("muse".into(), history); cx.notify(); });
        draw(cx);
        (page, cx)
    }

    fn rows(cx: &mut VisualTestContext) -> usize {
        ["outside-apps-deed-1", "outside-apps-deed-2", "outside-apps-deed-3", "outside-apps-deed-4", "outside-apps-deed-5", "outside-apps-deed-6", "outside-apps-deed-7"]
            .into_iter().filter(|id| cx.debug_bounds(id).is_some()).count()
    }

    fn click(id: &'static str, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} fora da tela")).center();
        cx.simulate_click(at, Modifiers::default());
        draw(cx);
    }

    #[test]
    fn reading_again_keeps_the_pages_already_open() {
        let mut history = History::sample(read(40, 11, true));
        history.extend(read(10, 1, false));
        history.renew(read(42, 13, true));
        assert_eq!((ids(&history), history.more), ((1..=42).rev().collect(), false));
        history.renew(read(43, 20, false));
        assert_eq!((ids(&history), history.more), ((20..=43).rev().collect(), false), "o que o servidor já apagou sai");
    }

    #[test]
    fn the_first_page_says_whether_there_is_more() {
        let mut history = History::default();
        history.renew(read(40, 11, true));
        assert!(history.more);
        history.extend(read(12, 5, true));
        assert_eq!(ids(&history), (5..=40).rev().collect::<Vec<_>>(), "nenhuma entra duas vezes");
    }

    #[::gpui::test]
    fn five_by_day_then_all_then_the_older_ones(cx: &mut TestAppContext) {
        let (_, cx) = open(History::sample(read(7, 1, true)), cx);
        assert_eq!(rows(cx), 5);
        assert!(cx.debug_bounds("outside-apps-history-day-1").is_some() && cx.debug_bounds("outside-apps-history-day-2").is_none());
        assert!(cx.debug_bounds("outside-apps-history-older").is_none());
        click("outside-apps-history-all", cx);
        assert_eq!(rows(cx), 7);
        assert!(cx.debug_bounds("outside-apps-history-older").is_some());
        click("outside-apps-history-all", cx);
        assert_eq!(rows(cx), 5);
    }

    #[::gpui::test]
    fn only_something_new_done_by_the_app_asks_for_another_reading(cx: &mut TestAppContext) {
        let (page, cx) = open(History { seen: Some(Some(7)), ..History::sample(read(7, 1, false)) }, cx);
        let mut hear = |rev: u64, last_deed: u64| page.update(cx, |page, cx| {
            let mut view = preview::view(&[Kind::Muse], None);
            (view.rev, view.apps[0].last_deed) = (rev, Some(last_deed));
            page.receive(Ok(view), cx);
            page.stale_history()
        });
        assert_eq!(hear(2, 7), None, "a vista mudou, mas o app não fez nada");
        assert_eq!(hear(3, 8).as_deref(), Some("muse"));
    }

    #[::gpui::test]
    fn with_five_or_less_there_is_nothing_to_open(cx: &mut TestAppContext) {
        let (_, cx) = open(History::sample(read(5, 1, false)), cx);
        assert_eq!(rows(cx), 5);
        assert!(cx.debug_bounds("outside-apps-history-all").is_none());
    }

    #[::gpui::test]
    fn a_failure_offers_another_try_and_an_old_server_hides_the_card(cx: &mut TestAppContext) {
        let (page, cx) = open(History::default(), cx);
        let hear = |read: Result<DeedPage, Failure>, cx: &mut VisualTestContext| {
            page.update(cx, |page, cx| page.history_arrived("muse", Part::Newest, read, cx));
            draw(cx);
        };
        hear(Err(Failure::local("network_error")), cx);
        assert!(cx.debug_bounds("outside-apps-history-retry").is_some());
        hear(Ok(read(2, 1, false)), cx);
        assert!(cx.debug_bounds("outside-apps-history-retry").is_none() && rows(cx) == 2);
        hear(Err(Failure::local("network_error")), cx);
        assert!(cx.debug_bounds("outside-apps-history-retry").is_some() && rows(cx) == 2, "o que já se leu continua na tela");
        hear(Err(Failure { status: Some(404), ..Failure::local("network_error") }), cx);
        assert!(cx.debug_bounds("outside-apps-history").is_none());
    }
}
