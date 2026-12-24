//! Ganchos da telemetria sem handler próprio: fim de turno, recurso usado pela API e o motor desta vida
//! para quem não recebe o estado do servidor. Contar, guardar e enviar é do crate `hangar-telemetry`.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use hangar_telemetry::{Collection, Telemetry};
use hangar_telemetry::events::{Code, Dims, Event, OpenStep, OpenedBy, Provider, SESSION_UPLOAD_FEATURE, Surface};
use hangar_telemetry::speed::{Measure, Profile, Session, SpeedClock};
use hangar_usage_diary::OwnerAction;

use crate::list::bridge::ListBridge;
use crate::push::watch::TurnEvent;
use crate::routes::AppState;

mod message;
pub(crate) mod terminal;
pub(crate) use message::{count_message_accepted, message_epoch};

static INSTALLED: OnceLock<Arc<Telemetry>> = OnceLock::new();
/// O servidor desta vida, para quem registra falha de saúde sem ter o estado à mão.
static APP: OnceLock<std::sync::Weak<AppState>> = OnceLock::new();

tokio::task_local! { pub(crate) static NO_TELEMETRY: (); }

/// O bearer sintético do MCP mantém as permissões da rota, não prova a autoria da ação.
#[derive(Clone, Copy)]
pub(crate) struct NoTelemetry;

pub(crate) fn eligible_request(req: &Request) -> bool {
    req.extensions().get::<NoTelemetry>().is_none() && !crate::telemetry_routes::guest(req)
}

fn is_audio_only(req: &Request) -> bool {
    form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
        .filter(|(k, _)| k == "audio_only")
        .last()
        .and_then(|(_, v)| crate::query::fastapi_bool(&v))
        .unwrap_or(false)
}

/// O upload passa pelo fallback, sem `MatchedPath`. O aceite precisa valer desde o pedido.
pub(crate) fn upload_epoch(st: &AppState, req: &Request, caller: Option<&crate::share::caller::Caller>) -> Option<u64> {
    if !matches!(caller, Some(crate::share::caller::Caller::Owner)) || !eligible_request(req)
        || req.method() != axum::http::Method::POST
        || !matches!(crate::uploads::http::tail(req.uri().path()), Some((_, "upload")))
        || is_audio_only(req) { return None; }
    let telemetry = st.counting()?;
    let epoch = telemetry.consent_epoch();
    telemetry.collection().map(|_| epoch)
}

pub(crate) fn count_upload(st: &AppState, epoch: Option<u64>, status: axum::http::StatusCode) {
    if status.is_success() && let (Some(epoch), Some(telemetry)) = (epoch, st.counting()) {
        let dims = Dims::new().with("feature", Code::fixed(SESSION_UPLOAD_FEATURE));
        telemetry.count_in(epoch, Event::FeatureUsed, dims, 1);
    }
}

/// O motor desta vida, só contando, para os ganchos que não recebem o estado do servidor (lista, aviso
/// tirado da conversa, sessão caída). Vazio até a subida ligar.
pub(crate) fn installed() -> Option<&'static Telemetry> { INSTALLED.get().map(Arc::as_ref).filter(|t| t.enabled()) }

/// Liga o motor desta vida aos ganchos, conta a saída da vida anterior e assina os fins de turno.
pub fn spawn(st: &Arc<AppState>) -> Option<tokio::task::JoinHandle<()>> {
    LazyLock::force(&ANCHOR);
    let telemetry = st.telemetry.clone()?;
    let _ = INSTALLED.set(telemetry.clone());
    let _ = APP.set(Arc::downgrade(st));
    hangar_usage_diary::set_build(telemetry.build());
    crate::update::stop_intent::count_previous_exits(&telemetry);
    crate::list::mux::on_direct_off(report_psmux_off);
    crate::telemetry_ctx::start_cpu_sampler();
    Some(tokio::spawn(turns(st.list.clone(), telemetry)))
}

/// Marca do retrato do uso da memória no arquivo do dia UTC, gravada junto com as linhas dele.
const MEMORY_USE_MARK: &str = "memory_use";

/// Uma tentativa do retrato diário do uso da memória pelos agentes; a volta de hora em hora dos
/// retratos do servidor a repete até o dia UTC ter a marca.
pub(crate) async fn memory_use(telemetry: &Arc<Telemetry>, root: &std::path::Path, diag: &crate::diag::DiagClient) {
    if !telemetry.enabled() {
        return;
    }
    let (telemetry, root) = (telemetry.clone(), root.to_path_buf());
    let now = chrono::Utc::now();
    match tokio::task::spawn_blocking(move || memory_use_snapshot(&telemetry, &root, now)).await {
        Ok(Ok(_)) => {}
        Ok(Err(failure)) => diag.report("telemetry.memory_use", "", failure, "telemetria: retrato do uso da memória não saiu"),
        Err(_) => diag.report("telemetry.memory_use", "", "telemetry_memory_use_panicked", "telemetria: retrato do uso da memória caiu"),
    }
}

/// O dia UTC `D` leva o uso do dia `D-1` no fuso da máquina, já fechado: o arquivo de uso é por dia local, e
/// assim cada dia sai uma vez só. Antes de o dia local virar, espera. Dia que começou antes da coleta sai vazio,
/// só com a marca. `Ok(true)` = dia feito; `Err` traz o código do diário. Bloqueante.
fn memory_use_snapshot(telemetry: &Telemetry, root: &std::path::Path, now: chrono::DateTime<chrono::Utc>) -> Result<bool, &'static str> {
    use chrono::{Local, NaiveDate};
    let day = telemetry.today();
    if telemetry.recorded(&day, MEMORY_USE_MARK) { return Ok(true); }
    let epoch = telemetry.consent_epoch();
    let Some(period) = telemetry.collection() else { return Ok(false) };
    let Ok(utc_day) = NaiveDate::parse_from_str(&day, "%Y-%m-%d") else { return Ok(false) };
    let Some(closing) = utc_day.pred_opt() else { return Ok(false) };
    if now.with_timezone(&Local).date_naive() < utc_day { return Ok(false); }
    // Por data, não pela meia-noite: há fuso em que o horário de verão pula a meia-noite.
    let counters = if period.since.with_timezone(&Local).date_naive() >= closing { Vec::new() } else {
        let date = closing.format("%Y-%m-%d").to_string();
        let days = hangar_memory::usage::daily(root, 3, now.timestamp()).map_err(|_| "telemetry_memory_use_unreadable")?;
        days.iter().find(|d| d.date == date).map(memory_use_counters).unwrap_or_default()
    };
    telemetry.record_day(&day, epoch, MEMORY_USE_MARK, counters).map_err(|_| "telemetry_memory_use_unwritten")
}

/// Uma linha por provedor × ação × resultado × camada com uso no dia, com a faixa do total e contagem 1. Ação do dono
/// e importação não saem; projeto, nota e texto nunca entram.
fn memory_use_counters(day: &hangar_memory::usage::Day) -> Vec<hangar_telemetry::wire::Counter> {
    use hangar_memory::layer::Layer;
    use hangar_memory::usage::{Action, OWNER};
    use hangar_telemetry::events::{MemoryAction, MemoryBand, MemoryLayer, MemoryResult};
    let mut totals: std::collections::BTreeMap<(Provider, MemoryAction, MemoryResult, MemoryLayer), u64> = Default::default();
    for count in day.counts.iter().filter(|c| c.provider != OWNER) {
        let action = match count.action {
            Action::Search => MemoryAction::Search,
            Action::Read => MemoryAction::Read,
            Action::Save => MemoryAction::Save,
            Action::Forget => MemoryAction::Forget,
            Action::Recall => MemoryAction::Recall,
            Action::Brief => MemoryAction::Brief,
            Action::Import => continue,
        };
        let layer = match count.layer {
            Layer::Project => MemoryLayer::Project,
            Layer::Personal => MemoryLayer::Personal,
            Layer::Knowledge => MemoryLayer::Knowledge,
        };
        let provider = Provider::parse(&count.provider).unwrap_or(Provider::Other);
        for (result, n) in [(MemoryResult::Hit, count.hit), (MemoryResult::Empty, count.empty)] {
            *totals.entry((provider, action, result, layer)).or_default() += u64::from(n);
        }
    }
    totals.into_iter().filter_map(|((provider, action, result, layer), total)| {
        let band = MemoryBand::of(total)?;
        let dims = Dims::new().with("provider", provider).with("action", action).with("result", result).with("layer", layer).with("band", band);
        Some(hangar_telemetry::wire::Counter::new(Event::MemoryUse, dims, None, 1))
    }).collect()
}

async fn turns(list: Arc<ListBridge>, telemetry: Arc<Telemetry>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut events = crate::push::watch::subscribe();
    let mut clock = TurnClock::default();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let counting = telemetry.collection().is_some();
        let Some(turn) = clock.on(&event, || if counting { transcript_len(&list, &event.sid) } else { None }) else { continue };
        let end = if counting { transcript_len(&list, &event.sid) } else { None };
        let Some(period) = telemetry.collection() else { continue };
        let Some(mut row) = session_of_conversation(&list, &event.sid) else { continue };
        // A lista ainda não conhecia a conversa nova no começo do turno: o arquivo nascido nele é todo do turno.
        let offset = turn.offset.or_else(|| row.jsonl.as_deref().filter(|_| counting).and_then(|jsonl| born_after(jsonl, turn.started)));
        let life = epoch_now() - uptime().as_secs_f64();
        if !turn_counts(turn.started, turn.ended, epoch_now(), period.since.timestamp() as f64, life) || !speed_knows(&row.name) { continue; }
        let Ok(took) = Duration::try_from_secs_f64(turn.ended - turn.started) else { continue };
        let epoch = telemetry.consent_epoch();
        // A carga é a do fim do turno, antes de a leitura do transcript somar a dela.
        let pressure = crate::telemetry_ctx::with_pressure(Dims::new());
        let telemetry = telemetry.clone();
        // A leitura do transcript fica fora do laço: ele não pode atrasar os fins de turno seguintes.
        tokio::spawn(async move {
            // Várias sessões terminam juntas (volta da rede, orquestração): a leitura não pode tomar o disco da máquina.
            static READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
            let _permit = READS.acquire().await.ok();
            // Sem o fim medido, a leitura poderia somar a mensagem seguinte da fila ao turno que acabou.
            let facts = match (offset, end, row.jsonl.take(), row.transcript) {
                // Arquivo ainda vazio ou inexistente: o agente não gravou nada neste turno, e não é falha.
                (Some(_), Some(0), _, _) => None,
                (Some(offset), Some(end), Some(path), Some(provider)) => match tokio::task::spawn_blocking(move ||
                    hangar_transcript::turn_facts::read_turn(provider, std::path::Path::new(&path), offset, Some(end))).await {
                    Ok(Ok(facts)) => Some(facts),
                    // Sem isto, a leitura quebrada sairia igual ao agente que não informa o campo.
                    Ok(Err(e)) => { tracing::warn!(code = "telemetry_turn_facts_failed", kind = ?e.kind(), error = %e, "fatos do turno não lidos"); None }
                    Err(_) => { tracing::warn!(code = "telemetry_turn_facts_panicked", "leitura dos fatos do turno caiu"); None }
                },
                _ => None,
            };
            let (dims, tokens) = turn_dims(pressure, &row, facts.as_ref(), took);
            telemetry.duration_in(epoch, Event::TurnFinished, dims, took);
            for dims in tokens { telemetry.count_in(epoch, Event::TurnTokens, dims, 1); }
        });
    }
}

/// O transcript nasceu depois de `started` (hora de parede): o turno começa no byte zero. Sistema de arquivos sem
/// data de criação fica sem resposta.
fn born_after(jsonl: &str, started: f64) -> Option<u64> {
    let born = std::fs::metadata(jsonl).ok()?.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64();
    (born >= started - 1.0).then_some(0)
}

/// Onde o transcript da conversa termina agora: o turno que começa é o que vier depois.
fn transcript_len(list: &ListBridge, sid: &str) -> Option<u64> {
    let rows = list.last_rows()?;
    let jsonl = rows.iter().filter_map(|row| row.jsonl.as_deref()).find(|jsonl| crate::locate::session_key(jsonl) == sid)?;
    match std::fs::metadata(jsonl) {
        Ok(meta) => Some(meta.len()),
        // Conversa nova: o agente cria o arquivo na primeira resposta, e o turno começa do zero.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(e) => { tracing::warn!(code = "telemetry_turn_offset_unread", kind = ?e.kind(), "início do turno não lido"); None }
    }
}

/// A sessão do turno, pelo que a lista já sabe; o transcript diz o resto.
struct TurnRow {
    name: String,
    provider: Provider,
    surface: Surface,
    engine: bool,
    model: Option<String>,
    effort: Option<String>,
    tier: Option<String>,
    jsonl: Option<String>,
    transcript: Option<hangar_transcript::Provider>,
}

/// As dimensões do `turn_finished` e um `turn_tokens` por tipo. Sem transcript lido, cada campo que só ele diz sai
/// `unavailable`; modelo, esforço e nível de serviço caem no que a lista mostra.
fn turn_dims(base: Dims, row: &TurnRow, facts: Option<&hangar_transcript::turn_facts::TurnFacts>, took: Duration) -> (Dims, Vec<Dims>) {
    use hangar_telemetry::events::{TurnOutcome, flag, model_read, permission, tier, token_band, turn_effort, turn_length};
    use hangar_transcript::turn_facts::TurnOutcome as Read;
    let model = model_read(facts.and_then(|f| f.model.as_deref()).or(row.model.as_deref()), row.engine);
    let outcome = match facts.map(|f| f.outcome) {
        Some(Read::Completed) => TurnOutcome::Completed,
        Some(Read::Failed) => TurnOutcome::Failed,
        Some(Read::Interrupted) => TurnOutcome::Interrupted,
        Some(Read::Unknown) | None => TurnOutcome::Unavailable,
    };
    let dims = base.with("provider", row.provider).with("surface", row.surface).with("model", model)
        .with("effort", turn_effort(facts.and_then(|f| f.effort.as_deref()).or(row.effort.as_deref())))
        .with("tier", tier(facts.and_then(|f| f.tier.as_deref()).or(row.tier.as_deref())))
        .with("permission", permission(facts.and_then(|f| f.permission.as_deref())))
        .with("plan", flag(facts.and_then(|f| f.plan)))
        .with("outcome", outcome)
        .with("subagents", flag(facts.map(|f| f.subagents)))
        .with("length", turn_length(took));
    let t = facts.map(|f| f.tokens).unwrap_or_default();
    let tokens = [("input", t.input), ("cache_read", t.cache_read), ("cache_write", t.cache_write), ("output", t.output), ("reasoning", t.reasoning)]
        .into_iter()
        .map(|(kind, n)| Dims::new().with("provider", row.provider).with("model", model).with("kind", Code::fixed(kind)).with("band", token_band(n)))
        .collect();
    (dims, tokens)
}

/// O turno só prova horário quando começou nesta vida e nesta coleta e terminou agora: a marca relida na subida
/// traria a hora de antes, e o tempo parado no meio.
fn turn_counts(started: f64, ended: f64, now: f64, collection_since: f64, life_since: f64) -> bool {
    const LATE: f64 = 120.0;
    const SKEW: f64 = 5.0;
    started >= collection_since && started >= life_since && ended >= started && ended <= now + SKEW && ended >= now - LATE
}

/// A sessão da conversa pela última lista boa, sem pedir rodada; fora dela, `None`.
fn session_of_conversation(list: &ListBridge, sid: &str) -> Option<TurnRow> {
    let rows = list.last_rows()?;
    let row = rows.iter().find(|row| row.jsonl.as_deref().is_some_and(|jsonl| crate::locate::session_key(jsonl) == sid))?;
    let (provider, surface) = crate::session_write::input::wire_session(&row.provider, !row.headless);
    Some(TurnRow { name: row.name.clone(), provider, surface, engine: row.engine.as_deref().is_some_and(|e| !e.is_empty()),
        model: row.model.clone(), effort: row.effort.clone(), tier: row.codex_service_tier.clone(), jsonl: row.jsonl.clone(),
        // O orquestrador não tem transcript de agente para ler.
        transcript: hangar_transcript::Provider::parse(&row.provider).filter(|p| *p != hangar_transcript::Provider::Orq) })
}

/// O relógio e a época de consentimento em que ele começou: aceite novo zera o que ficou pendente.
static SPEED: LazyLock<Mutex<(u64, SpeedClock)>> = LazyLock::new(Default::default);
static ANCHOR: LazyLock<Instant> = LazyLock::new(Instant::now);
/// Desde quando o `Monitor` de cada sessão lê a tela: sinal dele só vale para o que aconteceu depois.
static WATCHERS: LazyLock<Mutex<HashMap<String, (Instant, u64)>>> = LazyLock::new(Default::default);

/// Há quanto o servidor desta vida está de pé (a âncora nasce na subida, em `spawn`).
pub(crate) fn uptime() -> Duration { since_anchor(Instant::now()) }

fn epoch_now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }
fn since_anchor(at: Instant) -> Duration { at.saturating_duration_since(*ANCHOR) }
/// A hora de parede gravada na fila vira o relógio monotônico pela idade dela agora: a suspensão da máquina não
/// anda o `Instant` e deixaria a âncora fixa no futuro.
fn epoch_to_anchor(epoch: f64, now: Duration) -> Duration {
    now.saturating_sub(Duration::try_from_secs_f64(epoch_now() - epoch).unwrap_or(Duration::ZERO))
}

fn speed<M: IntoIterator<Item = Measure>>(change: impl FnOnce(&mut SpeedClock, Duration) -> M) {
    let Some(telemetry) = installed() else { return };
    let epoch = telemetry.consent_epoch();
    let measures: Vec<Measure> = {
        let mut guard = SPEED.lock().unwrap_or_else(|e| e.into_inner());
        if guard.0 != epoch { guard.1.clear(); guard.0 = epoch; }
        change(&mut guard.1, since_anchor(Instant::now())).into_iter().collect()
    };
    for m in measures { telemetry.duration_in(epoch, m.event, crate::telemetry_ctx::with_pressure(m.dims), m.took); }
}

/// Marca do texto, só em memória: liga a linha confirmada na fila à mensagem que o dono mandou.
fn message_mark(text: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(text.trim())
}

/// Abertura do dono, antes do lançamento, do `started` da abertura. `worktree`: quanto a worktree nova levou, antes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn speed_opened(name: &str, provider: Provider, surface: Surface, profile: Profile, worktree: Option<Duration>, opened_by: OpenedBy,
                           first_send: bool, started: Instant) {
    let session = Session { provider, surface };
    speed(|clock, _| {
        clock.opened(name, session, profile, worktree.is_some(), opened_by, first_send, since_anchor(started));
        clock.steps(name, worktree.map(|took| (OpenStep::Worktree, took)))
    });
}

/// As etapas do lançamento, na ordem; só contam na abertura do dono que ainda espera o lançamento.
pub(crate) fn speed_steps(name: &str, steps: impl IntoIterator<Item = (OpenStep, Duration)>) {
    speed(|clock, _| clock.steps(name, steps));
}

/// O lançamento da abertura voltou; `prewarm`: a reserva pré-aquecida foi adotada.
pub(crate) fn speed_launched(name: &str, prewarm: bool) { speed(|clock, now| { clock.launched(name, prewarm, now); None }); }

/// O servidor ligou no agente depois do lançamento (Codex com terminal: app-server do pane adotado).
pub(crate) fn speed_attached(name: &str) { speed(|clock, now| clock.attached(name, now)); }

pub(crate) fn speed_forget(name: &str) { speed(|clock, _| { clock.forget(name); None }); }

/// O relógio ainda não tem modelo e esforço da sessão: quem escreve lê o spec uma vez.
pub(crate) fn speed_needs_profile(name: &str) -> bool {
    installed().is_some() && !SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.has_profile(name)
}

/// Mensagem do dono pela API; comando (`/cost`) não tem resposta para medir.
pub(crate) fn speed_touch(name: &str, provider: Provider, surface: Surface, profile: Option<Profile>, text: &str) {
    if text.trim_start().starts_with('/') { return; }
    speed(|clock, now| { clock.touch(name, Session { provider, surface }, profile, message_mark(text), now); None });
}

/// O envio da mensagem foi recusado.
pub(crate) fn speed_untouch(name: &str, text: &str) { speed(|clock, _| { clock.untouch(name, message_mark(text)); None }); }

/// Barato e sem o motor: quem paga para juntar o sinal (fila) pergunta antes.
pub(crate) fn speed_knows(name: &str) -> bool {
    installed().is_some() && SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.knows(name)
}

/// Quem paga para ler a tela pergunta antes.
pub(crate) fn speed_awaits_ready(name: &str) -> bool {
    installed().is_some() && SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.awaits_ready(name)
}

/// Pronta vista por quem observa a sessão desde sempre (ator do runtime, captura dos outros com terminal).
pub(crate) fn speed_ready(name: &str) { speed(|clock, now| clock.ready(name, Duration::ZERO, now)); }

/// Linha da fila confirmada no agente, despachada a ele em `sent` (hora de parede da tentativa, `row_clock`): a espera
/// na fila com o agente ocupado não entra no `first_reply`. `text` só decide se é recado
/// de outra sessão ou comando e não sai daqui.
pub(crate) fn speed_delivered(name: &str, text: &str, steered: bool, sent: Option<f64>) {
    if text.trim_start().starts_with('/') { return; }
    speed(|clock, now| {
        let sent = sent.map_or(now, |epoch| epoch_to_anchor(epoch, now));
        clock.delivered(name, message_mark(text), crate::session_write::input::is_relay(text), steered, sent, now)
    });
}

/// Primeiro texto da resposta visto pelo ator do runtime.
pub(crate) fn speed_replied(name: &str) { speed(|clock, now| clock.replied(name, Duration::ZERO, now)); }

/// O `Monitor` `owner` da sessão nasceu (só existe com a conversa aberta num app).
pub(crate) fn speed_watch(name: &str, owner: u64) {
    WATCHERS.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned(), (Instant::now(), owner));
}

/// O `Monitor` acabou; o que já o substituiu fica.
pub(crate) fn speed_unwatch(name: &str, owner: u64) {
    let mut watchers = WATCHERS.lock().unwrap_or_else(|e| e.into_inner());
    if watchers.get(name).is_some_and(|(_, current)| *current == owner) { watchers.remove(name); }
}

fn watched_since(name: &str) -> Option<Duration> {
    WATCHERS.lock().unwrap_or_else(|e| e.into_inner()).get(name).map(|(since, _)| since_anchor(*since))
}

/// Pronta e primeiro texto vistos pelo `Monitor`: só valem para o que aconteceu depois de ele começar a ler.
pub(crate) fn speed_ready_seen(name: &str) {
    let Some(since) = watched_since(name) else { return };
    speed(|clock, now| clock.ready(name, since, now));
}

pub(crate) fn speed_replied_seen(name: &str) {
    let Some(since) = watched_since(name) else { return };
    speed(|clock, now| clock.replied(name, since, now));
}

/// Um turno visto do começo ao fim (hora de parede) e onde o transcript estava quando ele começou.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Turn { started: f64, ended: f64, offset: Option<u64> }

/// Início do turno de cada conversa: `working` abre, `idle` fecha e dá o começo e o fim.
#[derive(Default)]
struct TurnClock(HashMap<String, (f64, Option<u64>)>);

impl TurnClock {
    /// `offset` só é lido no primeiro `working` do turno.
    fn on(&mut self, event: &TurnEvent, offset: impl FnOnce() -> Option<u64>) -> Option<Turn> {
        match event.state.as_str() {
            "working" => {
                // ponytail: conversa que morre trabalhando fica aqui; o teto limpa tudo de uma vez.
                if self.0.len() >= 1024 { self.0.clear(); }
                self.0.entry(event.sid.clone()).or_insert_with(|| (event.ts, offset()));
                None
            }
            "idle" => self.0.remove(&event.sid).map(|(started, offset)| Turn { started, ended: event.ts.max(started), offset }),
            _ => None,
        }
    }
}

/// O `{name}` das rotas `/api/sessions/{name}/…`, já decodificado.
fn session_of(req: &Request) -> Option<String> {
    let template = req.extensions().get::<MatchedPath>()?.as_str();
    if !template.starts_with("/api/sessions/{name}") { return None; }
    crate::session_write::session_name(req.uri().path())
}

/// `feature_used`, decidido depois do handler: modelo de rota da lista, resposta 2xx e só o dono. O MCP
/// chama o roteador interno, que não passa por esta camada.
pub(crate) async fn count_feature(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let Some(telemetry) = st.counting() else { return next.run(req).await };
    let epoch = telemetry.consent_epoch();
    let feature = req.extensions().get::<MatchedPath>()
        .and_then(|path| hangar_telemetry::events::feature(req.method().as_str(), path.as_str()))
        .filter(|_| eligible_request(&req));
    let (Some(feature), Some(period)) = (feature, telemetry.collection()) else { return next.run(req).await };
    let auth = req.extensions().get::<hangar_core::edge::RequestAuth>().cloned();
    let marker = req.extensions().get::<crate::routes::NotOwner>().cloned();
    let session = session_of(&req);
    let start = std::time::Instant::now();
    let response = next.run(req).await;
    if marker.is_some_and(|marker| marker.seen()) || telemetry.consent_epoch() != epoch || !telemetry.enabled()
        || period.since > chrono::Utc::now() { return response; }
    if let Some(auth) = auth && auth.owner_verified().await {
        let status = response.status();
        if status.is_success() {
            telemetry.count_in(epoch, Event::FeatureUsed, Dims::new().with("feature", feature), 1);
            record_action(&st, period, OwnerAction::Http, feature.as_str(), "request", None, None, None, start.elapsed()).await;
        } else if status.is_client_error() || status.is_server_error() {
            let failure = response.extensions().get::<crate::diag::FailureCode>().map(|code| code.0)
                .filter(|code| hangar_telemetry::diary::known_failure(code));
            let fallback = format!("http_{}", status.as_u16());
            record_action(&st, period, OwnerAction::Http, feature.as_str(), "request", Some(failure.unwrap_or(&fallback)), None,
                session.as_deref(), start.elapsed()).await;
        }
    }
    response
}

/// `cause` diz onde a ação parou; o retrato da máquina (e da sessão `session`) só vai nas falhas.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_action(st: &AppState, period: Collection, origin: OwnerAction, action: &str, stage: &'static str,
                                  code: Option<&str>, cause: Option<&str>, session: Option<&str>, took: Duration) {
    record_action_with_ctx(st, period, origin, action, stage, code, cause, session, Vec::new(), took).await;
}

/// Como `record_action`, levando chaves extras de `events::CONTEXT` no retrato da falha (ex.: `browser_verb`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_action_with_ctx(st: &AppState, period: Collection, origin: OwnerAction, action: &str, stage: &'static str,
                                           code: Option<&str>, cause: Option<&str>, session: Option<&str>,
                                           extra: Vec<(&'static str, String)>, took: Duration) {
    if st.counting().and_then(Telemetry::collection).is_none_or(|current| current.id != period.id) { return; }
    let Some(base) = crate::diag::diary_base(st) else { return };
    let now = chrono::Local::now().fixed_offset();
    // O retrato lê memória e discos: a leitura vai junto da gravação, fora da thread do runtime.
    let machine = code.is_some().then(|| crate::telemetry_ctx::machine_later(st));
    let session = session.filter(|_| code.is_some()).map(|name| crate::telemetry_ctx::session(st, name)).unwrap_or_default();
    let extra = if code.is_some() { extra } else { Vec::new() };
    let (action, code, cause) = (action.to_owned(), code.map(str::to_owned), cause.map(str::to_owned));
    let ms = took.as_millis().min(3_600_000) as u64;
    match tokio::task::spawn_blocking(move || {
        let mut ctx = machine.map(|read| read()).unwrap_or_default();
        ctx.extend(session);
        ctx.extend(extra);
        hangar_usage_diary::record_owner_action(&base, origin, &period.id, now, &action, stage, code.as_deref(), ms, cause.as_deref(), &ctx)
    }).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(code = "telemetry_diary_write_failed", ?error, "falha ao gravar ação no diário da telemetria"),
        Err(_) => crate::telemetry_routes::task_failed(&st.diag),
    }
}

/// Registra uma falha que o servidor percebeu sozinho (`events::HEALTH`), com a causa fechada e o
/// retrato da máquina (e da sessão `session`, quando é de uma). `extra` leva chaves de `events::CONTEXT`
/// próprias da falha; `at` é quando ela aconteceu, se não foi agora. Sem coleta ligada não grava nada.
/// Quem chama já limita a repetição (uma vez por minuto por sessão e código, como o log).
pub(crate) fn report_health(code: &'static str, cause: &str, severity: hangar_usage_diary::Severity, session: Option<&str>,
                            extra: Vec<(&'static str, String)>, at: Option<chrono::DateTime<chrono::FixedOffset>>) {
    let Some(write) = health_write(code, cause, severity, session, extra, at) else { return };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            // O retrato da máquina lê memória e discos: fora da thread do runtime, junto da gravação.
            let task = handle.spawn_blocking(move || { write(); });
            // Pânico ao ler o retrato ou gravar não some calado: vai ao diário como a tarefa da telemetria que caiu.
            handle.spawn(async move { if task.await.is_err() && let Some(st) = APP.get().and_then(std::sync::Weak::upgrade) { crate::telemetry_routes::task_failed(&st.diag); } });
        }
        Err(_) => { write(); }
    }
}

/// O registro de saúde pronto para gravar, que diz se gravou; `None` sem coleta ligada.
fn health_write(code: &'static str, cause: &str, severity: hangar_usage_diary::Severity, session: Option<&str>,
                extra: Vec<(&'static str, String)>, at: Option<chrono::DateTime<chrono::FixedOffset>>) -> Option<impl FnOnce() -> bool + Send + 'static> {
    let Some(health) = hangar_telemetry::events::HEALTH.iter().find(|h| h.code == code) else {
        debug_assert!(false, "código de saúde fora de events::HEALTH: {code}");
        return None;
    };
    let period = installed().and_then(Telemetry::collection)?;
    let st = APP.get().and_then(std::sync::Weak::upgrade)?;
    let base = crate::diag::diary_base(&st)?;
    // A falha de uma vida anterior (`at`) vai no lote do binário dela e sem o retrato de agora, que seria de outra máquina.
    let previous = at.is_some();
    let build = installed().filter(|_| previous).map(|t| t.previous_build().to_owned());
    let (event, cause, session) = (health.event, cause.to_owned(), session.map(str::to_owned));
    let now = chrono::Local::now().fixed_offset();
    // A sessão é lida agora, como em `record_action`: na vez da gravação ela já pode estar noutro estado, ou ser outra.
    let session = session.map(|name| crate::telemetry_ctx::session(&st, &name)).unwrap_or_default();
    Some(move || {
        let mut ctx = if previous { Vec::new() } else { crate::telemetry_ctx::machine(&st) };
        ctx.extend(session);
        ctx.extend(extra);
        match hangar_usage_diary::record_health(&base, &period.id, now, at, event, code, &cause, severity, &ctx, build.as_deref()) {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(code = "telemetry_diary_write_failed", ?error, "falha ao gravar saúde no diário da telemetria");
                false
            }
        }
    })
}

/// A lista do psmux passou a ir pelo CLI. Quem chama só avisa quando o motivo muda; a queda só conta como avisada
/// com a gravação feita, por isso grava aqui mesmo (uma vez por motivo).
fn report_psmux_off(off: crate::list::mux::DirectOff) -> bool {
    let mut extra = vec![("psmux_version", off.version.as_str().to_owned())];
    if let Some(mismatch) = off.mismatch {
        extra.push(("psmux_mismatch", mismatch.as_str().to_owned()));
    }
    health_write("psmux_direct_off", off.cause, hangar_usage_diary::Severity::Warn, None, extra, None)
        .is_some_and(|write| write())
}

/// Conta os avisos e erros do log que trazem um `code` da lista `WARN_CODES`, pelo módulo que escreveu e pelo
/// motivo (`WARN_CAUSES`), que sai só do tipo do erro; a mensagem e o texto dos campos nunca são lidos.
pub(crate) struct WarnCounter;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for WarnCounter {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if *event.metadata().level() > tracing::Level::WARN { return; }
        thread_local! { static COUNTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
        // Um aviso escrito de dentro da contagem não conta de novo nem trava no mesmo lock.
        if COUNTING.with(|counting| counting.replace(true)) { return; }
        let mut fields = WarnFields::default();
        event.record(&mut fields);
        if let (Some(code), Some(telemetry)) = (fields.code, installed()) {
            let dims = Dims::new().with("module", warn_module(event.metadata().target())).with("code", Code::fixed(code))
                .with("cause", fields.cause.unwrap_or(Code::OTHER));
            telemetry.count(Event::ServerWarn, dims, 1);
        }
        COUNTING.with(|counting| counting.set(false));
    }
}

#[derive(Default)]
struct WarnFields {
    code: Option<&'static str>,
    cause: Option<Code>,
}

impl WarnFields {
    /// O primeiro motivo com nome vale; `other` ainda deixa outro campo do mesmo aviso dizer.
    fn note(&mut self, cause: Option<Code>) {
        if self.cause.is_none_or(|known| known == Code::OTHER) && cause.is_some() { self.cause = cause; }
    }
}

impl tracing::field::Visit for WarnFields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "code" { self.code = known_warn(value); }
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "code" if self.code.is_none() => self.code = known_warn(format!("{value:?}").trim_matches('"')),
            // `kind = ?error.kind()`: o nome da variante do `io::ErrorKind`, só aceito se estiver na lista.
            "kind" | "io_kind" => {
                let name = format!("{value:?}");
                let name = name.strip_prefix("Some(").and_then(|n| n.strip_suffix(')')).unwrap_or(&name);
                self.note(hangar_telemetry::events::io_cause_named(name));
            }
            _ => {}
        }
    }
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        if field.name() == "status" { self.note(hangar_telemetry::events::http_cause(value)); }
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        if field.name() == "status" && let Ok(value) = u64::try_from(value) { self.note(hangar_telemetry::events::http_cause(value)); }
    }
    fn record_error(&mut self, _: &tracing::field::Field, value: &(dyn std::error::Error + 'static)) {
        self.note(Some(warn_cause(value)));
    }
}

/// O motivo pelo tipo do erro e das causas dele: `WarnCause` fechado, a trava do `.claude.json`, a troca
/// atômica de arquivo, o status ou o prazo de um pedido HTTP, o `io::ErrorKind`. Erro que só carrega
/// texto (`String`, `anyhow!`) sai `other`.
fn warn_cause(error: &(dyn std::error::Error + 'static)) -> Code {
    use hangar_core::config_lock::LockError;
    use hangar_core::fs_replace::Error as ReplaceError;
    use hangar_core::warn_cause::WarnCause;
    use hangar_telemetry::events::{WARN_CAUSES, http_cause, io_cause};
    let mut next = Some(error);
    while let Some(error) = next {
        next = error.source();
        if let Some(cause) = error.downcast_ref::<WarnCause>() {
            return Code::known(cause.as_str(), WARN_CAUSES);
        } else if let Some(lock) = error.downcast_ref::<LockError>() {
            match lock {
                LockError::Busy => return Code::known("lock_busy", WARN_CAUSES),
                LockError::Abandoned => return Code::known("lock_abandoned", WARN_CAUSES),
                LockError::Io(io) => return io_cause(io.kind()),
            }
        } else if let Some(replace) = error.downcast_ref::<ReplaceError>() {
            return Code::known(WarnCause::from_replace(replace).as_str(), WARN_CAUSES);
        } else if let Some(io) = error.downcast_ref::<std::io::Error>() {
            let cause = io_cause(io.kind());
            if cause != Code::OTHER { return cause; }
            // `io::Error::other(erro)` guarda o erro tipado dentro, e o `source()` dele pula esse erro.
            if let Some(inner) = io.get_ref() { next = Some(inner as &(dyn std::error::Error + 'static)); }
        } else if let Some(http) = error.downcast_ref::<reqwest::Error>() {
            if let Some(cause) = http.status().and_then(|status| http_cause(status.as_u16().into())) { return cause; }
            if http.is_timeout() { return io_cause(std::io::ErrorKind::TimedOut); }
        }
    }
    Code::OTHER
}

fn known_warn(code: &str) -> Option<&'static str> { hangar_telemetry::events::WARN_CODES.iter().copied().find(|known| *known == code) }

/// O módulo de topo do servidor (`hangar_server::plugin::routes` → `plugin`) ou o crate sem o prefixo.
fn warn_module(target: &str) -> Code {
    // O crate da memória também leva o Sonho e as chaves: vale o módulo de dentro.
    let module = target.strip_prefix("hangar_server::").or_else(|| target.strip_prefix("hangar_memory_service::")).map_or_else(
        || target.split("::").next().unwrap_or(target).strip_prefix("hangar_").unwrap_or(target),
        |rest| rest.split("::").next().unwrap_or(rest));
    // Recurso que saiu do servidor (`memory_service`, `vault_host`) continua contado com o nome de antes.
    let module = module.strip_suffix("_service").or_else(|| module.strip_suffix("_host")).filter(|resource|
        hangar_telemetry::events::WARN_MODULES.contains(resource)).unwrap_or(module);
    Code::known(module, hangar_telemetry::events::WARN_MODULES)
}

/// A checagem de versão nova do laço periódico: em dia, há versão, falhou (com o código do erro) ou nem foi ao
/// índice (`skipped`, com o portão que segurou).
pub(crate) fn update_check(result: &'static str, code: Option<&'static str>) {
    let Some(telemetry) = installed() else { return };
    let mut dims = Dims::new().with("result", Code::known(result, hangar_telemetry::events::UPDATE_CHECK_RESULTS));
    if let Some(code) = code { dims = dims.with("code", Code::fixed(code)); }
    telemetry.count(Event::UpdateCheck, dims, 1);
}

/// `machine_move` do pedido em A: aceito, ou recusado com o código.
pub(crate) fn machine_move_started<T>(telemetry: Option<&Telemetry>, result: &Result<T, crate::session_open::OpenError>) {
    use hangar_telemetry::events::{MoveResult, move_code};
    let Some(telemetry) = telemetry else { return };
    let dims = match result {
        Ok(_) => Dims::new().with("result", MoveResult::Requested),
        // Recusa da outra máquina: o código dela diz o motivo; o daqui só diz que foi ela.
        Err(error) => Dims::new().with("result", MoveResult::Refused)
            .with("code", move_code(error.params["code"].as_str().or(error.code).unwrap_or_default())),
    };
    telemetry.count(Event::MachineMove, dims, 1);
}

/// `machine_move` do fim da mudança em A, pela fase final gravada; fase do meio não conta.
pub(crate) fn machine_move_ended(telemetry: Option<&Telemetry>, rec: &crate::machine_move::outgoing::Outgoing) {
    use hangar_machine_move::record::OutgoingPhase;
    use hangar_telemetry::events::{MOVE_CONVERSATIONS, MOVE_STAGES, MoveResult, move_code};
    let Some(telemetry) = telemetry else { return };
    let error = rec.record.error.as_ref();
    let code = error.map(|e| e.code.as_str());
    let back = matches!(code, Some("machine_move_back" | "machine_move_back_forced"));
    let result = match rec.record.phase {
        OutgoingPhase::Complete => MoveResult::Completed,
        OutgoingPhase::RolledBack | OutgoingPhase::Failed if back => MoveResult::BackHere,
        OutgoingPhase::RolledBack => MoveResult::Undone,
        OutgoingPhase::Failed => MoveResult::Failed,
        _ => return,
    };
    let provider = Provider::parse(rec.origin.provider.name()).unwrap_or(Provider::Other);
    let surface = match rec.origin.surface { crate::session_open::Surface::Terminal => Surface::Terminal, crate::session_open::Surface::Headless => Surface::Headless };
    let mut dims = Dims::new().with("result", result).with("provider", provider).with("surface", surface);
    if let Some(package) = &rec.package { dims = dims.with("conversation", Code::known(&package.mode, MOVE_CONVERSATIONS)); }
    if back {
        dims = dims.with("forced", code == Some("machine_move_back_forced"));
    } else if result != MoveResult::Completed && let Some(error) = error {
        dims = dims.with("stage", Code::known(&error.stage, MOVE_STAGES)).with("code", move_code(&error.code));
    }
    telemetry.count(Event::MachineMove, dims, 1);
}

/// O motor dos testes do servidor; `consent` é a resposta gravada (sem resposta, a coleta liga pelo padrão).
#[cfg(test)]
pub(crate) fn test_telemetry(home: &std::path::Path, consent: bool) -> Arc<Telemetry> {
    let telemetry = Telemetry::for_test(home, Arc::new(chrono::Utc::now));
    telemetry.set_consent(consent).unwrap();
    Arc::new(telemetry)
}

/// Um servidor de teste com o motor de `test_telemetry`; o token do dono é `owner`.
#[cfg(test)]
pub(crate) fn test_state(home: &std::path::Path, consent: bool) -> Arc<AppState> { Arc::new(test_app_state(home, consent)) }

#[cfg(test)]
fn test_app_state(home: &std::path::Path, consent: bool) -> AppState {
    let mut st = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
        auth_token: "owner".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
    st.telemetry = Some(test_telemetry(home, consent));
    st
}

/// O motor de `installed()` nos testes: um por processo, com consentimento; cada teste confere só os
/// códigos dele, porque os outros contam no mesmo motor.
#[cfg(test)]
pub(crate) fn installed_for_test() -> &'static Telemetry {
    INSTALLED.get_or_init(|| {
        let home = std::env::temp_dir().join(format!("hangar-telemetry-installed-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        test_telemetry(&home, true)
    }).as_ref()
}

/// Os contadores de `event` como (valor da dimensão `key`, contagem).
#[cfg(test)]
pub(crate) fn counted(telemetry: &Telemetry, event: Event, key: &str) -> Vec<(String, u64)> {
    telemetry.counters().into_iter().filter(|c| c.event == event.as_str())
        .map(|c| (c.dims.get(key).cloned().unwrap_or_default(), c.count)).collect()
}

#[cfg(test)]
mod tests {

    /// As listas fixas da telemetria vêm do código: código `erro_*`, `code = "…"` de aviso ou módulo novo que não
    /// entrou nelas sai `other`. Regere `hangar-telemetry/src/events/catalog.rs` ou acrescente à mão.
    #[test]
    fn telemetry_catalog_knows_every_server_code_and_module() {
        use hangar_telemetry::events::{SERVER_CODES, WARN_CODES, WARN_MODULES};
        fn sources(dir: &std::path::Path, out: &mut Vec<String>) -> std::io::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
                if path.is_dir() { if name != "target" && !name.starts_with('.') { sources(&path, out)?; } }
                else if name.ends_with(".rs") { out.push(std::fs::read_to_string(&path)?); }
            }
            Ok(())
        }
        fn name_at(text: &str) -> &str { &text[..text.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(text.len())] }
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = Vec::new();
        sources(&crates, &mut files).unwrap();
        assert!(files.len() > 500, "a varredura não achou os crates: {}", files.len());
        let mut missing = std::collections::BTreeSet::new();
        for text in &files {
            for (at, _) in text.match_indices("\"erro_") {
                let rest = &text[at + 1..];
                let code = name_at(rest);
                if code.len() > "erro_".len() && rest[code.len()..].starts_with('"') && !SERVER_CODES.contains(&code) {
                    missing.insert(format!("SERVER_CODES {code}"));
                }
            }
            for (at, _) in text.match_indices("code") {
                let rest = text[at + 4..].trim_start();
                let Some(rest) = rest.strip_prefix('=').filter(|r| !r.starts_with('=')).map(str::trim_start).and_then(|r| r.strip_prefix('"')) else { continue };
                let code = name_at(rest);
                let lead = code.bytes().next().is_some_and(|b| b.is_ascii_lowercase());
                if lead && rest[code.len()..].starts_with('"') && code.len() <= 64 && !WARN_CODES.contains(&code) { missing.insert(format!("WARN_CODES {code}")); }
            }
        }
        let server = crates.join("hangar-server/src");
        for entry in std::fs::read_dir(&server).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().trim_end_matches(".rs").to_owned();
            if !name.contains("test") && !matches!(name.as_str(), "lib" | "main" | "bin") && !WARN_MODULES.contains(&name.as_str()) {
                missing.insert(format!("WARN_MODULES {name}"));
            }
        }
        for entry in std::fs::read_dir(&crates).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(module) = name.strip_prefix("hangar-").map(|m| m.replace('-', "_")) && !WARN_MODULES.contains(&module.as_str()) {
                missing.insert(format!("WARN_MODULES {module}"));
            }
        }
        assert!(missing.is_empty(), "faltam no catálogo da telemetria:\n{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn telemetry_machine_move_counts_each_end_with_closed_dims() {
        use super::*;
        use crate::machine_move::outgoing::{Origin, Outgoing, Package};
        use crate::session_open::OpenError;
        use crate::session_open::{AgentProvider as MoveProvider, Surface as MoveSurface};
        use hangar_machine_move::record::{Failure, OutgoingPhase};
        let home = tempfile::tempdir().unwrap();
        let telemetry = test_telemetry(home.path(), true);
        let origin = Origin { provider: MoveProvider::Codex, surface: MoveSurface::Headless, key: "k1".into(),
            cwd: "/home/fulano/segredo".into(), git_cwd: "/home/fulano/segredo".into(), repo: None, managed_worktree: false };
        let rec = |phase, error: Option<(&str, &str)>, mode: Option<&str>| {
            let mut rec = Outgoing::new("m1", "minha-sessao", "notebook", origin.clone(), "/home/fulano/segredo", 0.0);
            rec.record.phase = phase;
            rec.record.error = error.map(|(stage, code)| Failure { stage: stage.into(), code: code.into(), not_undone: vec!["ficou em /home/fulano".into()] });
            rec.package = mode.map(|mode| Package { tar: "/home/fulano/p.tar".into(), sha256: "ab".into(), bytes: 1, queue: Vec::new(), mode: mode.into() });
            rec
        };
        let t = Some(telemetry.as_ref());
        machine_move_started(t, &Ok::<(), OpenError>(()));
        machine_move_started::<()>(t, &Err(OpenError::new(502, "machine_move_peer_refused", "notebook: nome em uso")
            .with_params(serde_json::json!({"code": "machine_move_name_taken"}))));
        machine_move_started::<()>(t, &Err(OpenError::new(409, "machine_move_orq", "sessão de orquestração")));
        machine_move_ended(t, &rec(OutgoingPhase::Opening, None, Some("native")));
        machine_move_ended(t, &rec(OutgoingPhase::Complete, None, Some("native")));
        machine_move_ended(t, &rec(OutgoingPhase::RolledBack, Some(("clone", "machine_move_git_branch_diverged")), Some("summary")));
        machine_move_ended(t, &rec(OutgoingPhase::RolledBack, Some(("waiting_idle", "machine_move_cancelled")), None));
        machine_move_ended(t, &rec(OutgoingPhase::Failed, Some(("restoring", "parada sem nome")), Some("native")));
        machine_move_ended(t, &rec(OutgoingPhase::RolledBack, Some(("opening", "machine_move_back_forced")), Some("native")));
        machine_move_ended(t, &rec(OutgoingPhase::RolledBack, Some(("opening", "machine_move_back")), Some("native")));
        let keys = ["result", "provider", "surface", "conversation", "stage", "code", "forced"];
        let mut seen: Vec<String> = telemetry.counters().into_iter().filter(|c| c.event == Event::MachineMove.as_str())
            .map(|c| format!("{} x{}", keys.iter().map(|k| c.dims.get(*k).map_or("-", String::as_str)).collect::<Vec<_>>().join(" "), c.count)).collect();
        seen.sort();
        assert_eq!(seen, [
            "back_here codex headless native - - false x1",
            "back_here codex headless native - - true x1",
            "completed codex headless native - - - x1",
            "failed codex headless native restoring other - x1",
            "refused - - - - machine_move_name_taken - x1",
            "refused - - - - machine_move_orq - x1",
            "requested - - - - - - x1",
            "undone codex headless - waiting_idle machine_move_cancelled - x1",
            "undone codex headless summary clone machine_move_git_branch_diverged - x1",
        ]);
        assert!(telemetry.counters().iter().all(|c| c.dims.values().all(|v| !["segredo", "notebook", "minha-sessao", "fulano", "m1"].iter().any(|s| v.contains(s)))),
            "pasta, máquina, nome e id nunca saem");
    }

    #[test]
    fn telemetry_warn_module_is_the_top_module_or_the_crate() {
        assert_eq!(warn_module("hangar_server::plugin::routes").as_str(), "plugin");
        assert_eq!(warn_module("hangar_server").as_str(), "server");
        assert_eq!(warn_module("hangar_session_open_policy::resolve").as_str(), "session_open_policy");
        assert_eq!(warn_module("hangar_memory_service::memory::recall").as_str(), "memory");
        assert_eq!(warn_module("hangar_memory_service::dream::round").as_str(), "dream");
        assert_eq!(warn_module("hangar_server::vault_host").as_str(), "vault");
        assert_eq!(warn_module("hangar_server::browser_host").as_str(), "browser_host");
        assert_eq!(warn_module("tokio::runtime").as_str(), "other");
        assert_eq!(known_warn("open_quota_no_room"), Some("open_quota_no_room"));
        assert_eq!(known_warn("texto livre de um erro"), None);
    }

    /// O motivo vem só do tipo: texto num campo, mesmo igual ao de um erro do sistema ou ao nome de um motivo,
    /// sai `other`, e todo motivo contado está na lista fechada.
    #[test]
    fn telemetry_warn_cause_comes_from_the_typed_error_never_from_text() {
        use hangar_core::config_lock::LockError;
        use std::io::{Error, ErrorKind};
        use tracing_subscriber::layer::SubscriberExt;
        let telemetry = installed_for_test();
        // Com um assinante só, o interesse que outro teste em paralelo gravou desligaria estes pontos.
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let denied = Error::from(ErrorKind::PermissionDenied);
        let busy = Error::other(LockError::Busy);
        let abandoned = LockError::Abandoned;
        let text = "Access is denied. (os error 5) C:\\Users\\Fulano\\.claude\\skills";
        tracing::subscriber::with_default(tracing_subscriber::registry().with(WarnCounter), || {
            tracing::warn!(code = "skills_bridge_failed", error = &denied as &dyn std::error::Error, "permission_denied");
            tracing::warn!(code = "skills_bridge_failed", error = &busy as &dyn std::error::Error, "lock_busy");
            tracing::warn!(code = "skills_bridge_failed", error = &abandoned as &dyn std::error::Error, "lock_abandoned");
            tracing::warn!(code = "skills_bridge_failed", kind = ?Some(ErrorKind::NotFound), "not_found");
            tracing::warn!(code = "skills_bridge_failed", status = 503u16, "http_503");
            tracing::warn!(code = "skills_bridge_failed", status = 418u16, "http_4xx");
            tracing::warn!(code = "skills_bridge_failed", error = text, kind = text, status = 200u16, "other");
            tracing::warn!(code = "skills_bridge_failed", %denied, kind = ?text, "other");
            tracing::warn!(code = "skills_bridge_failed", cause = "permission_denied", error = "lock_busy", "other");
        });
        let mut causes: Vec<(String, u64)> = telemetry.counters().into_iter()
            .filter(|c| c.event == Event::ServerWarn.as_str() && c.dims.get("module").map(String::as_str) == Some("telemetry_hooks"))
            .map(|c| (c.dims.get("cause").cloned().unwrap_or_default(), c.count)).collect();
        causes.sort();
        let expected = [("http_4xx", 1), ("http_503", 1), ("lock_abandoned", 1), ("lock_busy", 1), ("not_found", 1), ("other", 3),
            ("permission_denied", 1)];
        assert_eq!(causes, expected.map(|(cause, n)| (cause.to_owned(), n)));
        for (cause, _) in &causes {
            assert!(hangar_telemetry::events::WARN_CAUSES.contains(&cause.as_str()), "{cause}");
        }
    }

    #[test]
    fn telemetry_warn_cause_accepts_typed_domain_causes_and_rejects_free_text() {
        use hangar_core::warn_cause::WarnCause;
        use tracing_subscriber::layer::SubscriberExt;
        let telemetry = installed_for_test();
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let json_invalid = WarnCause::new("json_invalid");
        let not_migrated = WarnCause::new("not_migrated");
        let queue_closed = WarnCause::new("queue_closed");
        let crlf = WarnCause::new("crlf");
        let unknown = WarnCause::new("texto livre /home/fulano/segredo");
        tracing::subscriber::with_default(tracing_subscriber::registry().with(WarnCounter), || {
            tracing::warn!(target: "hangar_server::computer_control_install", code = "computer_control_register_failed", cause = &json_invalid as &dyn std::error::Error, "a");
            tracing::warn!(target: "hangar_server::computer_control_install", code = "computer_control_register_failed", cause = &not_migrated as &dyn std::error::Error, "b");
            tracing::warn!(target: "hangar_server::config_sync::jev_startup", code = "jev_startup_migration_failed", step = "chave", cause = &json_invalid as &dyn std::error::Error, "c");
            tracing::warn!(target: "hangar_server::runtime::actor", code = "queue_io", cause = &queue_closed as &dyn std::error::Error, "d");
            tracing::warn!(target: "hangar_pane_list::mux", code = "psmux_direct_mismatch", cause = &crlf as &dyn std::error::Error, "e");
            tracing::warn!(target: "hangar_server::runtime::actor", code = "queue_io", cause = &unknown as &dyn std::error::Error, "f");
            tracing::warn!(target: "hangar_server::runtime::actor", code = "queue_io", cause = "queue_closed", "texto cru nunca conta");
        });
        let seen: Vec<(String, String, String, u64)> = telemetry.counters().into_iter()
            .filter(|c| c.event == Event::ServerWarn.as_str())
            .filter(|c| matches!(c.dims.get("code").map(String::as_str),
                Some("computer_control_register_failed" | "jev_startup_migration_failed" | "queue_io" | "psmux_direct_mismatch")))
            .map(|c| (
                c.dims.get("module").cloned().unwrap_or_default(),
                c.dims.get("code").cloned().unwrap_or_default(),
                c.dims.get("cause").cloned().unwrap_or_default(),
                c.count,
            ))
            .collect();
        for expected in [
            ("computer_control_install", "computer_control_register_failed", "json_invalid", 1),
            ("computer_control_install", "computer_control_register_failed", "not_migrated", 1),
            ("config_sync", "jev_startup_migration_failed", "json_invalid", 1),
            ("runtime", "queue_io", "queue_closed", 1),
            ("runtime", "queue_io", "other", 2),
            ("pane_list", "psmux_direct_mismatch", "crlf", 1),
        ] {
            assert!(seen.iter().any(|(m, code, cause, n)| m == expected.0 && code == expected.1 && cause == expected.2 && *n >= expected.3),
                "esperava {expected:?} em {seen:?}");
        }
        assert!(seen.iter().all(|(_, _, cause, _)| !cause.contains("fulano") && hangar_telemetry::events::WARN_CAUSES.contains(&cause.as_str())));
    }

    #[tokio::test]
    async fn telemetry_action_failure_with_extra_ctx_records_closed_browser_verb() {
        let home = tempfile::tempdir().unwrap();
        let local_appdata = home.path().join("local-app-data");
        let mut st = test_app_state(home.path(), true);
        st.accounts.env = crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.path().to_string_lossy()),
            ("LOCALAPPDATA", local_appdata.to_string_lossy()),
        ]);
        let log_dir = if cfg!(windows) { local_appdata.join("hangar") } else { home.path().join(".hangar") };
        let base = log_dir.join("logs").join("diario");
        let period = st.counting().and_then(Telemetry::collection).expect("coleta ligada");
        record_action_with_ctx(
            &st,
            period,
            OwnerAction::Mcp,
            "browser",
            "dispatch",
            Some("tool_failed"),
            Some("browser_verb_refused"),
            Some("sessao-secreta"),
            vec![("browser_verb", "eval".to_owned())],
            Duration::from_millis(7),
        ).await;
        let rows = crate::diag::test_support::rows(&base);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["causa"], "browser_verb_refused");
        assert_eq!(rows[0]["ctx"]["browser_verb"], "eval");
        assert!(!serde_json::to_string(&rows).unwrap().contains("sessao-secreta"));
    }
    use super::*;
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::{get, put};
    use tower::ServiceExt;

    fn app(st: Arc<AppState>) -> axum::Router {
        axum::Router::new()
            .route("/api/sessions/{name}/navegador", get(|State(st): State<Arc<AppState>>, req: Request| async move {
                let owner = crate::routes::gate(&st, "127.0.0.1:5000".parse().unwrap(), &req);
                drop(req);
                assert!(matches!(owner.await, Ok((_, true))));
                StatusCode::OK
            }))
            .route("/api/sessions/{name}/history", get(|| async { StatusCode::OK }))
            .route("/api/tags", put(|| async { StatusCode::FORBIDDEN }))
            .layer(axum::middleware::from_fn_with_state(st.clone(), count_feature))
            .with_state(st)
    }

    fn request(method: &str, uri: &str) -> Request {
        let mut req = axum::http::Request::builder().method(method).uri(uri).header("authorization", "Bearer owner").body(Body::empty()).unwrap();
        req.extensions_mut().insert(hangar_core::edge::RequestAuth::default());
        req
    }

    #[tokio::test]
    async fn telemetry_feature_counts_the_route_template_of_the_owner_only() {
        let home = tempfile::tempdir().unwrap();
        let st = test_state(home.path(), true);
        let app = app(st.clone());
        for uri in ["/api/sessions/minha-sessao/navegador", "/api/sessions/outra/navegador"] {
            assert_eq!(app.clone().oneshot(request("GET", uri)).await.unwrap().status(), StatusCode::OK);
        }
        app.clone().oneshot(request("GET", "/api/sessions/minha-sessao/history")).await.unwrap();
        assert_eq!(app.clone().oneshot(request("PUT", "/api/tags")).await.unwrap().status(), StatusCode::FORBIDDEN);
        let mut guest = request("GET", "/api/sessions/minha-sessao/navegador");
        guest.extensions_mut().insert(axum::extract::ConnectInfo(crate::share::gate::GuestConn { peer: "127.0.0.1:1".parse().unwrap(), local: None }));
        app.clone().oneshot(guest).await.unwrap();
        let mut header = request("GET", "/api/sessions/minha-sessao/navegador");
        header.headers_mut().insert("x-hangar-guest", "1".parse().unwrap());
        app.clone().oneshot(header).await.unwrap();
        let mut login = request("GET", "/api/sessions/minha-sessao/navegador");
        login.extensions_mut().insert(crate::login_guests::gate::Login { token: "t".into(), guest: crate::login_guests::store::Guest {
            id: "g".into(), name: "convidado".into(), root: "/x".into(), sees_owner: false, owner_sees: false, asks_approval: false } });
        app.clone().oneshot(login).await.unwrap();
        let mut invited = request("GET", "/api/sessions/minha-sessao/navegador");
        invited.extensions_mut().insert(crate::share::caller::Caller::Guest(Arc::new(crate::share::caller::GuestGrant {
            token: "t".into(), token_hash: "h".into(), sessions: Default::default(), pair_roots: Vec::new(), invite: true })));
        app.clone().oneshot(invited).await.unwrap();
        let mut stranger = request("GET", "/api/sessions/minha-sessao/navegador");
        stranger.extensions_mut().insert(crate::routes::NotOwner::seen_for_test());
        app.clone().oneshot(stranger).await.unwrap();
        let telemetry = st.telemetry.as_ref().unwrap();
        assert_eq!(counted(telemetry, Event::FeatureUsed, "feature"), [("session.browser".to_owned(), 2)]);
        assert!(telemetry.counters().iter().all(|c| c.dims.values().all(|v| !v.contains("minha-sessao"))), "nome de sessão nunca sai");
    }

    #[test]
    fn telemetry_upload_counts_only_successful_owner_posts() {
        use crate::share::caller::{Caller, GuestGrant};

        let home = tempfile::tempdir().unwrap();
        let st = test_state(home.path(), true);
        let owner = Caller::Owner;
        let guest = Caller::Guest(Arc::new(GuestGrant {
            token: "t".into(), token_hash: "h".into(), sessions: Default::default(), pair_roots: Vec::new(), invite: true,
        }));
        let mut synthetic = request("POST", "/api/sessions/x/upload");
        synthetic.extensions_mut().insert(NoTelemetry);
        for (req, caller, status) in [
            (request("POST", "/api/sessions/x/upload"), Some(&owner), StatusCode::CREATED),
            (request("POST", "/api/sessions/x/upload?audio_only=1"), Some(&owner), StatusCode::CREATED),
            (request("POST", "/api/sessions/x/upload?audio_only=true"), Some(&owner), StatusCode::OK),
            (request("POST", "/api/sessions/x/upload"), Some(&owner), StatusCode::BAD_REQUEST),
            (request("POST", "/api/sessions/x/upload"), Some(&guest), StatusCode::OK),
            (request("POST", "/api/sessions/x/upload"), None, StatusCode::OK),
            (request("GET", "/api/sessions/x/upload-media"), Some(&owner), StatusCode::OK),
            (synthetic, Some(&owner), StatusCode::OK),
        ] {
            count_upload(&st, upload_epoch(&st, &req, caller), status);
        }
        assert_eq!(counted(st.telemetry.as_ref().unwrap(), Event::FeatureUsed, "feature"), [("session.upload".to_owned(), 1)]);
    }

    /// Cada (método, modelo) de `FEATURE_ROUTES` casa uma rota do roteador real com esse `MatchedPath`, e o
    /// método está na tabela das rotas do Rust. A sonda responde antes dos handlers: nada roda.
    #[tokio::test]
    async fn telemetry_every_feature_route_is_registered() {
        let home = tempfile::tempdir().unwrap();
        let probe = axum::middleware::from_fn(|req: Request, _: Next| async move {
            req.extensions().get::<MatchedPath>().map_or_else(String::new, |path| path.as_str().to_owned())
        });
        // Convite e par externo só montam com o `shares.json`; sem ele as rotas do par não existem.
        let mut st = test_app_state(home.path(), false);
        let dirs = crate::list::discover_other::Dirs { home: home.path().into(), claude: home.path().join(".claude"),
            codex_home: home.path().join(".codex"), pi_sessions: home.path().join("pi"), omp_config: home.path().join("omp"),
            omp_agent: home.path().join("omp/agent"), kimi_home: home.path().join("kimi") };
        st.share = crate::share::from_env(Some(home.path().join("shares.json")), Some(&dirs), "missing-test-mux".into(), None);
        let app = crate::routes::router(Arc::new(st)).layer(probe);
        for (method, template, _) in hangar_telemetry::events::FEATURE_ROUTES {
            let path: String = template.split('/').map(|part| if part.starts_with('{') { "x" } else { part }).collect::<Vec<_>>().join("/");
            let response = app.clone().oneshot(request(method, &path)).await.unwrap();
            let matched = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(String::from_utf8_lossy(&matched), *template, "{method} {template} fora do roteador");
            let method = axum::http::Method::from_bytes(method.as_bytes()).unwrap();
            assert!(crate::owned_routes::rust_route(&method, &path), "{method} {template} fora da tabela das rotas do Rust");
        }
    }

    #[tokio::test]
    async fn telemetry_action_failure_carries_its_cause_and_the_machine() {
        let home = tempfile::tempdir().unwrap();
        let local_appdata = home.path().join("local-app-data");
        let mut st = test_app_state(home.path(), true);
        st.accounts.env = crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.path().to_string_lossy()),
            ("LOCALAPPDATA", local_appdata.to_string_lossy()),
        ]);
        let log_dir = if cfg!(windows) { local_appdata.join("hangar") } else { home.path().join(".hangar") };
        let base = log_dir.join("logs").join("diario");
        let period = st.counting().and_then(Telemetry::collection).expect("coleta ligada");
        record_action(&st, period.clone(), OwnerAction::Mcp, "browser", "dispatch", Some("tool_failed"), Some("unknown_verb"),
            Some("minha-sessao"), Duration::from_millis(5)).await;
        record_action(&st, period, OwnerAction::Mcp, "browser", "dispatch", None, None, Some("minha-sessao"), Duration::ZERO).await;
        let rows = crate::diag::test_support::rows(&base);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let failed = rows.iter().find(|row| row["nivel"] == "erro").unwrap();
        assert_eq!(failed["causa"], "unknown_verb");
        assert!(failed["ctx"]["up"].is_string(), "{failed}");
        assert!(rows.iter().find(|row| row["nivel"] == "ok").unwrap().get("ctx").is_none(), "sucesso não leva retrato");
        assert!(!serde_json::to_string(&rows).unwrap().contains("minha-sessao"), "nome de sessão nunca sai");
    }

    #[test]
    fn telemetry_turn_lasts_from_working_to_idle() {
        let event = |sid: &str, state: &str, ts: f64| TurnEvent { sid: sid.into(), state: state.into(), ts };
        let mut clock = TurnClock::default();
        assert_eq!(clock.on(&event("a", "idle", 1.0), || Some(1)), None, "fim sem começo não conta");
        assert_eq!(clock.on(&event("a", "working", 10.0), || Some(100)), None);
        assert_eq!(clock.on(&event("a", "awaiting_input", 11.0), || Some(150)), None);
        assert_eq!(clock.on(&event("a", "working", 12.0), || Some(200)), None, "o mesmo turno segue do primeiro");
        assert_eq!(clock.on(&event("a", "idle", 12.5), || None), Some(Turn { started: 10.0, ended: 12.5, offset: Some(100) }),
            "o transcript conta de onde estava no primeiro working");
        assert_eq!(clock.on(&event("a", "idle", 13.0), || None), None, "um fim por turno");
    }

    fn turn_row(engine: bool) -> TurnRow {
        TurnRow { name: "s".into(), provider: Provider::Claude, surface: Surface::Terminal, engine, model: Some("opus".into()),
            effort: Some("high".into()), tier: None, jsonl: None, transcript: None }
    }

    fn dim(dims: &Dims, key: &str) -> String { dims.clone().into_wire()[key].clone() }

    #[test]
    fn telemetry_turn_carries_what_the_answer_used() {
        use hangar_transcript::turn_facts::{TurnFacts, TurnOutcome, TurnTokens};
        let facts = TurnFacts { model: Some("claude-sonnet-5-5".into()), effort: Some("max".into()), tier: Some("fast".into()),
            permission: Some("bypassPermissions".into()), plan: Some(false), outcome: TurnOutcome::Interrupted, subagents: true,
            tokens: TurnTokens { input: Some(12), cache_read: Some(2_000_000), cache_write: None, output: Some(0), reasoning: None } };
        let (dims, tokens) = turn_dims(Dims::new(), &turn_row(false), Some(&facts), Duration::from_secs(95));
        let want = [("provider", "claude"), ("surface", "terminal"), ("model", "sonnet-5-5"), ("effort", "max"), ("tier", "fast"),
            ("permission", "bypass_permissions"), ("plan", "false"), ("outcome", "interrupted"), ("subagents", "true"), ("length", "lt2m")];
        for (key, value) in want { assert_eq!(dim(&dims, key), value, "{key}"); }
        let bands: Vec<(String, String)> = tokens.iter().map(|d| (dim(d, "kind"), dim(d, "band"))).collect();
        assert_eq!(bands, [("input", "lt1k"), ("cache_read", "lt10m"), ("cache_write", "unavailable"), ("output", "0"), ("reasoning", "unavailable")]
            .map(|(k, b)| (k.to_owned(), b.to_owned())), "ausente sai unavailable, zero sai 0");
        assert!(tokens.iter().all(|d| dim(d, "model") == "sonnet-5-5"));
    }

    #[test]
    fn telemetry_turn_without_transcript_says_unavailable_and_engine_never_names_itself() {
        let (dims, tokens) = turn_dims(Dims::new(), &turn_row(false), None, Duration::from_secs(5));
        assert_eq!((dim(&dims, "model"), dim(&dims, "effort")), ("opus".to_owned(), "high".to_owned()), "a lista ainda diz modelo e esforço");
        for key in ["tier", "permission", "plan", "outcome", "subagents"] { assert_eq!(dim(&dims, key), "unavailable", "{key}"); }
        assert!(tokens.iter().all(|d| dim(d, "band") == "unavailable"));
        let facts = hangar_transcript::turn_facts::TurnFacts { model: Some("claude-opus-5-5/gpt-6.2-sol".into()), ..Default::default() };
        let (dims, tokens) = turn_dims(Dims::new(), &turn_row(true), Some(&facts), Duration::from_secs(5));
        assert_eq!(dim(&dims, "model"), "engine");
        assert!(tokens.iter().all(|d| dim(d, "model") == "engine"));
    }

    /// Causa do `turn_finished` sumido: o filtro da opção B descartava o contador porque o turno não provava
    /// horário. Só o que começou nesta vida e nesta coleta e acabou agora conta.
    #[test]
    fn telemetry_turn_counts_only_when_it_proves_its_time() {
        let (now, since, life) = (10_000.0, 9_000.0, 9_500.0);
        assert!(turn_counts(9_600.0, 9_990.0, now, since, life));
        assert!(!turn_counts(8_900.0, 9_990.0, now, since, life), "começou antes da coleta");
        assert!(!turn_counts(9_400.0, 9_990.0, now, since, life), "começou na vida anterior (marca relida na subida)");
        assert!(!turn_counts(9_600.0, 9_700.0, now, since, life), "fim visto muito depois: marca velha");
        assert!(!turn_counts(9_600.0, 10_100.0, now, since, life), "fim no futuro");
        assert!(turn_counts(9_600.0, 10_003.0, now, since, life), "relógio torto por poucos segundos passa");
    }

    #[test]
    fn telemetry_only_owner_sessions_are_in_the_turn_clock() {
        installed_for_test();
        assert!(!speed_knows("turno-de-fora"));
        speed_touch("turno-do-dono", Provider::Codex, Surface::Headless, None, "oi");
        assert!(speed_knows("turno-do-dono"), "mensagem do dono põe a sessão no relógio");
    }

    /// O relógio da telemetria nos testes do `memory_use`: começa em `start` e anda por `set`.
    fn memory_use_clock(home: &std::path::Path, start: &str) -> (Arc<Telemetry>, Arc<std::sync::atomic::AtomicI64>) {
        use std::sync::atomic::{AtomicI64, Ordering};
        let at = Arc::new(AtomicI64::new(chrono::DateTime::parse_from_rfc3339(start).unwrap().timestamp()));
        let now = at.clone();
        let telemetry = Arc::new(Telemetry::for_test(home, Arc::new(move || chrono::DateTime::from_timestamp(now.load(Ordering::SeqCst), 0).unwrap())));
        telemetry.set_consent(true).unwrap();
        (telemetry, at)
    }

    /// Meio-dia no fuso da máquina: o arquivo de uso é por dia local.
    fn memory_use_local_noon(date: &str) -> i64 {
        use chrono::TimeZone;
        let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap().and_hms_opt(12, 0, 0).unwrap();
        chrono::Local.from_local_datetime(&day).earliest().unwrap().timestamp()
    }

    fn memory_use_event(at: i64, provider: &str, action: hangar_memory::usage::Action, result: hangar_memory::usage::Outcome,
        layer: hangar_memory::layer::Layer, ids: &[&str]) -> hangar_memory::usage::Event {
        hangar_memory::usage::Event {
            at, project: "projeto-secreto-do-dono".into(), provider: provider.into(), action, result, layer,
            note_ids: ids.iter().map(|id| (*id).to_owned()).collect(), hits: u32::try_from(ids.len()).unwrap(),
            label: Some("senha do banco".into()),
        }
    }

    fn memory_use_rows(telemetry: &Telemetry) -> Vec<(Vec<(String, String)>, u64)> {
        let mut rows: Vec<_> = telemetry.counters().into_iter().filter(|c| c.event == Event::MemoryUse.as_str())
            .map(|c| (c.dims.into_iter().collect::<Vec<_>>(), c.count)).collect();
        rows.sort();
        rows
    }

    #[test]
    fn memory_use_day_with_twelve_empty_searches_goes_out_as_one_banded_line() {
        use hangar_memory::layer::Layer;
        use hangar_memory::usage::{self, Action, Outcome, OWNER};
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("memory");
        let (telemetry, clock) = memory_use_clock(home.path(), "2026-11-25T12:00:00Z");
        let at = memory_use_local_noon("2026-11-27");
        for _ in 0..12 { usage::record(&root, &memory_use_event(at, "claude", Action::Search, Outcome::Empty, Layer::Project, &[])).unwrap(); }
        for _ in 0..5 { usage::record(&root, &memory_use_event(at, OWNER, Action::Search, Outcome::Hit, Layer::Personal, &["pessoal:x"])).unwrap(); }
        usage::record(&root, &memory_use_event(at, "codex", Action::Import, Outcome::Hit, Layer::Project, &["nota-importada"])).unwrap();
        usage::record(&root, &memory_use_event(at, "meu-motor", Action::Read, Outcome::Hit, Layer::Personal, &["pessoal:regra"])).unwrap();

        let now = "2026-11-28T12:00:00Z";
        clock.store(chrono::DateTime::parse_from_rfc3339(now).unwrap().timestamp(), std::sync::atomic::Ordering::SeqCst);
        let now = chrono::DateTime::parse_from_rfc3339(now).unwrap().to_utc();
        assert_eq!(memory_use_snapshot(&telemetry, &root, now), Ok(true));

        let row = |provider: &str, action: &str, result: &str, layer: &str, band: &str| {
            let mut dims: Vec<(String, String)> = [("action", action), ("band", band), ("layer", layer), ("provider", provider), ("result", result)]
                .into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
            dims.sort();
            (dims, 1)
        };
        // O dono (5 buscas) e a importação não saem; provedor fora da lista sai `other`.
        assert_eq!(memory_use_rows(&telemetry), vec![
            row("other", "read", "hit", "pessoal", "lt10"),
            row("claude", "search", "empty", "projeto", "lt100"),
        ]);
        assert_eq!(counted(&telemetry, Event::MemoryUse, "band").iter().filter(|(band, _)| band == "lt100").count(), 1);

        assert_eq!(memory_use_snapshot(&telemetry, &root, now), Ok(true));
        assert_eq!(memory_use_rows(&telemetry).len(), 2, "o mesmo dia não sai duas vezes");
    }

    #[test]
    fn memory_use_has_no_free_field() {
        use hangar_memory::layer::Layer;
        use hangar_memory::usage::{self, Action, Outcome};
        use hangar_telemetry::events::{MemoryAction, MemoryBand, MemoryLayer, MemoryResult};
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("memory");
        let (telemetry, clock) = memory_use_clock(home.path(), "2026-11-25T12:00:00Z");
        let at = memory_use_local_noon("2026-11-27");
        for (provider, action, layer) in [("codex", Action::Save, Layer::Knowledge), ("pi", Action::Recall, Layer::Project),
            ("kimi", Action::Brief, Layer::Project), ("claude", Action::Forget, Layer::Personal)] {
            usage::record(&root, &memory_use_event(at, provider, action, Outcome::Hit, layer, &["conhecimento:rust/nota-privada"])).unwrap();
        }
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-28T12:00:00Z").unwrap().to_utc();
        clock.store(now.timestamp(), std::sync::atomic::Ordering::SeqCst);
        assert_eq!(memory_use_snapshot(&telemetry, &root, now), Ok(true));

        let counters: Vec<_> = telemetry.counters().into_iter().filter(|c| c.event == Event::MemoryUse.as_str()).collect();
        assert_eq!(counters.len(), 4);
        let closed = |key: &str, value: &str| match key {
            "provider" => Provider::parse(value).is_some(),
            "action" => MemoryAction::parse(value).is_some(),
            "result" => MemoryResult::parse(value).is_some(),
            "layer" => MemoryLayer::parse(value).is_some(),
            "band" => MemoryBand::parse(value).is_some(),
            _ => false,
        };
        for counter in &counters {
            assert_eq!(counter.count, 1, "o número exato nunca sai");
            assert_eq!(counter.dims.len(), 5, "{:?}", counter.dims);
            assert!(counter.dims.iter().all(|(key, value)| closed(key, value)), "campo fora das listas: {:?}", counter.dims);
        }
        let wire = format!("{counters:?}");
        for private in ["projeto-secreto", "senha", "nota-privada", "rust"] {
            assert!(!wire.contains(private), "{private} vazou: {wire}");
        }
    }

    #[test]
    fn memory_use_day_that_began_before_the_collection_goes_out_empty() {
        use hangar_memory::layer::Layer;
        use hangar_memory::usage::{self, Action, Outcome};
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("memory");
        // Aceite no fim do dia 27 UTC: no fuso da máquina já é dia 27 ou depois, em qualquer fuso.
        let (telemetry, clock) = memory_use_clock(home.path(), "2026-11-27T23:00:00Z");
        let at = memory_use_local_noon("2026-11-27");
        usage::record(&root, &memory_use_event(at, "claude", Action::Search, Outcome::Empty, Layer::Project, &[])).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-28T12:00:00Z").unwrap().to_utc();
        clock.store(now.timestamp(), std::sync::atomic::Ordering::SeqCst);
        assert_eq!(memory_use_snapshot(&telemetry, &root, now), Ok(true), "o dia fica feito, só com a marca");
        assert!(memory_use_rows(&telemetry).is_empty(), "uso de antes do aceite não sai");
    }
}
