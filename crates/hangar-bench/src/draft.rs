//! O rascunho da Nova rodada e do Escrever caso, um só por servidor: a escolha sobrevive a fechar a tela, o app ou
//! trocar de aparelho. O `request_id` da próxima rodada mora aqui e só muda depois que ela começou, para dois cliques
//! ou dois aparelhos mandarem o mesmo. O do próximo duelo e o do próximo pedido livre são outros: um id é de um tipo de
//! rodada só.
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// O que a tela guarda de cada parte, em JSON compacto.
pub(crate) const MAX_BYTES: usize = 32 * 1024;

const FILE: &str = "draft.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Draft {
    pub revision: u64,
    pub request_id: String,
    #[serde(default)]
    pub new_run: Value,
    #[serde(default)]
    pub case: Value,
    #[serde(default)]
    pub new_duel: Value,
    /// Vazio no rascunho de antes do duelo, até a próxima leitura.
    #[serde(default)]
    pub duel_request_id: String,
    #[serde(default)]
    pub new_request: Value,
    /// O do próximo pedido livre; vazio no rascunho de antes dele, até a próxima leitura.
    #[serde(default)]
    pub ask_request_id: String,
}

impl Draft {
    /// O id do próximo começo de cada tipo de rodada.
    pub(crate) fn request_ids(&self) -> [&String; 3] {
        [&self.request_id, &self.duel_request_id, &self.ask_request_id]
    }

    fn request_ids_mut(&mut self) -> [&mut String; 3] {
        [&mut self.request_id, &mut self.duel_request_id, &mut self.ask_request_id]
    }
}

/// Corpo do `PUT /api/bench/draft`: a parte ausente fica como está; `null` a apaga.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftUpdate {
    pub expected_revision: u64,
    #[serde(default, deserialize_with = "present")]
    pub new_run: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    pub case: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    pub new_duel: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    pub new_request: Option<Value>,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PutError {
    /// Outro aparelho gravou antes: a versão de agora vai junto.
    Conflict(Draft),
    TooLarge,
    Io(String),
}

pub(crate) fn new_request_id() -> String {
    format!("req-{}", hangar_core::ids::random_hex(12))
}

pub(crate) struct Drafts {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Drafts {
    pub(crate) fn new(root: &std::path::Path) -> Self {
        Self { path: root.join(FILE), lock: Mutex::new(()) }
    }

    fn read(&self) -> Option<Draft> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        match serde_json::from_str(&text) {
            Ok(draft) => Some(draft),
            Err(error) => {
                eprintln!("hangar-server bench: {}: {error}; o rascunho recomeça", self.path.display());
                None
            }
        }
    }

    fn write(&self, draft: &Draft) -> Result<(), String> {
        let at = |error: &dyn std::fmt::Display| format!("{}: {error}", self.path.display());
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| at(&error))?;
        }
        let bytes = serde_json::to_vec_pretty(draft).map_err(|error| at(&error))?;
        hangar_core::fs::atomic_write(&self.path, &bytes).map_err(|error| at(&error))
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Segura o rascunho: o teste para a reserva de uma rodada antes de ela girar o `request_id`.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.guard()
    }

    /// A Nova rodada ou o Escrever caso já apontam uma suíte; sem rascunho gravado, não. Nunca cria o arquivo.
    pub(crate) fn names_suite(&self) -> bool {
        self.read().is_some_and(|draft| [&draft.new_run, &draft.case].into_iter().any(|part| part["suite"].as_str().is_some_and(|suite| !suite.trim().is_empty())))
    }

    /// Os competidores escolhidos na Nova rodada, no Novo duelo e no pedido livre. Nunca cria o arquivo.
    pub(crate) fn competitors(&self) -> Vec<String> {
        let Some(draft) = self.read() else { return Vec::new() };
        let chosen = [&draft.new_run, &draft.new_duel, &draft.new_request].into_iter().filter_map(|part| part["competitors"].as_array()).flatten();
        chosen.filter_map(|id| id.as_str().or_else(|| id["id"].as_str())).map(str::to_owned).collect()
    }

    /// O rascunho de agora; o primeiro já nasce gravado, para todo aparelho ler o mesmo `request_id`.
    pub(crate) fn get(&self) -> Result<Draft, String> {
        let _guard = self.guard();
        if let Some(mut draft) = self.read() {
            let empty: Vec<&mut String> = draft.request_ids_mut().into_iter().filter(|id| id.is_empty()).collect();
            if !empty.is_empty() {
                empty.into_iter().for_each(|id| *id = new_request_id());
                self.write(&draft)?;
            }
            return Ok(draft);
        }
        let draft = Draft {
            revision: 1,
            request_id: new_request_id(),
            new_run: Value::Null,
            case: Value::Null,
            new_duel: Value::Null,
            duel_request_id: new_request_id(),
            new_request: Value::Null,
            ask_request_id: new_request_id(),
        };
        self.write(&draft)?;
        Ok(draft)
    }

    pub(crate) fn put(&self, update: DraftUpdate) -> Result<Draft, PutError> {
        let size = |value: &Option<Value>| value.as_ref().map_or(0, |value| value.to_string().len());
        if [&update.new_run, &update.case, &update.new_duel, &update.new_request].into_iter().any(|part| size(part) > MAX_BYTES) {
            return Err(PutError::TooLarge);
        }
        let current = self.get().map_err(PutError::Io)?;
        let _guard = self.guard();
        let current = self.read().unwrap_or(current);
        if current.revision != update.expected_revision {
            return Err(PutError::Conflict(current));
        }
        let next = Draft {
            revision: current.revision + 1,
            request_id: current.request_id,
            new_run: update.new_run.unwrap_or(current.new_run),
            case: update.case.unwrap_or(current.case),
            new_duel: update.new_duel.unwrap_or(current.new_duel),
            duel_request_id: current.duel_request_id,
            new_request: update.new_request.unwrap_or(current.new_request),
            ask_request_id: current.ask_request_id,
        };
        self.write(&next).map_err(PutError::Io)?;
        Ok(next)
    }

    /// A rodada pedida com o `request_id` do rascunho começou: a próxima ganha outro.
    ///
    /// # Errors
    ///
    /// Rascunho que não grava: ele fica com o id usado, e quem o lê antes repara (ver `Service::draft`).
    pub(crate) fn rotate(&self, used: &str) -> Result<(), String> {
        let _guard = self.guard();
        let Some(mut draft) = self.read() else { return Ok(()) };
        let Some(id) = draft.request_ids_mut().into_iter().find(|id| id.as_str() == used) else { return Ok(()) };
        *id = new_request_id();
        draft.revision += 1;
        self.write(&draft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(expected_revision: u64, body: Value) -> DraftUpdate {
        let mut body = body;
        body["expected_revision"] = json!(expected_revision);
        serde_json::from_value(body).unwrap()
    }

    #[test]
    fn the_draft_keeps_the_choices_refuses_a_stale_revision_and_keeps_the_request_id() {
        let dir = tempfile::tempdir().unwrap();
        let drafts = Drafts::new(dir.path());
        let first = drafts.get().unwrap();
        assert_eq!(Drafts::new(dir.path()).get().unwrap(), first, "outro aparelho lê o mesmo rascunho e o mesmo request_id");
        let saved = drafts.put(update(first.revision, json!({"new_run": {"suite": "/s", "repeat": 3}}))).unwrap();
        assert_eq!((saved.revision, &saved.request_id, &saved.new_run["repeat"], &saved.case), (first.revision + 1, &first.request_id, &json!(3), &Value::Null));
        let PutError::Conflict(now) = drafts.put(update(first.revision, json!({"new_run": {"repeat": 1}}))).unwrap_err() else { panic!("sem conflito") };
        assert_eq!(now, saved, "o conflito devolve o rascunho de agora");
        let case = drafts.put(update(saved.revision, json!({"case": {"prompt": "x"}}))).unwrap();
        assert_eq!((&case.new_run["repeat"], &case.case["prompt"]), (&json!(3), &json!("x")), "a parte ausente fica");
        let cleared = drafts.put(update(case.revision, json!({"case": null}))).unwrap();
        assert_eq!(cleared.case, Value::Null);
        let big = json!({"new_run": {"text": "x".repeat(MAX_BYTES)}});
        assert_eq!(drafts.put(update(cleared.revision, big)), Err(PutError::TooLarge));
    }

    #[test]
    fn the_duel_has_its_own_choices_and_request_id() {
        let dir = tempfile::tempdir().unwrap();
        // Rascunho de antes do duelo: ganha o id na primeira leitura, sem mudar a revisão que os aparelhos têm.
        std::fs::write(dir.path().join(FILE), json!({"revision": 4, "request_id": "req-a", "new_run": {"competitors": ["a"]}}).to_string()).unwrap();
        let drafts = Drafts::new(dir.path());
        let first = drafts.get().unwrap();
        assert_eq!((first.revision, first.request_id.as_str(), &first.new_duel), (4, "req-a", &Value::Null));
        assert!(!first.duel_request_id.is_empty() && first.duel_request_id != first.request_id);
        assert_eq!(Drafts::new(dir.path()).get().unwrap(), first, "outro aparelho lê o mesmo id");
        let saved = drafts.put(update(4, json!({"new_duel": {"competitors": ["b", "c"], "asks": ["duel-sales"], "own": ""}}))).unwrap();
        assert_eq!((&saved.new_run, &saved.new_duel["asks"]), (&first.new_run, &json!(["duel-sales"])));
        assert_eq!(drafts.competitors(), ["a", "b", "c"], "os dois protegem o competidor escolhido");
        drafts.rotate(&saved.duel_request_id).unwrap();
        let next = drafts.get().unwrap();
        assert_eq!((next.revision, &next.request_id), (saved.revision + 1, &saved.request_id), "o id da rodada de testes fica");
        assert_ne!(next.duel_request_id, saved.duel_request_id);
    }

    #[test]
    fn the_free_request_has_its_own_choices_and_request_id() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), json!({"revision": 4, "request_id": "req-a", "duel_request_id": "req-b"}).to_string()).unwrap();
        let drafts = Drafts::new(dir.path());
        let first = drafts.get().unwrap();
        assert_eq!((first.revision, first.duel_request_id.as_str()), (4, "req-b"), "só ganha o id que faltava");
        assert!(first.ask_request_id.starts_with("req-") && !["req-a", "req-b"].contains(&first.ask_request_id.as_str()));
        let saved = drafts.put(update(4, json!({"new_request": {"competitors": ["d"], "text": "oi"}}))).unwrap();
        assert_eq!((&saved.new_request["text"], drafts.competitors()), (&json!("oi"), vec!["d".to_owned()]));
        drafts.rotate(&saved.ask_request_id).unwrap();
        let next = drafts.get().unwrap();
        assert_eq!((&next.request_id, &next.duel_request_id), (&saved.request_id, &saved.duel_request_id));
        assert_ne!(next.ask_request_id, saved.ask_request_id);
    }

    #[test]
    fn only_the_start_of_the_draft_request_rotates_it() {
        let dir = tempfile::tempdir().unwrap();
        let drafts = Drafts::new(dir.path());
        let first = drafts.get().unwrap();
        drafts.rotate("outro-pedido").unwrap();
        assert_eq!(drafts.get().unwrap(), first);
        drafts.rotate(&first.request_id).unwrap();
        let next = drafts.get().unwrap();
        assert_ne!(next.request_id, first.request_id);
        assert_eq!(next.revision, first.revision + 1, "quem tinha a versão anterior recebe conflito e relê");
        drafts.rotate(&first.request_id).unwrap();
        assert_eq!(drafts.get().unwrap(), next, "o segundo clique com o id velho não gira de novo");
    }
}
