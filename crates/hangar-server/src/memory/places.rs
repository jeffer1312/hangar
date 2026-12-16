//! Os lugares da memória para a página do dono: camadas, projetos desta máquina e rascunhos da
//! equipe. Só o dono enxerga todos os projetos; agente continua preso ao próprio.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::{Stamp, Store};
use hangar_memory::{Error, project, settings, usage};
use serde_json::{Value, json};

use super::{denied, embedding, failure, replication, team};
use crate::mcp::identity;
use crate::routes::AppState;

pub(super) const PATH: &str = "/api/memory/places";

/// As notas de um lugar: quantas há, a mais nova e quando nasceram as que seguem na primeira
/// revisão. Serve a esta lista e aos números da semana.
#[derive(Clone, Debug, Default)]
pub(super) struct Census {
    /// O carimbo do store quando a contagem foi feita.
    pub(super) stamp: Stamp,
    pub(super) count: usize,
    pub(super) newest: Option<DateTime<Utc>>,
    pub(super) first_saves: Vec<DateTime<Utc>>,
}

// Contar exige ler todas as notas; o carimbo do store diz quando a contagem guardada envelheceu.
static CENSUS: LazyLock<Mutex<HashMap<PathBuf, Census>>> = LazyLock::new(Mutex::default);

pub(super) async fn route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if identity::presented(&parts.headers) {
        return denied();
    }
    let owner_device = replication::owner_device(&st, &parts);
    let available = embedding::available(&st).await;
    let state = st.clone();
    match tokio::task::spawn_blocking(move || places(&state, available)).await {
        Ok(Ok((mut data, bound))) => {
            data["team"]["orgs"] = team::bound_orgs(&st, bound).await;
            data["team_supported"] = json!(owner_device);
            data["sync_supported"] = json!(owner_device);
            json_response(StatusCode::OK, data)
        }
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

/// A resposta sem o nome das empresas, que pede o Connect; os vínculos de equipe vão à parte.
fn places(st: &AppState, available: bool) -> Result<(Value, Vec<(String, String)>), Error> {
    let hangar_dir = st.hangar_dir.as_path();
    let cfg = settings::read(hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled);
    }
    let storage_dir = settings::effective_storage_dir(hangar_dir, &cfg);
    // Sob a trava só a lista; ler as notas segura a memória dos agentes, então fica para depois.
    let (root, layers, projects, drafts, bound) = settings::with_enabled(hangar_dir, cfg.generation, |root| {
        let mut layers = Vec::new();
        for which in Layer::EXTRA {
            layers.push((which, layer::open(root, which)?));
        }
        let mut projects = Vec::new();
        for info in project::list_projects(root)? {
            if Layer::from_id(&info.id).is_some() {
                continue;
            }
            let paused = team::valid_id(&info.id) && settings::paused(root, &info.id);
            projects.push((info, paused));
        }
        let (drafts, bound) = team::saved_summary(root)?;
        Ok((root.to_path_buf(), layers, projects, drafts, bound))
    })?;
    // Um lugar que não deu para contar segue na lista com zero: a página não some por causa dele.
    let mut unreadable = 0usize;
    let mut layer_counts = Vec::new();
    for (which, store) in layers {
        let count = census(&store).map_or_else(|_| { unreadable += 1; 0 }, |census| census.count);
        layer_counts.push(json!({"id": which.name(), "count": count}));
    }
    // A ordem é só um apoio da tela: um arquivo de uso ilegível não esconde a lista.
    let used = usage::last_used_all(&root).unwrap_or_default();
    let mut listed = Vec::new();
    let mut stores = Vec::new();
    for (info, paused) in projects {
        let store = Store::with_project(&info.dir, info.id.clone(), Some(info.label.clone()));
        let census = census(&store).inspect_err(|_| unreadable += 1).ok();
        let last_at = project_last_at(census.as_ref().and_then(|c| c.newest), used.get(&info.id).copied());
        let mut entry = json!({
            "id": info.id,
            "label": info.label,
            "dir": info.dir.to_string_lossy(),
            "count": census.as_ref().map_or(0, |c| c.count),
            "paused": paused,
            "last_at": last_at,
        });
        if let Some(path) = info.path {
            entry["path"] = json!(path);
        }
        listed.push((last_at, entry));
        if let Some(census) = census
            && store.path().is_dir()
        {
            stores.push((store, census.stamp));
        }
    }
    if unreadable > 0 {
        report_unreadable(st);
    }
    let semantic = if cfg.semantic_all.is_none() {
        json!({"state": "off", "indexed": 0, "total": 0})
    } else {
        // O índice grava sob a trava do store; a geração impede recriá-lo numa memória desligada.
        settings::with_enabled(hangar_dir, cfg.generation, |_| Ok(semantic_summary(st, &cfg, &stores, available)))?
    };
    listed.sort_by(|(a_at, a), (b_at, b)| {
        b_at.cmp(a_at).then_with(|| {
            let label = |v: &Value| v["label"].as_str().unwrap_or_default().to_lowercase();
            label(a).cmp(&label(b))
        })
    });
    let data = json!({
        "layers": layer_counts,
        "team": {"drafts": drafts},
        "projects": listed.into_iter().map(|(_, entry)| entry).collect::<Vec<_>>(),
        "storage_dir": storage_dir.to_string_lossy(),
        "semantic": semantic,
    });
    Ok((data, bound))
}

/// A contagem de um lugar falhou e a resposta seguiu sem ela.
pub(super) fn report_unreadable(st: &AppState) {
    st.diag.report(
        "rust.memory_census_unavailable",
        "",
        "memory_census_unavailable",
        "contagem de notas de um lugar indisponível",
    );
}

/// Do pior para o melhor: o estado geral é o pior entre os projetos.
const SEMANTIC_ORDER: [&str; 9] =
    ["invalid_key", "no_key", "quota", "suspended", "unavailable", "indexing", "ready", "paused", "off"];

/// A busca por significado de todos os projetos numa frase só: o pior estado e as notas somadas.
fn semantic_summary(st: &AppState, cfg: &settings::Settings, stores: &[(Store, Stamp)], available: bool) -> Value {
    let (mut indexed, mut total, mut worst) = (0u64, 0u64, None::<usize>);
    for (store, stamp) in stores {
        let mut status = json!({});
        embedding::attach_status_with(st, store, &mut status, available, cfg, *stamp);
        let status = &status["semantic"];
        let Some(rank) = status["state"].as_str().and_then(|state| SEMANTIC_ORDER.iter().position(|s| *s == state)) else {
            continue;
        };
        indexed += status["indexed"].as_u64().unwrap_or(0);
        total += status["total"].as_u64().unwrap_or(0);
        worst = Some(worst.map_or(rank, |w| w.min(rank)));
    }
    // Sem projeto não há o que indexar: só a chave decide.
    let state = worst.map_or(if available { "ready" } else { "no_key" }, |i| SEMANTIC_ORDER[i]);
    json!({"state": state, "indexed": indexed, "total": total})
}

/// O último movimento do projeto: a nota mais nova ou a última ação de agente nele.
fn project_last_at(newest_note: Option<DateTime<Utc>>, last_used: Option<i64>) -> Option<DateTime<Utc>> {
    newest_note.max(last_used.and_then(|at| DateTime::from_timestamp(at, 0)))
}

pub(super) fn census(store: &Store) -> Result<Census, Error> {
    if !store.path().is_dir() {
        return Ok(Census::default());
    }
    // O carimbo vem antes da leitura: uma gravação no meio deixa o guardado velho, nunca adiantado.
    let stamp = store.status_stamp();
    let cache = || CENSUS.lock().unwrap_or_else(PoisonError::into_inner);
    if stamp.0.is_some()
        && let Some(census) = cache().get(store.path())
        && census.stamp == stamp
    {
        return Ok(census.clone());
    }
    let notes = store.current_notes()?;
    let census = Census {
        stamp,
        count: notes.len(),
        newest: notes.iter().map(|note| note.updated_at).max(),
        first_saves: notes.iter().filter(|n| n.revision == 1).map(|n| n.updated_at).collect(),
    };
    if stamp.0.is_some() {
        cache().insert(store.path().to_path_buf(), census.clone());
    }
    Ok(census)
}
