//! Tarefas de todas as máquinas próprias numa lista só; leitura, rascunho e cada ação ficam presos à máquina da tarefa.
mod editor;
mod filter;
mod webhook;

use super::settings::{PageHeader, SettingsPage, segments, settings_alert_banner, settings_box, settings_toolbar};
use super::vault::{alert, chip, muted};
use super::*;
use gpui_kit::component::switch::Switch;
use serde::{Deserialize, Serialize};

use editor::Editor;
use filter::Filter;

const FILTERS: [(Filter, &str); 3] = [
    (Filter::All, "scheduled_all"),
    (Filter::Active, "scheduled_active"),
    (Filter::Paused, "scheduled_paused"),
];

fn default_visibility() -> String {
    "visible".into()
}

#[derive(Clone, Deserialize, Serialize)]
struct Task {
    id: String,
    revision: u64,
    name: String,
    prompt: String,
    enabled: bool,
    schedule: Value,
    target: Value,
    #[serde(default = "default_visibility")]
    visibility: String,
    next_run_at: Option<String>,
    last_run_at: Option<String>,
    last_status: String,
    last_error: Option<String>,
    last_session: Option<String>,
    /// O endereço da tarefa com webhook: problema e último aviso.
    #[serde(default)]
    webhook: Option<Value>,
}

/// Tarefa gravada por outra versão, que o servidor não consegue ler: só dá para apagar.
#[derive(Clone, Deserialize)]
struct Unreadable {
    id: String,
    reason: String,
    #[serde(default)]
    name: Option<String>,
}

impl Unreadable {
    fn detail(&self) -> String {
        [self.name.as_deref(), Some(self.id.as_str()), Some(self.reason.as_str())].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Deserialize)]
struct Snapshot {
    tasks: Vec<Task>,
    /// Servidor antigo não manda.
    #[serde(default)]
    unreadable: Vec<Unreadable>,
    server_time: String,
    timezone: String,
    /// Servidor antigo não manda: vale como ligado.
    #[serde(default)]
    automatic: Option<bool>,
    #[serde(default)]
    webhook: Option<webhook::Capability>,
}

#[derive(Default)]
pub(super) struct Scheduled {
    /// Uma página por máquina (chave normalizada): leitura, ações e rascunho dela.
    pages: HashMap<String, Entity<TaskPage>>,
    filter: Filter,
    /// Máquina escolhida no filtro; `None` = todas.
    machine: Option<String>,
    pub(super) chooser: Option<WeakEntity<Editor>>,
}

pub(super) enum Reply {
    ChooseLaunch(Api, WeakEntity<Editor>),
    Launch(Value),
}

struct TaskPage {
    key: String,
    /// Nome da máquina, renovado a cada desenho: o editor o mostra sem ler o `Hangar`.
    name: String,
    api: Api,
    runtime: Arc<Runtime>,
    tx: async_channel::Sender<Envelope>,
    connection: u64,
    host: WeakEntity<Hangar>,
    snapshot: Option<Snapshot>,
    sessions: Option<Result<Vec<Value>, String>>,
    loading: bool,
    load_seq: u64,
    refresh: bool,
    error: Option<String>,
    /// A última leitura ficou sem resposta da máquina.
    offline: bool,
    notice: Option<String>,
    busy: HashSet<String>,
    draft: Option<Entity<Editor>>,
}

/// Como a linha da tarefa mostra a máquina dela.
struct MachineLook {
    name: String,
    icon: IconName,
    color: Hsla,
    timezone: String,
}

/// Resumo enxuto de uma tarefa agendada para o widget da Central.
#[derive(Clone)]
pub(super) struct CentralScheduledItem {
    pub name: String,
    pub enabled: bool,
    pub next_run: Option<String>,
    next_at: Option<i64>,
}

/// Converte um timestamp RFC 3339 para o fuso informado (ou local) e devolve `(epoch_s, rótulo)`.
fn format_central_next_run(raw: &str, timezone: &str, now_ts: i64) -> (Option<i64>, String) {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return (None, raw.to_owned());
    };
    let ts = parsed.timestamp();
    let label = if let Ok(zone) = timezone.parse::<chrono_tz::Tz>() {
        let local_dt = parsed.with_timezone(&zone);
        let today = chrono::DateTime::from_timestamp(now_ts, 0)
            .map(|dt| dt.with_timezone(&zone).date_naive());
        if today == Some(local_dt.date_naive()) {
            local_dt.format("%H:%M").to_string()
        } else {
            local_dt.format("%d/%m %H:%M").to_string()
        }
    } else {
        let local_dt = parsed.with_timezone(&chrono::Local);
        let today = chrono::DateTime::from_timestamp(now_ts, 0)
            .map(|dt| dt.with_timezone(&chrono::Local).date_naive());
        if today == Some(local_dt.date_naive()) {
            local_dt.format("%H:%M").to_string()
        } else {
            local_dt.format("%d/%m %H:%M").to_string()
        }
    };
    (Some(ts), label)
}

pub(super) enum CentralScheduledState {
    Loading,
    Error(String),
    Ready(Vec<CentralScheduledItem>),
}

impl Hangar {
    /// Lê as tarefas agendadas das máquinas conectadas para o widget da Central, sem abrir a página de Configurações.
    pub(super) fn central_scheduled_state(&mut self, window: &mut Window, cx: &mut Context<Self>) -> CentralScheduledState {
        let pages = self.scheduled_pages(window, cx);
        if pages.is_empty() {
            return CentralScheduledState::Ready(Vec::new());
        }
        let mut items = Vec::new();
        let mut any_loading = false;
        let mut first_error = None;
        let mut any_snapshot = false;
        for page in &pages {
            let state = page.read(cx);
            if state.loading { any_loading = true; }
            if let Some(err) = &state.error && first_error.is_none() {
                first_error = Some(err.clone());
            }
            if let Some(snapshot) = &state.snapshot {
                any_snapshot = true;
                let now_ts = chrono::Utc::now().timestamp();
                for task in &snapshot.tasks {
                    let (next_at, next_run) = match task.next_run_at.as_deref() {
                        Some(raw) => {
                            let (ts, label) = format_central_next_run(raw, &snapshot.timezone, now_ts);
                            (ts, Some(label))
                        }
                        None => (None, None),
                    };
                    items.push(CentralScheduledItem {
                        name: task.name.clone(),
                        enabled: task.enabled,
                        next_run,
                        next_at,
                    });
                }
            }
        }
        if !any_snapshot && any_loading {
            return CentralScheduledState::Loading;
        }
        if !any_snapshot && let Some(err) = first_error {
            return CentralScheduledState::Error(err);
        }
        items.sort_by(|a, b| {
            b.enabled
                .cmp(&a.enabled)
                .then_with(|| a.next_at.is_none().cmp(&b.next_at.is_none()))
                .then_with(|| a.next_at.cmp(&b.next_at))
                .then_with(|| a.name.cmp(&b.name))
        });
        CentralScheduledState::Ready(items)
    }

    /// Abre diretamente Configurações › Tarefas agendadas já acionando o editor de nova tarefa quando possível.
    pub(super) fn open_central_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(super::settings::Page::Scheduled, window, cx);
        let pages = self.scheduled_pages(window, cx);
        if let Some(page) = pages.into_iter().find(|p| p.read(cx).snapshot.is_some()) {
            page.update(cx, |page, cx| page.open_editor(None, window, cx));
        }
    }

    pub(super) fn scheduled_opened(&mut self, cx: &mut Context<Self>) {
        self.scheduled.machine = None;
        for page in self.scheduled.pages.values() {
            page.update(cx, |page, _| page.refresh = true);
        }
        cx.notify();
    }

    /// "Abrir tarefa agendada" da linha: a tela já filtrada na máquina da sessão.
    pub(super) fn open_scheduled_on(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(super::settings::Page::Scheduled, window, cx);
        self.scheduled.machine = Some(servers::norm(server));
        cx.notify();
    }

    /// As máquinas próprias ligadas, a ativa primeiro, com a conexão de cada uma. Convite fica de fora: as tarefas são do dono.
    fn scheduled_machines(&self, cx: &App) -> Vec<(String, Api)> {
        let active = self.active_key();
        let mut list: Vec<(String, Api)> = self
            .server_choices()
            .into_iter()
            .filter_map(|s| {
                // A página guarda a rota já escolhida; credencial trocada na configuração vence a dela.
                let api = self.machine_api(&s.key).or_else(|| {
                    let configured = Api::new(&s.address, &s.token).ok();
                    match self.scheduled.pages.get(&s.key).map(|page| page.read(cx).api.clone()) {
                        Some(cached) if configured.as_ref().is_none_or(|c| cached.same_credential(c)) => Some(cached),
                        _ => configured,
                    }
                })?;
                Some((s.key, api))
            })
            .collect();
        match list.iter().position(|(key, _)| *key == active) {
            Some(at) => {
                let first = list.remove(at);
                list.insert(0, first);
            }
            // A ativa ainda fora da lista gravada entra do mesmo jeito.
            None if !active.is_empty() && !self.active_invite() => {
                if let Some(api) = self.api.clone() {
                    list.insert(0, (active, api));
                }
            }
            None => {}
        }
        list
    }

    /// As páginas das máquinas na ordem da lista, criadas na primeira vez e com a conexão de agora.
    fn scheduled_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Entity<TaskPage>> {
        let connection = self.connection;
        let mut pages = Vec::new();
        for (key, api) in self.scheduled_machines(cx) {
            let name = self.machine_tag_of(&key).name;
            let page = if let Some(page) = self.scheduled.pages.get(&key) {
                page.clone()
            } else {
                let (runtime, tx, host) = (self.runtime.clone(), self.tx.clone(), cx.entity().downgrade());
                let page = cx.new(|_| TaskPage {
                    key: key.clone(),
                    name: name.clone(),
                    api: api.clone(),
                    runtime,
                    tx,
                    connection,
                    host,
                    snapshot: None,
                    sessions: None,
                    loading: false,
                    load_seq: 0,
                    refresh: true,
                    error: None,
                    offline: false,
                    notice: None,
                    busy: HashSet::new(),
                    draft: None,
                });
                // A lista de todas as máquinas é desenhada aqui: o que muda numa página redesenha a tela.
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                self.scheduled.pages.insert(key.clone(), page.clone());
                page
            };
            page.update(cx, |page, cx| {
                // Outro token no mesmo endereço: o que foi lido com o anterior não vale, e a leitura recomeça.
                if !page.api.same_credential(&api) {
                    (page.snapshot, page.sessions, page.error, page.notice) = (None, None, None, None);
                    page.refresh = true;
                }
                page.api = api.clone();
                page.connection = connection;
                page.name = name;
                if let Some(draft) = &page.draft {
                    draft.update(cx, |draft, _| {
                        draft.api = api.clone();
                        draft.connection = connection;
                    });
                }
                if page.refresh {
                    page.refresh = false;
                    page.load(window, cx);
                }
            });
            pages.push(page);
        }
        pages
    }

    /// Para o editor de tarefa nova: cada máquina com a página dela e se já dá para criar ali (lida e sem outro rascunho).
    fn scheduled_choices(&self, me: &Entity<Editor>, cx: &App) -> Vec<(Entity<TaskPage>, String, IconName, bool)> {
        self.scheduled_machines(cx)
            .into_iter()
            .filter_map(|(key, _)| {
                let page = self.scheduled.pages.get(&key)?.clone();
                let ready = {
                    let state = page.read(cx);
                    state.snapshot.is_some() && state.draft.as_ref().is_none_or(|draft| draft == me)
                };
                let tag = self.machine_tag_of(&key);
                Some((page, tag.name, tag.icon, ready))
            })
            .collect()
    }

    pub(super) fn render_scheduled(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SettingsPage {
        let pages = self.scheduled_pages(window, cx);
        if pages.is_empty() {
            return SettingsPage::new(
                PageHeader::new(t("scheduled_title")).lead(t("scheduled_intro")),
                muted(t("scheduled_load_failed")),
            );
        }
        let keys: Vec<String> = pages.iter().map(|page| page.read(cx).key.clone()).collect();
        if self.scheduled.machine.as_ref().is_some_and(|machine| !keys.contains(machine)) {
            self.scheduled.machine = None;
        }
        let shown: Vec<Entity<TaskPage>> = pages
            .iter()
            .zip(&keys)
            .filter(|(_, key)| filter::shows_machine(self.scheduled.machine.as_deref(), key))
            .map(|(page, _)| page.clone())
            .collect();
        let header = self.scheduled_header(&pages, &shown, cx);
        let body = self.scheduled_body(&shown, pages.len() > 1, cx);
        SettingsPage::new(header, body)
    }

    fn scheduled_header(&self, pages: &[Entity<TaskPage>], shown: &[Entity<TaskPage>], cx: &mut Context<Self>) -> PageHeader {
        let loading = shown.iter().any(|page| page.read(cx).loading);
        // Tarefa nova: o rascunho novo guardado, senão a máquina do filtro, senão a primeira que respondeu.
        let new_page = pages
            .iter()
            .find(|page| page.read(cx).draft.as_ref().is_some_and(|draft| draft.read(cx).id.is_none()))
            .or_else(|| shown.iter().find(|page| page.read(cx).snapshot.is_some()))
            .or_else(|| pages.iter().find(|page| page.read(cx).snapshot.is_some()))
            .cloned();
        let refresh_pages = shown.to_vec();
        let refresh = Button::new("scheduled-refresh")
            .outline()
            .small()
            .icon(IconName::RefreshCw)
            .label(t("scheduled_refresh"))
            .disabled(loading)
            .on_click(move |_, window, cx| {
                for page in &refresh_pages {
                    page.update(cx, |page, cx| page.load(window, cx));
                }
            });
        let new_task = Button::new("scheduled-new")
            .primary()
            .small()
            .icon(IconName::Plus)
            .label(t("scheduled_new"))
            .disabled(new_page.is_none())
            .on_click(move |_, window, cx| {
                if let Some(page) = &new_page {
                    page.update(cx, |page, cx| page.open_editor(None, window, cx));
                }
            });
        let labels = FILTERS.map(|(_, key)| t(key));
        let selected = FILTERS.iter().position(|(f, _)| *f == self.scheduled.filter).unwrap_or(0);
        let filters = segments(
            "scheduled-filter",
            &labels,
            selected,
            labels.len(),
            false,
            String::new(),
            move |this, n, _, cx| {
                this.scheduled.filter = FILTERS[n].0;
                cx.notify();
            },
            cx,
        );
        let machine_filter = (pages.len() > 1).then(|| {
            let choices: Vec<(String, String, IconName)> = pages
                .iter()
                .map(|page| {
                    let key = page.read(cx).key.clone();
                    let tag = self.machine_tag_of(&key);
                    (key, tag.name, tag.icon)
                })
                .collect();
            let current = self.scheduled.machine.clone();
            let label = current
                .as_ref()
                .and_then(|current| choices.iter().find(|(key, ..)| key == current))
                .map_or_else(|| t("scheduled_all_machines"), |(_, name, _)| name.clone());
            let weak = cx.entity().downgrade();
            machine_filter_button(label)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let all = weak.clone();
                    let mut menu = sidebar::menu_style(menu).item(
                        PopupMenuItem::new(t("scheduled_all_machines"))
                            .checked(current.is_none())
                            .on_click(move |_, _, cx| {
                                let _ = all.update(cx, |this, cx| {
                                    this.scheduled.machine = None;
                                    cx.notify();
                                });
                            }),
                    );
                    for (key, name, icon) in &choices {
                        let (weak, key) = (weak.clone(), key.clone());
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .icon(icon.clone())
                                .checked(current.as_ref() == Some(&key))
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.scheduled.machine = Some(key.clone());
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                })
        });
        // Fuso no cabeçalho só quando é um só; com fusos diferentes, cada linha diz o da máquina dela.
        let mut zones: Vec<String> = shown
            .iter()
            .filter_map(|page| page.read(cx).snapshot.as_ref().map(|s| s.timezone.clone()))
            .collect();
        zones.dedup();
        let zone = (zones.len() == 1).then(|| zones.remove(0)).map(|zone| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(26.))
                .px(px(9.))
                .rounded(px(7.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::inset())
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(chrome::small_icon(IconName::Globe, 13., theme::faint()))
                .child(tr_shared("scheduled_timezone", &[("timezone", &zone)]))
        });
        PageHeader::new(t("scheduled_title")).lead(t("scheduled_intro"))
            .action(refresh)
            .action(popup::anchor(div(), crate::tour::anchors::SCHEDULED_NEW).child(new_task))
            .toolbar(settings_toolbar(
                div().flex().flex_wrap().items_center().gap_2().child(filters)
                    .children(machine_filter.map(|button| popup::anchor(div(), crate::tour::anchors::SCHEDULED_MACHINES).child(button))),
                div().children(zone),
            ))
    }

    /// A lista única: avisos de cada máquina em cima e as tarefas de todas as mostradas numa caixa só.
    fn scheduled_body(&self, shown: &[Entity<TaskPage>], multi: bool, cx: &mut Context<Self>) -> Div {
        let filter = self.scheduled.filter;
        let mut body = div().flex().flex_col().gap_4();
        let mut rows: Vec<AnyElement> = Vec::new();
        let (mut loaded, mut loading) = (false, false);
        for page in shown {
            let (key, automatic_off, webhook_off, notice, error, offline, busy, tasks, unreadable, timezone) = {
                let state = page.read(cx);
                (
                    state.key.clone(),
                    state.snapshot.as_ref().is_some_and(|s| s.automatic == Some(false)),
                    state.snapshot.as_ref().filter(|s| s.automatic != Some(false) && s.tasks.iter().any(|task| task.schedule["kind"] == "webhook"))
                        .and_then(|s| s.webhook.as_ref()).filter(|webhook| !webhook.available)
                        .map(|webhook| webhook::capability_text(webhook.reason.as_deref())),
                    state.notice.clone(),
                    state.error.clone(),
                    state.offline,
                    state.loading,
                    state.snapshot.as_ref().map(|s| {
                        s.tasks.iter().filter(|task| filter.includes(task.enabled)).cloned().collect::<Vec<_>>()
                    }),
                    // Não se sabe se a ilegível está ativa ou pausada: só entra em "Todas".
                    state.snapshot.as_ref().filter(|_| filter == Filter::All).map(|s| s.unreadable.clone()).unwrap_or_default(),
                    state.snapshot.as_ref().map(|s| s.timezone.clone()).unwrap_or_default(),
                )
            };
            loading |= busy;
            let tag = self.machine_tag_of(&key);
            // Com várias máquinas, o aviso diz de qual é.
            let of = |text: String| if multi { format!("{} · {text}", tag.name) } else { text };
            // A automação desligada no servidor: as tarefas ficam salvas, mas nada roda sozinho.
            if automatic_off {
                body = body.child(
                    settings_alert_banner(theme::Alert::Warning, of(t("scheduled_automatic_off")))
                        .id(SharedString::from(format!("scheduled-automatic-off-{key}")))
                        .role(Role::Alert),
                );
            }
            if let Some(text) = webhook_off {
                body = body.child(
                    settings_alert_banner(theme::Alert::Warning, of(text))
                        .id(SharedString::from(format!("scheduled-webhook-off-{key}")))
                        .role(Role::Alert),
                );
            }
            if let Some(notice) = notice {
                body = body.child(
                    settings_alert_banner(theme::Alert::Info, of(notice))
                        .id(SharedString::from(format!("scheduled-notice-{key}")))
                        .role(Role::Status),
                );
            }
            if let Some(error) = error {
                let (alert, text) = if offline {
                    (theme::Alert::Warning, tr_shared("scheduled_machine_offline", &[("machine", &tag.name)]))
                } else {
                    (theme::Alert::Danger, of(error))
                };
                let retry = page.clone();
                body = body
                    .child(
                        settings_alert_banner(alert, text)
                            .id(SharedString::from(format!("scheduled-error-{key}")))
                            .role(Role::Alert),
                    )
                    .child(
                        Button::new(SharedString::from(format!("scheduled-retry-{key}")))
                            .outline()
                            .small()
                            .label(t("scheduled_retry"))
                            .self_start()
                            .on_click(move |_, window, cx| retry.update(cx, |page, cx| page.load(window, cx))),
                    );
            }
            // O aviso de fora do ar diz que as tarefas dela somem até voltar: a leitura antiga não fica à vista.
            let Some(tasks) = tasks.filter(|_| !offline) else { continue };
            loaded = true;
            let look = MachineLook {
                name: tag.name.clone(),
                icon: tag.icon.clone(),
                color: tag.color.unwrap_or_else(theme::faint),
                timezone,
            };
            for task in &tasks {
                rows.push(page.update(cx, |page, cx| page.row(task, &look, cx)));
            }
            for row in &unreadable {
                rows.push(page.update(cx, |page, cx| page.unreadable_row(row, &look, cx)));
            }
        }
        if loading {
            body = body.child(
                div()
                    .id("scheduled-loading")
                    .role(Role::Status)
                    .child(muted(t("scheduled_loading"))),
            );
        }
        if loaded {
            body = if rows.is_empty() {
                body.child(
                    settings_box().child(
                        div()
                            .py(px(46.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(chrome::small_icon(IconName::Clock, 28., theme::faint()))
                            .child(div().text_base().child(t("scheduled_empty")))
                            .child(muted(t("scheduled_empty_hint"))),
                    ),
                )
            } else {
                body.child(settings_box().children(rows))
            };
        }
        body.child(muted(t("scheduled_runs_closed")))
    }

    pub(super) fn receive_scheduled(
        &mut self,
        reply: Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match reply {
            Reply::ChooseLaunch(api, editor) => {
                self.scheduled.chooser = Some(editor);
                self.open_scheduled_launch(api, window, cx);
            }
            Reply::Launch(target) => {
                if let Some(editor) = self.scheduled.chooser.take() {
                    let _ = editor.update(cx, |editor, cx| {
                        editor.target = keep_session_name(&editor.target, target);
                        editor.choosing = false;
                        cx.notify();
                    });
                    window.close_dialog(cx);
                }
            }
        }
        cx.notify();
    }
}

/// A tela de abertura não mostra o nome que o agente deu à conversa: trocar a pasta ou o modelo não o apaga.
fn keep_session_name(old: &Value, mut new: Value) -> Value {
    if let Some(name) = old.get("session_name") {
        new["session_name"] = name.clone();
    }
    new
}

impl TaskPage {
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        self.loading = true;
        self.error = None;
        // As sessões só servem ao editor: a lista de tarefas não espera a leitura delas.
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { Ok(api.server_read(&["sessions"], &[], 20).await) },
            window,
            cx,
            move |this, result, _, cx| {
                if seq != this.load_seq {
                    return;
                }
                let sessions = match result {
                    Ok(sessions) => sessions.map_err(|e| failure(&e)).and_then(|v| {
                        serde_json::from_value::<Vec<Value>>(v).map_err(|_| tr("invalid_response"))
                    }),
                    Err(error) => Err(failure(&error)),
                };
                // O editor aberto antes da leitura chegar recebe as sessões dela.
                if let Some(draft) = this.draft.clone() {
                    draft.update(cx, |editor, cx| editor.set_sessions(sessions.clone(), cx));
                }
                this.sessions = Some(sessions);
            },
        );
        let api = self.api.clone();
        run(
            &self.runtime,
            // Sem o parâmetro, o servidor esconde a tarefa com webhook: o app antigo não a entende.
            async move { Ok(api.server_read(&["scheduled-tasks"], &[("webhooks", "1")], 20).await) },
            window,
            cx,
            move |this, result, _, _| {
                if seq != this.load_seq {
                    return;
                }
                this.loading = false;
                this.offline = false;
                let tasks = match result {
                    Ok(tasks) => tasks,
                    Err(error) => {
                        this.error = Some(failure(&error));
                        return;
                    }
                };
                // Sem status, a máquina não respondeu; com status, ela respondeu e recusou.
                this.offline = tasks.as_ref().is_err_and(|error| error.status.is_none());
                match tasks.and_then(|v| {
                    serde_json::from_value::<Snapshot>(v)
                        .map_err(|_| Failure::local(tr("invalid_response")))
                }) {
                    Ok(snapshot) => this.snapshot = Some(snapshot),
                    Err(error) => this.error = Some(failure(&error)),
                }
            },
        );
        cx.notify();
    }

    fn open_editor(&mut self, task: Option<Task>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        // Fechar a folha mantém o rascunho. Ao pedir outra tarefa, a pessoa precisa escolher descartá-lo.
        if let Some(draft) = self.draft.clone() {
            if draft.read(cx).id != task.as_ref().map(|t| t.id.clone()) {
                let weak = cx.entity().downgrade();
                confirmation(
                    window,
                    cx,
                    t("scheduled_discard_title"),
                    vec![t("scheduled_discard_body")],
                    "scheduled_keep_editing",
                    "scheduled_discard",
                    move |window, cx| {
                        let _ = weak.update(cx, |page, _| {
                            page.draft = None;
                        });
                        let (weak, task) = (weak.clone(), task.clone());
                        window.on_next_frame(move |window, cx| {
                            let _ = weak.update(cx, |page, cx| page.open_editor(task, window, cx));
                        });
                    },
                );
                return;
            }
            self.show_editor(draft, window, cx);
            return;
        }
        let (api, runtime, page, tx, connection) = (
            self.api.clone(),
            self.runtime.clone(),
            cx.entity().downgrade(),
            self.tx.clone(),
            self.connection,
        );
        let (timezone, server_time) = (snapshot.timezone.clone(), snapshot.server_time.clone());
        let webhooks = snapshot.webhook.clone();
        let sessions = self.sessions.as_ref().cloned();
        let (key, name) = (self.key.clone(), self.name.clone());
        let editor = cx.new(|cx| {
            Editor::new(
                api,
                runtime,
                page,
                tx,
                connection,
                key,
                name,
                task,
                timezone,
                server_time,
                sessions,
                webhooks,
                window,
                cx,
            )
        });
        self.draft = Some(editor.clone());
        self.show_editor(editor, window, cx);
    }

    fn show_editor(&self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, move |d, _, cx| {
            let busy = editor.read(cx).saving;
            let submit = editor.clone();
            // Esc/fechar conserva o rascunho da máquina; Cancelar também avisa antes de descartar.
            popup::dialog(d)
                .title(t(if editor.read(cx).id.is_some() {
                    "scheduled_edit"
                } else {
                    "scheduled_new"
                }))
                .w(px(660.))
                .max_w_full()
                .overlay_closable(false)
                .keyboard(!busy)
                .close_button(!busy)
                .on_ok(move |_, window, cx| {
                    submit.update(cx, |editor, cx| editor.save(window, cx));
                    false
                })
                .child(editor.clone())
                .on_close({
                    let editor = editor.clone();
                    move |_, _, cx| {
                        // A máquina pode ter mudado com a folha aberta: o aviso vai à página de agora.
                        let page = editor.read(cx).page.clone();
                        let _ = page.update(cx, |page, cx| {
                            if page.draft.is_some() {
                                page.notice = Some(t("scheduled_draft_kept"));
                                cx.notify();
                            }
                        });
                    }
                })
        });
    }

    fn action(
        &mut self,
        task: Task,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert(task.id.clone()) {
            return;
        }
        self.error = None;
        self.notice = None;
        let api = self.api.clone();
        let id = task.id.clone();
        run(
            &self.runtime,
            async move {
                match action {
                    "run" => {
                        api.server_send(
                            reqwest::Method::POST,
                            &["scheduled-tasks", &id, "run"],
                            None,
                            30,
                        )
                        .await
                    }
                    "delete" => {
                        api.server_send_query(
                            reqwest::Method::DELETE,
                            &["scheduled-tasks", &id],
                            &[("revision", &task.revision.to_string())],
                            None,
                            20,
                        )
                        .await
                    }
                    _ => {
                        api.server_send(
                            reqwest::Method::PATCH,
                            &["scheduled-tasks", &id, "enabled"],
                            Some(json!({"enabled":!task.enabled,"revision":task.revision})),
                            20,
                        )
                        .await
                    }
                }
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove(&task.id);
                match result {
                    Ok(_) => {
                        this.notice = Some(t(match action {
                            "run" => "scheduled_run_started",
                            "delete" => "scheduled_deleted",
                            _ => "scheduled_saved",
                        }));
                        this.load(window, cx);
                    }
                    Err(error) => {
                        this.error = Some(if action == "run" && error.uncertain {
                            t("scheduled_status_uncertain")
                        } else {
                            failure(&error)
                        })
                    }
                }
            },
        );
        cx.notify();
    }

    fn confirm_delete(&self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        confirmation(
            window,
            cx,
            t("scheduled_delete_title"),
            vec![task.name.clone(), t("scheduled_delete_body")],
            "scheduled_keep",
            "scheduled_confirm_delete",
            move |window, cx| {
                let _ = weak.update(cx, |page, cx| {
                    page.action(task.clone(), "delete", window, cx)
                });
            },
        );
    }

    fn delete_unreadable(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(id.clone()) {
            return;
        }
        self.error = None;
        self.notice = None;
        let (api, key) = (self.api.clone(), id.clone());
        run(
            &self.runtime,
            // Sem revisão: ela está no corpo que o servidor não lê.
            async move { api.server_send(reqwest::Method::DELETE, &["scheduled-tasks", &key], None, 20).await },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove(&id);
                match result {
                    Ok(_) => {
                        this.notice = Some(t("scheduled_deleted"));
                        this.load(window, cx);
                    }
                    Err(error) => this.error = Some(failure(&error)),
                }
            },
        );
        cx.notify();
    }

    /// A tarefa que o servidor não consegue ler: diz qual é e por quê, e só oferece apagar.
    fn unreadable_row(&self, row: &Unreadable, machine: &MachineLook, cx: &mut Context<Self>) -> AnyElement {
        let (id, detail, weak) = (row.id.clone(), row.detail(), cx.entity().downgrade());
        let delete = Button::new(SharedString::from(format!("scheduled-delete-{}", row.id)))
            .ghost()
            .small()
            .icon(IconName::Trash)
            .accessibility_label(t("scheduled_delete"))
            .disabled(self.busy.contains(&row.id))
            .on_click(move |_, window, cx| {
                let (id, weak) = (id.clone(), weak.clone());
                confirmation(
                    window,
                    cx,
                    t("scheduled_delete_title"),
                    vec![detail.clone(), t("scheduled_delete_body")],
                    "scheduled_keep",
                    "scheduled_confirm_delete",
                    move |window, cx| {
                        let _ = weak.update(cx, |page, cx| page.delete_unreadable(id.clone(), window, cx));
                    },
                );
            });
        row_frame(SharedString::from(format!("scheduled-row-{}", row.id)))
            .px_4()
            .hover(|el| el.bg(theme::hover()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(machine_label(
                        format!("scheduled-machine-{}", row.id),
                        machine.icon.clone(),
                        machine.color,
                        machine.name.clone(),
                        tr_shared("scheduled_timezone", &[("timezone", &machine.timezone)]),
                    ))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(t("scheduled_unreadable")),
                    )
                    .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(row.detail())),
            )
            .child(delete)
            .into_any_element()
    }

    fn row(&self, task: &Task, machine: &MachineLook, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy.contains(&task.id);
        let toggle_task = task.clone();
        let edit = task.clone();
        let run_task = task.clone();
        let delete_task = task.clone();
        let webhook = (task.schedule["kind"] == "webhook").then(|| task.clone());
        let schedule = schedule_label(
            &task.schedule,
            self.snapshot
                .as_ref()
                .map(|s| s.timezone.as_str())
                .unwrap_or("UTC"),
        );
        let next = task
            .next_run_at
            .as_deref()
            .map(|v| {
                tr_shared(
                    "scheduled_next",
                    &[(
                        "time",
                        &display_time(
                            v,
                            self.snapshot
                                .as_ref()
                                .map(|s| s.timezone.as_str())
                                .unwrap_or("UTC"),
                        ),
                    )],
                )
            })
            .unwrap_or_else(|| {
                t(if task.enabled && webhook.is_some() {
                    "scheduled_webhook_waiting"
                } else if task.enabled {
                    "scheduled_not_scheduled"
                } else {
                    "scheduled_status_paused"
                })
            });
        let status = t(&format!("scheduled_status_{}", task.last_status));
        let last = task
            .last_run_at
            .as_deref()
            .map(|v| {
                tr_shared(
                    "scheduled_last",
                    &[(
                        "time",
                        &display_time(
                            v,
                            self.snapshot
                                .as_ref()
                                .map(|s| s.timezone.as_str())
                                .unwrap_or("UTC"),
                        ),
                    )],
                )
            });
        let last_line = if webhook.is_some() {
            let zone = self.snapshot.as_ref().map_or("UTC", |s| s.timezone.as_str());
            task.webhook.as_ref().and_then(|w| w["last_at"].as_str())
                .map(|at| tr_shared("scheduled_webhook_last", &[("time", &display_time(at, zone))]))
        } else {
            last
        };
        let is_webhook = webhook.is_some();
        let weak = cx.entity().downgrade();
        let menu = Button::new(SharedString::from(format!("scheduled-actions-{}", task.id)))
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label(t("scheduled_actions"))
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (edit, run_task, delete_task) =
                    (edit.clone(), run_task.clone(), delete_task.clone());
                let (edit_weak, run_weak, delete_weak) = (weak.clone(), weak.clone(), weak.clone());
                let menu = sidebar::menu_style(menu)
                    .item(
                        PopupMenuItem::new(t("scheduled_edit"))
                            .icon(IconName::Pencil)
                            .on_click(move |_, window, cx| {
                                let _ = edit_weak.update(cx, |page, cx| {
                                    page.open_editor(Some(edit.clone()), window, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(t("scheduled_run_now"))
                            .icon(IconName::Play)
                            .on_click(move |_, window, cx| {
                                let _ = run_weak.update(cx, |page, cx| {
                                    page.action(run_task.clone(), "run", window, cx)
                                });
                            }),
                    );
                let menu = if let Some(task) = webhook.clone() {
                    let (received, received_weak, rotate_weak) = (task.clone(), weak.clone(), weak.clone());
                    menu.item(PopupMenuItem::new(t("scheduled_webhook_deliveries")).icon(IconName::Bell).on_click(move |_, window, cx| {
                        let _ = received_weak.update(cx, |page, cx| page.show_deliveries(&received, window, cx));
                    }))
                    .item(PopupMenuItem::new(t("scheduled_webhook_rotate")).icon(IconName::RotateCw).on_click(move |_, window, cx| {
                        let _ = rotate_weak.update(cx, |page, cx| page.confirm_rotate(task.clone(), "scheduled_webhook_rotate_body", window, cx));
                    }))
                } else {
                    menu
                };
                menu.separator()
                    .item(
                        PopupMenuItem::new(t("scheduled_delete"))
                            .icon(IconName::Trash)
                            .on_click(move |_, window, cx| {
                                let _ = delete_weak.update(cx, |page, cx| {
                                    page.confirm_delete(delete_task.clone(), window, cx)
                                });
                            }),
                    )
            });
        let text = row_text(
            task.name.clone(),
            if is_webhook { webhook::prompt_text(&task.prompt) } else { task.prompt.clone() },
            if is_webhook { IconName::Link } else { IconName::Clock },
            schedule,
            next,
            match last_line {
                Some(last) => format!("{status} · {last}"),
                None => status,
            },
            task.enabled,
        )
        .children(
            task.webhook.as_ref().and_then(|w| w["problem"].as_str())
                .map(|problem| settings_alert_banner(theme::Alert::Danger, webhook::problem_text(problem))),
        )
        .children(
            task.last_error
                .clone()
                .map(|error| settings_alert_banner(theme::Alert::Danger, error)),
        );
        let destination = if task.target["kind"] == "session" {
            task.target["name"].as_str().unwrap_or_default().to_owned()
        } else {
            [
                task.target["launch"]["cwd"].as_str().unwrap_or_default(),
                task.target["launch"]["provider"]
                    .as_str()
                    .unwrap_or_default(),
            ]
            .join(" · ")
        };
        let last_session = task.last_session.clone();
        let key = self.key.clone();
        let host = self.host.clone();
        let open = last_session.map(|name| {
            Button::new(SharedString::from(format!("scheduled-open-{}", task.id)))
                .outline()
                .small()
                .label(t("scheduled_last_session"))
                .self_start()
                .on_click(move |_, window, cx| {
                    open_session(&host, &key, &name, None, window, cx);
                })
        });
        // O destino é caminho ou nome de conversa: em fonte fixa, num chip, para não se confundir com o pedido.
        let destination = (!destination.is_empty()).then(|| {
            div().flex().min_w_0().child(
                div()
                    .min_w_0()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::inset())
                    .font_family(theme::MONO)
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .truncate()
                    .child(destination),
            )
        });
        let zone = tr_shared("scheduled_timezone", &[("timezone", &machine.timezone)]);
        let machine_label = machine_label(
            format!("scheduled-machine-{}", task.id),
            machine.icon.clone(),
            machine.color,
            machine.name.clone(),
            zone,
        );
        let badge = if task.enabled {
            chip(t("scheduled_enable"), theme::success_text(), theme::success().alpha(0.14))
        } else {
            chip(t("scheduled_status_paused"), theme::muted(), theme::inset())
        };
        let visibility_badge = match task.visibility.as_str() {
            "hidden" => Some(chip(t("scheduled_badge_hidden"), theme::muted(), theme::inset())),
            "hidden_notify" => Some(chip(t("scheduled_badge_hidden_notify"), theme::accent_text(), theme::accent().alpha(0.12))),
            _ => None,
        };
        row_frame(SharedString::from(format!("scheduled-row-{}", task.id)))
            .px_4()
            .hover(|el| el.bg(theme::hover()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(machine_label)
                    .child(text)
                    .children(destination)
                    .children(open),
            )
            .child(
                div()
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(visibility_badge)
                    .child(badge),
            )
            .child(
                Switch::new(SharedString::from(format!("scheduled-toggle-{}", task.id)))
                    .checked(task.enabled)
                    .disabled(busy)
                    .accessibility_label(t(if task.enabled {
                        "scheduled_pause"
                    } else {
                        "scheduled_activate"
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.action(toggle_task.clone(), "toggle", window, cx)
                    })),
            )
            .child(menu)
            .into_any_element()
    }
}

/// O filtro de máquina do cabeçalho, sem o menu: a tela põe as máquinas, a novidade só o desenha.
pub(crate) fn machine_filter_button(label: String) -> Button {
    Button::new("scheduled-machine-filter")
        .outline()
        .small()
        .icon(IconName::Monitor)
        .label(label)
        .dropdown_caret(true)
}

/// A máquina da tarefa na linha: ícone e cor da etiqueta, nome, e o fuso dela na dica.
pub(crate) fn machine_label(id: String, icon: IconName, color: Hsla, name: String, tip: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .gap(px(5.))
        .text_xs()
        .text_color(theme::muted())
        .child(chrome::small_icon(icon, 12., color))
        .child(name)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
}

/// Linha de tarefa: a divisória fica em cima e a da primeira some sob a borda da caixa, como nas linhas de ajuste.
pub(crate) fn row_frame(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .mt(px(-1.))
        .py(px(18.))
        .flex()
        .items_start()
        .gap(px(14.))
        .border_t_1()
        .border_color(theme::border())
}

pub(crate) fn row_text(
    name: String,
    prompt: String,
    icon: IconName,
    schedule: String,
    next: String,
    last: String,
    enabled: bool,
) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(7.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(name),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme::muted())
                .whitespace_normal()
                .child(prompt),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .text_xs()
                .child(chrome::small_icon(icon, 13., theme::faint()))
                .child(schedule)
                .child(
                    div()
                        .text_color(if enabled {
                            theme::accent_text()
                        } else {
                            theme::muted()
                        })
                        .child(next),
                ),
        )
        .child(div().text_xs().text_color(theme::muted()).child(last))
}

/// Fecha os Ajustes e abre a conversa; `created` é a recém-aberta, que a lista ainda não traz.
fn open_session(host: &WeakEntity<Hangar>, key: &str, name: &str, created: Option<SessionInfo>, window: &mut Window, cx: &mut App) {
    let _ = host.update(cx, |this, cx| {
        let listed = this.sessions_of(key).iter().find(|s| s.name == name).cloned();
        if let Some(session) = listed.or(created) {
            this.close_settings(window, cx);
            this.select_on(key, session, window, cx);
        } else {
            window.push_notification(Notification::warning(t("scheduled_unavailable_session")), cx);
        }
    });
}

fn t(key: &str) -> String {
    tr_shared(key, &[])
}
fn failure(error: &Failure) -> String {
    if error.status == Some(409)
        && error
            .code
            .as_deref()
            .is_some_and(|code| code == "scheduled_revision_conflict")
    {
        t("scheduled_revision_conflict")
    } else {
        tr_shared(
            "scheduled_operation_failed",
            &[("error", &Hangar::fetch_failure(error))],
        )
    }
}
fn display_time(value: &str, timezone: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| {
            if let Ok(zone) = timezone.parse::<chrono_tz::Tz>() {
                date.with_timezone(&zone)
                    .format("%d/%m/%Y %H:%M")
                    .to_string()
            } else {
                date.format("%d/%m/%Y %H:%M %:z").to_string()
            }
        })
        .unwrap_or_else(|| value.to_owned())
}
fn schedule_label(schedule: &Value, timezone: &str) -> String {
    match schedule["kind"].as_str() {
        Some("once") => tr_shared(
            "scheduled_schedule_once",
            &[(
                "time",
                &display_time(schedule["at"].as_str().unwrap_or_default(), timezone),
            )],
        ),
        Some("webhook") => webhook::schedule_text(schedule),
        Some("interval") => tr_shared(
            "scheduled_schedule_interval",
            &[("minutes", &schedule["minutes"].to_string())],
        ),
        _ => {
            let days: Vec<_> = schedule["weekdays"]
                .as_array()
                .map(|days| {
                    days.iter()
                        .filter_map(Value::as_u64)
                        .map(|day| weekday(day as usize))
                        .collect()
                })
                .unwrap_or_default();
            tr_shared(
                "scheduled_schedule_weekly",
                &[
                    ("days", &days.join(", ")),
                    ("time", schedule["time"].as_str().unwrap_or_default()),
                ],
            )
        }
    }
}
pub(super) fn weekday(day: usize) -> String {
    t([
        "scheduled_weekday_sun",
        "scheduled_weekday_mon",
        "scheduled_weekday_tue",
        "scheduled_weekday_wed",
        "scheduled_weekday_thu",
        "scheduled_weekday_fri",
        "scheduled_weekday_sat",
    ][day.min(6)])
}

fn confirmation(
    window: &mut Window,
    cx: &mut App,
    title: String,
    lines: Vec<String>,
    cancel: &'static str,
    accept: &'static str,
    approve: impl Fn(&mut Window, &mut App) + 'static,
) {
    let approve = std::rc::Rc::new(approve);
    window.open_dialog(cx, move |d, _, _| {
        let (enter, click) = (approve.clone(), approve.clone());
        popup::dialog(d)
            .title(title.clone())
            .children(
                lines
                    .iter()
                    .cloned()
                    .map(|line| div().text_sm().whitespace_normal().child(line)),
            )
            .overlay_closable(false)
            .on_ok(move |_, window, cx| {
                window.close_dialog(cx);
                enter(window, cx);
                false
            })
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("scheduled-confirm-cancel")
                            .outline()
                            .label(t(cancel))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("scheduled-confirm-accept")
                            .primary()
                            .label(t(accept))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                click(window, cx);
                            }),
                    ),
            )
    });
}

#[cfg(test)]
mod unreadable_tests {
    use super::Snapshot;
    use serde_json::{from_value, json};

    #[test]
    fn a_new_launch_keeps_the_conversation_name_the_task_had() {
        let launched = json!({"kind": "new", "launch": {"cwd": "/b"}, "worktree": false});
        let named = json!({"kind": "new", "launch": {"cwd": "/a"}, "worktree": false, "session_name": "video-{{body.id}}"});
        assert_eq!(super::keep_session_name(&named, launched.clone())["session_name"], "video-{{body.id}}");
        assert_eq!(super::keep_session_name(&json!({"kind": "session", "name": "x"}), launched.clone()), launched);
    }

    /// O servidor antigo não manda a lista à parte; o novo diz qual tarefa e por quê.
    #[test]
    fn unreadable_tasks_are_optional_and_say_which_and_why() {
        let base = json!({"tasks": [], "server_time": "2026-11-13T12:00:00+00:00", "timezone": "UTC"});
        assert!(from_value::<Snapshot>(base.clone()).unwrap().unreadable.is_empty());
        let mut newer = base;
        newer["unreadable"] = json!([{"id": "a1", "reason": "unknown variant", "name": "Resumo"}, {"id": "b2", "reason": "EOF"}]);
        let details: Vec<_> = from_value::<Snapshot>(newer).unwrap().unreadable.iter().map(|row| row.detail()).collect();
        assert_eq!(details, ["Resumo · a1 · unknown variant", "b2 · EOF"]);
    }
}

#[cfg(test)]
mod central_scheduled_tests {
    use super::format_central_next_run;

    #[test]
    fn converts_utc_next_run_to_machine_timezone_and_includes_date_for_other_day() {
        // 2026-11-13T12:00:00Z = 09:00 em America/Sao_Paulo (-03:00).
        let now_ts = chrono::DateTime::parse_from_rfc3339("2026-11-13T12:00:00+00:00").unwrap().timestamp();
        let (ts_today, label_today) = format_central_next_run("2026-11-13T18:30:00+00:00", "America/Sao_Paulo", now_ts);
        let (ts_tomorrow, label_tomorrow) = format_central_next_run("2026-11-14T11:00:00+00:00", "America/Sao_Paulo", now_ts);
        assert_eq!(label_today, "15:30");
        assert_eq!(label_tomorrow, "14/11 08:00");
        assert!(ts_today < ts_tomorrow);
    }
}
