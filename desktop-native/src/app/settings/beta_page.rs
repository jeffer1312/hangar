//! Página Beta: os recursos em teste ficam juntos aqui, cada um desligado até a pessoa ligar.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArdiaOp {
    Read,
    Poll,
    Save,
    Reconcile,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct ArdiaJob {
    pub kind: String,
    pub step: String,
    pub done: bool,
    pub error: Option<ArdiaJobError>,
    pub outcome: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct ArdiaJobError {
    pub code: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct ArdiaStatus {
    #[serde(default)]
    pub enabled: bool,
    pub state: String,
    pub version: Option<String>,
    #[serde(default)]
    pub cli_installed: bool,
    #[serde(default)]
    pub skill_installed: bool,
    #[serde(default)]
    pub platform_supported: bool,
    pub job: Option<ArdiaJob>,
    #[serde(default)]
    pub auto_update: bool,
    /// Ausente em servidor antigo e em instalação que o Hangar não sabe atualizar: a linha não aparece.
    #[serde(default)]
    pub update: Option<ArdiaUpdate>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(super) struct ArdiaUpdate {
    pub state: String,
    pub latest: String,
    pub command: String,
    pub detail: String,
}

impl ArdiaStatus {
    fn installed(&self) -> bool { self.state != "absent" }
    fn running(&self) -> bool { self.job.as_ref().is_some_and(|job| !job.done) }
    /// A atualização automática tem linha própria e não ocupa a da instalação.
    fn installing(&self) -> bool { self.job.as_ref().is_some_and(|job| !job.done && job.kind != "update") }
    fn checking_update(&self) -> bool { self.update.as_ref().is_some_and(|update| matches!(update.state.as_str(), "checking" | "updating")) }
    /// Depende de a pessoa fechar o Ardia ou rodar o comando mostrado.
    fn waiting_person(&self) -> bool { self.update.as_ref().is_some_and(|update| matches!(update.state.as_str(), "waiting_close" | "no_permission")) }
    /// Em quanto tempo reler o estado; `None` quando ele não muda sozinho.
    fn poll_after(&self, page_open: bool) -> Option<Duration> {
        if self.running() || self.checking_update() { return Some(Duration::from_secs(1)); }
        (page_open && self.waiting_person()).then_some(Duration::from_secs(15))
    }
}

impl Hangar {
    pub(in crate::app) fn render_beta(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let a = appearance::get();
        // O Code Mode já ligado pelo settings.json do Claude vale em toda sessão: a opção aparece marcada e travada.
        self.ask_code_mode_settings(cx);
        self.ask_session_options(cx);
        self.ask_coordination_beta(cx);
        self.ask_ardia_status(cx);
        let from_settings = self.settings_ui.code_mode_settings.is_some_and(|(_, on)| on);
        let server = self.settings_ui.session_options.and_then(|(_, options)| options);
        // Sem a leitura do servidor, ou com uma gravação no ar, o Code Mode fica travado.
        let busy = server.is_none() || self.settings_ui.session_options_saving == Some(self.connection);
        let coord_server = self.settings_ui.coordination_beta
            .filter(|(connection, _)| *connection == self.connection)
            .and_then(|(_, on)| on);
        let coord_busy = coord_server.is_none() || self.settings_ui.coordination_beta_saving == Some(self.connection);
        // O desenho da conversa é deste computador e muda mesmo com o servidor fora; o servidor recebe a escolha
        // quando puder.
        let conversation = segments("conversation-beta", &[tr("settings_conversation_beta_off"), tr("settings_conversation_beta_on")],
            a.conversation_beta as usize, 2, false, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| this.choose_conversation(index == 1, cx), cx);
        // A abertura só liga o Code Mode com a Conversa nova do servidor ligada; antes da leitura vale a cópia daqui.
        let server_beta = server.map_or(a.conversation_beta, |o| o.conversation_beta);
        // Ligado pelos ajustes do Claude: travado, mas com "Ligado" marcado.
        let code_mode = segments("code-mode", &[tr("settings_code_mode_off"), tr("settings_code_mode_on")],
            (server.map_or(a.claude_code_mode, |o| o.code_mode) || from_settings) as usize,
            if server_beta { 2 } else { 0 }, from_settings || busy, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| this.change_session_options(BetaChange::CodeMode(index == 1), cx), cx);
        let central = segments("central-beta", &[tr("settings_central_beta_off"), tr("settings_central_beta_on")],
            a.central_beta as usize, 2, false, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.central_beta = index == 1;
                this.apply_appearance(next, true, cx);
            }, cx);
        let coordination = segments("coordination-beta", &[tr("settings_coordination_beta_off"), tr("settings_coordination_beta_on")],
            coord_server.unwrap_or(false) as usize, 2, coord_busy, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| this.change_coordination_beta(index == 1, cx), cx);
        let hint = self.settings_ui.session_options_error.clone()
            .unwrap_or_else(|| tr(if from_settings { "settings_code_mode_settings" } else { "settings_code_mode_hint" }));
        let (ardia_hint, ardia_enabled, ardia_control) = self.ardia_beta_row(cx);
        let ardia_update = self.ardia_update_row(cx);
        let auto_login = segments("auto-browser-login-beta", &[tr("settings_code_mode_off"), tr("settings_code_mode_on")],
            a.auto_browser_login as usize, 2, false, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.auto_browser_login = index == 1;
                this.apply_appearance(next, true, cx);
            }, cx);
        let coord_hint = self.settings_ui.coordination_beta_error.clone()
            .unwrap_or_else(|| tr("settings_coordination_beta_hint"));
        let mut rows = settings_box()
            .child(self.row(IconName::LayoutDashboard, "settings_central_beta", Some(tr("settings_central_beta_hint")), true, central))
            .child(self.row(IconName::MessageSquare, "settings_conversation_beta", Some(tr("settings_conversation_beta_hint")), true, conversation))
            .child(self.row(IconName::Code, "settings_code_mode", Some(hint), server_beta, code_mode))
            .child(self.row(IconName::Globe, "settings_ardia_beta", Some(ardia_hint), ardia_enabled, ardia_control))
            .children(ardia_update.map(|(hint, control)| self.row(IconName::Download, "settings_ardia_update", Some(hint), true, control)))
            .child(self.row(IconName::Users, "settings_coordination_beta", Some(coord_hint), true, coordination));
        #[cfg(not(target_os = "macos"))]
        {
            rows = rows.child(self.row(IconName::Key, "settings_auto_browser_login", Some(tr("settings_auto_browser_login_desc")), true, auto_login));
        }
        #[cfg(target_os = "macos")]
        let _ = auto_login;
        SettingsPage::new(self.page_top("settings_page_beta", tr("settings_beta_lead")), div().flex().flex_col().gap_3().child(rows))
    }

    fn ardia_beta_row(&self, cx: &mut Context<Self>) -> (String, bool, AnyElement) {
        let status = self.settings_ui.ardia_status.as_ref()
            .filter(|(connection, _)| *connection == self.connection)
            .and_then(|(_, status)| status.as_ref());
        let error = self.settings_ui.ardia_error.as_ref()
            .filter(|(connection, _)| *connection == self.connection)
            .map(|(_, text)| text.clone());
        let saving = self.settings_ui.ardia_saving == Some(self.connection);
        let Some(status) = status else {
            let hint = error.unwrap_or_else(|| tr("settings_ardia_beta_loading"));
            let control = Button::new("ardia-loading").outline().xsmall().label(tr("settings_ardia_beta_checking")).disabled(true).into_any_element();
            return (hint, false, control);
        };
        if status.installing() {
            let step = status.job.as_ref().map(|j| j.step.as_str()).unwrap_or("download");
            let hint = error.unwrap_or_else(|| ardia_step_text(step));
            let control = Button::new("ardia-installing").primary().xsmall().label(tr("settings_ardia_beta_installing")).disabled(true).into_any_element();
            return (hint, true, control);
        }
        let job_error = status.job.as_ref().and_then(|j| j.error.as_ref()).map(|e| e.detail.clone());
        if !status.installed() {
            let hint = error.or(job_error).unwrap_or_else(|| {
                if status.platform_supported { tr("settings_ardia_beta_absent") } else { tr("settings_ardia_beta_unsupported") }
            });
            let can_install = status.platform_supported && !saving;
            let control = Button::new("ardia-install").primary().xsmall().icon(IconName::Download)
                .label(tr("settings_ardia_beta_install")).disabled(!can_install)
                .on_click(cx.listener(|this, _, _, cx| this.install_ardia(cx)))
                .into_any_element();
            return (hint, status.platform_supported, control);
        }
        let hint = error.or(job_error).unwrap_or_else(|| {
            let ver = status.version.as_deref().unwrap_or("Ardia");
            if status.cli_installed {
                tr("settings_ardia_beta_ready").replace("{version}", ver)
            } else {
                tr("settings_ardia_beta_no_cli").replace("{version}", ver)
            }
        });
        let toggle = segments("ardia-beta", &[tr("settings_code_mode_off"), tr("settings_code_mode_on")],
            status.enabled as usize, 2, saving, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| this.toggle_ardia(index == 1, cx), cx);
        (hint, true, toggle)
    }

    fn ardia_update_row(&self, cx: &mut Context<Self>) -> Option<(String, AnyElement)> {
        let status = self.settings_ui.ardia_status.as_ref()
            .filter(|(connection, _)| *connection == self.connection)
            .and_then(|(_, status)| status.as_ref())?;
        let update = status.update.as_ref()?;
        let saving = self.settings_ui.ardia_saving == Some(self.connection);
        let control = segments("ardia-update", &[tr("settings_code_mode_off"), tr("settings_code_mode_on")],
            status.auto_update as usize, 2, saving, tr("settings_next_version"),
            |this: &mut Hangar, index, _: &mut Window, cx| this.save_ardia(serde_json::json!({"auto_update": index == 1}), cx), cx);
        Some((ardia_update_text(update, status.version.as_deref().unwrap_or_default()), control))
    }

    /// Lê o estado do Ardia no servidor conectado (uma vez por conexão, e a cada 1 s durante uma instalação).
    pub(in crate::app) fn ask_ardia_status(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.ardia_status.as_ref().is_some_and(|(connection, _)| *connection == self.connection) { return; }
        self.fetch_ardia_status(ArdiaOp::Read, cx);
    }

    /// Revalida o estado do Ardia sem apagar o último valor conhecido (reconexão ou reabertura do Beta).
    pub(in crate::app) fn refresh_ardia_status(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.ardia_saving == Some(self.connection) { return; }
        self.fetch_ardia_status(ArdiaOp::Read, cx);
    }

    fn next_ardia_seq(&mut self) -> u64 {
        self.settings_ui.ardia_seq = self.settings_ui.ardia_seq.wrapping_add(1);
        self.settings_ui.ardia_seq
    }

    fn fetch_ardia_status(&mut self, op: ArdiaOp, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let seq = self.next_ardia_seq();
        if self.settings_ui.ardia_status.as_ref().is_none_or(|(owner, _)| *owner != connection) {
            self.settings_ui.ardia_status = Some((connection, None));
        }
        let task = self.runtime.spawn(async move { api.server_read(&["ardia"], &[], 10).await });
        self.handle_ardia_reply(connection, seq, task, op, cx);
    }

    fn toggle_ardia(&mut self, on: bool, cx: &mut Context<Self>) {
        self.save_ardia(serde_json::json!({"enabled": on}), cx);
    }

    fn save_ardia(&mut self, body: serde_json::Value, cx: &mut Context<Self>) {
        if self.settings_ui.ardia_saving == Some(self.connection) { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let seq = self.next_ardia_seq();
        self.settings_ui.ardia_poll = None;
        self.settings_ui.ardia_saving = Some(connection);
        self.settings_ui.ardia_error = None;
        cx.notify();
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::PUT, &["ardia"], Some(body), 15).await
        });
        self.handle_ardia_reply(connection, seq, task, ArdiaOp::Save, cx);
    }

    fn install_ardia(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.ardia_saving == Some(self.connection) { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let seq = self.next_ardia_seq();
        self.settings_ui.ardia_poll = None;
        self.settings_ui.ardia_saving = Some(connection);
        self.settings_ui.ardia_error = None;
        cx.notify();
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::POST, &["ardia", "install"], Some(serde_json::json!({"enable": true})), 15).await
        });
        self.handle_ardia_reply(connection, seq, task, ArdiaOp::Save, cx);
    }

    fn handle_ardia_reply(&self, connection: u64, seq: u64, task: tokio::task::JoinHandle<Result<serde_json::Value, crate::api::Failure>>, op: ArdiaOp, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(crate::api::Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.settings_ui.ardia_seq != seq { return; }
                let save = matches!(op, ArdiaOp::Save);
                if save && this.settings_ui.ardia_saving == Some(connection) { this.settings_ui.ardia_saving = None; }
                match result.and_then(|value| serde_json::from_value::<ArdiaStatus>(value).map_err(|e| crate::api::Failure::local(format!("invalid_response: {e}")))) {
                    Ok(status) => {
                        let installing = status.installing();
                        let poll = status.poll_after(this.settings == Some(Page::Beta));
                        let enabled = status.enabled;
                        let changed = this.settings_ui.ardia_status.as_ref()
                            .and_then(|(c, prev)| (*c == connection).then_some(prev.as_ref()).flatten())
                            .is_none_or(|prev| prev.enabled != status.enabled || prev.state != status.state || prev.installing() != installing);
                        this.settings_ui.ardia_status = Some((connection, Some(status)));
                        // A atualização automática em curso não diz se a gravação que falhou chegou: o erro dela fica.
                        if matches!(op, ArdiaOp::Read | ArdiaOp::Save) || installing || changed {
                            this.settings_ui.ardia_error = None;
                        }
                        // Só sincroniza a escolha local do app desktop com o servidor desta mesma máquina.
                        if this.api.as_ref().is_some_and(Api::is_loopback) {
                            let mut next = appearance::get();
                            if next.ardia_browser != enabled {
                                next.ardia_browser = enabled;
                                this.apply_appearance(next, true, cx);
                            }
                        }
                        if let Some(delay) = poll {
                            this.schedule_ardia_poll(connection, delay, cx);
                        } else {
                            this.settings_ui.ardia_poll = None;
                        }
                    }
                    Err(error) => {
                        this.settings_ui.ardia_poll = None;
                        let msg = if error.status == Some(404) { tr("settings_ardia_beta_server_old") } else { Hangar::fetch_failure(&error) };
                        let still_running = this.settings_ui.ardia_status.as_ref()
                            .is_some_and(|(c, s)| *c == connection && s.as_ref().is_some_and(|s| s.poll_after(this.settings == Some(Page::Beta)).is_some()));
                        let known = this.settings_ui.ardia_status.as_ref().is_some_and(|(c, s)| *c == connection && s.is_some());
                        if matches!(op, ArdiaOp::Poll | ArdiaOp::Read) && error.status != Some(404) && (still_running || known) {
                            // Falha de acompanhamento com estado já na tela: ele fica, e a falha vai ao diário e ao log.
                            let line = format!("[ardia] acompanhamento do Ardia falhou: {msg}");
                            eprintln!("{line}");
                            crate::log_line(&line);
                            if still_running { this.schedule_ardia_poll(connection, Duration::from_secs(3), cx); }
                        } else {
                            if !matches!(op, ArdiaOp::Reconcile) {
                                this.settings_ui.ardia_error = Some((connection, msg));
                            }
                            if save && error.status != Some(404) {
                                // Resultado incerto de PUT/POST (ex.: resposta perdida após iniciar instalação): reconcilia via GET.
                                this.fetch_ardia_status(ArdiaOp::Reconcile, cx);
                            } else if error.status != Some(404) && still_running {
                                this.schedule_ardia_poll(connection, Duration::from_secs(3), cx);
                            } else if error.status != Some(404) && this.settings_ui.ardia_status.as_ref().is_some_and(|(c, s)| *c == connection && s.is_none()) {
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor().timer(Duration::from_secs(30)).await;
                                    this.update(cx, |this, cx| if this.settings_ui.ardia_status.as_ref().is_some_and(|(c, s)| *c == connection && s.is_none()) {
                                        this.settings_ui.ardia_status = None;
                                        cx.notify();
                                    }).ok();
                                }).detach();
                            }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    /// Estado atual da Nova coordenação no servidor conectado (`false` até confirmar ou em falha).
    pub(in crate::app) fn coordination_beta_enabled(&self) -> bool {
        self.settings_ui.coordination_beta
            .filter(|(connection, _)| *connection == self.connection)
            .and_then(|(_, on)| on)
            .unwrap_or(false)
    }

    /// Uma leitura por conexão da flag Beta "Nova coordenação" (`/api/coordination/beta`).
    pub(in crate::app) fn ask_coordination_beta(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.coordination_beta.is_some_and(|(connection, _)| connection == self.connection) { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        self.settings_ui.coordination_beta = Some((connection, None));
        let task = self.runtime.spawn(async move { api.read_coordination_beta().await });
        self.coordination_beta_reply(connection, task, false, cx);
    }

    fn change_coordination_beta(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings_ui.coordination_beta_saving == Some(self.connection) { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        self.settings_ui.coordination_beta_saving = Some(connection);
        cx.notify();
        let task = self.runtime.spawn(async move { api.save_coordination_beta(enabled).await });
        self.coordination_beta_reply(connection, task, true, cx);
    }

    fn coordination_beta_reply(
        &self,
        connection: u64,
        task: tokio::task::JoinHandle<Result<bool, crate::api::Failure>>,
        save: bool,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(crate::api::Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if save && this.settings_ui.coordination_beta_saving == Some(connection) {
                    this.settings_ui.coordination_beta_saving = None;
                }
                if this.connection != connection { cx.notify(); return; }
                match result {
                    Ok(enabled) => {
                        this.settings_ui.coordination_beta = Some((connection, Some(enabled)));
                        this.settings_ui.coordination_beta_error = None;
                        this.sync_rows(cx);
                    }
                    Err(error) => {
                        this.settings_ui.coordination_beta_error = Some(Hangar::fetch_failure(&error));
                        if this.settings_ui.coordination_beta == Some((connection, None)) {
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(Duration::from_secs(30)).await;
                                this.update(cx, |this, cx| if this.connection == connection && this.settings_ui.coordination_beta == Some((connection, None)) {
                                    this.settings_ui.coordination_beta = None;
                                    this.ask_coordination_beta(cx);
                                    cx.notify();
                                }).ok();
                            }).detach();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn schedule_ardia_poll(&mut self, connection: u64, delay: Duration, cx: &mut Context<Self>) {
        self.settings_ui.ardia_poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                this.fetch_ardia_status(ArdiaOp::Poll, cx);
            });
        }));
    }

    /// Uma leitura por conexão das opções que o servidor aplica a toda abertura.
    fn ask_session_options(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.session_options.is_some_and(|(connection, _)| connection == self.connection) { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        self.settings_ui.session_options = Some((connection, None));
        let look = appearance::get();
        let local = crate::api::SessionOptions { conversation_beta: look.conversation_beta, code_mode: look.claude_code_mode };
        let task = self.runtime.spawn(async move { api.read_session_options(local).await });
        self.options_reply(connection, task, false, cx);
    }

    fn options_reply(&self, connection: u64, task: tokio::task::JoinHandle<Result<crate::api::SessionOptions, crate::api::Failure>>, save: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // A tarefa que some é falha como outra: com aviso e nova tentativa, nunca a linha travada calada.
            let result = task.await.unwrap_or_else(|error| Err(crate::api::Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if save && this.settings_ui.session_options_saving == Some(connection) { this.settings_ui.session_options_saving = None; }
                if this.connection != connection { cx.notify(); return; }
                match result {
                    Ok(options) => {
                        (this.settings_ui.session_options, this.settings_ui.session_options_error) = (Some((connection, Some(options))), None);
                        // A cópia do Code Mode é a que vai a um servidor que ainda não tem a escolha: acompanha a
                        // gravação confirmada. O desenho da conversa nunca muda pelo servidor.
                        let mut next = appearance::get();
                        if save && next.claude_code_mode != options.code_mode {
                            next.claude_code_mode = options.code_mode;
                            this.apply_appearance(next, true, cx);
                        }
                        this.flush_conversation(cx);
                    }
                    Err(error) => {
                        this.settings_ui.session_options_error = Some(Hangar::fetch_failure(&error));
                        // Sem leitura boa a linha fica travada: libera nova leitura depois de uma espera.
                        if this.settings_ui.session_options == Some((connection, None)) {
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(Duration::from_secs(30)).await;
                                this.update(cx, |this, cx| if this.settings_ui.session_options == Some((connection, None)) {
                                    this.settings_ui.session_options = None;
                                    cx.notify();
                                }).ok();
                            }).detach();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn choose_conversation(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut next = appearance::get();
        next.conversation_beta = on;
        self.apply_appearance(next, true, cx);
        self.settings_ui.conversation_pending = Some((self.connection, on));
        self.flush_conversation(cx);
    }

    /// A Conversa nova escolhida aqui vai ao servidor assim que ele tiver leitura boa e nenhuma gravação no ar, e
    /// só deixa de estar pendente quando o servidor confirma: gravação que falha volta na próxima resposta boa.
    fn flush_conversation(&mut self, cx: &mut Context<Self>) {
        // Só no servidor da conexão em que a pessoa escolheu: outro servidor tem a escolha dele.
        let Some((_, on)) = self.settings_ui.conversation_pending.filter(|(owner, _)| *owner == self.connection) else { return };
        // Com uma gravação no ar o valor do servidor ainda vai mudar: compara de novo quando ela responder.
        if self.settings_ui.session_options_saving == Some(self.connection) { return; }
        let server = self.settings_ui.session_options.filter(|(connection, _)| *connection == self.connection).and_then(|(_, options)| options);
        if server.is_some_and(|o| o.conversation_beta == on) {
            self.settings_ui.conversation_pending = None;
            return;
        }
        self.change_session_options(BetaChange::Conversation(on), cx);
    }

    /// Grava no servidor; a resposta dele é o que fica marcado, e a falha aparece na linha.
    fn change_session_options(&mut self, change: BetaChange, cx: &mut Context<Self>) {
        let server = self.settings_ui.session_options.filter(|(connection, _)| *connection == self.connection).and_then(|(_, options)| options);
        let Some(next) = options_to_save(server, self.settings_ui.session_options_saving == Some(self.connection), change) else { return };
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        self.settings_ui.session_options_saving = Some(connection);
        cx.notify();
        let task = self.runtime.spawn(async move { api.save_session_options(next, false).await });
        self.options_reply(connection, task, true, cx);
    }

    /// Uma consulta por conexão: o settings.json do servidor diz se o Code Mode já está ligado lá. Até a resposta, e
    /// com falha, a opção fica livre; a falha não é resposta e libera nova consulta depois de uma espera.
    fn ask_code_mode_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.code_mode_settings.is_some_and(|(connection, _)| connection == self.connection) { return; }
        let connection = self.connection;
        self.settings_ui.code_mode_settings = Some((connection, false));
        self.server_get(vec!["claude".into(), "code-mode".into()], Vec::new(), 10, cx, move |this, result, cx| {
            // 404 é servidor sem a rota (versão antiga): resposta definitiva, não falha a repetir.
            let answer = match result {
                Ok(value) => value["settings"].as_bool(),
                Err(failure) => (failure.status == Some(404)).then_some(false),
            };
            match answer {
                Some(on) => this.settings_ui.code_mode_settings = Some((connection, on)),
                None => cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(30)).await;
                    this.update(cx, |this, cx| if this.settings_ui.code_mode_settings == Some((connection, false)) {
                        this.settings_ui.code_mode_settings = None;
                        cx.notify();
                    }).ok();
                }).detach(),
            }
            cx.notify();
        });
    }
}

#[derive(Clone, Copy)]
enum BetaChange { Conversation(bool), CodeMode(bool) }

fn ardia_update_text(update: &ArdiaUpdate, version: &str) -> String {
    let key = match update.state.as_str() {
        "checking" => "settings_ardia_update_checking",
        "updating" => "settings_ardia_update_updating",
        "current" => "settings_ardia_update_current",
        "waiting_close" => "settings_ardia_update_waiting",
        "no_permission" => "settings_ardia_update_no_permission",
        "held" => "settings_ardia_update_held",
        "failed" => "settings_ardia_update_failed",
        _ => "settings_ardia_update_hint",
    };
    tr(key).replace("{version}", version).replace("{latest}", &update.latest)
        .replace("{command}", &update.command).replace("{detail}", &update.detail)
}

fn ardia_step_text(step: &str) -> String {
    match step {
        "download" => tr("settings_ardia_step_download"),
        "extract" => tr("settings_ardia_step_extract"),
        "cli" => tr("settings_ardia_step_cli"),
        "skills" => tr("settings_ardia_step_skills"),
        _ => tr("settings_ardia_beta_installing"),
    }
}

/// A gravação manda o objeto inteiro: só parte do que o servidor confirmou, nunca de uma leitura pendente
/// nem por cima de outra gravação ainda sem resposta.
fn options_to_save(server: Option<crate::api::SessionOptions>, saving: bool, change: BetaChange) -> Option<crate::api::SessionOptions> {
    if saving { return None; }
    let mut next = server?;
    match change {
        BetaChange::Conversation(on) => next.conversation_beta = on,
        BetaChange::CodeMode(on) => next.code_mode = on,
    }
    Some(next)
}

#[cfg(test)]
mod beta_tests {
    use super::{options_to_save, BetaChange};
    use crate::api::SessionOptions;

    #[test]
    fn a_change_waits_for_the_server_read_and_for_the_save_in_flight() {
        let server = SessionOptions { conversation_beta: true, code_mode: true };
        assert_eq!(options_to_save(None, false, BetaChange::Conversation(false)), None);
        assert_eq!(options_to_save(Some(server), true, BetaChange::Conversation(false)), None);
        assert_eq!(options_to_save(Some(server), false, BetaChange::Conversation(false)),
            Some(SessionOptions { conversation_beta: false, code_mode: true }));
        assert_eq!(options_to_save(Some(server), false, BetaChange::CodeMode(false)),
            Some(SessionOptions { conversation_beta: true, code_mode: false }));
    }
}
