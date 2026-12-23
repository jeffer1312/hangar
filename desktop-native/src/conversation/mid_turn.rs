//! Texto que o agente escreve no meio de um turno aberto por filha, vigia ou plugin: vai para o painel de coordenação, como o
//! `[coord-interno]`. A última fala do turno fica na conversa quando não tem marcador, porque pode ser para o dono.
use std::collections::HashSet;

use super::{ChatEvent, coord_peer, hangar_tool, is_coord_only_reply};
use crate::api::dto::ChatEventExt as _;

/// O turno em curso, evento a evento. O `midTurn` do `packages/core/src/coordination.ts` segue as mesmas regras.
#[derive(Default)]
pub(super) struct MidTurn {
    automatic: bool,
    /// O agente falou e não chamou mais nada: o próximo recado abre outro turno. Sem isso ele entrou no meio do turno do
    /// dono, que continua sendo dele.
    closed: bool,
    /// Falas que ainda podem ser a última do turno, com a primeira que já tem outra chamada depois dela.
    open: Vec<usize>,
    followed: usize,
    inner: HashSet<usize>,
}

impl MidTurn {
    pub(super) fn of(events: &[ChatEvent], known_children: &HashSet<String>) -> Self {
        let mut turn = Self::default();
        for (i, event) in events.iter().enumerate() { turn.push(i, event, known_children); }
        turn
    }

    pub(super) fn push(&mut self, i: usize, event: &ChatEvent, known_children: &HashSet<String>) {
        match event.kind.as_str() {
            "user_msg" if !event.queued() => {
                let peer = crate::cards::peer_message(event.text.as_deref().unwrap_or(""));
                let automatic = peer.is_some_and(|peer| coord_peer(&peer, known_children).is_some());
                // Outro recado no meio do turno automático não o fecha: as falas dele continuam à espera.
                let same_turn = automatic && self.automatic && !self.closed;
                self.automatic = automatic && (self.automatic || self.closed);
                self.closed = false;
                if !same_turn { self.release(); }
            }
            "tool_use" => {
                self.closed = false;
                self.followed = self.open.len();
                let name = event.tool_name.as_deref();
                // A resposta do dono a uma pergunta continua o mesmo turno, que passa a ser dele.
                if asks_owner(name) { self.automatic = false; }
                // O texto antes destas é o contexto que o dono lê.
                if asks_owner(name) || matches!(hangar_tool(name), Some("notify_owner" | "html_render" | "request_secret")) { self.release(); }
            }
            // O aviso da CLI e a saída de um comando local do dono também chegam como fala.
            _ if event.is_agent_speech() && event.notice_meta.is_none() && !event.id.starts_with("local-") && event.text.as_deref().is_some_and(|text| !text.trim().is_empty()) => {
                // Frase de andamento nunca fecha o turno.
                self.closed |= !event.is_progress_update();
                self.inner.extend(self.open.drain(..self.followed));
                self.followed = 0;
                if self.automatic && is_plain(event) { self.open.push(i); }
            }
            _ => {}
        }
    }

    fn release(&mut self) {
        self.open.clear();
        self.followed = 0;
    }

    pub(super) fn automatic(&self) -> bool { self.automatic }

    pub(super) fn open(&self) -> &[usize] { &self.open }

    /// `running`: com o turno em curso, a última fala espera no painel até se saber se é a resposta final.
    pub(super) fn holds(&self, i: usize, running: bool) -> bool { self.inner.contains(&i) || running && self.open.contains(&i) }
}

fn is_plain(event: &ChatEvent) -> bool {
    !is_coord_only_reply(event.text.as_deref().unwrap_or("")) && event.tool_input.is_none() && event.orq.is_none()
        && event.image_count.unwrap_or(0) == 0 && event.is_error != Some(true)
}

/// Pergunta ao dono, pelo nome que cada agente usa.
fn asks_owner(name: Option<&str>) -> bool {
    matches!(name, Some("AskUserQuestion" | "ExitPlanMode" | "request_user_input" | "question" | "ask"))
}
