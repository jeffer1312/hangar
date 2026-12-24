//! A página do modo noite: o relatório da volta e as noites anteriores, com as máquinas juntas pelo id da noite.
use super::super::costs;
use super::super::recent::{ArchiveEntry, archive_entries};
use super::*;
use calc::{Joined, On};
use hangar_api::night::{NightFinished, NightPr};

const RING: f32 = 112.;

/// Sessão e detalhe na linha miúda; sem detalhe, só a sessão.
fn under(session: &str, detail: &str) -> String { if detail.is_empty() { session.to_owned() } else { format!("{session} · {detail}") } }

/// O que a noite traz, na ordem do anel: esperando, escolhas, terminou.
fn tallies(night: &Joined) -> [usize; 3] { [night.open_count(), night.choices.len(), night.finished.len()] }

fn labels() -> [String; 3] { ["night_waiting", "night_choices", "night_finished"].map(|key| tr_shared(key, &[])) }

fn colors() -> [Hsla; 3] { [theme::warning(), theme::accent(), theme::success()] }

fn ring(counts: [usize; 3], grown: f32) -> Div {
    let colors = colors();
    let arcs: Vec<(f32, f32, Hsla)> = calc::ring_shares(counts).into_iter()
        .map(|(at, from, share)| (from, (grown - from).clamp(0., share), colors[at])).filter(|(_, share, _)| *share > 0.).collect();
    let track = if counts.iter().all(|n| *n == 0) { theme::night_track() } else { transparent_black() };
    div().relative().size(px(RING)).flex_shrink_0().flex().items_center().justify_center()
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| chrome::paint_ring_on(bounds, RING * 109. / 120., RING * 13. / 120., track, &arcs, window))
            .absolute().top_0().left_0().size_full())
        .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).font_features(tabular()).child(counts[0].to_string()))
}

fn muted(text: String) -> Div { div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text) }

fn bold(text: String) -> Div { div().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(text) }

fn heading(text: String, first: bool) -> Div { div().mt(px(if first { 6. } else { 18. })).font_weight(FontWeight::SEMIBOLD).child(text) }

fn boxed() -> Div { div().w_full().rounded(px(14.)).bg(theme::text().opacity(0.05)) }

/// Cartão com o texto à esquerda e os botões à direita.
fn card(text: Div, actions: Vec<AnyElement>) -> Div {
    boxed().mt(px(10.)).px(px(14.)).py(px(13.)).flex().items_center().justify_between().gap(px(16.))
        .child(text.flex_1().min_w_0().flex().flex_col()).child(div().flex_shrink_0().flex().items_center().gap(px(8.)).children(actions))
}

/// O Autorizar de cada pedido, baixo e sem peso: a lista pode ter muitos.
fn allow_button(id: SharedString, label: String, about: &str, enabled: bool, cx: &App) -> Button {
    let over = theme::accent().opacity(0.28);
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(theme::accent_dim()).foreground(theme::accent_text()).hover(over).active(over))
        .h(px(30.)).px(px(13.)).rounded_full().flex_shrink_0().disabled(!enabled).when(!enabled, |el| el.opacity(0.5))
        .accessibility_label(format!("{label}: {about}"))
        .child(div().text_size(px(13.)).text_color(theme::accent_text()).font_weight(FontWeight::SEMIBOLD).child(label))
}

/// Como o PR está; clicar abre a página dele.
fn pr_link(id: String, pr: &NightPr) -> AnyElement {
    let label = calc::pr_label(pr);
    let text = div().flex_shrink_0().text_size(px(14.)).text_color(theme::muted()).child(label.clone());
    if pr.url.is_empty() { return text.into_any_element(); }
    let url = SharedString::from(pr.url.clone());
    text.id(SharedString::from(id)).cursor_pointer().hover(|el| el.text_color(theme::accent_text()))
        .focusable().tab_stop(true).focus_visible(|el| el.text_color(theme::accent_text())).role(Role::Link).aria_label(label)
        .on_click(move |event, window, cx| open_web_link(&url, event, window, cx)).into_any_element()
}

/// A conversa de quem usava `name` na hora `at`. Só uma sessão usa o nome por vez: é a primeira que parou dali em diante.
/// Sem nenhuma, ela foi retomada e segue viva; ou parou logo antes, e vale a última.
fn conversation(list: Vec<ArchiveEntry>, name: &str, at: f64) -> Option<ArchiveEntry> {
    let (live, mut closed): (Vec<_>, Vec<_>) = list.into_iter().filter(|entry| entry.name.as_deref() == Some(name)).partition(|entry| entry.live);
    closed.sort_by(|a, b| a.mtime.total_cmp(&b.mtime));
    match closed.iter().position(|entry| entry.mtime >= at) {
        Some(found) => Some(closed.swap_remove(found)),
        None => live.into_iter().next().or_else(|| closed.pop()),
    }
}

/// Consulta que falhou não é sessão sem PR.
fn unchecked_pr(item: &NightFinished) -> Option<String> { (item.pr.is_none() && item.pr_unchecked).then(|| tr_shared("night_pr_unchecked", &[])) }

fn period(night: &Joined) -> String {
    match (local(night.started_at), local(night.ended_at)) { (Some(start), Some(end)) => calc::period(&start, &end), _ => String::new() }
}

impl Hangar {
    pub(in crate::app) fn night_page_open(&self) -> bool { self.night.page.is_some() }

    pub(super) fn open_night(&mut self, id: String, from_history: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.night_show_page(Page::Night(id.clone()), from_history, window, cx);
        self.night.shown.insert(id);
    }

    pub(super) fn open_night_history(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.night_show_page(Page::History, false, window, cx); }

    fn night_show_page(&mut self, page: Page, from_history: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog { return; }
        self.close_pages(window, cx);
        self.close_assistant(window, cx);
        self.close_popups();
        self.command_panel = false;
        (self.night.page, self.night.from_history, self.night.drawn) = (Some(page), from_history, None);
        self.root_focus.focus(window, cx);
        self.load_night_reports(cx);
        cx.notify();
    }

    pub(in crate::app) fn close_night(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.page.take().is_some() {
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Voltar e Esc: da noite aberta pela lista à lista, do resto à conversa.
    pub(in crate::app) fn night_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.from_history { self.open_night_history(window, cx) } else { self.close_night(window, cx) }
    }

    fn load_night_reports(&mut self, cx: &mut Context<Self>) {
        self.night.reports_seq += 1;
        let seq = self.night.reports_seq;
        let sources = self.worktree_sources();
        let mut before: HashMap<String, Vec<NightReport>> = self.night.reports.drain(..).map(|shelf| (shelf.key, shelf.list)).collect();
        self.night.reports = sources.iter().map(|(key, label, _)| Shelf { key: key.clone(), label: label.clone(), loading: true, error: None,
            list: before.remove(key).unwrap_or_default() }).collect();
        self.night.join_reports();
        for (key, _, api) in sources {
            let answer = spawn_request(&self.runtime, async move { api.server_read(&["night", "reports"], &[], 15).await.and_then(decode::<Vec<NightReport>>) });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                let _ = this.update(cx, |this, cx| this.night_reports_received(seq, &key, answer, cx));
            }).detach();
        }
    }

    fn night_reports_received(&mut self, seq: u64, key: &str, answer: Result<Vec<NightReport>, Failure>, cx: &mut Context<Self>) {
        if self.night.reports_seq != seq { return; }
        // Máquina sem o recurso não tem noite nenhuma para mostrar, nem é falha.
        if answer.as_ref().is_err_and(api::route_missing) { self.night.reports.retain(|shelf| shelf.key != key); }
        if let Some(shelf) = self.night.reports.iter_mut().find(|shelf| shelf.key == key) {
            shelf.loading = false;
            match answer { Ok(list) => shelf.list = list, Err(error) => shelf.error = Some(failure_text(&error)) }
        }
        self.night.join_reports();
        self.night_mark_seen(key, cx);
        cx.notify();
    }

    /// A noite aberta foi vista: cada máquina dela fica sabendo.
    fn night_mark_seen(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(Page::Night(id)) = self.night.page.clone() else { return };
        let unseen = self.night.reports.iter_mut().find(|shelf| shelf.key == key).and_then(|shelf| shelf.list.iter_mut().find(|r| r.id == id && !r.seen));
        let Some(report) = unseen else { return };
        report.seen = true;
        if let Some(view) = self.night.machines.iter_mut().find(|machine| machine.key == key).and_then(|machine| machine.view.as_mut())
            && view.unseen.as_ref() == Some(&id) { view.unseen = None; }
        let (Some(api), Ok(body)) = (self.worktree_api(key), serde_json::to_value(NightAction::Seen { id })) else { return };
        let answer = spawn_request(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["night", "reports"], Some(body), 15).await });
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            // Sem a marca o relatório abriria de novo noutro aparelho: a falha aparece na página.
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(shelf) = this.night.reports.iter_mut().find(|shelf| shelf.key == key) { shelf.error = Some(failure_text(&error)); }
                cx.notify();
            });
        }).detach();
    }

    /// Autorizar ou trocar, na máquina dona do item; a resposta traz o relatório já com a mudança.
    pub(super) fn night_act(&mut self, server: String, action: NightAction, cx: &mut Context<Self>) {
        let (NightAction::Authorize { id, item } | NightAction::Change { id, item, .. }) = &action else { return };
        let key = (server, id.clone(), item.clone());
        if self.night.acting.get(&key) == Some(&Acting::Busy) { return; }
        let (Some(api), Ok(body)) = (self.worktree_api(&key.0), serde_json::to_value(&action)) else {
            self.night.acting.insert(key, Acting::Failed(tr_shared("night_machine_offline", &[])));
            self.night_item_changed(cx);
            return;
        };
        self.night.acting.insert(key.clone(), Acting::Busy);
        self.night_item_changed(cx);
        let answer = spawn_request(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["night", "reports"], Some(body), 30).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let now = match answer {
                    Ok(value) => { this.night_report_updated(&key.0, value); Acting::Done }
                    Err(error) => Acting::Failed(failure_text(&error)),
                };
                this.night.acting.insert(key, now);
                this.night_item_changed(cx);
            });
        }).detach();
    }

    /// Com o modo ainda ligado a troca devolve só um "ok": não há relatório a pôr no lugar.
    fn night_report_updated(&mut self, key: &str, value: Value) {
        let Ok(report) = decode::<NightReport>(value) else { return };
        let old = self.night.reports.iter_mut().find(|shelf| shelf.key == key).and_then(|shelf| shelf.list.iter_mut().find(|r| r.id == report.id));
        if let Some(old) = old {
            *old = report;
            self.night.join_reports();
        }
    }

    /// O item aparece na página e na nota da conversa.
    fn night_item_changed(&mut self, cx: &mut Context<Self>) {
        self.redraw_notice_lines(cx);
        cx.notify();
    }

    /// A sessão na lista de agora. A chave segue a que mudou de nome depois da noite.
    fn night_live(&self, server: &str, key: &str, name: &str) -> Option<&SessionInfo> {
        self.sessions_of(server).iter().find(|s| hangar_api::session::runtime_key(s.lifecycle_id.as_deref()) == Some(key))
            .or_else(|| self.target_session(&Target::new(server, name)))
    }

    fn night_open_session(&mut self, server: &str, key: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.night_live(server, key, name).map(|s| Target::new(server, &s.name)) else {
            window.push_notification(Notification::warning(tr_shared("erro_night_session_gone", &[])), cx);
            return;
        };
        self.close_pages(window, cx);
        self.open_target(&target, window, cx);
    }

    /// A conversa guardada da sessão que fechou, na máquina dela; `at` é a hora do último pedido.
    fn night_open_closed(&mut self, server: String, name: String, at: f64, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.finding { return; }
        let Some(api) = self.worktree_api(&server) else {
            window.push_notification(Notification::warning(tr_shared("night_machine_offline", &[])), cx);
            return;
        };
        self.night.finding = true;
        let page = self.night.page.clone();
        let answer = spawn_request(&self.runtime, async move { api.server_read(&["archive", "recent"], &[("cap", "100")], 15).await });
        cx.spawn_in(window, async move |this, cx| {
            let found = archive_entries(answer.await).map(|list| conversation(list, &name, at));
            let _ = this.update_in(cx, |this, window, cx| {
                this.night.finding = false;
                // Quem já foi para outra página não é tirado dela.
                if this.night.page != page { return; }
                match found {
                    Ok(Some(entry)) if entry.live => {
                        let row = this.sessions_of(&server).iter().find(|s| s.jsonl.as_ref().is_some_and(|path| path.contains(&entry.session_id)));
                        let Some(target) = row.map(|s| Target::new(&server, &s.name)) else {
                            window.push_notification(Notification::warning(tr_shared("night_conversation_missing", &[])), cx);
                            return;
                        };
                        this.close_pages(window, cx);
                        this.open_target(&target, window, cx);
                    }
                    Ok(Some(entry)) => this.night_show_closed(&server, entry, window, cx),
                    Ok(None) => window.push_notification(Notification::warning(tr_shared("night_conversation_missing", &[])), cx),
                    Err(error) => window.push_notification(Notification::error(error), cx),
                }
            });
        }).detach();
    }

    fn night_show_closed(&mut self, server: &str, entry: ArchiveEntry, window: &mut Window, cx: &mut Context<Self>) {
        // A conversa fechada só abre no servidor ativo. A sessão aberta sai antes: a troca a reabriria por cima.
        if !self.is_active_key(server) {
            let Some(machine) = self.server_entry(server).cloned() else {
                window.push_notification(Notification::warning(tr_shared("night_machine_offline", &[])), cx);
                return;
            };
            // O texto de cada tela fica com ela, como no `go_home`.
            self.stash_view_draft(cx);
            self.close_open_session(window, cx);
            self.reopen = None;
            self.load_view_draft(window, cx);
            self.activate_server(machine, window, cx);
            if !self.is_active_key(server) { return; }
        }
        self.close_pages(window, cx);
        self.open_closed(entry, window, cx);
    }

    pub(in crate::app) fn render_night(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Sai do estado durante o desenho, que pega `self` inteiro, e volta em seguida.
        let nights = std::mem::take(&mut self.night.nights);
        let loading = self.night.reports.iter().any(|shelf| shelf.loading);
        let failed: Vec<String> = self.night.reports.iter()
            .filter_map(|shelf| Some(tr_shared("night_failed_on", &[("server", &shelf.label), ("error", shelf.error.as_ref()?)]))).collect();
        let (title, body) = match self.night.page.clone() {
            Some(Page::Night(id)) => (tr_shared("night_title", &[]), nights.iter().find(|night| night.id == id).map(|night| self.render_night_report(night, window, cx))),
            _ => (tr_shared("night_history", &[]), (!nights.is_empty()).then(|| self.render_night_list(&nights, cx))),
        };
        self.night.nights = nights;
        let header = self.costs_header(title, |this, window, cx| this.night_back(window, cx), Vec::new(), cx);
        let retry = cx.listener(|this, _: &ClickEvent, _, cx| { this.load_night_reports(cx); cx.notify(); });
        // O que falhou numa máquina não esconde a noite das outras.
        let body = match body {
            Some(body) => div().child(body).when(!failed.is_empty(), |el| el.child(costs::error_state(failed.join("\n"), retry))),
            None if loading => costs::loading_state(),
            None if !failed.is_empty() => costs::error_state(failed.join("\n"), retry),
            None => costs::empty_state(tr_shared("night_history_empty", &[])),
        };
        let content = div().id("night-scroll").flex_1().min_h_0().overflow_y_scroll().child(body.w_full().px(px(44.)).py(px(30.)).text_size(px(14.5)));
        costs::page_frame(div().size_full().flex().flex_col().text_color(theme::text()).child(header).child(content))
    }

    fn render_night_list(&self, nights: &[Joined], cx: &mut Context<Self>) -> Div {
        let rows = nights.iter().enumerate().map(|(at, night)| {
            let (id, when) = (night.id.clone(), period(night));
            let counts = labels().into_iter().zip(tallies(night)).map(|(label, n)| format!("{label}: {n}")).collect::<Vec<_>>().join(" · ");
            div().id(SharedString::from(format!("night-row-{id}"))).px(px(14.)).py(px(11.)).flex().items_center().justify_between().gap(px(10.))
                .when(at > 0, |el| el.border_t_1().border_color(theme::border())).cursor_pointer().hover(|el| el.bg(theme::hover())).rounded(px(14.))
                .focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover())).role(Role::Button).aria_label(format!("{when}. {counts}"))
                .on_click(cx.listener(move |this, _, window, cx| this.open_night(id.clone(), true, window, cx)))
                .child(div().min_w_0().flex().flex_col().child(div().font_weight(FontWeight::MEDIUM).font_features(tabular()).child(when)).child(muted(counts)))
                .child(chrome::small_icon(IconName::ChevronRight, 15., theme::muted()))
        }).collect::<Vec<_>>();
        div().flex().justify_center().child(boxed().max_w(px(700.)).children(rows))
    }

    fn render_night_report(&mut self, night: &Joined, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // O anel desenha uma vez: reabrir a mesma noite pela atualização da lista não o recomeça.
        if self.night.drawn.as_ref().is_none_or(|(id, _)| *id != night.id) { self.night.drawn = Some((night.id.clone(), Instant::now())); }
        let raw = if cx.reduce_motion() { 1. } else { self.night.drawn.as_ref().map_or(1., |(_, at)| motion::RING_FILL.raw(*at)) };
        if raw < 1. { motion::request_frame(window, cx); }

        let counts = tallies(night);
        let tally = tr_shared(if counts[0] == 1 { "night_waiting_ring_one" } else { "night_waiting_ring" }, &[]);
        let rows = labels().into_iter().zip(counts).zip(colors()).enumerate().map(|(at, ((label, n), color))| {
            div().min_h(px(46.)).py(px(11.)).flex().items_center().justify_between().gap(px(10.)).when(at > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(div().flex().items_center().gap(px(9.)).child(div().size(px(8.)).rounded_full().bg(color)).child(div().font_weight(FontWeight::MEDIUM).child(label)))
                .child(div().text_size(px(14.)).text_color(theme::muted()).font_features(tabular()).child(n.to_string()))
        });
        let left = div().w(px(330.)).max_w_full().flex_shrink_0()
            .child(div().text_size(px(27.)).line_height(px(34.)).font_weight(FontWeight::BOLD).child(tr_shared("night_report_title", &[])))
            .child(muted(period(night)).font_features(tabular()))
            .child(boxed().mt(px(18.)).pt(px(14.)).px(px(14.)).pb(px(4.))
                .child(div().flex().items_center().gap(px(16.)).child(ring(counts, motion::RING_FILL.ease(raw)))
                    .child(div().w(px(110.)).text_size(px(22.)).line_height(px(26.5)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(tally)))
                .child(div().mt(px(8.)).children(rows)))
            .child(div().mt(px(14.)).flex().child(Button::new("night-all").ghost().small().rounded_full().accessibility_label(tr_shared("night_history", &[]))
                .child(div().text_size(px(13.)).text_color(theme::accent_text()).child(tr_shared("night_history", &[])))
                .on_click(cx.listener(|this, _, window, cx| this.open_night_history(window, cx)))));

        // O que acabou de ser autorizado fica à vista, com a confirmação.
        let shown = night.waiting.iter()
            .filter(|on| !on.item.resolved || self.night.acting(&on.server, &night.id, &on.item.id) == Some(&Acting::Done));
        let waiting: Vec<Div> = calc::groups(shown).iter().map(|group| self.render_night_group(&night.id, group, cx)).collect();
        let choices: Vec<Div> = night.choices.iter().map(|on| self.render_night_choice(&night.id, on, cx)).collect();
        let finished: Vec<Div> = night.finished.iter().enumerate().map(|(at, on)| {
            div().min_h(px(46.)).px(px(14.)).py(px(11.)).flex().items_center().justify_between().gap(px(10.))
                .when(at > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(div().min_w_0().flex().flex_col().child(div().font_weight(FontWeight::MEDIUM).child(on.item.session.clone()))
                    .when(!on.item.summary.is_empty(), |el| el.child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(on.item.summary.clone()))))
                .children(on.item.pr.as_ref().map(|pr| pr_link(format!("night-done-pr-{at}"), pr)))
                .children(unchecked_pr(&on.item).map(|text| div().flex_shrink_0().text_size(px(14.)).text_color(theme::muted()).child(text)))
        }).collect();
        let nothing = waiting.is_empty();
        let right = div().flex_1().flex_basis(px(420.)).max_w(px(700.)).min_w_0()
            .child(heading(tr_shared("night_start_here", &[]), true))
            .children(waiting)
            .when(nothing, |el| el.child(muted(tr_shared("night_nothing_waiting", &[])).mt(px(10.))))
            .when(!choices.is_empty(), |el| el.child(heading(tr_shared("night_choices", &[]), false)).children(choices))
            .when(!finished.is_empty(), |el| el.child(heading(tr_shared("night_finished", &[]), false)).child(boxed().mt(px(12.)).children(finished)))
            .when(!night.working.is_empty(), |el| el.child(muted(tr_shared("night_still_working", &[("names", &night.working.join(", "))])).mt(px(14.))));
        // Sem largura para as duas, a da direita desce.
        div().flex().flex_wrap().items_start().gap(px(44.)).child(left).child(right)
    }

    /// O cartão de uma sessão: do que ela trata em cima, os pedidos dela embaixo.
    fn render_night_group(&self, report: &str, group: &calc::Group, cx: &mut Context<Self>) -> Div {
        let (first, closed) = (group.items[0], group.closed);
        let (server, session) = (&first.server, &first.item.session);
        let about = if closed { Some(tr_shared("night_session_closed", &[])) }
            else { self.night_live(server, &first.item.key, session).and_then(|s| s.description.clone()).filter(|text| !text.is_empty()) };
        let machine = self.night.reports.iter().find(|shelf| shelf.key == *server).filter(|_| self.night.reports.len() > 1).map(|shelf| shelf.label.clone());
        let label = [Some(session.clone()), machine.clone(), about.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let (target, key, name, at) = (server.clone(), first.item.key.clone(), session.clone(), group.items.iter().map(|on| on.item.at).fold(0., f64::max));
        let head = div().id(SharedString::from(format!("night-open-{server}-{closed}-{}", first.item.id))).px(px(14.)).py(px(10.)).flex().items_center().gap(px(10.))
            .rounded_t(px(14.)).cursor_pointer().hover(|el| el.bg(theme::hover())).focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover()))
            .role(Role::Button).aria_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                if closed { this.night_open_closed(target.clone(), name.clone(), at, window, cx) } else { this.night_open_session(&target, &key, &name, window, cx) }
            }))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().flex().flex_wrap().items_baseline().gap_x(px(8.))
                    .child(bold(session.clone()).min_w_0().when(closed, |el| el.text_color(theme::muted())))
                    .children(machine.map(|machine| div().text_size(px(12.)).text_color(theme::faint()).child(machine))))
                .children(about.map(|text| muted(text).line_clamp(2))))
            .child(chrome::small_icon(IconName::ChevronRight, 15., theme::muted()));
        let rows: Vec<Div> = group.items.iter().map(|on| self.render_night_waiting(report, on, closed, cx)).collect();
        boxed().mt(px(10.)).child(head).children(rows)
    }

    fn render_night_waiting(&self, report: &str, on: &On<NightWaiting>, closed: bool, cx: &mut Context<Self>) -> Div {
        let (item, server) = (&on.item, &on.server);
        let acting = self.night.acting(server, report, &item.id);
        let element = format!("{server}-{report}-{}", item.id);
        let title = calc::kind_label(item);
        let command = item.resolved || item.can_authorize();
        let whole = self.night.unfolded.contains(&element);
        let mut text = div().id(SharedString::from(format!("night-ask-{element}"))).min_w_0().flex().flex_col()
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).whitespace_normal().when(closed, |el| el.text_color(theme::muted())).child(title.clone()));
        if !item.detail.is_empty() {
            let detail = muted(item.detail.clone()).when(command, |el| el.font_family(theme::MONO).text_size(px(12.)))
                .when(!whole, |el| if command { el.truncate() } else { el.line_clamp(2) });
            let key = element.clone();
            text = text.child(detail).cursor_pointer().focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover()))
                .role(Role::Button).aria_expanded(whole).aria_label(format!("{title}. {}", item.detail))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.night.unfolded.remove(&key) { this.night.unfolded.insert(key.clone()); }
                    cx.notify();
                }));
        }
        let action = if item.resolved {
            Some(div().flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(13.)).text_color(theme::success_text())
                .child(chrome::small_icon(IconName::Check, 14., theme::success_text())).child(tr_shared("night_authorized", &[])).into_any_element())
        } else if item.can_authorize() && !closed {
            let label = tr_shared(if item.kind == "merge" && item.target.is_none() { "night_do_merge" } else { "night_authorize" }, &[]);
            let (report, target, id) = (report.to_owned(), server.clone(), item.id.clone());
            let busy = acting == Some(&Acting::Busy);
            Some(allow_button(SharedString::from(format!("night-go-{element}")), label, &title, !busy, cx).loading(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.night_act(target.clone(), NightAction::Authorize { id: report.clone(), item: id.clone() }, cx);
                })).into_any_element())
        } else { None };
        div().min_h(px(50.)).pl(px(14.)).pr(px(10.)).py(px(7.)).flex().items_center().gap(px(12.)).border_t_1().border_color(theme::border())
            .child(div().flex_1().min_w_0().flex().flex_col().child(text)
                .children(item.pr.as_ref().map(|pr| div().flex().child(pr_link(format!("night-pr-{element}"), pr))))
                .children(night_failure(acting)))
            .children(action)
    }

    fn render_night_choice(&self, report: &str, on: &On<NightChoice>, cx: &mut Context<Self>) -> Div {
        let (item, server) = (&on.item, &on.server);
        let acting = self.night.acting(server, report, &item.id);
        let when = local(item.at).map(|at| calc::clock(&at)).unwrap_or_default();
        let followed = match calc::followed(item) {
            // A resposta sai na cor de destaque, depois do rótulo.
            Some(answer) => div().flex().gap(px(4.)).text_size(px(13.)).text_color(theme::muted())
                .child(div().flex_shrink_0().child(tr_shared("night_followed", &[("answer", "")]).trim_end().to_owned()))
                .child(div().min_w_0().text_color(theme::accent_text()).whitespace_normal().child(answer.to_owned())),
            None => muted(tr_shared("night_decided", &[])),
        };
        let (busy, report, target, choice) = (acting == Some(&Acting::Busy), report.to_owned(), server.clone(), item.clone());
        let change = night_button(SharedString::from(format!("night-change-{server}-{}", item.id)), tr_shared("night_change", &[]), false, !busy, cx).loading(busy)
            .on_click(cx.listener(move |this, _, window, cx| this.open_night_change(target.clone(), report.clone(), choice.clone(), window, cx)));
        card(div().child(muted(under(&item.session, &when)).font_features(tabular())).child(bold(item.question.clone())).child(followed)
            .children(night_failure(acting)), vec![change.into_any_element()])
    }
}

/// O motivo de o último pedido do item não ter ido.
fn night_failure(acting: Option<&Acting>) -> Option<Div> {
    match acting { Some(Acting::Failed(why)) => Some(muted(why.clone()).text_color(theme::warning_text())), _ => None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn joined(resolved: [bool; 2]) -> Joined {
        let waiting = resolved.map(|resolved| NightWaiting { resolved, ..Default::default() }).to_vec();
        let report = NightReport { id: "n-1".into(), waiting, choices: vec![NightChoice::default()], ..Default::default() };
        calc::join([("a", [report].as_slice())]).remove(0)
    }

    #[test]
    fn the_ring_counts_only_what_still_waits() {
        assert_eq!(tallies(&joined([false, false])), [2, 1, 0]);
        assert_eq!(tallies(&joined([true, false])), [1, 1, 0]);
    }

    #[test]
    fn a_pull_request_that_was_not_checked_is_not_a_missing_one() {
        let item = |pr: Option<NightPr>, pr_unchecked| NightFinished { pr, pr_unchecked, ..Default::default() };
        assert!(unchecked_pr(&item(None, true)).is_some_and(|text| !text.contains("night_")));
        assert!(unchecked_pr(&item(None, false)).is_none() && unchecked_pr(&item(Some(NightPr::default()), true)).is_none());
    }

    #[test]
    fn a_reused_name_opens_the_conversation_that_asked() {
        let entry = |id: &str, mtime: f64, live: bool| serde_json::from_value::<ArchiveEntry>(
            serde_json::json!({"project": "p", "session_id": id, "name": "voz", "mtime": mtime, "live": live})).unwrap();
        let found = |list: &[ArchiveEntry]| conversation(list.to_vec(), "voz", 100.).map(|entry| entry.session_id);
        let (before, asked, after, resumed) = (entry("antes", 99., false), entry("pediu", 500., false), entry("depois", 900., false), entry("viva", 950., true));
        assert_eq!(found(&[after, resumed.clone(), asked, before.clone()]).as_deref(), Some("pediu"));
        assert_eq!(found(&[before.clone(), resumed]).as_deref(), Some("viva"), "retomada");
        assert_eq!(found(&[before]).as_deref(), Some("antes"));
        assert!(found(&[]).is_none());
    }

    #[test]
    fn a_line_without_detail_shows_the_session_alone() {
        assert_eq!(under("site", ""), "site");
        assert!(under("site", "build").starts_with("site") && under("site", "build").ends_with("build"));
    }
}
