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
use hangar_memory::store::{Stamp, Store, Unreadable};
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
    /// As que ficaram de fora da contagem, com o motivo.
    pub(super) unreadable: Vec<Unreadable>,
    /// O índice muda quando uma nota fica ilegível ou volta; o carimbo do store, não.
    pub(super) index: Option<(u64, u128)>,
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
        let census = census(&store).inspect_err(|_| unreadable += 1).unwrap_or_default();
        let mut entry = json!({"id": which.name(), "count": census.count});
        attach_unreadable(&mut entry, &census);
        layer_counts.push(entry);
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
        if let Some(census) = &census {
            attach_unreadable(&mut entry, census);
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
        settings::with_enabled(hangar_dir, cfg.generation, |_| Ok(semantic_summary(st, &cfg, &stores, &listed, available)))?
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

fn attach_unreadable(entry: &mut Value, census: &Census) {
    if !census.unreadable.is_empty() {
        entry["unreadable"] = json!(census.unreadable);
    }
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

/// A busca por significado de todos os projetos numa frase só, com quem está falhando.
fn semantic_summary(
    st: &AppState,
    cfg: &settings::Settings,
    stores: &[(Store, Stamp)],
    listed: &[(Option<DateTime<Utc>>, Value)],
    available: bool,
) -> Value {
    let statuses: Vec<(Value, Value)> = stores
        .iter()
        .map(|(store, stamp)| {
            let mut status = json!({});
            embedding::attach_status_with(st, store, &mut status, available, cfg, *stamp);
            let id = store.project_id().unwrap_or_default();
            let label = listed.iter().find(|(_, entry)| entry["id"] == id).map(|(_, entry)| &entry["label"]);
            (json!({"id": id, "label": label}), status["semantic"].take())
        })
        .collect();
    summarize(statuses, available)
}

/// Chave e cota valem para todos e vencem. Fora isso o estado é o da maior parte das notas de quem
/// não falha; quem falha vai em `failing` e só vira o estado geral quando não sobra ninguém bem.
fn summarize(statuses: Vec<(Value, Value)>, available: bool) -> Value {
    let (mut indexed, mut total, mut ready, mut preparing) = (0u64, 0u64, 0u64, 0u64);
    let mut failing = Vec::new();
    let mut retry_at: Option<String> = None;
    let mut states = Vec::new();
    for (mut project, status) in statuses {
        let Some(state) = status["state"].as_str() else {
            continue;
        };
        let size = status["total"].as_u64().unwrap_or(0);
        indexed += status["indexed"].as_u64().unwrap_or(0);
        total += size;
        match state {
            "ready" => ready += size,
            "indexing" => preparing += size,
            "suspended" | "unavailable" => {
                project["state"] = json!(state);
                failing.push(project);
                // No mesmo formato e em UTC, a ordem do texto é a do tempo.
                if let Some(at) = status["retry_at"].as_str()
                    && retry_at.as_deref().is_none_or(|first| at < first)
                {
                    retry_at = Some(at.to_owned());
                }
            }
            _ => {}
        }
        states.push(state.to_owned());
    }
    let has = |wanted: &str| states.iter().any(|state| state == wanted);
    let first = |order: &[&'static str]| order.iter().copied().find(|&state| has(state));
    let state = if let Some(global) = first(&["invalid_key", "no_key", "quota"]) {
        global
    } else if has("indexing") && (preparing > ready || !has("ready")) {
        "indexing"
    } else {
        // Sem projeto não há o que indexar: só a chave decide.
        first(&["ready", "suspended", "unavailable", "paused", "off"])
            .unwrap_or(if available { "ready" } else { "no_key" })
    };
    let mut summary = json!({"state": state, "indexed": indexed, "total": total});
    if !failing.is_empty() {
        summary["failing"] = json!(failing);
    }
    if let Some(at) = retry_at {
        summary["retry_at"] = json!(at);
    }
    summary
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
    let index = store.index_stamp();
    let cache = || CENSUS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = cache().get(store.path()).cloned();
    if stamp.0.is_some()
        && let Some(census) = known
        && census.stamp == stamp
        && census.index == index
        // Consertar o arquivo à mão não muda carimbo nenhum: só relendo se sabe que ela voltou.
        && (census.unreadable.is_empty() || store.unreadable_notes()? == census.unreadable)
    {
        return Ok(census);
    }
    let notes = store.current_notes()?;
    let census = Census {
        stamp,
        count: notes.len(),
        newest: notes.iter().map(|note| note.updated_at).max(),
        first_saves: notes.iter().filter(|n| n.revision == 1).map(|n| n.updated_at).collect(),
        unreadable: store.unreadable_notes()?,
        index,
    };
    if stamp.0.is_some() {
        cache().insert(store.path().to_path_buf(), census.clone());
    }
    Ok(census)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: &str, indexed: u64, total: u64) -> (Value, Value) {
        (json!({"id": state, "label": state}), json!({"state": state, "indexed": indexed, "total": total}))
    }

    #[test]
    fn memory_semantic_summary_names_the_failing_project_and_keeps_the_state_of_the_rest() {
        let suspended = |id: &str, at: &str| {
            (json!({"id": id, "label": id}), json!({"state":"suspended","indexed":1,"total":3,"retry_at":at}))
        };
        let (late, early) = ("2030-01-02T09:00:00Z", "2030-01-02T03:00:00Z");
        let some = summarize(vec![status("ready", 5, 5), suspended("a", late), suspended("b", early)], true);
        assert_eq!(
            some,
            json!({"state":"ready","indexed":7,"total":11,"retry_at":early,"failing":[
                {"id":"a","label":"a","state":"suspended"}, {"id":"b","label":"b","state":"suspended"}]})
        );
        let all = summarize(vec![suspended("a", late), status("paused", 0, 0)], true);
        assert_eq!(all["state"], "suspended");
    }

    #[test]
    fn memory_semantic_summary_follows_most_of_the_notes_unless_the_key_fails() {
        let state = |statuses: Vec<(Value, Value)>| summarize(statuses, true)["state"].clone();
        assert_eq!(state(vec![status("ready", 9, 9), status("indexing", 0, 2)]), "ready");
        assert_eq!(state(vec![status("ready", 2, 2), status("indexing", 1, 9)]), "indexing");
        assert_eq!(state(vec![status("indexing", 0, 0), status("paused", 0, 0)]), "indexing");
        assert_eq!(state(vec![status("ready", 9, 9), status("quota", 0, 1)]), "quota");
        assert_eq!(state(vec![status("quota", 0, 1), status("invalid_key", 0, 1)]), "invalid_key");
        assert_eq!(summarize(Vec::new(), true), json!({"state":"ready","indexed":0,"total":0}));
        assert_eq!(summarize(Vec::new(), false)["state"], "no_key");
    }
}
