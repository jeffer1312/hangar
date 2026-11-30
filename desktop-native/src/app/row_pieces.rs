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

/// Rótulo com ícone, só o nome ou só o ícone (com a dica do nome); `tint` pinta o ícone (a cor da etiqueta da máquina).
pub(super) fn label(id: SharedString, icon: IconName, text: String, look: row_layout::LabelLook, size: f32, tint: Hsla) -> AnyElement {
    use row_layout::LabelLook::*;
    match look {
        IconOnly => div().id(id).flex_shrink_0().flex().child(chrome::small_icon(icon, size, tint))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)).into_any_element(),
        NameOnly => div().min_w_0().truncate().child(text).into_any_element(),
        IconAndName => div().min_w_0().flex().items_center().gap(px(3.))
            .child(chrome::small_icon(icon, size, tint)).child(div().min_w_0().truncate().child(text)).into_any_element(),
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

/// A máquina da linha pela etiqueta dela (`/api/tags`); `color` `None` é a cor de sempre (servidor sem etiquetas).
pub(super) struct MachineTag { pub(super) name: String, pub(super) icon: IconName, pub(super) color: Option<Hsla> }

/// O que se sabe da máquina de uma linha: o evento `tags` dela, a entrada desta tela e quem é esta máquina.
pub(super) struct MachineFacts<'a> {
    pub(super) event: Option<&'a tags::Event>,
    pub(super) label: &'a str,
    pub(super) address: &'a str,
    pub(super) id: &'a str,
    pub(super) local_id: Option<&'a str>,
    pub(super) loopback: bool,
}

/// A etiqueta da máquina na linha: nome, ícone e cor da etiqueta, como a placa das abas. Com `remote_only` a desta
/// máquina fica de fora (`tags::shows_machine`).
pub(super) fn machine_tag(facts: MachineFacts, remote_only: bool) -> Option<MachineTag> {
    if remote_only && !tags::shows_machine(facts.event.and_then(|e| e.machine_id.as_deref()), facts.local_id, facts.loopback) { return None; }
    let tag = facts.event.and_then(|e| e.machine.as_ref());
    Some(MachineTag {
        name: tags::machine_name(tag, facts.label, facts.address),
        icon: tag.map_or(IconName::Monitor, |t| tags::machine_icon(&t.icon)),
        color: facts.event.map(|_| tag.and_then(|t| t.color.as_deref()).and_then(theme::tag_color).unwrap_or_else(|| theme::server_color(facts.id))),
    })
}

/// Código de ticket no começo da tarefa do grupo (`ticketCode` do core).
pub(super) fn ticket_code(task: &str) -> Option<&str> {
    let task = task.trim();
    // `split_code` devolve o rótulo inteiro tanto sem código quanto com o código sozinho: o pedaço a mais separa os dois.
    let probe = format!("{task} ·");
    let len = grouping::split_code(&probe).0.len();
    (len < probe.len()).then(|| &task[..len])
}

/// "Enxugar linhas do grupo" numa linha dentro do bloco do grupo, com o código do grupo (`None` sem código).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GroupTrim<'a> { code: Option<&'a str> }

impl<'a> GroupTrim<'a> {
    /// `None` com a opção desligada, fora do bloco ou sem grupo.
    pub(super) fn of(on: bool, in_block: bool, session: &'a SessionInfo) -> Option<Self> {
        (on && in_block && session.pair_gid.is_some()).then(|| Self { code: session.pair_task.as_deref().and_then(ticket_code) })
    }

    /// O nome sem o código do grupo na frente; a dica e a busca seguem com o inteiro.
    pub(super) fn name<'n>(&self, name: &'n str) -> &'n str { theme::trim_group_prefix(name, self.code) }

    /// A branch que só repete o código do grupo sai.
    pub(super) fn keeps_branch(&self, branch: &str) -> bool { !self.code.is_some_and(|code| code.eq_ignore_ascii_case(branch)) }

    /// A conta padrão não distingue ninguém dentro do grupo.
    pub(super) fn keeps_account(&self, conta: Option<&str>) -> bool { !default_account(conta) }
}

/// Chave e alvo do rótulo da atividade (`currentToolMessage` do core; casos em `groupLook.fixtures.json`).
pub(super) fn current_tool_message(tool: &CurrentTool) -> (String, Option<String>) {
    const FAMILIES: [&str; 9] = ["read", "edit", "create", "search", "run", "agent", "mcp", "web", "other"];
    // Família que este app não conhece (servidor mais novo) vale `other`; nela e em `mcp`, sem alvo, o nome da ferramenta.
    let family = FAMILIES.into_iter().find(|f| *f == tool.family).unwrap_or("other");
    let named = matches!(family, "mcp" | "other").then(|| tool.name.trim()).filter(|n| !n.is_empty());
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

/// Fundo de quem aguarda resposta com "Destacar quem aguarda resposta"; a aberta fica com o fundo de selecionada.
pub(super) fn ask_fill(on: bool, session: &SessionInfo, selected: bool) -> Option<Hsla> {
    (on && !selected && session.state == "awaiting_input").then(|| theme::ask_highlight().opacity(0.14))
}

fn small(text: String, color: Hsla) -> Div { div().flex_shrink_0().text_size(px(10.5)).text_color(color).child(text) }

/// Quem é esta máquina, lido uma vez por desenho da lista (`machine_api` clona a conexão): o `machine_id` dela e as máquinas
/// de endereço loopback.
pub(super) struct Here { pub(super) id: Option<String>, pub(super) loopback: HashSet<String> }

impl Hangar {
    /// `Here` pelo mesmo critério de `local_machine_id`: a primeira máquina ligada de endereço loopback.
    pub(super) fn here(&self) -> Here {
        let keys: Vec<String> = self.servers.iter().filter(|s| !s.disabled).map(|s| servers::norm(&s.address))
            .filter(|key| self.machine_api(key).is_some_and(|api| api.is_loopback())).collect();
        let id = keys.first().and_then(|key| self.tags.get(key)).and_then(|t| t.machine_id.clone());
        Here { id, loopback: keys.into_iter().collect() }
    }

    /// A etiqueta da máquina `server` numa linha (`machine_tag`). Com `here` ("Máquina só quando é de fora"), a desta máquina
    /// some; sem ele, aparece sempre.
    pub(super) fn row_machine(&self, server: &str, here: Option<&Here>) -> Option<MachineTag> {
        let entry = self.server_entry(server);
        machine_tag(MachineFacts { event: self.tags.get(server), label: entry.map_or("", |e| e.label.as_str()),
            address: entry.map_or(server, |e| e.address.as_str()), id: entry.map_or(server, |e| e.id.as_str()),
            local_id: here.and_then(|h| h.id.as_deref()), loopback: here.is_some_and(|h| h.loopback.contains(server)) }, here.is_some())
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn event(id: &str, tag: Option<tags::Tag>) -> tags::Event { tags::Event { machine_id: Some(id.into()), machine: tag, accounts: HashMap::new() } }

    fn facts<'a>(event: Option<&'a tags::Event>, local_id: Option<&'static str>, loopback: bool) -> MachineFacts<'a> {
        MachineFacts { event, label: "pc-sala", address: "https://casa.tail.ts.net", id: "srv-casa", local_id, loopback }
    }

    fn grouped(name: &str, task: Option<&str>) -> SessionInfo {
        SessionInfo { name: name.into(), pair_gid: Some("g".into()), pair_task: task.map(Into::into), ..Default::default() }
    }

    #[test]
    fn row_line_machine_uses_the_tag_name_icon_and_color() {
        let casa = event("casa", Some(tags::Tag { name: "Casa".into(), icon: "house".into(), color: Some("green".into()) }));
        let got = machine_tag(facts(Some(&casa), Some("notebook"), false), false).unwrap();
        assert_eq!(got.name, "Casa");
        assert!(matches!(got.icon, IconName::House));
        assert_eq!(got.color, theme::tag_color("green"));
        // Sem cor escolhida, a automática da máquina, a mesma da placa das abas.
        let plain = event("casa", Some(tags::Tag { name: "".into(), icon: "server".into(), color: None }));
        let got = machine_tag(facts(Some(&plain), None, false), false).unwrap();
        assert_eq!(got.name, "pc-sala");
        assert!(matches!(got.icon, IconName::Server));
        assert_eq!(got.color, Some(theme::server_color("srv-casa")));
        // Servidor sem o evento `tags`: o nome desta tela e o ícone de sempre, sem cor própria.
        let old = machine_tag(facts(None, None, false), false).unwrap();
        assert_eq!(old.name, "pc-sala");
        assert!(matches!(old.icon, IconName::Monitor));
        assert_eq!(old.color, None);
    }

    #[test]
    fn row_line_machine_remote_only_hides_this_machine() {
        let casa = event("casa", None);
        assert!(machine_tag(facts(Some(&casa), Some("casa"), false), true).is_none());
        assert!(machine_tag(facts(Some(&casa), Some("notebook"), true), true).is_some());
        assert!(machine_tag(facts(Some(&casa), Some("casa"), false), false).is_some(), "desligada, a desta máquina aparece");
        // Sem identificador, vale o loopback.
        assert!(machine_tag(facts(None, None, true), true).is_none());
        assert!(machine_tag(facts(None, None, false), true).is_some());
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
        let trim = GroupTrim::of(true, true, &s).unwrap();
        assert_eq!(trim.name(&s.name), "front");
        assert!(!trim.keeps_branch("abc-12"));
        assert!(trim.keeps_branch("feat/front"));
        assert!(!trim.keeps_account(Some("claude:/home/j/.claude")));
        assert!(!trim.keeps_account(Some("codex:/home/j/.codex/")));
        assert!(trim.keeps_account(Some("claude:/home/j/.claude-200-2")));
        assert!(trim.keeps_account(Some("chave:proxy")), "motor não é conta padrão");
        assert!(GroupTrim::of(false, true, &s).is_none());
        assert!(GroupTrim::of(true, false, &s).is_none(), "fora do bloco (Ocultas) nada sai");
        assert!(GroupTrim::of(true, true, &SessionInfo { pair_gid: None, ..s.clone() }).is_none());
        // Tarefa sem código de ticket: o nome e a branch ficam.
        let loose = grouped("tela-front", Some("tela nova"));
        let trim = GroupTrim::of(true, true, &loose).unwrap();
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
    fn row_line_ask_fill_only_for_who_waits() {
        let waiting = SessionInfo { state: "awaiting_input".into(), ..Default::default() };
        assert!(ask_fill(true, &waiting, false).is_some());
        assert!(ask_fill(false, &waiting, false).is_none());
        assert!(ask_fill(true, &waiting, true).is_none(), "a aberta fica com o fundo de selecionada");
        assert!(ask_fill(true, &SessionInfo { state: "working".into(), ..Default::default() }, false).is_none());
    }
}
