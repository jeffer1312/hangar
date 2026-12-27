//! O cadastro de chaves sobre os ajustes gravados deste servidor.
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use crate::accounts::environment::AccountEnvironment;
use crate::api_keys::{path, reconcile_runtime_changes, routes, semantic_key};
use crate::config_sync::runtime::RuntimeConfig;
use crate::routes::AppState;

fn test_state(home: &Path) -> Arc<AppState> {
    let mut st = AppState::new(crate::config::test_config("interno", "dono"));
    st.accounts.env = AccountEnvironment::for_home(home);
    st.hangar_dir = home.join(".hangar");
    st.origins_home = home.to_path_buf();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".hangar")).unwrap();
    Arc::new(st)
}

/// As rotas com a conferência apontada para uma porta fechada: sem rede, a chave é gravada como veio.
fn api(st: &Arc<AppState>) -> Router {
    routes::router_checking_at(st.memory_state(), Some("http://127.0.0.1:9".into()))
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
    dream_cfg.save(&crate::dream::Paths::of(&st.memory_state()).config()).unwrap();

    let api = api(&st);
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
    let api = api(&st);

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
    let resolved = semantic_key(&st.memory_state()).expect("chave openrouter deve resolver para memória");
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
    assert_eq!(&*semantic_key(&st.memory_state()).unwrap().secret, "sk-or-v1-rotated-ABCD");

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
    assert!(semantic_key(&st.memory_state()).is_none());
    assert!(rt.read().get("llm_api_key").is_none());
}

#[tokio::test]
async fn custom_provider_requires_http_url_and_propagates_to_briefing() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = api(&st);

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
    let api = api(&st);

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

    let api = api(&st);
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

    let api = api(&st);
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

    let api = api(&st);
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
    reconcile_runtime_changes(&st.memory_state(), &changes, &BTreeSet::new()).unwrap();

    let after = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    assert!(after["bindings"]["jev_main"].is_null());
}

#[tokio::test]
async fn stt_queue_limit_refuses_11th_item_and_allows_10th_with_openai_model() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let local_item = |i: usize| {
        json!({
            "id": format!("local-{i}"),
            "kind": "whisper_cpp",
            "name": format!("Local {i}"),
            "base_url": "",
            "api_key": "",
            "model": "",
            "executable_path": "/usr/bin/whisper",
            "model_path": "/tmp/ggml.bin",
            "language": "pt",
            "converter_path": ""
        })
    };

    // Com 10 serviços locais, vincular OpenAI deve ser recusado com 422 antes de gravar api-keys.json.
    let mut ten = Map::new();
    ten.insert("transcription_providers".into(), Value::Array((0..10).map(local_item).collect()));
    rt.apply_checked(&ten, &BTreeSet::new()).unwrap();

    let api = api(&st);
    let oa = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({ "provider": "openai", "name": "OpenAI STT", "secret": "sk-openai-full-1111" })),
        StatusCode::CREATED,
    )
    .await;
    let oa_id = oa["created_id"].as_str().unwrap().to_owned();

    req(
        &api,
        Method::PUT,
        "/api/api-keys/bindings/voice_transcription",
        Some(json!({ "key_id": oa_id })),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    // Cadastro continua saudável (200) e sem vínculo gravado.
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    assert!(snap["bindings"]["voice_transcription"].is_null());

    // Com 9 serviços locais, a inserção funciona e configura um modelo compatível com OpenAI (`whisper-1`).
    let mut nine = Map::new();
    nine.insert("transcription_providers".into(), Value::Array((0..9).map(local_item).collect()));
    rt.apply_checked(&nine, &BTreeSet::new()).unwrap();

    req(
        &api,
        Method::PUT,
        "/api/api-keys/bindings/voice_transcription",
        Some(json!({ "key_id": oa_id })),
        StatusCode::OK,
    )
    .await;
    let queue = rt.read()["transcription_providers"].as_array().unwrap().clone();
    assert_eq!(queue.len(), 10);
    assert_eq!(queue[9]["kind"], "openai");
    assert_eq!(queue[9]["model"], "whisper-1");
}

#[tokio::test]
async fn switching_same_provider_stt_key_preserves_item_and_explicit_model() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let mut initial = Map::new();
    initial.insert(
        "transcription_providers".into(),
        json!([
            {
                "id": "custom-openai",
                "kind": "openai",
                "name": "Meu OpenAI",
                "base_url": "https://api.openai.com/v1",
                "api_key": "sk-openai-old-1111",
                "model": "gpt-4o-mini-transcribe"
            }
        ]),
    );
    rt.apply_checked(&initial, &BTreeSet::new()).unwrap();

    let api = api(&st);
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    assert!(snap["bindings"]["voice_transcription"].is_string());

    let second = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openai",
            "name": "OpenAI B",
            "secret": "sk-openai-new-2222",
            "bind_feature": "voice_transcription"
        })),
        StatusCode::CREATED,
    )
    .await;
    let second_id = second["created_id"].as_str().unwrap();

    let queue = rt.read()["transcription_providers"].as_array().unwrap().clone();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0]["id"], "custom-openai");
    assert_eq!(queue[0]["api_key_id"], second_id);
    assert_eq!(queue[0]["api_key"], "sk-openai-new-2222");
    assert_eq!(queue[0]["model"], "gpt-4o-mini-transcribe");
}

#[tokio::test]
async fn rotating_voice_org_key_preserves_disabled_organization_mode() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let api = api(&st);

    let created = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openrouter",
            "name": "Org OR",
            "secret": "sk-or-v1-org-1111",
            "bind_feature": "voice_org"
        })),
        StatusCode::CREATED,
    )
    .await;
    let key_id = created["created_id"].as_str().unwrap();
    assert_eq!(rt.read()["dictation_organization_mode"], "external_api");

    // Usuário desliga a organização do ditado sem desvincular a chave.
    let mut disable = Map::new();
    disable.insert("dictation_organization_mode".into(), json!("none"));
    rt.apply_checked(&disable, &BTreeSet::new()).unwrap();

    // Rotacionar a chave atualiza o segredo mas NÃO volta o modo para `external_api`.
    req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{key_id}"),
        Some(json!({ "secret": "sk-or-v1-org-2222" })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rt.read()["llm_api_key"], "sk-or-v1-org-2222");
    assert_eq!(rt.read()["dictation_organization_mode"], "none");
}

#[tokio::test]
async fn renaming_semantic_key_preserves_secret_version_and_migration_prefers_active_stt_queue() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let mut initial = Map::new();
    initial.insert("groq_api_key".into(), json!("gsk_legacy_stale_1111"));
    initial.insert(
        "transcription_providers".into(),
        json!([
            {
                "id": "el-active",
                "kind": "elevenlabs",
                "name": "ElevenLabs",
                "base_url": "",
                "api_key": "sk_el_active_2222",
                "model": "scribe_v2"
            }
        ]),
    );
    rt.apply_checked(&initial, &BTreeSet::new()).unwrap();

    let api = api(&st);
    let snap = req(&api, Method::GET, "/api/api-keys", None, StatusCode::OK).await;
    let bound_id = snap["bindings"]["voice_transcription"].as_str().unwrap();
    let bound_entry = snap["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == bound_id)
        .unwrap();
    assert_eq!(bound_entry["provider"], "elevenlabs");
    assert_eq!(snap["keys"].as_array().unwrap().len(), 2);

    // Renomear uma chave semântica não muda `effective_secret_updated_at`, mas rotacionar muda.
    let sem = req(
        &api,
        Method::POST,
        "/api/api-keys",
        Some(json!({
            "provider": "openrouter",
            "name": "Semantica",
            "secret": "sk-or-v1-semantic-1111",
            "bind_feature": "memory_semantic"
        })),
        StatusCode::CREATED,
    )
    .await;
    let sem_id = sem["created_id"].as_str().unwrap();
    let v1 = semantic_key(&st.memory_state()).unwrap().updated_at;

    req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{sem_id}"),
        Some(json!({ "name": "Semantica renomeada" })),
        StatusCode::OK,
    )
    .await;
    let v_after_rename = semantic_key(&st.memory_state()).unwrap().updated_at;
    assert_eq!(v1, v_after_rename);

    req(
        &api,
        Method::PATCH,
        &format!("/api/api-keys/{sem_id}"),
        Some(json!({ "secret": "sk-or-v1-semantic-2222" })),
        StatusCode::OK,
    )
    .await;
    let v_after_rotate = semantic_key(&st.memory_state()).unwrap().updated_at;
    assert!(v_after_rotate > v1);
}

#[tokio::test]
async fn refused_key_is_not_saved_and_openrouter_transcribes_through_the_queue() {
    use axum::{http::HeaderMap, routing::get};
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let provider = Router::new().route("/", get(|headers: HeaderMap| async move {
        if headers["authorization"] == "Bearer sk-or-v1-good-1111" { StatusCode::OK } else { StatusCode::UNAUTHORIZED }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let api = routes::router_checking_at(st.memory_state(), Some(address));
    let key = |secret: &str| json!({"provider": "openrouter", "secret": secret, "bind_feature": "voice_transcription"});

    let refused = req(&api, Method::POST, "/api/api-keys", Some(key("sk-or-v1-wrong-0000")), StatusCode::BAD_REQUEST).await;
    assert_eq!(refused["code"], "api_key_rejected");
    let created = req(&api, Method::POST, "/api/api-keys", Some(key("sk-or-v1-good-1111")), StatusCode::CREATED).await;
    assert_eq!(created["keys"].as_array().unwrap().len(), 1, "a recusada não foi gravada");

    let uri = format!("/api/api-keys/{}", created["created_id"].as_str().unwrap());
    req(&api, Method::PATCH, &uri, Some(json!({"secret": "sk-or-v1-wrong-0000"})), StatusCode::BAD_REQUEST).await;
    server.abort();
    let _ = server.await;
    req(&api, Method::PATCH, &uri, Some(json!({"name": "Ditado"})), StatusCode::OK).await;

    let saved = RuntimeConfig::from_state(&st).unwrap().read();
    let queue = saved["transcription_providers"].as_array().unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!((&queue[0]["kind"], &queue[0]["base_url"]), (&json!("openai"), &json!("https://openrouter.ai/api/v1")));
    assert_eq!((&queue[0]["model"], &queue[0]["api_key"]), (&json!("cohere/transcribe-2"), &json!("sk-or-v1-good-1111")));
    assert!(saved.get("groq_api_key").is_none(), "a chave do Groq também serve à tradução");
}

#[tokio::test]
async fn single_service_model_follows_the_provider_and_the_groq_key_outlives_openrouter() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = api(&st);
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let create = async |provider: &str, secret: &str| {
        let body = json!({"provider": provider, "secret": secret, "bind_feature": "voice_transcription"});
        req(&api, Method::POST, "/api/api-keys", Some(body), StatusCode::CREATED).await["created_id"].as_str().unwrap().to_owned()
    };
    let bind = async |key: Option<&str>| {
        req(&api, Method::PUT, "/api/api-keys/bindings/voice_transcription", Some(json!({"key_id": key})), StatusCode::OK).await;
    };

    let groq = create("groq", "gsk_first_1111").await;
    rt.set_transcription_model(None, "whisper-large-v3-turbo").unwrap();
    req(&api, Method::PATCH, &format!("/api/api-keys/{groq}"), Some(json!({"secret": "gsk_second_2222"})), StatusCode::OK).await;
    assert_eq!(rt.read()["transcription_model"], "whisper-large-v3-turbo", "trocar o segredo preserva o modelo");

    let openai = create("openai", "sk-openai-3333").await;
    assert_eq!(rt.read()["transcription_model"], "whisper-1");
    rt.set_transcription_model(None, "gpt-4o-transcribe").unwrap();
    req(&api, Method::PATCH, &format!("/api/api-keys/{openai}"), Some(json!({"secret": "sk-openai-4444"})), StatusCode::OK).await;
    assert_eq!(rt.read()["transcription_model"], "gpt-4o-transcribe");
    bind(Some(&groq)).await;
    assert!(rt.read().get("transcription_model").is_none(), "o modelo da OpenAI não vai ao Groq");

    let openrouter = create("openrouter", "sk-or-dit-5555").await;
    bind(None).await;
    assert_eq!(rt.read()["groq_api_key"], "gsk_second_2222");
    bind(Some(&openrouter)).await;
    req(&api, Method::DELETE, &format!("/api/api-keys/{openrouter}"), None, StatusCode::OK).await;
    assert_eq!(rt.read()["groq_api_key"], "gsk_second_2222");
    assert!(rt.read()["transcription_providers"].as_array().unwrap().is_empty());

    bind(Some(&groq)).await;
    bind(None).await;
    assert!(rt.read().get("groq_api_key").is_none(), "tirar a chave do próprio Groq continua limpando");
}

#[tokio::test]
async fn deleting_the_groq_key_behind_openrouter_also_drops_it_from_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let st = test_state(dir.path());
    let api = api(&st);
    let rt = RuntimeConfig::from_state(&st).unwrap();
    let create = async |provider: &str, secret: &str, feature: Option<&str>| {
        let body = json!({"provider": provider, "secret": secret, "bind_feature": feature});
        req(&api, Method::POST, "/api/api-keys", Some(body), StatusCode::CREATED).await["created_id"].as_str().unwrap().to_owned()
    };
    let delete = async |id: &str| { req(&api, Method::DELETE, &format!("/api/api-keys/{id}"), None, StatusCode::OK).await; };

    let groq = create("groq", "gsk_shared_1111", Some("voice_transcription")).await;
    let twin = create("groq", "gsk_shared_1111", None).await;
    create("openrouter", "sk-or-dit-2222", Some("voice_transcription")).await;
    delete(&groq).await;
    assert_eq!(rt.read()["groq_api_key"], "gsk_shared_1111", "outra chave do cadastro tem o mesmo segredo");
    delete(&twin).await;
    let saved = rt.read();
    assert!(saved.get("groq_api_key").is_none());
    assert_eq!(saved["transcription_providers"][0]["api_key"], "sk-or-dit-2222", "o ditado segue no OpenRouter");
}
