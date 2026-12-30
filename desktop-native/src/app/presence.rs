//! "No PC" / "Fora": com o modo "pc" e esta janela à vista (sinal de vida a cada 30 s), o servidor retém o push do celular.
//! O modo é de cada máquina do dono; o botão da barra troca em todas, e o sinal traz de volta o que o celular mudou.
//! No mesmo compasso sai o relatório do app (versão, memória, CPU) para a tela Status, também com a janela na bandeja.
use super::*;

/// O servidor dá o app por vivo por 75 s: um sinal a cada 30 s aguenta uma perda.
const BEAT_EVERY: Duration = Duration::from_secs(30);

/// De quanto em quanto tempo o app confere se a conversa à vista mudou.
const VIEW_CHECK: Duration = Duration::from_secs(2);
/// Sem clique nem tecla por esse tempo, a janela aberta não prova que a pessoa está olhando.
const VIEW_IDLE: Duration = Duration::from_secs(10 * 60);

/// Por quanto tempo a saída se repete, para a que se perdeu: o servidor esquece o aparelho calado em 75 s.
const LEAVE_REPEAT: Duration = Duration::from_secs(75);

/// A conversa à vista: `None` = a pessoa não está no app; `Some(None)` = está, fora de conversa.
type View = Option<Option<(String, String)>>;

#[derive(Default)]
pub(super) struct Presence {
    /// O último clique ou tecla no app.
    used: Option<Instant>,
    /// O que os servidores sabem da conversa à vista, desde quando, e o último envio.
    viewed: Option<(View, Instant, Instant)>,
    /// O modo de cada máquina pela última resposta dela.
    modes: HashMap<String, String>,
    /// Servidor anterior ao recurso (404/405): fica calado.
    unsupported: HashSet<String>,
    /// As conexões do último sinal: no encerramento a tela pode já ter sumido, e o aviso de saída ainda sai.
    leaving: Arc<std::sync::Mutex<Vec<Api>>>,
    /// O mesmo `System` em toda leitura: a CPU do processo sai da diferença entre duas.
    system: Arc<std::sync::Mutex<Option<sysinfo::System>>>,
}

/// Memória (bytes) e CPU (100 = um núcleo) deste processo; leitura bloqueante, fora da thread da tela.
fn own_usage(system: &std::sync::Mutex<Option<sysinfo::System>>) -> Option<(u64, f64)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = sysinfo::get_current_pid().ok()?;
    let mut guard = system.lock().ok()?;
    let system = guard.get_or_insert_with(System::new);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory().with_cpu());
    system.process(pid).map(|p| (p.memory(), f64::from(p.cpu_usage())))
}

/// O relatório para a tela Status de cada máquina do dono. `machine_id` é o identificador do servidor desta máquina, lido
/// a cada vez do servidor local (ele pode ser renomeado); sem servidor local ou sem identificador, o campo não vai.
async fn send_report(system: Arc<std::sync::Mutex<Option<sysinfo::System>>>, device: String, owned: Vec<Api>) {
    let Ok(Some((rss, cpu))) = tokio::task::spawn_blocking(move || own_usage(&system)).await else { return };
    let Some(host) = sysinfo::System::host_name().filter(|h| !h.trim().is_empty()) else { return };
    let mut body = serde_json::json!({"device": device, "app_version": env!("HANGAR_NATIVE_VERSION"), "platform": std::env::consts::OS,
        "host": host, "rss_bytes": rss, "cpu_pct": cpu});
    if let Some(local) = owned.iter().find(|api| api.is_loopback())
        && let Ok(value) = local.server_read(&["peers", "identificador"], &[], 5).await
        && let Some(id) = value.get("identificador").and_then(Value::as_str).filter(|id| !id.is_empty()) {
        body["machine_id"] = Value::from(id);
    }
    // Servidor anterior ao recurso responde 404: o próximo relatório tenta de novo, sem aviso.
    futures::future::join_all(owned.iter().map(|api| api.server_send(reqwest::Method::POST, &["presence", "app"], Some(body.clone()), 10))).await;
}

async fn leave_all(apis: Vec<Api>) {
    futures::future::join_all(apis.iter().map(|api| api.server_send(reqwest::Method::POST, &["presence", "heartbeat"],
        Some(serde_json::json!({"leaving": true, "device": crate::update::confirm::device_id()})), 2))).await;
}

impl Hangar {
    pub(super) fn start_presence(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BEAT_EVERY).await;
            if this.update(cx, |this, _| { this.presence_beat(); this.app_report(); }).is_err() { break; }
        }).detach();
        self.presence.used = Some(Instant::now());
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(VIEW_CHECK).await;
            if this.update(cx, |this, _| this.sync_view()).is_err() { break; }
        }).detach();
        // Primeira leitura já agora: o relatório de daqui a 30 s sai com a CPU medida, não zero.
        let system = self.presence.system.clone();
        drop(self.runtime.spawn_blocking(move || own_usage(&system)));
        let (runtime, leaving) = (self.runtime.clone(), self.presence.leaving.clone());
        // Registrado no app, não na tela: fechar sem bandeja solta a tela antes do encerramento.
        App::on_app_quit(cx, move |_| {
            let apis = leaving.lock().map(|list| list.clone()).unwrap_or_default();
            let task = runtime.spawn(leave_all(apis));
            async move { let _ = task.await; }
        }).detach();
    }

    /// As máquinas do dono com conexão: a ativa e as ligadas da lista, nunca convite nem par externo.
    fn owned_presence(&self) -> Vec<(String, Api)> {
        let mut seen = HashSet::new();
        std::iter::once(self.active_key()).chain(self.servers.iter().filter(|s| !s.disabled).map(|s| servers::norm(&s.address)))
            .filter(|key| !key.is_empty() && seen.insert(key.clone()) && !self.server_entry(key).is_some_and(|s| s.invite))
            .filter_map(|key| self.machine_api(&key).map(|api| (key, api))).collect()
    }

    fn send_presence(&self, key: String, api: Api, path: &'static [&'static str], body: Value, switched: bool) {
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::POST, path, Some(body), 10).await;
            let _ = tx.send(Envelope { connection: 0, selection: None, payload: Payload::Presence(key, switched, result) }).await;
        });
    }

    /// Sinal de vida para todas as máquinas do dono; com a janela na bandeja não sai nada.
    pub(super) fn presence_beat(&mut self) {
        if self.window_tray.hidden { return; }
        let owned = self.owned_presence();
        if let Ok(mut list) = self.presence.leaving.lock() { *list = owned.iter().map(|(_, api)| api.clone()).collect(); }
        for (key, api) in owned { self.send_presence(key, api, &["presence", "heartbeat"], serde_json::json!({}), false); }
    }

    pub(super) fn presence_used(&mut self) { self.presence.used = Some(Instant::now()); }

    fn current_view(&self) -> View {
        let using = !self.window_tray.hidden && chrome::window_active() && self.presence.used.is_some_and(|at| at.elapsed() < VIEW_IDLE);
        using.then(|| self.selected.as_ref().filter(|_| !self.page_open()).map(|s| (self.open_server(), s.name.clone())))
    }

    /// Conta às máquinas do dono qual conversa está à vista, quando muda e a cada 30 s. Só a máquina da conversa recebe o
    /// nome dela; nas outras a pessoa está em outro lugar do app.
    fn sync_view(&mut self) {
        let view = self.current_view();
        let same = self.presence.viewed.as_ref().filter(|(sent, ..)| *sent == view);
        if same.is_some_and(|(_, since, at)| at.elapsed() < BEAT_EVERY || view.is_none() && since.elapsed() > LEAVE_REPEAT) { return; }
        let since = same.map_or_else(Instant::now, |(_, since, _)| *since);
        let Some(device) = crate::update::confirm::device_id() else { return };
        self.presence.viewed = Some((view.clone(), since, Instant::now()));
        for (key, api) in self.owned_presence() {
            let session = view.as_ref().and_then(Option::as_ref).filter(|(server, _)| *server == key).map(|(_, name)| name.clone());
            let body = serde_json::json!({"device": device, "session": session, "leaving": view.is_none()});
            // Servidor anterior ao recurso responde 404; perda de rede se repõe no próximo sinal.
            self.runtime.spawn(async move { let _ = api.server_send(reqwest::Method::POST, &["presence", "viewing"], Some(body), 10).await; });
        }
    }

    /// Relatório do app para a tela Status: sai com a janela à vista ou na bandeja, ao contrário do sinal de vida.
    pub(super) fn app_report(&self) {
        let Some(device) = crate::update::confirm::device_id() else { return };
        let owned = self.owned_presence().into_iter().map(|(_, api)| api).collect::<Vec<_>>();
        if owned.is_empty() { return; }
        drop(self.runtime.spawn(send_report(self.presence.system.clone(), device, owned)));
    }

    /// A janela saiu de vista: o celular volta a receber na hora, sem esperar o prazo do servidor.
    pub(super) fn presence_leave(&self) {
        drop(self.runtime.spawn(leave_all(self.owned_presence().into_iter().map(|(_, api)| api).collect())));
    }

    /// O modo da máquina da conversa aberta; sem resposta dela, o da ativa ou o de qualquer outra.
    fn presence_mode(&self) -> Option<&str> {
        let modes = &self.presence.modes;
        modes.get(&self.open_server()).or_else(|| modes.get(&self.active_key())).or_else(|| modes.values().next()).map(String::as_str)
    }

    /// O mesmo botão como item de menu: ícone, rótulo e se está desligado.
    pub(super) fn presence_item(&self) -> Option<(IconName, String, bool)> {
        let Some(mode) = self.presence_mode() else {
            return (!self.presence.unsupported.is_empty()).then(|| (IconName::Monitor, tr("presence_pc"), true));
        };
        let (pc, beta) = (mode == "pc", crate::appearance::conversation_beta());
        // Conversa nova: o rótulo e o sino dizem que é sobre avisos, e não sobre a máquina da sessão.
        let label = tr(match (beta, pc) { (true, true) => "beta_presence_pc", (true, false) => "beta_presence_away", (false, true) => "presence_pc", _ => "presence_away" });
        Some((if beta { IconName::Bell } else if pc { IconName::Monitor } else { IconName::Smartphone }, label, false))
    }

    pub(super) fn toggle_presence(&mut self) {
        let next = if self.presence_mode() == Some("pc") { "away" } else { "pc" };
        for (key, api) in self.owned_presence() {
            if self.presence.unsupported.contains(&key) { continue; }
            self.send_presence(key, api, &["presence"], serde_json::json!({"mode": next}), true);
        }
    }

    pub(super) fn receive_presence(&mut self, key: String, switched: bool, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(value) => {
                self.presence.unsupported.remove(&key);
                if let Some(mode) = value.get("mode").and_then(Value::as_str) { self.presence.modes.insert(key, mode.to_owned()); }
            }
            Err(error) if matches!(error.status, Some(404 | 405)) => { self.presence.modes.remove(&key); self.presence.unsupported.insert(key); }
            Err(error) if switched => {
                let server = self.server_entry(&key).map_or_else(|| key.clone(), |s| s.label.clone());
                let text = tr("presence_failed").replace("{server}", &server).replace("{erro}", &Self::failure(&error));
                window.push_notification(Notification::error(text), cx);
            }
            // Sinal perdido (máquina fora do ar): o próximo tenta de novo, e a lista dela já mostra a queda.
            Err(_) => return,
        }
        self.redraw(panes::Area::Top, cx);
    }

    /// Sem modo lido, só aparece (desligado, com o motivo) quando alguma máquina respondeu que não tem o recurso.
    /// `icon_only`: na barra apertada o rótulo fica só na dica.
    pub(super) fn render_presence_button(&self, icon_only: bool, cx: &mut Context<Self>) -> Option<Button> {
        let (icon, label, off) = self.presence_item()?;
        if off {
            let tip = tr("presence_unsupported");
            return Some(Button::new("topbar-presence").ghost().small().h(px(26.)).px(px(8.)).rounded_full().disabled(true)
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).child(chrome::small_icon(icon, 14., theme::faint()))
                    .when(!icon_only, |el| el.child(label)))
                .accessibility_label(tip.clone()).tooltip(tip));
        }
        let tip = tr(if self.presence_mode() == Some("pc") { "presence_tip_pc" } else { "presence_tip_away" });
        Some(Button::new("topbar-presence").ghost().small().h(px(26.)).px(px(8.)).rounded_full()
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5))
                .child(chrome::small_icon(icon, 14., theme::muted()))
                .when(!icon_only, |el| el.child(div().text_color(theme::muted()).child(label.clone()))))
            .accessibility_label(format!("{label}. {tip}")).tooltip(if icon_only { format!("{label}. {tip}") } else { tip })
            .on_click(cx.listener(|this, _, _, _| this.toggle_presence())))
    }
}
