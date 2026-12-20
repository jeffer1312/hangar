//! Janela destacada do navegador (embutido no Linux e remoto em qualquer sistema) e abertura no
//! navegador do sistema com túnel automático quando a sessão pertence a outra máquina.
use std::{net::{IpAddr, Ipv4Addr, Ipv6Addr}, time::Duration};

use super::*;
use super::ports_panel::{forward_text, open_text, owner_server};
use crate::port_forward::{ForwardError, ForwardState, OpenError};

/// Conteúdo hospedado por uma janela destacada do navegador.
#[derive(Clone)]
pub(super) enum DetachedContent {
    #[cfg(target_os = "linux")]
    Local(Entity<super::browser::BrowserPanel>),
    Remote(Entity<super::remote_browser::RemoteBrowser>),
}

/// Janela secundária aberta para um navegador destacado (chave `(servidor::sessão, remoto)`).
pub(super) struct DetachedWindow {
    pub(super) handle: gpui::AnyWindowHandle,
    pub(super) content: DetachedContent,
}

struct BrowserPopoutView {
    content: DetachedContent,
}

impl Render for BrowserPopoutView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.content {
            #[cfg(target_os = "linux")]
            DetachedContent::Local(panel) => panel.clone().into_any_element(),
            DetachedContent::Remote(remote) => remote.clone().into_any_element(),
        };
        div().size_full().flex().flex_col().bg(theme::surface()).text_color(theme::text()).child(body)
    }
}

/// Cartão exibido na aba Navegador enquanto o navegador da sessão está em janela separada.
/// Compartilhado com a animação da novidade para garantir fidelidade visual (`anchor_dock` só no painel real).
pub(crate) fn detached_placeholder_view(title: String, body: String, focus: Button, dock: Button, anchor_dock: bool) -> Stateful<Div> {
    let dock_slot = if anchor_dock {
        popup::anchor(div().flex_shrink_0(), crate::tour::anchors::BROWSER_POPOUT).child(dock)
    } else {
        div().flex_shrink_0().child(dock)
    };
    div().id("browser-detached-placeholder").size_full().flex().flex_col().items_center().justify_center().gap_2().p_4()
        .child(div().size(px(34.)).rounded(px(10.)).bg(theme::accent().opacity(0.12))
            .flex().items_center().justify_center()
            .child(chrome::small_icon(IconName::Maximize, 16., theme::accent())))
        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).text_center().child(title))
        .child(div().max_w(px(280.)).text_size(px(11.5)).text_color(theme::muted()).text_center().whitespace_normal().child(body))
        .child(div().flex().flex_wrap().items_center().justify_center().gap_2().pt_1().child(focus).child(dock_slot))
}

/// Classificação de URLs loopback para abertura pelo túnel remoto.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum LoopbackTarget {
    /// Destino suportado pelo túnel: `(url_parseada, porta, host_loopback)`.
    /// `host_loopback` é `None` para `localhost`/`*.localhost` (escolha automática do servidor) ou `Some(127.0.0.1)` /
    /// `Some(::1)` para IP explícito.
    Forward(url::Url, u16, Option<IpAddr>),
    /// Outro IP de loopback explícito (ex.: `127.0.0.2`), não aceito como `host` pelo `/api/port-tunnel`.
    UnsupportedIp,
}

/// Se `raw` for `http(s)://localhost:<porta>/...` (ou `127.0.0.1` / `[::1]` / `*.localhost`),
/// devolve `Some(LoopbackTarget::Forward(...))`; outros IPs loopback (como `127.0.0.2`) devolvem
/// `Some(LoopbackTarget::UnsupportedIp)`; endereços públicos ou não HTTP(S) devolvem `None`.
pub(super) fn loopback_open_target(raw: &str) -> Option<LoopbackTarget> {
    let url = url::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") { return None; }
    let host = match url.host()? {
        url::Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            if domain == "localhost" || domain.ends_with(".localhost") {
                None
            } else {
                return None;
            }
        }
        url::Host::Ipv4(ip) if ip == Ipv4Addr::LOCALHOST => Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        url::Host::Ipv4(ip) if ip.is_loopback() => return Some(LoopbackTarget::UnsupportedIp),
        url::Host::Ipv6(ip) if ip == Ipv6Addr::LOCALHOST => Some(IpAddr::V6(Ipv6Addr::LOCALHOST)),
        _ => return None,
    };
    let port = url.port_or_known_default()?;
    Some(LoopbackTarget::Forward(url, port, host))
}

fn notify_browser_error(notify_handle: Option<gpui::AnyWindowHandle>, main_window: &mut Window, msg: String, cx: &mut App) {
    let shown = notify_handle.is_some_and(|handle| {
        handle != main_window.window_handle()
            && handle.update(cx, |_, popout_window, cx| {
                popout_window.push_notification(Notification::error(msg.clone()), cx);
            }).is_ok()
    });
    if !shown {
        main_window.push_notification(Notification::error(msg), cx);
    }
}

fn notify_browser_error_async(notify_handle: Option<gpui::AnyWindowHandle>, msg: String, cx: &mut gpui::AsyncWindowContext) {
    let shown = notify_handle.is_some_and(|handle| {
        handle.update(cx, |_, popout_window, cx| {
            popout_window.push_notification(Notification::error(msg.clone()), cx);
        }).is_ok()
    });
    if !shown {
        let _ = cx.update(|window, cx| window.push_notification(Notification::error(msg), cx));
    }
}

/// Substitui a porta pela porta local do túnel, normalizando hosts IP loopback (`[::1]`, `127.0.0.2`, …) para
/// `127.0.0.1` (onde `PortForwards` escuta) e preservando `localhost`, `*.localhost`, caminho, query e fragmento.
pub(super) fn replace_port(mut url: url::Url, local: u16) -> String {
    if matches!(url.host(), Some(url::Host::Ipv6(_)))
        || matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip != Ipv4Addr::LOCALHOST)
    {
        let _ = url.set_ip_host(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let _ = url.set_port(Some(local));
    url.to_string()
}

/// Diz se `port` já é a porta local de um encaminhamento ativo dessa máquina (evita túnel duplo no Windows/macOS).
pub(super) fn already_forwarded_local(forwards: &[ForwardState], port: u16) -> bool {
    forwards.iter().any(|forward| forward.local == port)
}

/// Título da janela destacada: `"Hangar · <sessão>"`, ou `"Hangar · Navegador"` sem nome.
pub(super) fn detached_window_title(key: &str) -> String {
    let session = key.rsplit_once("::").map(|(_, name)| name).unwrap_or(key).trim();
    if session.is_empty() || session == "*" {
        format!("Hangar · {}", tr("browser"))
    } else {
        format!("Hangar · {session}")
    }
}

impl Hangar {
    /// Abre `url` no navegador preferido (Ardia quando o Beta está ligado, senão navegador padrão do sistema). Se a
    /// sessão `key` pertencer a outra máquina e a URL apontar para `localhost`/`127.0.0.1`/`[::1]`, abre (ou reutiliza)
    /// o túnel de porta antes e preserva caminho e query.
    pub(super) fn open_browser_url_outside(
        &mut self,
        key: &str,
        url: String,
        from_remote_view: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_browser_url_outside_inner(key, url, from_remote_view, false, window, cx);
    }

    fn open_browser_url_outside_inner(
        &mut self,
        key: &str,
        url: String,
        from_remote_view: bool,
        cowatch_ardia: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open_now = |this: &mut Self, target: &str, cx: &mut Context<Self>| {
            if cowatch_ardia {
                if (target.starts_with("http://") || target.starts_with("https://")) && launch_ardia_gui(Some(target)) {
                    this.send_ardia_cowatch_prompt(key, cx);
                }
            } else {
                open_in_preferred_browser(target, cx);
            }
        };
        let Some((server, _)) = key.rsplit_once("::") else {
            return open_now(self, &url, cx);
        };
        let remote_api = owner_server(&self.servers, server)
            .then(|| self.machine_api(server))
            .flatten()
            .filter(|api| !api.is_loopback());
        let (Some(api), Some(target)) = (remote_api, loopback_open_target(&url)) else {
            return open_now(self, &url, cx);
        };
        // Se o clique saiu de uma janela destacada, mostra eventual erro lá (caindo para a principal se fechou).
        let notify_handle = self.side.detached_browsers
            .get(&(key.to_owned(), from_remote_view))
            .map(|d| d.handle);
        let (parsed, port, host) = match target {
            LoopbackTarget::Forward(parsed, port, host) => (parsed, port, host),
            LoopbackTarget::UnsupportedIp => {
                let msg = tr("browser_open_out_failed").replace("{error}", &tr("browser_open_out_unsupported_host"));
                notify_browser_error(notify_handle, window, msg, cx);
                return;
            }
        };
        // No Windows/macOS o navegador embutido local já navega na porta local encaminhada; o remoto mostra a porta de lá.
        let server_id = api.identity();
        if !from_remote_view && cfg!(not(target_os = "linux")) && already_forwarded_local(&self.ports.forwards.list(&server_id), port) {
            return open_now(self, &url, cx);
        }
        let existed = self.ports.forwards.local_for_host(&server_id, port, host).is_some();
        let Some(opening) = self.forward_port_for(server, port, host, Some(key.to_owned()), false, cx) else {
            return open_now(self, &url, cx);
        };
        let token = self.server_token(server);
        let runtime = self.runtime.handle().clone();
        let cowatch_key = key.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            match opening.wait().await {
                Some(Ok(local)) => {
                    // Confirma que o destino remoto `(port, host)` aceita o túnel antes de abrir a aba no navegador do sistema.
                    let check = runtime.spawn(async move { crate::port_forward::tunnel(&api, &token, port, host).await }).await;
                    match check {
                        Ok(Ok(_socket)) => {
                            // Só abre se o encaminhamento não tiver sido parado enquanto o check estava em voo.
                            let still_active = this.read_with(cx, |this, _| {
                                this.ports.forwards.local_for_host(&server_id, port, host) == Some(local)
                            }).unwrap_or(false);
                            if still_active {
                                let target = replace_port(parsed, local);
                                if cowatch_ardia {
                                    if launch_ardia_gui(Some(&target)) {
                                        let _ = this.update(cx, |this, cx| this.send_ardia_cowatch_prompt(&cowatch_key, cx));
                                    }
                                } else {
                                    let _ = cx.update(|_, cx| open_in_preferred_browser(&target, cx));
                                }
                            }
                        }
                        Ok(Err(error)) => {
                            if !existed {
                                let _ = this.update(cx, |this, cx| {
                                    this.ports.forwards.close_host(&server_id, port, host);
                                    this.clear_forward_origin_if_unused(&server_id, port);
                                    cx.notify();
                                });
                            }
                            let msg = tr("browser_open_out_failed").replace("{error}", &forward_text(error));
                            notify_browser_error_async(notify_handle, msg, cx);
                        }
                        Err(_) => {
                            if !existed {
                                let _ = this.update(cx, |this, cx| {
                                    this.ports.forwards.close_host(&server_id, port, host);
                                    this.clear_forward_origin_if_unused(&server_id, port);
                                    cx.notify();
                                });
                            }
                            let msg = tr("browser_open_out_failed").replace("{error}", &forward_text(ForwardError::Network));
                            notify_browser_error_async(notify_handle, msg, cx);
                        }
                    }
                }
                // Servidor é esta mesma máquina acessada por outro endereço (ex.: Tailscale): abre direto.
                Some(Err(OpenError::SameMachine)) => {
                    if cowatch_ardia {
                        if launch_ardia_gui(Some(&url)) {
                            let _ = this.update(cx, |this, cx| this.send_ardia_cowatch_prompt(&cowatch_key, cx));
                        }
                    } else {
                        let _ = cx.update(|_, cx| open_in_preferred_browser(&url, cx));
                    }
                }
                Some(Err(error)) => {
                    let msg = tr("browser_open_out_failed").replace("{error}", &open_text(error));
                    notify_browser_error_async(notify_handle, msg, cx);
                }
                None => {}
            }
        }).detach();
    }

    /// Botão "Ver junto no Ardia": abre a URL atual (ou a janela do Ardia) e só envia o pedido de acompanhamento ao
    /// agente depois de confirmar que o Ardia abriu (incluindo conclusão do túnel em URL local remota).
    pub(super) fn start_ardia_cowatch(&mut self, key: &str, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match url {
            Some(url) => self.open_browser_url_outside_inner(key, url, false, true, window, cx),
            None => {
                if launch_ardia_gui(None) {
                    self.send_ardia_cowatch_prompt(key, cx);
                }
            }
        }
    }

    fn send_ardia_cowatch_prompt(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.browser_key().as_deref() != Some(key) || !self.can_send() { return; }
        let Some(session_key) = self.selected_key() else { return };
        let text = tr("browser_ardia_cowatch_prompt");
        let timing = self.queue_timing(false, true, &text);
        let known = self.known_event_ids();
        self.deliver(session_key, text.clone(), text, timing, known, None, cx);
    }

    pub(super) fn toggle_browser_popout(&mut self, key: &str, remote: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.detached_browsers.contains_key(&(key.to_owned(), remote)) {
            self.dock_browser(key, remote, window, cx);
        } else {
            self.popout_browser(key, remote, window, cx);
        }
    }

    pub(super) fn popout_browser(&mut self, key: &str, remote: bool, main_window: &mut Window, cx: &mut Context<Self>) {
        let map_key = (key.to_owned(), remote);
        if self.side.detached_browsers.contains_key(&map_key) {
            self.focus_detached_browser(key, remote, main_window, cx);
            return;
        }
        // A janela abre depois deste quadro: um segundo clique até lá abriria outra janela para a mesma página.
        if self.side.popouts_opening.contains(&map_key) { return; }
        let content = if remote {
            let Some(view) = self.side.remote_browsers.get(key).cloned() else { return };
            DetachedContent::Remote(view)
        } else {
            #[cfg(target_os = "linux")]
            {
                let Some(panel) = self.side.browsers.get(key).cloned() else { return };
                DetachedContent::Local(panel)
            }
            #[cfg(not(target_os = "linux"))]
            { return; }
        };
        let title = detached_window_title(key);
        let main_handle = main_window.window_handle();
        let owner = cx.weak_entity();
        let key_owned = key.to_owned();
        let content_for_window = content.clone();
        let bounds = Bounds::centered(None, size(px(1280.), px(860.)), cx);
        let opening = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("com.hangar.native".into()),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            window_background: WindowBackgroundAppearance::Opaque,
            inactive_frame_interval: Some(Duration::from_millis(33)),
            ..Default::default()
        }, move |popout_window, cx| {
            let popout_handle = popout_window.window_handle();
            match &content_for_window {
                #[cfg(target_os = "linux")]
                DetachedContent::Local(panel) => {
                    panel.update(cx, |panel, cx| {
                        panel.set_detached(true, cx);
                        panel.bind_window(popout_window, cx);
                        panel.set_shown(true, false, cx);
                    });
                }
                DetachedContent::Remote(view) => {
                    view.update(cx, |view, cx| {
                        view.set_detached(true, cx);
                        view.bind_window(popout_window, cx);
                        view.set_shown(true, cx);
                    });
                }
            }
            let close_owner = owner.clone();
            let close_key = key_owned.clone();
            popout_window.on_window_should_close(cx, move |_, cx| {
                let owner = close_owner.clone();
                let key = close_key.clone();
                cx.defer(move |cx| {
                    let _ = main_handle.update(cx, |_, main_window, cx| {
                        let _ = owner.update(cx, |this, cx| this.on_detached_closed(&key, remote, popout_handle, main_window, cx));
                    });
                });
                true
            });
            let view = cx.new(|_| BrowserPopoutView { content: content_for_window });
            let release_owner = owner;
            let release_key = key_owned;
            cx.observe_release(&view, move |_, cx| {
                let owner = release_owner.clone();
                let key = release_key.clone();
                cx.defer(move |cx| {
                    let _ = main_handle.update(cx, |_, main_window, cx| {
                        let _ = owner.update(cx, |this, cx| this.on_detached_closed(&key, remote, popout_handle, main_window, cx));
                    });
                });
            }).detach();
            cx.new(|cx| Root::new(view, popout_window, cx))
        });
        self.side.popouts_opening.insert(map_key.clone());
        cx.spawn_in(main_window, async move |this, cx| {
            let opened = opening.await;
            let _ = this.update_in(cx, |this, main_window, cx| {
                this.side.popouts_opening.remove(&map_key);
                match opened {
                    Ok(window_handle) => {
                        // A página pode ter fechado enquanto a janela abria: sem ela, a janela nova não fica órfã.
                        let (key, remote) = (&map_key.0, map_key.1);
                        let open = if remote { this.side.remote_browsers.contains_key(key) } else { this.side.browsers.contains_key(key) };
                        if !open {
                            let _ = window_handle.update(cx, |_, window, _| window.remove_window());
                            return;
                        }
                        this.side.detached_browsers.insert(map_key, DetachedWindow {
                            handle: window_handle.into(),
                            content,
                        });
                        cx.notify();
                    }
                    Err(error) => {
                        eprintln!("[nav] não foi possível abrir janela destacada: {error}");
                        main_window.push_notification(Notification::error(tr("browser_popout_failed")), cx);
                    }
                }
            });
        }).detach();
    }

    pub(super) fn focus_detached_browser(&mut self, key: &str, remote: bool, main_window: &mut Window, cx: &mut Context<Self>) {
        let Some(handle) = self.side.detached_browsers.get(&(key.to_owned(), remote)).map(|d| d.handle) else { return };
        if handle.update(cx, |_, window, _| window.activate_window()).is_err() {
            self.on_detached_closed(key, remote, handle, main_window, cx);
        }
    }

    pub(super) fn dock_browser(&mut self, key: &str, remote: bool, main_window: &mut Window, cx: &mut Context<Self>) {
        let Some(detached) = self.side.detached_browsers.remove(&(key.to_owned(), remote)) else { return };
        match &detached.content {
            #[cfg(target_os = "linux")]
            DetachedContent::Local(panel) => {
                panel.update(cx, |panel, cx| {
                    panel.set_detached(false, cx);
                    panel.bind_window(main_window, cx);
                });
            }
            DetachedContent::Remote(view) => {
                view.update(cx, |view, cx| {
                    view.set_detached(false, cx);
                    view.bind_window(main_window, cx);
                });
            }
        }
        let handle = detached.handle;
        cx.defer(move |cx| { let _ = handle.update(cx, |_, window, _| window.remove_window()); });
        // Atualiza visibilidade/conexão imediatamente (mesmo quando a janela principal está oculta na bandeja).
        self.sync_browser(main_window, cx);
        cx.notify();
    }

    /// Encaixa qualquer janela destacada (local e remota) da sessão `key` de volta à janela principal.
    /// Usado ao fechar a aba Navegador no `×` (onde o `BrowserPanel` permanece vivo para reabrir pelo `+`).
    pub(super) fn dock_all_for_key(&mut self, key: &str, main_window: &mut Window, cx: &mut Context<Self>) {
        self.dock_browser(key, false, main_window, cx);
        self.dock_browser(key, true, main_window, cx);
    }

    fn on_detached_closed(&mut self, key: &str, remote: bool, closed: gpui::AnyWindowHandle, main_window: &mut Window, cx: &mut Context<Self>) {
        let map_key = (key.to_owned(), remote);
        if !self.side.detached_browsers.get(&map_key).is_some_and(|d| d.handle == closed) { return; }
        let Some(detached) = self.side.detached_browsers.remove(&map_key) else { return };
        match &detached.content {
            #[cfg(target_os = "linux")]
            DetachedContent::Local(panel) => {
                panel.update(cx, |panel, cx| {
                    panel.set_detached(false, cx);
                    panel.bind_window(main_window, cx);
                });
            }
            DetachedContent::Remote(view) => {
                view.update(cx, |view, cx| {
                    view.set_detached(false, cx);
                    view.bind_window(main_window, cx);
                });
            }
        }
        self.sync_browser(main_window, cx);
        cx.notify();
    }

    fn close_detached_one(&mut self, key: &str, remote: bool, cx: &mut Context<Self>) {
        let Some(detached) = self.side.detached_browsers.remove(&(key.to_owned(), remote)) else { return };
        match &detached.content {
            #[cfg(target_os = "linux")]
            DetachedContent::Local(panel) => { panel.update(cx, |panel, cx| panel.set_detached(false, cx)); }
            DetachedContent::Remote(view) => { view.update(cx, |view, cx| view.set_detached(false, cx)); }
        }
        let handle = detached.handle;
        cx.defer(move |cx| { let _ = handle.update(cx, |_, window, _| window.remove_window()); });
    }

    pub(super) fn close_detached_browser(&mut self, key: &str, cx: &mut Context<Self>) {
        self.close_detached_one(key, false, cx);
        self.close_detached_one(key, true, cx);
    }

    pub(super) fn close_detached_local(&mut self, key: &str, cx: &mut Context<Self>) {
        self.close_detached_one(key, false, cx);
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn close_detached_if_remote(&mut self, key: &str, cx: &mut Context<Self>) {
        self.close_detached_one(key, true, cx);
    }

    pub(super) fn close_all_detached_browsers(&mut self, cx: &mut Context<Self>) {
        for (_, detached) in self.side.detached_browsers.drain() {
            let handle = detached.handle;
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(super) fn is_local_browser_detached(&self, key: &str, entity_id: gpui::EntityId) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.side.detached_browsers.get(&(key.to_owned(), false))
                .is_some_and(|d| matches!(&d.content, DetachedContent::Local(p) if p.entity_id() == entity_id))
        }
        #[cfg(not(target_os = "linux"))]
        { let _ = (key, entity_id); false }
    }

    pub(super) fn is_remote_browser_detached(&self, key: &str, entity_id: gpui::EntityId) -> bool {
        self.side.detached_browsers.get(&(key.to_owned(), true))
            .is_some_and(|d| matches!(&d.content, DetachedContent::Remote(r) if r.entity_id() == entity_id))
    }

    pub(super) fn render_detached_browser_placeholder(&self, key: String, remote: bool, cx: &mut Context<Self>) -> AnyElement {
        let focus_key = key.clone();
        let focus = Button::new("browser-detached-focus").primary().xsmall().icon(IconName::Maximize).label(tr("browser_detached_focus"))
            .on_click(cx.listener(move |this, _, window, cx| this.focus_detached_browser(&focus_key, remote, window, cx)));
        let dock = Button::new("browser-detached-dock").outline().xsmall().icon(IconName::PanelRight).label(tr("browser_dock"))
            .on_click(cx.listener(move |this, _, window, cx| this.dock_browser(&key, remote, window, cx)));
        detached_placeholder_view(tr("browser_detached_title"), tr("browser_detached_body"), focus, dock, true).into_any_element()
    }
}

/// Abre `url` no Ardia quando o Ardia Beta está ligado e instalado neste computador; caso contrário, no navegador
/// padrão do sistema.
pub(super) fn open_in_preferred_browser(url: &str, cx: &mut App) {
    if crate::appearance::get().ardia_browser
        && (url.starts_with("http://") || url.starts_with("https://"))
        && launch_ardia_gui(Some(url))
    {
        return;
    }
    cx.open_url(url);
}

/// Abre a janela do navegador Ardia (opcionalmente em `url`), sem herdar os descritores de pipe CDP do Chromium
/// embutido. Nunca chama a CLI `~/.local/bin/ardia`.
pub(super) fn launch_ardia_gui(url: Option<&str>) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let Some(bin) = find_ardia_gui_in(&home) else { return false };
        let mut cmd = Command::new(&bin);
        if let Some(url) = url { cmd.arg(url); }
        cmd.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // Fecha apenas fds herdados sem FD_CLOEXEC, preservando o pipe interno de erro de `exec` do Rust.
        // SAFETY: `fcntl(F_GETFD)` e `close` são async-signal-safe entre `fork` e `exec`.
        unsafe {
            cmd.pre_exec(|| {
                for fd in 3..1024 {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 && (flags & libc::FD_CLOEXEC) == 0 {
                        libc::close(fd);
                    }
                }
                Ok(())
            });
        }
        match cmd.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || { let _ = child.wait(); });
                true
            }
            Err(e) => {
                eprintln!("[nav] Ardia nao abriu ({}): {e}", bin.display());
                false
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let Some(app) = find_ardia_macos_app(&home) else { return false };
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg(&app);
        if let Some(url) = url { cmd.arg(url); }
        match cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || { let _ = child.wait(); });
                true
            }
            Err(e) => {
                eprintln!("[nav] Ardia nao abriu ({}): {e}", app.display());
                false
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::process::{Command, Stdio};
        let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default();
        let local = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        let Some(bin) = [
            local.join("Programs").join("Ardia").join("Ardia.exe"),
            local.join("Ardia").join("Application").join("Ardia.exe"),
            local.join("Ardia").join("Application").join("ardia.exe"),
        ].into_iter().find(|p| p.is_file()) else { return false };
        let mut cmd = Command::new(&bin);
        if let Some(url) = url { cmd.arg(url); }
        match cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || { let _ = child.wait(); });
                true
            }
            Err(e) => {
                eprintln!("[nav] Ardia nao abriu ({}): {e}", bin.display());
                false
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        false
    }
}

#[cfg(target_os = "macos")]
fn find_ardia_macos_app(home: &std::path::Path) -> Option<std::path::PathBuf> {
    [
        home.join(".hangar/ardia/Ardia.app"),
        home.join("Applications/Ardia.app"),
        std::path::PathBuf::from("/Applications/Ardia.app"),
    ]
    .into_iter()
    .find(|app| app.join("Contents/MacOS/Ardia").is_file())
}

#[cfg(target_os = "linux")]
fn find_ardia_gui_in(home: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &std::path::Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0));
    [
        home.join(".hangar/ardia/current/ardia-launch"),
        home.join(".hangar/ardia/current/ardia"),
        std::path::PathBuf::from("/usr/bin/ardia"),
        std::path::PathBuf::from("/usr/lib/ardia/ardia-launch"),
        std::path::PathBuf::from("/opt/ardia/ardia"),
        home.join(".local/lib/ardia/ardia"),
        home.join(".local/share/ardia/ardia"),
    ]
    .into_iter()
    .find(|p| is_exec(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn loopback_open_target_accepts_loopback_and_ignores_public_or_non_http() {
        let Some(LoopbackTarget::Forward(url, port, host)) = loopback_open_target("http://localhost:3000/app?tab=2#top") else { panic!("expected forward") };
        assert_eq!((port, host), (3000, None));
        assert_eq!(replace_port(url, 41234), "http://localhost:41234/app?tab=2#top");

        let Some(LoopbackTarget::Forward(url, port, host)) = loopback_open_target("http://127.0.0.1:5173/login") else { panic!("expected forward") };
        assert_eq!((port, host), (5173, Some(IpAddr::V4(Ipv4Addr::LOCALHOST))));
        assert_eq!(replace_port(url, 5174), "http://127.0.0.1:5174/login");

        // PortForwards escuta em 127.0.0.1 (a URL local normaliza para 127.0.0.1), mas preserva ::1 no túnel remoto.
        let Some(LoopbackTarget::Forward(url, port, host)) = loopback_open_target("http://[::1]:8080/api") else { panic!("expected forward") };
        assert_eq!((port, host), (8080, Some(IpAddr::V6(Ipv6Addr::LOCALHOST))));
        assert_eq!(replace_port(url, 18080), "http://127.0.0.1:18080/api");

        // IPs de loopback fora de 127.0.0.1 / ::1 não são substituídos por outro destino.
        assert_eq!(loopback_open_target("http://127.0.0.2:8080/api"), Some(LoopbackTarget::UnsupportedIp));

        let Some(LoopbackTarget::Forward(url, port, host)) = loopback_open_target("http://app.localhost:4000/") else { panic!("expected forward") };
        assert_eq!((port, host), (4000, None));
        assert_eq!(replace_port(url, 14000), "http://app.localhost:14000/");

        assert!(loopback_open_target("https://example.com/docs").is_none());
        assert!(loopback_open_target("file:///tmp/a.html").is_none());
        assert!(loopback_open_target("about:blank").is_none());
    }

    #[test]
    fn already_forwarded_local_detects_matching_local_port() {
        let forwards = vec![ForwardState { port: 3000, host: None, local: 3001, error: None }];
        assert!(already_forwarded_local(&forwards, 3001));
        assert!(!already_forwarded_local(&forwards, 3000));
    }

    #[test]
    fn detached_window_title_uses_session_name_when_present() {
        assert_eq!(detached_window_title("http://pc:8765::meu-projeto"), "Hangar · meu-projeto");
        assert_eq!(detached_window_title("sessao"), "Hangar · sessao");
        assert_eq!(detached_window_title("*"), format!("Hangar · {}", tr("browser")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ardia_gui_finder_never_picks_cli_path() {
        let dir = std::env::temp_dir().join(format!("hangar-ardia-gui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".local/bin")).unwrap();
        std::fs::write(dir.join(".local/bin/ardia"), "#!/bin/sh\n").unwrap();
        if let Some(found) = find_ardia_gui_in(&dir) {
            assert!(!found.ends_with(".local/bin/ardia"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
