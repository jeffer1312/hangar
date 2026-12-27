// crates/hangar-runtime/src/queue_confirm.rs
//! Sincronização de `queue_confirmed` com o `user_msg` real do `FileTail` no mesmo hub.
//! Com a fila em SQLite WAL, a confirmação sai em microsegundos e pode vencer o leitor do transcript,
//! fazendo os clientes apagarem `queued-…` por alguns quadros antes de o `user_msg` real chegar.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Weak;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::broadcast::{self, error::{RecvError, TryRecvError}};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::queue_feed::QueueFrame;
use crate::side::{Hub, Out};

/// Prazo máximo para reter `queue_confirmed` aguardando o `user_msg` do transcript.
/// Cobre a corrida entre o WAL rápido e o leitor do transcript sem prender comandos locais sem eco.
pub(crate) const CONFIRM_HOLD: Duration = Duration::from_millis(800);
/// Folga para casar um `user_msg` que saiu no canal pouco antes da bolha `queued-…` ser publicada.
pub(crate) const USER_MSG_SLACK: Duration = Duration::from_secs(2);
/// Quantos `user_msg` recentes lembrar para liberar confirmações que chegam depois do transcript.
const RECENT_USER_MSGS_CAP: usize = 32;

/// Texto de um quadro `user_msg` vindo do `FileTail`; `None` para outros eventos ou quadros inválidos.
pub(crate) fn user_msg_text(frame: &[u8]) -> Option<String> {
    // Barato antes do serde: o leitor manda todo quadro, inclusive resultado de ferramenta grande.
    memchr::memmem::find(frame, b"\"user_msg\"")?;
    let frame = std::str::from_utf8(frame).ok()?;
    let data: String = frame.split("\r\n").filter_map(|line| line.strip_prefix("data: ")).collect::<Vec<_>>().join("\n");
    let v = serde_json::from_str::<Value>(&data).ok()?;
    (v.get("kind").and_then(Value::as_str) == Some("user_msg"))
        .then(|| v.get("text").and_then(Value::as_str).unwrap_or_default().to_owned())
}

fn confirm_match_score_once(real: &str, queued: &str) -> Option<u8> {
    let real = real.trim();
    let queued = queued.trim();
    if queued.is_empty() || real.is_empty() {
        return None;
    }
    if real == queued
        || real.lines().any(|line| line.trim() == queued)
        || real.split_whitespace().eq(queued.split_whitespace())
    {
        return Some(2);
    }
    let size = queued.chars().count();
    (size >= 8 && (real.lines().any(|line| line.trim().starts_with(queued)) || real.contains(queued)))
        .then_some(1)
}

fn confirm_match_score(real: &str, queued: &str) -> Option<u8> {
    let trimmed = real.trim();
    let base = confirm_match_score_once(trimmed, queued);
    let stripped = trimmed
        .strip_prefix("/plan ")
        .and_then(|rest| confirm_match_score_once(rest, queued));
    match (base, stripped) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn queue_frame_text(data: &str) -> Option<String> {
    serde_json::from_str::<Value>(data).ok()?.get("text").and_then(Value::as_str).map(str::to_owned)
}

struct PendingConfirm {
    frame: QueueFrame,
    text: String,
    deadline: Duration,
}

#[derive(Default)]
pub(crate) struct ConfirmGate {
    /// Bolhas `queued-…` já emitidas sem confirmação nesta geração e o instante da última emissão.
    published_unconfirmed: HashMap<String, Duration>,
    /// `user_msg` recentes emitidos pelo `FileTail` ainda não pareados com uma confirmação.
    recent_user_msgs: VecDeque<(String, Duration)>,
    /// Confirmações retidas aguardando o `user_msg` correspondente ou o teto `CONFIRM_HOLD`.
    pending: Vec<PendingConfirm>,
}

impl ConfirmGate {
    pub(crate) fn note_published(&mut self, frame: &QueueFrame, now: Duration) {
        if frame.event == "message" && frame.id.starts_with("queued-") {
            // Atualiza o instante a cada transição (ex.: `delivered: false -> true`) para que um
            // `user_msg` antigo de antes da fila esperar nunca case com a entrega atual.
            self.published_unconfirmed.insert(frame.id.clone(), now);
        }
    }

    /// Limpa ids que saíram da projeção e devolve confirmações retidas deles para aposentar nos clientes
    /// antes de o retrato ser podado por `retain_queue`.
    pub(crate) fn retain_present(&mut self, present: &HashSet<String>) -> Vec<QueueFrame> {
        self.published_unconfirmed.retain(|id, _| present.contains(id));
        let mut released = Vec::new();
        let mut i = 0;
        while i < self.pending.len() {
            if !present.contains(&self.pending[i].frame.id) {
                released.push(self.pending.remove(i).frame);
            } else {
                i += 1;
            }
        }
        released
    }

    pub(crate) fn on_user_msg(&mut self, text: String, now: Duration) -> Vec<QueueFrame> {
        // Prioriza correspondência exata antes de prefixo, usando a ordem de chegada como desempate.
        if let Some(i) = self
            .pending
            .iter()
            .enumerate()
            .filter_map(|(i, p)| confirm_match_score(&text, &p.text).map(|score| (i, score)))
            .max_by(|(ai, a), (bi, b)| a.cmp(b).then_with(|| bi.cmp(ai)))
            .map(|(i, _)| i)
        {
            return vec![self.pending.remove(i).frame];
        }
        self.recent_user_msgs.push_back((text, now));
        while self.recent_user_msgs.len() > RECENT_USER_MSGS_CAP {
            self.recent_user_msgs.pop_front();
        }
        Vec::new()
    }

    pub(crate) fn on_confirmed(&mut self, frame: QueueFrame, now: Duration, hold_enabled: bool) -> Option<QueueFrame> {
        self.pending.retain(|p| p.frame.id != frame.id);
        let published_at = self.published_unconfirmed.remove(&frame.id);
        if !hold_enabled {
            return Some(frame);
        }
        let Some(published_at) = published_at else {
            return Some(frame);
        };
        let Some(text) = queue_frame_text(&frame.data).filter(|t| !t.trim().is_empty()) else {
            return Some(frame);
        };
        if let Some(i) = self
            .recent_user_msgs
            .iter()
            .enumerate()
            .filter_map(|(i, (msg, at))| {
                (at.saturating_add(USER_MSG_SLACK) >= published_at)
                    .then(|| confirm_match_score(msg, &text).map(|score| (i, score)))
                    .flatten()
            })
            .max_by(|(ai, a), (bi, b)| a.cmp(b).then_with(|| bi.cmp(ai)))
            .map(|(i, _)| i)
        {
            self.recent_user_msgs.remove(i);
            return Some(frame);
        }
        self.pending.push(PendingConfirm { frame, text, deadline: now + CONFIRM_HOLD });
        None
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn flush_expired(&mut self, now: Duration) -> Vec<QueueFrame> {
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].deadline <= now {
                ready.push(self.pending.remove(i).frame);
            } else {
                i += 1;
            }
        }
        ready
    }

    pub(crate) fn flush_all(&mut self) -> Vec<QueueFrame> {
        self.pending.drain(..).map(|p| p.frame).collect()
    }

    pub(crate) fn next_wait(&self, now: Duration, fallback: Duration) -> Duration {
        self.pending
            .iter()
            .map(|p| p.deadline.saturating_sub(now))
            .min()
            .map_or(fallback, |d| d.min(fallback))
    }
}

pub(crate) struct GateClock {
    started: Instant,
}

impl GateClock {
    pub(crate) fn start() -> Self {
        Self { started: Instant::now() }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

pub(crate) enum DrainResult {
    Closed,
    Ok { ready: Vec<QueueFrame>, confirm_trigger: bool },
}

pub(crate) fn drain_tail(
    tail: &mut Option<broadcast::Receiver<Out>>,
    generation: u64,
    gate: &mut ConfirmGate,
    now: Duration,
) -> DrainResult {
    let Some(rx) = tail.as_mut() else {
        return DrainResult::Ok { ready: Vec::new(), confirm_trigger: false };
    };
    let mut ready = Vec::new();
    let mut confirm_trigger = false;
    loop {
        match rx.try_recv() {
            Ok(Out::Close) | Err(TryRecvError::Closed) => return DrainResult::Closed,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Lagged(_)) => {
                ready.extend(gate.flush_all());
                confirm_trigger = true;
            }
            Ok(Out::Tail(g, frame)) if g == generation => {
                if let Some(text) = user_msg_text(&frame) {
                    ready.extend(gate.on_user_msg(text, now));
                    confirm_trigger = true;
                }
            }
            Ok(_) => {}
        }
    }
    DrainResult::Ok { ready, confirm_trigger }
}

pub(crate) fn publish_all(hub: &Hub, generation: u64, frames: &[QueueFrame]) -> bool {
    frames.iter().all(|frame| hub.publish_queue(generation, frame))
}

enum TailEvent {
    Closed,
    Lagged,
    UserMsg(String),
}

async fn tail_next(tail: &mut Option<broadcast::Receiver<Out>>, generation: u64) -> TailEvent {
    let Some(rx) = tail else { return std::future::pending().await };
    loop {
        match rx.recv().await {
            Err(RecvError::Closed) | Ok(Out::Close) => return TailEvent::Closed,
            Err(RecvError::Lagged(_)) => return TailEvent::Lagged,
            Ok(Out::Tail(g, frame)) if g == generation => {
                if let Some(text) = user_msg_text(&frame) {
                    return TailEvent::UserMsg(text);
                }
            }
            Ok(_) => {}
        }
    }
}

pub(crate) enum WaitOutcome {
    Closed,
    Poll,
    ConfirmHeadless,
}

pub(crate) struct FeedTarget<'a> {
    pub hub: &'a Weak<Hub>,
    pub generation: u64,
    pub headless_confirm: bool,
}

/// Executa `fut` mantendo o prazo de 800 ms das confirmações retidas ativo durante esperas longas
/// (como `confirm_headless` ou releitura da projeção). Devolve `false` se o hub fechou no meio.
pub(crate) async fn run_while_flushing<T, F: std::future::Future<Output = T>>(
    fut: F,
    hub: &Weak<Hub>,
    generation: u64,
    gate: &mut ConfirmGate,
    clock: &GateClock,
) -> Option<T> {
    tokio::pin!(fut);
    loop {
        if !gate.has_pending() {
            return Some(fut.await);
        }
        let wait = gate.next_wait(clock.elapsed(), CONFIRM_HOLD);
        tokio::select! {
            out = &mut fut => return Some(out),
            _ = tokio::time::sleep(wait) => {
                let expired = gate.flush_expired(clock.elapsed());
                if !expired.is_empty() {
                    let h = hub.upgrade()?;
                    if !publish_all(&h, generation, &expired) {
                        return None;
                    }
                }
            }
        }
    }
}

/// Aguarda o próximo gatilho de releitura (aviso do observador, batimento ou sinal do Codex),
/// liberando confirmações retidas assim que o `user_msg` correspondente sai do `FileTail` ou o prazo vence.
pub(crate) async fn wait_next_round(
    target: FeedTarget<'_>,
    wake: &Notify,
    tail: &mut Option<broadcast::Receiver<Out>>,
    gate: &mut ConfirmGate,
    clock: &GateClock,
    heartbeat: Duration,
) -> WaitOutcome {
    let poll_at = tokio::time::Instant::now() + heartbeat;
    loop {
        let remaining = poll_at.saturating_duration_since(tokio::time::Instant::now());
        let wait = gate.next_wait(clock.elapsed(), remaining);
        tokio::select! {
            _ = wake.notified() => return WaitOutcome::Poll,
            _ = tokio::time::sleep(wait) => {
                let expired = gate.flush_expired(clock.elapsed());
                if !expired.is_empty() {
                    let Some(h) = target.hub.upgrade() else { return WaitOutcome::Closed };
                    if !publish_all(&h, target.generation, &expired) {
                        return WaitOutcome::Closed;
                    }
                }
                if tokio::time::Instant::now() >= poll_at {
                    return WaitOutcome::Poll;
                }
            }
            event = tail_next(tail, target.generation) => {
                match event {
                    TailEvent::Closed => return WaitOutcome::Closed,
                    TailEvent::Lagged => {
                        let flushed = gate.flush_all();
                        if !flushed.is_empty() {
                            let Some(h) = target.hub.upgrade() else { return WaitOutcome::Closed };
                            if !publish_all(&h, target.generation, &flushed) {
                                return WaitOutcome::Closed;
                            }
                        }
                        if target.headless_confirm {
                            return WaitOutcome::ConfirmHeadless;
                        }
                    }
                    TailEvent::UserMsg(text) => {
                        let released = gate.on_user_msg(text, clock.elapsed());
                        if !released.is_empty() {
                            let Some(h) = target.hub.upgrade() else { return WaitOutcome::Closed };
                            if !publish_all(&h, target.generation, &released) {
                                return WaitOutcome::Closed;
                            }
                        }
                        if target.headless_confirm {
                            return WaitOutcome::ConfirmHeadless;
                        }
                    }
                }
            }
        }
    }
}
