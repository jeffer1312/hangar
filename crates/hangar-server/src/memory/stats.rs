//! Números da semana e atividade recente da página da Memória, só para o dono. O Sonho vem da
//! máquina que sonha; fora do ar, a parte dele sai `null` e o resto continua.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::Response;
use chrono::{DateTime, Days, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::Store;
use hangar_memory::{Error, project, settings, usage};
use serde_json::{Value, json};

use super::{denied, failure};
use crate::dream::peers::{self, DreamerView, MonthSpend};
use crate::dream::round::RunSummary;
use crate::mcp::identity;
use crate::routes::AppState;

pub(super) const STATS: &str = "/api/memory/stats";
pub(super) const ACTIVITY: &str = "/api/memory/activity";
const DEFAULT_DAYS: usize = usage::WEEK;
const MAX_DAYS: usize = 31;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
/// A página não espera a máquina que sonha além disto: estourou, a parte dela sai `null`.
const DREAMER_WAIT: Duration = Duration::from_secs(4);
/// A atividade mostra as rodadas recentes; as mais velhas só pesariam na chamada.
const ACTIVITY_DAYS: i64 = 14;

type Stamp = (Option<(u64, u128)>, Option<(u64, u128)>);

/// As notas de um lugar: quantas há e quando nasceram as que seguem na primeira revisão.
#[derive(Clone, Debug, Default)]
struct Census {
    count: usize,
    first_saves: Vec<DateTime<Utc>>,
}

// Contar exige ler todas as notas; o carimbo do store diz quando a contagem guardada envelheceu.
static CENSUS: LazyLock<Mutex<HashMap<PathBuf, (Stamp, Census)>>> = LazyLock::new(Mutex::default);

/// O que a semana lê desta máquina; `dates` vem do uso, para as séries andarem juntas.
struct Week {
    dates: Vec<NaiveDate>,
    census: Vec<Census>,
    days: Vec<usage::Day>,
}

struct Places {
    root: PathBuf,
    stores: Vec<Store>,
    labels: HashMap<String, String>,
}

fn number(parts: &Parts, key: &str) -> Option<usize> {
    form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.parse().ok())
}

pub(super) async fn stats(State(st): State<Arc<AppState>>, req: Request) -> Response {
    stats_within(st, req, tokio::time::sleep(DREAMER_WAIT)).await
}

/// `deadline` acaba a espera pela máquina que sonha; o teste a dispara por sinal.
async fn stats_within(st: Arc<AppState>, req: Request, deadline: impl Future<Output = ()>) -> Response {
    let (parts, _) = req.into_parts();
    if identity::presented(&parts.headers) {
        return denied();
    }
    let days = number(&parts, "days").unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS);
    let now = Utc::now();
    let hangar_dir = st.hangar_dir.clone();
    let local = tokio::task::spawn_blocking(move || local_week(&hangar_dir, days, now.timestamp()));
    let (local, dreamer) = tokio::join!(local, from_dreamer(&st, window_start(now, days), now, deadline));
    let week = match local {
        Ok(Ok(week)) => week,
        Ok(Err(error)) => return failure(error),
        Err(_) => return failure(Error::Unavailable),
    };
    let runs = dreamer.as_ref().map(|d| d.runs.as_slice());
    json_response(StatusCode::OK, summarize(&week, runs, dreamer.as_ref().map(|d| &d.month)))
}

/// Meia-noite local do primeiro dia da janela, o mesmo corte do `usage::daily`.
fn window_start(now: DateTime<Utc>, days: usize) -> i64 {
    let today = now.with_timezone(&Local).date_naive();
    today
        .checked_sub_days(Days::new(days.saturating_sub(1) as u64))
        .and_then(|first| Local.from_local_datetime(&first.and_time(NaiveTime::MIN)).earliest())
        .map_or(now.timestamp(), |t| t.timestamp())
}

/// A máquina que sonha fora do ar ou lenta é estado esperado; erro lendo aqui vai ao diário.
async fn from_dreamer(st: &AppState, since: i64, now: DateTime<Utc>, deadline: impl Future<Output = ()>) -> Option<DreamerView> {
    let result = tokio::select! {
        result = peers::dreamer_view(st, since, now) => result,
        () = deadline => Err("dream_peer_failed: prazo".into()),
    };
    result
        .inspect_err(|e| {
            let code = crate::dream::code_of(e);
            if code != "dream_peer_failed" {
                st.diag.record_line(json!({"evento": "memory.stats_dream_unavailable", "nivel": "aviso", "codigo": code}));
            }
        })
        .ok()
}

pub(super) async fn activity(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if identity::presented(&parts.headers) {
        return denied();
    }
    let limit = number(&parts, "limit").unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let now = Utc::now();
    let hangar_dir = st.hangar_dir.clone();
    let local = tokio::task::spawn_blocking(move || -> Result<_, Error> {
        let places = open_places(&hangar_dir)?;
        // Ações do dono que não entram na lista também vêm: buscar só `limit` encurtaria a lista.
        Ok((usage::recent(&places.root, usage::RECENT_MAX)?, places.labels))
    });
    let since = (now - chrono::Duration::days(ACTIVITY_DAYS)).timestamp();
    let (local, dreamer) = tokio::join!(local, from_dreamer(&st, since, now, tokio::time::sleep(DREAMER_WAIT)));
    let (recent, labels) = match local {
        Ok(Ok(local)) => local,
        Ok(Err(error)) => return failure(error),
        Err(_) => return failure(Error::Unavailable),
    };
    let runs = dreamer.as_ref().map(|d| d.runs.as_slice()).unwrap_or_default();
    let mut body = json!({"items": timeline(&recent, &labels, runs, limit)});
    if dreamer.is_none() {
        body["dream_unavailable"] = json!(true);
    }
    json_response(StatusCode::OK, body)
}

fn open_places(hangar_dir: &Path) -> Result<Places, Error> {
    let cfg = settings::read(hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled);
    }
    settings::with_enabled(hangar_dir, cfg.generation, |root| {
        let mut stores = Vec::new();
        for which in Layer::EXTRA {
            stores.push(layer::open(root, which)?);
        }
        let mut labels = HashMap::new();
        for info in project::list_projects(root)? {
            if Layer::from_id(&info.id).is_some() {
                continue;
            }
            stores.push(Store::with_project(&info.dir, info.id.clone(), Some(info.label.clone())));
            labels.insert(info.id, info.label);
        }
        Ok(Places { root: root.to_path_buf(), stores, labels })
    })
}

fn local_week(hangar_dir: &Path, days: usize, now: i64) -> Result<Week, Error> {
    let places = open_places(hangar_dir)?;
    let census = places.stores.iter().map(census).collect::<Result<Vec<_>, _>>()?;
    let days = usage::daily(&places.root, days, now)?;
    let dates = days
        .iter()
        .map(|d| NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").map_err(|_| Error::Invalid))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Week { dates, census, days })
}

fn census(store: &Store) -> Result<Census, Error> {
    if !store.path().is_dir() {
        return Ok(Census::default());
    }
    // O carimbo vem antes da leitura: uma gravação no meio deixa o guardado velho, nunca adiantado.
    let stamp = store.status_stamp();
    let cache = || CENSUS.lock().unwrap_or_else(PoisonError::into_inner);
    if stamp.0.is_some()
        && let Some((seen, census)) = cache().get(store.path())
        && *seen == stamp
    {
        return Ok(census.clone());
    }
    let notes = store.current_notes()?;
    let census = Census {
        count: notes.len(),
        first_saves: notes.iter().filter(|n| n.revision == 1).map(|n| n.updated_at).collect(),
    };
    if stamp.0.is_some() {
        cache().insert(store.path().to_path_buf(), (stamp, census.clone()));
    }
    Ok(census)
}

fn summarize(week: &Week, runs: Option<&[RunSummary]>, month: Option<&MonthSpend>) -> Value {
    let slot = |at: DateTime<Utc>| week.dates.iter().position(|d| *d == at.with_timezone(&Local).date_naive());
    let width = week.dates.len();

    let mut new_daily = vec![0u64; width];
    for at in week.census.iter().flat_map(|c| &c.first_saves) {
        if let Some(i) = slot(*at) {
            new_daily[i] += 1;
        }
    }
    let total: usize = week.census.iter().map(|c| c.count).sum();

    // Busca e consulta automática contam como procura; a leitura explícita fica à parte.
    let (mut search, mut read, mut empty) = (0u64, 0u64, 0u64);
    let mut uses_daily = vec![0u64; width];
    for (i, day) in week.days.iter().enumerate() {
        for count in &day.counts {
            let all = u64::from(count.hit) + u64::from(count.empty);
            match count.action {
                usage::Action::Search | usage::Action::Recall => {
                    search += all;
                    empty += u64::from(count.empty);
                    if let Some(slot) = uses_daily.get_mut(i) {
                        *slot += all;
                    }
                }
                usage::Action::Read => read += all,
                _ => {}
            }
        }
    }

    let dreams = runs.map(|runs| {
        let (mut count, mut changed, mut daily) = (0usize, 0usize, vec![0usize; width]);
        for run in runs {
            let Some(i) = DateTime::from_timestamp(run.at, 0).and_then(slot) else { continue };
            count += 1;
            changed += run.notes.total();
            daily[i] += run.notes.total();
        }
        json!({"runs": count, "notes_changed": changed, "daily": daily})
    });
    // Gasto por dia das rodadas; a soma do mês vem pronta da máquina que sonha.
    let mut spent_daily = vec![0f64; width];
    for run in runs.unwrap_or_default() {
        if let Some(i) = DateTime::from_timestamp(run.at, 0).and_then(slot) {
            spent_daily[i] += run.cost_usd;
        }
    }
    let month = month.map(|m| {
        let mut value = json!({"key_usd": m.key_usd, "account_usd": m.account_usd, "cap_known": m.cap_known, "daily": spent_daily});
        if let Some(cap) = m.cap_usd.filter(|_| m.cap_known) {
            value["cap_usd"] = json!(cap);
        }
        value
    });
    json!({
        "notes": {"total": total, "new_week": new_daily.iter().sum::<u64>(), "daily": new_daily},
        "uses": {"search": search, "read": read, "empty": empty, "daily": uses_daily},
        "dreams": dreams,
        "month": month,
    })
}

fn kind(item: &usage::Recent) -> Option<&'static str> {
    use usage::Action;
    Some(if item.provider == usage::OWNER {
        match item.action {
            Action::Save => "owner_taught",
            Action::Import => "owner_imported",
            Action::Forget => "owner_forgot",
            _ => return None,
        }
    } else {
        match item.action {
            Action::Read => "agent_read",
            Action::Search => "agent_search",
            Action::Save => "agent_save",
            Action::Forget => "agent_forget",
            Action::Recall => "agent_recall",
            Action::Brief | Action::Import => return None,
        }
    })
}

/// Ações de agente, do dono e rodadas do Sonho, a mais nova primeiro.
fn timeline(recent: &[usage::Recent], labels: &HashMap<String, String>, runs: &[RunSummary], limit: usize) -> Vec<Value> {
    let mut items: Vec<(i64, Value)> = recent
        .iter()
        .filter_map(|item| {
            let mut value = json!({"at": item.at, "kind": kind(item)?});
            if item.provider != usage::OWNER {
                value["provider"] = json!(item.provider);
            }
            if let Some(label) = labels.get(&item.project) {
                value["project_label"] = json!(label);
            }
            if let Some(title) = &item.label {
                value["title"] = json!(title);
            }
            if matches!(item.action, usage::Action::Search | usage::Action::Recall) {
                value["hits"] = json!(item.hits);
            }
            Some((item.at, value))
        })
        .collect();
    items.extend(runs.iter().map(|run| (run.at, json!({"at": run.at, "kind": "dream", "run_id": run.run_id}))));
    // Ordenação estável: no mesmo segundo vale a ordem do registro, já da mais nova.
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.truncate(limit);
    items.into_iter().map(|(_, value)| value).collect()
}

#[cfg(test)]
mod tests;
