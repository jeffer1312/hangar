//! O cartão de cada máquina em Comandos pesados, só desenho: a página e a animação da novidade usam as mesmas peças.
use super::*;
use super::super::settings::page_kit::{glide, since_change};
use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Quem recebe a escolha da pessoa.
pub(super) type Pick = Rc<dyn Fn(HeavyRole, &mut App)>;

/// Quanto cada parte do controle ocupa, na ordem de `HeavyRole::ALL`: "Só para executar" é a mais longa.
const SHARES: [f32; 3] = [1., 0.8, 1.42];
/// Quanto o "Copiado" fica à vista.
const COPIED_FOR: Duration = Duration::from_millis(1500);

/// O que falta para "Só para executar" instalar pacotes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Unlock { Missing(String), Done }

pub(crate) struct FaceRun { pub(crate) id: SharedString, pub(crate) command: String, pub(crate) from: String, pub(crate) time: String }

/// Tudo o que um cartão mostra, já em texto e porcentagem.
pub(crate) struct Face {
    pub(crate) key: SharedString,
    pub(crate) name: String,
    pub(crate) icon: IconName,
    /// A linha de estado sem comando rodando.
    pub(crate) idle: String,
    pub(crate) runs: Vec<FaceRun>,
    pub(crate) cpu: Option<f32>,
    pub(crate) memory: Option<f32>,
    /// A escolha marcada; gravando, a que a pessoa acabou de fazer.
    pub(crate) role: HeavyRole,
    pub(crate) saving: bool,
    /// Não gravou: a escolha em que a máquina continua e a que a pessoa fez, para repetir.
    pub(crate) kept: Option<(HeavyRole, HeavyRole)>,
    /// GB livres e necessários, quando faltam.
    pub(crate) disk: Option<(u64, u64)>,
    pub(crate) unlock: Option<Unlock>,
}

impl Face {
    fn id(&self, part: &str) -> SharedString { format!("heavy-{}-{part}", self.key).into() }
}

/// O começo e a largura da parte `index` do controle, em fração dele.
fn place(index: usize) -> (f32, f32) {
    let all: f32 = SHARES.iter().sum();
    (SHARES[..index].iter().sum::<f32>() / all, SHARES[index] / all)
}

pub(super) fn code_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// O botão das ações da página, sem o conteúdo. `about` completa o nome para o leitor de tela: há um igual por máquina.
fn soft_frame(id: SharedString, label: &str, about: &str, cx: &App) -> Button {
    Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(theme::accent_dim()).foreground(theme::accent_text())
            .hover(theme::accent().opacity(0.24)).active(theme::accent().opacity(0.3)))
        .h(px(34.)).px(px(11.)).rounded(px(10.)).flex_shrink_0().accessibility_label(format!("{label}: {about}"))
}

pub(super) fn soft_button(id: impl Into<SharedString>, label: String, about: &str, cx: &App) -> Button {
    soft_frame(id.into(), &label, about, cx)
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(label))
}

/// O quadradinho da máquina com o ponto de estado no canto, recortado pela cor da caixa.
fn tile(icon: IconName, side: f32, ink: Hsla, dot: Hsla) -> Div {
    div().relative().size(px(side)).flex_shrink_0().rounded(px(side * 0.3)).bg(theme::inset()).flex().items_center().justify_center()
        .child(chrome::small_icon(icon, side / 2., ink))
        .child(div().absolute().right(px(-3.)).bottom(px(-3.)).size(px(15.)).rounded_full().border(px(2.5))
            .border_color(theme::settings_card_ring()).bg(dot))
}

/// O anel girando e o tempo do comando.
fn run_clock(key: &str, time: String, size: f32) -> Div {
    div().flex().flex_shrink_0().items_center().gap(px(7.))
        .child(chrome::Spinner::new(SharedString::from(format!("{key}-spin")), IconName::LoaderCircle, px(16.), theme::accent_text()))
        .child(div().text_size(px(size)).font_weight(FontWeight::SEMIBOLD).font_features(chrome::tabular()).text_color(theme::accent_text()).child(time))
}

fn run_line(run: &FaceRun) -> Div {
    div().flex_1().min_w_0().flex().items_baseline().gap(px(5.))
        .child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(13.)).text_color(theme::accent_text()).child(run.command.clone()))
        .child(div().flex_shrink_0().child(tr_shared("heavy_from", &[("machine", run.from.as_str())])))
}

/// Ícone, nome e estado: com um comando o tempo fica à direita; com mais, cada linha leva o seu.
pub(crate) fn machine_head(face: &Face, window: &mut Window, cx: &mut App) -> Div {
    let dot = if face.disk.is_some() { theme::warning() } else { theme::success() };
    let shown = if face.runs.is_empty() { code_of(&face.idle) } else { code_of(face.runs.iter().map(|run| run.id.as_ref()).collect::<Vec<&str>>()) };
    let changed = since_change(face.id("status-swap"), shown, motion::HEAVY_LIGHT, window, cx);
    let (alone, many) = match face.runs.as_slice() { [] => (None, false), [run] => (Some(run), false), _ => (None, true) };
    let lines = div().id(face.id("status")).role(Role::Status).flex().flex_col().text_size(px(13.5)).text_color(theme::muted()).opacity(changed)
        .when(face.runs.is_empty(), |el| el.child(div().truncate().child(face.idle.clone())))
        .children(alone.map(run_line))
        .when(many, |el| el.children(face.runs.iter().map(|run| div().flex().items_center().gap(px(10.)).child(run_line(run))
            .child(run_clock(&face.id(&run.id), run.time.clone(), 13.5)))));
    div().flex().gap(px(12.)).map(|el| if many { el.items_start() } else { el.items_center() })
        .child(tile(face.icon, 40., theme::body_text(), dot))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(face.name.clone()))
            .child(lines))
        .children(alone.map(|run| run_clock(&face.id(&run.id), run.time.clone(), 15.)))
}

/// Quanto a barra enche, de 0 a 100, e o número ao lado dela.
fn load_of(pct: Option<f32>) -> (f32, String) {
    pct.map(|pct| pct.clamp(0., 100.)).map_or_else(|| (0., "–".to_owned()), |pct| (pct, format!("{pct:.0}%")))
}

fn load_bar(id: SharedString, label: String, pct: Option<f32>, window: &mut Window, cx: &App) -> Stateful<Div> {
    let (value, number) = load_of(pct);
    let filled = glide(SharedString::from(format!("{id}-fill")), value / 100., motion::HEAVY_LOAD, window, cx);
    div().id(id).role(Role::Meter).aria_label(format!("{label}: {number}")).aria_min_numeric_value(0.).aria_max_numeric_value(100.)
        .aria_numeric_value(f64::from(value)).flex_1().min_w_0().flex().items_center().gap(px(8.))
        .child(div().flex_shrink_0().child(label))
        .child(div().flex_1().min_w_0().h(px(5.)).rounded(px(3.)).overflow_hidden().bg(theme::text().opacity(0.12))
            .child(div().h_full().w(relative(filled)).rounded(px(3.)).bg(theme::accent())))
        .child(div().w(px(34.)).flex_shrink_0().flex().justify_end().font_weight(FontWeight::MEDIUM).font_features(chrome::tabular())
            .text_color(theme::body_text()).child(number))
}

/// As três escolhas, com o indicador deslizando da anterior até a marcada.
fn role_control(face: &Face, pick: Option<&Pick>, window: &mut Window, cx: &App) -> Stateful<Div> {
    let (left, wide) = place(face.role as usize);
    let left = glide(face.id("role-left"), left, motion::HEAVY_SLIDE, window, cx);
    let wide = glide(face.id("role-wide"), wide, motion::HEAVY_SLIDE, window, cx);
    let helps = glide(face.id("role-on"), if face.role == HeavyRole::Off { 0. } else { 1. }, motion::HEAVY_SLIDE, window, cx);
    let options = HeavyRole::ALL.into_iter().enumerate().map(|(index, role)| {
        let on = role == face.role;
        let ink = match (on, role) { (false, _) => theme::muted(), (true, HeavyRole::Off) => theme::text(), _ => theme::on_accent() };
        div().id(face.id(&format!("role-{index}"))).role(Role::RadioButton).aria_toggled(if on { Toggled::True } else { Toggled::False })
            .aria_label(format!("{}. {}", role.name(), role.text()))
            .w(relative(place(index).1)).h_full().flex_shrink_0().flex().items_center().justify_center().rounded(px(9.)).border_1().border_color(transparent_black())
            .text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().text_color(ink)
            .child(role.name())
            .when_some(pick.cloned(), |el, pick| el.focusable().tab_stop(true).focus_visible(|el| el.border_color(theme::accent_focus()))
                .when(!face.saving && !on, |el| el.cursor_pointer().hover(|el| el.text_color(theme::text())))
                .on_click(move |_, _, cx| pick(role, cx)))
    });
    div().id(face.id("roles")).role(Role::RadioGroup).aria_label(face.name.clone()).h(px(40.)).p(px(3.)).rounded(px(12.))
        .bg(theme::inset()).border_1().border_color(theme::border())
        .child(div().relative().size_full().flex()
            .child(div().absolute().top_0().bottom_0().left(relative(left)).w(relative(wide)).rounded(px(9.)).bg(theme::text().opacity(0.16))
                .child(div().absolute().inset_0().rounded(px(9.)).opacity(helps)
                    .bg(linear_gradient(180., linear_color_stop(theme::accent(), 0.), linear_color_stop(theme::accent_press(), 1.)))))
            .children(options))
}

/// O que um bloco extra guarda entre desenhos: o conteúdo que ainda está fechando e a altura medida dele.
struct Fold<T> { shown: Option<T>, height: Rc<Cell<f32>>, was_closed: bool }

impl<T: Clone> Fold<T> {
    /// O que desenhar agora: sem conteúdo novo, o último, enquanto fecha.
    fn keep(&mut self, content: Option<T>) -> Option<T> {
        if content.is_some() { self.shown = content; } else { self.was_closed = true; }
        self.shown.clone()
    }
}

/// Bloco que abre e fecha com a altura animada. Fechando, desenha o último conteúdo; já aberto quando a página aparece,
/// nasce no lugar.
fn fold<T: Clone + 'static>(key: SharedString, content: Option<T>, window: &mut Window, cx: &mut App,
    draw: impl FnOnce(T, &mut Window, &mut App) -> AnyElement) -> Option<AnyElement> {
    let open = content.is_some();
    let state = window.use_keyed_state(SharedString::from(format!("{key}-fold")), cx, |_, _| Fold::<T> { shown: None, height: Rc::default(), was_closed: false });
    let (shown, height, was_closed) = state.update(cx, |fold, _| (fold.keep(content), fold.height.clone(), fold.was_closed));
    let natural = height.get();
    let in_place = open && natural <= 0. && !was_closed;
    let tall = if in_place { 0. } else { glide(SharedString::from(format!("{key}-height")), if open { natural } else { 0. }, motion::HEAVY_FOLD, window, cx) };
    if !open && tall <= 0.5 { return None; }
    let probe = canvas(move |bounds, window, _| {
        let measured = f32::from(bounds.size.height);
        if (height.replace(measured) - measured).abs() > 0.5 { window.on_next_frame(|window, _| window.refresh()); }
    }, |_, _, _, _| {}).absolute().inset_0();
    let body = div().w_full().pt(px(10.)).child(draw(shown?, window, cx)).child(probe);
    Some(if in_place { body.relative().into_any_element() } else {
        div().relative().w_full().h(px(tall)).overflow_hidden().opacity(if natural > 0. { (tall / natural).min(1.) } else { 0. })
            .child(body.absolute().top_0().left_0().right_0()).into_any_element()
    })
}

fn notice(kind: theme::Alert, icon: IconName, title: String, text: String, action: Option<Button>) -> Div {
    let (fill, line, ink) = theme::alert_surface(kind);
    div().flex().items_center().gap(px(10.)).px(px(12.)).py(px(10.)).rounded(px(12.)).border_1().border_color(line).bg(fill)
        .child(chrome::small_icon(icon, 19., ink).flex_shrink_0())
        .child(div().flex_1().min_w_0().flex().flex_col().whitespace_normal()
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .child(div().text_size(px(13.)).text_color(theme::body_text()).child(text)))
        .children(action)
}

/// "Copiar", que vira "Copiado" por um instante.
fn copy_button(id: SharedString, command: String, about: &str, window: &mut Window, cx: &mut App) -> Button {
    let copied = window.use_keyed_state(SharedString::from(format!("{id}-done")), cx, |_, _| (false, 0u64));
    let done = copied.read(cx).0;
    let (icon, label, ink) = if done { (IconName::Check, tr_shared("heavy_copied", &[]), theme::success_text()) }
        else { (IconName::Copy, tr_shared("heavy_copy", &[]), theme::accent_text()) };
    soft_frame(id, &label, about, cx).w(px(98.)).h(px(38.))
        .child(div().flex().items_center().gap(px(6.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
            .child(chrome::small_icon(icon, 15., ink)).child(label))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
            let turn = copied.update(cx, |state, cx| { *state = (true, state.1.wrapping_add(1)); cx.notify(); state.1 });
            let copied = copied.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(COPIED_FOR).await;
                let _ = copied.update(cx, |state, cx| if state.1 == turn { state.0 = false; cx.notify(); });
            }).detach();
        })
}

fn unlock_box(face_id: SharedString, name: &str, unlock: Unlock, window: &mut Window, cx: &mut App) -> AnyElement {
    let Unlock::Missing(command) = unlock else {
        return div().id(face_id).role(Role::Status).flex().items_center().gap(px(9.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::success_text()).child(chrome::small_icon(IconName::Check, 16., theme::success_text()))
            .child(tr_shared("heavy_unlocked", &[])).into_any_element();
    };
    let copy = copy_button(format!("{face_id}-copy").into(), command.clone(), name, window, cx);
    div().id(face_id).role(Role::Group).aria_label(tr_shared("heavy_unlock_title", &[])).p(px(12.)).rounded(px(12.)).bg(theme::inset()).flex().flex_col()
        .child(div().flex().items_center().gap(px(9.)).text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD)
            .child(chrome::small_icon(IconName::KeyRound, 18., theme::warning())).child(tr_shared("heavy_unlock_title", &[])))
        .child(div().mt(px(5.)).mb(px(10.)).text_size(px(13.5)).text_color(theme::body_text()).whitespace_normal().child(tr_shared("heavy_unlock_body", &[])))
        .child(div().flex().items_center().gap(px(10.)).p(px(10.)).rounded(px(10.)).bg(theme::settings_card()).border_1().border_color(theme::border())
            .child(div().flex_1().min_w_0().whitespace_normal().font_family(theme::MONO).text_size(px(12.5)).line_height(px(19.))
                .text_color(theme::text()).child(command))
            .child(copy))
        .into_any_element()
}

/// O cartão inteiro. Sem `pick` é só para mostrar (a novidade).
pub(crate) fn machine_card(face: &Face, pick: Option<Pick>, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let lit = glide(face.id("lit"), if face.runs.is_empty() { 0. } else { 1. }, motion::HEAVY_LIGHT, window, cx);
    let head = machine_head(face, window, cx);
    let bars = div().flex().gap(px(16.)).mt(px(11.)).mb(px(12.)).text_size(px(12.5)).text_color(theme::muted())
        .child(load_bar(face.id("cpu"), tr_shared("heavy_cpu", &[]), face.cpu, window, cx))
        .child(load_bar(face.id("memory"), tr_shared("heavy_memory", &[]), face.memory, window, cx));
    let roles = role_control(face, pick.as_ref(), window, cx);
    let (hint, code) = if face.saving { (tr_shared("heavy_saving", &[]), HeavyRole::ALL.len() as u64) } else { (face.role.text(), face.role as u64) };
    let entered = since_change(face.id("hint-swap"), code, motion::HEAVY_LIGHT, window, cx);
    let hint = div().id(face.id("hint")).role(Role::Status).mt(px(8.)).min_h(px(18.)).px(px(1.)).text_size(px(13.)).text_color(theme::body_text())
        .whitespace_normal().opacity(entered).child(hint);
    let failed = fold(face.id("failed"), face.kept, window, cx, |(kept, wanted), _, cx| {
        let again = pick.map(|pick| soft_button(face.id("retry"), tr_shared("heavy_retry", &[]), &face.name, cx)
            .on_click(move |_, _, cx| pick(wanted, cx)));
        notice(theme::Alert::Danger, IconName::TriangleAlert, tr_shared("heavy_failed_title", &[]),
            tr_shared("heavy_failed_body", &[("role", kept.name().as_str())]), again).id(face.id("failed-notice")).role(Role::Alert).into_any_element()
    });
    let disk = fold(face.id("disk"), face.disk, window, cx, |(free, needed), _, _|
        notice(theme::Alert::Warning, IconName::HardDrive, tr_shared("heavy_disk_title", &[("free", free.to_string().as_str())]),
            tr_shared("heavy_disk_body", &[("needed", needed.to_string().as_str())]), None).id(face.id("disk-notice")).role(Role::Status).into_any_element());
    let unlock = fold(face.id("unlock"), face.unlock.clone(), window, cx, |unlock, window, cx| unlock_box(face.id("unlock-box"), &face.name, unlock, window, cx));
    div().id(face.id("card")).role(Role::Group).aria_label(face.name.clone()).relative().min_w_0().flex().flex_col().px(px(14.)).py(px(13.)).rounded(px(16.))
        .border_1().border_color(theme::settings_card_border()).bg(theme::settings_card()).shadow(theme::card_shadow())
        // O destaque de quem roda, por cima da borda do cartão.
        .when(lit > 0., |el| el.child(div().absolute().top(px(-1.)).bottom(px(-1.)).left(px(-1.)).right(px(-1.)).rounded(px(16.)).border(px(1.5))
            .border_color(theme::accent()).bg(theme::accent().opacity(0.07)).opacity(lit)))
        .child(head).child(bars).child(roles).child(hint)
        .children(failed).children(disk).children(unlock)
}

/// O lugar do cartão da máquina que ainda não respondeu.
pub(super) fn loading_card(at: usize) -> AnyElement {
    let line = |part: &str, width: f32, height: f32| chrome::Skeleton::new(SharedString::from(format!("heavy-loading-{part}-{at}"))).row(at).w(px(width)).h(px(height)).rounded(px(6.));
    div().id(("heavy-loading", at)).role(Role::ProgressIndicator).aria_label(tr("loading")).flex().flex_col().px(px(14.)).py(px(13.)).rounded(px(16.))
        .border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
        .child(div().flex().items_center().gap(px(12.)).child(line("tile", 40., 40.).rounded(px(12.)))
            .child(div().flex().flex_col().gap(px(8.)).child(line("name", 120., 14.)).child(line("status", 170., 11.))))
        .child(div().mt(px(14.)).child(line("load", 220., 8.)))
        .child(div().mt(px(13.)).child(line("roles", 320., 40.).w_full().rounded(px(12.))))
        .child(div().mt(px(11.)).child(line("hint", 240., 11.)))
        .into_any_element()
}

/// "Não podem ajudar agora": três por linha com espaço, uma por linha sem ele.
pub(super) fn unable_list(machines: Vec<(String, IconName, Away, Option<Button>)>, wide: bool) -> Div {
    let per_row = if wide { machines.len().min(3) } else { 1 };
    let mut list = div().id("heavy-unable").role(Role::List).aria_label(tr_shared("heavy_cannot", &[])).flex().flex_col().rounded(px(14.)).overflow_hidden()
        .border_1().border_color(theme::settings_card_border()).bg(theme::settings_card());
    let mut machines = machines.into_iter().enumerate().peekable();
    while let Some((first, _)) = machines.peek() {
        let first = *first;
        let row = (0..per_row).map(|column| {
            let cell = div().flex_1().min_w_0().min_h(px(64.)).px(px(14.)).py(px(10.)).flex().items_center().gap(px(12.))
                .when(column > 0, |el| el.border_l_1().border_color(theme::settings_card_border()));
            // A última linha incompleta guarda as colunas.
            let Some((at, (name, icon, away, action))) = machines.next() else { return cell.into_any_element() };
            let dot = match away { Away::Mac | Away::Windows => theme::success(), Away::Offline => theme::faint(),
                Away::Outdated | Away::Failed => theme::warning() };
            cell.id(("heavy-unable-machine", at)).role(Role::ListItem).aria_label(format!("{name}. {}", away.text()))
                .child(tile(icon, 36., theme::muted(), dot))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::body_text()).child(name))
                    .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(away.text())))
                .children(action).into_any_element()
        }).collect::<Vec<_>>();
        list = list.child(div().flex().when(first > 0, |el| el.border_t_1().border_color(theme::settings_card_border())).children(row));
    }
    div().flex().flex_col()
        .child(div().mt(px(18.)).mb(px(8.)).px(px(2.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(tr_shared("heavy_cannot", &[])))
        .child(list)
}

#[cfg(test)]
mod tests {
    use super::{Fold, HeavyRole, load_of, place};

    #[test]
    fn the_indicator_covers_each_choice_without_gaps() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let parts = HeavyRole::ALL.map(|role| place(role as usize));
        assert!(close(parts[0].0, 0.) && close(parts[0].0 + parts[0].1, parts[1].0) && close(parts[1].0 + parts[1].1, parts[2].0));
        assert!(close(parts[2].0 + parts[2].1, 1.));
        assert!(parts[2].1 > parts[0].1 && parts[0].1 > parts[1].1, "o texto mais longo tem mais espaço");
    }

    #[test]
    fn the_load_stays_between_0_and_100() {
        let shown = |pct, value: f32, number: &str| assert_eq!(load_of(pct), (value, number.to_owned()));
        shown(Some(7.4), 7.4, "7%");
        shown(Some(143.), 100., "100%");
        shown(Some(-2.), 0., "0%");
        shown(None, 0., "–");
    }

    #[test]
    fn a_closing_block_keeps_what_it_showed() {
        let mut fold = Fold::<(HeavyRole, HeavyRole)> { shown: None, height: Default::default(), was_closed: false };
        let failed = Some((HeavyRole::Off, HeavyRole::Help));
        assert_eq!(fold.keep(None), None);
        assert_eq!(fold.keep(failed), failed);
        assert_eq!(fold.keep(None), failed, "o aviso fecha com a frase e o botão que tinha");
    }
}
