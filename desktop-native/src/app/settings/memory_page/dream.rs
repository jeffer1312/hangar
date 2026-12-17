//! O cartão do Sonho nos Ajustes: o interruptor no cabeçalho, o horário, a máquina que sonha, o custo com a barra do mês
//! e os tetos, e os projetos que sonham, recolhidos. Usa o `DreamPage` de sempre; "O que mudou" e "Como sonhou" abrem os
//! diálogos de antes.
use super::*;
use super::super::api_keys::Feature;
use super::super::memory_dream::{self as mem, Field};
use super::super::page_kit::{Day, Look, card, day_label, money, parse_local, press, s2, s3, toggle, toggle_scaled};
use super::super::private_memory::Mark;
use super::notes::focus_ring;
use super::settings::{bar, hint, radio, set_row};
use chrono::{Local, TimeZone};
use serde_json::json;

const ICON_MOON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>"#;

/// O que o cartão do Sonho guarda entre um desenho e outro.
#[derive(Default)]
pub(super) struct DreamUi {
    /// "Projetos que sonham" aberto.
    projects_open: bool,
    /// Horário, tetos e chave como estavam: a troca confirmada vira o aviso no pé da janela.
    seen: Option<(String, f64, Option<f64>, String)>,
}

/// O texto da "Último:" do horário, pela rodada mais nova; sem as rodadas, pelo projeto que sonhou por último.
fn last_line(runs: Option<&api::Runs>, projects: &[super::super::memory_dream::Project]) -> String {
    let now = Local::now();
    if let Some(run) = runs.and_then(|r| r.runs.iter().max_by_key(|r| r.at))
        && let Some(at) = Local.timestamp_opt(run.at, 0).single() {
        let key = if run.projects == 1 { "memory_page_dream_last_one" } else { "memory_page_dream_last" };
        return tr(key).replace("{quando}", &day_label(at, now, Day::Dated)).replace("{n}", &run.projects.to_string()).replace("{valor}", &money(run.cost_usd));
    }
    match projects.iter().filter_map(|p| p.last_dream_at.as_deref().and_then(parse_local)).max() {
        Some(at) => tr("memory_page_dream_last_when").replace("{quando}", &day_label(at, now, Day::Dated)),
        None => tr("memory_page_dream_never"),
    }
}

/// Um link pequeno no destaque.
fn link(id: impl Into<ElementId>, label: String) -> Stateful<Div> {
    div().id(id).text_size(px(12.)).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline()).child(label)
}

impl Hangar {
    pub(super) fn render_dream_card(&mut self, dream: &Entity<DreamPage>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = tr("memory_page_dream_title");
        let sub = Some(tr("memory_page_dream_sub"));
        let d = dream.read(cx);
        let (Some(config), Some(status)) = (d.config.clone(), d.status.clone()) else {
            let error = d.error.clone();
            let loading = d.loading;
            let retry = dream.clone();
            let body = match error {
                Some(error) => div().flex().flex_col().items_start().gap(px(8.))
                    .child(div().text_size(px(13.)).text_color(theme::danger_text()).whitespace_normal().child(tr("memory_page_dream_failed").replace("{erro}", &error)))
                    .child(press("memory-dream-retry", Look::Plain).disabled(loading).child(tr("retry"))
                        .on_click(move |_, window, cx| retry.update(cx, |d, cx| d.load(window, cx)))),
                None => div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")),
            };
            return card(ICON_MOON, title, sub, None, body);
        };
        self.watch_dream_config(&config, cx);
        let d = dream.read(cx);
        let busy_config = d.busy.contains("config");
        let hour_input = d.input(Field::Hour).clone();
        let key_input = d.input(Field::Key).clone();
        let project_cap = d.input(Field::ProjectCap).clone();
        let month_cap = d.input(Field::MonthCap).clone();
        let field_error = d.field_error.clone();
        let targets: Vec<(String, bool, Option<String>, Option<String>)> = d.targets.iter()
            .map(|t| (t.label.clone(), t.active, t.config.as_ref().map(|c| c.this_machine.clone()).filter(|m| !m.is_empty()), t.error.clone())).collect();
        let mut unconfirmed = d.unconfirmed.clone();
        for t in &d.targets {
            if t.config.as_ref().is_some_and(|c| c.machine != config.machine) && !unconfirmed.contains(&t.label) { unconfirmed.push(t.label.clone()); }
        }
        let busy_machine = d.busy.contains("machine");
        let progress = (d.progress.is_some() || d.finished.is_some()).then_some(());
        let busy = d.busy.clone();
        let enabled = config.enabled;
        let weak = cx.entity().downgrade();
        let switch_dream = dream.clone();
        let head_switch = toggle("memory-dream-enabled".into(), enabled, busy_config, tr("memory_page_dream_switch"), window, cx, move |next, window, cx| {
            let dream = switch_dream.clone();
            let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config",
                tr(if next { "memory_page_dream_on" } else { "memory_page_dream_off" }), window, cx,
                move |d, window, cx| d.save(json!({ "enabled": next }), None, window, cx)));
        });
        let error_of = |field: Field| field_error.as_ref().filter(|(f, _)| *f == field).map(|(_, e)| div().mt(px(4.)).text_size(px(12.))
            .text_color(theme::danger_text()).whitespace_normal().child(e.clone()));
        // O horário: o próprio campo no formato do botão redondo do desenho.
        let hour_focused = hour_input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let chip = div().w(px(72.)).px(px(12.)).py(px(4.)).rounded_full().bg(s2()).border_1()
            .border_color(if hour_focused { theme::accent() } else { theme::border_strong() }).text_size(px(12.5)).text_color(theme::body_text())
            .child(Input::new(&hour_input).appearance(false).xsmall().disabled(busy_config).aria_label(tr("memory_page_dream_hour")));
        let last = last_line(self.settings_ui.memory_page.runs.ok(), &status.projects);
        let hour_row = div().flex().flex_col().child(set_row(tr("memory_page_dream_hour"), Some(last), chip).pt_0())
            .children(error_of(Field::Hour));
        // As máquinas: a que sonha marcada; a que não respondeu fica apagada.
        let chosen = config.machine.clone();
        let machines = div().flex().flex_col().children(targets.iter().enumerate().map(|(n, (label, active, id, error))| {
            let on = id.as_deref().is_some_and(|m| !m.is_empty() && *m == chosen);
            let reachable = id.is_some();
            let host = if *active { tr("memory_page_this_device") } else if reachable { id.clone().unwrap_or_default() } else { tr("memory_page_dream_machine_off") };
            let row = div().id(SharedString::from(format!("memory-dreamer-{n}"))).w_full().flex().items_center().gap(px(10.)).px(px(4.)).py(px(9.))
                .rounded(px(8.)).text_size(px(13.))
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if reachable { theme::success() } else { theme::faint() }))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(label.clone()))
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(host))
                .child(radio(on))
                .when(!reachable, |el| el.opacity(0.45))
                .when_some(error.clone(), |el, e| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(e.clone()).build(window, cx)));
            match id.clone().filter(|_| reachable && !on && !busy_machine) {
                Some(id) => {
                    let (dream, label) = (dream.clone(), label.clone());
                    row.cursor_pointer().hover(|s| s.bg(s2())).active(|s| s.opacity(0.85)).on_click(cx.listener(move |this, _, window, cx| {
                        let id = id.clone();
                        this.memory_dream_change(&dream, "machine", tr("memory_page_dream_machine_now").replace("{maquina}", &label), window, cx,
                            move |d, window, cx| d.choose_machine(id, window, cx));
                    }))
                }
                None => row,
            }
        }));
        let unconfirmed = unconfirmed.into_iter().map(|label| div().text_size(px(12.)).text_color(theme::danger_text())
            .child(tr_shared("dream_machine_unconfirmed", &[("server", &label)])));
        // O custo: a chave da Anthropic, o gasto do mês com a barra e os tetos.
        let reload_dream = dream.clone();
        let reload: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| reload_dream.update(cx, |d, cx| d.load(window, cx)));
        let unset = if config.api_key.is_empty() { tr("memory_page_no_key") } else { config.api_key.clone() };
        let (key_row, _) = self.memory_key_row("memory-dream-key", Feature::MemoryDream, Mark::Text("A\\"), tr("memory_page_dream_key"),
            tr_shared("api_keys_select_none", &[]), unset, false, reload, cx);
        let manual = !self.blocks_manual_secret(Feature::MemoryDream);
        let key_focused = key_input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let manual_key = manual.then(|| div().mb(px(10.)).px(px(10.)).py(px(6.)).rounded(px(8.)).bg(theme::page_backdrop()).shadow(focus_ring(key_focused))
            .text_size(px(12.5)).child(Input::new(&key_input).appearance(false).xsmall().disabled(busy_config).aria_label(tr("memory_page_dream_key"))));
        let spent = status.month.key_usd;
        let cap = config.month_cap_usd;
        let spend = div().mt(px(2.)).mb(px(8.)).flex().items_baseline().justify_between().gap(px(8.)).text_size(px(13.))
            .child(div().text_color(theme::muted()).child(tr("memory_page_dream_month")))
            .child(div().flex().items_baseline().gap(px(4.))
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(format!("US$ {}", money(spent))))
                .child(div().text_color(theme::faint()).child(match cap {
                    Some(cap) => tr("memory_page_dream_of").replace("{valor}", &money(cap)),
                    None => tr("memory_page_dream_no_cap"),
                })));
        let account = (status.month.account_usd > 0.).then(|| div().mt(px(6.)).text_size(px(12.)).text_color(theme::faint())
            .child(tr("memory_page_dream_account_spent").replace("{valor}", &money(status.month.account_usd))));
        let money_field = |label: &str, input: &Entity<InputState>, field: Field, window: &mut Window, cx: &mut Context<Self>| {
            let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
            div().flex_1().min_w_0().flex().flex_col()
                .child(div().mb(px(5.)).text_size(px(12.)).text_color(theme::muted()).child(tr(label)))
                .child(div().flex().items_center().rounded(px(8.)).bg(theme::page_backdrop()).overflow_hidden().shadow(focus_ring(focused))
                    .child(div().px(px(8.)).py(px(5.)).text_size(px(12.5)).text_color(theme::faint()).border_r_1().border_color(theme::settings_card_border()).child("US$"))
                    .child(div().flex_1().min_w_0().px(px(8.)).text_size(px(13.)).child(Input::new(input).appearance(false).xsmall().disabled(busy_config).aria_label(tr(label)))))
                .children(field_error.as_ref().filter(|(f, _)| *f == field).map(|(_, e)| div().mt(px(4.)).text_size(px(12.)).text_color(theme::danger_text()).child(e.clone())))
        };
        let caps = div().mt(px(10.)).flex().gap(px(10.))
            .child(money_field("memory_page_dream_project_cap", &project_cap, Field::ProjectCap, window, cx))
            .child(money_field("memory_page_dream_month_cap", &month_cap, Field::MonthCap, window, cx));
        let projects = self.render_dream_projects(dream, &status, &busy, window, cx);
        let progress = progress.and_then(|_| dream.update(cx, |d, cx| d.progress_card(cx)));
        let suggestions = (!status.suggestions.is_empty()).then(|| {
            div().flex().flex_col()
                .child(divider(tr("memory_page_dream_suggestions")))
                .children(status.suggestions.iter().enumerate().map(|(n, s)| {
                    let dream = dream.clone();
                    div().flex().items_start().gap(px(10.)).py(px(8.)).text_size(px(13.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                            .child(div().text_color(theme::body_text()).whitespace_normal().child(s.text.clone()))
                            .children(s.conflicts_with.as_str().filter(|c| !c.is_empty()).map(|line| div().text_size(px(12.)).text_color(theme::muted())
                                .whitespace_normal().child(tr_shared("dream_suggestion_conflict", &[("line", line)])))))
                        .child(link(SharedString::from(format!("memory-dream-dismiss-{n}")), tr("memory_page_dream_dismiss"))
                            .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.dismiss(n, window, cx))))
                }))
        });
        let user_memory = (!status.private_memory).then(|| {
            let (weak, dream) = (cx.entity().downgrade(), dream.clone());
            set_row(tr("memory_page_dream_user_memory"), None, toggle("memory-dream-user".into(), config.user_memory, busy_config,
                tr("memory_page_dream_user_memory"), window, cx, move |next, window, cx| {
                    let dream = dream.clone();
                    let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config", tr("memory_page_saved_toast"), window, cx,
                        move |d, window, cx| d.save(json!({ "user_memory": next }), None, window, cx)));
                }))
        });
        let body = div().flex().flex_col()
            .children(progress.map(|p| div().mb(px(12.)).child(p)))
            .child(hour_row)
            .child(div().mt(px(4.)).mb(px(5.)).text_size(px(12.)).text_color(theme::muted()).flex().flex_wrap().gap(px(4.))
                .child(tr("memory_page_dream_machine")).child(div().text_color(theme::faint()).child(tr("memory_page_dream_machine_hint"))))
            .child(machines)
            .children(unconfirmed)
            .children(user_memory)
            .child(divider(tr("memory_page_dream_cost")))
            .child(key_row)
            .children(manual_key)
            .children(error_of(Field::Key))
            .child(spend)
            .child(bar(cap.filter(|c| *c > 0.).map_or(0., |c| (spent / c) as f32)))
            .children(account)
            .child(caps)
            .child(hint(tr("memory_page_dream_cap_hint")))
            .child(projects)
            .children(suggestions);
        // Desligado, o corpo fica apagado e fora de alcance, como no desenho.
        let body = if enabled { body } else { body.relative().opacity(0.45).child(div().absolute().inset_0().occlude()) };
        card(ICON_MOON, title, sub, Some(head_switch), body)
    }

    /// Horário, tetos e chave gravados pelo campo (Enter ou sair dele): a troca confirmada vira aviso.
    fn watch_dream_config(&mut self, config: &super::super::memory_dream::Config, cx: &mut Context<Self>) {
        let now = (config.hour.clone(), config.project_cap_usd, config.month_cap_usd, config.api_key.clone());
        let seen = self.settings_ui.memory_page.dream.seen.replace(now.clone());
        let Some(before) = seen.filter(|b| *b != now) else { return };
        let text = if before.0 != now.0 { tr("memory_page_dream_hour_saved").replace("{hora}", &now.0) }
            else if before.3 != now.3 { tr("memory_page_dream_key_saved") }
            else { tr("memory_page_saved_toast") };
        self.memory_page_toast(text, cx);
    }

    /// "Projetos que sonham (N de M)", recolhido; aberto, cada projeto com quem paga e o interruptor.
    fn render_dream_projects(&mut self, dream: &Entity<DreamPage>, status: &super::super::memory_dream::Status, busy: &HashSet<String>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.settings_ui.memory_page.dream.projects_open;
        let total = status.projects.len();
        let on = status.projects.iter().filter(|p| p.enabled).count();
        let supports_scope = status.all_projects.is_some();
        let all_projects = status.all_projects == Some(true);
        let dream_page = dream.read(cx);
        let dreamer_ready = dream_page.dreamer_resolved();
        let any_project_busy = busy.iter().any(|k| k.starts_with("project:"));
        let scope_busy = !dreamer_ready || busy.contains("projects:all") || busy.contains("projects:batch");
        let batch_busy = scope_busy || any_project_busy;
        let summary_label = if all_projects {
            tr("memory_page_dream_projects_all").replace("{total}", &total.to_string())
        } else {
            tr("memory_page_dream_projects").replace("{n}", &on.to_string()).replace("{total}", &total.to_string())
        };
        let summary = div().id("memory-dream-projects").flex().items_center().gap(px(6.)).text_size(px(13.)).text_color(theme::muted()).cursor_pointer()
            .hover(|s| s.text_color(theme::text()))
            .child(div().w(px(10.)).flex().justify_center().child(if open { "⌄" } else { "›" }))
            .child(summary_label)
            .on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.settings_ui.memory_page.dream;
                ui.projects_open = !ui.projects_open;
                cx.notify();
            }));
        let scope_seg = supports_scope.then(|| {
            div().flex().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(theme::page_backdrop()).border_1().border_color(theme::settings_card_border())
                .children([(true, "all", "memory_page_dream_scope_all", "memory_page_dream_all_on"),
                    (false, "choose", "memory_page_dream_scope_choose", "memory_page_dream_all_off")]
                    .into_iter().map(|(value, slug, label, done)| {
                        let pressed = all_projects == value;
                        let dream = dream.clone();
                        div().id(SharedString::from(format!("memory-dream-scope-{slug}"))).px(px(9.)).py(px(3.)).rounded(px(6.)).text_size(px(12.))
                            .text_color(if pressed { theme::text() } else { theme::muted() })
                            .when(pressed, |el| el.bg(s3()).border_1().border_color(theme::border_strong()))
                            .when(!pressed, |el| el.border_1().border_color(transparent_black()))
                            .when(!pressed && !scope_busy, |el| el.cursor_pointer().hover(|s| s.text_color(theme::text()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.memory_dream_change(&dream, "projects:all", tr(done), window, cx,
                                        move |d, window, cx| d.set_all_projects(value, window, cx));
                                })))
                            .child(tr(label))
                    }))
        });
        let header = div().flex().items_center().justify_between().gap(px(10.)).child(summary).children(scope_seg);
        let running = dream_page.dreaming();
        let now = Local::now();
        let list = open.then(|| {
            let top_bar = if all_projects {
                Some(div().mb(px(6.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("memory_page_dream_all_hint")))
            } else if supports_scope && total > 0 {
                let mut actions: Vec<AnyElement> = Vec::new();
                if on < total {
                    let dream = dream.clone();
                    let el = link("memory-dream-select-all", tr("memory_page_dream_select_all"))
                        .when(batch_busy, |el| el.opacity(0.45).cursor_default())
                        .when(!batch_busy, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                            this.memory_dream_change(&dream, "projects:batch", tr("memory_page_dream_all_marked"), window, cx,
                                move |d, window, cx| d.set_all_projects_enabled(true, window, cx));
                        })));
                    actions.push(el.into_any_element());
                }
                if on > 0 {
                    let dream = dream.clone();
                    let el = link("memory-dream-clear-all", tr("memory_page_dream_clear_all"))
                        .when(batch_busy, |el| el.opacity(0.45).cursor_default())
                        .when(!batch_busy, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                            this.memory_dream_change(&dream, "projects:batch", tr("memory_page_dream_all_cleared"), window, cx,
                                move |d, window, cx| d.set_all_projects_enabled(false, window, cx));
                        })));
                    actions.push(el.into_any_element());
                }
                (!actions.is_empty()).then(|| div().mb(px(4.)).flex().items_center().gap(px(14.)).children(actions))
            } else {
                None
            };
            div().mt(px(6.)).flex().flex_col().children(top_bar).children(status.projects.iter().map(|project| {
            let key = format!("project:{}", project.id);
            let row_busy = busy.contains(&key) || scope_busy;
            let live = dream_page.row_state(&project.id);
            let error = match live { Some(p) => p.error.clone(), None => project.last_error.clone() };
            let when = project.last_dream_at.as_deref().and_then(parse_local).map(|at| day_label(at, now, Day::Ago));
            // Durante a rodada, a linha de baixo diz o que ela está fazendo com o projeto.
            let (last, active) = match (live, when, project.mode.as_str()) {
                (Some(p), _, _) if p.status == "queued" => (tr_shared("dream_row_queued", &[]), false),
                (Some(p), _, _) if mem::is_active(&p.status) => (mem::row_activity(p), true),
                (Some(p), _, _) if p.status == "done" => (tr_shared("dream_row_done", &[("notes", &mem::notes_summary(p.notes)), ("cost", &money(p.cost_usd))]), false),
                (_, None, _) => (tr("memory_page_dream_project_never"), false),
                (_, Some(when), "account") => (tr("memory_page_dream_project_account").replace("{quando}", &when), false),
                (_, Some(when), _) => (tr("memory_page_dream_project_last").replace("{quando}", &when).replace("{valor}", &money(project.last_cost_usd)), false),
            };
            let seg = div().flex().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(theme::page_backdrop()).border_1().border_color(theme::settings_card_border())
                .children([("key", "memory_page_dream_mode_key", "memory_page_dream_paid_key"), ("account", "memory_page_dream_mode_account", "memory_page_dream_paid_account")]
                    .into_iter().map(|(mode, label, done)| {
                        let pressed = project.mode == mode;
                        let (dream, id, key) = (dream.clone(), project.id.clone(), key.clone());
                        div().id(SharedString::from(format!("memory-dream-mode-{}-{mode}", project.id))).px(px(9.)).py(px(3.)).rounded(px(6.)).text_size(px(12.))
                            .text_color(if pressed { theme::text() } else { theme::muted() })
                            .when(pressed, |el| el.bg(s3()).border_1().border_color(theme::border_strong()))
                            .when(!pressed, |el| el.border_1().border_color(transparent_black()))
                            .when(!pressed && !row_busy, |el| el.cursor_pointer().hover(|s| s.text_color(theme::text()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let id = id.clone();
                                    this.memory_dream_change(&dream, &key, tr(done), window, cx,
                                        move |d, window, cx| d.update_project(&id, json!({ "mode": mode }), window, cx));
                                })))
                            .child(tr(label))
                    }));
            let switch = (!all_projects).then(|| {
                let (weak, switch_dream, id, name, switch_key) = (cx.entity().downgrade(), dream.clone(), project.id.clone(), project.name.clone(), key.clone());
                toggle_scaled(SharedString::from(format!("memory-dream-project-{}", project.id)), project.enabled, row_busy,
                    format!("{}, {}", tr("memory_page_dream_switch"), project.name), 0.8, window, cx, move |next, window, cx| {
                        let (dream, id, name, key) = (switch_dream.clone(), id.clone(), name.clone(), switch_key.clone());
                        let done = tr(if next { "memory_page_dream_project_on" } else { "memory_page_dream_project_off" }).replace("{projeto}", &name);
                        let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, &key, done, window, cx,
                            move |d, window, cx| d.update_project(&id, json!({ "enabled": next }), window, cx)));
                    })
            });
            // O que existia em cada projeto e o desenho não mostra fica em links pequenos embaixo da linha.
            let mut links: Vec<AnyElement> = Vec::new();
            if let Some(run) = project.last_run_id.clone() {
                let (dream, id) = (dream.clone(), project.id.clone());
                links.push(link(SharedString::from(format!("memory-dream-changes-{}", project.id)), tr("memory_page_dream_changes"))
                    .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.open_changes(run.clone(), Some(id.clone()), window, cx))).into_any_element());
            }
            let calls_run = match live {
                Some(p) if p.status != "queued" && p.status != "skipped" => dream_page.progress.as_ref().or(dream_page.finished.as_ref()).map(|r| r.run_id.clone()),
                _ => project.last_run_id.clone(),
            };
            if let Some(run) = calls_run {
                let (dream, id, name) = (dream.clone(), project.id.clone(), project.name.clone());
                links.push(link(SharedString::from(format!("memory-dream-calls-{}", project.id)), tr("memory_page_dream_calls"))
                    .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.open_calls(run.clone(), id.clone(), name.clone(), window, cx))).into_any_element());
            }
            if let Some(run) = project.last_run_id.clone() && !busy.contains(&format!("undo:{run}:{}", project.id)) {
                let (dream, id) = (dream.clone(), project.id.clone());
                links.push(link(SharedString::from(format!("memory-dream-undo-{}", project.id)), tr("memory_page_dream_undo"))
                    .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.undo(run.clone(), id.clone(), window, cx))).into_any_element());
            }
            if project.enabled && !running {
                let (dream, id) = (dream.clone(), project.id.clone());
                links.push(link(SharedString::from(format!("memory-dream-run-{}", project.id)), tr("memory_page_dream_run_one"))
                    .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.run_now(Some(id.clone()), window, cx))).into_any_element());
            }
            if project.needs_confirm {
                let others: Vec<(String, String)> = status.projects.iter().filter(|p| p.id != project.id && p.id.starts_with("dir:"))
                    .map(|p| (p.id.clone(), format!("{} · {}", p.name, p.machines.iter().map(|m| dream_page.machine_label(m)).collect::<Vec<_>>().join(", ")))).collect();
                let (dream, id) = (dream.clone(), project.id.clone());
                links.push(Button::new(SharedString::from(format!("memory-dream-pair-{}", project.id))).ghost().xsmall().h_auto().p_0()
                    .text_size(px(12.)).text_color(theme::accent_text()).disabled(others.is_empty()).child(tr("memory_page_dream_pair"))
                    .tooltip(tr_shared("dream_confirm_pair_hint", &[]))
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                        let mut menu = sidebar::menu_style(menu).min_w(px(240.));
                        for (other, label) in others.clone() {
                            let (dream, id) = (dream.clone(), id.clone());
                            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                dream.update(cx, |d, cx| d.update_project(&id, json!({ "alias_of": other }), window, cx));
                            }));
                        }
                        menu
                    }).into_any_element());
            }
            div().flex().flex_col().py(px(9.))
                .child(div().flex().items_center().gap(px(10.)).text_size(px(13.))
                    .child(div().flex_1().min_w_0().flex().flex_col()
                        .child(div().truncate().text_color(if project.enabled { theme::text() } else { theme::muted() }).child(project.name.clone()))
                        .child(div().text_size(px(12.)).text_color(if active { theme::accent_text() } else { theme::faint() }).truncate().child(last)))
                    .child(seg)
                    .children(switch))
                .children(error.map(|e| div().mt(px(4.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal()
                    .child(mem::error_text(&e))))
                .when(!links.is_empty(), |el| el.child(div().mt(px(4.)).flex().flex_wrap().gap_x(px(12.)).children(links)))
        }))
        });
        div().mt(px(14.)).pt(px(12.)).border_t_1().border_color(theme::settings_card_border()).flex().flex_col().child(header).children(list)
    }
}

/// O título com o traço até a borda (`.divt`).
pub(super) fn divider(text: String) -> Div {
    div().mt(px(18.)).mb(px(10.)).flex().items_center().gap(px(8.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
        .child(text).child(div().flex_1().h(px(1.)).bg(theme::settings_card_border()))
}
