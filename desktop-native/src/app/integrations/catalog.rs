//! "Adicionar serviço": o cartão do Google (um login por serviço, ou o projeto próprio), a busca com o filtro por
//! categoria, a grade dos outros serviços e a integração customizada.
use super::*;
use super::mine::{CATEGORIES, category_label, known_category};
use super::page::TWO_PANES;

/// Google pelo projeto próprio da pessoa no Google Cloud.
pub(super) const GOOGLE_OWN_PRESETS: [&str; 3] = ["google-gmail", "google-drive", "google-calendar"];
/// Google pelo app do Hangar: um login por serviço, sem nada a preencher.
const GOOGLE_APP_PRESETS: [&str; 3] = ["google-gmail-app", "google-drive-app", "google-calendar-app"];
/// Largura mínima de um cartão da grade.
const CARD_MIN: f32 = 220.;

impl IntegrationsPage {
    pub(super) fn render_add(&self, items: &[IntegrationItem], column: f32, cx: &mut Context<Self>) -> AnyElement {
        let head = self.mark_section(
            section_head(
                IconName::Globe,
                tr_shared("integrations_add_heading", &[]),
                Some(tr_shared("integrations_add_hint", &[])),
                None,
                px(0.),
            ),
            "integrations_search_row_catalog",
            cx,
        );
        let body = match &self.catalog {
            None => div()
                .id("integrations-catalog-loading")
                .role(Role::Status)
                .child(muted(tr_shared("integrations_loading", &[])))
                .into_any_element(),
            Some(Err(err)) => alert_banner("integrations-catalog-error", err.clone()).into_any_element(),
            Some(Ok(presets)) => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .children(self.render_google(presets, items, column, cx))
                .child(self.render_catalog(presets, items, column, cx))
                .into_any_element(),
        };
        let custom = self.mark_section(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme::muted())
                        .whitespace_normal()
                        .child(tr_shared("integrations_custom_footer", &[])),
                )
                .child(
                    Button::new("integrations-add-custom")
                        .outline()
                        .small()
                        .icon(IconName::Plus)
                        .label(format!("{}…", tr_shared("integrations_add_custom", &[])))
                        .on_click(cx.listener(|this, _, window, cx| this.open_form(FormMode::Custom, window, cx))),
                ),
            "integrations_search_row_custom",
            cx,
        );
        let scroll = self.hangar.upgrade().map(|hangar| hangar.read(cx).settings_ui.scroll.clone());
        div()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .child(head)
            .child(body)
            .child(div().mt(px(12.)).child(custom))
            .when_some(scroll, |el, scroll| el.child(reveal_here(scroll, self.reveal_add.clone())))
            .into_any_element()
    }

    /// "Conectar" de um serviço: o app do Hangar cria direto e abre o login; o resto abre o formulário do preset.
    fn connect_preset(&mut self, preset: CatalogPreset, window: &mut Window, cx: &mut Context<Self>) {
        if preset.auth_kind == PresetAuthKind::OAuthHangarApp {
            self.connect_hangar_app(preset, window, cx);
        } else {
            self.open_form(FormMode::Preset(preset), window, cx);
        }
    }

    /// O cartão do Google: Gmail, Drive e Agenda, cada um com o próprio login. Sem os do app do Hangar (servidor sem o
    /// segredo dele), os três do projeto próprio, pelo formulário de sempre.
    fn render_google(&self, presets: &[CatalogPreset], items: &[IntegrationItem], column: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pick = |ids: [&str; 3]| -> Vec<CatalogPreset> {
            ids.iter().filter_map(|id| presets.iter().find(|preset| preset.id == *id).cloned()).collect()
        };
        let app = pick(GOOGLE_APP_PRESETS);
        let one_click = !app.is_empty();
        let services = if one_click { app } else { pick(GOOGLE_OWN_PRESETS) };
        if services.is_empty() {
            return None;
        }
        let own = one_click && GOOGLE_OWN_PRESETS.iter().any(|id| presets.iter().any(|preset| preset.id == *id));
        let wide = column >= TWO_PANES;
        let (title, subtitle) = if one_click {
            (tr_shared("integrations_google_title", &[]), tr_shared("integrations_google_subtitle", &[]))
        } else {
            (tr_shared("integrations_own_title", &[]), tr_shared("integrations_own_body", &[]))
        };
        let top = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(integration_icon(None, "Google", false, 44.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(subtitle)),
            );
        let blocks = div()
            .mt(px(16.))
            .flex()
            .gap(px(8.))
            .map(|el| if wide { el.flex_row() } else { el.flex_col() })
            .children(services.into_iter().map(|preset| self.render_google_service(preset, items, wide, cx)));
        let own_link = own.then(|| {
            div()
                .mt(px(14.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.5))
                .text_color(theme::muted())
                .child(tr_shared("integrations_google_own_question", &[]))
                .child(
                    Button::new("integrations-google-own")
                        .ghost()
                        .xsmall()
                        .text_color(theme::accent_text())
                        .label(format!("{}…", tr_shared("integrations_google_own_link", &[])))
                        .on_click(cx.listener(|this, _, window, cx| this.open_own_project(window, cx))),
                )
                .child(div().text_color(theme::faint()).child(format!("· {}", tr_shared("integrations_google_own_video_len", &[]))))
        });
        Some(
            div()
                .id("integrations-google")
                .p(px(18.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme::settings_card_border())
                .bg(theme::settings_card())
                .flex()
                .flex_col()
                .child(top)
                .child(blocks)
                .when(one_click, |el| el.child(google_steps(wide)))
                .children(own_link)
                .into_any_element(),
        )
    }

    /// Um serviço do cartão do Google: o que já está ligado (e com qual conta) ou o "Conectar" dele.
    fn render_google_service(&self, preset: CatalogPreset, items: &[IntegrationItem], wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let accounts: Vec<&IntegrationItem> =
            items.iter().filter(|item| item.preset.as_deref() == Some(preset.id.as_str())).collect();
        let ready = accounts.iter().find(|item| item.status == IntegrationStatus::Ready);
        let waiting = accounts.iter().find(|item| waits_login(item));
        let creating = self.creating.contains(&preset.id);
        let unknown = preset.auth_kind == PresetAuthKind::Unknown;
        let connect_preset = preset.clone();
        let connect = |key: &str, cx: &mut Context<Self>| {
            let connect_preset = connect_preset.clone();
            Button::new(SharedString::from(format!("integrations-connect-{}", connect_preset.id)))
                .xsmall()
                .loading(creating)
                .disabled(creating || unknown)
                .label(tr_shared(key, &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.connect_preset(connect_preset.clone(), window, cx)))
        };
        let state = match (ready, waiting) {
            (Some(item), _) => {
                let account = item.account_label.clone().unwrap_or_else(|| item.name.clone());
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(status_line(tr_shared("integrations_connected_as", &[("account", &account)]), theme::success_text()))
                    .child(connect("integrations_connect_another", cx).ghost())
            }
            (None, Some(item)) => {
                let id = item.id.clone();
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(status_line(tr_shared("integrations_needs_login", &[]), theme::warning_text()))
                    .child(
                        Button::new(SharedString::from(format!("integrations-google-view-{}", preset.id)))
                            .outline()
                            .xsmall()
                            .label(tr_shared("integrations_attention_view", &[]))
                            .on_click(cx.listener(move |this, _, window, cx| this.show_in_detail(id.clone(), window, cx))),
                    )
            }
            (None, None) if !accounts.is_empty() => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .child(status_line(tr_shared("integrations_added", &[]), theme::muted()))
                .child(connect("integrations_connect_another", cx).ghost()),
            (None, None) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .whitespace_normal()
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(preset.description.clone()),
                )
                .child(connect("integrations_connect", cx).outline()),
        };
        let block = div()
            .id(SharedString::from(format!("integrations-google-{}", preset.id)))
            .role(Role::ListItem)
            .aria_label(preset.name.clone())
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme::settings_card_border())
            .bg(theme::hover())
            .flex()
            .items_start()
            .gap(px(10.))
            .map(|el| if wide { el.flex_1().min_w_0() } else { el })
            .child(integration_icon(preset.brand.as_ref(), &preset.name, false, 30.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .truncate()
                            .child(service_name(&preset.name).to_owned()),
                    )
                    .child(state),
            );
        if preset.id == GMAIL_APP_PRESET {
            popup::anchor(block, crate::tour::anchors::GOOGLE_APP).into_any_element()
        } else {
            block.into_any_element()
        }
    }

    /// A busca, o filtro por categoria e a grade dos serviços fora o Google.
    fn render_catalog(&self, presets: &[CatalogPreset], items: &[IntegrationItem], column: f32, cx: &mut Context<Self>) -> AnyElement {
        let all = grid_presets(presets, "", None);
        if all.is_empty() {
            return div().text_size(px(13.)).text_color(theme::muted()).child(tr_shared("integrations_catalog_empty", &[])).into_any_element();
        }
        let categories = grid_categories(&all);
        let category = self.category.as_deref().and_then(known_category).filter(|category| categories.contains(category));
        let query = self.search.read(cx).value().trim().to_lowercase();
        let shown = grid_presets(presets, &query, category);
        let filter = (categories.len() > 1).then(|| {
            let labels: Vec<String> = std::iter::once(tr_shared("integrations_filter_all", &[]))
                .chain(categories.iter().map(|category| category_label(category)))
                .collect();
            let selected = category.and_then(|category| categories.iter().position(|c| *c == category)).map_or(0, |n| n + 1);
            let enabled = vec![true; labels.len()];
            let choices = categories.clone();
            segments_where::<IntegrationsPage>(
                "integrations-category",
                &labels,
                &[],
                selected,
                &enabled,
                false,
                String::new(),
                move |this, n, _, cx| {
                    this.category = n.checked_sub(1).and_then(|n| choices.get(n)).map(|category| (*category).to_owned());
                    cx.notify();
                },
                cx,
            )
        });
        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                div().w(px(320.)).max_w_full().child(
                    Input::new(&self.search)
                        .small()
                        .prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))
                        .aria_label(tr_shared("integrations_search_placeholder", &[])),
                ),
            )
            .children(filter);
        let columns = ((column / CARD_MIN).floor() as u16).clamp(1, 4);
        let grid = if shown.is_empty() {
            div()
                .id("integrations-catalog-none")
                .role(Role::Status)
                .py(px(10.))
                .text_size(px(13.))
                .text_color(theme::muted())
                .child(tr_shared("integrations_catalog_none_match", &[]))
                .into_any_element()
        } else {
            div()
                .id("integrations-catalog")
                .role(Role::List)
                .aria_label(tr_shared("integrations_add_heading", &[]))
                .grid()
                .grid_cols(columns)
                .gap(px(10.))
                .children(shown.into_iter().map(|preset| self.render_preset_card(preset, items, cx)))
                .into_any_element()
        };
        div().flex().flex_col().gap(px(12.)).child(tools).child(grid).into_any_element()
    }

    /// Cartão da grade: o serviço, o estado das contas já ligadas a ele e a ação que cabe (Conectar, outra conta, Ver).
    fn render_preset_card(&self, preset: &CatalogPreset, items: &[IntegrationItem], cx: &mut Context<Self>) -> AnyElement {
        let accounts: Vec<&IntegrationItem> =
            items.iter().filter(|item| item.preset.as_deref() == Some(preset.id.as_str())).collect();
        let waiting = accounts.iter().find(|item| waits_login(item)).map(|item| item.id.clone());
        let status = if accounts.iter().any(|item| item.status == IntegrationStatus::Ready) {
            CardStatus::Connected
        } else if waiting.is_some() {
            CardStatus::NeedsLogin
        } else if !accounts.is_empty() {
            CardStatus::Added
        } else {
            CardStatus::Available
        };
        let action = match (status, waiting) {
            (CardStatus::NeedsLogin, Some(id)) => Button::new(SharedString::from(format!("integrations-view-{}", preset.id)))
                .outline()
                .small()
                .label(tr_shared("integrations_attention_view", &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.show_in_detail(id.clone(), window, cx)))
                .into_any_element(),
            _ => {
                let creating = self.creating.contains(&preset.id);
                let connect = preset.clone();
                preset_connect_button(preset, status != CardStatus::Available)
                    .loading(creating)
                    .disabled(creating || preset.auth_kind == PresetAuthKind::Unknown)
                    .on_click(cx.listener(move |this, _, window, cx| this.connect_preset(connect.clone(), window, cx)))
                    .into_any_element()
            }
        };
        let card = preset_card_view(preset, status, true, action).hover(|style| style.border_color(theme::border_strong()));
        if preset.id == SLACK_APP_PRESET {
            popup::anchor(card, crate::tour::anchors::SLACK_APP).into_any_element()
        } else {
            card.into_any_element()
        }
    }
}

/// Os três passos do login pelo app do Hangar, com o aviso de "app não verificado" no meio.
fn google_steps(wide: bool) -> Div {
    let steps = [
        (1, "integrations_google_step1_title", "integrations_google_step1_body"),
        (2, "integrations_google_step2_title", "integrations_google_step2_body"),
        (3, "integrations_google_step3_title", "integrations_google_step3_body"),
    ];
    div()
        .mt(px(14.))
        .flex()
        .map(|el| if wide { el.flex_row() } else { el.flex_col() })
        .rounded(px(10.))
        .border_1()
        .border_color(theme::settings_card_border())
        .bg(theme::inset())
        .overflow_hidden()
        .children(steps.map(|(n, title, body)| {
            div()
                .px(px(13.))
                .py(px(11.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .border_color(theme::settings_card_border())
                .map(|el| match (wide, n) {
                    (_, 3) => el,
                    (true, _) => el.border_r_1(),
                    (false, _) => el.border_b_1(),
                })
                .when(wide, |el| el.flex_1().min_w_0())
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child(div().text_color(theme::faint()).child(n.to_string()))
                        .child(div().whitespace_normal().child(tr_shared(title, &[]))),
                )
                .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr_shared(body, &[])))
        }))
}

/// Conta ligada que ainda pede login ou parou.
fn waits_login(item: &IntegrationItem) -> bool {
    matches!(
        item.status,
        IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired | IntegrationStatus::Error
    )
}

/// O nome do serviço sem o "(projeto próprio)": dentro do cartão do Google o caminho já está dito.
fn service_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name).trim()
}

/// A grade: os presets que dá para adicionar, fora os do Google (eles moram no cartão próprio), pela busca e pela
/// categoria. `query` já vem em minúsculas.
fn grid_presets<'a>(presets: &'a [CatalogPreset], query: &str, category: Option<&str>) -> Vec<&'a CatalogPreset> {
    addable_presets(presets)
        .filter(|preset| !is_google_preset(Some(&preset.id)))
        .filter(|preset| category.is_none_or(|category| preset.category == category))
        .filter(|preset| {
            query.is_empty()
                || [&preset.name, &preset.description, &preset.id].iter().any(|text| text.to_lowercase().contains(query))
        })
        .collect()
}

/// As categorias com rótulo que a grade tem, na ordem do filtro.
fn grid_categories(presets: &[&CatalogPreset]) -> Vec<&'static str> {
    CATEGORIES
        .into_iter()
        .filter(|category| presets.iter().any(|preset| preset.category == *category))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn preset(id: &str, name: &str, category: &str, hidden: bool) -> CatalogPreset {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "category": category,
            "description": format!("{name} tools"),
            "url": "https://example.com/mcp",
            "auth_kind": "oauth_dcr",
            "hidden": hidden,
        }))
        .expect("preset de teste")
    }

    fn catalog() -> Vec<CatalogPreset> {
        vec![
            preset("google-gmail-app", "Gmail", "productivity", false),
            preset("google-gmail", "Gmail (projeto próprio)", "productivity", false),
            preset("notion", "Notion", "productivity", false),
            preset("linear", "Linear", "dev", false),
            preset("slack", "Slack (antigo)", "productivity", true),
            preset("cloudflare", "Cloudflare", "cloud", false),
        ]
    }

    fn ids(presets: Vec<&CatalogPreset>) -> Vec<&str> {
        presets.into_iter().map(|preset| preset.id.as_str()).collect()
    }

    #[test]
    fn the_grid_never_shows_google_or_hidden_presets() {
        let catalog = catalog();
        assert_eq!(ids(grid_presets(&catalog, "", None)), vec!["notion", "linear", "cloudflare"]);
        assert_eq!(ids(grid_presets(&catalog, "gmail", None)), Vec::<&str>::new());
    }

    #[test]
    fn search_and_category_narrow_the_grid_together() {
        let catalog = catalog();
        assert_eq!(ids(grid_presets(&catalog, "lin", None)), vec!["linear"]);
        assert_eq!(ids(grid_presets(&catalog, "tools", Some("dev"))), vec!["linear"]);
        assert_eq!(ids(grid_presets(&catalog, "notion", Some("dev"))), Vec::<&str>::new());
        assert_eq!(grid_categories(&grid_presets(&catalog, "", None)), vec!["productivity", "dev", "cloud"]);
    }

    #[test]
    fn the_google_card_names_the_service_without_the_own_project_suffix() {
        assert_eq!(service_name("Gmail (projeto próprio)"), "Gmail");
        assert_eq!(service_name("Google Drive"), "Google Drive");
    }
}
