//! Só o dono abre esta área. Os dados do registro valem até a próxima verificação de acesso.
mod form;
mod view;

use super::*;

const VALIDITY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Status {
    /// Só o caminho com sessão devolve; pela página o projeto vai no pedido.
    #[serde(default)]
    scope_id: String,
    online: bool,
    organizations: Vec<Organization>,
    members: Vec<String>,
    #[serde(default)]
    membership_tags: HashMap<String, String>,
    binding: Option<Binding>,
    draft: Option<Draft>,
    registry: Option<Registry>,
}

#[derive(Deserialize)]
struct Organization {
    slug: String,
    name: String,
}

#[derive(Deserialize)]
struct Binding {
    name: String,
    org: String,
    project: String,
    card: String,
    hosted: bool,
}

#[derive(Deserialize)]
struct Registry {
    name: String,
    project: String,
    org: String,
    account: String,
    role: String,
    audience: Vec<Member>,
    decisions: Vec<Decision>,
    preview: Option<Preview>,
    next_before: Option<u64>,
}

#[derive(Deserialize)]
struct Member {
    account: String,
    role: String,
}

#[derive(Deserialize)]
struct Decision {
    id: String,
    revision: u64,
    author: String,
    editor: String,
    #[serde(default)]
    can_revise: bool,
    updated_at: String,
    #[serde(flatten)]
    content: Content,
}

#[derive(Clone, Default, Deserialize, serde::Serialize)]
struct Content {
    title: String,
    body: String,
    rationale: String,
    applies_to: String,
}

#[derive(Clone, Default, Deserialize, serde::Serialize)]
struct Draft {
    id: Option<String>,
    expected_revision: u64,
    #[serde(flatten)]
    content: Content,
}

#[derive(Deserialize)]
struct Preview {
    draft: Draft,
    token: String,
}

struct Confirmation {
    title: String,
    label: &'static str,
    command: Value,
}

/// Quem abriu o painel: o caderno da sessão ou a página Memória, que abre um projeto pelo id, sem sessão.
enum Host {
    Notebook { parent: WeakEntity<Notebook>, scope: Scope },
    Page { close: Rc<dyn Fn(&mut Window, &mut App)> },
}

/// O que a página Memória quer ver ao abrir o painel de um projeto.
pub(in crate::app::settings) enum PageOpen {
    Status,
    /// Quem pode ler e publicar.
    Access,
    /// O rascunho guardado, no formulário.
    Edit(Value),
}

pub(in crate::app::settings) struct Panel {
    host: Host,
    api: Api,
    runtime: Arc<Runtime>,
    project: String,
    status: Option<Status>,
    epoch: u64,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    name: Entity<InputState>,
    card: Entity<InputState>,
    query: Entity<InputState>,
    search: String,
    before: Option<u64>,
    editor: Option<form::Editor>,
    confirm: Option<Confirmation>,
    access: bool,
    recoverable: bool,
    selected: Option<String>,
    /// Abrir direto em "Quem vê" quando a primeira consulta confirmar o vínculo.
    open_access: bool,
}

impl Notebook {
    pub(super) fn team_row(&self, cx: &mut Context<Self>) -> Div {
        let button = self
            .button("memory-team", "memory_team_open")
            .on_click(cx.listener(|this, _, window, cx| this.open_team(false, window, cx)));
        let row = setting_row_plain(
            false,
            t("memory_team_title"),
            div().child(t("memory_team_intro")),
            true,
            button.into_any_element(),
        );
        let target = self
            .news
            .as_ref()
            .filter(|target| target.note.anchor == crate::tour::anchors::MEMORY_TEAM);
        let row = row.relative().when_some(target, |el, target| {
            el.child(reveal_here(target.scroll.clone(), Rc::new(Cell::new(true))))
        });
        div().child(popup::anchor(row, crate::tour::anchors::MEMORY_TEAM))
    }

    pub(super) fn open_team(
        &mut self,
        from_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let host = Host::Notebook { parent: cx.weak_entity(), scope: self.scope.clone() };
        self.team = Some(cx.new(|cx: &mut Context<Panel>| {
            let mut panel = Panel::blank(host, self.api.clone(), self.runtime.clone(), project, window, cx);
            if from_note && let Some(note) = &self.current {
                panel.edit(
                    Draft {
                        content: Content {
                            title: note.title.clone(),
                            body: note.body.clone(),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            panel.send(json!({"op":"status"}), window, cx);
            panel
        }));
        cx.notify();
    }
}

impl Panel {
    fn blank(host: Host, api: Api, runtime: Arc<Runtime>, project: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.epoch += 1;
                eprintln!("[memória] Consulta da equipe encerrada ao sair da janela");
                this.clear_access(cx)
            }
        })
        .detach();
        Panel {
            host,
            api,
            runtime,
            project,
            status: None,
            epoch: 0,
            busy: false,
            error: None,
            notice: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder(t("memory_team_name"))),
            card: cx.new(|cx| InputState::new(window, cx).placeholder(t("memory_team_card"))),
            query: cx.new(|cx| InputState::new(window, cx).placeholder(t("memory_team_search"))),
            search: String::new(),
            before: None,
            editor: None,
            confirm: None,
            access: false,
            recoverable: false,
            selected: None,
            open_access: false,
        }
    }

    /// O painel da equipe de um projeto pela página Memória, por `/api/memory/team` e sem sessão.
    pub(in crate::app::settings) fn for_page(
        api: Api,
        runtime: Arc<Runtime>,
        project: String,
        open: PageOpen,
        close: Rc<dyn Fn(&mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Panel::blank(Host::Page { close }, api, runtime, project, window, cx);
        match open {
            PageOpen::Status => {}
            PageOpen::Access => panel.open_access = true,
            PageOpen::Edit(draft) => {
                if let Ok(draft) = serde_json::from_value::<Draft>(draft) {
                    panel.edit(draft, window, cx);
                }
            }
        }
        panel.send(json!({"op":"status"}), window, cx);
        panel
    }

    /// Recusa que encerra o painel: o caderno mostra o aviso no lugar dele; na página, o aviso fica aqui.
    fn refused(&mut self, key: &str, cx: &mut Context<Self>) {
        match &self.host {
            Host::Notebook { parent, .. } => {
                let _ = parent.update(cx, |owner, cx| {
                    owner.fail(key);
                    cx.notify();
                });
            }
            Host::Page { .. } => {
                self.error = Some(t(key));
                cx.notify();
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.host {
            Host::Notebook { parent, .. } => {
                let _ = parent.update(cx, |owner, cx| {
                    owner.team = None;
                    cx.notify();
                });
            }
            Host::Page { close } => close(window, cx),
        }
    }

    fn send(&mut self, command: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.request(command, None, window, cx);
    }

    fn request(
        &mut self,
        mut command: Value,
        edit: Option<(String, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let op = command["op"].as_str().unwrap_or_default().to_owned();
        if !matches!(op.as_str(), "create" | "join" | "status") {
            command["project"] = json!(
                self.status
                    .as_ref()
                    .and_then(|s| s.binding.as_ref())
                    .map(|b| &b.project)
            );
        }
        let page = (op == "search").then(|| {
            (
                command["query"].as_str().unwrap_or_default().to_owned(),
                command["before"].as_u64(),
            )
        });
        self.error = None;
        self.notice = None;
        self.confirm = None;
        self.busy = true;
        let epoch = self.epoch;
        let (path, body): (&'static [&'static str], Value) = match &self.host {
            Host::Notebook { scope, .. } => (
                &["memory"],
                json!({"action":"team","command":command,"session":scope.name,"lifecycle_id":scope.life,"scope_id":self.project}),
            ),
            Host::Page { .. } => (&["memory", "team"], json!({"project":self.project,"command":command})),
        };
        let api = self.api.clone();
        run(
            &self.runtime,
            async move {
                let data = api
                    .server_send(reqwest::Method::POST, path, Some(body), 90)
                    .await?;
                serde_json::from_value::<Status>(data)
                    .map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy = false;
                if this.epoch != epoch || !window.is_window_active() {
                    return;
                }
                let by_id = matches!(this.host, Host::Page { .. });
                match result {
                    Ok(data) if by_id || data.scope_id == this.project => {
                        this.accept(data, &op, cx);
                        // O cursor pertence à lista confirmada. Uma busca recusada deixa a lista anterior.
                        if op != "preview"
                            && this.status.as_ref().is_some_and(|s| s.registry.is_some())
                        {
                            let (query, before) = page.unwrap_or_default();
                            this.search = query;
                            this.before = before;
                            this.query.update(cx, |field, cx| {
                                field.set_value(this.search.clone(), window, cx)
                            });
                        }
                        if let Some((id, revision)) = edit {
                            let decision = this
                                .status
                                .as_ref()
                                .and_then(|s| s.registry.as_ref())
                                .and_then(|r| {
                                    r.decisions.iter().find(|item| {
                                        item.id == id
                                            && item.revision == revision
                                            && item.can_revise
                                    })
                                });
                            if let Some(item) = decision {
                                this.edit(
                                    Draft {
                                        id: Some(id),
                                        expected_revision: revision,
                                        content: item.content.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            } else {
                                this.error = Some(t("memory_team_conflict"));
                            }
                        }
                    }
                    Err(e) if op != "status" && e.code.as_deref() == Some("memory_invalid") => {
                        if let Some(registry) =
                            this.status.as_mut().and_then(|s| s.registry.as_mut())
                        {
                            registry.preview = None
                        }
                        this.error = Some(t("memory_team_invalid"));
                    }
                    Err(e)
                        if matches!(
                            e.code.as_deref(),
                            Some("memory_private" | "memory_disabled")
                        ) =>
                    {
                        this.refused("memory_team_denied", cx);
                    }
                    Err(e) if e.code.as_deref() != Some("memory_scope_changed") => {
                        this.epoch += 1;
                        this.clear_access(cx);
                        this.recoverable = matches!(op.as_str(), "status" | "recover");
                        let denied = e.code.as_deref() == Some("memory_unknown_project")
                            || matches!(e.status, Some(401 | 403));
                        if denied {
                            this.error = Some(t("memory_team_denied"));
                        } else if op == "status" {
                            eprintln!(
                                "[memória] Consulta do registro da equipe indisponível, HTTP {:?}",
                                e.status
                            );
                        } else {
                            this.error = Some(t(if e.code.as_deref() == Some("memory_conflict") {
                                "memory_team_conflict"
                            } else {
                                "memory_team_failure"
                            }));
                        }
                    }
                    _ => this.refused("memory_beta_scope_changed", cx),
                }
            },
        );
        cx.notify();
    }

    fn accept(&mut self, mut data: Status, op: &str, cx: &mut Context<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        self.selected = None;
        if !data.online
            || !matches!((&data.binding,&data.registry),(Some(b),Some(r)) if b.project==r.project && b.org==r.org && b.name==r.name)
        {
            data.registry = None;
            data.members.clear();
            data.membership_tags.clear();
        }
        self.access = matches!(op, "grant" | "recover") && data.registry.is_some();
        if op == "status" && std::mem::take(&mut self.open_access) {
            let admin = data.registry.as_ref().is_some_and(|r| r.role == "admin");
            self.access = admin && data.binding.as_ref().is_some_and(|b| b.hosted);
        }
        self.recoverable = op == "status" && data.registry.is_none();
        if self.recoverable && !data.online {
            eprintln!("[memória] Consulta do registro da equipe indisponível");
        }
        if op == "draft" {
            self.editor = None;
            if data.draft.is_some() {
                self.notice = Some(t("memory_team_saved"))
            }
        } else if op == "publish" && data.registry.is_some() {
            self.editor = None;
            self.notice = Some(t("memory_team_published"));
        } else if op == "withdraw" && data.registry.is_some() {
            self.notice = Some(t("memory_team_withdrawn"));
        }
        if let Some(editor) = &self.editor
            && editor.remote()
            && !editor.authorized(
                self.status.as_ref().and_then(|s| s.registry.as_ref()),
                data.registry.as_ref(),
                op == "preview",
            )
        {
            self.editor = None;
            if let Some(registry) = data.registry.as_mut() {
                registry.preview = None;
                self.error = Some(t("memory_team_conflict"));
            }
        }
        if data.online {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(VALIDITY).await;
                let _ = this.update(cx, |this, cx| {
                    if this.epoch == epoch {
                        eprintln!("[memória] Validade da consulta da equipe encerrada");
                        this.clear_access(cx)
                    }
                });
            })
            .detach();
        }
        self.status = Some(data);
    }

    // Expirar a exibição não invalida a resposta de uma operação ainda em andamento.
    fn clear_access(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.access = false;
        self.confirm = None;
        if self.editor.as_ref().is_some_and(|e| e.remote()) {
            self.editor = None
        }
        if let Some(data) = self.status.as_mut() {
            data.registry = None;
            data.online = false;
            data.members.clear();
            data.membership_tags.clear();
            data.organizations.clear();
        }
        self.notice = None;
        self.recoverable = false;
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<SharedString>,
        label: String,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        Button::new(id.into())
            .small()
            .outline()
            .label(label)
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
    }

    fn action(
        &self,
        id: impl Into<SharedString>,
        label: String,
        command: Value,
        cx: &mut Context<Self>,
    ) -> Button {
        self.button(id, label, cx, move |this, window, cx| {
            this.send(command.clone(), window, cx)
        })
    }

    fn review(
        &mut self,
        label: &'static str,
        title: String,
        command: Value,
        cx: &mut Context<Self>,
    ) {
        self.confirm = Some(Confirmation {
            title,
            label,
            command,
        });
        cx.notify();
    }
}

impl Registry {
    fn can_publish(&self) -> bool {
        matches!(self.role.as_str(), "publisher" | "admin")
    }
}

fn role_label(role: &str) -> String {
    t(match role {
        "admin" => "memory_team_admin",
        "publisher" => "memory_team_publisher",
        "reader" => "memory_team_reader",
        _ => "memory_team_none",
    })
}

fn account_role(account: &str, role: &str) -> String {
    tr_shared(
        "memory_team_role",
        &[("account", account), ("role", &role_label(role))],
    )
}

fn column() -> Div {
    div().flex().flex_col().min_w_0().gap_2()
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}
