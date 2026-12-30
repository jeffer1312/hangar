//! Aviso do visual novo para quem já tinha o Hangar: aparece uma vez, com Manter o atual ou Experimentar. A experiência
//! fica só na memória até a escolha; fechar o app no meio volta ao visual anterior e o aviso aparece de novo.
use super::*;
use crate::appearance::Appearance;

/// Instalação existente que ainda não respondeu ao aviso.
pub(crate) fn should_offer(a: &Appearance) -> bool { a.before_themes && !a.new_look_asked }

/// Experimentar: o visual novo na tela; o arquivo continua no anterior até a escolha.
pub(crate) fn trying(a: Appearance) -> Appearance { Appearance { before_themes: false, ..a } }

/// Voltar ao anterior: desfaz só o que a experiência trocou (o visual), com a resposta gravada; o que a pessoa
/// escolheu enquanto experimentava (entrega, idioma, ajustes) fica.
pub(crate) fn reverted(now: Appearance) -> Appearance { Appearance { before_themes: true, new_look_asked: true, ..now } }

/// Ficar com o novo, a partir do que está na tela.
pub(crate) fn kept_new(now: Appearance) -> Appearance { Appearance { before_themes: false, new_look_asked: true, ..now } }

/// Manter o atual sem experimentar.
pub(crate) fn kept_current(now: Appearance) -> Appearance { Appearance { new_look_asked: true, ..now } }

/// Uma resposta de agente nos dois tamanhos, com a fonte da conversa.
fn sample(label: String, size: f32, line: f32) -> Div {
    div().flex_1().min_w_0().p(px(12.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::inset())
        .flex().flex_col().gap(px(6.))
        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(label))
        .child(div().font_family(theme::answer_font()).text_size(px(size)).line_height(relative(line)).text_color(theme::text())
            .whitespace_normal().child(tr("new_look_sample")))
}

impl Hangar {
    /// Abre o aviso uma vez por abertura do app, só para quem ainda não respondeu.
    pub(super) fn offer_new_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static OFFERED: AtomicBool = AtomicBool::new(false);
        if !should_offer(&appearance::get()) || OFFERED.swap(true, Ordering::Relaxed) { return; }
        let scale = appearance::get().text_size as f32 / 100.;
        let (size, line) = current_metrics(false);
        let (current, new) = (17. * scale, size * scale);
        let label = |key: &str, size: f32| tr(key).replace("{px}", &format!("{}", size.round() as u32));
        let current_label = label("new_look_current", current);
        let new_label = if theme::classic() { tr("new_look_new").replace("{px}", &format!("{new:.1}").replace('.', &tr("decimal"))) }
            else { label("new_look_new", new) };
        let entity = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let (keep, try_new) = (entity.clone(), entity.clone());
            popup::dialog(dialog).w(px(640.)).title(tr("new_look_title"))
                .child(div().flex().flex_col().gap(px(14.))
                    .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::muted()).whitespace_normal().child(tr("new_look_body")))
                    .child(div().flex().gap(px(10.))
                        .child(sample(current_label.clone(), current, 1.7))
                        .child(sample(new_label.clone(), new, line)))
                    .child(div().flex().items_center().gap(px(8.)).child(div().flex_1())
                        .child(Button::new("new-look-keep").outline().label(tr("new_look_keep")).on_click(move |_, window, cx| {
                            let _ = keep.update(cx, |this, cx| this.keep_current_look(cx));
                            window.close_dialog(cx);
                        }))
                        .child(Button::new("new-look-try").primary().label(tr("new_look_try")).on_click(move |_, window, cx| {
                            let _ = try_new.update(cx, |this, cx| this.try_new_look(window, cx));
                            window.close_dialog(cx);
                        }))))
        });
    }

    fn keep_current_look(&mut self, cx: &mut Context<Self>) {
        self.apply_appearance(kept_current(appearance::get()), true, cx);
    }

    fn try_new_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = appearance::get();
        // Na galeria antes de mudar: ficar com o novo ou escolher um tema na experiência não perde o visual de antes.
        self.back_up_look(now, None, window, cx);
        appearance::set_trial(Some(now));
        self.apply_appearance(trying(now), false, cx);
        self.restyle_conversation(cx);
        cx.notify();
    }

    fn finish_new_look(&mut self, keep_new: bool, cx: &mut Context<Self>) {
        if appearance::set_trial(None).is_none() { return; }
        let now = appearance::get();
        self.apply_appearance(if keep_new { kept_new(now) } else { reverted(now) }, true, cx);
        self.restyle_conversation(cx);
        cx.notify();
    }

    /// A faixa de quem está experimentando, por cima de tudo até a escolha.
    pub(super) fn render_new_look_trial(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        appearance::trial()?;
        let bar = div().flex().items_center().gap(px(10.)).px(px(12.)).py(px(8.))
            .child(div().text_size(px(13.)).text_color(theme::text()).child(tr("new_look_trying")))
            .child(Button::new("new-look-back").outline().small().label(tr("new_look_back"))
                .on_click(cx.listener(|this, _, _, cx| this.finish_new_look(false, cx))))
            .child(Button::new("new-look-stay").primary().small().label(tr("new_look_stay"))
                .on_click(cx.listener(|this, _, _, cx| this.finish_new_look(true, cx))));
        Some(div().absolute().top(px(topbar::height() + 12.)).left_0().right_0().flex().justify_center()
            .child(div().occlude().child(chrome::popover(bar.into_any_element(), false)))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui, e o `#[test]` vira recursão.
    use super::{kept_current, kept_new, reverted, should_offer, trying};
    use crate::appearance::{Appearance, Language, ThemeMode};

    #[test]
    fn trying_and_going_back_restores_exactly() {
        let before = Appearance { before_themes: true, text_size: 114, theme: ThemeMode::Light, ..Appearance::default() };
        assert!(should_offer(&before));
        assert!(!trying(before).before_themes);
        let back = reverted(trying(before));
        assert_eq!(Appearance { new_look_asked: false, ..back }, before, "voltar devolve exatamente o anterior");
        let during = Appearance { language: Language::En, ..trying(before) };
        assert_eq!(reverted(during).language, Language::En, "escolha feita durante a experiência fica");
        assert!(back.before_themes && !should_offer(&back));
        let kept = kept_new(trying(before));
        assert!(!kept.before_themes && !should_offer(&kept));
        assert!(kept_current(before).before_themes && !should_offer(&kept_current(before)));
        assert!(!should_offer(&Appearance::default()), "instalação nova não vê o aviso");
    }
}
