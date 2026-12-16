use super::*;

pub(super) struct Editor {
    id: Option<String>,
    revision: u64,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    rationale: Entity<TextareaState>,
    applies: Entity<TextareaState>,
}

impl Editor {
    pub(super) fn remote(&self) -> bool {
        self.id.is_some()
    }
    pub(super) fn authorized(
        &self,
        previous: Option<&Registry>,
        current: Option<&Registry>,
        preview: bool,
    ) -> bool {
        let (Some(previous), Some(current), Some(id)) = (previous, current, &self.id) else {
            return false;
        };
        if previous.project != current.project
            || previous.org != current.org
            || previous.account != current.account
            || !current.can_publish()
        {
            return false;
        }
        if let Some(item) = current.decisions.iter().find(|item| &item.id == id) {
            return item.revision == self.revision && item.can_revise;
        }
        // A prévia retorna a primeira página, mesmo para decisões das páginas seguintes.
        preview
            && current.preview.as_ref().is_some_and(|p| {
                p.draft.id.as_ref() == Some(id) && p.draft.expected_revision == self.revision
            })
    }

    fn read(&self, cx: &App) -> Draft {
        Draft {
            id: self.id.clone(),
            expected_revision: self.revision,
            content: Content {
                title: self.title.read(cx).value().trim().to_owned(),
                body: self.body.read(cx).value().trim().to_owned(),
                rationale: self.rationale.read(cx).value().trim().to_owned(),
                applies_to: self.applies.read(cx).value().trim().to_owned(),
            },
        }
    }
}

impl Panel {
    pub(super) fn edit(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let content = draft.content;
        self.editor = Some(Editor {
            id: draft.id,
            revision: draft.expected_revision,
            title: cx.new(|cx| InputState::new(window, cx).default_value(content.title)),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .default_value(content.body)
            }),
            rationale: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .default_value(content.rationale)
            }),
            applies: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .default_value(content.applies_to)
            }),
        });
        self.error = None;
        self.notice = None;
        self.selected = None;
        cx.notify();
    }

    pub(super) fn form(&self, editor: &Editor, data: &Status, cx: &mut Context<Self>) -> Div {
        let mut form = column()
            .when(editor.remote(), |el| {
                el.child(muted(t("memory_team_deadline")))
            })
            .child(muted(t("memory_team_policy")))
            .child(t("memory_team_subject"))
            .child(
                Input::new(&editor.title)
                    .disabled(self.busy)
                    .aria_label(t("memory_team_subject")),
            );
        for (label, field) in [
            ("memory_team_body", &editor.body),
            ("memory_team_rationale", &editor.rationale),
            ("memory_team_applies", &editor.applies),
        ] {
            form = form.child(t(label)).child(
                Textarea::new(field)
                    .disabled(self.busy)
                    .aria_label(t(label)),
            );
        }
        let mut buttons = row().child(self.button(
            "team-cancel-edit",
            t("memory_beta_cancel"),
            cx,
            |this, _, cx| {
                this.editor = None;
                this.error = None;
                cx.notify();
            },
        ));
        if !editor.remote() {
            buttons = buttons.child(self.button(
                "team-save",
                t("memory_team_save"),
                cx,
                |this, window, cx| {
                    let Some(editor) = this.editor.as_ref() else {
                        return;
                    };
                    let command = json!({"op":"draft","draft":editor.read(cx)});
                    if this.status.as_ref().is_some_and(|s| s.draft.is_some()) {
                        this.review("memory_team_save", t("memory_team_replace"), command, cx);
                    } else {
                        this.send(command, window, cx)
                    }
                },
            ));
        }
        if data.registry.as_ref().is_some_and(Registry::can_publish) {
            buttons = buttons.child(
                self.button(
                    "team-preview",
                    t("memory_team_preview"),
                    cx,
                    |this, window, cx| {
                        let Some(editor) = this.editor.as_ref() else {
                            return;
                        };
                        let draft = editor.read(cx);
                        if draft.content.title.is_empty()
                            || draft.content.body.is_empty()
                            || draft.content.rationale.is_empty()
                        {
                            this.error = Some(t("memory_team_required"));
                            cx.notify();
                            return;
                        }
                        this.send(json!({"op":"preview","draft":draft}), window, cx);
                    },
                )
                .primary(),
            );
        }
        form.child(buttons)
    }

    pub(super) fn preview(
        &self,
        registry: &Registry,
        preview: &Preview,
        cx: &mut Context<Self>,
    ) -> Div {
        let allowed =
            registry.can_publish() && !preview.token.is_empty() && !registry.audience.is_empty();
        column()
            .child(t("memory_team_review"))
            .child(muted(t("memory_team_private")))
            .child(t("memory_team_audience"))
            .child(muted(
                registry
                    .audience
                    .iter()
                    .map(|member| account_role(&member.account, &member.role))
                    .collect::<Vec<_>>()
                    .join(" · "),
            ))
            .child(preview.draft.content.display())
            .child(
                row()
                    .child(self.button(
                        "team-cancel-preview",
                        t("memory_beta_cancel"),
                        cx,
                        |this, _, cx| {
                            if let Some(registry) =
                                this.status.as_mut().and_then(|s| s.registry.as_mut())
                            {
                                registry.preview = None
                            }
                            cx.notify();
                        },
                    ))
                    .child(
                        self.action(
                            "team-publish",
                            t("memory_team_publish"),
                            json!({"op":"publish","token":preview.token,"draft":preview.draft}),
                            cx,
                        )
                        .primary()
                        .disabled(self.busy || !allowed),
                    ),
            )
    }
}

impl Content {
    pub(super) fn display(&self) -> Div {
        column()
            .whitespace_normal()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .child(self.body.clone())
            .child(muted(t("memory_team_rationale")))
            .child(self.rationale.clone())
            .when(!self.applies_to.is_empty(), |el| {
                el.child(muted(t("memory_team_applies")))
                    .child(self.applies_to.clone())
            })
    }
}
