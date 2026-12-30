//! Player do PC desta máquina: o estado do evento `music` da lista do servidor local, o cartão da barra cheia e o
//! popover do trilho e das abas. A música toca no computador do app, por isso só o servidor de loopback conta.
use super::*;
use crate::api::music::{MusicState, Player, Playback};
use crate::api::music::Command;
use crate::appearance::MusicPlayer;
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// O que o cartão pediu; a linha de causa diz qual ação falhou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action { Toggle, Previous, Next, Seek, Volume, Switch }

/// A barra que está sendo arrastada: o comando só sai ao soltar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bar { Seek, Volume }

type SharedBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(super) struct Music {
    state: Option<MusicState>,
    /// De qual servidor veio o estado: só a queda dele tira o cartão, e é ele que recebe os comandos.
    source: Option<String>,
    /// A causa do último comando que falhou; some no próximo comando.
    error: Option<String>,
    busy: Option<Action>,
    /// O popover do trilho e das abas.
    pub(super) open: bool,
    drag: Option<(Bar, f32)>,
    /// O botão do mouse segue apertado sobre a barra.
    pressing: bool,
    seek_bounds: SharedBounds,
    volume_bounds: SharedBounds,
    /// Capa da faixa atual; `RefCell` porque o cartão se desenha com `&self`.
    art: RefCell<crate::media::MediaCache<(String, String)>>,
}

impl Default for Music {
    fn default() -> Self {
        Self { state: None, source: None, error: None, busy: None, open: false, drag: None, pressing: false, seek_bounds: Rc::default(),
            volume_bounds: Rc::default(), art: RefCell::new(crate::media::MediaCache::with_budget(ART_BUDGET)) }
    }
}

/// Uma capa só fica guardada: a da faixa na tela.
const ART_BUDGET: usize = 4 * 1024 * 1024;
/// Esperas entre as tentativas de buscar a capa: uma oscilação da rede não deixa a faixa inteira sem ela.
const ART_RETRIES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(8)];
/// O passo das setas do teclado na posição e no volume.
const SEEK_STEP_MS: u64 = 5_000;
const VOLUME_STEP: u8 = 5;
/// Estado mais antigo que o da tela por mais que isto não é atraso: o relógio do computador voltou.
const CLOCK_JUMP_MS: u64 = 5_000;
/// Lado da capa decodificada: o dobro do maior desenho, para a tela de escala 2.
const ART_SIDE: u32 = 112;

/// Um player no seletor do cartão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice { pub(crate) id: String, pub(crate) label: String, pub(crate) selected: bool }

/// Os controles do cartão que o app do player aceita.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Controls { pub(super) previous: bool, pub(super) toggle: bool, pub(super) next: bool, pub(super) seek: bool, pub(super) volume: bool }

impl Music {
    /// Quadro `music` da lista da máquina `server`. Só vale o de um servidor desta máquina (`here`), e com dois deles o
    /// primeiro que mandou, até cair; devolve se o cartão muda.
    pub(super) fn receive(&mut self, server: &str, here: bool, data: &Value) -> bool {
        if !here || self.source.as_deref().is_some_and(|source| source != server) { return false; }
        match MusicState::deserialize(data) {
            Ok(state) => { self.source = Some(server.to_owned()); self.accept(state) }
            // Corpo ilegível não apaga o cartão: fica o último bom.
            Err(_) => false,
        }
    }

    /// Estado novo (evento ou resposta de comando). O mais antigo que o aplicado chegou fora de ordem e fica de fora.
    pub(super) fn accept(&mut self, state: MusicState) -> bool {
        if self.state.as_ref().is_some_and(|old| *old == state || state.at_ms < old.at_ms && old.at_ms - state.at_ms <= CLOCK_JUMP_MS) { return false; }
        let before = self.on_card();
        self.state = Some(state);
        // A barra arrastada é da faixa que estava ali: solta depois da troca, mexeria na faixa ou no app seguinte.
        if self.drag.is_some() && self.on_card() != before { (self.drag, self.pressing) = (None, false); }
        true
    }

    /// O player e a faixa do cartão: título, artista e duração, que duas faixas podem ter o mesmo título.
    fn on_card(&self) -> Option<(String, Option<(String, String, Option<u64>)>)> {
        self.current().map(|p| (p.id.clone(), p.track.as_ref().map(|t| (t.title.clone(), t.artist.clone(), t.duration_ms))))
    }

    /// O servidor `server` caiu ou saiu: o cartão que veio dele some até a leitura nova.
    pub(super) fn clear(&mut self, server: &str) -> bool {
        if self.source.as_deref() != Some(server) { return false; }
        (self.source, self.drag, self.pressing) = (None, None, false);
        self.state.take().is_some()
    }

    /// O player do cartão: o ativo, senão o primeiro.
    pub(super) fn current(&self) -> Option<&Player> {
        let state = self.state.as_ref()?;
        state.active.as_ref().and_then(|active| state.players.iter().find(|p| &p.id == active)).or_else(|| state.players.first())
    }

    /// O player à vista: nenhum com o player desligado na Aparência.
    fn shown(&self, look: MusicPlayer) -> Option<&Player> { self.current().filter(|_| look != MusicPlayer::Hidden) }

    /// O seletor só existe com mais de um player.
    pub(super) fn choices(&self) -> Vec<Choice> {
        let Some(current) = self.current() else { return Vec::new() };
        let players = self.state.as_ref().map_or(&[][..], |state| &state.players[..]);
        choices_of(players, &current.id)
    }

    pub(super) fn fail(&mut self, action: Action, error: &Failure) { self.error = Some(failure_line(action, error)); }

    /// Comando sem o servidor desta máquina: a linha de causa diz por quê, em vez de o clique sair calado.
    pub(super) fn unreachable(&mut self, action: Action) {
        self.drag = None;
        self.error = Some(format!("{}: {}", tr(action_label(action)), tr("music_error_no_local")));
    }
}

/// O seletor destes players, com o do cartão (`current`) marcado; vazio com menos de dois.
pub(crate) fn choices_of(players: &[Player], current: &str) -> Vec<Choice> {
    if players.len() < 2 { return Vec::new(); }
    players.iter().map(|p| Choice { id: p.id.clone(), label: choice_label(p), selected: p.id == current }).collect()
}

/// O nome do app com o título da faixa: dois VLC ou duas abas do navegador ficam distintos.
fn choice_label(player: &Player) -> String {
    match player.track.as_ref().map(|t| t.title.trim()).filter(|t| !t.is_empty()) {
        Some(title) => format!("{} · {title}", player.name),
        None => player.name.clone(),
    }
}

/// Os mesmos `can` que o servidor confere antes de mandar o comando ao app.
pub(super) fn controls(player: &Player) -> Controls {
    let can = player.can;
    let duration = player.track.as_ref().and_then(|t| t.duration_ms).is_some_and(|d| d > 0);
    Controls {
        previous: can.previous,
        toggle: if player.playback == Playback::Playing { can.pause } else { can.play },
        next: can.next,
        seek: can.seek && duration,
        volume: can.volume && player.volume.is_some(),
    }
}

/// A posição agora: `position_ms` lido em `at_ms`, andando com o relógio só enquanto toca e nunca além da duração.
pub(super) fn position_at(player: &Player, at_ms: u64, now_ms: u64) -> Option<u64> {
    let read = player.position_ms?;
    let walked = if player.playback == Playback::Playing { read + now_ms.saturating_sub(at_ms) } else { read };
    Some(match player.track.as_ref().and_then(|t| t.duration_ms) { Some(duration) => walked.min(duration), None => walked })
}

/// "Pular falhou: <causa>": a ação e o motivo, com frase própria para os códigos do player.
pub(super) fn failure_line(action: Action, error: &Failure) -> String {
    let cause = failure_cause(error);
    format!("{}: {cause}", tr(action_label(action)))
}

/// A chave de "<ação> falhou".
fn action_label(action: Action) -> &'static str {
    match action {
        Action::Toggle => "music_failed_toggle", Action::Previous => "music_failed_previous", Action::Next => "music_failed_next",
        Action::Seek => "music_failed_seek", Action::Volume => "music_failed_volume", Action::Switch => "music_failed_switch",
    }
}

/// Uma falha das rotas de música em frase: a própria do código, senão a de qualquer leitura do servidor.
fn failure_cause(error: &Failure) -> String {
    if let Some(key) = error.code.as_deref().and_then(code_phrase) { return tr(key); }
    // Servidor sem o player: a rota não existe.
    if error.status == Some(404) && error.code.is_none() { return tr("music_error_outdated"); }
    Hangar::fetch_failure(error)
}

/// A chave da causa de um código do player, em minúscula para entrar depois de "falhou:".
fn code_phrase(code: &str) -> Option<&'static str> {
    Some(match code {
        "music_no_player" => "music_error_no_player",
        "music_unsupported" => "music_error_unsupported",
        "music_invalid_command" => "music_error_invalid",
        "music_unavailable" => "music_error_unavailable",
        "music_config_unreadable" => "music_error_config",
        _ => return None,
    })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A posição que anda sozinha, uma vez por segundo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Walk { since: Instant, duration_ms: u64, part: WalkPart }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalkPart {
    /// O tempo já tocado.
    Clock,
    /// O preenchimento da barra de posição; `seek`: o app aceita arrastar.
    Bar { seek: bool },
    /// O da linha fina da faixa.
    Line,
}

impl Walk {
    fn new(position_ms: u64, duration_ms: u64, part: WalkPart) -> Self {
        let now = Instant::now();
        Self { since: now.checked_sub(Duration::from_millis(position_ms)).unwrap_or(now), duration_ms, part }
    }

    fn position_ms(self) -> u64 { (self.since.elapsed().as_millis() as u64).min(self.duration_ms) }
}

/// Uma parte da posição numa view própria. Na barra lateral é pintada fora da área guardada (`music_walk_slot`): avisar uma
/// view de dentro dela redesenharia a lista de sessões a cada segundo.
#[derive(IntoElement)]
pub(super) struct Walking { key: ElementId, walk: Walk }

impl Walking {
    pub(super) fn new(key: impl Into<ElementId>, walk: Walk) -> Self { Self { key: key.into(), walk } }
}

struct WalkingView { walk: Walk }

impl Render for WalkingView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let position = self.walk.position_ms();
        let fraction = (position as f64 / self.walk.duration_ms.max(1) as f64).clamp(0., 1.) as f32;
        let el = div().size_full().relative();
        match self.walk.part {
            WalkPart::Clock => el.child(clock_text(position)),
            WalkPart::Bar { seek } => el.children(bar_fill(fraction, seek)),
            WalkPart::Line => el.child(line_fill(fraction)),
        }
    }
}

impl RenderOnce for Walking {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let walk = self.walk;
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            cx.spawn(async move |view, cx| loop {
                let Ok(since) = view.read_with(cx, |view: &WalkingView, _| view.walk.since) else { break };
                let into = Duration::from_nanos((since.elapsed().as_nanos() % 1_000_000_000) as u64);
                cx.background_executor().timer(Duration::from_secs(1) - into).await;
                // Sem foco ninguém olha a barra.
                if view.update(cx, |_, cx| if chrome::window_active() { cx.notify() }).is_err() { break; }
            }).detach();
            WalkingView { walk }
        });
        // O começo é refeito a cada desenho e varia em microssegundos: só um salto conta.
        view.update(cx, |view, cx| {
            let jump = walk.since.saturating_duration_since(view.walk.since).max(view.walk.since.saturating_duration_since(walk.since));
            if jump > Duration::from_millis(500) || (view.walk.duration_ms, view.walk.part) != (walk.duration_ms, walk.part) {
                view.walk = walk;
                cx.notify();
            }
        });
        view.cached(StyleRefinement::default().size_full())
    }
}

impl Hangar {
    /// Quadro `music` da lista da máquina `server` (a ativa ou outra); devolve se o cartão mudou.
    pub(super) fn receive_music(&mut self, server: &str, here: bool, data: &Value, cx: &mut Context<Self>) -> bool {
        // Desligado agora há pouco: um quadro ainda pode chegar antes de a lista reconectar.
        if appearance::get().music_player == MusicPlayer::Hidden { return false; }
        let changed = self.music.receive(server, here, data);
        if changed { self.music_changed(cx); }
        changed
    }

    /// Stream da lista de `server` caído: o cartão e os botões que vieram dele somem até a leitura nova.
    pub(super) fn clear_music(&mut self, server: &str, cx: &mut Context<Self>) -> bool {
        let changed = self.music.clear(server);
        if changed { self.music_changed(cx); }
        changed
    }

    /// O servidor do cartão pode ter saído sem o `Offline` (máquina desligada ou removida, ativo trocado de um loopback não
    /// salvo para outra): o cartão some em vez de seguir com a faixa velha andando.
    pub(super) fn music_source_check(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.music.source.clone() else { return };
        if self.is_active_key(&source) || self.remote.contains_key(&source) { return; }
        if self.clear_music(&source, cx) { self.redraw_music(cx); }
    }

    /// O servidor que mandou o estado do cartão, pela conexão que a lista dele já tem.
    fn music_api(&self) -> Option<Api> {
        let source = self.music.source.as_deref()?;
        if self.is_active_key(source) { self.api.clone() } else { self.remote.get(source)?.api.clone() }
    }

    /// O player à vista neste momento.
    fn music_shown(&self) -> Option<&Player> { self.music.shown(appearance::get().music_player) }

    /// O estado do player ou a escolha da Aparência mudou.
    pub(super) fn music_changed(&mut self, cx: &mut Context<Self>) {
        // Desligado, a leitura para: o estado guardado voltaria velho ao ligar de novo.
        if appearance::get().music_player == MusicPlayer::Hidden && let Some(source) = self.music.source.clone() { self.music.clear(&source); }
        // Quem chama só redesenha a barra lateral, e o popover que fecha aqui mora na raiz.
        if self.music.open && self.music_shown().is_none() { self.music.open = false; self.notify_areas(panes::AreaSet::NAV, cx); }
        self.want_music_art(cx);
    }

    /// O cartão, os botões e o popover; o popover mora na raiz.
    pub(super) fn redraw_music(&self, cx: &mut Context<Self>) {
        if self.music.open { self.notify_areas(panes::AreaSet::NAV, cx) } else { self.redraw(panes::Area::Nav, cx) }
    }

    /// O player e a versão da capa na tela; `None` sem capa.
    fn music_art_target(&self) -> Option<(String, String)> {
        let player = self.music_shown()?;
        if !player.track.as_ref().is_some_and(|t| t.has_art) { return None; }
        Some((player.id.clone(), player.art_key.clone()?))
    }

    /// A capa vem da rota do servidor do cartão, com o token: ele lê o arquivo ou a URL do player.
    fn want_music_art(&mut self, cx: &mut Context<Self>) {
        let target = self.music_art_target();
        // Uma capa só: a da faixa na tela.
        let evicted = self.music.art.borrow_mut().retain(|k| Some(k) == target.as_ref());
        for old in evicted { cx.drop_image(old, None); }
        let Some(key) = target else { return };
        if self.music.art.borrow().contains(&key) { return; }
        let Some(api) = self.music_api() else { return };
        self.music.art.borrow_mut().start(key.clone());
        let (player, art_key) = key.clone();
        let result = spawn_request(&self.runtime, async move {
            let mut waits = ART_RETRIES.into_iter();
            let bytes = loop {
                match api.music_art(&player, &art_key).await {
                    Ok(bytes) => break bytes,
                    Err(error) => match waits.next() { Some(wait) => tokio::time::sleep(wait).await, None => return Err(error) },
                }
            };
            Ok(tokio::task::spawn_blocking(move || crate::media::decode(&bytes, ART_SIDE, ART_SIDE, None)).await.ok().flatten())
        });
        cx.spawn(async move |this, cx| {
            let image = result.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                // A faixa trocou durante a busca: a capa velha não tem onde ficar.
                if this.music_art_target().as_ref() != Some(&key) {
                    let _ = this.music.art.borrow_mut().remove(&key);
                    if let Some(image) = image { cx.drop_image(image, None); }
                    return;
                }
                let state = image.map_or_else(|| crate::media::MediaState::Failed(String::new()), crate::media::MediaState::Image);
                let evicted = this.music.art.borrow_mut().insert(key, state);
                for old in evicted { cx.drop_image(old, None); }
                this.redraw_music(cx);
            });
        }).detach();
    }

    /// Comando ao player do cartão, com o id dele: o ativo do servidor pode ter mudado desde o desenho.
    fn music_command(&mut self, action: Action, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.music.current().map(|p| p.id.clone()) else { return };
        self.music_request(action, move |api| async move { api.music_command(&player, &command).await }, window, cx);
    }

    fn music_switch(&mut self, player: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.music.current().is_some_and(|p| p.id == player) { return; }
        self.music_request(Action::Switch, move |api| async move { api.music_set_active(&player).await }, window, cx);
    }

    /// Um pedido do cartão por vez, ao servidor desta máquina; a resposta ou a falha volta pelo `music_answered`.
    fn music_request<F>(&mut self, action: Action, request: impl FnOnce(Api) -> F, window: &mut Window, cx: &mut Context<Self>)
    where F: Future<Output = Result<MusicState, Failure>> + Send + 'static {
        if self.music.busy.is_some() { return; }
        let Some(api) = self.music_api() else { self.music.unreachable(action); self.redraw_music(cx); return };
        let source = self.music.source.clone();
        (self.music.busy, self.music.error) = (Some(action), None);
        run(&self.runtime, request(api), window, cx, move |this: &mut Hangar, result, _, cx| this.music_answered(action, &source, result, cx));
        self.redraw_music(cx);
    }

    fn music_answered(&mut self, action: Action, source: &Option<String>, result: Result<MusicState, Failure>, cx: &mut Context<Self>) {
        (self.music.busy, self.music.drag) = (None, None);
        match result {
            // O servidor saiu com o pedido no ar: a resposta dele não traz o cartão de volta.
            _ if self.music.source != *source => {}
            Ok(state) => { self.music.accept(state); }
            Err(error) => self.music.fail(action, &error),
        }
        self.music_changed(cx);
        self.redraw_music(cx);
    }

    fn toggle_music_popover(&mut self, cx: &mut Context<Self>) {
        let open = self.music.open;
        self.close_popups();
        self.music.open = !open && self.music_shown().is_some();
        self.notify_areas(panes::AreaSet::TOP | panes::AreaSet::BOTTOM | panes::AreaSet::NAV, cx);
    }

    fn music_drag(&mut self, bar: Bar, x: Pixels, cx: &mut Context<Self>) {
        let bounds = match bar { Bar::Seek => &self.music.seek_bounds, Bar::Volume => &self.music.volume_bounds };
        let Some(bounds) = bounds.get().filter(|b| b.size.width > px(0.)) else { return };
        let fraction = (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0., 1.);
        // O mouse que só sobe e desce, ou passa da ponta, não muda nada.
        if self.music.pressing && self.music.drag == Some((bar, fraction)) { return; }
        (self.music.drag, self.music.pressing) = (Some((bar, fraction)), true);
        self.redraw_music(cx);
    }

    /// Soltar a barra manda o comando; a posição escolhida fica na tela até a resposta.
    fn music_release(&mut self, bar: Bar, window: &mut Window, cx: &mut Context<Self>) {
        if !self.music.pressing { return; }
        self.music.pressing = false;
        let Some((dragged, fraction)) = self.music.drag.filter(|(b, _)| *b == bar) else { return };
        let current = self.music.current();
        let command = match dragged {
            Bar::Seek => current.and_then(|p| p.track.as_ref()).and_then(|t| t.duration_ms)
                .map(|duration| (Action::Seek, Command::Seek { position_ms: (duration as f64 * fraction as f64) as u64 })),
            Bar::Volume => Some((Action::Volume, Command::Volume { percent: (fraction * 100.).round() as u8 })),
        };
        match command {
            Some((action, command)) if self.music.busy.is_none() => self.music_command(action, command, window, cx),
            _ => { self.music.drag = None; self.redraw_music(cx); }
        }
    }

    /// Um passo da barra pelo teclado ou pelo leitor de tela: 5 s na posição, 5 no volume.
    fn music_step(&mut self, bar: Bar, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(state), Some(player)) = (self.music.state.as_ref(), self.music.current()) else { return };
        let (action, command) = match bar {
            Bar::Seek => {
                let Some(at) = position_at(player, state.at_ms, now_ms()) else { return };
                let end = player.track.as_ref().and_then(|t| t.duration_ms).unwrap_or(u64::MAX);
                (Action::Seek, Command::Seek { position_ms: if forward { at.saturating_add(SEEK_STEP_MS).min(end) } else { at.saturating_sub(SEEK_STEP_MS) } })
            }
            Bar::Volume => {
                let Some(percent) = player.volume else { return };
                (Action::Volume, Command::Volume { percent: if forward { percent.saturating_add(VOLUME_STEP).min(100) } else { percent.saturating_sub(VOLUME_STEP) } })
            }
        };
        self.music_command(action, command, window, cx);
    }

    /// Cartão, faixa ou nada, pelos botões do próprio player; desligado, o aviso diz onde ele volta.
    fn set_music_player(&mut self, look: MusicPlayer, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_appearance(appearance::Appearance { music_player: look, ..appearance::get() }, true, cx);
        if look == MusicPlayer::Hidden { window.push_notification(Notification::info(tr("music_hidden_notice")), cx); }
    }

    /// O cartão do player; `None` sem player ou com ele desligado. `popover`: o do trilho e das abas, sem borda própria e
    /// sempre inteiro.
    pub(super) fn render_music_card(&self, popover: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.music.state.as_ref()?;
        let player = self.music_shown()?.clone();
        let image = self.music_art_target().and_then(|key| {
            let mut art = self.music.art.borrow_mut();
            art.next_frame();
            match art.get(&key) { Some(crate::media::MediaState::Image(image)) => Some(image.clone()), _ => None }
        });
        let strip = !popover && appearance::get().music_player == MusicPlayer::Strip;
        let view = CardView { popover, strip, position_ms: position_at(&player, state.at_ms, now_ms()).unwrap_or(0), player,
            drag: self.music.drag, busy: self.music.busy, choices: self.music.choices(), error: self.music.error.clone(), image };
        Some(card_view(view, &Live { hangar: self, popover, cx }))
    }

    /// O botão do player no trilho e na faixa de abas; some sem player ou com ele desligado.
    pub(super) fn render_music_button(&self, rail: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.music_shown()?;
        let playing = current.playback == Playback::Playing;
        let label = tr("music_player");
        let icon = chrome::small_icon(IconName::Music, if rail { 18. } else { 16. }, if playing { theme::accent() } else { theme::muted() });
        let button = Button::new(if rail { "rail-music" } else { "tabs-music" }).ghost().icon(icon)
            .map(|b| if rail { b.size(px(36.)).rounded(px(8.)) } else { b.size(px(28.)).rounded(px(6.)) })
            .selected(self.music.open).tooltip(label.clone()).accessibility_label(label)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_music_popover(cx)));
        let slot = div().flex_shrink_0().relative();
        // Na troca de forma da barra, só a camada à vista marca a âncora (como a da nova sessão).
        let slot = if !rail || self.rail_progress().is_none_or(|p| p >= 0.5) { popup::anchor(slot, crate::tour::anchors::MUSIC) } else { slot };
        Some(slot.child(button).into_any_element())
    }

    /// O cartão no rodapé da barra cheia, acima da nova sessão.
    pub(super) fn render_music_sidebar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.render_music_card(false, cx)?;
        let slot = div().flex_shrink_0().px(px(8.)).pt(px(8.)).relative();
        let slot = if self.rail_progress().is_none_or(|p| p < 0.5) { popup::anchor(slot, crate::tour::anchors::MUSIC) } else { slot };
        Some(slot.child(card).into_any_element())
    }

    /// O popover só vale onde o cartão não está à vista: trilho e abas.
    pub(super) fn music_popover_open(&self) -> bool {
        self.music.open && self.music_shown().is_some() && (appearance::get().navigation.tabs() || self.rail())
    }
}

/// O cartão já resolvido do estado: a tela real e a animação da novidade desenham o mesmo.
pub(crate) struct CardView {
    /// O do trilho e das abas, sem borda própria.
    pub(crate) popover: bool,
    /// Uma faixa só: capa, nome, tocar e próxima, com a posição numa linha fina embaixo.
    pub(crate) strip: bool,
    pub(crate) player: Player,
    /// A posição agora (`position_at`); a escolhida na barra arrastada vem em `drag`.
    pub(crate) position_ms: u64,
    pub(crate) drag: Option<(Bar, f32)>,
    pub(crate) busy: Option<Action>,
    pub(crate) choices: Vec<Choice>,
    pub(crate) error: Option<String>,
    /// A capa; sem ela, o ícone de música.
    pub(crate) image: Option<Arc<RenderImage>>,
}

/// O que é vivo no cartão: a tela real liga as ações e a posição que anda; a animação, nada.
pub(crate) trait CardWire {
    /// Tocar ou pausar, anterior e próxima.
    fn button(&self, button: Button, action: Action) -> Button;
    /// A barra de posição ou de volume; `enabled`: o app aceita mudar.
    fn bar(&self, el: Stateful<Div>, bar: Bar, enabled: bool) -> Stateful<Div>;
    /// Encolher para a faixa, abrir o cartão ou desligar o player.
    fn look(&self, button: Button, look: MusicPlayer) -> Button;
    /// A posição andando sozinha; `None` a deixa parada na do desenho.
    fn walking(&self, _: SharedString, _: Walk) -> Option<AnyElement> { None }
    /// O app do seletor que não está no cartão.
    fn choice(&self, chip: Stateful<Div>, player: String) -> Stateful<Div>;
}

/// Os cliques e as barras do cartão na tela real.
struct Live<'a, 'b> { hangar: &'a Hangar, popover: bool, cx: &'a Context<'b, Hangar> }

impl CardWire for Live<'_, '_> {
    fn button(&self, button: Button, action: Action) -> Button {
        let command = match action {
            Action::Toggle => Command::Toggle,
            Action::Previous => Command::Previous,
            Action::Next => Command::Next,
            // Barras e seletor não são botões: soltar a barra e o clique no app têm caminho próprio.
            Action::Seek | Action::Volume | Action::Switch => return button,
        };
        button.on_click(self.cx.listener(move |this, _, window, cx| this.music_command(action, command.clone(), window, cx)))
    }

    fn bar(&self, el: Stateful<Div>, bar: Bar, enabled: bool) -> Stateful<Div> {
        let bounds = match bar { Bar::Seek => self.hangar.music.seek_bounds.clone(), Bar::Volume => self.hangar.music.volume_bounds.clone() };
        let cx = self.cx;
        let step = |forward: bool| { let weak = cx.entity().downgrade(); move |window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| this.music_step(bar, forward, window, cx));
        } };
        let (more, less) = (step(true), step(false));
        el.child(canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
            .when(enabled, |el| el
                .focusable().tab_stop(true).rounded(px(4.)).focus_visible(|el| el.bg(theme::hover()))
                .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| more(window, cx))
                .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| less(window, cx))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() { return; }
                    let forward = match event.keystroke.key.as_str() { "right" | "up" => true, "left" | "down" => false, _ => return };
                    this.music_step(bar, forward, window, cx);
                    cx.stop_propagation();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.music_drag(bar, event.position.x, cx);
                    cx.stop_propagation();
                }))
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    if !this.music.pressing || !this.music.drag.is_some_and(|(b, _)| b == bar) { return; }
                    if event.pressed_button != Some(MouseButton::Left) { this.music_release(bar, window, cx); return; }
                    this.music_drag(bar, event.position.x, cx);
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(move |this, _: &MouseUpEvent, window, cx| this.music_release(bar, window, cx)))
                .on_mouse_up_out(MouseButton::Left, cx.listener(move |this, _: &MouseUpEvent, window, cx| this.music_release(bar, window, cx))))
    }

    fn look(&self, button: Button, look: MusicPlayer) -> Button {
        button.on_click(self.cx.listener(move |this, _, window, cx| this.set_music_player(look, window, cx)))
    }

    fn walking(&self, key: SharedString, walk: Walk) -> Option<AnyElement> {
        // O popover já mora fora da área guardada.
        Some(if self.popover { Walking::new(key, walk).into_any_element() } else { self.hangar.music_walk_slot(key, walk) })
    }

    fn choice(&self, chip: Stateful<Div>, player: String) -> Stateful<Div> {
        chip.focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover()).border_color(theme::accent()))
            .on_click(self.cx.listener(move |this, _, window, cx| this.music_switch(player.clone(), window, cx)))
    }
}

/// O tempo do cartão: "1:04".
fn clock_text(ms: u64) -> Div {
    div().whitespace_nowrap().font_family(theme::MONO).text_size(px(10.)).text_color(theme::faint()).child(crate::audio::clock(ms as f64 / 1000.))
}

/// O preenchimento e o botão de uma barra; sem `enabled` não há o que arrastar.
fn bar_fill(fraction: f32, enabled: bool) -> Vec<Div> {
    let fill = div().absolute().left_0().top(px(6.)).h(px(4.)).w(relative(fraction)).rounded_full()
        .bg(if enabled { theme::accent() } else { theme::faint() });
    let knob = enabled.then(|| div().absolute().top(px(3.)).left(relative(fraction)).ml(px(-5.)).size(px(10.)).rounded_full().bg(theme::text()));
    std::iter::once(fill).chain(knob).collect()
}

fn line_fill(fraction: f32) -> Div { div().h_full().rounded_full().bg(theme::accent()).w(relative(fraction)) }

/// Barra de `value` em `max` (maior que zero); arrastada, mostra a posição escolhida. `walking`: a posição que anda sozinha.
#[allow(clippy::too_many_arguments)]
fn bar_view(wire: &impl CardWire, bar: Bar, id: SharedString, value: f64, max: f64, enabled: bool, drag: Option<(Bar, f32)>,
    walking: Option<AnyElement>) -> AnyElement {
    let label = tr(match bar { Bar::Seek => "music_seek", Bar::Volume => "music_volume" });
    let fraction = drag.filter(|(b, _)| *b == bar).map_or((value / max) as f32, |(_, f)| f).clamp(0., 1.);
    let el = div().id(id).flex_1().min_w(px(40.)).h(px(16.)).relative()
        .role(Role::Slider).aria_label(label).aria_numeric_value(value).aria_min_numeric_value(0.).aria_max_numeric_value(max)
        .child(div().absolute().left_0().top(px(6.)).h(px(4.)).w_full().rounded_full().bg(theme::border_strong()))
        .map(|el| match walking {
            Some(walking) => el.child(div().absolute().inset_0().child(walking)),
            None => el.children(bar_fill(fraction, enabled)),
        })
        .when(enabled, |el| el.cursor_pointer());
    wire.bar(el, bar, enabled).into_any_element()
}

/// O player: o cartão, com capa, faixa, posição, controles, volume e seletor de app, ou uma faixa só (`strip`); a linha
/// da última falha aparece nos dois.
pub(crate) fn card_view(view: CardView, wire: &impl CardWire) -> AnyElement {
    let CardView { popover, strip, player: current, position_ms: position, drag, busy, choices, error, image } = view;
    let can = controls(&current);
    let id = |name: &str| SharedString::from(format!("music-{}{name}", if popover { "pop-" } else { "" }));
    let track = current.track.as_ref();
    let title = track.map(|t| t.title.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| current.name.clone());
    let artist = track.map(|t| t.artist.trim().to_owned()).filter(|a| !a.is_empty());
    let subtitle = match &artist {
        Some(artist) => format!("{artist} · {}", current.name),
        None if track.is_some() => current.name.clone(),
        None => tr("music_no_track"),
    };
    let art = div().size(px(if strip { 28. } else { 44. })).flex_shrink_0().rounded(px(6.)).overflow_hidden().bg(theme::inset())
        .flex().items_center().justify_center()
        .map(|el| match image {
            Some(image) => el.child(img(image).size_full()),
            None => el.child(chrome::small_icon(IconName::Music, if strip { 14. } else { 18. }, theme::faint())),
        });
    let look_button = |name: &str, icon: IconName, label: &str, look: MusicPlayer| {
        let label = tr(label);
        wire.look(Button::new(id(name)).ghost().icon(chrome::small_icon(icon, 14., theme::faint())).size(px(22.)).rounded(px(6.))
            .tooltip(label.clone()).accessibility_label(label), look)
    };
    let playing = current.playback == Playback::Playing;
    // O progresso aparece com a duração; arrastar só quando o app aceita seek.
    let duration = track.and_then(|t| t.duration_ms).filter(|d| *d > 0);
    // Arrastada, a barra e o tempo mostram a posição escolhida.
    let walks = playing && !drag.is_some_and(|(bar, _)| bar == Bar::Seek);
    let walk = |name: &str, part: WalkPart, duration: u64| walks.then(|| wire.walking(id(name), Walk::new(position, duration, part))).flatten();
    let play_label = tr(if playing { "music_pause" } else { "music_play" });
    let play = wire.button(Button::new(id("toggle")).ghost().icon(chrome::small_icon(if playing { IconName::Pause } else { IconName::Play }, if strip { 16. } else { 18. }, theme::text()))
        .size(px(if strip { 28. } else { 34. })).rounded_full().tooltip(play_label.clone()).accessibility_label(play_label)
        .loading(busy == Some(Action::Toggle)).disabled(busy.is_some() || !can.toggle), Action::Toggle);
    let step = |name: &str, icon: IconName, label: &str, action: Action, enabled: bool| {
        let label = tr(label);
        wire.button(Button::new(id(name)).ghost().icon(chrome::small_icon(icon, if strip { 14. } else { 16. }, theme::muted())).size(px(if strip { 26. } else { 30. })).rounded_full()
            .tooltip(label.clone()).accessibility_label(label)
            .loading(busy == Some(action)).disabled(busy.is_some() || !enabled), action)
    };
    let error = error.map(|text| div().id(id("error")).role(Role::Alert).text_xs().whitespace_normal()
        .text_color(theme::danger_text()).child(text));

    if strip {
        let name = artist.map_or_else(|| title.clone(), |artist| format!("{title} · {artist}"));
        let row = div().w_full().min_w_0().flex().items_center().gap(px(4.))
            .child(art)
            .child(div().flex_1().min_w_0().ml(px(4.)).truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
            .child(play)
            .child(step("next", IconName::SkipForward, "music_next", Action::Next, can.next))
            .child(look_button("expand", IconName::ChevronUp, "music_expand", MusicPlayer::Card));
        // Só mostra a posição: arrastar pede a barra do cartão. Recuada dos cantos, que o GPUI não recorta em curva.
        let line = duration.map(|duration| div().absolute().bottom_0().left(px(10.)).right(px(10.)).h(px(2.)).rounded_full().bg(theme::border())
            .child(walk("walk-line", WalkPart::Line, duration)
                .unwrap_or_else(|| line_fill((position as f64 / duration as f64).clamp(0., 1.) as f32).into_any_element())));
        return div().id(id("strip")).relative().w_full().flex().flex_col().gap(px(4.)).px(px(8.)).py(px(5.))
            .rounded(px(10.)).border_1().border_color(theme::border())
            .role(Role::Group).aria_label(tr("music_player"))
            .child(row).children(error).children(line)
            .into_any_element();
    }

    let head = div().flex().items_center().gap_2().min_w_0()
        .child(art)
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
            .child(div().truncate().text_xs().text_color(theme::muted()).child(subtitle)))
        .child(div().flex_shrink_0().self_start().flex().items_center()
            // No popover do trilho e das abas não há faixa para onde encolher.
            .when(!popover, |el| el.child(look_button("shrink", IconName::ChevronDown, "music_shrink", MusicPlayer::Strip)))
            .child(look_button("hide", IconName::X, "music_hide", MusicPlayer::Hidden)));

    let progress = duration.map(|duration| {
        let shown = drag.filter(|(b, _)| *b == Bar::Seek).map_or(position, |(_, f)| (duration as f64 * f as f64) as u64);
        let seek = busy.is_none() && can.seek;
        // O tempo que anda fica num lugar com a medida da duração: a linha não muda de largura a cada segundo.
        let played = match walk("walk-clock", WalkPart::Clock, duration) {
            Some(walking) => div().relative().child(clock_text(duration).text_color(transparent_black()))
                .child(div().absolute().inset_0().child(walking)),
            None => clock_text(shown),
        };
        div().flex().items_center().gap_2()
            .child(played.flex_shrink_0())
            .child(bar_view(wire, Bar::Seek, id("seek"), position as f64 / 1000., duration as f64 / 1000., seek, drag,
                walk("walk-bar", WalkPart::Bar { seek }, duration)))
            .child(clock_text(duration).flex_shrink_0())
    });
    let volume = current.volume.filter(|_| can.volume).map(|percent| div().flex_1().min_w(px(60.)).max_w(px(110.)).flex().items_center().gap_1()
        .child(chrome::small_icon(if percent == 0 { IconName::VolumeX } else { IconName::Volume2 }, 14., theme::faint()))
        .child(bar_view(wire, Bar::Volume, id("volume"), percent as f64, 100., busy.is_none(), drag, None)));
    let controls = div().flex().items_center().gap_1()
        .child(step("previous", IconName::SkipBack, "music_previous", Action::Previous, can.previous))
        .child(play)
        .child(step("next", IconName::SkipForward, "music_next", Action::Next, can.next))
        .child(div().flex_1())
        .children(volume);

    let selector = (!choices.is_empty()).then(|| div().id(id("players")).flex().flex_wrap().items_center().gap_1().role(Role::Group)
        .aria_label(tr("music_choose_player"))
        .children(choices.into_iter().enumerate().map(|(index, choice)| {
            let on = choice.selected;
            let enabled = busy.is_none() || on;
            let player = choice.id;
            div().id(id(&format!("player-{index}"))).max_w_full().h(px(22.)).px(px(9.)).flex().items_center()
                .rounded_full().border_1().text_size(px(11.5))
                .border_color(if on { theme::accent() } else { theme::border() })
                .when(on, |el| el.bg(theme::accent_dim()).text_color(theme::accent_text()))
                .when(!on, |el| el.text_color(theme::muted()))
                .when(!enabled, |el| el.opacity(0.5))
                .when(enabled && !on, |el| wire.choice(el.cursor_pointer().hover(|el| el.bg(theme::hover())), player))
                .role(Role::Button).aria_selected(on).aria_label(choice.label.clone())
                .child(div().min_w_0().truncate().child(choice.label))
        })));
    div().id(id("card")).w_full().flex().flex_col().gap_2().p(px(10.))
        .when(!popover, |el| el.rounded(px(10.)).border_1().border_color(theme::border()))
        .role(Role::Group).aria_label(tr("music_player"))
        .child(head).children(progress).child(controls).children(selector).children(error)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn player(id: &str, name: &str, playback: &str, title: Option<&str>) -> Value {
        serde_json::json!({"id": id, "name": name, "playback": playback,
            "track": title.map(|title| serde_json::json!({"title": title, "artist": "Artista", "album": null,
                "duration_ms": 200000, "has_art": false})),
            "position_ms": 30000, "volume": 50,
            "can": {"control": true, "play": true, "pause": true, "next": true, "previous": true, "seek": true, "volume": true},
            "art_key": null})
    }

    fn state(at_ms: u64, active: Option<&str>, players: Vec<Value>) -> Value {
        serde_json::json!({"active": active, "players": players, "at_ms": at_ms})
    }

    fn parsed(value: Value) -> Player { serde_json::from_value(value).unwrap() }

    #[test]
    fn music_empty_list_draws_nothing() {
        let mut music = Music::default();
        music.receive("pc", true, &state(1_000, None, vec![]));
        assert!(music.current().is_none());
        music.receive("pc", true, &state(3_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("Faixa"))]));
        assert_eq!(music.current().map(|p| p.id.as_str()), Some("vlc"));
        // Produtor parado: quem apaga o cartão é a queda do stream da lista.
        assert!(music.clear("pc"));
        assert!(music.current().is_none());
    }

    #[test]
    fn music_off_in_the_appearance_shows_nothing() {
        let mut music = Music::default();
        music.receive("pc", true, &state(1_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("Faixa"))]));
        assert!(music.shown(MusicPlayer::Hidden).is_none());
        for look in [MusicPlayer::Card, MusicPlayer::Strip] {
            assert_eq!(music.shown(look).map(|p| p.id.as_str()), Some("vlc"));
        }
    }

    #[test]
    fn music_card_shows_the_active_player() {
        let mut music = Music::default();
        music.receive("pc", true, &state(1_000, Some("vlc"),
            vec![player("chromium", "Chromium", "paused", Some("Vídeo")), player("vlc", "VLC", "playing", Some("Faixa"))]));
        assert_eq!(music.current().map(|p| p.id.as_str()), Some("vlc"));
    }

    #[test]
    fn music_position_walks_only_while_playing_and_stops_at_the_end() {
        let now = 1_000_000;
        assert_eq!(position_at(&parsed(player("vlc", "VLC", "playing", Some("F"))), now - 5_000, now), Some(35_000));
        assert_eq!(position_at(&parsed(player("vlc", "VLC", "paused", Some("F"))), now - 5_000, now), Some(30_000));
        assert_eq!(position_at(&parsed(player("vlc", "VLC", "playing", Some("F"))), now - 190_000, now), Some(200_000));
    }

    #[test]
    fn music_selector_only_with_two_players_named_by_app_and_track() {
        let mut music = Music::default();
        music.receive("pc", true, &state(1_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("Faixa"))]));
        assert!(music.choices().is_empty());
        music.receive("pc", true, &state(2_000, Some("vlc"),
            vec![player("chromium", "Chromium", "paused", None), player("vlc", "VLC", "playing", Some("Faixa"))]));
        let choices = music.choices();
        assert_eq!(choices, vec![
            Choice { id: "chromium".into(), label: "Chromium".into(), selected: false },
            Choice { id: "vlc".into(), label: "VLC · Faixa".into(), selected: true },
        ]);
    }

    #[test]
    fn music_buttons_follow_what_the_app_accepts() {
        let mut value = player("vlc", "VLC", "playing", Some("Faixa"));
        value["can"] = serde_json::json!({"control": true, "play": true, "pause": false, "next": true, "previous": false,
            "seek": false, "volume": true});
        let playing = parsed(value.clone());
        assert_eq!(controls(&playing), Controls { previous: false, toggle: false, next: true, seek: false, volume: true });
        value["playback"] = "paused".into();
        value["volume"] = Value::Null;
        assert_eq!(controls(&parsed(value)), Controls { previous: false, toggle: true, next: true, seek: false, volume: false });
        // Sem duração não há barra de posição, mesmo com seek.
        let mut live = player("vlc", "VLC", "playing", Some("Ao vivo"));
        live["track"]["duration_ms"] = Value::Null;
        assert!(!controls(&parsed(live)).seek);
        assert!(controls(&parsed(player("vlc", "VLC", "playing", Some("Faixa")))).seek);
    }

    #[test]
    fn music_frame_from_another_machine_is_ignored() {
        let mut music = Music::default();
        assert!(!music.receive("outra", false, &state(1_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("F"))])));
        assert!(music.current().is_none());
    }

    #[test]
    fn music_older_state_arriving_late_is_dropped() {
        let mut music = Music::default();
        assert!(music.receive("pc", true, &state(2_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("F"))])));
        assert!(!music.receive("pc", true, &state(1_000, Some("vlc"), vec![player("vlc", "VLC", "paused", Some("F"))])));
        assert_eq!(music.current().map(|p| p.playback), Some(Playback::Playing));
    }

    #[test]
    fn music_failed_command_becomes_the_cause_line() {
        let mut music = Music::default();
        let unsupported = Failure { status: Some(409), detail: "x".into(), retry_after: None, uncertain: false,
            code: Some("music_unsupported".into()) };
        music.fail(Action::Next, &unsupported);
        let line = music.error.clone().unwrap_or_default();
        assert!(line.starts_with(&tr("music_failed_next")), "{line}");
        assert!(line.contains(&tr("music_error_unsupported")), "{line}");
        // Sem código do player, a frase do servidor.
        assert!(failure_line(Action::Seek, &Failure { code: None, detail: "recusado".into(), ..unsupported }).contains("recusado"));
    }

    #[test]
    fn music_card_belongs_to_the_server_that_sent_it() {
        let mut music = Music::default();
        let playing = |at_ms| state(at_ms, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("Faixa"))]);
        assert!(music.receive("pc", true, &playing(1_000)));
        // Um segundo servidor desta máquina (o de desenvolvimento) não toma o cartão nem o apaga ao cair.
        assert!(!music.receive("dev", true, &state(2_000, None, vec![])));
        assert!(!music.clear("dev"));
        assert!(music.current().is_some());
        assert!(music.clear("pc"));
        assert!(music.current().is_none());
        // Com o primeiro fora, o outro passa a valer.
        assert!(music.receive("dev", true, &playing(3_000)));
    }

    #[test]
    fn music_clock_set_back_does_not_freeze_the_card() {
        let mut music = Music::default();
        let paused = |at_ms| state(at_ms, Some("vlc"), vec![player("vlc", "VLC", "paused", Some("F"))]);
        music.receive("pc", true, &state(1_000_000, Some("vlc"), vec![player("vlc", "VLC", "playing", Some("F"))]));
        assert!(!music.receive("pc", true, &paused(998_000)), "atraso de poucos segundos é resposta fora de ordem");
        assert!(music.receive("pc", true, &paused(400_000)), "o relógio voltou dez minutos");
    }

    #[test]
    fn music_dragged_bar_is_dropped_when_the_track_changes() {
        let mut music = Music::default();
        let track = |at_ms, title| state(at_ms, Some("vlc"), vec![player("vlc", "VLC", "playing", Some(title))]);
        music.receive("pc", true, &track(1_000, "A"));
        (music.drag, music.pressing) = (Some((Bar::Seek, 0.9)), true);
        let mut volume = track(2_000, "A");
        volume["players"][0]["volume"] = 40.into();
        music.receive("pc", true, &volume);
        assert!(music.drag.is_some(), "a mesma faixa mantém o arrasto");
        music.receive("pc", true, &track(3_000, "B"));
        assert_eq!((music.drag, music.pressing), (None, false));
        // Mesmo título, outra gravação: a duração é a da faixa nova.
        (music.drag, music.pressing) = (Some((Bar::Seek, 0.9)), true);
        let mut live = track(4_000, "B");
        live["players"][0]["track"]["duration_ms"] = 90_000.into();
        music.receive("pc", true, &live);
        assert_eq!(music.drag, None);
    }

    #[test]
    fn music_walk_stops_at_the_end_of_the_track() {
        assert_eq!(Walk::new(9_000, 5_000, WalkPart::Clock).position_ms(), 5_000);
    }

    #[test]
    fn music_command_without_this_machine_says_why() {
        let mut music = Music::default();
        music.unreachable(Action::Next);
        let line = music.error.clone().unwrap_or_default();
        assert!(line.starts_with(&tr("music_failed_next")), "{line}");
        assert!(line.contains(&tr("music_error_no_local")), "{line}");
    }

    #[test]
    fn music_failure_without_own_phrase_uses_the_common_tail() {
        let failure = |status: Option<u16>, detail: &str| Failure { status, detail: detail.into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(failure_cause(&failure(Some(404), "x")), tr("music_error_outdated"));
        assert_eq!(failure_cause(&failure(Some(401), "x")), tr("auth_error"));
        assert_eq!(failure_cause(&failure(Some(500), "do servidor")), "do servidor");
        assert_eq!(failure_cause(&failure(None, "network_error")), tr("network_error"));
    }
}
