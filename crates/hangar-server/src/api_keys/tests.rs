use std::fs;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::accounts::environment::AccountEnvironment;
use crate::config_sync::runtime::RuntimeConfig;

fn test_state(home: &Path) -> Arc<AppState> {
    let mut st = AppState::new(crate::config::Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        internal_secret: "interno".into(),
        auth_token: "dono".into(),
        log_path: None,
        trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
    });
    let path = home.to_str().unwrap();
    st.accounts.env = AccountEnvironment::from_pairs([("HOME", path), ("USERPROFILE", path)]);
    st.hangar_dir = home.join(".hangar");
    st.origins_home = home.to_path_buf();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".hangar")).unwrap();
    Arc::new(st)
}

async fn req(
    api: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Value {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = api.clone().oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_eq!(status, expected, "uri={uri} body={parsed}");
    parsed
}

#[tokio::test]
async fn migrates_and_deduplicates_existing_keys_from_runtime_and_dream() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());

    // Grava mesma chave OpenRouter em voz (ditado) e Jev auxiliar, mais ElevenLabs e Dream Anthropic.
    fs::write(
        dir.path().join(".claude/runtime-config.json"),
        json!({
            "llm_base_url": "https://openrouter.ai/api/v1",
            "llm_api_key": "sk-or-v1-shared-9999",
            "jev_aux_base_url": "https://openrouter.ai/api/v1",
            "jev_aux_api_key": "sk-or-v1-shared-9999",
            "elevenlabs_api_key": "el-secret-4D2F",
            "jev_api_key": "tsk-typesafe-3A9E"
        })
        .to_string(),
    )
    .unwrap();
    let mut dream_cfg = hangar_dream::config::Config::default();
    dream_cfg.api_key = "sk-ant-dream-8F10".into();
    dream_cfg.save(&crate::dream::Paths::of(&st).config()).unwrap();

    let api = routes::router(st.clone());
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;

    // 4 chaves distintas (OpenRouter deduplicada, TypeSafe, ElevenLabs, Anthropic).
    let keys = snap["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 4, "snap={snap}");

    let or_key = keys.iter().find(|k| k["provider"] == "openrouter").unwrap();
    assert_eq!(or_key["tail"], "9999");
    assert!(or_key.get("secret").is_none(), "segredo nunca vaza no HTTP");
    let usages: Vec<&str> = or_key["usages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(usages.contains(&"jev_aux"));
    assert!(usages.contains(&"voice_org"));

    assert_eq!(snap["bindings"]["jev_aux"], or_key["id"]);
    assert_eq!(snap["bindings"]["voice_org"], or_key["id"]);
    assert!(snap["bindings"]["jev_main"].is_string());
    assert!(snap["bindings"]["voice_tts"].is_string());
    assert!(snap["bindings"]["memory_dream"].is_string());
}

#[tokio::test]
async fn create_bind_rotate_and_delete_propagate_to_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = routes::router(st.clone());

    // 1. Cria chave OpenRouter já vinculando à busca por significado da memória.
    let created = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openrouter",
            "secret": "sk-or-v1-memory-7K4M",
            "bind_feature": "memory_semantic"
        })),
        StatusCode::CREATED,
    )
    .await;
    let or_id = created["created_id"].as_str().unwrap().to_owned();
    assert_eq!(created["bindings"]["memory_semantic"], or_id);

    // Memória resolve direto sem Cofre configurado.
    let resolved = semantic_key(&st).expect("chave openrouter deve resolver para memória");
    assert_eq!(&*resolved.secret, "sk-or-v1-memory-7K4M");

    // 2. Vincula a mesma chave ao ditado (`voice_org`) e ao `jev_aux`.
    req(
        &api,
        Method::PUT,
        "/api/api-keys/bindings/voice_org",
        Some(json!({ "key_id": or_id })),
        StatusCode::OK,
    )
    .await;
    req(
        &api,
        Method::PUT,
        "/api/api-keys/bindings/jev_aux",
        Some(json!({ "key_id": or_id })),
        StatusCode::OK,
    )
    .await;
    let rt = RuntimeConfig::from_state(&st).unwrap();
    assert_eq!(rt.read()["llm_api_key"], "sk-or-v1-memory-7K4M");
    assert_eq!(rt.read()["llm_base_url"], "https://openrouter.ai/api/v1");
    assert_eq!(rt.read()["jev_aux_api_key"], "sk-or-v1-memory-7K4M");

    // 3. Recusa provedor incompatível (ex.: ElevenLabs em memory_semantic).
    let el = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "elevenlabs",
            "secret": "el-voice-1111"
        })),
        StatusCode::CREATED,
    )
    .await;
    let el_id = el["created_id"].as_str().unwrap().to_owned();
    let err = req(
        &api,
        Method::PUT,
        "/api/api-keys/bindings/memory_semantic",
        Some(json!({ "key_id": el_id })),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(err["code"], "api_key_incompatible");

    // 4. Rotacionar segredo de chave ligada à busca semântica sem prefixo sk-or- é recusado.
    let bad_rotate = req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{or_id}"),
        Some(json!({ "secret": "not-an-openrouter-key" })),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(bad_rotate["code"], "api_key_invalid_openrouter");

    // 5. Rotacionar segredo + renomear atualiza todos os vínculos de uma vez.
    let updated = req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{or_id}"),
        Some(json!({
            "name": "OpenRouter Principal",
            "secret": "sk-or-v1-rotated-ABCD"
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(updated["bindings"]["memory_semantic"], or_id);
    assert_eq!(rt.read()["llm_api_key"], "sk-or-v1-rotated-ABCD");
    assert_eq!(rt.read()["jev_aux_api_key"], "sk-or-v1-rotated-ABCD");
    assert_eq!(&*semantic_key(&st).unwrap().secret, "sk-or-v1-rotated-ABCD");

    // 5. Excluir a chave desvincula todos os consumidores e limpa as chaves propagadas.
    let after = req(
        &api,
        Method::DELETE,
        &format!("/api/api-keys/{or_id}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(after["bindings"]["memory_semantic"].is_null());
    assert!(after["bindings"]["voice_org"].is_null());
    assert!(after["bindings"]["jev_aux"].is_null());
    assert!(semantic_key(&st).is_none());
    assert!(rt.read().get("llm_api_key").is_none());
}

#[tokio::test]
async fn custom_provider_requires_http_url_and_propagates_to_briefing() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = routes::router(st.clone());

    let bad = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "custom",
            "base_url": "not-a-url",
            "secret": "gw-secret-C201"
        })),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(bad["code"], "api_key_invalid_url");

    let created = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "custom",
            "name": "Gateway interno",
            "base_url": "https://llm.empresa.local/v1/",
            "secret": "gw-secret-C201",
            "bind_feature": "voice_briefing"
        })),
        StatusCode::CREATED,
    )
    .await;
    let id = created["created_id"].as_str().unwrap();
    assert_eq!(created["bindings"]["voice_briefing"], id);

    let rt = RuntimeConfig::from_state(&st).unwrap();
    assert_eq!(rt.read()["llm_briefing_base_url"], "https://llm.empresa.local/v1");
    assert_eq!(rt.read()["llm_briefing_api_key"], "gw-secret-C201");
}

#[tokio::test]
async fn rejects_mcp_session_headers() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = routes::router(st);

    let resp = api
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/api-keys")
                .header("x-hangar-session", "sessao-agente")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn short_secret_omits_tail_and_jev_rotation_preserves_custom_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let mut initial = Map::new();
    initial.insert("jev_api_key".into(), json!("apik-initial-1234"));
    initial.insert("jev_endpoint".into(), json!("https://proxy.empresa.local/v1"));
    rt.apply_checked(&initial, &BTreeSet::new()).unwrap();

    let api = routes::router(st.clone());
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    let jev_id = snap["bindings"]["jev_main"].as_str().unwrap().to_owned();

    // Rotacionar chave do mesmo provedor preserva jev_endpoint customizado.
    req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{jev_id}"),
        Some(json!({ "secret": "apik-rotated-5678" })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rt.read()["jev_api_key"], "apik-rotated-5678");
    assert_eq!(rt.read()["jev_endpoint"], "https://proxy.empresa.local/v1");

    // Trocar de provedor (TypeSafe -> OpenRouter) limpa jev_endpoint antigo.
    let or = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openrouter",
            "secret": "sk-or-v1-jev-9999",
            "bind_feature": "jev_main"
        })),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(rt.read()["jev_api_key"], "sk-or-v1-jev-9999");
    assert!(rt.read().get("jev_endpoint").is_none());

    // Segredo curto nunca devolve o segredo inteiro no campo `tail`.
    let short = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "groq",
            "secret": "abcd"
        })),
        StatusCode::CREATED,
    )
    .await;
    let short_id = short["created_id"].as_str().unwrap();
    let entry = short["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == short_id)
        .unwrap();
    assert_eq!(entry["tail"], "");
    let _ = or;
}

#[tokio::test]
async fn transcription_queue_associates_migrated_items_and_updates_active_queue() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let mut initial = Map::new();
    initial.insert(
        "transcription_providers".into(),
        json!([
            {
                "id": "local-whisper",
                "kind": "whisper_cpp",
                "name": "Local",
                "base_url": "",
                "api_key": "",
                "model": "",
                "executable_path": "/usr/bin/whisper",
                "model_path": "/tmp/ggml.bin",
                "language": "pt",
                "converter_path": ""
            },
            {
                "id": "el-old",
                "kind": "elevenlabs",
                "name": "ElevenLabs antigo",
                "base_url": "",
                "api_key": "sk_el_migrated_8888",
                "model": "scribe_v2"
            }
        ]),
    );
    rt.apply_checked(&initial, &BTreeSet::new()).unwrap();

    let api = routes::router(st.clone());
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    let el_id = snap["bindings"]["voice_transcription"].as_str().unwrap().to_owned();

    // Migração gravou api_key_id no item ElevenLabs preservando whisper_cpp.
    let queue_after_mig = rt.read()["transcription_providers"].as_array().unwrap().clone();
    assert_eq!(queue_after_mig.len(), 2);
    assert_eq!(queue_after_mig[0]["id"], "local-whisper");
    assert_eq!(queue_after_mig[1]["api_key_id"], el_id);

    // Criar e vincular OpenAI substitui o item anterior e preserva whisper_cpp na fila ativa.
    let created = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openai",
            "name": "OpenAI STT",
            "secret": "sk-openai-stt-1111",
            "bind_feature": "voice_transcription"
        })),
        StatusCode::CREATED,
    )
    .await;
    let oa_id = created["created_id"].as_str().unwrap();
    let queue_after_bind = rt.read()["transcription_providers"].as_array().unwrap().clone();
    assert_eq!(queue_after_bind.len(), 2);
    assert_eq!(queue_after_bind[0]["id"], "local-whisper");
    assert_eq!(queue_after_bind[1]["api_key_id"], oa_id);
    assert_eq!(queue_after_bind[1]["kind"], "openai");
    assert_eq!(queue_after_bind[1]["api_key"], "sk-openai-stt-1111");

    // Rotacionar a chave OpenAI na fila ativa preserva api_key_id e não duplica o ID do item.
    req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{oa_id}"),
        Some(json!({ "secret": "sk-openai-stt-2222" })),
        StatusCode::OK,
    )
    .await;
    let queue_after_rotate = rt.read()["transcription_providers"].as_array().unwrap().clone();
    assert_eq!(queue_after_rotate.len(), 2);
    assert_eq!(queue_after_rotate[1]["api_key_id"], oa_id);
    assert_eq!(queue_after_rotate[1]["api_key"], "sk-openai-stt-2222");
    // Listagem seguinte continua respondendo 200 sem pendência travada.
    req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
}

#[tokio::test]
async fn corrupt_runtime_keeps_migration_pending_and_manual_edit_reconciles() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt_path = dir.path().join(".claude/runtime-config.json");
    std::fs::create_dir_all(rt_path.parent().unwrap()).unwrap();
    std::fs::write(&rt_path, "{ invalid json").unwrap();

    let api = routes::router(st.clone());
    req(&api, Method::GET, "/api/api-keys", None, StatusCode::INTERNAL_SERVER_ERROR).await;
    assert!(!path(&st.hangar_dir).exists(), "não deve gravar migrated=true com runtime ilegível");

    // Repara o runtime e verifica que a migração agora conclui normalmente.
    std::fs::write(&rt_path, r#"{"jev_api_key":"apik-repaired-4444"}"#).unwrap();
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    assert!(snap["bindings"]["jev_main"].is_string());

    // Edição manual divergente em /api/config desvincula jev_main (relendo o valor em disco).
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let mut changes = Map::new();
    changes.insert("jev_api_key".into(), json!("apik-manual-override-9999"));
    rt.apply_checked(&changes, &BTreeSet::new()).unwrap();
    reconcile_runtime_changes(&st, &changes, &BTreeSet::new());

    let after = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    assert!(after["bindings"]["jev_main"].is_null());
}
