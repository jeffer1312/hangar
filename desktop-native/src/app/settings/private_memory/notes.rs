mod semantic;
mod sync;
mod team;
mod transfer;

use super::*;

#[derive(Clone, Deserialize)]
struct Note {
    id: String,
    revision: u64,
    title: String,
    body: String,
    kind: String,
    pinned: bool,
    validity: String,
    evidence: Option<String>,
    updated_at: String,
    #[serde(default)]
    links: Vec<String>,
    #[serde(default)]
    backlinks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Reply {
    Sync(sync::Status),
    One {
        note: Note,
    },
    Many {
        notes: Vec<Note>,
        paused: Option<bool>,
        semantic: Option<semantic::Status>,
        search_mode: Option<String>,
        storage_path: Option<String>,
        #[serde(default)]
        sync_supported: bool,
        #[serde(default)]
        team_supported: bool,
    },
    ClaudeSources {
        sources: Vec<transfer::ClaudeSource>,
    },
    Paused {
        paused: bool,
        semantic: Option<semantic::Status>,
    },
    Semantic {
        semantic: semantic::Status,
    },
    Preview {
        entries: Vec<transfer::Entry>,
        digest: String,
    },
    Imported {
        batch: String,
        imported: usize,
    },
    Undone {
        undone: bool,
    },
    Exported {
        markdown: String,
    },
    Deleted {
        deleted: bool,
    },
}

struct Editor {
    title: Entity<InputState>,
    body: Entity<TextareaState>,
}

pub(super) struct Notebook {
    owner: WeakEntity<Hangar>,
    api: Api,
    runtime: Arc<Runtime>,
    scope: Scope,
    project: Option<String>,
    busy: bool,
    error: Option<String>,
    search: Entity<InputState>,
    list: Vec<Note>,
    list_changed: bool,
    current: Option<Note>,
    history: Vec<Note>,
    editor: Option<Editor>,
    confirming: bool,
    paused: Option<bool>,
    semantic: Option<semantic::Status>,
    review: bool,
    include_first_prompt: bool,
    news: Option<NewsTarget>,
    search_mode: Option<String>,
    storage_path: Option<String>,
    team_supported: bool,
    team: Option<Entity<team::Panel>>,
    transfer: transfer::Transfer,
    sync_supported: bool,
    sync: Option<sync::Panel>,
}

impl Note {
    fn revision_draft(&self) -> Value {
        json!({
            "id": self.id, "expected_revision": self.revision,
            "title": self.title, "body": self.body, "kind": self.kind,
            "evidence": self.evidence, "pinned": self.pinned, "validity": self.validity,
        })
    }
}

impl Notebook {
    pub(super) fn new(
        owner: WeakEntity<Hangar>,
        api: Api,
        runtime: Arc<Runtime>,
        scope: Scope,
        news: Option<NewsTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut notes = Self {
            owner,
            api,
            runtime,
            scope,
            project: None,
            busy: false,
            error: None,
            search: cx
                .new(|cx| InputState::new(window, cx).placeholder(t("memory_beta_search_hint"))),
            list: vec![],
            list_changed: false,
            current: None,
            history: vec![],
            editor: None,
            confirming: false,
            paused: None,
            semantic: None,
            review: false,
            include_first_prompt: false,
            news,
            search_mode: None,
            storage_path: None,
            team_supported: false,
            team: None,
            transfer: Default::default(),
            sync_supported: false,
            sync: None,
        };
        notes.search(None, window, cx);
        notes
    }

    // Só o botão de busca envia o texto do campo e o consentimento do projeto.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.search(None, window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_changed {
            self.reload(window, cx);
        } else {
            self.current = None;
            self.history.clear();
            self.error = None;
            cx.notify();
        }
    }

    fn search(&mut self, submitted: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let query = submitted.unwrap_or_default();
        let mut body = json!({"action":"search","query":query,"limit":30});
        if !query.trim().is_empty()
            && let Some(status) = &self.semantic
            && status.enabled
            && !status.consent_id.is_empty()
        {
            body["query_consent"] = json!(status.consent_id);
        }
        self.current = None;
        self.editor = None;
        self.list.clear();
        self.search_mode = None;
        self.request(body, window, cx);
    }

    fn request(&mut self, mut body: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(key) = &self.project {
            body["scope_id"] = json!(key);
        } else if body["action"] != "search" {
            self.fail("memory_beta_scope_changed");
            cx.notify();
            return;
        }
        self.review = false;
        self.include_first_prompt = false;
        self.busy = true;
        self.error = None;
        self.confirming = false;
        self.history.clear();
        body["session"] = json!(self.scope.name);
        body["lifecycle_id"] = json!(self.scope.life);
        let history = body["action"] == "history";
        let saved = body["action"] == "save";
        let syncing = body["action"] == "sync";
        let semantic_request = body["action"] == "semantic" || body["action"] == "semantic_status";
        let previewing = body["action"] == "preview";
        let review = body["action"] == "semantic_status"
            && self.semantic.as_ref().is_some_and(|status| !status.enabled);
        let searched = body["query"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty());
        let timeout = if matches!(
            body["action"].as_str(),
            Some("import" | "undo_import" | "preview")
        ) {
            90
        } else {
            20
        };
        let api = self.api.clone();
        run(
            &self.runtime,
            async move {
                let result = api
                    .server_send(reqwest::Method::POST, &["memory"], Some(body), timeout)
                    .await?;
                Ok(result)
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy = false;
                let result = result.and_then(|data| {
                    if !super::scope::accept_project(&mut this.project, data["scope_id"].as_str()) {
                        return Err(Failure::local("memory_scope_changed"));
                    }
                    serde_json::from_value::<Reply>(data)
                        .map_err(|_| Failure::local("invalid_response"))
                });
                match result {
                    Ok(Reply::Many { notes, .. }) if history => this.history = notes,
                    Ok(Reply::Many {
                        notes,
                        paused,
                        semantic,
                        search_mode,
                        storage_path,
                        sync_supported,
                        team_supported,
                    }) => {
                        this.sync_supported = sync_supported;
                        this.team_supported = team_supported;
                        this.list = notes;
                        this.list_changed = false;
                        this.paused = paused;
                        this.semantic = semantic;
                        this.search_mode = search_mode.filter(|_| searched);
                        if storage_path.is_some() {
                            this.storage_path = storage_path;
                        }
                    }
                    Ok(Reply::ClaudeSources { sources }) => {
                        this.transfer.claude_sources = Some(sources);
                        this.transfer.claude_folder = None;
                        this.transfer.preview = None;
                        this.transfer.selected.clear();
                    }
                    Ok(Reply::Paused { paused, semantic }) => {
                        this.paused = Some(paused);
                        this.semantic = semantic;
                    }
                    Ok(Reply::Semantic { semantic }) => {
                        this.review = review && !semantic.enabled;
                        this.semantic = Some(semantic);
                    }
                    Ok(Reply::Sync(status)) if syncing => this.received_sync(status, window, cx),
                    Ok(Reply::Preview { digest, entries }) => {
                        this.transfer.selected =
                            entries.iter().map(|entry| entry.id.clone()).collect();
                        this.transfer.preview = Some((digest, entries));
                    }
                    Ok(Reply::Imported { batch, imported }) => {
                        this.transfer = transfer::Transfer {
                            batch: (imported > 0).then_some(batch),
                            status: Some(tr_shared(
                                "memory_beta_import_done",
                                &[("count", &imported.to_string())],
                            )),
                            ..Default::default()
                        };
                        this.reload(window, cx);
                    }
                    Ok(Reply::Undone { undone: true }) => {
                        this.transfer = Default::default();
                        this.reload(window, cx);
                    }
                    Ok(Reply::Exported { markdown }) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(markdown));
                        this.transfer.status = Some(t("memory_beta_exported"));
                    }
                    Ok(Reply::One { note }) => {
                        this.list_changed |= saved;
                        this.current = Some(note);
                        this.editor = None;
                    }
                    Ok(Reply::Deleted { deleted: true }) => this.reload(window, cx),
                    Err(error)
                        if this.editor.is_some()
                            && error.code.as_deref() == Some("memory_invalid") =>
                    {
                        this.error = Some(t("memory_beta_invalid_draft"));
                    }
                    Err(error)
                        if syncing
                            && error.code.as_deref() != Some("memory_scope_changed")
                            && error.detail != "memory_scope_changed"
                            && (error.status != Some(409)
                                || error.code.as_deref() == Some("memory_conflict")) =>
                    {
                        this.sync_failure(&error)
                    }
                    Err(error) if error.code.as_deref() == Some("memory_conflict") => {
                        this.error = Some(t(if semantic_request {
                            "memory_semantic_failure"
                        } else {
                            "memory_beta_conflict"
                        }))
                    }
                    Err(error)
                        if error.status == Some(409) || error.detail == "memory_scope_changed" =>
                    {
                        this.fail("memory_beta_scope_changed")
                    }
                    // A fonte pode sumir depois da listagem: o caderno e o lote de desfazer ficam.
                    Err(_) if previewing => {
                        this.transfer.claude_folder = None;
                        this.error = Some(t("memory_beta_preview_failed"));
                    }
                    _ if semantic_request => {
                        this.error = Some(t("memory_semantic_failure"));
                    }
                    _ => this.fail("memory_beta_load_error"),
                }
            },
        );
        cx.notify();
    }

    fn fail(&mut self, key: &str) {
        self.project = None;
        self.sync = None;
        self.sync_supported = false;
        self.team_supported = false;
        self.team = None;
        self.list.clear();
        self.transfer = Default::default();
        self.history.clear();
        self.current = None;
        self.paused = None;
        self.semantic = None;
        self.search_mode = None;
        self.storage_path = None;
        self.editor = None;
        self.error = Some(t(key));
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.current.as_ref();
        self.editor = Some(Editor {
            title: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(note.map(|n| n.title.clone()).unwrap_or_default())
                    .placeholder(t("memory_beta_title_field"))
            }),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .default_value(note.map(|n| n.body.clone()).unwrap_or_default())
                    .placeholder(t("memory_beta_body_field"))
            }),
        });
        self.confirming = false;
        self.history.clear();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.title.read(cx).value().trim().is_empty()
            || editor.body.read(cx).value().trim().is_empty()
        {
            self.error = Some(t("memory_beta_fields_required"));
            cx.notify();
            return;
        }
        let mut draft = self
            .current
            .as_ref()
            .map(Note::revision_draft)
            .unwrap_or_else(|| json!({}));
        draft["title"] = json!(editor.title.read(cx).value().to_string());
        draft["body"] = json!(editor.body.read(cx).value().to_string());
        self.request(json!({"action":"save","note":draft}), window, cx)
    }

    fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.current else { return };
        let mut draft = note.revision_draft();
        draft["pinned"] = json!(!note.pinned);
        self.request(json!({"action":"save","note":draft}), window, cx)
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        self.transfer.input = None;
        self.transfer.claude_sources = None;
        self.transfer.claude_folder = None;
        self.transfer.preview = None;
        self.transfer.selected.clear();
        self.confirming = false;
        self.error = None;
        cx.notify();
    }

    fn button(&self, id: &'static str, key: &str) -> Button {
        Button::new(id)
            .small()
            .outline()
            .label(t(key))
            .disabled(self.busy)
    }

    fn detail(&self, note: &Note, cx: &mut Context<Self>) -> Div {
        let (id, revision) = (note.id.clone(), note.revision);
        let row = div().flex().flex_wrap().gap_2().items_center();
        if self.confirming {
            return row.child(t("memory_beta_delete"))
                .child(self.button("memory-cancel","memory_beta_cancel").on_click(cx.listener(|this,_,_,cx|this.cancel(cx))))
                .child(self.button("memory-confirm","memory_beta_confirm").danger().on_click(cx.listener(move|this,_,window,cx|
                    this.request(json!({"action":"forget","id":id,"expected_revision":revision,"confirm":true}),window,cx))));
        }
        row.child(
            self.button("memory-back", "memory_beta_back")
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
        )
        .child(
            self.button("memory-edit", "memory_beta_edit")
                .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
        )
        .child(
            self.button(
                "memory-pin",
                if note.pinned {
                    "memory_beta_unpin"
                } else {
                    "memory_beta_pin"
                },
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_pin(window, cx))),
        )
        .child(
            self.button("memory-history", "memory_beta_history")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request(json!({"action":"history","id":id}), window, cx)
                })),
        )
        .when(self.team_supported, |row| {
            row.child(
                self.button("prepare-team-decision", "memory_team_from_note")
                    .on_click(cx.listener(|this, _, window, cx| this.open_team(true, window, cx))),
            )
        })
        .child(
            self.button("memory-forget", "memory_beta_forget")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirming = true;
                    cx.notify()
                })),
        )
    }
}

impl Render for Notebook {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .when_some(
                self.project.as_deref().and_then(|key| key.get(..8)),
                |el, id| {
                    el.child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr_shared("memory_beta_project_id", &[("id", id)])),
                    )
                },
            )
            .when(self.busy, |el| el.child(muted(tr("loading"))))
            .when_some(self.error.clone(), |el, error| {
                el.child(div().text_color(theme::danger_text()).child(error))
            });
        if self.error.is_some() && self.editor.is_none() && self.paused.is_none() {
            return panel;
        }
        if let Some(sync) = &self.sync {
            return panel.child(self.sync_view(sync, cx));
        }
        if let Some(team) = &self.team {
            return panel.child(team.clone());
        }
        if self.transfer.input.is_some()
            || self.transfer.claude_sources.is_some()
            || self.transfer.preview.is_some()
        {
            return panel.child(self.import_form(cx));
        }
        if let Some(editor) = &self.editor {
            return panel
                .child(
                    Input::new(&editor.title)
                        .disabled(self.busy)
                        .aria_label(t("memory_beta_title_field")),
                )
                .child(
                    Textarea::new(&editor.body)
                        .disabled(self.busy)
                        .aria_label(t("memory_beta_body_field")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button("memory-save", "memory_beta_save")
                                .primary()
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                        .child(
                            self.button("memory-cancel", "memory_beta_cancel")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                        ),
                );
        }
        if let Some(note) = &self.current {
            let mut panel = panel
                .child(self.detail(note, cx))
                .child(note_content(note, "current"));
            for (key, links) in [
                ("memory_beta_links", &note.links),
                ("memory_beta_backlinks", &note.backlinks),
            ] {
                if !links.is_empty() {
                    let mut row = div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(muted(t(key)));
                    for id in links {
                        let id = id.clone();
                        row = row.child(
                            Button::new(SharedString::from(format!("{key}-{id}")))
                                .small()
                                .ghost()
                                .label(id.clone())
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.request(json!({"action":"read","id":id}), window, cx)
                                })),
                        );
                    }
                    panel = panel.child(row);
                }
            }
            return panel
                .when(!self.history.is_empty(), |el| {
                    el.child(t("memory_beta_history"))
                })
                .children(self.history.iter().map(|n| note_content(n, "history")));
        }
        let mut panel = panel.child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(
                    div().flex_1().child(
                        Input::new(&self.search)
                            .disabled(self.busy)
                            .aria_label(t("memory_beta_search_hint")),
                    ),
                )
                .child(
                    self.button("memory-search", "memory_beta_search")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let text = this.search.read(cx).value().to_string();
                            this.search(Some(text), window, cx);
                        })),
                )
                .child(
                    self.button("memory-new", "memory_beta_new")
                        .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
                ),
        );
        if let Some(mode) = self.search_mode.as_deref() {
            panel = panel.child(muted(t(match mode {
                "hybrid" => "memory_semantic_hybrid",
                "identifier" => "memory_semantic_identifier",
                _ => "memory_beta_local",
            })));
        }
        if !self.busy && self.error.is_none() && self.list.is_empty() {
            panel = panel.child(muted(t("memory_beta_empty")))
        }
        for note in &self.list {
            let id = note.id.clone();
            let button = Button::new(SharedString::from(format!("memory-read-{id}")))
                .small()
                .ghost()
                .icon(IconName::ChevronRight)
                .accessibility_label(note.title.clone())
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request(json!({"action":"read","id":id}), window, cx)
                }));
            panel = panel.child(setting_row_plain(
                false,
                note.title.clone(),
                div().child(metadata(note)),
                true,
                button.into_any_element(),
            ));
        }
        let panel = panel.child(self.transfer_actions(cx));
        if !self.busy
            && let Some(target) = self.news.take()
            && (self.semantic.is_some() || self.sync_supported || self.team_supported)
        {
            let NewsTarget { owner, note, .. } = target;
            window.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |app, cx| {
                    if app.settings == Some(Page::Memory)
                        && popup::anchor_peek(&note.anchor).is_some()
                    {
                        app.tour.show_news(note);
                        cx.notify();
                    }
                });
            });
        }
        panel
    }
}

fn metadata(note: &Note) -> String {
    let date = note.updated_at.get(..10).unwrap_or(&note.updated_at);
    let version = tr_shared(
        "memory_beta_revision",
        &[("revision", &note.revision.to_string()), ("date", date)],
    );
    note_label(&note.kind, &note.validity, note.pinned, &version)
}

fn note_label(kind: &str, validity: &str, pinned: bool, version: &str) -> String {
    let kind = t(match kind {
        "summary" => "memory_beta_summary_kind",
        "decision" => "memory_beta_decision",
        "solution" => "memory_beta_solution",
        "inbox" => "memory_beta_inbox",
        _ => "memory_beta_note",
    });
    let status = t(match validity {
        "superseded" => "memory_beta_superseded",
        "invalid" => "memory_beta_invalid",
        "conflicted" => "memory_beta_conflicted",
        _ => "memory_beta_current",
    });
    let line = format!("{kind} · {status} · {version}");
    if pinned {
        format!("{} · {line}", t("memory_beta_star"))
    } else {
        line
    }
}

fn note_source(evidence: Option<&str>) -> String {
    evidence.map_or_else(
        || t("memory_beta_missing_source"),
        |s| tr_shared("memory_beta_source", &[("source", s)]),
    )
}

fn note_content(note: &Note, section: &str) -> Div {
    let source = note_source(note.evidence.as_deref());
    div()
        .flex()
        .flex_col()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(note.title.clone()),
        )
        .child(muted(metadata(note)))
        .child(muted(source))
        .child(markdown_block(
            format!("memory-{section}-{}-{}", note.id, note.revision),
            note.body.clone(),
        ))
}
