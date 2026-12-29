//! A pasta de trabalho do assistente próprio: o que o app grava e onde a sessão pedida por ele nasce.
use serde_json::{Value, json};
use std::path::{MAIN_SEPARATOR_STR, PathBuf};

struct Rig { home: tempfile::TempDir, base: String, task: tokio::task::JoinHandle<()> }

impl Drop for Rig { fn drop(&mut self) { self.task.abort(); } }

impl Rig {
    /// `~/outros` e `~/projetos` na lista de pastas de projetos, nesta ordem.
    async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        for dir in ["outros", "projetos", ".claude"] { std::fs::create_dir(home.path().join(dir)).unwrap(); }
        std::fs::write(home.path().join(".claude/runtime-config.json"), json!({"scan_roots": "~/outros,~/projetos"}).to_string()).unwrap();
        let (base, task) = crate::common::serve_home(home.path(), |_| {}).await;
        Self { home, base, task }
    }

    fn at(&self, path: &str) -> PathBuf {
        let mut full = hangar_workspace::real(self.home.path());
        full.extend(path.split('/'));
        full
    }

    async fn send(&self, method: reqwest::Method, path: &str, token: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, format!("{}{path}", self.base)).bearer_auth(token);
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn put(&self, body: Value) -> (u16, Value) { self.send(reqwest::Method::PUT, "/api/own-assistant", "fixture-owner", Some(body)).await }

    /// Com uma branch que a pasta não tem, a abertura passa da pasta e para antes de subir agente nenhum.
    async fn open(&self, body: Value) -> (u16, Value) {
        let mut asked = json!({"provider": "claude", "headless": true, "branch": "nao-existe"});
        asked.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        self.send(reqwest::Method::POST, "/api/sessions", "fixture-owner", Some(asked)).await
    }
}

/// O caminho para ler vem com o separador do sistema do servidor.
fn shown(path: &str) -> String { path.replace('/', MAIN_SEPARATOR_STR) }

fn code(reply: &(u16, Value)) -> &str { reply.1["detail"]["code"].as_str().unwrap_or_default() }

#[tokio::test]
async fn the_folder_follows_the_assistant_name_until_one_is_chosen() {
    let rig = Rig::start().await;
    let get = || rig.send(reqwest::Method::GET, "/api/own-assistant", "fixture-owner", None);
    assert_eq!(get().await, (200, json!({"name": "", "folder": "", "base": shown("~/projetos/Assistente")})));
    assert_eq!(rig.put(json!({"name": " Jarvis "})).await.1["base"], shown("~/projetos/Jarvis"));
    let chosen = rig.at("outros");
    let saved = json!({"name": "Jarvis", "folder": chosen, "base": shown("~/outros")});
    assert_eq!(rig.put(json!({"folder": "~/outros"})).await, (200, saved.clone()));
    let refused = rig.put(json!({"folder": "~/sumiu"})).await;
    assert_eq!((refused.0, code(&refused)), (400, "erro_cwd_inexistente"));
    assert_eq!(rig.put(json!({"folder": "x", "extra": 1})).await.0, 422);
    let stranger = rig.send(reqwest::Method::PUT, "/api/own-assistant", "errado", Some(json!({"folder": ""}))).await;
    assert!(matches!(stranger.0, 401 | 403), "{stranger:?}");
    assert_eq!(get().await, (200, saved));
    assert_eq!(rig.put(json!({"folder": ""})).await.1["base"], shown("~/projetos/Jarvis"));
}

#[tokio::test]
async fn a_session_asked_by_the_assistant_opens_inside_its_folder() {
    let rig = Rig::start().await;
    rig.put(json!({"name": "Jarvis"})).await;
    let folder = rig.at("projetos/Jarvis/own-assistant-fixture");
    // A segunda vez aproveita a pasta da primeira.
    for _ in 0..2 {
        let reply = rig.open(json!({"name": "own-assistant-fixture", "assistant_folder": true})).await;
        assert!(reply.0 >= 400 && !["erro_cwd_inexistente", "own_assistant_folder_failed"].contains(&code(&reply)), "{reply:?}");
        assert!(folder.is_dir());
    }
    // Um arquivo no lugar da pasta: a recusa diz onde a sessão nasceria, com o nome saneado dela.
    let taken = rig.at("projetos/Jarvis/pesquisa-de-voz");
    std::fs::write(&taken, "").unwrap();
    let reply = rig.open(json!({"name": "pesquisa de voz", "assistant_folder": true})).await;
    assert_eq!((reply.0, code(&reply)), (409, "own_assistant_folder_failed"));
    assert!(reply.1["detail"]["msg"].as_str().unwrap().contains(taken.to_str().unwrap()), "{reply:?}");
}

#[tokio::test]
async fn what_the_field_does_not_accept_creates_no_folder() {
    let rig = Rig::start().await;
    // A pasta escolhida que sumiu não é recriada, e quem manda `cwd` continua recusado quando ela não existe.
    let chosen = rig.at("outros");
    rig.put(json!({"folder": chosen})).await;
    std::fs::remove_dir(&chosen).unwrap();
    for body in [json!({"name": "a", "assistant_folder": true}), json!({"name": "a", "cwd": rig.at("nada")})] {
        let reply = rig.open(body).await;
        assert_eq!((reply.0, code(&reply)), (400, "erro_cwd_inexistente"));
    }
    assert!(!chosen.exists());
    for body in [json!({"name": "a", "cwd": rig.at("projetos"), "assistant_folder": true}), json!({"assistant_folder": true})] {
        assert_eq!(rig.open(body).await.0, 422);
    }
    let elsewhere = rig.open(json!({"name": "a", "assistant_folder": true, "machine": "outra"})).await;
    assert_eq!(code(&elsewhere), "placement_not_here");
    // A sessão de um convidado abre filha com o token do dono.
    std::fs::write(rig.at(".claude/guests.json"), json!({"guests": [], "sessions": {"visita": "ana"}}).to_string()).unwrap();
    rig.put(json!({"folder": ""})).await;
    let child = rig.open(json!({"name": "a", "assistant_folder": true, "creator": "visita"})).await;
    assert_eq!((child.0, code(&child)), (403, "erro_fora_da_pasta"));
    assert_eq!(std::fs::read_dir(rig.at("projetos")).unwrap().count(), 0);
}
