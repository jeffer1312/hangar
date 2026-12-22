//! Custos e cotação para o dono. Falha do Rust é 503 com código, nunca repasse ao Python.

use crate::costs::collect::{CollectError, Ready};
use crate::costs::index::IndexError;
use crate::costs::py::LocalTs;
use crate::costs::{CacheKey, codex, report_costs, report_uso, session_cost, week};
use crate::costs_failure::FailureReason;
use crate::routes::{AppState, cors, gate, maybe_gzip, maybe_gzip_async, pass, refuse_without_python, route_failed};
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

pub(crate) fn warming(read: usize, total: usize) -> Response {
    (
        StatusCode::ACCEPTED,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({"aquecendo":true, "lidos":read, "total":total}).to_string(),
    )
        .into_response()
}

async fn response(headers: &HeaderMap, body: Vec<u8>) -> Response {
    let mut response = Response::new(Body::empty());
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let body = maybe_gzip_async(headers, response.headers_mut(), body).await;
    *response.body_mut() = Body::from(body);
    cors(headers, response.headers_mut());
    response
}

fn dimension_finite(bucket: &report_costs::DimBucket) -> bool {
    [
        bucket.cost,
        bucket.cost_input,
        bucket.cost_output,
        bucket.cost_cache_write,
        bucket.cost_cache_read,
        bucket.custo_regravado,
    ]
    .iter()
    .all(|value| value.is_finite())
}

fn costs_finite(report: &report_costs::CostReport) -> bool {
    dimension_finite(&report.totals)
        && [
            &report.by_day,
            &report.by_provider,
            &report.by_source,
            &report.by_project,
            &report.by_model,
        ]
        .iter()
        .all(|buckets| buckets.iter().all(dimension_finite))
        && report.anterior.as_ref().is_none_or(dimension_finite)
        && report.by_kind.iter().all(|bucket| bucket.cost.is_finite())
        && report.rates.iter().all(|rate| {
            [rate.input, rate.output, rate.cache_read, rate.cache_write]
                .iter()
                .all(|value| value.is_finite())
        })
        && report.combos.iter().all(|row| {
            [
                row.custo_sem_cache,
                row.equivalente_cobrado,
                row.cost,
                row.cost_input,
                row.cost_output,
                row.cost_cache_write,
                row.cost_cache_read,
                row.custo_regravado,
            ]
            .iter()
            .all(|value| value.is_finite())
        })
        && report
            .sessoes
            .iter()
            .all(|row| row.cost.is_finite() && row.custo_regravado.is_finite())
        && report.custo_sem_cache.is_finite()
        && report.usd_brl.is_none_or(f64::is_finite)
}

fn summary_finite(report: &report_costs::SummaryReport) -> bool {
    dimension_finite(&report.totals)
        && [&report.by_day, &report.by_source, &report.by_project, &report.by_model]
            .iter()
            .all(|buckets| buckets.iter().all(dimension_finite))
        && report.anterior.as_ref().is_none_or(dimension_finite)
        && report.usd_brl.is_none_or(f64::is_finite)
}

fn usage_finite(report: &report_uso::UsoReport) -> bool {
    let valid = |bucket: &report_uso::UsoBucket| {
        [
            bucket.cost,
            bucket.cost_input,
            bucket.cost_output,
            bucket.cost_cache_write,
            bucket.cost_cache_read,
        ]
        .iter()
        .all(|value| value.is_finite())
    };
    valid(&report.totals)
        && [
            &report.by_skill,
            &report.by_tool,
            &report.by_bash,
            &report.by_mcp,
            &report.by_agente,
            &report.by_contexto,
            &report.by_plugin,
            &report.by_imagem,
            &report.by_area,
            &report.by_area_dia,
            &report.by_conta,
            &report.by_projeto,
            &report.by_modelo,
            &report.by_day,
        ]
        .iter()
        .all(|buckets| buckets.iter().all(valid))
        && report.usd_brl.is_none_or(f64::is_finite)
}

fn error_reason(error: &CollectError) -> FailureReason {
    match error {
        CollectError::NoScopes => FailureReason::NoScopes,
        CollectError::Index(IndexError::NoDisk) => FailureReason::NoDisk,
        CollectError::Index(IndexError::ReaderPanic) => FailureReason::ReaderPanic,
        CollectError::Index(IndexError::Sqlite(_)) => FailureReason::Sqlite,
    }
}

enum Prepared {
    Warming(usize, usize),
    Body(Vec<u8>),
    Missing(&'static str),
}

/// Uma tentativa só: quem repete é o usuário (o coletor refaz a varredura que falhou atrás).
async fn finish(
    state: &AppState,
    request: Request,
    // Nome da sessão no custo avulso; nas outras, a rota: o diário separa uma da outra.
    session: &str,
    result: Result<Prepared, FailureReason>,
) -> Response {
    match result {
        Ok(Prepared::Body(body)) => response(request.headers(), body).await,
        Ok(Prepared::Warming(read, total)) => {
            let mut result = warming(read, total);
            cors(request.headers(), result.headers_mut());
            result
        }
        Ok(Prepared::Missing(message)) => session_not_found(request.headers(), message),
        Err(reason) => {
            tracing::warn!(route = %request.uri().path(), code = reason.code(), "custos no Rust falharam");
            route_failed(state, request.headers(), "rust.costs_failed", session, reason.code(), reason.message())
        }
    }
}

/// A última varredura pulou uma pasta que não leu (linhas dela mantidas): a resposta sai, e o
/// diário fica sabendo, com a causa no código.
fn report_unread(state: &AppState, route: &str) {
    if let Some(code) = state.costs.unread_issue() {
        state.diag.report("rust.costs_dir_unread", route, &code, "pasta ilegível na leitura de custos; linhas anteriores mantidas");
    }
}

async fn blocking<F>(work: F) -> Result<Prepared, FailureReason>
where
    F: FnOnce() -> Result<Prepared, FailureReason> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| FailureReason::WorkerJoin)?
}

/// O período "desde a renovação" de uma conta: `period=renovacao` com `inicio` (segundos) e `identidade` (o login,
/// como no limite semanal). Sem os dois, o pedido vale como qualquer período desconhecido.
const RENEWAL: &str = "renovacao";

fn renewal(query: Option<&str>) -> Option<(f64, String)> {
    if crate::auth::query_param(query, "period").as_deref() != Some(RENEWAL) { return None; }
    let start = crate::auth::query_param(query, "inicio")?.parse::<f64>().ok().filter(|s| (0.0..=4.0e9).contains(s))?;
    Some((start, crate::auth::query_param(query, "identidade").filter(|id| !id.is_empty())?))
}

/// O período pedido; um desconhecido (ou nenhum) é o relatório inteiro.
fn period_of(query: Option<&str>) -> (String, Option<(f64, String)>) {
    if let Some(renewal) = renewal(query) { return (RENEWAL.into(), Some(renewal)); }
    let period = crate::auth::query_param(query, "period")
        .filter(|p| p == "all" || report_costs::PERIODS.iter().any(|(key, _)| p == key))
        .unwrap_or_else(|| "all".into());
    (period, None)
}

fn renewal_applied(start: f64, identity: &str) -> report_costs::Applied {
    report_costs::Applied { period: RENEWAL.into(), inicio: Some(start), identidade: Some(identity.into()) }
}

/// A conta é traduzida nesta máquina para as chaves de provedor dela, como no limite semanal. O relatório é só dela: com
/// uma pasta do Codex que pode ser sua e não se leu, ele sairia a menos sem avisar.
fn renewal_keys(state: &AppState, identity: &str) -> Result<Vec<String>, FailureReason> {
    let logins = codex_logins(state)?;
    if !identity.starts_with("anthropic:") && !logins.unread.is_empty() { return Err(FailureReason::Accounts); }
    Ok(logins.local_keys(identity))
}

/// Um dia antes do instante: o `dia` do índice só serve de pré-filtro, o corte fino é pelo minuto.
fn renewal_since(start: f64) -> String {
    LocalTs(week::from_micros(start) - 86_400_000_000).day()
}

pub async fn costs(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    request: Request,
) -> Response {
    let (forward, owner) = match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if request.method() != Method::GET {
        return pass(&state, request, &forward).await;
    }
    if !owner {
        return refuse_without_python(&state, peer, request, None).await;
    }
    let query = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes()).into_owned().collect();
    let fresh = match crate::query::bool_param(&query, "fresco") {
        Ok(value) => value,
        Err(mut response) => {
            crate::http_cors::apply(request.headers(), &mut response);
            return *response;
        }
    };
    let (period, renewal) = period_of(request.uri().query());
    // Outro valor (ou nenhum) é o relatório inteiro: cliente antigo e servidor antigo seguem iguais.
    let summary = crate::auth::query_param(request.uri().query(), "view").as_deref() == Some("summary");
    let worker = state.clone();
    let result = blocking(move || {
        match worker.costs.prepare_blocking(fresh).map_err(|error| error_reason(&error))? {
            Ready::Warming { read, total } => return Ok(Prepared::Warming(read, total)),
            Ready::Go => {}
        }
        let now = LocalTs(chrono::Utc::now().timestamp_micros());
        let labels = worker.costs.labels_key();
        // As chaves entram na chave do cache: a pasta do Codex pode trocar de login sem mudar o índice.
        let keys = renewal.as_ref().map(|(_, identity)| renewal_keys(&worker, identity)).transpose()?;
        let mut route = vec![if summary { "costs-summary" } else { "costs" }.into(), period.clone(), now.day()];
        if let (Some((start, identity)), Some(keys)) = (&renewal, &keys) { route.extend([start.to_string(), identity.clone(), keys.join(",")]); }
        let key = CacheKey {
            data_version: worker.costs.data_version(),
            pricing_generation: worker.costs.pricing().generation(),
            area_signature: worker.costs.areas().signature().into(),
            labels: labels.clone(),
            route,
        };
        let read = || match (&renewal, &keys) {
            (Some((start, _)), Some(keys)) => {
                let rows = worker.costs.read_costs(Some(&renewal_since(*start))).map_err(|error| error_reason(&error))?;
                Ok(week::since(rows, keys, *start))
            }
            _ => worker.costs.read_costs(report_costs::since(&period, now).as_deref()).map_err(|error| error_reason(&error)),
        };
        let applied = renewal.as_ref().map(|(start, identity)| renewal_applied(*start, identity));
        if summary {
            let report = match worker.reports.get::<report_costs::SummaryReport>(&key) {
                Some(report) => report,
                None => {
                    let rows = read()?;
                    let report = Arc::new(report_costs::build_summary(rows, &period, now, &worker.costs.pricing()));
                    worker.reports.insert(key, report.clone());
                    report
                }
            };
            let mut report = (*report).clone();
            report.usd_brl = worker.fx.usd_brl();
            if applied.is_some() { report.applied = applied; }
            if !summary_finite(&report) {
                return Err(FailureReason::NonFinite);
            }
            return serde_json::to_vec(&report).map(Prepared::Body).map_err(|_| FailureReason::Json);
        }
        let report = match worker.reports.get::<report_costs::CostReport>(&key) {
            Some(report) => report,
            None => {
                // Ler usa Pricing internamente: só adquirir a tarifa depois da leitura.
                let rows = read()?;
                let report = Arc::new(report_costs::build(rows, &period, now, &worker.costs.pricing(), &|key| {
                    labels.iter().find(|(name, _)| name == key).map(|(_, label)| label.clone())
                }));
                worker.reports.insert(key, report.clone());
                report
            }
        };
        let mut report = (*report).clone();
        report.usd_brl = worker.fx.usd_brl();
        if applied.is_some() { report.applied = applied; }
        if !costs_finite(&report) {
            return Err(FailureReason::NonFinite);
        }
        serde_json::to_vec(&report).map(Prepared::Body).map_err(|_| FailureReason::Json)
    })
    .await;
    report_unread(&state, "costs");
    finish(&state, request, "costs", result).await
}

/// O pedido de uma máquina do dono: `c=<identidade>@<início em segundos>`, uma por conta.
fn week_asks(query: Option<&str>) -> Vec<(String, f64)> {
    form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "c")
        .filter_map(|(_, value)| value.rsplit_once('@').and_then(|(id, at)| Some((id.to_owned(), at.parse::<f64>().ok().filter(|s| s.is_finite())?))))
        .collect()
}

/// Um trecho de semana da comparação: `j=<identidade>@<início>@<fim>`, devolvido pela própria chave.
#[derive(Clone, Debug, PartialEq)]
struct Range { key: String, identity: String, start: f64, end: f64 }

impl Range {
    fn new(identity: &str, start: f64, end: f64) -> Self { Range { key: format!("{identity}@{start}@{end}"), identity: identity.to_owned(), start, end } }
}

fn range_asks(query: Option<&str>) -> Vec<Range> {
    form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "j")
        // Cada trecho é uma passada nas linhas: um pedido torto não prende a máquina.
        .take(256)
        .filter_map(|(_, value)| {
            let mut parts = value.rsplitn(3, '@');
            let end = parts.next()?.parse::<f64>().ok().filter(|s| s.is_finite())?;
            let start = parts.next()?.parse::<f64>().ok().filter(|s| s.is_finite())?;
            let identity = parts.next()?.to_owned();
            Some(Range { key: value.into_owned(), identity, start, end })
        })
        .collect()
}

/// O começo da semana atual e o de cada anterior: a semana anterior é a que renovou nos 7 dias antes do começo da
/// seguinte, pelo histórico; sem renovação guardada ali (máquina desligada), 7 dias antes.
fn week_starts(start: f64, known_resets: &[f64]) -> Vec<f64> {
    let mut starts = vec![start];
    for k in 1..=hangar_quota_history::PAST_WEEKS {
        let next = starts[k - 1];
        let reset = known_resets.iter().copied().filter(|r| *r <= next + 3600.0 && *r > next - week::WEEK_SECS).reduce(f64::max);
        starts.push(reset.unwrap_or(next) - week::WEEK_SECS);
    }
    starts
}

/// Os trechos de uma conta: a semana atual até agora e as anteriores até o mesmo ponto.
fn compare_ranges(identity: &str, starts: &[f64], now: f64) -> Vec<Range> {
    let elapsed = (now - starts[0]).max(0.0);
    starts.iter().map(|from| Range::new(identity, *from, from + elapsed)).collect()
}

/// As leituras da semana atual com a de agora no fim: ela pode ser a primeira depois de um reset dado.
fn with_reading(curve: &[(f64, f64)], read: f64, pct: f64) -> Vec<(f64, f64)> {
    curve.iter().copied().filter(|p| p.0 < read).chain([(read, pct)]).collect()
}

/// Um trecho do modo "limite das contas": a semana `k` da conta, da renovação até bater 100% (ou até o fim dela, ou agora).
#[derive(Clone, Debug, PartialEq)]
struct Limit { range: Range, hit: Option<f64>, pct: Option<f64> }

/// Cada semana da conta (a atual e as anteriores) até a primeira leitura em 100%. A hora vem do histórico, que nas
/// semanas renovadas guarda uma leitura por hora; sem leitura nenhuma a semana vai inteira e a % fica desconhecida.
/// Com reset dado no meio, a % soma o que foi gasto antes dele, como o uso do trecho, e o 100% que ele zerou não encerra a
/// semana. `current` são as leituras da atual; `curves[0]` não é usada.
fn limit_ranges(identity: &str, starts: &[f64], now: f64, current: &[(f64, f64)], curves: &[Vec<(f64, f64)>]) -> Vec<Limit> {
    starts.iter().enumerate().map(|(k, &from)| {
        let until = if k == 0 { now } else { from + week::WEEK_SECS };
        let curve = if k == 0 { current } else { curves.get(k).map(Vec::as_slice).unwrap_or_default() };
        let spent = hangar_quota_history::spent(curve);
        let since = hangar_quota_history::resets(curve).last().map_or(from, |r| r.0);
        let hit = curve.iter().position(|p| p.1 >= 100.0 && p.0 >= since && p.0 <= until);
        let end = hit.map_or(until, |i| curve[i].0);
        let pct = if let Some(i) = hit { Some(spent[i].1) }
            else if k == 0 { spent.last().map(|p| p.1) }
            // A última leitura só vale perto do fim: máquina desligada nos últimos dias deixaria a % baixa demais.
            else { hangar_quota_history::pct_at(&spent, from, end) };
        let hit = hit.map(|_| end);
        Limit { range: Range::new(identity, from, end), hit, pct }
    }).collect()
}

fn codex_logins(state: &AppState) -> Result<week::CodexLogins, FailureReason> {
    let homes = state.accounts.snapshot(crate::accounts::Provider::Codex).map_err(|_| FailureReason::Accounts)?.into_iter()
        .map(|account| { let home = crate::accounts::catalog::resolved(&account.home); (format!("codex:{}", home.display()), home) })
        .collect();
    Ok(week::CodexLogins::read(homes))
}

/// `Ready`: o gasto por identidade e o de cada trecho.
enum WeekLocal { Warming(usize, usize), Ready(Vec<(String, week::Spent)>, Vec<(String, week::Spent)>) }

/// O gasto desta máquina por identidade, cada uma a partir do próprio início, e o de cada trecho pedido. A pasta
/// do Codex em `logins.unread` fica fora da soma, e quem responde diz qual é.
fn week_local(state: &AppState, logins: &week::CodexLogins, asks: &[(String, f64)], ranges: &[Range]) -> Result<WeekLocal, FailureReason> {
    if let Ready::Warming { read, total } = state.costs.prepare_blocking(false).map_err(|error| error_reason(&error))? {
        return Ok(WeekLocal::Warming(read, total));
    }
    if !logins.unread.is_empty() {
        state.diag.report("rust.costs_week_login_unread", "costs_week", "codex_login_unread", "login do Codex ilegível: a pasta fica fora da soma do limite semanal");
    }
    let starts = asks.iter().map(|(_, start)| *start).chain(ranges.iter().map(|r| r.start));
    let Some(first) = starts.reduce(f64::min) else { return Ok(WeekLocal::Ready(Vec::new(), Vec::new())) };
    // Um dia antes: o `dia` do índice é o do fuso da máquina, e o filtro fino é pelo instante.
    let since = LocalTs(((first - 86400.0) * 1e6) as i64).day();
    let rows = state.costs.read_costs(Some(&since)).map_err(|error| error_reason(&error))?;
    let pricing = state.costs.pricing();
    let spent: Vec<_> = asks.iter()
        .map(|(id, start)| (id.clone(), week::spent(&rows, &logins.local_keys(id), *start, None, &pricing)))
        .collect();
    // A semana atual entra na comparação e no limite com o mesmo trecho: soma uma vez só.
    let mut done: std::collections::HashMap<&str, week::Spent> = std::collections::HashMap::new();
    let ranged: Vec<_> = ranges.iter().map(|r| {
        let s = *done.entry(r.key.as_str())
            .or_insert_with(|| week::spent(&rows, &logins.local_keys(&r.identity), r.start, Some(r.end), &pricing));
        (r.key.clone(), s)
    }).collect();
    if spent.iter().chain(&ranged).any(|(_, s)| !s.finite()) { return Err(FailureReason::NonFinite); }
    Ok(WeekLocal::Ready(spent, ranged))
}

/// `GET /api/costs/week/local`: o gasto desta máquina, pedido pela máquina que monta o limite semanal, e as pastas do
/// Codex que ficaram fora dele por login ilegível.
pub async fn week_machine(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    request: Request,
) -> Response {
    let (forward, owner) = match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if request.method() != Method::GET { return pass(&state, request, &forward).await; }
    if !owner { return refuse_without_python(&state, peer, request, None).await; }
    let (asks, ranges) = (week_asks(request.uri().query()), range_asks(request.uri().query()));
    let worker = state.clone();
    let result = blocking(move || {
        let logins = codex_logins(&worker)?;
        match week_local(&worker, &logins, &asks, &ranges)? {
            WeekLocal::Warming(read, total) => Ok(Prepared::Warming(read, total)),
            WeekLocal::Ready(spent, ranged) => {
                let map = |list: Vec<(String, week::Spent)>| list.into_iter()
                    .map(|(id, s)| (id, serde_json::to_value(s).unwrap_or_default())).collect::<serde_json::Map<_, _>>();
                Ok(Prepared::Body(serde_json::json!({"contas": map(spent), "janelas": map(ranged), "logins_ilegiveis": logins.unread}).to_string().into_bytes()))
            }
        }
    }).await;
    finish(&state, request, "costs_week_local", result).await
}

/// A máquina que a última ronda da frota viu desligada só ganha a chance de ter voltado: sem este prazo, ela seguraria o
/// cartão inteiro até o da conexão.
const OFFLINE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

fn known_offline(fleet: Option<&crate::fleet::FleetSnapshot>, id: &str) -> bool {
    fleet.is_some_and(|fleet| fleet.machines.iter().any(|m| !m.this_machine && m.id == id && !m.online))
}

/// `None` = a que estava desligada não respondeu a tempo.
async fn answer_in_time<T>(offline: bool, call: impl Future<Output = T>) -> Option<T> {
    if !offline { return Some(call.await); }
    tokio::time::timeout(OFFLINE_WAIT, call).await.ok()
}

fn decode_spent(value: Option<&serde_json::Value>) -> Option<week::Spent> {
    value.and_then(|v| serde_json::from_value::<week::Spent>(v.clone()).ok()).filter(week::Spent::finite)
}

/// Soma as contas que a outra máquina mandou e devolve as que faltaram.
fn add_accounts(spent: &mut [(String, week::Spent)], theirs: &serde_json::Value) -> Vec<String> {
    let mut missing = Vec::new();
    for (id, total) in spent {
        match decode_spent(theirs.get(id.as_str())) {
            Some(s) => total.add(&s),
            None => missing.push(id.clone()),
        }
    }
    missing
}

fn left_out(id: &str, label: &str) -> serde_json::Value {
    serde_json::json!({"id": id, "label": label, "provedor": "codex", "motivo": "login_ilegivel"})
}

/// As pastas que a outra máquina não leu, com o nome dela: o caminho sozinho pareceria desta.
fn left_out_there(machine: &str, body: &serde_json::Value) -> Vec<serde_json::Value> {
    body["logins_ilegiveis"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str)
        .map(|id| left_out(id, &format!("{id} ({machine})"))).collect()
}

/// `GET /api/costs/week`: cada conta com a janela de 7 dias lida aqui, com o uso desde a renovação nesta máquina e nas
/// outras do `peers.json`. Máquina que não respondeu fica fora da soma e vem em `maquinas` com o motivo; a que mandou só
/// parte das contas soma essa parte, vem como `falhou` e diz em `contas_fora` as que faltaram. O `contas_fora` de fora
/// são as pastas do Codex com login ilegível, daqui ou de outra máquina: as contas do ChatGPT somam sem o uso delas, e é
/// essa entrada que diz.
pub async fn week(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    request: Request,
) -> Response {
    let (forward, owner) = match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if request.method() != Method::GET { return pass(&state, request, &forward).await; }
    if !owner { return refuse_without_python(&state, peer, request, None).await; }
    let (quotas, _) = state.accounts.quotas_within(None, false, crate::accounts::quotas::CLIENT_DEADLINE, None).await;
    let quotas = match quotas {
        Ok(quotas) => quotas,
        Err(err) => {
            state.diag.report("rust.costs_week_failed", "costs_week", err.code, "cotas indisponíveis");
            return finish(&state, request, "costs_week", Err(FailureReason::Quotas)).await;
        }
    };
    let worker = state.clone();
    let local = tokio::task::spawn_blocking(move || {
        let home = worker.accounts.env.home.clone();
        let now = chrono::Utc::now().timestamp() as f64;
        let logins = codex_logins(&worker)?;
        let windows = week::windows(&quotas, now, |id| logins.quota_identity(id, &home));
        let left: Vec<_> = logins.unread.iter().map(|id| {
            let label = quotas.as_array().into_iter().flatten().find(|row| row["id"] == *id).and_then(|row| row["label"].as_str());
            left_out(id, label.unwrap_or(id))
        }).collect();
        let asks: Vec<_> = windows.iter().map(|w| (w.identity.clone(), w.start())).collect();
        // Sem histórico legível o gráfico fica só com a leitura atual; o resto do cartão continua certo.
        let history = hangar_quota_history::History::load(&hangar_quota_history::path(&worker.accounts.quota_path()))
            .inspect_err(|_| worker.diag.report("rust.costs_week_history_unread", "costs_week", "quota_history_unread", "histórico da cota semanal ilegível"))
            .ok();
        let starts: Vec<Vec<f64>> = windows.iter()
            .map(|w| week_starts(w.start(), &history.as_ref().map(|h| h.past_resets(&w.rows, w.reset_ts)).unwrap_or_default()))
            .collect();
        let ranges: Vec<Range> = windows.iter().zip(&starts).flat_map(|(w, s)| compare_ranges(&w.identity, s, now)).collect();
        // A semana atual e as anteriores, cada uma com a curva da própria janela.
        let series: Vec<Vec<Vec<(f64, f64)>>> = starts.iter().zip(&windows)
            .map(|(s, w)| s.iter().map(|from| history.as_ref().map(|h| h.series(&w.rows, from + week::WEEK_SECS)).unwrap_or_default()).collect())
            .collect();
        let current: Vec<Vec<(f64, f64)>> = windows.iter().zip(&series).map(|(w, curves)| with_reading(&curves[0], w.read_ts.unwrap_or(now), w.pct)).collect();
        let resets: Vec<_> = current.iter().map(|curve| hangar_quota_history::resets(curve)).collect();
        let limits: Vec<Limit> = windows.iter().zip(&starts).zip(series.iter().zip(&current))
            .flat_map(|((w, s), (curves, current))| limit_ranges(&w.identity, s, now, current, curves)).collect();
        let all: Vec<Range> = ranges.iter().cloned().chain(limits.iter().map(|l| l.range.clone())).collect();
        let local = week_local(&worker, &logins, &asks, &all)?;
        Ok((windows, series, resets, all, limits, local, left))
    }).await.map_err(|_| FailureReason::WorkerJoin).and_then(|r| r);
    let (windows, series, resets, ranges, limits, mut spent, mut ranged, mut left) = match local {
        Ok((_, _, _, _, _, WeekLocal::Warming(read, total), _)) => return finish(&state, request, "costs_week", Ok(Prepared::Warming(read, total))).await,
        Ok((windows, series, resets, ranges, limits, WeekLocal::Ready(spent, ranged), left)) => (windows, series, resets, ranges, limits, spent, ranged, left),
        Err(reason) => return finish(&state, request, "costs_week", Err(reason)).await,
    };
    let path = {
        let mut query = form_urlencoded::Serializer::new(String::from("/api/costs/week/local?"));
        for w in &windows { query.append_pair("c", &format!("{}@{}", w.identity, w.start())); }
        let mut asked = std::collections::HashSet::new();
        for r in ranges.iter().filter(|r| asked.insert(r.key.as_str())) { query.append_pair("j", &r.key); }
        query.finish()
    };
    let peers: Vec<String> = state.peers.enabled_ids().into_iter().filter(|id| *id != state.server_id).collect();
    let fleet = state.fleet.cached(&state.hangar_dir).await;
    let answers = futures_util::future::join_all(peers.iter().map(|id| {
        answer_in_time(known_offline(fleet.as_ref(), id), state.peers.call_status(id, reqwest::Method::GET, &path, None))
    })).await;
    let mut machines = vec![serde_json::json!({"id": state.server_id, "estado": "ok", "local": true})];
    // Máquina sem os trechos (versão antiga) entra no limite e fica fora da comparação, dos dois lados.
    let mut compare_out = Vec::new();
    for (id, answer) in peers.iter().zip(answers) {
        let mut missing = Vec::new();
        let status = match answer {
            None => "fora",
            Some(Ok((202, _))) => "aquecendo",
            Some(Ok((_, Some(body)))) => {
                missing = add_accounts(&mut spent, &body["contas"]);
                left.extend(left_out_there(id, &body));
                // Os trechos entram todos ou nenhum: a comparação põe uma semana ao lado da outra, com as mesmas máquinas.
                let theirs: Option<Vec<_>> = ranged.iter().map(|(key, _)| decode_spent(body["janelas"].get(key.as_str()))).collect();
                match theirs {
                    Some(theirs) if missing.is_empty() => ranged.iter_mut().zip(&theirs).for_each(|((_, total), t)| total.add(t)),
                    _ if missing.len() < spent.len() || spent.is_empty() => compare_out.push(id.clone()),
                    _ => {}
                }
                if missing.is_empty() { "ok" } else { "falhou" }
            }
            Some(Ok((_, None))) => "falhou",
            Some(Err(error)) if error.missing_route() => "sem_versao",
            Some(Err(error)) if error.is_transport() => "fora",
            Some(Err(_)) => "falhou",
        };
        let mut machine = serde_json::json!({"id": id, "estado": status});
        // Nenhuma conta veio: a máquina toda está fora, e o estado já diz.
        if !missing.is_empty() && missing.len() < spent.len() {
            let labels: Vec<&str> = windows.iter().filter(|w| missing.contains(&w.identity)).map(|w| w.label.as_str()).collect();
            machine["contas_fora"] = serde_json::json!(labels);
        }
        machines.push(machine);
    }
    let per_window = hangar_quota_history::PAST_WEEKS + 1;
    let (ranged, limit_used) = ranged.split_at(ranged.len() - limits.len());
    let contas: Vec<_> = windows.iter().zip(&spent).zip(series).enumerate().map(|(i, ((w, (_, s)), mut curves))| {
        let history = std::mem::take(&mut curves[0]);
        let weeks = &ranged[i * per_window..(i + 1) * per_window];
        let limit: Vec<_> = limits[i * per_window..(i + 1) * per_window].iter().zip(&limit_used[i * per_window..]).map(|(l, (_, used))| {
            serde_json::json!({"inicio_ts": l.range.start, "ate_ts": l.range.end, "bateu_ts": l.hit, "pct": l.pct, "uso": used})
        }).collect();
        let compare: Vec<_> = weeks.iter().zip(&ranges[i * per_window..]).zip(&curves).skip(1).map(|(((_, used), range), curve)| {
            let curve = hangar_quota_history::spent(curve);
            serde_json::json!({
                "inicio_ts": range.start, "ate_ts": range.end, "uso": used, "history": curve,
                "pct": hangar_quota_history::pct_at(&curve, range.start, range.end),
            })
        }).collect();
        serde_json::json!({
            "id": w.identity, "label": w.label, "provedor": w.provider, "pct": w.pct, "reset_ts": w.reset_ts,
            "inicio_ts": w.start(), "lido_ts": w.read_ts, "uso": s, "history": history,
            "resets": resets[i], "comparar": {"atual": weeks[0].1, "semanas": compare}, "limite": limit,
        })
    }).collect();
    let body = serde_json::json!({"contas": contas, "contas_fora": left, "maquinas": machines, "comparar_fora": compare_out, "usd_brl": state.fx.usd_brl()});
    finish(&state, request, "costs_week", Ok(Prepared::Body(body.to_string().into_bytes()))).await
}

pub async fn cotacao(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    request: Request,
) -> Response {
    let (forward, owner) = match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if request.method() != Method::GET {
        return pass(&state, request, &forward).await;
    }
    if !owner {
        return refuse_without_python(&state, peer, request, None).await;
    }
    let fx = state.fx.clone();
    let result = blocking(move || {
        let rate = fx.usd_brl();
        if rate.is_some_and(|value| !value.is_finite()) {
            return Err(FailureReason::NonFinite);
        }
        Ok(Prepared::Body(serde_json::json!({"usd_brl":rate}).to_string().into_bytes()))
    })
    .await;
    finish(&state, request, "cotacao", result).await
}

fn session_not_found(headers: &HeaderMap, message: &'static str) -> Response {
    let body = serde_json::json!({"detail":{"code":"erro_sessao_inexistente", "params":{}, "msg":message}});
    let mut response = Response::new(Body::empty());
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let body = maybe_gzip(headers, response.headers_mut(), body.to_string().into_bytes());
    *response.body_mut() = Body::from(body);
    cors(headers, response.headers_mut());
    *response.status_mut() = StatusCode::NOT_FOUND;
    response
}

pub async fn session_cost(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let (forward, who) = match crate::routes::who(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if request.method() != Method::GET {
        return pass(&state, request, &forward).await;
    }
    if !who.as_ref().is_some_and(|c| c.can(&name, request.method())) {
        return refuse_without_python(&state, peer, request, who.as_ref()).await;
    }
    let result = match state.info(&name).await {
        Err(_) => Err(FailureReason::InfoUnavailable),
        Ok(info) => {
            let other = info.as_ref().is_some_and(|info| !matches!(info.provider.as_str(), "codex" | "claude" | "claude-headless"));
            let info = info.filter(|_| !other);
            let codex = info.as_ref().is_none_or(|info| info.provider == "codex");
            // Motor: a tarifa da Anthropic não vale para o modelo do provedor; a lista e a statusline também o escondem.
            let engine = !codex && info.as_ref().is_some_and(|info| !info.session_key.is_empty()
                && crate::session_open::record::read(&state.accounts.env.home, &info.session_key).ok().flatten()
                    .is_some_and(|spec| matches!(spec.account, hangar_session_open_policy::Account::Engine { .. })));
            match info.and_then(|info| info.jsonl).filter(|path| !path.as_os_str().is_empty()) {
                None => Ok(Prepared::Missing(if other { "Session provider has no cost" } else if codex { "Codex session not found" } else { "Claude session not found" })),
                Some(transcript) => {
                    let worker = state.clone();
                    blocking(move || {
                        let path = match std::fs::canonicalize(&transcript) {
                            Ok(path) => path,
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                return Ok(Prepared::Missing(if codex { "Codex rollout not found" } else { "Claude transcript not found" }));
                            }
                            Err(_) => return Err(FailureReason::Io),
                        };
                        let cost = if engine {
                            session_cost::SessionCost { cost_usd: None, missing_models: Vec::new(), has_usage: false }
                        } else if codex {
                            let index = worker.costs.index().map_err(|error| error_reason(&error))?;
                            let rows = codex::try_session_rows(index, &path, worker.costs.areas())
                                .map_err(|error| error_reason(&CollectError::Index(error)))?;
                            // A sessão avulsa não inicia a coleta global; reler tarifas só depois do índice.
                            let mut pricing = worker.costs.pricing();
                            pricing.reload_if_changed();
                            session_cost::estimate(rows, &pricing)
                        } else {
                            // O caminho como a conta o dá: é o texto que a varredura grava.
                            session_cost::claude(&worker.costs, &transcript).map_err(|error| error_reason(&error))?
                        };
                        if cost.cost_usd.is_some_and(|value| !value.is_finite()) {
                            return Err(FailureReason::NonFinite);
                        }
                        serde_json::to_vec(&cost).map(Prepared::Body).map_err(|_| FailureReason::Json)
                    })
                    .await
                }
            }
        }
    };
    finish(&state, request, &name, result).await
}

fn usage_filters(query: Option<&str>) -> report_uso::UsoFilters {
    let mut filters = report_uso::UsoFilters::default();
    for (key, value) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        let values = match key.as_ref() {
            "conta" => &mut filters.conta,
            "projeto" => &mut filters.projeto,
            "modelo" => &mut filters.modelo,
            "plugin" => &mut filters.plugin,
            _ => continue,
        };
        if !value.is_empty() {
            values.push(value.into_owned());
        }
    }
    filters.foco = crate::auth::query_param(query, "foco").filter(|f| !f.is_empty());
    filters
}

pub(crate) fn usage_path(raw: &str) -> bool {
    let path = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
    path == "/api/uso" || path.starts_with("/api/uso/")
}

pub async fn usage(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    request: Request,
) -> Response {
    let path = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8_lossy();
    let (_, https) = state.cfg.trusted.resolve(peer.ip(), request.headers());
    let decision = crate::http_contract::resolve(&[("/api/uso", "GET")], request.method().as_str(), &path);
    if let Some(mut response) = crate::http_route_response::response(&decision, request.method(), request.uri(), request.headers(), https, "") {
        crate::http_cors::apply(request.headers(), &mut response);
        return response;
    }
    if let Err(mut response) = crate::routes::owner_gate(&state, peer, &request).await {
        crate::http_cors::apply(request.headers(), &mut response);
        return response;
    }
    let query = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes()).into_owned().collect();
    let fresh = match crate::query::bool_param(&query, "fresco") {
        Ok(value) => value,
        Err(mut response) => {
            crate::http_cors::apply(request.headers(), &mut response);
            return *response;
        }
    };
    let (period, renewal) = period_of(request.uri().query());
    let mut filters = usage_filters(request.uri().query());
    let worker = state.clone();
    let result = blocking(move || {
        match worker.costs.prepare_blocking(fresh).map_err(|error| error_reason(&error))? {
            Ready::Warming { read, total } => return Ok(Prepared::Warming(read, total)),
            Ready::Go => {}
        }
        let now = LocalTs(chrono::Utc::now().timestamp_micros());
        let repo = worker.costs.repo().filter(|p| !p.as_os_str().is_empty()).ok_or(FailureReason::NoScopes)?;
        let labels = worker.costs.labels_key();
        let data_version = worker.costs.data_version();
        let origins = worker.skill_origins(&repo);
        let (origins_generation, origins_map) = origins.recent();
        let mut since = report_costs::PERIODS.iter().find(|(p, _)| *p == period)
            .map(|(_, n)| LocalTs(now.0 - (n - 1) * 86_400_000_000).day());
        if let Some((start, identity)) = &renewal {
            let keys = renewal_keys(&worker, identity)?;
            // Sem pasta da conta nesta máquina, a identidade crua não casa com conta nenhuma: relatório vazio, não o
            // de todas as contas, que um filtro vazio daria.
            filters.conta = if keys.is_empty() { vec![identity.clone()] } else { keys };
            filters.desde = Some(week::from_micros(*start));
            since = Some(renewal_since(*start));
        }
        let filter_key = serde_json::to_string(&serde_json::json!([
            ["conta", filters.conta], ["desde", filters.desde], ["foco", filters.foco], ["modelo", filters.modelo],
            ["plugin", filters.plugin], ["projeto", filters.projeto],
        ])).map_err(|_| FailureReason::Json)?;
        let route = vec!["uso".into(), period.clone(), now.day(),
            serde_json::to_string(&repo).map_err(|_| FailureReason::Json)?, origins_generation.to_string(), filter_key];
        let key = |pricing_generation| CacheKey {
            data_version, pricing_generation, area_signature: worker.costs.areas().signature().into(),
            labels: labels.clone(), route: route.clone(),
        };
        // A leitura trava Pricing: segurar a tarifa aqui travaria o próprio worker.
        let generation = worker.costs.pricing().generation();
        let report = match worker.reports.get::<report_uso::UsoReport>(&key(generation)) {
            Some(report) => report,
            None => {
                // A chave usa a geração da mesma tarifa que montou o relatório.
                let (generation, builder) = worker.costs.fold_usage(since.as_deref(),
                    |tokens, pricing| (pricing.generation(), report_uso::UsoBuilder::new(tokens, &period, now, &filters, Some(&origins_map), pricing)),
                    &mut |(_, builder): &mut (u64, report_uso::UsoBuilder), row, account, pricing| builder.push(row, account, pricing),
                ).map_err(|error| error_reason(&error))?;
                if worker.costs.repo().as_ref() != Some(&repo) { return Err(FailureReason::NoScopes); }
                let report = Arc::new(builder.finish(&|key| {
                    labels.iter().find(|(name, _)| name == key).map(|(_, label)| label.clone())
                }));
                worker.reports.insert(key(generation), report.clone()); report
            }
        };
        if worker.costs.repo().as_ref() != Some(&repo) { return Err(FailureReason::NoScopes); }
        let mut report = (*report).clone(); report.usd_brl = worker.fx.usd_brl();
        if let Some((start, identity)) = &renewal { report.applied = Some(renewal_applied(*start, identity)); }
        if !usage_finite(&report) { return Err(FailureReason::NonFinite); }
        serde_json::to_vec(&report).map(Prepared::Body).map_err(|_| FailureReason::Json)
    })
    .await;
    report_unread(&state, "uso");
    finish(&state, request, "uso", result).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_past_week_stops_at_the_same_point_and_the_key_comes_back_intact() {
        let ranges = compare_ranges("chatgpt:a@b", &week_starts(1000.0, &[]), 1000.0 + 3600.5);
        assert_eq!(ranges.len(), hangar_quota_history::PAST_WEEKS + 1);
        assert_eq!((ranges[1].start, ranges[1].end), (1000.0 - week::WEEK_SECS, 1000.0 - week::WEEK_SECS + 3600.5));
        let mut query = form_urlencoded::Serializer::new(String::new());
        for r in &ranges { query.append_pair("j", &r.key); }
        assert_eq!(range_asks(Some(&query.finish())), ranges, "identidade com @ e fração no fim voltam iguais");
    }

    #[test]
    fn each_week_of_the_limit_ends_at_the_first_reading_at_100() {
        let (start, w) = (10.0 * week::WEEK_SECS, week::WEEK_SECS);
        let now = start + 86400.0;
        let past = start - w;
        let curves = vec![
            vec![(start + 3600.0, 20.0)],
            vec![(past + 3600.0, 40.0), (past + 7200.0, 100.0), (past + 10800.0, 100.0)],
            vec![(start - w - 1800.0, 64.0)],
            vec![],
            vec![(start - 4.0 * w + 3600.0, 50.0)],
        ];
        let limits = limit_ranges("claude:/a", &week_starts(start, &[]), now, &with_reading(&curves[0], now, 35.0), &curves);
        assert_eq!(limits.len(), hangar_quota_history::PAST_WEEKS + 1);
        assert_eq!((limits[0].range.end, limits[0].hit, limits[0].pct), (now, None, Some(35.0)), "semana atual vai até agora, com a % lida agora");
        assert_eq!((limits[1].range.start, limits[1].range.end, limits[1].hit, limits[1].pct), (past, past + 7200.0, Some(past + 7200.0), Some(100.0)));
        assert_eq!((limits[2].range.end, limits[2].pct), (start - w, Some(64.0)), "não bateu: a semana inteira, com a última %");
        assert_eq!((limits[3].range.end, limits[3].pct), (start - 2.0 * w, None), "sem histórico: semana inteira e % desconhecida");
        assert_eq!(limits[4].pct, None, "a última leitura, dias antes do fim, não diz onde a semana terminou");
    }

    #[test]
    fn a_given_reset_adds_both_stretches_of_the_week() {
        let (start, w) = (10.0 * week::WEEK_SECS, week::WEEK_SECS);
        let past = start - w;
        let current = with_reading(&[(start + 60.0, 100.0), (start + 7200.0, 1.0)], start + 7200.0, 20.0);
        assert_eq!(current, vec![(start + 60.0, 100.0), (start + 7200.0, 20.0)], "a leitura de agora vale mais que a guardada no mesmo instante");
        let curves = vec![vec![], vec![(past + 60.0, 99.0), (past + 120.0, 0.0), (start - 60.0, 40.0)], vec![(past - w + 60.0, 98.0), (past - w + 120.0, 0.0), (past - w + 180.0, 100.0)]];
        let limits = limit_ranges("claude:/a", &week_starts(start, &[]), start + 86400.0, &current, &curves);
        assert_eq!((limits[0].hit, limits[0].range.end, limits[0].pct), (None, start + 86400.0, Some(120.0)), "o 100% zerado pelo reset não encerra a semana");
        assert_eq!((limits[1].hit, limits[1].pct), (None, Some(139.0)));
        assert_eq!((limits[2].hit, limits[2].pct), (Some(past - w + 180.0), Some(198.0)), "travou só depois do reset");
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_machine_already_seen_off_gets_the_short_wait() {
        let machine = |id: &str, online: bool, this_machine: bool| crate::fleet::FleetMachine { id: id.into(), online, this_machine, ..Default::default() };
        let fleet = crate::fleet::FleetSnapshot { machines: vec![machine("off", false, false), machine("on", true, false)], ..Default::default() };
        assert!(known_offline(Some(&fleet), "off"));
        assert!(!known_offline(Some(&fleet), "on") && !known_offline(Some(&fleet), "nova") && !known_offline(None, "off"));

        assert_eq!(answer_in_time(true, std::future::pending::<()>()).await, None);
        assert_eq!(answer_in_time(true, async { 1 }).await, Some(1), "voltou: entra na soma");
        let slow = async { tokio::time::sleep(OFFLINE_WAIT * 3).await; 2 };
        assert_eq!(answer_in_time(false, slow).await, Some(2), "lenta e ligada segue esperada");
    }

    #[test]
    fn the_accounts_a_machine_could_not_read_do_not_drop_the_others() {
        let mine = week::Spent { input: 1, ..Default::default() };
        let mut spent = vec![("anthropic:a".to_owned(), mine), ("chatgpt:b".to_owned(), mine)];
        let theirs = serde_json::json!({"anthropic:a": week::Spent { input: 10, ..Default::default() }});
        assert_eq!(add_accounts(&mut spent, &theirs), ["chatgpt:b"]);
        assert_eq!((spent[0].1.input, spent[1].1.input), (11, 1));
        assert_eq!(add_accounts(&mut spent, &serde_json::Value::Null).len(), 2);
    }

    #[test]
    fn a_login_unread_on_another_machine_is_named_with_that_machine() {
        let left = left_out_there("pc", &serde_json::json!({"contas": {}, "logins_ilegiveis": ["codex:/x"]}));
        assert_eq!(left.len(), 1);
        assert_eq!((left[0]["id"].as_str(), left[0]["motivo"].as_str()), (Some("codex:/x"), Some("login_ilegivel")));
        assert!(left[0]["label"].as_str().is_some_and(|label| label.contains("codex:/x") && label.contains("pc")));
        assert!(left_out_there("pc", &serde_json::json!({"contas": {}})).is_empty(), "versão que não manda a lista");
    }

    #[test]
    fn a_past_week_starts_at_the_renewal_the_history_saw() {
        let (start, w) = (10.0 * week::WEEK_SECS, week::WEEK_SECS);
        let shifted = start - 5.0 * 3600.0;
        let starts = week_starts(start, &[shifted]);
        assert_eq!(starts.len(), hangar_quota_history::PAST_WEEKS + 1);
        assert_eq!(&starts[..3], &[start, shifted - w, shifted - 2.0 * w], "a anterior renovou 5 h antes; as sem registro contam 7 dias dela");
        let gap = week_starts(start, &[start - 2.0 * w]);
        assert_eq!(&gap[..4], &[start, start - w, start - 2.0 * w, start - 3.0 * w], "semana sem leitura não puxa as outras para trás");
    }
}
