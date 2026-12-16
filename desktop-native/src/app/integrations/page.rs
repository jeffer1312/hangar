//! O topo da página (marca, contagens e ações), a faixa "Como funciona", os avisos de integração parada e a ordem das
//! seções: Suas integrações, Adicionar serviço e Encontradas nos seus agentes.
use super::*;

/// A partir desta largura de coluna a faixa "Como funciona" fica numa linha só e o detalhe vai ao lado da lista.
pub(super) const TWO_PANES: f32 = 760.;
/// Vão entre as seções da página.
const SECTION_GAP: f32 = 30.;
const ICON_LINK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1"/><path d="M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1"/></svg>"#;
const ICON_MONITOR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="12" rx="2"/><path d="M8 20h8"/></svg>"#;
const ICON_SHIELD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l8 4v5c0 5-3.5 8-8 9-4.5-1-8-4-8-9V7z"/><path d="m9 12 2 2 4-4"/></svg>"#;


impl Hangar {
    /// A página é refeita a cada abertura e a cada conexão: nenhum rascunho ou dado de formulário sobrevive à saída.
    pub(in crate::app) fn render_integrations(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let Some(api) = self.api.clone() else {
            let top = PageHeader::new(tr_shared("integrations_title", &[])).lead(tr_shared("integrations_subtitle", &[]));
            return SettingsPage::new(top, muted(tr("settings_offline")));
        };
        if self
            .integrations_page
            .as_ref()
            .is_none_or(|(connection, _)| *connection != self.connection)
        {
            let (runtime, hangar) = (self.runtime.clone(), cx.entity().downgrade());
            let page = cx.new(|cx| IntegrationsPage::new(api, runtime, hangar, window, cx));
            self.integrations_page = Some((self.connection, page));
        }
        // Sem cabeçalho fixo: o topo desenhado mora no corpo, como no Assistente.
        match self.integrations_page.as_ref() {
            Some((_, page)) => SettingsPage::bare(page.clone()),
            None => SettingsPage::bare(div()),
        }
    }
}

impl Render for IntegrationsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = centered_column_width(f32::from(window.viewport_size().width));
        let wide = column >= TWO_PANES;
        let items = match &self.items {
            Some(Ok(items)) => Some(items.clone()),
            _ => None,
        };
        let mut page = div()
            .id("integrations-page")
            .flex()
            .flex_col()
            .child(self.render_head(items.as_deref(), cx));
        if !appearance::get().integrations_how_hidden {
            page = page.child(div().mt(px(20.)).child(self.render_how(wide, cx)));
        }
        if let Some(notice) = self.notice.clone() {
            page = page.child(
                div()
                    .id("integrations-notice")
                    .role(Role::Status)
                    .mt(px(12.))
                    .text_size(px(12.5))
                    .text_color(theme::muted())
                    .whitespace_normal()
                    .child(notice),
            );
        }
        if self.handoff.is_some() {
            page = page.child(div().mt(px(16.)).child(self.render_handoff(cx)));
        }
        let Some(items) = items else {
            let state = match &self.items {
                Some(Err(err)) => {
                    let text = if err.is_empty() { tr_shared("integrations_load_error", &[]) } else { err.clone() };
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(alert_banner("integrations-load-error", text))
                        .child(
                            div().child(
                                Button::new("integrations-retry")
                                    .outline()
                                    .small()
                                    .label(tr_shared("integrations_retry", &[]))
                                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                            ),
                        )
                        .into_any_element()
                }
                _ => div()
                    .id("integrations-loading")
                    .role(Role::Status)
                    .child(muted(tr_shared("integrations_loading", &[])))
                    .into_any_element(),
            };
            return page.child(div().mt(px(24.)).child(state));
        };
        let attention: Vec<&IntegrationItem> = items.iter().filter(|item| item.needs_attention()).collect();
        if !attention.is_empty() {
            page = page.child(
                div()
                    .mt(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(attention.iter().map(|item| self.render_attention(item, cx))),
            );
        }
        page.child(div().mt(px(SECTION_GAP)).child(self.render_mine(&items, wide, window, cx)))
            .child(div().mt(px(SECTION_GAP)).child(self.render_add(&items, column, cx)))
            .child(div().mt(px(SECTION_GAP)).child(self.render_found(cx)))
    }
}

impl IntegrationsPage {
    /// O topo: a marca, o título, as contagens (conectadas, pedindo atenção) e as ações da página.
    fn render_head(&self, items: Option<&[IntegrationItem]>, cx: &mut Context<Self>) -> Div {
        let items = items.unwrap_or_default();
        let connected = items.iter().filter(|item| item.status == IntegrationStatus::Ready).count();
        let attention = items.iter().filter(|item| item.needs_attention()).count();
        let accent = theme::accent();
        let mark = div()
            .size(px(60.))
            .flex_shrink_0()
            .rounded(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .bg(accent.opacity(0.12))
            .border_1()
            .border_color(accent.opacity(0.3))
            .shadow(vec![BoxShadow {
                color: accent.opacity(0.45),
                offset: point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(-6.),
                inset: false,
            }])
            .child(chrome::small_icon(IconName::Plug, 30., theme::accent_text()));
        let live_color = if connected > 0 { theme::success() } else { theme::faint() };
        let live = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(live_color)
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(live_color).shadow(vec![BoxShadow {
                color: live_color.opacity(0.25),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]))
            .child(tr_shared("integrations_hero_connected", &[("n", &connected.to_string())]));
        let mut parts = vec![live.into_any_element()];
        if attention > 0 {
            parts.push(
                div()
                    .text_color(theme::warning_text())
                    .child(tr_shared("integrations_hero_attention", &[("n", &attention.to_string())]))
                    .into_any_element(),
            );
        }
        parts.push(div().child(tr_shared("integrations_hero_agents", &[])).into_any_element());
        let count = parts.len();
        let meta = div()
            .mt(px(4.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(theme::muted())
            .children(parts.into_iter().enumerate().flat_map(move |(n, part)| {
                std::iter::once(part).chain((n + 1 < count).then(|| div().child("·").into_any_element()))
            }));
        let how_open = !appearance::get().integrations_how_hidden;
        let how = Button::new("integrations-how")
            .ghost()
            .small()
            .selected(how_open)
            .label(tr_shared("integrations_how", &[]))
            .on_click(cx.listener(move |this, _, _, cx| this.set_how_hidden(how_open, cx)));
        let refresh = Button::new("integrations-refresh")
            .ghost()
            .small()
            .icon(IconName::RefreshCw)
            .tooltip(tr_shared("integrations_refresh", &[]))
            .accessibility_label(tr_shared("integrations_refresh", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)));
        let add = Button::new("integrations-add-service")
            .small()
            .icon(IconName::Plus)
            .label(tr_shared("integrations_add_service", &[]))
            .on_click(cx.listener(|this, _, _, cx| {
                this.reveal_add.set(true);
                cx.notify();
            }));
        let glow = div().absolute().right(px(-40.)).bottom(px(-60.)).size(px(1.)).rounded_full().shadow(vec![BoxShadow {
            color: accent.opacity(0.10),
            offset: point(px(0.), px(0.)),
            blur_radius: px(140.),
            spread_radius: px(90.),
            inset: false,
        }]);
        div()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(16.))
            .px(px(26.))
            .py(px(24.))
            .rounded(px(20.))
            .border_1()
            .border_color(theme::settings_card_border())
            .bg(linear_gradient(180., linear_color_stop(theme::hover(), 0.), linear_color_stop(theme::settings_card(), 1.)))
            .child(div().absolute().inset_0().rounded(px(20.)).bg(linear_gradient(
                135.,
                linear_color_stop(accent.opacity(0.16), 0.),
                linear_color_stop(transparent_black(), 0.55),
            )))
            .child(glow)
            .child(mark)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(240.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(28.))
                            .line_height(relative(1.15))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(tr_shared("integrations_title", &[])),
                    )
                    .child(meta)
                    .child(
                        div()
                            .mt(px(6.))
                            .text_size(px(13.))
                            .text_color(theme::body_text())
                            .whitespace_normal()
                            .child(tr_shared("integrations_hero_tagline", &[])),
                    ),
            )
            .child(div().relative().ml_auto().flex().items_center().gap(px(8.)).child(how).child(refresh).child(add))
    }

    /// Mostra ou esconde a faixa "Como funciona"; a escolha fica neste aparelho.
    fn set_how_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let next = appearance::Appearance { integrations_how_hidden: hidden, ..appearance::get() };
        let _ = self.hangar.update(cx, |hangar, cx| hangar.apply_appearance(next, true, cx));
        cx.notify();
    }

    /// "Como funciona": os três passos e o lado que explica a página, com o "Entendi, esconder".
    fn render_how(&self, wide: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let steps = [
            (ICON_LINK, 1, "integrations_how_1_title", "integrations_how_1_body"),
            (ICON_MONITOR, 2, "integrations_how_2_title", "integrations_how_2_body"),
            (ICON_SHIELD, 3, "integrations_how_3_title", "integrations_how_3_body"),
        ]
        .map(|(icon, n, title, body)| {
            div()
                .flex()
                .gap(px(12.))
                .px(px(18.))
                .py(px(16.))
                .border_color(theme::settings_card_border())
                .map(|el| if wide { el.flex_1().min_w_0().border_r_1() } else { el.border_b_1() })
                .child(step_icon(icon))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(n.to_string()))
                                .child(tr_shared(title, &[])),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::muted())
                                .whitespace_normal()
                                .child(tr_shared(body, &[])),
                        ),
                )
        });
        let side = div()
            .px(px(18.))
            .py(px(16.))
            .bg(theme::hover())
            .flex()
            .flex_col()
            .gap(px(4.))
            .map(|el| if wide { el.w(px(260.)).flex_shrink_0() } else { el })
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(tr_shared("integrations_how_side_title", &[])),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(theme::muted())
                    .whitespace_normal()
                    .child(tr_shared("integrations_how_side_body", &[])),
            )
            .child(
                div().mt(px(6.)).child(
                    Button::new("integrations-how-hide")
                        .outline()
                        .xsmall()
                        .label(tr_shared("integrations_how_hide", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.set_how_hidden(true, cx))),
                ),
            );
        div()
            .id("integrations-how-band")
            .flex()
            .map(|el| if wide { el.flex_row() } else { el.flex_col() })
            .rounded(px(12.))
            .border_1()
            .border_color(theme::settings_card_border())
            .bg(theme::settings_card())
            .overflow_hidden()
            .children(steps)
            .child(side)
    }

    /// Faixa de uma integração parada, com o atalho para o detalhe dela e o conserto mais provável.
    fn render_attention(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        let locked = self.busy.contains(&id) || self.testing.contains(&id);
        let (fill, line, _) = theme::alert_surface(theme::Alert::Warning);
        let login = item.is_oauth();
        let token = !login && item.auth == AuthConfig::Bearer && !item.is_unknown();
        let text = if login || token {
            tr_shared("integrations_attention_banner", &[("name", &item.name)])
        } else {
            tr_shared("integrations_attention_broken", &[("name", &item.name)])
        };
        let view_id = id.clone();
        let view = Button::new(SharedString::from(format!("integrations-attention-view-{id}")))
            .ghost()
            .xsmall()
            .label(tr_shared("integrations_attention_view", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.show_in_detail(view_id.clone(), window, cx)));
        let fix = if login {
            let login_id = id.clone();
            Some(
                Button::new(SharedString::from(format!("integrations-attention-login-{id}")))
                    .primary()
                    .xsmall()
                    .disabled(locked || !item.enabled)
                    .label(tr_shared("integrations_login_again", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| this.start_oauth(login_id.clone(), window, cx))),
            )
        } else if token {
            let (token_item, token_preset) = (item.clone(), self.preset_for(item.preset.as_deref()));
            Some(
                Button::new(SharedString::from(format!("integrations-attention-token-{id}")))
                    .primary()
                    .xsmall()
                    .disabled(locked)
                    .label(tr_shared("integrations_add_token", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_form(FormMode::Edit(token_item.clone(), token_preset.clone()), window, cx);
                    })),
            )
        } else {
            None
        };
        div()
            .id(SharedString::from(format!("integrations-attention-{id}")))
            .role(Role::Status)
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(line)
            .bg(fill)
            .child(chrome::small_icon(IconName::TriangleAlert, 15., theme::warning_text()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .text_color(theme::body_text())
                    .whitespace_normal()
                    .child(text),
            )
            .child(div().flex().items_center().gap(px(8.)).child(view).children(fix))
            .into_any_element()
    }

    /// O pedido de login que o celular repassa ao navegador do computador.
    fn render_handoff(&self, cx: &mut Context<Self>) -> AnyElement {
        let reason = self.handoff.as_ref().map(|handoff| handoff.reason.clone()).unwrap_or_default();
        let (fill, line, _) = theme::alert_surface(theme::Alert::Warning);
        div()
            .id("integrations-oauth-handoff")
            .flex()
            .flex_col()
            .px_4()
            .py(px(12.))
            .gap_2()
            .rounded(px(12.))
            .border_1()
            .border_color(line)
            .bg(fill)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::warning_text())
                    .child(tr_shared("integrations_oauth_handoff_title", &[])),
            )
            .when(!reason.is_empty(), |el| el.child(muted(reason)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("integrations-handoff-open")
                            .primary()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label(tr_shared("integrations_oauth_open_desktop", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.open_handoff_on_desktop(window, cx))),
                    )
                    .child(
                        Button::new("integrations-handoff-close")
                            .ghost()
                            .small()
                            .label(tr_shared("integrations_close", &[]))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handoff = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }
}

/// O quadradinho de destaque com o ícone de um passo.
fn step_icon(icon: &'static [u8]) -> Div {
    div()
        .size(px(30.))
        .flex_shrink_0()
        .rounded(px(9.))
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::accent().opacity(0.12))
        .border_1()
        .border_color(theme::accent().opacity(0.22))
        .child(Icon::default().data(icon).size(px(16.)).text_color(theme::accent_text()))
}
