//! O mapa da memória: as notas de cada lugar e as ligações entre elas, só para o dono. Resumo de sessão fica
//! de fora: ele é relato da conversa, não conhecimento ligado.
use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_core::agent_headers;
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::{Outline, Store};
use hangar_memory::{Error, project, settings};
use serde_json::{Value, json};

use super::places::report_unreadable;
use super::{denied, failure};
use crate::host::MemoryState;

pub(super) const PATH: &str = "/api/memory/graph";

pub(super) async fn route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if agent_headers::presented(&parts.headers) {
        return denied();
    }
    let state = st.clone();
    match tokio::task::spawn_blocking(move || places(&state)).await {
        Ok(Ok(data)) => json_response(StatusCode::OK, data),
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

fn places(st: &MemoryState) -> Result<Value, Error> {
    let cfg = settings::read(&st.hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled);
    }
    // Sob a trava só a lista, como na de lugares.
    let (stores, mut unreadable) = settings::with_enabled(&st.hangar_dir, cfg.generation, |root| {
        let mut stores = Vec::new();
        let mut unreadable = false;
        for which in Layer::EXTRA {
            match layer::open(root, which) {
                Ok(store) => stores.push((which.name().to_owned(), which.name().to_owned(), store)),
                Err(_) => unreadable = true,
            }
        }
        for info in project::list_projects(root)? {
            if Layer::from_id(&info.id).is_none() {
                stores.push((info.id.clone(), info.label.clone(), Store::with_project(&info.dir, info.id, Some(info.label))));
            }
        }
        Ok((stores, unreadable))
    })?;
    let mut shown = Vec::new();
    for (id, label, store) in stores {
        match graph(&store) {
            Ok(Some(mut place)) => {
                (place["id"], place["label"]) = (json!(id), json!(label));
                shown.push(place);
            }
            Ok(None) => {}
            Err(_) => unreadable = true,
        }
    }
    if unreadable {
        report_unreadable(st);
    }
    Ok(json!({"places": shown, "partial": unreadable}))
}

/// `links` são pares de posições em `notes`, sem repetir o par nem o sentido. Lugar sem nota: `None`.
fn graph(store: &Store) -> Result<Option<Value>, Error> {
    if !store.path().is_dir() {
        return Ok(None);
    }
    let Outline { notes, links } = store.outline()?;
    if notes.is_empty() {
        return Ok(None);
    }
    let at: BTreeMap<&str, usize> = notes.iter().enumerate().map(|(n, note)| (note.id.as_str(), n)).collect();
    let mut links: Vec<[usize; 2]> = links
        .iter()
        .filter_map(|(from, to)| {
            let (a, b) = (*at.get(from.as_str())?, *at.get(to.as_str())?);
            (a != b).then_some([a.min(b), a.max(b)])
        })
        .collect();
    links.sort_unstable();
    links.dedup();
    let shown: Vec<Value> = notes.iter().map(|n| json!({"id": n.id, "title": n.title, "kind": n.kind})).collect();
    Ok(Some(json!({"notes": shown, "links": links})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::store::{Draft, Kind};

    #[test]
    fn each_pair_shows_once_and_session_summaries_stay_out() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        for (id, kind, body) in [
            ("notes/a", Kind::Note, "Ver [b](b.md) e [[c]]."),
            ("notes/b", Kind::Note, "Volta para [a](a.md)."),
            ("notes/c", Kind::Note, "Some [x](sumiu.md)."),
            ("sessions/s", Kind::Summary, "Cita [a](../notes/a.md)."),
        ] {
            store.save(Draft { id: Some(id.into()), title: id.into(), body: body.into(), kind, ..Draft::default() }).unwrap();
        }
        let place = graph(&store).unwrap().unwrap();
        let ids: Vec<&str> = place["notes"].as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap()).collect();
        let mut pairs: Vec<[&str; 2]> = place["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| [ids[l[0].as_u64().unwrap() as usize], ids[l[1].as_u64().unwrap() as usize]])
            .map(|[a, b]| [a.min(b), a.max(b)])
            .collect();
        pairs.sort_unstable();
        assert_eq!(ids.len(), 3);
        assert_eq!(pairs, [["notes/a", "notes/b"], ["notes/a", "notes/c"]]);
    }

    #[test]
    fn an_empty_place_has_no_map() {
        let dir = tempfile::tempdir().unwrap();
        assert!(graph(&Store::new(&dir.path().join("vazio"))).unwrap().is_none());
    }
}
