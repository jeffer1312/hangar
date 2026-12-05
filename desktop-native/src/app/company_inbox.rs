//! Caixa de entrada de convites da Empresa (Compartilhar sessão e Pedidos de par):
//! polling discreto (sem banner em erro transitório), badge na barra lateral/trilho/abas e diálogo
//! de aceite com escolha de sessão aberta de qualquer máquina própria ou abertura de nova sessão.
use super::invite::{device_label, existing_invite_token, parse_invite_link, redeem_failure};
use super::share::{level_choice, level_label};
use super::*;
use crate::api::PairLevel;
use crate::api::orgs::{AcceptPairNewSession, OrgInvitesInbox, OrgSessionInvite, org_failure_text};

const POLL_EVERY: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(in crate::app) struct CompanyInbox {
    pub(super) incoming: Vec<OrgSessionInvite>,
    pub(super) outgoing: Vec<OrgSessionInvite>,
    poll: Option<Task<()>>,
    poll_connection: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenSessionChoice {
    server_key: String,
    machine_label: String,
    session_name: String,
    group: Vec<String>,
}

impl OpenSessionChoice {
    fn display(&self, multi_machine: bool) -> String {
        if multi_machine {
            format!("{} · {}", self.machine_label, self.session_name)
        } else {
            self.session_name.clone()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PairMode {
    Existing,
    NewSession,
}

struct PairRespondState {
    invite: OrgSessionInvite,
    mode: PairMode,
    chosen: Option<usize>,
    level: PairLevel,
    new_name: Entity<InputState>,
    new_cwd: Entity<InputState>,
}

struct CompanyInboxDialog {
    hangar: WeakEntity<Hangar>,
    inbox_api: Api,
    active_key: String,
    runtime: tokio::runtime::Handle,
    incoming: Vec<OrgSessionInvite>,
    outgoing: Vec<OrgSessionInvite>,
    sessions: Vec<OpenSessionChoice>,
    multi_machine: bool,
    responding: Option<PairRespondState>,
    busy: bool,
    error: Option<String>,
}

impl CompanyInboxDialog {
    fn sync_from_hangar(&mut self, cx: &mut Context<Self>) {
        let _ = self.hangar.update(cx, |h, cx| {
            h.refresh_company_inbox(cx);
        });
    }

    fn accept_share(&mut self, invite: OrgSessionInvite, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let inbox_api = self.inbox_api.clone();
        let invite_id = invite.id.clone();
        let device = device_label();
        let existing_servers = self
            .hangar
            .read_with(cx, |h, _| h.servers.clone())
            .unwrap_or_default();
        let task = self.runtime.spawn(async move {
            let link_resp = inbox_api.org_invite_link(&invite_id).await.map_err(|e| org_failure_text(&e))?;
            let Some((address, code)) = parse_invite_link(&link_resp.link) else {
                return Err(tr_shared("convite_link_invalido", &[]));
            };
            let existing = existing_invite_token(&existing_servers, &address);
            let host = |a: &str| url::Url::parse(a).ok().map(|u| (u.host_str().map(str::to_owned), u.port_or_known_default()));
            let redeemed = api::redeem_invite(&address, &code, &device, existing.as_deref())
                .await
                .map_err(|e| redeem_failure(&e))
                .map(|mut r| {
                    if host(&r.address).is_none() || host(&r.address) != host(&address) {
                        r.address = address.clone();
                    }
                    r
                })?;
            let _ = inbox_api.org_invite_complete(&invite_id).await;
            Ok::<_, String>(redeemed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(tr("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(redeemed) => {
                        let _ = this.hangar.update(cx, |h, cx| {
                            h.forget_question();
                            h.add_invite_server(redeemed, window, cx);
                            h.refresh_company_inbox(cx);
                        });
                        window.close_all_dialogs(cx);
                        window.push_notification(Notification::info(tr_shared("company_inbox_accepted_share", &[])), cx);
                    }
                    Err(msg) => {
                        this.error = Some(msg);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn decline(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let api = self.inbox_api.clone();
        let target_id = id.clone();
        let task = self.runtime.spawn(async move { api.org_invite_decline(&target_id).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(_) => {
                        this.incoming.retain(|i| i.id != id);
                        if this.responding.as_ref().is_some_and(|r| r.invite.id == id) {
                            this.responding = None;
                        }
                        this.sync_from_hangar(cx);
                    }
                    Err(e) => this.error = Some(org_failure_text(&e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_outgoing(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let api = self.inbox_api.clone();
        let target_id = id.clone();
        let task = self.runtime.spawn(async move { api.org_invite_cancel(&target_id).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(_) => {
                        this.outgoing.retain(|i| i.id != id);
                        this.sync_from_hangar(cx);
                    }
                    Err(e) => this.error = Some(org_failure_text(&e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_respond_pair(&mut self, invite: OrgSessionInvite, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if self.sessions.is_empty() { PairMode::NewSession } else { PairMode::Existing };
        let chosen = (!self.sessions.is_empty()).then_some(0);
        let new_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_inbox_new_name_placeholder", &[])));
        let new_cwd = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_inbox_new_cwd_placeholder", &[])));
        self.error = None;
        self.responding = Some(PairRespondState {
            invite,
            mode,
            chosen,
            level: PairLevel::View,
            new_name,
            new_cwd,
        });
        cx.notify();
    }

    fn confirm_respond_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(state) = self.responding.as_ref() else { return };
        let invite_id = state.invite.id.clone();
        let level = state.level;
        let inbox_api = self.inbox_api.clone();
        let active_key = self.active_key.clone();

        enum Plan {
            ActiveExisting(String),
            RemoteExisting(Api, String),
            ActiveNew(AcceptPairNewSession),
        }

        let plan = match state.mode {
            PairMode::Existing => {
                let Some(choice) = state.chosen.and_then(|i| self.sessions.get(i)).cloned() else {
                    self.error = Some(tr("par_escolha_sessao"));
                    cx.notify();
                    return;
                };
                if choice.server_key == active_key {
                    Plan::ActiveExisting(choice.session_name)
                } else {
                    let remote_api = self
                        .hangar
                        .read_with(cx, |h, _| h.machine_api(&choice.server_key))
                        .ok()
                        .flatten();
                    let Some(target_api) = remote_api else {
                        self.error = Some(tr("connection_failed"));
                        cx.notify();
                        return;
                    };
                    Plan::RemoteExisting(target_api, choice.session_name)
                }
            }
            PairMode::NewSession => {
                let name = state.new_name.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    self.error = Some(tr_shared("company_inbox_new_name_placeholder", &[]));
                    cx.notify();
                    return;
                }
                let cwd_raw = state.new_cwd.read(cx).value().trim().to_owned();
                let cwd = (!cwd_raw.is_empty()).then_some(cwd_raw);
                Plan::ActiveNew(AcceptPairNewSession { name, cwd })
            }
        };

        self.busy = true;
        self.error = None;
        let req_invite_id = invite_id.clone();
        let task = self.runtime.spawn(async move {
            match plan {
                Plan::ActiveExisting(session) => {
                    inbox_api
                        .org_accept_pair(&req_invite_id, Some(&session), None, level)
                        .await
                        .map_err(|e| org_failure_text(&e))?;
                }
                Plan::ActiveNew(new_session) => {
                    inbox_api
                        .org_accept_pair(&req_invite_id, None, Some(new_session), level)
                        .await
                        .map_err(|e| org_failure_text(&e))?;
                }
                Plan::RemoteExisting(target_api, session) => {
                    // Máquina destino diferente: busca o link na máquina com Connect, aceita na destino e finaliza.
                    let link_resp = inbox_api.org_invite_link(&req_invite_id).await.map_err(|e| org_failure_text(&e))?;
                    target_api
                        .accept_pair(&session, &link_resp.link, level)
                        .await
                        .map_err(|e| match e {
                            crate::api::ShareFailure::Other(f) => org_failure_text(&f),
                            crate::api::ShareFailure::NeedsRust => tr_shared("share_create_needs_rust", &[]),
                            crate::api::ShareFailure::Blocked(_) => tr_shared("compartilhar_pre_requisito", &[]),
                            crate::api::ShareFailure::Unreachable { detail, .. } => detail,
                        })?;
                    let _ = inbox_api.org_invite_complete(&req_invite_id).await;
                }
            }
            Ok::<_, String>(())
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(tr("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(()) => {
                        this.incoming.retain(|i| i.id != invite_id);
                        this.responding = None;
                        this.sync_from_hangar(cx);
                        window.close_all_dialogs(cx);
                        window.push_notification(Notification::info(tr_shared("company_inbox_accepted_pair", &[])), cx);
                    }
                    Err(msg) => {
                        this.error = Some(msg);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for CompanyInboxDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().flex().flex_col().gap_3();
        if let Some(err) = self.error.clone() {
            root = root.child(
                div()
                    .id("company-inbox-error")
                    .role(Role::Alert)
                    .p_2()
                    .rounded_md()
                    .bg(theme::inset())
                    .text_sm()
                    .text_color(theme::danger())
                    .whitespace_normal()
                    .child(err),
            );
        }

        if let Some(state) = self.responding.as_ref() {
            let invite = state.invite.clone();
            let mode = state.mode;
            let chosen = state.chosen;
            let level = state.level;
            let new_name = state.new_name.clone();
            let new_cwd = state.new_cwd.clone();
            let group = chosen.and_then(|i| self.sessions.get(i)).map(|s| s.group.clone()).unwrap_or_default();
            let org_title = invite.org_name.as_deref().unwrap_or(&invite.org_slug);

            let mut panel = div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("company_inbox_accept_title", &[])))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(tr_shared("company_inbox_from", &[("who", &invite.from_label()), ("org", org_title)])),
                )
                .when_some(invite.note.clone().filter(|n| !n.trim().is_empty()), |el, note| {
                    el.child(div().p_2().rounded_md().bg(theme::inset()).text_xs().whitespace_normal().child(note))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("company-pair-mode-existing")
                                .small()
                                .when(mode == PairMode::Existing, |b| b.primary())
                                .label(tr_shared("company_inbox_pick_existing", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(r) = d.responding.as_mut() {
                                        r.mode = PairMode::Existing;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("company-pair-mode-new")
                                .small()
                                .when(mode == PairMode::NewSession, |b| b.primary())
                                .label(tr_shared("company_inbox_open_new", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(r) = d.responding.as_mut() {
                                        r.mode = PairMode::NewSession;
                                    }
                                    cx.notify();
                                })),
                        ),
                );

            match mode {
                PairMode::Existing => {
                    if self.sessions.is_empty() {
                        panel = panel.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_inbox_no_sessions", &[])));
                    } else {
                        let multi = self.multi_machine;
                        panel = panel.child(div().id("company-pair-sessions").flex().flex_col().gap_1().max_h(px(160.)).overflow_y_scroll().children(
                            self.sessions.iter().enumerate().map(|(i, s)| {
                                let picked = chosen == Some(i);
                                Button::new(("company-pair-session", i))
                                    .small()
                                    .when(picked, |b| b.primary())
                                    .label(s.display(multi))
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        if let Some(r) = d.responding.as_mut() {
                                            r.chosen = Some(i);
                                        }
                                        cx.notify();
                                    }))
                            }),
                        ));
                    }
                }
                PairMode::NewSession => {
                    panel = panel
                        .child(Input::new(&new_name).disabled(self.busy))
                        .child(Input::new(&new_cwd).disabled(self.busy));
                }
            }

            panel = panel
                .child(level_choice(
                    "company-inbox-pair-level",
                    tr_shared("pair_level_title", &[]),
                    &group,
                    Some(level),
                    self.busy,
                    |d: &mut CompanyInboxDialog, lv, cx| {
                        if let Some(r) = d.responding.as_mut() {
                            r.level = lv;
                        }
                        cx.notify();
                    },
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("company-pair-back")
                                .ghost()
                                .small()
                                .label(tr_shared("comum_voltar", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, _, cx| {
                                    d.responding = None;
                                    d.error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("company-pair-confirm")
                                .primary()
                                .small()
                                .label(tr_shared(if self.busy { "company_inbox_working" } else { "company_inbox_confirm_pair" }, &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, window, cx| d.confirm_respond_pair(window, cx))),
                        ),
                );
            return root.child(panel);
        }

        if self.incoming.is_empty() {
            root = root.child(div().text_sm().text_color(theme::muted()).child(tr_shared("company_inbox_empty", &[])));
        } else {
            root = root.children(self.incoming.iter().enumerate().map(|(i, inv)| {
                let is_pair = inv.kind == "pair";
                let kind_label = tr_shared(if is_pair { "company_inbox_kind_pair" } else { "company_inbox_kind_share" }, &[]);
                let org_title = inv.org_name.as_deref().unwrap_or(&inv.org_slug);
                let inv_accept = inv.clone();
                let id_decline = inv.id.clone();
                let level_badge = inv.level.as_deref().map(|lv| {
                    let pl = if lv == "full" { PairLevel::Full } else { PairLevel::View };
                    level_label(pl)
                });
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(kind_label))
                            .when_some(level_badge, |el, lb| el.child(div().text_xs().text_color(theme::muted()).child(lb))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(tr_shared("company_inbox_from", &[("who", &inv.from_label()), ("org", org_title)])),
                    )
                    .when(!inv.session_name.trim().is_empty(), |el| {
                        el.child(div().font_family(theme::MONO).text_xs().child(inv.session_name.clone()))
                    })
                    .when_some(inv.note.clone().filter(|s| !s.trim().is_empty()), |el, n| {
                        el.child(div().text_xs().whitespace_normal().child(n))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .pt_1()
                            .child(
                                Button::new(("company-inbox-accept", i))
                                    .primary()
                                    .small()
                                    .label(tr_shared(if is_pair { "company_inbox_respond_pair" } else { "company_inbox_open_share" }, &[]))
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |d, _, window, cx| {
                                        if is_pair {
                                            d.start_respond_pair(inv_accept.clone(), window, cx);
                                        } else {
                                            d.accept_share(inv_accept.clone(), window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new(("company-inbox-decline", i))
                                    .ghost()
                                    .small()
                                    .label(tr_shared("company_inbox_decline", &[]))
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |d, _, _, cx| d.decline(id_decline.clone(), cx))),
                            ),
                    )
            }));
        }

        if !self.outgoing.is_empty() {
            root = root
                .child(chrome::section_label(tr_shared("company_inbox_pending_sent", &[])))
                .children(self.outgoing.iter().enumerate().map(|(i, inv)| {
                    let id_cancel = inv.id.clone();
                    let kind_label = tr_shared(if inv.kind == "pair" { "company_inbox_kind_pair" } else { "company_inbox_kind_share" }, &[]);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .truncate()
                                .child(format!("{} → {} ({})", kind_label, inv.to_label(), inv.session_name)),
                        )
                        .child(
                            Button::new(("company-inbox-cancel", i))
                                .ghost()
                                .xsmall()
                                .label(tr_shared("company_share_cancel_btn", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |d, _, _, cx| d.cancel_outgoing(id_cancel.clone(), cx))),
                        )
                }));
        }

        root
    }
}

impl Hangar {
    /// Inicia (ou reinicia ao trocar de servidor) o polling discreto da caixa de entrada de convites da empresa.
    pub(in crate::app) fn ensure_company_inbox_poll(&mut self, cx: &mut Context<Self>) {
        if self.company_inbox.poll.is_some() && self.company_inbox.poll_connection == self.connection {
            return;
        }
        self.company_inbox.poll_connection = self.connection;
        if self.api.is_none() || self.active_invite() {
            self.company_inbox.incoming.clear();
            self.company_inbox.outgoing.clear();
            self.company_inbox.poll = None;
            return;
        }
        self.refresh_company_inbox(cx);
        let conn = self.connection;
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.connection != conn || this.api.is_none() || this.active_invite() {
                            return false;
                        }
                        this.refresh_company_inbox(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        });
        self.company_inbox.poll = Some(task);
    }

    pub(in crate::app) fn refresh_company_inbox(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let conn = self.connection;
        let task = self.runtime.spawn(async move { api.org_session_invites().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.ok();
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn {
                    return;
                }
                match result {
                    Some(Ok(OrgInvitesInbox { received: incoming, sent: outgoing })) => {
                        let changed = this.company_inbox.incoming != incoming || this.company_inbox.outgoing != outgoing;
                        this.company_inbox.incoming = incoming;
                        this.company_inbox.outgoing = outgoing;
                        if changed {
                            cx.notify();
                        }
                    }
                    Some(Err(err)) if matches!(err.code.as_deref(), Some("connect_not_linked" | "connect_not_running" | "connect_unlinked")) => {
                        if !this.company_inbox.incoming.is_empty() || !this.company_inbox.outgoing.is_empty() {
                            this.company_inbox.incoming.clear();
                            this.company_inbox.outgoing.clear();
                            cx.notify();
                        }
                    }
                    // Erro transitório não abre banner nem derruba o app.
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Botão de convites pendentes da Empresa: aparece na barra lateral cheia, no trilho recolhido e no modo Abas.
    pub(super) fn render_company_invite_chips(&self, rail: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.company_inbox.incoming.len();
        if count == 0 {
            return Vec::new();
        }
        let tip = tr_shared("company_inbox_badge", &[("n", &count.to_string())]);
        let button = Button::new(if rail { "company-inbox-rail" } else { "company-inbox-chip" })
            .xsmall()
            .primary()
            .flex_shrink_0()
            .icon(IconName::Users);
        let button = if rail {
            button.label(count.to_string()).tooltip(tip.clone()).accessibility_label(tip)
        } else {
            button.label(tip)
        };
        vec![
            button
                .on_click(cx.listener(|this, _, window, cx| this.open_company_inbox_dialog(window, cx)))
                .into_any_element(),
        ]
    }

    fn open_company_inbox_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inbox_api) = self.api.clone() else { return };
        let active_key = self.active_key();
        let active_label = self.server_label(cx);
        let mut sessions: Vec<OpenSessionChoice> = self
            .sessions
            .iter()
            .filter(|s| s.state != "dead" && !s.orq())
            .map(|s| {
                let target = super::sidebar::Target::new(&active_key, &s.name);
                OpenSessionChoice {
                    server_key: active_key.clone(),
                    machine_label: active_label.clone(),
                    session_name: s.name.clone(),
                    group: self.local_group(&target),
                }
            })
            .collect();

        let mut machine_count = 1usize;
        for entry in self.servers.iter().filter(|s| !s.disabled && !s.invite) {
            let key = servers::norm(&entry.address);
            if key == active_key {
                continue;
            }
            if let Some(list) = self.remote.get(&key) {
                machine_count += 1;
                for s in list.sessions.iter().filter(|s| s.state != "dead" && !s.orq()) {
                    let target = super::sidebar::Target::new(&key, &s.name);
                    sessions.push(OpenSessionChoice {
                        server_key: key.clone(),
                        machine_label: entry.label.clone(),
                        session_name: s.name.clone(),
                        group: self.local_group(&target),
                    });
                }
            }
        }

        let hangar = cx.entity().downgrade();
        let incoming = self.company_inbox.incoming.clone();
        let outgoing = self.company_inbox.outgoing.clone();
        let runtime = self.runtime.handle().clone();
        let dialog = cx.new(|_| CompanyInboxDialog {
            hangar,
            inbox_api,
            active_key,
            runtime,
            incoming,
            outgoing,
            sessions,
            multi_machine: machine_count > 1,
            responding: None,
            busy: false,
            error: None,
        });
        let title = tr_shared("company_inbox_title", &[]);
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).w(px(540.)).title(title.clone()).child(dialog.clone()));
    }
}
