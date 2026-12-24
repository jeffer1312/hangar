//! O popover do modo noite: ligar, o mostrador e as listas de sessões e de máquinas, no lugar do próprio popover.
use super::*;
use super::super::accounts::fold;
use gpui_kit::component::switch::Switch;

const WIDTH: f32 = 360.;
const DIAL: f32 = 196.;

/// O nome passa na busca, sem diferença de maiúscula nem de acento; `query` já vem de `fold`.
fn found(name: &str, query: &str) -> bool { fold(name).contains(query) }

/// A caixa das linhas, e o fio entre elas.
fn panel_box(rows: Vec<AnyElement>) -> Div {
    div().w_full().rounded(px(12.)).bg(theme::text().opacity(0.05)).flex().flex_col()
        .children(rows.into_iter().enumerate().map(|(at, row)| div().when(at > 0, |el| el.border_t_1().border_color(theme::border())).child(row)))
}

fn line() -> Div { div().w_full().min_h(px(40.)).px(px(13.)).py(px(8.)).flex().items_center().gap(px(11.)) }

fn note(text: String, color: Hsla) -> Div { div().text_size(px(12.5)).text_color(color).whitespace_normal().child(text) }

fn tone(on: bool) -> Hsla { if on { theme::text() } else { theme::muted() } }

impl Hangar {
    pub(super) fn open_night_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popups();
        let night = &mut self.night;
        (night.open, night.panel, night.opened_at) = (true, Panel::Main, Some(Instant::now()));
        if !night.busy { night.errors.clear(); }
        // O foco começa no mostrador: as setas já mudam a hora.
        self.night_dial_focus(cx).focus(window, cx);
        if !self.night.busy { self.night_read(window, cx); }
        self.night_redraw(cx);
    }

    pub(super) fn close_night_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popups();
        self.root_focus.focus(window, cx);
        self.night_redraw(cx);
    }

    /// Esc volta da lista ao popover, e dele fecha. Diz se havia o que fazer.
    pub(in crate::app) fn night_popover_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.night.open { return false; }
        if self.night.panel == Panel::Main { self.close_night_popover(window, cx) } else { self.night_panel(Panel::Main, window, cx) }
        true
    }

    fn night_dial_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.night.focus.get_or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    fn night_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.night.panel = panel;
        match panel {
            Panel::Main => self.night_dial_focus(cx).focus(window, cx),
            Panel::Sessions => {
                self.night.places = self.night.machines.iter().flat_map(|machine| self.sessions_of(&machine.key).iter().chain(self.linked.of(&machine.key))
                    .map(move |s| (Target::new(&machine.key, &s.name), (!s.hidden_from_list && !s.is_subagent()).then(|| s.last_activity.unwrap_or(0.))))).collect();
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("night_pick_search", &[])).clean_on_escape());
                self.night._search_events = Some(cx.subscribe(&input, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }));
                input.update(cx, |input, cx| input.focus(window, cx));
                self.night.search = Some(input);
            }
            Panel::Machines => {}
        }
        cx.notify();
    }

    /// O ponto segue o ponteiro; `pressed` é o primeiro toque, que perto do centro não muda nada.
    fn night_drag(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(bounds) = self.night.dial.get() else { return };
        let away = at - bounds.center();
        let (dx, dy) = (f32::from(away.x), f32::from(away.y));
        if pressed && dx.hypot(dy) < DIAL / 8. { return; }
        self.night.dragging = true;
        self.night_pick(calc::dial_minute(dx, dy), cx);
    }

    fn night_pick(&mut self, minute: u32, cx: &mut Context<Self>) {
        // A hora fora das 12 h volta para a ponta: é a ponta que fica escolhida.
        let minute = calc::minute_of(&calc::end_at(&Local::now(), minute));
        if self.night.minute == Some(minute) { return; }
        self.night.minute = Some(minute);
        self.notify_areas(panes::AreaSet::NONE, cx);
    }

    fn night_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let end = calc::minute_of(&self.night.end(&Local::now()));
        self.night_pick(calc::step_minute(end, forward), cx);
        self.night_changed(window, cx);
    }

    fn night_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.night.dragging) { self.night_changed(window, cx); }
    }

    fn night_toggle_session(&mut self, target: Target, included: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.night.keep(&target);
        if included { self.night.excluded.remove(&target); } else { self.night.excluded.insert(target); }
        self.night_changed(window, cx);
    }

    fn night_toggle_merge(&mut self, target: Target, can: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.night.keep(&target);
        self.night.release(target, can);
        self.night_changed(window, cx);
    }

    fn night_toggle_machine(&mut self, key: String, joins: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.night.on() {
            if joins { self.night.left_out.remove(&key); } else { self.night.left_out.insert(key); }
            cx.notify();
        } else if joins {
            self.night.joining.insert(key);
            self.night_changed(window, cx);
        } else { self.night_stop(Some(key), window, cx); }
    }

    pub(in crate::app) fn render_night_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = (f32::from(window.viewport_size().height) - 72.).max(200.);
        let content = match self.night.panel {
            Panel::Main => self.render_night_main(window, cx),
            Panel::Sessions => self.render_night_sessions(room, cx),
            Panel::Machines => self.render_night_machines(cx),
        };
        // Os ouvintes do arrasto só existem enquanto se arrasta, e valem também fora do popover.
        let weak = cx.entity().downgrade();
        let drag = self.night.dragging.then(|| canvas(|_, _, _| (), move |_, _, window, _| {
            let (moved, released) = (weak.clone(), weak.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture { return; }
                let _ = moved.update(cx, |this, cx| {
                    if event.pressed_button == Some(MouseButton::Left) { this.night_drag(event.position, false, cx) } else { this.night_drop(window, cx) }
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { let _ = released.update(cx, |this, cx| this.night_drop(window, cx)); }
            });
        }).absolute().size(px(0.)));
        div().id("night-popover").w(px(WIDTH)).max_h(px(room)).overflow_y_scroll().p(px(14.)).text_size(px(14.)).text_color(theme::text())
            .role(Role::Group).aria_label(tr_shared("night_title", &[]))
            .children(drag).child(content).into_any_element()
    }

    fn render_night_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let focus = self.night_dial_focus(cx);
        let now = Local::now();
        let night = &self.night;
        let (on, closing, today) = (night.on(), night.closing(), now.date_naive());
        let (end, left) = (night.end(&now), night.left(&now));
        // Estado que o servidor não leu vem sem horas: o popover mostra ligado e deixa desligar.
        let unread = on && night.clocked().is_none();
        let started = night.started().filter(|_| on);
        let ready = night.machines.iter().any(|machine| night.joins(machine));

        let closing_failed = night.machines.iter().any(Machine::closing_failed);
        let action = if on || closing_failed { night_button("night-off", tr_shared("night_turn_off", &[]), false, !night.stop_after, cx).loading(night.stop_after)
                .on_click(cx.listener(|this, _, window, cx| this.night_stop(None, window, cx))) }
            else { night_button("night-on", tr_shared("night_turn_on", &[]), true, ready && !closing && !night.busy, cx).loading(night.busy)
                .on_click(cx.listener(|this, _, window, cx| this.night_turn_on(window, cx))) };
        let header = div().mb(px(12.)).flex().items_center().justify_between().gap(px(8.))
            .child(round_button("night-close", IconName::Close, tr("close"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.close_night_popover(window, cx))))
            .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child(tr_shared("night_title", &[])))
            .child(action);

        let column = |label: String, value: String, sub: String| div().flex_1().flex().flex_col().items_center()
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(label))
            .child(div().text_size(px(23.)).line_height(px(30.)).font_weight(FontWeight::BOLD).font_features(tabular()).child(value))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).font_features(tabular()).child(sub));
        let hours = div().flex()
            .child(match started {
                Some(at) => column(tr_shared("night_started", &[]), calc::clock(&at), calc::day_word(at.date_naive(), today)),
                None => column(tr_shared("night_starts", &[]), tr_shared("night_now", &[]), calc::clock(&now)),
            })
            .child(column(tr_shared("night_ends", &[]), calc::clock(&end), calc::day_word(end.date_naive(), today)));

        let raw = if cx.reduce_motion() { 1. } else { night.opened_at.map_or(1., |at| motion::RING_FILL.raw(at)) };
        if raw < 1. { motion::request_frame(window, cx); }
        let minute = |at: &DateTime<Local>| calc::minute_of(at) as f32;
        let dial = Dial { start: minute(&started.unwrap_or(now)), now: started.filter(|_| left > 0.).map(|_| minute(&now)), end: minute(&end),
            grown: motion::RING_FILL.ease(raw) };
        let bounds = night.dial.clone();
        let step = |forward: bool| { let weak = cx.entity().downgrade(); move |window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| this.night_step(forward, window, cx));
        } };
        let (later, sooner) = (step(true), step(false));
        let dial = div().id("night-dial").mx_auto().mt(px(10.)).rounded_full().border_2().border_color(transparent_black()).cursor_grab()
            .track_focus(&focus).focus_visible(|el| el.border_color(theme::accent()))
            .role(Role::Slider).aria_label(tr_shared("night_dial_label", &[])).aria_value(calc::clock(&end))
            .aria_numeric_value(f64::from(calc::minute_of(&end))).aria_min_numeric_value(0.).aria_max_numeric_value(1435.)
            .aria_numeric_value_step(f64::from(calc::STEP))
            .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| later(window, cx))
            .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| sooner(window, cx))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| this.night_drag(event.position, true, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() { return; }
                let forward = match event.keystroke.key.as_str() { "right" | "up" => true, "left" | "down" => false, _ => return };
                this.night_step(forward, window, cx);
                cx.stop_propagation();
            }))
            .child(canvas(move |at, _, _| bounds.set(Some(at)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(dial_view(dial, DIAL, on.then(|| tr_shared("night_left_label", &[])), calc::duration(left)));

        let (all, out, merge) = night.counts();
        let sessions = if out == 0 { tr_shared("night_sessions_all", &[]) } else if out == all { tr_shared("night_sessions_none", &[]) }
            else { tr_shared("night_sessions_but", &[("count", &out.to_string())]) };
        let everyone_merges = night.all_released();
        let merge = if everyone_merges && merge > 0 && merge == all - out { tr_shared("night_sessions_all", &[]) } else if merge == 0 { tr_shared("night_sessions_none", &[]) } else { merge.to_string() };
        let joined = night.machines.iter().filter(|machine| night.joins(machine)).count();
        let machines = tr_shared("night_machines_of", &[("on", &joined.to_string()), ("total", &night.machines.len().to_string())]);
        // Antes da primeira resposta não há número a mostrar.
        let loading = night.machines.iter().all(|machine| machine.view.is_none() && machine.trouble.is_none());
        let row = |id: &'static str, label: String, value: String, panel: Panel| {
            let value = if loading { tr_shared("comum_carregando", &[]) } else { value };
            line().id(id).justify_between().cursor_pointer().hover(|el| el.bg(theme::hover())).rounded(px(12.))
                .focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover())).role(Role::Button).aria_label(format!("{label}: {value}"))
                .on_click(cx.listener(move |this, _, window, cx| this.night_panel(panel, window, cx)))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(div().flex().items_center().gap(px(4.)).text_color(theme::muted()).font_features(tabular()).child(value)
                    .child(chrome::small_icon(IconName::ChevronRight, 13., theme::muted())))
                .into_any_element()
        };
        let knows = |machine: &Machine| machine.view.as_ref().is_some_and(|view| view.merge_all.is_some());
        let outdated: Vec<&str> = night.machines.iter().filter(|machine| night.joins(machine) && machine.ready() && !knows(machine)).map(|machine| machine.label.as_str()).collect();
        let hint = if outdated.is_empty() { tr_shared("night_merge_all_hint", &[]) } else { tr_shared("night_merge_all_outdated", &[("machines", &outdated.join(", "))]) };
        let useless = !night.machines.iter().any(|machine| night.joins(machine) && knows(machine));
        let everyone = line().justify_between()
            .child(div().min_w_0().flex().flex_col().child(div().font_weight(FontWeight::MEDIUM).child(tr_shared("night_merge_all", &[])))
                .child(note(hint, theme::muted())))
            .child(Switch::new("night-merge-all").checked(everyone_merges).small().disabled(loading || unread || closing || useless)
                .accessibility_label(tr_shared("night_merge_all", &[]))
                .on_click(cx.listener(|this, on: &bool, window, cx| { this.night.merge_all = Some(*on); this.night_changed(window, cx); })))
            .into_any_element();
        let rows = panel_box(vec![row("night-sessions", tr_shared("night_sessions", &[]), sessions, Panel::Sessions), everyone,
            row("night-merge", tr_shared("night_can_merge", &[]), merge, Panel::Sessions),
            row("night-machines", tr_shared("night_machines", &[]), machines, Panel::Machines)]).mt(px(12.));

        // Nenhuma máquina serve: o motivo de cada uma fica à vista, sem precisar abrir a lista.
        let stuck = night.machines.iter().filter(|_| !ready && !on).filter_map(|machine| Some((machine.label.clone(), machine.trouble_text()?)));
        let failed: Vec<Div> = night.errors.iter().cloned().map(|error| (error, theme::warning())).chain(stuck.map(|why| (why, theme::muted())))
            .map(|((server, error), color)| note(tr_shared("night_failed_on", &[("server", &server), ("error", &error)]), color).mt(px(8.))).collect();
        div().child(header)
            .when(!unread, |el| el.child(hours).child(dial))
            .when(closing_failed, |el| el.child(note(tr_shared("night_closing_failed", &[]), theme::warning()).mt(px(8.))))
            .when(closing && !closing_failed, |el| el.child(div().mt(px(8.)).flex().items_center().justify_center().gap(px(8.))
                .child(chrome::Spinner::new("night-closing", IconName::LoaderCircle, px(13.), theme::muted()))
                .child(note(tr_shared("night_closing", &[]), theme::muted()))))
            .child(rows)
            .children(failed)
            .when(!on, |el| el.child(div().mt(px(10.)).flex().justify_center()
                .child(Button::new("night-history").ghost().small().rounded_full().accessibility_label(tr_shared("night_history", &[]))
                    .child(div().text_size(px(13.)).text_color(theme::accent_text()).child(tr_shared("night_history", &[])))
                    .on_click(cx.listener(|this, _, window, cx| this.open_night_history(window, cx))))))
    }

    /// Voltar, o título no meio e o mesmo espaço do outro lado.
    fn night_sub_header(&self, title: String, cx: &mut Context<Self>) -> Div {
        div().mb(px(10.)).flex().items_center().justify_between()
            .child(round_button("night-back", IconName::ChevronLeft, tr_shared("comum_voltar", &[]), cx)
                .on_click(cx.listener(|this, _, window, cx| this.night_panel(Panel::Main, window, cx))))
            .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child(title))
            .child(div().w(px(30.)))
    }

    /// Sessões e Podem mesclar são a mesma lista: a caixa põe a sessão na noite, a chave libera o merge.
    fn render_night_sessions(&mut self, room: f32, cx: &mut Context<Self>) -> Div {
        let night = &self.night;
        let query = night.search.as_ref().map(|input| fold(input.read(cx).value().trim())).unwrap_or_default();
        let mut groups: Vec<AnyElement> = Vec::new();
        for machine in night.machines.iter().filter(|machine| night.joins(machine)) {
            let rows: Vec<AnyElement> = night.listed(machine).into_iter().filter(|s| found(&s.name, &query)).map(|session| {
                let target = Target::new(&machine.key, &session.name);
                let (included, can) = (!night.excluded.contains(&target), night.merges(&machine.key, &session.name));
                let (pick, merge, id) = (target.clone(), target.clone(), target.id());
                line().justify_between()
                    .child(Checkbox::new(SharedString::from(format!("night-in-{id}"))).flex_1().min_w_0().checked(included)
                        .accessibility_label(session.name.clone())
                        .child(div().min_w_0().flex().flex_col()
                            .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(tone(included)).child(session.name.clone()))
                            .when(!included, |el| el.child(note(tr_shared("night_outside", &[]), theme::muted()))))
                        .on_click(cx.listener(move |this, on: &bool, window, cx| this.night_toggle_session(pick.clone(), *on, window, cx))))
                    .when(included, |el| el.child(Switch::new(SharedString::from(format!("night-merge-{id}"))).checked(can).small()
                        .accessibility_label(format!("{}: {}", session.name, tr_shared("night_can_merge_row", &[])))
                        .on_click(cx.listener(move |this, on: &bool, window, cx| this.night_toggle_merge(merge.clone(), *on, window, cx)))))
                    .into_any_element()
            }).collect();
            if rows.is_empty() { continue; }
            let first = groups.is_empty();
            groups.push(div().mt(px(if first { 10. } else { 14. })).mb(px(4.)).px(px(4.)).flex().justify_between().text_size(px(12.5)).text_color(theme::faint())
                .child(machine.label.clone()).when(first, |el| el.child(tr_shared("night_can_merge_row", &[]))).into_any_element());
            groups.push(panel_box(rows).into_any_element());
        }
        let waiting = night.pending > 0 && night.machines.iter().all(|machine| machine.view.is_none());
        let list = if !groups.is_empty() { div().children(groups) }
            else if waiting { super::super::costs::loading_state() }
            else { super::super::costs::empty_state(tr_shared("night_pick_empty", &[])) };
        let search = night.search.clone().map(|input| Input::new(&input).w_full().cleanable(true).aria_label(tr_shared("night_pick_search", &[]))
            .prefix(chrome::small_icon(IconName::Search, 13., theme::faint())));
        div().child(self.night_sub_header(tr_shared("night_sessions", &[]), cx))
            .children(search)
            .child(div().id("night-session-list").max_h(px((room - 160.).clamp(80., 380.))).overflow_y_scroll().child(list))
            .child(note(tr_shared(if night.all_released() { "night_new_sessions_merge_hint" } else { "night_new_sessions_hint" }, &[]), theme::muted()).mt(px(12.)).mx(px(4.)))
            .children(self.render_night_errors())
    }

    fn render_night_machines(&mut self, cx: &mut Context<Self>) -> Div {
        let night = &self.night;
        let rows: Vec<AnyElement> = night.machines.iter().map(|machine| {
            let (joins, trouble, key) = (night.joins(machine), machine.trouble_text(), machine.key.clone());
            // Desligada com o modo ligado nela segue marcada: ela continua a noite sozinha.
            let off = !machine.ready() || night.closing() || night.busy;
            line().child(Checkbox::new(SharedString::from(format!("night-machine-{key}"))).w_full().checked(joins).disabled(off)
                .accessibility_label(machine.label.clone())
                .child(div().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(tone(joins)).child(machine.label.clone()))
                    .children(trouble.map(|why| note(why, theme::muted()))))
                .on_click(cx.listener(move |this, on: &bool, window, cx| this.night_toggle_machine(key.clone(), *on, window, cx))))
                .into_any_element()
        }).collect();
        div().child(self.night_sub_header(tr_shared("night_machines", &[]), cx)).child(panel_box(rows)).children(self.render_night_errors())
    }

    /// O que falhou no último pedido, por máquina.
    fn render_night_errors(&self) -> Vec<Div> {
        self.night.errors.iter().map(|(server, error)| note(tr_shared("night_failed_on", &[("server", server), ("error", error)]), theme::warning()).mt(px(8.)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_search_finds_a_piece_of_the_name() {
        assert!(found("Billing-Totals", "totals") && found("billing", ""));
        assert!(!found("billing", "docs"));
        assert!(found("Sessão do site", &fold("SESSAO")) && found("sessao", &fold("sessão")));
    }
}
