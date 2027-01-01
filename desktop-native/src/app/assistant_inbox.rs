//! "Esperando você": tudo o que está aberto no Assistente numa lista só, agrupado pelo que o dono precisa fazer. Responder,
//! enviar e tirar esperam `UNDO_FOR` antes de sair, com Desfazer; o merge pede confirmação na linha e não volta.
use super::*;
use super::pending::{card_draft, draft_box, error_line, owed_when, parse_pendings};
use super::suggestion::{UNDO_FOR, session_place, undo_toast};
use super::board::{Decisions, Weight, page_button, page_field, page_off};
use super::super::agent_group::{chevron, fold_turn, folding};
use super::super::links::{change_request, change_request_parts};
use super::super::reviews::{self, MergeState};
use crate::i18n::tr_shared;
use gpui_kit::base::Button as Press;
use hangar_api::assistant::{OpenCardItem, PENDING_ANSWER_MAX, PENDING_INBOX_API, PendingKind, PendingState, source_name};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A resposta passa pela sessão, às vezes noutra máquina.
const SEND_TIMEOUT: u64 = 60;
const REVIEW_TIMEOUT: u64 = 60;
const MERGE_TIMEOUT: u64 = 90;
/// O estado do PR lido vale por este tempo; o que ainda não dá para mesclar é relido neste passo.
const PR_RECHECK: Duration = Duration::from_secs(60);
/// Quanto tempo o "mesclado" fica antes de a linha sair.
const MERGED_STAY: Duration = Duration::from_millis(1200);
/// A resposta mais longa que cabe no botão; a maior aparece inteira na linha, para ninguém mandar sem ler.
const LABEL_MAX: usize = 24;
/// Tetos de altura enquanto o grupo e o detalhe abrem ou fecham.
const ROW_MAX: f32 = 64.;
const DETAIL_MAX_HEIGHT: f32 = 260.;

/// O que o dono precisa fazer com a pendência: cada uma mora num grupo só.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Slot { Asks, Replies, Owed, Prs, Stale, Singles }

/// Os grupos com cartão próprio, na ordem da tela; `Singles` vem solto depois deles.
const GROUPS: [Slot; 5] = [Slot::Asks, Slot::Replies, Slot::Owed, Slot::Prs, Slot::Stale];

/// `reply`/`task`: o cartão ligado ainda está aberto.
pub(super) fn slot(pending: &Pending, reply: bool, task: bool) -> Slot {
    if pending.stale.is_some() { return Slot::Stale; }
    if pending.owed.is_some() { return Slot::Owed; }
    if pending.link.as_deref().is_some_and(change_request) { return Slot::Prs; }
    if let Some(ask) = &pending.ask { return if ask.answers.len() == 1 { Slot::Asks } else { Slot::Singles }; }
    // A promessa com tarefa pronta tem dois caminhos: quem escolhe é o dono.
    if reply && !(task && pending.kind == PendingKind::Promised) { return Slot::Replies; }
    Slot::Singles
}

/// O que a linha de uma pendência mostra: o assunto, o que dizer dele, as respostas prontas e a leitura do PR.
pub(super) struct Words<'a> {
    pub(super) title: String,
    pub(super) line: Option<AnyElement>,
    pub(super) answers: &'a [String],
    pub(super) review: Option<&'a Result<MergeState, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BatchKind { Answers, Messages, Clear }

#[derive(Clone, Debug)]
enum Outgoing {
    /// `reply`: a pergunta que estava na tela no clique; trocada no meio, o servidor recusa.
    Answer { text: String, reply: String },
    /// `text`: a mensagem que o dono leu no campo, mudada ou não: outro aparelho pode ter trocado o cartão no prazo do Desfazer. Vai
    /// no mesmo pedido, porque a saída do app só espera um.
    Approve { card: String, text: Option<String> },
    Resolve,
}

/// O que saiu num clique: espera `UNDO_FOR` e vai uma por uma. `next`: a próxima linha a sair; a saída do app pega as que faltam.
struct Batch { id: u64, kind: BatchKind, rows: Vec<(String, Outgoing)>, owner: String, api: Api, sending: bool, next: Arc<AtomicUsize> }

#[derive(Default)]
pub(in crate::app) struct Inbox {
    /// As pendências abertas, da mais nova para a mais velha.
    pub(super) items: Remote<Vec<Pending>>,
    /// Os grupos que o dono abriu ou fechou; o das sessões paradas nasce aberto.
    toggled: HashSet<Slot>,
    expanded: HashSet<String>,
    batches: Vec<Batch>,
    last_batch: u64,
    /// O estado de cada PR e quando foi lido, pelo link: a pendência que passa a apontar outro PR não herda a leitura.
    prs: HashMap<String, (Instant, Result<MergeState, String>)>,
    checking: HashSet<String>,
    /// O merge à espera do sim: a pendência e o link do PR que a pergunta mostra.
    confirm: Option<(String, String)>,
    merged: HashSet<String>,
    /// "Escrever outra resposta" aberto: a pendência e o campo.
    writing: Option<(String, Entity<TextareaState>)>,
    /// A pergunta (`PendingAsk::reply`) que estava na linha quando o campo de cada pendência abriu.
    written_for: HashMap<String, String>,
    /// Os campos de resposta fora da tela: o que saiu e o Desfazer ou a falha devolve, e o que ficou para trás quando outro abriu.
    drafts: HashMap<String, Entity<TextareaState>>,
    /// O campo de cada cobrança aberta nesta tela.
    charges: HashMap<String, Charge>,
    /// Cartões abertos de pendência adiada ou fechada: não contam como soltos.
    held_cards: HashSet<String>,
    /// As perguntas de sessão já decididas neste aparelho, na lista, na gaveta ou na conversa.
    pub(super) decisions: Decisions,
    /// Sair do app no meio do prazo envia o que esperava.
    quit: Option<Subscription>,
}

impl Inbox {
    /// Outra dona: some o que era da anterior. Os envios já pedidos ficam, porque levam a conexão de quem os recebeu.
    pub(super) fn reset(&mut self) {
        self.items.reset();
        *self = Self { items: std::mem::take(&mut self.items), batches: std::mem::take(&mut self.batches), last_batch: self.last_batch, quit: self.quit.take(), ..Self::default() };
    }

    /// A lista de agora ainda não chegou; a primeira leitura que falhou não conta.
    pub(super) fn reading(&self) -> bool { self.items.loading || self.items.value.is_none() }

    /// A pendência que mudou por fora da lista (mensagem, detalhe): atualiza ou sai.
    pub(super) fn absorb(&mut self, changed: &[Pending]) {
        let Some(Ok(list)) = self.items.value.as_mut() else { return };
        for pending in changed {
            if pending.state != PendingState::Open { list.retain(|p| p.id != pending.id); }
            else if let Some(known) = list.iter_mut().find(|p| p.id == pending.id) { *known = pending.clone(); }
        }
    }

    fn held(&self, pending: &str) -> Option<BatchKind> {
        self.batches.iter().find(|b| b.rows.iter().any(|(id, _)| id == pending)).map(|b| b.kind)
    }

    /// A resposta escrita que não saiu volta ao campo.
    fn restore_draft(&mut self, pending: &str) {
        if !self.drafts.contains_key(pending) && !self.charges.contains_key(pending) { return; }
        self.expanded.insert(pending.to_owned());
        if self.writing.is_none() && let Some(draft) = self.drafts.remove(pending) { self.writing = Some((pending.to_owned(), draft)); }
    }

    fn pr(&self, pending: &Pending) -> Option<&(Instant, Result<MergeState, String>)> { self.prs.get(pending.link.as_deref()?) }

    fn confirming(&self, pending: &Pending) -> bool {
        self.confirm.as_ref().is_some_and(|(id, link)| *id == pending.id && Some(link) == pending.link.as_ref())
    }

    fn open(&self, slot: Slot) -> bool { (slot == Slot::Asks) != self.toggled.contains(&slot) }

    fn drop_row(&mut self, pending: &str) {
        self.drafts.remove(pending);
        self.charges.remove(pending);
        self.written_for.remove(pending);
        if let Some(Ok(list)) = self.items.value.as_mut() { list.retain(|p| p.id != pending); }
    }
}

/// "1 …" ou "{count} …", do par `<key>_one|many`.
pub(super) fn counted(key: &str, n: usize) -> String {
    if n == 1 { tr_shared(&format!("{key}_one"), &[]) } else { tr_shared(&format!("{key}_many"), &[("count", &n.to_string())]) }
}

fn error_key(pending: &str) -> String { format!("pending:{pending}") }

pub(super) fn answer_label(answer: &str) -> String { crate::conversation::one_line(answer, LABEL_MAX) }

/// Alguma resposta não cabe no botão: a linha mostra o texto inteiro.
fn answer_cut(answer: &str) -> bool { answer_label(answer) != answer.trim() }

fn waiting(id: String, text: String) -> Div {
    div().flex_shrink_0().flex().items_center().gap(px(7.)).text_size(px(12.5)).text_color(theme::accent_text())
        .child(chrome::Spinner::new(SharedString::from(id), IconName::LoaderCircle, px(13.), theme::accent())).child(text)
}

/// Quantas pessoas diferentes ficaram de entregar: a mesma com duas entregas conta uma vez.
fn owed_people(group: &[&Pending]) -> usize {
    group.iter().map(|p| p.who.as_deref().unwrap_or(&p.id).trim().to_lowercase()).collect::<HashSet<_>>().len()
}

/// O campo da cobrança e o cartão de onde o texto dele veio.
struct Charge {
    input: Entity<TextareaState>,
    card: String,
    text: String,
}

/// O cartão ainda é o que o dono leu no campo? Texto que ele mudou vale enquanto o cartão for o mesmo; cartão novo, ou o
/// mesmo mudado em outro aparelho sem ele ter mexido aqui, se lê de novo.
fn charge_fresh((card, text): (&str, &str), written: &str, (now_card, now_text): (&str, &str)) -> bool {
    card == now_card && (text == now_text || written.trim() != text.trim())
}

async fn deliver(api: &Api, pending: &str, what: &Outgoing) -> Result<Value, Failure> {
    let (path, body) = match what {
        Outgoing::Answer { text, reply } => (["assistant", "pendings", pending, "answer"], Some(json!({ "text": text, "reply": reply }))),
        Outgoing::Approve { card, text } => (["assistant", "cards", card.as_str(), "approve"], text.as_ref().map(|text| json!({ "text": text }))),
        Outgoing::Resolve => (["assistant", "pendings", pending, "resolve"], None),
    };
    let timeout = if matches!(what, Outgoing::Approve { .. }) { super::APPROVE_TIMEOUT } else { SEND_TIMEOUT };
    api.server_send(reqwest::Method::POST, &path, body, timeout).await
}

impl Hangar {
    pub(super) fn assistant_supports_inbox(&self) -> bool {
        std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some()
            || self.assistant_owner().and_then(|m| m.api_level).is_some_and(|level| level >= PENDING_INBOX_API)
    }

    /// O que espera o dono: a lista à vista, quando aberta e lida; senão, a contagem do evento.
    fn assistant_waiting(&self) -> Option<usize> {
        let a = &self.assistant;
        if self.inbox_in_sight() && a.cards_inbox.items.ok().is_some() && (a.inbox.items.ok().is_some() || !self.assistant_supports_inbox()) {
            return Some(self.inbox_rows().len() + self.loose_cards().len());
        }
        a.inbox_counts.get(a.owner.as_ref()?).copied().flatten()
    }

    /// A lista está na tela: na gaveta ou nas peças do quadro.
    pub(super) fn inbox_in_sight(&self) -> bool { self.assistant.open && (self.assistant.cards_inbox.open || self.assistant_board_shown()) }

    /// Lotes saindo mudam a lista a cada item: a releitura do fim basta.
    pub(super) fn inbox_sending(&self) -> bool { self.assistant.inbox.batches.iter().any(|b| b.sending) }

    /// "3 esperando você"; em servidor sem a contagem, os cartões abertos. `None` quando não há nada.
    pub(super) fn assistant_waiting_text(&self) -> Option<String> {
        match self.assistant_waiting().unwrap_or_else(|| self.assistant_open_cards()) {
            0 => None,
            n if self.assistant_supports_inbox() => Some(counted("assistant_inbox_chip", n)),
            1 => Some(tr("assistant_open_cards_1")),
            n => Some(tr("assistant_open_cards").replace("{n}", &n.to_string())),
        }
    }

    /// Relê as pendências abertas e os cartões, que dizem quais rascunhos e tarefas ainda valem.
    pub(super) fn reload_inbox(&mut self, auto_refresh: bool, cx: &mut Context<Self>) {
        self.load_assistant_open_cards(auto_refresh, cx);
        if std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some() || !self.assistant_supports_inbox() { return; }
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let seq = self.assistant.inbox.items.start();
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "pendings"], &[("state", "open")], TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
                let held: Option<HashSet<String>> = result.as_ref().ok().and_then(|value| serde_json::from_value(value["held_cards"].clone()).ok());
                let list = result.map_err(|error| Self::assistant_failure(&error)).and_then(|value| parse_pendings(&value));
                // O erro é da pendência como ela estava: a que mudou volta limpa.
                if let Ok(list) = &list {
                    let before: HashMap<String, String> = this.assistant.inbox.items.ok().into_iter().flatten().map(|p| (p.id.clone(), p.updated_at.clone())).collect();
                    for p in list.iter().filter(|p| before.get(&p.id).is_some_and(|at| *at != p.updated_at)) { this.assistant.card_errors.remove(&error_key(&p.id)); }
                }
                match list {
                    // A lista já lida continua valendo: a releitura sozinha não troca a tela por um erro.
                    Err(error) if auto_refresh && this.assistant.inbox.items.ok().is_some() => {
                        if this.assistant.inbox.items.seq == seq { this.assistant.inbox.items.loading = false; }
                        crate::log_line(&format!("assistant: open pendings not refreshed: {error}"));
                    }
                    list => if this.assistant.inbox.items.finish(seq, list) {
                        this.assistant.inbox.held_cards = held.unwrap_or_default();
                        this.settle_inbox(cx);
                    },
                }
            });
    }

    /// Depois de cada leitura: o que era de pendência que saiu é esquecido, e os PRs são conferidos.
    fn settle_inbox(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.assistant.inbox.items.ok() else { return };
        let live: HashSet<String> = list.iter().map(|p| p.id.clone()).collect();
        let links: HashSet<String> = list.iter().filter_map(|p| p.link.clone()).collect();
        let inbox = &mut self.assistant.inbox;
        inbox.expanded.retain(|id| live.contains(id));
        inbox.charges.retain(|id, _| live.contains(id));
        inbox.prs.retain(|link, _| links.contains(link));
        inbox.merged.retain(|id| live.contains(id));
        if inbox.confirm.as_ref().is_some_and(|(id, link)| !live.contains(id) || !links.contains(link)) { inbox.confirm = None; }
        self.check_inbox_prs(cx);
    }

    fn inbox_card(&self, id: Option<&str>) -> Option<&Card> {
        let id = id?;
        self.assistant.cards_inbox.items.ok()?.iter().map(|item| &item.card).find(|card| card.id == id).filter(|card| card_open(card))
    }

    fn inbox_slot(&self, pending: &Pending) -> Slot {
        slot(pending, self.inbox_card(pending.reply_card.as_deref()).is_some(), self.inbox_card(pending.task_card.as_deref()).is_some())
    }

    /// As pendências à vista, com o grupo de cada uma; a que está sendo tirada já não conta.
    pub(super) fn inbox_rows(&self) -> Vec<(Slot, &Pending)> {
        let inbox = &self.assistant.inbox;
        inbox.items.ok().into_iter().flatten().filter(|p| inbox.held(&p.id) != Some(BatchKind::Clear)).map(|p| (self.inbox_slot(p), p)).collect()
    }

    /// Os cartões abertos que nenhuma pendência cita; sem pendências (servidor antigo), todos.
    pub(super) fn loose_cards(&self) -> Vec<&OpenCardItem> {
        let cited: HashSet<&str> = self.assistant.inbox.items.ok().into_iter().flatten()
            .flat_map(|p| [p.reply_card.as_deref(), p.task_card.as_deref()]).flatten().collect();
        let held = &self.assistant.inbox.held_cards;
        self.assistant.cards_inbox.items.ok().into_iter().flatten().filter(|item| !cited.contains(item.card.id.as_str()) && !held.contains(&item.card.id)).collect()
    }

    // ------------------------------------------------------------------------------------------------- envio

    fn queue_inbox(&mut self, kind: BatchKind, rows: Vec<(String, Outgoing)>, cx: &mut Context<Self>) {
        let rows: Vec<_> = rows.into_iter().filter(|(id, _)| self.assistant.inbox.held(id).is_none()).collect();
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        if rows.is_empty() { return; }
        self.assistant.inbox.last_batch += 1;
        let batch = self.assistant.inbox.last_batch;
        for (id, _) in &rows {
            if let Some(decided) = self.decision_of(id) { self.assistant.inbox.decisions.add(decided.in_batch(batch)); }
            self.assistant.card_errors.remove(&error_key(id));
            self.assistant.inbox.expanded.remove(id);
            if let Some((_, draft)) = self.assistant.inbox.writing.take_if(|(writing, _)| writing == id) { self.assistant.inbox.drafts.insert(id.clone(), draft); }
        }
        if self.assistant.inbox.quit.is_none() { self.assistant.inbox.quit = Some(cx.on_app_quit(|this, _| this.flush_inbox())); }
        self.assistant.inbox.batches.push(Batch { id: batch, kind, rows, owner, api, sending: false, next: Arc::default() });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            let _ = this.update(cx, |this, cx| this.send_inbox(batch, cx));
        }).detach();
        cx.notify();
    }

    fn undo_inbox(&mut self, id: u64, cx: &mut Context<Self>) {
        let inbox = &mut self.assistant.inbox;
        let Some(at) = inbox.batches.iter().position(|b| b.id == id && !b.sending) else { return };
        for (pending, _) in inbox.batches.remove(at).rows {
            inbox.decisions.undo(&pending, id);
            inbox.restore_draft(&pending);
        }
        cx.notify();
    }

    /// Todas de uma vez: a saída do app espera pouco, e o servidor termina o que recebeu mesmo sem quem espere.
    fn flush_inbox(&mut self) -> impl Future<Output = ()> + use<> {
        let waiting = std::mem::take(&mut self.assistant.inbox.batches);
        let sends: Vec<_> = waiting.into_iter().flat_map(|batch| {
            let (api, from) = (batch.api, batch.next.swap(batch.rows.len(), Ordering::SeqCst));
            batch.rows.into_iter().skip(from).map(move |(pending, what)| (api.clone(), pending, what))
        }).map(|(api, pending, what)| self.runtime.spawn(async move { deliver(&api, &pending, &what).await })).collect();
        async move { let _ = futures::future::join_all(sends).await; }
    }

    fn send_inbox(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(batch) = self.assistant.inbox.batches.iter_mut().find(|b| b.id == id) else { return };
        batch.sending = true;
        let (api, owner, rows, next) = (batch.api.clone(), batch.owner.clone(), batch.rows.clone(), batch.next.clone());
        cx.notify();
        run_no_window(&self.runtime, async move {
            let mut done = Vec::with_capacity(rows.len());
            // Uma por uma: a que falha não segura as outras.
            while let Some((pending, what)) = rows.get(next.fetch_add(1, Ordering::SeqCst)).cloned() {
                let result = deliver(&api, &pending, &what).await;
                done.push((pending, what, result));
            }
            Ok::<_, Failure>(done)
        }, cx, move |this: &mut Self, result, cx| {
            this.assistant.inbox.batches.retain(|b| b.id != id);
            // Trocou a dona no meio: a lista daqui é de outra máquina, e a da anterior mostra o que ficou aberto.
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            for (pending, what, result) in result.unwrap_or_default() {
                match (what, result) {
                    (Outgoing::Approve { .. }, Ok(value)) => {
                        let card = serde_json::from_value::<Card>(value).ok();
                        // Antes do erro: o cartão que fechou pode mudar a pendência de peça.
                        if let Some(card) = card.clone() { this.assistant_replace_card(card); }
                        match card.as_ref().filter(|c| matches!(c.state, CardState::Failed | CardState::Uncertain | CardState::Open)).map(state_text) {
                            Some(text) => {
                                this.assistant.inbox.decisions.undo(&pending, id);
                                this.inbox_failed(&pending, text.unwrap_or_else(|| tr("assistant_err_uncertain")), cx);
                                // Nada saiu e o cartão segue aberto: o texto escrito volta para mandar de novo.
                                if card.as_ref().is_some_and(card_open) { this.assistant.inbox.restore_draft(&pending); }
                            }
                            None => this.assistant.inbox.drop_row(&pending),
                        }
                    }
                    (_, Ok(value)) => {
                        this.assistant.pendings_seq += 1;
                        if let Ok(closed) = serde_json::from_value::<Pending>(value) { this.absorb_pendings(vec![closed]); }
                        this.assistant.inbox.drop_row(&pending);
                    }
                    (_, Err(error)) => {
                        this.assistant.inbox.decisions.undo(&pending, id);
                        this.inbox_failed(&pending, Self::assistant_failure(&error), cx);
                        this.assistant.inbox.restore_draft(&pending);
                    }
                }
            }
            this.reload_inbox(true, cx);
        });
    }

    /// O erro fica na linha; com a lista ou a linha fora da tela, sai também num aviso, senão o dono acha que respondeu.
    fn inbox_failed(&mut self, pending: &str, text: String, cx: &mut Context<Self>) {
        let row = self.assistant.inbox.items.ok().and_then(|list| list.iter().find(|p| p.id == pending)).map(|p| (p.title.clone(), self.inbox_slot(p)));
        let in_sight = row.as_ref().is_some_and(|(_, slot)| self.assistant.open && (self.assistant.cards_inbox.open || self.board_shows(*slot)));
        if !in_sight
            && let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) {
            let notice = format!("{}: {text}", row.map_or_else(|| tr_shared("assistant_inbox_title", &[]), |(title, _)| title));
            cx.defer(move |cx| { let _ = cx.update_window(window, |_, window, cx| window.push_notification(Notification::error(notice), cx)); });
        }
        self.assistant.card_errors.insert(error_key(pending), text);
    }

    /// A pendência na lista ou, fora dela, na conversa.
    pub(super) fn known_pending(&self, wanted: impl Fn(&Pending) -> bool) -> Option<&Pending> {
        self.assistant.inbox.items.ok().into_iter().flatten().chain(self.assistant.pendings.values()).find(|p| wanted(p))
    }

    fn write_answer(&mut self, pending: String, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.assistant.inbox.drafts.remove(&pending);
        // O campo guardado segue com a pergunta para a qual foi escrito.
        if kept.is_none() && let Some(reply) = self.shown_reply(&pending) { self.assistant.inbox.written_for.insert(pending.clone(), reply); }
        let input = kept.unwrap_or_else(|| cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8)));
        input.update(cx, |input, cx| input.focus(window, cx));
        if let Some((other, draft)) = self.assistant.inbox.writing.replace((pending, input))
            && !draft.read(cx).value().trim().is_empty() {
            self.assistant.inbox.drafts.insert(other, draft);
        }
        cx.notify();
    }

    /// A pergunta que a linha mostra agora.
    fn shown_reply(&self, pending: &str) -> Option<String> {
        self.assistant.inbox.items.ok()?.iter().find(|p| p.id == pending)?.ask.as_ref().map(|ask| ask.reply.clone())
    }

    fn send_written_answer(&mut self, cx: &mut Context<Self>) {
        let Some((pending, input)) = self.assistant.inbox.writing.clone() else { return };
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() { return; }
        if text.chars().count() > PENDING_ANSWER_MAX {
            self.assistant.card_errors.insert(error_key(&pending), tr_shared("assistant_inbox_err_long", &[("max", &PENDING_ANSWER_MAX.to_string())]));
            return cx.notify();
        }
        let Some(reply) = self.shown_reply(&pending) else {
            self.assistant.card_errors.insert(error_key(&pending), tr_shared("assistant_inbox_err_moved", &[]));
            return cx.notify();
        };
        // A pergunta trocou enquanto ele escrevia: avisa, e o próximo clique responde à nova.
        if self.assistant.inbox.written_for.insert(pending.clone(), reply.clone()).is_some_and(|before| before != reply) {
            self.assistant.card_errors.insert(error_key(&pending), tr_shared("assistant_inbox_err_moved", &[]));
            return cx.notify();
        }
        self.queue_inbox(BatchKind::Answers, vec![(pending, Outgoing::Answer { text, reply })], cx);
    }

    /// Cobrar: abre ou fecha a linha, com a mensagem pronta no campo. O texto mudado fica guardado ao fechar.
    fn toggle_charge(&mut self, pending: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.assistant.inbox.expanded.contains(pending) {
            // Aberta antes de a cobrança chegar: o clique traz o campo em vez de fechar.
            if self.assistant.inbox.charges.contains_key(pending) || !self.fill_charge(pending, window, cx) { self.assistant.inbox.expanded.remove(pending); }
            return;
        }
        self.assistant.inbox.expanded.insert(pending.to_owned());
        self.fill_charge(pending, window, cx);
    }

    /// Põe no campo a mensagem do cartão de agora; `false` quando o campo já era dele.
    fn fill_charge(&mut self, pending: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let card = self.assistant.inbox.items.ok().and_then(|list| list.iter().find(|p| p.id == pending)).and_then(|p| self.inbox_card(p.reply_card.as_deref()));
        let Some((card, text)) = card.and_then(|card| Some((card.id.clone(), card_draft(card)?.to_owned()))) else { return false };
        if self.assistant.inbox.charges.get(pending).is_some_and(|c| charge_fresh((&c.card, &c.text), &c.input.read(cx).value(), (&card, &text))) { return false; }
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8));
        input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        // Mudar o texto liga e desliga o Enviar.
        cx.subscribe(&input, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }).detach();
        self.assistant.inbox.charges.insert(pending.to_owned(), Charge { input, card, text });
        true
    }

    fn send_charge(&mut self, pending: String, card: String, window: &mut Window, cx: &mut Context<Self>) {
        // A mensagem trocou depois que ele a leu: mostra a nova, e o próximo clique a envia. Sem campo, ele leu a prévia de agora.
        let read = self.assistant.inbox.charges.contains_key(&pending);
        if self.fill_charge(&pending, window, cx) && read {
            self.assistant.card_errors.insert(error_key(&pending), tr_shared("assistant_owed_moved", &[]));
            return cx.notify();
        }
        let text = self.assistant.inbox.charges.get(&pending).map(|c| c.input.read(cx).value().trim().to_owned());
        if text.as_ref().is_some_and(String::is_empty) { return; }
        self.queue_inbox(BatchKind::Messages, vec![(pending, Outgoing::Approve { card, text })], cx);
    }

    // ------------------------------------------------------------------------------------------------- PRs

    /// Lê o estado de cada PR que ainda não foi lido ou já passou de `PR_RECHECK`.
    fn check_inbox_prs(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_api() else { return };
        let inbox = &self.assistant.inbox;
        let wanted: Vec<(String, (String, String, u64))> = self.inbox_rows().into_iter().filter(|(slot, p)| *slot == Slot::Prs
            && p.link.as_ref().is_some_and(|link| !inbox.checking.contains(link)) && !inbox.merged.contains(&p.id) && inbox.pr(p).is_none_or(|(at, _)| at.elapsed() >= PR_RECHECK))
            .filter_map(|(_, p)| { let link = p.link.clone()?; let parts = change_request_parts(&link)?; Some((link, parts)) }).collect();
        for (link, (host, repo, number)) in wanted {
            if !self.assistant.inbox.checking.insert(link.clone()) { continue; }
            let api = api.clone();
            run_no_window(&self.runtime, async move {
                api.server_read(&["reviews", "detail"], &[("host", &host), ("repo", &repo), ("number", &number.to_string())], REVIEW_TIMEOUT).await
            }, cx, move |this: &mut Self, result, cx| {
                this.assistant.inbox.checking.remove(&link);
                let state = result.map_err(|error| reviews::failure_text(&error)).and_then(|value| MergeState::read(value).ok_or_else(|| tr("invalid_response")));
                // A leitura que falhou e o bloqueio também voltam: o CI refeito fica verde sem nada mudar na lista.
                let blocked = state.as_ref().map_or(true, |s| s.open && !s.ready);
                match state {
                    // O estado lido continua: o Mesclar confere de novo na hora.
                    Err(error) if this.assistant.inbox.prs.get(&link).is_some_and(|(_, known)| known.is_ok()) => {
                        crate::log_line(&format!("assistant: review not refreshed: {error}"));
                        if let Some((at, _)) = this.assistant.inbox.prs.get_mut(&link) { *at = Instant::now(); }
                    }
                    state => { this.assistant.inbox.prs.insert(link, (Instant::now(), state)); }
                }
                if blocked { this.recheck_inbox_prs(cx); }
            });
        }
    }

    /// O botão de mesclar aparece sozinho quando o PR se resolve.
    fn recheck_inbox_prs(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PR_RECHECK).await;
            let _ = this.update(cx, |this, cx| if this.inbox_in_sight() { this.check_inbox_prs(cx) });
        }).detach();
    }

    fn merge_inbox_pr(&mut self, pending: String, cx: &mut Context<Self>) {
        // O PR é o da pergunta que ele confirmou, não o que a pendência aponta agora.
        let Some((_, link)) = self.assistant.inbox.confirm.take_if(|(id, _)| *id == pending) else { return };
        let (Some(api), Some((host, repo, number))) = (self.assistant_api(), change_request_parts(&link)) else { return };
        if !self.assistant.busy.insert(format!("merge:{pending}")) { return; }
        self.assistant.card_errors.remove(&error_key(&pending));
        cx.notify();
        let id = pending.clone();
        run_no_window(&self.runtime, async move {
            // O botão pode ter sido desenhado há minutos: o CI verde se confere na hora.
            let query = [("host", host.as_str()), ("repo", repo.as_str()), ("number", &number.to_string())];
            let now = MergeState::read(api.server_read(&["reviews", "detail"], &query, REVIEW_TIMEOUT).await?).ok_or_else(|| Failure::local("invalid_response"))?;
            if !now.open || !now.ready { return Ok(Err(now)); }
            let body = json!({ "host": host, "repo": repo, "number": number, "action": "merge" });
            api.server_send(reqwest::Method::POST, &["reviews", "action"], Some(body), MERGE_TIMEOUT).await?;
            Ok(Ok(api.server_send(reqwest::Method::POST, &["assistant", "pendings", &id, "resolve"], None, TIMEOUT).await))
        }, cx, move |this: &mut Self, result, cx| {
            this.assistant.busy.remove(&format!("merge:{pending}"));
            match result {
                // Mudou desde a leitura: a linha passa a dizer por que não dá.
                Ok(Err(now)) => {
                    let open = now.open;
                    this.assistant.inbox.prs.insert(link, (Instant::now(), Ok(now)));
                    if open { this.recheck_inbox_prs(cx); }
                }
                Ok(Ok(closed)) => {
                    if let Err(error) = closed { this.inbox_failed(&pending, Self::assistant_failure(&error), cx); }
                    this.assistant.inbox.merged.insert(pending.clone());
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(MERGED_STAY).await;
                        let _ = this.update(cx, |this, cx| {
                            this.assistant.inbox.merged.remove(&pending);
                            this.assistant.inbox.prs.remove(&link);
                            this.assistant.inbox.drop_row(&pending);
                            this.reload_inbox(true, cx);
                            cx.notify();
                        });
                    }).detach();
                }
                // Sem resposta, o merge pode ter saído: o estado relido diz.
                Err(error) => {
                    this.inbox_failed(&pending, reviews::failure_text(&error), cx);
                    this.assistant.inbox.prs.remove(&link);
                    this.check_inbox_prs(cx);
                }
            }
        });
    }

    // ------------------------------------------------------------------------------------------------- desenho

    /// O aviso de cada leva que ainda dá para desfazer; também na conversa, com a gaveta fechada.
    pub(super) fn render_inbox_toasts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.assistant.inbox.batches.iter().filter(|b| !b.sending).map(|batch| {
            let id = batch.id;
            let text = counted(match batch.kind { BatchKind::Answers => "assistant_inbox_sending_answers", BatchKind::Messages => "assistant_inbox_sending_messages", BatchKind::Clear => "assistant_inbox_clearing" }, batch.rows.len());
            let button = Button::new(SharedString::from(format!("assistant-inbox-undo-{id}"))).on_click(cx.listener(move |this, _, _, cx| this.undo_inbox(id, cx)));
            div().pb(px(8.)).flex().justify_center().child(undo_toast(&format!("assistant-inbox-toast-{id}"), text, button, cx)).into_any_element()
        }).collect()
    }

    pub(super) fn render_inbox_drawer(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let cards = &self.assistant.cards_inbox;
        let pendings = self.assistant_supports_inbox();
        let (title, empty) = if pendings { ("assistant_inbox_title", "assistant_inbox_empty") } else { ("assistant_cards_inbox_title", "assistant_cards_inbox_empty") };
        let count = self.assistant_waiting().unwrap_or(0);
        let header = div().h(px(SESSION_HEADER_HEIGHT)).flex_shrink_0().pl(px(16.)).pr(px(10.)).border_b_1().border_color(theme::border()).flex().items_center().gap(px(8.))
            .child(chrome::small_icon(IconName::Lightbulb, 15., theme::accent_text()))
            .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared(title, &[])))
            .when(count > 0, |el| el.child(div().px(px(6.)).py(px(1.)).rounded_full().bg(theme::accent_dim()).text_size(px(11.)).font_weight(FontWeight::MEDIUM)
                .text_color(theme::accent_text()).child(count.to_string())))
            .child(div().flex_1())
            .child(chrome::icon_button("assistant-cards-close", IconName::Close, tr("close"), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_assistant_cards_inbox(cx))));
        let middle = || div().flex_1().flex().flex_col().items_center().justify_center().gap(px(10.)).p(px(24.));
        let failed = [self.assistant.inbox.items.value.as_ref().and_then(|v| v.as_ref().err()), cards.items.value.as_ref().and_then(|v| v.as_ref().err())]
            .into_iter().flatten().next();
        let body = if let Some(error) = failed {
            middle().child(div().text_xs().text_color(theme::warning_text()).text_center().whitespace_normal().child(error.clone()))
                .child(Button::new("assistant-cards-retry").small().ghost().label(tr("retry")).on_click(cx.listener(|this, _, _, cx| this.reload_inbox(false, cx))))
                .into_any_element()
        } else if pendings && self.assistant.inbox.items.value.is_none() || cards.items.value.is_none() {
            middle().text_sm().text_color(theme::muted()).child(tr("loading")).into_any_element()
        } else if count == 0 {
            middle().child(chrome::small_icon(IconName::Check, 20., theme::faint()))
                .child(div().text_sm().text_color(theme::muted()).text_center().child(tr_shared(empty, &[]))).into_any_element()
        } else {
            self.render_inbox_list(window, cx).into_any_element()
        };
        div().id("assistant-cards-drawer").w(px(440.)).flex_shrink_0().h_full().border_l_1().border_color(theme::border()).bg(theme::chrome()).flex().flex_col()
            .child(header)
            .children(self.render_cards_error())
            .child(body)
            .children(self.render_inbox_toasts(cx))
            .children(self.render_cards_inbox_undo(cx))
            .into_any_element()
    }

    fn render_inbox_list(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = self.inbox_rows();
        let of = |slot: Slot| rows.iter().filter(|(s, _)| *s == slot).map(|(_, p)| *p).collect::<Vec<_>>();
        let label = |text: String| div().mt(px(8.)).px(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(text);
        let mut list = div().id("assistant-cards-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.assistant.cards_inbox.scroll)
            .p(px(12.)).flex().flex_col().gap(px(8.));
        for slot in GROUPS {
            let group = of(slot);
            if !group.is_empty() { list = list.child(self.render_inbox_group(slot, &group, window, cx)); }
        }
        let singles = of(Slot::Singles);
        if !singles.is_empty() {
            list = list.child(label(tr_shared("assistant_inbox_singles", &[])));
            for pending in singles {
                list = list.child(div().rounded(px(11.)).border_1().border_color(theme::border()).bg(theme::boxed()).child(self.render_inbox_row(Slot::Singles, pending, window, cx)));
            }
        }
        let loose = self.loose_cards();
        if !loose.is_empty() {
            let (now, busy) = (chrono::Utc::now(), self.assistant.cards_inbox.busy);
            let all: Vec<String> = loose.iter().map(|item| item.card.id.clone()).collect();
            list = list.child(label(tr_shared("assistant_cards_inbox_title", &[])).flex().items_center().child(div().flex_1())
                    .child(Button::new("assistant-cards-ignore-all").small().ghost().label(tr_shared("assistant_cards_inbox_ignore_all", &[])).disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss_open_cards_batch(all.clone(), cx)))))
                .child(self.render_cards_toolbar(&loose, cx));
            for item in loose { list = list.child(self.render_open_card(item, now, cx)); }
        }
        list
    }

    /// O que o botão do grupo manda: as linhas que ainda não saíram e não estão sendo editadas (a resposta escrita à mão vale
    /// mais que a pronta). A que falhou pode ter chegado: só o botão dela repete.
    fn inbox_group_batch(&self, slot: Slot, group: &[&Pending], cx: &App) -> Option<(BatchKind, &'static str, Vec<(String, Outgoing)>)> {
        let editing = self.assistant.reply_edit.as_ref().map(|(card, _)| card.as_str());
        let written = self.assistant.inbox.writing.as_ref().filter(|(_, input)| !input.read(cx).value().trim().is_empty()).map(|(id, _)| id.as_str());
        let free = group.iter().filter(|p| written != Some(p.id.as_str()) && !self.assistant.inbox.drafts.contains_key(&p.id) && self.assistant.inbox.held(&p.id).is_none() && !self.assistant.card_errors.contains_key(&error_key(&p.id)));
        let (kind, label, rows): (_, _, Vec<_>) = match slot {
            Slot::Asks => (BatchKind::Answers, "answer", free.filter_map(|p| {
                let ask = p.ask.as_ref()?;
                Some((p.id.clone(), Outgoing::Answer { text: ask.answers.first()?.clone(), reply: ask.reply.clone() }))
            }).collect()),
            Slot::Replies => (BatchKind::Messages, "send", free.filter(|p| p.reply_card.as_deref() != editing)
                .filter_map(|p| Some((p.id.clone(), Outgoing::Approve { card: p.reply_card.clone()?, text: None }))).collect()),
            Slot::Stale => (BatchKind::Clear, "clear", free.map(|p| (p.id.clone(), Outgoing::Resolve)).collect()),
            // Cada cobrança se lê antes de sair.
            Slot::Owed | Slot::Prs | Slot::Singles => return None,
        };
        (!rows.is_empty()).then_some((kind, label, rows))
    }

    fn render_inbox_group(&self, slot: Slot, group: &[&Pending], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.assistant.inbox.open(slot);
        let (name, icon, color) = match slot {
            Slot::Asks => ("asks", IconName::MessageCircleQuestionMark, theme::warning()),
            Slot::Replies => ("replies", IconName::MessageSquare, theme::info()),
            Slot::Owed => ("owed", IconName::Hourglass, theme::warning()),
            Slot::Prs => ("prs", IconName::GitPullRequest, theme::accent()),
            Slot::Stale | Slot::Singles => ("stale", IconName::Check, theme::success()),
        };
        let title = counted(&format!("assistant_inbox_{name}"), if slot == Slot::Owed { owed_people(group) } else { group.len() });
        let hint = match slot {
            Slot::Prs => self.inbox_prs_hint(group),
            Slot::Owed if group.iter().any(|p| self.inbox_card(p.reply_card.as_deref()).is_none()) => tr_shared("assistant_inbox_owed_late", &[]),
            _ => tr_shared(&format!("assistant_inbox_{name}_hint"), &[]),
        };
        let toggle = || cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            if !this.assistant.inbox.toggled.remove(&slot) { this.assistant.inbox.toggled.insert(slot); }
            cx.notify();
        });
        let turn = fold_turn(format!("assistant-inbox-{name}-turn"), open, window, cx);
        let action = self.inbox_group_batch(slot, group, cx).map(|(kind, label, rows)| Button::new(SharedString::from(format!("assistant-inbox-{name}-all"))).small().primary()
            .label(counted(&format!("assistant_inbox_{label}"), rows.len())).on_click(cx.listener(move |this, _, _, cx| this.queue_inbox(kind, rows.clone(), cx))));
        let head = div().flex().items_center().gap(px(8.)).px(px(12.)).py(px(11.))
            .child(Press::new(SharedString::from(format!("assistant-inbox-{name}"))).flex_1().min_w_0().flex().items_center().gap(px(11.)).text_left().rounded(px(8.)).cursor_pointer()
                .focus_visible(|s| s.bg(theme::hover())).accessibility_label(title.clone()).aria_expanded(open)
                .child(div().size(px(30.)).flex_shrink_0().rounded(px(9.)).bg(color.opacity(0.14)).flex().items_center().justify_center().child(chrome::small_icon(icon, 15., color)))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(hint)))
                .on_click(toggle()))
            .children(action)
            .child(div().id(SharedString::from(format!("assistant-inbox-{name}-chevron"))).p(px(4.)).cursor_pointer().child(chevron(turn)).on_click(toggle()));
        let body = (turn > 0.).then(|| {
            let mut rows = div().flex().flex_col();
            for pending in group { rows = rows.child(div().border_t_1().border_color(theme::border()).child(self.render_inbox_row(slot, pending, window, cx))); }
            folding(rows, turn, group.len() as f32 * ROW_MAX)
        });
        div().rounded(px(11.)).border_1().border_color(theme::border()).bg(theme::boxed()).child(head).children(body)
    }

    fn inbox_prs_hint(&self, group: &[&Pending]) -> String {
        let states: Vec<_> = group.iter().map(|p| self.assistant.inbox.pr(p).map(|(_, state)| state)).collect();
        if states.iter().any(Option::is_none) { return tr_shared("assistant_inbox_prs_checking", &[]); }
        match states.iter().flatten().filter(|s| s.as_ref().is_ok_and(|s| s.ready)).count() {
            0 => tr_shared("assistant_inbox_prs_none", &[]),
            n => counted("assistant_inbox_prs_ready", n),
        }
    }

    pub(super) fn inbox_expanded(&self, pending: &Pending) -> bool { self.assistant.inbox.expanded.contains(&pending.id) }

    /// Abre ou fecha o detalhe da linha.
    pub(super) fn toggle_inbox_row(&mut self, slot: Slot, pending: &str, window: &mut Window, cx: &mut Context<Self>) {
        if slot == Slot::Owed { return self.toggle_charge(pending, window, cx); }
        if !self.assistant.inbox.expanded.remove(pending) { self.assistant.inbox.expanded.insert(pending.to_owned()); }
        cx.notify();
    }

    /// Quem espera a resposta e de onde escreveu ("Marina, no Slack").
    pub(super) fn inbox_sender(&self, pending: &Pending) -> Option<String> {
        let who = pending.who.as_deref().map(str::trim).filter(|who| !who.is_empty())?;
        let integrations = self.assistant_owner().and_then(|o| o.status.ready()).map(|s| s.integrations.as_slice()).unwrap_or_default();
        Some(tr_shared("assistant_piece_sender", &[("who", who), ("source", source_name(&pending.source, integrations))]))
    }

    /// O que a linha diz, igual na gaveta e no quadro.
    pub(super) fn inbox_words<'a>(&'a self, slot: Slot, pending: &'a Pending) -> Words<'a> {
        let inbox = &self.assistant.inbox;
        let review = inbox.pr(pending).map(|(_, state)| state);
        let some = |text: &str| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        let question = pending.ask.as_ref().map(|ask| ask.question.clone());
        let who = pending.who.as_deref().and_then(some);
        let title = match (slot, &pending.ask) {
            (Slot::Asks, Some(ask)) => session_place(&ask.session, None).1.to_owned(),
            (Slot::Replies | Slot::Owed, _) => who.clone().unwrap_or_else(|| pending.title.clone()),
            _ => pending.title.clone(),
        };
        let line = match slot {
            Slot::Stale => pending.stale.clone(),
            Slot::Prs => match review {
                None => Some(tr_shared("assistant_inbox_prs_checking", &[])),
                Some(Err(error)) => Some(error.clone()),
                Some(Ok(state)) if !state.open => Some(tr_shared("assistant_inbox_pr_done", &[])),
                Some(Ok(state)) if state.ready => some(&pending.why),
                Some(Ok(state)) => Some(state.why.clone()),
            },
            Slot::Replies | Slot::Owed if who.is_some() => some(&pending.title),
            _ => question.or_else(|| some(&pending.why)),
        };
        let line = line.map(|line| {
            let late = (slot == Slot::Owed).then(|| owed_when(pending, chrono::Local::now().date_naive())).flatten();
            match late {
                Some(late) => div().flex().flex_wrap().gap_x(px(4.)).child(div().min_w_0().whitespace_normal().child(format!("{line} ·")))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::warning_text()).child(late)),
                None => div().whitespace_normal().child(line),
            }
        });
        // A resposta que não cabe no botão aparece inteira.
        let answers = pending.ask.as_ref().filter(|_| matches!(slot, Slot::Asks | Slot::Singles)).map(|ask| ask.answers.as_slice()).unwrap_or_default();
        let cut: Vec<Div> = answers.iter().filter(|a| answer_cut(a)).map(|a| div().mt(px(3.)).when(!theme::in_page(), |el| el.text_size(px(12.))).whitespace_normal().child(format!("“{}”", a.trim()))).collect();
        let line = (line.is_some() || !cut.is_empty()).then(|| div().children(line).children(cut).into_any_element());
        Words { title, line, answers, review }
    }

    /// Uma pendência: o assunto, a pergunta ou o motivo, a ação à direita e, com o clique, o detalhe.
    fn render_inbox_row(&self, slot: Slot, pending: &Pending, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = |what: &str| SharedString::from(format!("assistant-inbox-{what}-{}", pending.id));
        let Words { title, line, answers, review } = self.inbox_words(slot, pending);
        let text = div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title.clone()))
            .children(line.map(|line| div().text_size(px(12.5)).text_color(theme::body_text()).child(line)));
        let toggle_id = pending.id.clone();
        let press = Press::new(id("row")).flex_1().min_w_0().flex().text_left().rounded(px(6.)).cursor_pointer().hover(|s| s.bg(theme::hover())).focus_visible(|s| s.bg(theme::hover()))
            .accessibility_label(title).aria_expanded(self.inbox_expanded(pending)).child(text)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_inbox_row(slot, &toggle_id, window, cx)));
        let ends = self.render_inbox_ends(slot, pending, answers, review, cx);
        // Várias respostas não cabem ao lado do texto: descem para a linha de baixo.
        let below = answers.len() > 1;
        let ends = (!ends.is_empty()).then(|| div().flex_shrink_0().flex().flex_wrap().items_center().justify_end().gap(px(6.)).children(ends));
        let row = if below { div().flex().flex_col().gap(px(8.)).child(div().flex().child(press)).children(ends) }
            else { div().flex().items_center().gap(px(10.)).child(press).children(ends) };
        div().px(px(12.)).pt(px(9.)).pb(px(10.)).flex().flex_col().child(row).children(self.render_inbox_under(slot, pending, window, cx))
    }

    /// Embaixo da linha: a confirmação do merge, o erro do último pedido e o detalhe aberto.
    pub(super) fn render_inbox_under(&self, slot: Slot, pending: &Pending, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (inbox, expanded) = (&self.assistant.inbox, self.inbox_expanded(pending));
        let id = |what: &str| SharedString::from(format!("assistant-inbox-{what}-{}", pending.id));
        let sure = inbox.confirming(pending).then(|| {
            let branch = inbox.pr(pending).map(|(_, state)| state).and_then(|r| r.as_ref().ok()).map(|s| s.target.clone()).unwrap_or_default();
            let merge = pending.id.clone();
            div().mt(px(9.)).flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::body_text()).whitespace_normal().child(tr_shared("assistant_inbox_merge_confirm", &[("branch", &branch)])))
                .child(page_button(Button::new(id("merge-yes")).small().primary().label(tr_shared("assistant_inbox_merge", &[])), Weight::Full, cx).on_click(cx.listener(move |this, _, _, cx| this.merge_inbox_pr(merge.clone(), cx))))
                .child(page_button(Button::new(id("merge-no")).small().ghost().label(tr("cancel")), Weight::Quiet, cx).on_click(cx.listener(|this, _, _, cx| { this.assistant.inbox.confirm = None; cx.notify(); })))
        });
        // O erro do "Iniciar" é do cartão da tarefa, que só o mostra com o detalhe aberto.
        let start = pending.task_card.as_ref().filter(|_| !expanded).and_then(|card| self.assistant.card_errors.get(card));
        let error = self.assistant.card_errors.get(&error_key(&pending.id)).or(start).cloned().map(|text| error_line(format!("assistant-inbox-error-{}", pending.id), text).mt(px(6.)));
        let turn = fold_turn(format!("assistant-inbox-{}-turn", pending.id), expanded, window, cx);
        let detail = (turn > 0.).then(|| folding(self.render_inbox_detail(slot, pending, cx), turn, DETAIL_MAX_HEIGHT));
        [sure.map(IntoElement::into_any_element), error.map(IntoElement::into_any_element), detail.map(IntoElement::into_any_element)].into_iter().flatten().collect()
    }

    /// As ações da linha, ou o andamento do que já foi pedido.
    pub(super) fn render_inbox_ends(&self, slot: Slot, pending: &Pending, answers: &[String], review: Option<&Result<MergeState, String>>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = |what: &str| SharedString::from(format!("assistant-inbox-{what}-{}", pending.id));
        let queue = |what: &str, label: String, kind: BatchKind, outgoing: Outgoing, weight: Weight, cx: &mut Context<Self>| {
            let rows = vec![(pending.id.clone(), outgoing)];
            page_button(Button::new(id(what)).small().outline().label(label), weight, cx).on_click(cx.listener(move |this, _, _, cx| this.queue_inbox(kind, rows.clone(), cx))).into_any_element()
        };
        if self.assistant.inbox.held(&pending.id).is_some() {
            return vec![waiting(format!("assistant-inbox-wait-{}", pending.id), tr_shared("assistant_inbox_waiting_send", &[])).into_any_element()];
        }
        match slot {
            Slot::Stale => Vec::new(),
            Slot::Owed => {
                let target = pending.id.clone();
                let charge = self.inbox_card(pending.reply_card.as_deref()).is_some().then(|| page_button(Button::new(id("charge")).small().outline().label(tr_shared("assistant_owed_charge", &[])), Weight::Full, cx)
                    .selected(self.inbox_expanded(pending)).on_click(cx.listener(move |this, _, window, cx| this.toggle_charge(&target, window, cx))).into_any_element());
                let weight = if charge.is_some() { Weight::Line } else { Weight::Full };
                charge.into_iter().chain([queue("arrived", tr_shared("assistant_owed_arrived", &[]), BatchKind::Clear, Outgoing::Resolve, weight, cx)]).collect()
            }
            Slot::Replies => {
                let Some(card) = pending.reply_card.clone() else { return Vec::new() };
                // No quadro a pessoa lê o rascunho antes: o Enviar fica no detalhe.
                if theme::in_page() {
                    let target = pending.id.clone();
                    return vec![page_button(Button::new(id("see")).small().label(tr_shared("assistant_board_see", &[])), Weight::Full, cx).selected(self.inbox_expanded(pending))
                        .on_click(cx.listener(move |this, _, window, cx| this.toggle_inbox_row(slot, &target, window, cx))).into_any_element()];
                }
                // Em edição, quem manda é o Salvar: o texto do cartão ainda é o anterior.
                if self.assistant.reply_edit.as_ref().is_some_and(|(editing, _)| *editing == card) { return Vec::new(); }
                vec![queue("send", tr_shared("assistant_inbox_send_one", &[]), BatchKind::Messages, Outgoing::Approve { card, text: None }, Weight::Full, cx)]
            }
            Slot::Prs => {
                if self.assistant.inbox.merged.contains(&pending.id) {
                    return vec![div().flex().items_center().gap(px(6.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::success_text())
                        .child(chrome::small_icon(IconName::Check, 14., theme::success())).child(tr_shared("assistant_inbox_merged", &[])).into_any_element()];
                }
                if self.assistant.busy.contains(&format!("merge:{}", pending.id)) {
                    return vec![waiting(format!("assistant-inbox-merging-{}", pending.id), tr_shared("assistant_inbox_merging", &[])).into_any_element()];
                }
                let Some(link) = pending.link.clone() else { return Vec::new() };
                let target = pending.id.clone();
                match review {
                    None => Vec::new(),
                    Some(Err(_)) => vec![page_button(Button::new(id("recheck")).small().ghost().label(tr("retry")), Weight::Line, cx).loading(self.assistant.inbox.checking.contains(&link))
                        .on_click(cx.listener(move |this, _, _, cx| { this.assistant.inbox.prs.remove(&link); this.check_inbox_prs(cx); cx.notify(); })).into_any_element()],
                    Some(Ok(state)) if !state.open => vec![queue("clear", tr_shared("assistant_inbox_clear_one", &[]), BatchKind::Clear, Outgoing::Resolve, Weight::Line, cx)],
                    Some(Ok(state)) if state.ready && !self.assistant.inbox.confirming(pending) => vec![page_button(Button::new(id("merge")).small().outline().label(tr_shared("assistant_inbox_merge", &[])), Weight::Full, cx)
                        .on_click(cx.listener(move |this, _, _, cx| { this.assistant.inbox.confirm = Some((target.clone(), link.clone())); cx.notify(); })).into_any_element()],
                    Some(Ok(_)) => Vec::new(),
                }
            }
            Slot::Asks | Slot::Singles => {
                if !answers.is_empty() {
                    let reply = pending.ask.as_ref().map(|ask| ask.reply.clone()).unwrap_or_default();
                    return answers.iter().enumerate().map(|(n, answer)| queue(&format!("answer-{n}"), answer_label(answer), BatchKind::Answers, Outgoing::Answer { text: answer.clone(), reply: reply.clone() }, if n == 0 { Weight::Full } else { Weight::Line }, cx)).collect();
                }
                if let Some(card) = self.inbox_card(pending.task_card.as_deref()) {
                    let (go, busy) = (card.id.clone(), self.assistant.busy.contains(&card.id));
                    let label = if self.suggestion_sends(card) { tr_shared("assistant_suggest_send", &[]) } else { tr("assistant_start") };
                    return vec![page_off(page_button(Button::new(id("start")).small().outline().label(label), Weight::Full, cx), busy).loading(busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.suggestion_go(&go, window, cx))).into_any_element()];
                }
                match inbox_session(pending) {
                    Some(session) => vec![page_button(Button::new(id("session")).small().outline().label(tr_shared("assistant_inbox_open_session", &[])), Weight::Full, cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.open_pending_session(&session, window, cx))).into_any_element()],
                    None => vec![queue("done", tr("assistant_pending_done"), BatchKind::Clear, Outgoing::Resolve, Weight::Full, cx)],
                }
            }
        }
    }

    /// O detalhe: o que foi dito, o rascunho ou a tarefa inteira, outra resposta e as saídas que não são a principal.
    fn render_inbox_detail(&self, slot: Slot, pending: &Pending, cx: &mut Context<Self>) -> Div {
        let id = |what: &str| SharedString::from(format!("assistant-inbox-{what}-{}", pending.id));
        let held = self.assistant.inbox.held(&pending.id).is_some();
        let quote = pending.quote.as_deref().filter(|q| !q.trim().is_empty()).map(|quote| div().pl(px(10.)).py(px(1.)).border_l_2().border_color(theme::border_strong())
            .text_size(px(12.5)).text_color(theme::body_text()).whitespace_normal().child(quote.to_owned()));
        if slot == Slot::Owed { return self.render_charge(pending, quote, held, cx); }
        let draft = self.inbox_card(pending.reply_card.as_deref());
        let reply = draft.map(|card| self.render_pending_reply(card, false, cx));
        // Na gaveta, o grupo das mensagens tem o Enviar na linha; em edição, quem manda é o Salvar.
        let send = draft.filter(|card| (slot != Slot::Replies || theme::in_page()) && self.assistant.reply_edit.as_ref().is_none_or(|(editing, _)| *editing != card.id)).map(|card| card.id.clone());
        let task = self.inbox_card(pending.task_card.as_deref()).map(|card| self.render_pending_task("assistant-inbox-task", card, cx));
        let writing = self.assistant.inbox.writing.as_ref().filter(|(writing, _)| *writing == pending.id).map(|(_, input)| input.clone());
        let ghost = |what: &str, label: String, weight: Weight, off: bool, cx: &Context<Self>| page_off(page_button(Button::new(id(what)).small().ghost().label(label), weight, cx), off);
        let mut actions = div().flex().flex_wrap().items_center().gap(px(4.));
        if let Some(link) = pending.link.clone().filter(|_| slot == Slot::Prs && !theme::in_page()) {
            actions = actions.child(ghost("open-pr", tr_shared("assistant_inbox_open_pr", &[]), Weight::Quiet, held, cx).on_click(cx.listener(move |_, _, window, cx| {
                let (link, handle) = (link.clone(), window.window_handle());
                super::super::links::open_link_later(handle, link, false, false, cx);
            })));
        }
        if let Some(session) = inbox_session(pending) {
            actions = actions.child(ghost("open-session", tr_shared("assistant_inbox_open_session", &[]), Weight::Quiet, held, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.open_pending_session(&session, window, cx))));
        }
        if pending.ask.is_some() && writing.is_none() {
            let target = pending.id.clone();
            actions = actions.child(ghost("other", tr_shared("assistant_inbox_other_answer", &[]), Weight::Quiet, held, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.write_answer(target.clone(), window, cx))));
        }
        if let Some(card) = send {
            let target = pending.id.clone();
            actions = actions.child(ghost("send-draft", tr_shared("assistant_inbox_send_one", &[]), Weight::Full, held || self.assistant.busy.contains(&card), cx).on_click(cx.listener(move |this, _, _, cx|
                this.queue_inbox(BatchKind::Messages, vec![(target.clone(), Outgoing::Approve { card: card.clone(), text: None })], cx))));
        }
        let (snooze, done) = (pending.id.clone(), pending.id.clone());
        let busy = self.assistant.busy.contains(&error_key(&pending.id));
        actions = actions.child(ghost("remind", tr("assistant_pending_remind"), Weight::Quiet, held, cx).loading(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.assistant_pending_action(snooze.clone(), "snooze", Some(json!({ "until": "tomorrow" })), cx))))
            .child(ghost("resolve", tr("assistant_pending_done"), Weight::Quiet, held, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.queue_inbox(BatchKind::Clear, vec![(done.clone(), Outgoing::Resolve)], cx))));
        let writing = writing.map(|input| div().flex().flex_col().gap(px(6.))
            .child(div().p(px(8.)).rounded(px(8.)).bg(theme::elevated()).border_1().border_color(theme::border_strong()).text_size(px(13.)).text_color(theme::text())
                .child(page_field(Textarea::new(&input).appearance(false).aria_label(tr_shared("assistant_inbox_other_answer", &[])))))
            .child(div().flex().justify_end().gap(px(6.))
                .child(page_button(Button::new(id("other-cancel")).small().ghost().label(tr("cancel")), Weight::Quiet, cx).on_click(cx.listener(|this, _, _, cx| { this.assistant.inbox.writing = None; cx.notify(); })))
                .child(page_button(Button::new(id("other-send")).small().primary().label(tr_shared("assistant_inbox_other_send", &[])), Weight::Full, cx).on_click(cx.listener(|this, _, _, cx| this.send_written_answer(cx))))));
        div().pt(px(9.)).flex().flex_col().gap(px(8.)).children(quote).children(reply).children(task).children(writing).child(actions)
    }

    /// O detalhe da entrega: o que a pessoa prometeu, a cobrança no campo (muda ali mesmo), Enviar e Lembrar amanhã.
    fn render_charge(&self, pending: &Pending, quote: Option<Div>, held: bool, cx: &mut Context<Self>) -> Div {
        let id = |what: &str| SharedString::from(format!("assistant-inbox-{what}-{}", pending.id));
        let card = self.inbox_card(pending.reply_card.as_deref());
        let input = self.assistant.inbox.charges.get(&pending.id).filter(|_| card.is_some()).map(|charge| &charge.input);
        let blank = input.as_ref().is_some_and(|input| input.read(cx).value().trim().is_empty());
        let label = pending.who.as_deref().map(|who| {
            let integrations = self.assistant_owner().and_then(|o| o.status.ready()).map(|s| s.integrations.as_slice()).unwrap_or_default();
            tr_shared("assistant_owed_to", &[("who", who), ("source", source_name(&pending.source, integrations))])
        }).unwrap_or_else(|| tr("assistant_pending_reply_title"));
        let message = card.and_then(|card| {
            let CardBody::Action { preview, .. } = &card.body else { return None };
            let field = draft_box(input, preview, label.clone(), held);
            Some(div().flex().flex_col().gap(px(5.)).child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(label)).child(field))
        });
        let send = card.map(|card| {
            let (target, card) = (pending.id.clone(), card.id.clone());
            page_off(page_button(Button::new(id("charge-send")).small().primary().label(tr_shared("assistant_inbox_send_one", &[])), Weight::Full, cx), held || blank)
                .on_click(cx.listener(move |this, _, window, cx| this.send_charge(target.clone(), card.clone(), window, cx)))
        });
        let snooze = pending.id.clone();
        let remind = page_off(page_button(Button::new(id("remind")).small().ghost().label(tr("assistant_pending_remind")), Weight::Quiet, cx), held).loading(self.assistant.busy.contains(&error_key(&pending.id)))
            .on_click(cx.listener(move |this, _, _, cx| this.assistant_pending_action(snooze.clone(), "snooze", Some(json!({ "until": "tomorrow" })), cx)));
        div().pt(px(9.)).flex().flex_col().gap(px(8.)).children(quote).children(message).child(div().flex().flex_wrap().items_center().gap(px(6.)).children(send).child(remind))
    }
}

/// A sessão a que a pendência leva: a que perguntou, ou a dela.
pub(super) fn inbox_session(pending: &Pending) -> Option<String> {
    pending.ask.as_ref().map(|ask| ask.session.clone()).or_else(|| pending.session.clone()).filter(|s| !s.is_empty())
}

#[cfg(debug_assertions)]
impl Inbox {
    /// Amostra local dos grupos, para a galeria.
    pub(super) fn preview(list: Vec<Pending>, prs: Vec<(&str, MergeState)>) -> Self {
        let link = |id: &str| list.iter().find(|p| p.id == id).and_then(|p| p.link.clone());
        let mut inbox = Self { prs: prs.into_iter().filter_map(|(id, state)| Some((link(id)?, (Instant::now(), Ok(state))))).collect(), ..Self::default() };
        inbox.items.value = Some(Ok(list));
        inbox
    }
}

#[cfg(test)]
mod tests {
    use super::{Inbox, Pending, Slot, Value, answer_cut, charge_fresh, owed_people, slot};
    use serde_json::json;

    fn pending(fields: Value) -> Pending {
        let mut body = json!({"id": "a", "key": "k", "kind": "waiting", "source": "slack", "title": "t", "why": "w", "at": "2026-12-15T14:00:00Z",
            "state": "open", "created_at": "2026-12-15T14:00:00Z", "updated_at": "2026-12-15T14:00:00Z"});
        body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(body).unwrap()
    }

    fn ask(answers: &[&str]) -> Value { json!({"session": "vps::api", "question": "Aprova?", "answers": answers, "reply": "10"}) }

    #[test]
    fn assistant_inbox_puts_each_pending_in_one_group() {
        let pr = "https://github.com/jeffer1312/hangar/pull/1199";
        let of = |fields: Value, reply: bool, task: bool| slot(&pending(fields), reply, task);
        assert_eq!(of(json!({"ask": ask(&["Aprovo"])}), false, false), Slot::Asks);
        assert_eq!(of(json!({"ask": ask(&["Sim", "Não"])}), false, false), Slot::Singles, "com mais de uma resposta quem escolhe é o dono");
        assert_eq!(of(json!({"ask": ask(&[])}), false, false), Slot::Singles);
        assert_eq!(of(json!({"ask": ask(&["Sim", "Não"])}), true, false), Slot::Singles, "o rascunho não decide pela pergunta");
        assert_eq!(of(json!({"link": pr, "ask": ask(&["Pode mesclar"])}), false, false), Slot::Prs, "merge não sai por resposta em lote");
        assert_eq!(of(json!({"link": pr, "stale": "Já foi mesclado"}), false, false), Slot::Stale);
        assert_eq!(of(json!({}), true, false), Slot::Replies);
        assert_eq!(of(json!({"owed": {"due": "2026-12-16"}}), true, true), Slot::Owed, "a entrega se cobra uma por uma");
        assert_eq!(of(json!({"owed": {}, "stale": "Já chegou"}), true, false), Slot::Stale);
        assert_eq!(of(json!({"kind": "promised"}), true, true), Slot::Singles);
        assert_eq!(of(json!({}), false, false), Slot::Singles, "rascunho já usado não é mensagem pronta");
    }

    #[test]
    fn assistant_inbox_merge_question_is_only_for_the_pr_it_showed() {
        let (shown, other) = ("https://github.com/o/r/pull/1", "https://github.com/o/r/pull/2");
        let inbox = Inbox { confirm: Some(("a".into(), shown.into())), ..Inbox::default() };
        assert!(inbox.confirming(&pending(json!({"link": shown}))));
        assert!(!inbox.confirming(&pending(json!({"link": other}))), "a pendência passou a apontar outro PR");
        assert!(!inbox.confirming(&pending(json!({"id": "b", "link": shown}))));
    }

    #[test]
    fn assistant_inbox_charge_is_read_again_when_the_card_moved() {
        assert!(charge_fresh(("k1", "E a planilha?"), "E a planilha? ", ("k1", "E a planilha?")));
        assert!(charge_fresh(("k1", "E a planilha?"), "Conseguiu ver?", ("k1", "Oi, e a planilha?")), "o que ele escreveu vale enquanto o cartão é o mesmo");
        assert!(!charge_fresh(("k1", "E a planilha?"), "E a planilha?", ("k1", "Oi, e a planilha?")), "mudada em outro aparelho");
        assert!(!charge_fresh(("k1", "E a planilha?"), "Conseguiu ver?", ("k2", "E a planilha?")), "cobrança nova");
    }

    #[test]
    fn assistant_inbox_counts_who_owes_and_not_the_deliveries() {
        let list = [pending(json!({"who": "Marina"})), pending(json!({"id": "b", "who": "marina "})), pending(json!({"id": "c", "who": "Rafael"}))];
        assert_eq!(owed_people(&list.iter().collect::<Vec<_>>()), 2);
    }

    #[test]
    fn assistant_inbox_with_a_failed_first_reading_is_not_being_read() {
        let mut inbox = Inbox::default();
        assert!(inbox.reading());
        let seq = inbox.items.start();
        assert!(inbox.reading());
        inbox.items.finish(seq, Err("sem resposta".into()));
        assert!(!inbox.reading());
    }

    #[test]
    fn assistant_inbox_drops_what_was_closed_elsewhere() {
        let mut inbox = Inbox::default();
        inbox.items.value = Some(Ok(vec![pending(json!({})), pending(json!({"id": "b"}))]));
        inbox.absorb(&[pending(json!({"state": "resolved"})), pending(json!({"id": "b", "title": "novo"})), pending(json!({"id": "c"}))]);
        let left: Vec<_> = inbox.items.ok().unwrap().iter().map(|p| (p.id.as_str(), p.title.as_str())).collect();
        assert_eq!(left, [("b", "novo")]);
    }

    #[test]
    fn assistant_inbox_shows_whole_the_answer_that_does_not_fit_the_button() {
        assert!(!answer_cut("A em todas"));
        assert!(answer_cut("Pode gerar o EXE e abrir no Windows de teste antes de mexer no PSS"));
    }
}
