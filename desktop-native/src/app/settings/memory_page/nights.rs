//! "Últimas noites" da aba Sonho: as oito últimas, cada uma com quantos projetos sonharam, e o que a escolhida arrumou,
//! projeto a projeto. As noites vêm de `/api/dream/runs`; o que mudou, da rodada, lida só quando a noite aparece aberta.
use super::*;
use super::super::memory_dream::{self as mem, NoteCounts, Place, RunDetail};
use super::super::page_kit::{Look, money, press, s3, weekday};
use super::api::Run;
use super::notes::counted;
use super::parts::{failed, line, panel, panel_head, quiet, rich, ruled};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};

const SHOWN: i64 = 8;

/// O que uma rodada fez num projeto.
pub(super) struct Change { project: String, notes: NoteCounts, error: Option<String>, again: bool }

struct Night { day: NaiveDate, runs: Vec<Run> }

impl Night {
    fn projects(&self) -> u64 { self.runs.iter().map(|r| r.projects).sum() }
}

fn local(at: i64) -> Option<DateTime<Local>> { Local.timestamp_opt(at, 0).single() }

/// "sex 18/12".
pub(super) fn short_day(day: impl Datelike) -> String { format!("{} {:02}/{:02}", weekday(&day), day.day(), day.month()) }

/// "sex 18/12, 01:00".
pub(super) fn short_moment(at: i64) -> String {
    local(at).map(|at| format!("{}, {}", short_day(at), at.format("%H:%M"))).unwrap_or_default()
}

/// Os últimos dias até `today`, do mais velho ao de hoje, com as rodadas de cada um.
fn nights(runs: &[Run], today: NaiveDate) -> Vec<Night> {
    (0..SHOWN).rev().map(|back| {
        let day = today - chrono::Duration::days(back);
        Night { day, runs: runs.iter().filter(|r| local(r.at).is_some_and(|at| at.date_naive() == day)).cloned().collect() }
    }).collect()
}

fn total(notes: NoteCounts) -> usize { notes.new + notes.changed + notes.removed }

/// O que a rodada mudou num projeto, como o servidor conta: só a pasta gravada, e a mesma memória copiada em várias máquinas
/// uma vez.
fn count(places: &[Place]) -> NoteCounts {
    let mut seen: Vec<&Place> = Vec::new();
    let mut sum = NoteCounts { new: 0, changed: 0, removed: 0 };
    for place in places.iter().filter(|p| p.written) {
        if seen.iter().any(|s| s.before == place.before && s.after == place.after) { continue; }
        seen.push(place);
        sum.new += place.after.keys().filter(|k| !place.before.contains_key(*k)).count();
        let (retired, changed): (Vec<_>, Vec<_>) = place.after.iter()
            .filter(|(k, v)| place.before.get(*k).is_some_and(|b| b != *v)).partition(|(k, _)| place.retired.contains(*k));
        sum.changed += changed.len();
        sum.removed += retired.len() + place.before.keys().filter(|k| !place.after.contains_key(*k)).count();
    }
    sum
}

/// Lugar que o servidor não conseguiu ler agora, inteiro ou em parte: ler de novo pode trazê-lo. O `dream_io` da gravação
/// daquela noite vem sem `written`, com as notas dela, e não muda relendo.
fn unread_now(place: &Place) -> bool {
    place.error.as_deref() == Some("dream_io") && (place.written || place.before.is_empty() && place.after.is_empty())
}

/// O que a noite fez no projeto e, junto, o que falhou nele; `true` = houve falha.
fn summary(change: &Change) -> (String, bool) {
    match &change.error {
        Some(error) if total(change.notes) == 0 => (mem::error_text(error), true),
        Some(error) => (format!("{} · {}", mem::notes_summary(Some(change.notes)), mem::error_text(error)), true),
        None => (mem::notes_summary(Some(change.notes)), false),
    }
}

/// Os projetos da rodada, do que mais mudou ao que menos mudou.
fn changes(detail: RunDetail) -> Vec<Change> {
    let mut out: Vec<Change> = detail.projects.into_iter()
        .map(|p| Change { notes: count(&p.places), again: p.places.iter().any(unread_now), error: p.places.into_iter().find_map(|place| place.error), project: p.project }).collect();
    out.sort_by_key(|c| std::cmp::Reverse(total(c.notes)));
    out
}

/// O nome do projeto da rodada; a passada da memória do usuário tem nome próprio.
fn project_name(status: &mem::Status, id: &str) -> String {
    if id == "user" { return tr_shared("dream_progress_user", &[]); }
    status.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| tr("memory_page_night_gone_project"))
}

/// Um quadradinho por projeto, até nove, em colunas de três que crescem de baixo.
fn squares(projects: u64) -> Div {
    let mut left = projects.min(9);
    let area = div().h(px(30.)).flex().items_end().justify_center().gap(px(3.));
    if left == 0 { return area.child(div().w(px(14.)).h(px(2.)).rounded_full().bg(theme::border_strong())); }
    let mut columns = Vec::new();
    while left > 0 {
        let n = left.min(3);
        left -= n;
        columns.push(div().flex().flex_col().gap(px(3.)).children((0..n).map(|_| div().size(px(7.)).rounded(px(2.)).bg(theme::accent()))));
    }
    area.children(columns)
}

fn projects_label(n: u64) -> String { counted(n, "memory_page_projects_one", "memory_page_act_projects") }

impl Hangar {
    fn load_memory_run(&mut self, api: Api, run: String, cx: &mut Context<Self>) {
        let seq = self.settings_ui.memory_page.run_changes.entry(run.clone()).or_default().start();
        let id = run.clone();
        // A resposta traz o texto inteiro das notas: lida e comparada aqui, não trava a tela.
        let task = self.runtime.spawn(async move {
            api.server_read(&["dream", "runs", id.as_str()], &[], 30).await.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|value| serde_json::from_value::<RunDetail>(value).map_err(|_| tr("invalid_response"))).map(changes)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(Hangar::fetch_failure(&Failure::local(error.to_string()))));
            let _ = this.update(cx, |this, cx| {
                // Outra máquina passou a sonhar no meio do pedido: a rodada já não é desta lista.
                if let Some(entry) = this.settings_ui.memory_page.run_changes.get_mut(&run) { entry.finish(seq, result); }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn render_dream_nights(&mut self, dream: &Entity<DreamPage>, status: &mem::Status, cx: &mut Context<Self>) -> Div {
        let title = tr("memory_page_nights");
        let runs = match self.memory_runs_ready(&title, dream, cx) {
            Ok(runs) => runs,
            Err(instead) => return instead,
        };
        let today = Local::now().date_naive();
        let nights = nights(&runs, today);
        let picked = self.settings_ui.memory_page.dream.night;
        let chosen = nights.iter().position(|n| Some(n.day) == picked).or_else(|| nights.iter().rposition(|n| !n.runs.is_empty())).unwrap_or(nights.len() - 1);
        let dreams = nights.iter().map(|n| n.runs.len() as u64).sum::<u64>();
        // Servidor de antes não manda a contagem das notas: a frase fica só com os sonhos.
        let counts: Vec<NoteCounts> = nights.iter().flat_map(|n| n.runs.iter()).filter_map(|r| r.notes).collect();
        let tidied = counts.iter().map(|n| total(*n) as u64).sum::<u64>();
        let mut sub = counted(dreams, "memory_page_night_dreams_one", "memory_page_night_dreams");
        if !counts.is_empty() { sub = format!("{sub}, {}", counted(tidied, "memory_page_night_tidied_one", "memory_page_night_tidied")); }
        let cells = nights.iter().enumerate().map(|(n, night)| {
            let on = n == chosen;
            let label = if night.day == today { tr("memory_page_night_today") } else { format!("{} {:02}", weekday(&night.day), night.day.day()) };
            let below = if night.runs.is_empty() { tr("memory_page_night_none") } else { projects_label(night.projects()) };
            let day = night.day;
            gpui_kit::base::Button::new(SharedString::from(format!("memory-night-{n}"))).selected(on).accessibility_label(format!("{label}, {below}"))
                .flex().flex_col().items_center().flex_1().min_w(px(78.)).px(px(6.)).pt(px(9.)).pb(px(8.)).rounded(px(9.)).border_1()
                .border_color(if on { theme::border_strong() } else { line() })
                .when(on, |el| el.bg(s3()))
                .when(!on, |el| el.cursor_pointer().hover(|s| s.border_color(theme::border_strong())))
                .focus_visible(|s| s.border_color(theme::accent_focus()))
                .child(squares(night.projects()))
                .child(div().mt(px(6.)).text_size(px(12.)).text_color(if on { theme::text() } else { theme::muted() }).whitespace_nowrap().child(label))
                .child(div().mt(px(4.)).text_size(px(11.5)).text_color(if on { theme::body_text() } else { theme::faint() }).whitespace_nowrap().child(below))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_ui.memory_page.dream.night = Some(day);
                    cx.notify();
                }))
        }).collect::<Vec<_>>();
        let night = &nights[chosen];
        let mut body = Vec::new();
        if night.runs.is_empty() {
            let text = tr(if night.day == today { "memory_page_night_not_yet" } else { "memory_page_night_not_dreamed" });
            body.push(ruled(div().px(px(16.)).py(px(11.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(rich(&text))).into_any_element());
        }
        for run in &night.runs {
            let hour = local(run.at).map(|at| at.format("%H:%M").to_string()).unwrap_or_default();
            let head = tr("memory_page_night_head").replace("{dia}", &short_day(night.day)).replace("{hora}", &hour).replace("{valor}", &money(run.cost_usd));
            body.push(ruled(div().px(px(16.)).py(px(11.)).text_size(px(12.5)).text_color(theme::muted()).child(rich(&head))).into_any_element());
            body.extend(self.render_night_run(dream, status, run, cx));
        }
        panel().child(panel_head(title, Some(sub), None))
            .child(div().flex().flex_wrap().gap(px(6.)).px(px(16.)).pt(px(2.)).pb(px(14.)).children(cells))
            .children(body)
    }

    /// Os projetos que a rodada mexeu, com os links de cada um; ainda não lida, pede.
    fn render_night_run(&mut self, dream: &Entity<DreamPage>, status: &mem::Status, run: &Run, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.settings_ui.memory_page.run_changes.contains_key(&run.run_id) {
            if let Some(api) = dream.read(cx).dreamer() { self.load_memory_run(api, run.run_id.clone(), cx); }
        }
        let quiet_line = |text: String| ruled(div().px(px(16.)).py(px(11.)).text_size(px(12.5)).text_color(theme::muted()).child(text)).into_any_element();
        let Some(entry) = self.settings_ui.memory_page.run_changes.get(&run.run_id) else { return Vec::new() };
        let changes = match &entry.value {
            None => return vec![quiet_line(tr("loading"))],
            Some(Err(error)) => {
                let (id, again) = (run.run_id.clone(), dream.clone());
                let retry = press("memory-night-retry", Look::Plain).disabled(entry.loading).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(api) = again.read(cx).dreamer() { this.load_memory_run(api, id.clone(), cx); }
                    cx.notify();
                }));
                return vec![ruled(div().p(px(16.)).child(failed(tr("memory_page_night_failed").replace("{erro}", error), retry))).into_any_element()];
            }
            Some(Ok(changes)) if changes.is_empty() => return vec![quiet_line(tr_shared("dream_notes_none", &[]))],
            Some(Ok(changes)) => changes,
        };
        let d = dream.read(cx);
        changes.iter().enumerate().map(|(n, change)| {
            let name = project_name(status, &change.project);
            let (summary, failed) = summary(change);
            let color = if failed { theme::danger_text() } else { theme::muted() };
            let key = |what: &str| SharedString::from(format!("memory-night-{what}-{}-{n}", run.run_id));
            let retry = change.again.then(|| {
                let (id, again) = (run.run_id.clone(), dream.clone());
                quiet(key("retry"), tr("retry")).disabled(entry.loading).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(api) = again.read(cx).dreamer() { this.load_memory_run(api, id.clone(), cx); }
                    cx.notify();
                }))
            });
            let (d1, r1, p1) = (dream.clone(), run.run_id.clone(), change.project.clone());
            let changed = quiet(key("changes"), tr("memory_page_dream_changes"))
                .on_click(move |_, window, cx| d1.update(cx, |d, cx| d.open_changes(r1.clone(), Some(p1.clone()), window, cx)));
            let (d2, r2, p2, name2) = (dream.clone(), run.run_id.clone(), change.project.clone(), name.clone());
            let calls = quiet(key("calls"), tr("memory_page_dream_calls"))
                .on_click(move |_, window, cx| d2.update(cx, |d, cx| d.open_calls(r2.clone(), p2.clone(), name2.clone(), window, cx)));
            // Desfazer só na última rodada do projeto: a de antes já foi arrumada de novo por cima.
            let last = status.projects.iter().any(|p| p.id == change.project && p.last_run_id.as_deref() == Some(run.run_id.as_str()));
            let undo = (last && !d.undoing(&run.run_id, &change.project)).then(|| {
                let (d3, r3, p3) = (dream.clone(), run.run_id.clone(), change.project.clone());
                quiet(key("undo"), tr("memory_page_dream_undo")).on_click(move |_, window, cx| d3.update(cx, |d, cx| d.undo(r3.clone(), p3.clone(), window, cx)))
            });
            ruled(div().flex().flex_wrap().items_center().gap_x(px(16.)).pl(px(16.)).pr(px(9.)).py(px(9.))
                .child(div().flex_1().min_w(px(140.)).truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
                .child(div().text_size(px(12.5)).text_color(color).whitespace_normal().child(summary))
                .child(div().flex_shrink_0().flex().items_center().children(retry).child(changed).child(calls).children(undo))).into_any_element()
        }).collect()
    }

    /// As rodadas já lidas; sem elas, o cartão com o "Carregando" ou com o motivo e o "Tentar de novo", nas noites e no gasto.
    pub(super) fn memory_runs_ready(&self, title: &str, dream: &Entity<DreamPage>, cx: &mut Context<Self>) -> Result<Vec<Run>, Div> {
        let runs = &self.settings_ui.memory_page.runs;
        let body = match &runs.value {
            Some(Ok(runs)) => return Ok(runs.runs.clone()),
            Some(Err(error)) => {
                let api = dream.read(cx).dreamer();
                let retry = press("memory-runs-retry", Look::Plain).disabled(runs.loading).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(api) = api.clone() { this.load_memory_runs(api, cx); }
                    cx.notify();
                }));
                div().p(px(16.)).child(failed(tr("memory_page_runs_failed").replace("{erro}", error), retry))
            }
            None => div().p(px(16.)).text_size(px(13.)).text_color(theme::muted()).child(tr("loading")),
        };
        Err(panel().child(panel_head(title.to_owned(), None, None)).child(ruled(body)))
    }
}

#[cfg(test)]
mod tests {
    use super::{RunDetail, changes, mem, nights, summary, total};
    use super::super::api::Run;
    use chrono::{Duration, Local, NaiveDate, TimeZone};
    use serde_json::json;

    fn run(id: &str, day: NaiveDate, hour: u32, projects: u64) -> Run {
        let at = Local.from_local_datetime(&day.and_hms_opt(hour, 0, 0).unwrap()).earliest().unwrap().timestamp();
        Run { run_id: id.into(), at, projects, cost_usd: 0., notes: None }
    }

    #[test]
    fn each_night_gathers_its_own_runs_and_today_comes_last() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let runs = [run("c", today - Duration::days(4), 11, 1), run("b", today - Duration::days(4), 1, 3), run("old", today - Duration::days(9), 1, 5)];
        let nights = nights(&runs, today);
        assert_eq!((nights.len(), nights[7].day, nights[0].day), (8, today, today - Duration::days(7)));
        assert_eq!((nights[3].runs.len(), nights[3].projects()), (2, 4));
        assert!(nights.iter().enumerate().all(|(n, night)| n == 3 || night.runs.is_empty()));
    }

    #[test]
    fn a_memory_copied_to_two_machines_counts_once_and_an_unwritten_one_does_not() {
        let place = |written: bool| json!({"machine": "a", "root": "r", "written": written, "error": if written { None } else { Some("dream_locked") },
            "before": {"kept": "1", "fixed": "1", "gone": "1"}, "after": {"kept": "1", "fixed": "2", "fresh": "1"}});
        let detail: RunDetail = serde_json::from_value(json!({"projects": [
            {"project": "memory:locked", "places": [place(false)]}, {"project": "memory:done", "places": [place(true), place(true)]}]})).unwrap();
        let changes = changes(detail);
        assert_eq!(changes.iter().map(|c| c.project.as_str()).collect::<Vec<_>>(), ["memory:done", "memory:locked"]);
        assert_eq!((changes[0].notes.new, changes[0].notes.changed, changes[0].notes.removed), (1, 1, 1));
        assert_eq!((total(changes[1].notes), changes[1].error.as_deref()), (0, Some("dream_locked")));
    }

    #[test]
    fn a_failure_shows_beside_the_count_and_only_a_failed_read_offers_another() {
        let place = |written: bool, error: Option<&str>, after: serde_json::Value| json!({"machine": "a", "root": "r", "written": written, "error": error, "before": {}, "after": after});
        let detail: RunDetail = serde_json::from_value(json!({"projects": [
            {"project": "partly", "places": [place(true, Some("dream_note_unreadable"), json!({"a": "1"}))]},
            {"project": "unread", "places": [place(false, Some("dream_io"), json!({}))]},
            {"project": "unwritten", "places": [place(false, Some("dream_io"), json!({"a": "1"}))]},
            {"project": "some", "places": [place(true, Some("dream_io"), json!({"a": "1"}))]},
        ]})).unwrap();
        let changes = changes(detail);
        let of = |project: &str| changes.iter().find(|c| c.project == project).unwrap();
        let (text, failed) = summary(of("partly"));
        assert!(failed && text.contains(&mem::notes_summary(Some(of("partly").notes))) && text.contains(&mem::error_text("dream_note_unreadable")), "{text}");
        assert_eq!(summary(of("unread")).0, mem::error_text("dream_io"));
        assert_eq!([of("partly").again, of("unread").again, of("unwritten").again, of("some").again], [false, true, false, true]);
    }

    #[test]
    fn a_note_the_run_retired_counts_as_archived() {
        let detail: RunDetail = serde_json::from_value(json!({"projects": [{"project": "memory:a", "places": [
            {"machine": "a", "root": "r", "written": true, "error": null, "retired": ["gone", "fresh"],
                "before": {"fixed": "1", "gone": "1"}, "after": {"fixed": "2", "gone": "2", "fresh": "1"}}]}]})).unwrap();
        let notes = changes(detail)[0].notes;
        assert_eq!((notes.new, notes.changed, notes.removed), (1, 1, 1));
    }
}
