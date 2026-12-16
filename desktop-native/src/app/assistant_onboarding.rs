//! A abertura do Assistente em quatro telas, mostrada uma vez por cima do app: na primeira vez que o dono o liga, ou
//! quando abre a tela dele já ligado pelo liga-sozinho. O visto fica nas dicas do tour (`tour.json` e o servidor).
use super::*;
use super::mark::{AssistantMark, MarkMode, circle_path};
use crate::motion;
use hangar_api::assistant::{Integration, IntegrationLogo};
use std::time::Instant;

pub(super) const SEEN: &str = "assistant-onboarding";

pub(super) struct Onboarding {
    hangar: WeakEntity<Hangar>,
    step: usize,
    since: Instant,
    /// O Assistente ainda está desligado: o botão da terceira tela liga.
    enable: bool,
    enabling: bool,
    error: Option<String>,
    /// Os apps da segunda tela vêm do estado lido da máquina: chegou resposta, a tela se refaz.
    _observe: Subscription,
}

/// Os apps da máquina do Assistente na segunda tela.
enum Apps {
    /// A máquina ainda não respondeu.
    Checking,
    /// Respondeu sem o estado.
    Unread,
    Ready(Vec<Integration>),
}

impl Hangar {
    pub(super) fn assistant_onboarding_seen(&self) -> bool { self.tour.seen.tips.contains(SEEN) }

    fn mark_assistant_onboarding_seen(&mut self) {
        if self.tour.seen.tips.insert(SEEN.to_owned()) { self.save_tour(); }
    }

    /// Os apps do catálogo na máquina do Assistente (a dona, ou a que recebe o Beta), com o estado de verdade.
    fn assistant_onboarding_apps(&self) -> Apps {
        match self.assistant_beta_machine().and_then(|m| m.status.ready()) {
            Some(status) => Apps::Ready(super::feed::featured_apps(&status.integrations).into_iter().cloned().collect()),
            None if !self.assistant.pending.is_empty() => Apps::Checking,
            None => Apps::Unread,
        }
    }

    /// Algum app da máquina do Assistente é lido pela rodada, inclusive o personalizado, que fica fora do catálogo.
    fn assistant_onboarding_reading(&self) -> bool {
        self.assistant_beta_machine().and_then(|m| m.status.ready()).is_some_and(|status| status.integrations.iter().any(super::feed::reads))
    }

    /// Abre a abertura; `enable` com o Assistente desligado.
    pub(super) fn open_assistant_onboarding(&mut self, enable: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.onboarding_shown = true;
        let entity = cx.entity();
        let hangar = entity.downgrade();
        let view = cx.new(|cx| Onboarding { hangar: hangar.clone(), step: 0, since: Instant::now(), enable, enabling: false, error: None,
            // Com movimento, o quadro de cada animação já refaz a tela.
            _observe: cx.observe(&entity, |_, _, cx| if !chrome::motion_allowed(cx) { cx.notify() }) });
        window.open_dialog(cx, move |dialog, _, _| {
            let close = hangar.clone();
            popup::dialog(dialog).w(px(600.)).keyboard(true).overlay_closable(false).close_button(true)
                .child(view.clone())
                .on_close(move |_, _, cx| { let _ = close.update(cx, |this, _| this.mark_assistant_onboarding_seen()); })
        });
    }
}

impl Onboarding {
    fn go(&mut self, step: usize, cx: &mut Context<Self>) { (self.step, self.since, self.error) = (step, Instant::now(), None); cx.notify(); }

    /// Conectar ou fazer login: a abertura sai e as integrações abrem, como no cartão de apps da conversa. Conectado
    /// um app de leitura, o Assistente liga sozinho.
    fn open_integrations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        let _ = self.hangar.update(cx, |hangar, cx| hangar.open_settings(super::super::settings::Page::Integrations, window, cx));
    }

    /// Uma linha da segunda tela: o app e o estado dele de verdade, com a mesma ação do cartão de apps.
    fn app_row(&self, app: Integration, cx: &mut Context<Self>) -> Div {
        let logo = app.logo.unwrap_or(IntegrationLogo::Slack);
        let id = SharedString::from(format!("assistant-onb-app-{}", app.id));
        let open = cx.listener(|this, _, window, cx| this.open_integrations(window, cx));
        let state = match super::feed::app_state_chip(&app, id, open) {
            Some(chip) => chip,
            None if app.readable => div().flex().items_center().gap(px(4.)).text_xs().text_color(theme::success_text())
                .child(chrome::small_icon(IconName::Check, 14., theme::success())).child(tr("assistant_onb_2_reading")).into_any_element(),
            // Conectado sem ferramenta de leitura (ou ainda sem as ferramentas descobertas): sem ✓.
            None => div().text_xs().text_color(theme::muted()).child(tr("assistant_app_connected")).into_any_element(),
        };
        div().flex().items_center().gap(px(10.)).px(px(12.)).py(px(8.)).rounded(px(10.)).bg(theme::inset())
            .child(div().size(px(30.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).bg(theme::elevated())
                .border_1().border_color(theme::border()).child(img(super::feed::logo_image(logo)).size(px(18.)).object_fit(ObjectFit::Contain)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(app.name))
                .child(div().text_xs().text_color(theme::muted()).truncate().child(super::feed::app_reads(logo))))
            .child(div().flex_shrink_0().child(state))
    }

    /// Os apps da máquina do Assistente, lidos só nas telas que os mostram.
    fn apps(&self, cx: &App) -> Apps { self.hangar.upgrade().map_or(Apps::Unread, |hangar| hangar.read(cx).assistant_onboarding_apps()) }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            2 if self.enable => {
                if self.enabling { return; }
                self.enabling = true;
                let me = cx.entity().downgrade();
                let _ = self.hangar.update(cx, |hangar, cx| hangar.enable_assistant_then(window, cx, move |_, result, _, cx| {
                    let _ = me.update(cx, |this, cx| {
                        this.enabling = false;
                        match result { Ok(()) => { this.enable = false; this.go(3, cx) } Err(error) => { this.error = Some(error); cx.notify() } }
                    });
                }));
            }
            3 => window.close_dialog(cx),
            step => self.go(step + 1, cx),
        }
    }
}

/// Quanto da entrada de uma linha que começa `delay` depois da tela: 0 a 1, com curva.
fn item_in(since: Instant, delay: u64, reduce: bool) -> f32 {
    if reduce { return 1.; }
    let spec = motion::ONBOARDING_ITEM.after(delay);
    spec.ease(spec.raw(since))
}

fn phase(period: Duration, offset: f32) -> f32 { (super::super::chrome::pulse_phase(period) + offset).rem_euclid(1.) }

/// Conquista ou etapa da abertura: a pílula com ícone, texto e o ✓.
fn pill(icon: IconName, text: String, done: bool) -> Div {
    div().flex().items_center().gap(px(8.)).px(px(12.)).py(px(5.)).rounded_full().border_1().border_color(theme::border()).bg(theme::inset())
        .text_size(px(13.)).text_color(theme::text())
        .child(chrome::small_icon(icon, 14., theme::muted())).child(text)
        .when(done, |el| el.child(chrome::small_icon(IconName::Check, 14., theme::success())))
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduce = !chrome::motion_allowed(cx);
        // As telas se repetem enquanto abertas: o quadro é só desta view.
        if !reduce { window.request_animation_frame(); }
        let since = self.since;
        let (title, body) = match self.step {
            0 => (tr("assistant_onb_1_title"), tr("assistant_onb_1_body")),
            1 => (tr("assistant_onb_2_title"), tr("assistant_onb_2_body")),
            2 => (tr("assistant_onb_3_title"), tr("assistant_onb_3_body")),
            // Ligado sem app que ele leia: a rodada não tem o que ler, e a tela não promete leitura.
            _ => {
                let reading = self.hangar.upgrade().is_some_and(|hangar| hangar.read(cx).assistant_onboarding_reading());
                (tr("assistant_onb_4_title"), if reading { tr("assistant_onb_4_body") } else { tr("assistant_onb_4_body_no_apps") })
            }
        };
        let art: AnyElement = match self.step {
            0 => {
                let waves = canvas(|_, _, _| {}, move |bounds, _, window, _| {
                    for k in 0..2 {
                        let p = if reduce { 0.5 } else { phase(motion::ONBOARDING_WAVE, k as f32 * 0.5) };
                        let d = 120. * (0.6 + p);
                        window.paint_quad(quad(Bounds::centered_at(bounds.center(), size(px(d), px(d))), px(d / 2.), transparent_black(), px(1.),
                            theme::accent().opacity(0.55 * (1. - p)), BorderStyle::Solid));
                    }
                }).absolute().inset_0();
                let items = [(IconName::Clock, tr("assistant_onb_1_a"), 200), (IconName::MessageSquare, tr("assistant_onb_1_b"), 600),
                    (IconName::AtSign, tr("assistant_onb_1_c"), 1000)];
                div().flex().flex_col().items_center().gap(px(14.))
                    .child(div().relative().w_full().h(px(150.)).flex().items_center().justify_center().child(waves)
                        .child(AssistantMark::new("assistant-onb-mark-1", 84., MarkMode::Running)))
                    .child(div().flex().flex_col().items_center().gap(px(8.)).children(items.into_iter().map(|(icon, text, delay)| {
                        motion::rise_in(div().child(pill(icon, text, true)), item_in(since, delay, reduce))
                    })))
                    .into_any_element()
            }
            1 => {
                let turn = if reduce { 0. } else { super::super::chrome::pulse_phase(motion::ONBOARDING_ORBIT) * 360. };
                let logos = [IntegrationLogo::Slack, IntegrationLogo::Gmail, IntegrationLogo::GoogleCalendar].into_iter().enumerate().map(|(k, logo)| {
                    let a = (turn - 90. + k as f32 * 120.).to_radians();
                    let (x, y) = (130. + 66. * a.cos() - 19., 80. + 66. * a.sin() - 19.);
                    div().absolute().left(px(x)).top(px(y)).size(px(38.)).flex().items_center().justify_center().rounded(px(10.))
                        .bg(theme::elevated()).border_1().border_color(theme::border())
                        .child(img(super::feed::logo_image(logo)).size(px(22.)).object_fit(ObjectFit::Contain))
                });
                let list = match self.apps(cx) {
                    Apps::Ready(list) if list.is_empty() => div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal()
                        .child(tr("assistant_onb_2_none")).into_any_element(),
                    Apps::Ready(list) => div().w(px(400.)).flex().flex_col().gap(px(6.)).children(list.into_iter().enumerate().map(|(k, app)| {
                        motion::rise_in(div().child(self.app_row(app, cx)), item_in(since, 150 + 120 * k as u64, reduce))
                    })).into_any_element(),
                    // Sem estado lido não há ✓: o carregando é neutro.
                    Apps::Checking => div().text_size(px(13.)).text_color(theme::muted()).child(tr("assistant_onb_2_checking")).into_any_element(),
                    // A leitura que falhou já foi ao log; a pessoa segue adiante, então o texto fica neutro, sem alerta.
                    Apps::Unread => div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("assistant_onb_2_unread")).into_any_element(),
                };
                div().flex().flex_col().items_center().gap(px(12.))
                    .child(div().relative().w(px(260.)).h(px(160.)).flex().items_center().justify_center()
                        .child(AssistantMark::new("assistant-onb-mark-2", 64., MarkMode::Running))
                        .children(logos))
                    .child(list)
                    .into_any_element()
            }
            2 => {
                // O Iniciar afunda e volta uma vez a cada ciclo, como se alguém o apertasse.
                let p = if reduce { 0. } else { phase(motion::ONBOARDING_PRESS, 0.) };
                let pressed = (0.70..0.86).contains(&p);
                let fake = |label: String, primary: bool| div().flex_1().py(px(if pressed && primary { 5. } else { 6. }))
                    .mx(px(if pressed && primary { 2. } else { 0. })).rounded(px(8.)).text_center().text_size(px(13.))
                    .map(|el| if primary { el.bg(if pressed { theme::accent_press() } else { theme::accent() }).text_color(theme::on_accent()) }
                        else { el.border_1().border_color(theme::border()).text_color(theme::text()) })
                    .child(label);
                div().h(px(200.)).flex().items_center().justify_center()
                    .child(motion::rise_in(div().w(px(340.)).p(px(16.)).rounded(px(14.)).border_1().border_color(theme::ask_card_border()).bg(theme::ask_card_bg())
                        .flex().flex_col().gap(px(6.))
                        .child(div().flex().items_center().gap(px(6.)).text_xs().text_color(theme::muted())
                            .child(chrome::small_icon(IconName::MessageSquare, 13., theme::muted())).child(tr("assistant_card_task")))
                        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("assistant_onb_3_card_title")))
                        .child(div().text_sm().text_color(theme::body_text()).child(tr("assistant_onb_3_card_body")))
                        .child(div().mt(px(8.)).flex().gap(px(8.)).child(fake(tr("assistant_hide"), false)).child(fake(tr("assistant_start"), true))),
                        item_in(since, 0, reduce)))
                    .into_any_element()
            }
            _ => {
                let (circle, check) = if reduce { (1., 1.) } else {
                    (motion::ONBOARDING_CIRCLE.ease(motion::ONBOARDING_CIRCLE.raw(since)), motion::ONBOARDING_CHECK.ease(motion::ONBOARDING_CHECK.raw(since)))
                };
                div().h(px(150.)).flex().items_center().justify_center()
                    .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                        let center = bounds.center();
                        let (side, accent) = (f32::from(bounds.size.width), theme::accent());
                        let r = side * 25. / 60.;
                        window.paint_quad(fill(Bounds::centered_at(center, size(px(2. * r), px(2. * r))), accent.opacity(0.12 * circle)).corner_radii(px(r)));
                        if let Some(path) = circle_path(center, r, 3. * side / 60., circle) { window.paint_path(path, accent); }
                        if check > 0. {
                            // O check (19,31) → (26,38) → (41,22) no desenho de 60, traçado até `check`.
                            let at = |x: f32, y: f32| point(bounds.origin.x + px(x * side / 60.), bounds.origin.y + px(y * side / 60.));
                            let (a, b, c) = ((19., 31.), (26., 38.), (41., 22.));
                            let (first, second) = (7f32.hypot(7.), 15f32.hypot(16.));
                            let len = check * (first + second);
                            let options = StrokeOptions { line_width: 4. * side / 60., line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                            let mut path = PathBuilder::stroke(px(4. * side / 60.)).with_style(PathStyle::Stroke(options));
                            path.move_to(at(a.0, a.1));
                            let f = (len / first).min(1.);
                            path.line_to(at(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
                            if len > first {
                                let g = ((len - first) / second).min(1.);
                                path.line_to(at(b.0 + (c.0 - b.0) * g, b.1 + (c.1 - b.1) * g));
                            }
                            if let Ok(path) = path.build() { window.paint_path(path, theme::text()); }
                        }
                    }).size(px(110.)))
                    .into_any_element()
            }
        };
        let label = match self.step { 0 | 1 => tr("assistant_onb_next"), 2 => tr("assistant_enable"), _ => tr("assistant_onb_open") };
        let dots = (self.step < 3).then(|| div().flex().justify_center().gap(px(6.)).children((0..3).map(|k| {
            let on = k == self.step;
            div().h(px(4.)).w(px(if on { 34. } else { 22. })).rounded(px(2.)).bg(if on { theme::accent() } else { theme::border_strong() })
        })));
        div().id("assistant-onboarding").w_full().pt(px(6.)).pb(px(10.)).flex().flex_col().items_center().gap(px(10.))
            .children(dots)
            .child(div().pt(px(8.)).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_center().child(title))
            .child(div().max_w(px(430.)).text_sm().text_color(theme::muted()).text_center().whitespace_normal().child(body))
            .child(div().w_full().py(px(6.)).child(art))
            .children(self.error.clone().map(|error| div().id("assistant-onboarding-error").role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(error)))
            .child(Button::new("assistant-onboarding-next").primary().rounded(px(18.)).px(px(28.)).label(label)
                .loading(self.enabling).disabled(self.enabling)
                .on_click(cx.listener(|this, _, window, cx| this.next(window, cx))))
    }
}

