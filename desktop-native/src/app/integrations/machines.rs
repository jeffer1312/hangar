//! Integrações entre máquinas do dono: "Em outras máquinas" (as que moram noutra máquina e chegam por repasse), o
//! bloco "Outras máquinas" do detalhe (repasse por máquina e cópias) e o diálogo "Copiar para…".
use super::*;
use super::mine::setting_line;
use gpui_kit::component::checkbox::Checkbox;

/// Uma integração que outra máquina repassa a esta (C7).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct RemoteIntegration {
    pub id: String,
    pub name: String,
    pub status: IntegrationStatus,
    #[serde(default)]
    pub brand: Option<Brand>,
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default)]
    pub hidden_here: bool,
}

/// Outra máquina do dono, com o que ela repassa; desligada, vem do que o servidor guardou da última vez.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct RemoteMachine {
    pub server_id: String,
    pub name: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub last_seen: Option<String>,
    #[serde(default)]
    pub outdated: bool,
    #[serde(default, deserialize_with = "each_readable")]
    pub integrations: Vec<RemoteIntegration>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::app) enum ShareMode {
    #[default]
    All,
    None,
    Only,
}

/// Para quais máquinas (por `server_id`) a integração daqui é repassada (C3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::app) struct Share {
    #[serde(default)]
    pub mode: ShareMode,
    #[serde(default)]
    pub machines: Vec<String>,
}

impl Share {
    pub(super) fn includes(&self, server_id: &str) -> bool {
        match self.mode {
            ShareMode::All => true,
            ShareMode::None => false,
            ShareMode::Only => self.machines.iter().any(|machine| machine == server_id),
        }
    }
}

/// O último resultado da cópia para uma máquina (C4); status desconhecido de um servidor mais novo cai em `Other`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(in crate::app) struct CopyRecord {
    pub server_id: String,
    pub status: CopyStatus,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CopyStatus {
    Copied,
    Queued,
    OldVersion,
    Conflict,
    LocalOnly,
    PresetUnavailable,
    Failed,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct CopyResults {
    results: Vec<CopyRecord>,
}

/// O repasse depois de ligar (`on`) ou desligar uma máquina; `all` são as máquinas conhecidas agora. Todas ligadas
/// volta a `All` (vale também para máquina que entrar depois); nenhuma, `None`.
pub(super) fn share_after(share: &Share, all: &[String], server_id: &str, on: bool) -> Share {
    let mut chosen: BTreeSet<String> = all.iter().filter(|machine| share.includes(machine)).cloned().collect();
    if share.mode == ShareMode::Only {
        // Máquina fora da frota agora (saiu do peers.json) continua na lista salva.
        chosen.extend(share.machines.iter().cloned());
    }
    if on {
        chosen.insert(server_id.to_owned());
    } else {
        chosen.remove(server_id);
    }
    if all.iter().all(|machine| chosen.contains(machine)) && !all.is_empty() {
        Share { mode: ShareMode::All, machines: Vec::new() }
    } else if chosen.is_empty() {
        Share { mode: ShareMode::None, machines: Vec::new() }
    } else {
        Share { mode: ShareMode::Only, machines: chosen.into_iter().collect() }
    }
}

/// O texto do resultado da cópia para `machine`; `true` quando deu certo ou ficou na fila.
pub(super) fn copy_result_text(status: CopyStatus, machine: &str, id: &str, message: Option<&str>) -> (String, bool) {
    let key = match status {
        CopyStatus::Copied => "integrations_copy_result_copied",
        CopyStatus::Queued => "integrations_copy_result_queued",
        CopyStatus::OldVersion => "integrations_copy_result_old_version",
        CopyStatus::Conflict => "integrations_copy_result_conflict",
        CopyStatus::LocalOnly => "integrations_copy_result_local_only",
        CopyStatus::PresetUnavailable => "integrations_copy_result_preset_unavailable",
        CopyStatus::Failed | CopyStatus::Other => "integrations_copy_result_failed",
    };
    let fallback = tr_shared("integrations_copy_failed", &[]);
    let message = message.filter(|m| !m.trim().is_empty()).unwrap_or(&fallback);
    let text = tr_shared(key, &[("machine", machine), ("id", id), ("message", message)]);
    (text, matches!(status, CopyStatus::Copied | CopyStatus::Queued))
}

/// "desligada · visto há 2 h", ou só "desligada" quando nunca foi vista.
fn offline_text(last_seen: Option<&str>) -> String {
    let ago = last_seen.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).map(|at| {
        crate::app::side::ago((chrono::Utc::now().timestamp() - at.timestamp()).max(0) as f64)
    });
    match ago {
        Some(ago) => tr_shared("integrations_remote_offline_seen", &[("ago", &ago)]),
        None => tr_shared("integrations_remote_offline", &[]),
    }
}

/// O retorno do "Copiar para esta máquina" de `id`, na linha da integração remota.
pub(crate) fn copy_here_feedback(status: CopyStatus, id: &str, message: Option<&str>) -> Feedback {
    let here = tr_shared("integrations_this_machine", &[]);
    let (text, ok) = copy_result_text(status, &here, id, message);
    // A frase começa pelo "esta máquina" do resultado.
    let mut chars = text.chars();
    let text = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or(text);
    if ok { Feedback::Info(text) } else { Feedback::Error(text) }
}

/// A cópia leva a configuração, e processo local ou `localhost` não existe na outra máquina.
pub(super) fn local_only(item: &IntegrationItem) -> bool {
    match &item.transport {
        Transport::LocalStdio { .. } => true,
        Transport::RemoteHttp { url, .. } => is_loopback_http_url(url),
        Transport::Builtin { .. } | Transport::Unreadable | Transport::Unknown => false,
    }
}

/// O Slack troca o token a cada renovação: o diálogo avisa que o novo vai às cópias.
fn rotating(item: &IntegrationItem) -> bool {
    item.preset.as_deref() == Some(SLACK_APP_PRESET) || matches!(&item.transport, Transport::Builtin { service } if service == "slack")
}

/// Etiqueta de estado da linha; `ok` pinta de verde com a bolinha.
fn pill(text: String, ok: bool) -> Div {
    let color = if ok { theme::success() } else { theme::muted() };
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .border_1()
        .border_color(if ok { theme::success().opacity(0.4) } else { theme::border_strong() })
        .text_size(px(11.5))
        .text_color(color)
        .whitespace_nowrap()
        .when(ok, |el| el.child(div().size(px(6.)).rounded_full().bg(color)))
        .child(text)
}

fn feedback_line(id: SharedString, feedback: &Feedback) -> Stateful<Div> {
    let (text, color) = match feedback {
        Feedback::Error(text) => (text.clone(), theme::danger_text()),
        Feedback::Info(text) | Feedback::Pending(text) => (text.clone(), theme::muted()),
    };
    div().id(id).role(Role::Status).text_size(px(12.)).text_color(color).whitespace_normal().child(text)
}

/// "Em outras máquinas": o cabeçalho da seção sobre o `body` (as caixas das máquinas, o "lendo" ou o erro).
pub(crate) fn remote_section_view(body: impl IntoElement) -> Stateful<Div> {
    let head = section_head(
        IconName::Monitor,
        tr_shared("integrations_remote_heading", &[]),
        Some(tr_shared("integrations_remote_hint", &[])),
        None,
        px(0.),
    );
    div().id("integrations-remote").flex().flex_col().gap_2().child(head).child(body)
}

/// A caixa de uma máquina: o estado e a contagem, o aviso de servidor antigo e as `rows` das integrações que ela repassa.
pub(crate) fn remote_machine_view(machine: &RemoteMachine, rows: Vec<AnyElement>) -> Stateful<Div> {
    let mut status = if machine.online { tr_shared("integrations_remote_online", &[]) } else { offline_text(machine.last_seen.as_deref()) };
    if machine.outdated {
        status = format!("{status} · {}", tr_shared("integrations_remote_outdated", &[]));
    }
    let count = machine.integrations.len();
    let count = if count == 1 {
        tr_shared("integrations_remote_count_one", &[])
    } else {
        tr_shared("integrations_remote_count_other", &[("n", &count.to_string())])
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(12.))
        .text_size(px(13.))
        .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(if machine.online { theme::success() } else { theme::faint() }))
        .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(machine.name.clone()))
        .child(div().min_w_0().truncate().text_color(if machine.online { theme::muted() } else { theme::faint() }).child(status))
        .child(div().flex_1())
        .when(!(machine.outdated && machine.integrations.is_empty()), |el| el.child(pill(count, false)));
    let outdated = machine.outdated.then(|| {
        div()
            .px(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_color(theme::settings_card_border())
            .text_size(px(12.5))
            .text_color(theme::warning_text())
            .whitespace_normal()
            .child(tr_shared("integrations_remote_outdated_hint", &[("machine", &machine.name)]))
    });
    let rows: Vec<AnyElement> = if machine.integrations.is_empty() && !machine.outdated {
        vec![
            div()
                .px(px(16.))
                .py(px(10.))
                .border_t_1()
                .border_color(theme::settings_card_border())
                .child(muted(tr_shared("integrations_remote_none_shared", &[])).text_size(px(12.5)))
                .into_any_element(),
        ]
    } else {
        rows
    };
    settings_box()
        .id(SharedString::from(format!("integrations-remote-{}", machine.server_id)))
        .child(head)
        .children(outdated)
        .children(rows)
}

/// O "Usar daqui" de uma integração remota, sem o clique.
pub(crate) fn remote_use_switch(machine: &RemoteMachine, item: &RemoteIntegration, busy: bool) -> Switch {
    let use_label = format!("{} · {}", tr_shared("integrations_remote_use_here", &[]), item.name);
    Switch::new(SharedString::from(format!("integrations-remote-use-{}@{}", item.id, machine.server_id)))
        .checked(!item.hidden_here)
        .disabled(busy)
        .tooltip(tr_shared("integrations_remote_use_here", &[]))
        .accessibility_label(use_label)
}

/// O "Copiar para esta máquina" de uma integração remota, sem o clique; `busy` = cópia em andamento.
pub(crate) fn remote_copy_button(machine: &RemoteMachine, item: &RemoteIntegration, busy: bool) -> Button {
    let can_copy = machine.online && !machine.outdated;
    Button::new(SharedString::from(format!("integrations-remote-copy-{}@{}", item.id, machine.server_id)))
        .ghost()
        .small()
        .loading(busy)
        .disabled(busy || !can_copy)
        .label(tr_shared(if busy { "integrations_remote_copying" } else { "integrations_remote_copy_here" }, &[]))
        .when(!can_copy, |button| {
            button.tooltip(tr_shared(
                if machine.outdated { "integrations_err_owner_outdated" } else { "integrations_remote_copy_here_offline" },
                &[],
            ))
        })
}

/// A linha de uma integração que `machine` repassa: estado, `toggle` (Usar daqui), `copy` e o retorno da última ação.
pub(crate) fn remote_row_view(
    machine: &RemoteMachine,
    item: &RemoteIntegration,
    toggle: impl IntoElement,
    copy: impl IntoElement,
    feedback: Option<&Feedback>,
) -> Stateful<Div> {
    let key = format!("{}@{}", item.id, machine.server_id);
    let (text, ok) = if !machine.online {
        (tr_shared("integrations_remote_offline_pill", &[]), false)
    } else if item.hidden_here {
        (tr_shared("integrations_remote_hidden", &[]), false)
    } else {
        match item.status {
            IntegrationStatus::Ready => (tr_shared("integrations_remote_available", &[]), true),
            IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired => {
                (tr_shared("integrations_remote_needs_login", &[("machine", &machine.name)]), false)
            }
            IntegrationStatus::Disabled => (tr_shared("integrations_remote_disabled", &[("machine", &machine.name)]), false),
            IntegrationStatus::Error => (tr_shared("integrations_remote_error", &[("machine", &machine.name)]), false),
            IntegrationStatus::Unknown => (status_presentation(item.status).0, false),
        }
    };
    let line = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(integration_icon(item.brand.as_ref(), &item.name, false, 30.).when(!machine.online, |el| el.opacity(0.6)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).truncate().child(item.name.clone()))
                .children(item.account_label.clone().map(|account| div().text_size(px(12.)).text_color(theme::muted()).truncate().child(account))),
        )
        .child(pill(text, ok))
        .child(toggle)
        .child(copy);
    div()
        .id(SharedString::from(format!("integrations-remote-row-{key}")))
        .px(px(16.))
        .py(px(10.))
        .border_t_1()
        .border_color(theme::settings_card_border())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(line)
        .children(feedback.map(|fb| feedback_line(SharedString::from(format!("integrations-remote-feedback-{key}")), fb).pl(px(42.))))
}

impl IntegrationsPage {
    /// Lê as outras máquinas (C7). `reset` volta ao "lendo"; depois de uma ação, a lista antiga fica até a nova chegar.
    pub(super) fn load_remote(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_seq += 1;
        let seq = self.remote_seq;
        if reset {
            self.remote = None;
        }
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { api.server_read(&["integrations", "remote"], &[], READ_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                if seq != this.remote_seq {
                    return;
                }
                match remote_list(result) {
                    Ok(list) => this.remote = Some(Ok(list)),
                    Err(msg) if !matches!(this.remote, Some(Ok(_))) => this.remote = Some(Err(msg)),
                    Err(_) => {}
                }
            },
        );
        cx.notify();
    }

    fn remote_machines(&self) -> Option<&[RemoteMachine]> {
        match &self.remote {
            Some(Ok(list)) => Some(list),
            _ => None,
        }
    }

    /// "Usar daqui" (C3b): desligado, os agentes daqui deixam de ver a integração da outra máquina.
    fn set_use_here(&mut self, server_id: String, id: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = format!("{id}@{server_id}");
        if !self.remote_busy.insert(key.clone()) {
            return;
        }
        self.remote_feedback.remove(&key);
        let api = self.api.clone();
        let body = json!({ "key": key, "hidden": !on });
        run(
            &self.runtime,
            async move { api.server_send(reqwest::Method::PUT, &["integrations", "remote", "hidden"], Some(body), MUTATION_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                this.remote_busy.remove(&key);
                match result {
                    Ok(_) => {
                        if let Some(Ok(list)) = this.remote.as_mut()
                            && let Some(found) = list
                                .iter_mut()
                                .filter(|m| m.server_id == server_id)
                                .flat_map(|m| m.integrations.iter_mut())
                                .find(|it| it.id == id)
                        {
                            found.hidden_here = !on;
                        }
                    }
                    Err(error) => {
                        let reason = integrations_failure(&error);
                        this.remote_feedback
                            .insert(key, Feedback::Error(tr_shared("integrations_remote_toggle_failed", &[("reason", &reason)])));
                    }
                }
            },
        );
        cx.notify();
    }

    /// "Copiar para esta máquina": a dona manda a cópia para cá; copiada, ela entra em "Suas integrações".
    fn copy_here(&mut self, server_id: String, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = format!("{id}@{server_id}");
        if !self.remote_busy.insert(key.clone()) {
            return;
        }
        self.remote_feedback.remove(&key);
        let api = self.api.clone();
        let body = json!({ "server_id": server_id, "id": id });
        run(
            &self.runtime,
            async move { api.server_send(reqwest::Method::POST, &["integrations", "remote", "copy-here"], Some(body), TEST_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.remote_busy.remove(&key);
                let feedback = match result.map(|v| serde_json::from_value::<CopyRecord>(v)) {
                    Ok(Ok(done)) => {
                        if done.status == CopyStatus::Copied {
                            this.reload_items(true, window, cx);
                            this.load_remote(false, window, cx);
                        }
                        copy_here_feedback(done.status, &id, done.message.as_deref())
                    }
                    Ok(Err(_)) => Feedback::Error(tr("invalid_response")),
                    Err(error) => Feedback::Error(integrations_failure(&error)),
                };
                this.remote_feedback.insert(key, feedback);
            },
        );
        cx.notify();
    }

    /// Liga ou desliga o repasse de `id` para uma máquina (C3), pelo PATCH de sempre.
    fn set_share(&mut self, id: String, server_id: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.item(&id) else { return };
        let all: Vec<String> = self.remote_machines().unwrap_or_default().iter().map(|m| m.server_id.clone()).collect();
        let share = share_after(&item.share, &all, &server_id, on);
        self.patch_field(id, json!({ "share": share }), window, cx);
    }

    /// "Em outras máquinas": uma caixa por máquina, com o que ela repassa. Sem outra máquina, a seção não aparece.
    pub(super) fn render_remote(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let body = match &self.remote {
            Some(Ok(list)) if list.is_empty() => return None,
            Some(Ok(list)) => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(list.iter().map(|machine| self.render_remote_machine(machine, cx)))
                .into_any_element(),
            Some(Err(err)) => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(alert_banner("integrations-remote-error", if err.is_empty() {
                    tr_shared("integrations_remote_load_error", &[])
                } else {
                    format!("{} {err}", tr_shared("integrations_remote_load_error", &[]))
                }))
                .child(
                    div().child(
                        Button::new("integrations-remote-retry")
                            .outline()
                            .small()
                            .label(tr_shared("integrations_retry", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.load_remote(true, window, cx))),
                    ),
                )
                .into_any_element(),
            None => div()
                .id("integrations-remote-loading")
                .role(Role::Status)
                .child(muted(tr_shared("integrations_remote_loading", &[])))
                .into_any_element(),
        };
        let section = remote_section_view(body);
        // A dica só aparece com outra máquina listada.
        Some(if matches!(self.remote, Some(Ok(_))) {
            popup::anchor(section, crate::tour::anchors::INTEGRATIONS_REMOTE).into_any_element()
        } else {
            section.into_any_element()
        })
    }

    fn render_remote_machine(&self, machine: &RemoteMachine, cx: &mut Context<Self>) -> AnyElement {
        let rows = machine.integrations.iter().map(|item| self.render_remote_row(machine, item, cx)).collect();
        remote_machine_view(machine, rows).into_any_element()
    }

    fn render_remote_row(&self, machine: &RemoteMachine, item: &RemoteIntegration, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("{}@{}", item.id, machine.server_id);
        let busy = self.remote_busy.contains(&key);
        let (toggle_server, toggle_id) = (machine.server_id.clone(), item.id.clone());
        let toggle = remote_use_switch(machine, item, busy).on_click(cx.listener(move |this, on: &bool, window, cx| {
            this.set_use_here(toggle_server.clone(), toggle_id.clone(), *on, window, cx)
        }));
        let (copy_server, copy_id) = (machine.server_id.clone(), item.id.clone());
        let copy = remote_copy_button(machine, item, busy)
            .on_click(cx.listener(move |this, _, window, cx| this.copy_here(copy_server.clone(), copy_id.clone(), window, cx)));
        remote_row_view(machine, item, toggle, copy, self.remote_feedback.get(&key)).into_any_element()
    }

    /// Bloco "Outras máquinas" do detalhe: o repasse para cada máquina do dono, as cópias e o "Copiar para…".
    pub(super) fn render_share(&self, item: &IntegrationItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.clone();
        let locked = self.locked(&id) || item.is_unknown();
        let names: HashMap<&str, &str> =
            self.remote_machines().unwrap_or_default().iter().map(|m| (m.server_id.as_str(), m.name.as_str())).collect();
        let lines: Vec<AnyElement> = match &self.remote {
            None => vec![muted(tr_shared("integrations_remote_loading", &[])).text_size(px(12.5)).into_any_element()],
            Some(Err(_)) => vec![muted(tr_shared("integrations_remote_load_error", &[])).text_size(px(12.5)).into_any_element()],
            Some(Ok(list)) if list.is_empty() => {
                vec![muted(tr_shared("integrations_share_no_machines", &[])).text_size(px(12.5)).into_any_element()]
            }
            Some(Ok(list)) => list
                .iter()
                .map(|machine| {
                    let on = item.share.includes(&machine.server_id);
                    let hint = match (machine.outdated, machine.online, on) {
                        (true, ..) => "integrations_share_outdated",
                        (false, true, true) => "integrations_share_online_on",
                        (false, true, false) => "integrations_share_online_off",
                        (false, false, true) => "integrations_share_offline_on",
                        (false, false, false) => "integrations_share_offline_off",
                    };
                    let (share_id, server_id) = (id.clone(), machine.server_id.clone());
                    let switch = Switch::new(SharedString::from(format!("integrations-share-{id}-{}", machine.server_id)))
                        .checked(on)
                        .disabled(locked)
                        .accessibility_label(tr_shared("integrations_share_toggle", &[("machine", &machine.name)]))
                        .on_click(cx.listener(move |this, on: &bool, window, cx| {
                            this.set_share(share_id.clone(), server_id.clone(), *on, window, cx)
                        }));
                    setting_line(machine.name.clone(), tr_shared(hint, &[]), switch.into_any_element()).into_any_element()
                })
                .collect(),
        };
        let dialog_id = id.clone();
        let copy = Button::new(SharedString::from(format!("integrations-copy-to-{id}")))
            .outline()
            .small()
            .disabled(locked || self.remote_machines().is_none_or(<[RemoteMachine]>::is_empty))
            .label(tr_shared("integrations_copy_to", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.open_copy_dialog(&dialog_id, window, cx)));
        let copies = item.copies.iter().map(|record| {
            let machine = names.get(record.server_id.as_str()).copied().unwrap_or(record.server_id.as_str());
            let (text, color) = match record.status {
                CopyStatus::Copied => (tr_shared("integrations_copies_has_copy", &[("machine", machine)]), theme::muted()),
                CopyStatus::Queued => (tr_shared("integrations_copies_queued", &[("machine", machine)]), theme::muted()),
                CopyStatus::Failed | CopyStatus::Other => (
                    tr_shared(
                        "integrations_copies_failed",
                        &[("machine", machine), ("message", record.message.as_deref().unwrap_or(&tr_shared("integrations_copy_failed", &[])))],
                    ),
                    theme::danger_text(),
                ),
                status => (copy_result_text(status, machine, &item.id, record.message.as_deref()).0, theme::warning_text()),
            };
            div().text_size(px(12.)).text_color(color).whitespace_normal().child(text)
        });
        let copies_line = setting_line(
            tr_shared("integrations_copies_title", &[]),
            tr_shared("integrations_copies_hint", &[]),
            copy.into_any_element(),
        )
        .child(div().mt(px(6.)).flex().flex_col().gap(px(4.)).children(copies));
        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("integrations_share_heading", &[])))
            .child(
                div()
                    .mt(px(3.))
                    .mb(px(6.))
                    .text_size(px(12.5))
                    .text_color(theme::muted())
                    .whitespace_normal()
                    .child(tr_shared("integrations_share_hint", &[("name", &item.name)])),
            )
            .children(lines)
            .child(copies_line)
    }

    fn open_copy_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.item(id).cloned() else { return };
        let targets: Vec<Target> = self
            .remote_machines()
            .unwrap_or_default()
            .iter()
            .map(|m| Target {
                server_id: m.server_id.clone(),
                name: m.name.clone(),
                online: m.online,
                outdated: m.outdated,
                has_copy: has_copy(&item, &m.server_id),
            })
            .collect();
        let title = tr_shared("integrations_copy_to_title", &[("name", &item.name)]);
        let (api, runtime, page) = (self.api.clone(), self.runtime.clone(), cx.entity().downgrade());
        let dialog = cx.new(|_| CopyDialog::new(api, runtime, page, &item, targets));
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).w(px(520.)).title(title.clone()).child(dialog.clone()));
    }
}

/// A máquina já tem cópia do mesmo login: está no grupo, ou a última cópia para ela deu certo (a regra do celular).
fn has_copy(item: &IntegrationItem, server_id: &str) -> bool {
    item.login_members.iter().any(|member| member == server_id)
        || item.copies.iter().any(|copy| copy.server_id == server_id && copy.status == CopyStatus::Copied)
}

/// C7 em lista. Servidor de antes da rota (404/405) não tem outras máquinas a mostrar: lista vazia, não erro.
fn remote_list(result: Result<Value, Failure>) -> Result<Vec<RemoteMachine>, String> {
    match result {
        Err(error) if matches!(error.status, Some(404 | 405)) => Ok(Vec::new()),
        Err(error) => Err(integrations_failure(&error)),
        Ok(value) => each_readable(value).map_err(|_| tr("invalid_response")),
    }
}

struct Target {
    server_id: String,
    name: String,
    online: bool,
    outdated: bool,
    has_copy: bool,
}

impl Target {
    fn pickable(&self) -> bool {
        !self.outdated
    }
}

/// "Copiar para…": as máquinas do dono para marcar; depois de copiar, o resultado de cada uma no lugar dos botões.
struct CopyDialog {
    api: Api,
    runtime: Arc<Runtime>,
    page: WeakEntity<IntegrationsPage>,
    id: String,
    name: String,
    rotating: bool,
    local_only: bool,
    targets: Vec<Target>,
    chosen: BTreeSet<String>,
    sending: bool,
    results: Option<Vec<(String, bool)>>,
    error: Option<String>,
}

impl CopyDialog {
    fn new(api: Api, runtime: Arc<Runtime>, page: WeakEntity<IntegrationsPage>, item: &IntegrationItem, targets: Vec<Target>) -> Self {
        let local_only = local_only(item);
        // Já marcadas: as ligadas que ainda não têm cópia; a desligada fica para a pessoa escolher.
        let chosen = if local_only {
            BTreeSet::new()
        } else {
            targets.iter().filter(|t| t.pickable() && t.online && !t.has_copy).map(|t| t.server_id.clone()).collect()
        };
        Self {
            api,
            runtime,
            page,
            id: item.id.clone(),
            name: item.name.clone(),
            rotating: rotating(item),
            local_only,
            targets,
            chosen,
            sending: false,
            results: None,
            error: None,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.chosen.is_empty() || self.local_only {
            return;
        }
        self.sending = true;
        self.error = None;
        let (api, id) = (self.api.clone(), self.id.clone());
        let body = json!({ "to": self.chosen.iter().collect::<Vec<_>>() });
        run(
            &self.runtime,
            async move { api.server_send(reqwest::Method::POST, &["integrations", &id, "copy"], Some(body), TEST_SECONDS).await },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                this.sending = false;
                match result.map(|v| serde_json::from_value::<CopyResults>(v)) {
                    Ok(Ok(done)) => {
                        this.results = Some(
                            done.results
                                .iter()
                                .map(|r| {
                                    let machine = this
                                        .targets
                                        .iter()
                                        .find(|t| t.server_id == r.server_id)
                                        .map_or(r.server_id.as_str(), |t| t.name.as_str());
                                    copy_result_text(r.status, machine, &this.id, r.message.as_deref())
                                })
                                .collect(),
                        );
                        // As cópias novas aparecem no bloco "Outras máquinas" do detalhe.
                        let _ = this.page.update(cx, |page, cx| page.reload_items(false, window, cx));
                    }
                    Ok(Err(_)) => this.error = Some(tr("invalid_response")),
                    Err(error) => this.error = Some(integrations_failure(&error)),
                }
            },
        );
        cx.notify();
    }
}

impl Render for CopyDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = self.sending || self.results.is_some();
        let rows = self.targets.iter().map(|target| {
            let status = if target.outdated {
                tr_shared("integrations_copy_to_outdated", &[])
            } else if target.has_copy {
                tr_shared("integrations_copy_to_has_copy", &[])
            } else if target.online {
                tr_shared("integrations_copy_to_online", &[])
            } else {
                tr_shared("integrations_copy_to_offline", &[])
            };
            let server_id = target.server_id.clone();
            let check = Checkbox::new(SharedString::from(format!("integrations-copy-to-pick-{}", target.server_id)))
                .label(target.name.clone())
                .checked(self.chosen.contains(&target.server_id))
                .disabled(off || self.local_only || !target.pickable())
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.chosen.insert(server_id.clone());
                    } else {
                        this.chosen.remove(&server_id);
                    }
                    cx.notify();
                }));
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(9.))
                .border_t_1()
                .border_color(theme::border())
                .child(check)
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(if target.online && !target.outdated { theme::muted() } else { theme::faint() })
                        .child(status),
                )
        });
        let note = |text: String, warn: bool| {
            div()
                .mt(px(10.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(theme::inset())
                .border_1()
                .border_color(theme::border())
                .text_size(px(12.))
                .text_color(if warn { theme::warning_text() } else { theme::muted() })
                .whitespace_normal()
                .child(text)
        };
        let mut body = div()
            .id("integrations-copy-to")
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(div().mb(px(12.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr_shared("integrations_copy_to_body", &[])));
        if self.targets.is_empty() {
            body = body.child(muted(tr_shared("integrations_copy_to_no_machines", &[])));
        }
        body = body
            .children(rows)
            .when(self.local_only, |el| el.child(note(tr_shared("integrations_copy_to_local_only", &[]), true)))
            .when(self.rotating && !self.local_only, |el| {
                el.child(note(tr_shared("integrations_copy_to_rotating", &[("name", &self.name)]), false))
            })
            .children(self.results.as_ref().map(|results| {
                div().id("integrations-copy-to-results").role(Role::Status).mt(px(12.)).flex().flex_col().gap(px(4.)).children(
                    results.iter().map(|(text, ok)| {
                        div()
                            .text_size(px(12.5))
                            .text_color(if *ok { theme::text() } else { theme::danger_text() })
                            .whitespace_normal()
                            .child(text.clone())
                    }),
                )
            }))
            .children(self.error.clone().map(|err| div().mt(px(12.)).child(alert("integrations-copy-to-error", err))));
        let buttons = if self.results.is_some() {
            div().child(
                Button::new("integrations-copy-to-close")
                    .primary()
                    .small()
                    .label(tr_shared("integrations_close", &[]))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
        } else {
            div()
                .flex()
                .gap(px(8.))
                .child(
                    Button::new("integrations-copy-to-cancel")
                        .ghost()
                        .small()
                        .disabled(self.sending)
                        .label(tr_shared("integrations_cancel", &[]))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("integrations-copy-to-submit")
                        .primary()
                        .small()
                        .loading(self.sending)
                        .disabled(self.sending || self.chosen.is_empty() || self.local_only)
                        .label(tr_shared(if self.sending { "integrations_remote_copying" } else { "integrations_copy_to_submit" }, &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
        };
        body.child(div().mt(px(16.)).flex().justify_end().child(buttons))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn share_toggles_move_between_all_only_and_none() {
        let all = ids(&["a", "b"]);
        let every = Share::default();
        let only_b = share_after(&every, &all, "a", false);
        assert_eq!(only_b, Share { mode: ShareMode::Only, machines: ids(&["b"]) });
        let none = share_after(&only_b, &all, "b", false);
        assert_eq!(none.mode, ShareMode::None);
        assert_eq!(share_after(&none, &all, "a", true), Share { mode: ShareMode::Only, machines: ids(&["a"]) });
        assert_eq!(share_after(&only_b, &all, "a", true), Share::default());
    }

    #[test]
    fn share_keeps_a_saved_machine_that_left_the_fleet() {
        let saved = Share { mode: ShareMode::Only, machines: ids(&["gone", "a"]) };
        let next = share_after(&saved, &ids(&["a", "b"]), "a", false);
        assert_eq!(next, Share { mode: ShareMode::Only, machines: ids(&["gone"]) });
    }

    #[test]
    fn remote_list_and_copies_read_the_server_contract() {
        let machines: Vec<RemoteMachine> = serde_json::from_value(json!([{
            "server_id": "srv-a", "name": "notebook", "online": false, "last_seen": "2026-12-17T18:00:00Z", "outdated": false,
            "integrations": [{"id": "gmail", "name": "Gmail", "preset": "google-gmail-app", "status": "ready",
                "policy": "read_free_ask_write", "account_label": "a@b.c", "project_bound": false, "hidden_here": true}]
        }]))
        .expect("C7");
        assert!(machines[0].integrations[0].hidden_here);
        let newer = remote_list(Ok(json!([{ "server_id": "srv-a", "name": "a", "integrations": [
            {"id": "x", "name": "X", "status": "from_the_future"}, {"id": "y", "name": "Y", "status": "ready"}] }]))).expect("estado novo");
        let status: Vec<IntegrationStatus> = newer[0].integrations.iter().map(|item| item.status).collect();
        assert_eq!(status, [IntegrationStatus::Unknown, IntegrationStatus::Ready]);
        let item: IntegrationItem = serde_json::from_value(json!({
            "id": "slack", "name": "Slack", "transport": {"kind": "builtin", "service": "slack"},
            "auth": {"kind": "oauth_hangar_app"}, "status": "ready",
            "copies": [{"server_id": "srv-a", "status": "queued", "at": "2026-12-17T18:00:00Z"},
                       {"server_id": "srv-b", "status": "from_the_future", "at": "2026-12-17T18:00:00Z"}]
        }))
        .expect("item com cópias");
        assert_eq!(item.share, Share::default());
        assert_eq!(item.copies[1].status, CopyStatus::Other);
        assert!(rotating(&item) && !local_only(&item));
    }

    #[test]
    fn has_copy_counts_the_login_group_and_a_copy_that_went_through() {
        let item = |extra: Value| -> IntegrationItem {
            let mut body = json!({"id": "slack", "name": "Slack", "transport": {"kind": "builtin", "service": "slack"},
                "auth": {"kind": "oauth_hangar_app"}, "status": "ready"});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(body).expect("item")
        };
        assert!(has_copy(&item(json!({"login_members": ["me", "srv-a"]})), "srv-a"));
        assert!(has_copy(&item(json!({"copies": [{"server_id": "srv-a", "status": "copied", "at": "2026-12-17T18:00:00Z"}]})), "srv-a"));
        assert!(!has_copy(&item(json!({"copies": [{"server_id": "srv-a", "status": "queued", "at": "2026-12-17T18:00:00Z"}]})), "srv-a"));
        assert!(!has_copy(&item(json!({})), "srv-a"));
    }

    #[test]
    fn remote_list_is_empty_on_a_server_without_the_route() {
        let refused = |status| Failure { status: Some(status), detail: "x".into(), retry_after: None, uncertain: false, code: None };
        for status in [404, 405] {
            assert_eq!(remote_list(Err(refused(status))).map(|list| list.len()), Ok(0), "{status}");
        }
        assert!(remote_list(Err(refused(500))).is_err());
    }
}
