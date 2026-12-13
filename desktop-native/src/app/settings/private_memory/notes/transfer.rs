use super::*;

#[derive(Deserialize)]
pub(super) struct Entry {
    id: String,
    title: String,
    body: String,
}

#[derive(Default)]
pub(super) struct Transfer {
    pub input: Option<Entity<TextareaState>>,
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
                self.button("memory-import", "memory_beta_import")
                    .on_click(cx.listener(|this, _, window, cx| {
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
            .when_some(self.transfer.status.clone(), |el, value| {
                el.child(muted(value))
            })
    }

    pub(super) fn import_form(&self, input: &Entity<TextareaState>, cx: &mut Context<Self>) -> Div {
        let mut form = div().flex().flex_col().gap_3();
        let preview = if let Some((digest, entries)) = &self.transfer.preview {
            if entries.is_empty() {
                form = form.child(muted(t("memory_beta_preview_empty")))
            }
            for entry in entries {
                let id = entry.id.clone();
                form = form
                    .child(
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
                    )
                    .child(markdown_block(
                        format!("memory-preview-{}", entry.id),
                        entry.body.clone(),
                    ));
            }
            let digest = digest.clone();
            self.button("memory-import-apply", "memory_beta_import_save")
                .disabled(self.busy || self.transfer.selected.is_empty())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.import("import", Some(&digest), window, cx)
                }))
        } else {
            form = form.child(
                Textarea::new(input)
                    .disabled(self.busy)
                    .aria_label(t("memory_beta_import_text")),
            );
            self.button("memory-preview", "memory_beta_preview")
                .on_click(
                    cx.listener(|this, _, window, cx| this.import("preview", None, window, cx)),
                )
        };
        form.child(
            div().flex().gap_2().child(preview).child(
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
        let Some(input) = &self.transfer.input else {
            return;
        };
        let mut body = json!({"action":action,"markdown":input.read(cx).value().to_string()});
        if let Some(digest) = digest {
            body["digest"] = json!(digest);
            body["selected"] = json!(self.transfer.selected);
        }
        self.request(body, window, cx);
    }
}
