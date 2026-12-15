use super::*;

#[derive(Deserialize)]
pub(super) struct Status {
    pub(super) enabled: bool,
    available: bool,
    state: String,
    indexed: usize,
    total: usize,
    estimated_usd: f64,
    cost_per_million_usd: f64,
    pub(super) consent_id: String,
    #[serde(default)]
    first_prompt_supported: bool,
    #[serde(default)]
    first_prompt: bool,
}

impl Status {
    fn description(&self) -> String {
        let key = match self.state.as_str() {
            "off" if !self.available => "memory_semantic_no_key",
            "off" => "memory_semantic_off",
            "no_key" => "memory_semantic_no_key",
            "paused" => "memory_semantic_paused",
            "indexing" => "memory_semantic_indexing",
            "ready" => "memory_semantic_ready",
            "quota" => "memory_semantic_quota",
            "invalid_key" => "memory_semantic_invalid_key",
            "suspended" => "memory_semantic_suspended",
            _ => "memory_beta_local",
        };
        tr_shared(
            key,
            &[
                ("indexed", &self.indexed.to_string()),
                ("total", &self.total.to_string()),
            ],
        )
    }

    fn cost(&self) -> String {
        tr_shared(
            if self.available && self.state == "off" {
                "memory_semantic_price"
            } else {
                "memory_semantic_rate"
            },
            &[
                ("estimate", &dollars(self.estimated_usd)),
                ("rate", &dollars(self.cost_per_million_usd)),
            ],
        )
    }
}

impl Notebook {
    pub(super) fn semantic_row(&self, status: &Status, cx: &mut Context<Self>) -> Div {
        let enabled = status.enabled;
        let mut actions = div().flex().items_center().gap_2();
        if enabled && !matches!(status.state.as_str(), "ready" | "paused" | "suspended") {
            actions = actions.child(
                self.button("memory-progress", "memory_semantic_refresh")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request(json!({"action":"semantic_status"}), window, cx)
                    })),
            );
        }
        let label = if enabled {
            "memory_semantic_disable"
        } else {
            "memory_semantic_review"
        };
        actions = actions.child(
            self.button("memory-semantic", label)
                .disabled(self.busy || self.review)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if enabled {
                        this.change_semantic(false, window, cx);
                    } else {
                        this.request(json!({"action":"semantic_status"}), window, cx);
                    }
                })),
        );
        let description = div()
            .flex()
            .flex_col()
            .gap_1()
            .whitespace_normal()
            .child(status.description())
            .when(status.first_prompt_supported, |el| {
                el.child(t("memory_first_prompt_local"))
                    .when(enabled, |el| {
                        el.child(t(if status.first_prompt {
                            "memory_first_prompt_on"
                        } else {
                            "memory_first_prompt_off"
                        }))
                    })
            });
        let row = setting_row_plain(
            false,
            t("memory_semantic_title"),
            description,
            true,
            actions.into_any_element(),
        );
        let row = row.relative().when_some(
            self.news
                .as_ref()
                .filter(|target| target.note.anchor == crate::tour::anchors::MEMORY_SEMANTIC),
            |el, target| el.child(reveal_here(target.scroll.clone(), Rc::new(Cell::new(true)))),
        );
        let notebook_weak = cx.entity().downgrade();
        let refresh_semantic: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            let _ = notebook_weak.update(cx, |this, cx| {
                this.request(json!({"action":"semantic_status"}), window, cx)
            });
        });
        let key_row = self
            .owner
            .update(cx, |h, cx| {
                let picker = h.render_api_key_picker(
                    "memory-semantic-key-picker",
                    super::super::super::super::api_keys::Feature::MemorySemantic,
                    tr_shared("api_keys_semantic_disabled", &[]),
                    Some(refresh_semantic),
                    cx,
                );
                setting_row_plain(
                    false,
                    tr_shared("api_keys_semantic_key_label", &[]),
                    div().child(tr_shared("api_keys_semantic_key_hint", &[])),
                    true,
                    picker,
                )
            })
            .ok();
        let panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .children(key_row)
            .child(popup::anchor(row, crate::tour::anchors::MEMORY_SEMANTIC));
        if !self.review {
            return panel;
        }
        let can_enable = status.available
            && status.state == "off"
            && !status.consent_id.is_empty()
            && self.paused == Some(false);
        panel.child(
            div()
                .px_4()
                .pb_3()
                .flex()
                .flex_col()
                .gap_2()
                .whitespace_normal()
                .text_sm()
                .child(t("memory_semantic_data"))
                .child(t("memory_semantic_policy"))
                .child(status.cost())
                .when(status.first_prompt_supported, |el| {
                    let checkbox = Checkbox::new("memory-first-prompt")
                        .label(t("memory_first_prompt_title"))
                        .checked(self.include_first_prompt)
                        .disabled(!can_enable)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.include_first_prompt = *checked;
                            cx.notify();
                        }));
                    let consent = div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(checkbox)
                        .child(muted(t("memory_first_prompt_hint")));
                    el.child(popup::anchor(
                        consent,
                        crate::tour::anchors::MEMORY_FIRST_PROMPT,
                    ))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button("memory-semantic-cancel", "memory_beta_cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.button("memory-semantic-confirm", "memory_semantic_confirm")
                                .disabled(self.busy || !can_enable)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.change_semantic(true, window, cx)
                                })),
                        ),
                ),
        )
    }

    fn change_semantic(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = &self.semantic else { return };
        let mut body =
            json!({"action":"semantic","enabled":enabled,"consent_id":status.consent_id});
        if enabled && status.first_prompt_supported && self.include_first_prompt {
            body["first_prompt"] = json!(true);
        }
        self.request(body, window, cx);
    }
}

// Arredondar para cima mantém o teto e evita exibir custo zero em projetos pequenos.
fn dollars(value: f64) -> String {
    let value = (value * 1e6).ceil() / 1e6;
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if crate::i18n::english() {
        text.to_owned()
    } else {
        text.replace('.', ",")
    }
}
