//! O Assistente liga sozinho uma vez só e só com integração de login válido, se desliga quando, ligado assim, fica
//! sem nenhuma, não liga com peer ligado ou configurado, e, com duas máquinas ligadas, fica a que ligou primeiro.
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, TimeZone, Utc};
use futures_util::future::BoxFuture;
use hangar_api::assistant::{Message, MessageKind, RoundStatus, RoundTrigger, Settings, Status};
use hangar_assistant::{Next, RoundOutcome, next_round};
use hangar_integrations::{
    AuthConfig, DiscoveredTool, IntegrationConfig, IntegrationSecrets, MemoryKeyStore, OAuthTokens, PermissionPolicy, Transport,
};
use hangar_server::assistant::enable::{Machine, Probe, auto_disable, auto_enable, run, save_patch, set_beta, settle_conflict};
use hangar_server::groups::peers::{PeerBook, PeerClient};
use hangar_server::integrations::IntegrationsService;
use hangar_server::routes::AppState;
use serde_json::json;
use zeroize::Zeroizing;

use crate::fake::config;

/// Esta máquina tem um motor com programa e conta lida; a integração de leitura e os peers respondem o que o teste manda.
struct Fake {
    peers: Vec<(String, Result<Status, String>)>,
    now: DateTime<Utc>,
    reads: Result<bool, String>,
}

impl Probe for Fake {
    fn engine_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    fn read_integration(&self) -> BoxFuture<'_, Result<bool, String>> {
        let reads = self.reads.clone();
        Box::pin(async move { reads })
    }

    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Status, String>)>> {
        let peers = self.peers.clone();
        Box::pin(async move { peers })
    }

    fn now(&self) -> DateTime<Utc> {
        self.now
    }
}

fn peer(answer: Result<Status, String>) -> Fake {
    Fake { peers: vec![("notebook".to_owned(), answer)], now: now(), reads: Ok(true) }
}

/// A resposta de um peer com esta configuração.
fn answer(settings: Settings) -> Result<Status, String> {
    Ok(Status { settings, ..Status::default() })
}

/// Um peer ativo (ligado e no Beta), chamado "notebook", que ligou em `enabled_at`.
fn active(enabled_at: Option<&str>) -> Result<Status, String> {
    let settings = Settings { enabled: true, beta: true, enabled_at: enabled_at.map(str::to_owned), ..Settings::default() };
    Ok(Status { settings, machine: "notebook".into(), ..Status::default() })
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 15, 11, 0, 0).unwrap()
}

fn app_state(dir: &Path) -> AppState {
    let mut state = AppState::new(config("127.0.0.1"));
    state.hangar_dir = dir.to_path_buf();
    state
}

fn state(dir: &Path) -> Arc<AppState> {
    Arc::new(app_state(dir))
}

fn settings(state: &AppState) -> Settings {
    state.assistant.store(&state.hangar_dir).unwrap().settings().unwrap()
}

/// O Beta ligado direto no banco, sem contar como o dono mexer.
fn beta_on(state: &AppState) {
    state.assistant.store(&state.hangar_dir).unwrap().save_settings(Settings { beta: true, ..Settings::default() }, now()).unwrap();
}

fn messages(state: &AppState) -> Vec<Message> {
    state.assistant.store(&state.hangar_dir).unwrap().messages(None, 50).unwrap()
}

#[tokio::test]
async fn assistant_enable_first_integration_turns_on_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    beta_on(&state);
    let fake = peer(Ok(Status::default()));

    assert!(auto_enable(&state, &fake).await.unwrap(), "a primeira integração de leitura liga o Assistente");
    let on = settings(&state);
    assert!(on.enabled);
    assert!(!on.configured, "ligar sozinho não conta como o dono mexer");
    assert_eq!(on.enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"));
    let welcome = messages(&state);
    assert_eq!(welcome.len(), 1);
    assert_eq!(welcome[0].kind, MessageKind::System);

    let later = Fake { now: now() + chrono::Duration::hours(1), ..fake };
    assert!(!auto_enable(&state, &later).await.unwrap(), "a segunda integração não liga de novo");
    assert_eq!(messages(&state).len(), 1, "a boas-vindas não se repete");
    assert_eq!(settings(&state).enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"));
}

#[tokio::test]
async fn assistant_enable_silent_peer_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    beta_on(&state);

    let fake = peer(Err("peer_unreachable".to_owned()));
    assert!(auto_enable(&state, &fake).await.unwrap(), "peer calado não bloqueia o liga-sozinho");
    assert!(settings(&state).enabled);
}

#[tokio::test]
async fn assistant_enable_peer_on_or_configured_keeps_it_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    beta_on(&state);

    let on = peer(active(None));
    assert!(!auto_enable(&state, &on).await.unwrap());
    assert!(!settings(&state).enabled, "peer ligado bloqueia");

    let turned_off = peer(answer(Settings { configured: true, ..Settings::default() }));
    assert!(!auto_enable(&state, &turned_off).await.unwrap());
    assert!(!settings(&state).enabled, "desligar numa máquina não deixa outra ligar sozinha");
    assert!(messages(&state).is_empty());
}

#[tokio::test]
async fn assistant_enable_stays_off_outside_the_beta() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());

    assert!(!auto_enable(&state, &peer(Ok(Status::default()))).await.unwrap(), "fora do Beta o liga-sozinho não roda");
    assert!(!settings(&state).enabled);
    assert!(messages(&state).is_empty());
}

#[tokio::test]
async fn assistant_enable_beta_switch_does_not_count_as_the_owner_configuring() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();

    let saved = set_beta(&state, &store, true, now()).unwrap();
    assert!(saved.beta && !saved.enabled, "ligar o Beta não liga o Assistente");
    assert!(!saved.configured, "o interruptor do Beta não é o dono mexendo no Assistente");
    assert!(auto_enable(&state, &peer(Ok(Status::default()))).await.unwrap(), "com o Beta, o liga-sozinho segue como antes");

    let patch = json!({"beta": false, "enabled": true, "times": ["09:00"]});
    let saved = save_patch(&state, &store, patch.as_object().unwrap(), now()).unwrap();
    assert!(saved.configured, "a tela do Assistente é o dono mexendo");
    assert!(saved.beta, "o `PUT /settings` não muda o Beta");
}

#[tokio::test]
async fn assistant_enable_beta_back_on_counts_as_turning_on_again() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    // Ligado há dias, com o Beta desligado desde a última rodada agendada.
    let days_ago = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
    let on = Settings { enabled: true, beta: false, enabled_at: Some("2026-12-10T09:00:00Z".into()), ..Settings::default() };
    store.save_settings(on, days_ago).unwrap();
    let last = store.start_round_from(RoundTrigger::Schedule, None, None, days_ago).unwrap();
    let last = store.finish_round_with(&last.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), days_ago + chrono::Duration::minutes(1)).unwrap();

    let saved = set_beta(&state, &store, true, now()).unwrap();

    assert_eq!(saved.enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"), "religar o Beta conta como ligar de novo");
    assert!(!saved.configured, "o interruptor do Beta continua não sendo o dono mexendo");
    let next = next_round(&saved, Some(&last), now(), &chrono_tz::UTC);
    assert!(matches!(next, Some(Next::At(at)) if at > now()), "sem rodada de recuperação cobrindo os dias parados: {next:?}");
}

#[tokio::test]
async fn assistant_enable_two_on_the_newer_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    let mine = Settings { enabled: true, beta: true, enabled_at: Some("2026-12-15T10:00:00Z".into()), ..Settings::default() };
    store.save_settings(mine, now()).unwrap();

    let newer = peer(active(Some("2026-12-15T10:30:00Z")));
    assert_eq!(settle_conflict(&state, &newer).await.unwrap(), None, "esta ligou primeiro e fica");
    assert!(settings(&state).enabled);
    assert!(messages(&state).is_empty());

    let outside_beta = Settings { enabled: true, enabled_at: Some("2026-12-14T09:00:00Z".into()), ..Settings::default() };
    assert_eq!(settle_conflict(&state, &peer(answer(outside_beta))).await.unwrap(), None, "fora do Beta o peer não disputa");
    assert!(settings(&state).enabled);

    let older = peer(active(Some("2026-12-14T09:00:00Z")));
    assert_eq!(settle_conflict(&state, &older).await.unwrap().as_deref(), Some("notebook"));
    let off = settings(&state);
    assert!(!off.enabled, "a que ligou depois se desliga");
    assert_eq!(off.enabled_at, None);
    assert!(off.configured, "a que se desligou não religa sozinha quando a outra for desligada");
    let notice = messages(&state).pop().expect("o desligar fica à vista na conversa");
    assert_eq!(notice.kind, MessageKind::System);
    assert!(notice.text.contains("notebook"), "a mensagem diz qual máquina ficou: {}", notice.text);
}

#[tokio::test(start_paused = true)]
async fn assistant_enable_turning_on_by_hand_checks_the_machines_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    beta_on(&state);
    let mut changed = state.assistant.changed();
    // O notebook ligou antes; a conferência de 15 min não chegaria dentro do prazo do teste.
    let older = peer(active(Some("2026-12-14T09:00:00Z")));
    tokio::spawn(run(state.clone(), older));
    // Relógio parado: ele só avança quando o laço já fez a primeira conferência e espera os 15 min.
    tokio::time::sleep(Duration::from_secs(1)).await;

    save_patch(&state, &store, json!({"enabled": true, "beta": true}).as_object().unwrap(), now()).unwrap();

    tokio::time::timeout(Duration::from_secs(10), async {
        while settings(&state).enabled {
            changed.changed().await.unwrap();
        }
    })
    .await
    .expect("ligar à mão confere as máquinas na hora e esta, a mais nova, se desliga");
    assert!(messages(&state).iter().any(|m| m.text.contains("notebook")));
}

#[tokio::test]
async fn assistant_enable_old_peer_counts_as_off_and_this_machine_is_not_a_peer() {
    // Versão sem o Assistente: 404 sem `code`.
    let app = Router::new().route(
        "/api/assistant",
        get(|| async {
            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header("content-type", "application/json")
                .body(Body::from(json!({"detail": "Not Found"}).to_string()))
                .unwrap()
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("peers.json");
    let book = json!({
        "casa": {"base_url": "http://127.0.0.1:9/", "token": "dono"},
        "velho": {"base_url": format!("http://{addr}/"), "token": "dono"},
    });
    std::fs::write(&file, book.to_string()).unwrap();
    let mut state = app_state(dir.path());
    state.server_id = "casa".into();
    state.peers = Arc::new(PeerClient::new(PeerBook::new(Some(file))));

    let answers = Machine { st: Arc::new(state) }.peers().await;

    assert_eq!(answers, vec![("velho".to_owned(), Ok(Status::default()))]);
}

#[tokio::test]
async fn assistant_enable_turns_itself_off_without_a_readable_integration() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    beta_on(&state);
    assert!(auto_enable(&state, &peer(Ok(Status::default()))).await.unwrap());

    let unsure = Fake { reads: Err("cofre ilegível".to_owned()), ..peer(Ok(Status::default())) };
    assert!(!auto_disable(&state, &unsure).await.unwrap(), "sem certeza, fica ligado");
    assert!(settings(&state).enabled);

    let nothing = Fake { reads: Ok(false), ..peer(Ok(Status::default())) };
    assert!(auto_disable(&state, &nothing).await.unwrap());
    let off = settings(&state);
    assert!(!off.enabled);
    assert_eq!(off.enabled_at, None);
    assert!(!off.configured, "desligar sozinho não é o dono mexendo: religa quando ganhar uma integração");
    let notice = messages(&state).pop().expect("o desligar fica à vista na conversa");
    assert_eq!(notice.kind, MessageKind::System);
    assert_eq!(messages(&state).len(), 2, "boas-vindas e o aviso");

    assert!(!auto_enable(&state, &nothing).await.unwrap(), "sem integração de leitura não religa");
    assert!(auto_enable(&state, &peer(Ok(Status::default()))).await.unwrap(), "ganhou uma: religa sozinho");
    assert_eq!(messages(&state).len(), 2, "religar não repete a boas-vindas");
}

#[tokio::test]
async fn assistant_enable_turning_off_leaves_what_the_owner_configured() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    beta_on(&state);
    save_patch(&state, &store, json!({"enabled": true, "beta": true}).as_object().unwrap(), now()).unwrap();

    let nothing = Fake { reads: Ok(false), ..peer(Ok(Status::default())) };
    assert!(!auto_disable(&state, &nothing).await.unwrap());
    assert!(settings(&state).enabled, "ligado à mão fica ligado");
}

/// Uma integração Gmail com a ferramenta de leitura já descoberta.
fn gmail(state: &AppState, id: &str, auth: AuthConfig) {
    state.integrations.registry.create(IntegrationConfig {
        id: id.into(),
        name: id.into(),
        preset: Some("google-gmail".into()),
        enabled: true,
        transport: Transport::RemoteHttp { url: "https://gmailmcp.googleapis.com/mcp/v1self".into(), header_names: Vec::new() },
        auth,
        policy: PermissionPolicy::ReadFreeAskWrite,
        pinned: false,
        projects: Vec::new(),
        allowed_tools: BTreeSet::new(),
        account_label: None,
        created_at: 1.0,
        updated_at: 1.0,
        share: Default::default(),
        login_group: None,
        login_members: Vec::new(),
    }).unwrap();
    let read = DiscoveredTool { name: "search_threads".into(), description: None, input_schema: json!({}), read_only_hint: Some(true) };
    state.integrations.tools_cache.set(id, vec![read]);
}

#[tokio::test]
async fn assistant_enable_reads_only_integrations_with_a_valid_login() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = app_state(dir.path());
    state.integrations = Arc::new(IntegrationsService::with_key_store(dir.path(), Arc::new(MemoryKeyStore::new())));
    let state = Arc::new(state);
    let machine = Machine { st: state.clone() };

    gmail(&state, "sem-login", AuthConfig::Bearer);
    assert_eq!(machine.read_integration().await, Ok(false), "ferramenta descoberta sem login não lê nada");

    gmail(&state, "pronta", AuthConfig::None);
    assert_eq!(machine.read_integration().await, Ok(true));
    state.integrations.shutdown().await;
}

/// A integração que não se leu no catálogo pode ser a que o Assistente usa: sem outra pronta, ele não se desliga por ela.
#[tokio::test]
async fn assistant_enable_unread_catalog_entry_is_not_a_no() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = app_state(dir.path());
    state.integrations = Arc::new(IntegrationsService::with_key_store(dir.path(), Arc::new(MemoryKeyStore::new())));
    let state = Arc::new(state);
    let machine = Machine { st: state.clone() };
    let path = state.integrations.registry.path().to_owned();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"version":1,"integrations":[{"id":"quebrada","name":"Quebrada"}]}"#).unwrap();
    assert!(machine.read_integration().await.is_err());

    // A que o dono tirou do Assistente não deixa dúvida nenhuma, mesmo ilegível.
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    store.save_settings(Settings { excluded_integrations: vec!["quebrada".into()], ..Settings::default() }, now()).unwrap();
    assert_eq!(machine.read_integration().await, Ok(false));

    gmail(&state, "pronta", AuthConfig::None);
    assert_eq!(machine.read_integration().await, Ok(true), "a boa segue valendo");
    state.integrations.shutdown().await;
}

/// O login OAuth que venceu de madrugada não é certeza de que não há o que ler: o Assistente fica ligado e a rodada
/// diz que não conseguiu ler.
#[tokio::test]
async fn assistant_enable_expired_login_keeps_it_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = app_state(dir.path());
    state.integrations = Arc::new(IntegrationsService::with_key_store(dir.path(), Arc::new(MemoryKeyStore::new())));
    let state = Arc::new(state);
    let machine = Machine { st: state.clone() };

    gmail(&state, "vencida", AuthConfig::OAuthDcr);
    let expired = OAuthTokens { access_token: Zeroizing::new("tok".to_owned()), auth_expired: true, ..OAuthTokens::default() };
    state.integrations.secrets.set("vencida", IntegrationSecrets { oauth: Some(expired), ..IntegrationSecrets::default() }).await.unwrap();
    assert!(machine.read_integration().await.is_err(), "login vencido não é o mesmo que nunca ter conectado");

    beta_on(&state);
    assert!(auto_enable(&state, &peer(Ok(Status::default()))).await.unwrap());
    assert!(!auto_disable(&state, &machine).await.unwrap(), "o login venceu: fica ligado");
    assert!(settings(&state).enabled);
    state.integrations.shutdown().await;
}
