//! A pasta de trabalho do assistente próprio, onde a sessão pedida por ele nasce, e o pedido para ligar a página dele.
use hangar_own_assistant::{Outcome, Requests};
use hangar_server::connect::devices::Store;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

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

    /// No caminho real e com o separador do sistema, como o servidor responde.
    fn at(&self, path: &str) -> PathBuf { path.split('/').fold(hangar_workspace::real(self.home.path()), |at, part| at.join(part)) }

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

fn shown(path: &str) -> String { path.replace('/', std::path::MAIN_SEPARATOR_STR) }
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

/// O servidor com a fila de pedidos e a loja de aparelhos à mão.
struct Asked { rig: Rig, requests: Arc<Requests>, devices: Arc<Store> }

impl Asked {
    async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let requests = Arc::new(Requests::default());
        let devices = Arc::new(Store::new(home.path().join("connect"), None));
        let (own, store) = (requests.clone(), devices.clone());
        let (base, task) = crate::common::serve_home(home.path(), move |state| (state.own_assistant_requests, state.connect_devices) = (own, store)).await;
        Self { rig: Rig { home, base, task }, requests, devices }
    }

    fn card(&self) -> hangar_own_assistant::Card { self.requests.feed().borrow().requests[0].clone() }

    async fn answer(&self, token: &str, id: &str, body: Value) -> (u16, Value) {
        self.rig.send(reqwest::Method::POST, &format!("/api/own-assistant/requests/{id}"), token, Some(body)).await
    }

    async fn opens(&self, token: &str) -> bool { self.rig.send(reqwest::Method::GET, "/api/own-assistant", token, None).await.0 == 200 }
}

/// Teto da espera por um desfecho que já saiu.
const IN_TIME: Duration = Duration::from_secs(60);

#[tokio::test]
async fn the_page_key_is_not_the_owner_password_and_stops_when_replaced_or_taken_away() {
    let asked = Asked::start().await;
    let mut keys = Vec::new();
    for _ in 0..2 {
        let waiting = asked.requests.open("casa", "web", "Harvey", "http://127.0.0.1:8790").unwrap();
        let card = asked.card();
        let (status, key) = asked.answer("fixture-owner", &card.id, json!({"interaction_id": card.interaction_id, "decision": "allow"})).await;
        assert_eq!(status, 200);
        assert_eq!(waiting.settle(IN_TIME).await, Outcome::Connected);
        keys.push((key["device_id"].as_str().unwrap().to_owned(), key["token"].as_str().unwrap().to_owned()));
    }
    let [(first_id, first), (id, token)] = &keys[..] else { panic!("duas chaves") };
    assert!(token != "fixture-owner" && token != first);
    assert!(first_id != id && !asked.devices.is_active(first_id) && asked.devices.list().len() == 1, "ligar de novo não soma aparelho");
    assert!(!asked.opens(first).await && asked.opens(token).await);
    // A chave da página não responde pedido: ela emitiria outra para si.
    let waiting = asked.requests.open("casa", "web", "Outro", "http://127.0.0.1:8791").unwrap();
    let card = asked.card();
    let refused = asked.answer(token, &card.id, json!({"interaction_id": card.interaction_id, "decision": "allow"})).await;
    assert_eq!((refused.0, code(&refused)), (403, "connect_owner_secret_refused"));
    let declined = asked.answer(token, &card.id, json!({"interaction_id": card.interaction_id, "decision": "decline"})).await;
    assert_eq!(declined.0, 200, "recusar não emite nada: {declined:?}");
    assert_eq!(waiting.settle(IN_TIME).await, Outcome::Declined);
    let gone = asked.rig.send(reqwest::Method::DELETE, &format!("/api/connect/devices/{id}"), "fixture-owner", None).await;
    assert_eq!(gone.0, 200, "{gone:?}");
    assert!(!asked.opens(token).await && !asked.devices.is_active(id));
}

#[tokio::test]
async fn a_refusal_or_an_answer_out_of_place_issues_no_key() {
    let asked = Asked::start().await;
    let waiting = asked.requests.open("casa", "web", "Harvey", "http://127.0.0.1:8790").unwrap();
    let card = asked.card();
    let allow = |interaction: &str| json!({"interaction_id": interaction, "decision": "allow"});
    let stranger = asked.answer("errado", &card.id, allow(&card.interaction_id)).await;
    assert!(matches!(stranger.0, 401 | 403), "{stranger:?}");
    let stale = asked.answer("fixture-owner", &card.id, allow("outra")).await;
    assert_eq!((stale.0, code(&stale)), (409, "erro_interacao_desatualizada"));
    assert_eq!(asked.answer("fixture-owner", &card.id, json!({"decision": "allow"})).await.0, 422);
    let declined = asked.answer("fixture-owner", &card.id, json!({"interaction_id": card.interaction_id, "decision": "decline"})).await;
    assert_eq!(declined, (200, json!({"ok": true})));
    assert_eq!(waiting.settle(IN_TIME).await, Outcome::Declined);
    let lost = asked.answer("fixture-owner", &card.id, allow(&card.interaction_id)).await;
    assert_eq!((lost.0, code(&lost)), (404, "own_assistant_request_lost"));
    assert!(asked.devices.list().is_empty());
}
