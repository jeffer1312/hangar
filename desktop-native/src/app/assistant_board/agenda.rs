//! A peça Agenda: os compromissos de hoje, lidos pela máquina dona sem IA.
use super::super::*;
use super::look::read_body;
use super::model::{AGENDA, column};
use super::{Note, Weight, board_item, page_button};
use chrono::{DateTime, FixedOffset, NaiveTime, TimeZone, Utc};
use hangar_api::assistant::AgendaState;
use hangar_assistant_look::Look;
use serde::Deserializer;
use serde::de::Error as _;

const EVERY: Duration = Duration::from_secs(5 * 60);
/// A dona ainda pergunta ao serviço da agenda.
const AGENDA_TIMEOUT: u64 = 30;

/// A resposta de `GET /api/assistant/agenda`, com as horas já lidas.
#[derive(Debug, Deserialize)]
struct Day { state: AgendaState, day: String, time_zone: String, events: Vec<Event> }

#[derive(Debug, Deserialize)]
struct Event {
    #[serde(default)]
    title: Option<String>,
    #[serde(default, deserialize_with = "moment")]
    start: Option<DateTime<FixedOffset>>,
    #[serde(default, deserialize_with = "moment")]
    end: Option<DateTime<FixedOffset>>,
}

#[derive(Debug, PartialEq)]
enum When { AllDay, At(String), Until(String) }

fn moment<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<DateTime<FixedOffset>>, D::Error> {
    Option::<String>::deserialize(deserializer)?.map(|text| DateTime::parse_from_rfc3339(&text).map_err(D::Error::custom)).transpose()
}

impl Day {
    /// Ainda é hoje na máquina dona. Fuso que este aparelho não conhece: fica valendo o que foi lido.
    fn is_today(&self, now: DateTime<Utc>) -> bool {
        self.time_zone.parse::<chrono_tz::Tz>().ok().is_none_or(|zone| now.with_timezone(&zone).date_naive().to_string() == self.day)
    }

    /// Os que ainda não terminaram.
    fn left(&self, now: DateTime<Utc>) -> Vec<&Event> { self.events.iter().filter(|event| event.end.is_none_or(|end| end > now)).collect() }

    /// O que dizer sem nenhum deles.
    fn nothing(&self) -> &'static str { if self.events.is_empty() { "assistant_board_agenda_empty" } else { "assistant_board_agenda_done" } }
}

impl Event {
    /// No fuso de `now`. A hora de começar de outro dia passaria por uma de hoje.
    fn when<Z: TimeZone>(&self, now: &DateTime<Z>) -> When where Z::Offset: std::fmt::Display {
        let (zone, today) = (now.timezone(), now.date_naive());
        let local = |at: DateTime<FixedOffset>| at.with_timezone(&zone);
        let hour = |at: DateTime<Z>| at.format("%H:%M").to_string();
        match (self.start.map(local), self.end.map(local)) {
            (Some(start), Some(end)) if start.naive_local() <= today.and_time(NaiveTime::MIN) && end.date_naive() > today => When::AllDay,
            (Some(start), _) if start.date_naive() >= today => When::At(hour(start)),
            (Some(_), Some(end)) if end.date_naive() == today => When::Until(hour(end)),
            _ => When::AllDay,
        }
    }

    fn name(&self) -> String { self.title.clone().unwrap_or_else(|| tr_shared("assistant_board_agenda_untitled", &[])) }
}

/// A falha no diário. O `detail` fica só na tela: pode trazer o nome dos compromissos e o e-mail da conta.
pub(super) fn trace(error: &Failure) -> String { format!("status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")) }

/// A agenda lida da dona e quando perguntar de novo.
#[derive(Default)]
pub(super) struct Agenda {
    read: Remote<Day>,
    asked: Option<DateTime<FixedOffset>>,
    /// A pessoa foi conectar ou ligar a agenda: a próxima leitura não aceita a resposta guardada pela dona.
    fresh: bool,
    /// Largar a tarefa cancela a espera.
    _wait: Option<Task<()>>,
}

impl Agenda {
    /// O próximo desenho da peça lê de novo.
    pub(super) fn ask_again(&mut self) { self.asked = None; }

    pub(super) fn reset(&mut self) {
        self.read.reset();
        (self.asked, self.fresh, self._wait) = (None, false, None);
    }

    fn due(&self, now: DateTime<FixedOffset>) -> bool {
        // O dia virou na máquina dona: o que se leu saiu da tela.
        let turned = |at: DateTime<FixedOffset>| self.read.ok().is_some_and(|day| day.is_today(at.to_utc()) && !day.is_today(now.to_utc()));
        // Pelo relógio, que anda com o computador dormindo.
        !self.read.loading && self.asked.is_none_or(|at| turned(at) || !(now - at).to_std().is_ok_and(|past| past < EVERY))
    }

    /// A lida hoje: a de ontem não passa por ela.
    fn shown(&self, now: DateTime<Utc>) -> Option<&Day> { self.read.ok().filter(|day| day.is_today(now)) }

    /// Guarda a resposta e diz se a falha ficou fora da tela: a releitura que ninguém pediu deixa a agenda de hoje.
    fn take(&mut self, seq: u64, asked: bool, now: DateTime<Utc>, day: Result<Day, String>) -> bool {
        if !asked && self.shown(now).is_some() { return self.read.refresh(seq, day).is_err(); }
        self.read.finish(seq, day);
        false
    }
}

impl Hangar {
    /// Chamado a cada desenho do quadro: lê ao abrir, ao voltar e depois de `EVERY`, só com a peça à vista.
    pub(super) fn keep_agenda(&mut self, look: &Look, cx: &mut Context<Self>) {
        if !self.assistant_board_shown() || !column(&look.pieces, self.board_known(), None).any(|piece| piece.id == AGENDA) { return; }
        let agenda = &self.assistant.board.agenda;
        let (due, asked) = (agenda.due(Local::now().fixed_offset()), agenda.fresh);
        if due { self.load_agenda(asked, cx); }
    }

    /// `asked`: a pessoa pediu. A dona lê de novo em vez de usar o que guardou, e a falha aparece.
    pub(super) fn load_agenda(&mut self, asked: bool, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EVERY).await;
            let _ = this.update(cx, |this, cx| {
                this.assistant.board.agenda.ask_again();
                this.redraw(panes::Area::Assistant, cx);
            });
        });
        let agenda = &mut self.assistant.board.agenda;
        let seq = agenda.read.start();
        (agenda.asked, agenda.fresh, agenda._wait) = (Some(Local::now().fixed_offset()), false, Some(wait));
        let query: &'static [(&'static str, &'static str)] = if asked { &[("fresh", "1")] } else { &[] };
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "agenda"], query, AGENDA_TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            let day = result.and_then(|value| read_body::<Day>("agenda", value));
            let failure = day.as_ref().err().map(trace).unwrap_or_default();
            if this.assistant.board.agenda.take(seq, asked, Utc::now(), day.map_err(|error| Self::assistant_failure(&error))) {
                crate::log_line(&format!("assistant: agenda not refreshed: {failure}"));
            }
        });
    }

    /// As linhas da peça e o que dizer no lugar delas.
    pub(super) fn agenda_rows(&self) -> (Vec<AnyElement>, Option<Note>) {
        let (agenda, now) = (&self.assistant.board.agenda, Local::now());
        let Some(day) = agenda.shown(now.to_utc()) else { return (Vec::new(), Some(agenda.read.failed().map_or(Note::Loading, Note::Failed))) };
        match day.state {
            AgendaState::Missing => return (Vec::new(), Some(Note::NoAgenda { excluded: false })),
            AgendaState::Excluded => return (Vec::new(), Some(Note::NoAgenda { excluded: true })),
            AgendaState::Ready => {}
        }
        let rows: Vec<AnyElement> = day.left(now.to_utc()).into_iter().map(|event| {
            let when = match event.when(&now) {
                When::AllDay => tr_shared("assistant_board_agenda_all_day", &[]),
                When::At(hour) => hour,
                When::Until(hour) => tr_shared("assistant_board_agenda_until", &[("time", &hour)]),
            };
            board_item(when, None, Some(div().child(event.name()).into_any_element()), Vec::new()).into_any_element()
        }).collect();
        let note = rows.is_empty().then(|| Note::Empty(day.nothing()));
        (rows, note)
    }

    /// Sem agenda para ler: conectar na máquina do Assistente ou, com ela fora do que ele usa, as configurações dele.
    pub(super) fn render_no_agenda(&self, excluded: bool, cx: &mut Context<Self>) -> AnyElement {
        let (text, label) = if excluded { ("assistant_board_agenda_excluded", "assistant_board_agenda_settings") } else { ("assistant_board_agenda_missing", "assistant_board_agenda_connect") };
        div().flex().flex_col().items_start().gap(px(10.))
            .child(div().text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(tr_shared(text, &[])))
            .child(page_button(Button::new("assistant-agenda-open").small().label(tr_shared(label, &[])), Weight::Full, cx).on_click(cx.listener(move |this, _, window, cx| {
                let agenda = &mut this.assistant.board.agenda;
                agenda.fresh = true;
                agenda.ask_again();
                if excluded { this.open_settings(super::super::super::settings::Page::Assistant, window, cx); } else { this.open_assistant_integrations(window, cx); }
            }))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Agenda, AgendaState, DateTime, Day, Failure, FixedOffset, Utc, When, trace};
    use serde_json::{Value, json};

    fn read(state: &str, events: Value) -> serde_json::Result<Day> {
        serde_json::from_value(json!({ "state": state, "day": "2027-01-04", "time_zone": "America/Sao_Paulo", "events": events }))
    }

    fn day(state: &str, events: Value) -> Day { read(state, events).expect("agenda válida") }

    fn at(text: &str) -> DateTime<FixedOffset> { DateTime::parse_from_rfc3339(text).expect("hora válida") }

    fn utc(text: &str) -> DateTime<Utc> { at(text).to_utc() }

    fn busy() -> Day {
        day("ready", json!([
            { "id": "a", "title": "Feriado", "start": null, "end": null, "all_day": true },
            { "id": "b", "title": "Reunião do site", "start": "2027-01-04T10:00:00-03:00", "end": "2027-01-04T11:00:00-03:00", "all_day": false },
            { "id": "c", "title": null, "start": "2027-01-04T14:30:00-03:00", "end": "2027-01-04T15:00:00-03:00", "all_day": false }]))
    }

    #[test]
    fn an_event_leaves_when_it_ends_and_the_whole_day_stays() {
        let day = busy();
        let left = |now: &str| day.left(utc(now)).into_iter().map(|event| event.title.clone()).collect::<Vec<_>>();
        assert_eq!(left("2027-01-04T10:59:59-03:00"), [Some("Feriado".to_owned()), Some("Reunião do site".to_owned()), None]);
        assert_eq!(left("2027-01-04T11:00:00-03:00"), [Some("Feriado".to_owned()), None]);
        assert_eq!(left("2027-01-04T20:00:00-03:00"), [Some("Feriado".to_owned())]);
    }

    #[test]
    fn a_day_that_ended_is_not_a_day_without_events() {
        assert_eq!(busy().nothing(), "assistant_board_agenda_done");
        assert_eq!(day("ready", json!([])).nothing(), "assistant_board_agenda_empty");
    }

    #[test]
    fn the_hour_is_the_one_of_this_device() {
        let day = busy();
        let hours = |now: &str| day.events.iter().map(|event| event.when(&at(now))).collect::<Vec<_>>();
        assert_eq!(hours("2027-01-04T09:00:00-03:00"), [When::AllDay, When::At("10:00".to_owned()), When::At("14:30".to_owned())]);
        assert_eq!(hours("2027-01-04T13:00:00+01:00"), [When::AllDay, When::At("14:00".to_owned()), When::At("18:30".to_owned())]);
    }

    #[test]
    fn an_event_from_another_day_does_not_show_the_hour_it_started() {
        let day = day("ready", json!([
            { "id": "a", "title": "Plantão", "start": "2027-01-03T22:00:00-03:00", "end": "2027-01-04T02:00:00-03:00" },
            { "id": "b", "title": "Congresso", "start": "2027-01-02T09:00:00-03:00", "end": "2027-01-06T18:00:00-03:00" },
            { "id": "c", "title": "Mudança", "start": "2027-01-03T09:00:00-03:00", "end": "2027-01-05T00:00:00-03:00" },
            { "id": "d", "title": "Viagem", "start": "2027-01-04T22:00:00-03:00", "end": "2027-01-05T06:00:00-03:00" }]));
        let when = |now: &str| day.events.iter().map(|event| event.when(&at(now))).collect::<Vec<_>>();
        assert_eq!(when("2027-01-04T01:00:00-03:00"), [When::Until("02:00".to_owned()), When::AllDay, When::AllDay, When::At("22:00".to_owned())]);
        assert_eq!(when("2027-01-06T08:00:00-03:00")[1], When::Until("18:00".to_owned()), "o último dia");
    }

    #[test]
    fn an_event_from_midnight_to_midnight_is_the_whole_day() {
        let day = day("ready", json!([
            { "id": "a", "title": "Folga", "start": "2027-01-04T00:00:00-03:00", "end": "2027-01-05T00:00:00-03:00" },
            { "id": "b", "title": "Viagem", "start": "2027-01-04T00:00:00-03:00", "end": "2027-01-06T10:00:00-03:00" },
            { "id": "c", "title": "Virada", "start": "2027-01-04T00:00:00-03:00", "end": "2027-01-04T23:59:00-03:00" },
            { "id": "d", "title": "Obra", "start": "2027-01-04T00:01:00-03:00", "end": "2027-01-05T00:00:00-03:00" }]));
        let when = |now: &str| day.events.iter().map(|event| event.when(&at(now))).collect::<Vec<_>>();
        assert_eq!(when("2027-01-04T08:00:00-03:00"), [When::AllDay, When::AllDay, When::At("00:00".to_owned()), When::At("00:01".to_owned())]);
        assert_eq!(when("2027-01-04T12:00:00+01:00")[0], When::At("04:00".to_owned()), "o dia é o deste aparelho");
    }

    #[test]
    fn the_log_does_not_carry_what_the_agenda_said() {
        let refused = Failure { status: Some(503), code: Some("assistant_agenda_unreadable".into()), ..Failure::local("Consulta com a Ana, ana@exemplo.com") };
        assert_eq!(trace(&refused), "status=Some(503) code=assistant_agenda_unreadable");
        assert_eq!(trace(&Failure::local("network_error")), "status=None code=-");
    }

    #[test]
    fn a_state_or_an_hour_that_is_not_understood_is_a_failure() {
        assert_eq!(day("excluded", json!([])).state, AgendaState::Excluded);
        assert!(read("novo", json!([])).is_err());
        assert!(read("ready", json!([{ "id": "a", "start": "10h" }])).is_err());
    }

    #[test]
    fn it_reads_again_after_five_minutes_or_when_the_day_turns() {
        let mut agenda = Agenda::default();
        assert!(agenda.due(at("2027-01-04T10:00:00-03:00")), "ao abrir");
        agenda.asked = Some(at("2027-01-04T10:00:00-03:00"));
        assert!(!agenda.due(at("2027-01-04T10:04:59-03:00")));
        assert!(agenda.due(at("2027-01-04T10:05:00-03:00")));
        assert!(agenda.due(at("2027-01-04T09:00:00-03:00")), "o relógio voltou");
        agenda.read.set(Ok(busy()));
        agenda.asked = Some(at("2027-01-04T23:59:00-03:00"));
        assert!(!agenda.due(at("2027-01-04T23:59:59-03:00")));
        assert!(agenda.due(at("2027-01-05T00:00:00-03:00")));
        agenda.asked = Some(at("2027-01-05T00:00:00-03:00"));
        assert!(!agenda.due(at("2027-01-05T00:00:01-03:00")), "a dona ainda respondeu o dia anterior: sem pedir a cada desenho");
        agenda.asked = Some(at("2027-01-04T23:59:00-03:00"));
        agenda.read.start();
        assert!(!agenda.due(at("2027-01-05T00:00:00-03:00")), "já há uma a caminho");
    }

    #[test]
    fn a_failed_reading_hides_neither_the_day_nor_what_was_asked() {
        let failed = || Err("sem resposta".to_owned());
        let noon = utc("2027-01-04T12:00:00-03:00");
        let mut agenda = Agenda::default();
        let seq = agenda.read.start();
        assert!(!agenda.take(seq, false, noon, failed()));
        assert_eq!(agenda.read.failed().as_deref(), Some("sem resposta"), "a primeira, sem nada na tela");
        let seq = agenda.read.start();
        assert!(!agenda.take(seq, false, noon, Ok(busy())));
        let seq = agenda.read.start();
        assert!(agenda.take(seq, false, noon, failed()), "a automática vai ao diário");
        assert!(agenda.read.ok().is_some());
        let seq = agenda.read.start();
        assert!(!agenda.take(seq, true, noon, failed()));
        assert!(agenda.read.failed().is_some(), "a pessoa pediu");
    }

    #[test]
    fn the_agenda_of_yesterday_does_not_stay_for_today() {
        let mut agenda = Agenda::default();
        let seq = agenda.read.start();
        agenda.take(seq, false, utc("2027-01-04T12:00:00-03:00"), Ok(busy()));
        let seq = agenda.read.start();
        assert!(agenda.take(seq, false, utc("2027-01-04T23:59:59-03:00"), Err("sem resposta".to_owned())));
        assert!(agenda.shown(utc("2027-01-04T23:59:59-03:00")).is_some(), "ainda é hoje na máquina dela");
        assert!(agenda.shown(utc("2027-01-05T00:00:00-03:00")).is_none(), "sai antes de a nova chegar");
        let seq = agenda.read.start();
        assert!(!agenda.take(seq, false, utc("2027-01-05T00:00:00-03:00"), Err("sem resposta".to_owned())));
        assert!(agenda.read.failed().is_some());
    }

    #[test]
    fn a_time_zone_this_device_does_not_know_keeps_what_was_read() {
        assert!(Day { time_zone: "Lua/Base".to_owned(), ..busy() }.is_today(utc("2027-01-05T12:00:00-03:00")));
    }
}
