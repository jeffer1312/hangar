//! Painel de cartões abertos do Assistente: lista centralizada com seleção múltipla,
//! ignorar um / escolhidos / todos e Desfazer em lote.
use std::collections::HashSet;

use chrono::{DateTime, SecondsFormat, Utc};
use hangar_api::assistant::{Card, CardBody, CardState, OpenCardItem};
use serde_json::{Value, json};

use super::super::*;
use super::{Remote, TIMEOUT, hangar_preview_parts, when};
use crate::i18n::{tr, tr_shared};
use crate::theme;

/// Teto de cartões aceitos por pedido de lote no servidor (`hangar_assistant::BATCH_CARD_MAX`).
const BATCH_CARD_MAX: usize = 200;

/// Estado do painel de cartões abertos no Assistente.
#[derive(Default)]
pub(in crate::app) struct CardsInbox {
    pub open: bool,
    pub items: Remote<Vec<OpenCardItem>>,
    pub selected: HashSet<String>,
    pub busy: bool,
    pub error: Option<String>,
    pub undo: Option<CardsUndo>,
    pub scroll: ScrollHandle,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct CardsUndo {
    pub dismissal: String,
    pub ids: Vec<String>,
    pub count: usize,
    pub error: Option<String>,
}

impl CardsInbox {
    pub fn reset(&mut self) {
        self.open = false;
        self.items.reset();
        self.selected.clear();
        self.busy = false;
        self.error = None;
        self.undo = None;
    }

    pub fn prune_selected(&mut self) {
        let Some(Ok(list)) = &self.items.value else {
            self.selected.clear();
            return;
        };
        let live: HashSet<&str> = list.iter().map(|item| item.card.id.as_str()).collect();
        self.selected.retain(|id| live.contains(id.as_str()));
    }
}

/// Título e subtítulo curtos de um cartão aberto na lista.
pub(super) fn card_summary(card: &Card) -> (bool, String, Option<String>) {
    match &card.body {
        CardBody::Task { title, cwd, provider, .. } => {
            let mut sub = Vec::new();
            if let Some(p) = provider.as_deref().filter(|s| !s.is_empty()) {
                sub.push(super::super::create::provider_name(p).to_owned());
            }
            if let Some(c) = cwd.as_deref().filter(|s| !s.is_empty()) {
                let tail = c.replace('\\', "/");
                let folder = tail.rsplit('/').find(|s| !s.is_empty()).unwrap_or(c);
                sub.push(folder.to_owned());
            }
            let detail = (!sub.is_empty()).then(|| sub.join(" · "));
            (false, title.clone(), detail)
        }
        CardBody::Action { integration, tool, preview, .. } => {
            if integration == super::HANGAR_INTEGRATION
                && let Some((head, body)) = hangar_preview_parts(preview)
            {
                let snippet = body.and_then(|b| b.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned));
                return (true, head, snippet);
            }
            let first_line = preview.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned);
            (true, format!("{integration} · {tool}"), first_line)
        }
    }
}

/// Texto curto de vencimento restante para cartões de ação com `expires_at`.
pub(super) fn expires_hint(expires_at: Option<&str>, now: DateTime<Utc>) -> Option<String> {
    let deadline = DateTime::parse_from_rfc3339(expires_at?).ok()?.with_timezone(&Utc);
    let secs = (deadline - now).num_seconds();
    if secs <= 0 {
        return None;
    }
    let hours = secs / 3600;
    if hours <= 1 {
        Some(tr_shared("assistant_cards_inbox_expires_soon", &[]))
    } else {
        Some(tr_shared("assistant_cards_inbox_expires_hours", &[("hours", &hours.to_string())]))
    }
}

fn undo_label(count: usize) -> String {
    if count == 1 {
        tr_shared("assistant_cards_inbox_ignored_one", &[])
    } else {
        tr_shared("assistant_cards_inbox_ignored_many", &[("count", &count.to_string())])
    }
}

impl Hangar {
    /// Abre ou fecha a lista de cartões abertos do Assistente; ao abrir, carrega a lista do servidor.
    pub(super) fn toggle_assistant_cards_inbox(&mut self, cx: &mut Context<Self>) {
        if self.assistant.cards_inbox.open {
            self.assistant.cards_inbox.open = false;
            self.assistant.cards_inbox.selected.clear();
            cx.notify();
            return;
        }
        self.assistant.cards_inbox.open = true;
        self.assistant.cards_inbox.error = None;
        self.reload_inbox(false, cx);
        cx.notify();
    }

    pub(super) fn load_assistant_open_cards(&mut self, auto_refresh: bool, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        // Na prévia local (sem servidor), mantém os dados de amostra já carregados.
        if std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some() {
            return;
        }
        let seq = self.assistant.cards_inbox.items.start();
        let event_gen = self.assistant.cards_event_gen;
        run_no_window(
            &self.runtime,
            async move { api.server_send(reqwest::Method::GET, &["assistant", "cards"], None, TIMEOUT).await },
            cx,
            move |this: &mut Self, result, cx| {
                if this.assistant.owner.as_deref() != Some(owner.as_str()) {
                    return;
                }
                match result {
                    Ok(value) => {
                        let parsed = value
                            .get("cards")
                            .cloned()
                            .and_then(|v| serde_json::from_value::<Vec<OpenCardItem>>(v).ok());
                        match parsed {
                            Some(items) => {
                                // Aceita a lista se for do último GET, mas só aplica as contagens se nenhum evento SSE passou na frente.
                                if this.assistant.cards_inbox.items.finish(seq, Ok(items)) {
                                    if this.assistant.cards_event_gen == event_gen {
                                        if let Some(open) = value.get("open_cards").and_then(Value::as_u64) {
                                            this.assistant.open_cards.insert(owner.clone(), open as usize);
                                        }
                                        if let Some(unseen) = value.get("unseen_cards").and_then(Value::as_u64) {
                                            this.assistant.unseen_cards.insert(owner.clone(), Some(unseen as usize));
                                        }
                                    }
                                    this.assistant.cards_inbox.prune_selected();
                                }
                            }
                            None => {
                                if auto_refresh && this.assistant.cards_inbox.items.ok().is_some() {
                                    if this.assistant.cards_inbox.items.seq == seq {
                                        this.assistant.cards_inbox.items.loading = false;
                                    }
                                    eprintln!("[assistente] atualização automática de cartões devolveu payload inválido");
                                } else {
                                    this.assistant.cards_inbox.items.finish(seq, Err(tr("assistant_err_unavailable")));
                                }
                            }
                        }
                    }
                    Err(error) => {
                        if auto_refresh && this.assistant.cards_inbox.items.ok().is_some() {
                            if this.assistant.cards_inbox.items.seq == seq {
                                this.assistant.cards_inbox.items.loading = false;
                            }
                            eprintln!("[assistente] atualização automática de cartões falhou: {}", error.detail);
                        } else {
                            this.assistant.cards_inbox.items.finish(seq, Err(Self::assistant_failure(&error)));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    fn toggle_card_selection(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.assistant.cards_inbox.selected.remove(&id) {
            self.assistant.cards_inbox.selected.insert(id);
        }
        cx.notify();
    }

    fn toggle_select_all_cards(&mut self, cx: &mut Context<Self>) {
        let all: Vec<String> = self
            .loose_cards()
            .iter()
            .map(|item| item.card.id.clone())
            .collect();
        if all.is_empty() {
            return;
        }
        if self.assistant.cards_inbox.selected.len() >= all.len() {
            self.assistant.cards_inbox.selected.clear();
        } else {
            self.assistant.cards_inbox.selected = all.into_iter().collect();
        }
        cx.notify();
    }

    pub(super) fn dismiss_open_cards_batch(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() || self.assistant.cards_inbox.busy {
            return;
        }
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        self.assistant.cards_inbox.busy = true;
        self.assistant.cards_inbox.error = None;
        cx.notify();

        // Identidade gerada antes do envio: permite reconciliar e oferecer Desfazer mesmo se a resposta se perder.
        let dismissal = super::suggestion::new_dismissal();
        let requested_count = ids.len();
        let event_gen = self.assistant.cards_event_gen;
        run_no_window(
            &self.runtime,
            async move {
                let mut updated: Vec<Card> = Vec::new();
                let mut open_cards: Option<usize> = None;
                let mut unseen_cards: Option<usize> = None;
                let mut failed: Option<crate::api::Failure> = None;
                let mut reconciled_ids: Vec<String> = Vec::new();

                for chunk in ids.chunks(BATCH_CARD_MAX) {
                    let body = json!({ "ids": chunk, "reason": "later", "dismissal": dismissal });
                    match api.server_send(reqwest::Method::POST, &["assistant", "cards", "dismiss-batch"], Some(body), TIMEOUT).await {
                        Ok(value) => {
                            if let Some(cards) = value.get("cards").cloned().and_then(|v| serde_json::from_value::<Vec<Card>>(v).ok()) {
                                updated.extend(cards);
                            }
                            if let Some(open) = value.get("open_cards").and_then(Value::as_u64) {
                                open_cards = Some(open as usize);
                            }
                            if let Some(unseen) = value.get("unseen_cards").and_then(Value::as_u64) {
                                unseen_cards = Some(unseen as usize);
                            }
                        }
                        Err(error) => {
                            // Falha sem confirmação HTTP (rede/timeout): confirma pelo `dismissal` gravado nas mensagens
                            // (nunca pela simples ausência na lista de abertos, que pode vir de outro aparelho).
                            if error.uncertain || error.status.is_none() {
                                if let Ok(check) = api.server_send_query(reqwest::Method::GET, &["assistant", "messages"], &[("limit", "100")], None, TIMEOUT).await
                                    && let Some(msgs) = check.get("messages").cloned().and_then(|v| serde_json::from_value::<Vec<hangar_api::assistant::Message>>(v).ok())
                                {
                                    let wanted: HashSet<&str> = chunk.iter().map(String::as_str).collect();
                                    for card in msgs.into_iter().filter_map(|m| m.card) {
                                        if wanted.contains(card.id.as_str())
                                            && card.state == CardState::Hidden
                                            && card.dismissal.as_deref() == Some(dismissal.as_str())
                                        {
                                            reconciled_ids.push(card.id.clone());
                                            updated.push(card);
                                        }
                                    }
                                }
                            }
                            failed = Some(error);
                            break;
                        }
                    }
                }
                Ok((dismissal, updated, reconciled_ids, open_cards, unseen_cards, failed))
            },
            cx,
            move |this: &mut Self, result, cx| {
                this.assistant.cards_inbox.busy = false;
                let Ok((dismissal, updated, reconciled_ids, open_cards, unseen_cards, failed)) = result else {
                    return;
                };
                if this.assistant.owner.as_deref() != Some(owner.as_str()) {
                    return;
                }
                let mut undo_ids: Vec<String> = updated.iter().map(|c| c.id.clone()).collect();
                for card in updated {
                    this.assistant_replace_card(card);
                }
                for id in reconciled_ids {
                    if !undo_ids.contains(&id) {
                        undo_ids.push(id);
                    }
                }
                if this.assistant.cards_event_gen == event_gen {
                    if let Some(open) = open_cards {
                        this.assistant.open_cards.insert(owner.clone(), open);
                    }
                    if let Some(unseen) = unseen_cards {
                        this.assistant.unseen_cards.insert(owner.clone(), Some(unseen));
                    }
                }
                if let Some(Ok(list)) = this.assistant.cards_inbox.items.value.as_mut() {
                    let drop: HashSet<&str> = undo_ids.iter().map(String::as_str).collect();
                    list.retain(|item| !drop.contains(item.card.id.as_str()));
                }
                this.assistant.cards_inbox.prune_selected();
                if !undo_ids.is_empty() {
                    this.assistant.cards_inbox.undo = Some(CardsUndo {
                        dismissal,
                        count: undo_ids.len(),
                        ids: undo_ids.clone(),
                        error: None,
                    });
                }
                if let Some(error) = failed {
                    this.assistant.cards_inbox.error = Some(Self::assistant_failure(&error));
                    if this.assistant.cards_inbox.open {
                        this.load_assistant_open_cards(true, cx);
                    }
                } else if undo_ids.len() < requested_count && this.assistant.cards_inbox.open {
                    this.load_assistant_open_cards(true, cx);
                }
                cx.notify();
            },
        );
    }

    pub(super) fn restore_open_cards_batch(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.assistant.cards_inbox.undo.clone() else { return };
        if self.assistant.cards_inbox.busy {
            return;
        }
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        self.assistant.cards_inbox.busy = true;
        self.assistant.cards_inbox.error = None;
        if let Some(current) = self.assistant.cards_inbox.undo.as_mut() {
            current.error = None;
        }
        cx.notify();

        let event_gen = self.assistant.cards_event_gen;
        run_no_window(
            &self.runtime,
            async move {
                let mut restored: Vec<Card> = Vec::new();
                let mut remaining: Vec<String> = Vec::new();
                let mut open_cards: Option<usize> = None;
                let mut unseen_cards: Option<usize> = None;
                let mut failed: Option<crate::api::Failure> = None;

                for (idx, chunk) in undo.ids.chunks(BATCH_CARD_MAX).enumerate() {
                    let body = json!({ "ids": chunk, "dismissal": undo.dismissal });
                    match api.server_send(reqwest::Method::POST, &["assistant", "cards", "restore-batch"], Some(body), TIMEOUT).await {
                        Ok(value) => {
                            if let Some(cards) = value.get("cards").cloned().and_then(|v| serde_json::from_value::<Vec<Card>>(v).ok()) {
                                restored.extend(cards);
                            }
                            if let Some(open) = value.get("open_cards").and_then(Value::as_u64) {
                                open_cards = Some(open as usize);
                            }
                            if let Some(unseen) = value.get("unseen_cards").and_then(Value::as_u64) {
                                unseen_cards = Some(unseen as usize);
                            }
                        }
                        Err(error) => {
                            remaining.extend(undo.ids[idx * BATCH_CARD_MAX..].iter().cloned());
                            failed = Some(error);
                            break;
                        }
                    }
                }
                Ok((restored, remaining, open_cards, unseen_cards, failed))
            },
            cx,
            move |this: &mut Self, result, cx| {
                this.assistant.cards_inbox.busy = false;
                let Ok((restored, remaining, open_cards, unseen_cards, failed)) = result else {
                    return;
                };
                if this.assistant.owner.as_deref() != Some(owner.as_str()) {
                    return;
                }
                for card in restored {
                    this.assistant_replace_card(card);
                }
                if this.assistant.cards_event_gen == event_gen {
                    if let Some(open) = open_cards {
                        this.assistant.open_cards.insert(owner.clone(), open);
                    }
                    if let Some(unseen) = unseen_cards {
                        this.assistant.unseen_cards.insert(owner.clone(), Some(unseen));
                    }
                }
                match failed {
                    None => {
                        this.assistant.cards_inbox.undo = None;
                        if this.assistant.cards_inbox.open {
                            this.load_assistant_open_cards(true, cx);
                        }
                    }
                    Some(error) => {
                        let msg = Self::assistant_failure(&error);
                        this.assistant.cards_inbox.error = Some(msg.clone());
                        if let Some(current) = this.assistant.cards_inbox.undo.as_mut() {
                            if !remaining.is_empty() {
                                current.count = remaining.len();
                                current.ids = remaining;
                            }
                            current.error = Some(msg);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// Faixa de Desfazer do descarte em lote (visível no painel ou na base da conversa se o painel fechar).
    pub(super) fn render_cards_inbox_undo(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let undo = self.assistant.cards_inbox.undo.as_ref()?;
        let busy = self.assistant.cards_inbox.busy;
        Some(
            div()
                .id("assistant-cards-undo")
                .mx(px(12.))
                .my(px(8.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(theme::boxed())
                .border_1()
                .border_color(if undo.error.is_some() { theme::danger_text() } else { theme::border_strong() })
                .shadow_sm()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().text_xs().text_color(theme::text()).child(undo_label(undo.count)))
                        .child(
                            Button::new("assistant-cards-undo-btn")
                                .small()
                                .ghost()
                                .label(tr_shared("assistant_cards_inbox_undo", &[]))
                                .loading(busy)
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.restore_open_cards_batch(cx))),
                        )
                        .child(
                            chrome::icon_button("assistant-cards-undo-close", IconName::Close, tr("close"), cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.assistant.cards_inbox.undo = None;
                                    cx.notify();
                                })),
                        ),
                )
                .children(undo.error.as_ref().map(|err| {
                    div().text_xs().text_color(theme::danger_text()).whitespace_normal().child(err.clone())
                }))
                .into_any_element(),
        )
    }

    /// Selecionar todos e Ignorar selecionados, para os `total` cartões à vista.
    pub(super) fn render_cards_toolbar(&self, total: usize, cx: &mut Context<Self>) -> Div {
        let inbox = &self.assistant.cards_inbox;
        let selected_count = inbox.selected.len();
        let all_selected = selected_count >= total;
        let busy = inbox.busy;
        let selected_ids: Vec<String> = inbox.selected.iter().cloned().collect();
        div()
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Button::new("assistant-cards-select-all")
                    .small()
                    .ghost()
                    .label(tr_shared(
                        if all_selected { "assistant_cards_inbox_clear_selection" } else { "assistant_cards_inbox_select_all" },
                        &[],
                    ))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_select_all_cards(cx))),
            )
            .child(div().flex_1())
            .when(selected_count > 0, |el| {
                el.child(
                    Button::new("assistant-cards-ignore-selected")
                        .small()
                        .primary()
                        .label(tr_shared("assistant_cards_inbox_ignore_selected", &[("count", &selected_count.to_string())]))
                        .loading(busy)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss_open_cards_batch(selected_ids.clone(), cx))),
                )
            })
    }

    pub(super) fn render_cards_error(&self) -> Option<Div> {
        self.assistant.cards_inbox.error.as_ref().map(|msg| {
            div()
                .mx(px(12.))
                .mt(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(theme::danger_text().opacity(0.12))
                .text_xs()
                .text_color(theme::danger_text())
                .whitespace_normal()
                .child(msg.clone())
        })
    }

    /// A linha de um cartão aberto: seleção, tipo, texto e Ignorar.
    pub(super) fn render_open_card(&self, item: &OpenCardItem, now: DateTime<Utc>, cx: &mut Context<Self>) -> Stateful<Div> {
        let card_id = item.card.id.clone();
        let checked = self.assistant.cards_inbox.selected.contains(&card_id);
        let (is_action, title, detail) = card_summary(&item.card);
        let kind_label = tr_shared(
            if is_action { "assistant_cards_inbox_type_action" } else { "assistant_cards_inbox_type_task" },
            &[],
        );
        let exp = expires_hint(item.card.expires_at.as_deref(), now);
        let toggle_id = card_id.clone();
        let ignore_id = card_id.clone();

        div()
            .id(SharedString::from(format!("inbox-card-{card_id}")))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(10.))
            .bg(if checked { theme::accent_dim() } else { theme::boxed() })
            .border_1()
            .border_color(if checked { theme::accent().opacity(0.45) } else { theme::border() })
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .id(SharedString::from(format!("inbox-check-{card_id}")))
                    .mt(px(2.))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded(px(5.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if checked { theme::accent() } else { theme::border_strong() })
                    .bg(if checked { theme::accent() } else { transparent_black() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(checked, |el| el.child(chrome::small_icon(IconName::Check, 12., theme::on_accent())))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_card_selection(toggle_id.clone(), cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(if is_action { theme::warning().opacity(0.14) } else { theme::inset() })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_action { theme::warning() } else { theme::muted() })
                                    .child(kind_label),
                            )
                            .child(div().text_size(px(11.)).text_color(theme::faint()).child(when(&item.at)))
                            .children(exp.map(|text| {
                                div().text_size(px(10.5)).text_color(theme::faint()).child(format!("· {text}"))
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .whitespace_normal()
                            .child(title),
                    )
                    .children(detail.map(|line| {
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .truncate()
                            .child(line)
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("inbox-ignore-{card_id}")))
                    .small()
                    .ghost()
                    .label(tr_shared("assistant_cards_inbox_ignore_one", &[]))
                    .disabled(self.assistant.cards_inbox.busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.dismiss_open_cards_batch(vec![ignore_id.clone()], cx))),
            )
    }

    /// Painel lateral direito de cartões abertos (4 estados: carregando, erro, vazio e lista com seleção + lote).
    pub(super) fn render_assistant_cards_drawer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.assistant.cards_inbox.open {
            return None;
        }
        if self.assistant_supports_inbox() {
            return Some(self.render_inbox_drawer(window, cx));
        }
        let inbox = &self.assistant.cards_inbox;
        let open_count = inbox.items.ok().map(|l| l.len()).unwrap_or_else(|| self.assistant_open_cards());
        let all_ids: Vec<String> = inbox.items.ok().map(|l| l.iter().map(|i| i.card.id.clone()).collect()).unwrap_or_default();
        let busy = inbox.busy;
        let now = Utc::now();

        let ignore_all_header = all_ids.clone();
        let header = div()
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(chrome::small_icon(IconName::Lightbulb, 15., theme::accent_text()))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("assistant_cards_inbox_title", &[])))
            .when(open_count > 0, |el| {
                el.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(theme::accent_dim())
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_text())
                        .child(open_count.to_string()),
                )
            })
            .child(div().flex_1())
            .when(!ignore_all_header.is_empty(), |el| {
                el.child(
                    Button::new("assistant-cards-ignore-all")
                        .small()
                        .ghost()
                        .label(tr_shared("assistant_cards_inbox_ignore_all", &[]))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss_open_cards_batch(ignore_all_header.clone(), cx))),
                )
            })
            .child(
                chrome::icon_button("assistant-cards-close", IconName::Close, tr("close"), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_assistant_cards_inbox(cx))),
            );

        let toolbar = (!all_ids.is_empty()).then(|| self.render_cards_toolbar(all_ids.len(), cx));

        let err_banner = self.render_cards_error();

        let body: AnyElement = match &inbox.items.value {
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.))
                .text_sm()
                .text_color(theme::muted())
                .child(tr("loading"))
                .into_any_element(),
            Some(Err(err)) => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .p(px(20.))
                .child(div().text_xs().text_color(theme::warning()).text_center().whitespace_normal().child(err.clone()))
                .child(
                    Button::new("assistant-cards-retry")
                        .small()
                        .ghost()
                        .label(tr("retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.load_assistant_open_cards(false, cx))),
                )
                .into_any_element(),
            Some(Ok(list)) if list.is_empty() => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .p(px(24.))
                .child(chrome::small_icon(IconName::Check, 20., theme::faint()))
                .child(div().text_sm().text_color(theme::muted()).text_center().child(tr_shared("assistant_cards_inbox_empty", &[])))
                .into_any_element(),
            Some(Ok(list)) => {
                let rows = list.iter().map(|item| self.render_open_card(item, now, cx)).collect::<Vec<_>>();

                div()
                    .id("assistant-cards-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&inbox.scroll)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows)
                    .into_any_element()
            }
        };

        Some(
            div()
                .id("assistant-cards-drawer")
                .w(px(380.))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(theme::border())
                .bg(theme::chrome())
                .flex()
                .flex_col()
                .child(header)
                .children(toolbar)
                .children(err_banner)
                .child(body)
                .children(self.render_cards_inbox_undo(cx))
                .into_any_element(),
        )
    }
}

#[cfg(debug_assertions)]
impl Hangar {
    /// `HANGAR_NATIVE_PREVIEW=assistant-cards|assistant-cards-waiting|assistant-cards-selected|assistant-cards-undo|assistant-cards-empty`:
    /// amostra local da conversa com cartões vencido/substituído e painel lateral de cartões abertos, para a galeria.
    pub(in crate::app) fn assistant_cards_preview(&mut self, variant: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Evita o modal de boas-vindas sobre o painel na captura da galeria (XDG_CONFIG_HOME limpo).
        self.assistant.onboarding_shown = true;
        self.assistant_suggestion_preview(window, cx);
        let now = Utc::now();
        let stamp = |dt: DateTime<Utc>| dt.to_rfc3339_opts(SecondsFormat::Secs, true);
        let at_now = stamp(now - chrono::Duration::minutes(12));
        let at_old = stamp(now - chrono::Duration::hours(6));
        let at_exp = stamp(now - chrono::Duration::hours(52));
        let exp_38h = stamp(now + chrono::Duration::hours(38));
        let exp_14h = stamp(now + chrono::Duration::hours(14));

        let action_card = |id: &str, preview: &str, state: CardState, exp: Option<String>, expired_at: Option<String>, sup: Option<String>| Card {
            id: id.into(),
            body: CardBody::Action {
                integration: "Hangar".into(),
                tool: "new_session".into(),
                arguments: json!({"nome": id, "cwd": "/home/jefferson/Projetos/hangar"}),
                preview: preview.into(),
                config_fingerprint: String::new(),
            },
            state,
            error: None,
            session: None,
            opened: None,
            dismissed: None,
            dismissal: None,
            topic_key: Some(format!("hangar:new_session:local:{id}")),
            expires_at: exp,
            expired_at,
            superseded_by: sup,
        };
        let task_item = |id: &str, title: &str| Card {
            id: id.into(),
            body: CardBody::Task {
                title: title.into(),
                context: "Revisar pendência aberta no Slack e responder.".into(),
                cwd: Some("/home/jefferson/Projetos/hangar".into()),
                provider: Some("claude".into()),
                links: Vec::new(),
                machine: None,
                model: Some("opus".into()),
                effort: Some("high".into()),
                account: None,
                send_to: None,
                reasons: Default::default(),
            },
            state: CardState::Open,
            error: None,
            session: None,
            opened: None,
            dismissed: None,
            dismissal: None,
            topic_key: Some(format!("task:local:{id}")),
            expires_at: None,
            expired_at: None,
            superseded_by: None,
        };

        let sample_messages = vec![
            hangar_api::assistant::Message {
                id: "m-exp".into(),
                at: at_exp.clone(),
                round: None,
                kind: hangar_api::assistant::MessageKind::Assistant,
                text: String::new(),
                card: Some(action_card("exp-1", "Abrir sessão filtro-canais-atendimentos", CardState::Hidden, Some(at_old.clone()), Some(at_old.clone()), None)),
                summary: false,
                attachments: Vec::new(),
                mentions: Vec::new(),
                pendings: Vec::new(),
                filtered: Vec::new(),
                open_pendings: None,
                done: None,
            },
            hangar_api::assistant::Message {
                id: "m-sup".into(),
                at: at_old.clone(),
                round: None,
                kind: hangar_api::assistant::MessageKind::Assistant,
                text: String::new(),
                card: Some(action_card("sup-1", "Abrir sessão mock-indicador-subagente", CardState::Hidden, None, None, Some("direct".into()))),
                summary: false,
                attachments: Vec::new(),
                mentions: Vec::new(),
                pendings: Vec::new(),
                filtered: Vec::new(),
                open_pendings: None,
                done: None,
            },
            hangar_api::assistant::Message {
                id: "m-open".into(),
                at: at_now.clone(),
                round: None,
                kind: hangar_api::assistant::MessageKind::Assistant,
                text: "Separei duas ações e duas sugestões para você decidir.".into(),
                card: None,
                summary: false,
                attachments: Vec::new(),
                mentions: Vec::new(),
                pendings: Vec::new(),
                filtered: Vec::new(),
                open_pendings: None,
                done: None,
            },
        ];

        let waiting = if variant == "assistant-cards-waiting" { Self::inbox_preview(&at_now) } else { super::inbox::Inbox::preview(Vec::new(), Vec::new()) };
        let open_items = if matches!(variant, "assistant-cards-empty" | "assistant-cards-waiting") {
            Vec::new()
        } else {
            vec![
                OpenCardItem {
                    message_id: "m-a1".into(),
                    at: at_now.clone(),
                    card: action_card("a1", "Abrir sessão revisar-pr-1108:\n\nConferir comentários do CodeRabbit na branch.", CardState::Open, Some(exp_38h), None, None),
                },
                OpenCardItem {
                    message_id: "m-t1".into(),
                    at: at_now.clone(),
                    card: task_item("t1", "Limpar fila de webhooks antigos no servidor"),
                },
                OpenCardItem {
                    message_id: "m-a2".into(),
                    at: at_old.clone(),
                    card: action_card("a2", "Recado para hangar-release:\n\nPublicar notas da versão beta no canal.", CardState::Open, Some(exp_14h), None, None),
                },
                OpenCardItem {
                    message_id: "m-t2".into(),
                    at: at_old,
                    card: task_item("t2", "Responder thread do Slack sobre quotas do Codex"),
                },
            ]
        };

        let a = &mut self.assistant;
        a.messages.value = Some(Ok(std::rc::Rc::new(sample_messages)));
        a.open_cards.insert("Notebook".into(), open_items.len());
        a.unseen_cards.insert("Notebook".into(), Some(0));
        a.cards_inbox.open = true;
        a.cards_inbox.items.value = Some(Ok(open_items));
        a.inbox = waiting;
        a.cards_inbox.selected.clear();
        a.cards_inbox.undo = None;
        if variant == "assistant-cards-selected" {
            a.cards_inbox.selected.insert("a1".into());
            a.cards_inbox.selected.insert("a2".into());
        }
        if variant == "assistant-cards-undo" {
            a.cards_inbox.undo = Some(CardsUndo {
                dismissal: "prev-undo".into(),
                ids: vec!["x1".into(), "x2".into()],
                count: 2,
                error: None,
            });
        }
        cx.notify();
    }

    fn inbox_preview(at: &str) -> super::inbox::Inbox {
        let pending = |id: &str, title: &str, why: &str, more: Value| {
            let mut body = json!({"id": id, "key": id, "kind": "hangar", "source": "hangar", "title": title, "why": why, "at": at, "state": "open", "created_at": at, "updated_at": at});
            body.as_object_mut().expect("objeto").extend(more.as_object().expect("objeto").clone());
            serde_json::from_value::<super::Pending>(body).expect("pendência de amostra")
        };
        let ask = |session: &str, question: &str, answers: &[&str]| json!({"ask": {"session": session, "question": question, "answers": answers, "reply": "1"}});
        let pr = |n: u32| json!({"link": format!("https://github.com/jeffer1312/hangar/pull/{n}")});
        let state = |ready: bool| super::super::reviews::MergeState { open: true, ready, target: "main".into(), why: if ready { String::new() } else { tr("review_block_pipeline_running") }, settling: false };
        super::inbox::Inbox::preview(vec![
            pending("s1", "video-da-tela", "", ask("video-da-tela", "O vídeo está pronto. Aprova o mock e as 4 perguntas?", &["A em todas"])),
            pending("s2", "hangar", "", ask("hangar", "Aprova o mock do anel do autocompact?", &["Aprovo"])),
            pending("s3", "instalador-windows", "", ask("instalador-windows", "Gero o instalador e abro num Windows de teste?", &["Pode testar"])),
            pending("p1", "#1199 Pedir a pasta quando o clone some", "CI verde, sem conflito.", pr(1199)),
            pending("p2", "#1197 Abrir a tarefa na máquina sugerida", "", pr(1197)),
            pending("o1", "Merge do PR #1194", "", json!({"stale": "Já foi mesclado hoje às 14:55."})),
            pending("o2", "Não deixar PM aberta no sábado", "", json!({"stale": "A data passou."})),
            pending("d1", "Ajuste das pílulas", "", ask("ajuste-pilulas", "Manter só o ícone centrado ou desfazer tudo?", &["Só o ícone", "Desfazer"])),
            pending("d2", "Filtros do e-mail", "Falta você entrar na conta.", json!({"session": "filtros"})),
        ], vec![("p1", state(true)), ("p2", state(false))])
    }
}
