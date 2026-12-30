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

/// O anel de foco da primeira e da última aba fica dentro do recorte da rolagem.
pub(super) fn tab_strip(scroll: &ScrollHandle) -> Stateful<Div> {
    div().id("tabs-strip").tab_group().flex_shrink_1().min_w_0().h_full()
        .px(px(TAB_PAD)).flex().items_center().gap(px(TAB_GAP)).overflow_x_scroll().track_scroll(scroll)
}

pub(super) fn tab_track() -> Div {
    div().relative().min_w_0().h_full().flex().items_center().gap(px(6.))
}

/// A rolagem dentro do limite da faixa.
fn strip_offset(x: Pixels, max: Pixels) -> Pixels { x.min(px(0.)).max(-max) }

/// Quantas abas (posições sem a rolagem) ficam fora da faixa, à esquerda e à direita.
fn hidden_tabs(tabs: impl Iterator<Item = Bounds<Pixels>>, viewport: Bounds<Pixels>, offset: Pixels) -> (usize, usize) {
    tabs.fold((0, 0), |(left, right), bounds| {
        let start = bounds.left() + offset;
        let end = start + bounds.size.width;
        // Um único grupo maior que a faixa pode ter membros escondidos nas duas pontas.
        (left + usize::from(start < viewport.left() - px(1.)), right + usize::from(end > viewport.right() + px(1.)))
    })
}

/// Uma aba cortada já entra no +N. Se nenhuma couber inteira, a faixa ainda precisa poder rolar sobre um grupo grande.
fn tab_visible(index: usize, count: usize, hidden: (usize, usize)) -> bool {
    let (left, right) = hidden;
    left + right >= count || (left..count - right).contains(&index)
}

/// O deslocamento livre do touchpad continua no ScrollHandle. A página é o encaixe usado pelo desenho e pelos cliques.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TabPage {
    pub(super) hidden: (usize, usize),
    offset: Pixels,
    shift: Pixels,
    fill: Option<ClassicFill>,
}

/// A rolagem mede as larguras de base. Só a página à vista distribui o espaço entre as abas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClassicFill {
    origin: Pixels,
    start: Pixels,
    scale: f32,
}

impl ClassicFill {
    /// Só sobra espaço se um botão sai sem outro entrar na ponta oposta.
    fn released((left, right): (usize, usize), counters: (Pixels, Pixels)) -> Pixels {
        match (left == 0, right == 0) {
            (true, true) => counters.0 + counters.1,
            (true, false) if counters.1 > px(0.) => counters.0,
            (false, true) if counters.0 > px(0.) => counters.1,
            _ => px(0.),
        }
    }

    fn offset(self, preceding_width: Pixels) -> Pixels {
        self.start - self.origin + preceding_width * (self.scale - 1.)
    }
}

impl TabPage {
    fn from_strip(strip: &ScrollHandle, count: usize, following: bool, mode: appearance::TabWidth, counters: (Pixels, Pixels)) -> Self {
        let (view, max) = (strip.bounds(), strip.max_offset().x);
        let offset = strip_offset(strip.offset().x, max);
        let tab = |i| strip.bounds_for_item(i);
        // A faixa já acompanha o deslocamento da sessão aberta durante a reordenação.
        if following {
            let hidden = hidden_tabs((0..count).filter_map(tab), view, offset);
            return Self { hidden, offset, shift: px(0.), fill: None };
        }
        let layout = |view, x, limit, buttons| Self::measure(count, view, x, limit, tab).fill(mode, count, view, buttons, tab);
        let mut page = layout(view, offset, max, counters);
        let (left, right) = page.hidden;
        // Ao sair de uma ponta, o novo +N ainda não tem medida. Use a do outro botão antes de decidir
        // quantas abas cabem. Mantenha a aba que o gesto acabou de revelar.
        if left > 0 && right > 0 && let Some(fill) = page.fill
            && (counters.0 == px(0.)) != (counters.1 == px(0.)) {
            let button = counters.0.max(counters.1);
            let mut inner = view;
            inner.size.width = (view.size.width - button).max(px(0.));
            let anchor = if counters.1 == px(0.) { fill.offset(px(0.)) }
                else { tab(count - right - 1).map_or(offset, |last| inner.right() - px(TAB_PAD) - last.right()) };
            let next = layout(inner, strip_offset(anchor, max + button), max + button, (button, button));
            if next.fill.is_some() && next.hidden.0 > 0 && next.hidden.1 > 0 { page = next; }
        }
        if let Some(fill) = page.fill {
            // O GPUI limita a rolagem já no quadro em que um contador sai. Use o mesmo limite no desenho.
            let released = ClassicFill::released(page.hidden, counters);
            let raw = strip_offset(offset, (max - released).max(px(0.)));
            // A aba extra pode entrar antes da primeira da página de base.
            page.offset = fill.offset(px(0.));
            page.shift = page.offset - raw;
        }
        page
    }

    fn measure(count: usize, view: Bounds<Pixels>, raw: Pixels, max: Pixels, tab: impl Fn(usize) -> Option<Bounds<Pixels>>) -> Self {
        let outside = |x| hidden_tabs((0..count).filter_map(&tab), view, x);
        let mut offset = raw;
        let mut hidden = outside(offset);
        let (left, right) = hidden;
        // Entre duas abas, escolhe uma para ancorar a página e ainda aproveita o espaço para as vizinhas.
        if left > 0 && right > 0 && left + right == count
            && let (Some(before), Some(after)) = (tab(left - 1), tab(left))
            && let Some(x) = snap_between(view, offset, before, after) {
            offset = strip_offset(x, max);
            hidden = outside(offset);
        }
        if let Some(x) = fit_page(count, view, offset, hidden, &tab) {
            let fitted = strip_offset(x, max);
            if fitted != offset { offset = fitted; hidden = outside(offset); }
        }
        Self { hidden, offset, shift: offset - raw, fill: None }
    }

    fn fill(mut self, mode: appearance::TabWidth, count: usize, view: Bounds<Pixels>, counters: (Pixels, Pixels),
        tab: impl Fn(usize) -> Option<Bounds<Pixels>>) -> Self {
        let (left, right) = self.hidden;
        if mode != appearance::TabWidth::Classic || left + right == 0 || count == 0 { return self; }
        let room = view.size.width - px(2. * TAB_PAD);
        let fit = |first: usize, last: usize| {
            let origin = tab(first)?.left();
            let gaps = px((last - first) as f32 * TAB_GAP);
            let base = tab(last)?.right() - origin - gaps;
            if base <= px(0.) { return None; }
            let hidden = (first, count - 1 - last);
            let available = room - gaps + ClassicFill::released(hidden, counters);
            let scale = f32::from(available) / f32::from(base);
            (scale >= MIN_CLASSIC_SCALE).then_some((hidden, ClassicFill { origin, start: view.left() + px(TAB_PAD), scale }))
        };
        // O próprio +1 pode tirar da largura de base a penúltima aba. Confira a faixa sem os botões:
        // se ela já comporta todas menos uma, experimente trazer a última na mesma passagem.
        if left + right > 1 && count > 1 && let Some((hidden, fill)) = fit(0, count - 1) {
            let full = room + counters.0 + counters.1;
            let prefix = tab(count - 2).is_some_and(|b| b.right() - fill.origin <= full);
            let suffix = tab(count - 1).zip(tab(1)).is_some_and(|(last, second)| last.right() - second.left() <= full);
            if prefix || suffix { return Self { hidden, fill: Some(fill), ..self }; }
        }
        // Se nenhuma cabe inteira no tamanho de base, cada candidata começa sozinha.
        let start = left;
        let end = count - right;
        let previous = left.checked_sub(1).and_then(|i| fit(i, end.saturating_sub(1).max(i)));
        let next = (right > 0).then(|| fit(start.min(end), end)).flatten();
        let chosen = match (previous, next) {
            (Some(prev), Some(next)) => {
                // Voltar pelo +N alinha a última aba na direita. Prefira a vizinha que exige menos deslocamento.
                let raw = self.offset - self.shift;
                let back = view.left() + px(TAB_PAD) - prev.1.origin - raw;
                let forward = tab(end).map_or(px(0.), |b| b.right() + raw - view.right() + px(TAB_PAD));
                if back < forward { prev } else { next }
            }
            (Some(page), _) | (_, Some(page)) => page,
            (None, None) if start < end => match fit(start, end - 1) { Some(page) => page, None => return self },
            _ => return self,
        };
        self.hidden = chosen.0;
        self.fill = Some(chosen.1);
        self
    }

    /// Quando tudo cabia, o primeiro contador ainda pode cobrir a seleção depois de a janela
    /// encolher. O segundo pode ser só a pessoa rolando para longe da seleção.
    fn after_layout(self, strip: &ScrollHandle, width: Pixels, area: Bounds<Pixels>, following: bool, counters: &mut (Pixels, Pixels)) -> bool {
        let previous = width + counters.0 + counters.1;
        let bounds = strip.bounds();
        if bounds.size.width != width && (self.shift != px(0.) || self.fill.is_some()) && !following {
            let x = self.resized_offset(strip.max_offset().x);
            strip.set_offset(point(x, strip.offset().y));
        }
        let available = if *counters == (px(0.), px(0.)) { bounds.size.width } else { area.size.width };
        *counters = ((bounds.left() - area.left()).max(px(0.)), (area.right() - bounds.right()).max(px(0.)));
        available < previous - px(0.5)
    }

    /// Ao retirar o último contador de uma ponta, preserve a página que o retirou.
    fn resized_offset(self, max: Pixels) -> Pixels {
        if self.fill.is_some() {
            if self.hidden.0 == 0 { return px(0.); }
            if self.hidden.1 == 0 { return -max; }
        }
        strip_offset(self.offset, max)
    }

    /// As bordas da pintura, do clique e da prévia vêm da mesma conta. Os intervalos não crescem.
    fn placed(self, index: usize, mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        if let Some(fill) = self.fill && index >= self.hidden.0 {
            let gaps = px((index - self.hidden.0) as f32 * TAB_GAP);
            let before = bounds.left() - fill.origin - gaps;
            bounds.origin.x += fill.offset(before);
            bounds.size.width *= fill.scale;
        } else {
            bounds.origin.x += self.offset;
        }
        bounds
    }

    /// Na troca de ordem, a largura do índice anterior pode ser de outra sessão.
    fn slot(self, base_size: TabSize, preceding: &mut Pixels) -> (TabSize, Pixels) {
        if let (Some(fill), TabSize::Fixed(base)) = (self.fill, base_size) {
            let shift = self.shift + fill.offset(*preceding) - self.offset;
            *preceding += px(base);
            return (TabSize::Fitted { base, width: base * fill.scale }, shift);
        }
        (base_size, self.shift)
    }
}

/// Preserva todas as abas que já cabem. Reúne as sobras das duas pontas para revelar a vizinha mais próxima.
fn fit_page(count: usize, view: Bounds<Pixels>, offset: Pixels, (left, right): (usize, usize),
    tab: impl Fn(usize) -> Option<Bounds<Pixels>>) -> Option<Pixels> {
    if left == 0 || right == 0 || left + right >= count { return None; }
    let before = tab(left - 1)?;
    let after = tab(count - right)?;

    let start = view.left() + px(TAB_PAD);
    let end = view.right() - px(TAB_PAD);
    let first = tab(left)?;
    let last = tab(count - right - 1)?;
    let room = end - start;
    if last.right() - first.left() > room { return None; }

    let fits_before = last.right() - before.left() <= room;
    let fits_after = after.right() - first.left() <= room;
    if fits_before && (!fits_after || start - before.left() - offset <= after.right() + offset - end) {
        // No modo automático pode haver várias abas curtas antes da primeira.
        let mut edge = before.left();
        for i in (0..left - 1).rev() {
            let prev = tab(i)?;
            if last.right() - prev.left() > room { break; }
            edge = prev.left();
        }
        Some(start - edge)
    } else {
        Some(start - first.left())
    }
}

/// Depois da rolagem livre pode não sobrar nenhuma aba inteira. Encaixa a mais próxima, sem prender uma pilha larga.
fn snap_between(view: Bounds<Pixels>, offset: Pixels, before: Bounds<Pixels>, after: Bounds<Pixels>) -> Option<Pixels> {
    let room = view.size.width - px(2. * TAB_PAD);
    if before.size.width > room || after.size.width > room { return None; }
    let back = view.left() + px(TAB_PAD) - before.left();
    let next = view.right() - px(TAB_PAD) - after.right();
    Some(if (back - offset).abs() <= (next - offset).abs() { back } else { next })
}

/// A página seguinte começa na primeira aba escondida. Dentro de um grupo maior que a faixa, avança pelo próprio grupo.
fn page_offset(viewport: Bounds<Pixels>, tab: Bounds<Pixels>, x: Pixels, forward: bool) -> Pixels {
    let left = viewport.left() + px(TAB_PAD);
    let right = viewport.right() - px(TAB_PAD);
    let step = (right - left).max(px(1.));
    if forward {
        let next = left - tab.left();
        if next < x - px(0.5) { next } else { (x - step).max(right - tab.right()) }
    } else {
        let next = right - tab.right();
        if next > x + px(0.5) { next } else { (x + step).min(left - tab.left()) }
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

    pub(super) fn tab_page(&self, count: usize) -> TabPage {
        TabPage::from_strip(&self.tabs_scroll, count, self.sidebar.tab_follow.get().is_some(), appearance::get().tab_width, self.sidebar.tab_counters)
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
            return Some((page.placed(index, bounds).left(), viewport.top(), viewport.bottom()));
        }
        None
    }

    /// A largura de uma aba ou dos contadores pode mudar no próprio desenho.
    pub(super) fn check_tab_page(&self, page: TabPage, groups: &[TabGroup], cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let width = self.tabs_scroll.bounds().size.width;
        let count = groups.len();
        let active = self.selected_target().filter(|_| self.pending_tab_reveal.is_none())
            .filter(|target| groups.iter().enumerate().any(|(i, group)|
                group.members.contains(target) && tab_visible(i, count, page.hidden)));
        canvas(move |area, _, cx| cx.defer(move |cx| {
            let _ = view.update(cx, |this, cx| {
                let strip = &this.tabs_scroll;
                let keep_active = page.after_layout(strip, width, area, this.sidebar.tab_follow.get().is_some(), &mut this.sidebar.tab_counters);
                if keep_active && let Some(active) = active {
                    this.reveal_target_tab(&active);
                }
                if this.tab_page(count) != page { this.redraw(panes::Area::Nav, cx); }
            });
        }), |_, _, _, _| {}).absolute().inset_0()
    }

    pub(super) fn scroll_tabs(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.sidebar.tab_follow.set(None);
        let groups = self.tab_groups();
        let page = self.tab_page(groups.len());
        let (left, right) = page.hidden;
        let Some(index) = (if forward { groups.len().checked_sub(right) } else { left.checked_sub(1) }) else { return; };
        let Some(tab) = self.tabs_scroll.bounds_for_item(index) else { return; };
        // O contador que reaparece ocupa espaço. O próximo quadro confere a aba depois dessa medida.
        if tab.size.width <= self.tabs_scroll.bounds().size.width - px(2. * TAB_PAD) {
            self.pending_tab_reveal = groups.get(index).and_then(|group| group.members.first()).cloned();
        }
        let offset = self.tabs_scroll.offset();
        let next = page_offset(self.tabs_scroll.bounds(), tab, page.offset, forward);
        self.tabs_scroll.set_offset(point(strip_offset(next, self.tabs_scroll.max_offset().x), offset.y));
        cx.notify();
    }

    /// A aba sob `x` (posição na janela), pela mesma conta do `tab_anchor`; do grupo, a aba da mãe.
    pub(super) fn tab_at(&self, x: Pixels, page: TabPage, groups: &[TabGroup]) -> Option<Target> {
        for (index, group) in groups.iter().enumerate() {
            if !tab_visible(index, groups.len(), page.hidden) { continue; }
            let Some(bounds) = self.tabs_scroll.bounds_for_item(index) else { continue; };
            let shown = page.placed(index, bounds);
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
            let page = self.tab_page(groups.len());
            if page.fill.is_some() && tab_visible(index, groups.len(), page.hidden) { return; }
            let viewport = self.tabs_scroll.bounds();
            if let Some(bounds) = self.tabs_scroll.bounds_for_item(index) {
                // Filha de um grupo com mãe não tem aba própria na faixa: vale a aba inteira da mãe.
                let offset = self.tabs_scroll.offset();
                let inset = px((f32::from(viewport.size.width) / 2.).min(TAB_PAD));
                let slot = (!group.mother && bounds.size.width > viewport.size.width - inset * 2.)
                    .then(|| group.members.iter().position(|member| member == target).and_then(|i| group.slot(i))).flatten();
                let left = f32::from(bounds.left());
                let target = slot.map_or((left, f32::from(bounds.right())), |(x, w)| (left + x, left + x + w));
                let view = (f32::from(viewport.left() + inset), f32::from(viewport.right() - inset));
                let x = reveal_offset(f32::from(offset.x), view, target);
                // A pilha é desenhada como uma aba só. Nenhuma vizinha inteira pode ocultar o membro escolhido.
                let x = if slot.is_some() { x.max(view.1 - f32::from(bounds.right())).min(view.0 - left) } else { x };
                self.tabs_scroll.set_offset(point(px(x), offset.y));
            } else { self.tabs_scroll.scroll_to_item(index); }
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
        if let (Some((old, new)), Some(target)) = (moved, target) && tab_visible(old, bands.len(), page.hidden)
            && let Some(before) = self.tabs_scroll.bounds_for_item(old) {
            let start = Instant::now();
            let from = page.placed(old, before).left();
            let raw = self.tabs_scroll.offset().x;
            self.sidebar.tab_follow.set(Some(start));
            cx.on_next_frame(window, move |this, window, cx| {
                let strip = &this.tabs_scroll;
                let end = strip.bounds_for_item(new).map_or(page.offset, |now| strip_offset(from - now.left(), strip.max_offset().x));
                this.follow_open_tab(start, (page.offset, end), target, raw, window, cx);
            });
        }
        let following = self.sidebar.tab_follow.get().is_some();
        let machines = self.plate_machines(cx);
        // Só uma aba-mãe leva a âncora da dica das filhas: duas com o mesmo id brigariam pela posição. Vai na primeira à
        // vista na faixa (posição do quadro anterior), senão a dica esperaria por uma aba rolada para fora.
        let kids_tip = (!machines.frame.options.hide_child_count && self.tour.tip_pending("kids")).then(|| {
            bands.iter().enumerate().position(|(i, g)| g.mother && g.label.is_some() && tab_visible(i, bands.len(), page.hidden))
        }).flatten();
        let look = appearance::get();
        let mut preceding = px(0.);
        bands.iter().zip(keys).enumerate().map(|(ix, (group, key))| {
            let first = order;
            order += group.members.len();
            let visible = tab_visible(ix, bands.len(), page.hidden);
            let base = TabSize::of(&look, tab_width(group.mother));
            let (size, shift) = if visible { page.slot(base, &mut preceding) } else { (base, page.shift) };
            let tab = match group.label.as_deref() {
                None => div().flex_shrink_0().children(self.render_session_tab(&group.members[0], None, None, false, first, size, &machines, window, cx)).into_any_element(),
                Some(label) => match group.mother.then(|| self.render_mother_tab(group, label, first, kids_tip == Some(ix), size, &machines, window, cx)).flatten() {
                    Some(tab) => tab,
                    None => {
                        let (last, size) = group.slot(group.members.len() - 1).expect("grupo com membro");
                        let width = last + size;
                        // Os de trás pintam primeiro; todos mantêm a mesma altura e deixam uma faixa clicável exposta.
                        let tabs = group.members.iter().enumerate().rev().filter_map(|(index, target)| {
                            self.render_session_tab(target, (index == 0).then_some(label), group.slot(index), true, first + index, base, &machines, window, cx)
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
    use super::{fit_tab, groups, hidden_tabs, reveal_offset, strip_offset, TabSize, Target, SessionInfo, TAB_WIDTH};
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

    #[test]
    fn pages_follow_the_edges_of_variable_width_tabs() {
        let bounds = |x: f32, w: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(w), px(40.)));
        let view = bounds(20., 500.);
        let tabs = [bounds(23., 220.), bounds(247., 240.), bounds(491., 180.), bounds(675., 160.)];
        let hidden = hidden_tabs(tabs.into_iter(), view, px(0.));
        assert_eq!(hidden, (0, 2));
        assert!(!super::tab_visible(2, tabs.len(), hidden));
        let next = super::page_offset(view, tabs[2], px(0.), true);
        assert_eq!(tabs[2].left() + next, view.left() + px(3.));
        let back = super::page_offset(view, tabs[1], next, false);
        assert_eq!(strip_offset(back, px(318.)), px(0.));
        let huge = bounds(23., 1170.);
        let middle = super::page_offset(view, huge, px(0.), true);
        assert_eq!(hidden_tabs([huge].into_iter(), view, middle), (1, 1));
        assert!(super::tab_visible(0, 1, (1, 1)));
        assert_eq!(super::page_offset(view, huge, middle, true), px(-676.));
        let beside = hidden_tabs([huge, bounds(1197., 240.)].into_iter(), view, px(-920.));
        assert!(!super::tab_visible(0, 2, beside));
        assert!(super::tab_visible(1, 2, beside));
    }

    #[::gpui::test]
    fn scrolling_away_from_the_last_tab_survives_the_right_counter_appearing(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement as _, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, TouchPhase, VisualTestContext, canvas, point, size};
        use std::{cell::Cell, rc::Rc};

        #[derive(Default)]
        struct Bar {
            strip: gpui::ScrollHandle,
            counters: Rc<Cell<(gpui::Pixels, gpui::Pixels)>>,
            painted: Rc<Cell<(usize, usize)>>,
            keep_active_at: Rc<Cell<Option<gpui::Pixels>>>,
            clicked: Rc<Cell<Option<usize>>>,
        }

        impl gpui::Render for Bar {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
                let widths = [300., 300., 300., 300., 300., 300., 300., 300., 240., 240., 300., 300.];
                let page = super::TabPage::from_strip(&self.strip, widths.len(), false, TabWidth::Classic, self.counters.get());
                self.painted.set(page.hidden);
                let (strip, counters, keep_active_at) = (self.strip.clone(), self.counters.clone(), self.keep_active_at.clone());
                let width = strip.bounds().size.width;
                let measure = canvas(move |area, _, cx| cx.defer(move |_| {
                    let mut sizes = counters.get();
                    if page.after_layout(&strip, width, area, false, &mut sizes) { keep_active_at.set(Some(strip.bounds().size.width)); }
                    counters.set(sizes);
                }), |_, _, _, _| {}).absolute().inset_0();
                let book = Rc::new(std::cell::RefCell::new(crate::motion::FlipBook::default()));
                let mut preceding = px(0.);
                let tabs = super::tab_strip(&self.strip).children(widths.into_iter().enumerate().map(|(index, width)| {
                    let visible = super::tab_visible(index, widths.len(), page.hidden);
                    let base = TabSize::Fixed(width);
                    let (size, shift) = if visible { page.slot(base, &mut preceding) } else { (base, page.shift) };
                    let clicked = self.clicked.clone();
                    let body = div().id(("session", index)).debug_selector(move || format!("session-{index}")).h(px(40.))
                        .on_click(move |_, _, _| clicked.set(Some(index)));
                    let slot = fit_tab(size, body, None, None);
                    crate::motion::Flip::new(index.to_string(), slot.into_any_element(), book.clone()).horizontal(visible, shift)
                }));
                let counter = || div().flex_shrink_0().w(px(48.)).h(px(30.));
                div().size_full().flex().child(super::tab_track().child(measure)
                    .children((page.hidden.0 > 0).then(counter)).child(tabs)
                    .children((page.hidden.1 > 0).then(counter)))
            }
        }

        fn draw(cx: &mut VisualTestContext) { cx.update(|window, cx| { let _ = window.draw(cx); }); }
        fn wheel(cx: &mut VisualTestContext, dy: f32) {
            cx.simulate_event(ScrollEvent { position: point(px(320.), px(32.)), delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                touch_phase: TouchPhase::Moved, ..Default::default() });
        }

        let bar = Bar::default();
        let (painted, clicked, keep_active_at) = (bar.painted.clone(), bar.clicked.clone(), bar.keep_active_at.clone());
        let (_, cx) = cx.add_window_view(move |_, _| bar);
        cx.simulate_resize(size(px(1653.), px(64.)));
        for _ in 0..4 { draw(cx); }
        wheel(cx, -4000.);
        for _ in 0..4 { draw(cx); }
        assert_eq!(painted.get(), (6, 0), "fim da barra");
        wheel(cx, 240.);
        for frame in 0..4 {
            draw(cx);
            assert_eq!(painted.get(), (5, 1), "o +1 da direita não pode desfazer o gesto no quadro {frame}");
            assert!((cx.debug_bounds("session-5").unwrap().left() - px(57.)).abs() <= px(1.));
            assert!((cx.debug_bounds("session-10").unwrap().right() - px(1596.)).abs() <= px(1.));
            assert!(cx.debug_bounds("session-11").is_none());
        }
        cx.simulate_click(point(px(320.), px(32.)), gpui::Modifiers::default());
        assert_eq!(clicked.get(), Some(5), "o clique fica na aba que chegou sob o ponteiro");

        // Gestos curtos na mesma direção, inclusive nas duas trocas de contador.
        for dx in [60., -60.] {
            for _ in 0..40 {
                let old = painted.get().0;
                cx.simulate_event(ScrollEvent { position: point(px(320.), px(32.)), delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
                    touch_phase: TouchPhase::Moved, ..Default::default() });
                draw(cx);
                let new = painted.get();
                assert!(if dx > 0. { new.0 <= old } else { new.0 >= old }, "a rolagem inverteu a direção");
                draw(cx);
                draw(cx);
                assert_eq!(painted.get(), new, "o redesenho sozinho não troca a página");
            }
            if dx > 0. { assert_eq!(painted.get().0, 0); } else { assert_eq!(painted.get().1, 0); }
        }

        // Aqui, a penúltima sessão sai da tela. O contador não pode pedir que a seleção volte.
        keep_active_at.set(None);
        cx.simulate_resize(size(px(1633.), px(64.)));
        for _ in 0..4 { draw(cx); }
        assert!(keep_active_at.take().is_some(), "a janela encolheu de verdade");
        wheel(cx, 240.);
        for _ in 0..4 {
            draw(cx);
            assert_eq!(painted.get(), (5, 2));
            assert_eq!(keep_active_at.get(), None, "o novo contador não redimensionou a janela");
            assert!((cx.debug_bounds("session-9").unwrap().right() - px(1576.)).abs() <= px(1.));
            assert!(cx.debug_bounds("session-10").is_none());
        }

        // As três primeiras ainda cabem logo após encolher, mas a terceira perde o lugar para o primeiro +N.
        cx.simulate_resize(size(px(3600.), px(64.)));
        for _ in 0..4 { draw(cx); }
        assert_eq!(painted.get(), (0, 0));
        keep_active_at.set(None);
        cx.simulate_resize(size(px(850.), px(64.)));
        for _ in 0..4 { draw(cx); }
        assert_eq!(painted.get(), (0, 10));
        assert_eq!(keep_active_at.get(), Some(px(796.)), "rever a seleção já descontando o contador");
    }

    #[::gpui::test]
    fn the_fitted_tabs_receive_clicks_where_they_are_painted(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement as _, StatefulInteractiveElement as _, point};
        use std::{cell::Cell, rc::Rc};

        #[derive(Default)]
        struct ScrolledTabs {
            strip: gpui::ScrollHandle,
            clicked: Rc<Cell<Option<usize>>>,
            classic: bool,
            swap_first_two: bool,
        }

        impl gpui::Render for ScrolledTabs {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
                let (mode, room, mut widths) = if self.classic { (TabWidth::Classic, 724., [240., 300., 240., 300., 240.]) }
                    else { (TabWidth::Auto, 500., [220., 150., 140., 180., 140.]) };
                if self.swap_first_two { widths.swap(0, 1); }
                let page = super::TabPage::from_strip(&self.strip, widths.len(), false, mode, Default::default());
                let book = Rc::new(std::cell::RefCell::new(crate::motion::FlipBook::default()));
                let row = div().id("strip").w(px(room)).h(px(52.)).px(px(super::TAB_PAD)).flex().gap(px(super::TAB_GAP))
                    .overflow_x_scroll().track_scroll(&self.strip);
                let mut preceding = px(0.);
                div().size_full().child(row.children(widths.into_iter().enumerate().map(|(index, width)| {
                    let clicked = self.clicked.clone();
                    let visible = super::tab_visible(index, widths.len(), page.hidden);
                    let base = TabSize::Fixed(width);
                    let (size, shift) = if visible { page.slot(base, &mut preceding) } else { (base, page.shift) };
                    let tab = div().id(("tab", index)).debug_selector(move || format!("tab-{index}"))
                        .h(px(40.)).flex_shrink_0().on_click(move |_, _, _| clicked.set(Some(index)));
                    let slot = fit_tab(size, tab, None, None);
                    crate::motion::Flip::new(index.to_string(), slot.into_any_element(), book.clone())
                        .horizontal(visible, shift)
                })))
            }
        }

        let tabs = ScrolledTabs { classic: true, ..Default::default() };
        let (strip, clicked) = (tabs.strip.clone(), tabs.clicked.clone());
        let (view, classic) = cx.add_window_view(move |_, _| tabs);
        classic.update(|window, cx| { let _ = window.draw(cx); });
        classic.update(|window, cx| { let _ = window.draw(cx); });
        assert!((classic.debug_bounds("tab-2").unwrap().right() - px(721.)).abs() <= px(1.));
        assert!(classic.debug_bounds("tab-3").is_none());
        classic.simulate_click(point(px(708.), px(20.)), gpui::Modifiers::default());
        assert_eq!(clicked.get(), Some(2));
        // Mesmo total, larguras trocadas. A primeira aba já precisa usar a largura nova neste quadro.
        view.update(classic, |tabs, cx| { tabs.swap_first_two = true; cx.notify(); });
        classic.update(|window, cx| { let _ = window.draw(cx); });
        let first = classic.debug_bounds("tab-0").unwrap();
        let second = classic.debug_bounds("tab-1").unwrap();
        assert!(first.size.width > second.size.width);
        assert!((second.left() - first.right() - px(4.)).abs() <= px(1.));
        strip.set_offset(point(-strip.max_offset().x, px(0.)));
        classic.update(|window, cx| { let _ = window.draw(cx); });
        assert!((classic.debug_bounds("tab-2").unwrap().left() - px(3.)).abs() <= px(1.));
        assert!((classic.debug_bounds("tab-4").unwrap().right() - px(721.)).abs() <= px(1.));
        clicked.set(None);
        classic.simulate_click(point(px(12.), px(20.)), gpui::Modifiers::default());
        assert_eq!(clicked.get(), Some(2));

        let tabs = ScrolledTabs::default();
        let (strip, clicked) = (tabs.strip.clone(), tabs.clicked.clone());
        let (_, cx) = cx.add_window_view(move |_, _| tabs);
        cx.update(|window, cx| { let _ = window.draw(cx); });
        strip.set_offset(point(px(-145.), px(0.)));
        cx.update(|window, cx| { let _ = window.draw(cx); });
        assert_eq!(cx.debug_bounds("tab-1").unwrap().left(), px(3.));
        assert_eq!(cx.debug_bounds("tab-3").unwrap().right(), px(481.));
        assert!(cx.debug_bounds("tab-0").is_none());
        assert_eq!(super::TabPage::from_strip(&strip, 5, true, TabWidth::Classic, Default::default()).offset, px(-145.), "a animação mantém a rolagem contínua");
        cx.simulate_click(point(px(12.), px(20.)), gpui::Modifiers::default());
        assert_eq!(clicked.get(), Some(1));
    }

    #[test]
    fn two_cut_edges_leave_room_for_another_whole_tab() {
        // Com as pontas cortadas havia duas à esquerda, quatro à vista e onze à direita.
        let bounds = |x: f32, w: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(w), px(40.)));
        let view = bounds(171., 1540.);
        let tabs: Vec<_> = (0..17).map(|i| {
            let x = 174. + i as f32 * 304. - if i > 2 { 60. } else { 0. };
            bounds(x, if i == 2 { 240. } else { 300. })
        }).collect();
        let page = |x| super::TabPage::measure(tabs.len(), view, px(x), px(3570.), |i| tabs.get(i).copied());
        for x in [-366., -378.] {
            assert_eq!(hidden_tabs(tabs.iter().copied(), view, px(x)), (2, 11));
            let packed = page(x);
            assert_eq!(packed.hidden, (1, 11));
            assert_eq!(tabs[1].left() + packed.offset, px(174.));
            assert_eq!(tabs[5].right() + packed.offset, px(1630.));
            assert_eq!(px(x) + packed.shift, packed.offset);
        }
        assert_eq!(page(-542.).hidden, (2, 10), "a próxima aba cabe ao avançar");
        let next = super::page_offset(view, tabs[6], page(-366.).offset, true);
        assert_eq!(page(f32::from(next)).hidden.0, 6);
        assert_eq!(page(-3570.).hidden.1, 0);
        assert_eq!(page(0.).hidden.0, 0);
    }

    #[test]
    fn classic_fills_either_edge_without_compressing_by_more_than_a_tenth() {
        let widths = [240., 300., 300., 240., 300.];
        let mut x = 3.;
        let tabs = widths.map(|width| {
            let b = gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(width), px(40.)));
            x += width + 4.;
            b
        });
        let layout = |width: f32, at_end: bool, mode| {
            let view = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(width), px(40.)));
            let max = px(1402. - width);
            let at = |i| tabs.get(i).copied();
            super::TabPage::measure(5, view, if at_end { -max } else { px(0.) }, max, at).fill(mode, 5, view, Default::default(), at)
        };
        // Sobram 200 px na ponta direita. Na esquerda, trocando o lado da rolagem, sobram 140 px.
        for at_end in [false, true] {
            let page = layout(1298., at_end, TabWidth::Classic);
            assert_eq!(page.hidden, (0, 0));
            let mut edge = px(3.);
            for (i, bounds) in tabs.iter().enumerate() {
                let shown = page.placed(i, *bounds);
                assert!((shown.left() - edge).abs() < px(1.));
                assert!(shown.size.width >= bounds.size.width * 0.9);
                edge = shown.right() + px(4.);
            }
            assert!((edge - px(1299.)).abs() < px(1.));
        }
        // Faltaria reduzir mais que o limite. As quatro atuais ficam maiores, inclusive na última página.
        for (at_end, first, last) in [(false, 0, 3), (true, 1, 4)] {
            let page = layout(1210., at_end, TabWidth::Classic);
            assert_eq!(page.hidden, (first, 4 - last));
            assert!((page.placed(first, tabs[first]).left() - px(3.)).abs() < px(1.));
            assert!((page.placed(last, tabs[last]).right() - px(1207.)).abs() < px(1.));
            assert!(page.placed(first, tabs[first]).size.width > tabs[first].size.width);
        }
        for mode in [TabWidth::Custom, TabWidth::Auto] {
            let page = layout(1298., false, mode);
            assert_eq!(page.hidden, (0, 1));
            assert_eq!(page.placed(0, tabs[0]).size.width, px(240.));
        }
    }

    #[test]
    fn classic_uses_the_room_released_by_the_last_counter_and_pages_back_without_repeating() {
        let bounds = |x: f32, width: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(width), px(40.)));
        let tab = |i: usize| bounds(3. + i as f32 * 304., 300.);
        let layout = |count, width, x, buttons| {
            let view = bounds(0., width);
            let at = |i| Some(tab(i));
            super::TabPage::measure(count, view, x, px(4000.), at).fill(TabWidth::Classic, count, view, buttons, at)
        };
        let small = layout(3, 280., px(0.), Default::default());
        assert_eq!(small.hidden, (0, 2));
        assert!((small.placed(0, tab(0)).size.width - px(274.)).abs() <= px(1.));

        // Um +1 de cada vez, com a mesma largura: trocar de lado não cria espaço para uma segunda aba.
        for buttons in [(px(60.), px(0.)), (px(0.), px(60.))] {
            let single = layout(3, 524., px(-210.), buttons);
            assert_eq!(single.hidden, (1, 1));
            assert!((single.placed(1, tab(1)).size.width - px(518.)).abs() <= px(1.));
        }

        let wider = layout(3, 764., px(0.), (px(0.), px(60.)));
        assert_eq!(wider.hidden, (0, 0));
        assert_eq!(layout(3, 824., px(0.), Default::default()).hidden, wider.hidden);

        let view = bounds(0., 846.);
        let right = super::page_offset(view, tab(3), px(0.), true);
        let middle = layout(12, 846., right, (px(60.), px(60.)));
        assert_eq!(middle.hidden, (3, 6));
        let back = super::page_offset(view, tab(2), middle.offset, false);
        let first = layout(12, 846., back, (px(60.), px(60.)));
        assert_eq!(first.hidden, (0, 9));
        let settled = layout(12, 906., first.resized_offset(px(2744.)), (px(0.), px(60.)));
        assert_eq!(settled.hidden, (0, 9));
    }

    #[test]
    fn growing_the_strip_reaches_the_same_classic_page_as_opening_it_wide() {
        let bounds = |x: f32, width: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(width), px(40.)));
        let tab = |i: usize| Some(bounds(3. + i as f32 * 244., 240.));
        let layout = |width, counters| {
            let view = bounds(0., width);
            super::TabPage::measure(9, view, px(0.), px(2198. - width), tab).fill(TabWidth::Classic, 9, view, counters, tab)
        };
        let wide = layout(1982., Default::default());
        assert_eq!(wide.hidden, (0, 0));
        let grown = layout(1922., (px(0.), px(60.)));
        assert_eq!(grown.hidden, wide.hidden);
        assert!((grown.placed(8, tab(8).unwrap()).right() - px(1979.)).abs() <= px(1.));
        assert_eq!(layout(1921., (px(0.), px(60.))).hidden, (0, 1));
    }

    #[test]
    fn a_gesture_ending_between_two_tabs_settles_on_the_closer_one() {
        let bounds = |x: f32, w: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(w), px(40.)));
        let view = bounds(0., 400.);
        let tabs = [bounds(3., 300.), bounds(307., 300.)];
        for (start, expected) in [(-100., (0, 1)), (-110., (1, 0))] {
            assert_eq!(hidden_tabs(tabs.into_iter(), view, px(start)), (1, 1));
            let end = super::snap_between(view, px(start), tabs[0], tabs[1]).unwrap();
            assert_eq!(hidden_tabs(tabs.into_iter(), view, end), expected);
        }
        assert!(super::snap_between(view, px(-100.), bounds(3., 700.), bounds(707., 100.)).is_none());

        let mixed = [bounds(3., 300.), bounds(307., 100.), bounds(411., 100.), bounds(515., 100.)];
        let page = super::TabPage::measure(4, bounds(0., 306.), px(-90.), px(312.), |i| mixed.get(i).copied());
        assert_eq!(page.hidden, (1, 1), "a terceira aba cabe junto da segunda");
        assert_eq!(mixed[1].left() + page.offset, px(3.));
    }

    #[test]
    fn wheel_past_the_end_hides_no_tab() {
        let bounds = |x: f32, w: f32| gpui::Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(w), px(40.)));
        let tabs = [bounds(0., 100.), bounds(100., 100.), bounds(200., 100.)];
        let hidden = |width: f32, offset: f32, max: f32| hidden_tabs(tabs.into_iter(), bounds(0., width), strip_offset(px(offset), px(max)));
        assert_eq!(hidden(300., -80., 0.), (0, 0), "tudo cabe: a roda não esconde nada");
        assert_eq!(hidden(200., -180., 100.), (1, 0), "além do fim conta como no fim");
        assert_eq!(hidden(200., 0., 100.), (0, 1));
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
