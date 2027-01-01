//! A peça Agenda do Assistente: os compromissos de hoje, lidos da Google Agenda ligada a esta máquina, sem rodada de IA e sem
//! cartão. A conta do dia é pura; a rede fica em `integration_page`.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{Agenda, AgendaEvent, AgendaState, IntegrationLogo};
use hangar_assistant::Error;
use hangar_integrations::IntegrationConfig;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::integration_page::{PageError, read_page};
use super::service::steps::logo_of;
use super::{lock, with_store};
use crate::mcp::integrations as checked;
use crate::routes::AppState;

/// Quanto a leitura boa de uma integração vale.
const KEEP: Duration = Duration::from_secs(5 * 60);
/// Compromissos por página. A que passa do teto da resposta (convidados, descrição longa) recomeça a leitura no tamanho seguinte.
const PAGE_SIZES: [usize; 4] = [10, 5, 2, 1];
const EVENTS_MAX: usize = 100;

/// `GET /api/assistant/agenda`. Sem agenda em uso, 200 com o estado; a leitura que falha é 503 com o motivo, nunca uma lista vazia.
pub(super) async fn today(st: &Arc<AppState>, api: &Router, kept: &Kept, fresh: bool) -> Result<Value, Error> {
    let day = Day::at(Utc::now(), super::round::local_zone());
    let excluded = with_store(st, |store| store.settings()).await?.excluded_integrations;
    let (configs, unread) = st.integrations.registry.load_with_unread()
        .map_err(|error| Error::new(503, "assistant_unavailable", checked::map_registry_error(error)))?;
    if let Some(entry) = unread.iter().find(|entry| {
        IntegrationLogo::from_integration_id(&entry.id) == Some(IntegrationLogo::GoogleCalendar) && !excluded.contains(&entry.id)
    }) {
        return Err(unreadable(format!("a configuração da integração {} não se lê", entry.name)));
    }
    // A restrita a projetos só atende a sessão de um deles: aqui é como se não existisse.
    let calendars: Vec<IntegrationConfig> = configs.into_iter()
        .filter(|config| config.enabled && config.projects.is_empty() && logo_of(config) == Some(IntegrationLogo::GoogleCalendar)).collect();
    let none = if calendars.is_empty() { AgendaState::Missing } else { AgendaState::Excluded };
    let used: Vec<IntegrationConfig> = calendars.into_iter().filter(|config| !excluded.contains(&config.id)).collect();
    kept.keep_only(&used);
    let readings = futures_util::future::join_all(used.iter().map(|config| kept.events(config, day, fresh, || read(st, api, config, day)))).await;
    let mut events = Vec::new();
    for (config, reading) in used.iter().zip(readings) {
        events.extend(reading.map_err(|reason| unreadable(if used.len() > 1 { format!("{}: {reason}", config.name) } else { reason }))?);
    }
    Ok(json!(Agenda {
        state: if used.is_empty() { none } else { AgendaState::Ready },
        day: day.date.to_string(),
        time_zone: day.zone.name().to_owned(),
        events: arranged(events),
    }))
}

fn unreadable(reason: String) -> Error {
    Error::new(503, "assistant_agenda_unreadable", reason)
}

/// Os compromissos de hoje desta integração, página a página.
async fn read(st: &AppState, api: &Router, config: &IntegrationConfig, day: Day) -> Result<Vec<Found>, String> {
    let listed = read_pages(&config.id, day, |args| async move { day_page(read_page(st, api, config, "list_events", args).await?) }).await;
    listed.map_err(|error| {
        if hangar_core::warn_limit::allow(Some(&config.id), "assistant_agenda_unreadable") {
            tracing::warn!(code = "assistant_agenda_unreadable", integration = %config.id, failure = error.kind(), "a agenda de hoje não se leu");
        }
        error.reason("a Google Agenda")
    })
}

/// A última leitura de cada integração em uso. Pedidos ao mesmo tempo esperam a mesma leitura.
#[derive(Default)]
pub(super) struct Kept(Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<Reading>>>>>);

struct Reading {
    /// Inteira: trocar a conta, o endereço ou a política pede outra leitura.
    config: IntegrationConfig,
    day: Day,
    at: Instant,
    events: Result<Vec<Found>, String>,
}

impl Kept {
    /// A integração que saiu do uso perde a leitura: se voltar, lê de novo.
    fn keep_only(&self, used: &[IntegrationConfig]) {
        lock(&self.0).retain(|id, _| used.iter().any(|config| config.id == *id));
    }

    /// Serve a leitura que terminou depois deste pedido, boa ou não, ou a boa ainda no prazo; `fresh` ignora o prazo.
    async fn events<F: Future<Output = Result<Vec<Found>, String>>>(
        &self,
        config: &IntegrationConfig,
        day: Day,
        fresh: bool,
        read: impl FnOnce() -> F,
    ) -> Result<Vec<Found>, String> {
        let asked = Instant::now();
        let slot = lock(&self.0).entry(config.id.clone()).or_default().clone();
        let mut reading = slot.lock().await;
        if let Some(last) = reading.as_ref().filter(|last| last.config == *config && last.day == day)
            && (last.at > asked || (!fresh && last.events.is_ok() && last.at.elapsed() < KEEP))
        {
            return last.events.clone();
        }
        let events = read().await;
        *reading = Some(Reading { config: config.clone(), day, at: Instant::now(), events: events.clone() });
        events
    }
}

/// Um dia no fuso da máquina.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Day {
    date: NaiveDate,
    zone: Tz,
}

impl Day {
    fn at(now: DateTime<Utc>, zone: Tz) -> Self {
        Self { date: now.with_timezone(&zone).date_naive(), zone }
    }

    fn next(self) -> NaiveDate {
        self.date.succ_opt().unwrap_or(self.date)
    }

    /// Os argumentos de `list_events`: hora local sem fuso, com ele à parte.
    fn args(self, size: usize, page: Option<&str>) -> Value {
        let mut args = json!({
            "startTime": format!("{}T00:00:00", self.date), "endTime": format!("{}T00:00:00", self.next()),
            "timeZone": self.zone.name(), "orderBy": "startTime", "pageSize": size,
        });
        if let Some(page) = page {
            args["pageToken"] = json!(page);
        }
        args
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Found {
    id: String,
    title: Option<String>,
    when: When,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    /// O fim é o dia seguinte ao último.
    Days(NaiveDate, NaiveDate),
    Hours(DateTime<Tz>, Option<DateTime<Tz>>),
}

impl Found {
    /// `None`: sem id ou sem um começo que se leia.
    fn parse(raw: &Value, zone: Tz) -> Option<Self> {
        let when = if let Some(first) = raw["start"]["date"].as_str() {
            let first: NaiveDate = first.parse().ok()?;
            let end = raw["end"]["date"].as_str().and_then(|end| end.parse::<NaiveDate>().ok()).filter(|end| *end > first);
            When::Days(first, end.or_else(|| first.succ_opt())?)
        } else {
            let at = |side: &str| DateTime::parse_from_rfc3339(raw[side]["dateTime"].as_str()?).ok().map(|at| at.with_timezone(&zone));
            When::Hours(at("start")?, at("end"))
        };
        let title = raw["summary"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(str::to_owned);
        Some(Self { id: raw["id"].as_str()?.to_owned(), title, when })
    }

    fn covers(&self, day: Day) -> bool {
        match self.when {
            When::Days(first, end) => first <= day.date && day.date < end,
            When::Hours(start, end) => {
                // O que termina à meia-noite não entra no dia que começa nela.
                let last = end.map_or(start, |end| end - TimeDelta::nanoseconds(1)).date_naive();
                let first = start.date_naive();
                first == day.date || (first < day.date && day.date <= last)
            }
        }
    }

    /// `None`, antes de qualquer hora, no dia todo.
    fn start(&self) -> Option<DateTime<Tz>> {
        match self.when {
            When::Days(..) => None,
            When::Hours(start, _) => Some(start),
        }
    }

    fn event(self) -> AgendaEvent {
        let start = self.start();
        let end = match self.when {
            When::Days(..) => None,
            When::Hours(_, end) => end,
        };
        AgendaEvent { id: self.id, title: self.title, start: start.map(|at| at.to_rfc3339()), end: end.map(|at| at.to_rfc3339()), all_day: start.is_none() }
    }
}

/// Dia todo primeiro, depois pela hora. O compromisso que está em duas contas ligadas sai uma vez.
fn arranged(mut found: Vec<Found>) -> Vec<AgendaEvent> {
    found.sort_by_key(Found::start);
    let mut seen = HashSet::new();
    found.retain(|event| seen.insert(event.id.clone()));
    found.into_iter().map(Found::event).collect()
}

/// Nem cancelado, nem recusado pela pessoa.
fn stands(raw: &Value) -> bool {
    let declined = |guest: &Value| guest["self"] == true && guest["responseStatus"] == "declined";
    raw["status"] != "cancelled" && !raw["attendees"].as_array().is_some_and(|guests| guests.iter().any(declined))
}

async fn read_pages<F: Future<Output = Result<Value, PageError>>>(integration: &str, day: Day, fetch: impl Fn(Value) -> F) -> Result<Vec<Found>, PageError> {
    for size in PAGE_SIZES {
        match read_sized(integration, day, size, &fetch).await {
            Err(PageError::Cut) => {}
            read => return read,
        }
    }
    Err(PageError::Cut)
}

async fn read_sized<F: Future<Output = Result<Value, PageError>>>(
    integration: &str,
    day: Day,
    size: usize,
    fetch: &impl Fn(Value) -> F,
) -> Result<Vec<Found>, PageError> {
    let (mut found, mut broken, mut next) = (Vec::new(), 0usize, None::<String>);
    for _ in 0..EVENTS_MAX / size {
        let page = fetch(day.args(size, next.as_deref())).await?;
        for raw in page["events"].as_array().into_iter().flatten().filter(|raw| stands(raw)) {
            match Found::parse(raw, day.zone) {
                Some(event) if event.covers(day) => found.push(event),
                Some(_) => {}
                None => broken += 1,
            }
        }
        next = page["nextPageToken"].as_str().filter(|token| !token.is_empty()).map(str::to_owned);
        if next.is_none() {
            break;
        }
    }
    if broken > 0 {
        tracing::warn!(code = "assistant_agenda_event_unreadable", integration, count = broken, "compromissos sem id ou começo que se leia ficaram fora da agenda");
        if found.is_empty() {
            return Err(PageError::Odd("compromissos sem id ou sem começo que se leia".to_owned()));
        }
    }
    if next.is_some() {
        tracing::warn!(code = "assistant_agenda_cut", integration, count = found.len(), "a agenda de hoje passou do teto de páginas; o resto ficou fora");
    }
    Ok(found)
}

/// Sem compromisso o campo não vem: os outros dizem que a resposta é mesmo de uma agenda.
fn day_page(page: Value) -> Result<Value, PageError> {
    let empty = page["events"].is_null() && ["summary", "timeZone", "accessRole"].iter().any(|field| page[*field].is_string());
    if page["events"].is_array() || empty { Ok(page) } else { Err(PageError::odd(&page)) }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::TimeZone;
    use hangar_integrations::{AuthConfig, Transport};

    use super::*;

    const ZONE: Tz = chrono_tz::America::Sao_Paulo;

    fn day() -> Day {
        Day::at(Utc.with_ymd_and_hms(2027, 1, 1, 15, 0, 0).unwrap(), ZONE)
    }

    fn timed(id: &str, start: &str, end: &str) -> Value {
        json!({"id": id, "status": "confirmed", "summary": id, "start": {"dateTime": start, "timeZone": "America/Sao_Paulo"}, "end": {"dateTime": end}})
    }

    fn whole(id: &str, first: &str, end: &str) -> Value {
        json!({"id": id, "status": "confirmed", "summary": id, "start": {"date": first}, "end": {"date": end}})
    }

    fn found(id: &str) -> Vec<Found> {
        vec![Found::parse(&whole(id, "2027-01-01", "2027-01-02"), ZONE).unwrap()]
    }

    fn config(id: &str) -> IntegrationConfig {
        IntegrationConfig {
            id: id.into(), name: id.into(), preset: Some("google-calendar".into()), enabled: true,
            transport: Transport::RemoteHttp { url: "http://127.0.0.1:9/mcp".into(), header_names: Vec::new() }, auth: AuthConfig::None,
            policy: Default::default(), pinned: false, projects: Vec::new(), allowed_tools: Default::default(), account_label: None,
            created_at: 1.0, updated_at: 1.0, share: Default::default(), login_group: None, login_members: Vec::new(),
        }
    }

    async fn ids(events: Vec<Value>) -> Vec<String> {
        let read = read_pages("agenda", day(), |_| { let page = json!({"events": events}); async move { Ok(page) } }).await.unwrap();
        arranged(read).into_iter().map(|event| event.id).collect()
    }

    #[test]
    fn the_day_is_the_one_of_the_machine_and_asks_for_it_whole() {
        let late = Day::at(Utc.with_ymd_and_hms(2027, 1, 2, 1, 0, 0).unwrap(), ZONE);
        assert_eq!(late, day(), "22h em São Paulo ainda é dia 1");
        let args = late.args(5, Some("p2"));
        assert_eq!((&args["startTime"], &args["endTime"]), (&json!("2027-01-01T00:00:00"), &json!("2027-01-02T00:00:00")));
        assert_eq!((&args["timeZone"], &args["pageSize"], &args["pageToken"]), (&json!("America/Sao_Paulo"), &json!(5), &json!("p2")));
        assert!(late.args(5, None).get("pageToken").is_none());
    }

    #[tokio::test]
    async fn only_what_covers_today_stays_with_the_whole_day_first() {
        let listed = ids(vec![
            timed("tarde", "2027-01-01T15:00:00-03:00", "2027-01-01T16:00:00-03:00"),
            timed("de ontem ainda", "2026-12-31T22:00:00-03:00", "2027-01-01T01:00:00-03:00"),
            timed("acabou ontem", "2026-12-31T22:00:00-03:00", "2027-01-01T00:00:00-03:00"),
            timed("outro fuso", "2027-01-01T12:00:00Z", "2027-01-01T13:00:00Z"),
            timed("vários dias", "2026-12-30T09:00:00-03:00", "2027-01-03T18:00:00-03:00"),
            timed("lembrete", "2027-01-01T00:00:00-03:00", "2027-01-01T00:00:00-03:00"),
            timed("amanhã", "2027-01-02T00:00:00-03:00", "2027-01-02T01:00:00-03:00"),
            whole("viagem", "2026-12-30", "2027-01-03"),
            whole("só ontem", "2026-12-31", "2027-01-01"),
        ]).await;
        assert_eq!(listed, ["viagem", "vários dias", "de ontem ainda", "lembrete", "outro fuso", "tarde"]);
    }

    #[tokio::test]
    async fn cancelled_declined_and_repeated_events_stay_out() {
        let guest = |mine: bool, answer: &str| json!({"self": mine, "responseStatus": answer});
        let with = |id: &str, guests: Value| { let mut event = whole(id, "2027-01-01", "2027-01-02"); event["attendees"] = guests; event };
        let listed = ids(vec![
            json!({"id": "cancelado", "status": "cancelled"}),
            with("recusei", json!([guest(true, "declined"), guest(false, "accepted")])),
            with("outro recusou", json!([guest(true, "needsAction"), guest(false, "declined")])),
            whole("duas contas", "2027-01-01", "2027-01-02"),
            whole("duas contas", "2027-01-01", "2027-01-02"),
        ]).await;
        assert_eq!(listed, ["outro recusou", "duas contas"]);
    }

    #[test]
    fn an_event_reaches_the_app_with_hours_or_as_the_whole_day() {
        let mut blank = timed("a", "2027-01-01T13:00:00Z", "2027-01-01T14:00:00Z");
        blank["summary"] = json!("  ");
        let hours = Found::parse(&blank, ZONE).unwrap().event();
        assert_eq!((hours.start.as_deref(), hours.end.as_deref()), (Some("2027-01-01T10:00:00-03:00"), Some("2027-01-01T11:00:00-03:00")));
        assert_eq!((hours.title, hours.all_day), (None, false));
        let whole_day = found("feriado").remove(0).event();
        assert_eq!((whole_day.start, whole_day.end, whole_day.all_day), (None, None, true));
        assert_eq!(whole_day.title.as_deref(), Some("feriado"));
    }

    #[tokio::test]
    async fn every_page_is_read_up_to_the_ceiling() {
        let asked = Mutex::new(Vec::new());
        let read = read_pages("agenda", day(), |args| {
            let n = { let mut asked = asked.lock().unwrap(); asked.push(args["pageToken"].clone()); asked.len() };
            async move { Ok(json!({"events": [whole(&format!("e{n}"), "2027-01-01", "2027-01-02")], "nextPageToken": format!("p{n}")})) }
        }).await.unwrap();
        let asked = asked.into_inner().unwrap();
        assert_eq!((read.len(), asked.len()), (EVENTS_MAX / PAGE_SIZES[0], EVENTS_MAX / PAGE_SIZES[0]));
        assert_eq!((&asked[0], &asked[1]), (&Value::Null, &json!("p1")));

        let second_fails = |args: Value| async move {
            if args.get("pageToken").is_some() { Err(PageError::Refused("caiu".to_owned())) } else { Ok(json!({"events": [], "nextPageToken": "p1"})) }
        };
        assert_eq!(read_pages("agenda", day(), second_fails).await, Err(PageError::Refused("caiu".to_owned())), "meia agenda não sai como inteira");
    }

    /// A página que não cabe recomeça menor, sem repetir nem perder compromisso; só falha com um por página.
    #[tokio::test]
    async fn a_page_over_the_limit_starts_over_with_smaller_ones() {
        let heavy = |fits: usize| move |args: Value| async move {
            let size = args["pageSize"].as_u64().unwrap() as usize;
            let at: usize = args["pageToken"].as_str().map_or(0, |at| at.parse().unwrap());
            // O segundo bloco é que pesa.
            if at >= 2 && size > fits {
                return Err(PageError::Cut);
            }
            let to = (at + size).min(12);
            let events: Vec<Value> = (at..to).map(|n| whole(&format!("e{n:02}"), "2027-01-01", "2027-01-02")).collect();
            Ok(json!({"events": events, "nextPageToken": (to < 12).then(|| to.to_string())}))
        };
        let read = read_pages("agenda", day(), heavy(2)).await.unwrap();
        let ids: Vec<String> = read.into_iter().map(|event| event.id).collect();
        assert_eq!(ids, (0..12).map(|n| format!("e{n:02}")).collect::<Vec<_>>());
        assert_eq!(read_pages("agenda", day(), heavy(0)).await, Err(PageError::Cut));
    }

    #[tokio::test]
    async fn an_event_that_does_not_read_only_fails_when_it_is_all_there_is() {
        let odd = json!({"id": "x", "start": {"dateTime": "amanhã cedo"}});
        assert_eq!(ids(vec![odd.clone(), whole("bom", "2027-01-01", "2027-01-02")]).await, ["bom"]);
        let alone = read_pages("agenda", day(), |_| { let page = json!({"events": [odd]}); async move { Ok(page) } }).await;
        assert!(alone.is_err(), "{alone:?}");
    }

    #[test]
    fn a_page_without_events_is_an_empty_day_and_anything_else_is_a_failure() {
        assert!(day_page(json!({"summary": "eu", "timeZone": "America/Sao_Paulo", "accessRole": "owner"})).unwrap()["events"].is_null());
        assert!(day_page(json!({"events": []})).is_ok());
        for bad in [json!({}), json!(null), json!({"events": 3, "summary": "eu"}), json!({"items": []})] {
            assert!(matches!(day_page(bad.clone()), Err(PageError::Odd(_))), "{bad}");
        }
    }

    /// Conta as leituras; cada uma leva um segundo do relógio parado.
    struct Reads(AtomicUsize);

    impl Reads {
        async fn read(&self, events: Result<Vec<Found>, String>) -> Result<Vec<Found>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            // Os pedidos juntos entram antes de o relógio andar.
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_secs(1)).await;
            events
        }

        fn count(&self) -> usize {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_reading_is_shared_and_kept_until_the_deadline_the_day_or_the_integration_changes() {
        let (kept, reads, mine) = (Kept::default(), Reads(AtomicUsize::new(0)), config("agenda"));
        let get = |config: IntegrationConfig, day: Day, fresh: bool| {
            let (kept, reads) = (&kept, &reads);
            async move { kept.events(&config, day, fresh, || reads.read(Ok(found("a")))).await.unwrap() }
        };
        tokio::join!(get(mine.clone(), day(), false), get(mine.clone(), day(), true), get(mine.clone(), day(), true));
        assert_eq!(reads.count(), 1, "pedidos juntos dividem a leitura");
        tokio::time::advance(KEEP - Duration::from_secs(1)).await;
        get(mine.clone(), day(), false).await;
        assert_eq!(reads.count(), 1, "dentro do prazo");
        get(mine.clone(), day(), true).await;
        assert_eq!(reads.count(), 2, "fresh relê");
        tokio::time::advance(KEEP).await;
        get(mine.clone(), day(), false).await;
        assert_eq!(reads.count(), 3, "vencido");
        get(mine.clone(), Day { date: day().next(), zone: ZONE }, false).await;
        assert_eq!(reads.count(), 4, "virou o dia");
        let other = IntegrationConfig { account_label: Some("outra@example.com".into()), ..mine.clone() };
        get(other.clone(), Day { date: day().next(), zone: ZONE }, false).await;
        assert_eq!(reads.count(), 5, "outra conta na mesma integração");
        kept.keep_only(&[]);
        get(other, Day { date: day().next(), zone: ZONE }, false).await;
        assert_eq!(reads.count(), 6, "saiu do uso e voltou");
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_is_not_kept() {
        let (kept, reads, mine) = (Kept::default(), Reads(AtomicUsize::new(0)), config("agenda"));
        let failed = || kept.events(&mine, day(), false, || reads.read(Err("fora do ar".to_owned())));
        let (first, second) = tokio::join!(failed(), failed());
        assert_eq!((first, second, reads.count()), (Err("fora do ar".to_owned()), Err("fora do ar".to_owned()), 1));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(kept.events(&mine, day(), false, || reads.read(Ok(found("a")))).await.is_ok());
        assert_eq!(reads.count(), 2);
    }
}
