//! Modo noite sem tela: as contas do mostrador de 24 h, a junção dos relatórios das máquinas e os rótulos, as mesmas do
//! web e do celular (`packages/core/src/night.ts`).
use std::collections::HashSet;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike};
use hangar_api::night::{NightChoice, NightFinished, NightPr, NightReport, NightView, NightWaiting};
use crate::i18n::{english, tr, tr_shared};

/// O arraste e as setas andam de 5 em 5 minutos.
pub const STEP: u32 = 5;
const MAX: u32 = 12 * 60;
const DAY: u32 = 24 * 60;
const DEFAULT_END: u32 = 6 * 60;

pub(crate) fn base36(mut n: u128) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize] as char);
        n /= 36;
        if n == 0 { break; }
    }
    digits.iter().rev().collect()
}

/// O mesmo id em todas as máquinas da noite; vira nome de arquivo no servidor.
pub fn new_id(now_ms: u64, random: u32) -> String { format!("n-{}-{:0>7}", base36(now_ms.into()), base36(random.into())) }

/// Minuto do dia no ponto tocado do mostrador: meia-noite em cima, sentido do relógio, de 5 em 5.
pub fn dial_minute(dx: f32, dy: f32) -> u32 {
    let turn = (dx.atan2(-dy) / std::f32::consts::TAU + 1.) % 1.;
    ((turn * DAY as f32 / STEP as f32).round() as u32 * STEP) % DAY
}

/// Fração da volta (0 a 1) de um minuto do dia; aceita minuto quebrado, para a animação.
pub fn dial_turn(minute: f32) -> f32 { minute.rem_euclid(DAY as f32) / DAY as f32 }

/// Quanto da volta vai de um minuto ao outro, no sentido do relógio.
pub fn dial_share(from: f32, to: f32) -> f32 { dial_turn(to - from) }

pub fn minute_of(at: &impl Timelike) -> u32 { at.hour() * 60 + at.minute() }

/// O minuto vizinho no mostrador, um passo para a frente ou para trás.
pub fn step_minute(minute: u32, forward: bool) -> u32 { (minute + if forward { STEP } else { DAY - STEP }) % DAY }

/// A próxima vez que o relógio marca `minute`, nunca além de 12 h nem a menos de um passo daqui.
pub fn end_at<Tz: TimeZone>(now: &DateTime<Tz>, minute: u32) -> DateTime<Tz> {
    let span = (minute % DAY + DAY - minute_of(now)) % DAY;
    let wall = now.naive_local();
    let at = if span < STEP || span > MAX {
        // Do lado do começo o arraste para no mínimo; do outro, no máximo.
        let near_start = span < STEP || span > (DAY + MAX) / 2;
        let at = wall + Duration::minutes(i64::from(if near_start { STEP * 2 } else { MAX - STEP }));
        at - Duration::minutes(i64::from(at.minute() % STEP))
    } else { wall + Duration::minutes(i64::from(span)) };
    let at = at - Duration::seconds(i64::from(at.second())) - Duration::nanoseconds(i64::from(at.nanosecond()));
    // Hora que o relógio pula na mudança de horário não existe: vale a soma corrida.
    now.timezone().from_local_datetime(&at).earliest().unwrap_or_else(|| now.clone() + (at - wall))
}

/// 6 da manhã, ou 7 h daqui quando 6 h já está perto demais ou longe demais.
pub fn default_end<Tz: TimeZone>(now: &DateTime<Tz>) -> DateTime<Tz> {
    let start = minute_of(now);
    let span = (DEFAULT_END + DAY - start) % DAY;
    let minute = if (60..=MAX).contains(&span) { DEFAULT_END } else { ((start + STEP / 2) / STEP * STEP + 7 * 60) % DAY };
    end_at(now, minute)
}

pub fn clock(at: &impl Timelike) -> String { format!("{:02}:{:02}", at.hour(), at.minute()) }

pub fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.).ceil().max(0.) as u64;
    let (h, m) = (minutes / 60, minutes % 60);
    match (h, m) {
        (0, m) => tr_shared("night_duration_m", &[("m", &m.to_string())]),
        (h, 0) => tr_shared("night_duration_h", &[("h", &h.to_string())]),
        (h, m) => tr_shared("night_duration_hm", &[("h", &h.to_string()), ("m", &format!("{m:02}"))]),
    }
}

/// Dia e mês por extenso.
fn day(date: NaiveDate) -> String {
    let months = tr("guide_months");
    tr("guide_day").replace("{day}", &date.day().to_string()).replace("{month}", months.split(',').nth(date.month0() as usize).unwrap_or_default())
}

/// "hoje", "amanhã", "ontem" ou a data.
pub fn day_word(date: NaiveDate, today: NaiveDate) -> String {
    match (date - today).num_days() {
        0 => tr_shared("night_today", &[]),
        1 => tr_shared("night_tomorrow", &[]),
        -1 => tr_shared("night_yesterday", &[]),
        _ => day(date),
    }
}

/// De que dia para que dia foi a noite, com as horas; o mês igual aparece uma vez.
pub fn period<Tz: TimeZone>(start: &DateTime<Tz>, end: &DateTime<Tz>) -> String {
    let (from, to) = (start.naive_local(), end.naive_local());
    let (since, until) = (clock(&from), clock(&to));
    if from.date() == to.date() {
        return tr_shared("night_report_period_same_day", &[("day", &day(from.date())), ("start", &since), ("end", &until)]);
    }
    // Em português o mês do primeiro dia só entra quando muda; em inglês "21 to December 22" não se lê.
    let short = !english() && from.month() == to.month();
    let first = if short { from.day().to_string() } else { day(from.date()) };
    tr_shared("night_report_period", &[("from", &first), ("to", &day(to.date())), ("start", &since), ("end", &until)])
}

/// Um item do relatório com a máquina dele: autorizar e trocar vão a ela.
#[derive(Clone, Debug, PartialEq)]
pub struct On<T> { pub server: String, pub item: T }

/// A noite inteira: os relatórios das máquinas com o mesmo id, juntos.
#[derive(Clone, Debug, PartialEq)]
pub struct Joined {
    pub id: String,
    pub started_at: f64,
    pub ended_at: f64,
    pub waiting: Vec<On<NightWaiting>>,
    pub choices: Vec<On<NightChoice>>,
    pub finished: Vec<On<NightFinished>>,
    pub working: Vec<String>,
}

impl Joined {
    pub fn open_count(&self) -> usize { self.waiting.iter().filter(|w| !w.item.resolved).count() }
}

/// Os pedidos de uma sessão. Fechada, não há o que autorizar nela.
#[derive(Debug, PartialEq)]
pub struct Group<'a> { pub closed: bool, pub items: Vec<&'a On<NightWaiting>> }

/// A chave da sessão; quem anotou só com o nome não tem uma.
fn keyed(on: &On<NightWaiting>) -> Option<&str> { Some(on.item.key.as_str()).filter(|key| !key.is_empty() && !key.starts_with("n:")) }

/// Um grupo por sessão, na ordem do primeiro pedido, com as fechadas no fim.
pub fn groups<'a>(waiting: impl IntoIterator<Item = &'a On<NightWaiting>>) -> Vec<Group<'a>> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    for on in waiting {
        let closed = on.item.closed == Some(true);
        // O nome da que fechou pode ter sido usado de novo; a viva relançada troca de chave e segue sendo uma só.
        let same = |group: &Group| group.closed == closed && group.items[0].server == on.server && group.items[0].item.session == on.item.session
            && (!closed || keyed(on).is_none() || group.items.iter().filter_map(|other| keyed(other)).all(|key| key == on.item.key));
        match groups.iter().position(same) {
            Some(at) => groups[at].items.push(on),
            None => groups.push(Group { closed, items: vec![on] }),
        }
    }
    groups.sort_by_key(|group| group.closed);
    groups
}

/// Da noite mais nova à mais antiga.
pub fn join<'a>(by_server: impl IntoIterator<Item = (&'a str, &'a [NightReport])>) -> Vec<Joined> {
    fn on<T: Clone>(items: &[T], server: &str) -> Vec<On<T>> {
        items.iter().map(|item| On { server: server.to_owned(), item: item.clone() }).collect()
    }
    let mut nights: Vec<Joined> = Vec::new();
    for (server, reports) in by_server {
        for report in reports {
            let at = nights.iter().position(|n| n.id == report.id).unwrap_or_else(|| {
                nights.push(Joined { id: report.id.clone(), started_at: report.started_at, ended_at: report.ended_at,
                    waiting: Vec::new(), choices: Vec::new(), finished: Vec::new(), working: Vec::new() });
                nights.len() - 1
            });
            let night = &mut nights[at];
            night.started_at = night.started_at.min(report.started_at);
            night.ended_at = night.ended_at.max(report.ended_at);
            night.waiting.extend(on(&report.waiting, server));
            night.choices.extend(on(&report.choices, server));
            night.finished.extend(on(&report.finished, server));
            night.working.extend(report.working.iter().cloned());
        }
    }
    for night in &mut nights {
        night.waiting.sort_by(|a, b| a.item.at.total_cmp(&b.item.at));
        night.choices.sort_by(|a, b| a.item.at.total_cmp(&b.item.at));
    }
    nights.sort_by(|a, b| b.started_at.total_cmp(&a.started_at));
    nights
}

/// O relatório que pede para abrir: com o modo desligado e nada fechando em máquina nenhuma, o mais novo que ninguém viu.
/// `shown` são os que já abriram neste app.
pub fn to_open<'a>(views: impl IntoIterator<Item = &'a NightView>, shown: &HashSet<String>) -> Option<String> {
    let mut found: Option<&String> = None;
    for view in views {
        if view.on || view.closing { return None; }
        // O id começa pela hora em que a noite ligou, com a mesma largura: o maior é o mais novo.
        found = found.max(view.unseen.as_ref().filter(|id| !shown.contains(*id)));
    }
    found.cloned()
}

/// Começo e tamanho, em voltas, de cada pedaço do anel do relatório; quem tem zero fica fora. Um só dá a volta inteira.
pub fn ring_shares(counts: [usize; 3]) -> Vec<(usize, f32, f32)> {
    /// Vão entre dois pedaços: a ponta redonda do traço come parte dele.
    const GAP: f32 = 20. / 360.;
    /// Um pedaço de poucos itens numa noite cheia não some.
    const LEAST: f32 = 6. / 360.;
    let total: usize = counts.iter().sum();
    let parts = counts.iter().filter(|n| **n > 0).count();
    if parts <= 1 { return counts.iter().position(|n| *n > 0).map(|at| (at, 0., 1.)).into_iter().collect(); }
    let room = 1. - parts as f32 * (GAP + LEAST);
    let mut from = GAP / 2.;
    counts.iter().enumerate().filter(|(_, n)| **n > 0).map(|(at, n)| {
        let share = LEAST + room * *n as f32 / total as f32;
        let part = (at, from, share);
        from += share + GAP;
        part
    }).collect()
}

pub fn kind_label(waiting: &NightWaiting) -> String {
    let key = match (waiting.kind.as_str(), &waiting.pr, waiting.target.as_deref()) {
        ("merge", Some(pr), _) => return tr_shared("night_kind_merge_pr", &[("number", &pr.number.to_string())]),
        ("merge", None, Some(branch)) => return tr_shared("night_kind_push", &[("branch", branch)]),
        ("delete", _, Some(name)) => return tr_shared("night_kind_delete_one", &[("name", name)]),
        ("window", ..) if waiting.detail == "browser_open" => "night_kind_browser",
        ("vault", ..) if waiting.detail == "connect_assistant" => "night_kind_assistant",
        (kind, ..) => kind_key(kind),
    };
    tr_shared(key, &[])
}

fn kind_key(kind: &str) -> &'static str {
    match kind {
        "merge" => "night_kind_merge",
        "eas" => "night_kind_eas",
        "delete" => "night_kind_delete",
        "force_push" => "night_kind_force_push",
        "restart" => "night_kind_restart",
        "window" => "night_kind_window",
        "message" => "night_kind_message",
        "vault" => "night_kind_vault",
        "mode" => "night_kind_mode",
        "permission" => "night_kind_permission",
        "secret" => "night_kind_secret",
        // Tipo que este app não conhece: o detalhe que o servidor mandou diz o resto.
        _ => "night_kind_question",
    }
}

pub fn pr_label(pr: &NightPr) -> String {
    let key = match (pr.state.as_str(), pr.pipeline.as_deref()) {
        ("merged", _) => "night_pr_merged",
        ("closed", _) => "night_pr_closed",
        (_, Some("failed")) => "night_pr_failed",
        (_, Some("running" | "pending")) => "night_pr_running",
        _ => "night_pr_ready",
    };
    tr_shared(key, &[("number", &pr.number.to_string())])
}

/// O que a pergunta seguiu: a troca vence a escolha da noite.
pub fn followed(choice: &NightChoice) -> Option<&str> { choice.changed_to.as_deref().or(choice.answer.as_deref()) }

/// As opções do Trocar: todas menos a que já vale.
pub fn other_options(choice: &NightChoice) -> Vec<String> {
    choice.options.iter().filter(|option| Some(option.as_str()) != followed(choice)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(day: u32, hour: u32, minute: u32) -> DateTime<FixedOffset> {
        FixedOffset::west_opt(3 * 3600).unwrap().with_ymd_and_hms(2026, 3, day, hour, minute, 20).unwrap()
    }

    fn minutes_until(now: &DateTime<FixedOffset>, end: &DateTime<FixedOffset>) -> f64 { (*end - *now).num_seconds() as f64 / 60. }

    #[test]
    fn the_dial_has_midnight_on_top_and_walks_in_steps() {
        assert_eq!([dial_minute(0., -10.), dial_minute(10., 0.), dial_minute(0., 10.), dial_minute(-10., 0.)], [0, 360, 720, 1080]);
        for (dx, dy) in [(3., -7.), (-2., 9.), (8.1, 1.3), (-0.01, -5.)] {
            let minute = dial_minute(dx, dy);
            assert!(minute < DAY && minute % STEP == 0);
        }
        assert_eq!((dial_turn(360.), dial_share(1420., 360.) > 0.25), (0.25, true));
        assert_eq!((step_minute(0, false), step_minute(1435, true)), (1435, 0));
    }

    #[test]
    fn the_end_is_the_next_time_the_clock_shows_it() {
        let night = end_at(&at(21, 23, 40), 360);
        assert_eq!((night.day(), clock(&night), night.second()), (22, "06:00".to_owned(), 0));
        let dawn = end_at(&at(22, 1, 0), 360);
        assert_eq!((dawn.day(), clock(&dawn)), (22, "06:00".to_owned()));
    }

    #[test]
    fn the_end_never_leaves_the_twelve_hours() {
        for minute in (0..DAY).step_by(STEP as usize) {
            let now = at(21, 23, 40);
            let left = minutes_until(&now, &end_at(&now, minute));
            assert!(left > 1. && left <= f64::from(MAX), "{minute}: {left}");
        }
        let now = at(21, 23, 40);
        assert!(minutes_until(&now, &end_at(&now, 1410)) < 15., "antes do começo prende no mínimo");
        assert!(minutes_until(&now, &end_at(&now, 750)) > 700., "depois das 12 h prende no máximo");
    }

    #[test]
    fn the_default_is_six_in_the_morning_or_seven_hours() {
        assert_eq!(clock(&default_end(&at(21, 23, 40))), "06:00");
        assert_eq!(clock(&default_end(&at(21, 10, 0))), "17:00");
        assert_eq!(clock(&default_end(&at(21, 5, 30))), "12:30");
    }

    #[test]
    fn times_are_written_for_people() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!([duration(380. * 60.), duration(3. * 3600.), duration(50. * 60.), duration(-5.)].map(|t| t.chars().filter(char::is_ascii_digit).collect::<String>()),
            ["620", "3", "50", "0"].map(str::to_owned));
        let today = at(21, 0, 0).date_naive();
        assert_eq!(day_word(at(22, 0, 0).date_naive(), today), tr_shared("night_tomorrow", &[]));
        assert_eq!(day_word(at(20, 0, 0).date_naive(), today), tr_shared("night_yesterday", &[]));
        let text = period(&at(21, 23, 40), &at(22, 6, 0));
        assert!(["21", "22", "23:40", "06:00"].iter().all(|part| text.contains(part)) && !text.contains('{'), "{text}");
    }

    #[test]
    fn the_id_fits_the_name_of_a_file() {
        for id in [new_id(1_774_000_000_000, 0), new_id(1_774_000_000_000, u32::MAX)] {
            assert!((8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "{id}");
        }
        assert!(new_id(1_774_000_000_001, 0) > new_id(1_774_000_000_000, u32::MAX), "o mais novo é o maior");
    }

    fn waiting(id: &str, kind: &str, at: f64, resolved: bool) -> NightWaiting {
        NightWaiting { id: id.into(), kind: kind.into(), at, resolved, ..Default::default() }
    }

    #[test]
    fn reports_with_the_same_id_are_one_night() {
        let here = [NightReport { id: "n-2".into(), started_at: 200., ended_at: 300., waiting: vec![waiting("b", "eas", 250., false)], ..Default::default() },
            NightReport { id: "n-1".into(), started_at: 10., ended_at: 90., ..Default::default() }];
        let there = [NightReport { id: "n-2".into(), started_at: 198., ended_at: 310., waiting: vec![waiting("a", "merge", 210., true)],
            working: vec!["site".into()], ..Default::default() }];
        let nights = join([("here", &here[..]), ("there", &there[..])]);
        assert_eq!(nights.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["n-2", "n-1"]);
        let night = &nights[0];
        assert_eq!((night.started_at, night.ended_at, night.open_count()), (198., 310., 1));
        assert_eq!(night.waiting.iter().map(|w| (w.server.as_str(), w.item.id.as_str())).collect::<Vec<_>>(), [("there", "a"), ("here", "b")]);
        assert_eq!(night.working, ["site"]);
    }

    #[test]
    fn each_session_shows_once_with_all_it_asked_and_the_closed_go_last() {
        let on = |server: &str, closed, id: &str| On { server: server.into(), item: NightWaiting { session: "voz".into(), closed, ..waiting(id, "delete", 1., false) } };
        let all = [on("a", Some(true), "1"), on("a", None, "2"), on("b", Some(false), "3"), on("a", None, "4")];
        let found: Vec<(bool, Vec<&str>)> = groups(&all).iter()
            .map(|group| (group.closed, group.items.iter().map(|on| on.item.id.as_str()).collect())).collect();
        assert_eq!(found, [(false, vec!["2", "4"]), (false, vec!["3"]), (true, vec!["1"])]);
    }

    #[test]
    fn two_closed_sessions_with_one_name_stay_apart() {
        let on = |key: &str, closed, id: &str| On { server: "a".into(), item: NightWaiting { session: "voz".into(), key: key.into(), closed: Some(closed), ..waiting(id, "delete", 1., false) } };
        let all = [on("k1", true, "1"), on("k2", true, "2"), on("k1", true, "3"), on("k3", false, "4"), on("k4", false, "5")];
        let found: Vec<Vec<&str>> = groups(&all).iter().map(|group| group.items.iter().map(|on| on.item.id.as_str()).collect()).collect();
        assert_eq!(found, [vec!["4", "5"], vec!["1", "3"], vec!["2"]]);
    }

    #[test]
    fn a_request_names_its_only_target() {
        let named = |kind: &str, target: &str| kind_label(&NightWaiting { target: Some(target.into()), ..waiting("a", kind, 0., false) });
        assert!(named("delete", "AGENTS.md").contains("AGENTS.md") && named("merge", "main").contains("main"));
    }

    #[test]
    fn the_report_opens_once_and_only_when_every_machine_is_done() {
        let view = |on, closing, unseen: Option<&str>| NightView { on, closing, unseen: unseen.map(str::to_owned), ..Default::default() };
        let none = HashSet::new();
        assert_eq!(to_open(&[view(false, false, Some("n-1")), view(false, false, Some("n-2"))], &none).as_deref(), Some("n-2"));
        assert_eq!(to_open(&[view(false, false, Some("n-1")), view(true, false, None)], &none), None);
        assert_eq!(to_open(&[view(false, false, Some("n-1")), view(false, true, None)], &none), None);
        assert_eq!(to_open(&[view(false, false, Some("n-1"))], &HashSet::from(["n-1".to_owned()])), None);
        assert_eq!(to_open(&[view(false, false, None)], &none), None);
    }

    #[test]
    fn the_ring_shares_the_turn_and_skips_what_is_empty() {
        assert!(ring_shares([0, 0, 0]).is_empty());
        assert_eq!(ring_shares([0, 4, 0]), [(1, 0., 1.)]);
        let parts = ring_shares([1, 0, 90]);
        assert_eq!(parts.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 2]);
        assert!(parts[0].2 > 0.01 && parts[1].2 > parts[0].2);
        for counts in [[2, 2, 3], [1, 90, 1], [5, 1, 0]] {
            let parts = ring_shares(counts);
            for pair in parts.windows(2) { assert!(pair[1].1 > pair[0].1 + pair[0].2, "os pedaços não se tocam"); }
            let last = parts.last().unwrap();
            assert!(last.1 + last.2 < 1.);
        }
    }

    #[test]
    fn the_change_offers_what_is_not_already_followed() {
        let choice = NightChoice { options: ["Uma", "Duas", "Três"].map(str::to_owned).to_vec(), answer: Some("Uma".into()), ..Default::default() };
        assert_eq!(other_options(&choice), ["Duas", "Três"]);
        let changed = NightChoice { changed_to: Some("Duas".into()), ..choice };
        assert_eq!((followed(&changed), other_options(&changed)), (Some("Duas"), vec!["Uma".to_owned(), "Três".to_owned()]));
    }

    #[test]
    fn every_kind_and_pull_request_has_a_text() {
        for english in [false, true] {
            crate::i18n::english_in_this_thread(english);
            for kind in ["merge", "eas", "delete", "force_push", "restart", "window", "message", "vault", "mode", "question", "permission", "secret", "novo"] {
                assert!(!kind_label(&waiting("a", kind, 0., false)).contains("night_"), "{kind}");
            }
            let pr = |state: &str, pipeline: Option<&str>| pr_label(&NightPr { number: 7, state: state.into(), pipeline: pipeline.map(str::to_owned), url: String::new() });
            let all = [pr("merged", None), pr("closed", None), pr("open", Some("failed")), pr("open", Some("running")), pr("open", Some("success"))];
            assert!(all.iter().all(|text| text.contains('7') && !text.contains("night_")));
            assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len(), "cada estado tem o texto dele");
            assert_eq!(pr("open", Some("pending")), all[3]);
        }
    }
}
