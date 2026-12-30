//! A linha "O agente usa" da aba Navegador e o aviso da troca automática: peças sem estado, que a aba e a novidade
//! desenham, compiladas em todo sistema.
use super::*;

/// Onde o agente navega, visto deste app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Here,
    /// O app de outra máquina, que não esta nem a da sessão.
    Other,
    Session,
}

pub(crate) fn browser_use_labels() -> [String; 2] { [tr("browser_use_here"), tr("browser_use_session")] }

/// A linha "O agente usa" com o seletor já montado: a aba Navegador e a novidade desenham a mesma.
pub(crate) fn browser_use_row(picker: AnyElement) -> Stateful<Div> { browser_use_row_with(tr("browser_use_label"), picker) }

// Só a aba Navegador usa, e ela não existe no macOS.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn browser_use_row_with(label: String, picker: AnyElement) -> Stateful<Div> {
    div().id("browser-use").flex_shrink_0().relative().flex().flex_wrap().items_center().gap_2().px_3().py(px(6.))
        .border_b_1().border_color(theme::border())
        .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(theme::muted()).child(label))
        .child(div().ml_auto().min_w_0().max_w_full().child(picker))
}

pub(crate) fn browser_use_take() -> Button { Button::new("browser-use-take").outline().xsmall().label(tr("browser_use_take")) }

/// O aviso da troca automática, com o "Trazer para cá".
pub(crate) fn browser_use_moved(take: Button) -> Stateful<Div> {
    div().id("browser-use-moved").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(6.)).role(Role::Status)
        .border_b_1().border_color(theme::border())
        .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::warning()).whitespace_normal().child(tr("browser_use_moved_auto")))
        .child(take)
}
