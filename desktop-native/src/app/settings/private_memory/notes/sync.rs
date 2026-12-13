use super::*;

#[derive(Deserialize)]
pub(super) struct Status {
    machine: String,
    peers: Vec<String>,
    hosting: bool,
    notes: u64,
    head: u64,
    links: Vec<Link>,
    conflicts: Vec<Conflict>,
    preview: Option<Preview>,
}

#[derive(Deserialize)]
struct Link {
    peer: String,
    card: String,
    fingerprint: String,
    approved: bool,
    paused: bool,
    blocked: Option<String>,
    relay: Option<String>,
    confirmed: u64,
    deposited: u64,
    pending: u64,
    received: u64,
    problem: Option<String>,
}

#[derive(Deserialize)]
struct Preview {
    machine: String,
    scope: String,
    fingerprint: String,
}

#[derive(Deserialize)]
struct Conflict {
    id: String,
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    hash: String,
    title: String,
    body: String,
    kind: String,
    validity: String,
    pinned: bool,
    evidence: Option<String>,
    updated_at: String,
}

#[derive(Default)]
pub(super) struct Panel {
    status: Option<Status>,
    fields: HashMap<String, Entity<InputState>>,
    notice: Option<String>,
    review: Option<Review>,
    pending: Value,
}

struct Review {
    summary: String,
    label: &'static str,
    command: Value,
}

impl Link {
    fn command(&self, op: &str) -> Value {
        json!({"op":op,"peer":self.peer,"local_card":self.card})
    }

    fn problem(&self) -> Option<String> {
        if let Some(blocked) = &self.blocked {
            return Some(t(if blocked == "capture" {
                "memory_sync_capture"
            } else {
                "memory_sync_peer"
            }));
        }
        Some(t(match self.problem.as_deref()? {
            "offline" => "memory_sync_offline",
            "relay" => "memory_sync_relay_error",
            "gap" => "memory_sync_gap",
            "key" => "memory_sync_key",
            "storage" => "memory_sync_storage",
            _ => "memory_sync_failure",
        }))
    }
}

impl Notebook {
    pub(super) fn sync_row(&self, cx: &mut Context<Self>) -> Div {
        let manage =
            self.button("memory-sync", "memory_sync_manage")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.send_sync(json!({"op":"status"}), window, cx)
                }));
        let row = setting_row_plain(
            false,
            t("memory_sync_title"),
            div().child(t("memory_sync_intro")),
            true,
            manage.into_any_element(),
        );
        let target = self
            .news
            .as_ref()
            .filter(|target| target.note.anchor == crate::tour::anchors::MEMORY_SYNC);
        let row = row.relative().when_some(target, |el, target| {
            el.child(reveal_here(target.scroll.clone(), Rc::new(Cell::new(true))))
        });
        div().child(popup::anchor(row, crate::tour::anchors::MEMORY_SYNC))
    }

    pub(super) fn sync_view(&self, panel: &Panel, cx: &mut Context<Self>) -> Div {
        let mut view = div()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .child(
                actions()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t("memory_sync_title")),
                    )
                    .child(self.action(
                        "refresh",
                        t("memory_beta_reload"),
                        json!({"op":"status"}),
                        cx,
                    ))
                    .child(
                        self.button("sync-back", "memory_beta_back")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sync = None;
                                this.reload(window, cx);
                            })),
                    ),
            )
            .when_some(panel.notice.clone(), |el, msg| el.child(muted(msg)));
        let Some(status) = &panel.status else {
            return view;
        };
        if status.machine.is_empty() {
            view = view.child(muted(t("memory_sync_missing")));
        } else {
            view = view.child(muted(tr_shared(
                "memory_sync_local",
                &[
                    ("machine", &status.machine),
                    ("notes", &status.notes.to_string()),
                    ("head", &status.head.to_string()),
                ],
            )));
        }
        if let Some(review) = &panel.review {
            let confirm = self.action("confirm", t(review.label), review.command.clone(), cx);
            let confirm = if matches!(review.command["op"].as_str(), Some("revoke" | "host")) {
                confirm.danger()
            } else {
                confirm.primary()
            };
            return view
                .child(div().whitespace_normal().child(review.summary.clone()))
                .child(
                    actions()
                        .child(self.button("sync-cancel", "memory_beta_cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(sync) = &mut this.sync {
                                    sync.review = None;
                                }
                                cx.notify();
                            }),
                        ))
                        .child(confirm),
                );
        }
        for conflict in &status.conflicts {
            view = view.child(muted(t("memory_sync_conflict")));
            for choice in &conflict.choices {
                let id = format!("sync-choice-{}-{}", conflict.id, choice.hash);
                let version = format!(
                    "{} · {}",
                    choice.updated_at,
                    choice.hash.get(..8).unwrap_or(&choice.hash)
                );
                let metadata = note_label(&choice.kind, &choice.validity, choice.pinned, &version);
                let source = note_source(choice.evidence.as_deref());
                let warning = format!(
                    "{}\n{metadata}\n{source}",
                    tr_shared("memory_sync_resolving", &[("title", &choice.title)])
                );
                view = view
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(choice.title.clone()),
                    )
                    .child(muted(metadata))
                    .child(muted(source))
                    .child(markdown_block(id.clone(), choice.body.clone()))
                    .child(self.review_action(
                        id,
                        "memory_sync_choose",
                        warning,
                        json!({"op":"resolve","id":conflict.id,"hash":choice.hash}),
                        cx,
                    ));
            }
        }
        if status.links.is_empty() {
            view = view.child(muted(t("memory_sync_empty")));
        }
        for link in &status.links {
            view = view.child(self.link_panel(link, status, panel, cx));
        }
        if status.machine.is_empty() && !status.hosting {
            return view;
        }
        let mut offers = actions();
        for peer in &status.peers {
            if !status.machine.is_empty()
                && peer != &status.machine
                && !status.links.iter().any(|l| &l.peer == peer)
            {
                offers = offers.child(self.action(
                    format!("offer-{peer}"),
                    tr_shared("memory_sync_add", &[("peer", peer)]),
                    json!({"op":"offer","peer":peer}),
                    cx,
                ));
            }
        }
        let host = if status.hosting {
            self.review_action(
                "disable-host",
                "memory_sync_stop",
                t("memory_sync_stop_warning"),
                json!({"op":"host","enabled":false}),
                cx,
            )
        } else {
            self.action(
                "enable-host",
                t("memory_sync_enable"),
                json!({"op":"host","enabled":true}),
                cx,
            )
        };
        view.when(status.peers.is_empty(), |el| {
            el.child(muted(t("memory_sync_peers")))
        })
        .child(offers)
        .child(setting_row_plain(
            false,
            t("memory_sync_host"),
            div().child(t("memory_sync_host_details")),
            true,
            host.into_any_element(),
        ))
    }

    pub(super) fn received_sync(
        &mut self,
        mut status: Status,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.sync else { return };
        let command = std::mem::take(&mut panel.pending);
        panel.fields.retain(|card, _| {
            status
                .links
                .iter()
                .any(|link| &link.card == card && !link.approved)
        });
        for link in status.links.iter().filter(|link| !link.approved) {
            panel
                .fields
                .entry(link.card.clone())
                .or_insert_with(|| cx.new(|cx| InputState::new(window, cx)));
        }
        if command["op"] == "inspect" {
            if let Some(preview) = status.preview.take()
                && let Some(link) = status
                    .links
                    .iter()
                    .find(|l| l.peer == preview.machine && command["peer"] == l.peer && !l.approved)
            {
                let mut approve = link.command("approve");
                approve["card"] = command["card"].clone();
                let remote = tr_shared(
                    "memory_sync_preview",
                    &[
                        ("machine", &preview.machine),
                        ("scope", preview.scope.get(..8).unwrap_or(&preview.scope)),
                        ("fingerprint", &preview.fingerprint),
                    ],
                );
                panel.review = Some(Review {
                    summary: format!("{remote}\n\n{}", t("memory_sync_consent")),
                    label: "memory_sync_approve",
                    command: approve,
                });
            } else {
                self.error = Some(t("memory_sync_invalid"));
            }
        } else if command["op"] == "retry" {
            panel.notice = Some(t("memory_sync_queued"));
        }
        panel.status = Some(status);
    }

    pub(super) fn sync_failure(&mut self, error: &Failure) {
        let key = match error.code.as_deref() {
            Some("memory_invalid") => "memory_sync_invalid",
            Some("memory_unavailable") => "memory_sync_key",
            Some("memory_private") => {
                self.fail("memory_sync_private");
                return;
            }
            _ => "memory_sync_failure",
        };
        self.sync = Some(Panel::default());
        self.error = Some(t(key));
    }

    fn link_panel(
        &self,
        link: &Link,
        status: &Status,
        panel: &Panel,
        cx: &mut Context<Self>,
    ) -> Div {
        let peer = &link.peer;
        let state = if !link.approved {
            "memory_sync_waiting"
        } else if link.paused {
            "memory_sync_paused"
        } else {
            "memory_sync_active"
        };
        let mut group = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                actions()
                    .child(div().font_weight(FontWeight::MEDIUM).child(peer.clone()))
                    .child(muted(t(state)))
                    .child(self.review_action(
                        format!("revoke-{peer}"),
                        "memory_sync_revoke",
                        tr_shared("memory_sync_revoking", &[("peer", peer)]),
                        link.command("revoke"),
                        cx,
                    )),
            )
            .when_some(link.problem(), |el, msg| {
                el.child(
                    div()
                        .whitespace_normal()
                        .text_color(theme::danger_text())
                        .child(msg),
                )
            });
        let card = link.card.clone();
        let copy = Button::new(SharedString::from(format!("sync-copy-{peer}")))
            .small()
            .outline()
            .label(t("memory_sync_copy"))
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(card.clone()));
                if let Some(sync) = &mut this.sync {
                    sync.notice = Some(t("memory_sync_copied"));
                }
                cx.notify();
            }));
        group = group.child(
            actions()
                .child(muted(tr_shared(
                    "memory_sync_code",
                    &[("fingerprint", &link.fingerprint)],
                )))
                .child(copy),
        );
        if link.approved {
            let mut pause = link.command("pause");
            pause["paused"] = json!(!link.paused);
            let label = if link.paused {
                "memory_sync_resume"
            } else {
                "memory_sync_pause"
            };
            let mut buttons =
                actions().child(self.action(format!("pause-{peer}"), t(label), pause, cx));
            let can_retry = !link.paused && link.blocked.is_none();
            if can_retry {
                buttons = buttons.child(self.action(
                    format!("retry-{peer}"),
                    t("memory_sync_retry"),
                    link.command("retry"),
                    cx,
                ));
            }
            group = group
                .child(muted(tr_shared(
                    "memory_sync_progress",
                    &[
                        ("confirmed", &link.confirmed.to_string()),
                        ("pending", &link.pending.to_string()),
                    ],
                )))
                .child(muted(tr_shared(
                    "memory_sync_delivery",
                    &[
                        ("deposited", &link.deposited.to_string()),
                        ("received", &link.received.to_string()),
                    ],
                )))
                .when(link.pending > 0, |el| {
                    el.child(muted(t("memory_sync_stale")))
                })
                .child(buttons)
                .when(can_retry, |el| el.child(muted(t("memory_sync_retry_hint"))));
            let other: Vec<_> = status
                .peers
                .iter()
                .filter(|id| *id != peer && *id != &status.machine)
                .collect();
            if !other.is_empty() || link.relay.is_some() {
                let mut choices = actions();
                for (index, relay) in std::iter::once(None)
                    .chain(other.into_iter().map(Some))
                    .enumerate()
                {
                    let mut command = link.command("relay");
                    command["relay"] = json!(relay);
                    let selected = relay == link.relay.as_ref();
                    let label = relay.cloned().unwrap_or_else(|| t("memory_sync_direct"));
                    let button = self.action(format!("relay-{peer}-{index}"), label, command, cx);
                    choices = choices.child(if selected {
                        button.primary().disabled(true)
                    } else {
                        button
                    });
                }
                group = group
                    .child(t("memory_sync_relay"))
                    .child(muted(t("memory_sync_route")))
                    .child(choices);
            }
        } else if let Some(input) = panel.fields.get(&link.card) {
            let field = input.clone();
            let hint = tr_shared("memory_sync_paste", &[("peer", peer)]);
            let machine = peer.clone();
            let inspect = Button::new(SharedString::from(format!("sync-inspect-{peer}")))
                .small()
                .outline()
                .label(t("memory_sync_inspect"))
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let card = field.read(cx).value().trim().to_owned();
                    if card.is_empty() || card.len() > 2048 {
                        this.error = Some(t("memory_sync_invalid"));
                        cx.notify();
                        return;
                    }
                    this.send_sync(
                        json!({"op":"inspect","peer":machine,"card":card}),
                        window,
                        cx,
                    );
                }));
            group = group
                .child(muted(t("memory_sync_instructions")))
                .child(muted(hint.clone()))
                .child(
                    actions()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(input).aria_label(hint).disabled(self.busy)),
                        )
                        .child(inspect),
                );
        }
        group
    }

    fn action(
        &self,
        id: impl AsRef<str>,
        label: String,
        command: Value,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(format!("memory-sync-{}", id.as_ref())))
            .small()
            .outline()
            .label(label)
            .disabled(self.busy)
            .on_click(
                cx.listener(move |this, _, window, cx| this.send_sync(command.clone(), window, cx)),
            )
    }

    fn review_action(
        &self,
        id: impl AsRef<str>,
        label: &'static str,
        summary: String,
        command: Value,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(format!("memory-sync-{}", id.as_ref())))
            .small()
            .outline()
            .label(t(label))
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(panel) = &mut this.sync {
                    panel.review = Some(Review {
                        summary: summary.clone(),
                        label,
                        command: command.clone(),
                    });
                    panel.notice = None;
                    this.error = None;
                }
                cx.notify();
            }))
    }

    fn send_sync(&mut self, command: Value, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.sync.get_or_insert_with(Panel::default);
        panel.pending = command.clone();
        panel.notice = None;
        panel.review = None;
        self.request(json!({"action":"sync","command":command}), window, cx);
    }
}

fn actions() -> Div {
    div().flex().flex_wrap().gap_2().items_center()
}
