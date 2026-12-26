use super::{configuration_tests::{apply, state}, models::{list, measure, parse, select}, routes::configuration};
use crate::config_sync::runtime::RuntimeConfig;
use axum::{Router, http::StatusCode, routing::{get, post}};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

fn field<'a>(body: &'a Value, id: &str, name: &str) -> &'a Value {
    &body["models"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()[name]
}

#[test]
fn openrouter_catalog_becomes_names_suggestions_and_known_prices() {
    let row = |id: &str, name: &str, prompt: &str, completion: &str| json!({"id": id, "name": name, "pricing": {"prompt": prompt, "completion": completion}});
    let raw = json!({"data": [
        row("cohere/transcribe-2", "Cohere: Transcribe 2", "0.000025", "0"),
        row("mistralai/voxtral-mini-transcribe-3-1", "Mistral: Voxtral Mini Transcribe 3.1", "0.0000583333", "0"),
        row("mistralai/voxtral-mini-transcribe-3-1:batch", "Mistral: Voxtral Mini Transcribe 3.1 (batch)", "0.0000291667", "0"),
        row("openai/whisper-large-v3-turbo", "OpenAI: Whisper Large V3 Turbo", "0.00000333", "0"),
        row("fish-audio/transcribe-2-pro:free", "Fish Audio: Transcribe 2 Pro (free)", "0", "0"),
        row("microsoft/mai-transcribe-2.5", "Microsoft AI: MAI-Transcribe 2.5", "0.1", "0"),
        row("openai/gpt-4o-transcribe", "OpenAI: GPT-4o Transcribe", "0.0000025", "0.00001"),
    ]}).to_string();
    let seen: Vec<_> = parse(raw.as_bytes(), true).unwrap().into_iter().map(|m| (m.name, m.suggested, m.price_per_hour)).collect();
    assert_eq!(seen, [
        ("Cohere Transcribe 2".to_owned(), true, Some(0.09)),
        ("Voxtral Mini Transcribe 3.1".to_owned(), true, Some(0.21)),
        ("Whisper Large V3 Turbo".to_owned(), true, Some(0.012)),
        ("Fish Audio Transcribe 2 Pro".to_owned(), false, Some(0.0)),
        ("Microsoft AI MAI-Transcribe 2.5".to_owned(), false, None),
        ("GPT-4o Transcribe".to_owned(), false, None),
    ]);
}

#[test]
fn other_services_show_only_the_models_known_to_listen() {
    let raw = json!({"data": [{"id": "whisper-large-v3"}, {"id": "llama-4"}, {"id": "gpt-realtime-whisper"}]}).to_string();
    let ids: Vec<_> = parse(raw.as_bytes(), false).unwrap().into_iter().map(|m| (m.id, m.suggested)).collect();
    assert_eq!(ids, [("whisper-large-v3".to_owned(), true)]);
    assert_eq!(parse(br#"{"data":[{"id":"llama-4"}]}"#, false), Some(vec![]));
    assert_eq!(parse(b"<html>", false), None);
}

#[tokio::test]
async fn choosing_and_measuring_survive_a_service_that_goes_down() {
    let down = Arc::new(AtomicBool::new(false));
    let seen = down.clone();
    let opened = Arc::new(AtomicBool::new(false));
    let app = Router::new()
        // Primeiro sem lista, depois com ela: a chave restrita trocada por uma completa.
        .route("/late/models", get(move || async move {
            if !opened.swap(true, Ordering::SeqCst) { return Err(StatusCode::NOT_FOUND); }
            Ok(json!({"data": [{"id": "whisper-a"}]}).to_string())
        }))
        .route("/models", get(move || async move {
            if seen.load(Ordering::SeqCst) { return Err(StatusCode::BAD_GATEWAY); }
            Ok(json!({"data": [{"id": "whisper-a"}, {"id": "whisper-b"}]}).to_string())
        }))
        .route("/audio/transcriptions", post(|body: bytes::Bytes| async move {
            if String::from_utf8_lossy(&body).contains("whisper-b") { Ok(r#"{"text":"ok"}"#) } else { Err(StatusCode::TOO_MANY_REQUESTS) }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let mut state = state(home.path(), &[]);
    state.hangar_dir = home.path().join(".hangar");

    assert_eq!(list(&state, false).await.unwrap()["provider"], Value::Null, "sem serviço configurado");
    apply(&state, json!({"transcription_providers": [
        {"id": "first", "kind": "openai", "base_url": base, "api_key": "fixture-secret", "model": "whisper-a", "api_key_id": "ak_1"},
        {"id": "second", "kind": "elevenlabs", "api_key": "fixture-b"},
    ]}));
    let body = list(&state, false).await.unwrap();
    assert_eq!((&body["selected"], &body["listed"], &body["stale"]), (&json!("whisper-a"), &json!(true), &json!(false)));

    let refused = select(&state, Some("second".into()), "whisper-b".into()).await.unwrap_err();
    assert_eq!((refused.status, refused.code.as_str()), (409, "erro_transcription_provider_changed"));
    let config = RuntimeConfig::from_state(&state).unwrap();
    assert!(!config.set_transcription_model(Some("second"), "whisper-b").unwrap(), "a troca no meio do pedido também não grava");
    assert_eq!(configuration(&state).await.unwrap().providers[0].model, "whisper-a");
    let body = select(&state, Some("first".into()), "whisper-b".into()).await.unwrap();
    assert_eq!(body["selected"], "whisper-b");
    let saved = configuration(&state).await.unwrap().providers;
    assert_eq!((saved.len(), saved[0].api_key.as_str(), saved[0].model.as_str()), (2, "fixture-secret", "whisper-b"));

    state.transcription.configure(configuration(&state).await.unwrap()).await;
    let ms = measure(&state, "whisper-b".into()).await.unwrap()["ms"].clone();
    assert_eq!(measure(&state, "whisper-a".into()).await.unwrap_err().code, "transcription_provider_failed");
    let status = state.transcription.status().await;
    assert!(status.len() == 2 && status.iter().all(|p| p["waiting_until"].is_null()), "a medida não gasta a cota do ditado");

    down.store(true, Ordering::SeqCst);
    let body = list(&state, true).await.unwrap();
    assert_eq!((&body["stale"], &body["stale_code"]), (&json!(true), &json!("service")));
    assert_eq!(field(&body, "whisper-b", "measured")["ms"], ms);
    assert_eq!(*field(&body, "whisper-a", "measured"), Value::Null);
    let file = std::fs::read_to_string(state.hangar_dir.join("transcription-models.json")).unwrap();
    assert!(file.contains(&base) && !file.contains("fixture-secret"));

    apply(&state, json!({"transcription_providers": [{"id": "new", "kind": "openai", "base_url": format!("{base}/late"), "api_key": ""}]}));
    let body = list(&state, false).await.unwrap();
    assert_eq!((&body["listed"], body["models"].as_array().unwrap().len()), (&json!(false), 1), "404 = o serviço não mostra a lista");
    assert_eq!(list(&state, false).await.unwrap()["listed"], true, "sem lista, a próxima leitura busca de novo");
    server.abort();
}
