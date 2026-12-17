//! A Memória do Hangar que a rodada do Assistente lê: só as camadas Pessoal e Conhecimento, que valem em todo
//! projeto. A do projeto pede a sessão que trabalha nele, e o Assistente não roda dentro de um.
use std::path::{Path, PathBuf};

use hangar_memory::Error;
use hangar_memory::layer::{self, Layer};
use serde_json::{Value, json};

const DISABLED: &str = "assistant_memory_disabled: a Memória do Hangar está desligada nesta máquina";
const PROJECT: &str = "assistant_memory_project: o Assistente lê só as notas Pessoal (pessoal:<id>) e Conhecimento \
(conhecimento:<tema>/<slug>); as do projeto ficam com a sessão que trabalha nele";

/// Busca nas duas camadas; consulta vazia lista as notas.
pub(crate) async fn search(hangar_dir: PathBuf, query: String, limit: usize) -> Result<Value, String> {
    off_thread(move || search_in(&hangar_dir, &query, limit)).await
}

pub(crate) async fn read(hangar_dir: PathBuf, id: String) -> Result<Value, String> {
    off_thread(move || read_in(&hangar_dir, &id)).await
}

/// Grava uma nota nova na camada Pessoal; quem chama confere antes que o dono pediu.
pub(crate) async fn save(hangar_dir: PathBuf, title: String, body: String) -> Result<Value, String> {
    off_thread(move || save_in(&hangar_dir, title, body)).await
}

async fn off_thread(run: impl FnOnce() -> Result<Value, String> + Send + 'static) -> Result<Value, String> {
    tokio::task::spawn_blocking(run).await.map_err(|_| format!("assistant_memory_unavailable: {}", Error::Unavailable))?
}

fn search_in(hangar_dir: &Path, query: &str, limit: usize) -> Result<Value, String> {
    if !hangar_memory::settings::enabled(hangar_dir) {
        return Err(DISABLED.into());
    }
    let mut result = json!({"notes": []});
    crate::memory::layers::append_search(&hangar_dir.join("memory"), query, limit, &mut result).map_err(failed)?;
    Ok(result)
}

fn read_in(hangar_dir: &Path, id: &str) -> Result<Value, String> {
    if !hangar_memory::settings::enabled(hangar_dir) {
        return Err(DISABLED.into());
    }
    let (which, local) = layer::split(id);
    if which == Layer::Project {
        return Err(PROJECT.into());
    }
    let hit = layer::open(&hangar_dir.join("memory"), which).and_then(|store| store.read_hit(local)).map_err(failed)?;
    let mut result = json!({"note": hit});
    crate::memory::layers::qualify_response(&mut result, which);
    Ok(result)
}

fn save_in(hangar_dir: &Path, title: String, body: String) -> Result<Value, String> {
    if !hangar_memory::settings::enabled(hangar_dir) {
        return Err(DISABLED.into());
    }
    let draft = hangar_memory::store::Draft { title, body, ..hangar_memory::store::Draft::default() };
    let note = layer::open(&hangar_dir.join("memory"), Layer::Personal).and_then(|store| store.save(draft)).map_err(failed)?;
    let mut result = json!({"note": {"id": note.id, "title": note.title}});
    crate::memory::layers::qualify_response(&mut result, Layer::Personal);
    Ok(result)
}

fn failed(error: Error) -> String {
    format!("assistant_memory_failed: {error}")
}

#[cfg(test)]
mod tests {
    use hangar_memory::store::{Draft, Kind};

    use super::*;

    #[test]
    fn reads_the_personal_and_knowledge_layers_and_never_a_project() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(search_in(dir, "", 5).unwrap_err(), DISABLED);
        hangar_memory::settings::set(dir, true).unwrap();
        let root = dir.join("memory");
        let draft = |title: &str, body: &str| Draft { title: title.into(), body: body.into(), kind: Kind::Decision, ..Draft::default() };
        layer::open(&root, Layer::Personal).unwrap().save(draft("Sem emojis", "Nunca usar emojis.")).unwrap();

        let found = search_in(dir, "emojis", 5).unwrap();
        let note = &found["notes"][0];
        assert_eq!((note["id"].as_str(), note["layer"].as_str()), (Some("pessoal:decisions/sem-emojis"), Some(Layer::Personal.name())));
        let read = read_in(dir, "pessoal:decisions/sem-emojis").unwrap();
        assert_eq!(read["note"]["body"], "Nunca usar emojis.");
        assert_eq!(read_in(dir, "decisions/sem-emojis").unwrap_err(), PROJECT);

        let saved = save_in(dir, "Shell".into(), "Uso fish.".into()).unwrap();
        let id = saved["note"]["id"].as_str().unwrap().to_owned();
        assert!(id.starts_with("pessoal:"), "{id}");
        assert_eq!(read_in(dir, &id).unwrap()["note"]["body"], "Uso fish.");
    }
}
