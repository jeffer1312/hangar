//! `dictation.timing`: quanto cada etapa de um pedido de ditado levou, para achar onde vai o tempo
//! entre parar de falar e o texto aparecer. Sem texto, chave nem caminho.
use std::{cell::RefCell, future::Future};

use tokio::time::Instant;

use axum::response::Response;
use serde_json::json;

use crate::routes::AppState;

#[derive(Default)]
/// `kind`: o serviço nas listas da telemetria; `audio`: a duração do áudio, quando o formato a diz.
struct Timing { config_ms: u64, read_ms: u64, store_ms: u64, stt_ms: u64, organize_ms: u64, provider: String, kind: &'static str,
    bytes: Option<usize>, audio: Option<std::time::Duration>, code: String }

tokio::task_local! { static TIMING: RefCell<Timing>; }

/// `Read`: corpo do pedido ou arquivo já enviado; `Store`: gravação do áudio no cofre de anexos.
pub(crate) enum Step { Config, Read, Store, Stt, Organize }

/// Soma o tempo de `work` na etapa do pedido medido; fora de `measure` não faz nada. A soma sai no
/// `Drop`: a etapa cortada por prazo (futuro descartado) é a lenta que se quer ver.
pub(crate) async fn timed<F: Future>(step: Step, work: F) -> F::Output {
    let _elapsed = Elapsed { step, started: Instant::now() };
    work.await
}

struct Elapsed { step: Step, started: Instant }

impl Drop for Elapsed {
    fn drop(&mut self) {
        let ms = self.started.elapsed().as_millis() as u64;
        note(|t| *match self.step {
            Step::Config => &mut t.config_ms, Step::Read => &mut t.read_ms, Step::Store => &mut t.store_ms,
            Step::Stt => &mut t.stt_ms, Step::Organize => &mut t.organize_ms,
        } += ms);
    }
}

fn note(change: impl FnOnce(&mut Timing)) {
    let _ = TIMING.try_with(|t| change(&mut t.borrow_mut()));
}

/// Anotado antes do provedor: a transcrição cortada pelo prazo ainda diz o tamanho do áudio.
pub(crate) fn received(bytes: usize, audio: Option<std::time::Duration>) {
    note(|t| { t.bytes = Some(bytes); t.audio = audio; });
}

/// Duração de um WAV pelo cabeçalho (bytes do bloco `data` sobre bytes por segundo). Outro formato não diz sem
/// decodificar: `None`.
pub(crate) fn wav_duration(content: &[u8]) -> Option<std::time::Duration> {
    if content.len() < 12 || &content[..4] != b"RIFF" || &content[8..12] != b"WAVE" { return None; }
    let u32_at = |at: usize| content.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (mut at, mut rate) = (12usize, None);
    while let (Some(id), Some(size)) = (content.get(at..at + 4), u32_at(at + 4)) {
        match id {
            b"fmt " => rate = u32_at(at + 16).filter(|r| *r > 0),
            b"data" => {
                // Gravação ao vivo deixa o tamanho em aberto (0 ou 0xFFFFFFFF), e o envio cortado declara mais do que chegou.
                let arrived = (content.len() - (at + 8).min(content.len())) as u64;
                let size = if size == 0 { arrived } else { u64::from(size).min(arrived) };
                return rate.map(|rate| std::time::Duration::from_secs_f64(size as f64 / f64::from(rate)));
            }
            _ => {}
        }
        at = at.checked_add(8 + size as usize + (size as usize & 1))?;
    }
    None
}

/// O que só quem transcreve sabe: provedor (nome de exibição e tipo) e código da falha.
pub(crate) fn transcribed(provider: Option<(&str, &'static str)>, code: Option<&str>) {
    note(|t| {
        let (name, kind) = provider.unwrap_or_default();
        t.provider = name.to_owned();
        t.kind = kind;
        if let Some(code) = code { t.code = code.to_owned(); }
    });
}

/// Código de quem desistiu fora da transcrição e da organização (o prazo público, por exemplo).
pub(crate) fn failed(code: &str) {
    note(|t| t.code = code.to_owned());
}

pub(crate) fn organized(code: Option<&str>) {
    if let Some(code) = code { failed(code); }
}

/// Roda o pedido e grava uma linha no diário do servidor (`~/.hangar/logs/diario/servidor-rust`).
/// Funções simples, não `async fn`: cada camada `async` guardaria outra cópia do futuro do pedido, que em debug já
/// estoura a pilha da thread de teste.
pub(crate) fn measure(st: &AppState, route: &'static str, guest: bool, work: impl Future<Output = Response>) -> impl Future<Output = Response> {
    let dir = crate::diag::diary_dir_in(&st.accounts.env);
    // Ditado do convidado não conta.
    let telemetry = st.telemetry.clone().filter(|t| !guest && t.enabled());
    measure_into(route, work, move |line| {
        if let Some(telemetry) = &telemetry { count(telemetry, route, &line); }
        // O descarte pode vir no desligamento do runtime, onde `spawn_blocking` entraria em pânico.
        if tokio::runtime::Handle::try_current().is_ok() { crate::diag::record(dir, vec![line], "ditado"); }
    })
}

fn measure_into(route: &'static str, work: impl Future<Output = Response>, record: impl FnOnce(serde_json::Value)) -> impl Future<Output = Response> {
    TIMING.scope(RefCell::default(), async move {
        // Declarado antes de `work`: descartado o pedido, o passo em curso soma o tempo antes de a linha sair.
        let mut line = Line { route, started: Instant::now(), record: Some(record) };
        let response = work.await;
        line.write(Some(response.status().as_u16()));
        response
    })
}

/// `dictation`: rota, desfecho e a faixa do total da linha do diário (sem texto nem código livre).
fn count(telemetry: &hangar_telemetry::Telemetry, route: &'static str, line: &serde_json::Value) {
    use hangar_telemetry::events::{Code, Dims, Event};
    let outcome = match (line["status"].is_null(), line["nivel"].as_str()) {
        (true, _) => "cancelled",
        (false, Some("ok")) => "ok",
        (false, Some("aviso")) => "warning",
        _ => "error",
    };
    // Sem total não há faixa: contar zero inventaria um ditado instantâneo.
    let Some(total) = line["total_ms"].as_u64() else { return };
    let mut dims = Dims::new().with("route", Code::fixed(route)).with("status", Code::fixed(outcome))
        .with("audio", hangar_telemetry::events::audio_band(line["audio_ms"].as_u64().map(std::time::Duration::from_millis)));
    // Sem transcrição (cancelado, prazo antes do serviço) não há provedor a comparar.
    if let Some(kind) = line["provider_kind"].as_str().filter(|kind| !kind.is_empty()) {
        dims = dims.with("provider", Code::known(kind, hangar_telemetry::events::DICTATION_PROVIDERS));
    }
    telemetry.duration(Event::Dictation, dims, std::time::Duration::from_millis(total));
}

/// A linha do pedido. Sem status (conexão que caiu e descartou o pedido), sai no `Drop` como `cancelled`.
struct Line<R: FnOnce(serde_json::Value)> { route: &'static str, started: Instant, record: Option<R> }

impl<R: FnOnce(serde_json::Value)> Line<R> {
    fn write(&mut self, status: Option<u16>) {
        let Some(record) = self.record.take() else { return };
        let mut timing = TIMING.try_with(RefCell::take).unwrap_or_default();
        let level = match status {
            None => { timing.code = "cancelled".into(); "aviso" }
            Some(status) if status >= 400 => {
                // Recusa montada fora da transcrição (404, 413, 422): o status vira o código, sem ler o corpo.
                if timing.code.is_empty() { timing.code = format!("http_{status}"); }
                "erro"
            }
            Some(_) if timing.code.is_empty() => "ok",
            Some(_) => "aviso",
        };
        record(json!({"evento": "dictation.timing", "nivel": level, "rota": self.route, "status": status, "codigo": timing.code,
            "provider": timing.provider, "bytes": timing.bytes, "config_ms": timing.config_ms, "read_ms": timing.read_ms,
            "store_ms": timing.store_ms, "stt_ms": timing.stt_ms,
            "organize_ms": timing.organize_ms, "total_ms": self.started.elapsed().as_millis() as u64,
            "provider_kind": timing.kind, "audio_ms": timing.audio.map(|d| d.as_millis() as u64)}));
    }
}

impl<R: FnOnce(serde_json::Value)> Drop for Line<R> {
    fn drop(&mut self) { self.write(None); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    /// O passo cortado pelo prazo é justamente o lento: o tempo dele não pode sumir com o futuro descartado.
    #[tokio::test(start_paused = true)]
    async fn dictation_timing_keeps_a_step_cut_by_a_deadline() {
        let timing = TIMING.scope(RefCell::default(), async {
            let cut = tokio::time::timeout(std::time::Duration::from_millis(500), timed(Step::Stt, std::future::pending::<()>())).await;
            assert!(cut.is_err());
            TIMING.with(RefCell::take)
        }).await;
        assert_eq!(timing.stt_ms, 500);
    }

    /// Conexão que cai no meio descarta o pedido: a linha sai mesmo assim, com o tempo das etapas até ali.
    #[tokio::test(start_paused = true)]
    async fn dictation_timing_records_a_request_dropped_mid_step() {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = lines.clone();
        let request = measure_into("ditado", async {
            timed(Step::Config, tokio::time::sleep(std::time::Duration::from_millis(40))).await;
            timed(Step::Stt, std::future::pending::<Response>()).await
        }, move |line| sink.lock().unwrap().push(line));
        assert!(tokio::time::timeout(std::time::Duration::from_millis(300), request).await.is_err());
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_eq!((line["nivel"].as_str(), line["codigo"].as_str(), line["status"].as_u64()), (Some("aviso"), Some("cancelled"), None), "{line}");
        assert_eq!((line["config_ms"].as_u64(), line["stt_ms"].as_u64(), line["total_ms"].as_u64()), (Some(40), Some(260), Some(300)), "{line}");
    }

    async fn one_line(work: impl Future<Output = Response>) -> serde_json::Value {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = lines.clone();
        measure_into("ditado", work, move |line| sink.lock().unwrap().push(line)).await;
        let mut lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        lines.remove(0)
    }

    /// Recusa montada fora da transcrição (404, 413, 422) não fica sem código.
    #[tokio::test]
    async fn dictation_timing_names_an_unnoted_error_by_its_status() {
        let line = one_line(async { axum::http::StatusCode::UNPROCESSABLE_ENTITY.into_response() }).await;
        assert_eq!((line["nivel"].as_str(), line["codigo"].as_str()), (Some("erro"), Some("http_422")), "{line}");
    }

    /// O prazo público vence a transcrição: a linha diz que foi o prazo e guarda o tamanho anotado antes do provedor.
    #[tokio::test(start_paused = true)]
    async fn dictation_timing_marks_the_public_deadline_and_keeps_the_bytes() {
        let line = one_line(async {
            let cut = super::super::http::within_public_deadline(180, async {
                received(5, None);
                timed(Step::Stt, std::future::pending::<Result<(), crate::transcription::model::TranscriptionError>>()).await
            }).await;
            assert!(cut.is_err());
            axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response()
        }).await;
        assert_eq!((line["codigo"].as_str(), line["bytes"].as_u64(), line["stt_ms"].as_u64()), (Some("transcription_deadline"), Some(5), Some(180_000)), "{line}");
    }

    /// O tempo do ditado só se compara com o mesmo serviço e o mesmo tamanho de áudio.
    #[tokio::test]
    async fn dictation_telemetry_says_the_service_and_the_audio_length() {
        use hangar_telemetry::events::{Code, Dims, Event};
        let line = one_line(async {
            received(10, Some(std::time::Duration::from_secs(20)));
            transcribed(Some(("Meu Whisper da sala", "whisper_cpp")), None);
            axum::http::StatusCode::OK.into_response()
        }).await;
        let home = tempfile::tempdir().unwrap();
        let telemetry = crate::telemetry_hooks::test_telemetry(home.path(), true);
        count(&telemetry, "ditado", &line);
        let dims = Dims::new().with("route", Code::fixed("ditado")).with("status", Code::fixed("ok"))
            .with("audio", Code::fixed("lt30s")).with("provider", Code::fixed("whisper_cpp"));
        assert_eq!(telemetry.counters().iter().map(|c| (c.event.clone(), c.dims.clone())).collect::<Vec<_>>(),
            [(Event::Dictation.as_str().to_owned(), dims.into_wire())]);
        assert!(!serde_json::to_string(&telemetry.counters()).unwrap().contains("sala"), "o nome dado pela pessoa não sai");
    }

    #[test]
    fn wav_duration_reads_the_header_and_nothing_else() {
        let wav = |rate: u32, data: u32, body: usize| {
            let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            out.extend(16u32.to_le_bytes());
            out.extend([1, 0, 1, 0]);
            out.extend(16_000u32.to_le_bytes());
            out.extend(rate.to_le_bytes());
            out.extend([2, 0, 16, 0]);
            out.extend(b"data");
            out.extend(data.to_le_bytes());
            out.extend(vec![0u8; body]);
            out
        };
        assert_eq!(wav_duration(&wav(32_000, 64_000, 64_000)), Some(std::time::Duration::from_secs(2)));
        assert_eq!(wav_duration(&wav(32_000, 0, 32_000)), Some(std::time::Duration::from_secs(1)), "gravação ao vivo: vale o que chegou");
        assert_eq!(wav_duration(b"\x1aE\xdf\xa3 webm"), None);
        assert_eq!(wav_duration(&wav(0, 64_000, 10)), None, "taxa zero não divide");
        assert_eq!(wav_duration(&wav(32_000, 320_000, 32_000)), Some(std::time::Duration::from_secs(1)), "envio cortado: vale o que chegou");
    }

    #[test]
    fn dictation_telemetry_needs_the_total() {
        let home = tempfile::tempdir().unwrap();
        let telemetry = crate::telemetry_hooks::test_telemetry(home.path(), true);
        count(&telemetry, "ditado", &json!({"status": 200, "nivel": "ok"}));
        assert!(telemetry.counters().is_empty());
        count(&telemetry, "ditado", &json!({"status": 200, "nivel": "ok", "total_ms": 50}));
        assert_eq!(telemetry.counters().len(), 1);
    }

    /// Leitura do corpo ou do arquivo e gravação no cofre entram em campos próprios.
    #[tokio::test(start_paused = true)]
    async fn dictation_timing_counts_reading_and_storing() {
        let line = one_line(async {
            timed(Step::Read, tokio::time::sleep(std::time::Duration::from_millis(30))).await;
            timed(Step::Store, tokio::time::sleep(std::time::Duration::from_millis(20))).await;
            axum::http::StatusCode::OK.into_response()
        }).await;
        assert_eq!((line["read_ms"].as_u64(), line["store_ms"].as_u64(), line["codigo"].as_str()), (Some(30), Some(20), Some("")), "{line}");
    }
}
