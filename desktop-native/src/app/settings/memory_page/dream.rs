//! O cartão do Sonho nos Ajustes: o interruptor no cabeçalho, o horário, a máquina que sonha, o custo com a barra do mês
//! e os tetos, e os projetos que sonham, recolhidos. Usa o `DreamPage` de sempre; "O que mudou" e "Como sonhou" abrem os
//! diálogos de antes.
use super::*;
use super::super::api_keys::Feature;
use super::super::memory_dream::{self as mem, Field};
use super::super::page_kit::{Day, Look, card, day_label, marked, money, parse_local, press, s2, seg, seg_option, svg_icon, toggle, toggle_scaled, toggle_tri};
use super::super::private_memory::Mark;
use super::notes::{focus_ring, search_field};
use super::places::{home_short, shorten};
use gpui_kit::base::Button as Press;
use super::settings::{bar, claude_selects, hint, radio, set_row};
use chrono::{Local, TimeZone};
use serde_json::json;

const ICON_MOON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>"#;

const ICON_INFO: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/></svg>"#;

/// O que o cartão do Sonho guarda entre um desenho e outro.
#[derive(Default)]
pub(super) struct DreamUi {
    /// "Projetos que sonham" recolhido pela pessoa; começa aberto, como no desenho.
    projects_closed: bool,
    /// O filtro da lista e a rolagem dela, com a barra sempre à vista. Busca ou filtro novos voltam ao topo.
    filter: DreamFilter,
    list_scroll: ScrollHandle,
    list_seen: (String, DreamFilter),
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
        let last = if !status.projects.is_empty() && status.projects.iter().all(|p| !p.enabled) { tr("memory_page_dream_no_project") }
            else { last_line(self.settings_ui.memory_page.runs.ok(), &status.projects) };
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
        let dreamer = dream.read(cx).dreamer_config().cloned();
        let claude_off = busy_config || busy.contains(mem::NEW_PROJECTS);
        let claude = dreamer.and_then(|c| Some((c.claude_pick()?, c.first_writer))).map(|(pick, first_writer)| {
            let kind = tr(if pick.current.latest { "memory_page_model_follows" } else { "memory_page_model_pinned" });
            let reviewer = match first_writer.as_deref() {
                Some("openrouter") => Some(tr("memory_page_sum_openrouter")),
                Some("codex") => Some(tr("memory_page_sum_codex")),
                Some("api") => Some(tr("memory_page_dream_own_api")),
                _ => None,
            };
            let desc = match reviewer {
                Some(name) => format!("{kind} · {}", tr("memory_page_dream_model_reserve").replace("{nome}", &name)),
                None => kind,
            };
            let (weak, dream) = (cx.entity().downgrade(), dream.clone());
            let (model, effort) = claude_selects("memory-dream-claude", &pick, claude_off, Rc::new(move |change, window, cx| {
                let dream = dream.clone();
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config", tr("memory_page_saved_toast"), window, cx,
                    move |d, window, cx| d.save_claude(change, window, cx)));
            }));
            div().flex().flex_col()
                .child(set_row(tr("memory_page_dream_model"), Some(desc), model).pb(px(6.)))
                .child(set_row(tr("memory_page_dream_effort"), None, effort).pt(px(6.)))
        });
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
            .children(claude)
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

    /// "Projetos que sonham (N de M)": "Todos os projetos" muda de uma vez o que o filtro e a busca deixam à vista,
    /// "Projetos novos" diz como entra o projeto que aparecer depois, e a lista mostra 8 linhas e cresce de 20 em 20.
    fn render_dream_projects(&mut self, dream: &Entity<DreamPage>, status: &super::super::memory_dream::Status, busy: &HashSet<String>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = !self.settings_ui.memory_page.dream.projects_closed;
        let on = status.projects.iter().filter(|p| p.enabled).count();
        let summary = Press::new("memory-dream-projects").flex().items_center().gap(px(6.)).text_size(px(13.)).text_color(theme::muted()).cursor_pointer()
            .rounded(px(6.)).hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()).underline())
            .child(div().w(px(10.)).flex().justify_center().child(if open { "⌄" } else { "›" }))
            .child(tr("memory_page_dream_projects").replace("{n}", &on.to_string()).replace("{total}", &status.projects.len().to_string()))
            .on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.settings_ui.memory_page.dream;
                ui.projects_closed = !ui.projects_closed;
                cx.notify();
            }));
        let head = div().mt(px(14.)).pt(px(12.)).border_t_1().border_color(theme::settings_card_border()).flex().flex_col().child(div().flex().child(summary));
        if !open { return head; }
        let search = dream.read(cx).search.clone();
        let query = search.read(cx).value().trim().to_lowercase();
        let ui = &mut self.settings_ui.memory_page.dream;
        if ui.list_seen != (query.clone(), ui.filter) {
            ui.list_seen = (query.clone(), ui.filter);
            ui.list_scroll.set_offset(point(px(0.), px(0.)));
        }
        let (filter, scroll) = (ui.filter, ui.list_scroll.clone());
        let visible = visible_projects(&status.projects, &query, filter);
        let filtered = !query.is_empty() || filter != DreamFilter::All;
        let bulk_busy = busy.contains("projects");
        let ids: Rc<[String]> = visible.iter().map(|p| p.id.clone()).collect();
        let count = ids.len();
        let visible_on = visible.iter().filter(|p| p.enabled).count();
        // "Todos os projetos": o interruptor de três estados liga tudo o que está à vista, menos quando já está tudo ligado.
        let all = all_state(&visible);
        let shared = shared_mode(&visible).map(str::to_owned);
        let (weak, all_dream, all_ids) = (cx.entity().downgrade(), dream.clone(), ids.clone());
        let all_switch = toggle_tri("memory-dream-all".into(), all, bulk_busy || count == 0, tr("memory_page_dream_all_switch"), 0.8, window, cx,
            move |next, window, cx| {
                let (dream, ids) = (all_dream.clone(), all_ids.to_vec());
                let done = tr(if next { "memory_page_dream_done_all_on" } else { "memory_page_dream_done_all_off" }).replace("{n}", &ids.len().to_string());
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "projects", done, window, cx,
                    move |d, window, cx| d.update_projects("projects".into(), ids, Some(next), None, window, cx)));
            });
        let all_seg = seg(MODES.into_iter().map(|(mode, label, _)| {
            let pressed = count > 0 && shared.as_deref() == Some(mode);
            let (dream, ids) = (dream.clone(), ids.clone());
            seg_option(SharedString::from(format!("memory-dream-all-{mode}")), tr(label), pressed, bulk_busy || count == 0, window, cx)
                .when(!pressed, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    let ids = ids.to_vec();
                    let key = if mode == "key" { "memory_page_dream_done_all_key" } else { "memory_page_dream_done_all_account" };
                    let done = tr(key).replace("{n}", &ids.len().to_string());
                    this.memory_dream_change(&dream, "projects", done, window, cx,
                        move |d, window, cx| d.update_projects("projects".into(), ids, None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let all_title = match (filtered, count) {
            (false, _) => tr("memory_page_dream_all_title"),
            (true, 1) => tr("memory_page_dream_all_filtered_one"),
            (true, n) => tr("memory_page_dream_all_filtered").replace("{n}", &n.to_string()),
        };
        let all_sub = tr("memory_page_dream_all_sub").replace("{on}", &visible_on.to_string()).replace("{total}", &count.to_string());
        let all_row = bulk_row(all_title, all_sub, all_seg, all_switch);
        // "Projetos novos": os dois campos da configuração da máquina que sonha, para o projeto que aparecer sem escolha
        // gravada. Servidor que não os manda também não os guarda: a linha fica apagada.
        let new_projects = dream.read(cx).dreamer_config().and_then(|c| c.new_projects().map(|(on, mode)| (on, mode.to_owned())));
        let supported = new_projects.is_some();
        let (new_on, new_mode) = new_projects.unwrap_or((false, "key".to_owned()));
        let new_off = !supported || busy.contains(mem::NEW_PROJECTS) || busy.contains("config");
        let (weak, new_dream) = (cx.entity().downgrade(), dream.clone());
        let new_switch = toggle_scaled("memory-dream-new".into(), new_on, new_off, tr("memory_page_dream_new_switch"), 0.8, window, cx,
            move |next, window, cx| {
                let dream = new_dream.clone();
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, mem::NEW_PROJECTS, tr("memory_page_saved_toast"), window, cx,
                    move |d, window, cx| d.save_new_projects(Some(next), None, window, cx)));
            });
        let new_seg = seg(MODES.into_iter().map(|(mode, label, _)| {
            let pressed = new_mode == mode;
            let dream = dream.clone();
            seg_option(SharedString::from(format!("memory-dream-new-{mode}")), tr(label), pressed, new_off, window, cx)
                .when(!pressed && !new_off, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    this.memory_dream_change(&dream, mem::NEW_PROJECTS, tr("memory_page_saved_toast"), window, cx,
                        move |d, window, cx| d.save_new_projects(None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let new_sub = match (new_on, new_mode.as_str()) {
            (false, _) => tr("memory_page_dream_new_sub_off"),
            (true, "account") => tr("memory_page_dream_new_sub_account"),
            _ => tr("memory_page_dream_new_sub_key"),
        };
        let new_row = bulk_row(tr("memory_page_dream_new_title"), new_sub, new_seg, new_switch).when(!supported, |el| el.opacity(0.45));
        let strong = HighlightStyle { color: Some(theme::body_text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
        let (plain, ranges) = marked(&tr("memory_page_dream_pay_hint"), "**");
        let pay_hint = div().flex().items_start().gap(px(8.)).px(px(2.)).pt(px(2.)).pb(px(10.)).text_size(px(12.)).text_color(theme::muted())
            .child(div().mt(px(1.)).flex_shrink_0().child(svg_icon(ICON_INFO, 14., theme::faint())))
            .child(div().flex_1().min_w_0().whitespace_normal().child(StyledText::new(plain).with_highlights(ranges.into_iter().map(move |r| (r, strong)))));
        // A busca e o filtro.
        // Base em px: a de 0% vira o tamanho do conteúdo ao medir e joga o filtro para a linha de baixo.
        let search_box = search_field(&search, tr("memory_page_dream_filter"), true, window, cx).flex_basis(px(140.));
        let filters = seg([(DreamFilter::All, "memory_page_dream_filter_all"), (DreamFilter::On, "memory_page_dream_filter_on"), (DreamFilter::Off, "memory_page_dream_filter_off")]
            .into_iter().map(|(choice, label)| {
                let pressed = filter == choice;
                seg_option(SharedString::from(format!("memory-dream-filter-{choice:?}")), tr(label), pressed, false, window, cx)
                    .when(!pressed, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_ui.memory_page.dream.filter = choice;
                        cx.notify();
                    })))
                    .into_any_element()
            }).collect::<Vec<_>>());
        let tools = div().mt(px(4.)).mb(px(2.)).flex().flex_wrap().items_center().gap(px(8.)).child(search_box).child(filters);
        let repeated = repeated_names(&status.projects);
        let rows: Vec<AnyElement> = visible.iter().enumerate().map(|(n, project)| {
            let path = repeated.contains(project.name.as_str()).then(|| project.path.as_deref().map(folder_line)).flatten();
            self.render_dream_project_row(dream, status, project, path, busy, bulk_busy, n + 1 < visible.len(), window, cx).into_any_element()
        }).collect();
        let empty = visible.is_empty().then(|| div().py(px(14.)).text_center().text_size(px(12.5)).text_color(theme::faint()).child(tr("memory_page_dream_empty")));
        head.child(div().mt(px(8.)).flex().flex_col().min_w_0()
            .child(all_row).child(new_row).child(pay_hint).child(tools)
            .child(div().relative().mt(px(2.))
                .child(crate::app::nested_scroll::stop_wheel_when_scrollable(div().id("memory-dream-project-list").max_h(px(LIST_MAX_H)).overflow_y_scroll().track_scroll(&scroll)
                    .pr(px(14.)).flex().flex_col().children(rows).children(empty), scroll.clone()))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll).mode(ScrollbarMode::Always)))))
    }

    /// Uma linha da lista: nome (com a pasta quando o nome se repete), a última vez ou o que está fazendo agora, quem
    /// paga, o interruptor e os links do que o projeto tem.
    #[allow(clippy::too_many_arguments)]
    fn render_dream_project_row(&mut self, dream: &Entity<DreamPage>, status: &super::super::memory_dream::Status, project: &mem::Project,
        path: Option<String>, busy: &HashSet<String>, bulk_busy: bool, divided: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = Local::now();
        let key = format!("project:{}", project.id);
        let row_busy = bulk_busy || busy.contains(&key);
        let (running, live) = {
            let d = dream.read(cx);
            (d.dreaming(), d.row_state(&project.id).cloned())
        };
        let live = live.as_ref();
        let error = match live { Some(p) => p.error.clone(), None => project.last_error.clone() };
        let when = project.last_dream_at.as_deref().and_then(parse_local).map(|at| day_label(at, now, Day::Ago));
        // Durante a rodada, a linha de baixo diz o que ela está fazendo com o projeto.
        let (last, active) = match (live, when, project.mode.as_str()) {
            (Some(p), _, _) if p.status == "queued" => (tr_shared("dream_row_queued", &[]), false),
            (Some(p), _, _) if mem::is_active(&p.status) => (mem::row_activity(p), true),
            (Some(p), _, _) if p.status == "done" => (tr_shared("dream_row_done", &[("notes", &mem::notes_summary(p.notes)), ("cost", &money(p.cost_usd))]), false),
            (_, None, _) if project.enabled => (tr("memory_page_dream_next_night"), false),
            (_, None, _) => (tr("memory_page_dream_project_never"), false),
            (_, Some(when), "account") => (tr("memory_page_dream_project_account").replace("{quando}", &when), false),
            (_, Some(when), _) => (tr("memory_page_dream_project_last").replace("{quando}", &when).replace("{valor}", &money(project.last_cost_usd)), false),
        };
        let mode_seg = seg(MODES.into_iter().map(|(mode, label, done)| {
            let pressed = project.mode == mode;
            let (dream, id, key) = (dream.clone(), project.id.clone(), key.clone());
            seg_option(SharedString::from(format!("memory-dream-mode-{}-{mode}", project.id)), tr(label), pressed, row_busy, window, cx)
                .when(!pressed, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    let (id, key) = (id.clone(), key.clone());
                    this.memory_dream_change(&dream, &key.clone(), tr(done), window, cx,
                        move |d, window, cx| d.update_projects(key, vec![id], None, Some(mode), window, cx));
                })))
                .into_any_element()
        }).collect::<Vec<_>>());
        let (weak, switch_dream, id, name, switch_key) = (cx.entity().downgrade(), dream.clone(), project.id.clone(), project.name.clone(), key.clone());
        let switch = toggle_scaled(SharedString::from(format!("memory-dream-project-{}", project.id)), project.enabled, row_busy,
            format!("{}, {}", tr("memory_page_dream_switch"), project.name), 0.8, window, cx, move |next, window, cx| {
                let (dream, id, name, key) = (switch_dream.clone(), id.clone(), name.clone(), switch_key.clone());
                let done = tr(if next { "memory_page_dream_project_on" } else { "memory_page_dream_project_off" }).replace("{projeto}", &name);
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, &key.clone(), done, window, cx,
                    move |d, window, cx| d.update_projects(key, vec![id], Some(next), None, window, cx)));
            });
        let dream_page = dream.read(cx);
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
        div().flex().flex_col().py(px(9.)).when(divided, |el| el.border_b_1().border_color(theme::settings_card_border()))
            .child(div().flex().items_center().gap(px(10.)).text_size(px(13.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_color(if project.enabled { theme::text() } else { theme::muted() }).child(project.name.clone()))
                    // O fim da pasta é o que separa dois projetos de mesmo nome: corta no começo.
                    .children(path.map(|p| div().mt(px(1.)).overflow_hidden().whitespace_nowrap().text_ellipsis_start().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::faint()).child(p)))
                    .child(div().text_size(px(12.)).text_color(if active { theme::accent_text() } else { theme::faint() }).truncate().child(last)))
                .child(mode_seg)
                .child(switch))
            .children(error.map(|e| div().mt(px(4.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal()
                .child(mem::error_text(&e))))
            .when(!links.is_empty(), |el| el.child(div().mt(px(4.)).flex().flex_wrap().gap_x(px(12.)).children(links)))
    }
}

/// A lista longa rola por dentro e não empurra o resto do cartão.
const LIST_MAX_H: f32 = 420.;

/// Quem paga: o valor do servidor, o rótulo e o aviso depois de trocar um projeto.
const MODES: [(&str, &str, &str); 2] = [("key", "memory_page_dream_mode_key", "memory_page_dream_paid_key"),
    ("account", "memory_page_dream_mode_account", "memory_page_dream_paid_account")];

/// O filtro da lista de projetos.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum DreamFilter { #[default] All, On, Off }

/// Os projetos que o filtro e a busca deixam, procurando no nome e na pasta, em ordem alfabética do nome e depois da
/// pasta; `query` já vem aparada e em minúsculas.
fn visible_projects<'a>(projects: &'a [mem::Project], query: &str, filter: DreamFilter) -> Vec<&'a mem::Project> {
    let home = if query.is_empty() { String::new() } else { std::env::var("HOME").unwrap_or_default() };
    let mut out: Vec<_> = projects.iter()
        .filter(|p| match filter { DreamFilter::All => true, DreamFilter::On => p.enabled, DreamFilter::Off => !p.enabled })
        .filter(|p| query.is_empty() || p.name.to_lowercase().contains(query)
            || p.path.as_deref().is_some_and(|path| shorten(&home, path).to_lowercase().contains(query)))
        .collect();
    out.sort_by_cached_key(|p| (p.name.to_lowercase(), p.path.clone()));
    out
}

/// A pasta com a pasta pessoal trocada por "~"; a do projeto pode ser de outra máquina, então vale qualquer
/// `/home/<pessoa>`, `/Users/<pessoa>` ou `C:\Users\<pessoa>`, como no `tildePath` do core.
fn folder_line(path: &str) -> String {
    let short = home_short(path);
    if short != path { return short; }
    let windows = path.len() > 9 && path.as_bytes()[0].is_ascii_alphabetic() && path[1..].to_ascii_lowercase().starts_with(":\\users\\");
    let (rest, sep) = match (path.strip_prefix("/home/").or_else(|| path.strip_prefix("/Users/")), windows) {
        (Some(rest), _) => (rest, '/'),
        (None, true) => (&path[9..], '\\'),
        _ => return path.to_owned(),
    };
    match rest.find(sep) {
        Some(0) => path.to_owned(),
        Some(at) => format!("~{}", &rest[at..]),
        None if !rest.is_empty() => "~".to_owned(),
        None => path.to_owned(),
    }
}

/// "Sonhar todos": desligado quando nenhum à vista sonha, ligado quando todos sonham, misto (None) no meio.
fn all_state(visible: &[&mem::Project]) -> Option<bool> {
    let on = visible.iter().filter(|p| p.enabled).count();
    if on == 0 { Some(false) } else if on == visible.len() { Some(true) } else { None }
}

/// Quem paga, quando todos os projetos à vista pagam do mesmo jeito.
fn shared_mode<'a>(visible: &[&'a mem::Project]) -> Option<&'a str> {
    let first = visible.first()?.mode.as_str();
    visible.iter().all(|p| p.mode == first).then_some(first)
}

/// Os nomes que mais de um projeto usa: só neles a pasta aparece embaixo do nome.
fn repeated_names(projects: &[mem::Project]) -> HashSet<&str> {
    let mut seen = HashSet::new();
    projects.iter().filter(|p| !seen.insert(p.name.as_str())).map(|p| p.name.as_str()).collect()
}

/// A caixa de "Todos os projetos" e de "Projetos novos": título, a linha de baixo, quem paga e o interruptor.
fn bulk_row(title: String, sub: String, seg: Div, switch: AnyElement) -> Div {
    div().mb(px(8.)).flex().items_center().gap(px(10.)).px(px(12.)).py(px(10.)).rounded(px(10.)).bg(s2()).border_1().border_color(theme::settings_card_border())
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(13.)).text_color(theme::text()).child(title))
            .child(div().mt(px(1.)).whitespace_normal().text_size(px(12.)).text_color(theme::faint()).child(sub)))
        .child(seg)
        .child(switch)
}

/// O título com o traço até a borda (`.divt`).
pub(super) fn divider(text: String) -> Div {
    div().mt(px(18.)).mb(px(10.)).flex().items_center().gap(px(8.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
        .child(text).child(div().flex_1().h(px(1.)).bg(theme::settings_card_border()))
}

#[cfg(test)]
mod tests {
    use super::{DreamFilter, all_state, folder_line, repeated_names, shared_mode, visible_projects};
    use super::super::super::memory_dream::{Project, patch_projects, restore_projects};

    fn project(id: &str, name: &str, enabled: bool, mode: &str, path: Option<&str>) -> Project {
        serde_json::from_value(serde_json::json!({"id": id, "name": name, "enabled": enabled, "mode": mode,
            "last_dream_at": null, "last_run_id": null, "last_error": null, "path": path})).unwrap()
    }

    fn sample() -> Vec<Project> {
        vec![
            project("a", "hangar", true, "key", None),
            project("b", "promedico", false, "key", Some("/srv/sistemas/promedico")),
            project("c", "promedico", false, "account", Some("/srv/Projetos/promedico")),
            project("d", "laudo-ia", true, "account", None),
        ]
    }

    #[test]
    fn the_filter_and_the_search_decide_what_all_projects_changes() {
        let all = sample();
        let ids = |v: Vec<&Project>| v.into_iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        // Ordem do nome, sem olhar maiúscula, e a pasta desempata os nomes iguais.
        assert_eq!(ids(visible_projects(&all, "", DreamFilter::All)), ["a", "d", "c", "b"]);
        assert_eq!(ids(visible_projects(&all, "", DreamFilter::On)), ["a", "d"]);
        assert_eq!(ids(visible_projects(&all, "", DreamFilter::Off)), ["c", "b"]);
        assert_eq!(ids(visible_projects(&all, "promed", DreamFilter::All)), ["c", "b"]);
        // A pasta também conta na busca, para separar os dois "promedico".
        assert_eq!(ids(visible_projects(&all, "projetos", DreamFilter::All)), ["c"]);
        assert!(visible_projects(&all, "promedico", DreamFilter::On).is_empty());
    }

    #[test]
    fn the_all_switch_has_three_states_and_the_mode_shows_only_when_shared() {
        let all = sample();
        let pick = |ids: &[&str]| all.iter().filter(|p| ids.contains(&p.id.as_str())).collect::<Vec<_>>();
        assert_eq!(all_state(&pick(&["a", "d"])), Some(true));
        assert_eq!(all_state(&pick(&["b", "c"])), Some(false));
        assert_eq!(all_state(&pick(&["a", "b"])), None);
        assert_eq!(all_state(&[]), Some(false));
        assert_eq!(shared_mode(&pick(&["a", "b"])), Some("key"));
        assert_eq!(shared_mode(&pick(&["a", "c"])), None);
        assert_eq!(shared_mode(&[]), None);
    }

    #[test]
    fn the_name_order_ignores_case() {
        let all = vec![project("a", "zeta", true, "key", None), project("b", "Alfa", true, "key", None), project("c", "beta", true, "key", None)];
        let names: Vec<_> = visible_projects(&all, "", DreamFilter::All).into_iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Alfa", "beta", "zeta"]);
    }

    #[test]
    fn the_folder_line_trades_any_home_for_a_tilde() {
        assert_eq!(folder_line("/home/ana/sistemas/legado/promedico"), "~/sistemas/legado/promedico");
        assert_eq!(folder_line("/Users/ana/promedico"), "~/promedico");
        assert_eq!(folder_line("C:\\Users\\ana\\promedico"), "~\\promedico");
        assert_eq!(folder_line("/home/ana"), "~");
        assert_eq!(folder_line("/srv/promedico"), "/srv/promedico");
        assert_eq!(folder_line("/home/"), "/home/");
    }

    #[test]
    fn only_a_repeated_name_shows_the_folder() {
        let all = sample();
        let repeated = repeated_names(&all);
        assert!(repeated.contains("promedico"));
        assert!(!repeated.contains("hangar"));
        assert_eq!(repeated.len(), 1);
    }

    #[test]
    fn a_refused_batch_puts_every_project_back() {
        let mut all = sample();
        let ids = vec!["b".to_owned(), "c".to_owned()];
        let before = patch_projects(&mut all, &ids, Some(true), Some("key"));
        assert!(all.iter().all(|p| p.enabled));
        assert!(all.iter().filter(|p| ids.contains(&p.id)).all(|p| p.mode == "key"));
        restore_projects(&mut all, before);
        let state: Vec<(bool, &str)> = all.iter().map(|p| (p.enabled, p.mode.as_str())).collect();
        assert_eq!(state, [(true, "key"), (false, "key"), (false, "account"), (true, "account")]);
    }
}
