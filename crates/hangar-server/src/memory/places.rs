//! Os lugares da memória para a página do dono: camadas, projetos desta máquina e rascunhos da
//! equipe. Só o dono enxerga todos os projetos; agente continua preso ao próprio.
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use hangar_core::fs::read_replaced;
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::Store;
use hangar_memory::{Error, project, settings, usage};
use serde_json::{Value, json};

use super::{denied, embedding, failure, replication, team};
use crate::mcp::identity;
use crate::routes::AppState;

pub(super) const PATH: &str = "/api/memory/places";

type Stamp = (Option<(u64, u128)>, Option<(u64, u128)>);

#[derive(Clone, Copy)]
struct Tally {
    count: usize,
    newest: Option<DateTime<Utc>>,
}

// Contar exige ler todas as notas; o carimbo do store diz quando a contagem guardada envelheceu.
static TALLIES: LazyLock<Mutex<HashMap<PathBuf, (Stamp, Tally)>>> = LazyLock::new(Mutex::default);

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
            let paused = project_id(&info.id) && settings::paused(root, &info.id);
            projects.push((info, paused));
        }
        Ok((root.to_path_buf(), layers, projects, team_drafts(root)?, team::bound(root)?))
    })?;
    let mut layer_counts = Vec::new();
    for (which, store) in layers {
        layer_counts.push(json!({"id": which.name(), "count": tally(&store)?.count}));
    }
    // A ordem é só um apoio da tela: um arquivo de uso ilegível não esconde a lista.
    let used = usage::last_used_all(&root).unwrap_or_default();
    let mut listed = Vec::new();
    let mut stores = Vec::new();
    for (info, paused) in projects {
        let store = Store::with_project(&info.dir, info.id.clone(), Some(info.label.clone()));
        let tally = tally(&store)?;
        let last_at = project_last_at(tally.newest, used.get(&info.id).copied());
        let mut entry = json!({
            "id": info.id,
            "label": info.label,
            "dir": info.dir.to_string_lossy(),
            "count": tally.count,
            "paused": paused,
            "last_at": last_at,
        });
        if let Some(path) = info.path {
            entry["path"] = json!(path);
        }
        listed.push((last_at, entry));
        if store.path().is_dir() {
            stores.push(store);
        }
    }
    let semantic = if cfg.semantic_all.is_none() {
        json!({"state": "off", "indexed": 0, "total": 0})
    } else {
        // O índice grava sob a trava do store; a geração impede recriá-lo numa memória desligada.
        settings::with_enabled(hangar_dir, cfg.generation, |_| Ok(semantic_summary(st, &stores, available)))?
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

/// Do pior para o melhor: o estado geral é o pior entre os projetos.
const SEMANTIC_ORDER: [&str; 9] =
    ["invalid_key", "no_key", "quota", "suspended", "unavailable", "indexing", "ready", "paused", "off"];

/// A busca por significado de todos os projetos numa frase só: o pior estado e as notas somadas.
fn semantic_summary(st: &AppState, stores: &[Store], available: bool) -> Value {
    let (mut indexed, mut total, mut worst) = (0u64, 0u64, None::<usize>);
    for store in stores {
        let mut status = json!({});
        embedding::attach_status(st, store, &mut status, available);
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

fn tally(store: &Store) -> Result<Tally, Error> {
    if !store.path().is_dir() {
        return Ok(Tally { count: 0, newest: None });
    }
    // O carimbo vem antes da leitura: uma gravação no meio deixa o guardado velho, nunca adiantado.
    let stamp = store.status_stamp();
    let cache = || TALLIES.lock().unwrap_or_else(PoisonError::into_inner);
    if stamp.0.is_some()
        && let Some((seen, tally)) = cache().get(store.path())
        && *seen == stamp
    {
        return Ok(*tally);
    }
    let notes = store.current_notes()?;
    let tally = Tally {
        count: notes.len(),
        newest: notes.iter().map(|note| note.updated_at).max(),
    };
    if stamp.0.is_some() {
        cache().insert(store.path().to_path_buf(), (stamp, tally));
    }
    Ok(tally)
}

/// Projetos com rascunho da equipe guardado nesta máquina (`team-local/<id>.json` com `draft`).
fn team_drafts(root: &Path) -> Result<usize, Error> {
    let dir = root.join("team-local");
    if dir.is_symlink() {
        return Err(Error::Unavailable);
    }
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    let mut drafts = 0;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if !project_id(id) || !entry.file_type()?.is_file() {
            continue;
        }
        // Arquivo ilegível não derruba a lista: a tela da equipe do projeto mostra o erro.
        let Ok(raw) = read_replaced(&entry.path()) else {
            continue;
        };
        let Ok(local) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        if local.get("draft").is_some_and(|draft| !draft.is_null()) {
            drafts += 1;
        }
    }
    Ok(drafts)
}

pub(super) fn project_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
