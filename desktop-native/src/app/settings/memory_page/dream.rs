//! A aba Sonho: a faixa com a rodada no ar ou por que esta noite não sonha, as noites, as sugestões e a atividade à esquerda,
//! e à direita quando e onde sonha. Usa o `DreamPage` de sempre; "O que mudou" e "Como sonhou" abrem os diálogos de antes.
use super::*;
use super::super::memory_dream::{self as mem, Field, RoundState};
use super::super::page_kit::{Day, Look, day_label, money, parse_local, s2, toggle};
use super::detail::small;
use super::parts::{dream_outdated, dream_ready, field_row, line, panel, panel_head, quiet, rich, ruled, stacked, status_missing};
use super::settings::{bar, claude_selects, select};
use chrono::{Local, NaiveDate, TimeZone};
use serde_json::json;

/// O que as abas do Sonho guardam entre um desenho e outro.
#[derive(Default)]
pub(super) struct DreamUi {
    /// A noite escolhida em "Últimas noites"; sem escolha, a última que sonhou.
    pub(super) night: Option<NaiveDate>,
    /// O filtro da tabela de projetos, a linha aberta e se mostra todos.
    pub(super) filter: super::projects::DreamFilter,
    pub(super) open: Option<String>,
    pub(super) all_projects: bool,
    /// "Fora destas pastas" aberto.
    pub(super) outside: bool,
    /// Todas as rodadas lidas na aba Gasto, e não só as primeiras.
    pub(super) all_rounds: bool,
    /// Horário, tetos, chave e a máquina deles como estavam: a troca confirmada vira o aviso no pé da janela.
    seen: Option<(String, f64, Option<f64>, String, String, Option<Option<u32>>)>,
}

/// Por que esta noite não vai sonhar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Quiet { Off, NoProject }

/// `None` = sonha no horário, ou já está sonhando. `nothing`: ligado, mas sem projeto nem memória do usuário para arrumar.
pub(super) fn quiet_night(enabled: bool, nothing: bool, dreaming: bool) -> Option<Quiet> {
    match (dreaming, enabled, nothing) {
        (true, ..) => None,
        (_, false, _) => Some(Quiet::Off),
        (_, true, true) => Some(Quiet::NoProject),
        _ => None,
    }
}

/// O texto da "Último:" do horário, pela rodada mais nova; sem as rodadas, pelo projeto que sonhou por último.
fn last_line(runs: Option<&api::Runs>, projects: &[mem::Project]) -> String {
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

/// A faixa no alto da aba: o aviso na cor de `tone`, ou neutra.
fn strip(tone: Option<Hsla>, mark: AnyElement, title: &str, text: &str, detail: String, action: Option<AnyElement>) -> Div {
    let (bg, border) = match tone {
        Some(tone) => (theme::settings_card().blend(tone.opacity(0.08)), line().blend(tone.opacity(0.26))),
        None => (theme::settings_card(), line()),
    };
    div().w_full().flex().items_center().gap(px(12.)).pl(px(14.)).pr(px(10.)).py(px(9.)).min_h(px(46.)).rounded(px(10.)).bg(bg).border_1().border_color(border)
        .child(mark)
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(13.5)).text_color(theme::body_text()).whitespace_normal().child(rich(&format!("**{title}** {text}"))))
            .when(!detail.is_empty(), |el| el.child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(detail))))
        .children(action)
}

fn dot(color: Hsla) -> AnyElement { div().size(px(7.)).flex_shrink_0().rounded_full().bg(color).into_any_element() }

fn render_round(dream: &Entity<DreamPage>, cx: &App) -> Option<AnyElement> {
    let round = dream.read(cx).round()?;
    let act = dream.clone();
    let strip = match round.state {
        RoundState::Running { fraction, stopping } => {
            let stop = small("memory-dream-stop", Look::Plain).disabled(stopping).when(stopping, |el| el.opacity(0.45))
                .child(tr_shared(if stopping { "dream_progress_stopping" } else { "dream_progress_stop" }, &[]))
                .on_click(move |_, window, cx| act.update(cx, |d, cx| d.stop(window, cx)));
            div().flex().flex_col().gap(px(8.))
                .child(strip(None, mem::pulse_dot("strip", 7.), &round.title, &round.text, round.detail, Some(stop.into_any_element())))
                .child(bar(fraction))
        }
        RoundState::Failed { busy } => {
            let retry = small("memory-dream-again", Look::Primary).disabled(busy).when(busy, |el| el.opacity(0.45))
                .child(tr_shared("dream_progress_retry", &[]))
                .on_click(move |_, window, cx| act.update(cx, |d, cx| d.run_now(None, window, cx)));
            strip(Some(theme::danger()), dot(theme::danger()), &round.title, &round.text, round.detail, Some(retry.into_any_element()))
        }
        RoundState::Ended(run) => {
            let changes = small("memory-dream-round-changes", Look::Plain).child(tr("memory_page_dream_changes"))
                .on_click(move |_, window, cx| act.update(cx, |d, cx| d.open_changes(run.clone(), None, window, cx)));
            strip(None, dot(theme::success()), &round.title, &round.text, round.detail, Some(changes.into_any_element()))
        }
    };
    Some(strip.id("memory-dream-round").role(Role::Status).into_any_element())
}

fn render_suggestions(dream: &Entity<DreamPage>, status: &mem::Status) -> Option<Div> {
    if status.suggestions.is_empty() { return None; }
    let rows = status.suggestions.iter().enumerate().map(|(n, s)| {
        let dream = dream.clone();
        ruled(div().flex().items_center().gap(px(16.)).px(px(16.)).py(px(11.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(13.5)).text_color(theme::text()).whitespace_normal().child(s.text.clone()))
                .children(s.conflicts_with.as_str().filter(|c| !c.is_empty()).map(|line| div().text_size(px(12.5)).text_color(theme::muted())
                    .whitespace_normal().child(tr_shared("dream_suggestion_conflict", &[("line", line)])))))
            .child(quiet(SharedString::from(format!("memory-dream-dismiss-{n}")), tr("memory_page_dream_dismiss"))
                .on_click(move |_, window, cx| dream.update(cx, |d, cx| d.dismiss(n, window, cx)))))
    }).collect::<Vec<_>>();
    Some(panel().child(panel_head(tr("memory_page_dream_suggestions"), Some(tr("memory_page_dream_suggestions_sub")), None)).children(rows))
}

fn danger(text: String) -> Div {
    div().px(px(16.)).pb(px(8.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(text)
}

impl Hangar {
    pub(super) fn render_memory_dream_tab(&mut self, dream: Option<&Entity<DreamPage>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let activity = self.render_memory_activity(dream, cx);
        let (dream, config, status) = match dream_ready(dream, cx) {
            Ok(ready) => ready,
            Err(instead) => {
                // A que sonha não respondeu: ainda dá para escolher outra.
                let choose = dream.filter(|d| d.read(cx).failure().is_some()).cloned().map(|d| panel().child(self.render_dreamer_row(&d, cx)));
                return div().flex().flex_col().gap(px(16.)).child(instead).children(choose).child(activity);
            }
        };
        let round = render_round(&dream, cx);
        let reason = { let d = dream.read(cx); quiet_night(config.enabled, d.nothing_to_dream(), d.dreaming()) };
        let quiet_strip = reason.map(|reason| {
            let action = (reason == Quiet::NoProject).then(|| small("memory-dream-pick", Look::Plain).child(tr("memory_page_quiet_pick"))
                .on_click(cx.listener(|this, _, _, cx| this.memory_show_tab(MemoryTab::Projects, cx))).into_any_element());
            let text = tr(match reason { Quiet::NoProject => "memory_page_quiet_no_project", Quiet::Off => "memory_page_quiet_off" });
            strip(Some(theme::warning()), dot(theme::warning()), &tr("memory_page_quiet_title"), &text, String::new(), action)
        });
        let news: Vec<Div> = match &status {
            Some(status) => vec![self.render_dream_nights(&dream, status, cx)].into_iter().chain(render_suggestions(&dream, status)).collect(),
            None => vec![status_missing(&dream, cx)],
        };
        let settings = self.render_dream_settings(&dream, &config, status.as_ref(), window, cx);
        let settings = self.memory_target(TARGET_DREAM, div().child(settings), window, cx);
        let main = div().min_w_0().flex().flex_col().gap(px(16.)).children(news).child(activity);
        let columns = if stacked(window) { div().flex().flex_col().gap(px(16.)).child(main).child(settings) }
            else { div().flex().items_start().gap(px(16.)).child(main.flex_1()).child(settings.w(px(340.)).flex_shrink_0()) };
        div().flex().flex_col().gap(px(16.)).children(dream_outdated(&dream, cx)).children(round).children(quiet_strip).child(columns)
    }

    /// Quando, onde e com que modelo sonha.
    fn render_dream_settings(&mut self, dream: &Entity<DreamPage>, config: &mem::Config, status: Option<&mem::Status>, window: &mut Window,
        cx: &mut Context<Self>) -> Div {
        let d = dream.read(cx);
        let busy_config = d.busy.contains("config");
        let claude_off = busy_config || d.busy.contains(mem::NEW_PROJECTS);
        let hour_input = d.input(Field::Hour).clone();
        let hour_error = d.field_error.as_ref().filter(|(f, _)| *f == Field::Hour).map(|(_, e)| e.clone());
        let (weak, switch_dream) = (cx.entity().downgrade(), dream.clone());
        let switch = toggle("memory-dream-enabled".into(), config.enabled, busy_config, tr("memory_page_dream_switch"), window, cx, move |next, window, cx| {
            let dream = switch_dream.clone();
            let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config",
                tr(if next { "memory_page_dream_on" } else { "memory_page_dream_off" }), window, cx,
                move |d, window, cx| d.save(json!({ "enabled": next }), None, window, cx)));
        });
        let hour_focused = hour_input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let hour = div().w(px(72.)).px(px(10.)).py(px(4.)).rounded(px(8.)).bg(s2()).border_1()
            .border_color(if hour_focused { theme::accent() } else { theme::border_strong() }).text_size(px(13.)).text_color(theme::text())
            .child(Input::new(&hour_input).appearance(false).xsmall().disabled(busy_config).aria_label(tr("memory_page_dream_hour")));
        // Sem o estado não se sabe se já sonhou.
        let last = status.map(|s| last_line(self.settings_ui.memory_page.runs.ok(), &s.projects));
        let hour_row = div().flex().flex_col().child(field_row(tr("memory_page_dream_hour"), last, hour)).children(hour_error.map(danger));
        let machine_row = self.render_dreamer_row(dream, cx);
        let claude = config.claude_pick().map(|pick| {
            let kind = tr(if pick.current.latest { "memory_page_model_follows" } else { "memory_page_model_pinned" });
            let reviewer = match config.first_writer.as_deref() {
                Some("openrouter") => Some(tr("memory_page_sum_openrouter")),
                Some("codex") => Some(tr("memory_page_sum_codex")),
                Some("api") => Some(tr("memory_page_dream_own_api")),
                _ => None,
            };
            let desc = match reviewer {
                Some(name) => format!("{kind}, {}", tr("memory_page_dream_model_reserve").replace("{nome}", &name)),
                None => kind,
            };
            let (weak, dream) = (cx.entity().downgrade(), dream.clone());
            let (model, effort) = claude_selects("memory-dream-claude", &pick, claude_off, Rc::new(move |change, window, cx| {
                let dream = dream.clone();
                let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config", tr("memory_page_saved_toast"), window, cx,
                    move |d, window, cx| d.save_claude(change, window, cx)));
            }));
            [field_row(tr("memory_page_dream_model"), Some(desc), model), field_row(tr("memory_page_dream_effort"), None, effort)]
        });
        let user_memory = status.is_some_and(|s| !s.private_memory).then(|| {
            let (weak, dream) = (cx.entity().downgrade(), dream.clone());
            field_row(tr("memory_page_dream_user_memory"), Some(tr("memory_page_dream_user_memory_sub")), toggle("memory-dream-user".into(), config.user_memory, busy_config,
                tr("memory_page_dream_user_memory"), window, cx, move |next, window, cx| {
                    let dream = dream.clone();
                    let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "config", tr("memory_page_saved_toast"), window, cx,
                        move |d, window, cx| d.save(json!({ "user_memory": next }), None, window, cx)));
                }))
        });
        let rows = [hour_row, machine_row].into_iter().chain(claude.into_iter().flatten()).chain(user_memory).map(ruled);
        let rest = div().flex().flex_col().children(rows);
        // Desligado, o resto fica apagado e fora de alcance.
        let rest = if config.enabled { rest } else { rest.relative().opacity(0.45).child(div().absolute().inset_0().occlude()) };
        panel().child(field_row(tr("memory_page_dream_switch"), Some(tr("memory_page_dream_sub")), switch).items_start().py(px(14.))).child(rest)
    }

    /// Qual máquina sonha, com o menu para trocar e, embaixo, a que não respondeu e a que ainda guarda outra escolha.
    fn render_dreamer_row(&self, dream: &Entity<DreamPage>, cx: &mut Context<Self>) -> Div {
        let d = dream.read(cx);
        let busy = d.busy.contains("machine");
        let chosen = d.chosen();
        let machine = chosen.as_deref().map_or_else(|| tr("memory_page_choose"), |id| d.machine_label(id));
        let targets: Vec<(String, bool, Option<String>, Option<String>)> = d.targets.iter()
            .map(|t| (t.label.clone(), t.active, t.config.as_ref().map(|c| c.this_machine.clone()).filter(|m| !m.is_empty()), t.error.clone())).collect();
        let mut unconfirmed = d.unconfirmed.clone();
        for t in &d.targets {
            let other = t.config.as_ref().zip(chosen.as_ref()).is_some_and(|(c, id)| c.machine != *id);
            if other && !unconfirmed.contains(&t.label) { unconfirmed.push(t.label.clone()); }
        }
        // Escolher de novo a mesma grava em todas: é como a máquina que ficou com a escolha velha se acerta.
        let again = !unconfirmed.is_empty();
        // A máquina que não respondeu aparece no menu, apagada, e o motivo fica embaixo da linha.
        let unreachable: Vec<Div> = targets.iter().filter_map(|(label, _, _, error)| error.as_ref().map(|e| div().px(px(16.)).pb(px(8.)).text_size(px(12.))
            .text_color(theme::faint()).whitespace_normal().child(format!("{label}: {e}")))).collect();
        let (weak, menu_dream) = (cx.entity().downgrade(), dream.clone());
        let picker = select("memory-dreamer", machine, busy).dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = sidebar::menu_style(menu).min_w(px(240.));
            for (label, active, id, error) in targets.clone() {
                let on = id.is_some() && id == chosen;
                let off = id.is_none() || error.is_some();
                let place = match (&id, active) {
                    (Some(id), false) if !off => id.clone(),
                    (Some(_), true) if !off => tr("memory_page_this_device"),
                    _ => tr("memory_page_dream_machine_off"),
                };
                let (weak, dream) = (weak.clone(), menu_dream.clone());
                menu = menu.item(PopupMenuItem::new(format!("{label} · {place}")).checked(on).disabled(off).on_click(move |_, window, cx| {
                    let Some(id) = id.clone().filter(|_| !on || again) else { return };
                    let done = tr("memory_page_dream_machine_now").replace("{maquina}", &label);
                    let _ = weak.update(cx, |this, cx| this.memory_dream_change(&dream, "machine", done, window, cx,
                        move |d, window, cx| d.choose_machine(id, window, cx)));
                }));
            }
            menu
        });
        div().flex().flex_col().child(field_row(tr("memory_page_dream_machine"), Some(tr("memory_page_dream_machine_hint")), picker))
            .children(unreachable)
            .children(unconfirmed.into_iter().map(|label| danger(tr_shared("dream_machine_unconfirmed", &[("server", &label)]))))
    }

    /// Horário, tetos e chave gravados pelo campo (Enter ou sair dele): a troca confirmada vira aviso.
    pub(super) fn watch_dream_config(&mut self, dream: &Entity<DreamPage>, cx: &mut Context<Self>) {
        let Some(config) = dream.read(cx).config() else { return };
        let seen = &mut self.settings_ui.memory_page.dream.seen;
        // Roda a cada desenho de qualquer aba: só copia os campos quando um deles mudou.
        let same = seen.as_ref().is_some_and(|(hour, project_cap, month_cap, key, machine, rounds)| *hour == config.hour && *project_cap == config.project_cap_usd
            && *month_cap == config.month_cap_usd && *key == config.api_key && *machine == config.this_machine && *rounds == config.rounds_per_night);
        if same { return; }
        let now = (config.hour.clone(), config.project_cap_usd, config.month_cap_usd, config.api_key.clone(), config.this_machine.clone(), config.rounds_per_night);
        let Some(before) = seen.replace(now) else { return };
        // Outra máquina passou a sonhar: são os valores dela, ninguém gravou nada.
        if before.4 != config.this_machine { return; }
        let text = if before.0 != config.hour { tr("memory_page_dream_hour_saved").replace("{hora}", &config.hour) }
            else if before.3 != config.api_key { tr("memory_page_dream_key_saved") }
            else { tr("memory_page_saved_toast") };
        self.memory_page_toast(text, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Quiet, quiet_night};

    #[test]
    fn the_page_says_why_tonight_will_not_dream() {
        assert_eq!(quiet_night(true, true, false), Some(Quiet::NoProject));
        assert_eq!(quiet_night(false, false, false), Some(Quiet::Off));
        // Desligado vence: ligar um projeto não bastaria.
        assert_eq!(quiet_night(false, true, false), Some(Quiet::Off));
        assert_eq!(quiet_night(true, false, false), None);
        assert_eq!(quiet_night(true, true, true), None);
    }
}
