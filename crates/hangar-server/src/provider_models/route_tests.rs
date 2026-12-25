//! As rotas de modelo com o estado do servidor; o que não precisa dele fica em `tests` e `tests_extra`.
use super::*;
use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::Method,
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../hangar-accounts-service/src/provider_models/fixtures/extra.json")).unwrap()
}
fn config() -> crate::config::Config {
    crate::config::Config::from_lookup(|key| match key {
        "HANGAR_SERVER_LISTEN" => Some("192.0.2.50:18765".into()),
        "HANGAR_INTERNAL_SECRET" => Some("fixture-internal".into()),
        "CP_AUTH_TOKEN" => Some("fixture-owner".into()),
        _ => None,
    })
    .unwrap()
}
fn state() -> Arc<crate::routes::AppState> {
    Arc::new(crate::routes::AppState::new(config()))
}

#[tokio::test]
async fn http_content_type_and_validation_precede_session_discovery() {
    let st = state();
    for case in fixture()["bodies"].as_array().unwrap() {
        let mut builder = Request::builder().method(Method::POST).uri(format!(
            "/api/sessions/absent/{}/model",
            case["provider"].as_str().unwrap()
        ));
        if let Some(mime) = case["content_type"].as_str() {
            builder = builder.header("content-type", mime);
        }
        let request = builder
            .body(Body::from(case["body"].as_str().unwrap().to_owned()))
            .unwrap();
        let response = serve(&st, request).await;
        if case["status"] == 200 {
            continue;
        }
        let status = response.status().as_u16();
        let got: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            json!({"status":status,"body":got}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{case}"
        );
    }
}

#[test]
fn kimi_last_good_marker_survives_torn_json_but_not_deleted_marker() {
    let root = tempfile::tempdir().unwrap();
    let marker = root.path().join(".hangar-state/life.json");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, r#"{"state":"working","ts":1}"#).unwrap();
    let dirs = vec![root.path().to_owned()];
    assert!(routes::kimi_working(&dirs, Some("/sessions/life.jsonl")));
    std::fs::write(&marker, "{").unwrap();
    assert!(routes::kimi_working(&dirs, Some("/sessions/life.jsonl")));
    std::fs::remove_file(marker).unwrap();
    assert!(!routes::kimi_working(&dirs, Some("/sessions/life.jsonl")));
}

#[cfg(unix)]
struct Processes {
    root: PathBuf,
    provider: String,
}
#[cfg(unix)]
impl crate::list::procs::ProcessView for Processes {
    fn children(&self, _: Duration) -> std::io::Result<Arc<crate::list::procs::ChildrenMap>> {
        Ok(Arc::default())
    }
    fn argv(&self, _: i64) -> Vec<String> {
        if self.provider == "claude" {
            vec![
                "claude".into(),
                "--session-id".into(),
                "00000000-0000-4000-8000-000000000001".into(),
            ]
        } else {
            vec![self.provider.clone()]
        }
    }
    fn cwd(&self, _: i64) -> Option<PathBuf> {
        Some(self.root.clone())
    }
    fn env_var(&self, _: i64, key: &str) -> std::io::Result<Option<std::ffi::OsString>> {
        Ok(match key {
            "CLAUDE_CONFIG_DIR" => Some(self.root.join(".claude").into_os_string()),
            "CP_PROVIDER" => Some(self.provider.clone().into()),
            _ => None,
        })
    }
    fn start_time(&self, _: i64) -> Option<f64> {
        Some(1.)
    }
    fn fds(&self, _: i64) -> Vec<PathBuf> {
        vec![]
    }
}
#[cfg(unix)]
fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
#[cfg(unix)]
fn executable(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    hangar_core::terminal_process::write_test_executable(path, text);
}
#[cfg(unix)]
fn route_state(
    root: &Path,
    provider: &str,
    catalog: Option<&Value>,
) -> Arc<crate::routes::AppState> {
    use crate::list::{
        bridge::{ListBridge, ListEnv},
        discover_other::Dirs,
        facts::FactsClient,
        mux::Mux,
    };
    let shim = root.join("mux");
    write(
        &root.join("pane"),
        "────────────────────\n\n────────────────────\n",
    );
    write(
        &root.join("picker"),
        "Select a model\n   ❯ One   p\nThinking (←→ to switch)\nLow [ High ]\n",
    );
    write(
        &root.join("result"),
        "Switched to One with thinking low for this session only.\n",
    );
    let folder = root.display();
    executable(
        &shim,
        &format!(
            r#"#!/bin/sh
case "$1" in
list-panes) printf 'fixture\t1\t123\t{folder}\t%%1\t0\t{provider}\t10\t0\t0\t0\n';;
capture-pane) cat '{folder}/pane';;
send-keys)
 printf '%s\n' "$@" >> '{folder}/keys'
 if [ -f '{folder}/after.json' ]; then cat '{folder}/after.json' > '{folder}/.claude/.hangar-pi/models/life.json'; fi
 case "$*" in
 *'/model'*) cat '{folder}/picker' > '{folder}/pane';;
 *'M-s'*) cat '{folder}/result' > '{folder}/pane';;
 esac
 ;;
esac
"#
        ),
    );
    let dirs = Dirs {
        home: root.to_owned(),
        claude: root.join(".claude"),
        codex_home: root.join(".codex"),
        pi_sessions: root.join(".pi/agent/sessions"),
        omp_config: root.join(".omp"),
        omp_agent: root.join(".omp/agent"),
        kimi_home: root.join(".kimi-code"),
    };
    write(
        &dirs.claude.join(".hangar-pi/1.json"),
        &json!({"file":root.join("life.jsonl"),"ts":10}).to_string(),
    );
    write(&root.join("life.jsonl"), "{}");
    write(
        &dirs
            .claude
            .join("projects")
            .join(hangar_workspace::worktrees::sanitize_cwd(
                &root.to_string_lossy(),
            ))
            .join("00000000-0000-4000-8000-000000000001.jsonl"),
        "{}",
    );
    write(
        &dirs.claude.join(".hangar-kimi/1.json"),
        &json!({"session_id":"life","cwd":root,"ts":10}).to_string(),
    );
    write(
        &dirs
            .kimi_home
            .join("sessions")
            .join(crate::list::discover_other::kimi_workdir_key(
                &root.to_string_lossy(),
            ))
            .join("life/agents/main/wire.jsonl"),
        "{}",
    );

    if let Some(catalog) = catalog {
        if provider == "pi" || provider == "omp" {
            write(
                &dirs.claude.join(".hangar-pi/models/life.json"),
                &catalog.to_string(),
            );
        } else if provider == "kimi" {
            let mut text = format!("default_model = {}\n", catalog["default"]);
            for m in catalog["models"].as_array().unwrap() {
                text += &format!(
                    "[models.{}]\nmodel = {}\ndisplay_name = {}\nmax_context_size = {}\nsupport_efforts = {}\ndefault_effort = {}\n",
                    m["alias"],
                    m["id"],
                    m["name"],
                    m["context_length"],
                    m["efforts"],
                    m["default_effort"]
                );
            }
            write(&dirs.kimi_home.join("config.toml"), &text);
        }
    }
    let cfg = config();
    let facts = FactsClient::new();
    let mut state = crate::routes::AppState::new(cfg);
    state.origins_home = root.to_owned();
    state.list = Arc::new(ListBridge::new(
        ListEnv {
            mux: Mux::with_program(shim.as_os_str(), Duration::from_secs(2)),
            capture_program: shim.into_os_string(),
            procs: Arc::new(Processes {
                root: root.to_owned(),
                provider: provider.into(),
            }),
            dirs: Some(dirs),
        },
        facts,
    ));
    Arc::new(state)
}
#[cfg(unix)]
#[tokio::test]
async fn public_get_routes_match_all_python_provider_and_missing_source_cases() {
    for case in fixture()["routes"].as_array().unwrap() {
        let root = tempfile::tempdir().unwrap();
        let provider = case["provider"].as_str().unwrap();
        let state = route_state(
            root.path(),
            provider,
            (case["source"] == "present").then_some(&case["catalog"]),
        );
        let request = Request::builder()
            .uri(format!(
                "/api/sessions/fixture/{}/models",
                case["endpoint"].as_str().unwrap()
            ))
            .body(Body::empty())
            .unwrap();
        let response = serve(&state, request).await;
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            json!({"status":status,"body":body}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{case}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn public_post_validation_matches_python_and_never_types_unknown_choices() {
    for case in fixture()["posts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] != 200)
    {
        let root = tempfile::tempdir().unwrap();
        let provider = case["provider"].as_str().unwrap();
        let state = route_state(root.path(), provider, Some(&case["catalog"]));
        let request = Request::builder()
            .method(Method::POST)
            .header("content-type", "application/json")
            .uri(format!("/api/sessions/fixture/{provider}/model"))
            .body(Body::from(case["body"].to_string()))
            .unwrap();
        let response = serve(&state, request).await;
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            json!({"status":status,"body":body}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{case}"
        );
        assert!(
            !root.path().join("keys").exists(),
            "a validação não pode digitar escolhas inválidas"
        );
    }
}
#[cfg(unix)]
#[tokio::test]
async fn public_post_success_routes_keep_python_response_and_keyboard_effects() {
    for case in fixture()["posts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == 200)
    {
        let root = tempfile::tempdir().unwrap();
        let provider = case["provider"].as_str().unwrap();
        let state = route_state(root.path(), provider, Some(&case["catalog"]));
        write(&root.path().join("after.json"), &case["after"].to_string());
        let request = Request::builder()
            .method(Method::POST)
            .header("content-type", "application/json")
            .uri(format!("/api/sessions/fixture/{provider}/model"))
            .body(Body::from(case["body"].to_string()))
            .unwrap();
        let response = serve(&state, request).await;
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            json!({"status":status,"body":body}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{case}"
        );
        let keys = std::fs::read_to_string(root.path().join("keys")).unwrap();
        assert_eq!(
            keys.matches('\r').count(),
            if provider == "pi" { 2 } else { 1 },
            "{keys}"
        );
        if provider == "pi" {
            assert!(keys.find("/cp-model p one").unwrap() < keys.find("/cp-think high").unwrap());
        } else {
            assert!(keys.contains("One") && !keys.contains("p/one"), "{keys}");
            assert!(keys.contains("M-s"));
        }
    }
}
#[tokio::test]
async fn websocket_path_does_not_claim_http_methods_or_authenticate_plain_http() {
    let state = state();
    for method in [Method::GET, Method::POST, Method::OPTIONS] {
        assert_eq!(allowed_method("/api/pi/inbox", None), None);
        let request = Request::builder()
            .method(method)
            .uri("/api/pi/inbox")
            .body(Body::empty())
            .unwrap();
        let response = serve(&state, request).await;
        assert_eq!(response.status(), 404);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(body, json!({"detail":"Not Found"}));
    }
    fn assert_send<T: Send>(_: T) {}
    let request = Request::builder()
        .uri("/api/model-options?provider=kimi")
        .body(Body::empty())
        .unwrap();
    assert_send(serve(&state, request));
}

#[cfg(unix)]
#[tokio::test]
async fn public_model_routes_refuse_overlay_and_kimi_working_without_typing() {
    let overlay = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../backend/tests/fixtures/pane_awaiting_input.txt"
    ));
    for provider in ["pi", "kimi"] {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture()["posts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["provider"] == provider)
            .unwrap()["catalog"]
            .clone();
        let state = route_state(root.path(), provider, Some(&catalog));
        write(&root.path().join("pane"), overlay);
        let request = Request::builder()
            .method(Method::POST)
            .header("content-type", "application/json")
            .uri(format!("/api/sessions/fixture/{provider}/model"))
            .body(Body::from(json!({"effort":"high"}).to_string()))
            .unwrap();
        let response = serve(&state, request).await;
        assert_eq!(response.status(), 409);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            body,
            json!({"detail":"pane com overlay aberto ou sessao morta — nada foi digitado"})
        );
        assert!(!root.path().join("keys").exists());
    }
    let root = tempfile::tempdir().unwrap();
    let catalog = fixture()["posts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["provider"] == "kimi")
        .unwrap()["catalog"]
        .clone();
    let state = route_state(root.path(), "kimi", Some(&catalog));
    write(
        &root.path().join(".claude/.hangar-state/life.json"),
        r#"{"state":"working","ts":1}"#,
    );
    let request = Request::builder()
        .method(Method::POST)
        .header("content-type", "application/json")
        .uri("/api/sessions/fixture/kimi/model")
        .body(Body::from(json!({"model":"p/one"}).to_string()))
        .unwrap();
    let response = serve(&state, request).await;
    assert_eq!(response.status(), 409);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(body["detail"]["code"], "erro_sessao_trabalhando");
    assert!(!root.path().join("keys").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn public_global_catalog_routes_match_python_success_absence_and_failure() {
    struct Source(Value);
    impl catalog::Source for Source {
        fn read<'a>(&'a self, provider: &'a str) -> catalog::CatalogFuture<'a> {
            Box::pin(async move {
                if self.0["source"] == "present" {
                    Ok(self.0["catalog"].as_array().unwrap().clone())
                } else {
                    Err(catalog::global_error(
                        provider,
                        self.0["message"].as_str().unwrap().into(),
                        self.0["source"] == "missing",
                    ))
                }
            })
        }
    }
    for case in fixture()["globals"].as_array().unwrap() {
        let root = tempfile::tempdir().unwrap();
        let provider = case["provider"].as_str().unwrap();
        let st = route_state(
            root.path(),
            provider,
            (case["source"] == "present" && provider == "kimi").then_some(&case["catalog"]),
        );
        let catalogs =
            catalog::Catalogs::new(Arc::new(Source(case.clone())), Duration::from_secs(600));
        let request = Request::builder()
            .uri(format!("/api/model-options?provider={provider}"))
            .body(Body::empty())
            .unwrap();
        let response = routes::serve_with_catalogs(&st, request, catalogs).await;
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        assert_eq!(
            json!({"status":status,"body":body}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{case}"
        );
    }
}

/// Esta rota roda antes da do catálogo: o agente que ela não deixa passar fica sem lista de modelos na criação.
#[tokio::test]
async fn agents_with_their_own_catalog_pass_the_account_route() {
    let st = state();
    for provider in ["pi", "omp", "kimi", "antigravity", "opencode"] {
        let query = format!("provider={provider}");
        assert!(crate::engines::model_http::response(&st, &Method::GET, "/api/model-options", Some(&query)).await.is_none(), "{provider}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn public_pi_post_readback_preserves_success_refusal_no_republication_and_clamp() {
    let fixture: Value = serde_json::from_str(include_str!("../../../hangar-accounts-service/src/provider_models/fixtures/pi-readback.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let root = tempfile::tempdir().unwrap();
        let st = route_state(root.path(), "pi", Some(&case["before"]));
        write(&root.path().join("after.json"), &case["after"].to_string());
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/sessions/fixture/pi/model")
            .header("content-type", "application/json")
            .body(Body::from(case["body"].to_string()))
            .unwrap();
        let response = serve(&st, request).await;
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
                .unwrap();
        let expected = &case["expected"];
        let wanted = if let Some(ok) = expected.get("ok") {
            json!({"status":200,"body":ok})
        } else {
            json!({"status":expected["error"]["status"],"body":{"detail":expected["error"]["detail"]}})
        };
        assert_eq!(
            json!({"status":status,"body":body}),
            wanted,
            "{}",
            case["name"]
        );
        let keys = std::fs::read_to_string(root.path().join("keys")).unwrap();
        assert_eq!(
            keys.matches('\r').count(),
            if case["body"].get("effort").is_some() && case["body"].get("model").is_some() {
                2
            } else {
                1
            },
            "{keys}"
        );
    }
}

#[test]
fn the_antigravity_body_takes_only_the_model() {
    assert_eq!(routes::parse_body(br#"{"model":"gemini-4-neon-high"}"#, "antigravity").unwrap()["model"], "gemini-4-neon-high");
    assert_eq!(routes::parse_body(br#"{"model":"x","effort":"high"}"#, "antigravity").unwrap_err().status, 422);
}

#[test]
fn request_bodies_keep_pydantic_optional_strings_and_reject_extra_keys() {
    assert!(routes::parse_body(br#"{"model":null,"effort":""}"#, "pi").is_ok());
    for (body, kind) in [
        (br#"{"other":1}"#.as_slice(), "extra_forbidden"),
        (br#"{"model":2}"#, "string_type"),
    ] {
        let error = routes::parse_body(body, "pi").unwrap_err();
        assert_eq!(error.status, 422);
        assert_eq!(error.detail[0]["type"], kind);
    }
}

#[test]
fn dispatch_claims_only_provider_routes_and_global_queries_for_these_providers() {
    for provider in ["pi", "kimi"] {
        assert!(matches(
            &Method::GET,
            &format!("/api/sessions/x/{provider}/models")
        ));
        assert!(matches(
            &Method::POST,
            &format!("/api/sessions/x/{provider}/model")
        ));
    }
    for provider in ["pi", "omp", "kimi"] {
        assert!(catalog_request(
            &Method::GET,
            "/api/model-options",
            Some(&format!("provider={provider}"))
        ));
    }
    assert!(!catalog_request(
        &Method::GET,
        "/api/model-options",
        Some("provider=claude")
    ));
    assert!(!matches(&Method::POST, "/api/sessions/x/pi/models"));
}

#[test]
fn kimi_wire_boundary_ignores_config_and_nested_mentions_and_keeps_main_turn_while_agents_work() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("wire.jsonl");
    for (events, expected) in [
        (
            "{\"type\":\"turn.prompt\"}\n{\"type\":\"config.update\"}\n",
            Some(true),
        ),
        (
            "{\"type\":\"turn.ended\"}\n{\"text\":\"turn.prompt\"}\n",
            Some(false),
        ),
        (
            "{\"type\":\"turn.prompt\"}\n{\"type\":\"turn.cancel\"}\n",
            Some(false),
        ),
        ("bad\n{}\n", None),
    ] {
        std::fs::write(&file, events).unwrap();
        assert_eq!(routes::kimi_turn_open(&file), expected);
    }
}

#[test]
fn python_model_body_contract_keeps_defaults_error_order_and_missing_body() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/body.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let parsed = routes::parse_body(
            case["body"].as_str().unwrap().as_bytes(),
            case["provider"].as_str().unwrap(),
        );
        let (status, body) = match parsed {
            Ok(value) => (200, json!(value)),
            Err(error) => (error.status, json!({"detail":error.detail})),
        };
        assert_eq!(
            json!({"status":status,"body":body}),
            json!({"status":case["status"],"body":case["expected"]}),
            "{}",
            case["body"]
        );
    }
}
