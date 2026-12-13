use super::*;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = row()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("memory_team_title")),
            )
            .child(self.action(
                "team-refresh",
                t("memory_beta_reload"),
                if self.editor.as_ref().is_some_and(form::Editor::remote)
                    && (self.before.is_some() || !self.search.is_empty())
                {
                    json!({"op":"search","query":self.search,"before":self.before})
                } else {
                    json!({"op":"status"})
                },
                cx,
            ))
            .child(
                self.button("team-back", t("memory_beta_back"), cx, |this, _, cx| {
                    let _ = this.parent.update(cx, |owner, cx| {
                        owner.team = None;
                        cx.notify();
                    });
                }),
            );
        let mut page = column()
            .child(header)
            .when(self.busy, |el| el.child(muted(tr("loading"))))
            .when_some(self.error.clone(), |el, msg| {
                el.child(
                    div()
                        .whitespace_normal()
                        .text_color(theme::danger_text())
                        .child(msg),
                )
            })
            .when_some(self.notice.clone(), |el, msg| el.child(muted(msg)));
        let Some(data) = &self.status else {
            return page;
        };
        if let Some(binding) = &data.binding {
            page = page.child(muted(tr_shared(
                "memory_team_binding",
                &[
                    ("name", &binding.name),
                    ("org", &binding.org),
                    (
                        "project",
                        binding.project.get(..8).unwrap_or(&binding.project),
                    ),
                ],
            )));
        }
        if let Some(confirm) = &self.confirm {
            return page
                .child(div().whitespace_normal().child(confirm.title.clone()))
                .child(
                    row()
                        .child(self.button(
                            "team-cancel",
                            t("memory_beta_cancel"),
                            cx,
                            |this, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            },
                        ))
                        .child(
                            self.action(
                                "team-confirm",
                                t(confirm.label),
                                confirm.command.clone(),
                                cx,
                            )
                            .primary(),
                        ),
                );
        }
        if let Some(registry) = &data.registry
            && let Some(preview) = &registry.preview
        {
            return page.child(self.preview(registry, preview, cx));
        }
        if !data.online && self.notice.is_none() && self.error.is_none() {
            page = page.child(muted(t("memory_team_offline")));
        }
        if let Some(editor) = &self.editor {
            return page.child(self.form(editor, data, cx));
        }
        if let Some(binding) = &data.binding
            && let Some(registry) = &data.registry
        {
            page = page.child(muted(account_role(&registry.account, &registry.role)));
            if self.access && binding.hosted && registry.role == "admin" {
                return page.child(self.permissions(binding, registry, data, cx));
            }
            if let Some(item) = registry
                .decisions
                .iter()
                .find(|d| Some(&d.id) == self.selected.as_ref())
            {
                return page.child(self.decision(item, cx));
            }
            page = page.child(self.decisions(registry, binding, cx));
        } else if data.binding.is_none() {
            page = page.child(self.setup(data, cx));
        }
        if let Some(draft) = &data.draft {
            let draft = draft.clone();
            page = page.child(muted(t("memory_team_draft"))).child(
                row()
                    .child(draft.content.title.clone())
                    .child(self.button(
                        "team-resume",
                        t("memory_team_resume"),
                        cx,
                        move |this, window, cx| this.edit(draft.clone(), window, cx),
                    ))
                    .child(self.button(
                        "team-discard",
                        t("memory_team_discard"),
                        cx,
                        |this, _, cx| {
                            this.review(
                                "memory_team_discard",
                                t("memory_team_discarding"),
                                json!({"op":"draft","draft":null}),
                                cx,
                            )
                        },
                    )),
            );
        }
        if data.registry.as_ref().is_none_or(Registry::can_publish) {
            page = page.child(row().child(self.button(
                "team-new",
                t("memory_team_new"),
                cx,
                |this, window, cx| this.edit(Draft::default(), window, cx),
            )));
        }
        if data.registry.is_none()
            && self.notice.is_none()
            && data.binding.as_ref().is_some_and(|b| b.hosted)
        {
            page = page.child(row().child(self.button(
                "team-recover",
                t("memory_team_recover"),
                cx,
                |this, _, cx| {
                    this.review(
                        "memory_team_recover",
                        t("memory_team_recover_hint"),
                        json!({"op":"recover"}),
                        cx,
                    )
                },
            )));
        }
        if data.binding.as_ref().is_some_and(|b| !b.hosted) {
            page = page.child(row().child(self.button(
                "team-leave",
                t("memory_team_leave"),
                cx,
                |this, _, cx| {
                    this.review(
                        "memory_team_leave",
                        t("memory_team_leaving"),
                        json!({"op":"leave"}),
                        cx,
                    )
                },
            )));
        }
        page.child(muted(t("memory_team_private")))
    }
}

impl Panel {
    fn setup(&self, data: &Status, cx: &mut Context<Self>) -> Div {
        let mut view = column().child(muted(t("memory_team_unbound")));
        if !data.online {
            return view;
        }
        if data.organizations.is_empty() {
            view = view.child(muted(t("memory_team_orgs_empty")))
        } else {
            let mut orgs = row().child(muted(t("memory_team_organization")));
            for org in &data.organizations {
                let slug = org.slug.clone();
                orgs = orgs.child(self.button(
                    format!("team-create-{slug}"),
                    format!("{} · {}", t("memory_team_create"), org.name),
                    cx,
                    move |this, _, cx| {
                        let name = this.name.read(cx).value().trim().to_owned();
                        if name.is_empty() || name.len() > 120 {
                            this.error = Some(t("memory_team_invalid"));
                            cx.notify();
                            return;
                        }
                        this.review(
                            "memory_team_create",
                            format!(
                                "{name} · {slug}\n\n{}\n{}",
                                t("memory_team_host"),
                                t("memory_team_connect")
                            ),
                            json!({"op":"create","org":slug,"name":name}),
                            cx,
                        )
                    },
                ));
            }
            view = view
                .child(
                    Input::new(&self.name)
                        .aria_label(t("memory_team_name"))
                        .disabled(self.busy),
                )
                .child(orgs);
        }
        view.child(muted(t("memory_team_trust"))).child(
            row()
                .child(
                    div().min_w_0().flex_1().child(
                        Input::new(&self.card)
                            .aria_label(t("memory_team_card"))
                            .disabled(self.busy),
                    ),
                )
                .child(
                    self.button("team-join", t("memory_team_join"), cx, |this, _, cx| {
                        let card = this.card.read(cx).value().trim().to_owned();
                        if card.is_empty() {
                            this.error = Some(t("memory_team_invalid"));
                            cx.notify();
                            return;
                        }
                        this.review(
                            "memory_team_join",
                            t("memory_team_connect"),
                            json!({"op":"join","card":card}),
                            cx,
                        )
                    }),
                ),
        )
    }

    fn decisions(&self, registry: &Registry, binding: &Binding, cx: &mut Context<Self>) -> Div {
        let bar = row()
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(&self.query)
                        .aria_label(t("memory_team_search"))
                        .disabled(self.busy),
                ),
            )
            .child(self.button(
                "team-search",
                t("memory_beta_search"),
                cx,
                |this, window, cx| {
                    let query = this.query.read(cx).value().trim().to_owned();
                    this.send(json!({"op":"search","query":query}), window, cx)
                },
            ))
            .when(binding.hosted && registry.role == "admin", |el| {
                el.child(
                    self.button("team-access", t("memory_team_access"), cx, |this, _, cx| {
                        this.access = true;
                        cx.notify();
                    }),
                )
            });
        let mut view = column()
            .child(bar)
            .when(registry.decisions.is_empty(), |el| {
                el.child(muted(t("memory_team_empty")))
            });
        for item in &registry.decisions {
            let id = item.id.clone();
            let button = self.button(
                format!("team-view-{id}"),
                t("memory_team_details"),
                cx,
                move |this, _, cx| {
                    this.selected = Some(id.clone());
                    cx.notify();
                },
            );
            view = view.child(setting_row_plain(
                false,
                item.content.title.clone(),
                div().child(item.metadata()),
                true,
                button.into_any_element(),
            ));
        }
        view.when_some(registry.next_before, |el, before| {
            el.child(self.action(
                "team-next",
                t("memory_team_next"),
                json!({"op":"search","query":self.search,"before":before}),
                cx,
            ))
        })
    }

    fn decision(&self, item: &Decision, cx: &mut Context<Self>) -> Div {
        let mut bar = row().child(self.back_to_list(cx));
        if item.can_revise {
            let revision = (item.id.clone(), item.revision);
            let withdraw = json!({"op":"withdraw","id":item.id,"expected_revision":item.revision});
            let warning = tr_shared("memory_team_withdrawing", &[("title", &item.content.title)]);
            bar = bar
                .child(self.button(
                    "team-edit",
                    t("memory_team_edit"),
                    cx,
                    move |this, window, cx| {
                        this.request(
                            json!({"op":"search","query":this.search,"before":this.before}),
                            Some(revision.clone()),
                            window,
                            cx,
                        )
                    },
                ))
                .child(self.button(
                    "team-withdraw",
                    t("memory_team_withdraw"),
                    cx,
                    move |this, _, cx| {
                        this.review(
                            "memory_team_withdraw",
                            warning.clone(),
                            withdraw.clone(),
                            cx,
                        )
                    },
                ));
        }
        column()
            .child(muted(item.metadata()))
            .child(item.content.display())
            .child(bar)
    }

    fn permissions(
        &self,
        binding: &Binding,
        registry: &Registry,
        data: &Status,
        cx: &mut Context<Self>,
    ) -> Div {
        let card = binding.card.clone();
        let mut view = column()
            .child(row().child(self.back_to_list(cx)).child(self.button(
                "team-copy",
                t("memory_team_copy"),
                cx,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(card.clone()));
                    this.notice = Some(t("memory_team_copied"));
                    cx.notify();
                },
            )))
            .child(muted(t("memory_team_access_hint")));
        let mut count = 0;
        for account in data
            .members
            .iter()
            .filter(|account| *account != &registry.account)
        {
            let tag = data
                .membership_tags
                .get(account)
                .filter(|value| !value.is_empty());
            let current = registry
                .audience
                .iter()
                .find(|m| m.account == *account)
                .map(|m| m.role.as_str());
            let mut line = row().child(
                div()
                    .flex_1()
                    .child(account_role(account, current.unwrap_or_default())),
            );
            for role in [None, Some("reader"), Some("publisher")] {
                let label = role_label(role.unwrap_or_default());
                let warning = tr_shared(
                    "memory_team_change_role",
                    &[("account", account), ("role", &label)],
                );
                let cmd = json!({"op":"grant","account":account,"role":role,"membership_tag":tag});
                line = line.child(
                    self.button(
                        format!("team-role-{count}-{}", role.unwrap_or("none")),
                        label,
                        cx,
                        move |this, _, cx| {
                            this.review("memory_team_save_access", warning.clone(), cmd.clone(), cx)
                        },
                    )
                    .disabled(self.busy || tag.is_none() || current == role),
                );
            }
            view = view.child(line);
            count += 1;
        }
        view.when(count == 0, |el| {
            el.child(muted(t("memory_team_empty_members")))
        })
    }

    fn back_to_list(&self, cx: &mut Context<Self>) -> Button {
        self.button("team-to-list", t("memory_team_list"), cx, |this, _, cx| {
            this.access = false;
            this.selected = None;
            cx.notify();
        })
    }
}

impl Decision {
    fn metadata(&self) -> String {
        tr_shared(
            "memory_team_revision",
            &[
                ("revision", &self.revision.to_string()),
                (
                    "date",
                    self.updated_at.get(..10).unwrap_or(&self.updated_at),
                ),
                ("author", &self.author),
                ("editor", &self.editor),
            ],
        )
    }
}
