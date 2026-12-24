//! Limite do autocompact do Claude, no servidor da conversa aberta: o mesmo controle no cartão do anel de contexto e no aviso
//! de compactação da conversa. A página Avançado edita o mesmo campo pelo rascunho dela (`server_config.rs`).
use super::*;
use super::device::Remote;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

pub(super) use hangar_api::session::AUTO_COMPACT_KEY as KEY;
pub(crate) const MIN: i64 = (hangar_api::session::AUTO_COMPACT_FLOOR / 1000) as i64;
pub(crate) const MAX: i64 = 1000;
pub(crate) const STEP: i64 = 50;

/// Onde o controle está aberto: um lugar por vez.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place { Card, Notice(String) }

#[derive(Default)]
pub(super) struct CompactLimit {
    place: Option<Place>,
    /// O limite gravado no servidor, relido a cada abertura.
    saved: Remote<Option<i64>>,
    /// O que foi mexido e ainda não gravado; `Some(None)` = deixar o Claude escolher.
    picked: Option<Option<i64>>,
    saving: bool,
    save_seq: u64,
    /// O último Salvar falhou: o valor pode estar no servidor sem ter chegado a todas as contas, e segue podendo ser reenviado.
    undelivered: bool,
    done: bool,
    error: Option<String>,
    slider: Option<(Entity<SliderState>, FocusHandle, Subscription)>,
}

impl CompactLimit {
    pub(super) fn open_at(&self, place: &Place) -> bool { self.place.as_ref() == Some(place) }
    fn current(&self) -> Option<i64> { self.picked.unwrap_or_else(|| self.saved.ok().copied().flatten()) }
    fn dirty(&self) -> bool { self.saved.ok().zip(self.picked.as_ref()).is_some_and(|(saved, picked)| saved != picked) }
    fn can_save(&self) -> bool { self.dirty() || self.undelivered }
    /// Fecha e esquece o que não foi salvo; a resposta em voo é descartada.
    pub(super) fn close(&mut self) {
        self.saved.reset();
        self.save_seq += 1;
        (self.place, self.picked, self.saving, self.undelivered, self.done, self.error) = (None, None, false, false, false, None);
    }
}

/// O valor gravado; campo ausente é servidor mais antigo que este ajuste.
fn read_limit(config: &Value) -> Result<Option<i64>, String> {
    let field = config.get("campos").and_then(|fields| fields.get(KEY)).ok_or_else(|| tr_shared("compact_limit_unsupported", &[]))?;
    if let Some(error) = field.get("erro").and_then(Value::as_str) { return Err(error.to_owned()); }
    Ok(field.get("valor").and_then(Value::as_i64))
}

/// Milhares de tokens por extenso: "600 mil", "1 milhão".
pub(crate) fn tokens_label(thousands: i64) -> String {
    if thousands == MAX { tr_shared("compact_limit_million", &[]) } else { tr_shared("compact_limit_tokens", &[("n", &thousands.to_string())]) }
}

pub(crate) fn limit_label(limit: Option<i64>) -> String { limit.map_or_else(|| tr_shared("compact_limit_auto", &[]), tokens_label) }

/// O `compact_point` do servidor, em milhares.
pub(crate) fn point(limit: i64, window: Option<i64>) -> i64 {
    let tokens = |thousands: i64| thousands.max(0) as u64 * 1000;
    (hangar_api::session::compact_point(tokens(limit), window.map(tokens)) / 1000) as i64
}

pub(crate) fn limit_outcome(limit: Option<i64>, window: Option<i64>) -> String {
    match limit {
        Some(limit) => tr_shared("compact_limit_real", &[("at", &tokens_label(point(limit, window)))]),
        None => tr_shared("compact_limit_none", &[]),
    }
}

/// O mínimo da compactação da conversa parada que nunca chega a valer: a conversa é compactada antes de alcançá-lo.
pub(super) fn idle_conflict(idle_min: i64, limit: Option<i64>) -> Option<String> {
    let at = point(limit?, None);
    (idle_min >= at).then(|| tr_shared("compact_limit_idle_conflict", &[("at", &tokens_label(at))]))
}

/// O valor do slider depois de uma tecla: setas de um passo, Home e End nas pontas; `None` = a tecla não é dele.
pub(super) fn after_key(key: &str, now: i64, (min, max, step): (i64, i64, i64)) -> Option<i64> {
    Some(match key {
        "left" | "down" => now - step,
        "right" | "up" => now + step,
        "home" => min,
        "end" => max,
        _ => return None,
    }.clamp(min, max))
}

/// O invólucro que dá ao slider o nome e o foco que o kit não dá; o teclado é de quem chama.
pub(super) fn slider_frame(id: impl Into<ElementId>, state: &Entity<SliderState>, focus: &FocusHandle, label: String, off: bool) -> Stateful<Div> {
    div().id(id).track_focus(focus).role(Role::Group).aria_label(label.clone()).px(px(6.)).py(px(4.)).rounded(px(6.))
        .border_1().border_color(transparent_black()).focus_visible(|el| el.border_color(theme::accent_focus()))
        .child(Slider::new(state).accessibility_label(label).bg(theme::accent()).text_color(theme::text()).disabled(off))
}

/// Título com o valor, o slider entre as pontas e o que o valor faz na prática.
pub(crate) fn limit_face(limit: Option<i64>, window: Option<i64>, slider: AnyElement) -> Div {
    let end = |key: &str| div().min_w_0().child(tr_shared(key, &[]));
    div().w_full().flex().flex_col().gap(px(6.))
        .child(div().flex().items_baseline().justify_between().gap(px(10.))
            .child(div().min_w_0().text_size(px(13.)).text_color(theme::text()).child(tr("server_compact_limit")))
            .child(div().flex_shrink_0().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(limit_label(limit))))
        .child(slider)
        .child(div().flex().justify_between().gap(px(10.)).text_xs().text_color(theme::muted()).child(end("compact_limit_left")).child(end("compact_limit_right")))
        .child(div().text_xs().text_color(theme::accent_text()).whitespace_normal().child(limit_outcome(limit, window)))
}

/// O texto do aviso com o tamanho em que a conversa foi compactada; a janela só entra quando comporta esse tamanho.
pub(crate) fn compacted_text(tokens: u64, window: Option<f64>) -> String {
    let label = |tokens: f64| tokens_label((tokens / 1000.).round() as i64);
    let at = label(tokens as f64);
    match window.filter(|window| *window >= tokens as f64) {
        Some(window) => tr_shared("notice_compacted_of", &[("at", &at), ("total", &label(window))]),
        None => tr_shared("notice_compacted_at", &[("at", &at)]),
    }
}

/// A linha do aviso de compactação, com o botão que abre o limite.
pub(crate) fn compacted_line(text: String, button: Option<AnyElement>) -> Div {
    notice_line::notice_rule_line(div().min_w_0().flex().flex_wrap().items_center().justify_center().gap(px(8.))
        .child(div().min_w_0().text_size(px(12.5)).text_color(theme::muted()).child(text)).children(button))
}

pub(crate) fn change_button(id: impl Into<ElementId>, key: &str) -> Button { Button::new(id).ghost().xsmall().label(tr_shared(key, &[])) }

impl Hangar {
    /// Só a sessão Claude do dono, com conta do Claude: motor tem limite próprio, e a máquina de outra pessoa não se configura.
    pub(super) fn compact_limit_editable(&self) -> bool {
        !self.in_tab_preview && self.selected.as_ref().is_some_and(|session| session.provider == "claude" && session.guest_kind.is_none() && session.owner.is_none()
            && !session.uses_engine_account() && session.engine.as_deref().is_none_or(str::is_empty))
    }

    fn context_window_thousands(&self) -> Option<i64> { self.status()?.ctx_total.map(|total| (total / 1000.).round() as i64) }

    /// O ponto que o slider aberto no cartão mostraria, em tokens; `None` enquanto nada foi mexido.
    pub(super) fn picked_compact_point(&self) -> Option<Option<f64>> {
        let s = &self.compact_limit;
        if !s.open_at(&Place::Card) { return None; }
        Some(s.picked?.map(|limit| (point(limit, self.context_window_thousands()) * 1000) as f64))
    }

    pub(super) fn toggle_compact_limit(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let closing = self.compact_limit.open_at(&place);
        let on_notice = matches!(self.compact_limit.place, Some(Place::Notice(_))) || matches!(place, Place::Notice(_));
        self.compact_limit.close();
        if !closing {
            if self.compact_limit.slider.is_none() {
                let state = cx.new(|_| SliderState::new().min(MIN as f32).max(MAX as f32).step(STEP as f32).default_value(MAX as f32));
                let sub = cx.subscribe_in(&state, window, |this: &mut Hangar, _, event: &SliderEvent, _, cx| {
                    let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                    this.pick_compact_limit(Some(value.start().round() as i64), cx);
                });
                self.compact_limit.slider = Some((state, cx.focus_handle().tab_stop(true), sub));
            }
            self.compact_limit.place = Some(place);
            self.load_compact_limit(window, cx);
        }
        if on_notice { self.redraw_notice_lines(cx); }
        cx.notify();
    }

    /// No aviso, só a linha dele muda: arrastar o slider não remede a conversa inteira.
    fn compact_limit_changed(&mut self, cx: &mut Context<Self>) {
        let Some(Place::Notice(id)) = &self.compact_limit.place else { return cx.notify() };
        let row = self.row_of(id);
        self.follow_content_changed(cx);
        if let Some(row) = row { self.list_state.remeasure_items(row..row + 1); }
        self.redraw(panes::Area::Conversation, cx);
    }

    fn load_compact_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.session_api() else { return };
        let seq = self.compact_limit.saved.start();
        run(&self.runtime, async move { api.config().await }, window, cx, move |this, result, window, cx| {
            let result = result.map_err(|error| Hangar::fetch_failure(&error)).and_then(|config| read_limit(&config));
            if !this.compact_limit.saved.finish(seq, result) { return; }
            this.show_compact_limit(window, cx);
            this.compact_limit_changed(cx);
        });
    }

    /// O slider no valor atual; sem limite, na ponta de quem guarda mais.
    fn show_compact_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.compact_limit.current().unwrap_or(MAX) as f32;
        if let Some((state, ..)) = &self.compact_limit.slider { state.update(cx, |state, cx| state.set_value(value, window, cx)); }
    }

    fn pick_compact_limit(&mut self, limit: Option<i64>, cx: &mut Context<Self>) {
        let s = &mut self.compact_limit;
        if s.saving || s.saved.ok().is_none() { return; }
        // O kit avisa a cada movimento do mouse, mesmo dentro do mesmo passo.
        if s.picked == Some(limit) && s.error.is_none() { return; }
        (s.picked, s.done, s.error) = (Some(limit), false, None);
        self.compact_limit_changed(cx);
    }

    fn save_compact_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.session_api() else { return };
        let s = &mut self.compact_limit;
        let Some(picked) = s.picked.filter(|_| !s.saving && s.can_save()) else { return };
        s.save_seq += 1;
        (s.saving, s.error) = (true, None);
        let seq = s.save_seq;
        let body = serde_json::json!({ KEY: picked });
        run(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["config"], Some(body), 10).await }, window, cx,
            move |this, result, window, cx| {
                let result = result.map_err(|error| Hangar::fetch_failure(&error)).and_then(|config| read_limit(&config));
                let s = &mut this.compact_limit;
                if s.save_seq != seq {
                    // Controle fechado com o Salvar no caminho: a falha ainda precisa chegar.
                    if let Err(error) = result { window.push_notification(Notification::error(error), cx); }
                    return;
                }
                s.saving = false;
                match result {
                    Ok(saved) => {
                        s.saved.set(Ok(saved));
                        (s.picked, s.undelivered, s.done) = (None, false, true);
                        this.show_compact_limit(window, cx);
                        this.reload_server_config_if_loaded(cx);
                    }
                    Err(error) => { (s.undelivered, s.error) = (true, Some(error)); this.reread_compact_limit(seq, window, cx); }
                }
                this.compact_limit_changed(cx);
            });
        self.compact_limit_changed(cx);
    }

    /// Depois da falha ao salvar: o limite pode ter valido no servidor sem chegar a todas as contas, e o Salvar compara com ele.
    fn reread_compact_limit(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.session_api() else { return };
        run(&self.runtime, async move { api.config().await }, window, cx, move |this, result, _, cx| {
            if this.compact_limit.save_seq != seq { return; }
            let Some(saved) = result.ok().and_then(|config| read_limit(&config).ok()) else { return };
            this.compact_limit.saved.set(Ok(saved));
            this.compact_limit_changed(cx);
        });
    }

    /// O controle aberto: lendo, a falha com "Tentar de novo", ou o slider com o Salvar.
    pub(super) fn render_compact_limit(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.compact_limit;
        let alert = |text: String| div().id("compact-limit-error").role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(text);
        if let Some(error) = s.saved.failed() {
            return div().w_full().flex().flex_col().items_start().gap(px(8.)).child(alert(error))
                .child(Button::new("compact-limit-retry").outline().xsmall().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, window, cx| { this.load_compact_limit(window, cx); this.compact_limit_changed(cx); })));
        }
        let (Some(_), Some((state, focus, _))) = (s.saved.ok(), &s.slider) else {
            return div().text_xs().text_color(theme::muted()).child(tr("server_loading"));
        };
        let limit = s.current();
        let slider = slider_frame("compact-limit-slider", state, focus, tr("server_compact_limit"), s.saving).w_full()
            .when(limit.is_none(), |el| el.opacity(0.45))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let Some(next) = after_key(&event.keystroke.key, this.compact_limit.current().unwrap_or(MAX), (MIN, MAX, STEP)) else { return };
                cx.stop_propagation();
                this.pick_compact_limit(Some(next), cx);
                this.show_compact_limit(window, cx);
            }));
        let auto = change_button("compact-limit-auto", if limit.is_some() { "compact_limit_let_claude" } else { "compact_limit_choose" })
            .disabled(s.saving).on_click(cx.listener(move |this, _, window, cx| {
                this.pick_compact_limit(limit.is_none().then_some(MAX), cx);
                this.show_compact_limit(window, cx);
            }));
        let state = if s.can_save() || s.saving {
            Some(Button::new("compact-limit-save").primary().small().label(tr(if s.saving { "server_saving" } else { "server_save" }))
                .disabled(s.saving).on_click(cx.listener(|this, _, window, cx| this.save_compact_limit(window, cx))).into_any_element())
        } else {
            s.done.then(|| div().id("compact-limit-saved").role(Role::Status).text_xs().text_color(theme::success()).child(tr("server_saved")).into_any_element())
        };
        limit_face(limit, self.context_window_thousands(), slider.into_any_element())
            .children(s.error.clone().map(alert))
            .child(div().min_h(px(28.)).flex().items_center().justify_between().gap(px(10.)).child(div().ml(px(-8.)).child(auto)).children(state))
    }

    /// Aviso de compactação automática: o tamanho e, na sessão do dono, o limite ali mesmo.
    pub(super) fn render_compacted_line(&self, id: &str, tokens: u64, cx: &mut Context<Self>) -> AnyElement {
        let window = self.status().and_then(|status| status.ctx_total);
        let place = Place::Notice(id.to_owned());
        let open = self.compact_limit.open_at(&place);
        let button = self.compact_limit_editable().then(|| change_button(SharedString::from(format!("compact-limit-open-{id}")),
            if open { "compact_limit_close" } else { "compact_limit_change_limit" })
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_compact_limit(place.clone(), window, cx))).into_any_element());
        div().w_full().flex().flex_col().child(compacted_line(compacted_text(tokens, window), button))
            .when(open, |el| el.child(div().w_full().flex().justify_center().py(px(8.))
                .child(div().w(px(360.)).max_w_full().p(px(14.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::popup_content_fill())
                    .child(self.render_compact_limit(cx)))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{CompactLimit, after_key, idle_conflict, point, read_limit};
    use serde_json::json;
    use core::prelude::v1::test;

    #[test]
    fn the_point_is_cut_by_the_model_window() {
        assert_eq!(point(600, Some(1000)), 567);
        assert_eq!(point(600, Some(200)), 167);
        assert_eq!(point(600, None), 567);
    }

    #[test]
    fn the_idle_minimum_conflicts_only_when_the_limit_comes_first() {
        assert!(idle_conflict(600, Some(600)).is_some());
        assert!(idle_conflict(300, Some(600)).is_none());
        assert!(idle_conflict(600, None).is_none());
    }

    #[test]
    fn keys_walk_by_step_and_stop_at_the_ends() {
        let next = |key, now| after_key(key, now, (100, 1000, 50));
        assert_eq!([next("right", 600), next("left", 100), next("end", 600), next("a", 600)], [Some(650), Some(100), Some(1000), None]);
    }

    #[test]
    fn an_older_server_is_an_error_and_no_limit_is_not() {
        assert!(read_limit(&json!({"campos": {}})).is_err());
        assert_eq!(read_limit(&json!({"campos": {"auto_compact_thousands": {"valor": null}}})), Ok(None));
        assert_eq!(read_limit(&json!({"campos": {"auto_compact_thousands": {"valor": 600}}})), Ok(Some(600)));
        assert_eq!(read_limit(&json!({"campos": {"auto_compact_thousands": {"valor": null, "erro": "ilegível"}}})), Err("ilegível".into()));
    }

    #[test]
    fn letting_claude_decide_is_a_change_to_save() {
        let mut s = CompactLimit::default();
        s.saved.set(Ok(Some(600)));
        assert!(!s.dirty());
        s.picked = Some(None);
        assert!(s.dirty());
        assert_eq!(s.current(), None);
        // O principal ficou com o valor, mas uma conta não: o mesmo valor pode ser reenviado.
        s.saved.set(Ok(None));
        s.undelivered = true;
        assert!(!s.dirty() && s.can_save());
        s.close();
        assert!(!s.can_save());
    }
}
