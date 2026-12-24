//! Seção Portas da aba Contexto: os servidores que a sessão abriu, para abrir no navegador embutido, encaminhar a
//! este computador ou mandar para fora pela prévia do Connect.
use std::net::IpAddr;
use super::*;
use crate::port_forward::{ForwardError, OpenError, Opening, PortForwards};

/// A prévia do Connect que esta tela pediu: o link só existe aqui, o servidor guarda o hash.
pub(super) struct PortLink { pub server: String, pub port: u16, pub url: String }

struct Listed {
    remote: bool,
    server: String,
    /// A sessão já veio na lista do servidor.
    loaded: bool,
    list_error: Option<String>,
    /// As que a sessão abriu (só estas têm Parar servidor).
    own: Vec<u16>,
    ports: Vec<(u16, String, bool)>,
    forwards: Vec<crate::port_forward::ForwardState>,
    opening: Vec<u16>,
}

/// Formulário compacto de criação rápida de webhook para uma porta da aba Contexto › Portas.
pub(super) struct QuickWebhookPop {
    pub port: u16,
    pub api: Api,
    pub name: Entity<InputState>,
    pub target_path: Entity<InputState>,
    pub session_scope: bool,
}

#[derive(Default)]
pub(super) struct Ports {
    /// Um registro para o app inteiro, pela identidade de cada servidor.
    pub forwards: PortForwards,
    /// O SOCKS de cada servidor remoto, para o navegador das sessões dele.
    #[cfg(target_os = "linux")]
    pub socks: crate::socks::Socks,
    /// A última ação que a pessoa fez nessa porta falhou: (servidor, porta) → motivo.
    failed: HashMap<(String, u16), String>,
    /// "Link de fora" em voo, um por vez.
    link_busy: Option<(String, u16)>,
    pub link: Option<PortLink>,
    pub(super) webhook_pop: Option<QuickWebhookPop>,
    other: Option<(Entity<InputState>, Subscription)>,
    other_error: Option<String>,
    /// A última porta digitada em "Outra porta…" (servidor, porta): vira linha mesmo sem a sessão listar (container,
    /// servidor macOS), para abrir e pedir o link de fora.
    /// Chave `servidor::sessão`: a porta digitada numa sessão não aparece nas outras da mesma máquina.
    typed: Option<(String, u16)>,
    /// (servidor, porta) → sessão que pediu o encaminhamento: o túnel é da máquina, a linha fica na sessão que o abriu.
    origin: HashMap<(String, u16), String>,
    /// "Parar servidor" em voo, um por vez: (servidor, porta).
    stopping: Option<(String, u16)>,
}

/// Texto pequeno da seção; as peças abaixo também desenham a animação da novidade.
pub(crate) fn port_note(text: String, tone: Hsla) -> Div { div().text_xs().text_color(tone).whitespace_normal().child(text) }

/// Nome da porta e, quando a porta local difere, "encaminhada como N". As ações entram depois.
pub(crate) fn port_row_view(label: String, forwarded_as: Option<u16>) -> Div {
    div().flex().flex_col().gap(px(4.))
        .child(div().min_w_0().truncate().text_xs().font_family(crate::theme::MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(label))
        .when_some(forwarded_as, |el, local| el.child(port_note(tr("ports_forwarded_as").replace("{port}", &local.to_string()), theme::faint())))
}

pub(crate) fn port_actions() -> Div { div().flex().flex_wrap().gap_1() }

/// Os botões de uma porta, sem ação: quem desenha liga os cliques.
/// `stop` para o encaminhamento; `stop_server`, o processo da porta. `open_system` abre no navegador do computador.
pub(crate) struct PortButtons { pub open: Button, pub open_system: Button, pub forward: Button, pub stop: Button, pub copy: Button, pub link: Button, pub webhook: Button, pub stop_server: Button }

pub(crate) fn port_buttons(port: u16) -> PortButtons {
    let id = |what: &str| SharedString::from(format!("ports-{what}-{port}"));
    PortButtons {
        open: Button::new(id("open")).xsmall().outline().label(tr("ports_open")),
        open_system: Button::new(id("open-system")).xsmall().ghost().label(tr("ports_open_system")),
        forward: Button::new(id("forward")).xsmall().ghost().label(tr("ports_forward")),
        stop: Button::new(id("stop")).xsmall().ghost().label(tr("ports_stop")),
        copy: Button::new(id("copy")).xsmall().ghost().label(tr("ports_copy")),
        link: Button::new(id("link")).xsmall().ghost().label(tr("ports_link")).tooltip(tr("ports_link_tip")),
        webhook: Button::new(id("webhook")).xsmall().ghost().label(tr("ports_webhook")).tooltip(tr("ports_webhook_tip")),
        stop_server: Button::new(id("stop-server")).xsmall().ghost().label(tr_shared("ports_stop_server", &[])),
    }
}

/// Copiar e abrir do link de fora.
pub(crate) fn port_link_buttons(port: u16, cx: &App) -> (Button, Button) {
    let id = |what: &str| SharedString::from(format!("ports-{what}-{port}"));
    (Button::new(id("link-copy")).xsmall().outline().flex_shrink_0().label(tr("connect_preview_copy")),
     chrome::icon_button(id("link-open"), IconName::ExternalLink, tr("ports_link_open"), cx).flex_shrink_0())
}

/// O link de fora aberto, com o aviso de que só uma prévia fica aberta por vez.
pub(crate) fn port_link_view(url: String, copy: Button, open: Button) -> Div {
    div().flex().flex_col().gap(px(4.))
        .child(div().flex().items_center().gap_1()
            .child(div().flex_1().min_w_0().truncate().text_xs().font_family(crate::theme::MONO).text_color(theme::muted()).child(url))
            .child(copy)
            .child(open))
        .child(port_note(tr("ports_link_one"), theme::faint()))
}

pub(super) fn forward_text(error: ForwardError) -> String {
    match error {
        ForwardError::Blocked => tr("ports_err_blocked"),
        ForwardError::NothingListening => tr("ports_err_nothing"),
        ForwardError::PortRefused => tr("ports_err_port_refused"),
        ForwardError::TokenRequired => tr("ports_err_token"),
        ForwardError::Unreachable => tr("ports_err_server_down"),
        ForwardError::Refused(status) => tr("ports_err_refused").replace("{status}", &status.to_string()),
        ForwardError::Network => tr("ports_err_network"),
        ForwardError::Dropped => tr("ports_err_dropped"),
        ForwardError::TooMany => tr("ports_err_too_many"),
    }
}

pub(super) fn open_text(error: OpenError) -> String {
    match error {
        OpenError::SameMachine => tr("ports_err_same_machine"),
        OpenError::Unavailable(Some(reason)) => forward_text(reason),
        OpenError::Unavailable(None) => tr("ports_err_probe"),
        OpenError::Listen(error) => tr("ports_err_listen").replace("{error}", &error),
    }
}

/// Túnel e canal anfitrião são só do dono: a entrada existe e não é de convite nem de par externo.
pub(super) fn owner_server(servers: &[ServerEntry], key: &str) -> bool {
    servers.iter().any(|s| !s.invite && !s.ephemeral && servers::norm(&s.address) == key)
}

impl Hangar {
    /// A senha do dono da máquina `server`, como nos outros sockets dela; nunca a do servidor ativo.
    pub(super) fn server_token(&self, server: &str) -> String {
        if self.is_active_key(server) { self.active_token.clone() } else { self.server_entry(server).map(|s| s.token.clone()).unwrap_or_default() }
    }

    /// A sessão (`servidor::sessão`) em cuja seção Portas o encaminhamento aparece.
    pub(super) fn note_forward_origin(&mut self, server: String, port: u16, session: String) {
        self.ports.origin.insert((server, port), session);
    }

    /// Remove o registro de origem de `(server, port)` quando não resta nenhum encaminhamento ativo nessa porta.
    pub(super) fn clear_forward_origin_if_unused(&mut self, server: &str, port: u16) {
        if !self.ports.forwards.has_port(server, port) {
            self.ports.origin.remove(&(server.to_owned(), port));
        }
    }

    /// Encaminha `port` (e opcionalmente o loopback `host`) da máquina `server` para este computador (usado pela aba
    /// Portas e pelo "Abrir no navegador do sistema" de sessões remotas). Quando `record_same_machine` é `false`,
    /// `OpenError::SameMachine` não suja `failed`.
    pub(super) fn forward_port_for(
        &mut self,
        server: &str,
        port: u16,
        host: Option<IpAddr>,
        session_key: Option<String>,
        record_same_machine: bool,
        cx: &mut Context<Self>,
    ) -> Option<Opening> {
        let Some(api) = self.machine_api(server) else {
            self.no_connection(port);
            return None;
        };
        let key = (api.identity(), port);
        let token = self.server_token(server);
        if record_same_machine {
            self.ports.failed.remove(&key);
            self.ports.failed.remove(&(String::new(), port));
        }
        if let Some(session) = session_key { self.note_forward_origin(key.0.clone(), port, session); }
        let opening = self.ports.forwards.open_host(self.runtime.handle(), &api, &token, port, host);
        let result = opening.clone();
        cx.spawn(async move |this, cx| {
            let result = result.wait().await;
            let _ = this.update(cx, |this, cx| {
                // Parado antes de abrir (`None`) não é falha; quando `record_same_machine` é `false`,
                // `SameMachine` preserva `ports.failed` intacto e sucesso/erro real atualiza só após a sonda.
                match result {
                    Some(Ok(_)) if !record_same_machine => {
                        this.ports.failed.remove(&key);
                        this.ports.failed.remove(&(String::new(), port));
                    }
                    Some(Err(error)) if record_same_machine || !matches!(error, OpenError::SameMachine) => {
                        this.ports.failed.insert(key, open_text(error));
                    }
                    _ => {}
                }
                cx.notify();
            });
        }).detach();
        Some(opening)
    }

    /// A sonda e a busca de porta livre rodam no runtime; enquanto isso a linha diz "abrindo…".
    fn forward_port(&mut self, port: u16, cx: &mut Context<Self>) -> Option<Opening> {
        self.forward_port_with_host(port, None, cx)
    }

    /// Igual a [`Self::forward_port`], reutilizando o mesmo `host` de um encaminhamento já exibido na linha (o que
    /// também renova `(api, token)`, reabre escuta encerrada e limpa `ports.failed`).
    fn forward_port_with_host(&mut self, port: u16, host: Option<IpAddr>, cx: &mut Context<Self>) -> Option<Opening> {
        let server = self.open_server();
        let session = self.side_key();
        self.forward_port_for(&server, port, host, session, true, cx)
    }

    /// Servidor desta máquina: a página direto; de outra, pelo encaminhamento (reutilizando o `host` da linha).
    fn open_port(&mut self, port: u16, host: Option<IpAddr>, window: &mut Window, cx: &mut Context<Self>) {
        // No Linux o navegador da sessão remota tem o SOCKS do servidor (`session_proxy`): o `localhost` dele já é o de
        // lá, com a mesma porta e a mesma origem, sem encaminhar.
        if !self.session_is_remote() || cfg!(target_os = "linux") {
            self.open_port_page(format!("http://localhost:{port}"), window, cx);
        } else if let Some(opening) = self.forward_port_with_host(port, host, cx) {
            cx.spawn_in(window, async move |this, cx| {
                let Some(Ok(local)) = opening.wait().await else { return };
                let _ = this.update_in(cx, |this, window, cx| this.open_port_page(format!("http://localhost:{local}"), window, cx));
            }).detach();
        }
        cx.notify();
    }

    /// No navegador do sistema, que não tem o SOCKS da sessão: de outra máquina, passa por `forward_port_with_host`
    /// preservando o `host` exibido na linha (para reutilizar o mesmo encaminhamento e renovar `(api, token)`).
    fn open_port_outside(&mut self, port: u16, host: Option<IpAddr>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session_is_remote() {
            super::links::open_link(&format!("http://localhost:{port}"), true, window, cx);
        } else if let Some(opening) = self.forward_port_with_host(port, host, cx) {
            cx.spawn_in(window, async move |_, cx| {
                let Some(Ok(local)) = opening.wait().await else { return };
                let _ = cx.update(|window, cx| super::links::open_link(&format!("http://localhost:{local}"), true, window, cx));
            }).detach();
        }
        cx.notify();
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn open_port_page(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        // A aba Navegador de sessão remota mostra a tela do app de lá; o localhost encaminhado só existe aqui.
        if self.session_is_remote() && let Some(key) = self.side_key() {
            self.close_detached_if_remote(&key, cx);
            if let Some(remote) = self.side.remote_browsers.remove(&key) {
                remote.update(cx, |view, cx| view.set_shown(false, cx));
            }
        }
        self.open_in_browser_panel(url, window, cx);
    }

    /// O proxy do navegador da sessão `key` (`servidor::sessão`): a porta do SOCKS do servidor quando ele é de outra
    /// máquina e do dono; `None` para os desta máquina. Convite e par externo não têm túnel: ficam sem proxy, e o
    /// "Abrir" deles nem aparece.
    #[cfg(target_os = "linux")]
    pub(super) fn session_proxy(&mut self, key: &str) -> Option<Result<u16, String>> {
        let server = key.rsplit_once("::").map(|(server, _)| server)?;
        if !owner_server(&self.servers, server) { return None; }
        // Sem saber a conexão não dá para dizer se é desta máquina: abrir sem proxy mostraria o `localhost` daqui.
        let Some(api) = self.machine_api(server) else { return Some(Err("sem conexão com a máquina da sessão".into())) };
        if api.is_loopback() { return None; }
        let token = self.server_token(server);
        Some(self.ports.socks.ensure(self.runtime.handle(), &api, &token))
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    fn open_port_page(&mut self, url: String, _window: &mut Window, cx: &mut Context<Self>) {
        super::browser_window::open_in_preferred_browser(&url, cx);
    }

    fn forward_other(&mut self, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.ports.other else { return };
        let port = super::connect::parse_port(&input.read(cx).value());
        self.ports.other_error = None;
        match (port, self.session_api()) {
            (None, _) => self.ports.other_error = Some(tr("connect_preview_port_invalid")),
            (Some(_), None) => self.ports.other_error = Some(tr("ports_err_network")),
            // Daqui a porta já é deste computador: só vira linha. De outra máquina, também encaminha.
            (Some(port), Some(api)) => {
                let Some(key) = self.side_key() else { return };
                self.ports.typed = Some((key.clone(), port));
                if !api.is_loopback() { self.forward_port(port, cx); }
                // A linha nasce na aba Portas: menu e aba de subagente saem da frente para ela aparecer.
                self.side.ports_open.insert(key.clone());
                self.show_side_tab_here(key, crate::appearance::SideTab::Ports, cx);
                // Campo novo, vazio: o número não fica esperando um Enter que o mande de novo, noutra sessão.
                self.ports.other = None;
            }
        }
        cx.notify();
    }

    fn request_port_link(&mut self, port: u16, cx: &mut Context<Self>) {
        if self.ports.link_busy.is_some() { return; }
        let Some(api) = self.session_api() else { return };
        let server = api.identity();
        self.ports.failed.remove(&(server.clone(), port));
        self.ports.link_busy = Some((server.clone(), port));
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let result = super::connect::request_preview(&api, port).await;
            done(super::connect::ConnectReply::PortLink(server, port, result)).await
        });
        cx.notify();
    }

    pub(super) fn port_link_done(&mut self, server: String, port: u16, result: Result<String, String>) {
        self.ports.link_busy = None;
        match result {
            Ok(url) => self.ports.link = Some(PortLink { server, port, url }),
            Err(error) => { self.ports.failed.insert((server, port), error); }
        }
    }

    /// Fechada a prévia em Ajustes, o link desta tela parou de valer.
    pub(super) fn port_link_closed(&mut self, server: &str) {
        if self.ports.link.as_ref().is_some_and(|link| link.server == server) { self.ports.link = None; }
    }

    /// As portas da sessão à vista: as que ela abriu, mais as que ela encaminhou ou digitou. `None` = sem servidor
    /// do dono (convidado não tem portas nem túnel).
    fn listed_ports(&self) -> Option<Listed> {
        let (api, name) = (self.session_api()?, self.selected.as_ref()?.name.clone());
        let server = api.identity();
        if !owner_server(&self.servers, &servers::norm(&server)) { return None; }
        let list: Vec<&SessionInfo> = self.sessions_of(&server).iter().chain(self.linked.of(&server)).collect();
        let row = list.iter().find(|s| s.name == name);
        let list_error = if self.is_active_key(&servers::norm(&server)) { self.list_error.clone() }
            else { self.remote.get(&servers::norm(&server)).and_then(|l| l.error.clone()) };
        let own: Vec<u16> = row.map(|r| r.ports.iter().map(|p| p.port).collect()).unwrap_or_default();
        let mut ports: Vec<(u16, String, bool)> = row.map(|r| r.ports.iter().map(|p| (p.port, p.process.clone(), p.shared)).collect()).unwrap_or_default();
        let forwards = self.ports.forwards.list(&server);
        let opening = self.ports.forwards.opening(&server);
        let session_key = self.side_key();
        // O túnel cuja sessão não está mais na lista (fechada, renomeada) ou sem dona fica em todas: nenhum some com Parar.
        let mine = |port: &u16| match self.ports.origin.get(&(server.clone(), *port)) {
            Some(origin) => Some(origin) == session_key.as_ref()
                || !list.iter().any(|s| origin.rsplit_once("::").is_some_and(|(_, n)| n == s.name)),
            None => true,
        };
        let typed = self.ports.typed.as_ref().filter(|(key, _)| Some(key) == session_key.as_ref()).map(|(_, port)| *port);
        let extra: Vec<u16> = forwards.iter().map(|f| f.port).chain(opening.iter().copied()).filter(mine).chain(typed).collect();
        for port in extra {
            if !ports.iter().any(|(known, ..)| *known == port) { ports.push((port, String::new(), false)); }
        }
        ports.sort_by_key(|(port, ..)| *port);
        // A lista do servidor ainda não chegou: só aí é "carregando"; chegou sem a sessão, ela não tem portas.
        let loaded = row.is_some() || !list.is_empty();
        Some(Listed { remote: !api.is_loopback(), server, loaded, list_error, own, ports, forwards, opening })
    }

    /// "Portas" no "+", com quantas há.
    pub(super) fn ports_menu_label(&self) -> String {
        match self.listed_ports().map_or(0, |l| l.ports.len()) {
            0 => tr("ports_title"),
            n => format!("{} · {n}", tr("ports_title")),
        }
    }

    /// Aberta pelo "+" nesta sessão, e a sessão ainda é das que têm portas (do dono, não só leitura, não orq).
    pub(super) fn ports_tab_open(&self) -> bool {
        self.side_menu_ports() && self.side_key().is_some_and(|k| self.side.ports_open.contains(&k))
    }

    pub(super) fn open_ports(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.side_key() else { return };
        self.side.ports_open.insert(key.clone());
        self.show_side_tab_here(key, crate::appearance::SideTab::Ports, cx);
        cx.notify();
    }

    /// Fecha só nesta sessão e volta ao Contexto sem gravar a escolha: a aba padrão das outras fica como estava.
    pub(super) fn close_ports(&mut self, cx: &mut Context<Self>) {
        let showing = self.side_tab() == crate::appearance::SideTab::Ports;
        let Some(key) = self.side_key() else { return };
        self.side.ports_open.remove(&key);
        if showing { self.show_side_tab_here(key, crate::appearance::SideTab::Context, cx); }
        cx.notify();
    }

    /// A aba Portas: as linhas, ou o estado da lista, e o campo da porta que a sessão não listou.
    pub(super) fn render_ports_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Listed { remote, server, loaded, list_error, own, ports, forwards, opening }) = self.listed_ports() else {
            return port_note(tr("ports_guest"), theme::muted()).into_any_element();
        };
        let session_api = self.session_api();
        let active_hooks: Vec<crate::api::webhooks::WebhookBridge> = match session_api.as_ref() {
            Some(api) => {
                self.load_webhooks_for_session_api(api, cx);
                self.webhooks_for_session_api(api)
            }
            None => Vec::new(),
        };
        let same_as_main = session_api.as_ref().is_some_and(|s| self.api.as_ref().is_some_and(|m| m.identity() == s.identity()));
        let active_session = self.selected.as_ref().map(|s| s.name.clone());
        let webhook_busy = self.webhooks.busy;
        let pop_port = self
            .ports
            .webhook_pop
            .as_ref()
            .filter(|p| session_api.as_ref().is_some_and(|api| p.api.same_credential(api)))
            .map(|p| p.port);
        let pop_inputs = self
            .ports
            .webhook_pop
            .as_ref()
            .filter(|p| session_api.as_ref().is_some_and(|api| p.api.same_credential(api)))
            .map(|p| (p.name.clone(), p.target_path.clone(), p.session_scope));
        // O erro da lista vai acima das linhas: as que estão à vista podem ser de antes dele.
        let error = list_error.map(|error| port_note(tr("ports_error").replace("{error}", &error), theme::warning()));
        let note = match (loaded, ports.is_empty()) {
            (false, true) if error.is_none() => Some(port_note(tr("ports_loading"), theme::muted())),
            (true, true) => Some(port_note(tr("ports_empty"), theme::muted())),
            _ => None,
        };
        let body = div().flex().flex_col().gap(px(10.)).children(error).children(note).children(ports.into_iter().map(|(port, process, shared)| {
                let forward = forwards.iter().find(|f| f.port == port);
                let forward_host = forward.and_then(|f| f.host);
                let is_opening = opening.contains(&port);
                let local = forward.map(|f| f.local).or((!remote).then_some(port));
                let failure = self.ports.failed.get(&(server.clone(), port))
                    .or_else(|| self.ports.failed.get(&(String::new(), port))).cloned()
                    .or_else(|| forward.and_then(|f| f.error).map(forward_text));
                let link = self.ports.link.as_ref().filter(|l| l.server == server && l.port == port).map(|l| l.url.clone());
                let busy = self.ports.link_busy.as_ref().is_some_and(|(s, p)| *s == server && *p == port);
                let label = if process.is_empty() { port.to_string() } else { format!("{port} · {process}") };
                let server_close = server.clone();
                let buttons = port_buttons(port);
                port_row_view(label, forward.filter(|f| f.local != port).map(|f| f.local))
                    .child(port_actions()
                        .child(buttons.open.on_click(cx.listener(move |this, _, window, cx| this.open_port(port, forward_host, window, cx))))
                        .child(buttons.open_system.loading(is_opening).disabled(is_opening)
                            .on_click(cx.listener(move |this, _, window, cx| this.open_port_outside(port, forward_host, window, cx))))
                        .when(remote, |el| el.child(match forward {
                            Some(_) => buttons.stop
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ports.forwards.close(&server_close, port);
                                    this.ports.failed.remove(&(server_close.clone(), port));
                                    this.ports.origin.remove(&(server_close.clone(), port));
                                    cx.notify();
                                })),
                            None => buttons.forward.loading(is_opening).disabled(is_opening)
                                .on_click(cx.listener(move |this, _, _, cx| { this.forward_port(port, cx); cx.notify(); })),
                        }))
                        .when_some(local, |el, local| el.child(buttons.copy
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(format!("localhost:{local}"))))))
                        .child(buttons.link.loading(busy)
                            .disabled(self.ports.link_busy.is_some())
                            .on_click(cx.listener(move |this, _, _, cx| this.request_port_link(port, cx))))
                        .child(buttons.webhook
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let Some(api) = this.session_api() else { return };
                                if this.ports.webhook_pop.as_ref().is_some_and(|p| p.port == port && p.api.same_credential(&api)) {
                                    this.ports.webhook_pop = None;
                                } else {
                                    let default_name = if process.is_empty() { format!("Porta {port}") } else { process.clone() };
                                    let name = cx.new(|cx| InputState::new(window, cx).default_value(default_name));
                                    let target_path = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("webhooks_field_path_ph", &[])));
                                    this.ports.webhook_pop = Some(QuickWebhookPop { port, api, name, target_path, session_scope: true });
                                }
                                cx.notify();
                            })))
                        // Só a porta da sessão: a digitada em "Outra porta…" não é dela.
                        .when(own.contains(&port), |el| el.child(buttons.stop_server
                            .loading(self.ports.stopping.as_ref().is_some_and(|(s, p)| *s == server && *p == port))
                            .disabled(self.ports.stopping.is_some())
                            .on_click(cx.listener(move |this, _, window, cx| this.confirm_stop_server(port, window, cx))))))
                    .when(pop_port == Some(port), |el| {
                        let Some((ref q_name, ref q_path, session_scope)) = pop_inputs else { return el };
                        let sess = active_session.clone();
                        el.child(
                            div()
                                .mt_1()
                                .p_2()
                                .rounded(px(8.))
                                .bg(theme::chrome())
                                .border_1()
                                .border_color(theme::border())
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(tr_shared("ports_webhook_create_title", &[("port", &port.to_string())])))
                                .child(Input::new(q_name).small().disabled(webhook_busy))
                                .child(Input::new(q_path).small().disabled(webhook_busy))
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(
                                            Button::new(("port-wh-scope-sess", port as usize))
                                                .xsmall()
                                                .when(session_scope, |b| b.primary())
                                                .when(!session_scope, |b| b.outline())
                                                .label(tr_shared("webhooks_scope_session", &[]))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(p) = &mut this.ports.webhook_pop { p.session_scope = true; }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new(("port-wh-scope-mach", port as usize))
                                                .xsmall()
                                                .when(!session_scope, |b| b.primary())
                                                .when(session_scope, |b| b.outline())
                                                .label(tr_shared("webhooks_scope_machine", &[]))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(p) = &mut this.ports.webhook_pop { p.session_scope = false; }
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_1()
                                        .child(
                                            Button::new(("port-wh-cancel", port as usize))
                                                .ghost()
                                                .xsmall()
                                                .label(tr_shared("comum_cancelar", &[]))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ports.webhook_pop = None;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new(("port-wh-submit", port as usize))
                                                .primary()
                                                .xsmall()
                                                .loading(webhook_busy)
                                                .disabled(webhook_busy)
                                                .label(tr_shared("webhooks_create", &[]))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let Some(pop) = this.ports.webhook_pop.as_ref() else { return };
                                                    let api = pop.api.clone();
                                                    let name = pop.name.read(cx).value().trim().to_owned();
                                                    let target_path = pop.target_path.read(cx).value().trim().to_owned();
                                                    let session_name = if pop.session_scope { sess.clone() } else { None };
                                                    this.create_webhook_quick(api, name, port, target_path, session_name, cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                    .children(active_hooks.iter().filter(|h| h.port == port).cloned().enumerate().map(|(hi, hook)| {
                        let url = hook.url.clone().unwrap_or_else(|| format!("/{}", hook.token));
                        let url_copy = url.clone();
                        let id_insp = hook.id.clone();
                        let id_pause = hook.id.clone();
                        let paused = hook.paused;
                        let target_txt = tr_shared("ports_webhook_target", &[("port", &hook.port.to_string()), ("path", &hook.target_path)]);
                        div()
                            .mt_1()
                            .p_2()
                            .rounded(px(8.))
                            .bg(theme::inset())
                            .border_1()
                            .border_color(theme::accent().opacity(0.35))
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(hook.name.clone()))
                                    .child(super::webhooks::status_pill(hook.last_status)),
                            )
                            .child(div().text_xs().font_family(crate::theme::MONO).text_color(theme::muted()).truncate().child(url))
                            .child(div().text_xs().font_family(crate::theme::MONO).text_color(theme::faint()).child(target_txt))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        Button::new((SharedString::from(format!("port-wh-copy-{port}")), hi))
                                            .outline()
                                            .xsmall()
                                            .label(tr_shared("webhooks_copy_url", &[]))
                                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()))),
                                    )
                                    .when(same_as_main, |el| {
                                        el.child(
                                            Button::new((SharedString::from(format!("port-wh-insp-{port}")), hi))
                                                .primary()
                                                .xsmall()
                                                .label(tr_shared("webhooks_inspect", &[]))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_webhook_inspector(id_insp.clone(), window, cx);
                                                })),
                                        )
                                    })
                                    .when_some(session_api.clone(), |el, api_pause| {
                                        el.child(
                                            Button::new((SharedString::from(format!("port-wh-pause-{port}")), hi))
                                                .ghost()
                                                .xsmall()
                                                .label(if paused { tr_shared("webhooks_resume", &[]) } else { tr_shared("webhooks_pause", &[]) })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_webhook_pause_on(api_pause.clone(), id_pause.clone(), paused, cx);
                                                })),
                                        )
                                    }),
                            )
                    }))
                    .when(shared, |el| el.child(port_note(tr("ports_shared"), theme::muted())))
                    .when(is_opening, |el| el.child(port_note(tr("ports_opening"), theme::muted())))
                    .when_some(failure, |el, text| el.child(port_note(text, theme::warning())))
                    .when_some(link, |el, url| {
                        let (copied, opened) = (url.clone(), url.clone());
                        let (copy, open) = port_link_buttons(port, cx);
                        el.child(port_link_view(url,
                            copy.on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))),
                            open.on_click(move |_, _, cx| super::browser_window::open_in_preferred_browser(&opened, cx))))
                    })
                    .into_any_element()
            }));
        let other = self.render_other_port(remote, window, cx);
        div().flex().flex_col().gap(px(16.)).child(body).child(other).into_any_element()
    }

    pub(super) fn clear_other_port_error(&mut self) { self.ports.other_error = None; }

    /// Linha do "+" do painel: só na sessão do dono que ele pode mexer, como a seção Portas (a orq não tem a seção).
    pub(super) fn side_menu_ports(&self) -> bool {
        self.selected.as_ref().is_some_and(|s| s.readable() && !s.read_only() && !s.orq())
            && self.session_api().is_some_and(|api| owner_server(&self.servers, &servers::norm(&api.identity())))
    }

    /// Porta que a sessão não listou (container, servidor macOS): a digitada vira linha, com Abrir e Link de fora.
    fn render_other_port(&mut self, remote: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = match &self.ports.other {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("ports_number")));
                let sub = cx.subscribe(&input, |this: &mut Hangar, _, event: &InputEvent, cx| {
                    if let InputEvent::PressEnter { .. } = event { this.forward_other(cx); }
                });
                self.ports.other = Some((input.clone(), sub));
                input
            }
        };
        div().flex().flex_col().gap(px(6.))
            .child(div().px(px(4.)).text_size(px(11.)).text_color(theme::muted()).child(tr("ports_other")))
            .child(div().flex().items_center().gap_1()
                .child(div().flex_1().min_w_0().child(Input::new(&input).small().aria_label(tr("ports_other"))))
                .child(Button::new("ports-other-forward").small().outline().flex_shrink_0()
                    .label(if remote { tr("ports_forward") } else { tr("ports_other_add") })
                    .on_click(cx.listener(|this, _, _, cx| this.forward_other(cx)))))
            .children(self.ports.other_error.clone().map(|text| port_note(text, theme::warning())))
    }
}

fn stop_server_text(failure: &Failure) -> String {
    match failure.code.as_deref() {
        Some("port_stop_not_found") => tr_shared("ports_stop_err_not_found", &[]),
        Some("port_stop_shared_group") => tr_shared("ports_stop_err_shared", &[]),
        Some("port_stop_unsupported") => tr_shared("ports_stop_err_unsupported", &[]),
        // Sem resposta do servidor, o `detail` é a chave da frase; com resposta, já é a frase traduzida.
        _ => {
            let error = if failure.status.is_none() { tr(&failure.detail) } else { failure.detail.clone() };
            tr_shared("ports_stop_err_failed", &[("error", &error)])
        }
    }
}

impl Hangar {
    fn confirm_stop_server(&mut self, port: u16, window: &mut Window, cx: &mut Context<Self>) {
        if self.ports.stopping.is_some() { return; }
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("ports_stop_server_title", &[("port", &port.to_string())]),
            tr_shared("ports_stop_server_desc", &[]), tr_shared("ports_stop_server", &[]), ButtonVariant::Danger,
            move |_, cx| { let _ = this.update(cx, |this, cx| this.stop_server(port, cx)); true });
    }

    /// Sem conexão não há identidade do servidor: a nota fica na porta com servidor vazio e sai na próxima ação nela.
    fn no_connection(&mut self, port: u16) { self.ports.failed.insert((String::new(), port), tr("ports_err_network")); }

    /// O servidor relê quem segura a porta; a linha some na próxima lista.
    fn stop_server(&mut self, port: u16, cx: &mut Context<Self>) {
        if self.ports.stopping.is_some() { return; }
        let (Some(api), Some(name)) = (self.session_api(), self.selected.as_ref().map(|s| s.name.clone())) else {
            self.no_connection(port);
            cx.notify();
            return;
        };
        let server = api.identity();
        self.ports.failed.remove(&(server.clone(), port));
        self.ports.failed.remove(&(String::new(), port));
        self.ports.stopping = Some((server.clone(), port));
        let task = self.runtime.spawn(async move { api.act(&name, &["ports", &port.to_string(), "stop"], None, false, 20).await });
        cx.spawn(async move |this, cx| {
            let failure = match task.await {
                Ok(Ok(_)) => None,
                Ok(Err(failure)) => Some(stop_server_text(&failure)),
                Err(_) => Some(tr_shared("ports_stop_err_failed", &[("error", "")])),
            };
            let _ = this.update(cx, |this, cx| {
                this.ports.stopping = None;
                if let Some(text) = failure { this.ports.failed.insert((server, port), text); }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
