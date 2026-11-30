//! Monta a linha da barra e a aba pelo layout escolhido: cada vista entrega as peças que tem nesta sessão, e aqui elas
//! entram nas faixas, na ordem da pessoa.
use super::*;
use crate::row_layout::{self, Change, ItemKind, Slot, StateShow, ViewLayout};

/// Largura reservada ao "há 12 min" pintado fora da área guardada.
const AGO_WIDTH: f32 = 64.;

/// Quanto dura o brilho da peça que acabou de mudar no editor.
pub(super) const FLASH: Duration = Duration::from_millis(1600);

/// As peças prontas de uma linha; a que não tem dado nesta sessão não entra.
#[derive(Default)]
pub(super) struct Parts(Vec<(ItemKind, AnyElement)>);

impl Parts {
    pub(super) fn put(&mut self, kind: ItemKind, element: Option<impl IntoElement>) {
        if let Some(element) = element { self.0.push((kind, element.into_any_element())); }
    }

    fn has(&self, kind: ItemKind) -> bool { kind == ItemKind::Spacer || self.0.iter().any(|(k, _)| *k == kind) }

    fn take(&mut self, kind: ItemKind) -> Option<AnyElement> {
        let at = self.0.iter().position(|(k, _)| *k == kind)?;
        Some(self.0.remove(at).1)
    }
}

/// Uma faixa montada; `name_at` diz onde o nome caiu, para a aba pôr ali o título com a linha de baixo.
pub(super) struct Line { pub(super) slot: Slot, pub(super) elements: Vec<AnyElement>, pub(super) name_at: Option<usize> }

/// As faixas à vista com os elementos na ordem; a peça que acabou de mudar ganha o brilho que some.
pub(super) fn assemble(view: &ViewLayout, mut parts: Parts, flash: Option<Change>) -> Vec<Line> {
    let lines = view.visible(|item| parts.has(item.kind()));
    lines.into_iter().map(|(slot, items)| {
        let mut name_at = None;
        let mut elements = Vec::new();
        for item in items {
            if item == row_layout::Item::Spacer { elements.push(div().flex_1().min_w(px(4.)).into_any_element()); continue; }
            let Some(element) = parts.take(item.kind()) else { continue };
            if item.kind() == ItemKind::Name { name_at = Some(elements.len()); }
            elements.push(match flash.filter(|c| c.piece == Some(item.kind())) { Some(c) => flashing(element, item.kind(), c.generation), None => element });
        }
        Line { slot, elements, name_at }
    }).collect()
}

fn flashing(element: AnyElement, kind: ItemKind, generation: u64) -> AnyElement {
    // A peça não encolhe enquanto brilha: encolhida, ela passava por cima da vizinha.
    div().flex_shrink_0().max_w(px(220.)).overflow_hidden().flex().items_center().child(element)
        .with_animation(SharedString::from(format!("row-flash-{}-{generation}", kind.key())), Animation::new(FLASH).with_easing(motion::ease_out),
            |el, t| flash_look(el, 1. - t))
        .into_any_element()
}

/// O brilho da peça que acabou de mudar, de 1 (forte) a 0; a animação da novidade usa o mesmo.
pub(crate) fn flash_look(el: Div, fade: f32) -> Div {
    el.px(px(2.)).rounded(px(4.)).border_1().border_color(theme::text().opacity(0.7 * fade)).bg(theme::text().opacity(0.22 * fade))
}

/// O estado no fim da linha ou em texto, quando a pessoa o tirou do selo da marca; `None` nos outros jeitos.
pub(super) fn state_end(state: StateShow, session: &SessionInfo, mark: Option<AnyElement>) -> Option<AnyElement> {
    let waiting = session.state == "awaiting_input" || session.pending_questions > 0;
    match state {
        StateShow::IconAtEnd => Some(session_tabs::beta_tab_end(&session.state, waiting, mark).into_any_element()),
        StateShow::Text => {
            let limited = session.limited == Some(true);
            let color = if waiting { theme::waiting() } else if session.state == "working" { theme::accent() } else { theme::faint() };
            Some(div().flex_shrink_0().text_size(px(10.5)).text_color(color)
                .child(tr(&format!("chip_{}", if limited { "limited" } else { session.state.as_str() }))).into_any_element())
        }
        StateShow::Auto | StateShow::BadgeOnMark => None,
    }
}

/// O avatar sem o estado, para quem o mostra noutro lugar; a sessão morta guarda o anel vermelho.
pub(super) fn look_for(state: StateShow, session: &SessionInfo) -> chrome::AvatarLook {
    match state {
        StateShow::IconAtEnd | StateShow::Text if session.state != "dead" => sidebar::session_look_as(session, "", session.limited == Some(true)),
        _ => sidebar::session_look(session),
    }
}

/// Rótulo com ícone, só o nome ou só o ícone (com a dica do nome).
pub(super) fn label(id: SharedString, icon: IconName, text: String, look: row_layout::LabelLook, size: f32) -> AnyElement {
    use row_layout::LabelLook::*;
    match look {
        IconOnly => div().id(id).flex_shrink_0().flex().child(chrome::small_icon(icon, size, theme::faint()))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)).into_any_element(),
        NameOnly => div().min_w_0().truncate().child(text).into_any_element(),
        IconAndName => div().min_w_0().flex().items_center().gap(px(3.))
            .child(chrome::small_icon(icon, size, theme::faint())).child(div().min_w_0().truncate().child(text)).into_any_element(),
    }
}


/// Se a sessão tem o dado da peça: o editor avisa quando nenhuma aberta tem.
pub(super) fn has_data(kind: ItemKind, s: &SessionInfo, multi: bool) -> bool {
    match kind {
        ItemKind::Number | ItemKind::Name | ItemKind::Spacer | ItemKind::Review => true,
        ItemKind::NoTerminal => s.headless,
        ItemKind::Badges => s.asleep || s.orq() || s.shared || s.owner.is_some(),
        ItemKind::Group => s.pair_gid.is_some(),
        ItemKind::Questions => s.pending_questions > 0,
        ItemKind::Orphan => s.orphaned_from.is_some(),
        ItemKind::Engine => s.engine.as_deref().is_some_and(|e| !e.is_empty()) && s.provider == "claude",
        ItemKind::Sync => s.git_ahead.is_some_and(|n| n > 0) || s.git_behind.is_some_and(|n| n > 0),
        ItemKind::Diff => s.git_added.is_some_and(|n| n > 0) || s.git_removed.is_some_and(|n| n > 0),
        ItemKind::ContextPercent => session_tabs::context_pct(s).is_some(),
        ItemKind::Account => s.conta.is_some(),
        ItemKind::Time => s.last_reply_at.is_some(),
        ItemKind::Summary => s.last_reply.is_some() || s.question.is_some() || s.label.is_some(),
        ItemKind::Machine => multi,
        ItemKind::Folder => folder_name(s).is_some(),
        ItemKind::Branch => shown_branch(s).is_some(),
        ItemKind::Model => s.model.is_some() || crate::status::parse(s.status_line.as_deref(), Some(s)).is_some_and(|f| f.model.is_some()),
        ItemKind::Plan => s.plan_total.is_some_and(|t| t > 0),
        ItemKind::Loop => s.loop_iter.is_some(),
        ItemKind::Limit => s.limited == Some(true),
        ItemKind::Dirty => s.git_dirty.is_some_and(|n| n > 0),
        ItemKind::WorkingTime => s.state == "working",
        ItemKind::Waiting => s.state == "awaiting_input" || s.pending_questions > 0,
        ItemKind::Children => false,
        ItemKind::Ports => !s.ports.is_empty(),
        ItemKind::Queue => s.queue_waiting > 0,
        ItemKind::Cost => crate::status::parse(s.status_line.as_deref(), Some(s)).is_some_and(|f| f.cost_usd.is_some_and(|c| c > 0.)),
    }
}

fn small(text: String, color: Hsla) -> Div { div().flex_shrink_0().text_size(px(10.5)).text_color(color).child(text) }

impl Hangar {
    /// Desde quando a sessão está no estado de agora, guardado na primeira vez que a linha o desenha.
    fn state_since(&self, target: &sidebar::Target, state: &str) -> Instant {
        let mut map = self.sidebar.state_since.borrow_mut();
        let entry = map.entry(target.id()).or_insert_with(|| (state.to_owned(), Instant::now()));
        if entry.0 != state { *entry = (state.to_owned(), Instant::now()); }
        entry.1
    }

    /// As peças que só existem no layout escolhido: modelo, plano, loop, limite, git sujo, tempos, filhas, portas e custo.
    pub(super) fn put_more_parts(&self, parts: &mut Parts, view: &ViewLayout, target: &sidebar::Target, session: &SessionInfo, key: &str) {
        // Só monta o que está à vista: com tudo oculto (o padrão), a linha não paga nada por quadro.
        let shown = |kind: ItemKind| view.find(kind).is_some_and(|(slot, _)| slot != Slot::Hidden);
        let wanted = [ItemKind::Model, ItemKind::Plan, ItemKind::Loop, ItemKind::Limit, ItemKind::Dirty, ItemKind::WorkingTime, ItemKind::Waiting,
            ItemKind::Children, ItemKind::Ports, ItemKind::Cost, ItemKind::Queue];
        if !wanted.into_iter().any(shown) { return; }
        let status = (shown(ItemKind::Model) || shown(ItemKind::Cost)).then(|| crate::status::parse(session.status_line.as_deref(), Some(session))).flatten();
        let model = status.as_ref().and_then(|s| s.model.clone()).or_else(|| session.model.clone());
        parts.put(ItemKind::Model, model.map(|m| {
            let effort = status.as_ref().and_then(|s| s.effort.clone());
            small(effort.map_or_else(|| m.clone(), |e| format!("{m} · {e}")), theme::muted())
        }));
        parts.put(ItemKind::Plan, session.plan_total.filter(|t| *t > 0).map(|total| div().flex_shrink_0().flex().items_center().gap(px(3.))
            .child(chrome::small_icon(IconName::ListChecks, 11., theme::faint()))
            .child(small(format!("{}/{total}", session.plan_done.unwrap_or(0)), theme::muted()))));
        parts.put(ItemKind::Loop, session.loop_iter.map(|n| small(match session.loop_max { Some(max) => format!("↻ {n}/{max}"), None => format!("↻ {n}") }, theme::accent())));
        parts.put(ItemKind::Limit, (session.limited == Some(true)).then(|| small(session.limit_reset.clone()
            .map_or_else(|| tr("side_limited"), |r| tr("side_limited_until").replace("{reset}", &r)), theme::limited())));
        parts.put(ItemKind::Dirty, session.git_dirty.filter(|n| *n > 0).map(|n| small(format!("● {n}"), theme::warning())));
        let working = session.state == "working" && session.limited != Some(true);
        let waiting = session.state == "awaiting_input" || session.pending_questions > 0;
        let timed = (shown(ItemKind::WorkingTime) || shown(ItemKind::Waiting)) && (working || waiting);
        // Parada, ou sem os tempos à vista, sai do mapa: o próximo turno conta do zero, não do anterior.
        if !timed { self.sidebar.state_since.borrow_mut().remove(&target.id()); }
        let since = timed.then(|| self.state_since(target, if working { "working" } else { "waiting" }));
        // O tempo é pintado fora da área guardada: a caixa reserva a largura dele.
        parts.put(ItemKind::WorkingTime, since.filter(|_| working).map(|at| div().w(px(AGO_WIDTH)).flex_shrink_0().h(px(14.))
            .child(self.ago_slot(panes::Area::Nav, format!("row-working-{key}"), at, None, chrome::ElapsedLook::Ago { size: 10.5, color: theme::faint(), dot: false }))));
        parts.put(ItemKind::Waiting, since.filter(|_| waiting && !working).map(|at| div().flex_shrink_0().flex().items_center().gap(px(3.)).text_color(theme::waiting())
            .child(small("?".into(), theme::waiting())).child(div().w(px(AGO_WIDTH)).h(px(14.))
            .child(self.ago_slot(panes::Area::Nav, format!("row-waiting-{key}"), at, None, chrome::ElapsedLook::Ago { size: 10.5, color: theme::waiting(), dot: false })))));
        let kids = if shown(ItemKind::Children) { self.sessions_of(&target.server).iter().filter(|s| s.linked_by.as_deref() == Some(target.name.as_str())).count() } else { 0 };
        parts.put(ItemKind::Children, (kids > 0).then(|| small(tr("row_layout_children_n").replace("{n}", &kids.to_string()), theme::muted())));
        let ports: Vec<String> = session.ports.iter().take(2).map(|p| format!(":{}", p.port)).collect();
        parts.put(ItemKind::Ports, (!ports.is_empty()).then(|| small(ports.join(" "), theme::accent())));
        parts.put(ItemKind::Queue, (session.queue_waiting > 0).then(|| small(format!("⏳ {}", session.queue_waiting), theme::muted())));
        parts.put(ItemKind::Cost, status.and_then(|s| s.cost_usd).filter(|c| *c > 0.).map(|usd| small(self.money(usd), theme::muted())));
    }

    /// A mudança do editor que ainda brilha; fora do editor nada pisca.
    pub(super) fn row_flash(&self) -> Option<Change> {
        self.settings_ui.row_flash.filter(|(_, at)| at.elapsed() < FLASH).map(|(change, _)| change)
    }
}
