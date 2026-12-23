//! "Suas integrações": a lista agrupada à esquerda e o detalhe da escolhida ao lado (embaixo, sem largura): o que os
//! agentes podem fazer, as ferramentas, onde vale, fixar e as ações da conta.
use super::*;
use crate::app::assistant::{radio_dot, tag};

/// Categorias do catálogo com rótulo na tela, na ordem dos grupos da lista e do filtro, com a chave do rótulo.
pub(super) const CATEGORIES: [(&str, &str); 4] = [
    ("productivity", "integrations_category_productivity"),
    ("dev", "integrations_category_dev"),
    ("cloud", "integrations_category_cloud"),
    ("design", "integrations_category_design"),
];
/// Ferramentas à mostra antes do "Mostrar as outras".
const TOOLS_SHOWN: usize = 5;
/// Largura da lista quando o detalhe fica ao lado.
const LIST_WIDTH: f32 = 300.;

/// Grupo da lista: o Google junta Gmail, Drive e Agenda; os outros vão pela categoria do serviço no catálogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListGroup {
    Google,
    Category(&'static str),
}

impl ListGroup {
    fn label(self) -> String {
        match self {
            ListGroup::Google => tr_shared("integrations_google_title", &[]),
            ListGroup::Category(category) => category_label(category),
        }
    }
}

impl IntegrationsPage {
    /// Abre `id` no detalhe; a lista de ferramentas dela é a que se mantém em dia.
    pub(super) fn select(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id.clone());
        self.ensure_tools(&id, window, cx);
        cx.notify();
    }

    /// "Ver" de um aviso ou de um cartão: abre no detalhe e rola até ele.
    pub(super) fn show_in_detail(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select(id, window, cx);
        self.reveal_mine.set(true);
    }

    /// Lê as ferramentas da aberta uma vez; sem login ainda, ou desligada, não há o que listar.
    pub(super) fn ensure_tools(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.item(id).is_some_and(tools_listable)
            && !self.tools.contains_key(id)
            && !self.loading_tools.contains(id)
            && !self.tools_errors.contains_key(id)
        {
            self.load_tools(id, window, cx);
        }
    }

    pub(super) fn render_mine(&self, items: &[IntegrationItem], wide: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A escolha é acertada quando a lista chega; aqui só se lê.
        let selected = current_selection(items, self.selected.as_deref());
        let scroll = self.hangar.upgrade().map(|hangar| hangar.read(cx).settings_ui.scroll.clone());
        let head = self.mark_section(
            section_head(
                IconName::Plug,
                tr_shared("integrations_mine_heading", &[]),
                Some(tr_shared("integrations_mine_hint", &[])),
                None,
                px(0.),
            ),
            "integrations_search_row_configured",
            cx,
        );
        let body = if items.is_empty() {
            settings_box()
                .px_4()
                .py(px(16.))
                .gap(px(12.))
                .child(muted(tr_shared("integrations_empty", &[])))
                .child(div().child(self.add_service_button(cx)))
        } else {
            let catalog = match &self.catalog {
                Some(Ok(presets)) => presets.as_slice(),
                _ => &[],
            };
            let groups = list_groups(items, catalog);
            let list = div()
                .id("integrations-mine-list")
                .role(Role::List)
                .aria_label(tr_shared("integrations_mine_heading", &[]))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .border_color(theme::settings_card_border())
                .map(|el| if wide { el.w(px(LIST_WIDTH)).flex_shrink_0().border_r_1() } else { el.border_b_1() })
                .children(groups.into_iter().flat_map(|(group, members)| {
                    let heading = group.map(|group| {
                        div()
                            .mx(px(8.))
                            .mt(px(10.))
                            .mb(px(4.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::faint())
                            .child(group.label())
                            .into_any_element()
                    });
                    let rows: Vec<AnyElement> = members
                        .into_iter()
                        .map(|item| self.render_row(item, selected.as_deref() == Some(item.id.as_str()), window, cx))
                        .collect();
                    heading.into_iter().chain(rows)
                }))
                .child(div().mt(px(8.)).child(self.add_service_button(cx).w_full()));
            // "Ver" rola até o detalhe, não até o começo da seção: no estreito a lista inteira vem antes dele.
            let detail = items.iter().find(|item| selected.as_deref() == Some(item.id.as_str())).map(|item| {
                self.render_detail(item, wide, cx)
                    .relative()
                    .when_some(scroll.clone(), |el, scroll| el.child(reveal_here(scroll, self.reveal_mine.clone())))
            });
            settings_box()
                .map(|el| if wide { el.flex_row() } else { el })
                .child(list)
                .children(detail)
        };
        let left_out = (!self.left_out.is_empty()).then(|| {
            settings_alert_banner(theme::Alert::Warning, tr_shared("integrations_found_unreadable", &[("files", &self.left_out.join(", "))]))
                .id("integrations-mine-unreadable")
                .role(Role::Status)
        });
        div().flex().flex_col().gap_2().child(head).children(left_out).child(body).into_any_element()
    }

    /// O "+ Adicionar serviço" do fim da lista: rola até o catálogo.
    fn add_service_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("integrations-mine-add")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label(tr_shared("integrations_add_service", &[]))
            .border_1()
            .border_dashed()
            .border_color(theme::border_strong())
            .on_click(cx.listener(|this, _, _, cx| {
                this.reveal_add.set(true);
                cx.notify();
            }))
    }

    fn render_row(&self, item: &IntegrationItem, on: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        let (sub, sub_color) = match item.status {
            // O mesmo nome do estado que o detalhe mostra.
            IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired | IntegrationStatus::Error | IntegrationStatus::Unknown => {
                status_presentation(item.status)
            }
            IntegrationStatus::Disabled => (
                format!("{} · {}", tr_shared("integrations_status_disabled", &[]), item.account_line()),
                theme::faint(),
            ),
            IntegrationStatus::Ready => (item.account_line(), theme::muted()),
        };
        let icon = status_icon(item, 30.);
        // Recém-criada: a página rola até ela uma vez e o fundo acende e apaga, para a pessoa ver onde ela entrou.
        let fresh = self.fresh.as_ref().filter(|(fresh, _)| *fresh == id);
        let glow = fresh.map(|(_, at)| {
            let t = (at.elapsed().as_secs_f32() / FRESH_GLOW.as_secs_f32()).min(1.);
            if t < 1. {
                motion::request_frame(window, cx);
            }
            // Aceso por inteiro no primeiro terço, para a pessoa achar a linha; depois apaga.
            if t >= 1. {
                0.
            } else if cx.reduce_motion() || t < 0.45 {
                1.
            } else {
                let x = (t - 0.45) / 0.55;
                1. - x * x
            }
        });
        let reveal = fresh.and_then(|_| {
            let hangar = self.hangar.upgrade()?;
            Some((self.reveal.clone(), hangar.read(cx).settings_ui.scroll.clone()))
        });
        let row = Button::new(SharedString::from(format!("integrations-item-{id}")))
            .role(Role::ListItem)
            .aria_selected(on)
            .accessibility_label(item.name.clone())
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(if on { theme::hover() } else { transparent_black() })
                    .foreground(theme::text())
                    .hover(theme::hover())
                    .active(theme::hover()),
            )
            .w_full()
            .h_auto()
            .px(px(10.))
            .py(px(9.))
            .rounded(px(9.))
            .border_1()
            .border_color(if on { theme::border_strong() } else { transparent_black() })
            .when(on, |el| el.bg(theme::hover()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(item.name.clone()),
                            )
                            .child(div().text_size(px(12.)).text_color(sub_color).truncate().child(sub)),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.select(id.clone(), window, cx)));
        div()
            .relative()
            .rounded(px(9.))
            .when_some(glow.filter(|g| *g > 0.), |el, g| el.bg(theme::accent().opacity(0.24 * g)))
            .when_some(reveal, |el, (reveal, scroll)| el.child(reveal_here(scroll, reveal)))
            .child(row)
            .into_any_element()
    }

    fn render_detail(&self, item: &IntegrationItem, wide: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = item.id.clone();
        let feedback = self.feedback.get(&id).cloned();
        let waiting_login = matches!(item.status, IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired);
        let info = match &feedback {
            Some(Feedback::Info(text)) => Some(text.clone()),
            Some(Feedback::Pending(text)) if waiting_login => Some(text.clone()),
            _ => None,
        };
        let google_hint = login_hint_key(item.preset.as_deref(), item.auth == AuthConfig::OAuthHangarApp, item.status)
            .map(|key| tr_shared(key, &[]));
        div()
            .id(SharedString::from(format!("integrations-detail-{id}")))
            .flex_1()
            .min_w_0()
            .px(px(24.))
            .py(px(20.))
            .flex()
            .flex_col()
            .child(self.render_detail_top(item, cx))
            .children(self.render_problem(item, feedback.as_ref(), cx))
            .when_some(info, |el, text| {
                el.child(
                    div()
                        .id(SharedString::from(format!("integrations-item-info-{id}")))
                        .role(Role::Status)
                        .mt(px(12.))
                        .text_size(px(12.5))
                        .text_color(theme::muted())
                        .whitespace_normal()
                        .child(text),
                )
            })
            .when_some(google_hint, |el, hint| {
                el.child(
                    div()
                        .mt(px(12.))
                        .text_xs()
                        .text_color(theme::warning_text())
                        .whitespace_normal()
                        .child(hint),
                )
            })
            // Sem configuração legível não há o que ajustar: ficam o motivo e o Remover.
            .when(item.transport != Transport::Unreadable, |el| {
                el.child(self.render_policy(item, wide, cx))
                    .child(self.render_tools(item, cx))
                    .child(self.render_where(item, cx))
                    .child(self.render_share(item, cx))
            })
            .child(self.render_footer(item, cx))
    }

    /// Logo, nome, estado e conta; o interruptor Ligada/Desligada à direita.
    fn render_detail_top(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let locked = self.locked(&id);
        let (status_text, status_fg) = status_presentation(item.status);
        let on = item.enabled;
        let switch = Switch::new(SharedString::from(format!("integrations-enable-{id}")))
            .checked(on)
            .disabled(locked)
            .accessibility_label(format!("{} · {}", tr_shared("integrations_enabled", &[]), item.name))
            .on_click(cx.listener(move |this, on: &bool, window, cx| this.set_enabled(id.clone(), *on, window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(status_icon(item, 44.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .truncate()
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(theme::muted())
                            .child(status_line(status_text, status_fg).text_size(px(13.)).flex_shrink_0())
                            .child("·")
                            .child(div().min_w_0().truncate().child(item.account_line())),
                    ),
            )
            .children((item.transport != Transport::Unreadable).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child(tr_shared(
                        if on { "integrations_on" } else { "integrations_status_disabled" },
                        &[],
                    )))
                    .child(switch)
            }))
    }

    /// A caixa do que parou: o que houve em palavras da pessoa, o erro cru recolhido e os consertos.
    fn render_problem(&self, item: &IntegrationItem, feedback: Option<&Feedback>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = item.id.clone();
        let action_error = match feedback {
            Some(Feedback::Error(err)) => Some(err.clone()),
            _ => None,
        };
        let raw = item
            .last_error
            .clone()
            .filter(|err| !err.trim().is_empty() && item.status != IntegrationStatus::Ready);
        if !item.needs_attention() {
            // Sem problema de estado: só o erro da ação que a pessoa acabou de fazer, na linha de sempre.
            return action_error
                .map(|err| div().mt(px(12.)).child(field_error(SharedString::from(format!("integrations-item-err-{id}")), err)))
                .map(IntoElement::into_any_element);
        }
        let token = item.fixed_by_token();
        // Título e frase dizem a mesma coisa: o login venceu, o login ainda falta, ou deu erro.
        let (title, friendly) = match item.status {
            IntegrationStatus::AuthExpired if item.is_oauth() || token => {
                ("integrations_error_title", Some(tr_shared("integrations_err_auth_expired", &[])))
            }
            IntegrationStatus::AuthExpired => ("integrations_status_error", Some(tr_shared("integrations_err_auth_expired", &[]))),
            IntegrationStatus::AuthRequired => ("integrations_err_auth_required", None),
            _ => ("integrations_status_error", None),
        };
        let title = tr_shared(title, &[]);
        let friendly = action_error.clone().or(friendly);
        // O erro cru explica quando nada mais explica; no resto, fica nos detalhes técnicos.
        let (message, technical) = match friendly {
            Some(text) => (Some(text), raw),
            None if item.status == IntegrationStatus::AuthRequired => (None, raw),
            None => (raw, None),
        };
        let tech_open = self.tech_open.contains(&id);
        let fix = self.fix_button("integrations-problem", item, cx);
        // Com o token como conserto, a edição já é ele.
        let edit = (!token && !item.is_unknown() && !fixed_connection(Some(&item.auth))).then(|| {
            let edit_id = id.clone();
            Button::new(SharedString::from(format!("integrations-problem-edit-{id}")))
                .outline()
                .xsmall()
                .disabled(self.locked(&id))
                .label(match &item.transport {
                    Transport::RemoteHttp { .. } => tr_shared("integrations_edit_address", &[]),
                    _ => format!("{}…", tr_shared("integrations_edit", &[])),
                })
                .on_click(cx.listener(move |this, _, window, cx| this.edit_by_id(&edit_id, window, cx)))
        });
        let tech_id = id.clone();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(13.))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(message.map(|text| div().text_color(theme::muted()).child(text)))
            .when_some(technical, |el, raw| {
                el.child(
                    div().mt(px(4.)).flex().child(
                        Button::new(SharedString::from(format!("integrations-problem-tech-{id}")))
                            .ghost()
                            .xsmall()
                            .icon(if tech_open { IconName::ChevronDown } else { IconName::ChevronRight })
                            .label(tr_shared("integrations_error_tech", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.tech_open.remove(&tech_id) {
                                    this.tech_open.insert(tech_id.clone());
                                }
                                cx.notify();
                            })),
                    ),
                )
                .when(tech_open, |el| {
                    el.child(div().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::muted()).child(raw))
                })
            })
            .when(fix.is_some() || edit.is_some(), |el| {
                el.child(div().mt(px(8.)).flex().flex_wrap().gap(px(8.)).children(fix).children(edit))
            });
        Some(
            settings_alert_banner(theme::Alert::Warning, body)
                .id(SharedString::from(format!("integrations-problem-{id}")))
                .role(Role::Alert)
                .mt(px(16.))
                .into_any_element(),
        )
    }

    /// O conserto mais provável de uma integração parada: o login de novo ou o token, pela edição.
    pub(super) fn fix_button(&self, prefix: &str, item: &IntegrationItem, cx: &mut Context<Self>) -> Option<Button> {
        let id = item.id.clone();
        // Entrar de novo só conserta login vencido ou pendente; erro de uma chamada não se resolve assim.
        let login = item.is_oauth() && matches!(item.status, IntegrationStatus::AuthExpired | IntegrationStatus::AuthRequired);
        let (suffix, key, disabled) = if login {
            ("login", "integrations_login_again", self.locked(&id) || !item.enabled)
        } else if item.fixed_by_token() {
            ("token", "integrations_add_token", self.locked(&id))
        } else {
            return None;
        };
        Some(
            Button::new(SharedString::from(format!("{prefix}-{suffix}-{id}")))
                .primary()
                .xsmall()
                .disabled(disabled)
                .label(tr_shared(key, &[]))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if login {
                        this.start_oauth(id.clone(), window, cx);
                    } else {
                        this.edit_by_id(&id, window, cx);
                    }
                })),
        )
    }

    /// "O que os agentes podem fazer": a política em três cartões de escolha.
    fn render_policy(&self, item: &IntegrationItem, wide: bool, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let locked = self.locked(&id);
        let options = [
            (PermissionPolicy::ReadOnly, "integrations_policy_read_only", "integrations_policy_read_only_body"),
            (
                PermissionPolicy::ReadFreeAskWrite,
                "integrations_policy_ask_write_title",
                "integrations_policy_ask_write_body",
            ),
            (PermissionPolicy::AllowAll, "integrations_policy_allow_all", "integrations_policy_allow_all_body"),
        ];
        let current = item.policy;
        let cards = options.map(|(policy, title, body)| {
            let on = current == policy;
            let accent = theme::accent();
            let id = id.clone();
            Button::new(SharedString::from(format!("integrations-policy-{}-{policy:?}", item.id)))
                .role(Role::RadioButton)
                .aria_selected(on)
                .accessibility_label(tr_shared(title, &[]))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(if on { accent.opacity(0.10) } else { theme::hover() })
                        .foreground(theme::text())
                        .hover(if on { accent.opacity(0.10) } else { theme::border() })
                        .active(theme::hover()),
                )
                .disabled(locked)
                .h_auto()
                .p(px(12.))
                .rounded(px(10.))
                .border_1()
                .border_color(if on { accent } else { theme::settings_card_border() })
                .when(on, |el| el.bg(accent.opacity(0.10)))
                .map(|el| if wide { el.flex_1().min_w_0() } else { el.w_full() })
                .child(
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_normal()
                                        .child(tr_shared(title, &[])),
                                )
                                .child(radio_dot(on)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::muted())
                                .whitespace_normal()
                                .child(tr_shared(body, &[])),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !on {
                        this.set_policy(id.clone(), policy, window, cx);
                    }
                }))
        });
        block(
            tr_shared("integrations_can_do_heading", &[]),
            tr_shared("integrations_can_do_hint", &[]),
            div()
                .flex()
                .gap(px(8.))
                .map(|el| if wide { el.flex_row().items_stretch() } else { el.flex_col() })
                .children(cards),
        )
    }

    /// As ferramentas da integração: tipo e acesso de cada uma, com a troca do acesso nas de escrita.
    fn render_tools(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let loading = self.loading_tools.contains(&id);
        let busy = self.busy.contains(&id);
        let tools = self.tools.get(&id).filter(|tools| !tools.is_empty());
        let hint = tools.map_or_else(
            || tr_shared("integrations_tools_empty", &[]),
            |tools| tr_shared("integrations_tools_count_hint", &[("n", &tools.len().to_string())]),
        );
        let body = if loading && !self.tools.contains_key(&id) {
            Some(muted(tr_shared("integrations_loading", &[])).into_any_element())
        } else if let Some(reason) = self.tools_errors.get(&id) {
            let retry_id = id.clone();
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(field_error(
                        SharedString::from(format!("integrations-tools-err-{id}")),
                        tr_shared("integrations_tools_load_error", &[("reason", reason)]),
                    ))
                    .child(
                        div().child(
                            Button::new(SharedString::from(format!("integrations-tools-retry-{id}")))
                                .outline()
                                .xsmall()
                                .disabled(loading || busy)
                                .label(tr_shared("integrations_retry", &[]))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.load_tools(&retry_id, window, cx);
                                    cx.notify();
                                })),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            tools.map(|tools| self.render_tools_table(item, tools, cx).into_any_element())
        };
        block(tr_shared("integrations_tools_heading", &[]), hint, div().children(body))
    }

    fn render_tools_table(&self, item: &IntegrationItem, tools: &[ToolSummary], cx: &mut Context<Self>) -> Stateful<Div> {
        let id = item.id.clone();
        let busy = self.busy.contains(&id);
        let all = self.tools_all.contains(&id);
        let hidden = if all { 0 } else { tools.len().saturating_sub(TOOLS_SHOWN) };
        let shown = if all { tools.len() } else { tools.len().min(TOOLS_SHOWN) };
        let page = cx.entity().downgrade();
        let rows = tools[..shown].iter().enumerate().map(|(n, tool)| {
            let is_read = tool.read_only_hint == Some(true);
            let (kind_text, kind_accent) = if is_read {
                (tr_shared("integrations_tool_read_only", &[]), false)
            } else {
                (tr_shared("integrations_tool_write_short", &[]), true)
            };
            let (access_text, access_color) = tool_access_label(tool.effective_access);
            // Só nessa política o servidor consulta a lista de liberadas; nas outras a escolha não mudaria nada.
            let access = if is_read || item.policy != PermissionPolicy::ReadFreeAskWrite {
                div().text_size(px(12.)).text_color(access_color).child(access_text).into_any_element()
            } else {
                let allowed = item.allowed_tools.contains(&tool.name);
                let (page, id, name) = (page.clone(), id.clone(), tool.name.clone());
                Button::new(SharedString::from(format!("integrations-tool-access-{id}-{}", tool.name)))
                    .xsmall()
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(transparent_black())
                            .foreground(access_color)
                            .hover(theme::hover())
                            .active(theme::hover()),
                    )
                    .disabled(busy)
                    .label(access_text)
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let mut menu = sidebar::menu_style(menu);
                        for (allow, key) in [
                            (false, "integrations_tool_access_ask_write"),
                            (true, "integrations_tool_access_allowed_always"),
                        ] {
                            let (page, id, name) = (page.clone(), id.clone(), name.clone());
                            menu = menu.item(PopupMenuItem::new(tr_shared(key, &[])).checked(allowed == allow).on_click(
                                move |_, window, cx| {
                                    if allowed != allow {
                                        let _ = page.update(cx, |this, cx| {
                                            this.toggle_allowed_tool(id.clone(), name.clone(), allow, window, cx);
                                        });
                                    }
                                },
                            ));
                        }
                        menu
                    })
                    .into_any_element()
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .when(n > 0, |el| el.border_t_1().border_color(theme::settings_card_border()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_family(theme::MONO)
                                .text_size(px(12.))
                                .text_color(theme::body_text())
                                .truncate()
                                .child(tool.name.clone()),
                        )
                        .children(tool.description.clone().filter(|d| !d.trim().is_empty()).map(|desc| {
                            div().text_size(px(11.5)).text_color(theme::faint()).truncate().child(desc)
                        })),
                )
                .child(div().w(px(130.)).flex_shrink_0().flex().child(tag(kind_text, kind_accent).whitespace_nowrap()))
                .child(div().w(px(170.)).flex_shrink_0().flex().justify_end().child(access))
        });
        // Com mais que as primeiras, um link à esquerda abre todas e depois volta.
        let more = (tools.len() > TOOLS_SHOWN).then(|| {
            let id = id.clone();
            let label = if all {
                tr_shared("integrations_tools_show_less", &[])
            } else {
                tr_shared("integrations_tools_show_more", &[("n", &hidden.to_string())])
            };
            div().px(px(8.)).py(px(6.)).border_t_1().border_color(theme::settings_card_border()).flex().child(
                link_button(SharedString::from(format!("integrations-tools-more-{id}")), cx).label(label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if !this.tools_all.remove(&id) {
                            this.tools_all.insert(id.clone());
                        }
                        cx.notify();
                    },
                )),
            )
        });
        div()
            .id(SharedString::from(format!("integrations-tools-{id}")))
            .role(Role::List)
            .rounded(px(10.))
            .border_1()
            .border_color(theme::settings_card_border())
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(rows)
            .children(more)
    }

    /// "Onde vale" (todos os projetos ou só alguns, com o editor de projetos de sempre) e "Mostrar direto para os
    /// agentes".
    fn render_where(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let locked = self.locked(&id) || item.is_unknown();
        let some = !item.projects.is_empty();
        let labels = [tr_shared("integrations_projects_all", &[]), tr_shared("integrations_where_some", &[])];
        let pick_id = id.clone();
        let picker = segments_where::<IntegrationsPage>(
            "integrations-where",
            &labels,
            &[],
            usize::from(some),
            &[true, true],
            locked,
            String::new(),
            move |this, n, window, cx| {
                let id = pick_id.clone();
                let saved = this.item(&id).is_some_and(|item| !item.projects.is_empty());
                // "Só alguns" vale quando os projetos forem salvos; até lá a edição abre e a escolha fica em "Todos".
                if n == 0 && saved {
                    this.patch_field(id, json!({ "projects": [] }), window, cx);
                } else if n == 1 && !saved {
                    this.edit_by_id(&id, window, cx);
                }
                cx.notify();
            },
            cx,
        );
        let edit_id = id.clone();
        let projects = some.then(|| {
            div()
                .mt(px(10.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .children(item.projects.iter().map(|project| {
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .bg(theme::hover())
                        .border_1()
                        .border_color(theme::settings_card_border())
                        .font_family(theme::MONO)
                        .text_size(px(11.5))
                        .text_color(theme::body_text())
                        .child(project.clone())
                }))
                .when(item.projects.is_empty(), |el| {
                    el.child(muted(tr_shared("integrations_field_projects_hint", &[])).text_size(px(12.)))
                })
                .child(
                    Button::new(SharedString::from(format!("integrations-projects-{id}")))
                        .outline()
                        .xsmall()
                        .icon(IconName::Pencil)
                        .disabled(locked)
                        .label(format!("{}…", tr_shared("integrations_edit", &[])))
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_by_id(&edit_id, window, cx))),
                )
        });
        let pin_id = id.clone();
        let pin = Switch::new(SharedString::from(format!("integrations-pin-{id}")))
            .checked(item.pinned)
            .disabled(self.locked(&id))
            .accessibility_label(tr_shared("integrations_pinned_title", &[]))
            .on_click(cx.listener(move |this, on: &bool, window, cx| this.set_pinned(pin_id.clone(), *on, window, cx)));
        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .child(
                setting_line(tr_shared("integrations_where_title", &[]), tr_shared("integrations_where_hint", &[]), picker)
                    .children(projects),
            )
            .child(setting_line(
                tr_shared("integrations_pinned_title", &[]),
                tr_shared("integrations_pinned_body", &[]),
                pin.into_any_element(),
            ))
    }

    /// Testar, Reconectar ou Fazer login, Editar e, afastado deles, Remover.
    fn render_footer(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let testing = self.testing.contains(&id);
        let locked = self.locked(&id);
        let unknown = item.is_unknown();
        let readable = item.transport != Transport::Unreadable;
        let test_id = id.clone();
        let test = Button::new(SharedString::from(format!("integrations-test-{id}")))
            .outline()
            .small()
            .loading(testing)
            .disabled(locked || !item.enabled)
            .label(tr_shared(if testing { "integrations_testing" } else { "integrations_test_connection" }, &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.test_connection(test_id.clone(), window, cx)));
        // Parada, o login já está na caixa do problema: não se repete aqui.
        let oauth = (item.is_oauth() && !item.needs_attention()).then(|| {
            let needs = matches!(
                item.status,
                IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired | IntegrationStatus::Error
            );
            let label = match item.status {
                IntegrationStatus::AuthRequired if item.auth == AuthConfig::OAuthHangarApp => "integrations_connect",
                _ if needs => "integrations_login_again",
                _ => "integrations_reconnect",
            };
            let oauth_id = id.clone();
            let button = Button::new(SharedString::from(format!("integrations-oauth-{id}")))
                .small()
                .disabled(locked || !item.enabled)
                .label(tr_shared(label, &[]));
            (if needs { button.primary() } else { button.outline() })
                .on_click(cx.listener(move |this, _, window, cx| this.start_oauth(oauth_id.clone(), window, cx)))
        });
        // Token pessoal ainda não salvo: o caminho é a edição, onde fica o campo do token.
        let token = item.offers_token().then(|| {
            let token_id = id.clone();
            Button::new(SharedString::from(format!("integrations-token-{id}")))
                .primary()
                .small()
                .disabled(locked)
                .label(tr_shared("integrations_add_token", &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.edit_by_id(&token_id, window, cx)))
        });
        let edit_id = id.clone();
        let edit = Button::new(SharedString::from(format!("integrations-edit-{id}")))
            .ghost()
            .small()
            .disabled(locked || unknown)
            .label(format!("{}…", tr_shared("integrations_edit", &[])))
            .on_click(cx.listener(move |this, _, window, cx| this.edit_by_id(&edit_id, window, cx)));
        let remove_id = id.clone();
        let remove = Button::new(SharedString::from(format!("integrations-remove-{id}")))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(theme::danger_text())
                    .hover(theme::danger().opacity(0.12))
                    .active(theme::danger().opacity(0.18)),
            )
            .small()
            .disabled(locked)
            .label(format!("{}…", tr_shared("integrations_remove", &[])))
            .accessibility_label(format!("{} · {}", tr_shared("integrations_remove", &[]), item.name))
            .on_click(cx.listener(move |this, _, window, cx| this.confirm_remove(&remove_id, window, cx)));
        div()
            .mt(px(22.))
            .pt(px(16.))
            .border_t_1()
            .border_color(theme::settings_card_border())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(readable.then_some(test))
            .children(oauth)
            .children(token)
            .children(readable.then_some(edit))
            .child(div().flex_1())
            .child(remove)
    }
}

/// A categoria do catálogo que tem rótulo na tela.
pub(super) fn known_category(category: &str) -> Option<&'static str> {
    CATEGORIES.into_iter().map(|(known, _)| known).find(|known| *known == category)
}

/// O rótulo da categoria; uma que a tela não conhece fica com o próprio nome.
pub(super) fn category_label(category: &str) -> String {
    CATEGORIES
        .into_iter()
        .find(|(known, _)| *known == category)
        .map_or_else(|| category.to_owned(), |(_, key)| tr_shared(key, &[]))
}

/// A escolhida que ainda existe; sem ela, a primeira que pede atenção, ou a primeira da lista.
pub(super) fn current_selection(items: &[IntegrationItem], selected: Option<&str>) -> Option<String> {
    selected
        .filter(|id| items.iter().any(|item| item.id == *id))
        .map(str::to_owned)
        .or_else(|| items.iter().find(|item| item.needs_attention()).map(|item| item.id.clone()))
        .or_else(|| items.first().map(|item| item.id.clone()))
}

/// A lista em grupos: primeiro as sem grupo, depois o Google e as categorias na ordem de `CATEGORIES`; grupo vazio sai.
fn list_groups<'a>(items: &'a [IntegrationItem], catalog: &[CatalogPreset]) -> Vec<(Option<ListGroup>, Vec<&'a IntegrationItem>)> {
    let group_of = |item: &IntegrationItem| {
        let preset = catalog.iter().find(|candidate| item.preset.as_deref() == Some(candidate.id.as_str()))?;
        if preset.is_google() {
            return Some(ListGroup::Google);
        }
        known_category(&preset.category).map(ListGroup::Category)
    };
    let mut groups: Vec<(Option<ListGroup>, Vec<&IntegrationItem>)> = std::iter::once(None)
        .chain(std::iter::once(Some(ListGroup::Google)))
        .chain(CATEGORIES.map(|(category, _)| Some(ListGroup::Category(category))))
        .map(|group| (group, Vec::new()))
        .collect();
    for item in items {
        let group = group_of(item);
        if let Some((_, members)) = groups.iter_mut().find(|(candidate, _)| *candidate == group) {
            members.push(item);
        }
    }
    groups.retain(|(_, members)| !members.is_empty());
    groups
}

/// O logo com a bolinha do estado no canto.
fn status_icon(item: &IntegrationItem, size: f32) -> Div {
    let local = matches!(item.transport, Transport::LocalStdio { .. });
    let dot = (size * 0.3).max(9.);
    integration_icon(item.brand.as_ref(), &item.name, local, size)
        .relative()
        .when(!item.enabled, |el| el.opacity(0.6))
        .child(
            div()
                .absolute()
                .right(px(-3.))
                .bottom(px(-3.))
                .size(px(dot))
                .rounded_full()
                .border_2()
                .border_color(theme::settings_card())
                .bg(status_dot(item.status)),
        )
}

/// Um bloco do detalhe: título, a linha que explica e o corpo.
fn block(title: String, hint: String, body: impl IntoElement) -> Div {
    div()
        .mt(px(22.))
        .flex()
        .flex_col()
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .child(div().mt(px(3.)).mb(px(10.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(hint))
        .child(body)
}

/// Linha de ajuste do detalhe: título e explicação à esquerda, o controle à direita, separada da de cima por um fio.
pub(super) fn setting_line(title: String, hint: String, control: AnyElement) -> Div {
    div().py(px(12.)).border_t_1().border_color(theme::settings_card_border()).flex().flex_col().child(
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(hint)),
            )
            .child(div().flex_shrink_0().child(control)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn item(id: &str, preset: Option<&str>, status: IntegrationStatus, last_error: Option<&str>) -> IntegrationItem {
        serde_json::from_value(json!({
            "id": id,
            "name": id,
            "preset": preset,
            "transport": { "kind": "remote_http", "url": "https://example.com/mcp" },
            "auth": { "kind": "oauth_dcr" },
            "status": status,
            "last_error": last_error,
        }))
        .expect("item de teste")
    }

    fn preset(id: &str, category: &str) -> CatalogPreset {
        serde_json::from_value(json!({
            "id": id,
            "name": id,
            "category": category,
            "url": "https://example.com/mcp",
            "auth_kind": "oauth_dcr",
        }))
        .expect("preset de teste")
    }

    #[test]
    fn the_list_puts_loose_items_first_then_google_then_known_categories() {
        let items = [
            item("linear", Some("linear"), IntegrationStatus::Ready, None),
            item("meu-mcp", None, IntegrationStatus::Ready, None),
            item("gmail", Some("google-gmail-app"), IntegrationStatus::Ready, None),
            item("notion", Some("notion"), IntegrationStatus::Ready, None),
            item("estranho", Some("novo"), IntegrationStatus::Ready, None),
            item("drive", Some("google-drive"), IntegrationStatus::Ready, None),
        ];
        let google = |id: &str| CatalogPreset { group: Some("google".into()), ..preset(id, "productivity") };
        let catalog = [
            preset("linear", "dev"),
            preset("notion", "productivity"),
            preset("novo", "hardware"),
            google("google-gmail-app"),
            google("google-drive"),
        ];
        let groups: Vec<(Option<ListGroup>, Vec<&str>)> = list_groups(&items, &catalog)
            .into_iter()
            .map(|(group, members)| (group, members.iter().map(|item| item.id.as_str()).collect()))
            .collect();
        assert_eq!(
            groups,
            vec![
                (None, vec!["meu-mcp", "estranho"]),
                (Some(ListGroup::Google), vec!["gmail", "drive"]),
                (Some(ListGroup::Category("productivity")), vec!["notion"]),
                (Some(ListGroup::Category("dev")), vec!["linear"]),
            ]
        );
    }

    #[test]
    fn attention_covers_expired_errors_and_a_failed_first_login() {
        assert!(item("a", None, IntegrationStatus::AuthExpired, None).needs_attention());
        assert!(item("b", None, IntegrationStatus::Error, None).needs_attention());
        assert!(item("c", None, IntegrationStatus::AuthRequired, Some("falha na descoberta OAuth")).needs_attention());
        assert!(!item("d", None, IntegrationStatus::AuthRequired, None).needs_attention());
        assert!(!item("e", None, IntegrationStatus::AuthRequired, Some("  ")).needs_attention());
        assert!(!item("f", None, IntegrationStatus::Ready, Some("velho")).needs_attention());
        assert!(!item("g", None, IntegrationStatus::Disabled, None).needs_attention());
        // A faixa do topo fica só com o que o login resolve.
        assert!(item("a", None, IntegrationStatus::AuthExpired, None).asks_for_login());
        assert!(item("c", None, IntegrationStatus::AuthRequired, Some("falha na descoberta OAuth")).asks_for_login());
        assert!(!item("b", None, IntegrationStatus::Error, Some("INVALID_PARAMS")).asks_for_login());
    }

    #[test]
    fn the_detail_keeps_the_choice_and_falls_back_to_what_needs_attention() {
        let items = [
            item("a", None, IntegrationStatus::Ready, None),
            item("b", None, IntegrationStatus::AuthExpired, None),
        ];
        assert_eq!(current_selection(&items, Some("a")).as_deref(), Some("a"));
        assert_eq!(current_selection(&items, Some("sumiu")).as_deref(), Some("b"));
        assert_eq!(current_selection(&items, None).as_deref(), Some("b"));
        assert_eq!(current_selection(&items[..1], None).as_deref(), Some("a"));
        assert_eq!(current_selection(&[], None), None);
    }
}
