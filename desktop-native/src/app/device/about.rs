//! Página Sobre: um cartão com a situação, as versões do servidor e do app e um botão só. O botão segue o atualizador
//! do topo (servidor desta máquina, as outras máquinas e o app); o servidor que ele não atualiza, ou que só vai à
//! força, segue a atualização da própria página.
use super::*;
use crate::update::{AppCheck, PageStep};

/// O que o botão faz agora.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action { Search, All, Server }

/// O que decide o cartão, sem tela: cada campo já lido do servidor, do atualizador e do canal.
#[derive(Default)]
struct Facts {
    step: PageStep,
    run: Option<Run>,
    /// O que o Atualizar do topo faria, quando ele tem o que fazer.
    offers: Option<String>,
    /// App novo que o clique ainda não instala, e por quê.
    waiting: Option<String>,
    /// Mudanças à espera no servidor da conexão.
    pending: Option<Result<usize, String>>,
    /// O Atualizar do topo também atualiza o servidor da conexão.
    covered: bool,
    /// O topo e o lote pulam este servidor (mudanças locais), e não há app desta máquina a trocar antes.
    force: bool,
    /// Mudança do canal de testes ainda não aplicada: segura o servidor.
    draft: bool,
    /// O canal de testes acabou de ser aplicado: há versão a pôr no ar mesmo sem a busca.
    applied: bool,
    searching: bool,
    app_current: bool,
    app_error: Option<String>,
    offline: bool,
    server: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tone { Plain, New, Good, Bad }

#[derive(Debug, PartialEq)]
struct Card {
    tone: Tone,
    title: String,
    detail: String,
    /// Em andamento: a barra, com a porcentagem quando se sabe.
    progress: Option<Option<f32>>,
    button: String,
    /// `None`: o botão só mostra que está andando.
    action: Option<Action>,
}

fn action(f: &Facts) -> Action {
    let server = !f.offline && (f.applied || matches!(f.pending, Some(Ok(n)) if n > 0));
    if server && (!f.covered || f.force) { return Action::Server; }
    if f.offers.is_some() { return Action::All; }
    if server { return Action::Server; }
    if f.waiting.is_some() { return Action::All; }
    Action::Search
}

fn step_line(step: u64, total: u64, text: &str) -> (String, Option<f32>) {
    if total == 0 { return (tr("settings_about_running"), None); }
    (tr("update_step").replace("{step}", &step.to_string()).replace("{total}", &total.to_string()).replace("{text}", text),
        Some(step as f32 * 100. / total as f32))
}

fn card(f: &Facts) -> Card {
    let busy = |title: &str, (detail, value): (String, Option<f32>)| Card { tone: Tone::New, title: tr(title), detail, progress: Some(value),
        button: tr(title), action: None };
    match &f.step {
        PageStep::Searching => return busy("settings_about_searching_short", (tr("app_update_searching"), None)),
        PageStep::Server { step, total, text } => return busy("update_running", step_line(*step, *total, text)),
        PageStep::Restarting => return busy("update_running", (tr("update_restarting"), None)),
        PageStep::App => return busy("update_running", (tr("settings_about_running_app"), None)),
        PageStep::Machines => return Card { button: tr("settings_about_follow"), action: Some(Action::All),
            ..busy("update_running", (tr("settings_about_running_machines"), None)) },
        PageStep::Idle | PageStep::Failed(_) => {}
    }
    match &f.run {
        Some(Run::Starting) => return busy("update_running", (tr("update_starting"), None)),
        Some(Run::Uncertain) => return busy("update_running", (tr("update_uncertain"), None)),
        Some(Run::Restarting) => return busy("update_running", (tr("update_restarting"), None)),
        Some(Run::Running { step, total, text }) => return busy("update_running", step_line(*step, *total, text)),
        Some(Run::Done { .. }) | None => {}
    }
    if f.searching { return busy("settings_about_searching_short", (tr("settings_about_searching"), None)); }

    let action = action(f);
    let idle = |tone, title: &str, detail: String| Card { tone, title: tr(title), detail, progress: None,
        button: tr(if action == Action::Search { "settings_about_search" } else { "app_update_now" }), action: Some(action) };
    // Tentar de novo repete o que falhou, não o que seria a vez agora.
    let failed = match (&f.step, &f.run) {
        (PageStep::Failed(reason), _) => Some((reason, (f.offers.is_some() || f.waiting.is_some()).then_some(Action::All))),
        (_, Some(Run::Done { ok: false, text })) => Some((text, (!f.offline).then_some(Action::Server))),
        _ => None,
    };
    if let Some((reason, retry)) = failed {
        let card = idle(Tone::Bad, "settings_about_update_failed", reason.clone());
        return if retry.is_some() { Card { button: tr("app_update_retry"), action: retry, ..card } } else { card };
    }
    match action {
        Action::Server if f.draft => return idle(Tone::Plain, "settings_about_new", tr("settings_channel_pending")),
        Action::All => return idle(Tone::New, "settings_about_new", f.offers.clone().or_else(|| f.waiting.clone()).unwrap_or_default()),
        Action::Server => return idle(Tone::New, "settings_about_new", tr("settings_about_server_only").replace("{server}", &f.server)),
        Action::Search => {}
    }
    if let Some(Run::Done { text, .. }) = &f.run { return idle(Tone::Good, "settings_about_done", text.clone()); }
    if let Some(reason) = f.pending.as_ref().and_then(|p| p.as_ref().err()).or(f.app_error.as_ref()) {
        return idle(Tone::Bad, "settings_about_search_failed", reason.clone());
    }
    if f.offline { return idle(Tone::Plain, "settings_about_update", tr("settings_offline")); }
    if f.app_current && matches!(f.pending, Some(Ok(0))) { return idle(Tone::Good, "settings_about_current", tr("settings_about_current_desc")); }
    idle(Tone::Plain, "settings_about_update", tr("settings_about_update_desc"))
}

/// Uma das duas versões do cartão.
struct Side { key: &'static str, label: String, version: Div, lines: Vec<String>, note: Option<(String, Hsla)> }

impl Hangar {
    pub(super) fn updater(cx: &App) -> Option<Entity<crate::update::Updater>> { cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) }

    fn about_facts(&self, cx: &App) -> Facts {
        let updater = Self::updater(cx);
        let updater = updater.as_ref().map(|u| u.read(cx));
        let check = updater.map(|u| u.app_check());
        let d = &self.device;
        Facts {
            step: updater.map(|u| u.page_step()).unwrap_or_default(),
            run: d.run.clone(),
            offers: updater.and_then(|u| u.page_offer()),
            waiting: match &check { Some(AppCheck::Available(text)) => Some(text.clone()), _ => None },
            pending: d.search.clone(),
            covered: self.api.as_ref().zip(updater).is_some_and(|(api, u)| u.covers(&api.identity())),
            force: self.api.as_ref().zip(updater).is_some_and(|(api, u)| u.needs_force(&api.identity(), d.about.ok().is_some_and(|v| v.forceable))),
            draft: d.channel.is_dirty(),
            applied: d.channel.applied,
            searching: d.searching || matches!(check, Some(AppCheck::Checking)),
            app_current: matches!(check, Some(AppCheck::UpToDate)),
            app_error: match check { Some(AppCheck::Failed(text) | AppCheck::NoRelease(text)) => Some(text), _ => None },
            offline: self.api.is_none(),
            server: self.server_label(cx),
        }
    }

    fn run_about(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        // O desfecho anterior, daqui ou do atualizador, não fica por cima do que começa agora.
        if matches!(self.device.run, Some(Run::Done { .. })) { self.device.run = None; }
        match action {
            Action::Server => {
                if let Some(updater) = Self::updater(cx) { updater.update(cx, |u, cx| u.clear_failure(cx)); }
                self.open_update_confirm(window, cx);
            }
            Action::All => if let Some(updater) = Self::updater(cx) {
                // App novo à espera de um servidor de fora: o atualizador só relê o desta máquina, então a página procura no outro.
                let elsewhere = self.api.as_ref().is_some_and(|api| !api.is_loopback());
                if elsewhere && updater.read(cx).page_offer().is_none() { self.load_about(true, cx); }
                updater.update(cx, |u, cx| u.start_update(window, cx));
            },
            Action::Search => {
                self.load_about(true, cx);
                if let Some(updater) = Self::updater(cx) { updater.update(cx, |u, cx| u.search(cx)); }
            }
        }
    }

    fn render_update_card(&self, cx: &mut Context<Self>) -> Div {
        let card = card(&self.about_facts(cx));
        let (icon, color, fill) = match card.tone {
            Tone::Plain => (IconName::RefreshCw, theme::muted(), theme::inset()),
            Tone::New => (IconName::Download, theme::accent_text(), theme::accent_dim()),
            Tone::Good => (IconName::Check, theme::success_text(), theme::inset()),
            Tone::Bad => (IconName::TriangleAlert, theme::danger_text(), theme::inset()),
        };
        let primary = card.action != Some(Action::Search);
        // O rascunho do canal segura o servidor, não o app.
        let held = card.action == Some(Action::Server) && self.device.channel.blocks_update();
        let chosen = card.action;
        let button = Button::new("about-update").map(|b| if primary { b.primary() } else { b.outline().icon(IconName::RefreshCw) })
            .label(card.button).loading(self.device.notes_loading).disabled(chosen.is_none() || held)
            .on_click(cx.listener(move |this, _, window, cx| if let Some(action) = chosen { this.run_about(action, window, cx) }));
        let head = div().flex().flex_wrap().items_center().gap(px(16.)).p(px(20.))
            .child(div().size(px(44.)).flex_shrink_0().rounded(px(12.)).border_1().border_color(theme::border()).bg(fill)
                .flex().items_center().justify_center().child(chrome::small_icon(icon, 20., color)))
            .child(div().id("about-update-status").role(Role::Status).flex_1().min_w(px(220.)).flex().flex_col().gap(px(2.))
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(card.title))
                .child(div().text_size(px(13.)).text_color(if card.tone == Tone::Bad { theme::danger_text() } else { theme::muted() })
                    .whitespace_normal().child(card.detail)))
            .child(div().flex_shrink_0().child(button));
        let side = |side: Side| self.mark(div().flex_1().min_w(px(240.)).px(px(20.)).py(px(14.)).flex().flex_col().gap(px(3.))
            .child(div().text_size(px(12.5)).text_color(theme::faint()).child(side.label))
            .child(side.version.text_size(px(13.)).whitespace_normal())
            .children(side.lines.into_iter().map(|line| div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::warning_text())
                .child(chrome::small_icon(IconName::GitBranch, 13., theme::warning_text())).child(line)))
            .children(side.note.map(|(text, color)| div().text_size(px(12.5)).text_color(color).whitespace_normal().child(text))), side.key);
        let [server, app] = self.about_sides(cx);
        self.mark(settings_box().child(head)
            .when_some(card.progress, |el, value| el.child(div().px(px(20.)).pb(px(18.)).child(Progress::new("update-progress")
                .accessibility_label(tr("settings_about_update")).map(|bar| match value { Some(v) => bar.value(v), None => bar.loading(true) }))))
            .child(div().border_t_1().border_color(theme::border()).flex().flex_wrap().child(side(server))
                .child(side(app).border_l_1().border_color(theme::border()))), "settings_about_update")
    }

    fn about_sides(&self, cx: &App) -> [Side; 2] {
        let mono = |text: String| div().font_family(theme::MONO).text_size(px(12.5)).child(text);
        let with_local = |text: String, local: bool| div().flex().flex_col().gap(px(2.)).child(mono(text))
            .when(local, |el| el.child(div().text_color(theme::muted()).child(tr("settings_about_local"))));
        let next = |version: &str| (tr("settings_about_next").replace("{version}", version), theme::accent_text());
        let current = || (crate::i18n::tr_shared("update_all_up_to_date", &[]), theme::success_text());

        let about = &self.device.about;
        let version = match (&self.api, &about.value, about.loading) {
            (None, ..) => div().child(tr("settings_offline")),
            (_, Some(Ok(v)), _) => with_local(v.version.clone(), v.local),
            (_, _, true) => div().child(tr("settings_about_reading")),
            (_, Some(Err(error)), _) => div().text_color(theme::danger_text()).child(tr("settings_about_failed").replace("{reason}", error)),
            (_, None, false) => div(),
        };
        let known = about.ok();
        let note = match (&self.device.search, known.and_then(|v| v.next.as_deref())) {
            // Trocando de versão: a contagem lida antes não vale mais.
            _ if self.device.run_active() => None,
            (Some(Ok(0)), _) => Some(current()),
            (Some(Ok(_)), Some(version)) => Some(next(version)),
            _ => None,
        };
        let server = Side { key: "settings_about_server", label: tr("settings_about_server_side").replace("{server}", &self.server_label(cx)), version,
            lines: known.and_then(|v| crate::update::test_channel(&v.channel)).into_iter().collect(), note };

        let updater = Self::updater(cx);
        let updater = updater.as_ref().map(|u| u.read(cx));
        let (commit, local) = legible(env!("HANGAR_NATIVE_VERSION"));
        let note = match updater.map(|u| (u.offer_version(), u.app_check())) {
            Some((Some(version), _)) => Some(next(&version)),
            Some((None, AppCheck::UpToDate)) => Some(current()),
            // O cartão pode estar oferecendo só o servidor: a falha do app não some por isso.
            Some((None, AppCheck::Failed(_))) => Some((tr("settings_about_search_failed"), theme::danger_text())),
            Some((None, AppCheck::NoRelease(reason))) => Some((reason, theme::danger_text())),
            _ => None,
        };
        let app = Side { key: "settings_about_app", label: crate::i18n::tr_shared("update_all_app_label", &[]),
            version: with_local(format!("{} ({commit}) · {}", env!("HANGAR_NATIVE_RELEASE"), tr("settings_about_built").replace("{date}", env!("HANGAR_NATIVE_BUILD_DATE"))), local),
            lines: updater.map(|u| u.channel_lines()).unwrap_or_default(), note };
        [server, app]
    }

    pub(in crate::app) fn render_about(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        const SPONSOR_URL: &str = "https://pmedico.com";
        // A página cobre as peças que o tour aponta: fecha para ele aparecer.
        let tour_row = self.row(IconName::Sparkles, "tour_replay", Some(tr("tour_replay_desc")), true,
            Button::new("tour-replay").outline().small().icon(IconName::RotateCcw).label(tr("tour_replay_start"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.restart_tour(cx);
                    this.close_settings(window, cx);
                })).into_any_element());
        // Religa o que o "Não mostrar dicas" do balão desligou; vale para todos os aparelhos pela data.
        let tips_row = self.row(IconName::Lightbulb, "tour_tips_show", Some(tr("tour_tips_show_desc")), true,
            Switch::new("tour-tips-show").checked(!self.tour.seen.tips_off()).accessibility_label(tr("tour_tips_show"))
                .on_click(cx.listener(|this, on: &bool, _, cx| this.set_tips_shown(*on, cx))).into_any_element());
        let sponsor_row = self.row_with(IconName::Heart, "settings_about_sponsored_by", div().child(SPONSOR_URL.trim_start_matches("https://")), true,
            svg().path(crate::SPONSOR_LOGO).w(px(82.)).h(px(22.)).flex_shrink_0().text_color(theme::muted()).into_any_element())
            .id("about-sponsor").cursor_pointer().focusable().tab_stop(true).role(Role::Button)
            .aria_label(format!("{} {}", tr("settings_about_sponsored_by"), SPONSOR_URL.trim_start_matches("https://")))
            .focus_visible(|el| el.border_1().border_color(theme::accent_focus()))
            .on_click(|_, window, cx| crate::app::links::open_link(SPONSOR_URL, true, window, cx));
        let server = self.server_label(cx);
        let body = div().flex().flex_col()
            .child(self.render_update_card(cx))
            .child(self.heading("settings_about_help_group")).child(settings_box().child(tour_row).child(tips_row))
            .children(self.render_about_advanced(cx))
            .child(self.heading("settings_about_sponsor_group")).child(settings_box().child(sponsor_row));
        SettingsPage::new(self.page_top("settings_page_about", tr("settings_about_lead").replace("{server}", &server)), body)
    }

    /// Canal de testes e modo desenvolvedor, recolhidos: a linha diz o que está ligado sem precisar abrir.
    fn render_about_advanced(&self, cx: &mut Context<Self>) -> Option<Div> {
        let has_channel = !self.active_invite() && !self.device.channel.unsupported;
        let dev_mode = self.render_dev_mode(cx);
        if !has_channel && dev_mode.is_none() { return None; }
        let branch = self.device.channel.current.as_ref().and_then(|current| crate::update::test_channel(&current.branch));
        let on: Vec<String> = branch.into_iter().chain(self.developer_mode_on().then(|| tr("dev_mode_title"))).collect();
        let summary = if on.is_empty() { tr("settings_about_advanced_off") } else { on.join(" · ") };
        // A busca das Configurações leva a uma linha daqui de dentro: abre para ela aparecer.
        let open = self.device.advanced_open || self.device.channel.is_dirty() || self.search_hit("settings_channel_title");
        let row = self.row_with(IconName::SlidersHorizontal, "settings_about_advanced", div().child(summary), true,
            chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 16., theme::muted()).into_any_element())
            .id("about-advanced").rounded(px(12.)).cursor_pointer().focusable().tab_stop(true).role(Role::Button)
            .aria_label(tr("settings_about_advanced")).aria_expanded(open)
            .focus_visible(|el| el.border_1().border_color(theme::accent_focus()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.device.advanced_open = !open;
                this.clear_settings_hit();
                cx.notify();
            }));
        Some(div().flex().flex_col().gap(px(10.))
            .child(self.heading("settings_about_advanced_group").mb_0()).child(settings_box().child(row))
            .when(open, |el| el.children(has_channel.then(|| self.render_channel(cx))).children(dev_mode)))
    }

    fn render_channel(&self, cx: &mut Context<Self>) -> AnyElement {
        let channel = &self.device.channel;
        let busy = channel.request.loading || self.device.run_active() || self.device.about.loading || self.device.searching || self.channel_updater_busy(cx);
        let unavailable = self.api.is_none() || channel.current.is_none();
        let (status, failed) = match (&channel.request.value, channel.request.loading) {
            _ if self.api.is_none() => (tr("settings_offline"), false),
            (_, true) => (tr("settings_channel_loading"), false),
            (Some(Err(error)), false) => (error.clone(), true),
            _ if channel.applied && !channel.is_dirty() => (tr("settings_channel_applied"), false),
            _ if channel.is_dirty() => (tr("settings_channel_pending"), false),
            _ => (String::new(), false),
        };
        let toggle = Switch::new("update-channel-toggle").checked(channel.enabled).accessibility_label(tr("settings_channel_title"))
            .disabled(unavailable || busy).on_click(cx.listener(|this, enabled: &bool, _, cx| {
                if this.device.channel.request.loading || this.device.run_active() || this.channel_updater_busy(cx) { return; }
                this.device.channel.enabled = *enabled;
                this.device.channel.applied = false;
                this.sync_channel_update_guard(cx);
                cx.notify();
            }));
        let controls = div().flex().items_center().gap_2()
            .child(Button::new("update-channel-apply").small().label(tr("settings_channel_apply"))
                .disabled(unavailable || busy || !channel.is_dirty() || (channel.enabled && channel.target().is_empty()))
                .on_click(cx.listener(|this, _, _, cx| this.apply_channel(cx))))
            .when(failed, |el| el.child(Button::new("update-channel-retry").outline().small().label(tr("settings_channel_reload"))
                .disabled(busy || self.api.is_none()).on_click(cx.listener(|this, _, _, cx| this.load_channel(cx)))));
        let content = div().p_4().flex().flex_col().gap_3()
            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("settings_channel_help")))
            .when_some(channel.current.as_ref(), |el, current| el.child(div().text_sm().text_color(theme::muted()).whitespace_normal()
                .child(tr("settings_channel_current").replace("{branch}", if current.branch.is_empty() { "main" } else { &current.branch })
                    .replace("{checkout}", &current.checkout_branch))))
            .child(div().text_sm().child(tr("settings_channel_branch")))
            .children(self.device.channel_input.as_ref().map(|input| Input::new(input).small()
                .aria_label(tr("settings_channel_branch")).disabled(unavailable || busy || !channel.enabled)))
            .child(controls)
            .when(!status.is_empty(), |el| el.child(div().id("update-channel-status").role(Role::Status).text_sm().whitespace_normal()
                .text_color(if failed { theme::danger_text() } else if channel.applied { theme::success_text() } else { theme::muted() }).child(status)));
        settings_box().child(self.row_with(IconName::GitBranch, "settings_channel_title", div(), !unavailable, toggle.into_any_element()))
            .child(content).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn behind(n: usize) -> Option<Result<usize, String>> { Some(Ok(n)) }

    #[test]
    fn one_button_updates_the_server_and_the_app_together() {
        let facts = Facts { offers: Some("servidor e app".into()), pending: behind(3), covered: true, ..Facts::default() };
        let card = card(&facts);
        assert_eq!((card.action, card.detail.as_str()), (Some(Action::All), "servidor e app"));
    }

    #[test]
    fn a_server_the_top_button_skips_still_updates_from_here() {
        // Mudanças locais no servidor: o topo não mexe nele, e a página é o caminho de forçar.
        assert_eq!(action(&Facts { pending: behind(2), covered: true, ..Facts::default() }), Action::Server);
        // Servidor de outra pessoa: o topo só trocaria o app.
        assert_eq!(action(&Facts { pending: behind(2), offers: Some("app".into()), ..Facts::default() }), Action::Server);
        // Só outra máquina tem versão nova: a lista dela pularia este servidor.
        assert_eq!(action(&Facts { pending: behind(2), covered: true, force: true, offers: Some("lista".into()), ..Facts::default() }), Action::Server);
        assert_eq!(action(&Facts { applied: true, covered: true, ..Facts::default() }), Action::Server, "canal recém-aplicado");
        assert_eq!(action(&Facts { applied: true, offline: true, ..Facts::default() }), Action::Search, "sem conexão");
    }

    #[test]
    fn a_channel_edit_not_applied_is_named_on_the_card() {
        let card = card(&Facts { pending: behind(2), draft: true, ..Facts::default() });
        assert_eq!(card.detail, tr("settings_channel_pending"));
    }

    #[test]
    fn an_app_waiting_for_the_server_says_why_and_rereads_on_click() {
        let card = card(&Facts { waiting: Some("espera o servidor".into()), pending: behind(0), covered: true, ..Facts::default() });
        assert_eq!((card.action, card.detail.as_str()), (Some(Action::All), "espera o servidor"));
    }

    #[test]
    fn up_to_date_needs_both_answers() {
        let both = Facts { app_current: true, pending: behind(0), ..Facts::default() };
        assert_eq!((card(&both).tone, card(&both).action), (Tone::Good, Some(Action::Search)));
        assert_eq!(card(&Facts { app_current: true, ..Facts::default() }).tone, Tone::Plain);
        assert_eq!(card(&Facts { app_current: true, pending: Some(Err("sem rede".into())), ..Facts::default() }).detail, "sem rede");
    }

    #[test]
    fn progress_and_failure_take_the_card() {
        let running = card(&Facts { run: Some(Run::Running { step: 3, total: 6, text: "x".into() }), offers: Some("app".into()), ..Facts::default() });
        assert_eq!((running.progress, running.action), (Some(Some(50.)), None));
        let batch = card(&Facts { step: PageStep::Machines, ..Facts::default() });
        assert_eq!(batch.action, Some(Action::All), "o botão reabre a lista das máquinas");
        let failed = card(&Facts { step: PageStep::Failed("motivo".into()), offers: Some("app".into()), ..Facts::default() });
        assert_eq!((failed.tone, failed.detail.as_str(), failed.action), (Tone::Bad, "motivo", Some(Action::All)));
        // A atualização do servidor pela página falhou: tentar de novo é ela, mesmo com app novo à espera.
        let server = card(&Facts { run: Some(Run::Done { ok: false, text: "recusou".into() }), offers: Some("app".into()), covered: true, ..Facts::default() });
        assert_eq!(server.action, Some(Action::Server));
    }
}
