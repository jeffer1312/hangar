use futures_util::future::BoxFuture;
use hangar_server::accounts::{
    AccountKey, AccountService, GuardMode, Provider,
    bridge::AccountsBridge,
    catalog::Account,
    environment::AccountEnvironment,
    preparation::{CodexSetup, PrepareRequest},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

struct NativeSetup {
    calls: Mutex<Vec<String>>,
    result: Value,
    started: tokio::sync::mpsc::UnboundedSender<bool>,
    release: Option<Arc<tokio::sync::Semaphore>>,
}
impl CodexSetup for NativeSetup {
    fn update(self: Arc<Self>, _force: bool) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async move { Ok(json!({"estado":"ok"})) })
    }
    fn repair(
        self: Arc<Self>,
        _account: Account,
    ) -> BoxFuture<'static, Result<Option<bool>, String>> {
        Box::pin(async move { Ok(Some(true)) })
    }
    fn project(
        self: Arc<Self>,
        _account: Account,
        _cwd: String,
    ) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async move { Ok(()) })
    }
    fn inherit(
        self: Arc<Self>,
        account: Account,
        force: bool,
    ) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(format!("inherit:{force}"));
            let _ = self.started.send(force);
            if let Some(release) = &self.release {
                release.acquire().await.map_err(|e| e.to_string())?.forget();
            }
            std::fs::create_dir_all(&account.home).map_err(|e| e.to_string())?;
            Ok(self.result.clone())
        })
    }
}
fn bind_native(
    service: &AccountService,
    status: &str,
    release: Option<Arc<tokio::sync::Semaphore>>,
) -> (Arc<NativeSetup>, tokio::sync::mpsc::UnboundedReceiver<bool>) {
    let (started, receive) = tokio::sync::mpsc::unbounded_channel();
    let issues = if status == "ready" {
        json!([])
    } else {
        json!([{"code":"codex_account_source_sync_incomplete","params":{"status":"parcial"}}])
    };
    let setup = Arc::new(NativeSetup {
        calls: Mutex::new(vec![]),
        result: json!({"status":status,"trust_pending":false,"issues":issues}),
        started,
        release,
    });
    let native: Arc<dyn CodexSetup> = setup.clone();
    *service.codex_setup.lock().unwrap() = Some(Arc::downgrade(&native));
    (setup, receive)
}
fn bridge() -> AccountsBridge {
    AccountsBridge::new("instance".into())
}
async fn settled(service: &AccountService, account: &Account, bridge: &AccountsBridge) -> Value {
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let result = service.preparation_status(account, bridge).await;
            if result["status"] != "running"
                && service
                    .locks
                    .try_acquire(&key, GuardMode::Exclusive)
                    .is_ok()
            {
                return result;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("O preparo não encerrou a operação nativa")
}
async fn started(receive: &mut tokio::sync::mpsc::UnboundedReceiver<bool>) -> bool {
    tokio::time::timeout(Duration::from_secs(15), receive.recv())
        .await
        .unwrap()
        .unwrap()
}

#[test]
fn preparation_routes_belong_to_rust() {
    use axum::http::Method;
    use hangar_server::accounts::http::matches;
    assert!(matches(&Method::POST, "/api/claude-configs"));
    assert!(matches(&Method::GET, "/api/codex-contas"));
}
#[tokio::test]
async fn detached_preparation_keeps_guard_and_force_waits_for_effective_worker() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let (native, mut receive) = bind_native(&service, "ready", Some(release.clone()));
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    let bridge = bridge();
    assert_eq!(
        service.preparation_status(&account, &bridge).await["status"],
        "idle"
    );
    assert!(receive.try_recv().is_err());
    assert_eq!(
        service
            .prepare(&account, bridge.clone(), false)
            .await
            .unwrap()["status"],
        "running"
    );
    assert!(!started(&mut receive).await);
    assert_eq!(
        service
            .prepare(&account, bridge.clone(), true)
            .await
            .unwrap()["status"],
        "running"
    );
    assert!(receive.try_recv().is_err());
    assert!(
        service
            .locks
            .try_acquire(&key, GuardMode::Exclusive)
            .is_err()
    );
    release.add_permits(1);
    assert!(started(&mut receive).await);
    assert!(
        service
            .locks
            .try_acquire(&key, GuardMode::Exclusive)
            .is_err()
    );
    release.add_permits(1);
    let result = settled(&service, &account, &bridge).await;
    assert_eq!(result["status"], "ready");
    assert_eq!(result["trust_pending"], true);
    assert!(receive.try_recv().is_err());
    let calls = native.calls.lock().unwrap();
    assert!(calls.iter().any(|c| c == "inherit:false"));
    assert!(calls.iter().any(|c| c == "inherit:true"));
}
#[tokio::test]
async fn background_refresh_keeps_the_last_result_until_someone_forces() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let release = Arc::new(tokio::sync::Semaphore::new(1));
    let (_native, mut receive) = bind_native(&service, "ready", Some(release.clone()));
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let bridge = bridge();
    service
        .prepare(&account, bridge.clone(), false)
        .await
        .unwrap();
    assert!(!started(&mut receive).await);
    settled(&service, &account, &bridge).await;
    let refresh = tokio::spawn({
        let (service, account, bridge) = (service.clone(), account.clone(), bridge.clone());
        async move { service.refresh(&account, bridge).await }
    });
    assert!(!started(&mut receive).await);
    assert_eq!(
        service.preparation_status(&account, &bridge).await["status"],
        "ready"
    );
    let forced = service
        .prepare(&account, bridge.clone(), true)
        .await
        .unwrap();
    assert_eq!(forced["status"], "running");
    release.add_permits(2);
    assert!(started(&mut receive).await);
    assert_eq!(refresh.await.unwrap().unwrap()["status"], "ready");
}
#[tokio::test]
async fn newer_legacy_state_is_not_hidden_by_coordinator_result() {
    let root = tempfile::tempdir().unwrap();
    let env = AccountEnvironment::for_home(root.path());
    let service = AccountService::new(env.clone());
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    let result = service
        .locks
        .path(&key)
        .unwrap()
        .with_extension("prepare-result.json");
    std::fs::write(&result, json!({"status":"error","issues":[]}).to_string()).unwrap();
    let digest: String = ring::digest::digest(
        &ring::digest::SHA256,
        account.home.to_string_lossy().as_bytes(),
    )
    .as_ref()
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect();
    let legacy = root
        .path()
        .join(".hangar/codex-contas")
        .join(digest)
        .join("estado.json");
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    let partial = json!({"status":"partial","trust_pending":false,"issues":[{"code":"configuration_collision"}]});
    std::fs::write(&legacy, json!({"public":partial}).to_string()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&result)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&legacy)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(2))
        .unwrap();
    let restarted = AccountService::new(env);
    let bridge = bridge();
    assert_eq!(
        restarted.preparation_status(&account, &bridge).await,
        partial
    );
    std::fs::File::options()
        .write(true)
        .open(&result)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        restarted.preparation_status(&account, &bridge).await["status"],
        "error"
    );
}
#[tokio::test]
async fn default_account_with_only_a_partial_marker_stays_partial() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let account = service.resolve(Provider::Codex, "default").unwrap();
    std::fs::create_dir_all(&account.home).unwrap();
    let bridge = bridge();
    for (marker, status) in [
        (r#"{"version":1}"#, "ready"),
        (r#"{"version":1,"status":"partial"}"#, "partial"),
    ] {
        std::fs::write(account.home.join(".hangar-prepared-v1"), marker).unwrap();
        assert_eq!(
            service.preparation_status(&account, &bridge).await["status"],
            status
        );
    }
}
#[tokio::test]
async fn ready_preparation_is_reused_after_restart_until_explicit_force() {
    let root = tempfile::tempdir().unwrap();
    let env = AccountEnvironment::for_home(root.path());
    let first = AccountService::new(env.clone());
    let (_native, mut receive) = bind_native(&first, "ready", None);
    let account = first.create(Provider::Codex, "extra", |_| Ok(())).unwrap();
    let bridge = bridge();
    assert_eq!(
        first
            .prepare(&account, bridge.clone(), false)
            .await
            .unwrap()["status"],
        "running"
    );
    assert_eq!(settled(&first, &account, &bridge).await["status"], "ready");
    assert!(!started(&mut receive).await);
    assert!(receive.try_recv().is_err());
    let restarted = AccountService::new(env);
    let (_native, mut receive) = bind_native(&restarted, "ready", None);
    assert_eq!(
        restarted
            .prepare(&account, bridge.clone(), false)
            .await
            .unwrap()["status"],
        "ready"
    );
    assert!(receive.try_recv().is_err());
    assert_eq!(
        restarted
            .prepare(&account, bridge.clone(), true)
            .await
            .unwrap()["status"],
        "running"
    );
    assert_eq!(
        settled(&restarted, &account, &bridge).await["status"],
        "ready"
    );
    assert!(started(&mut receive).await);
    assert!(receive.try_recv().is_err());
}
#[tokio::test]
async fn partial_preparation_opens_is_reused_and_retries_after_expiry() {
    let root = tempfile::tempdir().unwrap();
    let env = AccountEnvironment::for_home(root.path());
    let service = AccountService::new(env.clone());
    let (_native, mut receive) = bind_native(&service, "partial", None);
    let account = service.resolve(Provider::Codex, "default").unwrap();
    std::fs::create_dir_all(&account.home).unwrap();
    let bridge = bridge();
    service.prepare_for_session(&account, Some(bridge.clone())).await.unwrap();
    let result = settled(&service, &account, &bridge).await;
    assert_eq!(result["status"], "partial");
    assert_eq!(
        result["issues"][0]["code"],
        "codex_account_source_sync_incomplete"
    );
    assert!(!started(&mut receive).await);
    let restarted = AccountService::new(env.clone());
    let (_native, mut receive) = bind_native(&restarted, "partial", None);
    assert_eq!(
        restarted.prepare_for_session(&account, Some(bridge.clone())).await.unwrap()["status"],
        "partial"
    );
    assert!(receive.try_recv().is_err());
    let marker = account.home.join(".hangar-prepared-v1");
    std::fs::File::options()
        .write(true)
        .open(&marker)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    let restarted = AccountService::new(env);
    let (_native, mut receive) = bind_native(&restarted, "partial", None);
    assert_eq!(
        restarted.prepare_for_session(&account, Some(bridge.clone())).await.unwrap()["status"],
        "partial"
    );
    settled(&restarted, &account, &bridge).await;
    assert!(!started(&mut receive).await);
    let marker: Value = serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();
    assert_eq!(marker["status"], "partial");
}
#[tokio::test]
async fn a_failed_first_preparation_does_not_refuse_the_open_and_is_retried() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, mut receive) = bind_native(&service, "error", None);
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let bridge = bridge();
    service.prepare_for_session(&account, Some(bridge.clone())).await.unwrap();
    assert_eq!(
        settled(&service, &account, &bridge).await["status"],
        "error"
    );
    assert!(!AccountService::prepared(&account));
    let opened = service.prepare_for_session(&account, Some(bridge.clone())).await.unwrap();
    assert_eq!(opened["status"], "error");
    assert_eq!(opened["issues"][0]["code"], "codex_account_source_sync_incomplete");
    settled(&service, &account, &bridge).await;
    assert!(!started(&mut receive).await);
    assert!(!started(&mut receive).await, "a segunda abertura pede o preparo de novo");
}
#[tokio::test]
async fn a_prepared_account_opens_after_a_failed_preparation() {
    let root = tempfile::tempdir().unwrap();
    let env = AccountEnvironment::for_home(root.path());
    let service = AccountService::new(env.clone());
    let (_native, _receive) = bind_native(&service, "ready", None);
    let account = service.create(Provider::Codex, "extra", |_| Ok(())).unwrap();
    let bridge = bridge();
    service.prepare_for_session(&account, Some(bridge.clone())).await.unwrap();
    settled(&service, &account, &bridge).await;
    let restarted = AccountService::new(env);
    let (_native, _receive) = bind_native(&restarted, "error", None);
    restarted.prepare(&account, bridge.clone(), true).await.unwrap();
    assert_eq!(settled(&restarted, &account, &bridge).await["status"], "error");
    assert!(account.home.join(".hangar-prepared-v1").is_file(), "a falha não apaga a marca");
    let opened = restarted.prepare_for_session(&account, Some(bridge.clone())).await.unwrap();
    assert_eq!(opened["status"], "error");
    settled(&restarted, &account, &bridge).await;
}
#[tokio::test]
async fn the_first_open_does_not_wait_for_the_preparation() {
    for id in ["default", "extra"] {
        let root = tempfile::tempdir().unwrap();
        let service = AccountService::new(AccountEnvironment::for_home(root.path()));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let (_native, mut receive) = bind_native(&service, "ready", Some(release.clone()));
        let account = if id == "default" {
            service.resolve(Provider::Codex, id).unwrap()
        } else {
            service.create(Provider::Codex, id, |_| Ok(())).unwrap()
        };
        std::fs::create_dir_all(&account.home).unwrap();
        let bridge = bridge();
        service.prepare(&account, bridge.clone(), false).await.unwrap();
        assert!(!started(&mut receive).await);
        // O preparo está preso até o fim da abertura.
        tokio::time::timeout(Duration::from_secs(15), service.prepare_for_session(&account, Some(bridge.clone())))
            .await
            .expect("a abertura esperou o preparo")
            .unwrap();
        assert!(!AccountService::prepared(&account));
        // Se o servidor cair agora, a manutenção reconhece a conta cortada.
        let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
        assert_eq!(service.stored_status(&account, &key)["status"], "running");
        assert!(receive.try_recv().is_err(), "a abertura usa o preparo que já está em andamento");
        release.add_permits(1);
        settled(&service, &account, &bridge).await;
        assert_eq!(service.prepare_for_session(&account, Some(bridge.clone())).await.unwrap()["status"], "ready");
    }
}
/// O servidor caiu antes de o preparo guardar o pedido: só o "running" gravado sobrou.
#[tokio::test]
async fn a_recorded_run_without_a_worker_is_not_shown_as_running() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, _receive) = bind_native(&service, "ready", None);
    let account = service.create(Provider::Codex, "extra", |_| Ok(())).unwrap();
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    std::fs::write(service.locks.path(&key).unwrap().with_extension("prepare-result.json"), json!({"status":"running","issues":[]}).to_string()).unwrap();
    let bridge = bridge();
    let status = service.preparation_status(&account, &bridge).await;
    assert_eq!((&status["status"], &status["issues"][0]["code"]), (&json!("error"), &json!("account_prepare_interrupted")));
    assert_eq!(service.stored_status(&account, &key)["status"], "running", "a manutenção reconhece a conta cortada por ele");
    service.prepare(&account, bridge.clone(), false).await.unwrap();
    assert_eq!(service.preparation_status(&account, &bridge).await["status"], "running");
    assert_eq!(settled(&service, &account, &bridge).await["status"], "ready");
}
fn interrupted(service: &AccountService, account: &Account, force: bool) -> std::path::PathBuf {
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    let request = PrepareRequest {
        operation: "0123456789abcdef0123456789abcdef".into(),
        instance: "previous".into(),
        key: key.clone(),
        account_id: account.id.clone(),
        seed: false,
        force: false,
        cwd: None,
    };
    let path = service.preparation_path(&key).unwrap();
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    if force {
        std::fs::write(
            service
                .locks
                .path(&key)
                .unwrap()
                .with_extension("prepare-force.json"),
            "true",
        )
        .unwrap();
    }
    path
}
#[tokio::test]
async fn stale_operation_is_interrupted_without_restarting_from_status_read() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, mut receive) = bind_native(&service, "ready", None);
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let path = interrupted(&service, &account, false);
    let bridge = bridge();
    let result = settled(&service, &account, &bridge).await;
    assert_eq!(result["status"], "error");
    assert_eq!(result["issues"][0]["code"], "account_prepare_interrupted");
    assert!(!path.exists());
    assert!(receive.try_recv().is_err());
    assert_eq!(
        service.preparation_status(&account, &bridge).await["issues"][0]["code"],
        "account_prepare_interrupted"
    );
    assert!(receive.try_recv().is_err());
}
#[tokio::test]
async fn pending_force_survives_interrupted_operation() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, mut receive) = bind_native(&service, "ready", None);
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let path = interrupted(&service, &account, true);
    let bridge = bridge();
    assert_eq!(
        settled(&service, &account, &bridge).await["status"],
        "ready"
    );
    assert!(started(&mut receive).await);
    assert!(receive.try_recv().is_err());
    assert!(!path.exists());
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    assert!(
        !service
            .locks
            .path(&key)
            .unwrap()
            .with_extension("prepare-force.json")
            .exists()
    );
}
#[tokio::test]
async fn pretrust_works_before_the_first_preparation_and_requires_a_valid_directory() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, mut receive) = bind_native(&service, "ready", None);
    let account = service
        .create(Provider::Codex, "extra", |_| Ok(()))
        .unwrap();
    let bridge = bridge();
    let cwd = root.path().display().to_string();
    for status in ["idle", "ready"] {
        if status == "ready" {
            service.prepare(&account, bridge.clone(), false).await.unwrap();
            settled(&service, &account, &bridge).await;
            assert!(!started(&mut receive).await);
        }
        assert_eq!(service.pretrust(&account, bridge.clone(), cwd.clone()).await.unwrap()["status"], status);
        // A confiança é local: não pede preparo.
        assert!(receive.try_recv().is_err());
        let config: toml::Table = toml::from_str(&std::fs::read_to_string(account.home.join("config.toml")).unwrap()).unwrap();
        assert_eq!(config["projects"][cwd.as_str()]["trust_level"].as_str(), Some("trusted"));
    }
    for invalid in ["relative".to_owned(), root.path().join("missing").display().to_string()] {
        let error = service.pretrust(&account, bridge.clone(), invalid).await.unwrap_err();
        assert_eq!(error.code, "account_prepare_cwd_invalid");
    }
}
#[tokio::test]
async fn an_account_in_login_or_removal_refuses_the_open() {
    let root = tempfile::tempdir().unwrap();
    let service = AccountService::new(AccountEnvironment::for_home(root.path()));
    let (_native, _receive) = bind_native(&service, "ready", None);
    let account = service.create(Provider::Codex, "extra", |_| Ok(())).unwrap();
    let key = AccountKey::new(Provider::Codex, &account.home).unwrap();
    let guard = service.locks.try_acquire(&key, GuardMode::Exclusive).unwrap();
    let cwd = root.path().display().to_string();
    for bridge in [Some(bridge()), None] {
        let refused = service.prepare_for_session(&account, bridge).await.unwrap_err();
        assert_eq!((refused.status, refused.code), (409, "account_busy"));
    }
    let refused = service.pretrust(&account, bridge(), cwd.clone()).await.unwrap_err();
    assert_eq!((refused.status, refused.code), (409, "account_busy"));
    drop(guard);
    service.prepare_for_session(&account, Some(bridge())).await.unwrap();
    settled(&service, &account, &bridge()).await;
    std::fs::remove_dir_all(&account.home).unwrap();
    for bridge in [Some(bridge()), None] {
        let refused = service.prepare_for_session(&account, bridge).await.unwrap_err();
        assert_eq!((refused.status, refused.code), (404, "codex_account_not_found"));
    }
    let refused = service.pretrust(&account, bridge(), cwd).await.unwrap_err();
    assert_eq!((refused.status, refused.code), (404, "codex_account_not_found"));
    assert!(!account.home.exists(), "a confiança não recria a conta apagada");
}
