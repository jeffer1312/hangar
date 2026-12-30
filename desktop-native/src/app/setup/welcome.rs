//! A primeira tela do app: sem Hangar neste computador e sem conexão salva, pergunta por onde a pessoa quer começar.
use super::*;

/// A porta escolhida na primeira tela; `None` antes de ela perguntar. `Choosing`: voltou para ela, mesmo com um login do Connect andando.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Door { Choosing, Account, Address }

fn choice(id: &'static str, main: bool, icon: IconName, title: String, text: String, cx: &App) -> Button {
    let (seal, ink) = if main { (theme::accent(), theme::on_accent_or_white()) } else { (theme::raised(), theme::text()) };
    Button::new(id).flex_1().min_w(px(260.)).h_auto().min_h(px(210.)).p(px(22.)).rounded(px(16.)).items_start().justify_start()
        .custom(ButtonCustomVariant::new(cx).color(if main { theme::hover() } else { theme::boxed() }).foreground(theme::text())
            .hover(theme::selected_row()).active(theme::selected_row()))
        .bg(if main { theme::hover() } else { theme::boxed() }).border_1().border_color(if main { theme::accent() } else { theme::border() })
        .text_color(theme::text()).accessibility_label(format!("{title}. {text}"))
        .child(div().w_full().flex().flex_col().items_start().gap(px(5.))
            .child(div().w_full().mb(px(11.)).flex().items_center().justify_between()
                .child(div().size(px(45.)).rounded(px(11.)).bg(seal).flex().items_center().justify_center().child(chrome::small_icon(icon, 22., ink)))
                .child(chrome::small_icon(IconName::ChevronRight, 20., theme::muted())))
            .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().text_left().child(title))
            .child(div().text_size(px(14.5)).line_height(px(21.)).text_color(theme::muted()).whitespace_normal().text_left().child(text)))
}

impl Hangar {
    /// Só quando nada respondeu aqui e o app não tem para onde ir: um Hangar achado leva ao cartão "já está neste computador".
    pub(in crate::app) fn welcome_shown(&self) -> bool {
        self.welcome_possible() && match self.welcome_door { None => !self.sign_in.in_flow(), Some(door) => door == Door::Choosing }
    }

    fn welcome_possible(&self) -> bool {
        self.api.is_none() && self.connection_dialog && self.sign_in_shown()
            && matches!(self.entry, Some(Entry::Probing | Entry::Found(local::Found::Silent { .. })))
    }

    fn welcome_leave(&mut self, door: Door, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome_door = Some(door);
        if door == Door::Address || !self.sign_in_takes_focus(window, cx) { self.address.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    /// "Voltar" no cartão: também quando um login do Connect retomado o abriu sem passar pela primeira tela.
    pub(in crate::app) fn render_welcome_back(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.welcome_possible().then(|| div().flex().child(Button::new("welcome-back").ghost().small()
            .icon(IconName::ArrowLeft).label(tr("setup_back")).on_click(cx.listener(|this, _, window, cx| {
                (this.welcome_door, this.error) = (Some(Door::Choosing), None);
                this.root_focus.focus(window, cx);
                cx.notify();
            }))))
    }

    pub(in crate::app) fn render_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let win_bar = super::screens::window_bar("welcome-window-bar", window);
        let install = match &self.entry { Some(Entry::Found(local::Found::Silent { install })) => Some(install.clone()), _ => None };
        let head = div().flex().flex_col().items_center()
            .child(svg().path(crate::HANGAR_MARK).size(px(50.)).text_color(theme::accent()))
            .child(div().mt(px(18.)).text_center().text_size(px(34.)).line_height(px(42.)).font_weight(FontWeight::SEMIBOLD).child(tr("welcome_title")))
            .child(div().mt(px(6.)).text_center().text_size(px(16.)).text_color(theme::muted()).child(tr("welcome_lead")));
        let body = match install {
            None => div().id("welcome-probing").role(Role::Status).mt(px(35.)).flex().items_center().justify_center().gap_2().text_sm().text_color(theme::muted())
                .child(chrome::Spinner::new("welcome-probing-spin", IconName::LoaderCircle, px(14.), theme::muted())).child(tr("setup_entry_probing")),
            Some(install) => div().id("welcome-choices").w_full().flex().flex_col()
                .child(div().w_full().mt(px(35.)).flex().flex_wrap().items_stretch().gap(px(13.))
                    .child(choice("welcome-install", true, IconName::Download, tr("welcome_install"), tr("welcome_install_desc"), cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.open_setup(Origin::Entry(install.clone()), window, cx))))
                    .child(choice("welcome-account", false, IconName::LogIn, tr("welcome_account"), tr("welcome_account_desc"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.welcome_leave(Door::Account, window, cx)))))
                .child(div().mt(px(24.)).flex().flex_wrap().justify_center().gap(px(14.))
                    .child(Button::new("welcome-address").ghost().small().label(tr("welcome_address"))
                        .on_click(cx.listener(|this, _, window, cx| this.welcome_leave(Door::Address, window, cx))))
                    .child(tutorials::install().label(tr("welcome_video"))))
        };
        div().id("welcome").size_full().flex().flex_col().children(win_bar)
            .child(div().id("welcome-scroll").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().items_center().px(px(24.)).py(px(24.))
                .child(div().w_full().max_w(px(768.)).my_auto().pb(px(60.)).flex().flex_col().items_center().child(head).child(body)))
    }
}
