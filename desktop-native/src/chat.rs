use std::collections::{HashMap, HashSet};
use crate::{api::dto::{ChatEvent, ChatEventExt, Preview, SessionState}, app::page_card::{PageRef, page_from_result}, interaction::Ask};

#[derive(Default)]
pub struct Chat {
    pub events: Vec<ChatEvent>,
    pub preview: Preview,
    pub state: SessionState,
    pub ask: Option<Ask>,
    /// Pergunta nativa vista neste aguardo: depois de respondida o pane ainda mostra o menu dela por um instante.
    ask_seen: bool,
    pub live_thinking: String,
    /// O motor avisou o fim do bloco que a prévia mostra: ela espera a resposta gravada, e um quadro novo é outro bloco.
    preview_ended: bool,
    /// Chegou resposta gravada desde que o bloco da prévia começou: no fim do bloco, ela é o registro dele.
    preview_seen: bool,
    thinking_ended: bool,
    thinking_seen: bool,
    pub command_output: HashMap<String, String>,
    /// Turno visto terminar nesta conversa, já em texto: a linha de trabalhando fica no lugar com ele, como o
    /// "Worked for 16s" do Claude Code, em vez de sair e puxar o chat para baixo.
    pub turn_done: Option<String>,
    /// Quando o rodapé absorveu o indicador no encerramento do turno, omite "Trabalhou por …" por todo o turno
    /// (exceto com `turn_note`), sem reinjetar a linha se a faixa de mod sumir depois.
    pub turn_done_suppressed: bool,
    /// Fim de turno chegou enquanto `conversation`/`act.subs` ainda aguardam `sync_rows`: adia o latch até lá.
    pub turn_done_pending_latch: bool,
    // Último registro durável que consolidou um item em voo; barra o quadro atrasado do mesmo item.
    settled_thinking: String,
    removed: HashSet<String>,
    /// Bolhas `queued-…` cujo `queue_confirmed` já chegou, mantidas brevemente até o `user_msg` real chegar.
    pending_confirmed: HashSet<String>,
    claimed_real: HashSet<String>,
    index: HashMap<String, usize>,
    /// Quantos eventos do começo não mudaram desde o último `take_unsynced`.
    unsynced: usize,
    /// Última lista do evento `queue`; sem ele, o painel nasce das bolhas da fila.
    pub queue_server: Option<crate::queue_panel::QueuePanel>,
    /// Páginas do evento `page` que o transcript carregado ainda não trouxe, na ordem de publicação, com a hora dela.
    pub pending_pages: Vec<(PageRef, f64)>,
    /// Pendentes que saíram sem cartão do transcript: a vista delas fica sem dono e é solta no próximo `sync_rows`.
    pub orphan_pages: Vec<String>,
    /// Muda a cada evento trocado no lugar, inserido ou removido: quem deriva dos eventos sabe que precisa refazer
    /// mesmo quando o número e o último id continuam iguais.
    version: u64,
    /// Maior posição do transcript já admitida (`admit`).
    applied: Option<Applied>,
    /// Começo de conexão: o reenvio de cursor velho vem aqui, antes de a conexão alcançar a posição aplicada.
    catching_up: bool,
}

struct Applied { stem: String, offset: u64, reported: bool }

// Global: uma conversa recriada nunca repete o valor que a anterior tinha.
static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_version() -> u64 { VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }

/// Resultado da mesclagem incremental de uma página de `/history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeResult {
    /// Nem os eventos nem o estado ao vivo mudaram (zero trabalho de UI).
    Unchanged,
    /// Os eventos ficaram intactos, mas a reconciliação limpou prévia ou pensamento encerrado.
    LiveOnly,
    /// `self.events` foi alterado (o chamador deve sincronizar as linhas a partir de `take_unsynced()`).
    Events,
}

impl Chat {
    fn reindex(&mut self) {
        self.index = self.events.iter().enumerate().map(|(i, e)| (e.id.clone(), i)).collect();
    }

    fn changed_at(&mut self, i: usize) {
        self.unsynced = self.unsynced.min(i);
        self.version = next_version();
    }

    /// Diferente depois de qualquer mudança nos eventos.
    pub fn version(&self) -> u64 { self.version }

    fn remove_id(&mut self, id: &str) {
        if let Some(i) = self.events.iter().position(|e| e.id == id) { self.changed_at(i); }
        self.events.retain(|e| e.id != id);
        self.reindex();
    }

    /// Eventos do começo intactos desde o último `take_unsynced`.
    pub fn peek_unsynced(&self) -> usize { self.unsynced }

    /// Eventos do começo intactos desde a chamada anterior; o que vem depois deles pode ter mudado.
    pub fn take_unsynced(&mut self) -> usize { std::mem::replace(&mut self.unsynced, self.events.len()) }

    /// O que é derivado dos eventos mudou por fora deles (idioma): a próxima leitura refaz tudo.
    pub fn invalidate(&mut self) { self.unsynced = 0; }

    pub fn position(&self, id: &str) -> Option<usize> { self.index.get(id).copied() }

    /// Página publicada por um script que ainda roda: a chamada só entra no transcript quando ele termina. A repetida
    /// (reenvio na reconexão) não duplica.
    pub fn add_pending_page(&mut self, page: PageRef, ts: f64) {
        if self.pending_pages.iter().any(|(known, _)| known.id == page.id) { return; }
        self.pending_pages.push((page, ts));
        self.settle_pending_pages();
    }

    /// A sessão está num turno: só aí a página pendente aparece.
    pub fn in_turn(&self) -> bool { matches!(self.state.state.as_str(), "working" | "awaiting_input") }

    /// Sai a pendente que o transcript já mostra e a publicada antes do começo da janela carregada: o resultado dela
    /// existe, só não veio. Com a sessão parada saem todas, e o transcript manda: script interrompido nunca grava o
    /// resultado, e o cartão ficaria para sempre no fim. Estado ainda não lido (vazio) não decide. As que saem sem
    /// cartão do transcript para assumir a vista delas vão para `orphan_pages`.
    pub fn settle_pending_pages(&mut self) {
        if self.pending_pages.is_empty() { return; }
        let calls: HashMap<&str, &str> = self.events.iter()
            .filter(|e| e.kind == "tool_use" && crate::conversation::is_page_call(e.tool_name.as_deref()))
            .filter_map(|e| Some((e.tool_use_id.as_deref()?, e.tool_name.as_deref()?))).collect();
        let shown: HashSet<String> = if calls.is_empty() { HashSet::new() } else {
            self.events.iter().filter(|e| e.kind == "tool_result")
                .filter_map(|e| page_from_result(calls.get(e.tool_use_id.as_deref()?)?, e.result.as_deref()?)).map(|page| page.id).collect()
        };
        // Começo do turno: a última mensagem da pessoa que chegou ao agente (a da fila ainda não chegou). A página de
        // antes dela é de um turno que já acabou, com script interrompido, e voltaria pelo reenvio da reconexão.
        let start = self.events.iter().rev()
            .find(|e| e.reached_agent() && e.ts.is_some() && !e.id.starts_with("pending"))
            .and_then(|e| e.ts).or_else(|| self.events.iter().find_map(|e| e.ts));
        let stopped = !self.state.state.is_empty() && !self.in_turn();
        let orphans = &mut self.orphan_pages;
        self.pending_pages.retain(|(page, ts)| {
            let keep = !stopped && !shown.contains(&page.id) && start.is_none_or(|start| *ts >= start);
            if !keep && !shown.contains(&page.id) { orphans.push(page.id.clone()); }
            keep
        });
    }

    /// Quadro do transcript (`<stem>:<offset>`): o que a tela não tem, de posição anterior à maior já admitida e mais
    /// velho que a folga da mensagem retida, é reenvio de cursor velho e não entra no fim da conversa.
    pub fn admit(&mut self, event: &ChatEvent, wire_id: &str) -> bool {
        // Bolha da fila e nota local não são do transcript: herdam o id do quadro anterior.
        if event.queued() || event.id.starts_with("local-") { return true; }
        let Some((stem, offset)) = crate::api::sse::cursor_position(wire_id) else { return true };
        match &mut self.applied {
            Some(applied) if applied.stem == stem => {
                // Depois que a conexão alcança a posição aplicada, posição menor é a mensagem retida pelo servidor.
                if offset >= applied.offset { self.catching_up = false; }
                else if self.catching_up && !self.index.contains_key(&event.id) { return false; }
                applied.offset = applied.offset.max(offset);
            }
            _ => { self.applied = Some(Applied { stem: stem.to_owned(), offset, reported: false }); self.catching_up = false; }
        }
        true
    }

    /// O primeiro descarte deste transcript: o reenvio traz muitos quadros seguidos, o diário recebe um aviso só.
    pub fn first_drop(&mut self) -> Option<u64> {
        let applied = self.applied.as_mut().filter(|applied| !applied.reported)?;
        applied.reported = true;
        Some(applied.offset)
    }

    /// Conexão nova do SSE: ela recomeça do cursor.
    pub fn new_connection(&mut self) {
        self.catching_up = true;
    }

    /// O retrato (estado, fila, faixa) vem logo depois do reenvio: daí em diante a conexão está em dia.
    pub fn caught_up(&mut self) {
        self.catching_up = false;
    }

    pub fn forget_wire(&mut self) {
        self.applied = None;
    }

    pub fn apply(&mut self, event: ChatEvent) {
        self.apply_inner(event, false);
    }

    /// Ao receber `queue_confirmed` enquanto a bolha `queued-…` ainda está na tela sem o `user_msg` real,
    /// mantém a bolha no lugar (já marcada como confirmada, sem selo de fila) até o `user_msg` tomá-la em
    /// `claim` ou o prazo de segurança chamar `finish_confirmed`. Devolve `true` apenas na primeira retenção.
    pub fn defer_confirmed(&mut self, event: ChatEvent) -> bool {
        if event.queued_confirmed != Some(true) {
            self.apply(event);
            return false;
        }
        if self.removed.contains(&event.id) {
            return false;
        }
        if let Some(&i) = self.index.get(&event.id) {
            self.events[i].queued_confirmed = Some(true);
            self.events[i].queued_delivered = Some(true);
            self.changed_at(i);
            return self.pending_confirmed.insert(event.id);
        }
        self.removed.insert(event.id);
        false
    }

    /// Encerra a espera de uma bolha `queued-…` retida por `defer_confirmed` quando o transcript não ecoou.
    /// Devolve `true` se a bolha ainda estava na tela e foi removida agora.
    pub fn finish_confirmed(&mut self, id: &str) -> bool {
        if !self.pending_confirmed.remove(id) {
            return false;
        }
        self.removed.insert(id.to_owned());
        let had = self.index.contains_key(id);
        self.remove_id(id);
        had
    }

    fn apply_inner(&mut self, event: ChatEvent, keep_pending_confirmed: bool) {
        if event.queued_confirmed == Some(true)
            && !(keep_pending_confirmed && self.pending_confirmed.contains(&event.id))
        {
            self.pending_confirmed.remove(&event.id);
            self.removed.insert(event.id.clone());
            self.remove_id(&event.id);
            return;
        }
        if self.removed.contains(&event.id) { return; }
        if let Some(&i) = self.index.get(&event.id) {
            if self.pending_confirmed.contains(&event.id) && event.queued_confirmed != Some(true) {
                return;
            }
            if self.events[i] == event { return; }
            if event.is_agent_speech() && self.events[i].text != event.text
                && event.text.as_deref().is_some_and(|text| preview_matches(&self.preview.text, text)) {
                self.clear_preview();
            }
            self.changed_at(i);
            self.events[i] = event;
            return;
        }
        if event.kind == "assistant_msg" {
            if event.text.as_deref().is_some_and(|text| self.takes_preview(text)) { self.clear_preview(); }
            else if !self.preview.text.is_empty() { self.preview_seen = true; }
        } else if event.is_progress_update() && event.text.as_deref().is_some_and(|text| preview_matches(&self.preview.text, text)) {
            // Só a prévia dela mesma: o andamento não encerra a de outra resposta ainda em voo.
            self.clear_preview();
        }
        if event.kind == "user_msg" && event.queued() {
            let candidates: Vec<_> = self.events.iter().filter(|e| e.kind == "user_msg" && e.queued()).collect();
            let covered = self.events.iter().filter(|real| real.kind == "user_msg" && !real.queued()
                && !self.claimed_real.contains(&real.id)).find(|real| {
                let Some(candidate) = claim(real, &event) else { return false; };
                !candidates.iter().any(|other| claim(real, other).is_some_and(|score| score >= candidate))
            });
            if let Some(real) = covered {
                self.claimed_real.insert(real.id.clone());
                self.pending_confirmed.remove(&event.id);
                self.removed.insert(event.id);
                return;
            }
        }
        if event.kind == "user_msg" && !event.queued() && !self.claimed_real.contains(&event.id) {
            let owner = self.events.iter().enumerate().filter(|(_, e)| e.queued())
                .filter_map(|(i, e)| {
                    claim(&event, e).map(|score| (i, e.queued_confirmed == Some(true), e.queued_delivered == Some(true), score))
                })
                .max_by(|(ai, ac, ad, a), (bi, bc, bd, b)| {
                    a.cmp(b).then_with(|| ac.cmp(bc)).then_with(|| ad.cmp(bd)).then_with(|| bi.cmp(ai))
                })
                .map(|(i, ..)| i);
            if let Some(i) = owner {
                let id = self.events[i].id.clone();
                self.pending_confirmed.remove(&id);
                self.removed.insert(id);
                self.changed_at(i);
                self.events.remove(i);
                self.reindex();
                self.claimed_real.insert(event.id.clone());
            }
        }
        let at = given_up_slot(&self.events, &event);
        if at < self.events.len() {
            self.changed_at(at);
            self.events.insert(at, event);
            self.reindex();
            return;
        }
        self.settle_live(&event);
        self.changed_at(self.events.len());
        self.index.insert(event.id.clone(), self.events.len());
        self.events.push(event);
    }

    // Só o registro que corresponde ao item em voo o substitui; outro pensamento ou chamada não apaga.
    fn settle_live(&mut self, event: &ChatEvent) {
        match event.kind.as_str() {
            "thinking" => {
                let text = event.text.clone().unwrap_or_default();
                // Depois do fim do bloco, o próximo pensamento gravado é o dele, mesmo resumido de outro jeito.
                if self.thinking_ended || thought_covers(&text, &self.live_thinking) {
                    self.live_thinking.clear();
                    self.thinking_ended = false;
                } else if !self.live_thinking.is_empty() { self.thinking_seen = true; }
                self.settled_thinking = text;
            }
            _ => {}
        }
    }

    /// Returns false for a late frame of a thought that is already recorded.
    pub fn update_live_thinking(&mut self, text: String) -> bool {
        // Vazio é o bloco fechado: o ao vivo fica até o registro tomar o lugar dele, outro pensamento ou o fim do turno.
        if text.is_empty() {
            if self.live_thinking.is_empty() { return false; }
            // O registro chegou antes do fim do bloco: toma o lugar agora.
            if self.thinking_seen {
                self.live_thinking.clear();
                self.thinking_ended = false;
                return true;
            }
            self.thinking_ended = true;
            return false;
        }
        if thought_covers(&self.settled_thinking, &text) { return false; }
        if self.live_thinking.is_empty() || self.thinking_ended && text != self.live_thinking { self.thinking_seen = false; }
        if text != self.live_thinking { self.thinking_ended = false; }
        self.live_thinking = text;
        true
    }

    /// Mescla uma página de `/history` preservando o prefixo já sincronizado e eventos ao vivo.
    /// Distingue alteração em `self.events` de mudança só no estado ao vivo para evitar `sync_rows` à toa.
    pub fn merge_history(&mut self, history: Vec<ChatEvent>) -> MergeResult {
        // Mantém os eventos ao vivo e as baixas que chegaram enquanto o HTTP estava em voo.
        // Reaplicar o histórico não é evento novo: o que está em voo continua como estava.
        let live = (self.preview.clone(), self.live_thinking.clone(), self.settled_thinking.clone(),
            (self.preview_ended, self.preview_seen, self.thinking_ended, self.thinking_seen));
        let history: Vec<_> = history.into_iter().filter(|e| !self.removed.contains(&e.id)).collect();
        let ids: HashSet<String> = history.iter().map(|e| e.id.clone()).collect();
        // O(history.len()) pelo índice já mantido, sem clonar nem varrer os eventos antigos.
        let first = history.iter().filter_map(|e| self.index.get(&e.id).copied()).min();
        let Some(first) = first else {
            if history.is_empty() {
                return if self.reconcile_live() { MergeResult::LiveOnly } else { MergeResult::Unchanged };
            }
            self.unsynced = 0;
            let current = std::mem::take(&mut self.events);
            self.events = Vec::new();
            self.index.clear();
            for event in history { self.apply_inner(event, true); }
            // Antes de reaplicar a fila em ordem, cada eco real do histórico escolhe a melhor bolha
            // da fila pelo mesmo critério do SSE ao vivo: maior pontuação (`claim`), depois confirmada,
            // depois entregue e por fim mais antiga.
            let real_indices: Vec<usize> = self.events.iter().enumerate()
                .filter(|(_, real)| real.kind == "user_msg" && !real.queued() && !self.claimed_real.contains(&real.id))
                .map(|(idx, _)| idx)
                .collect();
            for real_idx in real_indices {
                let real = &self.events[real_idx];
                let owner = current.iter().enumerate()
                    .filter(|(_, e)| e.kind == "user_msg" && e.queued() && !self.removed.contains(&e.id))
                    .filter_map(|(i, e)| {
                        claim(real, e).map(|score| (i, e.queued_confirmed == Some(true), e.queued_delivered == Some(true), score))
                    })
                    .max_by(|(ai, ac, ad, a), (bi, bc, bd, b)| {
                        a.cmp(b).then_with(|| ac.cmp(bc)).then_with(|| ad.cmp(bd)).then_with(|| bi.cmp(ai))
                    })
                    .map(|(i, ..)| i);
                if let Some(i) = owner {
                    let queued_id = current[i].id.clone();
                    self.claimed_real.insert(real.id.clone());
                    self.pending_confirmed.remove(&queued_id);
                    self.removed.insert(queued_id);
                }
            }
            for event in current { self.apply_inner(event, true); }
            self.restore_live(live);
            return MergeResult::Events;
        };
        // Caminho incremental: preserva `self.events[..first + same]` no lugar sem clonar nem zerar `self.unsynced`.
        let mut cursor = first;
        let mut same = 0usize;
        let mut diverged: Option<Vec<ChatEvent>> = None;
        for event in history {
            if let Some(&position) = self.index.get(&event.id) {
                while cursor < position {
                    if !ids.contains(&self.events[cursor].id) {
                        if diverged.is_none() && cursor == first + same {
                            same += 1;
                        } else {
                            diverged.get_or_insert_with(Vec::new).push(self.events[cursor].clone());
                        }
                    }
                    cursor += 1;
                }
                if diverged.is_none() && position == first + same {
                    same += 1;
                } else {
                    diverged.get_or_insert_with(Vec::new).push(self.events[position].clone());
                }
                cursor = cursor.max(position + 1);
            } else {
                diverged.get_or_insert_with(Vec::new).push(event);
            }
        }
        for idx in cursor..self.events.len() {
            if !ids.contains(&self.events[idx].id) {
                if diverged.is_none() && idx == first + same {
                    same += 1;
                } else {
                    diverged.get_or_insert_with(Vec::new).push(self.events[idx].clone());
                }
            }
        }
        let diff_at = first + same;
        let Some(tail) = diverged else {
            if diff_at == self.events.len() {
                return if self.reconcile_live() { MergeResult::LiveOnly } else { MergeResult::Unchanged };
            }
            // Apenas reduziu a cauda (caso raro de dedup): trunca só a partir de `diff_at`.
            for removed in self.events.drain(diff_at..) {
                self.index.remove(&removed.id);
            }
            self.changed_at(diff_at);
            self.restore_live(live);
            return MergeResult::Events;
        };
        if diff_at < self.events.len() {
            for removed in self.events.drain(diff_at..) {
                self.index.remove(&removed.id);
            }
            self.changed_at(diff_at);
        }
        for event in tail {
            self.apply_inner(event, true);
        }
        self.restore_live(live);
        MergeResult::Events
    }

    /// Retém apenas os últimos `keep` eventos (mais bolhas locais/da fila) para conversas gigantes caberem no cache.
    pub fn trim_to_tail(&mut self, keep: usize) {
        if self.events.len() <= keep {
            return;
        }
        let drop_n = self.events.len() - keep;
        let mut kept = Vec::with_capacity(keep);
        for ev in self.events.drain(..drop_n) {
            if ev.kind == "user_msg" && (ev.queued() || ev.id.starts_with("local-")) {
                kept.push(ev);
            }
        }
        kept.append(&mut self.events);
        self.events = kept;
        self.reindex();
        self.unsynced = 0;
        self.version = next_version();
    }

    /// Limpa só o estado em voo (prévia, pergunta, fila, pensamento) mantendo as mensagens na tela.
    pub fn clear_transient(&mut self) {
        self.clear_preview();
        self.live_thinking.clear();
        self.thinking_ended = false;
        self.thinking_seen = false;
        self.settled_thinking.clear();
        self.ask = None;
        self.ask_seen = false;
        self.state.options = None;
        self.state.interaction_id = None;
        self.state.question = None;
        self.command_output.clear();
        self.turn_done = None;
        self.turn_done_suppressed = false;
        self.turn_done_pending_latch = false;
        self.queue_server = None;
        // Baixas da vida anterior saem agora; qualquer baixa recebida depois (durante o GET novo) sobrevive ao `replace_history`.
        self.removed.clear();
        let pending: Vec<String> = self.pending_confirmed.drain().collect();
        for id in pending {
            self.remove_id(&id);
        }
        self.orphan_pages.extend(self.pending_pages.drain(..).map(|(p, _)| p.id));
    }

    /// Troca os eventos inteiros de uma vez (reset ou troca de harness), sem esvaziar a tela antes da resposta.
    pub fn replace_history(&mut self, history: Vec<ChatEvent>) {
        let live = (self.preview.clone(), self.live_thinking.clone(), self.settled_thinking.clone(),
            (self.preview_ended, self.preview_seen, self.thinking_ended, self.thinking_seen));
        let history: Vec<_> = history.into_iter().filter(|e| !self.removed.contains(&e.id)).collect();
        self.events.clear();
        self.index.clear();
        self.claimed_real.clear();
        self.unsynced = 0;
        self.version = next_version();
        for event in history { self.apply_inner(event, true); }
        self.restore_live(live);
    }

    /// O evento mais antigo da tela que marca posição no transcript: a página anterior é pedida e emendada por ele.
    pub fn page_seam(&self) -> Option<&ChatEvent> { self.events.iter().find(|e| !e.unanchored()) }

    /// A página anterior, que termina na emenda (`page_seam`), entra antes dela e traz algo que a tela não tem. Vazia também
    /// serve: é o começo da conversa.
    pub fn older_page_fits(&self, page: &[ChatEvent]) -> bool {
        let Some((seam, older)) = page.split_last() else { return false };
        self.index.contains_key(&seam.id) && (older.is_empty() || older.iter().any(|e| !self.index.contains_key(&e.id)))
    }

    /// Põe a página anterior antes da emenda, o último evento dela. O que já está na tela fica como está: refazer a conversa
    /// toda a cada página trava a tela numa conversa longa.
    pub fn prepend_page(&mut self, mut page: Vec<ChatEvent>) -> MergeResult {
        let Some(at) = page.pop().and_then(|seam| self.index.get(&seam.id).copied()) else { return MergeResult::Unchanged };
        // Os eventos do transcript logo antes da emenda, sem cursor próprio, também são mais novos que o resto da página.
        let at = self.events[..at].iter().rposition(|e| e.queued() || e.id.starts_with("local-")).map_or(0, |local| local + 1);
        page.retain(|e| !self.removed.contains(&e.id) && !self.index.contains_key(&e.id));
        if page.is_empty() { return MergeResult::Unchanged; }
        self.events.splice(at..at, page);
        self.reindex();
        self.changed_at(at);
        MergeResult::Events
    }

    /// Confere se a página recebida compartilha ao menos um evento com o histórico atual em tela.
    pub fn overlaps_history(&self, history: &[ChatEvent]) -> bool {
        history.iter().any(|e| self.index.contains_key(&e.id))
    }

    /// Substitui um snapshot antigo do cache por uma página mais nova sem sobreposição,
    /// preservando apenas bolhas de fila/locais ainda não ecoadas pelo histórico recebido.
    pub fn replace_stale_history(&mut self, history: Vec<ChatEvent>) {
        let queued: Vec<ChatEvent> = self.events.iter()
            .filter(|e| e.kind == "user_msg" && (e.queued() || e.id.starts_with("local-")) && !self.removed.contains(&e.id))
            .cloned()
            .collect();
        self.replace_history(history);
        if queued.is_empty() { return; }
        let real_indices: Vec<usize> = self.events.iter().enumerate()
            .filter(|(_, real)| real.kind == "user_msg" && !real.queued() && !self.claimed_real.contains(&real.id))
            .map(|(idx, _)| idx)
            .collect();
        for real_idx in real_indices {
            let real = &self.events[real_idx];
            let owner = queued.iter().enumerate()
                .filter(|(_, e)| e.queued() && !self.removed.contains(&e.id))
                .filter_map(|(i, e)| {
                    claim(real, e).map(|score| (i, e.queued_confirmed == Some(true), e.queued_delivered == Some(true), score))
                })
                .max_by(|(ai, ac, ad, a), (bi, bc, bd, b)| {
                    a.cmp(b).then_with(|| ac.cmp(bc)).then_with(|| ad.cmp(bd)).then_with(|| bi.cmp(ai))
                })
                .map(|(i, ..)| i);
            if let Some(i) = owner {
                let queued_id = queued[i].id.clone();
                self.claimed_real.insert(real.id.clone());
                self.pending_confirmed.remove(&queued_id);
                self.removed.insert(queued_id);
            }
        }
        for event in queued { self.apply_inner(event, true); }
    }

    fn reconcile_live(&mut self) -> bool {
        let mut changed = false;
        // Pensamento já fechado quando o histórico chega: o registro dele está no histórico.
        if self.thinking_ended {
            if !self.live_thinking.is_empty() { changed = true; }
            self.live_thinking.clear();
            self.thinking_ended = false;
        }
        let had_preview = !self.preview.text.is_empty() || self.preview.vivo;
        self.drop_recorded_preview();
        if had_preview && self.preview.text.is_empty() && !self.preview.vivo {
            changed = true;
        }
        changed
    }

    fn restore_live(&mut self, live: (Preview, String, String, (bool, bool, bool, bool))) {
        let marks;
        (self.preview, self.live_thinking, self.settled_thinking, marks) = live;
        (self.preview_ended, self.preview_seen, self.thinking_ended, self.thinking_seen) = marks;
        self.reconcile_live();
    }

    // O histórico recarregado pode trazer gravada a resposta que a prévia ainda mostra.
    fn drop_recorded_preview(&mut self) {
        let ended_and_recorded = self.preview.vivo && self.preview_ended && self.events.iter().rev().find(|e| e.kind == "assistant_msg")
            .and_then(|e| e.text.as_deref()).is_some_and(|text| starts_with_preview(text, &self.preview.text));
        if ended_and_recorded || self.recently_committed(&self.preview.text) { self.clear_preview(); }
    }

    pub fn update_preview(&mut self, next: Preview) -> bool {
        // Vazio é o fim do bloco (motor) ou a tela piscando (pane): a prévia fica até a resposta gravada tomar o lugar
        // dela, outra prévia ou o fim do turno. Apagar aqui deixava a linha vazia até o transcript chegar.
        if next.text.is_empty() {
            if !next.vivo || self.preview.text.is_empty() { return false; }
            // A resposta gravada chegou antes do fim do bloco: toma o lugar agora.
            if self.preview_seen {
                self.clear_preview();
                return true;
            }
            self.preview_ended = true;
            return false;
        }
        if !self.preview_ended && self.preview.md == next.md && self.preview.full == next.full && self.preview.vivo == next.vivo
            && next.text.len() < self.preview.text.len() && self.preview.text.starts_with(&next.text) {
            return false;
        }
        // O pane reemite o bloco anterior entre turnos e entre ferramentas; já gravado, não volta como prévia.
        if self.recently_committed(&next.text) {
            let visible = !self.preview.text.is_empty();
            self.clear_preview();
            return visible;
        }
        // O mesmo quadro repetido continua o bloco que acabou; texto diferente é o bloco seguinte.
        if self.preview.text.is_empty() || self.preview_ended && next.text != self.preview.text { self.preview_seen = false; }
        if next.text != self.preview.text { self.preview_ended = false; }
        self.preview = next;
        true
    }

    // Depois do fim do bloco, a próxima resposta gravada é a dele, mesmo com o texto refeito. Antes, só a que bate:
    // começo curto de um bloco em voo coincide por acaso com outra resposta.
    fn takes_preview(&self, committed: &str) -> bool {
        preview_matches(&self.preview.text, committed) || self.preview.vivo && self.preview_ended && !self.preview.text.is_empty()
    }

    fn recently_committed(&self, preview: &str) -> bool {
        let preview = flatten(preview);
        preview.chars().count() >= 16 && self.events.iter().rev()
            .filter(|e| e.is_agent_speech())
            .filter_map(|e| e.text.as_deref().filter(|text| !text.is_empty()))
            .take(6).any(|text| flatten(text).contains(&preview))
    }

    pub fn update_state(&mut self, state: SessionState) {
        // Pergunta do Claude sem identidade fecha quando o pane sai do aguardo; com `interaction_id` e a do Codex,
        // só pelo `null` do servidor (outra aprovação respondida não fecha esta); a do transcript, pelo `tool_result`.
        if state.state != "awaiting_input" && self.ask.as_ref().is_some_and(|ask| !ask.codex() && ask.tool_use_id.is_none()
            && ask.payload.interaction_id.is_none()) { self.ask = None; }
        if state.state != "awaiting_input" { self.ask_seen = false; }
        self.state = state;
    }

    /// O menu do pane é o de uma pergunta nativa, que o card responde. O formato sozinho não basta: o Claude Code usa o
    /// mesmo seletor (com "Type something.") em menus próprios, como o de mods, que não têm `ask_question`.
    pub fn ask_pane(&self) -> bool {
        (self.ask.is_some() || self.ask_seen) && self.state.options.as_deref().is_some_and(crate::interaction::ask_picker)
    }

    /// Nova pergunta só troca a atual quando o conteúdo muda: o retrato de reconexão não apaga escolhas.
    pub fn update_ask(&mut self, ask: Option<Ask>) -> bool {
        if self.ask == ask { return false; }
        self.ask_seen |= ask.is_some();
        self.ask = ask;
        true
    }

    /// Porta de `queuedMessages` (core): no Codex e sem terminal a fila é do processo, entregue não espera mais.
    pub fn waiting(&self, provider: &str, headless: bool) -> usize {
        let process = provider == "codex" || headless;
        self.events.iter().filter(|e| crate::queue_panel::waits_in_queue(e, process)).count()
    }

    /// O evento `queue` do servidor. Quem entrou ou saiu do painel muda de altura na conversa: remede a partir dela.
    pub fn set_queue_panel(&mut self, panel: Option<crate::queue_panel::QueuePanel>) {
        let ids = |chat: &Self| chat.queue_panel().entries.iter().map(|e| e.id.clone()).collect::<HashSet<String>>();
        let before = ids(self);
        self.queue_server = panel;
        let after = ids(self);
        if let Some(i) = before.symmetric_difference(&after).filter_map(|id| self.position(&format!("queued-{id}"))).min() {
            self.changed_at(i);
        }
    }

    pub fn queue_panel(&self) -> std::borrow::Cow<'_, crate::queue_panel::QueuePanel> {
        crate::queue_panel::current(self.queue_server.as_ref(), &self.events)
    }

    pub fn queue_len(&self) -> usize { crate::queue_panel::len(self.queue_server.as_ref(), &self.events) }

    pub fn retire(&mut self, id: &str) {
        self.pending_confirmed.remove(id);
        self.removed.insert(id.to_owned());
        self.remove_id(id);
    }

    // Resposta de /steer: `queued_ids` já saiu para o turno; `promoted` baixa a fila inteira.
    pub fn steered(&mut self, promoted: bool, ids: &[String]) {
        if promoted {
            let queued: Vec<String> = self.events.iter().filter(|e| e.kind == "user_msg" && e.queued()).map(|e| e.id.clone()).collect();
            for id in queued { self.retire(&id); }
            return;
        }
        for (i, event) in self.events.iter_mut().enumerate().filter(|(_, e)| ids.contains(&e.id)) {
            event.queued_delivered = Some(true);
            self.unsynced = self.unsynced.min(i);
            self.version = next_version();
        }
    }

    /// Fim do turno sem cronômetro (prévia das abas): sai a prévia do motor que não espera resposta gravada.
    pub fn drop_unawaited_preview(&mut self) {
        if self.preview.vivo && !self.preview_ended { self.clear_preview(); }
    }

    pub fn clear_preview(&mut self) {
        (self.preview_ended, self.preview_seen) = (false, false);
        self.preview = Preview::default();
    }
}

// A fila republica ao vivo a entrega que desistiu, mesmo antiga: ela vai para o horário do envio, não para o fim.
// Mais velha que tudo que tem horário fica antes do primeiro, nunca descartada (cópia de `givenUpSlot` do core).
fn given_up_slot(events: &[ChatEvent], event: &ChatEvent) -> usize {
    let Some(sent) = event.queued_ts.filter(|_| event.desistiu == Some(true)) else { return events.len() };
    if let Some(i) = events.iter().rposition(|e| e.ts.is_some_and(|ts| ts <= sent)) { return i + 1; }
    events.iter().position(|e| e.ts.is_some()).unwrap_or(events.len())
}

fn starts_with_preview(committed: &str, preview: &str) -> bool {
    let preview = flatten(preview);
    !preview.is_empty() && flatten(committed).starts_with(&preview)
}

fn preview_matches(preview: &str, committed: &str) -> bool {
    if preview.is_empty() || committed.is_empty() { return false; }
    let preview = flatten(preview);
    let committed = flatten(committed);
    preview == committed || preview.chars().count() >= 16
        && (committed.contains(&preview) || preview.starts_with(&committed))
}

// O pane chega renderizado e o transcript em markdown cru: compara sem marcas nem marcador de lista.
fn flatten(source: &str) -> String {
    source.lines().map(|line| {
        let line = line.trim_start();
        if let Some(marker) = line.chars().next() {
            if matches!(marker, '-' | '•' | '◦' | '▪') {
                let rest = &line[marker.len_utf8()..];
                if rest.starts_with(char::is_whitespace) { return rest.trim_start(); }
            }
        }
        line
    })
        .collect::<Vec<_>>().join(" ").chars().filter(|ch| !matches!(ch, '`' | '*' | '_' | '~' | '#' | '>'))
        .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn thought_covers(durable: &str, live: &str) -> bool {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let live = flat(live);
    !live.is_empty() && flat(durable).contains(&live)
}

fn claim_text(text: &str, needle: &str, size: usize) -> Option<(u8, usize)> {
    if text == needle
        || text.lines().any(|line| line.trim() == needle)
        || (!needle.starts_with('/') && text.split_whitespace().eq(needle.split_whitespace()))
    {
        return Some((3, size));
    }
    // A legenda sem os marcadores de anexo, que só valem depois dos blocos de referência.
    let q = crate::composer::caption(needle);
    if !q.is_empty() && crate::composer::caption(text) == q { return Some((2, size)); }
    if size >= 8 && text.lines().any(|line| line.trim().starts_with(needle)) { return Some((1, size)); }
    None
}

fn claim(real: &ChatEvent, queued: &ChatEvent) -> Option<(u8, usize)> {
    if let (Some(real_ts), Some(queue_ts)) = (real.ts, queued.queued_ts.or(queued.ts)) {
        if real_ts + 2.0 < queue_ts { return None; }
    }
    let text = real.text.as_deref()?.trim();
    let needle = queued.text.as_deref()?.trim();
    if needle.is_empty() { return None; }
    let size = needle.chars().count();
    let base = claim_text(text, needle, size);
    if let Some((3, _)) = base { return base; }
    // O `agy` no modo plano grava a mensagem como `/plan <texto>`.
    let stripped = text
        .strip_prefix("/plan ")
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .and_then(|rest| claim_text(rest, needle, size));
    match (base, stripped) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Âncora do prazo do cache de prompt: hora do turno e janela em segundos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastCache { pub ts: f64, pub ttl: u64 }

/// `lastCache` do Chat.svelte. A âncora é o último turno que tocou a cache (usar renova o prazo); o TTL só vem no turno
/// que grava, então é buscado à parte. Sem um dos dois, nada: o prazo nunca é chutado.
pub fn last_cache(events: &[ChatEvent]) -> Option<LastCache> {
    let (mut ts, mut ttl) = (None, None);
    for e in events.iter().rev().filter(|e| e.kind == "assistant_msg") {
        let written = e.cache_ttl_s.filter(|t| *t > 0);
        if ts.is_none() && (e.cache_read.unwrap_or(0) > 0 || written.is_some()) { ts = e.ts.filter(|t| *t > 0.); }
        if ttl.is_none() { ttl = written; }
        if ts.is_some() && ttl.is_some() { break; }
    }
    Some(LastCache { ts: ts?, ttl: ttl? })
}

/// `cachePrazo` do web: segundos que restam (nunca acima da janela, contra relógio adiantado), se está no último quinto
/// do prazo e o rótulo ("59min", "1h00"); `None` no rótulo é expirado.
pub fn cache_left(cache: LastCache, now_s: f64) -> (i64, bool, Option<String>) {
    let rest = ((cache.ts + cache.ttl as f64 - now_s).round() as i64).min(cache.ttl as i64);
    if rest <= 0 { return (rest, false, None); }
    let ending = rest as f64 <= (cache.ttl as f64 * 0.2).max(60.);
    let min = (rest + 59) / 60;
    let label = if min >= 60 { format!("{}h{:02}", min / 60, min % 60) } else { format!("{min}min") };
    (rest, ending, Some(label))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn turn(id: &str, ts: f64, read: Option<u64>, ttl: Option<u64>) -> ChatEvent {
        ChatEvent { kind: "assistant_msg".into(), id: id.into(), ts: Some(ts), cache_read: read, cache_ttl_s: ttl, ..Default::default() }
    }

    /// O servidor retomou de um cursor velho e reenviou o começo do transcript: nada disso cai no fim.
    #[test]
    fn a_replay_from_an_old_cursor_stays_out_of_the_end_of_the_conversation() {
        let at = |id: &str, ts: Option<f64>| ChatEvent { kind: "assistant_msg".into(), id: id.into(), text: Some(id.into()), ts, ..Default::default() };
        let mut chat = Chat::default();
        for (event, wire) in [(at("a2", Some(2_001.)), "stem:800"), (at("a3", Some(3_000.)), "stem:900")] {
            assert!(chat.admit(&event, wire));
            chat.apply(event);
        }
        // A conexão nova recomeça de um cursor velho e o servidor reenvia o começo do transcript.
        chat.new_connection();
        assert!(!chat.admit(&at("u1", None), "stem:10"), "começo da conversa sem horário");
        assert!(!chat.admit(&at("a1", Some(1_000.)), "stem:20"), "começo da conversa com horário");
        assert_eq!(chat.first_drop(), Some(900), "o primeiro descarte avisa com a maior posição aplicada");
        assert_eq!(chat.first_drop(), None, "um aviso por transcript");
        assert!(chat.admit(&at("a2", Some(2_001.)), "stem:5"), "o que já está na tela segue atualizando no lugar");
        assert!(chat.admit(&at("a3", Some(3_000.)), "stem:900"), "a conexão alcança a posição aplicada");
        assert!(chat.admit(&at("h", Some(1_000.)), "stem:850"), "mensagem retida, mesmo muito mais velha que a última");
        assert!(chat.admit(&at("local-n", None), "stem:10"), "nota local herda o id do quadro anterior");
        // Reconexão sem nada novo depois do cursor: o retrato chega, e a mensagem retida vem depois dele.
        chat.new_connection();
        chat.caught_up();
        assert!(chat.admit(&at("h2", Some(1_000.)), "stem:860"), "mensagem retida depois do retrato");
        assert!(chat.admit(&at("q", None), "outro:1"), "transcript novo começa do zero");
        chat.forget_wire();
        assert!(chat.admit(&at("u0", None), "outro:0"));
    }

    #[test]
    fn claim_matches_antigravity_plan_prefix_and_normalized_whitespace() {
        let real = |text: &str| ChatEvent { kind: "user_msg".into(), id: "real-1".into(), text: Some(text.into()), ts: Some(100.0), ..Default::default() };
        let queued = |text: &str| ChatEvent { kind: "user_msg".into(), id: "queued-1".into(), text: Some(text.into()), queued_ts: Some(100.8), ..Default::default() };
        assert!(claim(&real("/plan revisar a confirmação"), &queued("revisar a confirmação")).is_some());
        assert!(claim(&real("revisar   a\tconfirmação"), &queued("revisar a confirmação")).is_some());
        assert!(claim(&real("/plan revisar\n  a confirmação"), &queued("revisar a confirmação")).is_some());
        assert!(claim(&real("outra mensagem"), &queued("revisar a confirmação")).is_none());
        assert!(claim(&real("/cmd a b"), &queued("/cmd a\nb")).is_none());
    }

    #[test]
    fn cache_anchor_is_last_touch_and_ttl_comes_from_last_write() {
        // O turno que só lê renova o prazo: a âncora é ele, com o TTL do turno que gravou antes.
        let events = [turn("a", 100., None, Some(3600)), turn("b", 200., Some(5_000), None), turn("c", 300., None, None)];
        assert_eq!(last_cache(&events), Some(LastCache { ts: 200., ttl: 3600 }));
        // Sem TTL medido ou sem turno que tocou a cache: nada.
        assert_eq!(last_cache(&[turn("a", 100., Some(5_000), None)]), None);
        assert_eq!(last_cache(&[turn("a", 100., None, None)]), None);
        assert_eq!(last_cache(&[event("user_msg", "u", "oi")]), None);
    }

    #[test]
    fn cache_left_formats_and_flags_like_the_web() {
        let hour = LastCache { ts: 1_000., ttl: 3600 };
        assert_eq!(cache_left(hour, 1_000.), (3600, false, Some("1h00".into())));
        assert_eq!(cache_left(hour, 1_061.), (3539, false, Some("59min".into())));
        // Último quinto da janela de 1 h (12 min) fica em âmbar; a de 5 min só no último minuto.
        assert_eq!(cache_left(hour, 1_000. + 3600. - 720.), (720, true, Some("12min".into())));
        let five = LastCache { ts: 1_000., ttl: 300 };
        assert_eq!(cache_left(five, 1_000.).1, false);
        assert_eq!(cache_left(five, 1_240.), (60, true, Some("1min".into())));
        assert_eq!(cache_left(five, 1_300.), (0, false, None));
        // Relógio local atrasado não passa da janela.
        assert_eq!(cache_left(five, 500.).0, 300);
    }

    fn event(kind: &str, id: &str, text: &str) -> ChatEvent {
        ChatEvent { kind: kind.into(), id: id.into(), text: Some(text.into()), ..Default::default() }
    }

    #[test]
    fn an_older_page_goes_in_before_its_seam_and_keeps_the_rest_of_the_screen() {
        let mut chat = Chat::default();
        for id in ["queued-1", "held:x", "c", "d"] { chat.apply(event("user_msg", id, id)); }
        let seam = chat.page_seam().cloned().unwrap();
        assert_eq!(seam.id, "c", "a bolha da fila não existe no transcript, e a retida se repete nele");
        let page = vec![event("user_msg", "a", "1"), event("assistant_msg", "b", "2"), event("user_msg", "held:x", "held:x"), seam.clone()];
        assert!(chat.older_page_fits(&page));
        chat.take_unsynced();
        assert_eq!(chat.prepend_page(page.clone()), MergeResult::Events);
        let ids: Vec<&str> = chat.events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["queued-1", "a", "b", "held:x", "c", "d"]);
        assert_eq!(chat.peek_unsynced(), 1, "as linhas se refazem a partir da página");
        assert!(!chat.older_page_fits(&page), "só com o que a tela já tem");
        assert!(chat.older_page_fits(std::slice::from_ref(&seam)), "começo da conversa");
        assert!(!chat.older_page_fits(&[event("user_msg", "z", "z"), event("user_msg", "sumiu", "s")]), "sem a emenda");
    }

    #[test]
    fn pending_page_leaves_when_the_transcript_brings_its_result() {
        let page = |id: &str| serde_json::from_value::<PageRef>(serde_json::json!({"id": id, "title": "T"})).unwrap();
        let mut chat = Chat::default();
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        chat.apply(ChatEvent { ts: Some(100.), ..event("user_msg", "u1", "mostra") });
        chat.add_pending_page(page("p1"), 150.);
        chat.add_pending_page(page("p1"), 150.);
        chat.add_pending_page(page("antiga"), 50.);
        let ids = |chat: &Chat| chat.pending_pages.iter().map(|(p, _)| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&chat), ["p1"], "reenvio não duplica; anterior à janela tem o resultado fora dela");
        assert_eq!(std::mem::take(&mut chat.orphan_pages), ["antiga"]);
        chat.apply(ChatEvent { tool_use_id: Some("t1".into()), tool_name: Some("mcp__hangar__html_render".into()), ..event("tool_use", "c1", "") });
        chat.settle_pending_pages();
        assert_eq!(ids(&chat), ["p1"], "chamada sem resultado ainda não mostra a página");
        chat.apply(ChatEvent { tool_use_id: Some("t1".into()), result: Some(r#"{"hangar_page":{"id":"p1","title":"T"}}"#.into()),
            ..event("tool_result", "r1", "") });
        chat.settle_pending_pages();
        assert!(chat.pending_pages.is_empty() && chat.orphan_pages.is_empty(), "o cartão do transcript toma o lugar e a vista");
        // Script interrompido: sem resultado no transcript, a pendente sai quando o turno acaba, e a vista com ela.
        chat.add_pending_page(page("p2"), 160.);
        chat.update_state(SessionState { state: "awaiting_input".into(), ..Default::default() });
        chat.settle_pending_pages();
        assert!(chat.orphan_pages.is_empty() && ids(&chat) == ["p2"], "pergunta aberta é turno");
        chat.update_state(SessionState { state: "idle".into(), ..Default::default() });
        chat.settle_pending_pages();
        assert!(chat.pending_pages.is_empty());
        assert_eq!(std::mem::take(&mut chat.orphan_pages), ["p2"]);
        // Conversa parada aberta depois: a reenviada pelo servidor não volta.
        chat.add_pending_page(page("p3"), 170.);
        assert!(chat.pending_pages.is_empty(), "parada, o transcript manda");
        assert_eq!(chat.orphan_pages, ["p3"], "sem vista, soltar não custa nada");
        // Turno novo: a página de um script interrompido no turno anterior não volta pelo reenvio da reconexão.
        chat.orphan_pages.clear();
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        chat.apply(ChatEvent { ts: Some(200.), ..event("user_msg", "u2", "outra") });
        chat.apply(ChatEvent { ts: Some(300.), ..event("user_msg", "queued-x", "na fila") });
        chat.add_pending_page(page("do-turno-anterior"), 180.);
        chat.add_pending_page(page("deste-turno"), 210.);
        assert_eq!(ids(&chat), ["deste-turno"], "a mensagem na fila não conta como começo do turno");
    }

    #[test]
    fn given_up_bubble_goes_to_its_send_time_not_the_end() {
        let mut chat = Chat::default();
        for (id, ts) in [("a", 100.), ("b", 200.), ("c", 300.)] { chat.apply(turn(id, ts, None, None)); }
        let queued = |id: &str, sent: f64, gave_up: bool| ChatEvent { queued_ts: Some(sent), desistiu: gave_up.then_some(true),
            ..event("user_msg", id, id) };
        chat.apply(queued("queued-gave-up", 150., true));
        chat.apply(queued("queued-before-window", 50., true));
        chat.apply(queued("queued-waiting", 150., false));
        let ids: Vec<_> = chat.events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["queued-before-window", "a", "queued-gave-up", "b", "c", "queued-waiting"]);
        assert_eq!(chat.index.get("b"), Some(&3));
    }

    #[test]
    fn unsynced_marks_the_first_event_that_changed() {
        let mut chat = Chat::default();
        for id in ["a", "b", "c"] { chat.apply(event("assistant_msg", id, id)); }
        assert_eq!(chat.take_unsynced(), 0);
        assert_eq!(chat.take_unsynced(), 3);
        chat.apply(event("assistant_msg", "d", "d"));
        assert_eq!(chat.take_unsynced(), 3);
        chat.apply(event("assistant_msg", "b", "b2"));
        chat.apply(event("assistant_msg", "e", "e"));
        assert_eq!(chat.take_unsynced(), 1);
        chat.retire("a");
        assert_eq!(chat.take_unsynced(), 0);
        // Mesclar evento já presente no prefixo sem mudança preserva `unsynced` no fim (no-op incremental).
        assert_eq!(chat.merge_history(vec![event("assistant_msg", "b", "b2")]), MergeResult::Unchanged);
        assert_eq!(chat.take_unsynced(), 4);
        // Mesclar página sem sobreposição com evento novo remarca a partir de 0.
        assert_eq!(chat.merge_history(vec![event("assistant_msg", "z", "z")]), MergeResult::Events);
        assert_eq!(chat.take_unsynced(), 0);
        chat.invalidate();
        assert_eq!(chat.take_unsynced(), 0);
    }

    #[test]
    fn version_moves_when_an_event_is_replaced_in_place_or_delivered() {
        let mut chat = Chat::default();
        chat.apply(event("assistant_msg", "a", "um"));
        chat.apply(event("user_msg", "queued-b", "dois"));
        let before = chat.version();
        chat.apply(event("assistant_msg", "a", "um"));
        assert_eq!(chat.version(), before, "o mesmo evento de novo não muda nada");
        chat.apply(event("assistant_msg", "a", "um e /tmp/x.png"));
        let replaced = chat.version();
        assert_ne!(replaced, before, "mesmo tamanho e mesmo último id, mas o texto mudou");
        chat.steered(false, &["queued-b".into()]);
        assert_ne!(chat.version(), replaced);
        assert_ne!(Chat::default().version(), chat.version());
    }

    #[test]
    fn identical_replay_preserves_unsynced_prefix_but_metadata_changes_do_not() {
        let mut chat = Chat::default();
        let original = event("assistant_msg", "same", "Texto");
        chat.apply(original.clone());
        chat.take_unsynced();
        chat.apply(original.clone());
        assert_eq!(chat.take_unsynced(), 1);
        let mut changed = original;
        changed.is_error = Some(true);
        chat.apply(changed);
        assert_eq!(chat.take_unsynced(), 0);
        assert_eq!(chat.events[0].is_error, Some(true));
    }

    #[test]
    fn replay_replaces_one_event_by_id() {
        let mut chat = Chat::default();
        chat.apply(event("assistant_msg", "same", "before"));
        chat.apply(event("assistant_msg", "same", "after"));
        assert_eq!(chat.events.len(), 1);
        assert_eq!(chat.events[0].text.as_deref(), Some("after"));
    }

    #[test]
    fn identical_real_messages_keep_distinct_ids() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "first", "same text"));
        chat.apply(event("user_msg", "second", "same text"));
        assert_eq!(chat.events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    }

    #[test]
    fn queue_and_real_match_in_either_arrival_order() {
        for queued_first in [true, false] {
            let mut chat = Chat::default();
            let queued = event("user_msg", "queued-one", "one prompt");
            let real = event("user_msg", "real-one", "one prompt");
            if queued_first { chat.apply(queued); chat.apply(real); }
            else { chat.apply(real); chat.apply(queued); }
            assert_eq!(chat.events.len(), 1);
            assert_eq!(chat.events[0].id, "real-one");
        }
    }

    #[test]
    fn one_real_message_claims_only_one_identical_queue_entry() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-one", "same prompt"));
        chat.apply(event("user_msg", "queued-two", "same prompt"));
        chat.apply(event("user_msg", "real-one", "same prompt"));
        assert_eq!(chat.events.len(), 2);
        assert!(chat.events.iter().any(|event| event.id == "queued-two"));
        assert!(chat.events.iter().any(|event| event.id == "real-one"));
    }

    #[test]
    fn history_merge_does_not_reuse_a_real_message_for_another_queue_entry() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-one", "ok"));
        chat.apply(event("user_msg", "queued-two", "ok"));
        chat.apply(event("user_msg", "real-one", "ok"));
        chat.merge_history(vec![event("user_msg", "real-one", "ok")]);
        assert_eq!(chat.events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), ["queued-two", "real-one"]);
    }

    #[test]
    fn full_window_after_the_first_page_prepends_older_without_duplicates() {
        let mut chat = Chat::default();
        // Primeira página (a cauda) e uma mensagem ao vivo que chegou antes da janela inteira.
        chat.merge_history(vec![event("user_msg", "c", "3"), event("assistant_msg", "d", "4")]);
        chat.apply(event("user_msg", "e", "5"));
        chat.merge_history(["a", "b", "c", "d"].iter().enumerate()
            .map(|(n, id)| event(if n % 2 == 0 { "user_msg" } else { "assistant_msg" }, id, &n.to_string())).collect());
        assert_eq!(chat.events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn confirmed_queue_entry_stays_removed_after_replay() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-one", "one prompt"));
        let mut confirmed = event("user_msg", "queued-one", "one prompt");
        confirmed.queued_confirmed = Some(true);
        chat.apply(confirmed);
        chat.apply(event("user_msg", "queued-one", "one prompt"));
        assert!(chat.events.is_empty());
    }

    #[test]
    fn newer_live_event_survives_history_merge_at_the_end() {
        let mut chat = Chat::default();
        chat.apply(event("assistant_msg", "seam", "newer version"));
        chat.apply(event("assistant_msg", "live", "after snapshot"));
        chat.merge_history(vec![event("user_msg", "older", "before"), event("assistant_msg", "seam", "old version")]);
        assert_eq!(chat.events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), ["older", "seam", "live"]);
        assert_eq!(chat.events[1].text.as_deref(), Some("newer version"));
    }

    #[test]
    fn transient_pane_frames_keep_preview_until_final_message() {
        let mut chat = Chat::default();
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        chat.update_preview(Preview { text: "first line\nsecond line".into(), ..Default::default() });
        chat.update_preview(Preview { text: "first line".into(), ..Default::default() });
        assert_eq!(chat.preview.text, "first line\nsecond line");
        chat.update_preview(Preview::default());
        assert_eq!(chat.preview.text, "first line\nsecond line");
        chat.update_state(SessionState { state: "idle".into(), ..Default::default() });
        assert_eq!(chat.preview.text, "first line\nsecond line");
        chat.apply(event("assistant_msg", "answer", "first line\nsecond line"));
        assert!(chat.preview.text.is_empty());
    }

    #[test]
    fn unrelated_assistant_commit_and_unchanged_replay_keep_preview() {
        let mut chat = Chat::default();
        let mut recent = event("user_msg", "recent", "new request");
        recent.ts = Some(200.0);
        chat.apply(recent);
        chat.update_preview(Preview { text: "new answer".into(), ..Default::default() });
        let mut stale = event("assistant_msg", "stale", "old answer");
        stale.ts = Some(201.0);
        chat.apply(stale);
        assert_eq!(chat.preview.text, "new answer");
        chat.apply(event("assistant_msg", "stale", "new answer"));
        assert!(chat.preview.text.is_empty());

        chat.update_preview(Preview { text: "old answer".into(), ..Default::default() });
        chat.apply(event("assistant_msg", "stale", "new answer"));
        assert_eq!(chat.preview.text, "old answer");
    }

    #[test]
    fn a_recorded_progress_update_takes_only_its_own_preview() {
        let update = |id: &str, text: &str| ChatEvent { kind: "thinking".into(), id: id.into(), text: Some(text.into()),
            progress_update: Some(true), ..Default::default() };
        let mut chat = Chat::default();
        chat.preview.text = "Publicado. Agora vou rodar".into();
        chat.apply(update("u1", "Lendo o arquivo de configuração."));
        assert_eq!(chat.preview.text, "Publicado. Agora vou rodar");
        chat.apply(update("u2", "Publicado. Agora vou rodar os testes."));
        assert_eq!(chat.preview.text, "");
    }

    #[test]
    fn unchanged_replay_does_not_clear_matching_new_preview() {
        let mut chat = Chat::default();
        chat.apply(event("assistant_msg", "old", "same opening"));
        chat.update_preview(Preview { text: "same opening".into(), ..Default::default() });
        chat.apply(event("assistant_msg", "old", "same opening"));
        assert_eq!(chat.preview.text, "same opening");
    }

    #[test]
    fn pane_replay_of_a_recorded_answer_is_not_a_preview() {
        let mut chat = Chat::default();
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        chat.apply(event("assistant_msg", "said", "Uso o **despachante** Lua do Hyprland para aumentar a janela."));
        chat.apply(ChatEvent { kind: "tool_use".into(), id: "u".into(), tool_name: Some("Bash".into()), ..Default::default() });
        assert!(!chat.update_preview(Preview { text: "Uso o despachante Lua do Hyprland para aumentar a janela.".into(), ..Default::default() }));
        assert!(chat.preview.text.is_empty());
        assert!(chat.update_preview(Preview { text: "Próxima resposta, ainda em voo.".into(), ..Default::default() }));
    }

    #[test]
    fn history_that_records_the_preview_drops_it() {
        let mut chat = Chat::default();
        chat.update_preview(Preview { text: "Resposta longa o bastante. É a mesma do histórico.".into(), ..Default::default() });
        chat.merge_history(vec![event("assistant_msg", "said", "Resposta longa o bastante. É a mesma do histórico.")]);
        assert!(chat.preview.text.is_empty());
    }

    #[test]
    fn shorter_preview_from_a_new_source_is_accepted() {
        let mut chat = Chat::default();
        chat.update_preview(Preview { text: "long pane preview".into(), ..Default::default() });
        chat.update_preview(Preview { text: "long".into(), md: true, full: true, vivo: true, ..Default::default() });
        assert_eq!(chat.preview.text, "long");
    }

    #[test]
    fn engine_block_end_keeps_the_preview_until_the_recorded_answer() {
        let mut chat = Chat::default();
        let live = |text: &str| Preview { text: text.into(), md: true, full: true, vivo: true, ..Default::default() };
        assert!(chat.update_preview(live("Comp")));
        assert!(!chat.update_preview(live("")), "o fim do bloco não apaga a prévia");
        assert_eq!(chat.preview.text, "Comp");
        chat.apply(event("assistant_msg", "a", "Compilei o projeto e os testes passaram."));
        assert!(chat.preview.text.is_empty(), "a resposta gravada que começa pela prévia toma o lugar dela");

        chat.update_preview(Preview { text: "Comp".into(), ..Default::default() });
        chat.apply(event("assistant_msg", "b", "Compilei de novo."));
        assert_eq!(chat.preview.text, "Comp", "prévia curta do pane não é a resposta");
    }

    #[test]
    fn a_block_still_streaming_is_not_taken_by_an_older_answer_with_the_same_start() {
        let mut chat = Chat::default();
        let live = |text: &str| Preview { text: text.into(), md: true, full: true, vivo: true, ..Default::default() };
        chat.update_preview(live("O"));
        chat.apply(event("assistant_msg", "a", "O tmux mantém a sessão viva."));
        assert_eq!(chat.preview.text, "O", "o bloco em voo só começa igual à resposta anterior");

        chat.update_preview(live("Vou compilar o projeto."));
        chat.update_preview(live(""));
        assert!(chat.update_preview(live("Vou")), "depois do fim do bloco, o quadro curto é o bloco seguinte");
        assert_eq!(chat.preview.text, "Vou");
        chat.drop_unawaited_preview();
        assert!(chat.preview.text.is_empty(), "bloco sem aviso de fim não espera resposta gravada");

        chat.update_preview(live("Pronto."));
        chat.update_preview(live(""));
        chat.drop_unawaited_preview();
        assert_eq!(chat.preview.text, "Pronto.", "o último bloco espera a resposta gravada");
    }

    #[test]
    fn a_record_that_arrived_before_the_block_end_takes_the_preview_at_the_end() {
        let mut chat = Chat::default();
        let live = |text: &str| Preview { text: text.into(), md: true, full: true, vivo: true, ..Default::default() };
        chat.update_preview(live("Pron"));
        chat.apply(event("assistant_msg", "a", "Pronto."));
        assert_eq!(chat.preview.text, "Pron", "sem o fim do bloco, começo curto não basta");
        assert!(chat.update_preview(live("")));
        assert!(chat.preview.text.is_empty());

        chat.update_live_thinking("Pensando nisso".into());
        chat.apply(event("thinking", "t", "Resumo refeito do pensamento"));
        assert_eq!(chat.live_thinking, "Pensando nisso");
        assert!(chat.update_live_thinking(String::new()), "o registro já chegou: o fim do bloco o põe no lugar");
        assert!(chat.live_thinking.is_empty());
    }

    #[test]
    fn after_the_block_end_the_next_record_takes_the_live_row_even_with_other_text() {
        let mut chat = Chat::default();
        chat.update_live_thinking("Checking the  timing gap".into());
        chat.update_live_thinking(String::new());
        chat.apply(event("thinking", "t", "Summarized differently."));
        assert!(chat.live_thinking.is_empty());

        let live = |text: &str| Preview { text: text.into(), md: true, full: true, vivo: true, ..Default::default() };
        chat.apply(event("assistant_msg", "old", "O tmux mantém a sessão viva."));
        chat.update_preview(live("O"));
        chat.update_preview(live(""));
        chat.apply(event("assistant_msg", "old", "O tmux mantém a sessão viva, revisto."));
        assert_eq!(chat.preview.text, "O", "atualizar uma resposta antiga não é o registro do bloco");
        chat.apply(event("assistant_msg", "new", "Outra redação da resposta."));
        assert!(chat.preview.text.is_empty());
    }

    #[test]
    fn history_reload_keeps_the_block_end_and_drops_a_recorded_short_preview() {
        let mut chat = Chat::default();
        let live = |text: &str| Preview { text: text.into(), md: true, full: true, vivo: true, ..Default::default() };
        chat.update_preview(live("Pronto."));
        chat.update_preview(live(""));
        chat.merge_history(vec![event("assistant_msg", "a", "Pronto.")]);
        assert!(chat.preview.text.is_empty());
    }

    #[test]
    fn block_end_keeps_the_live_thought_until_it_is_recorded() {
        let mut chat = Chat::default();
        assert!(chat.update_live_thinking("Checking the timing gap".into()));
        assert!(!chat.update_live_thinking(String::new()));
        assert_eq!(chat.live_thinking, "Checking the timing gap");
        chat.apply(event("thinking", "t", "Checking the timing gap between the two events."));
        assert!(chat.live_thinking.is_empty());
    }

    #[test]
    fn durable_thinking_replaces_the_live_row() {
        let mut chat = Chat::default();
        chat.live_thinking = "draft".into();
        chat.apply(event("thinking", "t", "draft"));
        assert!(chat.live_thinking.is_empty());
    }

    #[test]
    fn replay_and_history_of_other_items_keep_live_rows() {
        let mut chat = Chat::default();
        let a = event("thinking", "a", "older thought A");
        let call_a = ChatEvent { kind: "tool_use".into(), id: "ua".into(), tool_name: Some("Read".into()), ..Default::default() };
        chat.apply(a.clone());
        chat.apply(call_a.clone());
        assert!(chat.update_live_thinking("thought B".into()));
        chat.apply(a.clone());
        chat.apply(call_a.clone());
        chat.merge_history(vec![event("user_msg", "q", "question"), a, call_a]);
        assert_eq!(chat.live_thinking, "thought B");
        chat.apply(event("thinking", "b", "thought B, finished"));
        assert!(chat.live_thinking.is_empty());
        assert!(!chat.update_live_thinking("thought B".into()));
        assert!(chat.live_thinking.is_empty());
        assert!(chat.update_live_thinking("thought C".into()));
    }

    fn ask(provider: Option<&str>, question: &str) -> Ask {
        let raw = serde_json::json!({"provider": provider, "request_id": 1, "questions": [{"question": question}]});
        Ask::new(serde_json::from_value(raw.clone()).unwrap(), &raw)
    }

    #[test]
    fn identical_ask_snapshot_keeps_form_and_claude_ask_closes_when_pane_leaves_waiting() {
        let mut chat = Chat::default();
        assert!(chat.update_ask(Some(ask(None, "a?"))));
        assert!(!chat.update_ask(Some(ask(None, "a?"))));
        assert!(chat.update_ask(Some(ask(None, "b?"))));
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        assert!(chat.ask.is_none());
        chat.update_ask(Some(ask(Some("codex"), "c?")));
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        assert!(chat.ask.is_some());
        assert!(chat.update_ask(None));
        // Formulário B com identidade: a aprovação A respondida tira o pane do aguardo, B fica até o `null`.
        let raw = serde_json::json!({"provider": "claude", "request_id": 2, "interaction_id": "form-b", "questions": [{"question": "b?"}]});
        chat.update_ask(Some(Ask::new(serde_json::from_value(raw.clone()).unwrap(), &raw)));
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        assert!(chat.ask.is_some(), "só o servidor fecha a pergunta identificada");
        assert!(chat.update_ask(None));
    }

    #[test]
    fn claude_code_own_picker_is_not_the_native_card() {
        let mods = ["How does this work?", "Enable for this session", "Not now", "Type something.", "Chat about this"];
        let waiting = || SessionState { state: "awaiting_input".into(), question: Some("Mods in this session's folder load…".into()),
            options: Some(mods.iter().map(|o| (*o).to_owned()).collect()), ..Default::default() };
        let mut chat = Chat::default();
        chat.update_state(waiting());
        assert!(!chat.ask_pane(), "menu de mods sem ask_question precisa do cartão de opções");
        chat.update_ask(Some(ask(None, "a?")));
        assert!(chat.ask_pane());
        // Respondida: o pane ainda mostra o menu até o Claude seguir, e o cartão não pisca por cima.
        chat.update_ask(None);
        chat.update_state(waiting());
        assert!(chat.ask_pane());
        chat.update_state(SessionState { state: "working".into(), ..Default::default() });
        chat.update_state(waiting());
        assert!(!chat.ask_pane());
    }

    #[test]
    fn steer_marks_only_listed_entries_unless_promoted() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-a", "um"));
        chat.apply(event("user_msg", "queued-b", "dois"));
        chat.steered(false, &["queued-a".into()]);
        assert_eq!(chat.events[0].queued_delivered, Some(true));
        assert_eq!(chat.events[1].queued_delivered, None);
        chat.steered(true, &[]);
        assert!(chat.events.is_empty());
        chat.apply(event("user_msg", "queued-a", "um"));
        assert!(chat.events.is_empty());
    }

    #[test]
    fn delivered_entry_waits_only_in_terminal_queues_and_abandoned_never_counts() {
        let mut chat = Chat::default();
        let mut delivered = event("user_msg", "queued-a", "um");
        delivered.queued_delivered = Some(true);
        chat.apply(delivered);
        chat.apply(event("user_msg", "queued-b", "dois"));
        let mut abandoned = event("user_msg", "queued-c", "três");
        abandoned.desistiu = Some(true);
        chat.apply(abandoned);
        assert_eq!(chat.waiting("codex", false), 1);
        assert_eq!(chat.waiting("claude", true), 1);
        assert_eq!(chat.waiting("kimi", false), 2);
    }

    #[test]
    fn queue_event_replaces_the_derived_panel_and_remeasures_from_the_bubble_it_hides() {
        let mut chat = Chat::default();
        chat.apply(event("assistant_msg", "x", "oi"));
        chat.apply(event("user_msg", "queued-a", "um"));
        assert!(chat.queue_panel().entries.is_empty());
        chat.take_unsynced();
        let entry = crate::queue_panel::QueueEntry { id: "a".into(), text: "um".into(), ts: None, task_request: false };
        chat.set_queue_panel(Some(crate::queue_panel::QueuePanel { entries: vec![entry], actions: true, steer: true }));
        assert_eq!(chat.take_unsynced(), 1);
        assert!(chat.queue_panel().actions);
        chat.set_queue_panel(Some(crate::queue_panel::QueuePanel::default()));
        assert_eq!(chat.take_unsynced(), 1);
        // Lista igual não remede nada.
        chat.set_queue_panel(Some(crate::queue_panel::QueuePanel::default()));
        assert_eq!(chat.take_unsynced(), 2);
    }

    #[test]
    fn clear_transient_and_replace_history_swap_harness_without_emptying_or_duplicating() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "claude-1", "oi"));
        chat.apply(event("assistant_msg", "claude-2", "olá"));
        chat.state.options = Some(vec!["1. Sim".into(), "2. Não".into()]);
        chat.state.interaction_id = Some("int-old".into());
        chat.state.question = Some("Antiga?".into());
        chat.retire("queued-old");
        chat.update_preview(Preview { text: "parcial".into(), ..Default::default() });
        chat.clear_transient();
        assert_eq!(chat.events.len(), 2, "mensagens permanecem visíveis durante a troca");
        assert!(chat.preview.text.is_empty());
        assert!(chat.state.options.is_none());
        assert!(chat.state.interaction_id.is_none());
        assert!(chat.state.question.is_none());

        // Baixa recebida enquanto o novo histórico está em voo filtra a entrada cancelada no replace_history;
        // já a baixa da vida anterior (queued-old) foi descartada no clear_transient.
        chat.retire("queued-cancelled");
        let divider = ChatEvent { kind: "handoff".into(), id: "handoff:t1".into(), ..Default::default() };
        chat.replace_history(vec![
            event("user_msg", "transfer:claude:claude-1", "oi"),
            event("assistant_msg", "transfer:claude:claude-2", "olá"),
            event("user_msg", "queued-cancelled", "cancelada"),
            divider,
        ]);
        let ids: Vec<&str> = chat.events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["transfer:claude:claude-1", "transfer:claude:claude-2", "handoff:t1"]);
    }

    #[test]
    fn defer_confirmed_keeps_queued_bubble_until_real_user_msg_claims_it() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-one", "oi mundo"));
        let mut confirmed = event("user_msg", "queued-one", "oi mundo");
        confirmed.queued_confirmed = Some(true);

        assert!(chat.defer_confirmed(confirmed.clone()), "primeira retenção agenda o prazo");
        assert!(!chat.defer_confirmed(confirmed), "confirmação repetida não agenda segundo prazo");
        assert_eq!(chat.events.len(), 1);
        assert_eq!(chat.events[0].id, "queued-one");
        assert_eq!(chat.events[0].queued_confirmed, Some(true));
        assert_eq!(chat.waiting("claude", false), 0, "bolha já confirmada não conta como pendente na fila");

        // `user_msg` real chega logo depois: toma o lugar sem janela vazia.
        chat.apply(event("user_msg", "real-one", "oi mundo"));
        assert_eq!(chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["real-one"]);
        assert!(!chat.finish_confirmed("queued-one"), "prazo posterior vira no-op após o claim");
    }

    #[test]
    fn defer_confirmed_retires_on_finish_confirmed_when_no_echo_arrives() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "queued-cmd", "/compact"));
        let mut confirmed = event("user_msg", "queued-cmd", "/compact");
        confirmed.queued_confirmed = Some(true);

        assert!(chat.defer_confirmed(confirmed));
        assert_eq!(chat.events.len(), 1);
        assert!(chat.finish_confirmed("queued-cmd"));
        assert!(chat.events.is_empty());
        // Replay antigo depois da baixa não ressuscita a bolha.
        chat.apply(event("user_msg", "queued-cmd", "/compact"));
        assert!(chat.events.is_empty());
    }

    #[test]
    fn defer_confirmed_survives_history_merge_without_real_and_yields_when_real_arrives() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "older", "antes"));
        chat.apply(event("user_msg", "queued-one", "oi"));
        let mut confirmed = event("user_msg", "queued-one", "oi");
        confirmed.queued_confirmed = Some(true);
        assert!(chat.defer_confirmed(confirmed));

        // Merge de histórico que ainda não traz o `user_msg` real preserva a bolha retida.
        chat.merge_history(vec![event("user_msg", "older", "antes")]);
        assert_eq!(chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["older", "queued-one"]);

        // Merge posterior trazendo o `user_msg` real faz a troca limpa.
        chat.merge_history(vec![event("user_msg", "older", "antes"), event("user_msg", "real-one", "oi")]);
        assert_eq!(chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["older", "real-one"]);
        assert!(!chat.finish_confirmed("queued-one"));
    }

    #[test]
    fn defer_confirmed_for_already_claimed_or_missing_entry_returns_false() {
        let mut chat = Chat::default();
        let mut confirmed = event("user_msg", "queued-gone", "oi");
        confirmed.queued_confirmed = Some(true);
        assert!(!chat.defer_confirmed(confirmed));
        // Já aposentado: replay tardio não entra.
        chat.apply(event("user_msg", "queued-gone", "oi"));
        assert!(chat.events.is_empty());
    }

    #[test]
    fn real_user_msg_claims_deferred_confirmed_before_older_waiting_identical_entry() {
        let mut chat = Chat::default();
        let mut waiting = event("user_msg", "queued-1", "mesmo texto");
        waiting.queued_delivered = Some(false);
        let mut second = event("user_msg", "queued-2", "mesmo texto");
        second.queued_delivered = Some(true);
        chat.apply(waiting);
        chat.apply(second);

        // `queued-2` foi promovida e confirmada primeiro (fora de ordem em relação a `queued-1`).
        let mut confirmed = event("user_msg", "queued-2", "mesmo texto");
        confirmed.queued_confirmed = Some(true);
        assert!(chat.defer_confirmed(confirmed));
        // Replay atrasado sem `queued_confirmed` não desmarca a retenção.
        chat.apply(event("user_msg", "queued-2", "mesmo texto"));
        assert_eq!(chat.events[1].queued_confirmed, Some(true));

        // O `user_msg` real assume `queued-2` (já confirmada), deixando `queued-1` ainda esperando na fila.
        chat.apply(event("user_msg", "real-2", "mesmo texto"));
        assert_eq!(chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["queued-1", "real-2"]);
        assert!(!chat.finish_confirmed("queued-2"));
    }

    #[test]
    fn merge_history_without_overlap_preserves_confirmed_priority_and_clear_transient_drops_confirmed() {
        let mut chat = Chat::default();
        let mut waiting = event("user_msg", "queued-1", "mesmo texto");
        waiting.queued_delivered = Some(false);
        let mut second = event("user_msg", "queued-2", "mesmo texto");
        second.queued_delivered = Some(true);
        chat.apply(waiting);
        chat.apply(second);
        let mut confirmed = event("user_msg", "queued-2", "mesmo texto");
        confirmed.queued_confirmed = Some(true);
        assert!(chat.defer_confirmed(confirmed));

        // Página de histórico sem IDs em comum traz o eco real: `queued-2` (confirmada) consome o eco, não `queued-1`.
        chat.merge_history(vec![event("user_msg", "real-2", "mesmo texto")]);
        assert_eq!(chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["real-2", "queued-1"]);

        // Correspondência exata vence prefixo mesmo quando o prefixo está confirmado e a exata só entregue.
        let mut chat2 = Chat::default();
        let mut prefix_conf = event("user_msg", "queued-pref", "build the project");
        prefix_conf.queued_delivered = Some(true);
        let mut exact_deliv = event("user_msg", "queued-exact", "build the project now");
        exact_deliv.queued_delivered = Some(true);
        chat2.apply(prefix_conf);
        chat2.apply(exact_deliv);
        let mut conf = event("user_msg", "queued-pref", "build the project");
        conf.queued_confirmed = Some(true);
        assert!(chat2.defer_confirmed(conf));
        chat2.merge_history(vec![event("user_msg", "real-exact", "build the project now")]);
        assert_eq!(chat2.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["real-exact", "queued-pref"]);

        // `clear_transient` deve remover bolhas com confirmação retida para não sobrar órfã se o histórico atrasar.
        chat.apply(event("user_msg", "queued-3", "outro"));
        let mut conf3 = event("user_msg", "queued-3", "outro");
        conf3.queued_confirmed = Some(true);
        assert!(chat.defer_confirmed(conf3));
        chat.clear_transient();
        assert!(!chat.events.iter().any(|e| e.id == "queued-3"));
    }

    #[test]
    fn replace_stale_history_drops_old_snapshot_and_keeps_unclaimed_queued() {
        let mut chat = Chat::default();
        chat.apply(event("user_msg", "old-0", "antiga"));
        chat.apply(event("user_msg", "queued-live", "pendente"));

        let fresh = vec![event("user_msg", "new-101", "nova 1"), event("assistant_msg", "new-102", "resp 1")];
        assert!(!chat.overlaps_history(&fresh));
        chat.replace_stale_history(fresh);
        assert_eq!(
            chat.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["new-101", "new-102", "queued-live"]
        );
        assert!(chat.overlaps_history(&[event("assistant_msg", "new-102", "resp 1")]));
    }

    #[test]
    fn merge_history_incremental_tail_keeps_prefix_unsynced_and_detects_noop() {
        let mut chat = Chat::default();
        for i in 0..500 {
            chat.apply(event("user_msg", &format!("e-{i}"), &format!("msg {i}")));
        }
        assert_eq!(chat.take_unsynced(), 0);
        assert_eq!(chat.peek_unsynced(), 500);

        // Mesma cauda: no-op sem mexer em `unsynced` nem `version`.
        let ver_before = chat.version();
        let same_tail: Vec<_> = (400..500).map(|i| event("user_msg", &format!("e-{i}"), &format!("msg {i}"))).collect();
        assert_eq!(chat.merge_history(same_tail), MergeResult::Unchanged);
        assert_eq!(chat.version(), ver_before);
        assert_eq!(chat.peek_unsynced(), 500);

        // Página vazia também é no-op sobre os eventos já carregados.
        assert_eq!(chat.merge_history(Vec::new()), MergeResult::Unchanged);
        assert_eq!(chat.version(), ver_before);
        assert_eq!(chat.peek_unsynced(), 500);

        // Cauda com 2 eventos novos no fim: `unsynced` fica em 500 (prefixo 0..500 intacto).
        let mut extended: Vec<_> = (400..500).map(|i| event("user_msg", &format!("e-{i}"), &format!("msg {i}"))).collect();
        extended.push(event("assistant_msg", "e-500", "nova 1"));
        extended.push(event("assistant_msg", "e-501", "nova 2"));
        assert_eq!(chat.merge_history(extended), MergeResult::Events);
        assert_eq!(chat.events.len(), 502);
        assert_eq!(chat.peek_unsynced(), 500);
        assert_eq!(chat.take_unsynced(), 500);
    }
}
