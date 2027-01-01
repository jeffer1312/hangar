//! A cada mensagem do dono, procura notas e entrega as que servem junto com ela. A busca é desta máquina; a escolha
//! entre as achadas é de um modelo de decisão na OpenRouter, e por isso só roda com a opção ligada.
mod decision;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_core::secrets::scrub;
use hangar_memory::recall::message::{self, Candidate};
use hangar_memory::{Error, privacy, settings};
use hangar_transcript::{Provider, history::tail_events};
use serde_json::{Value, json};

use super::embedding::{self, Failure, Version};
use super::{MemoryState, Scope, habits, recall, usage};

/// Abaixo disto a nota costuma ser só parecida com o assunto (medido em 612 mensagens reais).
const THRESHOLD: f64 = 0.75;
const MAX_NOTES: usize = 2;
const MAX_CONVERSATIONS: usize = 256;
/// Quanto do fim da conversa se lê atrás da última fala do agente.
const TAIL_BYTES: u64 = 512 * 1024;
const BEFORE_CHARS: usize = 350;
/// Os agentes cujo hook entrega o texto junto com a mensagem.
const PROVIDERS: &[&str] = &["claude", "codex", "antigravity"];

#[derive(Default)]
pub(super) struct Service {
    /// As notas que cada conversa já recebeu por aqui: a mesma não volta.
    told: Mutex<HashMap<String, Vec<String>>>,
    /// Descanso depois de uma falha: fora do ar ou sem saldo, cada mensagem pagaria o prazo inteiro.
    paused: Mutex<Option<(Instant, Version)>>,
    #[cfg(test)]
    transport: Option<fn(&Value) -> Result<Value, Failure>>,
}

impl Service {
    /// A conversa reabriu ou foi compactada: o que ela recebeu antes saiu do contexto.
    pub(super) fn reopened(&self, conversation: &str) {
        self.told.lock().unwrap_or_else(PoisonError::into_inner).remove(conversation);
    }

    fn told(&self, conversation: &str) -> Vec<String> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner).get(conversation).cloned().unwrap_or_default()
    }

    fn tell(&self, conversation: String, ids: &[String]) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.len() >= MAX_CONVERSATIONS
            && !told.contains_key(&conversation)
            && let Some(other) = told.keys().next().cloned()
        {
            told.remove(&other);
        }
        told.entry(conversation).or_default().extend_from_slice(ids);
    }

    #[cfg(not(test))]
    async fn ask(&self, key: &str, request: &Value) -> Result<Value, Failure> {
        decision::send(key, request).await
    }

    #[cfg(test)]
    async fn ask(&self, _: &str, request: &Value) -> Result<Value, Failure> {
        self.transport.expect("envio externo inesperado")(request)
    }

    fn resting(&self, key: &Version) -> bool {
        self.paused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(until, version)| version == key && *until > Instant::now())
    }

    fn rest(&self, failure: Failure, key: Version) {
        let seconds = match failure {
            Failure::InvalidKey | Failure::Quota => 600,
            Failure::Unavailable | Failure::Unconfirmed | Failure::Rejected(_) => 60,
        };
        *self.paused.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now() + Duration::from_secs(seconds), key));
    }
}

/// `active: false` diz ao hook que esta busca não vale aqui, e ele segue com a do primeiro pedido.
pub(super) async fn recall(st: &Arc<MemoryState>, headers: &HeaderMap, query: &str) -> Result<Value, Error> {
    let config = settings::read(&st.hangar_dir)?;
    if !config.enabled {
        return Err(Error::Disabled);
    }
    if !config.each_message {
        return Ok(reply(false, ""));
    }
    let Some(text) = message::useful(query).filter(|_| !automatic(st, query.trim())) else { return Ok(reply(true, "")) };
    let Some(credential) = embedding::key(st).await else { return Ok(reply(false, "")) };
    let version = embedding::version(&credential);
    // Só a chave segue: a entrada do cofre fica livre durante a espera da rede.
    let secret = { credential }.secret;
    if st.recall.message.resting(&version) {
        return Ok(reply(false, ""));
    }
    let current = recall::authorize(st, headers, PROVIDERS).await?;
    let conversation = recall::opening_key(&current);
    let told = st.recall.message.told(&conversation);
    let (found, before, resumed) = {
        let (st, current, text) = (st.clone(), current.clone(), text.clone());
        let search = move || {
            let before = last_reply(&current).unwrap_or_default();
            let (mut found, resumed) = recall::checked(&st, &current, |store, resumed| {
                Ok((message::candidates(store, &st.hangar_dir.join("memory"), &text, &before)?, resumed))
            })?;
            found.retain(|note| !told.contains(&note.id));
            Ok::<_, Error>((found, before, resumed))
        };
        tokio::task::spawn_blocking(search).await.map_err(|_| Error::Unavailable)??
    };
    if found.is_empty() {
        return Ok(reply(true, ""));
    }
    let request = decision::request(&text, &before, found.iter().map(|note| note.excerpt.as_str()));
    // Desligada durante a busca, nada sai daqui.
    if !settings::read(&st.hangar_dir)?.each_message {
        return Ok(reply(false, ""));
    }
    let chances = match st.recall.message.ask(&secret, &request).await.and_then(|answer| decision::chances(&answer, found.len())) {
        Ok(chances) => chances,
        Err(failure) => {
            tracing::warn!(?failure, "a escolha das notas da mensagem falhou");
            st.recall.message.rest(failure, version);
            return Ok(reply(false, ""));
        }
    };
    let chosen = best(found, &chances);
    if chosen.is_empty() {
        usage::spawn(st, usage::recall_empty(&current));
        return Ok(reply(true, ""));
    }
    // Compartilhar, trocar a conversa ou desligar durante a espera invalida a resposta.
    if recall::authorize(st, headers, PROVIDERS).await? != current {
        return Ok(reply(true, ""));
    }
    let (state, scope) = (st.clone(), current.clone());
    let (context, ids) = tokio::task::spawn_blocking(move || {
        recall::checked(&state, &scope, |store, now| {
            if now != resumed || !settings::read(&state.hangar_dir)?.each_message {
                return Ok((String::new(), Vec::new()));
            }
            let rendered = message::render(store, &state.hangar_dir.join("memory"), &chosen, &scope.provider)?;
            if !rendered.1.is_empty() {
                privacy::disclose(&state.hangar_dir, scope.identity())?;
            }
            Ok(rendered)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if !ids.is_empty() {
        st.recall.message.tell(conversation, &ids);
        usage::spawn(st, usage::recall_delivered(&current, &ids, Vec::new()));
    }
    Ok(reply(true, &context))
}

/// Quem escreveu não foi o dono agora: rotina, outra sessão ou o próprio Hangar.
fn automatic(st: &MemoryState, text: &str) -> bool {
    st.host.internal_prefixes().iter().any(|prefix| text.starts_with(prefix.as_str()))
        || habits::not_typed(text, &habits::scheduled_prompts(st))
}

fn reply(active: bool, context: &str) -> Value {
    json!({"active":active,"context":context})
}

/// O fim da última fala do agente: "isso já foi feito?" só tem assunto junto dela.
fn last_reply(scope: &Scope) -> Option<String> {
    // O texto do Antigravity é raciocínio em inglês, que não casa com as notas.
    if scope.provider == "antigravity" {
        return None;
    }
    let events = tail_events(Provider::parse(&scope.provider)?, Path::new(scope.transcript.as_deref()?), TAIL_BYTES).ok()?;
    let said = |event: ChatEvent| event.text.filter(|text| event.kind == ChatKind::AssistantMsg && !text.trim().is_empty());
    let last = scrub(&events.into_iter().rev().find_map(said)?).into_owned();
    let skip = last.chars().count().saturating_sub(BEFORE_CHARS);
    Some(last.chars().skip(skip).collect())
}

fn best(found: Vec<Candidate>, chances: &[f64]) -> Vec<Candidate> {
    let mut ranked: Vec<_> = found.into_iter().zip(chances).filter(|(_, chance)| **chance >= THRESHOLD).collect();
    ranked.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    ranked.into_iter().take(MAX_NOTES).map(|(note, _)| note).collect()
}

#[cfg(test)]
mod tests;
