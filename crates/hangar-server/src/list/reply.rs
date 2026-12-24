// crates/hangar-server/src/list/reply.rs
//! Última resposta da sessão parada na linha da lista (`_decorate_replies`, registry.py:1919),
//! lida pelo histórico Rust com o mesmo corte de 8 eventos do Python.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::lettered::{self, awaits_reply};
use hangar_api::session::SessionRow;
use regex::Regex;

use super::capped::Capped;
use crate::transcript::py::{is_space, py_re};
use crate::transcript::history::dated_history_capped;
use crate::transcript::{HistoryRequest, Provider, TAIL_WINDOW};

const HISTORY_LIMIT: usize = 8;
/// A resposta à conferência do Hangar pode vir depois de várias ferramentas: a anterior a ela fica mais longe.
const CHECK_LIMIT: usize = 200;
// Mesmo teto do `DEEP_TAIL` dos links: cauda sem evento não pode fazer a lista reler o arquivo todo.
pub(crate) const MAX_TAIL: u64 = 8 * 1024 * 1024;
const MAX_CHARS: usize = 160;

// archive.py:90-92
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| py_re(r"\[([^\]]+)\]\([^)]*\)"));
static MD_MARK: LazyLock<Regex> = LazyLock::new(|| py_re(r"[*_`~]{1,3}"));
static MD_START: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?m)^\s{0,3}(?:[#>]+\s*|[-*+]\s+|\d+\.\s+)"));

/// `archive._texto_simples`: tira link, início de bloco e marcação do markdown, junta os espaços.
pub fn plain_text(text: &str) -> String {
    let text = MD_LINK.replace_all(text, "${1}");
    let text = MD_START.replace_all(&text, "");
    let text = MD_MARK.replace_all(&text, "");
    text.split(is_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

pub(crate) fn tail_events(provider: Provider, jsonl: &Path, queue: Option<PathBuf>, limit: usize) -> io::Result<Vec<(f64, ChatEvent)>> {
    let req = HistoryRequest { provider, jsonl: jsonl.to_owned(), queue, limit: Some(limit), tail_window: TAIL_WINDOW };
    dated_history_capped(&req, MAX_TAIL)
}

/// Onde a conversa acaba para a lista e a resposta dela: a resposta à conferência do Hangar não é a da conversa.
fn shown_reply(events: &[(f64, ChatEvent)]) -> (usize, Option<usize>) {
    let end = crate::owner_ask::before_check(events);
    (end, events[..end].iter().rposition(|(_, ev)| ev.kind == ChatKind::AssistantMsg && ev.text.as_deref().is_some_and(|t| !t.is_empty())))
}

/// A cauda da conversa com o que `shown_reply` acha nela.
fn shown_tail(provider: Provider, jsonl: &Path, queue: Option<PathBuf>) -> io::Result<(Vec<(f64, ChatEvent)>, usize, Option<usize>)> {
    let events = tail_events(provider, jsonl, queue.clone(), HISTORY_LIMIT)?;
    let (end, found) = shown_reply(&events);
    if found.is_none_or(|i| events[i].1.text.as_deref().is_some_and(hangar_delegation::coord_marker::is_coord_only_reply)) && events.len() >= HISTORY_LIMIT {
        let longer = tail_events(provider, jsonl, queue, CHECK_LIMIT)?;
        // Só a conferência pede a leitura longa: sem ela, a linha segue com a cauda curta.
        if crate::owner_ask::before_check(&longer) < longer.len() {
            let (end, found) = shown_reply(&longer);
            return Ok((longer, end, found));
        }
    }
    Ok((events, end, found))
}

/// O texto cru da última resposta, com a marcação que a linha da lista tira.
pub(crate) fn last_reply_text(provider: Provider, jsonl: &Path) -> io::Result<Option<String>> {
    let (mut events, _, found) = shown_tail(provider, jsonl, None)?;
    Ok(found.and_then(|i| events.swap_remove(i).1.text))
}

fn last_event_at(events: &[(f64, ChatEvent)]) -> Option<f64> {
    events.iter().rev().find(|(ts, ev)| *ts != 0.0 && ev.kind != ChatKind::Notice).map(|(ts, _)| *ts)
}

/// Há quanto a conversa parou. O mtime só vale sem evento datado na cauda: ele anda sem conversa nenhuma.
/// Falha de leitura é `None`: quem pergunta desiste de adormecer.
pub fn conversation_idle(provider: Provider, transcript: &Path) -> Option<Duration> {
    let events = match tail_events(provider, transcript, None, HISTORY_LIMIT) {
        Ok(events) => events,
        Err(error) => {
            tracing::warn!(kind = ?error.kind(), "adormecer: conversa ilegível, sessão fica acordada");
            return None;
        }
    };
    let event = last_event_at(&events).and_then(|ts| SystemTime::UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(ts).ok()?));
    event.or_else(|| std::fs::metadata(transcript).and_then(|m| m.modified()).ok())?.elapsed().ok()
}

struct Cached {
    jsonl: String,
    mtime: Option<f64>,
    provider: String,
    text: Option<String>,
    at: Option<f64>,
    activity: Option<f64>,
    awaits: bool,
    lettered: bool,
}

/// Por sessão, a resposta lida para (transcript, mtime, provider): a lista roda a cada 2 s e o
/// transcript só é relido quando muda.
#[derive(Default)]
pub struct ReplyCache(Capped<String, Cached>);

impl ReplyCache {
    /// Preenche `last_reply`/`last_reply_at`/`awaiting_reply` das linhas Claude e Codex: só a parada com transcript
    /// tem resposta. Linha de provedor que o Rust não lê fica como veio. Falha de leitura deixa a
    /// linha sem resposta, sem cache, e volta para quem chamou registrar. Na parada, `last_activity`
    /// entra com o mtime (a chave do cache) e sai com a hora do último evento da conversa.
    #[must_use = "sem registrar a falha, a linha parece só não ter resposta"]
    pub fn decorate(
        &mut self,
        rows: &mut [SessionRow],
        queue_of: impl Fn(&str) -> Option<PathBuf>,
    ) -> Vec<(String, io::Error)> {
        let mut failures = Vec::new();
        for row in rows {
            let Some(provider) = Provider::parse(&row.provider) else { continue };
            row.last_reply = None;
            row.last_reply_at = None;
            row.awaiting_reply = false;
            row.lettered_options = false;
            let Some(jsonl) = row.jsonl.clone().filter(|j| !j.is_empty() && row.state == "idle") else {
                continue;
            };
            let hit = self.0.get(&row.name).is_some_and(|c| {
                c.jsonl == jsonl && c.mtime == row.last_activity && c.provider == row.provider
            });
            if !hit {
                let (mut events, end, found) = match shown_tail(provider, Path::new(&jsonl), queue_of(&row.name)) {
                    Ok(tail) => tail,
                    Err(error) => {
                        failures.push((row.name.clone(), error));
                        continue;
                    }
                };
                let activity = last_event_at(&events);
                // Pedido do dono depois da resposta: as letras dela já tiveram resposta (ou deram lugar a outro pedido).
                let answered = found.is_some_and(|i| events[i + 1..end].iter().any(|(_, ev)| ev.kind == ChatKind::UserMsg));
                let (text, at, awaits, lettered) = match found.map(|i| events.swap_remove(i).1) {
                    // As letras se leem no texto cru: `plain_text` tira a marcação que as distingue de uma frase.
                    Some(ev) => (
                        ev.text.as_deref().map(|t| plain_text(t).chars().take(MAX_CHARS).collect()),
                        ev.ts.filter(|&ts| ts != 0.0).or(row.last_activity),
                        !answered && ev.text.as_deref().is_some_and(|t| !hangar_delegation::coord_marker::is_coord_only_reply(t) && awaits_reply(t)),
                        !answered && ev.text.as_deref().is_some_and(|t| !lettered::parse(t).is_empty()),
                    ),
                    None => (None, None, false, false),
                };
                let entry =
                    Cached { jsonl, mtime: row.last_activity, provider: row.provider.clone(), text, at, activity, awaits, lettered };
                self.0.insert(row.name.clone(), entry);
            }
            let Some(cached) = self.0.get(&row.name) else { continue };
            row.last_reply = cached.text.clone();
            row.last_reply_at = cached.at;
            row.awaiting_reply = cached.awaits;
            row.lettered_options = cached.lettered;
            // O mtime do transcript anda sem conversa nenhuma (o Claude toca o arquivo parado), e o prazo de ocultar e adormecer nunca venceria.
            if let Some(at) = cached.activity { row.last_activity = Some(at); }
        }
        failures
    }

    /// `_forget`: nome reusado por outra sessão não herda a resposta da morta.
    pub fn forget(&mut self, name: &str) {
        self.0.remove(name);
    }

    /// Renomear a sessão leva a resposta junto (registry.py:2830).
    pub fn rename(&mut self, old: &str, new: &str) {
        if let Some(cached) = self.0.remove(old) {
            self.0.insert(new.to_string(), cached);
        }
    }
}

/// Grupos com execução `orq` na lista: executor e revisor não levam `orq_arbiter`, o grupo só aparece na linha `orq`.
pub fn orq_groups<'a>(rows: impl IntoIterator<Item = &'a SessionRow>) -> Vec<String> {
    rows.into_iter().filter(|r| r.provider == "orq").filter_map(|r| r.pair_gid.clone()).collect()
}

/// Os grupos `orq` da última lista; sem lista ainda, nenhum.
pub(crate) fn current_orq_groups(st: &crate::routes::AppState) -> Vec<String> {
    st.list.last_rows().map(|rows| orq_groups(rows.iter())).unwrap_or_default()
}

/// A marca é de opções em letras, e não do pedido aberto pelo `notify_owner`, que também a acende.
pub(crate) fn awaits_letters(row: &SessionRow) -> bool { row.awaiting_reply && row.owner_ask.is_none() }

/// A escolha em letras é do dono só na sessão livre: parada, sem fila nem pergunta aberta, fora de filha ligada e de
/// papel de orquestração, onde quem responde é o pai ou o condutor.
pub fn may_await(row: &SessionRow, orq: &[String]) -> bool { row.linked_by.is_none() && at_rest(row, orq) }

fn at_rest(row: &SessionRow, orq: &[String]) -> bool {
    row.state == "idle" && row.queue_waiting == 0 && row.pending_questions == 0 && row.provider != "orq" && row.orq_arbiter.is_none()
        && !row.pair_gid.as_deref().is_some_and(|gid| orq.iter().any(|g| g == gid))
}

/// Depois de tudo que ainda mexe no estado (pergunta segurada pelo plugin, fila): fora de `may_await`, sem a marca; na filha, a do pai.
pub fn only_free(rows: &mut [SessionRow], orq: &[String]) {
    for row in rows.iter_mut() {
        let (asks, child) = (row.awaiting_reply && at_rest(row, orq), row.linked_by.is_some());
        (row.awaiting_reply, row.awaiting_parent) = (asks && !child, asks && child);
    }
}
