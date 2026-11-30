//! Abas horizontais: o grupo ocupa uma pilha sem desnível vertical.
use super::*;
use super::grouping::{Member, Row, global_groups};
use super::sidebar::Target;

pub(super) struct TabGroup {
    pub(super) label: Option<String>,
    pub(super) members: Vec<Target>,
    /// O primeiro membro abriu os outros (filhas ligadas) ou é o líder `orq`: o grupo vira uma aba só, a dele.
    pub(super) mother: bool,
    /// Chave do grupo no modelo global (`GlobalGroup::key`); aba solta não tem.
    pub(super) key: Option<String>,
}

/// O que cada grupo diz de quem deve ficar na frente, juntado das linhas dele.
#[derive(Default)]
struct Hints {
    /// (filha, quem a abriu); o vínculo é só local, então quem abriu está na máquina da filha.
    openers: Vec<(Target, Target)>,
    /// Quem formou o grupo, pelo `pair_lead` da primeira linha que o traz.
    formed_by: Option<Target>,
    orq: bool,
}

pub(super) fn reveal_offset(current: f32, viewport: (f32, f32), tab: (f32, f32)) -> f32 {
    if tab.0 + current < viewport.0 { viewport.0 - tab.0 }
    else if tab.1 + current > viewport.1 { viewport.1 - tab.1 }
    else { current }
}

/// Espera a pessoa: pergunta, permissão ou menu aberto. Na ordem da barra vem antes das que trabalham, como na lista.
fn waits(s: &SessionInfo) -> bool { s.state == "awaiting_input" || s.pending_questions > 0 }

pub(super) fn bar_height() -> f32 { if appearance::get().tabs_full { 64. } else { 56. } }
/// 8 px de folga em cima e embaixo: a máquina fica montada na borda de cima e as filhas do grupo na de baixo, metade para fora.
pub(super) fn tab_height() -> f32 { bar_height() - 16. }
const KID_CHIP: f32 = 14.;
/// Etiquetas de filhas à vista na borda; o resto vira "+N".
const KID_CHIPS: usize = 3;

/// Um pedaço da placa: o ícone (ou o logo do provider da conta), a cor dele e o nome.
pub(crate) enum PlateMark { Icon(IconName), Provider(String), None }
pub(crate) struct PlateSegment { pub(crate) mark: PlateMark, pub(crate) color: Hsla, pub(crate) name: String }

/// A placa no canto direito da borda de cima: a máquina (quando é outra) e a conta. O fundo cheio corta a linha da borda
/// atrás do texto.
pub(crate) fn plate(machine: Option<PlateSegment>, account: Option<PlateSegment>, on: bool) -> Div {
    plate_segments(machine.into_iter().chain(account).collect(), on)
}

/// A placa com os pedaços na ordem dada.
pub(crate) fn plate_segments(segments: Vec<PlateSegment>, on: bool) -> Div {
    let segment = |s: PlateSegment| div().min_w_0().flex().items_center().gap(px(3.))
        .child(match s.mark {
            PlateMark::Icon(icon) => chrome::small_icon(icon, 9., s.color).into_any_element(),
            PlateMark::Provider(provider) => super::tags::provider_mark(&provider, 9., s.color),
            PlateMark::None => div().into_any_element(),
        })
        .when(!s.name.is_empty(), |el| el.child(div().min_w_0().truncate().child(s.name)));
    div().absolute().top(px(-6.)).right(px(8.)).max_w(px(180.)).px(px(4.)).h(px(12.)).flex().items_center().gap(px(6.))
        .rounded(px(3.)).bg(theme::background().alpha(1.)).text_size(px(9.)).line_height(px(12.))
        .text_color(if on { theme::accent_text() } else { theme::muted() })
        .children(segments.into_iter().map(segment))
}

/// Contexto usado da sessão, em %: o que o backend leu do transcript, senão o da linha de status (a ordem do PWA e do
/// Expo). Sem a sessão no `parse`: o transcript já foi consultado aqui.
pub(super) fn context_pct(session: &SessionInfo) -> Option<f64> {
    session.context.as_ref().filter(|c| c.window > 0.).map(|c| (c.used / c.window * 100.).clamp(0., 100.))
        .or_else(|| crate::status::parse(session.status_line.as_deref(), None)?.ctx_pct)
}

/// O que a placa lê das máquinas, uma vez por desenho da barra: o `machine_id` desta máquina e quais máquinas das abas
/// estão em loopback.
struct PlateMachines { local_id: Option<String>, loopback: HashSet<String>, frame: super::grouping::ListFrame }

/// Conta e contexto no rótulo da aba: placa e anel são só desenho.
fn speak_extras(label: &mut String, account: Option<String>, pct: Option<f64>) {
    let ring = pct.map(|p| tr_shared("tags_context_ring", &[("pct", &p.round().to_string())]));
    for extra in [account, ring].into_iter().flatten() { label.push_str(&format!(" · {extra}")); }
}

/// O anel de contexto logo fora do avatar, sem mudar a medida da aba; sem dado, nenhum anel.
pub(crate) fn with_context_ring(mark: AnyElement, pct: Option<f64>, side: f32) -> AnyElement {
    const GAP: f32 = 3.;
    let Some(pct) = pct else { return mark };
    div().relative().size(px(side)).flex_shrink_0()
        .child(div().absolute().top(px(-GAP)).left(px(-GAP)).child(chrome::ring_sized(Some(pct), side + 2. * GAP, side + 2. * GAP - 1., 1.5)))
        .child(mark).into_any_element()
}

/// O pedaço do nome de cada filha que a distingue: tira o começo (até um `-`/`_`) que ela divide com outro nome do
/// grupo, sem diferenciar maiúsculas. `ABC-42-backend` ao lado de `ABC-42-Lead` vira `backend`.
pub(super) fn short_names(names: &[&str]) -> Vec<String> {
    names.iter().enumerate().map(|(i, name)| {
        let cut = names.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, other)| {
            let common = name.chars().zip(other.chars()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
            name.char_indices().take(common).filter(|(_, c)| matches!(c, '-' | '_')).map(|(at, _)| at + 1).last().unwrap_or(0)
        }).max().unwrap_or(0);
        let rest = &name[cut..];
        let rest = if rest.is_empty() { *name } else { rest };
        if rest.chars().count() > 12 { format!("{}…", rest.chars().take(11).collect::<String>()) } else { rest.to_owned() }
    }).collect()
}

/// Toda aba tem a mesma largura; o nome e a linha de baixo cortam com reticências.
const TAB_WIDTH: f32 = 240.;
/// Na conversa nova a aba solta leva o estado dentro dela: cresce para caber o nome inteiro ao lado.
const BETA_TAB_WIDTH: f32 = 300.;
const REAR_WIDTH: f32 = 88.;
const OVERLAP: f32 = 12.;

// Partes da aba por dado simples, sem foco nem clique: a barra põe os dois, a miniatura das novidades (`crate::news`)
// usa as mesmas sem nenhum.

/// A caixa da aba: medida, borda e as cores de aberta, de grupo ou solta.
pub(crate) fn tab_frame(on: bool, grouped: bool, compact: bool, waiting: bool) -> Div {
    // Conversa nova: a aba aberta fica neutra com um traço embaixo, e o contorno colorido passa a ser só da que espera
    // resposta, em ciano: selecionada e "precisa de mim" deixam de se confundir. A solta fica mais larga, com o estado
    // dentro dela.
    let beta = appearance::conversation_beta();
    let roomy = beta && !grouped;
    div().flex_shrink_0().w(px(if roomy { BETA_TAB_WIDTH } else { TAB_WIDTH })).h(px(tab_height())).px(px(8.))
        .when(roomy, |el| el.pr(px(12.)))
        .when(compact, |el| el.pl(px(20.)))
        .flex().items_center().gap(px(if compact { 4. } else if roomy { 10. } else { 6. })).rounded(px(if roomy { 10. } else { 6. })).border_1()
        .map(|el| if beta && on {
            el.relative().bg(theme::text().alpha(0.08)).border_color(transparent_black()).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD)
                .child(div().absolute().left(px(4.)).right(px(4.)).bottom(px(-1.)).h(px(2.)).rounded_full().bg(theme::accent()))
        } else if beta && waiting { el.bg(theme::waiting().alpha(0.10)).border_color(theme::waiting().alpha(0.55)).text_color(theme::text()) }
            else if roomy { el.border_color(theme::border()).text_color(theme::text()) }
            else if on { el.bg(theme::accent_dim()).border_color(theme::accent()).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD) }
            else if grouped { el.bg(theme::raised()).border_color(theme::border()).text_color(theme::muted()) }
            // Toda aba tem a borda à vista; a solta fica sem fundo, o que a separa da de grupo.
            else { el.border_color(theme::border_strong()).text_color(theme::muted()) })
}

/// Conversa nova: o fim da aba, com o ícone do estado; a que espera resposta diz isso em ciano ao lado dele.
pub(crate) fn beta_tab_end(state: &str, waiting: bool, mark: Option<AnyElement>) -> Div {
    let icon = if waiting { Some(chrome::small_icon(IconName::MessageCircle, 14., theme::waiting()).into_any_element()) }
        else if state == "working" { mark }
        else if state == "idle" { Some(chrome::small_icon(IconName::CircleCheck, 14., theme::faint()).into_any_element()) }
        else { None };
    div().flex_shrink_0().flex().items_center().gap(px(8.)).text_size(px(12.5)).font_weight(FontWeight::NORMAL)
        .children(icon.map(|icon| div().size(px(16.)).flex().items_center().justify_center().child(icon)))
        .when(waiting, |el| el.child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::waiting()).child(tr("beta_chip_awaiting_input"))))
}

/// O nome da aba, com o rótulo do grupo em cima, a marca sem terminal ao lado e a linha de baixo.
pub(crate) fn tab_title(name: String, group_label: Option<&str>, grouped: bool, full: bool, meta: Option<Div>) -> Div {
    div().min_w_0().overflow_hidden().flex_1().flex().flex_col().when(full, |el| el.gap(px(1.)))
        .when_some(group_label, |el, text| el.child(div().truncate().text_size(px(9.)).line_height(px(11.))
            .text_color(theme::accent_text()).child(text.to_owned())))
        .child(div().min_w_0().flex().items_center().gap(px(4.))
            // Conversa nova: o nome da aba solta em 14 px, como no mockup.
            .child(div().min_w_0().truncate().text_size(px(if grouped { 11. } else if appearance::conversation_beta() { 14. } else { 13. }))
                .line_height(px(if !grouped && appearance::conversation_beta() { 18. } else { 14. })).child(name)))
        .children(meta)
}

impl TabGroup {
    fn slot(&self, index: usize) -> Option<(f32, f32)> {
        let label = self.label.as_deref()?;
        let front = (label.chars().count() as f32 * 4.5 + 32.).clamp(132., 184.);
        Some(if index == 0 { (0., front) } else { (front - OVERLAP + (index - 1) as f32 * (REAR_WIDTH - OVERLAP), REAR_WIDTH) })
    }
}

/// Uma faixa por grupo do modelo global: membros de máquinas diferentes do mesmo grupo dividem a faixa. `chosen` é a
/// principal escolhida à mão por chave de grupo.
pub(super) fn groups(entries: Vec<(Target, &SessionInfo)>, ids: &HashMap<String, String>, chosen: &HashMap<String, Target>) -> Vec<TabGroup> {
    let rows: Vec<Row> = entries.iter().map(|(t, s)| Row { server: &t.server, session: s, invite: false }).collect();
    let mut keys: HashMap<Target, String> = HashMap::new();
    for g in global_groups(&rows, ids) {
        for m in g.members {
            if let Member::Here { server, name } = m { keys.insert(Target { server, name }, g.key.clone()); }
        }
    }
    let mut out: Vec<TabGroup> = Vec::new();
    let mut indexes = HashMap::new();
    let mut hints: Vec<Hints> = Vec::new();
    for (target, session) in entries {
        let Some(key) = keys.get(&target).cloned() else {
            out.push(TabGroup { label: None, members: vec![target], mother: false, key: None });
            hints.push(Hints::default());
            continue;
        };
        let index = *indexes.entry(key.clone()).or_insert_with(|| {
            out.push(TabGroup { label: Some(String::new()), members: Vec::new(), mother: false, key: Some(key) });
            hints.push(Hints::default());
            out.len() - 1
        });
        let group = &mut out[index];
        if group.label.as_ref().is_some_and(|s| s.is_empty()) {
            group.label = Some(session.pair_task.as_deref().unwrap_or("").trim().to_owned());
        }
        let hint = &mut hints[index];
        if let Some(parent) = session.linked_by.as_deref() { hint.openers.push((target.clone(), Target::new(&target.server, parent))); }
        if let Some(lead) = session.pair_lead.as_deref() { hint.formed_by.get_or_insert_with(|| Target::new(&target.server, lead)); }
        if session.orq() {
            hint.orq = true;
            group.mother = true;
            group.members.insert(0, target);
        } else { group.members.push(target); }
    }
    for (group, hint) in out.iter_mut().zip(hints) {
        // Parceiro em máquina que esta barra não mostra: sobra um membro, que é aba solta, sem a pilha estreita do grupo.
        if group.members.len() < 2 { group.mother = false; group.label = None; continue; }
        if group.label.as_ref().is_some_and(|s| s.is_empty()) {
            group.label = Some(group.members.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "));
        }
        let openers = &hint.openers;
        let at = |t: &Target| group.members.iter().position(|m| m == t);
        // Numa cadeia (A abriu B, B abriu C) a mãe é a do topo: quem abriu e não foi aberta por ninguém do grupo.
        let opened = |t: &Target| openers.iter().any(|(child, parent)| child == t && group.members.contains(parent));
        let opener = |t: &Target| openers.iter().any(|(_, parent)| parent == t);
        // A escolhida à mão vence; depois o líder `orq` (já na frente), quem formou o grupo e o topo da cadeia.
        let front = group.key.as_ref().and_then(|k| chosen.get(k)).and_then(at)
            .or(hint.orq.then_some(0))
            .or_else(|| hint.formed_by.as_ref().and_then(at))
            .or_else(|| group.members.iter().position(|t| opener(t) && !opened(t)))
            .or_else(|| group.members.iter().position(|t| opener(t)));
        if let Some(front) = front {
            let mother = group.members.remove(front);
            group.members.insert(0, mother);
        }
        // Todo grupo é uma aba só. Sem nenhuma dessas, a principal é a primeira da lista: a sessão não diz quando
        // nasceu.
        group.mother = true;
    }
    // Grupos primeiro, cada um na ordem da lista; as abas soltas depois.
    out.sort_by_key(|group| !group.mother);
    out
}

/// O que a aba-mãe mostra do grupo: a etiqueta gravada (pílula e leitor de tela), e se o nome do grupo leva a cor dele, que
/// só vem com "Cor por grupo" das abas.
fn mother_group_tag(look: &super::grouping::GroupLook, colors: bool) -> (Option<String>, bool) {
    (look.tag.as_ref().and_then(|t| t.label.clone()), colors)
}

impl Hangar {
    /// Lido por barra, e não por aba: `machine_api` clona a conexão. "Esta máquina" é a de endereço loopback; o
    /// `machine_id` do evento dela é o que a placa compara.
    fn plate_machines(&self, bands: &[TabGroup]) -> PlateMachines {
        let loopback_of = |key: &str| self.machine_api(key).is_some_and(|api| api.is_loopback());
        let local_id = self.local_machine_id();
        // Só máquina com evento `tags` chega a comparar; a sem ele desenha a legenda antiga.
        let keys: HashSet<&str> = bands.iter().flat_map(|g| &g.members).map(|t| t.server.as_str())
            .filter(|key| self.tags.contains_key(*key)).collect();
        // O visual dos grupos e as opções das abas, também lidos uma vez por barra.
        let frame = self.list_frame(crate::row_layout::View::Tabs, crate::row_layout::shared().tabs.options);
        PlateMachines { local_id, loopback: keys.into_iter().filter(|key| loopback_of(*key)).map(str::to_owned).collect(), frame }
    }

    /// O `machine_id` desta máquina: o do evento `tags` da máquina de endereço loopback.
    pub(super) fn local_machine_id(&self) -> Option<String> {
        self.servers.iter().filter(|s| !s.disabled).map(|s| servers::norm(&s.address))
            .find(|key| self.machine_api(key).is_some_and(|api| api.is_loopback())).and_then(|key| self.tags.get(&key)).and_then(|t| t.machine_id.clone())
    }

    /// A placa da aba e, para a leitura de tela (que não vê a placa), a conta dela; a máquina o rótulo da aba já diz.
    /// Máquina sem o evento `tags` (servidor antigo) fica como antes: só a máquina, em `legacy`, quando a legenda antiga aparecia.
    /// A placa na ordem da faixa Plaquinha do layout; a máquina e a conta fora dela não entram aqui.
    fn tab_plate((mut machine, mut account): (Option<PlateSegment>, Option<PlateSegment>), on: bool, order: &[crate::row_layout::Item]) -> Option<Div> {
        use crate::row_layout::{AccountLook, Item, LabelLook};
        // O jeito escolhido vale também na plaquinha: só o ponto (ou o ícone) some com o nome, só o nome some com a marca.
        let segments: Vec<PlateSegment> = order.iter().filter_map(|item| match *item {
            Item::Machine(look) => machine.take().map(|mut s| { match look {
                LabelLook::IconOnly => s.name.clear(), LabelLook::NameOnly => s.mark = PlateMark::None, LabelLook::IconAndName => {} } s }),
            Item::Account(look) => account.take().map(|mut s| { if look == AccountLook::DotOnly { s.name.clear(); } s }),
            _ => None,
        }).collect();
        (!segments.is_empty()).then(|| plate_segments(segments, on))
    }

    /// A máquina e a conta da placa uma vez por aba: o nome da máquina vai ao corpo, a conta ao rótulo falado.
    fn plate_info(&self, target: &Target, session: &SessionInfo, on: bool, legacy: Option<String>, machines: &PlateMachines)
        -> ((Option<PlateSegment>, Option<PlateSegment>), Option<row_pieces::MachineTag>, Option<String>) {
        let parts = self.plate_parts(target, session, on, legacy, machines);
        // A máquina fora da placa leva o mesmo ícone e a mesma cor da etiqueta.
        let machine = parts.0.as_ref().map(|m| row_pieces::MachineTag { name: m.name.clone(),
            icon: match &m.mark { PlateMark::Icon(icon) => icon.clone(), _ => IconName::Monitor }, color: Some(m.color) });
        let spoken = parts.1.as_ref().map(|a| tr_shared("tags_plate_account", &[("name", &a.name)]));
        (parts, machine, spoken)
    }

    /// Os dois pedaços possíveis da placa: a máquina, quando é outra, e a conta.
    fn plate_parts(&self, target: &Target, session: &SessionInfo, on: bool, legacy: Option<String>, machines: &PlateMachines)
        -> (Option<PlateSegment>, Option<PlateSegment>) {
        let Some(tags) = self.tags.get(&target.server) else {
            let machine = legacy.map(|name| PlateSegment { mark: PlateMark::Icon(IconName::Monitor), color: if on { theme::accent_text() } else { theme::faint() }, name });
            return (machine, None);
        };
        let loopback = machines.loopback.contains(&target.server);
        let machine = super::tags::shows_machine(tags.machine_id.as_deref(), machines.local_id.as_deref(), loopback).then(|| {
            let entry = self.server_entry(&target.server);
            let tag = tags.machine.as_ref();
            PlateSegment {
                mark: PlateMark::Icon(tag.map_or(IconName::Monitor, |t| super::tags::machine_icon(&t.icon))),
                color: tag.and_then(|t| t.color.as_deref()).and_then(theme::tag_color)
                    .unwrap_or_else(|| theme::server_color(entry.map_or(target.server.as_str(), |e| e.id.as_str()))),
                name: super::tags::machine_name(tag, entry.map_or("", |e| e.label.as_str()), entry.map_or(target.server.as_str(), |e| e.address.as_str())),
            }
        });
        let account = session.conta.as_deref().and_then(|conta| tags.accounts.get(conta).map(|badge| {
            let provider = conta.split_once(':').map_or(session.provider.as_str(), |(kind, _)| kind);
            PlateSegment {
                mark: super::tags::account_icon(&badge.icon).map_or_else(|| PlateMark::Provider(provider.to_owned()), PlateMark::Icon),
                color: badge.color.as_deref().and_then(theme::tag_color)
                    .or_else(|| account_chip(Some(conta)).map(|(_, color)| color)).unwrap_or_else(theme::muted),
                name: badge.name.clone(),
            }
        }));
        (machine, account)
    }

    /// Recalculado só quando muda o que `groups` lê: as abas, os campos de grupo delas e os identificadores.
    pub(super) fn tab_groups(&self) -> std::rc::Rc<Vec<TabGroup>> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let entries: Vec<(Target, &SessionInfo)> = self.ungrouped_tab_targets().into_iter()
            .filter_map(|target| self.target_session(&target).map(|session| (target, session))).collect();
        let order = appearance::get();
        let recent_first = order.tabs_recent_first;
        // A ordem por data também separa as que trabalham: assim a aba só muda de lugar quando o turno acaba.
        let split = order.tabs_working_first || recent_first;
        let mut hasher = DefaultHasher::new();
        self.hash_identities(&mut hasher);
        (split, recent_first).hash(&mut hasher);
        let mut chosen: Vec<_> = self.sidebar.group_leads.iter().collect();
        chosen.sort_by(|a, b| a.0.cmp(b.0));
        chosen.hash(&mut hasher);
        for (t, s) in &entries {
            (t, &s.pair_gid, &s.pair_owner, s.peers(), &s.pair_task, &s.pair_tag, s.orq(), &s.linked_by, &s.pair_lead).hash(&mut hasher);
            let busy = super::sidebar::working(s);
            if split { (busy, waits(s)).hash(&mut hasher); }
            // A data de quem trabalha não entra: resposta nova no meio do turno não mexe na barra.
            if recent_first && !busy { s.last_reply_at.map(f64::to_bits).hash(&mut hasher); }
        }
        super::grouping::memo(&self.sidebar.grouping.tabs, hasher.finish(), || {
            let busy: std::collections::HashSet<Target> = entries.iter().filter(|(_, s)| super::sidebar::working(s)).map(|(t, _)| t.clone()).collect();
            let waiting: std::collections::HashSet<Target> = entries.iter().filter(|(_, s)| waits(s)).map(|(t, _)| t.clone()).collect();
            let at: HashMap<Target, f64> = entries.iter().map(|(t, s)| (t.clone(), s.last_reply_at.unwrap_or(0.))).collect();
            let mut out = groups(entries, &self.identities(), &self.sidebar.group_leads);
            if split {
                // Como a lista lateral: grupos, as que esperam a pessoa, as que trabalham, depois as paradas; sem a ordem
                // por data, cada parte fica como estava.
                let section = |g: &TabGroup| if g.mother { 0 }
                    else if g.members.iter().any(|t| waiting.contains(t)) { 1 }
                    else if g.members.iter().any(|t| busy.contains(t)) { 2 } else { 3 };
                let recency = |g: &TabGroup| if recent_first && section(g) == 3 {
                    g.members.iter().filter_map(|t| at.get(t)).copied().fold(0., f64::max)
                } else { 0. };
                out.sort_by(|a, b| section(a).cmp(&section(b)).then_with(|| recency(b).total_cmp(&recency(a))));
            }
            out
        })
    }

    /// Onde a aba de `target` começa na janela e a faixa de cima e de baixo dela, já com a rolagem; pela mesma conta do
    /// `reveal_target_tab`. Filha escondida na mãe vale a aba da mãe.
    pub(super) fn tab_anchor(&self, target: &Target) -> Option<(Pixels, Pixels, Pixels)> {
        let viewport = self.tabs_scroll.bounds();
        let offset = self.tabs_scroll.offset().x;
        for (index, group) in self.tab_groups().iter().enumerate() {
            let Some(member) = group.members.iter().position(|t| t == target) else { continue; };
            let bounds = self.tabs_scroll.bounds_for_item(index)?;
            let left = if group.mother { 0. } else { group.slot(member).map_or(0., |(left, _)| left) };
            return Some((bounds.left() + offset + px(left), viewport.top(), viewport.bottom()));
        }
        None
    }

    /// Quantas abas a rolagem deixa fora da faixa, à esquerda e à direita (cortadas contam).
    pub(super) fn tabs_hidden(&self) -> (usize, usize) {
        let viewport = self.tabs_scroll.bounds();
        let offset = self.tabs_scroll.offset().x;
        (0..self.tab_groups().len()).filter_map(|i| self.tabs_scroll.bounds_for_item(i)).fold((0, 0), |(left, right), bounds| {
            let start = bounds.left() + offset;
            let end = start + bounds.size.width;
            if start < viewport.left() - px(4.) { (left + 1, right) }
            else if end > viewport.right() + px(4.) { (left, right + 1) }
            else { (left, right) }
        })
    }

    /// Rola a faixa quase uma tela para o lado (`-1` esquerda, `1` direita).
    pub(super) fn scroll_tabs(&mut self, direction: f32, cx: &mut Context<Self>) {
        let viewport = self.tabs_scroll.bounds();
        let offset = self.tabs_scroll.offset();
        let max = self.tabs_scroll.max_offset().x;
        let x = (offset.x - viewport.size.width * 0.8 * direction).min(px(0.)).max(-max);
        self.tabs_scroll.set_offset(point(x, offset.y));
        cx.notify();
    }

    /// A aba sob `x` (posição na janela), pela mesma conta do `tab_anchor`; na faixa de um grupo, a da frente ganha.
    pub(super) fn tab_at(&self, x: Pixels) -> Option<Target> {
        let offset = self.tabs_scroll.offset().x;
        for (index, group) in self.tab_groups().iter().enumerate() {
            let Some(bounds) = self.tabs_scroll.bounds_for_item(index) else { continue; };
            let left = bounds.left() + offset;
            if x < left || x >= left + bounds.size.width { continue; }
            if group.mother { return group.members.first().cloned(); }
            let local = f32::from(x - left);
            // O índice 0 é a aba da frente (desenhada por último).
            let member = (0..group.members.len()).find(|&i| group.slot(i).is_some_and(|(l, w)| local >= l && local < l + w)).unwrap_or(0);
            return group.members.get(member).cloned();
        }
        None
    }

    pub(super) fn tab_targets(&self) -> Vec<Target> {
        self.tab_groups().iter().flat_map(|group| group.members.iter().cloned()).collect()
    }

    /// As abas que estão na faixa e recebem foco: do grupo com mãe só ela, as filhas ficam na janela dela.
    pub(super) fn tab_stops(&self) -> Vec<Target> {
        self.tab_groups().iter().flat_map(|group| group.members.iter().take(if group.mother { 1 } else { usize::MAX }).cloned()).collect()
    }

    /// A aba da faixa que mostra `target`: a própria, ou a da mãe quando ela é filha escondida.
    pub(super) fn tab_stop_of(&self, target: &Target) -> Target {
        self.tab_groups().iter().find(|g| g.mother && g.members.contains(target)).map_or_else(|| target.clone(), |g| g.members[0].clone())
    }

    pub(super) fn scroll_target_tab(&mut self, target: &Target) {
        self.pending_tab_reveal = Some(target.clone());
        self.reveal_target_tab(target);
    }

    pub(super) fn schedule_tab_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_tab_reveal.is_none() || self.tab_reveal_scheduled { return; }
        self.tab_reveal_scheduled = true;
        // Agendado no render: o quadro atual atualiza os bounds antes desta única repetição.
        cx.on_next_frame(window, |this, _, cx| {
            this.tab_reveal_scheduled = false;
            if let Some(target) = this.pending_tab_reveal.take() {
                this.reveal_target_tab(&target);
                cx.notify();
            }
        });
    }

    fn reveal_target_tab(&self, target: &Target) {
        for (index, group) in self.tab_groups().iter().enumerate() {
            let Some(member) = group.members.iter().position(|t| t == target) else { continue; };
            let viewport = self.tabs_scroll.bounds();
            if let Some(bounds) = self.tabs_scroll.bounds_for_item(index) {
                // Filha de um grupo com mãe não tem aba própria na faixa: vale a aba inteira da mãe.
                let whole = (0., f32::from(bounds.size.width));
                let (left, width) = if group.mother { whole } else { group.slot(member).unwrap_or(whole) };
                let member = if group.mother { 0 } else { member };
                let start = bounds.left() + px(left + if member > 0 { OVERLAP } else { 0. });
                let end = bounds.left() + px(left + width);
                let offset = self.tabs_scroll.offset();
                let inset = px((f32::from(viewport.size.width) / 2.).min(3.));
                let x = reveal_offset(f32::from(offset.x), (f32::from(viewport.left() + inset), f32::from(viewport.right() - inset)),
                    (f32::from(start), f32::from(end)));
                self.tabs_scroll.set_offset(point(px(x), offset.y));
            } else { self.tabs_scroll.scroll_to_item(index); }
            break;
        }
    }

    /// Rola a faixa o quanto a aba `index` andou desde `from` (onde ela estava antes da ordem nova), na curva do deslize
    /// dela: as duas andam juntas e ela não sai do lugar na tela. `span` = rolagem de partida e de chegada, e a última
    /// gravada por este laço. Para quando outra ordem começa outro (`seq`) ou quando alguém rolou a faixa no meio.
    #[allow(clippy::too_many_arguments)]
    fn follow_open_tab(&mut self, seq: u64, index: usize, from: Pixels, start: std::time::Instant, span: Option<(f32, f32, f32)>,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.tab_follow.get() != seq { return; }
        let offset = self.tabs_scroll.offset();
        if span.is_some_and(|(_, _, wrote)| (f32::from(offset.x) - wrote).abs() > 0.5) { return; }
        let Some((begin, end, _)) = span.or_else(|| {
            let now = self.tabs_scroll.bounds_for_item(index)?;
            let max = f32::from(self.tabs_scroll.max_offset().x);
            let begin = f32::from(offset.x);
            Some((begin, (begin + f32::from(from - now.left())).clamp(-max, 0.), begin))
        }) else { return };
        // Sem animação (pedido do sistema, janela fora de foco) a aba pula, e a faixa pula junto.
        let still = cx.reduce_motion() || !window.is_window_active();
        let raw = if still { 1. } else { motion::REORDER.raw_at(start, std::time::Instant::now()) };
        let wrote = begin + (end - begin) * motion::REORDER.ease(raw);
        self.tabs_scroll.set_offset(point(px(wrote), offset.y));
        cx.notify();
        if raw < 1. {
            cx.on_next_frame(window, move |this, window, cx| this.follow_open_tab(seq, index, from, start, Some((begin, end, wrote)), window, cx));
        }
    }

    pub(super) fn render_tab_groups(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut order = 0;
        let bands = self.tab_groups();
        // Ordem nova (trabalhando primeiro, mais recente primeiro) desliza cada aba até o lugar novo, como na lista.
        let keys: Vec<String> = bands.iter().map(|g| g.members[0].id().to_string()).collect();
        let open = self.selected_target().map(|t| self.tab_stop_of(&t)).and_then(|t| bands.iter().position(|g| g.members.contains(&t)));
        let moved = {
            let mut book = self.sidebar.tab_flip.borrow_mut();
            let moved = open.and_then(|new| book.index_of(&keys[new]).filter(|old| *old != new).map(|old| (old, new)));
            book.sections(&keys.iter().map(|k| (k.clone(), String::new())).collect::<Vec<_>>(), std::time::Instant::now(), cx.reduce_motion());
            book.order(&keys);
            moved
        };
        // A aba aberta mudou de lugar: a faixa rola junto com ela, que fica parada onde a pessoa estava olhando.
        if let Some((old, new)) = moved && let Some(before) = self.tabs_scroll.bounds_for_item(old) {
            let (from, start) = (before.left(), std::time::Instant::now());
            let seq = self.sidebar.tab_follow.get() + 1;
            self.sidebar.tab_follow.set(seq);
            cx.on_next_frame(window, move |this, window, cx| this.follow_open_tab(seq, new, from, start, None, window, cx));
        }
        let machines = self.plate_machines(&bands);
        // Só uma aba-mãe leva a âncora da dica das filhas: duas com o mesmo id brigariam pela posição. Vai na primeira à
        // vista na faixa (posição do quadro anterior), senão a dica esperaria por uma aba rolada para fora.
        let kids_tip = self.tour.tip_pending("kids").then(|| {
            let view = self.tabs_scroll.bounds();
            let mothers: Vec<usize> = bands.iter().enumerate().filter(|(_, g)| g.mother && g.label.is_some()).map(|(ix, _)| ix).collect();
            let shown = |test: &dyn Fn(Bounds<Pixels>) -> bool| mothers.iter().copied().find(|ix| self.tabs_scroll.bounds_for_item(*ix).is_some_and(|b| test(b)));
            // Nenhuma com o centro à vista: a que aparece em parte ainda pode ter o contador na faixa.
            shown(&|b| view.contains(&b.center())).or_else(|| shown(&|b| view.intersects(&b))).or(mothers.first().copied())
        }).flatten();
        bands.iter().zip(keys).enumerate().map(|(ix, (group, key))| {
            let first = order;
            order += group.members.len();
            let tab = match group.label.as_deref() {
                None => div().flex_shrink_0().children(self.render_session_tab(&group.members[0], None, None, false, first, &machines, window, cx)).into_any_element(),
                Some(label) => match group.mother.then(|| self.render_mother_tab(group, label, first, kids_tip == Some(ix), &machines, window, cx)).flatten() {
                    Some(tab) => tab,
                    None => {
                        let (last, size) = group.slot(group.members.len() - 1).expect("grupo com membro");
                        let width = last + size;
                        // Os de trás pintam primeiro; todos mantêm a mesma altura e deixam uma faixa clicável exposta.
                        let tabs = group.members.iter().enumerate().rev().filter_map(|(index, target)| {
                            self.render_session_tab(target, (index == 0).then_some(label), group.slot(index), true, first + index, &machines, window, cx)
                        }).collect::<Vec<_>>();
                        div().id(SharedString::from(format!("tab-group-{}", group.members[0].id())))
                            .relative().flex_shrink_0().w(px(width)).h(px(tab_height())).children(tabs).into_any_element()
                    }
                },
            };
            motion::Flip::new(key, tab, self.sidebar.tab_flip.clone()).horizontal().into_any_element()
        }).collect()
    }

    /// O corpo da aba pelo layout das abas: as peças antes e depois do nome, e o nome com a linha de baixo, montado por `title`.
    #[allow(clippy::too_many_arguments)]
    fn tab_body(&self, target: &Target, session: &SessionInfo, layout: &crate::row_layout::ViewLayout, questions: usize, machine: Option<row_pieces::MachineTag>,
        mother: bool, trim: Option<row_pieces::GroupTrim>, title: impl FnOnce(Option<Div>) -> AnyElement, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::row_layout::{Item as RowItem, ItemKind, Slot, SummaryLook, TimeLook};
        let id = target.id();
        let mut parts = row_pieces::Parts::default();
        parts.put(ItemKind::Name, Some(div()));
        parts.put(ItemKind::Number, self.session_number_badge(target));
        parts.put(ItemKind::NoTerminal, session.headless.then(|| div().flex_shrink_0().flex().opacity(0.72).child(chrome::no_terminal_mark(11., theme::muted()))));
        // A aba-mãe não tinha selo nem revisão: a largura fixa dela fica para o nome e o contador das filhas.
        parts.put(ItemKind::Badges, (session.asleep && !mother).then(|| badge(tr_shared("session_asleep_badge", &[]), theme::muted())));
        parts.put(ItemKind::Review, (!mother).then(|| self.work_review_badge(&target.server, &target.name).and_then(|_| self.work_review_chip_button(target, false, cx))).flatten());
        parts.put(ItemKind::Questions, (questions > 0).then(|| div().flex_shrink_0().text_size(px(12.)).text_color(theme::warning()).child(format!("? {questions}"))));
        parts.put(ItemKind::Group, session.pair_task.as_deref().filter(|t| !t.trim().is_empty() && trim.is_none())
            .map(|t| badge(format!("🤝 {t}"), theme::muted()).max_w(px(120.)).truncate()));
        parts.put(ItemKind::Orphan, session.orphaned_from.as_deref()
            .map(|p| badge(tr_shared("session_orphaned_from", &[("name", p)]), theme::muted()).max_w(px(120.)).truncate()));
        parts.put(ItemKind::Engine, session.engine.as_deref().filter(|e| !e.is_empty() && session.provider == "claude" && !session.orq())
            .map(|e| div().flex_shrink_0().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent()).child(format!("⚙ {e}"))));
        let (ahead, behind) = (session.git_ahead.filter(|n| *n > 0), session.git_behind.filter(|n| *n > 0));
        // Na aba as peças seguem o tamanho da linha de baixo, não o do nome.
        parts.put(ItemKind::Sync, (ahead.is_some() || behind.is_some()).then(|| div().flex_shrink_0().flex().gap(px(3.)).text_size(px(10.))
            .when_some(ahead, |el, n| el.child(div().text_color(theme::accent()).child(format!("↑{n}"))))
            .when_some(behind, |el, n| el.child(div().text_color(theme::warning()).child(format!("↓{n}"))))));
        let (added, removed) = (session.git_added.filter(|n| *n > 0), session.git_removed.filter(|n| *n > 0));
        parts.put(ItemKind::Diff, (added.is_some() || removed.is_some()).then(|| div().flex_shrink_0().flex().gap(px(4.)).text_size(px(10.))
            .when_some(added, |el, a| el.child(div().text_color(theme::success()).child(format!("+{a}"))))
            .when_some(removed, |el, r| el.child(div().text_color(theme::removed()).child(format!("−{r}"))))));
        parts.put(ItemKind::ContextPercent, context_pct(session).map(|p| div().flex_shrink_0().text_size(px(10.)).text_color(theme::faint()).child(format!("{}%", p.round()))));
        self.put_more_parts(&mut parts, layout, target, session, &format!("tab-{id}"));
        let mut machine = machine;
        // Trabalhando, com "O que está fazendo agora", a ferramenta em uso no lugar da última resposta.
        let doing = session.current_tool.as_ref().filter(|_| layout.options.current_tool && session.state == "working").map(row_pieces::current_tool_text);
        for item in layout.slots.iter().filter(|(slot, _)| !matches!(slot, Slot::Plate | Slot::Hidden)).flat_map(|(_, items)| items.iter().copied()) {
            match item {
                RowItem::Account(look) => parts.put(ItemKind::Account, account_chip(session.conta.as_deref())
                    .filter(|_| trim.is_none_or(|t| t.keeps_account(session.conta.as_deref())))
                    .map(|(label, color)| super::account_part(format!("tab-account-{id}"), label, color, look))),
                RowItem::Time(look) => parts.put(ItemKind::Time, session.last_reply_at.filter(|_| session.state == "idle")
                    .map(|at| div().flex_shrink_0().text_size(px(10.)).text_color(theme::faint())
                        .child(match look { TimeLook::Short => side::since(at), TimeLook::Clock => super::clock(Some(at)).unwrap_or_default() }))),
                RowItem::Summary(look) => parts.put(ItemKind::Summary, doing.clone()
                    .or_else(|| session.last_reply.as_deref().filter(|r| !r.trim().is_empty()).map(|r| conversation::one_line(r, 120)))
                    .map(|text| div().min_w_0().flex_1().text_size(px(10.)).text_color(theme::muted())
                        .map(|el| if look == SummaryLook::TwoLines { el.line_clamp(2) } else { el.truncate() })
                        .child(text))),
                RowItem::Machine(look) => parts.put(ItemKind::Machine, machine.take()
                    .map(|m| row_pieces::label(SharedString::from(format!("tab-machine-{id}")), m.icon, m.name, look, 10., m.color.unwrap_or_else(theme::faint)))),
                RowItem::Folder(look) => parts.put(ItemKind::Folder, folder_name(session).filter(|f| *f != session.name)
                    .map(|f| row_pieces::label(SharedString::from(format!("tab-folder-{id}")), IconName::Folder, f, look, 10., theme::faint()))),
                RowItem::Branch(look) => parts.put(ItemKind::Branch, shown_branch(session).filter(|b| trim.is_none_or(|t| t.keeps_branch(b)))
                    .map(|b| row_pieces::label(SharedString::from(format!("tab-branch-{id}")), IconName::GitBranch, b, look, 10., theme::faint()))),
                _ => {}
            }
        }
        let mut lines = row_pieces::assemble(layout, parts, self.row_flash());
        let below = lines.iter().position(|l| l.slot == Slot::Below).map(|at| lines.remove(at))
            .map(|line| div().min_w_0().overflow_hidden().flex().items_center().gap(px(8.)).text_size(px(10.)).line_height(px(12.))
                .text_color(theme::faint()).children(line.elements));
        let Some(mut main) = lines.into_iter().find(|l| l.slot == Slot::Main) else { return vec![title(below)] };
        match main.name_at { Some(at) => main.elements[at] = title(below), None => main.elements.insert(0, title(below)) }
        main.elements
    }

    /// Grupo com mãe: uma aba só, a dela. As filhas viram etiquetas pequenas sobre o nome (o clique abre a filha); o clique no
    /// resto abre a mãe e a janela com as abas inteiras das filhas, para cima quando a faixa fica embaixo.
    fn render_mother_tab(&self, group: &TabGroup, label: &str, tab_index: usize, kids_anchor: bool, machines: &PlateMachines, window: &mut Window,
        cx: &mut Context<Self>) -> Option<AnyElement> {
        let mother = &group.members[0];
        let session = self.target_session(mother)?;
        let focus = self.row_focus(mother)?.clone().tab_index(tab_index as isize);
        let selected = self.selected_target();
        let on = selected.as_ref().is_some_and(|t| group.members.contains(t));
        let was_open = self.tab_group_open.as_ref() == Some(mother);
        let bottom = appearance::get().navigation == appearance::Navigation::BottomTabs;
        let remote = mother.server != self.active_key();
        let names: Vec<&str> = group.members.iter().map(|t| t.name.as_str()).collect();
        let short = short_names(&names);
        let waits = |s: &SessionInfo| s.pending_questions > 0 || s.state == "awaiting_input" || s.limited == Some(true);
        let mut kids: Vec<(Target, &SessionInfo, String)> = group.members.iter().zip(short).skip(1)
            .filter_map(|(t, text)| self.target_session(t).map(|s| (t.clone(), s, text))).collect();
        // Quem espera a pessoa vem primeiro: com muitas filhas as últimas etiquetas ficam fora da aba.
        kids.sort_by_key(|(_, s, _)| !waits(s));
        let waiting = kids.iter().filter(|(_, s, _)| waits(s)).count();
        let state = |s: &SessionInfo| {
            let text = tr(&format!("chip_{}", if s.limited == Some(true) { "limited" } else { s.state.as_str() }));
            // A etiqueta da filha e a aba-mãe não têm largura para o selo: ele vai na dica e no que o leitor de tela diz.
            let text = if s.asleep { format!("{text} · {}", tr_shared("session_asleep_badge", &[])) } else { text };
            match &s.orphaned_from { Some(parent) => format!("{text} · {}", tr_shared("session_orphaned_from", &[("name", parent)])), None => text }
        };
        let host = self.server_label(cx);
        let machine = |t: &Target| self.server_entry(&t.server).map(|s| s.label.clone()).unwrap_or_else(|| host.clone());
        let multi = self.multi_server();
        // Fundo cheio: a etiqueta corta a borda de cima da aba, em vez de deixar a linha passar por trás.
        let chip = || div().h(px(KID_CHIP)).px(px(4.)).flex().items_center().gap(px(3.)).rounded(px(KID_CHIP / 2.))
            .bg(theme::background().alpha(1.)).border_1().text_size(px(9.)).line_height(px(12.));
        let mut chips = kids.iter().take(KID_CHIPS).map(|(target, kid, text)| {
            let pick = target.clone();
            let kid_on = selected.as_ref() == Some(target);
            // O avatar animado é o mesmo da aba: pintado fora da faixa guardada, o giro não a redesenha.
            let mark = self.avatar_slot(panes::Area::Nav, format!("tab-kid-mark-{}", target.id()), sidebar::session_look(kid), 10.);
            chip().id(SharedString::from(format!("tab-kid-{}", target.id()))).min_w_0().max_w(px(76.)).cursor_pointer()
                .border_color(if kid_on { theme::accent() } else { theme::border_strong() }).hover(|el| el.border_color(theme::accent()))
                .role(Role::Button).aria_label(format!("{} · {} · {}", kid.name, machine(target), state(kid)))
                // A etiqueta corta o nome; parado sobre ela, o nome inteiro com a máquina e o estado.
                .tooltip({
                    let tip = format!("{} · {} · {}", kid.name, machine(target), state(kid));
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .child(mark)
                .child(div().min_w_0().truncate().text_color(if kid_on { theme::text() } else { theme::muted() }).child(text.clone()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tab_group_open = None;
                    this.open_target(&pick, window, cx);
                    cx.stop_propagation();
                }))
                .into_any_element()
        }).collect::<Vec<_>>();
        // A etiqueta gravada do grupo abre a legenda, na cor dela, como no cabeçalho da barra lateral. Com "Cor por grupo" nas
        // abas, o nome do grupo na janela das filhas leva a mesma cor.
        let look = machines.frame.look(mother, session);
        let (group_tag, tinted) = mother_group_tag(&look, machines.frame.options.group_colors);
        let group_color = look.hsla();
        if let Some(tag) = group_tag.clone() {
            chips.insert(0, chip().id(SharedString::from(format!("tab-group-tag-{}", mother.id()))).flex_shrink_0().max_w(px(76.))
                .border_color(group_color).text_color(group_color).font_weight(FontWeight::SEMIBOLD)
                .child(div().min_w_0().truncate().child(tag)).into_any_element());
        }
        if kids.len() > KID_CHIPS {
            chips.push(chip().flex_shrink_0().border_color(theme::border_strong()).text_color(theme::muted())
                .child(format!("+{}", kids.len() - KID_CHIPS)).into_any_element());
        }
        // Quantas filhas de cada agente, na ordem em que aparecem.
        let mut agents: Vec<(chrome::AvatarLook, usize)> = Vec::new();
        for (_, kid, _) in &kids {
            let look = sidebar::session_look(kid);
            match agents.iter_mut().find(|(seen, _)| seen.glyph() == look.glyph()) {
                Some((_, n)) => *n += 1,
                None => agents.push((chrome::AvatarLook::new(look.glyph(), None, "", false), 1)),
            }
        }
        let count = tr_shared("tab_group_children", &[("n", &kids.len().to_string())]);
        let ctx = context_pct(session);
        let all = crate::row_layout::shared();
        let layout = &all.tabs;
        let trim = row_pieces::GroupTrim::of(layout.options.group_rows_trim, true, session);
        let (mut parts, plate_machine, account_spoken) = self.plate_info(mother, session, on, multi.then(|| machine(mother)), machines);
        if trim.is_some_and(|t| !t.keeps_account(session.conta.as_deref())) { parts.1 = None; }
        let plate = Self::tab_plate(parts, on, layout.items(crate::row_layout::Slot::Plate));
        let mut spoken = match &group_tag {
            Some(tag) => format!("{} · {} · {} · {label} · {tag} · {count}", session.name, machine(mother), state(session)),
            None => format!("{} · {} · {} · {label} · {count}", session.name, machine(mother), state(session)),
        };
        speak_extras(&mut spoken, account_spoken, ctx);
        let aria = self.session_number_label(mother, spoken);
        let side = layout.mark.side(20., 16.);
        let mark = side.map(|side| {
            let mark = self.avatar_slot(panes::Area::Nav, format!("tab-mark-{}", mother.id()), row_pieces::look_for(layout.state, session), side);
            if layout.ring { with_context_ring(mark, ctx, side) } else { mark }
        });
        let state_end = row_pieces::state_end(layout.state, session,
            (layout.state == crate::row_layout::StateShow::IconAtEnd && session.state == "working")
                .then(|| self.working_mark_slot(panes::Area::Nav, format!("tab-state-{}", mother.id()), 14., theme::accent())));
        let name = trim.map_or_else(|| session.name.clone(), |t| t.name(&session.name).to_owned());
        let body = self.tab_body(mother, session, layout, session.pending_questions as usize + waiting, plate_machine, true, trim, move |below| {
            let full = below.is_some();
            div().min_w_0().overflow_hidden().flex_1().flex().flex_col().when(full, |el| el.gap(px(1.)))
                .child(div().min_w_0().truncate().text_size(px(12.)).line_height(px(14.)).child(name))
                .children(below).into_any_element()
        }, cx);
        let window_tabs = was_open.then(|| {
            let tabs = kids.iter().enumerate().filter_map(|(i, (t, _, _))| self.render_session_tab(t, None, None, true, tab_index + 1 + i, machines, window, cx))
                .collect::<Vec<_>>();
            // O nome do grupo numa linha própria, inteiro, e as filhas embaixo: ao lado delas ele saía cortado.
            let body = div().id("tab-group-window").p(px(6.)).flex().flex_col().gap(px(4.))
                .child(div().px(px(4.)).max_w(px(560.)).flex().items_center().gap(px(6.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(if tinted { group_color } else { theme::accent_text() })
                    .children(group_tag.clone().map(|tag| div().flex_shrink_0().max_w(px(120.)).px(px(5.)).rounded(px(4.))
                        .bg(group_color.opacity(0.16)).text_color(group_color).text_size(px(10.5)).truncate().child(tag)))
                    .child(div().min_w_0().truncate().child(label.to_owned())))
                .child(div().flex().items_center().gap(px(2.)).children(tabs))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| { this.tab_group_open = None; cx.notify(); }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| { this.tab_group_open = None; cx.notify(); }));
            // Âncora num canto fixo da aba: dentro da linha `items_center` a origem do `anchored` seria o meio dela.
            div().absolute().top_0().left_0().child(deferred(anchored().anchor(if bottom { gpui_kit::Anchor::BottomLeft } else { gpui_kit::Anchor::TopLeft })
                .snap_to_window_with_margin(px(8.))
                .child(div().map(|el| if bottom { el.pb(px(6.)) } else { el.pt(px(tab_height() + 6.)) }).child(chrome::popover(body.into_any_element(), false)))))
        });
        let (pick, open, menu_target, key) = (mother.clone(), mother.clone(), mother.clone(), mother.clone());
        let weak = cx.entity().downgrade();
        let tooltip = aria.clone();
        let tab = div().id(SharedString::from(format!("tab-{}", mother.id()))).relative().track_focus(&focus)
            .flex_shrink_0().w(px(TAB_WIDTH)).h(px(tab_height())).px(px(8.)).flex().items_center().gap(px(6.)).rounded(px(6.)).border_1().cursor_pointer()
            .map(|el| if on { el.bg(theme::accent_dim()).border_color(theme::accent()).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD) }
                // Fundo e borda sempre à vista: a aba de grupo se distingue das soltas sem precisar do mouse.
                else { el.bg(theme::text().alpha(0.07)).border_color(if waiting > 0 { theme::warning() } else if was_open { theme::accent() } else { theme::border_strong() })
                    .text_color(theme::muted()).hover(|el| el.border_color(theme::accent())) })
            .when_some(row_pieces::ask_fill(layout.options.row_ask_fill, session, on), |el, fill| el.bg(fill))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .role(Role::Tab).aria_selected(on).aria_label(aria)
            .when(!appearance::get().tab_preview, |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)))
            .children(mark)
            .children(body)
            .children(state_end)
            // A janela das filhas abre só pelo contador; o resto da aba abre a sessão-mãe. Alterna descendo, no mesmo
            // despacho do "clique fora" da janela (que já fechou): `was_open` ainda é o do quadro com ela aberta.
            .child(div().id(SharedString::from(format!("tab-kids-{}", mother.id()))).flex_shrink_0().h(px(22.)).px(px(5.))
                .when(kids_anchor, |el| popup::anchor(el, crate::tour::anchors::TAB_KIDS))
                // Borda e fundo no hover: o contador é um botão dentro da aba, e precisa parecer um.
                .flex().items_center().gap(px(3.)).rounded(px(6.)).cursor_pointer().border_1().border_color(transparent_black())
                .when(was_open, |el| el.bg(theme::accent_dim()).border_color(theme::accent()))
                .hover(|el| el.bg(theme::accent_dim()).border_color(theme::accent()))
                .role(Role::Button).aria_label(count.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(count.clone()).build(window, cx))
                .child(div().px(px(5.)).rounded(px(8.)).flex().items_center().gap(px(3.)).text_size(px(10.)).line_height(px(14.))
                    .bg(theme::accent_dim()).text_color(theme::accent_text())
                    .children(agents.iter().map(|(look, n)| div().flex().items_center().gap(px(2.))
                        .child(chrome::session_avatar(look, 11., None)).child(n.to_string()))))
                .child(chrome::small_icon(if bottom { IconName::ChevronUp } else { IconName::ChevronDown }, 10., theme::faint()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    this.tab_group_open = (!was_open).then(|| key.clone());
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_click(|_, _, cx| cx.stop_propagation()))
            .on_click(cx.listener(move |this, _, window, cx| { this.tab_group_open = None; this.open_target(&pick, window, cx) }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.select_target(&open, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.start_menu(menu_target.clone(), cx)))
            .when(!self.invite_target(mother) && !session.read_only(), |el| {
                self.group_row(el, session, remote.then_some(mother.server.as_str()), 6., false, &machines.frame, cx).ml(px(0.))
            })
            .children(window_tabs);
        // As filhas montadas na borda de baixo, a partir do canto esquerdo, e a máquina na de cima. Fora da aba e depois
        // dela: o GPUI pinta a borda por cima do conteúdo do próprio elemento, e aqui é a legenda que tem de cobrir a linha.
        let legend = div().absolute().bottom(px(-KID_CHIP / 2.)).left(px(8.)).right(px(8.)).flex().gap(px(4.)).children(chips);
        Some(div().relative().flex_shrink_0()
            .child(popup::anchor(tab, crate::tour::anchors::session_row(&mother.server, &mother.name))
                .context_menu(sidebar::session_menu(weak, mother.server.clone(), session.clone())))
            .child(legend)
            .children(plate).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    /// `in_group`: a aba está na faixa de um grupo ou na janela das filhas, onde o "Enxugar linhas do grupo" vale.
    fn render_session_tab(&self, target: &Target, group_label: Option<&str>, slot: Option<(f32, f32)>, in_group: bool, tab_index: usize,
        machines: &PlateMachines, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.target_session(target)?;
        let focus = self.row_focus(target)?.clone().tab_index(tab_index as isize);
        let on = self.selected_target().as_ref() == Some(target);
        let remote = target.server != self.active_key();
        let host = self.server_label(cx);
        let machine = self.server_entry(&target.server).map(|s| s.label.as_str()).unwrap_or(&host);
        let compact = slot.is_some() && group_label.is_none();
        let grouped = slot.is_some();
        let state = if session.limited == Some(true) { "limited" } else { session.state.as_str() };
        let mut label = format!("{} · {} · {}", session.name, machine, tr(&format!("chip_{state}")));
        if let Some(group) = session.pair_task.as_deref().filter(|s| !s.trim().is_empty()) {
            label.push_str(&format!(" · {}", tr_shared("sessao_grupo_pareado", &[("label", group)])));
        }
        if session.pending_questions > 0 { label.push_str(&format!(" · ? {}", session.pending_questions)); }
        let asleep = tr_shared("session_asleep_badge", &[]);
        if session.asleep { label.push_str(&format!(" · {asleep}")); }
        if let Some(parent) = &session.orphaned_from { label.push_str(&format!(" · {}", tr_shared("session_orphaned_from", &[("name", parent)]))); }
        let review = self.work_review_badge(&target.server, &target.name);
        if let Some((text, _)) = &review { label.push_str(&format!(" · {text}")); }
        // A aba de trás de um grupo é posicionada pela faixa dele: sem placa.
        // Conversa nova: o estado entra na aba; a conta fica na placa de cima, como no visual de sempre.
        let beta_end = appearance::conversation_beta() && slot.is_none();
        let all = crate::row_layout::shared();
        let layout = &all.tabs;
        let trim = row_pieces::GroupTrim::of(layout.options.group_rows_trim, in_group, session);
        let (mut parts, plate_machine, account_spoken) = self.plate_info(target, session, on, self.multi_server().then(|| machine.to_owned()), machines);
        // Só a placa perde a conta padrão; o rótulo falado segue com ela.
        if trim.is_some_and(|t| !t.keeps_account(session.conta.as_deref())) { parts.1 = None; }
        let shown = trim.map_or_else(|| session.name.clone(), |t| t.name(&session.name).to_owned());
        // A aba de trás de um grupo é posicionada pela faixa dele: sem placa.
        let plate = if slot.is_some() { None } else { Self::tab_plate(parts, on, layout.items(crate::row_layout::Slot::Plate)) };
        let ctx = context_pct(session);
        // A conta vai no rótulo falado mesmo fora da plaquinha.
        speak_extras(&mut label, account_spoken, ctx);
        use crate::row_layout::{StateShow};
        let state_show = if compact { StateShow::Auto } else { layout.state };
        let working_mark = || (session.state == "working").then(|| self.working_mark_slot(panes::Area::Nav, format!("tab-state-{}", target.id()), 14., theme::accent()));
        let tab_end = match state_show {
            StateShow::Auto => beta_end.then(|| beta_tab_end(&session.state, waits(session), working_mark()).into_any_element()),
            other => row_pieces::state_end(other, session, (other == StateShow::IconAtEnd).then(working_mark).flatten()),
        };
        let side = if compact { Some(16.) } else { layout.mark.side(20., 16.) };
        let mark = side.map(|side| {
            let mark = self.avatar_slot(panes::Area::Nav, format!("tab-mark-{}", target.id()), row_pieces::look_for(state_show, session), side);
            if compact || layout.ring { with_context_ring(mark, ctx, side) } else { mark }
        });
        let pick = target.clone();
        let open = target.clone();
        let menu_target = target.clone();
        let label = self.session_number_label(target, label);
        let weak = cx.entity().downgrade();
        // A aba estreita de trás da faixa fica com a marca e o nome: o layout não cabe nela.
        let medium = beta_end && !on;
        let body: Vec<AnyElement> = if compact {
            vec![tab_title(shown, group_label, grouped, false, None).into_any_element()]
        } else {
            let name = shown;
            let (end, after) = if state_show == StateShow::Auto { (tab_end, None) } else { (None, tab_end) };
            let mut body = self.tab_body(target, session, layout, session.pending_questions as usize, plate_machine, false, trim, move |below| {
                let full = below.is_some();
                div().min_w_0().flex_1().flex().items_center().gap(px(8.))
                    .child(tab_title(name, group_label, grouped, full, below).when(medium, |el| el.font_weight(FontWeight::MEDIUM)))
                    .children(end).into_any_element()
            }, cx);
            body.extend(after);
            body
        };
        let tab = tab_frame(on, grouped, compact, waits(session))
            .when_some(row_pieces::ask_fill(layout.options.row_ask_fill, session, on), |el, fill| el.bg(fill))
            .id(SharedString::from(format!("tab-{}", target.id()))).relative().track_focus(&focus)
            .when_some(slot, |el, (left, width)| el.absolute().top_0().left(px(left)).w(px(width)).block_mouse_except_scroll())
            .cursor_pointer().when(!on, |el| el.hover(|el| el.border_color(theme::accent())))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .role(Role::Tab).aria_selected(on).aria_label(label.clone())
            .when(!appearance::get().tab_preview, |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)))
            .children(mark).when(compact, |el| el.children(self.session_number_badge(target)))
            .children(body)
            // A aba estreita de trás da faixa só tem a contagem das perguntas; o resto fica na dica.
            .when(compact && session.pending_questions > 0, |el| el.child(div().flex_shrink_0().text_size(px(9.)).text_color(theme::warning())
                .child(format!("?{}", session.pending_questions))))
            .on_click(cx.listener(move |this, _, window, cx| this.open_target(&pick, window, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.select_target(&open, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.start_menu(menu_target.clone(), cx)))
            .when(!self.invite_target(target) && !session.read_only(), |el| {
                self.group_row(el, session, remote.then_some(target.server.as_str()), 6., false, &machines.frame, cx).ml(px(0.))
            });
        let tab = popup::anchor(tab, crate::tour::anchors::session_row(&target.server, &target.name))
            .context_menu(sidebar::session_menu(weak, target.server.clone(), session.clone()));
        let Some(plate) = plate else { return Some(tab.into_any_element()) };
        Some(div().relative().flex_shrink_0().child(tab).child(plate).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{groups, mother_group_tag, reveal_offset, Target, SessionInfo};
    use std::collections::HashMap;

    #[test]
    fn mother_tab_shows_the_saved_tag_even_without_group_colors() {
        use super::super::grouping::GroupLook;
        use crate::api::dto::GroupTag;
        let look = GroupLook { color: "blue", tag: Some(GroupTag { label: Some("API".into()), color: Some("blue".into()) }) };
        assert_eq!(mother_group_tag(&look, false), (Some("API".to_owned()), false), "a etiqueta sempre; a cor só com a opção");
        assert_eq!(mother_group_tag(&look, true), (Some("API".to_owned()), true));
        let bare = GroupLook { color: "green", tag: Some(GroupTag { label: None, color: Some("green".into()) }) };
        assert_eq!(mother_group_tag(&bare, false), (None, false), "só cor não é texto");
    }

    fn session(name: &str, group: Option<&str>, label: Option<&str>) -> SessionInfo {
        SessionInfo { name: name.into(), pair_gid: group.map(str::to_owned), pair_task: label.map(str::to_owned), ..Default::default() }
    }

    #[test]
    fn children_show_the_part_of_the_name_that_differs() {
        let short = super::short_names(&["ABC-42-Lead", "ABC-42-backend", "abc41-mobile", "abc41-web", "solo"]);
        assert_eq!(short, ["Lead", "backend", "mobile", "web", "solo"]);
        assert_eq!(super::short_names(&["x-a", "x-uma-filha-de-nome-comprido"])[1], "uma-filha-d…");
    }

    #[test]
    fn groups_come_before_loose_tabs() {
        let (solo, a, b) = (session("solo", None, None), session("a", Some("g"), Some("Par")), session("b", Some("g"), None));
        let grouped = groups(vec![(Target::new("s", "solo"), &solo), (Target::new("s", "a"), &a), (Target::new("s", "b"), &b)], &HashMap::new(), &HashMap::new());
        assert_eq!(grouped[0].members, vec![Target::new("s", "a"), Target::new("s", "b")]);
        assert_eq!(grouped[1].members, vec![Target::new("s", "solo")]);
    }

    #[test]
    fn tab_groups_keep_members_together_and_preserve_the_front() {
        let lead = session("coordenadora", Some("g"), Some("DEMO-42 · Painéis"));
        let other = session("outra", None, None);
        let worker = session("serviço", Some("g"), None);
        let grouped = groups(vec![(Target::new("a", &lead.name), &lead), (Target::new("a", &other.name), &other),
            (Target::new("a", &worker.name), &worker)], &HashMap::new(), &HashMap::new());
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].label.as_deref(), Some("DEMO-42 · Painéis"));
        assert_eq!(grouped[0].members, vec![Target::new("a", "coordenadora"), Target::new("a", "serviço")]);
        assert_eq!(grouped[1].members, vec![Target::new("a", "outra")]);
    }

    #[test]
    fn tab_groups_use_the_orchestrator_without_crossing_servers() {
        let worker = session("executor", Some("g"), Some(" "));
        let mut lead = session("principal", Some("g"), Some("Plano"));
        lead.provider = "orq".into();
        let remote = session("executor", Some("g"), Some("Outro trabalho"));
        let grouped = groups(vec![(Target::new("a", "executor"), &worker), (Target::new("b", "executor"), &remote),
            (Target::new("a", "principal"), &lead)], &HashMap::new(), &HashMap::new());
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].members, vec![Target::new("a", "principal"), Target::new("a", "executor")]);
        assert_eq!(grouped[0].label.as_deref(), Some("Plano"));
        assert_eq!(grouped[1].members, vec![Target::new("b", "executor")]);
        assert_eq!(grouped[1].label, None, "grupo com um membro à vista vira aba solta, na largura padrão");
    }

    #[test]
    fn members_of_one_group_on_two_machines_share_the_band() {
        let owned = |name: &str| SessionInfo { pair_owner: Some("casa".into()), ..session(name, Some("g"), Some("ABC-1")) };
        let (x, y, solo) = (owned("x"), owned("y"), session("z", Some("g"), None));
        let ids = HashMap::from([("a".to_owned(), "casa".to_owned()), ("b".to_owned(), "lab".to_owned())]);
        let grouped = groups(vec![(Target::new("a", "x"), &x), (Target::new("b", "z"), &solo), (Target::new("b", "y"), &y)], &ids, &HashMap::new());
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].members, vec![Target::new("a", "x"), Target::new("b", "y")], "mesma dona e gid: uma faixa");
        assert_eq!(grouped[1].members, vec![Target::new("b", "z")], "gid igual sem dona é outro grupo, da máquina dele");
    }

    #[test]
    fn the_session_that_opened_the_others_becomes_the_single_tab() {
        let lead = session("ABC-42-Lead", Some("g"), Some("ABC-42"));
        let kid = |name: &str| SessionInfo { linked_by: Some("ABC-42-Lead".into()), ..session(name, Some("g"), None) };
        let (web, api, solo) = (kid("ABC-42-web"), kid("ABC-42-api"), session("outra", None, None));
        let grouped = groups(vec![(Target::new("a", &web.name), &web), (Target::new("a", "outra"), &solo),
            (Target::new("a", &lead.name), &lead), (Target::new("a", &api.name), &api)], &HashMap::new(), &HashMap::new());
        assert!(grouped[0].mother, "quem abriu as filhas é a aba do grupo");
        assert_eq!(grouped[0].members[0], Target::new("a", "ABC-42-Lead"));
        assert_eq!(grouped[0].members.len(), 3);
        assert!(!grouped[1].mother);
        // Cadeia: a abriu b, b abriu c; a mãe é a do topo, mesmo listada depois.
        let link = |name: &str, by: &str| SessionInfo { linked_by: Some(by.into()), ..session(name, Some("k"), None) };
        let (b, c, a) = (link("b", "a"), link("c", "b"), session("a", Some("k"), Some("Cadeia")));
        let chain = groups(vec![(Target::new("a", "b"), &b), (Target::new("a", "c"), &c), (Target::new("a", "a"), &a)], &HashMap::new(), &HashMap::new());
        assert_eq!(chain[0].members[0], Target::new("a", "a"));
        // Pareamento de iguais, sem quem abriu: também uma aba só, a da primeira da lista.
        let (x, y) = (session("x", Some("h"), Some("Par")), session("y", Some("h"), None));
        let pair = groups(vec![(Target::new("a", "x"), &x), (Target::new("a", "y"), &y)], &HashMap::new(), &HashMap::new());
        assert!(pair[0].mother);
        assert_eq!(pair[0].members[0], Target::new("a", "x"));
    }

    #[test]
    fn who_formed_the_group_leads_and_a_manual_choice_wins() {
        let formed = |name: &str| SessionInfo { pair_lead: Some("Coord".into()), ..session(name, Some("g"), Some("PM-1")) };
        let (kid, coord) = (formed("Filha"), formed("Coord"));
        let entries = || vec![(Target::new("a", "Filha"), &kid), (Target::new("a", "Coord"), &coord)];
        let auto = groups(entries(), &HashMap::new(), &HashMap::new());
        assert_eq!(auto[0].members[0], Target::new("a", "Coord"), "quem formou o grupo pelo --pair fica na frente");
        let key = auto[0].key.clone().unwrap();
        let chosen = HashMap::from([(key.clone(), Target::new("a", "Filha"))]);
        assert_eq!(groups(entries(), &HashMap::new(), &chosen)[0].members[0], Target::new("a", "Filha"));
        // Escolhida que saiu do grupo não vale: volta a automática.
        let gone = HashMap::from([(key, Target::new("a", "Outra"))]);
        assert_eq!(groups(entries(), &HashMap::new(), &gone)[0].members[0], Target::new("a", "Coord"));
    }

    #[test]
    fn tab_reveal_scrolls_to_the_member_inside_a_wide_group() {
        assert_eq!(reveal_offset(0., (100., 400.), (700., 778.)), -378.);
        assert_eq!(reveal_offset(-400., (100., 400.), (700., 778.)), -400.);
        assert_eq!(reveal_offset(-400., (100., 400.), (100., 284.)), 0.);
    }
}
