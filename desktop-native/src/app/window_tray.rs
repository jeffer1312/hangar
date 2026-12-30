//! A janela e a bandeja: o ícone segue a opção de Configurações → Geral, e fechar esconde em vez de encerrar.
use super::*;
use crate::tray::{Tray, TrayEvent};

pub(super) struct WindowTray {
    events: async_channel::Sender<TrayEvent>,
    pub(super) icon: Option<Tray>,
    /// O ícone está sendo criado em outra thread.
    starting: bool,
    pub(super) error: Option<String>,
    /// A janela está escondida na bandeja.
    pub(super) hidden: bool,
    /// SSE da lista ativa (remota) pausado enquanto a janela está na bandeja.
    pub(super) list_paused: bool,
    /// SSEs de listas remotas não-loopback pausados enquanto a janela está na bandeja.
    pub(super) remote_paused: bool,
    /// SSE da conversa aberta pausado enquanto a janela está na bandeja.
    pub(super) session_paused: bool,
    /// Lista loopback mudou na bandeja sem atualizar a UI; reconcilia ao mostrar a janela.
    pub(super) list_dirty: bool,
    /// Sessões da lista ativa encerradas enquanto a janela estava oculta; reconcilia `forget_closed` e recentes ao voltar.
    pub(super) closed_sessions: Vec<String>,
    /// Servidores cujo `live_terms` (`shortcut_terminals` ou queda) mudou na bandeja; reconcilia `live_changed` ao voltar.
    pub(super) live_dirty: HashSet<String>,
    /// Servidores remotos loopback que receberam atualização na bandeja; reconcilia `remote_changed` ao voltar.
    pub(super) remote_dirty: HashSet<String>,
    /// Sessões encerradas em servidores remotos loopback enquanto a janela estava oculta.
    pub(super) remote_closed: HashMap<String, Vec<String>>,
    /// Posição, nome e alça fraca da aba da lista ativa que tinha foco antes de o ramo oculto substituir `self.sessions`.
    pub(super) hidden_focused_tab: Option<(usize, String, WeakFocusHandle)>,
    last_toggle: Option<Instant>,
}

impl WindowTray {
    pub(super) fn new(events: async_channel::Sender<TrayEvent>) -> Self {
        Self {
            events, icon: None, starting: false, error: None, hidden: false,
            list_paused: false, remote_paused: false, session_paused: false, list_dirty: false,
            closed_sessions: Vec::new(), live_dirty: HashSet::new(),
            remote_dirty: HashSet::new(), remote_closed: HashMap::new(),
            hidden_focused_tab: None,
            last_toggle: None,
        }
    }

    pub(super) fn clear_paused(&mut self) {
        self.list_paused = false;
        self.remote_paused = false;
        self.session_paused = false;
        self.list_dirty = false;
        self.closed_sessions.clear();
        self.live_dirty.clear();
        self.remote_dirty.clear();
        self.remote_closed.clear();
        self.hidden_focused_tab = None;
    }
}

/// O segundo clique de um duplo clique no ícone chega como outro pedido: sem isto a janela aparecia e sumia.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

fn is_bounce(since_last: Option<Duration>) -> bool { since_last.is_some_and(|gap| gap < DOUBLE_CLICK) }

/// Fechar só esconde com o ícone de pé e uma bandeja que o mostre: sem isso o app ficaria vivo e invisível.
pub(super) fn hides_on_close(keep: bool, icon_online: Option<bool>) -> bool { keep && icon_online == Some(true) }

impl Hangar {
    /// A marca só muda quando o instalador termina: o vigia acorda nessa hora, sem ler o arquivo à toa.
    pub(super) fn watch_installed_update(window: &mut Window, cx: &mut Context<Self>) {
        use notify::Watcher as _;
        let Some(dir) = std::env::home_dir().map(|home| home.join(".hangar/native")) else { return };
        let _ = std::fs::create_dir_all(&dir);
        let (tx, rx) = async_channel::bounded::<()>(1);
        let first = tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|event| !matches!(event.kind, notify::EventKind::Access(_))) { let _ = tx.try_send(()); }
        }).and_then(|mut watcher| watcher.watch(&dir, notify::RecursiveMode::NonRecursive).map(|()| watcher));
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => { crate::log_line(&format!("reinício por troca do app desligado: vigia de {} falhou: {error}", dir.display())); return }
        };
        // Uma troca gravada antes de o vigia ficar de pé não gera evento: confere uma vez agora.
        let _ = first.try_send(());
        cx.spawn_in(window, async move |this, cx| {
            let _watcher = watcher;
            let mut attempted = None;
            while rx.recv().await.is_ok() {
                // Ocupado (atualizando, rodada), reconfere a cada 5 s até poder reiniciar.
                loop {
                    let Ok(waiting) = this.update_in(cx, |this, window, cx| {
                        let (busy, ready) = {
                            let updater = cx.global::<crate::update::Handle>().0.read(cx);
                            (updater.restart_held(), updater.installed_update_ready(&mut attempted))
                        };
                        if ready { this.restart_from_tray(window, cx); }
                        !ready && busy
                    }) else { return };
                    if !waiting { break; }
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                }
            }
        }).detach();
    }

    /// Põe o ícone de acordo com a opção: cria quando liga, remove quando desliga.
    pub(super) fn sync_tray(&mut self, cx: &mut Context<Self>) {
        if !(crate::tray::SUPPORTED && appearance::get().keep_in_tray) {
            self.window_tray.icon = None;
            self.window_tray.error = None;
            cx.notify();
            return;
        }
        if self.window_tray.icon.is_some() || self.window_tray.starting { return; }
        (self.window_tray.starting, self.window_tray.error) = (true, None);
        let events = self.window_tray.events.clone();
        let task = self.runtime.spawn_blocking(move || crate::tray::start(events));
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.window_tray.starting = false;
                match result {
                    // Desligada enquanto o ícone subia: o que chegou é solto, e some.
                    Ok(icon) if appearance::get().keep_in_tray => { this.window_tray.icon = Some(icon); this.window_tray.error = None; }
                    Err(reason) if appearance::get().keep_in_tray => { eprintln!("tray: {reason}"); this.window_tray.error = Some(reason); }
                    _ => {}
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn closes_to_tray(&self) -> bool {
        hides_on_close(appearance::get().keep_in_tray, self.window_tray.icon.as_ref().map(Tray::online))
    }

    pub(super) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_hidden(true);
        self.window_tray.hidden = true;
        // No Wayland `set_hidden(true)` não dispara callback de perda de foco: marcar inativa para
        // frear animações e atividades ligadas ao foco.
        chrome::set_window_active(false);
        // Pausa screencasts de navegadores e páginas da conversa enquanto a janela está na bandeja.
        self.sync_browser(window, cx);
        self.pages.hide_all();
        self.hide_own_assistant(window, cx);
        self.client_telemetry.hidden(Instant::now());
        self.presence_leave();
        // Na bandeja ninguém lê o ícone nem a página: a conexão do retrato fecha já, sem esperar o próximo evento.
        self.status_ensure();
        // Pausa SSEs de UI (conversa e servidores remotos) e timers periódicos; mantém o SSE loopback
        // vivo para pedidos de navegador (`nav` / `cdp`) sem trabalho de UI.
        self.suspend_background_for_tray();
        // Libera caches de imagem, efeitos e prévia de aba enquanto a janela fica oculta.
        self.close_tab_preview(cx);
        if let Some(old) = self.tab_preview_wallpaper.take() { cx.drop_image(old, Some(window)); }
        self.tab_preview_wallpaper_loading = false;
        // Fundo que ainda carregava não volta com a janela escondida: a volta da bandeja carrega de novo.
        self.backdrop_seq += 1;
        self.backdrop_pending = false;
        self.set_backdrop(None, window, cx);
        if let Some(old) = crate::effects::clear() { cx.drop_image(old, Some(window)); }
        self.prune_session_media(None, window, cx);
        let (title, body) = (tr("tray_notice_title"), tr("tray_notice_body"));
        self.runtime.spawn_blocking(move || if appearance::take_tray_notice() { show_system_notification(&title, &body) });
        cx.notify();
    }

    pub(super) fn show_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_hidden = self.window_tray.hidden;
        if was_hidden {
            window.set_hidden(false);
            self.window_tray.hidden = false;
            self.status_ensure();
            self.client_telemetry.shown(Instant::now());
            self.presence_beat();
            self.resume_background_from_tray(window, cx);
            let a = appearance::get();
            if a.background == appearance::Background::Image
                || (a.background == appearance::Background::Desktop && a.wallpaper == appearance::Wallpaper::Glass) {
                self.refresh_backdrop(window, cx);
            }
        }
        window.activate_window();
        chrome::set_window_active(true);
        if was_hidden {
            self.sync_browser(window, cx);
            self.redraw(panes::Area::Conversation, cx);
            self.redraw(panes::Area::Side, cx);
            // O que chegou com a janela escondida passa a estar à vista.
            if self.assistant_unseen_cards() > 0 { self.mark_assistant_seen(cx); }
        }
        self.notify_all(cx);
    }

    /// Pausa streams e timers de UI enquanto a janela está oculta na bandeja.
    /// Servidores loopback mantêm o SSE de lista vivo para atender `hangar-preview` (`nav` / `/cdp`).
    fn suspend_background_for_tray(&mut self) {
        self.stop_subagent_timer();
        self.side.stop_cost();
        if let Some(task) = self.session_task.take() {
            task.abort();
            self.window_tray.session_paused = true;
            self.chat_online = false;
        }
        if self.api.as_ref().is_some_and(|api| !api.is_loopback())
            && let Some(task) = self.list_task.take()
        {
            task.abort();
            self.window_tray.list_paused = true;
        }
        let mut paused_remote = false;
        self.remote_tasks.retain(|(loopback, task)| {
            if *loopback {
                true
            } else {
                task.abort();
                paused_remote = true;
                false
            }
        });
        if paused_remote {
            self.window_tray.remote_paused = true;
        }
    }

    /// Reconecta SSEs pausados na bandeja e retoma imediatamente os timers de UI.
    fn resume_background_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.window_tray.list_paused)
            && self.list_task.is_none()
            && let Some(api) = self.api.clone()
        {
            let tx = self.tx.clone();
            let connection = self.connection;
            let address = self.address.read(cx).value().to_string();
            let token = self.active_token.clone();
            let invite = self.active_invite();
            self.list_task = Some(self.runtime.spawn(async move {
                api::route::ensure(&api).await;
                let result = api.sessions().await;
                if let Err(error) = &result
                    && let Some((fresh_token, sessions)) = try_local_token_recovery(&api, &address, &token, invite, error, setup::local_install_token).await
                {
                    let _ = tx.send(Envelope {
                        connection,
                        selection: None,
                        payload: Payload::LocalTokenRecovered { address, token: fresh_token, sessions },
                    }).await;
                    return;
                }
                let fatal = result.as_ref().err().is_some_and(|e| matches!(e.status, Some(401 | 403 | 410)));
                if tx.send(Envelope { connection, selection: None, payload: Payload::Sessions(result) }).await.is_err() || fatal { return; }
                forward_stream(api, None, connection, None, tx).await;
            }));
        }
        if std::mem::take(&mut self.window_tray.remote_paused) {
            self.start_remote_lists(cx);
        }
        let had_list_dirty = std::mem::take(&mut self.window_tray.list_dirty);
        if had_list_dirty {
            let list = self.sessions.clone();
            let mut gone = std::mem::take(&mut self.window_tray.closed_sessions);
            let had_closed = !gone.is_empty();
            // Sessão encerrada e recriada com o mesmo nome na bandeja já está viva: não limpar estado dela.
            gone.retain(|name| self.session_named(&self.active_key(), name).is_none());
            gone.sort();
            gone.dedup();
            self.sync_tab_focus(cx);
            if let Some((ix, name, weak_focus)) = self.window_tray.hidden_focused_tab.take()
                && !self.tab_focus.contains_key(&name)
                && (window.focused(cx).is_none() || weak_focus.upgrade().is_some_and(|h| h.is_focused(window)))
            {
                let targets = self.visible_order(cx);
                match targets.len().checked_sub(1).map(|last| ix.min(last)) {
                    Some(next) => {
                        if let Some(focus) = self.row_focus(&targets[next]) { focus.focus(window, cx); }
                        self.scroll_target_tab(&targets[next]);
                    }
                    None => self.root_focus.focus(window, cx),
                }
            }
            self.recents_sessions_changed(had_closed, cx);
            self.reload_missions_if_open(window, cx);
            if self.selected.is_some() && self.open_api.is_none() {
                self.follow_open(&list, window, cx);
            }
            if !gone.is_empty() {
                let server = self.active_key();
                self.forget_closed(&server, &gone, cx);
                self.forget_closed_questions(&server, &gone);
            }
            self.sidebar_sessions_changed(window, cx);
            self.resolve_local_dirs(cx);
            self.tour_dirty = true;
        }
        let remote_dirty = std::mem::take(&mut self.window_tray.remote_dirty);
        let had_remote_dirty = !remote_dirty.is_empty();
        let mut remote_closed = std::mem::take(&mut self.window_tray.remote_closed);
        if had_remote_dirty {
            self.sync_updater_offline(cx);
            for key in remote_dirty {
                self.remote_changed(&key, window, cx);
                if let Some(mut gone) = remote_closed.remove(&key) {
                    gone.retain(|name| self.session_named(&key, name).is_none());
                    gone.sort();
                    gone.dedup();
                    self.forget_closed(&key, &gone, cx);
                }
            }
        }
        // Filhas locais ou remotas recebidas com a janela oculta precisam atualizar o filtro antes da primeira pintura.
        if (had_list_dirty || had_remote_dirty)
            && self.should_filter_child_chatter()
            && self.coord_known_children() != *self.conversation.known_children()
        {
            self.sync_rows(cx);
        }
        for (key, mut gone) in remote_closed {
            gone.retain(|name| self.session_named(&key, name).is_none());
            gone.sort();
            gone.dedup();
            self.forget_closed(&key, &gone, cx);
        }
        self.window_tray.hidden_focused_tab = None;
        for server in std::mem::take(&mut self.window_tray.live_dirty) {
            self.live_changed(&server, window, cx);
        }
        if std::mem::take(&mut self.window_tray.session_paused)
            && self.session_task.is_none()
            && let Some(session) = self.selected.clone()
            && (session.readable() || session.waiting_for_first_input())
            && let Some(api) = self.session_api()
        {
            let has_rows = !self.chat.events.is_empty() || !self.row_ids.is_empty();
            self.chat_online = false;
            self.etag = None;
            self.tail_etag = None;
            self.cached_bytes = None;
            self.session_task = Some(self.runtime.spawn(forward_stream(
                api, Some(session.name), self.connection, Some(self.selection), self.tx.clone(),
            )));
            self.load_history(cx);
            if has_rows { self.set_loading(false); }
        }
        if self.history_installed {
            self.restart_subagent_count(cx);
        }
        if self.files_visible() {
            self.poll_file_changes(cx);
        }
    }

    fn restart_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updater = cx.global::<crate::update::Handle>().0.clone();
        let task = match updater.update(cx, |updater, cx| updater.restart_desktop(cx)) {
            Ok(task) => task,
            Err(reason) => {
                self.show_from_tray(window, cx);
                window.push_notification(Notification::error(reason), cx);
                return;
            }
        };
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let outcome = task.await.unwrap_or_else(|error| {
                let reason = format!("tarefa do reinício: {error}");
                crate::log_line(&reason);
                Err(reason)
            });
            let reached = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| {
                match &outcome {
                    Ok(()) => {
                        this.window_tray.icon = None;
                        cx.quit();
                    }
                    Err(reason) => {
                        updater.update(cx, |updater, cx| updater.finish_desktop_restart(cx));
                        this.show_from_tray(window, cx);
                        window.push_notification(Notification::error(format!("{} ({reason})", tr("app_restart_failed"))), cx);
                    }
                }
            }).is_ok()).unwrap_or(false);
            // Sem a janela, o desfecho ainda vale: preso em DesktopRestart, o app recusaria atualizar até reabrir.
            if !reached {
                crate::log_line(&format!("reinício pela bandeja concluído sem a janela: {}", outcome.as_ref().err().map_or("app novo de pé", String::as_str)));
                match outcome {
                    Ok(()) => {
                        let _ = this.update(cx, |this, _| this.window_tray.icon = None);
                        cx.update(|cx| cx.quit());
                    }
                    Err(_) => { updater.update(cx, |updater, cx| updater.finish_desktop_restart(cx)); }
                }
            }
        }).detach();
    }

    pub(super) fn on_tray_event(&mut self, event: TrayEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event == TrayEvent::Toggle {
            let now = Instant::now();
            if is_bounce(self.window_tray.last_toggle.map(|last| now.duration_since(last))) { return; }
            self.window_tray.last_toggle = Some(now);
        }
        match event {
            // Minimizada conta como fora da tela: o clique a traz de volta em vez de escondê-la.
            TrayEvent::Toggle if !self.window_tray.hidden && window.is_visible() && self.closes_to_tray() => self.hide_to_tray(window, cx),
            TrayEvent::Toggle | TrayEvent::Show => self.show_from_tray(window, cx),
            TrayEvent::Restart => self.restart_from_tray(window, cx),
            // O ícone sai antes: encerrar com ele de pé deixa um ícone morto na bandeja do Windows.
            TrayEvent::Quit => { self.window_tray.icon = None; cx.quit(); }
            TrayEvent::Host(online) => {
                // A bandeja sumiu com a janela escondida: sem ícone não haveria como voltar.
                if !online && self.window_tray.hidden { self.show_from_tray(window, cx); }
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{hides_on_close, is_bounce};
    use core::prelude::v1::test;
    use std::time::Duration;

    #[test]
    fn the_second_click_of_a_double_click_is_ignored() {
        assert!(!is_bounce(None));
        assert!(is_bounce(Some(Duration::from_millis(120))));
        assert!(!is_bounce(Some(Duration::from_millis(900))));
    }

    #[test]
    fn closing_only_hides_with_the_option_on_and_a_tray_showing_the_icon() {
        assert!(hides_on_close(true, Some(true)));
        // Opção desligada, ícone que ainda não subiu (ou falhou) e bandeja ausente: fechar encerra.
        assert!(!hides_on_close(false, Some(true)));
        assert!(!hides_on_close(true, None));
        assert!(!hides_on_close(true, Some(false)));
    }
}
