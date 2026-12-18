//! O topo da página (selo, contagens e ações), a faixa "Como funciona", os avisos de integração parada e a ordem das
//! seções: Suas integrações, Em outras máquinas, Adicionar serviço e Encontradas nos seus agentes.
use super::*;

/// A partir desta largura de coluna a faixa "Como funciona" fica numa linha só e o detalhe vai ao lado da lista.
pub(super) const TWO_PANES: f32 = 760.;
/// Vão entre as seções da página.
const SECTION_GAP: f32 = 30.;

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
        let column = full_column_width(f32::from(window.viewport_size().width));
        let wide = column >= TWO_PANES;
        let items: Option<&[IntegrationItem]> = match &self.items {
            Some(Ok(items)) => Some(items),
            _ => None,
        };
        let attention: Vec<&IntegrationItem> = items.unwrap_or_default().iter().filter(|item| item.asks_for_login()).collect();
        let scope_strip = self.hangar.upgrade()
            .and_then(|hangar| hangar.read(cx).render_bare_server_scope(self.hangar.clone(), cx));
        let mut page = div()
            .id("integrations-page")
            .flex()
            .flex_col()
            .child(self.render_head(items.unwrap_or_default(), attention.len(), cx))
            .when_some(scope_strip, |el, strip| el.child(div().mt(px(14.)).child(strip)));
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
        page.child(div().mt(px(SECTION_GAP)).child(self.render_mine(items, wide, window, cx)))
            .children(self.render_remote(cx).map(|remote| div().mt(px(SECTION_GAP)).child(remote)))
            .child(div().mt(px(SECTION_GAP)).child(self.render_add(items, column, cx)))
            .child(div().mt(px(SECTION_GAP)).child(self.render_found(cx)))
    }
}

impl IntegrationsPage {
    /// O topo: a marca, o título, as contagens (conectadas, pedindo atenção) e as ações da página.
    fn render_head(&self, items: &[IntegrationItem], attention: usize, cx: &mut Context<Self>) -> Div {
        let connected = items.iter().filter(|item| item.status == IntegrationStatus::Ready).count();
        let mark = Page::Integrations.seal(HERO_SEAL);
        let live = live_status(connected > 0, tr_shared("integrations_hero_connected", &[("n", &connected.to_string())]));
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
        let meta = head_meta(parts);
        let tagline = div()
            .mt(px(6.))
            .text_size(px(13.))
            .text_color(theme::body_text())
            .whitespace_normal()
            .child(tr_shared("integrations_hero_tagline", &[]));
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
        page_head(
            mark,
            tr_shared("integrations_title", &[]),
            vec![meta.into_any_element(), tagline.into_any_element()],
            vec![how.into_any_element(), refresh.into_any_element(), add.into_any_element()],
        )
    }

    /// Mostra ou esconde a faixa "Como funciona"; a escolha fica neste aparelho.
    fn set_how_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let next = appearance::Appearance { integrations_how_hidden: hidden, ..appearance::get() };
        if self.hangar.update(cx, |hangar, cx| hangar.apply_appearance(next, true, cx)).is_err() {
            eprintln!("[integrações] \"Como funciona\" não gravado: a janela principal já fechou");
        }
        cx.notify();
    }

    /// "Como funciona": os três passos e o lado que explica a página, com o "Entendi, esconder".
    fn render_how(&self, wide: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let steps = [
            (IconName::Link, 1, "integrations_how_1_title", "integrations_how_1_body"),
            (IconName::Monitor, 2, "integrations_how_2_title", "integrations_how_2_body"),
            (IconName::ShieldCheck, 3, "integrations_how_3_title", "integrations_how_3_body"),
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
                // Linha própria: o botão fica do tamanho do texto, sem esticar na coluna.
                div().mt(px(6.)).flex().child(
                    Button::new("integrations-how-hide")
                        .outline()
                        .xsmall()
                        .label(tr_shared("integrations_how_hide", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.set_how_hidden(true, cx))),
                ),
            );
        settings_box()
            .id("integrations-how-band")
            .map(|el| if wide { el.flex_row() } else { el })
            .children(steps)
            .child(side)
    }

    /// Faixa de uma integração parada, com o atalho para o detalhe dela e o conserto mais provável.
    fn render_attention(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        // "Fazer login de novo" só quando o login resolve; com erro registrado, o detalhe explica.
        let key = if login_fixes(item) { "integrations_attention_banner" } else { "integrations_attention_broken" };
        let view_id = id.clone();
        let view = Button::new(SharedString::from(format!("integrations-attention-view-{id}")))
            .ghost()
            .small()
            .label(tr_shared("integrations_attention_view", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.show_in_detail(view_id.clone(), window, cx)));
        let fix = self.fix_button("integrations-attention", item, cx).map(|button| button.small());
        let text = div()
            .flex_1()
            .min_w_0()
            .text_size(px(13.))
            .text_color(theme::body_text())
            .child(with_bold_name(&tr_shared(key, &[("name", "{name}")]), &item.name));
        settings_alert_banner(
            theme::Alert::Warning,
            div().flex().items_center().gap(px(12.)).child(text).child(div().flex().items_center().gap(px(8.)).child(view).children(fix)),
        )
        .id(SharedString::from(format!("integrations-attention-{id}")))
        .role(Role::Status)
        .into_any_element()
    }

    /// O pedido de login que o celular repassa ao navegador do computador.
    fn render_handoff(&self, cx: &mut Context<Self>) -> AnyElement {
        let reason = self.handoff.as_ref().map(|handoff| handoff.reason.clone()).unwrap_or_default();
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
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
            );
        settings_alert_banner(theme::Alert::Warning, body).id("integrations-oauth-handoff").into_any_element()
    }
}

/// A frase com o nome do serviço em negrito; `template` traz `{name}` no lugar dele.
fn with_bold_name(template: &str, name: &str) -> StyledText {
    let at = template.find("{name}");
    let plain = template.replacen("{name}", name, 1);
    let strong = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    StyledText::new(plain).with_highlights(at.map(|at| (at..at + name.len(), strong)))
}

/// O quadradinho de destaque com o ícone de um passo.
fn step_icon(icon: IconName) -> Div {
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
        .child(chrome::small_icon(icon, 16., theme::accent_text()))
}
