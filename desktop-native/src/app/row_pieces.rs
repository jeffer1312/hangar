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
pub(super) struct Parts {
    pieces: Vec<(ItemKind, AnyElement)>,
    // A worktree pertence à branch no editor, mas pode descer com os números do Git.
    pub(super) worktree: Option<AnyElement>,
}

impl Parts {
    pub(super) fn put(&mut self, kind: ItemKind, element: Option<impl IntoElement>) {
        if let Some(element) = element { self.pieces.push((kind, element.into_any_element())); }
    }

    /// Na faixa do nome, as outras peças é que cedem quando falta largura: encolhem e cortam, e o nome fica com o mínimo dele.
    pub(super) fn yield_to_name(&mut self, view: &ViewLayout) {
        let Some((slot, _)) = view.find(ItemKind::Name) else { return };
        for (kind, element) in &mut self.pieces {
            if matches!(kind, ItemKind::Name | ItemKind::Summary) || view.find(*kind).is_none_or(|(at, _)| at != slot) { continue; }
            let inner = std::mem::replace(element, Empty.into_any_element());
            let mut yielding = div().min_w_0().overflow_hidden().flex().items_center().child(inner);
            // A conta continua legível pela cor do ponto: encolhe antes da hora e do agendamento, que cortados mentem.
            yielding.style().flex_shrink = Some(if *kind == ItemKind::Account { 100. } else { 1. });
            *element = yielding.into_any_element();
        }
    }

    fn has(&self, kind: ItemKind) -> bool { kind == ItemKind::Spacer || self.pieces.iter().any(|(k, _)| *k == kind) }

    fn take(&mut self, kind: ItemKind) -> Option<AnyElement> {
        let at = self.pieces.iter().position(|(k, _)| *k == kind)?;
        Some(self.pieces.remove(at).1)
    }
}

/// Uma faixa montada; `name_at` diz onde o nome caiu, para a aba pôr ali o título com a linha de baixo.
pub(super) struct Line { pub(super) slot: Slot, pub(super) elements: Vec<AnyElement>, pub(super) name_at: Option<usize> }

/// A faixa de máquina e Git já quebra quando falta largura. Na compacta só o título fica visível.
pub(super) fn list_layout(layout: &ViewLayout, view: row_layout::View, compact: bool) -> Option<ViewLayout> {
    if !theme::classic() || compact || !wraps_details(layout, Slot::Line3) { return None; }
    layout.signals_below_name(view)
}

/// Só faixas técnicas de altura natural podem ocupar outra linha. O espaçador fixa a distribuição escolhida.
pub(super) fn wraps_details(view: &ViewLayout, slot: Slot) -> bool {
    use ItemKind::*;
    let items = view.items(slot);
    view.height == row_layout::Height::Fit && matches!(slot, Slot::Line2 | Slot::Line3 | Slot::Line4 | Slot::Line5)
        && items.iter().any(|item| matches!(item.kind(), Folder | Branch))
        && items.iter().all(|item| matches!(item.kind(), Orphan | Engine | Machine | Folder | Branch | Sync | Diff | Dirty))
}

/// As faixas à vista com os elementos na ordem; a peça que acabou de mudar ganha o brilho que some.
pub(super) fn assemble(view: &ViewLayout, mut parts: Parts, flash: Option<Change>) -> Vec<Line> {
    let lines = view.visible(|item| parts.has(item.kind()));
    lines.into_iter().map(|(slot, items)| {
        let mut name_at = None;
        let mut elements = Vec::new();
        let mut worktree: Option<Div> = None;
        for item in items {
            if item == row_layout::Item::Spacer { elements.push(div().flex_1().min_w(px(4.)).into_any_element()); continue; }
            let Some(element) = parts.take(item.kind()) else { continue };
            if item.kind() == ItemKind::Name { name_at = Some(elements.len()); }
            let element = match flash.filter(|c| c.piece == Some(item.kind())) { Some(c) => flashing(element, item.kind(), c.generation), None => element };
            if matches!(item.kind(), ItemKind::Sync | ItemKind::Diff) && let Some(chip) = worktree.take() {
                worktree = Some(chip.child(element));
                continue;
            }
            elements.extend(worktree.take().map(IntoElement::into_any_element));
            elements.push(element);
            if item.kind() == ItemKind::Branch {
                worktree = parts.worktree.take().map(|chip| div().min_w_0().max_w_full().flex().flex_wrap()
                    .items_center().gap(px(10.)).gap_y(px(2.)).child(chip));
            }
        }
        elements.extend(worktree.map(IntoElement::into_any_element));
        Line { slot, elements, name_at }
    }).collect()
}

/// A caixa do nome: encolhe antes das vizinhas até sobrar o mínimo de leitura, e daí em diante são elas que encolhem.
pub(super) fn name_box(name: &str) -> Div {
    let mut el = div().min_w(px((name.chars().count() as f32 * 7.).min(96.))).flex().items_center().gap(px(6.));
    el.style().flex_shrink = Some(1000.);
    el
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
/// `narrow`: a aba estreita, onde o texto some ou corta para sobrar o nome.
pub(super) fn state_end(state: StateShow, session: &SessionInfo, narrow: bool, mark: Option<AnyElement>) -> Option<AnyElement> {
    let waiting = session.waits_for_user();
    match state {
        StateShow::IconAtEnd => Some(session_tabs::beta_tab_end(&session.state, waiting, narrow, mark).into_any_element()),
        StateShow::Text => {
            let limited = session.limited == Some(true);
            let color = if waiting { theme::waiting() } else if session.state == "working" { theme::accent() } else { theme::faint() };
            Some(div().flex_shrink_0().when(narrow, |el| el.max_w(px(48.)).truncate()).text_size(px(10.5)).text_color(color)
                .child(tr(&format!("chip_{}", if limited { "limited" } else { session.shown_state() }))).into_any_element())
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

/// Rótulo com ícone, só o nome ou só o ícone (com a dica do nome); `tint` pinta o ícone (a cor da etiqueta da máquina).
pub(super) fn label(id: SharedString, icon: IconName, text: String, look: row_layout::LabelLook, size: f32, tint: Hsla) -> AnyElement {
    use row_layout::LabelLook::*;
    match look {
        IconOnly => div().id(id).flex_shrink_0().flex().child(chrome::small_icon(icon, size, tint))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)).into_any_element(),
        NameOnly => div().min_w_0().truncate().child(text).into_any_element(),
        IconAndName => div().min_w_0().flex().items_center().gap(px(4.))
            .child(chrome::small_icon(icon, size, tint)).child(div().min_w_0().truncate().child(text)).into_any_element(),
    }
}


/// Hora do selo de agendamento no fuso de `now`: só a hora no mesmo dia, dia e hora noutro; `None` sem próxima.
pub(super) fn scheduled_time<Tz: chrono::TimeZone>(next: Option<&str>, now: &chrono::DateTime<Tz>) -> Option<String>
where Tz::Offset: std::fmt::Display {
    let at = chrono::DateTime::parse_from_rfc3339(next?).ok()?.with_timezone(&now.timezone());
    Some(at.format(if at.date_naive() == now.date_naive() { "%H:%M" } else { "%d/%m %H:%M" }).to_string())
}

/// A dica e o texto lido do selo de agendamento, com a hora no fuso deste computador.
pub(super) fn scheduled_text(mark: &api::dto::ScheduledMark) -> String {
    scheduled_label(&mark.name, scheduled_time(mark.next_run_at.as_deref(), &chrono::Local::now()).as_deref())
}

fn scheduled_label(name: &str, time: Option<&str>) -> String {
    match time {
        Some(time) => tr_shared("scheduled_row_badge_next", &[("name", name), ("time", time)]),
        None => tr_shared("scheduled_row_badge", &[("name", name)]),
    }
}

/// O agendamento da sessão: relógio e a próxima hora, soltos como na linha da lista.
pub(crate) fn scheduled_mark(id: String, mark: &api::dto::ScheduledMark, icon: f32) -> Stateful<Div> {
    let time = scheduled_time(mark.next_run_at.as_deref(), &chrono::Local::now());
    let (name, tip_time) = (mark.name.clone(), time.clone());
    div().id(SharedString::from(id)).flex_shrink_0().flex().items_center().gap(px(4.))
        .child(chrome::small_icon(IconName::Clock, icon, theme::faint())).children(time)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(scheduled_label(&name, tip_time.as_deref())).build(window, cx))
}

/// O mesmo em selo, no visual do "Adormecida": a aba, a bandeja e a busca.
pub(super) fn scheduled_badge(id: String, mark: &api::dto::ScheduledMark) -> Stateful<Div> {
    scheduled_mark(id, mark, 10.).gap(px(3.)).px(px(5.)).py(px(1.)).rounded(px(6.))
        .bg(theme::raised()).border_1().border_color(theme::border()).text_size(px(10.)).text_color(theme::muted())
}

pub(super) fn questions_text(n: u32) -> String {
    if n == 1 { tr("row_layout_question_one") } else { tr("row_layout_questions_n").replace("{n}", &n.to_string()) }
}

pub(super) fn count_of(n: u32, total: u32) -> String { tr("row_layout_count").replace("{n}", &n.to_string()).replace("{total}", &total.to_string()) }

/// Se a sessão tem o dado da peça: o editor avisa quando nenhuma aberta tem.
pub(super) fn has_data(kind: ItemKind, s: &SessionInfo, multi: bool) -> bool {
    match kind {
        ItemKind::Number | ItemKind::Name | ItemKind::Spacer | ItemKind::Review => true,
        ItemKind::NoTerminal => s.headless,
        ItemKind::Badges => s.asleep || s.orq() || s.shared || s.owner.is_some() || s.scheduled.is_some(),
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
        ItemKind::Repo => s.repo.is_some(),
        ItemKind::Model => s.model.is_some() || crate::status::parse(s.status_line.as_deref(), Some(s)).is_some_and(|f| f.model.is_some()),
        ItemKind::Plan => s.plan_total.is_some_and(|t| t > 0),
        ItemKind::Loop => s.loop_iter.is_some(),
        ItemKind::Limit => s.limited == Some(true),
        ItemKind::Dirty => s.git_dirty.is_some_and(|n| n > 0),
        ItemKind::WorkingTime => s.state == "working",
        ItemKind::Waiting => s.waits_for_user(),
        ItemKind::Children => false,
        ItemKind::Ports => !s.ports.is_empty(),
        ItemKind::Queue => s.queue_waiting > 0,
        ItemKind::Cost => crate::status::parse(s.status_line.as_deref(), Some(s)).is_some_and(|f| f.cost_usd.is_some_and(|c| c > 0.)),
    }
}

/// A máquina da linha pela etiqueta dela (`/api/tags`); `color` `None` é a cor de sempre (servidor sem etiquetas).
pub(super) struct MachineTag { pub(super) name: String, pub(super) icon: IconName, pub(super) color: Option<Hsla> }

/// O que se sabe da máquina de uma linha: o evento `tags` dela e a entrada desta tela.
pub(super) struct MachineFacts<'a> {
    pub(super) event: Option<&'a tags::Event>,
    pub(super) label: &'a str,
    pub(super) address: &'a str,
    pub(super) id: &'a str,
}

/// A etiqueta da máquina na linha: nome, ícone e cor da etiqueta, como a placa das abas.
pub(super) fn machine_tag(facts: MachineFacts) -> MachineTag {
    let tag = facts.event.and_then(|e| e.machine.as_ref());
    MachineTag {
        name: tags::machine_name(tag, facts.label, facts.address),
        icon: tag.map_or(IconName::Monitor, |t| tags::machine_icon(&t.icon)),
        color: facts.event.map(|_| tag.and_then(|t| t.color.as_deref()).and_then(theme::tag_color).unwrap_or_else(|| theme::server_color(facts.id))),
    }
}

/// Código de ticket no começo da tarefa do grupo (`ticketCode` do core).
pub(super) fn ticket_code(task: &str) -> Option<&str> {
    let task = task.trim();
    grouping::code_end(task).map(|end| &task[..end])
}

/// "Enxugar linhas do grupo" numa linha dentro do bloco do grupo, com o código do grupo (`None` sem código).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GroupTrim<'a> { code: Option<&'a str> }

impl<'a> GroupTrim<'a> {
    /// `None` com a opção desligada, fora do bloco ou sem grupo (`look` é o `ListFrame::member_look` da linha).
    pub(super) fn of(on: bool, in_block: bool, look: Option<&'a grouping::GroupLook>) -> Option<Self> {
        look.filter(|_| on && in_block).map(|look| Self { code: look.code.as_deref() })
    }

    /// O nome sem o código do grupo na frente; a dica e a busca seguem com o inteiro.
    pub(super) fn name<'n>(&self, name: &'n str) -> &'n str { theme::trim_group_prefix(name, self.code) }

    /// A branch que só repete o código do grupo sai; quem chama a mantém quando a pessoa pôs a peça ali (`ViewLayout::picked`).
    pub(super) fn keeps_branch(&self, branch: &str) -> bool { !self.code.is_some_and(|code| code.eq_ignore_ascii_case(branch)) }

    /// A conta padrão não distingue ninguém dentro do grupo.
    pub(super) fn keeps_account(&self, conta: Option<&str>) -> bool { !default_account(conta) }
}

/// Chave e alvo do rótulo da atividade (`currentToolMessage` do core; casos em `groupLook.fixtures.json`).
pub(super) fn current_tool_message(tool: &CurrentTool) -> (String, Option<String>) {
    // Família que este app não conhece (servidor mais novo) chega como `Other`; nela e em `Mcp`, sem alvo, o nome da ferramenta.
    let family = tool.family.key();
    let named = matches!(tool.family, ToolFamily::Mcp | ToolFamily::Other).then(|| tool.name.trim()).filter(|n| !n.is_empty());
    match tool.target.as_deref().map(str::trim).filter(|t| !t.is_empty()).or(named) {
        Some(target) => (format!("current_tool_{family}"), Some(target.to_owned())),
        None => (format!("current_tool_{family}_bare"), None),
    }
}

/// "Editando app.rs": a atividade no idioma do app.
pub(super) fn current_tool_text(tool: &CurrentTool) -> String {
    match current_tool_message(tool) {
        (key, Some(target)) => tr_shared(&key, &[("target", &target)]),
        (key, None) => tr_shared(&key, &[]),
    }
}

/// O que a sessão está fazendo, com "O que está fazendo agora" ligado e só trabalhando.
pub(super) fn doing(session: &SessionInfo, options: row_layout::RowOptions) -> Option<String> {
    session.current_tool.as_ref().filter(|_| options.current_tool && session.state == "working").map(current_tool_text)
}

/// A etiqueta do grupo em pílula, na cor dele.
pub(super) fn tag_pill(label: String, color: Hsla, max_w: f32) -> Div {
    div().flex_shrink_0().max_w(px(max_w)).px(px(5.)).rounded(px(4.)).bg(color.opacity(0.16)).text_color(color).text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD).truncate().child(label)
}

/// Fundo de quem aguarda resposta com "Destacar quem aguarda resposta"; a aberta fica com o fundo de selecionada.
pub(super) fn ask_fill(on: bool, session: &SessionInfo, selected: bool) -> Option<Hsla> {
    asks(on, session, selected).then(|| theme::ask_highlight().opacity(0.14))
}

/// A espera tem linha própria, mesmo sem resumo, marca ou espaço ao lado do nome.
pub(super) fn waiting_position(layout: &ViewLayout, lines: &[Line]) -> usize {
    let summary = layout.shown_in(ItemKind::Summary);
    lines.iter().position(|line| Some(line.slot) == summary)
        .or_else(|| lines.iter().position(|line| line.name_at.is_some()).map(|i| i + 1))
        .unwrap_or(0)
}

/// Uma pergunta na sessão compartilhada para leitura espera o dono dela.
pub(super) fn waiting_for_me(session: &SessionInfo) -> bool {
    !session.read_only() && session.waits_for_user()
}

pub(super) fn row_ask_fill(on: bool, session: &SessionInfo) -> Option<Hsla> {
    (on && waiting_for_me(session)).then(|| theme::waiting().opacity(0.17))
}

fn asks(on: bool, session: &SessionInfo, selected: bool) -> bool { on && !selected && session.shown_state() == "awaiting_input" }

pub(super) fn small(text: String, color: Hsla) -> Div { div().flex_shrink_0().text_size(px(10.5)).text_color(color).child(text) }

/// Quem é esta máquina, lido uma vez por desenho da lista ou da barra de abas (`machine_api` clona a conexão): o
/// `machine_id` dela e as máquinas de endereço loopback.
pub(super) struct Here { pub(super) id: Option<String>, pub(super) loopback: HashSet<String> }

impl Here {
    /// A máquina `server` é outra (`tags::shows_machine`): com os dois identificadores compara-os, sem eles vale o loopback.
    pub(super) fn shows(&self, event: Option<&tags::Event>, server: &str) -> bool {
        tags::shows_machine(event.and_then(|e| e.machine_id.as_deref()), self.id.as_deref(), self.loopback.contains(server))
    }
}

impl Hangar {
    /// `Here`: o `machine_id` é o do evento `tags` da primeira máquina ligada de endereço loopback.
    pub(super) fn here(&self) -> Here {
        let keys: Vec<String> = self.servers.iter().filter(|s| !s.disabled).map(|s| servers::norm(&s.address))
            .filter(|key| self.machine_api(key).is_some_and(|api| api.is_loopback())).collect();
        let id = keys.first().and_then(|key| self.tags.get(key)).and_then(|t| t.machine_id.clone());
        Here { id, loopback: keys.into_iter().collect() }
    }

    /// A etiqueta da máquina `server` (`machine_tag`), sempre.
    pub(super) fn machine_tag_of(&self, server: &str) -> MachineTag {
        let entry = self.server_entry(server);
        machine_tag(MachineFacts { event: self.tags.get(server), label: entry.map_or("", |e| e.label.as_str()),
            address: entry.map_or(server, |e| e.address.as_str()), id: entry.map_or(server, |e| e.id.as_str()) })
    }

    /// A etiqueta da máquina `server` numa linha. Com `here` ("Máquina só quando é de fora"), a desta máquina some; sem ele,
    /// aparece sempre.
    pub(super) fn row_machine(&self, server: &str, here: Option<&Here>) -> Option<MachineTag> {
        here.is_none_or(|h| h.shows(self.tags.get(server), server)).then(|| self.machine_tag_of(server))
    }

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
        // Na aba as peças têm tamanho e cor próprios; na lista seguem os da linha.
        let tab = view.slots.iter().any(|(slot, _)| *slot == Slot::Main);
        let part = |text: String, color: Hsla| if tab { small(text, color) } else { div().flex_shrink_0().child(text) };
        let (size, width, height, weight) = if tab { (10.5, AGO_WIDTH, 14., FontWeight::MEDIUM) } else { (12.5, AGO_WIDTH + 12., 18., FontWeight::NORMAL) };
        let status = (shown(ItemKind::Model) || shown(ItemKind::Cost)).then(|| crate::status::parse(session.status_line.as_deref(), Some(session))).flatten();
        let model = status.as_ref().and_then(|s| s.model.clone()).or_else(|| session.model.clone());
        parts.put(ItemKind::Model, model.map(|m| {
            let effort = status.as_ref().and_then(|s| s.effort.clone());
            part(effort.map_or_else(|| m.clone(), |e| format!("{m} {e}")), theme::muted())
        }));
        parts.put(ItemKind::Plan, session.plan_total.filter(|t| *t > 0).map(|total| part(count_of(session.plan_done.unwrap_or(0), total), theme::muted())));
        parts.put(ItemKind::Loop, session.loop_iter.map(|n| part(session.loop_max.map_or_else(|| format!("↻ {n}"), |max| count_of(n, max)), theme::accent())));
        parts.put(ItemKind::Limit, (session.limited == Some(true)).then(|| part(session.limit_reset.clone()
            .map_or_else(|| tr("side_limited"), |r| tr("row_layout_limit_back").replace("{reset}", &r)), theme::limited())));
        parts.put(ItemKind::Dirty, session.git_dirty.filter(|n| *n > 0).map(|n| part(tr("row_layout_dirty_n").replace("{n}", &n.to_string()), theme::warning())));
        let working = session.state == "working" && session.limited != Some(true);
        let waiting = session.waits_for_user();
        let timed = (shown(ItemKind::WorkingTime) || shown(ItemKind::Waiting)) && (working || waiting);
        // Parada, ou sem os tempos à vista, sai do mapa: o próximo turno conta do zero, não do anterior.
        if !timed { self.sidebar.state_since.borrow_mut().remove(&target.id()); }
        let since = timed.then(|| self.state_since(target, if working { "working" } else { "waiting" }));
        // O tempo é pintado fora da área guardada: a caixa reserva a largura dele.
        let elapsed = |id: String, at, prefix: &str, color: Hsla| div().flex_shrink_0().flex().items_center().gap(px(3.)).child(part(tr(prefix), color))
            .child(div().w(px(width)).h(px(height)).flex_shrink_0()
                .child(self.ago_slot(panes::Area::Nav, id, at, None, chrome::ElapsedLook::Ago { size, color, weight })));
        parts.put(ItemKind::WorkingTime, since.filter(|_| working).map(|at| elapsed(format!("row-working-{key}"), at, "row_layout_working_since", theme::faint())));
        parts.put(ItemKind::Waiting, since.filter(|_| waiting && !working)
            .map(|at| elapsed(format!("row-waiting-{key}"), at, "row_layout_waiting_since", if tab { theme::waiting() } else { theme::faint() })));
        let kids = if shown(ItemKind::Children) { self.sessions_of(&target.server).iter().filter(|s| s.linked_by.as_deref() == Some(target.name.as_str())).count() } else { 0 };
        parts.put(ItemKind::Children, (kids > 0).then(|| part(tr("row_layout_children_n").replace("{n}", &kids.to_string()), theme::muted())));
        let ports: Vec<String> = session.ports.iter().take(2).map(|p| format!(":{}", p.port)).collect();
        parts.put(ItemKind::Ports, (!ports.is_empty()).then(|| part(ports.join(" "), theme::accent())));
        parts.put(ItemKind::Queue, (session.queue_waiting > 0).then(|| part(tr("row_layout_queue_n").replace("{n}", &session.queue_waiting.to_string()), theme::muted())));
        parts.put(ItemKind::Cost, status.and_then(|s| s.cost_usd).filter(|c| *c > 0.).map(|usd| part(self.money(usd), theme::muted())));
    }

    /// A mudança do editor que ainda brilha; fora do editor nada pisca.
    pub(super) fn row_flash(&self) -> Option<Change> {
        self.settings_ui.row_flash.filter(|(_, at)| at.elapsed() < FLASH).map(|(change, _)| change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn classic_lists_make_room_for_a_long_name_without_losing_the_other_fields() {
        use crate::appearance::{Appearance, with_test_appearance};
        use row_layout::{RowLayout, View};
        use ItemKind::*;
        for (view, width) in [(View::Sidebar, 280.), (View::Conversations, 420.)] {
            with_test_appearance(Appearance { sidebar_width: Some(width), ..Default::default() }, || {
                let rows = RowLayout::default_for(false);
                let layout = rows.view(view);
                let mut parts = Parts::default();
                parts.put(Name, Some(name_box("revisar-devolucoes-da-loja-principal")));
                for kind in [Account, Time, Group, Review, Machine, Branch, Summary] { parts.put(kind, Some(Empty)); }
                let shown = list_layout(layout, view, false).expect("faixa de detalhes flexível");
                assert_eq!(layout.shown_in(Review), Some(Slot::Line1));
                assert_eq!(shown.shown_in(Name), Some(Slot::Line1));
                assert_eq!(shown.shown_in(Time), Some(Slot::Line1));
                assert_eq!(shown.shown_in(Summary), Some(Slot::Line2));
                assert_eq!(shown.shown_in(Review), Some(Slot::Line3));
                assert_eq!(shown.shown_in(Group), (view == View::Sidebar).then_some(Slot::Line3));
                assert_eq!(shown.shown_in(Account), layout.shown_in(Account));
                let lines = assemble(&shown, parts, None);
                assert_eq!(lines[2].elements.len(), if view == View::Sidebar { 4 } else { 3 });
            });
        }
    }

    #[test]
    fn classic_lists_leave_compact_fixed_custom_and_empty_rows_alone() {
        use crate::appearance::{Appearance, Palette, with_test_appearance};
        use row_layout::{Height, RowLayout, View};
        let mut layout = RowLayout::default_for(false).sidebar;
        with_test_appearance(Appearance::default(), || {
            let mut parts = Parts::default();
            parts.put(ItemKind::Name, Some(Empty));
            let shown = list_layout(&layout, View::Sidebar, false).unwrap();
            assert_eq!(assemble(&shown, parts, None).len(), 1, "sem sinais não há faixa extra");
            assert!(list_layout(&layout, View::Sidebar, true).is_none());
            assert!(list_layout(&layout, View::Tabs, false).is_none());
            layout.height = Height::Same;
            assert!(list_layout(&layout, View::Sidebar, false).is_none());
            layout.height = Height::Fit;
            let from = layout.find(ItemKind::Review).unwrap();
            layout.move_item(from, (Slot::Line1, 0)).unwrap();
            assert!(list_layout(&layout, View::Sidebar, false).is_none());
        });
        with_test_appearance(Appearance { palette: Palette::Neutral, ..Default::default() }, || {
            assert!(list_layout(&RowLayout::default_for(false).sidebar, View::Sidebar, false).is_none());
        });
    }

    #[test]
    fn worktree_and_diff_can_wrap_after_the_branch_without_changing_the_saved_line() {
        let mut view = row_layout::RowLayout::default_for(false).sidebar;
        assert!(wraps_details(&view, Slot::Line3));
        let mut parts = Parts::default();
        for piece in [ItemKind::Folder, ItemKind::Branch, ItemKind::Sync, ItemKind::Diff] {
            parts.put(piece, Some(Empty));
        }
        parts.worktree = Some(Empty.into_any_element());
        let lines = assemble(&view, parts, None);
        let details = lines.iter().find(|line| line.slot == Slot::Line3).unwrap();
        // Pasta, branch e um bloco com a worktree e os dois indicadores do Git.
        assert_eq!(details.elements.len(), 3);
        assert_eq!(view.shown_in(ItemKind::Diff), Some(Slot::Line3));
        view.height = row_layout::Height::Same;
        assert!(!wraps_details(&view, Slot::Line3));
        view.height = row_layout::Height::Fit;
        view.add_spacer(Slot::Line3);
        assert!(!wraps_details(&view, Slot::Line3));
    }

    fn event(id: &str, tag: Option<tags::Tag>) -> tags::Event { tags::Event { machine_id: Some(id.into()), machine: tag, accounts: HashMap::new() } }

    fn facts(event: Option<&tags::Event>) -> MachineFacts<'_> {
        MachineFacts { event, label: "pc-sala", address: "https://casa.tail.ts.net", id: "srv-casa" }
    }

    fn grouped(name: &str, task: Option<&str>) -> SessionInfo {
        SessionInfo { name: name.into(), pair_gid: Some("g".into()), pair_task: task.map(Into::into), ..Default::default() }
    }

    /// O visual que a linha recebe da lista: `ListFrame::member_look`, com o grupo da própria linha.
    fn member(s: &SessionInfo) -> Option<grouping::GroupLook> { s.pair_gid.is_some().then(|| grouping::GroupLook::own(s)) }

    #[test]
    fn scheduled_badge_time_is_the_hour_today_and_day_and_hour_on_another_day() {
        let zone = chrono::FixedOffset::west_opt(3 * 3600).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-06T22:00:00-03:00").unwrap().with_timezone(&zone);
        assert_eq!(scheduled_time(Some("2026-12-06T23:30:00-03:00"), &now).as_deref(), Some("23:30"));
        // Mesmo instante em UTC já é outro dia lá, mas a hora vale no fuso deste computador.
        assert_eq!(scheduled_time(Some("2026-12-07T02:30:00Z"), &now).as_deref(), Some("23:30"));
        assert_eq!(scheduled_time(Some("2026-12-07T12:00:00Z"), &now).as_deref(), Some("07/12 09:00"));
        assert_eq!(scheduled_time(None, &now), None);
        assert_eq!(scheduled_time(Some("amanhã"), &now), None);
    }

    #[test]
    fn badges_piece_has_data_with_a_scheduled_mark() {
        let mark = api::dto::ScheduledMark { task: "t1".into(), name: "Diária".into(), next_run_at: None };
        assert!(!has_data(ItemKind::Badges, &SessionInfo::default(), false));
        assert!(has_data(ItemKind::Badges, &SessionInfo { scheduled: Some(mark), ..Default::default() }, false));
    }

    #[test]
    fn row_line_machine_uses_the_tag_name_icon_and_color() {
        let casa = event("casa", Some(tags::Tag { name: "Casa".into(), icon: "house".into(), color: Some("green".into()) }));
        let got = machine_tag(facts(Some(&casa)));
        assert_eq!(got.name, "Casa");
        assert!(matches!(got.icon, IconName::House));
        assert_eq!(got.color, theme::tag_color("green"));
        // Sem cor escolhida, a automática da máquina, a mesma da placa das abas.
        let plain = event("casa", Some(tags::Tag { name: "".into(), icon: "server".into(), color: None }));
        let got = machine_tag(facts(Some(&plain)));
        assert_eq!(got.name, "pc-sala");
        assert!(matches!(got.icon, IconName::Server));
        assert_eq!(got.color, Some(theme::server_color("srv-casa")));
        // Servidor sem o evento `tags`: o nome desta tela e o ícone de sempre, sem cor própria.
        let old = machine_tag(facts(None));
        assert_eq!(old.name, "pc-sala");
        assert!(matches!(old.icon, IconName::Monitor));
        assert_eq!(old.color, None);
    }

    #[test]
    fn row_line_machine_remote_only_hides_this_machine() {
        let casa = event("casa", None);
        let here = |id: Option<&str>, loopback: bool| Here { id: id.map(str::to_owned),
            loopback: if loopback { HashSet::from(["srv".to_owned()]) } else { HashSet::new() } };
        assert!(!here(Some("casa"), false).shows(Some(&casa), "srv"));
        assert!(here(Some("notebook"), true).shows(Some(&casa), "srv"));
        // Sem identificador, vale o loopback.
        assert!(!here(None, true).shows(None, "srv"));
        assert!(here(None, false).shows(None, "srv"));
    }

    #[test]
    fn row_line_ticket_code_like_the_core() {
        assert_eq!(ticket_code("ABC-1234 tela X"), Some("ABC-1234"));
        assert_eq!(ticket_code(" ABC-12 "), Some("ABC-12"));
        assert_eq!(ticket_code("ABC-12x"), None);
        assert_eq!(ticket_code("tela nova"), None);
        assert_eq!(ticket_code(""), None);
    }

    #[test]
    fn row_line_group_trim_drops_what_repeats_the_group() {
        let s = grouped("ABC-12-front", Some("ABC-12 tela nova"));
        let look = member(&s);
        let trim = GroupTrim::of(true, true, look.as_ref()).unwrap();
        assert_eq!(trim.name(&s.name), "front");
        assert!(!trim.keeps_branch("abc-12"));
        assert!(trim.keeps_branch("feat/front"));
        assert!(!trim.keeps_account(Some("claude:/home/j/.claude")));
        assert!(!trim.keeps_account(Some("codex:/home/j/.codex/")));
        assert!(trim.keeps_account(Some("claude:/home/j/.claude-200-2")));
        assert!(trim.keeps_account(Some("chave:proxy")), "motor não é conta padrão");
        assert!(GroupTrim::of(false, true, look.as_ref()).is_none());
        assert!(GroupTrim::of(true, false, look.as_ref()).is_none(), "fora do bloco (Ocultas) nada sai");
        assert!(GroupTrim::of(true, true, member(&SessionInfo { pair_gid: None, ..s.clone() }).as_ref()).is_none());
        // Tarefa sem código de ticket: o nome e a branch ficam.
        let loose = grouped("tela-front", Some("tela nova"));
        let loose_look = member(&loose);
        let trim = GroupTrim::of(true, true, loose_look.as_ref()).unwrap();
        assert_eq!(trim.name(&loose.name), "tela-front");
        assert!(trim.keeps_branch("tela"));
    }

    #[test]
    fn row_line_current_tool_follows_the_shared_fixture() {
        let all: Value = serde_json::from_str(include_str!("../../../packages/core/src/groupLook.fixtures.json")).unwrap();
        for case in all["currentTool"].as_array().unwrap() {
            let tool: CurrentTool = serde_json::from_value(case["tool"].clone()).unwrap();
            let (key, target) = current_tool_message(&tool);
            assert_eq!(key, case["key"].as_str().unwrap(), "{case}");
            assert_eq!(target.as_deref(), case["params"].get("target").and_then(Value::as_str), "{case}");
        }
    }

    #[test]
    fn waiting_label_stays_above_the_question_or_below_the_name_without_a_summary() {
        let mut view = row_layout::RowLayout::default_for(false).sidebar;
        let line = |slot, name_at| Line { slot, name_at, elements: Vec::new() };
        let lines = [line(Slot::Line1, Some(0)), line(Slot::Line2, None), line(Slot::Line3, None)];
        assert_eq!(waiting_position(&view, &lines), 1);
        view.place(ItemKind::Summary, Slot::Line3).unwrap();
        assert_eq!(waiting_position(&view, &lines), 2);
        assert_eq!(waiting_position(&view, &lines[..1]), 1);
        view.place(ItemKind::Summary, Slot::Hidden).unwrap();
        assert_eq!(waiting_position(&view, &lines), 1);
    }

    #[test]
    fn pending_questions_and_lettered_replies_get_the_same_background_as_a_prompt() {
        for session in [
            SessionInfo { state: "working".into(), pending_questions: 1, ..Default::default() },
            SessionInfo { state: "idle".into(), awaiting_reply: true, ..Default::default() },
            SessionInfo { state: "awaiting_input".into(), ..Default::default() },
        ] {
            assert!(row_ask_fill(true, &session).is_some());
            assert!(row_ask_fill(false, &session).is_none());
        }
        let guest = SessionInfo { guest_kind: Some("pair".into()), state: "awaiting_input".into(), ..Default::default() };
        assert!(!waiting_for_me(&guest));
        assert!(row_ask_fill(true, &guest).is_none());
        assert!(row_ask_fill(true, &SessionInfo { state: "idle".into(), ..Default::default() }).is_none());
    }

    #[test]
    fn row_line_ask_fill_only_for_who_waits() {
        let waiting = SessionInfo { state: "awaiting_input".into(), ..Default::default() };
        assert!(ask_fill(true, &waiting, false).is_some());
        assert!(ask_fill(false, &waiting, false).is_none());
        assert!(ask_fill(true, &waiting, true).is_none(), "a aberta fica com o fundo de selecionada");
        assert!(ask_fill(true, &SessionInfo { state: "working".into(), ..Default::default() }, false).is_none());
    }
}
