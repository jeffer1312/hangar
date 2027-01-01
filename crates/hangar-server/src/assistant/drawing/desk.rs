//! O desenho da vez, em memória e um por máquina. O pronto é um arquivo que sai do disco junto com o estado dele.
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use hangar_api::assistant::{Drawing, DrawingError, DrawingSource, DrawingState};
use hangar_core::ids::random_hex;
use tempfile::TempPath;
use tokio::sync::watch;

use super::super::lock;

/// Quanto se espera um desenho, somadas as contas tentadas.
const DEADLINE: Duration = Duration::from_secs(5 * 60);

pub struct Desk {
    request: Mutex<Option<Request>>,
    /// O último desenho posto em uso: o `id` e o `rev` em que a aparência ficou.
    pub(super) used: Mutex<Option<(String, String)>>,
    pub(super) deadline: Duration,
}

struct Request {
    id: String,
    ask: Ask,
    phase: Phase,
}

/// O que a pessoa pediu.
pub(super) enum Ask {
    Photo,
    Description(String),
}

enum Phase {
    Drawing(watch::Sender<bool>),
    Ready(TempPath),
    Failed(DrawingError),
}

/// Como o desenho terminou.
pub(super) enum End {
    Ready(TempPath),
    Failed(DrawingError),
    Stopped,
}

impl End {
    pub(super) fn failed(reason: &str) -> Self {
        Self::refused("look_drawing_failed", reason)
    }

    pub(super) fn refused(code: &str, msg: &str) -> Self {
        Self::Failed(DrawingError { code: code.to_owned(), msg: msg.to_owned() })
    }
}

impl Default for Desk {
    fn default() -> Self {
        Self::with_deadline(DEADLINE)
    }
}

impl Desk {
    pub fn with_deadline(deadline: Duration) -> Self {
        Self { request: Mutex::default(), used: Mutex::default(), deadline }
    }

    /// Abre o pedido e devolve o sinal de parada dele; `None` com outro em andamento. O resultado anterior é descartado.
    pub(super) fn begin(&self, ask: Ask) -> Option<watch::Receiver<bool>> {
        let mut request = lock(&self.request);
        if matches!(&*request, Some(Request { phase: Phase::Drawing(_), .. })) {
            return None;
        }
        let (stop, stopped) = watch::channel(false);
        *request = Some(Request { id: random_hex(8), ask, phase: Phase::Drawing(stop) });
        Some(stopped)
    }

    /// O fim do pedido em andamento; o que foi cancelado não deixa nada, nem quando o desenho ficou pronto antes.
    pub(super) fn finish(&self, end: End) {
        let mut request = lock(&self.request);
        let Some(Request { phase, .. }) = request.as_mut() else { return };
        let cancelled = matches!(phase, Phase::Drawing(stop) if *stop.borrow());
        match end {
            End::Ready(file) if !cancelled => *phase = Phase::Ready(file),
            End::Failed(error) if !cancelled => *phase = Phase::Failed(error),
            _ => *request = None,
        }
    }

    /// Descarta o desenho `id`; o de outro `id` fica. O que está em andamento recebe a parada, e `Sender::closed` é o fim dele.
    pub(super) fn discard(&self, id: &str) -> Option<watch::Sender<bool>> {
        let mut request = lock(&self.request);
        let current = request.as_ref().filter(|request| request.id == id)?;
        if let Phase::Drawing(stop) = &current.phase {
            stop.send_replace(true);
            return Some(stop.clone());
        }
        *request = None;
        None
    }

    pub(super) fn ready(&self, id: &str) -> Option<PathBuf> {
        match lock(&self.request).as_ref() {
            Some(Request { id: current, phase: Phase::Ready(file), .. }) if current == id => Some(file.to_path_buf()),
            _ => None,
        }
    }

    pub(super) fn view(&self, available: bool) -> Drawing {
        let request = lock(&self.request);
        let Some(Request { id, ask, phase }) = request.as_ref() else {
            return Drawing { state: DrawingState::Idle, id: None, source: None, description: None, error: None, available };
        };
        let (state, error) = match phase {
            Phase::Drawing(_) => (DrawingState::Drawing, None),
            Phase::Ready(_) => (DrawingState::Ready, None),
            Phase::Failed(error) => (DrawingState::Failed, Some(error.clone())),
        };
        let (source, description) = match ask {
            Ask::Photo => (DrawingSource::Photo, None),
            Ask::Description(text) => (DrawingSource::Description, Some(text.clone())),
        };
        Drawing { state, id: Some(id.clone()), source: Some(source), description, error, available }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (TempPath, PathBuf) {
        let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let path = file.to_path_buf();
        (file, path)
    }

    fn cat() -> Ask {
        Ask::Description("um gato".into())
    }

    #[test]
    fn one_drawing_at_a_time_and_the_new_request_discards_the_unused_one() {
        let desk = Desk::default();
        assert_eq!(desk.view(true).state, DrawingState::Idle);
        assert!(desk.begin(cat()).is_some());
        assert!(desk.begin(Ask::Photo).is_none(), "um em andamento");
        assert!(desk.discard("outro").is_none());
        let busy = desk.view(true);
        assert_eq!((busy.state, busy.source, busy.description.as_deref()), (DrawingState::Drawing, Some(DrawingSource::Description), Some("um gato")));

        let (ready, path) = file();
        desk.finish(End::Ready(ready));
        let id = desk.view(true).id.unwrap();
        assert_eq!(desk.ready(&id), Some(path.clone()));
        assert_eq!(desk.ready("outro"), None);
        assert!(desk.discard("outro").is_none() && desk.ready(&id).is_some(), "só sai o desenho pedido");
        assert!(desk.begin(Ask::Photo).is_some());
        assert!(!path.exists() && desk.ready(&id).is_none(), "o pronto e não usado sai do disco");
    }

    #[test]
    fn a_cancelled_drawing_leaves_nothing_even_when_it_was_ready() {
        let desk = Desk::default();
        let stop = desk.begin(cat()).unwrap();
        let id = desk.view(true).id.unwrap();
        assert!(desk.discard(&id).is_some() && *stop.borrow());
        let (ready, path) = file();
        desk.finish(End::Ready(ready));
        assert_eq!(desk.view(true).state, DrawingState::Idle);
        assert!(!path.exists());
        assert!(desk.discard(&id).is_none());
    }
}
