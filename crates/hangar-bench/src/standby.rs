//! Quem não conseguiu iniciar (pausado) e quem o dono tirou da comparação, divididos entre a fila da rodada e os
//! pedidos da tela.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::record::now_ts;

/// Um competidor que não iniciou: as tarefas dele esperam, e as dos outros seguem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Paused {
    pub competitor: String,
    pub reason: String,
    pub since_ts: f64,
    /// Ele iniciou e parou depois (conta no limite, página sem guardar): o motivo não diz que ele não iniciou.
    #[serde(default)]
    pub started: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Board {
    pub paused: Vec<Paused>,
    pub dropped: Vec<String>,
    /// A fila acabou: um pedido novo já não muda esta passada.
    closed: bool,
}

impl Board {
    pub(crate) fn is_paused(&self, competitor: &str) -> bool {
        self.paused.iter().any(|paused| paused.competitor == competitor)
    }

    pub(crate) fn is_dropped(&self, competitor: &str) -> bool {
        self.dropped.iter().any(|dropped| dropped == competitor)
    }
}

/// O que aconteceu com o pedido de tentar de novo ou de seguir sem o competidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lifted {
    Done,
    NotPaused,
    /// A passada está terminando: o pedido vale depois do fim dela.
    Closed,
}

pub(crate) struct Control {
    board: watch::Sender<Board>,
    clock: fn() -> f64,
}

impl Control {
    pub(crate) fn new(paused: Vec<Paused>, dropped: Vec<String>) -> Self {
        Self::with_clock(paused, dropped, now_ts)
    }

    pub(crate) fn with_clock(paused: Vec<Paused>, dropped: Vec<String>, clock: fn() -> f64) -> Self {
        Self { board: watch::channel(Board { paused, dropped, closed: false }).0, clock }
    }

    pub(crate) fn board(&self) -> Board {
        self.board.borrow().clone()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Board> {
        self.board.subscribe()
    }

    pub(crate) fn pause(&self, competitor: &str, reason: &str, started: bool) {
        let since_ts = (self.clock)();
        self.board.send_if_modified(|board| {
            if board.is_paused(competitor) || board.is_dropped(competitor) {
                return false;
            }
            board.paused.push(Paused { competitor: competitor.to_owned(), reason: reason.to_owned(), since_ts, started });
            true
        });
    }

    fn lift(&self, competitor: &str, drop: bool) -> Lifted {
        let mut lifted = Lifted::Done;
        self.board.send_if_modified(|board| {
            let Some(at) = board.paused.iter().position(|paused| paused.competitor == competitor) else {
                lifted = Lifted::NotPaused;
                return false;
            };
            if board.closed {
                lifted = Lifted::Closed;
                return false;
            }
            board.paused.remove(at);
            if drop {
                board.dropped.push(competitor.to_owned());
            }
            true
        });
        lifted
    }

    /// As tarefas do competidor voltam para a fila.
    pub(crate) fn retry(&self, competitor: &str) -> Lifted {
        self.lift(competitor, false)
    }

    /// O que o competidor não fez sai da rodada.
    pub(crate) fn drop_out(&self, competitor: &str) -> Lifted {
        self.lift(competitor, true)
    }

    /// Fecha a passada se todos de `waiting` seguem pausados; `false` quando um pedido soltou alguém nesse meio-tempo.
    pub(crate) fn close(&self, waiting: &BTreeSet<&str>) -> bool {
        self.board.send_if_modified(|board| {
            let still = waiting.iter().all(|competitor| board.is_paused(competitor));
            board.closed |= still;
            false
        });
        self.board.borrow().closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_saved_before_the_started_field_is_a_start_failure() {
        let paused: Paused = serde_json::from_str(r#"{"competitor": "a", "reason": "sem login", "since_ts": 1.0}"#).unwrap();
        assert!(!paused.started);
    }

    #[test]
    fn a_pause_keeps_the_first_reason_and_time_and_is_lifted_once() {
        let control = Control::with_clock(Vec::new(), Vec::new(), || 42.0);
        control.pause("a", "sem login", false);
        control.pause("a", "outro motivo", true);
        assert_eq!(control.board().paused, [Paused { competitor: "a".into(), reason: "sem login".into(), since_ts: 42.0, started: false }]);
        assert_eq!(control.retry("b"), Lifted::NotPaused);
        assert_eq!(control.retry("a"), Lifted::Done);
        assert_eq!(control.retry("a"), Lifted::NotPaused);
        control.pause("a", "sem login", false);
        assert_eq!(control.drop_out("a"), Lifted::Done);
        assert_eq!((control.board().paused.len(), control.board().dropped), (0, vec!["a".to_owned()]));
        control.pause("a", "tarde demais", false);
        assert!(!control.board().is_paused("a"), "quem saiu não volta a esperar");
    }

    /// O pedido que chega entre a fila esvaziar e a passada fechar ainda vale; depois de fechada, espera o fim dela.
    #[test]
    fn closing_loses_to_a_request_that_came_first_and_wins_over_a_later_one() {
        let control = Control::with_clock(Vec::new(), Vec::new(), || 1.0);
        control.pause("a", "x", false);
        control.pause("b", "x", false);
        control.retry("a");
        assert!(!control.close(&BTreeSet::from(["a", "b"])), "a foi solto: a fila anda");
        assert!(control.close(&BTreeSet::from(["b"])));
        assert_eq!((control.retry("b"), control.retry("a")), (Lifted::Closed, Lifted::NotPaused));
    }
}
