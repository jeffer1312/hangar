//! Os lugares da memória para a página do dono: camadas, projetos desta máquina e rascunhos da
//! equipe. Só o dono enxerga todos os projetos; agente continua preso ao próprio.
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::{Stamp, Store, Unreadable};
use hangar_memory::{Error, project, replica, settings, usage};
use serde_json::{Value, json};

use super::{denied, embedding, failure, replication, team};
use hangar_core::agent_headers;
use crate::host::MemoryState;

pub(super) const PATH: &str = "/api/memory/places";

/// As notas de um lugar: quantas há, a mais nova e quando nasceram as que seguem na primeira
/// revisão. Serve a esta lista e aos números da semana.
#[derive(Clone, Debug, Default)]
pub(super) struct Census {
    /// O [Store::status_stamp] desta leitura.
    pub(super) stamp: Stamp,
    pub(super) count: usize,
    pub(super) newest: Option<DateTime<Utc>>,
    pub(super) first_saves: Vec<DateTime<Utc>>,
    /// As que ficaram de fora da contagem, com o motivo.
    pub(super) unreadable: Vec<Unreadable>,
}

// Contar exige ler todas as notas; o [Store::notes_stamp] diz quando a contagem guardada envelheceu.
static CENSUS: LazyLock<Mutex<HashMap<PathBuf, (Stamp, Census)>>> = LazyLock::new(Mutex::default);

pub(super) async fn route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if agent_headers::presented(&parts.headers) {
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
fn places(st: &MemoryState, available: bool) -> Result<(Value, Vec<(String, String)>), Error> {
    let hangar_dir = st.hangar_dir.as_path();
    let cfg = settings::read(hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled);
    }
    let storage_dir = settings::effective_storage_dir(hangar_dir, &cfg);
    // Sob a trava só a lista; ler as notas segura a memória dos agentes, então fica para depois.
    let (root, layers, projects, drafts, bound, open) = settings::with_enabled(hangar_dir, cfg.generation, |root| {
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
        let open = replication::open_channels(st, root, cfg.generation);
        Ok((root.to_path_buf(), layers, projects, drafts, bound, open))
    })?;
    // Um lugar que não deu para contar segue na lista com zero: a página não some por causa dele.
    let mut unreadable = 0usize;
    let mut layer_counts = Vec::new();
    for (which, store) in layers {
        let census = census(&store).inspect_err(|_| unreadable += 1).unwrap_or_default();
        let mut entry = json!({"id": which.name(), "count": census.count});
        attach_left_out(&mut entry, &store, &census, open.as_ref());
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
            attach_left_out(&mut entry, &store, census, open.as_ref());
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

/// As notas ilegíveis e, à parte, as mudanças de outra máquina que não entraram: a nota destas pode
/// abrir normalmente na versão velha. A recusa de um vínculo que não existe mais não se resolve e sai.
fn attach_left_out(entry: &mut Value, store: &Store, census: &Census, open: Option<&HashMap<String, Vec<String>>>) {
    if !census.unreadable.is_empty() {
        entry["unreadable"] = json!(census.unreadable);
    }
    if !store.path().is_dir() {
        return;
    }
    let scope = store.project_id().unwrap_or_default();
    let channels = open.map(|open| open.get(scope).map_or(&[][..], Vec::as_slice));
    // O diário ilegível já aparece como problema da própria sincronização.
    let mut refused = replica::refused(store, channels).unwrap_or_default();
    for note in &mut refused {
        // O id recusado pode ser qualquer texto.
        note.id = note.id.chars().filter(|c| !c.is_control()).take(128).collect();
    }
    if !refused.is_empty() {
        entry["refused"] = json!(refused);
    }
}

/// A contagem de um lugar falhou e a resposta seguiu sem ela.
pub(super) fn report_unreadable(st: &MemoryState) {
    st.diag.report(
        "rust.memory_census_unavailable",
        "",
        "memory_census_unavailable",
        "contagem de notas de um lugar indisponível",
    );
}

/// A busca por significado de todos os projetos numa frase só, com quem está falhando.
fn semantic_summary(
    st: &MemoryState,
    cfg: &settings::Settings,
    stores: &[(Store, Stamp)],
    listed: &[(Option<DateTime<Utc>>, Value)],
    available: bool,
) -> Value {
    let statuses: Vec<(String, Value)> = stores
        .iter()
        .map(|(store, stamp)| {
            let mut status = json!({});
            embedding::attach_status_with(st, store, &mut status, available, cfg, *stamp);
            let id = store.project_id().unwrap_or_default();
            let label = listed
                .iter()
                .find(|(_, entry)| entry["id"] == id)
                .and_then(|(_, entry)| entry["label"].as_str());
            (label.unwrap_or(id).to_owned(), status["semantic"].take())
        })
        .collect();
    summarize(&statuses, available)
}

/// Chave e cota valem para todos e vencem. Fora isso o estado é o da maior parte das notas de quem
/// não falha; o nome de quem falha vai em `failing` e só vira o estado geral quando não sobra
/// ninguém bem.
fn summarize(statuses: &[(String, Value)], available: bool) -> Value {
    let mut indexed = 0u64;
    let mut failing: Vec<&str> = Vec::new();
    let mut retry_at: Option<&str> = None;
    // As notas de cada estado presente.
    let mut notes: BTreeMap<&str, u64> = BTreeMap::new();
    for (label, status) in statuses {
        let Some(state) = status["state"].as_str() else {
            continue;
        };
        indexed += status["indexed"].as_u64().unwrap_or(0);
        *notes.entry(state).or_default() += status["total"].as_u64().unwrap_or(0);
        if matches!(state, "suspended" | "unavailable") {
            failing.push(label);
            // No mesmo formato e em UTC, a ordem do texto é a do tempo.
            if let Some(at) = status["retry_at"].as_str() {
                retry_at = Some(retry_at.map_or(at, |first| first.min(at)));
            }
        }
    }
    let total: u64 = notes.values().sum();
    // Projeto vazio e pronto não prova que a busca vai bem enquanto outro falha.
    if !failing.is_empty() && notes.get("ready") == Some(&0) {
        notes.remove("ready");
    }
    let first =
        |order: &[&'static str]| order.iter().copied().find(|&state| notes.contains_key(state));
    let state = if let Some(global) = first(&["invalid_key", "no_key", "quota"]) {
        global
    } else if notes.get("indexing") > notes.get("ready") {
        // Estado ausente é `None`, menor que qualquer contagem.
        "indexing"
    } else {
        // Sem projeto não há o que indexar: só a chave decide.
        first(&["ready", "suspended", "unavailable", "paused", "off"])
            .unwrap_or(if available { "ready" } else { "no_key" })
    };
    let mut summary = json!({"state": state, "indexed": indexed, "total": total});
    // O estado geral pode já ser "ready" com um projeto pequeno ainda no preparo.
    if notes.contains_key("indexing") {
        summary["indexing"] = json!(true);
    }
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
    let basis = store.notes_stamp();
    let cache = || CENSUS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = cache().get(store.path()).cloned();
    if basis.0.is_some()
        && let Some((counted, census)) = known
        && counted == basis
        // Consertar o arquivo à mão não muda carimbo nenhum: só relendo se sabe que ela voltou.
        && (census.unreadable.is_empty() || store.unreadable_notes()? == census.unreadable)
    {
        return Ok(Census { stamp, ..census });
    }
    let notes = store.current_notes()?;
    let census = Census {
        stamp,
        count: notes.len(),
        newest: notes.iter().map(|note| note.updated_at).max(),
        first_saves: notes.iter().filter(|n| n.revision == 1).map(|n| n.updated_at).collect(),
        unreadable: store.unreadable_notes()?,
    };
    if basis.0.is_some() {
        cache().insert(store.path().to_path_buf(), (basis, census.clone()));
    }
    Ok(census)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: &str, indexed: u64, total: u64) -> (String, Value) {
        (state.to_owned(), json!({"state": state, "indexed": indexed, "total": total}))
    }

    #[test]
    fn memory_semantic_summary_names_the_failing_project_and_keeps_the_state_of_the_rest() {
        let suspended = |label: &str, at: &str| {
            (label.to_owned(), json!({"state":"suspended","indexed":1,"total":3,"retry_at":at}))
        };
        let (late, early) = ("2030-01-02T09:00:00Z", "2030-01-02T03:00:00Z");
        let some = summarize(&[status("ready", 5, 5), suspended("a", late), suspended("b", early)], true);
        assert_eq!(
            some,
            json!({"state":"ready","indexed":7,"total":11,"retry_at":early,"failing":["a","b"]})
        );
        let all = summarize(&[suspended("a", late), status("paused", 0, 0)], true);
        assert_eq!(all["state"], "suspended");
        let empty = summarize(&[suspended("a", late), status("ready", 0, 0)], true);
        assert_eq!(empty["state"], "suspended");
    }

    #[test]
    fn memory_semantic_summary_follows_most_of_the_notes_unless_the_key_fails() {
        let state = |statuses: Vec<(String, Value)>| summarize(&statuses, true)["state"].clone();
        let mixed = summarize(&[status("ready", 9, 9), status("indexing", 0, 2)], true);
        assert!(mixed["state"] == "ready" && mixed["indexing"] == true);
        assert_eq!(state(vec![status("ready", 2, 2), status("indexing", 1, 9)]), "indexing");
        assert_eq!(state(vec![status("indexing", 0, 0), status("paused", 0, 0)]), "indexing");
        assert_eq!(state(vec![status("ready", 9, 9), status("quota", 0, 1)]), "quota");
        assert_eq!(state(vec![status("quota", 0, 1), status("invalid_key", 0, 1)]), "invalid_key");
        assert_eq!(summarize(&[], true), json!({"state":"ready","indexed":0,"total":0}));
        assert_eq!(summarize(&[], false)["state"], "no_key");
    }
}
