use super::*;

#[derive(Deserialize)]
pub(super) struct Entry {
    pub(super) id: String,
    title: String,
    body: String,
}

#[derive(Clone, Deserialize)]
pub(super) struct ClaudeSource {
    #[serde(default)]
    pub(super) source_id: String,
    pub(super) folder: String,
    pub(super) label: String,
    #[serde(default)]
    pub(super) account: String,
    pub(super) note_count: usize,
    pub(super) matches_current: bool,
}

#[derive(Default)]
pub(super) struct Transfer {
    pub input: Option<Entity<TextareaState>>,
    pub claude_sources: Option<Vec<ClaudeSource>>,
    pub claude_folder: Option<String>,
    pub preview: Option<(String, Vec<Entry>)>,
    pub selected: HashSet<String>,
    pub batch: Option<String>,
    pub status: Option<String>,
}

impl Notebook {
    pub(super) fn transfer_actions(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                self.button("memory-import-claude", "memory_beta_import_claude")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.transfer.status = None;
                        this.request(json!({"action":"claude_sources"}), window, cx);
                    })),
            )
            .child(
                self.button("memory-import", "memory_beta_import")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.transfer.claude_sources = None;
                        this.transfer.claude_folder = None;
                        this.transfer.preview = None;
                        this.transfer.selected.clear();
                        this.transfer.input = Some(cx.new(|cx| {
                            TextareaState::new(window, cx)
                                .auto_grow(4, 10)
                                .placeholder(t("memory_beta_import_text"))
                        }));
                        this.transfer.status = None;
                        cx.notify();
                    })),
            )
            .child(
                self.button("memory-export", "memory_beta_export")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request(json!({"action":"export"}), window, cx)
                    })),
            );
        if let Some(batch) = self.transfer.batch.clone() {
            row = row.child(
                self.button("memory-undo", "memory_beta_undo")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.request(json!({"action":"undo_import","batch":batch}), window, cx)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when_some(self.paused, |el, paused| {
                el.child(setting_row_plain(
                    false,
                    t("memory_beta_capture"),
                    div().child(t("memory_beta_capture_hint")),
                    true,
                    gpui_kit::component::switch::Switch::new("memory-pause")
                        .checked(paused)
                        .disabled(self.busy)
                        .accessibility_label(t("memory_beta_capture"))
                        .on_click(cx.listener(|this, paused: &bool, window, cx| {
                            this.request(json!({"action":"pause","paused":paused}), window, cx)
                        }))
                        .into_any_element(),
                ))
            })
            .when(self.team_supported, |el| el.child(self.team_row(cx)))
            .when_some(self.semantic.as_ref(), |el, status| {
                el.child(self.semantic_row(status, cx))
            })
            .when(self.sync_supported, |el| el.child(self.sync_row(cx)))
            .child(row)
            .when_some(self.storage_path.as_deref(), |el, path| {
                el.child(muted(tr_shared(
                    "memory_beta_storage_path",
                    &[("path", path)],
                )))
            })
            .when_some(self.transfer.status.clone(), |el, value| {
                el.child(muted(value))
            })
    }

    pub(super) fn import_form(&self, cx: &mut Context<Self>) -> Div {
        let mut form = div().flex().flex_col().gap_3();
        let primary = if let Some((digest, entries)) = &self.transfer.preview {
            if entries.is_empty() {
                form = form.child(muted(t("memory_beta_preview_empty")));
            } else {
                let all_ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
                form = form.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(
                            self.button("memory-select-all", "memory_beta_select_all")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.transfer.selected = all_ids.iter().cloned().collect();
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.button("memory-select-none", "memory_beta_select_none")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transfer.selected.clear();
                                    cx.notify();
                                })),
                        ),
                );
            }
            let compact = entries.len() > 10;
            for entry in entries {
                let id = entry.id.clone();
                form = form.child(
                    Checkbox::new(SharedString::from(format!("memory-entry-{id}")))
                        .label(entry.title.clone())
                        .checked(self.transfer.selected.contains(&id))
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            if *checked {
                                this.transfer.selected.insert(id.clone());
                            } else {
                                this.transfer.selected.remove(&id);
                            }
                            cx.notify();
                        })),
                );
                if compact {
                    let line = entry
                        .body
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .trim();
                    if !line.is_empty() {
                        let snippet: String = line.chars().take(120).collect();
                        form = form.child(muted(snippet));
                    }
                } else {
                    form = form.child(markdown_block(
                        format!("memory-preview-{}", entry.id),
                        entry.body.clone(),
                    ));
                }
            }
            let digest = digest.clone();
            Some(
                self.button("memory-import-apply", "memory_beta_import_save")
                    .primary()
                    .disabled(self.busy || self.transfer.selected.is_empty())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.import("import", Some(&digest), window, cx)
                    })),
            )
        } else if let Some(sources) = &self.transfer.claude_sources {
            if sources.is_empty() {
                form = form.child(muted(t("memory_beta_import_claude_empty")));
            } else {
                form = form.child(muted(t("memory_beta_import_claude_hint")));
                for source in sources {
                    let target = if source.source_id.is_empty() {
                        source.folder.clone()
                    } else {
                        source.source_id.clone()
                    };
                    let display = if !source.account.is_empty() && source.account != ".claude" {
                        format!("{} ({})", source.label, source.account)
                    } else {
                        source.label.clone()
                    };
                    let label = tr_shared(
                        if source.matches_current {
                            "memory_beta_import_claude_match"
                        } else {
                            "memory_beta_import_claude_item"
                        },
                        &[
                            ("label", &display),
                            ("count", &source.note_count.to_string()),
                        ],
                    );
                    form = form.child(
                        Button::new(SharedString::from(format!("memory-claude-{target}")))
                            .small()
                            .outline()
                            .disabled(self.busy)
                            .label(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.transfer.claude_folder = Some(target.clone());
                                this.request(
                                    json!({"action":"preview","claude_project":target}),
                                    window,
                                    cx,
                                );
                            })),
                    );
                }
            }
            None
        } else if let Some(input) = &self.transfer.input {
            form = form.child(
                Textarea::new(input)
                    .disabled(self.busy)
                    .aria_label(t("memory_beta_import_text")),
            );
            Some(
                self.button("memory-preview", "memory_beta_preview")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.import("preview", None, window, cx)),
                    ),
            )
        } else {
            None
        };

        let mut footer = div().flex().gap_2();
        if let Some(btn) = primary {
            footer = footer.child(btn);
        }
        form.child(
            footer.child(
                self.button("memory-cancel-import", "memory_beta_cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            ),
        )
    }

    fn import(
        &mut self,
        action: &str,
        digest: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut body = if let Some(folder) = &self.transfer.claude_folder {
            json!({"action": action, "claude_project": folder})
        } else if let Some(input) = &self.transfer.input {
            json!({"action": action, "markdown": input.read(cx).value().to_string()})
        } else {
            return;
        };
        if let Some(digest) = digest {
            body["digest"] = json!(digest);
            body["selected"] = json!(self.transfer.selected);
        }
        self.request(body, window, cx);
    }
}
