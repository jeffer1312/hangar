//! As linhas de aviso e erro do log que vão à telemetria. A camada só põe a linha num canal limitado
//! (cheio, descarta e conta o descarte); a tarefa de `telemetry_routes` limpa (`telemetry_scrub`) e conta.
use std::fmt::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use hangar_telemetry::wire::is_name;

use tokio::sync::mpsc;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

const CAPACITY: usize = 256;
/// Os únicos campos do evento que entram, e só com valor no formato de nome: o resto pode trazer
/// texto da pessoa (nome de sessão, caminho, resposta de um serviço).
const SAFE_KEYS: &[&str] = &[
    "code", "codigo", "status", "kind", "cause", "step", "provider", "surface", "error", "ok", "result", "attempt",
    "ms", "http_status", "method",
];

#[derive(Debug, PartialEq)]
pub(crate) struct Line {
    /// Hora da captura: só entra a linha capturada dentro da coleta em vigor.
    pub(crate) at: chrono::DateTime<chrono::Utc>,
    pub(crate) error: bool,
    pub(crate) target: String,
    /// A mensagem e os campos seguros `k=v`; a mensagem ainda sem limpeza.
    pub(crate) message: String,
}

type Channel = (mpsc::Sender<Line>, Mutex<Option<mpsc::Receiver<Line>>>, Arc<AtomicU64>);

static CHANNEL: LazyLock<Channel> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel(CAPACITY);
    (tx, Mutex::new(Some(rx)), Arc::new(AtomicU64::new(0)))
});

/// Tira do lote o que foi capturado antes do início da coleta em vigor; devolve quantas saíram.
pub(crate) fn keep_since(lines: &mut Vec<Line>, since: chrono::DateTime<chrono::Utc>) -> usize {
    let before = lines.len();
    lines.retain(|line| line.at >= since);
    before - lines.len()
}

/// Quantas linhas o canal cheio descartou desde a última leitura.
pub(crate) fn take_dropped() -> u64 { CHANNEL.2.swap(0, Ordering::Relaxed) }

/// O consumidor desta vida; só o primeiro pedido leva.
pub(crate) fn take_lines() -> Option<mpsc::Receiver<Line>> { CHANNEL.1.lock().ok()?.take() }

/// A camada que `init_log` instala ao lado do `fmt`.
pub fn layer() -> Capture { Capture(CHANNEL.0.clone(), CHANNEL.2.clone()) }

pub struct Capture(mpsc::Sender<Line>, Arc<AtomicU64>);

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let error = match *meta.level() {
            Level::ERROR => true,
            Level::WARN => false,
            _ => return,
        };
        // O aviso da própria telemetria viraria outra linha a contar.
        let target = meta.target();
        if target.starts_with("hangar_telemetry") || target.starts_with("hangar_server::telemetry") {
            return;
        }
        let mut text = Text::default();
        event.record(&mut text);
        if self.0.try_send(Line { at: chrono::Utc::now(), error, target: target.to_owned(), message: text.0 }).is_err() {
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct Text(String);

impl Text {
    fn push(&mut self, args: fmt::Arguments<'_>) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        let _ = self.0.write_fmt(args);
    }

    /// Campo de chave segura com valor de nome; em minúsculas porque o `kind` do `io::Error` vem `NotFound`.
    fn field(&mut self, key: &str, value: &str) {
        let value = value.to_ascii_lowercase();
        if SAFE_KEYS.contains(&key) && is_name(&value) {
            self.push(format_args!("{key}={value}"));
        }
    }
}

impl Visit for Text {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" { self.push(format_args!("{value}")) } else { self.field(field.name(), value) }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" { self.push(format_args!("{value:?}")) } else { self.field(field.name(), &format!("{value:?}")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn only_warn_and_error_go_out_with_their_fields() {
        let (tx, mut rx) = mpsc::channel(8);
        let subscriber = tracing_subscriber::registry().with(Capture(tx, Arc::default()));
        // Com um assinante só, o interesse que outro teste em paralelo gravou desligaria estes pontos
        // (o mesmo cuidado de `groups/store.rs`).
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        tracing::subscriber::with_default(subscriber, || {
            // O alvo deste módulo é da telemetria e seria ignorado: os pontos levam o de outro.
            tracing::info!(target: "hangar_server::list", "só no arquivo");
            tracing::warn!(target: "hangar_server::list", code = "list_failed", n = 3, session = "minha-sessao", "lista não lida: {}", "x");
            tracing::error!(target: "hangar_server::telemetry_routes", "da própria telemetria");
            tracing::error!(target: "hangar_telemetry::send", "do crate");
            tracing::error!(target: "hangar_server::list", kind = ?std::io::ErrorKind::NotFound, code = "Fulano Silva", status = 502, "sumiu");
        });
        let target = "hangar_server::list".to_owned();
        let (first, second) = (rx.try_recv().unwrap(), rx.try_recv().unwrap());
        assert_eq!((first.error, first.target, first.message), (false, target.clone(), "lista não lida: x code=list_failed".to_owned()));
        assert_eq!((second.error, second.target, second.message), (true, target, "sumiu kind=notfound status=502".to_owned()), "código fora do formato sai inteiro");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn telemetry_lines_captured_before_the_collection_started_are_not_kept() {
        let since: chrono::DateTime<chrono::Utc> = "2026-11-30T12:00:00Z".parse().unwrap();
        let line = |at: &str| Line { at: at.parse().unwrap(), error: true, target: "hangar_server::list".into(), message: "falhou".into() };
        let mut lines = vec![line("2026-11-30T11:59:59Z"), line("2026-11-30T12:00:00Z"), line("2026-11-30T12:00:01Z")];
        assert_eq!(keep_since(&mut lines, since), 1, "esperava no canal quando a coleta começou");
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn full_channel_drops_instead_of_waiting() {
        let (tx, mut rx) = mpsc::channel(1);
        let dropped = Arc::new(AtomicU64::new(0));
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        tracing::subscriber::with_default(tracing_subscriber::registry().with(Capture(tx, dropped.clone())), || {
            tracing::warn!(target: "hangar_server::list", "primeira");
            tracing::warn!(target: "hangar_server::list", "segunda");
            tracing::warn!(target: "hangar_server::list", "terceira");
        });
        assert_eq!(rx.try_recv().unwrap().message, "primeira");
        assert!(rx.try_recv().is_err());
        assert_eq!(dropped.load(Ordering::Relaxed), 2, "o descarte é contado");
    }

    /// A falha de E/S da fila sai com o código e a causa fechada, sem a frase do erro, que pode citar o caminho.
    #[test]
    fn a_queue_io_failure_goes_out_with_its_cause_and_without_the_path() {
        let (tx, mut rx) = mpsc::channel(8);
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        tracing::subscriber::with_default(tracing_subscriber::registry().with(Capture(tx, Arc::default())), || {
            let err = crate::runtime::actor::io_failure(std::io::Error::other("/home/fulano/sessao-privada/state.json"));
            assert_eq!(err.code, "queue_io");
        });
        let captured = rx.try_recv().unwrap();
        assert!(captured.message.contains("code=queue_io"), "{}", captured.message);
        assert!(captured.message.contains("cause=io_error"), "{}", captured.message);
        assert!(!captured.message.contains("fulano") && !captured.message.contains("sessao-privada"), "{}", captured.message);
    }

    #[test]
    fn warn_cause_survives_capture_and_scrub_while_free_text_and_secrets_are_dropped() {
        use hangar_core::warn_cause::WarnCause;
        let (tx, mut rx) = mpsc::channel(8);
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let cause = WarnCause::new("json_invalid");
        let queue_cause = WarnCause::new("queue_closed");
        let secret_msg = format!("falha em /home/fulano/.claude.json com token {}exemplo1234567890", "sk-");
        tracing::subscriber::with_default(tracing_subscriber::registry().with(Capture(tx, Arc::default())), || {
            tracing::warn!(
                target: "hangar_server::config_sync",
                code = "jev_startup_migration_failed",
                step = "chave",
                cause = &cause as &dyn std::error::Error,
                msg = %secret_msg,
                "migração do Jev da subida falhou"
            );
            tracing::warn!(
                target: "hangar_server::runtime",
                code = "queue_io",
                cause = &queue_cause as &dyn std::error::Error,
                reason = "C:\\Users\\Fulano\\sessao-privada\\state.json falhou",
                "runtime falhou em E/S (diário ou transcript)"
            );
        });
        let scrubber = crate::diag_report::Scrubber::new(Some("/home/fulano".into()), None);
        let words = crate::telemetry_scrub::Names::default().words().unwrap();
        let first = crate::telemetry_scrub::clean(&scrubber, &rx.try_recv().unwrap().message, &words);
        let second = crate::telemetry_scrub::clean(&scrubber, &rx.try_recv().unwrap().message, &words);
        assert!(first.contains("code=jev_startup_migration_failed"), "{first}");
        assert!(first.contains("step=chave"), "{first}");
        assert!(first.contains("cause=json_invalid"), "{first}");
        assert!(!first.contains("fulano") && !first.contains("exemplo1234567890"), "{first}");
        assert!(second.contains("code=queue_io"), "{second}");
        assert!(second.contains("cause=queue_closed"), "{second}");
        assert!(!second.contains("Fulano") && !second.contains("sessao-privada"), "{second}");
    }

    #[test]
    fn jev_migration_report_emits_closed_code_and_cause_without_leaking_path_or_secret() {
        let dir = tempfile::tempdir().unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", dir.path().to_string_lossy()),
            ("LOCALAPPDATA", dir.path().join("local").to_string_lossy()),
        ]);
        let (tx, mut rx) = mpsc::channel(8);
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let subscriber = tracing_subscriber::registry().with(Capture(tx, Arc::default()));
        tracing::subscriber::with_default(subscriber, || {
            crate::config_sync::jev_startup::report(
                &env,
                "chave",
                hangar_core::warn_cause::WarnCause::new("json_invalid"),
                "erro ao ler /home/fulano/.claude/settings.json com tsk-secret-key-999999",
            );
        });
        let captured = rx.try_recv().unwrap();
        assert!(captured.message.contains("code=jev_startup_migration_failed"), "{}", captured.message);
        assert!(captured.message.contains("step=chave"), "{}", captured.message);
        assert!(captured.message.contains("cause=json_invalid"), "{}", captured.message);
        assert!(!captured.message.contains("fulano"), "{}", captured.message);
        assert!(!captured.message.contains("tsk-secret"), "{}", captured.message);
    }
}
