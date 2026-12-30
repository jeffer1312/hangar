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
fn waits(s: &SessionInfo) -> bool { s.waits_for_user() }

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
    plate_row(None, machine.into_iter().chain(account).collect(), on).absolute().top(px(-PLATE_H / 2.)).right(px(8.))
}

const PLATE_H: f32 = 12.;

/// A placa com os pedaços na ordem dada, sem posição: na barra quem a põe na borda é o `fit_tab`. `note` vem antes dos pedaços e não encolhe: quem corta com reticências é o nome da conta.
fn plate_row(note: Option<Div>, segments: Vec<PlateSegment>, on: bool) -> Div {
    let segment = |s: PlateSegment| div().min_w_0().flex().items_center().gap(px(3.))
        .child(match s.mark {
            PlateMark::Icon(icon) => chrome::small_icon(icon, 9., s.color).into_any_element(),
            PlateMark::Provider(provider) => super::tags::provider_mark(&provider, 9., s.color),
            PlateMark::None => div().into_any_element(),
        })
        .when(!s.name.is_empty(), |el| el.child(div().min_w_0().truncate().child(s.name)));
    div().max_w(px(180.)).px(px(4.)).h(px(PLATE_H)).flex().items_center().gap(px(6.))
        .rounded(px(3.)).bg(theme::background().alpha(1.)).text_size(px(9.)).line_height(px(12.))
        .text_color(if on { theme::accent_text() } else { theme::muted() })
        .children(note)
        .children(segments.into_iter().map(segment))
}

/// "Esperando você" na placa, onde não disputa largura com o nome; na aba estreita, só o ícone.
fn waiting_note(icon_only: bool) -> Div {
    div().flex_shrink_0().flex().items_center().gap(px(3.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::waiting())
        .child(chrome::small_icon(IconName::MessageCircle, 9., theme::waiting()))
        .when(!icon_only, |el| el.child(tr("beta_chip_awaiting_input")))
}

/// No Automático quem mostra o estado é o avatar; sem avatar na aba da conversa nova, o ícone volta para o fim da linha.
fn tab_state(state: crate::row_layout::StateShow, beta: bool, avatar: bool) -> crate::row_layout::StateShow {
    use crate::row_layout::StateShow;
    if state == StateShow::Auto && beta && !avatar { StateShow::IconAtEnd } else { state }
}

/// Se a espera aparece na placa: no Automático só com a conversa nova, e no "Ícone no fim" sempre. Nos outros a pessoa
/// escolheu onde o estado fica.
fn waits_on_plate(state: crate::row_layout::StateShow, beta: bool) -> bool {
    use crate::row_layout::StateShow;
    match state { StateShow::Auto => beta, StateShow::IconAtEnd => true, StateShow::BadgeOnMark | StateShow::Text => false }
}

/// Contexto usado da sessão, em %: o que o backend leu do transcript, senão o da linha de status (a ordem do PWA e do
/// Expo). Sem a sessão no `parse`: o transcript já foi consultado aqui.
pub(super) fn context_pct(session: &SessionInfo) -> Option<f64> {
    session.context.as_ref().filter(|c| c.window > 0.).map(|c| (c.used / c.window * 100.).clamp(0., 100.))
        .or_else(|| crate::status::parse(session.status_line.as_deref(), None)?.ctx_pct)
}

/// O mesmo uso com o ponto em que o Claude compacta sozinho, para o anel.
pub(super) fn context_level(session: &SessionInfo) -> Option<chrome::ContextLevel> {
    let context = session.context.as_ref();
    context_pct(session).map(|pct| chrome::ContextLevel::new(pct, context.map(|c| c.window), context.and_then(|c| c.compact_at)))
}

/// O que a barra lê uma vez por desenho: quem é esta máquina, para a placa, e o visual dos grupos com o layout das abas.
struct PlateMachines { here: row_pieces::Here, frame: super::grouping::ListFrame }

/// Conta e contexto no rótulo da aba: placa e anel são só desenho.
fn speak_extras(label: &mut String, account: Option<String>, pct: Option<f64>) {
    let ring = pct.map(|p| tr_shared("tags_context_ring", &[("pct", &p.round().to_string())]));
    for extra in [account, ring].into_iter().flatten() { label.push_str(&format!(" · {extra}")); }
}

/// O anel de contexto logo fora do avatar, sem mudar a medida da aba; sem dado, nenhum anel.
pub(crate) fn with_context_ring(mark: AnyElement, level: Option<chrome::ContextLevel>, side: f32) -> AnyElement {
    const GAP: f32 = 3.;
    if level.is_none() { return mark }
    div().relative().size(px(side)).flex_shrink_0()
        .child(div().absolute().top(px(-GAP)).left(px(-GAP)).child(chrome::context_ring(level, side + 2. * GAP, side + 2. * GAP - 1., 1.5)))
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

/// Largura de base do Clássico e limite superior do Automático.
const TAB_WIDTH: f32 = 240.;
/// Na conversa nova o nome da aba solta tem letra maior: ela cresce para o nome caber inteiro.
const BETA_TAB_WIDTH: f32 = 300.;
const REAR_WIDTH: f32 = 88.;
/// O máximo da etiqueta gravada do grupo na borda da aba.
const GROUP_TAG_MAX: f32 = 76.;
const OVERLAP: f32 = 12.;

// Partes da aba por dado simples, sem foco nem clique: a barra põe os dois, a miniatura das novidades (`crate::news`)
// usa as mesmas sem nenhum.

fn tab_width(grouped: bool) -> f32 { if appearance::conversation_beta() && !grouped { BETA_TAB_WIDTH } else { TAB_WIDTH } }

/// A largura da aba na faixa, pela escolha da Aparência.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabSize { Fixed(f32), UpTo(f32), Fitted { base: f32, width: f32 } }

impl TabSize {
    /// `classic`: a largura de sempre desta aba (grupo ou solta).
    fn of(look: &appearance::Appearance, classic: f32) -> Self {
        match look.tab_width {
            appearance::TabWidth::Classic => Self::Fixed(classic),
            appearance::TabWidth::Auto => Self::UpTo(classic),
            appearance::TabWidth::Custom => Self::Fixed(f32::from(look.tab_custom_width)),
        }
    }
}

impl TabSize {
    fn width(self) -> f32 {
        match self { Self::Fixed(width) | Self::UpTo(width) | Self::Fitted { width, .. } => width }
    }

    /// Sem espaço para tudo o que não encolhe: o contador vira um número só, e o estado perde o texto.
    fn narrow(self) -> bool { self.width() < 180. }

    /// Sem espaço na placa para "Esperando você" ao lado da conta.
    fn narrow_plate(self) -> bool { self.width() < 200. }

    /// Quantas filhas cabem na borda de baixo, ao lado da etiqueta do grupo (`tagged`): na aba estreita sobram menos, e as
    /// outras vão para o "+N" e o contador.
    fn kid_chips(self, tagged: bool) -> usize {
        let room = self.width() - 16. - if tagged { GROUP_TAG_MAX + 4. } else { 0. };
        ((room / 48.) as usize).clamp(1, KID_CHIPS)
    }
}

pub(super) const TAB_PAD: f32 = 3.;
pub(super) const TAB_GAP: f32 = 4.;
const MIN_CLASSIC_SCALE: f32 = 0.90;
/// Vão entre a faixa e os botões "+N".
const TRACK_GAP: f32 = 6.;

/// A largura do "+N" é fixa: a página precisa saber quanto ele ocupa antes de ele ser desenhado.
fn counter_width() -> f32 { 60. + 2. * f32::from(appearance::get().ui_text_offset) }

pub(super) fn counter_button(id: &'static str) -> Button { Button::new(id).ghost().small().flex_shrink_0().w(px(counter_width())).px_0() }

/// O anel de foco da primeira e da última aba fica dentro do recorte da rolagem. `tail`: ver `TabPage::tail`.
pub(super) fn tab_strip(scroll: &ScrollHandle, tail: f32) -> Stateful<Div> {
    div().id("tabs-strip").tab_group().flex_shrink_1().min_w_0().h_full()
        .pl(px(TAB_PAD)).pr(px(TAB_PAD + tail)).flex().items_center().gap(px(TAB_GAP)).overflow_x_scroll().track_scroll(scroll)
}

pub(super) fn tab_track() -> Div {
    div().min_w_0().h_full().flex().items_center().gap(px(TRACK_GAP))
}

/// As abas da faixa no tamanho de base, com o espaço total que elas dividem com os botões "+N". A página sai inteira daqui,
/// numa conta só: se dependesse da faixa já medida, cada botão que entra ou sai desenharia antes um quadro errado.
struct TabLine {
    /// Começo e largura de cada aba, contados da primeira.
    tabs: Vec<(f32, f32)>,
    area: f32,
    /// O botão "+N" com o vão ao lado dele.
    button: f32,
    min_scale: f32,
}

/// O que a faixa mostra numa posição da rolagem. Vale para a pintura, o clique e a prévia.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TabPage {
    pub(super) hidden: (usize, usize),
    /// A primeira aba desenhada e a seguinte à última.
    shown: (usize, usize),
    /// Onde a primeira aba desenhada começa, dentro da faixa, e onde ela começa na fileira.
    start: f32,
    origin: f32,
    scale: f32,
    /// A rolagem guardada, já sem o que passou das pontas.
    pub(super) offset: f32,
    /// Folga no fim da fileira: a rolagem precisa chegar ao começo da última página, com ou sem botões.
    pub(super) tail: f32,
}

impl TabLine {
    /// `new_tab`: a largura de uma aba que entrou agora e ainda não foi medida.
    fn of(strip: &ScrollHandle, count: usize, area: f32, mode: appearance::TabWidth, counter: f32, new_tab: f32) -> Self {
        let origin = strip.bounds_for_item(0).map_or(px(0.), |tab| tab.left());
        let mut tabs: Vec<(f32, f32)> = Vec::with_capacity(count);
        for i in 0..count {
            tabs.push(strip.bounds_for_item(i).map_or_else(
                || (tabs.last().map_or(0., |(x, width)| x + width + TAB_GAP), new_tab),
                |tab| (f32::from(tab.left() - origin), f32::from(tab.size.width))));
        }
        // Só o Clássico ajusta a largura das abas ao espaço da página.
        let min_scale = if mode == appearance::TabWidth::Classic { MIN_CLASSIC_SCALE } else { 1. };
        // Antes da primeira medida não há o que esconder.
        let area = if strip.bounds_for_item(0).is_some() { area } else { 0. };
        Self { tabs, area, button: counter + TRACK_GAP, min_scale }
    }

    fn buttons(&self, (left, right): (bool, bool)) -> f32 { self.button * f32::from(u8::from(left) + u8::from(right)) }

    fn room(&self, sides: (bool, bool)) -> f32 { self.area - 2. * TAB_PAD - self.buttons(sides) }

    fn end(&self, i: usize) -> f32 { self.tabs[i].0 + self.tabs[i].1 }

    /// O espaço de `first..=last` com os botões que essa página pede, a soma das abas e a dos vãos.
    fn measure(&self, first: usize, last: usize) -> (f32, f32, f32) {
        let gaps = (last - first) as f32 * TAB_GAP;
        (self.room((first > 0, last + 1 < self.tabs.len())), self.end(last) - self.tabs[first].0 - gaps, gaps)
    }

    fn fits(&self, first: usize, last: usize) -> bool {
        let (room, base, gaps) = self.measure(first, last);
        base * self.min_scale + gaps <= room + 0.5
    }

    /// A última aba da página que começa em `first`.
    fn last_from(&self, first: usize) -> usize {
        (first + 1..self.tabs.len()).rev().find(|&last| self.fits(first, last)).unwrap_or(first)
    }

    /// A primeira aba da página que termina em `last`.
    fn first_to(&self, last: usize) -> usize { (0..last).find(|&first| self.fits(first, last)).unwrap_or(last) }

    /// Quanto se rola dentro de uma pilha maior que a faixa; as outras abas não rolam por dentro.
    fn inner(&self, i: usize) -> f32 {
        if self.fits(i, i) { 0. } else { (self.tabs[i].1 - self.room((true, true))).max(1.) }
    }

    /// Até onde a rolagem vai quando a última página começa em `ending`.
    fn reach(&self, ending: usize) -> f32 { self.tabs[ending].0 + self.inner(ending) }

    fn tail(&self, ending: usize, hidden: (usize, usize)) -> f32 {
        (self.reach(ending) + self.room((hidden.0 > 0, hidden.1 > 0)) - self.end(self.tabs.len() - 1)).max(0.)
    }

    fn page(&self, offset: f32) -> TabPage {
        let count = self.tabs.len();
        let all = TabPage { hidden: (0, 0), shown: (0, count), start: TAB_PAD, origin: 0., scale: 1., offset: 0., tail: 0. };
        if count == 0 || self.area <= 0. || self.end(count - 1) <= self.room((false, false)) + 0.5 { return all; }
        let ending = self.first_to(count - 1);
        let at = (-offset).clamp(0., self.reach(ending));
        // Entre duas abas, vale a mais próxima do começo da faixa.
        let away = |i: usize| (self.tabs[i].0 - at).max(at - self.tabs[i].0 - self.inner(i)).max(0.);
        let first = (0..=ending).min_by(|&a, &b| away(a).total_cmp(&away(b))).unwrap_or(0);
        let (origin, inner) = (self.tabs[first].0, self.inner(first));
        let tail = |hidden| self.tail(ending, hidden);
        if inner > 0. {
            let done = ((at - origin) / inner).clamp(0., 1.);
            let (before, after) = (done * inner > 1., (1. - done) * inner > 1.);
            let hidden = (first + usize::from(before), count - 1 - first + usize::from(after));
            let over = self.tabs[first].1 - self.room((hidden.0 > 0, hidden.1 > 0));
            return TabPage { hidden, shown: (first, first + 1), start: TAB_PAD - done * over, origin, scale: 1., offset: -at, tail: tail(hidden) };
        }
        let last = self.last_from(first);
        let hidden = (first, count - 1 - last);
        let (room, base, gaps) = self.measure(first, last);
        let scale = if self.min_scale < 1. { ((room - gaps) / base).max(self.min_scale) } else { 1. };
        // Sem esticar as abas, a última página encosta no fim, como numa rolagem comum.
        let start = if first > 0 && hidden.1 == 0 { TAB_PAD + room - base * scale - gaps } else { TAB_PAD };
        TabPage { hidden, shown: (first, last + 1), start, origin, scale, offset: -at, tail: tail(hidden) }
    }

    /// A rolagem que mostra a aba `i`. Na pilha maior que a faixa, `part` é o pedaço dela que precisa aparecer.
    fn reveal(&self, page: TabPage, i: usize, part: Option<(f32, f32)>) -> f32 {
        let inner = self.inner(i);
        if inner > 0. {
            let Some((x, width)) = part else { return if page.shows(i) { page.offset } else { -self.tabs[i].0 } };
            let current = if page.shows(i) { page.offset + self.tabs[i].0 } else { 0. };
            return reveal_offset(current, (0., self.room((true, true))), (x, x + width)).clamp(-inner, 0.) - self.tabs[i].0;
        }
        if page.shows(i) { page.offset } else if i < page.shown.0 { -self.tabs[i].0 } else { -self.tabs[self.first_to(i)].0 }
    }

    /// A página vizinha. Dentro de uma pilha maior que a faixa, avança pela própria pilha.
    fn turn(&self, page: TabPage, forward: bool) -> f32 {
        let (first, end) = page.shown;
        let inner = self.inner(first);
        let step = self.room((true, true)).max(1.);
        let within = -page.offset - self.tabs[first].0;
        if forward {
            if inner > 0. && inner - within > 1. { return -(self.tabs[first].0 + (within + step).min(inner)); }
            -self.tabs[end.min(self.tabs.len() - 1)].0
        } else {
            if inner > 0. && within > 1. { return -(self.tabs[first].0 + (within - step).max(0.)); }
            let to = self.first_to(first.saturating_sub(1));
            -(self.tabs[to].0 + self.inner(to))
        }
    }

    /// A aba aberta mudou de lugar e a faixa desliza com ela: todas são desenhadas onde a rolagem está.
    fn sliding(&self, offset: f32) -> TabPage {
        let right = TAB_PAD + self.room((true, true));
        let hidden = self.tabs.iter().fold((0, 0), |(left, after), &(x, width)|
            (left + usize::from(x + offset < -1.), after + usize::from(TAB_PAD + x + width + offset > right + 1.)));
        let tail = self.tabs.len().checked_sub(1).map_or(0., |last| self.tail(self.first_to(last), hidden));
        TabPage { hidden, shown: (0, self.tabs.len()), start: TAB_PAD + offset, origin: 0., scale: 1., offset, tail }
    }
}

impl TabPage {
    fn shows(self, index: usize) -> bool { (self.shown.0..self.shown.1).contains(&index) }

    /// Onde a fileira está pintada, como se fosse só a rolagem.
    fn painted_offset(self) -> f32 { self.start - TAB_PAD - self.origin }

    /// O arredondamento da medida não é outra página.
    fn same(self, other: Self) -> bool {
        self.hidden == other.hidden && self.shown == other.shown && (self.scale - other.scale).abs() < 0.005
            && [(self.start, other.start), (self.origin, other.origin), (self.offset, other.offset), (self.tail, other.tail)]
                .iter().all(|(a, b)| (a - b).abs() <= 1.)
    }

    /// Os limites pintados de uma aba, a partir dos medidos sem a rolagem. Os vãos não crescem.
    fn placed(self, index: usize, view: Bounds<Pixels>, mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let before = f32::from(bounds.left() - view.left()) - TAB_PAD - self.origin;
        let gaps = index.saturating_sub(self.shown.0) as f32 * TAB_GAP;
        bounds.origin.x = view.left() + px(self.start + (before - gaps) * self.scale + gaps);
        bounds.size.width *= self.scale;
        bounds
    }

    /// O tamanho e o deslocamento de cada aba desenhada, na ordem. `preceding` soma as larguras de base deste quadro: na
    /// troca de ordem, a largura medida nesse índice pode ser de outra sessão.
    fn slot(self, index: usize, base_size: TabSize, preceding: &mut f32) -> (TabSize, Pixels) {
        let shift = self.painted_offset() - self.offset;
        if !self.shows(index) || self.scale == 1. { return (base_size, px(shift)); }
        let base = base_size.width();
        let shift = shift + *preceding * (self.scale - 1.);
        *preceding += base;
        (TabSize::Fitted { base, width: base * self.scale }, px(shift))
    }
}

/// A aba da faixa na largura `size`. A placa e a legenda ficam no fluxo com altura zero: contam na largura
/// automática, senão passariam por cima da aba vizinha. Vêm depois da aba porque cobrem a borda dela.
fn fit_tab(size: TabSize, tab: impl IntoElement, plate: Option<Div>, legend: Option<Div>) -> Div {
    let plate = plate.map(|plate| div().h(px(PLATE_H)).my(px(-PLATE_H / 2.)).px(px(8.)).flex().justify_end().child(plate.min_w_0()));
    let content = div().relative().flex_shrink_0().flex().flex_col()
        .child(div().flex().flex_col_reverse().child(tab).children(plate))
        .children(legend.map(|legend| legend.h(px(KID_CHIP)).my(px(-KID_CHIP / 2.)).mx(px(8.)).flex().gap(px(4.))));
    match size {
        TabSize::Fixed(width) => content.w(px(width)),
        TabSize::UpTo(max) => content.max_w(px(max)),
        // Manter o tamanho medido pelo ScrollHandle impede que uma aba que entrou mude a conta do próximo quadro.
        TabSize::Fitted { base, width } => div().relative().flex_shrink_0().w(px(base)).h(px(tab_height()))
            .child(content.absolute().top_0().left_0().w(px(width))),
    }
}

/// O nome da aba, com a largura que ele tem em negrito: abrir a aba muda o peso da letra, e sem a reserva as abas seguintes
/// andariam a cada clique.
fn steady_name(name: String) -> Div {
    div().min_w_0().flex().flex_col().child(div().truncate().child(name.clone()))
        .child(div().h(px(0.)).truncate().font_weight(FontWeight::SEMIBOLD).child(name))
}

/// A caixa da aba: medida, borda e as cores de aberta, de grupo ou solta.
pub(crate) fn tab_frame(on: bool, grouped: bool, compact: bool, waiting: bool) -> Div {
    // Conversa nova: a aba aberta fica neutra com um traço embaixo, e o contorno colorido passa a ser só da que espera
    // resposta, em ciano: selecionada e "precisa de mim" deixam de se confundir. A solta fica mais larga, com o estado
    // dentro dela.
    let beta = appearance::conversation_beta();
    let roomy = beta && !grouped;
    div().flex_shrink_0().w(px(tab_width(grouped))).h(px(tab_height())).px(px(8.))
        .when(roomy, |el| el.pr(px(12.)))
        .when(compact, |el| el.pl(px(20.)))
        .flex().items_center().gap(px(if compact { 4. } else if roomy { 10. } else { 6. })).rounded(px(theme::tab_radius(if roomy { 10. } else { 6. }, tab_height()))).border_1()
        .map(|el| if beta && on {
            let active_bg = theme::tab_active_bg(if theme::legacy() { theme::text().alpha(0.08) } else { theme::selected_row() });
            let active_border = theme::tab_active_border(transparent_black());
            // Na pílula a base só é reta entre as curvas: o traço fica nesse trecho, senão some nas pontas arredondadas.
            let inset = theme::tab_radius(4., tab_height()).max(4.);
            el.relative().bg(active_bg).border_color(active_border).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD)
                .child(div().absolute().left(px(inset)).right(px(inset)).bottom(px(-1.)).h(px(2.)).rounded_full().bg(theme::accent()))
        } else if beta && waiting { el.bg(theme::waiting().alpha(0.10)).border_color(theme::waiting().alpha(0.55)).text_color(theme::text()) }
            else if roomy {
                let default_border = if theme::legacy() { theme::border() } else { theme::control_border().opacity(0.62) };
                el.bg(theme::tab_inactive_bg(transparent_black())).border_color(theme::tab_inactive_border(default_border)).text_color(theme::tab_text(theme::text()))
            }
            else if on { el.bg(theme::tab_active_bg(theme::accent_dim())).border_color(theme::tab_active_border(theme::accent())).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD) }
            else if grouped { el.bg(theme::tab_inactive_bg(theme::raised())).border_color(theme::tab_inactive_border(theme::border())).text_color(theme::tab_text(theme::muted())) }
            // Toda aba tem a borda à vista; a solta fica sem fundo, o que a separa da de grupo.
            else { el.bg(theme::tab_inactive_bg(transparent_black())).border_color(theme::tab_inactive_border(theme::border_strong())).text_color(theme::tab_text(theme::muted())) })
}

/// O fim da linha com o ícone do estado; a que espera resposta diz isso em ciano ao lado dele. `narrow`: só o ícone, na
/// aba estreita e onde a placa já diz que ela espera.
pub(crate) fn beta_tab_end(state: &str, waiting: bool, narrow: bool, mark: Option<AnyElement>) -> Div {
    let icon = if waiting { Some(chrome::small_icon(IconName::MessageCircle, 14., theme::waiting()).into_any_element()) }
        else if state == "working" { mark }
        else if state == "idle" { Some(chrome::small_icon(IconName::CircleCheck, 14., theme::faint()).into_any_element()) }
        else { None };
    div().flex_shrink_0().flex().items_center().gap(px(8.)).text_size(px(12.5)).font_weight(FontWeight::NORMAL)
        .children(icon.map(|icon| div().size(px(16.)).flex().items_center().justify_center().child(icon)))
        .when(waiting && !narrow, |el| el.child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::waiting()).child(tr("beta_chip_awaiting_input"))))
}

/// O nome da aba, com o rótulo do grupo em cima, a marca sem terminal ao lado e a linha de baixo.
pub(crate) fn tab_title(name: String, group_label: Option<&str>, grouped: bool, full: bool, meta: Option<Div>) -> Div {
    div().min_w_0().overflow_hidden().flex_1().flex().flex_col().when(full, |el| el.gap(px(1.)))
        .when_some(group_label, |el, text| el.child(div().truncate().text_size(px(9.)).line_height(px(11.))
            .text_color(theme::accent_text()).child(text.to_owned())))
        .child(div().min_w_0().flex().items_center().gap(px(4.))
            // Conversa nova: o nome da aba solta em 14 px, como no mockup.
            .child(steady_name(name).text_size(px(if grouped { 11. } else if appearance::conversation_beta() { 14. } else { 13. }))
                .line_height(px(if !grouped && appearance::conversation_beta() { 18. } else { 14. }))))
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

/// A sessão de outra pessoa entra no grupo da sessão daqui que tem o par com ela, depois dos membros daqui; sem isso o grupo
/// que só tem o par de fora ficava com um membro e virava aba solta. `outside`: (sessão de fora, rótulo do grupo).
pub(super) fn with_outside(mut out: Vec<TabGroup>, outside: &HashMap<Target, Vec<(Target, String)>>) -> Vec<TabGroup> {
    if outside.is_empty() { return out }
    let mut joined: HashMap<Target, usize> = HashMap::new();
    for (index, group) in out.iter_mut().enumerate() {
        let extra: Vec<(Target, String)> = group.members.iter().flat_map(|t| outside.get(t).into_iter().flatten().cloned()).collect();
        let mut label = None;
        for (target, text) in extra {
            if group.members.contains(&target) { continue }
            joined.entry(target.clone()).or_insert(index);
            group.members.push(target);
            label.get_or_insert(text);
        }
        if let Some(label) = label.filter(|_| !group.mother) {
            group.mother = true;
            group.label = Some(label);
        }
    }
    // A mesma sessão de fora já com aba própria (entrada de convite salva) fica só no grupo que a trouxe.
    for (index, group) in out.iter_mut().enumerate() {
        group.members.retain(|t| joined.get(t).is_none_or(|owner| *owner == index));
    }
    out.retain(|group| !group.members.is_empty());
    out.sort_by_key(|group| !group.mother);
    out
}

impl Hangar {
    /// Sessões de outra pessoa pareadas com cada aba, com a lista da máquina dela já lida.
    fn outside_members(&self, entries: &[(Target, &SessionInfo)]) -> HashMap<Target, Vec<(Target, String)>> {
        entries.iter().filter_map(|(t, s)| {
            let outside: Vec<(Target, String)> = s.outside_pairs().iter().filter(|p| !p.address.is_empty())
                .map(|p| (Target::new(&servers::norm(&p.address), &p.session), tr_shared("pair_tab_with", &[("dono", p.shown_name())])))
                .filter(|(target, _)| self.target_session(target).is_some()).collect();
            (!outside.is_empty()).then(|| (t.clone(), outside))
        }).collect()
    }

    /// A sessão de outra pessoa na janela do grupo: "dono · sessão" e o acesso que eu tenho a ela.
    fn render_outside_tab(&self, target: &Target, session: &SessionInfo, owner: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (pick, key) = (target.clone(), target.clone());
        let id = SharedString::from(format!("tab-outside-{}", target.id()));
        let focus = window.use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let key_focus = focus.clone();
        let level = super::pair_access::level_text(session.guest_kind.as_deref() == Some("share"));
        let label = format!("{owner} · {}", session.name);
        let below = tr_shared("pair_tab_outside_level", &[("dono", owner), ("nivel", &level)]);
        div().id(id).track_focus(&focus).when(focus.is_focused(window), |el| el.focus_ring_style(window, cx)).flex_shrink_0().w(px(260.)).h(px(tab_height())).px(px(8.))
            .flex().items_center().gap(px(8.)).rounded(px(theme::tab_radius(6., tab_height()))).border_1().border_color(theme::accent())
            .bg(theme::tab_inactive_bg(theme::raised())).cursor_pointer().hover(|el| el.bg(theme::hover()))
            .role(Role::Tab).aria_label(format!("{label} · {below}"))
            .child(chrome::small_icon(IconName::Link, 14., theme::accent()))
            .child(div().min_w_0().flex_1().flex().flex_col()
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::text()).child(label))
                .child(div().min_w_0().truncate().text_size(px(10.)).text_color(theme::muted()).child(below)))
            .on_click(cx.listener(move |this, _, window, cx| { this.tab_group_open = None; this.open_target(&pick, window, cx) }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !matches!(event.keystroke.key.as_str(), "enter" | "space") || !key_focus.is_focused(window) { return }
                this.tab_group_open = None;
                this.open_target(&key, window, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    /// Lido por barra, e não por aba: `machine_api` clona a conexão.
    fn plate_machines(&self, cx: &App) -> PlateMachines {
        let layout = crate::row_layout::shared();
        let options = layout.tabs.options;
        PlateMachines { here: self.here(), frame: self.list_frame(crate::row_layout::View::Tabs, layout, options, cx) }
    }

    /// A placa da aba e, para a leitura de tela (que não vê a placa), a conta dela; a máquina o rótulo da aba já diz.
    /// Máquina sem o evento `tags` (servidor antigo) fica como antes: só a máquina, em `legacy`, quando a legenda antiga aparecia.
    /// A placa na ordem da faixa Plaquinha do layout; a máquina e a conta fora dela não entram aqui.
    /// `waiting`: a sessão espera a pessoa, e a placa diz isso.
    fn tab_plate(waiting: Option<Div>, (mut machine, mut account): (Option<PlateSegment>, Option<PlateSegment>), on: bool, order: &[crate::row_layout::Item]) -> Option<Div> {
        use crate::row_layout::{AccountLook, Item, LabelLook};
        // O jeito escolhido vale também na plaquinha: só o ponto (ou o ícone) some com o nome, só o nome some com a marca.
        let segments: Vec<PlateSegment> = order.iter().filter_map(|item| match *item {
            Item::Machine(look) => machine.take().map(|mut s| { match look {
                LabelLook::IconOnly => s.name.clear(), LabelLook::NameOnly => s.mark = PlateMark::None, LabelLook::IconAndName => {} } s }),
            Item::Account(look) => account.take().map(|mut s| { if look == AccountLook::DotOnly { s.name.clear(); } s }),
            _ => None,
        }).collect();
        (waiting.is_some() || !segments.is_empty()).then(|| plate_row(waiting, segments, on))
    }

    /// A máquina e a conta da placa uma vez por aba: o nome da máquina vai ao corpo, a conta ao rótulo falado.
    fn plate_info(&self, target: &Target, session: &SessionInfo, on: bool, legacy: Option<String>, machines: &PlateMachines)
        -> ((Option<PlateSegment>, Option<PlateSegment>), Option<row_pieces::MachineTag>, Option<String>) {
        let (machine, account) = self.plate_parts(target, session, on, legacy, machines);
        // A máquina fora da placa leva o mesmo ícone e a mesma cor da etiqueta.
        let segment = machine.as_ref().map(|m| PlateSegment { mark: PlateMark::Icon(m.icon.clone()), color: m.color.unwrap_or_else(theme::faint),
            name: m.name.clone() });
        let spoken = account.as_ref().map(|a| tr_shared("tags_plate_account", &[("name", &a.name)]));
        ((segment, account), machine, spoken)
    }

    /// Os dois pedaços possíveis da placa: a máquina, quando é outra (`row_machine`), e a conta.
    fn plate_parts(&self, target: &Target, session: &SessionInfo, on: bool, legacy: Option<String>, machines: &PlateMachines)
        -> (Option<row_pieces::MachineTag>, Option<PlateSegment>) {
        let Some(tags) = self.tags.get(&target.server) else {
            let machine = legacy.map(|name| row_pieces::MachineTag { name, icon: IconName::Monitor,
                color: Some(if on { theme::accent_text() } else { theme::faint() }) });
            return (machine, None);
        };
        let machine = self.row_machine(&target.server, Some(&machines.here));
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
        let mut entries: Vec<(Target, &SessionInfo)> = self.ungrouped_tab_targets().into_iter()
            .filter_map(|target| self.target_session(&target).map(|session| (target, session))).collect();
        // Ordem manual: a mesma da barra lateral, com o grupo no lugar do primeiro membro e sem separar quem trabalha.
        let rank = self.order_ranks();
        if let Some(rank) = &rank {
            entries.sort_by_cached_key(|(t, s)| (rank.get(t).copied().unwrap_or(usize::MAX), super::sidebar::text_key(&s.name)));
        }
        let order = appearance::get();
        let recent_first = order.tabs_recent_first && rank.is_none();
        // A ordem por data também separa as que trabalham: assim a aba só muda de lugar quando o turno acaba.
        let split = (order.tabs_working_first || recent_first) && rank.is_none();
        let outside = self.outside_members(&entries);
        let mut hasher = DefaultHasher::new();
        self.hash_identities(&mut hasher);
        let mut seen: Vec<_> = outside.iter().collect();
        seen.sort_by(|a, b| a.0.id().cmp(&b.0.id()));
        seen.hash(&mut hasher);
        (split, recent_first, rank.is_some()).hash(&mut hasher);
        let mut chosen: Vec<_> = self.sidebar.group_leads.iter().collect();
        chosen.sort_by(|a, b| a.0.cmp(b.0));
        chosen.hash(&mut hasher);
        for (t, s) in &entries {
            (t, &s.pair_gid, &s.pair_owner, s.peers(), &s.pair_task, &s.pair_tag, s.orq(), &s.linked_by, &s.pair_lead).hash(&mut hasher);
            rank.as_ref().map(|r| r.get(t)).hash(&mut hasher);
            let busy = super::sidebar::working(s);
            if split { (busy, waits(s)).hash(&mut hasher); }
            // A data de quem trabalha não entra: resposta nova no meio do turno não mexe na barra.
            if recent_first && !busy { s.last_reply_at.map(f64::to_bits).hash(&mut hasher); }
        }
        super::grouping::memo(&self.sidebar.grouping.tabs, hasher.finish(), || {
            let busy: std::collections::HashSet<Target> = entries.iter().filter(|(_, s)| super::sidebar::working(s)).map(|(t, _)| t.clone()).collect();
            let waiting: std::collections::HashSet<Target> = entries.iter().filter(|(_, s)| waits(s)).map(|(t, _)| t.clone()).collect();
            let at: HashMap<Target, f64> = entries.iter().map(|(t, s)| (t.clone(), s.last_reply_at.unwrap_or(0.))).collect();
            let place: HashMap<Target, usize> = entries.iter().enumerate().map(|(i, (t, _))| (t.clone(), i)).collect();
            let mut out = with_outside(groups(entries, &self.identities(), &self.sidebar.group_leads), &outside);
            if rank.is_some() { out.sort_by_key(|g| g.members.iter().filter_map(|t| place.get(t)).min().copied()); }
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

    fn tab_line(&self, count: usize) -> TabLine {
        let look = appearance::get();
        let new_tab = TabSize::of(&look, tab_width(false)).width();
        TabLine::of(&self.tabs_scroll, count, self.sidebar.tab_area, look.tab_width, counter_width(), new_tab)
    }

    pub(super) fn tab_page(&self, count: usize) -> TabPage { self.page_of(&self.tab_line(count)) }

    fn page_of(&self, line: &TabLine) -> TabPage {
        let offset = f32::from(self.tabs_scroll.offset().x);
        // A faixa já acompanha o deslocamento da sessão aberta durante a reordenação.
        if self.sidebar.tab_follow.get().is_some() { line.sliding(offset) } else { line.page(offset) }
    }

    pub(super) fn scroll_tabs_to(&self, offset: f32) {
        self.tabs_scroll.set_offset(point(px(offset), self.tabs_scroll.offset().y));
    }

    /// Onde a aba de `target` começa na janela e a faixa de cima e de baixo dela, já com a rolagem; pela mesma conta do
    /// `reveal_target_tab`. Filha escondida na mãe vale a aba da mãe.
    pub(super) fn tab_anchor(&self, target: &Target) -> Option<(Pixels, Pixels, Pixels)> {
        let viewport = self.tabs_scroll.bounds();
        let groups = self.tab_groups();
        let page = self.tab_page(groups.len());
        for (index, group) in groups.iter().enumerate() {
            if !group.members.contains(target) { continue; }
            let bounds = self.tabs_scroll.bounds_for_item(index)?;
            return Some((page.placed(index, viewport, bounds).left(), viewport.top(), viewport.bottom()));
        }
        None
    }

    /// O espaço que sobra depois dos controles da barra. Mede quanto as abas podem ocupar, mesmo com poucas abertas, e
    /// confere a página: a largura de uma aba ou da janela pode mudar no próprio desenho.
    pub(super) fn check_tab_page(&self, page: TabPage, groups: &[TabGroup], cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let count = groups.len();
        let active = self.selected_target().filter(|_| self.pending_tab_reveal.is_none())
            .filter(|target| groups.iter().enumerate().any(|(i, group)| group.members.contains(target) && page.shows(i)));
        let buttons = self.tab_line(count).buttons((page.hidden.0 > 0, page.hidden.1 > 0));
        canvas(move |rest, _, cx| cx.defer(move |cx| {
            let _ = view.update(cx, |this, cx| {
                let width = f32::from(this.tabs_scroll.bounds().size.width + rest.size.width) + buttons;
                let narrower = width < this.sidebar.tab_area - 0.5;
                this.sidebar.tab_area = width;
                if narrower && let Some(active) = active { this.reveal_target_tab(&active); }
                if !this.tab_page(count).same(page) { this.redraw(panes::Area::Nav, cx); }
            });
        }), |_, _, _, _| {}).flex_1().min_w_0().h(px(0.)).ml(px(-TRACK_GAP))
    }

    pub(super) fn scroll_tabs(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.sidebar.tab_follow.set(None);
        let count = self.tab_groups().len();
        if count == 0 { return; }
        let line = self.tab_line(count);
        self.scroll_tabs_to(line.turn(self.page_of(&line), forward));
        cx.notify();
    }

    /// A aba sob `x` (posição na janela), pela mesma conta do `tab_anchor`; do grupo, a aba da mãe.
    pub(super) fn tab_at(&self, x: Pixels, page: TabPage, groups: &[TabGroup]) -> Option<Target> {
        for (index, group) in groups.iter().enumerate() {
            if !page.shows(index) { continue; }
            let Some(bounds) = self.tabs_scroll.bounds_for_item(index) else { continue; };
            let shown = page.placed(index, self.tabs_scroll.bounds(), bounds);
            if x >= shown.left() && x < shown.right() { return group.members.first().cloned(); }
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
        self.sidebar.tab_follow.set(None);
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
        let groups = self.tab_groups();
        for (index, group) in groups.iter().enumerate() {
            if !group.members.contains(target) { continue; }
            if self.tabs_scroll.bounds_for_item(index).is_none() { self.tabs_scroll.scroll_to_item(index); break; }
            // Filha de um grupo com mãe não tem aba própria na faixa: vale a aba inteira da mãe.
            let part = (!group.mother).then(|| group.members.iter().position(|member| member == target).and_then(|i| group.slot(i))).flatten();
            let line = self.tab_line(groups.len());
            self.scroll_tabs_to(line.reveal(self.page_of(&line), index, part));
            break;
        }
    }

    /// A faixa acompanha a aba até o fim do deslize, a menos que a pessoa role ou outra ordem tome o lugar.
    fn follow_open_tab(&mut self, start: Instant, span: (Pixels, Pixels), target: Target, wrote: Pixels,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.tab_follow.get() != Some(start) { return; }
        let offset = self.tabs_scroll.offset();
        if (offset.x - wrote).abs() > px(0.5) {
            self.sidebar.tab_follow.set(None);
            self.redraw(panes::Area::Nav, cx);
            return;
        }
        let still = cx.reduce_motion() || !window.is_window_active();
        let raw = if still { 1. } else { motion::REORDER.raw_at(start, Instant::now()) };
        let (begin, end) = span;
        let x = begin + (end - begin) * motion::REORDER.ease(raw);
        self.tabs_scroll.set_offset(point(x, offset.y));
        if raw < 1. {
            cx.on_next_frame(window, move |this, window, cx| this.follow_open_tab(start, span, target, x, window, cx));
        } else {
            self.sidebar.tab_follow.set(None);
            // O contador que apareceu no caminho pode ter tomado parte da largura no destino.
            if self.pending_tab_reveal.is_none() && self.selected_target().as_ref() == Some(&target) {
                self.scroll_target_tab(&target);
            }
        }
        cx.notify();
    }

    pub(super) fn render_tab_groups(&self, page: TabPage, bands: &[TabGroup], window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut order = 0;
        // Ordem nova (trabalhando primeiro, mais recente primeiro) desliza cada aba até o lugar novo, como na lista.
        let keys: Vec<String> = bands.iter().map(|g| g.members[0].id().to_string()).collect();
        let target = self.selected_target();
        let open = target.as_ref().and_then(|t| bands.iter().position(|g| g.members.contains(t)));
        let moved = {
            let mut book = self.sidebar.tab_flip.borrow_mut();
            let moved = open.and_then(|new| book.index_of(&keys[new]).filter(|old| *old != new).map(|old| (old, new)));
            book.sections(&keys.iter().map(|k| (k.clone(), String::new())).collect::<Vec<_>>(), std::time::Instant::now(), cx.reduce_motion());
            book.order(&keys);
            moved
        };
        // A aba aberta mudou de lugar: a faixa rola junto com ela, que fica parada onde a pessoa estava olhando.
        if let (Some((old, new)), Some(target)) = (moved, target) && page.shows(old)
            && let Some(before) = self.tabs_scroll.bounds_for_item(old) {
            let start = Instant::now();
            let from = page.placed(old, self.tabs_scroll.bounds(), before).left();
            let raw = self.tabs_scroll.offset().x;
            self.sidebar.tab_follow.set(Some(start));
            cx.on_next_frame(window, move |this, window, cx| {
                let strip = &this.tabs_scroll;
                let painted = px(page.painted_offset());
                let end = strip.bounds_for_item(new).map_or(painted, |now| (from - now.left()).min(px(0.)).max(-strip.max_offset().x));
                this.follow_open_tab(start, (painted, end), target, raw, window, cx);
            });
        }
        let following = self.sidebar.tab_follow.get().is_some();
        let machines = self.plate_machines(cx);
        // Só uma aba-mãe leva a âncora da dica das filhas: duas com o mesmo id brigariam pela posição. Vai na primeira à
        // vista na faixa (posição do quadro anterior), senão a dica esperaria por uma aba rolada para fora.
        let kids_tip = (!machines.frame.options.hide_child_count && self.tour.tip_pending("kids")).then(|| {
            bands.iter().enumerate().position(|(i, g)| g.mother && g.label.is_some() && page.shows(i))
        }).flatten();
        let look = appearance::get();
        let mut preceding = 0.;
        bands.iter().zip(keys).enumerate().map(|(ix, (group, key))| {
            let first = order;
            order += group.members.len();
            let visible = page.shows(ix);
            let base = TabSize::of(&look, tab_width(group.mother));
            // A pilha é desenhada como uma aba só, da largura de todos os membros.
            let stack = (group.label.is_some() && !group.mother).then(|| group.slot(group.members.len() - 1)).flatten().map(|(last, size)| last + size);
            let (size, shift) = page.slot(ix, stack.map_or(base, TabSize::Fixed), &mut preceding);
            let tab = match group.label.as_deref() {
                None => div().flex_shrink_0().children(self.render_session_tab(&group.members[0], None, None, false, first, size, &machines, window, cx)).into_any_element(),
                Some(label) => match group.mother.then(|| self.render_mother_tab(group, label, first, kids_tip == Some(ix), size, &machines, window, cx)).flatten() {
                    Some(tab) => tab,
                    None => {
                        let width = stack.unwrap_or(base.width());
                        let scale = if stack.is_some() { size.width() / width } else { 1. };
                        // Os de trás pintam primeiro; todos mantêm a mesma altura e deixam uma faixa clicável exposta.
                        let tabs = group.members.iter().enumerate().rev().filter_map(|(index, target)| {
                            self.render_session_tab(target, (index == 0).then_some(label), group.slot(index).map(|(x, w)| (x * scale, w * scale)), true, first + index, base, &machines, window, cx)
                        }).collect::<Vec<_>>();
                        div().id(SharedString::from(format!("tab-group-{}", group.members[0].id())))
                            .relative().flex_shrink_0().w(px(width)).h(px(tab_height())).children(tabs).into_any_element()
                    }
                },
            };
            motion::Flip::new(key, tab, self.sidebar.tab_flip.clone())
                .horizontal(following || visible, shift).into_any_element()
        }).collect()
    }

    /// O corpo da aba pelo layout das abas: as peças antes e depois do nome, e o nome com a linha de baixo, montado por `title`.
    #[allow(clippy::too_many_arguments)]
    fn tab_body(&self, target: &Target, session: &SessionInfo, frame: &super::grouping::ListFrame, questions: usize, machine: Option<row_pieces::MachineTag>,
        mother: bool, trim: Option<row_pieces::GroupTrim>, title: impl FnOnce(Option<Div>) -> AnyElement, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::row_layout::{Item as RowItem, ItemKind, Slot, SummaryLook, TimeLook};
        let layout = frame.view_layout();
        let id = target.id();
        let mut parts = row_pieces::Parts::default();
        parts.put(ItemKind::Name, Some(div()));
        parts.put(ItemKind::NoTerminal, session.headless.then(|| div().flex_shrink_0().flex().opacity(0.72).child(chrome::no_terminal_mark(11., theme::muted()))));
        // A aba-mãe não tinha selo nem revisão: o máximo dela fica para o nome e o contador das filhas.
        let mut scheduled = session.scheduled.as_ref().filter(|_| !mother).map(|mark| popup::anchor(
            row_pieces::scheduled_badge(format!("tab-scheduled-{id}"), mark), crate::tour::anchors::SCHEDULED_BADGE).into_any_element());
        // A data do agendamento tomava a largura do nome: havendo linha de baixo, ela abre essa linha. Na mudança de máquina a fase ocupa a linha toda.
        let lowered = scheduled.take_if(|_| self.move_phase(session).is_none() && !layout.items(Slot::Below).is_empty() && layout.find(ItemKind::Badges).is_some_and(|(slot, _)| slot == Slot::Main));
        let badges: Vec<AnyElement> = [
            session.asleep.then(|| badge(tr_shared("session_asleep_badge", &[]), theme::muted()).into_any_element()),
            self.night_outside(&target.server, &target.name).then(|| super::night::outside_tag().into_any_element()),
            scheduled,
        ].into_iter().flatten().filter(|_| !mother).collect();
        parts.put(ItemKind::Badges, (!badges.is_empty()).then(|| div().flex_shrink_0().flex().items_center().gap(px(4.)).children(badges)));
        // A aba é estreita: os subagentes vão só com o robô e o número.
        let (subagents, _) = self.subagents_of(target, session);
        let review = (!mother).then(|| self.work_review_chip_button(target, false, cx)).flatten();
        parts.put(ItemKind::Review, chrome::subagents_and_review(subagents, true, review));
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
            .when_some(ahead, |el, n| el.child(div().text_color(if theme::before_themes() { theme::accent() } else { theme::accent_text() }).child(format!("↑{n}"))))
            .when_some(behind, |el, n| el.child(div().text_color(theme::warning()).child(format!("↓{n}"))))));
        let (added, removed) = (session.git_added.filter(|n| *n > 0), session.git_removed.filter(|n| *n > 0));
        parts.put(ItemKind::Diff, (added.is_some() || removed.is_some()).then(|| div().flex_shrink_0().flex().gap(px(4.)).text_size(px(10.))
            .when_some(added, |el, a| el.child(div().text_color(theme::success()).child(format!("+{a}"))))
            .when_some(removed, |el, r| el.child(div().text_color(theme::removed()).child(format!("−{r}"))))));
        parts.put(ItemKind::ContextPercent, context_pct(session).map(|p| div().flex_shrink_0().text_size(px(10.)).text_color(theme::faint()).child(format!("{}%", p.round()))));
        self.put_more_parts(&mut parts, layout, target, session, &format!("tab-{id}"));
        let mut machine = machine;
        // Trabalhando, com "O que está fazendo agora", a ferramenta em uso no lugar da última resposta.
        let doing = row_pieces::doing(session, frame.options);
        for item in layout.slots.iter().filter(|(slot, _)| !matches!(slot, Slot::Plate | Slot::Hidden)).flat_map(|(_, items)| items.iter().copied()) {
            match item {
                RowItem::Account(look) => parts.put(ItemKind::Account, account_chip(session.conta.as_deref())
                    .filter(|_| trim.is_none_or(|t| t.keeps_account(session.conta.as_deref())))
                    .map(|(label, color)| super::account_part(format!("tab-account-{id}"), label, color, look))),
                RowItem::Time(look) => parts.put(ItemKind::Time, session.last_reply_at.filter(|_| session.state == "idle")
                    .map(|at| div().flex_shrink_0().text_size(px(10.)).text_color(theme::faint())
                        .child(match look { TimeLook::Short => side::since(at), TimeLook::Clock => super::clock(Some(at)).unwrap_or_default() }))),
                RowItem::Summary(look) => parts.put(ItemKind::Summary, doing.clone()
                    .or_else(|| self.coord_waiting_subtitle(&target.server, &session.name, session.shown_state()))
                    .or_else(|| session.last_reply.as_deref().filter(|r| !r.trim().is_empty() && !self.hides_session_reply(r)).map(|r| self.clean_session_reply(r, 120)))
                    .map(|text| div().min_w_0().flex_1().text_size(px(10.)).text_color(theme::muted())
                        .map(|el| if look == SummaryLook::TwoLines { el.line_clamp(2) } else { el.truncate() })
                        .child(text))),
                RowItem::Machine(look) => parts.put(ItemKind::Machine, machine.take()
                    .map(|m| row_pieces::label(SharedString::from(format!("tab-machine-{id}")), m.icon, m.name, look, 10., m.color.unwrap_or_else(theme::faint)))),
                RowItem::Folder(look) => parts.put(ItemKind::Folder, folder_name(session).filter(|f| *f != session.name)
                    .map(|f| row_pieces::label(SharedString::from(format!("tab-folder-{id}")), IconName::Folder, f, look, 10., theme::faint()))),
                RowItem::Branch(look) => parts.put(ItemKind::Branch, shown_branch(session)
                    .filter(|b| trim.is_none_or(|t| t.keeps_branch(b)) || layout.picked(crate::row_layout::View::Tabs, ItemKind::Branch))
                    .map(|b| row_pieces::label(SharedString::from(format!("tab-branch-{id}")), IconName::GitBranch, b, look, 10., theme::faint()))),
                RowItem::Repo(look) => parts.put(ItemKind::Repo, session.repo.clone()
                    .map(|r| row_pieces::label(SharedString::from(format!("tab-repo-{id}")), IconName::BookMarked, r, look, 10., theme::faint()))),
                _ => {}
            }
        }
        let mut lines = row_pieces::assemble(layout, parts, self.row_flash());
        let below = lines.iter().position(|l| l.slot == Slot::Below).map(|at| lines.remove(at).elements);
        let below: Vec<AnyElement> = lowered.into_iter().chain(below.into_iter().flatten()).collect();
        let below = (!below.is_empty()).then(|| div().min_w_0().overflow_hidden().flex().items_center().gap(px(8.)).text_size(px(10.)).line_height(px(12.))
                .font_weight(FontWeight::NORMAL).text_color(theme::faint()).children(below));
        // A fase da mudança de máquina toma a linha de baixo, também na aba compacta.
        let below = match self.move_phase(session) {
            Some(phase) => Some(div().min_w_0().overflow_hidden().flex().items_center().line_height(px(12.)).child(self.move_phase_line(target, phase, 10., cx))),
            None => below,
        };
        let Some(mut main) = lines.into_iter().find(|l| l.slot == Slot::Main) else { return vec![title(below)] };
        match main.name_at { Some(at) => main.elements[at] = title(below), None => main.elements.insert(0, title(below)) }
        main.elements
    }

    /// Grupo com mãe: uma aba só, a dela. As filhas viram etiquetas pequenas sobre o nome (o clique abre a filha); o clique no
    /// resto abre a mãe e a janela com as abas inteiras das filhas, para cima quando a faixa fica embaixo.
    fn render_mother_tab(&self, group: &TabGroup, label: &str, tab_index: usize, kids_anchor: bool, size: TabSize, machines: &PlateMachines, window: &mut Window,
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
        let waits = |s: &SessionInfo| s.waits_for_user() || s.limited == Some(true);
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
        let (hide_tags, hide_count) = (machines.frame.options.hide_child_tags, machines.frame.options.hide_child_count);
        let look = machines.frame.look(mother, session);
        let group_tag = look.label().map(str::to_owned);
        let shown_kids = if hide_tags { 0 } else { size.kid_chips(group_tag.is_some()) };
        let mut chips = kids.iter().take(shown_kids).map(|(target, kid, text)| {
            let pick = target.clone();
            let kid_on = selected.as_ref() == Some(target);
            let outside = self.outside_owner(&target.server, &target.name);
            // O avatar animado é o mesmo da aba: pintado fora da faixa guardada, o giro não a redesenha.
            let mark = match &outside {
                Some(_) => chrome::small_icon(IconName::Link, 9., theme::accent()).into_any_element(),
                None => self.avatar_slot(panes::Area::Nav, format!("tab-kid-mark-{}", target.id()), sidebar::session_look(kid).helper(self.helper_of(target, kid)), 10.),
            };
            let text = outside.as_ref().map_or_else(|| text.clone(), |owner| format!("{} · {text}", owner.split_whitespace().next().unwrap_or(owner)));
            chip().id(SharedString::from(format!("tab-kid-{}", target.id()))).min_w_0().max_w(px(if outside.is_some() { 120. } else { 76. })).cursor_pointer()
                .border_color(if kid_on || outside.is_some() { theme::accent() } else { theme::border_strong() }).hover(|el| el.border_color(theme::accent()))
                .role(Role::Button).aria_label(format!("{} · {} · {}", kid.name, machine(target), state(kid)))
                // A etiqueta corta o nome; parado sobre ela, o nome inteiro com a máquina e o estado.
                .tooltip({
                    let tip = format!("{} · {} · {}", kid.name, machine(target), state(kid));
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .child(mark)
                .child(div().min_w_0().truncate().text_color(if kid_on { theme::text() } else if outside.is_some() { theme::accent_text() } else { theme::tab_text(theme::muted()) }).child(text))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tab_group_open = None;
                    this.open_target(&pick, window, cx);
                    cx.stop_propagation();
                }))
                .into_any_element()
        }).collect::<Vec<_>>();
        // A etiqueta gravada do grupo abre a legenda, na cor dela, como no cabeçalho da barra lateral. Com "Cor por grupo" nas
        // abas, o nome do grupo na janela das filhas leva a mesma cor.
        let group_color = look.hsla();
        if let Some(tag) = group_tag.clone() {
            chips.insert(0, chip().id(SharedString::from(format!("tab-group-tag-{}", mother.id()))).max_w(px(GROUP_TAG_MAX))
                .map(|el| if size.narrow() { el.min_w_0() } else { el.flex_shrink_0() })
                .border_color(group_color).text_color(group_color).font_weight(FontWeight::SEMIBOLD)
                .child(div().min_w_0().truncate().child(tag)).into_any_element());
        }
        let runs = |target: &Target, kid: &SessionInfo| sidebar::working(kid) || self.subagents_of(target, kid).0 > 0 || self.active_children(target).any(sidebar::working);
        let busy: Vec<bool> = kids.iter().map(|(t, s, _)| runs(t, s)).collect();
        let running = busy.iter().filter(|b| **b).count();
        // A filha com etiqueta na borda já anima nela; a que não aparece ali, ou é de outra pessoa (na etiqueta, um ícone de
        // ligação parado), anima no contador, senão o grupo parece parado.
        let unseen: Vec<bool> = kids.iter().zip(&busy).enumerate()
            .map(|(ix, ((t, ..), busy))| *busy && (ix >= shown_kids || self.outside_owner(&t.server, &t.name).is_some())).collect();
        let hidden_running = unseen.contains(&true);
        let mut count = tr_shared("tab_group_children", &[("n", &kids.len().to_string())]);
        if running > 0 { count.push_str(&format!(" · {}", tr_shared("machines_tray_working", &[("n", &running.to_string())]))); }
        if kids.len() > shown_kids && !hide_tags {
            let (key, by_key, tip) = (mother.clone(), mother.clone(), count.clone());
            let more_focus = window.use_keyed_state(SharedString::from(format!("tab-kids-more-{}-focus", mother.id())), cx, |_, cx| cx.focus_handle().tab_stop(true))
                .read(cx).clone();
            // Leva às filhas que não cabem na borda, também com o contador escondido.
            chips.push(chip().id(SharedString::from(format!("tab-kids-more-{}", mother.id()))).flex_shrink_0().border_color(theme::border_strong()).text_color(theme::muted())
                .cursor_pointer().hover(|el| el.border_color(theme::accent())).role(Role::Button).aria_label(count.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .track_focus(&more_focus).when(more_focus.is_focused(window), |el| el.focus_ring_style(window, cx))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.toggle_tab_group(&key, was_open, cx)))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") { this.toggle_tab_group(&by_key, was_open, cx); }
                }))
                .child(format!("+{}", kids.len() - shown_kids)).into_any_element());
        }
        // Quantas filhas de cada agente, na ordem em que aparecem.
        let mut agents: Vec<(chrome::AvatarLook, usize, bool)> = Vec::new();
        for (ix, (_, kid, _)) in kids.iter().enumerate().filter(|_| !hide_count) {
            let look = sidebar::session_look(kid);
            let busy = unseen[ix];
            match agents.iter_mut().find(|(seen, ..)| size.narrow() || seen.glyph() == look.glyph()) {
                Some((_, n, any_busy)) => { *n += 1; *any_busy |= busy; }
                None => agents.push((chrome::AvatarLook::new(look.glyph(), None, "", false), 1, busy)),
            }
        }
        let ctx = context_level(session);
        let frame = &machines.frame;
        let layout = frame.view_layout();
        let on_plate = waits_on_plate(layout.state, appearance::conversation_beta());
        let trim = row_pieces::GroupTrim::of(frame.options.group_rows_trim, true, session.pair_gid.as_ref().map(|_| &*look));
        let (mut parts, plate_machine, account_spoken) = self.plate_info(mother, session, on, multi.then(|| machine(mother)), machines);
        if trim.is_some_and(|t| !t.keeps_account(session.conta.as_deref())) { parts.1 = None; }
        let note = (on_plate && session.waits_for_user()).then(|| waiting_note(size.narrow_plate()));
        let plate = Self::tab_plate(note, parts, on, layout.items(crate::row_layout::Slot::Plate));
        let mut spoken = match &group_tag {
            Some(tag) => format!("{} · {} · {} · {label} · {tag} · {count}", session.name, machine(mother), state(session)),
            None => format!("{} · {} · {} · {label} · {count}", session.name, machine(mother), state(session)),
        };
        speak_extras(&mut spoken, account_spoken, ctx.map(|l| l.pct));
        let aria = self.session_number_label(mother, spoken);
        let side = layout.mark.side(20., 16.);
        let mark = side.map(|side| {
            let look = row_pieces::look_for(layout.state, session).helper(self.helper_of(mother, session));
            let mark = self.avatar_slot(panes::Area::Nav, format!("tab-mark-{}", mother.id()), look, side);
            if layout.ring { with_context_ring(mark, ctx, side) } else { mark }
        });
        let state_end = row_pieces::state_end(layout.state, session, size.narrow() || on_plate,
            (layout.state == crate::row_layout::StateShow::IconAtEnd && session.state == "working")
                .then(|| self.working_mark_slot(panes::Area::Nav, format!("tab-state-{}", mother.id()), 14., theme::accent())));
        let name = trim.map_or_else(|| session.name.clone(), |t| t.name(&session.name).to_owned());
        let body = self.tab_body(mother, session, frame, session.pending_questions as usize + waiting, plate_machine, true, trim, move |below| {
            let full = below.is_some();
            // Base pelo conteúdo: a aba mede o que tem dentro, e com base zero um espaço ou o resumo ao lado tomaria metade do nome.
            div().min_w_0().overflow_hidden().flex_auto().flex().flex_col().when(full, |el| el.gap(px(1.)))
                .child(steady_name(name).text_size(px(12.)).line_height(px(14.)).when(on, |el| el.font_weight(FontWeight::SEMIBOLD)))
                .children(below).into_any_element()
        }, cx);
        let window_tabs = was_open.then(|| {
            let tabs = kids.iter().enumerate().filter_map(|(i, (t, s, _))| {
                let tab = match self.outside_owner(&t.server, &t.name) {
                    Some(owner) => self.render_outside_tab(t, s, &owner, window, cx),
                    None => self.render_session_tab(t, None, None, true, tab_index + 1 + i, TabSize::Fixed(tab_width(false)), machines, window, cx)?,
                };
                // Fecha no clique, não ao soltar o mouse: o arraste da barra de rolagem solto sobre uma filha fecharia a janela.
                Some(div().id(SharedString::from(format!("tab-kid-slot-{}", t.id()))).child(tab)
                    .on_click(cx.listener(|this, _, _, cx| { this.tab_group_open = None; cx.notify(); })).into_any_element())
            }).collect::<Vec<_>>();
            // O nome do grupo numa linha própria, na largura das abas, e as filhas embaixo, uma por linha, rolando quando não
            // cabem: numa linha só, as do fim saíam da janela sem como chegar nelas.
            let room = (f32::from(window.viewport_size().height) - bar_height() - 96.).max(tab_height() * 2.);
            // A placa de cada aba sobe acima dela: a folga em cima e entre as abas não a deixa cortada nem por cima da anterior.
            let list = div().pt(px(8.)).flex().flex_col().gap(px(10.)).children(tabs);
            let body = div().id("tab-group-window").p(px(6.)).flex().flex_col().gap(px(4.))
                .child(div().px(px(4.)).max_w(px(tab_width(false))).flex().items_center().gap(px(6.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
                    // Com "Cor por grupo" nas abas, o nome do grupo leva a cor dele.
                    .text_color(if frame.options.group_colors { group_color } else { theme::accent_text() })
                    .children(group_tag.clone().map(|tag| row_pieces::tag_pill(tag, group_color, 120.)))
                    .child(div().min_w_0().truncate().child(label.to_owned())))
                .child(super::scrolled("tab-group-kids", &self.tab_group_scroll, room, list))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| { this.tab_group_open = None; cx.notify(); }));
            // Âncora num canto fixo da aba: dentro da linha `items_center` a origem do `anchored` seria o meio dela.
            div().absolute().top_0().left_0().child(deferred(anchored().anchor(if bottom { gpui_kit::Anchor::BottomLeft } else { gpui_kit::Anchor::TopLeft })
                .snap_to_window_with_margin(px(8.))
                .child(div().map(|el| if bottom { el.pb(px(6.)) } else { el.pt(px(tab_height() + 6.)) })
                    // Sem bloquear, a roda sobre a lista rolava também a tela de trás.
                    .child(div().occlude().child(chrome::popover(body.into_any_element(), false))))))
        });
        let (pick, open, menu_target, key) = (mother.clone(), mother.clone(), mother.clone(), mother.clone());
        let weak = cx.entity().downgrade();
        let tooltip = aria.clone();
        let tab = div().id(SharedString::from(format!("tab-{}", mother.id()))).relative().track_focus(&focus)
            .h(px(tab_height())).px(px(8.)).flex().items_center().gap(px(6.)).rounded(px(theme::tab_radius(6., tab_height()))).border_1().cursor_pointer()
            .map(|el| if on { el.bg(theme::tab_active_bg(theme::accent_dim())).border_color(theme::tab_active_border(theme::accent())).text_color(theme::text()) }
                // Fundo e borda sempre à vista: a aba de grupo se distingue das soltas sem precisar do mouse.
                else {
                    let group_bg = theme::tab_inactive_bg(if theme::legacy() { theme::text().alpha(0.07) } else { theme::raised() });
                    el.bg(group_bg).border_color(if waiting > 0 { theme::warning() } else if was_open { theme::accent() } else { theme::tab_inactive_border(theme::border_strong()) })
                        .text_color(theme::tab_text(theme::muted())).hover(|el| el.border_color(theme::accent()))
                })
            .when_some(row_pieces::ask_fill(frame.options.row_ask_fill, session, on), |el, fill| el.bg(fill))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .role(Role::Tab).aria_selected(on).aria_label(aria)
            .when(!appearance::get().tab_preview, |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)))
            .children(mark)
            .children(body)
            .children(state_end)
            // Sem o contador, a marca da filha trabalhando fica no fim da própria aba.
            .children((hide_count && hidden_running).then(|| self.working_mark_slot(panes::Area::Nav, format!("tab-kids-working-{}", mother.id()), 14., theme::accent())))
            // A janela das filhas abre pelo contador e pelo "+N" da borda; o resto da aba abre a sessão-mãe.
            .when(!hide_count, |el| el.child(div().id(SharedString::from(format!("tab-kids-{}", mother.id()))).flex_shrink_0().h(px(22.)).px(px(5.))
                .when(kids_anchor, |el| popup::anchor(el, crate::tour::anchors::TAB_KIDS))
                // Borda e fundo no hover: o contador é um botão dentro da aba, e precisa parecer um.
                .flex().items_center().gap(px(3.)).rounded(px(6.)).cursor_pointer().border_1().border_color(transparent_black())
                .when(was_open, |el| el.bg(theme::accent_dim()).border_color(theme::accent()))
                .hover(|el| el.bg(theme::accent_dim()).border_color(theme::accent()))
                .role(Role::Button).aria_label(count.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(count.clone()).build(window, cx))
                .child(div().px(px(5.)).rounded(px(8.)).flex().items_center().gap(px(3.)).text_size(px(10.)).line_height(px(14.))
                    .bg(theme::accent_dim()).text_color(theme::accent_text())
                    .children(agents.iter().map(|(look, n, busy)| div().flex().items_center().gap(px(2.))
                        // No lugar do ícone, na mesma caixa: a aba não muda de largura quando a filha começa ou para.
                        .child(div().size(px(14.)).flex().items_center().justify_center().child(
                            if *busy { self.working_mark_slot(panes::Area::Nav, format!("tab-kids-working-{}-{}", mother.id(), look.glyph()), 14., theme::accent()) }
                            else { chrome::session_avatar(look, 11., None).into_any_element() }))
                        .child(n.to_string()))))
                .child(chrome::small_icon(if bottom { IconName::ChevronUp } else { IconName::ChevronDown }, 10., theme::faint()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.toggle_tab_group(&key, was_open, cx)))
                .on_click(|_, _, cx| cx.stop_propagation())))
            .on_click(cx.listener(move |this, _, window, cx| { this.tab_group_open = None; this.open_target(&pick, window, cx) }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.select_target(&open, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.start_menu(menu_target.clone(), cx)))
            .when(!self.invite_target(mother) && !session.read_only(), |el| {
                self.group_row(el, session, remote.then_some(mother.server.as_str()), theme::tab_radius(6., tab_height()), false, &machines.frame, cx).ml(px(0.))
            })
            .children(self.tab_number(mother, layout, side))
            .children(window_tabs);
        // As filhas montadas na borda de baixo, a partir do canto esquerdo, e a máquina na de cima. Fora da aba e depois
        // dela: o GPUI pinta a borda por cima do conteúdo do próprio elemento, e aqui é a legenda que tem de cobrir a linha.
        let legend = (!chips.is_empty()).then(|| div().children(chips));
        let tab = popup::anchor(tab, crate::tour::anchors::session_row(&mother.server, &mother.name))
            .context_menu(sidebar::session_menu(weak, mother.server.clone(), session.clone()));
        Some(fit_tab(size, tab, plate, legend).into_any_element())
    }

    /// O número do atalho por cima do começo do nome: no fluxo, segurar o atalho alargaria todas as abas e empurraria as
    /// últimas para fora da faixa.
    fn tab_number(&self, target: &Target, layout: &crate::row_layout::ViewLayout, mark: Option<f32>) -> Option<Div> {
        use crate::row_layout::{ItemKind, Slot};
        layout.find(ItemKind::Number).filter(|(slot, _)| *slot != Slot::Hidden)?;
        let badge = self.session_number_badge(target)?;
        Some(div().absolute().top_0().bottom_0().left(px(8. + mark.map_or(0., |side| side + 6.))).flex().items_center().child(badge))
    }

    /// Abre ou fecha a janela das filhas, sempre do começo da lista. Alterna ao apertar o mouse, no mesmo despacho do
    /// "clique fora" da janela (que já fechou): `was_open` ainda é o do quadro com ela aberta.
    fn toggle_tab_group(&mut self, mother: &Target, was_open: bool, cx: &mut Context<Self>) {
        self.tab_group_open = (!was_open).then(|| mother.clone());
        self.tab_group_scroll.set_offset(point(px(0.), px(0.)));
        cx.stop_propagation();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    /// `in_group`: a aba está na faixa de um grupo ou na janela das filhas, onde o "Enxugar linhas do grupo" vale.
    fn render_session_tab(&self, target: &Target, group_label: Option<&str>, slot: Option<(f32, f32)>, in_group: bool, tab_index: usize,
        size: TabSize, machines: &PlateMachines, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        if self.night_outside(&target.server, &target.name) { label.push_str(&format!(" · {}", tr_shared("night_outside_short", &[]))); }
        if let Some(mark) = &session.scheduled { label.push_str(&format!(" · {}", row_pieces::scheduled_text(mark))); }
        if let Some(parent) = &session.orphaned_from { label.push_str(&format!(" · {}", tr_shared("session_orphaned_from", &[("name", parent)]))); }
        let review = self.work_review_badge(&target.server, &target.name);
        if let Some((text, _)) = &review { label.push_str(&format!(" · {text}")); }
        let (subagents, _) = self.subagents_of(target, session);
        if subagents > 0 { label.push_str(&format!(" · {}", chrome::subagents_label(subagents))); }
        if let Some(text) = self.waiting_children_label(target) { label.push_str(&format!(" · {text}")); }
        let beta = appearance::conversation_beta() && slot.is_none();
        let frame = &machines.frame;
        let layout = frame.view_layout();
        let look = frame.member_look(target, session);
        let trim = row_pieces::GroupTrim::of(frame.options.group_rows_trim, in_group, look.as_deref());
        let (mut parts, plate_machine, account_spoken) = self.plate_info(target, session, on, self.multi_server().then(|| machine.to_owned()), machines);
        // Só a placa perde a conta padrão; o rótulo falado segue com ela.
        if trim.is_some_and(|t| !t.keeps_account(session.conta.as_deref())) { parts.1 = None; }
        let shown = trim.map_or_else(|| session.name.clone(), |t| t.name(&session.name).to_owned());
        let ctx = context_level(session);
        // A conta vai no rótulo falado mesmo fora da plaquinha.
        speak_extras(&mut label, account_spoken, ctx.map(|l| l.pct));
        use crate::row_layout::{StateShow};
        let side = if compact { Some(16.) } else { layout.mark.side(20., 16.) };
        let state_show = tab_state(if compact { StateShow::Auto } else { layout.state }, beta, side.is_some());
        // A janela das filhas cobre a camada em que a barra pinta o que anima: ali a marca se desenha dentro da própria aba.
        let in_window = in_group && !grouped;
        let working_mark = || (session.state == "working").then(|| {
            let key = format!("tab-state-{}", target.id());
            if in_window { chrome::WorkingMark::new(SharedString::from(key), 14., theme::accent()).into_any_element() }
            else { self.working_mark_slot(panes::Area::Nav, key, 14., theme::accent()) }
        });
        // A aba de trás de um grupo é posicionada pela faixa dele: sem placa.
        let on_plate = !grouped && waits_on_plate(state_show, beta);
        let note = (on_plate && waits(session)).then(|| waiting_note(size.narrow_plate()));
        let plate = if grouped { None } else { Self::tab_plate(note, parts, on, layout.items(crate::row_layout::Slot::Plate)) };
        let narrow = !grouped && size.narrow() || on_plate;
        let tab_end = row_pieces::state_end(state_show, session, narrow, (state_show == StateShow::IconAtEnd).then(working_mark).flatten());
        let mark = side.map(|side| {
            let (key, look) = (format!("tab-mark-{}", target.id()), row_pieces::look_for(state_show, session).helper(self.helper_of(target, session)));
            let mark = if in_window && look.animated() { chrome::LiveAvatar::new(SharedString::from(key), look, side).into_any_element() }
                else { self.avatar_slot(panes::Area::Nav, key, look, side) };
            if compact || layout.ring { with_context_ring(mark, ctx, side) } else { mark }
        });
        let pick = target.clone();
        let open = target.clone();
        let menu_target = target.clone();
        let label = self.session_number_label(target, label);
        let weak = cx.entity().downgrade();
        // A aba estreita de trás da faixa fica com a marca e o nome: o layout não cabe nela.
        let medium = beta && !on;
        let body: Vec<AnyElement> = if compact {
            vec![tab_title(shown, group_label, grouped, false, None).into_any_element()]
        } else {
            let name = shown;
            let mut body = self.tab_body(target, session, frame, session.pending_questions as usize, plate_machine, false, trim, move |below| {
                let full = below.is_some();
                div().min_w_0().flex_auto().flex().items_center()
                    .child(tab_title(name, group_label, grouped, full, below)
                        .font_weight(if on { FontWeight::SEMIBOLD } else if medium { FontWeight::MEDIUM } else { FontWeight::NORMAL })).into_any_element()
            }, cx);
            body.extend(tab_end);
            body
        };
        let tab = tab_frame(on, grouped, compact, waits(session))
            .when_some(row_pieces::ask_fill(frame.options.row_ask_fill, session, on), |el, fill| el.bg(fill))
            .id(SharedString::from(format!("tab-{}", target.id()))).relative().track_focus(&focus)
            // Na janela das filhas as abas ficam em coluna, todas da mesma largura; solta na faixa, quem mede é o `fit_tab`.
            .when(!in_group, |el| el.w_auto())
            // O negrito da aba aberta fica só no nome, que já reserva a largura dele (`steady_name`).
            .when(!compact, |el| el.font_weight(FontWeight::NORMAL))
            .when_some(slot, |el, (left, width)| el.absolute().top_0().left(px(left)).w(px(width)).block_mouse_except_scroll())
            .cursor_pointer().when(!on, |el| el.hover(|el| el.border_color(theme::accent())))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .role(Role::Tab).aria_selected(on).aria_label(label.clone())
            .when(!appearance::get().tab_preview, |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)))
            .children(mark).when(compact, |el| el.children(self.session_number_badge(target)))
            .children(body)
            .when(!compact, |el| el.children(self.tab_number(target, layout, side)))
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
                self.group_row(el, session, remote.then_some(target.server.as_str()), theme::tab_radius(6., tab_height()), false, &machines.frame, cx).ml(px(0.))
            });
        let tab = popup::anchor(tab, crate::tour::anchors::session_row(&target.server, &target.name))
            .context_menu(sidebar::session_menu(weak, target.server.clone(), session.clone()));
        if grouped { return Some(tab.into_any_element()); }
        Some(fit_tab(size, tab, plate, None).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_tab, groups, reveal_offset, TabSize, Target, SessionInfo, TAB_WIDTH};
    use crate::appearance::{Appearance, TabWidth};
    use gpui::{InteractiveElement as _, ParentElement as _, Styled as _, div, px};
    use std::collections::HashMap;

    /// Abas com a mesma composição da real (nome que cresce, estado fixo): nome curto, longo, legenda larga e espaço ao lado.
    struct Strip(TabSize);

    impl gpui::Render for Strip {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            let tab = |id: &'static str, name: f32, spacer: bool, legend: Option<f32>| {
                let title = div().debug_selector(move || format!("{id}-name")).min_w_0().overflow_hidden().flex_auto().flex().flex_col().child(div().w(px(name)).h(px(14.)));
                let tab = div().debug_selector(move || id.into()).h(px(40.)).px(px(8.)).flex().items_center().gap(px(6.))
                    .child(title).children(spacer.then(|| div().flex_1().min_w(px(4.)))).child(div().size(px(20.)).flex_shrink_0());
                fit_tab(self.0, tab, None, legend.map(|w| div().child(div().w(px(w)).h(px(14.)))))
            };
            div().size_full().child(div().w_full().flex().items_center().overflow_hidden()
                .child(tab("short", 60., false, None)).child(tab("long", 900., false, None)).child(tab("legend", 10., false, Some(120.)))
                .child(tab("spacer", 60., true, None)))
        }
    }

    #[::gpui::test]
    fn a_tab_is_as_wide_as_its_content_up_to_the_maximum(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Strip(TabSize::UpTo(TAB_WIDTH)));
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
        let [short, long, legend] = ["short", "long", "legend"].map(|id| cx.debug_bounds(id).unwrap());
        assert_eq!(short.size.width, px(60. + 6. + 20. + 16.), "sem sobra ao lado do nome");
        assert_eq!(long.size.width, px(TAB_WIDTH), "o nome longo para no máximo");
        assert_eq!(legend.size.width, px(120. + 16.), "a legenda da borda cabe na aba");
        assert_eq!(cx.debug_bounds("spacer-name").unwrap().size.width, px(60.), "o espaço da linha não corta o nome");
        assert_eq!((short.size.height, legend.size.height), (px(40.), px(40.)), "a legenda não muda a altura");
        assert_eq!((long.left(), legend.left()), (short.right(), long.right()), "uma aba não passa por cima da outra");
    }

    #[::gpui::test]
    fn a_fixed_tab_ignores_its_content(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Strip(TabSize::Fixed(100.)));
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
        for id in ["short", "long", "legend", "spacer"] { assert_eq!(cx.debug_bounds(id).unwrap().size.width, px(100.), "{id}"); }
    }

    #[test]
    fn classic_is_the_default_and_custom_uses_the_typed_width() {
        let look = |tab_width| Appearance { tab_width, tab_custom_width: 150, ..Appearance::default() };
        assert_eq!(TabSize::of(&Appearance::default(), 300.), TabSize::Fixed(300.));
        assert_eq!(TabSize::of(&look(TabWidth::Auto), 300.), TabSize::UpTo(300.));
        assert_eq!(TabSize::of(&look(TabWidth::Custom), 300.), TabSize::Fixed(150.));
    }

    #[test]
    fn waiting_goes_to_the_plate_only_where_the_app_decides_the_state() {
        use crate::row_layout::StateShow::*;
        assert_eq!([Auto, IconAtEnd, BadgeOnMark, Text].map(|s| super::waits_on_plate(s, true)), [true, true, false, false]);
        assert_eq!([Auto, IconAtEnd].map(|s| super::waits_on_plate(s, false)), [false, true], "fora da conversa nova o Automático segue sem o texto");
        assert_eq!([(true, true), (true, false), (false, false)].map(|(beta, avatar)| super::tab_state(Auto, beta, avatar)), [Auto, IconAtEnd, Auto]);
        assert_eq!([150., 199., 200., 300.].map(|w| TabSize::Fixed(w).narrow_plate()), [true, true, false, false]);
    }

    #[test]
    fn a_narrow_tab_shows_fewer_children_on_its_edge() {
        assert_eq!([100., 130., TAB_WIDTH].map(|w| TabSize::Fixed(w).kid_chips(false)), [1, 2, 3]);
        assert_eq!([130., 200., TAB_WIDTH].map(|w| TabSize::Fixed(w).kid_chips(true)), [1, 2, 3]);
        assert_eq!(TabSize::UpTo(TAB_WIDTH).kid_chips(true), 3);
    }

    /// A faixa com os botões, montada como no app, que anota cada quadro pintado.
    struct Bar {
        strip: gpui::ScrollHandle,
        mode: TabWidth,
        widths: Vec<f32>,
        area: std::rc::Rc<std::cell::Cell<f32>>,
        frames: std::rc::Rc<std::cell::RefCell<Vec<Vec<(usize, i32, i32)>>>>,
        clicked: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    }

    impl gpui::Render for Bar {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{IntoElement as _, StatefulInteractiveElement as _, canvas, point};
            let page = super::TabLine::of(&self.strip, self.widths.len(), self.area.get(), self.mode, 60., 300.).page(f32::from(self.strip.offset().x));
            self.strip.set_offset(point(px(page.offset), px(0.)));
            self.frames.borrow_mut().push(Vec::new());
            let area = self.area.clone();
            let book = std::rc::Rc::new(std::cell::RefCell::new(crate::motion::FlipBook::default()));
            let mut preceding = 0.;
            let tabs = super::tab_strip(&self.strip, page.tail).children(self.widths.iter().enumerate().map(|(index, &width)| {
                let (size, shift) = page.slot(index, TabSize::Fixed(width), &mut preceding);
                let (frames, clicked) = (self.frames.clone(), self.clicked.clone());
                let body = div().id(("session", index)).h(px(40.)).on_click(move |_, _, _| clicked.set(Some(index)))
                    .child(canvas(|_, _, _| {}, move |b, _, _, _| frames.borrow_mut().last_mut().unwrap()
                        .push((index, f32::from(b.left()).round() as i32, f32::from(b.right()).round() as i32))).size_full());
                crate::motion::Flip::new(index.to_string(), fit_tab(size, body, None, None).into_any_element(), book.clone()).horizontal(page.shows(index), shift)
            }));
            let counter = || div().flex_shrink_0().w(px(60.)).h(px(30.));
            let (strip, buttons) = (self.strip.clone(), 66. * f32::from(u8::from(page.hidden.0 > 0) + u8::from(page.hidden.1 > 0)));
            let rest = canvas(move |rest, _, cx| cx.defer(move |_| area.set(f32::from(strip.bounds().size.width + rest.size.width) + buttons)), |_, _, _, _| {})
                .flex_1().min_w_0().h(px(0.)).ml(px(-super::TRACK_GAP));
            div().size_full().flex().gap(px(super::TRACK_GAP)).child(super::tab_track()
                .children((page.hidden.0 > 0).then(counter)).child(tabs)
                .children((page.hidden.1 > 0).then(counter)))
                .child(rest)
        }
    }

    /// O primeiro quadro depois do giro já é o definitivo: outro diferente em seguida é a barra piscando.
    #[::gpui::test]
    fn each_turn_of_the_wheel_paints_the_tabs_in_place_at_once(cx: &mut gpui::TestAppContext) {
        use gpui::{ScrollDelta, ScrollEvent, TouchPhase, point, size};
        for (mode, widths) in lines() {
            let bar = Bar { mode, widths: widths.clone(), strip: Default::default(), area: Default::default(), frames: Default::default(), clicked: Default::default() };
            let (strip, frames, clicked) = (bar.strip.clone(), bar.frames.clone(), bar.clicked.clone());
            let (_, cx) = cx.add_window_view(move |_, _| bar);
            let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| { let _ = window.draw(cx); });
            for view in [905, 1330, 1725, 2094] {
                strip.set_offset(point(px(0.), px(0.)));
                cx.simulate_resize(size(px(view as f32), px(64.)));
                for _ in 0..4 { draw(cx); }
                let mut settled = frames.borrow().last().unwrap().clone();
                for dy in [-120., 120.] {
                    for _ in 0..34 {
                        frames.borrow_mut().clear();
                        cx.simulate_event(ScrollEvent { position: point(px(view as f32 / 2.), px(32.)), delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                            touch_phase: TouchPhase::Moved, ..Default::default() });
                        for _ in 0..3 { draw(cx); }
                        let frames = frames.borrow();
                        for frame in frames.iter() {
                            let still = frame.len() == frames[0].len() && frame.iter().zip(&frames[0]).all(|(a, b)|
                                a.0 == b.0 && (a.1 - b.1).abs() <= 1 && (a.2 - b.2).abs() <= 1);
                            assert!(still, "{mode:?} {view}: {frames:?}");
                        }
                        settled = frames[0].clone();
                    }
                    assert!(settled.iter().any(|tab| tab.0 == if dy < 0. { widths.len() - 1 } else { 0 }), "{mode:?} {view}: a roda não chegou à ponta");
                }
                let &(index, left, right) = settled.last().unwrap();
                clicked.set(None);
                cx.simulate_click(point(px((left.max(70) + right.min(view - 70)) as f32 / 2.), px(32.)), gpui::Modifiers::default());
                assert_eq!(clicked.get(), Some(index), "o clique vale onde a aba está pintada");
            }
        }
    }

    fn line(widths: &[f32], area: f32, mode: TabWidth) -> super::TabLine {
        let mut x = 0.;
        let tabs = widths.iter().map(|&width| { let tab = (x, width); x += width + super::TAB_GAP; tab }).collect();
        super::TabLine { tabs, area, button: 66., min_scale: if mode == TabWidth::Classic { super::MIN_CLASSIC_SCALE } else { 1. } }
    }

    /// Começo e fim pintados de cada aba da página, dentro da faixa.
    fn edges(line: &super::TabLine, page: super::TabPage) -> Vec<(f32, f32)> {
        let view = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(line.area), px(40.)));
        (page.shown.0..page.shown.1).map(|i| {
            let (x, width) = line.tabs[i];
            let tab = page.placed(i, view, gpui::Bounds::new(gpui::point(px(super::TAB_PAD + x), px(0.)), gpui::size(px(width), px(40.))));
            (f32::from(tab.left()), f32::from(tab.right()))
        }).collect()
    }

    /// Larguras de aba que aparecem na barra: conversa nova com grupos, pilhas, nomes medidos e largura escolhida.
    fn lines() -> Vec<(TabWidth, Vec<f32>)> {
        vec![
            (TabWidth::Classic, vec![240., 240., 300., 300., 300., 300., 300., 300., 300., 300., 300.]),
            (TabWidth::Classic, vec![300., 300., 300., 300., 300., 300., 552., 464.]),
            (TabWidth::Auto, vec![180., 212., 240., 151., 300., 222., 190., 260., 300., 171., 205., 288.]),
            (TabWidth::Auto, vec![300., 1200., 180., 900.]),
            (TabWidth::Custom, vec![180.; 16]),
        ]
    }

    #[test]
    fn the_wheel_crosses_every_tab_and_returns_without_going_back_a_page() {
        for (mode, widths) in lines() {
            for area in (500..2500).step_by(37) {
                let line = line(&widths, area as f32, mode);
                let mut page = line.page(0.);
                if page.hidden == (0, 0) { continue; }
                for step in [-60., 60.] {
                    let mut seen = vec![false; widths.len()];
                    for _ in 0..200 {
                        let next = line.page(page.offset + step);
                        assert!(if step < 0. { next.shown.0 >= page.shown.0 } else { next.shown.0 <= page.shown.0 }, "{mode:?} {area}: a página voltou");
                        assert!(line.page(next.offset).same(next), "{mode:?} {area}: a mesma rolagem deu outra página");
                        // O que está pintado cabe entre os botões, a não ser na pilha maior que a faixa.
                        let edges = edges(&line, next);
                        if line.inner(next.shown.0) == 0. {
                            let room = line.room((next.hidden.0 > 0, next.hidden.1 > 0));
                            assert!(edges[0].0 >= super::TAB_PAD - 1. && edges.last().unwrap().1 <= super::TAB_PAD + room + 1., "{mode:?} {area}: {edges:?}");
                        }
                        (next.shown.0..next.shown.1).for_each(|i| seen[i] = true);
                        page = next;
                    }
                    assert!(seen.iter().all(|&seen| seen), "{mode:?} {area}: alguma aba não apareceu");
                    assert_eq!(if step < 0. { page.hidden.1 } else { page.hidden.0 }, 0, "{mode:?} {area}: a roda não chegou à ponta");
                }
            }
        }
    }

    #[test]
    fn the_counters_page_through_every_tab_both_ways() {
        for (mode, widths) in lines() {
            for area in (500..2500).step_by(37) {
                let line = line(&widths, area as f32, mode);
                // A roda pode ter parado no meio de uma aba: o clique ainda tem de andar.
                for x in (0..2000).step_by(80) {
                    let page = line.page(-(x as f32));
                    for forward in [true, false] {
                        if if forward { page.hidden.1 } else { page.hidden.0 } > 0 { assert!(!line.page(line.turn(page, forward)).same(page), "{mode:?} {area} {x}"); }
                    }
                }
                let mut page = line.page(0.);
                for forward in [true, false] {
                    for _ in 0..40 {
                        if if forward { page.hidden.1 } else { page.hidden.0 } == 0 { break; }
                        let next = line.page(line.turn(page, forward));
                        // Nenhuma aba fica entre uma página e a outra.
                        assert!(if forward { next.shown.0 <= page.shown.1 } else { next.shown.1 >= page.shown.0 }, "{mode:?} {area}");
                        assert!(!next.same(page), "{mode:?} {area}: o clique não andou");
                        page = next;
                    }
                    assert_eq!(if forward { page.hidden.1 } else { page.hidden.0 }, 0, "{mode:?} {area}");
                }
                for i in 0..widths.len() {
                    for from in [0., -9999.] { assert!(line.page(line.reveal(line.page(from), i, None)).shows(i), "{mode:?} {area} {i}"); }
                }
            }
        }
    }

    /// Abre a faixa com estas abas e devolve o que o próximo quadro pinta depois de `change`.
    fn repaint(cx: &mut gpui::TestAppContext, view: f32, before: &[f32], change: impl FnOnce(&mut Bar)) -> Vec<(usize, i32, i32)> {
        let bar = Bar { mode: TabWidth::Classic, widths: before.to_vec(), strip: Default::default(), area: Default::default(), frames: Default::default(), clicked: Default::default() };
        let frames = bar.frames.clone();
        let (bar, cx) = cx.add_window_view(move |_, _| bar);
        cx.simulate_resize(gpui::size(px(view), px(64.)));
        for _ in 0..4 { cx.update(|window, cx| { let _ = window.draw(cx); }); }
        frames.borrow_mut().clear();
        bar.update(cx, |bar, cx| { change(bar); cx.notify(); });
        cx.update(|window, cx| { let _ = window.draw(cx); });
        let first = frames.borrow()[0].clone();
        first
    }

    #[::gpui::test]
    fn a_new_tab_that_fits_hides_no_other(cx: &mut gpui::TestAppContext) {
        let tabs = repaint(cx, 1400., &[300.; 3], |bar| bar.widths.push(300.));
        assert_eq!(tabs.iter().map(|tab| (tab.0, tab.2 - tab.1)).collect::<Vec<_>>(), [(0, 300), (1, 300), (2, 300), (3, 300)]);
    }

    /// No quadro da troca, a largura medida no lugar da aba ainda é a de quem estava ali.
    #[::gpui::test]
    fn swapped_tabs_of_different_widths_keep_the_gap_at_once(cx: &mut gpui::TestAppContext) {
        let tabs = repaint(cx, 900., &[240., 300., 240., 300., 240.], |bar| bar.widths.swap(0, 1));
        assert!(tabs[0].2 - tabs[0].1 > tabs[1].2 - tabs[1].1);
        assert!((tabs[1].1 - tabs[0].2 - super::TAB_GAP as i32).abs() <= 1, "{tabs:?}");
    }

    #[test]
    fn the_bar_draws_every_tab_where_the_scroll_is_while_it_follows_the_open_one() {
        let line = line(&[300.; 6], 700., TabWidth::Classic);
        let page = line.sliding(-145.);
        assert_eq!((page.shown, page.offset), ((0, 6), -145.));
        assert_eq!(edges(&line, page)[1], (162., 462.));
    }

    #[test]
    fn a_gesture_ending_between_two_tabs_settles_on_the_closer_one() {
        let line = line(&[300.; 6], 700., TabWidth::Classic);
        assert_eq!([-140., -160.].map(|x| line.page(x).shown.0), [0, 1]);
    }

    #[test]
    fn classic_fills_the_page_without_compressing_by_more_than_a_tenth() {
        let widths = [240., 300., 300., 240., 300.];
        // Todas cabem apertando menos de um décimo: nenhum botão, e a fileira ocupa a faixa toda.
        let tight = line(&widths, 1298., TabWidth::Classic);
        let page = tight.page(0.);
        assert_eq!(page.hidden, (0, 0));
        assert!((edges(&tight, page)[4].1 - 1295.).abs() < 1.);
        // Não cabem todas: as da página crescem até o botão, nas duas pontas.
        let narrow = line(&widths, 1210., TabWidth::Classic);
        for (x, hidden) in [(0., (0, 1)), (-9999., (1, 0))] {
            let page = narrow.page(x);
            assert_eq!(page.hidden, hidden);
            let edges = edges(&narrow, page);
            assert!((edges[0].0 - 3.).abs() < 1. && (edges[3].1 - (1210. - 66. - 3.)).abs() < 1.);
        }
        for mode in [TabWidth::Custom, TabWidth::Auto] {
            let line = line(&widths, 1298., mode);
            let page = line.page(0.);
            assert_eq!(page.hidden, (0, 1));
            assert_eq!(edges(&line, page)[0], (3., 243.), "fora do Clássico a aba mantém a largura");
        }
    }

    #[test]
    fn a_stack_wider_than_the_bar_scrolls_inside_and_reveals_its_member() {
        let line = line(&[300., 1200., 300.], 600., TabWidth::Classic);
        let page = line.page(-304. - 200.);
        assert_eq!((page.shown, page.hidden), ((1, 2), (2, 2)), "a própria pilha conta nos dois lados");
        let page = line.page(line.reveal(line.page(0.), 1, Some((1100., 100.))));
        let (left, right) = edges(&line, page)[0];
        let room = line.room((page.hidden.0 > 0, page.hidden.1 > 0));
        assert!(left + 1100. >= 2. && right <= 3. + room + 1., "o último membro fica à vista");
    }

    #[test]
    fn mother_tab_shows_the_saved_tag_even_without_group_colors() {
        use super::super::grouping::GroupLook;
        use crate::api::dto::GroupTag;
        let look = GroupLook::new("g", Some(GroupTag { label: Some("API".into()), color: Some("blue".into()) }));
        assert_eq!((look.label(), look.color), (Some("API"), "blue"), "a etiqueta sempre, sem depender da opção");
        let bare = GroupLook::new("g", Some(GroupTag { label: None, color: Some("green".into()) }));
        assert_eq!(bare.label(), None, "só cor não é texto");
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

    #[test]
    fn a_session_paired_only_with_someone_else_becomes_a_group_tab_with_their_session() {
        use super::with_outside;
        let mine = SessionInfo { name: "api".into(), ..Default::default() };
        let solo = SessionInfo { name: "solo".into(), ..Default::default() };
        let theirs = Target::new("par", "checkout");
        let outside = HashMap::from([(Target::new("s", "api"), vec![(theirs.clone(), "par com Ana".to_owned())])]);
        let out = with_outside(groups(vec![(Target::new("s", "solo"), &solo), (Target::new("s", "api"), &mine)], &HashMap::new(), &HashMap::new()), &outside);
        assert_eq!(out[0].members, vec![Target::new("s", "api"), theirs.clone()]);
        assert!(out[0].mother);
        assert_eq!(out[0].label.as_deref(), Some("par com Ana"));
        assert_eq!(out[1].members, vec![Target::new("s", "solo")], "a aba sem par fica solta");
        assert!(!out[1].mother);
        let loose = SessionInfo { name: "checkout".into(), ..Default::default() };
        let twice = with_outside(groups(vec![(Target::new("s", "api"), &mine), (theirs.clone(), &loose)], &HashMap::new(), &HashMap::new()), &outside);
        assert_eq!(twice.len(), 1, "a sessão de fora com aba própria não aparece duas vezes");
    }
}
