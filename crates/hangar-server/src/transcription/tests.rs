use super::{cloud, model::ProviderConfig};
use axum::{Router, body::Body, http::{Request, StatusCode}, response::IntoResponse, routing::post};
use bytes::Bytes;
use std::time::Duration;
use super::{model::{ConfigSnapshot, Profile}, service::TranscriptionService};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

async fn openai_endpoint(req: Request<Body>) -> axum::response::Response {
    if req.headers().contains_key("authorization") {
        return (StatusCode::BAD_REQUEST, "chave vazia enviada").into_response();
    }
    let body = axum::body::to_bytes(req.into_body(), 4096).await.unwrap();
    let text = String::from_utf8_lossy(&body);
    if !text.contains("name=\"response_format\"\r\n\r\njson")
        || !text.contains("name=\"language\"\r\n\r\npt")
        || !text.contains("name=\"model\"\r\n\r\nmodelo-do-usuario")
        || !text.contains("hangar-send")
        || !text.contains("audio.wav")
        || !text.contains("bytes-do-audio") {
        return (StatusCode::BAD_REQUEST, "contrato de transcrição incompatível").into_response();
    }
    ([("content-type", "application/json")], "{\"text\":\"Transcrição em português.\"}").into_response()
}

async fn endpoint(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); });
    (format!("http://{address}"), task)
}

#[tokio::test]
async fn openai_upload_is_json_and_key_is_optional() {
    let (url, task) = endpoint(Router::new().route("/audio/transcriptions", post(openai_endpoint))).await;
    let provider = ProviderConfig { id: "local".into(), kind: "openai".into(),
        model: "modelo-do-usuario".into(), ..Default::default() };
    let result = cloud::transcribe_to(&reqwest::Client::new(), &provider,
        &format!("{url}/audio/transcriptions"), Bytes::from_static(b"bytes-do-audio"),
        Some("../../malicioso.wav"), "hangar-send", Duration::from_secs(2)).await;
    task.abort();
    assert_eq!(result.unwrap(), "Transcrição em português.");
}

#[tokio::test]
async fn empty_model_preserves_the_previous_whisper_default() {
    let (url, task) = endpoint(Router::new().route("/", post(|req: Request<Body>| async move {
        let body = axum::body::to_bytes(req.into_body(), 4096).await.unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"model\"\r\n\r\nwhisper-large-v3\r\n"));
        "{\"text\":\"Transcrição.\"}"
    }))).await;
    let result = cloud::transcribe_to(&reqwest::Client::new(), &ProviderConfig::default(), &url,
        Bytes::from_static(b"audio"), None, "", Duration::from_secs(2)).await;
    task.abort(); assert_eq!(result.unwrap(), "Transcrição.");
}

#[tokio::test]
async fn empty_json_is_a_failure_instead_of_a_message() {
    let (url, task) = endpoint(Router::new().route("/", post(|| async {
        ([("content-type", "application/json")], "{\"text\":\"  \"}")
    }))).await;
    let result = cloud::transcribe_to(&reqwest::Client::new(), &ProviderConfig::default(),
        &url, Bytes::from_static(b"audio"), None, "", Duration::from_secs(2)).await;
    task.abort();
    let error = result.unwrap_err();
    assert!(error.empty);
    assert_eq!(error.error.status, 502);
}

#[test]
fn vocabulary_keeps_base_and_cuts_unicode_at_the_shared_limit() {
    let spec: serde_json::Value = serde_json::from_str(include_str!("../../../../resources/dictation-vocabulary.json")).unwrap();
    let base = spec["base"].as_str().unwrap();
    assert_eq!(super::vocabulary::assemble("  "), base);
    assert_eq!(super::vocabulary::assemble("  termo novo  "), format!("{base}, termo novo"));
    let text = super::vocabulary::assemble(&"á".repeat(1000));
    assert_eq!(text.chars().count(), spec["max_characters"].as_u64().unwrap() as usize);
    assert!(text.starts_with(base));
}

#[tokio::test]
async fn elevenlabs_uses_its_own_key_and_filtered_vocabulary() {
    let (url, task) = endpoint(Router::new().route("/", post(|req: Request<Body>| async move {
        assert_eq!(req.headers()["xi-api-key"], "fixture-eleven");
        assert!(!req.headers().contains_key("authorization"));
        let body = axum::body::to_bytes(req.into_body(), 4096).await.unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"model_id\"\r\n\r\nscribe_v2"));
        assert!(text.contains("name=\"language_code\"\r\n\r\npt"));
        assert!(text.contains("name=\"tag_audio_events\"\r\n\r\nfalse"));
        assert_eq!(text.matches("name=\"keyterms\"").count(), 2);
        assert!(text.contains("Hangar")); assert!(text.contains("PostgreSQL"));
        assert!(!text.contains("<inválido>"));
        "{\"text\":\"Áudio transcrito.\"}"
    }))).await;
    let provider = ProviderConfig { kind: "elevenlabs".into(), api_key: "fixture-eleven".into(), ..Default::default() };
    let result = cloud::transcribe_to(&reqwest::Client::new(), &provider, &url, Bytes::from_static(b"audio"),
        Some("fala.m4a"), "Hangar, PostgreSQL, Hangar, <inválido>", Duration::from_secs(2)).await;
    task.abort(); assert_eq!(result.unwrap(), "Áudio transcrito.");
}

#[tokio::test]
async fn fallback_is_explicit_and_quota_survives_service_restart() {
    let first_calls = Arc::new(AtomicUsize::new(0));
    let calls = first_calls.clone();
    let (first, first_task) = endpoint(Router::new().route("/audio/transcriptions", post(move || {
        let calls = calls.clone();
        async move { calls.fetch_add(1, Ordering::SeqCst);
            (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "3600")], "{}") }
    }))).await;
    let (second, second_task) = endpoint(Router::new().route("/audio/transcriptions", post(|| async {
        "{\"text\":\"Texto pelo serviço configurado.\"}"
    }))).await;
    let temp = tempfile::tempdir().unwrap();
    let snapshot = ConfigSnapshot {
        providers: vec![
            ProviderConfig { id: "first".into(), name: "Principal".into(), kind: "openai".into(), base_url: first, ..Default::default() },
            ProviderConfig { id: "second".into(), name: "Reserva".into(), kind: "openai".into(), base_url: second, ..Default::default() },
        ], state_path: temp.path().join("wait.json").to_string_lossy().into_owned(), ..Default::default()
    };
    let service = TranscriptionService::default();
    service.configure(snapshot.clone()).await;
    let result = service.transcribe(Bytes::from_static(b"audio"), None, Profile::Dictation).await.unwrap();
    assert_eq!(result.text, "Texto pelo serviço configurado.");
    assert_eq!(result.provider, "Reserva");
    assert!(result.aviso.unwrap().contains("sem cota"));
    let restarted = TranscriptionService::default();
    restarted.configure(snapshot).await;
    let result = restarted.transcribe(Bytes::from_static(b"audio"), None, Profile::Dictation).await.unwrap();
    first_task.abort(); second_task.abort();
    assert!(result.aviso.is_none());
    assert_eq!(first_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn failure_does_not_create_an_unconfigured_external_fallback() {
    let (url, task) = endpoint(Router::new().route("/audio/transcriptions", post(|| async { StatusCode::UNAUTHORIZED }))).await;
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![ProviderConfig { id: "only".into(),
        name: "Configurado".into(), kind: "openai".into(), base_url: url, ..Default::default() }],
        ..Default::default() }).await;
    let failure = service.transcribe(Bytes::from_static(b"audio"), None, Profile::Dictation).await.unwrap_err();
    task.abort();
    assert_eq!(failure.status, 502);
    assert!(failure.detail.contains("Configurado"));
    assert!(failure.detail.contains("401"));
}

/// WAV de 16 bits mono com um bloco extra antes do `fmt `, como o gravador do iPhone escreve.
fn long_wav(rate: u32, samples: &[u8]) -> Bytes {
    let mut out = b"RIFF\0\0\0\0WAVEJUNK\x04\0\0\0\0\0\0\0fmt \x10\0\0\0\x01\0\x01\0".to_vec();
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend((samples.len() as u32).to_le_bytes());
    out.extend(samples);
    out.into()
}

#[test]
fn long_wav_is_cut_in_the_quiet_stretches_without_losing_a_sample() {
    const MAX: usize = 5000;
    // 60 s a 100 amostras por segundo; o valor cresce, e a amostra trocada ou perdida aparece na comparação.
    let quiet = [3200..3300, 5700..5800, 9400..9500];
    let samples: Vec<u8> = (0..6000i16).flat_map(|i| {
        let level = if quiet.iter().any(|q| q.contains(&(i as usize * 2))) { i % 7 } else { 1000 + i };
        level.to_le_bytes()
    }).collect();
    let parts = super::audio::split_wav(long_wav(100, &samples), MAX);
    assert_eq!(parts.len(), quiet.len() + 1);
    let mut joined = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        assert!(part.len() <= MAX, "a parte {i} tem {} bytes", part.len());
        let (fmt, data) = crate::dictation::timing::wav_chunks(part).unwrap();
        assert_eq!(part[fmt], long_wav(100, &[])[32..48], "a parte conserva o formato");
        assert_eq!(data.end, part.len());
        joined.extend_from_slice(&part[data]);
        if let Some(q) = quiet.get(i) { assert!(q.contains(&joined.len()), "o corte {i} caiu em {}", joined.len()); }
    }
    assert!(joined == samples, "as partes juntas são a gravação inteira, na ordem");
}

#[test]
fn audio_that_fits_or_is_not_pcm_wav_is_sent_as_it_came() {
    let small = long_wav(100, &[1; 200]);
    assert_eq!(super::audio::split_wav(small.clone(), 5000), [small]);
    let other = Bytes::from(vec![7; 9000]);
    assert_eq!(super::audio::split_wav(other.clone(), 5000), [other]);
    let mut float = long_wav(100, &[1; 9000]).to_vec();
    float[32] = 3;
    let float = Bytes::from(float);
    assert_eq!(super::audio::split_wav(float.clone(), 5000), [float]);
}

/// Duas partes: só a primeira começa com o byte 1.
fn two_part_wav() -> Bytes {
    let mut samples = vec![8; super::audio::CLOUD_PART_MAX + 1024 * 1024];
    samples[0] = 1;
    long_wav(16_000, &samples)
}

async fn is_first_part(req: Request<Body>) -> bool {
    let body = axum::body::to_bytes(req.into_body(), 25_000_000).await.unwrap();
    let wav = body[..4096].windows(4).position(|w| w == b"RIFF").unwrap();
    body[wav + 44] == 1
}

#[test]
fn long_wav_leaves_out_only_the_part_nobody_spoke_in() {
    const MAX: usize = 5000;
    // Fala até a metade; depois, só o ruído do microfone.
    let samples: Vec<u8> = (0..6000i16).flat_map(|i| (if i < 3000 { 2000 } else { i % 7 }).to_le_bytes()).collect();
    let parts = super::audio::split_wav(long_wav(100, &samples), MAX);
    let spoken: usize = parts.iter().map(|part| part.windows(2).filter(|s| *s == 2000i16.to_le_bytes()).count()).sum();
    assert!(parts.len() < 4, "a parte muda não vai");
    assert_eq!(spoken, 3000, "a fala vai inteira");
    let mute = long_wav(100, &[0; 12000]);
    assert_eq!(super::audio::split_wav(mute.clone(), MAX), [mute], "tudo mudo: quem decide é o serviço");
}

#[tokio::test]
async fn long_dictation_sends_one_part_at_a_time_and_joins_them_in_order() {
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (url, task) = endpoint(Router::new().route("/audio/transcriptions", post(move |req: Request<Body>| {
        let busy = busy.clone();
        async move {
            if busy.swap(true, std::sync::atomic::Ordering::SeqCst) { return StatusCode::TOO_MANY_REQUESTS.into_response(); }
            let first = is_first_part(req).await;
            busy.store(false, std::sync::atomic::Ordering::SeqCst);
            if first { "{\"text\":\"Começo da fala.\"}".into_response() } else { "{\"text\":\"Fim da fala.\"}".into_response() }
        }
    }))).await;
    let provider = ProviderConfig { kind: "openai".into(), base_url: url, ..Default::default() };
    let result = cloud::transcribe(&reqwest::Client::new(), &Default::default(), &provider, two_part_wav(), Some("fala.wav"), "", Duration::from_secs(30)).await;
    task.abort();
    assert_eq!(result.unwrap(), "Começo da fala. Fim da fala.");
}

#[tokio::test]
async fn a_failed_part_fails_the_dictation_with_its_cause() {
    let (url, task) = endpoint(Router::new().route("/audio/transcriptions", post(|req: Request<Body>| async move {
        if is_first_part(req).await { "{\"text\":\"Começo da fala.\"}".into_response() }
        else { StatusCode::PAYLOAD_TOO_LARGE.into_response() }
    }))).await;
    let provider = ProviderConfig { kind: "openai".into(), base_url: url, ..Default::default() };
    let failure = cloud::transcribe(&reqwest::Client::new(), &Default::default(), &provider, two_part_wav(), Some("fala.wav"), "", Duration::from_secs(30))
        .await.unwrap_err();
    task.abort();
    assert_eq!(failure.status, Some(413));
    assert!(failure.error.detail.contains("413"), "{}", failure.error.detail);
}

const WAV: &[u8] = b"RIFF\x26\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x00\x00";

/// Compila `code` no lugar do FFmpeg e devolve o caminho dele.
async fn fake_ffmpeg(directory: &std::path::Path, code: String) -> String {
    let directory = directory.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let source = directory.join("fake_ffmpeg.rs");
        let binary = directory.join(if cfg!(windows) { "fake-ffmpeg.exe" } else { "fake-ffmpeg" });
        std::fs::write(&source, code).unwrap();
        assert!(std::process::Command::new("rustc").args(["--edition=2024", "-o"])
            .arg(&binary).arg(&source).status().unwrap().success());
        binary.to_string_lossy().into_owned()
    }).await.unwrap()
}

/// Só aceita `audio.wav` com conteúdo de WAV e, com `refuse_all`, nem isso. Conta os pedidos.
async fn wav_only_endpoint(refuse_all: bool) -> (ProviderConfig, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let (url, task) = endpoint(Router::new().route("/audio/transcriptions", post(move |req: Request<Body>| {
        let count = count.clone();
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            let body = axum::body::to_bytes(req.into_body(), 65_536).await.unwrap();
            let text = String::from_utf8_lossy(&body);
            if refuse_all || !text.contains("filename=\"audio.wav\"") || !text.contains("WAVEfmt ") {
                return (StatusCode::BAD_REQUEST, "{\"error\":{\"message\":\"Unsupported audio format for this model\"}}").into_response();
            }
            "{\"text\":\"Fala convertida.\"}".into_response()
        }
    }))).await;
    (ProviderConfig { id: "cloud".into(), kind: "openai".into(), base_url: url, ..Default::default() }, calls, task)
}

#[tokio::test]
async fn refused_m4a_is_converted_and_the_next_one_goes_straight_as_wav() {
    let temp = tempfile::tempdir().unwrap();
    let (mut provider, calls, task) = wav_only_endpoint(false).await;
    provider.converter_path = fake_ffmpeg(temp.path(),
        format!("fn main() {{ let wav: &[u8] = &{WAV:?}; std::fs::write(std::env::args().last().unwrap(), wav).unwrap(); }}")).await;
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![provider], ..Default::default() }).await;
    for total in [2, 3] {
        let result = service.transcribe(Bytes::from_static(b"audio-m4a"), Some("fala.m4a".into()), Profile::Dictation).await;
        assert_eq!(result.unwrap().text, "Fala convertida.");
        assert_eq!(calls.load(Ordering::SeqCst), total, "o segundo ditado não repete a recusa");
    }
    task.abort();
}

/// O conversor de mentira só trabalha com a lista de formatos antes da entrada: sem ela, uma playlist abriria outro arquivo.
#[tokio::test]
async fn converter_only_opens_formats_that_carry_their_own_sound() {
    let temp = tempfile::tempdir().unwrap();
    let provider = ProviderConfig { converter_path: fake_ffmpeg(temp.path(), format!(r#"
fn main() {{
    let args: Vec<String> = std::env::args().collect();
    let input = args.iter().position(|a| a == "-i").unwrap();
    let list = args.iter().position(|a| a == "-format_whitelist").filter(|at| *at < input).expect("sem lista");
    let formats: Vec<&str> = args[list + 1].split(',').collect();
    assert!(formats.contains(&"mov") && formats.contains(&"matroska"));
    assert!(!formats.iter().any(|f| ["hls", "concat", "dash"].contains(f)));
    let wav: &[u8] = &{WAV:?};
    std::fs::write(args.last().unwrap(), wav).unwrap();
}}
"#)).await, ..Default::default() };
    let wav = super::audio::normalize(&provider, Bytes::from_static(b"audio-m4a"), Some("fala.m4a")).await.unwrap();
    assert_eq!(&wav[..], WAV);
}

#[tokio::test]
async fn refused_format_without_converter_says_what_to_do() {
    let (mut provider, calls, task) = wav_only_endpoint(false).await;
    provider.converter_path = "conversor-que-nao-existe".into();
    let failure = cloud::transcribe(&reqwest::Client::new(), &Default::default(), &provider, Bytes::from_static(b"audio-m4a"), Some("fala.m4a"), "",
        Duration::from_secs(30)).await.unwrap_err();
    task.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(failure.status, Some(400), "para a fila, segue sendo a recusa do serviço");
    assert_eq!(failure.error.code, "audio_converter_missing");
    assert_eq!(failure.error.detail,
        "Este modelo parece não aceitar esse formato de áudio (HTTP 400). Escolha outro modelo ou instale o FFmpeg no servidor.");
}

#[tokio::test]
async fn conversion_stops_at_the_service_deadline() {
    let temp = tempfile::tempdir().unwrap();
    let (mut provider, calls, task) = wav_only_endpoint(false).await;
    provider.converter_path = fake_ffmpeg(temp.path(), "fn main() { loop { std::thread::park(); } }".into()).await;
    let (client, refused) = (reqwest::Client::new(), cloud::RefusedFormats::default());
    let attempt = cloud::transcribe(&client, &refused, &provider, Bytes::from_static(b"audio-m4a"), Some("fala.m4a"), "", Duration::from_secs(3));
    let failure = tokio::time::timeout(Duration::from_secs(30), attempt).await.expect("a conversão passou do prazo").unwrap_err();
    task.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(failure.error.code, "audio_conversion_failed");
}

#[tokio::test]
async fn refused_wav_is_not_sent_again() {
    let (provider, calls, task) = wav_only_endpoint(true).await;
    // 44,1 kHz: o conversor aceitaria trabalhar nele, e mesmo assim não há segundo pedido.
    let failure = cloud::transcribe(&reqwest::Client::new(), &Default::default(), &provider, long_wav(44_100, &[1; 200]), Some("fala.wav"), "",
        Duration::from_secs(30)).await.unwrap_err();
    task.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(failure.error.code, "transcription_provider_failed");
}

async fn installed_whisper() -> (tempfile::TempDir, ProviderConfig) {
    tokio::task::spawn_blocking(|| {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("Whisper instalado");
        std::fs::create_dir(&directory).unwrap();
        let program = directory.join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" });
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/whisper_server.rs");
        assert!(std::process::Command::new("rustc").args(["--edition=2024", "-o"])
            .arg(&program).arg(source).status().unwrap().success());
        let model = directory.join("ggml-model.bin");
        std::fs::write(&model, b"fixture").unwrap();
        let provider = ProviderConfig { id: "whisper".into(), kind: "whisper_cpp".into(), language: "pt".into(),
            executable_path: program.to_string_lossy().into_owned(), model_path: model.to_string_lossy().into_owned(),
            ..Default::default() };
        (temp, provider)
    }).await.unwrap()
}

#[tokio::test]
async fn local_process_is_reused_and_stopped_by_its_owner() {
    let (temp, provider) = installed_whisper().await;
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![provider.clone()],
        state_path: temp.path().join("wait.json").to_string_lossy().into_owned(), ..Default::default() }).await;
    let (first, second) = tokio::join!(
        service.transcribe(Bytes::from_static(WAV), Some("fala.wav".into()), Profile::Dictation),
        service.transcribe(Bytes::from_static(WAV), Some("fala.wav".into()), Profile::Dictation),
    );
    assert_eq!(first.unwrap().text, "Transcrição local em português.");
    assert_eq!(second.unwrap().text, "Transcrição local em português.");
    // Um processo atendeu os dois pedidos. Partidas que morreram antes de escutar (porta tomada) não contam.
    let listening = std::fs::read_to_string(std::path::Path::new(&provider.model_path).with_extension("listening")).unwrap();
    assert_eq!(listening.lines().count(), 1);
    service.shutdown().await;
    assert!(!temp.path().join("transcription-local.json").exists());
}

/// A porta do Whisper é reservada e solta antes de ele subir: outro processo pode tomá-la nesse meio, e o
/// Whisper sai antes de escutar. Uma partida que morre assim tenta de novo numa porta nova.
#[tokio::test]
async fn local_process_that_dies_on_start_is_retried_on_a_new_port() {
    let (temp, provider) = installed_whisper().await;
    std::fs::write(&provider.model_path, "exit-first").unwrap();
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![provider.clone()],
        state_path: temp.path().join("wait.json").to_string_lossy().into_owned(), ..Default::default() }).await;
    let text = service.transcribe(Bytes::from_static(WAV), Some("fala.wav".into()), Profile::Dictation).await.unwrap().text;
    assert_eq!(text, "Transcrição local em português.");
    let starts = std::fs::read_to_string(std::path::Path::new(&provider.model_path).with_extension("starts")).unwrap();
    assert_eq!(starts.lines().count(), 2, "uma partida que morreu e outra que subiu");
    let listening = std::fs::read_to_string(std::path::Path::new(&provider.model_path).with_extension("listening")).unwrap();
    assert_eq!(listening.lines().count(), 1);
    service.shutdown().await;
}

#[tokio::test]
async fn shutdown_stops_a_local_inference_without_waiting_for_its_response() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (temp, provider) = installed_whisper().await;
    let gate = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(&provider.model_path, format!("hold:{}", gate.local_addr().unwrap().port())).unwrap();
    let service = Arc::new(TranscriptionService::default());
    service.configure(ConfigSnapshot { providers: vec![provider], state_path: temp.path().join("wait.json").to_string_lossy().into_owned(), ..Default::default() }).await;
    let request = { let service = service.clone(); tokio::spawn(async move {
        service.transcribe(Bytes::from_static(WAV), None, Profile::File).await
    }) };
    let (mut control, _) = gate.accept().await.unwrap();
    control.read_exact(&mut [0]).await.unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(2), service.shutdown()).await.is_ok();
    if !stopped { control.write_all(b"R").await.unwrap(); }
    drop(control);
    let result = request.await.unwrap();
    service.shutdown().await;
    assert!(stopped, "O desligamento ficou preso à resposta da inferência");
    assert!(result.is_err(), "Uma inferência encerrada não pode ser publicada como sucesso");
    assert!(!temp.path().join("transcription-local.json").exists());
}

#[tokio::test]
async fn shutdown_never_activates_the_configured_external_fallback() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (temp, provider) = installed_whisper().await;
    let gate = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(&provider.model_path, format!("hold:{}", gate.local_addr().unwrap().port())).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let (url, endpoint_task) = endpoint(Router::new().route("/audio/transcriptions", post(move || {
        let count = count.clone();
        async move { count.fetch_add(1, Ordering::SeqCst); "{\"text\":\"Reserva externa.\"}" }
    }))).await;
    let service = Arc::new(TranscriptionService::default());
    service.configure(ConfigSnapshot { providers: vec![provider, ProviderConfig { id: "reserve".into(), kind: "openai".into(), base_url: url, ..Default::default() }],
        state_path: temp.path().join("wait.json").to_string_lossy().into_owned(), ..Default::default() }).await;
    let request = { let service = service.clone(); tokio::spawn(async move {
        service.transcribe(Bytes::from_static(WAV), None, Profile::File).await
    }) };
    let (mut control, _) = gate.accept().await.unwrap();
    control.read_exact(&mut [0]).await.unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(2), service.shutdown()).await.is_ok();
    if !stopped { control.write_all(b"R").await.unwrap(); }
    drop(control);
    let result = request.await.unwrap();
    service.shutdown().await; endpoint_task.abort();
    assert!(stopped);
    assert!(result.is_err(), "Cancelar a inferência não autoriza uma nova chamada externa");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn startup_reaps_an_owned_orphan_without_a_configuration_request() {
    reaps_owned_orphan(true).await;
}

#[cfg(unix)]
#[tokio::test]
async fn configuration_reaps_an_owned_orphan_without_starting_an_inference() {
    reaps_owned_orphan(false).await;
}

#[cfg(unix)]
async fn reaps_owned_orphan(at_startup: bool) {
    use crate::list::procs::{ProcessView, SystemProcs};
    use tokio::io::AsyncReadExt;
    let (temp, provider) = installed_whisper().await;
    let gate = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(&provider.model_path, format!("start-gate:{}", gate.local_addr().unwrap().port())).unwrap();
    let mut command = tokio::process::Command::new(&provider.executable_path);
    command.args(["--host", "127.0.0.1", "--port", "0", "--language", "pt", "--no-gpu", "--model"])
        .arg(&provider.model_path).env("HANGAR_TRANSCRIPTION_OWNER", "fixture-owned").process_group(0).kill_on_drop(true);
    let mut child = command.spawn().unwrap();
    let pid = child.id().unwrap();
    // O `spawn` volta antes de o Linux publicar o ambiente do processo, que é por onde o dono dele é conferido: só
    // depois do sinal da fixture ele está de pé.
    let _started = tokio::time::timeout(Duration::from_secs(30), async {
        let (mut started, _) = gate.accept().await.unwrap();
        started.read_exact(&mut [0]).await.unwrap();
        started
    }).await.expect("a fixture não partiu");
    let view = SystemProcs::default(); view.prefetch(&[pid as i64]);
    let birth = view.start_time(pid as i64).unwrap();
    std::fs::create_dir(temp.path().join(".hangar")).unwrap();
    let record = temp.path().join(".hangar/transcription-local.json");
    std::fs::write(&record, serde_json::json!({"pid":pid,"birth":birth,"owner":"fixture-owned","parent":0,"parent_birth":0.0}).to_string()).unwrap();
    let service = TranscriptionService::default();
    if at_startup {
        service.recover_on_startup(temp.path()).await;
    } else {
        service.configure(ConfigSnapshot { state_path: temp.path().join(".hangar/wait.json").to_string_lossy().into_owned(), ..Default::default() }).await;
    }
    let reaped = tokio::time::timeout(Duration::from_secs(30), child.wait()).await.is_ok();
    if !reaped { child.kill().await.unwrap(); }
    assert!(reaped, "A inicialização deixou o processo órfão vivo sem uma chamada de configuração");
    assert!(!record.exists());
}

#[tokio::test]
async fn missing_local_model_is_a_visible_failure() {
    let (temp, mut provider) = installed_whisper().await;
    provider.model_path = temp.path().join("modelo-ausente.bin").to_string_lossy().into_owned();
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![provider], ..Default::default() }).await;
    let error = service.transcribe(Bytes::from_static(WAV), None, Profile::Dictation).await.unwrap_err();
    assert_eq!(error.code, "whisper_model_missing");
}

#[tokio::test]
async fn missing_converter_does_not_forward_local_audio_to_cloud() {
    let (_temp, mut provider) = installed_whisper().await;
    provider.converter_path = "conversor-que-nao-existe".into();
    let service = TranscriptionService::default();
    service.configure(ConfigSnapshot { providers: vec![provider], ..Default::default() }).await;
    let error = service.transcribe(Bytes::from_static(b"audio-webm"), Some("fala.webm".into()), Profile::Dictation).await.unwrap_err();
    assert_eq!(error.code, "audio_converter_missing");
}

#[tokio::test]
async fn health_port_must_belong_to_the_started_process() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(super::process::owns_port(std::process::id(), port).await.unwrap());
    assert!(!super::process::owns_port(0, port).await.unwrap());
}

#[tokio::test]
async fn transcribe_here_uses_server_configuration() {
    let (provider, provider_task) = endpoint(Router::new().route("/audio/transcriptions", post(openai_endpoint))).await;
    let temporary = tempfile::tempdir().unwrap();
    // Impede que o .env do checkout entre na fixture.
    std::fs::create_dir_all(temporary.path().join(".hangar/current")).unwrap();
    let mut state = crate::routes::AppState::new(crate::config::test_config("fixture-internal", "fixture-owner"));
    state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::for_home(temporary.path()));
    let directory = &state.accounts.env.claude_base;
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(directory.join("runtime-config.json"), serde_json::json!({
        "transcription_providers":[{"id":"p", "kind":"openai", "model":"modelo-do-usuario", "base_url":provider}],
        "ditado_vocabulario":"hangar-send"
    }).to_string()).unwrap();
    let result = super::routes::transcribe_here(&state, bytes::Bytes::from_static(b"bytes-do-audio"), Some("fala.wav".into()), Profile::Dictation)
        .await.unwrap();
    assert_eq!(result.text, "Transcrição em português.");
    provider_task.abort();
}

#[tokio::test]
async fn local_process_receives_bounded_threads_and_overlaps_converter_with_cold_start() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (temp, mut provider) = installed_whisper().await;
    let whisper_gate = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let converter_gate = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let converter_port = converter_gate.local_addr().unwrap().port();
    std::fs::write(&provider.model_path, format!("start-gate:{}", whisper_gate.local_addr().unwrap().port())).unwrap();
    provider.converter_path = fake_ffmpeg(temp.path(), format!(r#"
use std::io::{{Read, Write}};
use std::net::TcpStream;
fn main() {{
    let output = std::env::args().last().unwrap();
    let mut control = TcpStream::connect(("127.0.0.1", {converter_port})).unwrap();
    control.write_all(b"C").unwrap();
    control.read_exact(&mut [0]).unwrap();
    let wav = b"RIFF\x26\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x00\x00";
    std::fs::write(output, wav).unwrap();
}}
"#)).await;

    let service = Arc::new(TranscriptionService::default());
    service.configure(ConfigSnapshot {
        providers: vec![provider.clone()],
        state_path: temp.path().join("wait.json").to_string_lossy().into_owned(),
        ..Default::default()
    }).await;

    let request = {
        let service = service.clone();
        tokio::spawn(async move {
            service.transcribe(Bytes::from_static(b"audio-webm"), Some("fala.webm".into()), Profile::Dictation).await
        })
    };

    // Ambos precisam sinalizar simultaneamente: prova que `audio::normalize` e o boot do `whisper-server` rodam sobrepostos.
    let (mut conv_ctl, mut whisper_ctl) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            async {
                let (mut stream, _) = converter_gate.accept().await.unwrap();
                let mut byte = [0u8; 1];
                stream.read_exact(&mut byte).await.unwrap();
                assert_eq!(&byte, b"C");
                stream
            },
            async {
                let (mut stream, _) = whisper_gate.accept().await.unwrap();
                let mut byte = [0u8; 1];
                stream.read_exact(&mut byte).await.unwrap();
                assert_eq!(&byte, b"S");
                stream
            },
        )
    })
    .await
    .expect("conversor e boot do whisper-server devem rodar em paralelo");

    conv_ctl.write_all(b"G").await.unwrap();
    whisper_ctl.write_all(b"G").await.unwrap();
    drop((conv_ctl, whisper_ctl));

    let result = tokio::time::timeout(Duration::from_secs(10), request).await.unwrap().unwrap().unwrap();
    assert_eq!(result.text, "Transcrição local em português.");
    let expected_threads = super::local::whisper_threads(
        std::thread::available_parallelism().map(std::num::NonZeroUsize::get).unwrap_or(2),
    );
    let passed_threads: usize = std::fs::read_to_string(std::path::Path::new(&provider.model_path).with_extension("threads"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(passed_threads, expected_threads);
    service.shutdown().await;
}
