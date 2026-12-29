//! Marcador de mensagens (`MessageRail` do Zeron): uma risca por pergunta do usuário na borda esquerda da conversa.
//! A da pergunta que está no topo da tela acende, o mouse em cima abre um cartão com o começo dela e da resposta, e o
//! clique leva até ela, mesmo fora do trecho desenhado da lista.
use super::*;
use super::panes::Area;

/// Abaixo desta largura da conversa o marcador some: encostaria no texto.
const MIN_WIDTH: f32 = 768.;
/// Altura de cada risca clicável e o vão entre elas.
pub(crate) const RAIL_SLOT: f32 = 10.;
pub(crate) const RAIL_TICK_GAP: f32 = 3.;
/// Largura da risca parada.
pub(crate) const RAIL_TICK: f32 = 12.;
/// Folga acima e abaixo da pilha de riscas.
const MARGIN: f32 = 24.;
/// Botões redondos de Minhas mensagens (acima da pilha) e Ir para o fim (abaixo), e o vão até as riscas.
pub(crate) const RAIL_BUTTON: f32 = 26.;
pub(crate) const RAIL_BUTTON_GAP: f32 = 8.;
/// Centro do botão sobre o centro da risca.
const BUTTON_LEFT: f32 = (RAIL_TICK - RAIL_BUTTON) / 2.;
/// Pilha compacta em qualquer altura de janela: passando disso, cada risca vale um trecho da conversa.
const MAX_TICKS: usize = 12;
const PREVIEW_PROMPT_CHARS: usize = 160;
const PREVIEW_REPLY_CHARS: usize = 200;

/// Quantas riscas o marcador desenha na lista medida, ou `None` quando ele não aparece.
fn rail_layout(list: &ListState, rows: usize) -> Option<usize> {
    let size = list.viewport_bounds().size;
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    // Antes do primeiro layout a lista mede zero: aí desenha, e a medida certa decide no quadro seguinte.
    let narrow = width > 0. && width < MIN_WIDTH;
    // As setas ficam fora da pilha: sem altura para elas, passariam por cima do cabeçalho e do campo.
    let short = height > 0. && height < 2. * (MARGIN + RAIL_BUTTON + RAIL_BUTTON_GAP) + RAIL_SLOT;
    // Uma pergunta só não é navegação.
    if narrow || short || rows < 2 { return None; }
    let usable = (if height > 0. { height } else { 600. } - 2. * (MARGIN + RAIL_BUTTON + RAIL_BUTTON_GAP)).max(RAIL_SLOT);
    Some((((usable + RAIL_TICK_GAP) / (RAIL_SLOT + RAIL_TICK_GAP)).floor() as usize).min(MAX_TICKS))
}

/// Trechos `[início, fim)` das perguntas que cada risca representa: uma por risca enquanto couberem.
fn buckets(count: usize, capacity: usize) -> Vec<(usize, usize)> {
    if count == 0 { return Vec::new(); }
    let slots = capacity.clamp(1, count);
    (0..slots).map(|k| (k * count / slots, (k + 1) * count / slots)).collect()
}

/// O texto numa linha, com reticências depois de `max` letras.
pub(super) fn preview(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max { return flat; }
    format!("{}…", flat.chars().take(max - 1).collect::<String>().trim_end())
}

/// Primeira resposta com texto depois da pergunta `event`, antes da pergunta seguinte.
fn reply_after(events: &[ChatEvent], event: usize) -> Option<String> {
    events[event + 1..].iter().take_while(|e| e.kind != "user_msg" || peer_of(e).is_some())
        .filter(|e| e.kind == "assistant_msg").map(display_body).find(|text| !text.trim().is_empty())
}

fn previous_own_row(events: &[ChatEvent], rows: &[(usize, usize)], before: Option<&str>) -> Option<(usize, usize)> {
    let end = before.and_then(|id| rows.iter().rposition(|&(_, i)| events.get(i).is_some_and(|ev| ev.id == id)))
        .unwrap_or(rows.len());
    rows[..end].iter().rev().copied().find(|&(_, i)| events.get(i).is_some_and(|ev| {
        let text = ev.text.as_deref().unwrap_or_default().trim();
        (!text.is_empty() || ev.image_count.unwrap_or_default() > 0) && !ev.queued() && !ev.id.starts_with("held:")
            && !text.starts_with("<task-notification>") && !text.starts_with(cards::BATON_PREFIX)
            && !text.starts_with("<subagent_notification>")
    }))
}

impl Hangar {
    pub(super) fn previous_own_message(&self) -> Option<(usize, usize)> {
        previous_own_row(&self.chat.events, &self.rail_rows, self.follow.own_message.as_deref())
    }

    pub(super) fn jump_to_previous_message(&mut self, cx: &mut Context<Self>) {
        if let Some((row, i)) = self.previous_own_message() {
            self.jump_to_row(row, cx);
            self.follow.own_message = Some(self.chat.events[i].id.clone());
        } else if self.has_older && !self.loading && !self.replace_on_history && self.history_limit != 0 {
            self.load_older(cx);
            self.follow.waiting_for_message = self.loading;
        }
    }

    /// Atualiza o cache de linhas do marcador apenas a partir de `from` (O(cauda)) quando não há fila oculta.
    pub(super) fn sync_rail_rows(&mut self, from: usize) {
        let events = &self.chat.events;
        let queue = self.chat.queue_panel();
        let start = if queue.entries.is_empty() {
            let keep = self.rail_rows.partition_point(|&(row, _)| row < from);
            self.rail_rows.truncate(keep);
            from
        } else {
            self.rail_rows.clear();
            0
        };
        for (row, item) in self.conversation.items.iter().enumerate().skip(start) {
            if let Item::Event(i) = item
                && let Some(ev) = events.get(*i)
                && ev.kind == "user_msg"
                && peer_of(ev).is_none()
                && !crate::queue_panel::hidden(&ev.id, &queue)
            {
                self.rail_rows.push((row, *i));
            }
        }
    }

    pub(super) fn rail_shown(&self) -> bool { rail_layout(&self.list_state, self.rail_rows.len()).is_some() }

    /// A lista grava o tamanho novo no prepaint dela, depois deste desenho: se ele muda o marcador (aparecer ou quantas
    /// riscas cabem), a conversa desenha de novo, senão as setas, as riscas ou a pílula ficam com a medida anterior.
    pub(super) fn rail_watch(&self) -> impl IntoElement {
        let (list, rows, pane) = (self.list_state.clone(), self.rail_rows.len(), self.panes.conversation.entity_id());
        let drawn = rail_layout(&list, rows);
        canvas(move |_, window, cx| {
            // Avisada no meio do desenho, a área só fica marcada e nenhum quadro é pedido: o aviso vai para o próximo.
            if rail_layout(&list, rows) != drawn { window.on_next_frame(move |_, cx| App::notify(cx, pane)); }
        }, |_, _, _, _| {}).absolute().size_0()
    }

    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let capacity = rail_layout(&self.list_state, self.rail_rows.len())?;
        let events = &self.chat.events;
        let rows = &self.rail_rows;
        // Colada no fim, o topo lógico passa do último item e acende a última pergunta.
        let top = self.list_state.logical_scroll_top().item_ix;
        let active = rows.partition_point(|&(row, _)| row <= top).saturating_sub(1);
        let hover = self.rail_hover;
        // Com três perguntas o marcador vira atalho de verdade: a primeira risca leva a âncora da dica.
        let anchored_tip = rows.len() >= 3 && self.tour.tip_pending("rail");
        let ticks = buckets(rows.len(), capacity).into_iter().enumerate().map(|(ix, (start, end))| {
            let lit = (start..end).contains(&active);
            let hovered = hover == Some(ix);
            let (row, event) = rows[if lit { active } else { start }];
            let Some(ev) = events.get(event) else { return div().into_any_element(); };
            let text = ev.task_card.as_ref().map_or_else(|| super::quotes::summary(&display_body(ev)), |card| card.title.clone());
            let text = if text.trim().is_empty() { activity::web("anexos_imagem_enviada") } else { text };
            let prompt = preview(&text, PREVIEW_PROMPT_CHARS);
            // Cartão do Zeron: título de uma linha, o começo da resposta em até três e, num trecho, quantas perguntas junta.
            let card = hovered.then(|| {
                let reply = reply_after(events, event).map(|reply| preview(&reply, PREVIEW_REPLY_CHARS));
                let body = div().id("hover-card-rail").w(px(280.)).p(px(12.)).flex().flex_col().gap(px(6.))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(theme::text()).truncate().child(prompt.clone()))
                    .when_some(reply, |el, reply| el.child(div().text_size(px(11.)).line_height(px(17.)).text_color(theme::muted())
                        .line_clamp(3).text_ellipsis().child(reply)))
                    .when(end - start > 1, |el| el.child(div().text_size(px(10.)).text_color(theme::faint())
                        .child(tr("rail_prompts").replace("{n}", &(end - start).to_string()))));
                deferred(anchored().anchor(gpui_kit::Anchor::LeftCenter).snap_to_window_with_margin(px(8.))
                    .child(div().pl(px(26.)).child(chrome::popover(body.into_any_element(), false))))
            });
            let id_key = events.get(rows[start].1).map_or("", |e| e.id.as_str());
            div().id(SharedString::from(format!("rail-{id_key}")))
                .relative().h(px(RAIL_SLOT)).w_full().flex().items_center().cursor_pointer()
                .role(Role::Button).aria_label(prompt)
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    // Sair de uma risca e entrar na vizinha chegam em qualquer ordem: a saída só apaga a própria.
                    let next = if *hovered { Some(ix) } else { this.rail_hover.filter(|&h| h != ix) };
                    if next != this.rail_hover { this.rail_hover = next; this.redraw(Area::Conversation, cx); }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.jump_to_row(row, cx)))
                .child(rail_tick(lit, hovered))
                .children(card)
                .when(ix == 0 && anchored_tip, |el| super::popup::anchor(el, crate::tour::anchors::RAIL))
                .into_any_element()
        });
        let show = self.jump_buttons();
        let own = show.own.then(|| {
            let button = floating_material(rail_button("my-messages", IconName::ArrowUp, tr("my_messages"), cx).disabled(show.own_disabled)
                // Só com o ícone, a dica leva o nome e o que cada clique faz.
                .tooltip(format!("{}. {}", tr("my_messages"), tr("my_messages_hint")))
                .on_click(cx.listener(|this, _, _, cx| this.jump_to_previous_message(cx))), RAIL_BUTTON / 2.);
            let slot = div().absolute().left(px(BUTTON_LEFT)).bottom(relative(1.)).mb(px(RAIL_BUTTON_GAP));
            jump_fade(super::popup::anchor(slot, crate::tour::anchors::MY_MESSAGES).child(button), "rail-my-messages-in", cx)
        });
        let end = show.latest.then(|| {
            let button = floating_material(rail_button("jump-latest", IconName::ArrowDown, tr("latest"), cx)
                .on_click(cx.listener(|this, _, _, cx| this.follow_engage(cx))), RAIL_BUTTON / 2.);
            jump_fade(div().absolute().left(px(BUTTON_LEFT)).top(relative(1.)).mt(px(RAIL_BUTTON_GAP)).child(button), "rail-latest-in", cx)
        });
        Some(div().absolute().left(px(16.)).top_0().bottom_0().w(px(RAIL_BUTTON)).flex().flex_col().items_start().justify_center()
            .child(div().relative().w_full().flex().flex_col().gap(px(RAIL_TICK_GAP)).children(ticks).children(own).children(end))
            .into_any_element())
    }
}

/// Botão redondo só com o ícone, no material das pílulas sobre a conversa; o nome fica na dica.
pub(crate) fn rail_button(id: &'static str, icon: IconName, label: impl Into<SharedString>, cx: &App) -> Button {
    let label = label.into();
    floating_pill(id, theme::border_strong(), cx).size(px(RAIL_BUTTON)).pr(px(0.)).rounded_full()
        .icon(Icon::new(icon).size(px(13.)).text_color(theme::faint())).accessibility_label(label.clone()).tooltip(label)
}

/// A risca de uma pergunta no marcador; acesa é a pergunta no topo da tela.
pub(crate) fn rail_tick(lit: bool, hovered: bool) -> Div {
    div().h(px(2.)).w(px(if hovered { 20. } else { RAIL_TICK })).rounded(px(1.))
        .bg(if lit || hovered { theme::text().opacity(0.8) } else { theme::faint().opacity(0.5) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn own_messages_walk_back_by_id_and_keep_the_cursor_after_prepend() {
        let event = |id: &str| ChatEvent { id: id.into(), text: Some(id.into()), kind: "user_msg".into(), ..Default::default() };
        let events = vec![event("first"), event("middle"), event("last")];
        let rows = [(1, 0), (4, 1), (8, 2)];
        assert_eq!(previous_own_row(&events, &rows, None), Some((8, 2)));
        assert_eq!(previous_own_row(&events, &rows, Some("last")), Some((4, 1)));
        assert_eq!(previous_own_row(&events, &rows, Some("first")), None);
        let notices = [event("original"), event("queued-job"), event("<subagent_notification>{}</subagent_notification>")];
        assert_eq!(previous_own_row(&notices, &rows, None), Some((1, 0)));
        let expanded = vec![event("older"), event("first"), event("middle"), event("last")];
        assert_eq!(previous_own_row(&expanded, &[(0, 0), (3, 1), (6, 2), (10, 3)], Some("first")), Some((0, 0)));
    }

    #[test]
    fn buckets_cover_every_question_once() {
        assert_eq!(super::buckets(3, 12), vec![(0, 1), (1, 2), (2, 3)]);
        let many = super::buckets(100, 12);
        assert_eq!((many.len(), many[0].0, many[11].1), (12, 0, 100));
        assert!(many.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(super::buckets(0, 12).is_empty());
    }
}
