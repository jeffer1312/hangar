use super::*;

#[derive(Deserialize)]
pub(super) struct Status {
    pub(super) enabled: bool,
    available: bool,
    state: String,
    indexed: usize,
    total: usize,
    pub(super) consent_id: String,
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
}

impl Notebook {
    /// Só o estado deste projeto: a escolha da busca vale para todos e fica nas Configurações.
    pub(super) fn semantic_row(&self, status: &Status, cx: &mut Context<Self>) -> Div {
        let refresh = (status.enabled
            && !matches!(status.state.as_str(), "ready" | "paused" | "suspended"))
        .then(|| {
            self.button("memory-progress", "memory_semantic_refresh")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.request(json!({"action":"semantic_status"}), window, cx)
                }))
                .into_any_element()
        })
        .unwrap_or_else(|| div().into_any_element());
        let description = div()
            .flex()
            .flex_col()
            .gap_1()
            .whitespace_normal()
            .child(status.description())
            .child(muted(t("memory_semantic_where")));
        let row = setting_row_plain(false, t("memory_semantic_title"), description, true, refresh);
        let row = row.relative().when_some(
            self.news
                .as_ref()
                .filter(|target| target.note.anchor == crate::tour::anchors::MEMORY_SEMANTIC),
            |el, target| el.child(reveal_here(target.scroll.clone(), Rc::new(Cell::new(true)))),
        );
        div().child(popup::anchor(row, crate::tour::anchors::MEMORY_SEMANTIC))
    }
}
