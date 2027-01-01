//! As pendências na conversa do Assistente: as linhas do resumo e das mensagens (agrupadas por tipo no resumo), o cartão
//! que abre embaixo de cada uma (citação, rascunho de resposta, tarefa numa sessão, Dispensar e Lembrar amanhã), a linha
//! "Deixei de fora" e as chamadas `/api/assistant/pendings`.
use super::*;
use super::board::{Weight, page_button, page_field, page_off};
use gpui_kit::base::Button as Press;
use crate::i18n::tr_shared;
use hangar_api::assistant::{Filtered, FilteredReason, Integration, Pending, PendingKind, PendingState, editable_field, source_name};

/// Ids por `GET pendings`.
const PENDINGS_PER_READ: usize = 200;
/// Os grupos do resumo, na ordem da tela (`assistant_pending_section_<grupo>`).
const SECTIONS: [&str; 4] = ["waiting", "promised", "owed", "hangar"];

fn section(pending: &Pending) -> &'static str {
    match pending.kind {
        _ if pending.owed.is_some() => "owed",
        PendingKind::Waiting => "waiting",
        PendingKind::Promised => "promised",
        PendingKind::Hangar => "hangar",
    }
}

/// O que a linha mostra à direita do título.
#[derive(Debug, PartialEq)]
pub(super) enum RowEnd {
    /// Rascunho e tarefa prontos: "Ver" abre o cartão.
    View,
    /// Só o rascunho: "Responder" (ou "Rascunhar", na promessa) abre o cartão.
    Reply { draft: bool },
    /// A entrega atrasada com a cobrança escrita: "Cobrar" abre o cartão.
    Charge,
    /// Só a tarefa: "Iniciar" direto.
    Start(String),
    /// Sessão do Hangar que espera o dono, sem cartão: "Abrir sessão".
    Session(String),
    /// O estado em texto: verde quando `done`, apagado senão.
    State { text: String, done: bool },
    Nothing,
}

/// "amanhã 09:00" e "ontem 18:00"; o resto como a hora das mensagens.
pub(super) fn day_time(at: &str, today: chrono::NaiveDate) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let local = at.with_timezone(&chrono::Local);
    let time = local.format("%H:%M").to_string();
    match (local.date_naive() - today).num_days() {
        1 => Some(tr("assistant_pending_when_tomorrow").replace("{time}", &time)),
        -1 => Some(tr("assistant_pending_when_yesterday").replace("{time}", &time)),
        _ => stamp_on(Some(at.timestamp() as f64), today),
    }
}

/// `reply`/`task`: o cartão existe na conversa e ainda está aberto.
/// `started`: a sessão que o Iniciar da tarefa abriu; em andamento com ela, "Abrir sessão" leva até lá.
pub(super) fn row_end(pending: &Pending, reply: bool, task: bool, started: Option<String>) -> RowEnd {
    match pending.state {
        PendingState::Working => match started {
            Some(session) => RowEnd::Session(session),
            None => RowEnd::State { text: tr("assistant_pending_working"), done: true },
        },
        PendingState::Resolved => RowEnd::State { text: tr("assistant_pending_resolved"), done: true },
        PendingState::Dismissed => RowEnd::State { text: tr("assistant_pending_dismissed"), done: false },
        PendingState::Snoozed => RowEnd::State {
            text: tr("assistant_pending_snoozed").replace("{when}", &pending.snooze_until.as_deref()
                .and_then(|at| day_time(at, chrono::Local::now().date_naive())).unwrap_or_default()),
            done: false,
        },
        PendingState::Open if pending.owed.is_some() => if reply { RowEnd::Charge } else { RowEnd::Nothing },
        PendingState::Open => match (reply, task, pending.task_card.clone(), pending.session.clone()) {
            (true, true, ..) => RowEnd::View,
            (true, false, ..) => RowEnd::Reply { draft: pending.kind == PendingKind::Promised },
            (false, true, Some(card), _) => RowEnd::Start(card),
            (false, false, _, Some(session)) if pending.kind == PendingKind::Hangar && !session.is_empty() => RowEnd::Session(session),
            _ => RowEnd::Nothing,
        },
    }
}

/// As pendências de `ids` que já foram lidas, sem repetir, agrupadas na ordem do resumo; grupo vazio não aparece.
pub(super) fn grouped<'a>(ids: &[String], all: &'a HashMap<String, Pending>) -> Vec<(&'static str, Vec<&'a Pending>)> {
    let list = listed(ids, all);
    SECTIONS.into_iter().map(|name| (name, list.iter().copied().filter(|p| section(p) == name).collect::<Vec<_>>()))
        .filter(|(_, group)| !group.is_empty()).collect()
}

/// As pendências de `ids` que já foram lidas, na ordem da mensagem e sem repetir.
pub(super) fn listed<'a>(ids: &[String], all: &'a HashMap<String, Pending>) -> Vec<&'a Pending> {
    let mut seen = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).filter_map(|id| all.get(id)).collect()
}

/// Desde quando a entrega está atrasada: "era para ontem" com dia combinado, "há 3 dias" sem ele.
pub(super) fn owed_when(pending: &Pending, today: chrono::NaiveDate) -> Option<String> {
    let owed = pending.owed.as_ref()?;
    if let Some(due) = owed.due.as_deref().and_then(|due| due.parse::<chrono::NaiveDate>().ok()) {
        if (today - due).num_days() == 1 { return Some(tr_shared("assistant_owed_due_yesterday", &[])); }
        let date = due.format(if crate::i18n::english() { "%m/%d" } else { "%d/%m" }).to_string();
        return Some(tr_shared("assistant_owed_due", &[("date", &date)]));
    }
    let at = chrono::DateTime::parse_from_rfc3339(&pending.at).ok()?.with_timezone(&chrono::Local).date_naive();
    match (today - at).num_days() {
        ..=1 => Some(tr_shared("assistant_owed_days_one", &[])),
        n => Some(tr_shared("assistant_owed_days_many", &[("count", &n.to_string())])),
    }
}

/// Os ids das pendências que as mensagens mostram, sem repetir.
pub(super) fn shown_ids(list: &[Message]) -> Vec<String> {
    let mut seen = HashSet::new();
    list.iter().flat_map(|m| m.pendings.iter()).filter(|id| seen.insert(id.as_str())).cloned().collect()
}

/// "Deixei de fora 9 mensagens: 6 de bots, 2 só para saber, 1 que você dispensou."
pub(super) fn filtered_line(list: &[Filtered]) -> String {
    let reasons = [(FilteredReason::Bot, "bot"), (FilteredReason::Fyi, "fyi"), (FilteredReason::Dismissed, "dismissed"), (FilteredReason::Other, "other")]
        .into_iter().filter_map(|(reason, key)| {
            let n = list.iter().filter(|f| f.reason == reason).count();
            (n > 0).then(|| tr(&format!("assistant_pending_filtered_{key}")).replace("{n}", &n.to_string()))
        }).collect::<Vec<_>>().join(", ");
    if list.len() == 1 { tr("assistant_pending_filtered_one").replace("{reasons}", &reasons) }
    else { tr("assistant_pending_filtered").replace("{n}", &list.len().to_string()).replace("{reasons}", &reasons) }
}

/// O que a linha "nada novo" acrescenta: as pendências que seguiam abertas no fim da rodada.
pub(super) fn quiet_open(n: Option<u32>) -> Option<String> {
    match n? {
        0 => None,
        1 => Some(tr("assistant_quiet_open_one")),
        n => Some(tr("assistant_quiet_open").replace("{n}", &n.to_string())),
    }
}

/// "há 2 d": quanto faz desde a última mensagem da outra pessoa.
pub(super) fn since(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at).ok()
        .map(|at| super::super::side::ago((chrono::Utc::now().timestamp() - at.timestamp()) as f64)).unwrap_or_default()
}


fn pill(id: SharedString, label: String, primary: bool) -> Button {
    let button = Button::new(id).xsmall().rounded(px(99.)).label(label);
    if primary { button.primary() } else { button.outline() }
}

/// O bloco "Responder" ou "Fazer numa sessão" do cartão da pendência.
fn option_block(title: String, body: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(6.)).p(px(10.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::inset())
        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .child(body)
}

fn actions_row() -> Div { div().flex().flex_wrap().justify_end().items_center().gap(px(6.)) }

pub(super) fn error_line(id: String, text: String) -> Stateful<Div> {
    div().id(SharedString::from(id)).role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(text)
}

/// A mensagem comum com pendências no mesmo cartão do resumo, sem o desenho.
pub(super) fn pending_frame(content: Div) -> Div {
    div().w_full().p(px(14.)).rounded(px(14.)).border_1().border_color(theme::ask_card_border()).bg(theme::ask_card_bg()).child(content)
}

impl Hangar {
    /// As pendências da mensagem: no resumo, por grupo com cabeçalho e contador; nas outras, em lista. A linha "Deixei de
    /// fora" vem no fim. Sem nada para mostrar, `None`.
    pub(super) fn render_assistant_pendings(&self, m: &Message, feed: &FeedCache, cx: &mut Context<Self>) -> Option<Div> {
        let all = &self.assistant.pendings;
        let any = !listed(&m.pendings, all).is_empty();
        if !any && m.filtered.is_empty() { return None; }
        let integrations = self.assistant_owner().and_then(|o| o.status.ready()).map(|s| s.integrations.as_slice()).unwrap_or_default();
        let mut column = div().flex().flex_col();
        if m.summary {
            for (name, group) in grouped(&m.pendings, all) {
                let label = tr_shared(&format!("assistant_pending_section_{name}"), &[]);
                column = column.child(div().mt(px(10.)).flex().items_center().gap(px(6.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::faint()).child(label.to_uppercase())
                    .child(div().px(px(7.)).rounded_full().bg(theme::hover()).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(group.len().to_string())));
                for pending in group { column = column.child(self.render_pending(&m.id, pending, integrations, feed, cx)); }
            }
        } else {
            for pending in listed(&m.pendings, all) { column = column.child(self.render_pending(&m.id, pending, integrations, feed, cx)); }
        }
        if !m.filtered.is_empty() { column = column.child(self.render_filtered(m, cx)); }
        Some(column)
    }

    /// Uma linha: bolinha, título (abre o cartão), a ação ou o estado à direita e o motivo embaixo.
    fn render_pending(&self, message: &str, pending: &Pending, integrations: &[Integration], feed: &FeedCache, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("{message}#p:{}", pending.id);
        let state = pending.state;
        let usable = |id: &Option<String>| id.as_deref().and_then(|id| feed.card(id)).is_some_and(card_open);
        let started = pending.task_card.as_deref().and_then(|id| feed.card(id))
            .filter(|card| card.state == CardState::Started).and_then(|card| card.session.clone()).filter(|s| !s.is_empty());
        let end = row_end(pending, usable(&pending.reply_card), usable(&pending.task_card), started);
        let linked = matches!(state, PendingState::Open | PendingState::Snoozed);
        let expanded = linked && self.assistant.cited_open.contains(&key);
        let toggle = |key: &str| { let key = key.to_owned(); cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.toggle_pending(key.clone(), cx)) };
        let title = if linked {
            Press::new(SharedString::from(format!("assistant-pending-title-{key}"))).flex_1().min_w_0().flex().justify_start().text_left()
                .rounded(px(4.)).cursor_pointer().focus_visible(|s| s.bg(theme::hover()))
                .accessibility_label(pending.title.clone())
                .child(div().min_w_0().text_color(theme::link()).underline().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(pending.title.clone()))
                .on_click(toggle(&key)).into_any_element()
        } else {
            div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(pending.title.clone()).into_any_element()
        };
        let id = |what: &str| SharedString::from(format!("assistant-pending-{what}-{key}"));
        let end: Option<AnyElement> = match end {
            RowEnd::View => Some(pill(id("view"), tr("assistant_pending_view"), true).selected(expanded).on_click(toggle(&key)).into_any_element()),
            RowEnd::Reply { draft } => Some(pill(id("reply"), tr(if draft { "assistant_pending_draft" } else { "assistant_pending_reply" }), false)
                .selected(expanded).on_click(toggle(&key)).into_any_element()),
            RowEnd::Charge => Some(pill(id("charge"), tr_shared("assistant_owed_charge", &[]), true).selected(expanded).on_click(toggle(&key)).into_any_element()),
            RowEnd::Start(card) => {
                let busy = self.assistant.busy.contains(&card);
                let send = feed.card(&card).is_some_and(|c| self.suggestion_sends(c));
                Some(pill(id("start"), if send { tr_shared("assistant_suggest_send", &[]) } else { tr("assistant_start") }, false).loading(busy).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.suggestion_go(&card, window, cx))).into_any_element())
            }
            RowEnd::Session(session) => Some(pill(id("session"), tr("assistant_open_session"), false)
                .on_click(cx.listener(move |this, _, window, cx| this.open_pending_session(&session, window, cx))).into_any_element()),
            RowEnd::State { text, done } => Some(div().flex_shrink_0().max_w(relative(0.42)).text_right().text_size(px(12.))
                .text_color(if done { theme::success_text() } else { theme::faint() }).whitespace_normal().child(text).into_any_element()),
            RowEnd::Nothing => None,
        };
        let why = match state {
            PendingState::Resolved => pending.resolved_reason.clone().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| pending.why.clone()),
            _ => pending.why.clone(),
        };
        let row = div().flex().items_center().gap(px(8.)).min_h(px(36.))
            .child(div().size(px(5.)).mx(px(4.)).flex_shrink_0().rounded_full().bg(theme::faint()))
            .child(title)
            .children(end);
        div().flex().flex_col()
            .child(row)
            .when(!why.trim().is_empty(), |el| el.child(div().pl(px(17.)).text_size(px(12.5)).text_color(theme::faint()).whitespace_normal().child(why)))
            .when(expanded, |el| el.child(div().pt(px(8.)).pb(px(4.)).child(self.render_pending_card(&key, pending, integrations, feed, cx))))
            .into_any_element()
    }

    /// O cartão aberto da pendência: de onde veio, a citação, o rascunho, a tarefa e Dispensar/Lembrar amanhã.
    fn render_pending_card(&self, key: &str, pending: &Pending, integrations: &[Integration], feed: &FeedCache, cx: &mut Context<Self>) -> Div {
        let state = pending.state;
        let source = source_name(&pending.source, integrations);
        let when = since(&pending.at);
        let tag = match pending.who.as_deref().filter(|w| !w.trim().is_empty()) {
            Some(who) => tr("assistant_pending_tag_who").replace("{source}", source).replace("{who}", who).replace("{when}", &when),
            None => tr("assistant_pending_tag").replace("{source}", source).replace("{when}", &when),
        };
        let quote = pending.quote.as_deref().filter(|q| !q.trim().is_empty()).map(|quote| div().pl(px(10.)).py(px(2.)).border_l_2().border_color(theme::border_strong())
            .flex().flex_col().gap(px(2.))
            .child(div().text_size(px(13.)).text_color(theme::text()).whitespace_normal().child(quote.to_owned()))
            .when(pending.kind == PendingKind::Waiting && pending.owed.is_none(), |el| el.child(div().text_size(px(11.)).text_color(theme::faint()).child(tr("assistant_pending_last_not_yours")))));
        let reply = pending.reply_card.as_deref().and_then(|id| feed.card(id)).map(|card| self.render_pending_reply(card, true, cx));
        let task = pending.task_card.as_deref().and_then(|id| feed.card(id)).map(|card| self.render_pending_task("assistant-pending-task", card, cx));
        let busy_key = format!("pending:{}", pending.id);
        let busy = self.assistant.busy.contains(&busy_key);
        let id = |what: &str| SharedString::from(format!("assistant-pending-{what}-{key}"));
        let menu_open = self.assistant.pending_menu.as_deref() == Some(key);
        let bottom = (state == PendingState::Open).then(|| {
            let (menu_key, snooze) = (key.to_owned(), pending.id.clone());
            let dismiss = Button::new(id("dismiss")).xsmall().ghost().rounded(px(99.)).label(tr("assistant_pending_dismiss")).selected(menu_open).disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.assistant.pending_menu = if this.assistant.pending_menu.as_deref() == Some(menu_key.as_str()) { None } else { Some(menu_key.clone()) };
                    cx.notify();
                }));
            let remind = Button::new(id("remind")).xsmall().ghost().rounded(px(99.)).label(tr("assistant_pending_remind")).loading(busy).disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.assistant_pending_action(snooze.clone(), "snooze", Some(json!({ "until": "tomorrow" })), cx)));
            let arrived = pending.owed.is_some().then(|| {
                let target = pending.id.clone();
                Button::new(id("arrived")).xsmall().ghost().rounded(px(99.)).label(tr_shared("assistant_owed_arrived", &[])).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.assistant_pending_action(target.clone(), "resolve", None, cx)))
            });
            actions_row().children(arrived).child(dismiss).child(remind)
        });
        let menu = (menu_open && state == PendingState::Open).then(|| {
            let item = |what: &'static str, label: &str, hint: &str, action: &'static str, body: Option<Value>| {
                let pending = pending.id.clone();
                Press::new(id(what)).w_full().flex().flex_col().items_start().px(px(9.)).py(px(7.)).rounded(px(7.)).cursor_pointer()
                    .hover(|s| s.bg(theme::hover())).focus_visible(|s| s.bg(theme::hover())).disabled(busy)
                    .accessibility_label(tr(label))
                    .child(div().text_size(px(13.)).text_color(theme::text()).child(tr(label)))
                    .child(div().text_size(px(11.)).text_color(theme::faint()).whitespace_normal().child(tr(hint)))
                    .on_click(cx.listener(move |this, _, _, cx| this.assistant_pending_action(pending.clone(), action, body.clone(), cx)))
            };
            div().flex().flex_col().gap(px(2.)).p(px(4.)).rounded(px(10.)).border_1().border_color(theme::border_strong()).bg(theme::elevated())
                // Na entrega, o "Já veio" fora do menu é esta mesma ação.
                .when(pending.owed.is_none(), |menu| menu.child(item("done", "assistant_pending_done", "assistant_pending_done_hint", "resolve", None)))
                .child(item("later", "assistant_pending_later", "assistant_pending_later_hint", "snooze", Some(json!({ "until": "week" }))))
                .child(item("mute", "assistant_pending_mute", "assistant_pending_mute_hint", "mute", None))
        });
        let error = self.assistant.card_errors.get(&busy_key).cloned().map(|e| error_line(format!("assistant-pending-error-{key}"), e));
        div().flex().flex_col().gap(px(8.)).p(px(12.)).rounded(px(14.)).border_1().border_color(theme::border_strong()).bg(theme::ask_card_bg())
            .child(div().text_size(px(11.)).text_color(theme::muted()).whitespace_normal().child(tag))
            .children(quote)
            .children(reply)
            .children(task)
            .children(bottom)
            .children(menu)
            .children(error)
    }

    /// "Responder": o rascunho do cartão de ação, com Editar (vira campo e Salvar) e, com `send`, Enviar; cartão já usado
    /// mostra o estado dele.
    pub(super) fn render_pending_reply(&self, card: &Card, send: bool, cx: &mut Context<Self>) -> Div {
        let CardBody::Action { preview, arguments, .. } = &card.body else { return div() };
        let editable = editable_field(arguments).is_some();
        let busy = self.assistant.busy.contains(&card.id);
        let editing = self.assistant.reply_edit.as_ref().filter(|(id, _)| *id == card.id).map(|(_, input)| input.clone());
        let id = |what: &str| SharedString::from(format!("assistant-pending-{what}-{}", card.id));
        let draft = draft_box(editing.as_ref(), preview, tr("assistant_pending_reply_title"), false);
        let actions = if card_open(card) {
            let (edit, approve) = (card.id.clone(), card.id.clone());
            let row = match editing {
                Some(_) => actions_row().child(page_off(page_button(pill(id("save"), tr("assistant_pending_edit_save"), true), Weight::Full, cx), busy).loading(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.save_reply_edit(edit.clone(), cx)))),
                None => actions_row()
                    .when(editable, |row| row.child(page_off(page_button(Button::new(id("edit")).xsmall().ghost().rounded(px(99.)).label(tr("assistant_pending_edit")), Weight::Quiet, cx), busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.start_reply_edit(edit.clone(), window, cx)))))
                    .when(send, |row| row.child(page_off(page_button(pill(id("send"), tr("assistant_pending_send"), true), Weight::Full, cx), busy).loading(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(approve.clone(), "approve", cx))))),
            };
            Some(row)
        } else { None };
        let state = state_text(card).map(|text| div().text_xs().text_color(match card.state {
            CardState::Failed | CardState::Open => theme::danger_text(), CardState::Uncertain => theme::warning(), _ => theme::muted() }).whitespace_normal().child(text));
        let error = self.assistant.card_errors.get(&card.id).cloned().map(|e| error_line(format!("assistant-pending-card-error-{}", card.id), e));
        option_block(tr("assistant_pending_reply_title"), div().flex().flex_col().gap(px(6.)).child(draft).children(actions).children(state).children(error))
    }

    /// "Fazer numa sessão": a mesma frase do cartão de sugestão, com o Iniciar (ou Mandar) direto; aberta, só leitura.
    pub(super) fn render_pending_task(&self, place: &str, card: &Card, cx: &mut Context<Self>) -> Div {
        if !matches!(card.body, CardBody::Task { .. }) || self.suggestion_gone(card) { return div() }
        option_block(tr("assistant_pending_task_title"), self.render_suggestion_launch(&format!("{place}-{}", card.id), card, &self.suggestion_machines(), false, false, cx))
    }

    /// "Deixei de fora …" com Ver/Esconder, que lista os títulos.
    fn render_filtered(&self, m: &Message, cx: &mut Context<Self>) -> Div {
        let open = self.assistant.filtered_open.contains(&m.id);
        let id = m.id.clone();
        let toggle = Press::new(SharedString::from(format!("assistant-filtered-{}", m.id))).rounded(px(4.)).cursor_pointer()
            .focus_visible(|s| s.bg(theme::hover()))
            .child(div().text_color(theme::muted()).underline().child(tr(if open { "assistant_pending_filtered_hide" } else { "assistant_pending_filtered_show" })))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.assistant.filtered_open.remove(&id) { this.assistant.filtered_open.insert(id.clone()); }
                cx.notify();
            }));
        div().mt(px(8.)).pt(px(8.)).border_t_1().border_color(theme::border()).flex().flex_col().gap(px(4.)).text_size(px(12.)).text_color(theme::faint())
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).child(div().whitespace_normal().child(filtered_line(&m.filtered))).child(toggle))
            .when(open, |el| el.children(m.filtered.iter().map(|f| div().pl(px(8.)).whitespace_normal().child(format!("· {}", f.title)))))
    }

    fn toggle_pending(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.assistant.cited_open.remove(&key) { self.assistant.cited_open.insert(key); }
        cx.notify();
    }

    /// A sessão da pendência do Hangar, como o "Abrir sessão" do cartão.
    /// `servidor::nome` acha a máquina pelo identificador dela, como o membro do grupo; só o nome é da dona.
    pub(in crate::app) fn open_pending_session(&mut self, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.assistant_session_home(session) {
            Some((server, name)) => self.open_assistant_session_on(server, name, window, cx),
            None => window.push_notification(Notification::warning(tr("search_session_gone").replace("{name}", session)), cx),
        }
    }

    /// A máquina e o nome de uma sessão citada pelo Assistente; `None` é máquina que este app não conhece.
    pub(in crate::app) fn assistant_session_home(&self, session: &str) -> Option<(String, String)> {
        let Some((id, name)) = session.split_once("::") else {
            return Some((self.assistant.owner.clone().unwrap_or_else(|| self.active_key()), session.to_owned()));
        };
        let ids = self.identities();
        let server = self.group_machines().into_iter().find(|key| super::super::grouping::identity_of(key, &ids) == Some(id))?;
        Some((server, name.to_owned()))
    }

    /// Guarda as pendências lidas, no estado que vieram.
    pub(super) fn absorb_pendings(&mut self, list: Vec<Pending>) {
        self.assistant.inbox.absorb(&list);
        for pending in list { self.assistant.pendings.insert(pending.id.clone(), pending); }
        // O cache da conversa guarda a pendência de cada cartão de tarefa.
        self.assistant.feed = None;
    }

    /// Com a página aberta, relê as mostradas se a versão do evento passou da lida. A primeira versão só marca: as
    /// pendências acabaram de vir com as mensagens.
    pub(super) fn sync_assistant_pendings(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.assistant;
        if !a.open || a.pendings_rev.is_none() || a.pendings_read_rev == a.pendings_rev { return; }
        a.pendings_read_rev = a.pendings_rev;
        self.reload_assistant_pendings(cx);
    }

    /// Relê as pendências que as mensagens carregadas mostram: o estado delas muda sem mensagem nova.
    pub(super) fn reload_assistant_pendings(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_api() else { return };
        // Dispensada não volta: não precisa ser relida.
        let pendings = &self.assistant.pendings;
        let ids: Vec<String> = self.assistant.messages.ok().map(|list| shown_ids(list)).unwrap_or_default().into_iter()
            .filter(|id| pendings.get(id).is_none_or(|p| p.state != PendingState::Dismissed)).collect();
        if ids.is_empty() { return; }
        self.assistant.pendings_seq += 1;
        let seq = self.assistant.pendings_seq;
        // Em lotes: a URL não cresce sem fim e o servidor recusa pedido grande demais.
        let queries: Vec<String> = ids.chunks(PENDINGS_PER_READ).map(|chunk| chunk.join(",")).collect();
        run_no_window(&self.runtime, async move {
            let reads = queries.iter().map(|query| {
                let api = &api;
                async move { api.server_read(&["assistant", "pendings"], &[("ids", query.as_str())], TIMEOUT).await }
            });
            futures::future::join_all(reads).await.into_iter().collect::<Result<Vec<Value>, Failure>>()
        }, cx, move |this: &mut Self, result, cx| {
            if this.assistant.pendings_seq != seq { return; }
            let parsed = result.map(|values| values.iter().map(parse_pendings).collect::<Result<Vec<_>, _>>());
            match parsed {
                Ok(Ok(lists)) => this.absorb_pendings(lists.into_iter().flatten().collect()),
                // Servidor anterior às pendências, sem a rota: nada a reler.
                Err(error) if error.status == Some(404) && error.code.is_none() => {}
                Err(error) => this.assistant.notice = Some(Self::assistant_failure(&error).into()),
                Ok(Err(error)) => this.assistant.notice = Some(error.into()),
            }
            cx.notify();
        });
    }

    /// Já resolvi, Não é prioridade, Não me avise disso e Lembrar amanhã: a resposta é a pendência como ficou.
    pub(super) fn assistant_pending_action(&mut self, id: String, action: &'static str, body: Option<Value>, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_api() else { return };
        let key = format!("pending:{id}");
        if !self.assistant.busy.insert(key.clone()) { return; }
        self.assistant.card_errors.remove(&key);
        let decided = self.known_pending(|p| p.id == id).and_then(|p| self.decision(p));
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["assistant", "pendings", &id, action], body, TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                this.assistant.busy.remove(&key);
                match result {
                    Ok(value) => {
                        this.assistant.pending_menu = None;
                        // A releitura em voo é anterior a esta resposta.
                        this.assistant.pendings_seq += 1;
                        match serde_json::from_value::<Pending>(value) {
                            Ok(pending) => {
                                if let Some(decided) = decided.filter(|_| pending.state != PendingState::Open) { this.assistant.inbox.decisions.add(decided); }
                                this.absorb_pendings(vec![pending]);
                            }
                            Err(_) => { this.assistant.card_errors.insert(key, tr("assistant_pending_action_failed").replace("{erro}", &tr("invalid_response"))); }
                        }
                    }
                    // O evento traz o estado novo, se a ação entrou apesar do erro.
                    Err(error) => {
                        this.assistant.card_errors.insert(key, tr("assistant_pending_action_failed").replace("{erro}", &Self::assistant_failure(&error)));
                    }
                }
                cx.notify();
            });
    }

    /// Editar: o rascunho vira campo de texto com o argumento que o servidor troca (a prévia é só para ler).
    pub(super) fn start_reply_edit(&mut self, card: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(CardBody::Action { arguments, .. }) = self.assistant_card(&card).map(|c| &c.body) else { return };
        let Some(text) = editable_field(arguments).and_then(|key| arguments[key].as_str()).map(str::to_owned) else { return };
        let title = arguments.get("titulo").and_then(Value::as_str).map(str::to_owned);
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 10));
        input.update(cx, |input, cx| { input.set_value(text, window, cx); input.focus(window, cx); });
        self.assistant.reply_title = title.map(|title| {
            let field = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx));
            field.update(cx, |field, cx| field.set_value(title, window, cx));
            field
        });
        self.assistant.reply_edit = Some((card, input));
        cx.notify();
    }

    /// Salvar: o servidor troca o texto do cartão e refaz a prévia; a resposta é o cartão novo.
    pub(super) fn save_reply_edit(&mut self, card: String, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.reply_edit.as_ref().filter(|(id, _)| *id == card).map(|(_, input)| input.clone()) else { return };
        let text = input.read(cx).value().trim().to_owned();
        let title = self.assistant.reply_title.as_ref().map(|field| field.read(cx).value().trim().to_owned());
        let Some(api) = self.assistant_api() else { return };
        if text.is_empty() || title.as_ref().is_some_and(String::is_empty) || !self.assistant.busy.insert(card.clone()) { return; }
        // Só o cartão com título manda o campo: a máquina antiga recusa o que não conhece.
        let body = match title { Some(title) => json!({ "text": text, "title": title }), None => json!({ "text": text }) };
        self.assistant.card_errors.remove(&card);
        let id = card.clone();
        run_no_window(&self.runtime, async move {
            api.server_send(reqwest::Method::POST, &["assistant", "cards", &id, "edit"], Some(body), TIMEOUT).await
        }, cx, move |this: &mut Self, result, cx| {
            this.assistant.busy.remove(&card);
            let done = |this: &mut Self| if this.assistant.reply_edit.as_ref().is_some_and(|(id, _)| *id == card) { this.assistant.reply_edit = None; };
            match result {
                Ok(value) => match serde_json::from_value::<Card>(value) {
                    Ok(updated) => { this.assistant_replace_card(updated); done(this); }
                    Err(_) => { done(this); this.load_assistant_messages(cx); }
                },
                Err(error) if error.code.as_deref() == Some("assistant_card_not_open") => { done(this); this.load_assistant_messages(cx); }
                Err(error) => { this.assistant.card_errors.insert(card.clone(), Self::assistant_failure(&error)); }
            }
            cx.notify();
        });
    }
}

/// O texto que o dono pode mudar no cartão de ação; `None` quando ele não tem campo de texto.
pub(super) fn card_draft(card: &Card) -> Option<&str> {
    let CardBody::Action { arguments, .. } = &card.body else { return None };
    arguments[editable_field(arguments)?].as_str()
}

/// A mensagem pronta: o campo, quando o dono a edita, ou a prévia.
pub(super) fn draft_box(input: Option<&Entity<TextareaState>>, preview: &str, label: String, disabled: bool) -> Div {
    let field = div().p(px(8.)).rounded(px(8.)).text_size(px(13.)).text_color(theme::text());
    match input {
        Some(input) => field.bg(theme::elevated()).border_1().border_color(theme::border_strong())
            .child(page_field(Textarea::new(input).appearance(false).disabled(disabled).aria_label(label))),
        None => field.bg(theme::hover()).whitespace_normal().child(preview.to_owned()),
    }
}

/// As pendências de uma resposta (`messages` ou `pendings`): sem o campo (servidor antigo), nenhuma.
pub(super) fn parse_pendings(value: &Value) -> Result<Vec<Pending>, String> {
    match value.get("pendings") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(list) => Vec::<Pending>::deserialize(list).map_err(|error| {
            crate::log_line(&format!("assistant: pendings unreadable: {error}"));
            tr("invalid_response")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Filtered, FilteredReason, HashMap, Pending, PendingKind, PendingState, RowEnd, day_time, filtered_line, grouped, parse_pendings, quiet_open,
        owed_when, row_end, tr, tr_shared};
    use hangar_api::assistant::Owed;
    use serde_json::json;

    fn pending(id: &str, kind: PendingKind, state: PendingState) -> Pending {
        Pending { id: id.into(), key: format!("k-{id}"), kind, source: "slack".into(), who: None, title: id.into(), why: String::new(), quote: None,
            link: None, at: "2026-12-15T14:00:00Z".into(), state, session: None, reply_card: None, task_card: None, snooze_until: None,
            resolved_reason: None, resolved_by_card: None, resolved_from: None, ask: None, stale: None, owed: None, created_at: "2026-12-15T14:00:00Z".into(), updated_at: "2026-12-15T14:00:00Z".into() }
    }

    fn owed(id: &str, due: Option<&str>) -> Pending {
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap();
        Pending { owed: Some(Owed { due: due.map(str::to_owned), held: false }), at: at.to_rfc3339(), ..pending(id, PendingKind::Waiting, PendingState::Open) }
    }

    #[test]
    fn assistant_owed_row_says_how_late_and_charges_only_with_a_draft() {
        let today = "2026-12-20".parse().unwrap();
        assert_eq!(owed_when(&owed("a", Some("2026-12-19")), today), Some(tr_shared("assistant_owed_due_yesterday", &[])));
        assert!(owed_when(&owed("a", Some("2026-12-10")), today).unwrap().contains("10"));
        assert_eq!(owed_when(&owed("a", None), today), Some(tr_shared("assistant_owed_days_many", &[("count", "5")])));
        assert_eq!(owed_when(&pending("a", PendingKind::Waiting, PendingState::Open), today), None);
        assert_eq!(row_end(&owed("a", None), true, true, None), RowEnd::Charge);
        assert_eq!(row_end(&owed("a", None), false, true, None), RowEnd::Nothing);
    }

    #[test]
    fn assistant_pendings_group_in_the_summary_order() {
        let all: HashMap<String, Pending> = [pending("h", PendingKind::Hangar, PendingState::Open), pending("w1", PendingKind::Waiting, PendingState::Open),
            pending("p", PendingKind::Promised, PendingState::Open), owed("o", None), pending("w2", PendingKind::Waiting, PendingState::Working)]
            .into_iter().map(|p| (p.id.clone(), p)).collect();
        let ids: Vec<String> = ["h", "o", "w1", "sumiu", "p", "w2", "w1"].map(String::from).to_vec();
        let shape: Vec<(&str, Vec<&str>)> = grouped(&ids, &all).into_iter().map(|(k, g)| (k, g.iter().map(|p| p.id.as_str()).collect())).collect();
        assert_eq!(shape, vec![("waiting", vec!["w1", "w2"]), ("promised", vec!["p"]), ("owed", vec!["o"]), ("hangar", vec!["h"])],
            "a não lida fica de fora e a repetida aparece uma vez");
    }

    #[test]
    fn assistant_pending_row_end_follows_cards_and_state() {
        let mut p = pending("a", PendingKind::Waiting, PendingState::Open);
        p.task_card = Some("t".into());
        assert_eq!(row_end(&p, true, true, None), RowEnd::View);
        assert_eq!(row_end(&p, true, false, None), RowEnd::Reply { draft: false });
        assert_eq!(row_end(&p, false, true, None), RowEnd::Start("t".into()));
        p.kind = PendingKind::Promised;
        assert_eq!(row_end(&p, true, false, None), RowEnd::Reply { draft: true }, "promessa: Rascunhar");
        let mut h = pending("h", PendingKind::Hangar, PendingState::Open);
        h.session = Some("casa::filtro-datas".into());
        assert_eq!(row_end(&h, false, false, None), RowEnd::Session("casa::filtro-datas".into()));
        h.state = PendingState::Working;
        assert_eq!(row_end(&h, false, false, None), RowEnd::State { text: tr("assistant_pending_working"), done: true });
        assert_eq!(row_end(&h, false, false, Some("video-yuri".into())), RowEnd::Session("video-yuri".into()), "a tarefa iniciada leva à sessão");
        h.state = PendingState::Dismissed;
        assert_eq!(row_end(&h, false, false, None), RowEnd::State { text: tr("assistant_pending_dismissed"), done: false });
        assert_eq!(row_end(&pending("x", PendingKind::Waiting, PendingState::Open), false, false, None), RowEnd::Nothing);
    }

    #[test]
    fn assistant_snooze_time_says_tomorrow() {
        use chrono::TimeZone;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).expect("dia");
        let at = |d, h| chrono::Local.with_ymd_and_hms(2026, 12, d, h, 0, 0).single().expect("hora").to_rfc3339();
        assert_eq!(day_time(&at(16, 14), today), Some("14:00".into()));
        assert_eq!(day_time(&at(17, 9), today), Some(tr("assistant_pending_when_tomorrow").replace("{time}", "09:00")));
        assert_eq!(day_time(&at(15, 18), today), Some(tr("assistant_pending_when_yesterday").replace("{time}", "18:00")));
        assert_eq!(day_time("x", today), None);
    }

    #[test]
    fn assistant_filtered_line_counts_each_reason() {
        let item = |reason| Filtered { title: "x".into(), reason };
        let list = [item(FilteredReason::Bot), item(FilteredReason::Fyi), item(FilteredReason::Bot)];
        let reasons = format!("{}, {}", tr("assistant_pending_filtered_bot").replace("{n}", "2"), tr("assistant_pending_filtered_fyi").replace("{n}", "1"));
        assert_eq!(filtered_line(&list), tr("assistant_pending_filtered").replace("{n}", "3").replace("{reasons}", &reasons));
        assert_eq!(filtered_line(&[item(FilteredReason::Dismissed)]),
            tr("assistant_pending_filtered_one").replace("{reasons}", &tr("assistant_pending_filtered_dismissed").replace("{n}", "1")));
    }

    #[test]
    fn assistant_quiet_line_names_the_open_pendings() {
        assert_eq!(quiet_open(None), None);
        assert_eq!(quiet_open(Some(0)), None);
        assert_eq!(quiet_open(Some(1)), Some(tr("assistant_quiet_open_one")));
        assert_eq!(quiet_open(Some(3)), Some(tr("assistant_quiet_open").replace("{n}", "3")));
    }

    #[test]
    fn assistant_pendings_parse_without_the_field_on_an_old_server() {
        assert_eq!(parse_pendings(&json!({ "messages": [] })), Ok(Vec::new()));
        assert!(parse_pendings(&json!({ "pendings": [{ "id": 1 }] })).is_err(), "corpo errado aparece como erro");
        let p = pending("a", PendingKind::Waiting, PendingState::Open);
        assert_eq!(parse_pendings(&json!({ "pendings": [p] })), Ok(vec![p]));
    }
}
