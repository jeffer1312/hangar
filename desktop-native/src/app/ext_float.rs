//! Janela flutuante dos plugins externos (canal IPC, `ui.float.v1`): uma por vez, dentro da janela do Hangar, no canto
//! superior direito e por cima de qualquer tela; arrastável pela barra e minimizável. O aviso de ausência vence o alerta,
//! que vence a novidade. O alerta dispensado vira uma marca no canto de baixo, ou no rodapé da conversa, que o
//! reabre. O estado é o evento `floats` da lista de cada máquina; os botões chamam `/api/ext-floats/*` da máquina que
//! publicou.
use hangar_api::ext_float::{Absent, Action, Severity, Variant};
pub(crate) use hangar_api::ext_float::{Float, Kind};
use serde::Deserialize;

use super::*;

/// Cabe a fila de três botões do alerta (a ação, "Abrir painel" e "Agora não") numa linha.
const ALERT_WIDTH: f32 = 430.;
const NEWS_WIDTH: f32 = 300.;
const MARGIN: f32 = 16.;
const FLOAT_BAR: f32 = 30.;
/// Marcas à vista na linha do rodapé.
const FOOTER_MARKS: usize = 2;

pub(super) fn minimized_width(panel: f32) -> f32 { ALERT_WIDTH.min(panel - 2. * MARGIN) }

pub(super) use hangar_api::ext_float::Board;

/// Recuo do texto sob o título: o ícone do alerta e o vão até o título.
const ALERT_ICON: f32 = 24.;
const ICON_GAP: f32 = 9.;

/// Evento `floats` da lista; `None` com corpo que não se lê.
pub(super) fn parse(data: &serde_json::Value) -> Option<Board> {
    Board::deserialize(data).ok()
}

/// Guarda o quadro de uma máquina (`None`: stream caído ou sem acesso). Devolve se mudou.
pub(super) fn store(boards: &mut HashMap<String, Board>, key: &str, board: Option<Board>) -> bool {
    match board.filter(|b| !b.floats.is_empty() || !b.absent.is_empty()) {
        Some(board) if boards.get(key) == Some(&board) => false,
        Some(board) => { boards.insert(key.to_owned(), board); true }
        None => boards.remove(key).is_some(),
    }
}

/// Estado local da janela: posição arrastada, minimizada, envio em curso e a falha do último clique.
#[derive(Default)]
pub(super) struct FloatUi {
    /// Qual janela está à vista (máquina, plugin e id; sem id, o aviso de ausência) e a versão dela: outra janela
    /// começa aberta, e qualquer mudança apaga a falha do clique anterior.
    shown: Option<(String, String, Option<String>)>,
    version: String,
    minimized: bool,
    offset: (f32, f32),
    drag: Option<(Point<Pixels>, (f32, f32))>,
    sending: Option<String>,
    error: Option<String>,
}

fn severity_color(severity: Severity) -> Hsla {
    match severity { Severity::Err => theme::danger(), Severity::Warn => theme::warning(), Severity::Ok => theme::success(), Severity::Info => theme::info() }
}

/// O que a janela mostra agora.
enum Shown<'a> {
    Absent(&'a str, &'a Absent),
    Float(&'a str, &'a Float),
}

impl Shown<'_> {
    /// Qual janela e a versão dela; no aviso de ausência a versão muda também com o reinício e o agente.
    fn identity(&self) -> ((String, String, Option<String>), String) {
        match self {
            Self::Absent(key, a) => (((*key).to_owned(), a.plugin.clone(), None),
                format!("{}|{}|{:?}|{:?}", a.since, a.restarting, a.restart_error, a.help_session)),
            Self::Float(key, f) => (((*key).to_owned(), f.plugin.clone(), Some(f.spec.id.clone())), f.updated_at.to_string()),
        }
    }
}

/// Escolhe a janela: ausência, depois o alerta mais grave (e mais novo), depois a novidade mais antiga; a novidade
/// espera enquanto houver alerta aberto.
fn pick<'a>(boards: &'a HashMap<String, Board>, active: &str) -> Option<Shown<'a>> {
    let mut keys: Vec<&String> = boards.keys().collect();
    keys.sort_unstable_by_key(|key| (key.as_str() != active, key.as_str()));
    let all = || keys.iter().flat_map(|key| boards[*key].floats.iter().map(move |f| (key.as_str(), f)));
    if let Some((key, absent)) = keys.iter().find_map(|key| boards[*key].absent.first().map(|a| (key.as_str(), a))) {
        return Some(Shown::Absent(key, absent));
    }
    let alert = all().filter(|(_, f)| f.spec.kind == Kind::Alert && !f.dismissed)
        .max_by(|(_, a), (_, b)| a.spec.severity.cmp(&b.spec.severity).then(a.updated_at.total_cmp(&b.updated_at)));
    if let Some((key, float)) = alert { return Some(Shown::Float(key, float)); }
    all().filter(|(_, f)| f.spec.kind == Kind::News && !f.dismissed)
        .min_by(|(_, a), (_, b)| a.updated_at.total_cmp(&b.updated_at))
        .map(|(key, float)| Shown::Float(key, float))
}

impl Hangar {
    /// Altura vertical ocupada pelo plugin flutuante externo no lado esquerdo da conversa (0 quando ausente/minimizado).
    pub(super) fn ext_float_vertical_overlap(&self, window: &Window) -> f32 {
        let active = self.active_key();
        let Some(shown) = pick(&self.ext_floats, &active) else { return 0.; };
        if self.ext_float_ui.minimized { return 0.; }
        let news = matches!(shown, Shown::Float(_, f) if f.spec.kind == Kind::News);
        let width = if news { NEWS_WIDTH } else { ALERT_WIDTH };
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let top_base = topbar::height() + 12.;
        let (dx, dy) = self.ext_float_ui.offset;
        let max_dx = (vw - width - 2. * MARGIN).max(0.);
        let max_dy = (vh - top_base - 60.).max(0.);
        let (dx, dy) = (dx.clamp(-max_dx, 0.), dy.clamp(-top_base + 4., max_dy));
        // Só colide com o painel de coordenação se a borda esquerda do plugin invadir a faixa dele.
        let float_left = vw - MARGIN - width + dx;
        if float_left > 480. { return 0.; }
        (top_base + dy + FLOAT_BAR + 200.).min(vh * 0.7)
    }

    /// Minimiza o plugin flutuante externo para liberar espaço de leitura para o painel de coordenação.
    pub(super) fn minimize_ext_float(&mut self) {
        self.ext_float_ui.minimized = true;
    }

    /// Quadro novo de uma máquina (`None`: stream caído); a raiz redesenha quando muda. `None` quando o corpo não se lê,
    /// e aí o quadro guardado fica.
    pub(super) fn set_ext_floats(&mut self, key: &str, data: Option<&serde_json::Value>, cx: &mut Context<Self>) -> Option<bool> {
        let board = match data { Some(data) => Some(parse(data)?), None => None };
        let changed = store(&mut self.ext_floats, key, board);
        if changed { cx.notify(); }
        Some(changed)
    }

    /// Clique, dispensa, reabrir ou reiniciar: a máquina que publicou responde, e o evento `floats` dela redesenha.
    fn ext_float_call(&mut self, key: String, op: &'static str, body: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.ext_float_ui.sending.is_some() { return; }
        let Some(api) = self.machine_api(&key) else {
            self.ext_float_ui.error = Some(tr("network_error"));
            cx.notify();
            return;
        };
        self.ext_float_ui.sending = Some(op.to_owned());
        self.ext_float_ui.error = None;
        // A falha é da janela do clique: se outra tomou o lugar enquanto o pedido ia, ela não herda o erro.
        let origin = (self.ext_float_ui.shown.clone(), self.ext_float_ui.version.clone());
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let _ = done.send(api.server_send(reqwest::Method::POST, &["ext-floats", op], Some(body), 20).await);
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                let ui = &mut this.ext_float_ui;
                ui.sending = None;
                // Janela que já saiu (cliente caiu, outro aparelho dispensou) não é erro para mostrar.
                if (&ui.shown, &ui.version) == (&origin.0, &origin.1) {
                    ui.error = result.err().filter(|e| e.code.as_deref() != Some("float_not_found"))
                        .map(|e| tr("ext_float_failed").replace("{error}", &Hangar::setting_failure(&e)));
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Botão com `session`: abre a sessão da máquina que publicou pelo caminho do clique na linha, por cima de qualquer página; a janela fica.
    fn ext_float_open_session(&mut self, key: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = super::sidebar::Target::new(key, name);
        if self.target_session(&target).is_none() {
            self.ext_float_ui.error = Some(tr("search_session_gone").replace("{name}", name));
            cx.notify();
            return;
        }
        self.ext_float_ui.error = None;
        self.close_pages(window, cx);
        self.open_target(&target, window, cx);
    }

    /// Na posição inicial, o plugin minimizado não deve tapar as abas ou o endereço do navegador.
    pub(super) fn browser_float_slot(&self, panel: f32) -> Option<Div> {
        let ui = &self.ext_float_ui;
        if !ui.minimized || ui.shown.is_none() || ui.error.is_some() || ui.offset != (0., 0.) { return None; }
        let width = minimized_width(panel);
        Some(popup::anchor(div().relative().flex_shrink_0().w(px(width)).h(px(FLOAT_BAR)), "browser-minimized-plugin"))
    }

    /// A janela flutuante, desenhada na raiz depois de todas as telas.
    pub(super) fn render_ext_float(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.active_key();
        let shown = pick(&self.ext_floats, &active);
        let (identity, version) = shown.as_ref().map(Shown::identity).unzip();
        let ui = &mut self.ext_float_ui;
        let version = version.unwrap_or_default();
        if ui.shown != identity || ui.version != version {
            // Outra janela começa aberta; outra janela ou atualização da mesma apaga a falha anterior. A posição fica.
            if ui.shown != identity { ui.minimized = false; }
            ui.error = None;
            (ui.shown, ui.version) = (identity, version);
        }
        let shown = shown?;
        let (key, plugin) = match &shown { Shown::Absent(key, a) => (key.to_string(), a.plugin.clone()), Shown::Float(key, f) => (key.to_string(), f.plugin.clone()) };
        let label = match &shown { Shown::Absent(_, a) => a.label.clone(), Shown::Float(_, f) => f.spec.label.clone() }.unwrap_or_else(|| plugin.clone());
        let machine = (key != active).then(|| self.vault_machine_label(&key, cx));
        let news = matches!(&shown, Shown::Float(_, f) if f.spec.kind == Kind::News);
        let width = if news { NEWS_WIDTH } else { ALERT_WIDTH };
        let (sending, minimized) = (self.ext_float_ui.sending.is_some(), self.ext_float_ui.minimized);

        let viewport = window.viewport_size();
        let top_base = topbar::height() + 12.;
        let ui = &self.ext_float_ui;
        let browser = (minimized && !self.page_open() && !self.main_expanded() && self.side_browser())
            .then(|| self.side_width(window)).flatten();
        let width = browser.map_or(width, minimized_width);
        let slot = (browser.is_some() && ui.offset == (0., 0.) && ui.error.is_none())
            .then(|| popup::anchor_bounds("browser-minimized-plugin")).flatten();
        // O arrasto parte do lugar que a pessoa vê, mesmo se a barra estiver na segunda linha.
        let origin = slot.map_or(ui.offset, |b| (f32::from(b.left() - viewport.width) + MARGIN + width, f32::from(b.top()) - top_base));

        // Barra própria: arrasta a janela, minimiza e, quando a janela permite, dispensa.
        let closable = matches!(&shown, Shown::Float(_, f) if f.spec.dismissible);
        let FloatControls { minimize, close } = float_controls(news, closable, minimized, cx);
        let minimize = minimize.map(|button| button
            .on_click(cx.listener(|this, _, _, cx| { this.ext_float_ui.minimized = !this.ext_float_ui.minimized; cx.notify(); })));
        let close = close.zip(match &shown { Shown::Float(_, f) => Some((f.plugin.clone(), f.spec.id.clone())), Shown::Absent(..) => None })
            .map(|(button, (plugin, id))| {
                let key = key.clone();
                button.on_click(cx.listener(move |this, _, window, cx| this.ext_float_call(key.clone(), "dismiss", json!({"plugin": plugin, "id": id}), window, cx)))
            });
        let controls = minimize.into_iter().chain(close).map(IntoElement::into_any_element).collect();
        let bar = float_bar(&label, bar_title(news, &label, machine.as_deref()), controls)
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.ext_float_ui.drag = Some((event.position, origin));
                cx.stop_propagation();
                cx.notify();
            }));
        let body = (!minimized).then(|| match &shown {
            Shown::Absent(key, absent) => self.render_ext_absent(key, absent, sending, cx),
            Shown::Float(key, float) => self.render_ext_float_body(key, float, sending, cx),
        });

        // Fica dentro da janela mesmo arrastada para longe ou depois de a janela encolher.
        let (dx, dy) = origin;
        let max_dx = (f32::from(viewport.width) - width - 2. * MARGIN).max(0.);
        let max_dy = (f32::from(viewport.height) - top_base - 60.).max(0.);
        let (dx, dy) = (dx.clamp(-max_dx, 0.), dy.clamp(-top_base + 4., max_dy));
        // O corpo longo rola dentro do que sobra abaixo da barra; o curto fica do tamanho dele.
        let body_max = (f32::from(viewport.height) - (top_base + dy) - FLOAT_BAR - MARGIN).max(60.);
        // Os ouvintes do arrasto só existem enquanto se arrasta: fora disso o mouse no app não passa por aqui.
        let view = cx.entity().downgrade();
        let drag_watch = self.ext_float_ui.drag.is_some().then(|| canvas(|_, _, _| (), move |_, _, window, _| {
            let (moved, released) = (view.clone(), view.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture { return; }
                let _ = moved.update(cx, |this, cx| {
                    let Some((start, (ox, oy))) = this.ext_float_ui.drag else { return };
                    if event.pressed_button != Some(MouseButton::Left) { this.ext_float_ui.drag = None; return; }
                    let delta = event.position - start;
                    this.ext_float_ui.offset = (ox + f32::from(delta.x), oy + f32::from(delta.y));
                    cx.notify();
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture { return; }
                let _ = released.update(cx, |this, _| { this.ext_float_ui.drag = None; });
            });
        }).absolute().size(px(0.)));
        Some(div().absolute().top(px(top_base + dy)).right(px(MARGIN - dx)).occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .children(drag_watch)
            .child(float_window(width, label, bar, body, self.ext_float_ui.error.clone(), Some(body_max)))
            .into_any_element())
    }

    fn render_ext_float_body(&self, key: &str, float: &Float, sending: bool, cx: &mut Context<Self>) -> AnyElement {
        let buttons = float_buttons(float, |click, button| {
            // Com um pedido da janela em curso todos os botões esperam: a resposta dele grava o erro da janela.
            let (key, button) = (key.to_owned(), button.disabled(sending));
            match click_route(float, click) {
                ClickRoute::Session(name) => button
                    .on_click(cx.listener(move |this, _, window, cx| this.ext_float_open_session(&key, &name, window, cx))),
                ClickRoute::Call(op, body) => button
                    .on_click(cx.listener(move |this, _, window, cx| this.ext_float_call(key.clone(), op, body.clone(), window, cx))),
            }.into_any_element()
        });
        float_body(float, buttons)
    }

    fn render_ext_absent(&self, key: &str, absent: &Absent, sending: bool, cx: &mut Context<Self>) -> AnyElement {
        let buttons = absent_buttons(absent).into_iter().map(|(op, button)| {
            let (key, plugin) = (key.to_owned(), absent.plugin.clone());
            button.when(sending, |button| button.disabled(true))
                .on_click(cx.listener(move |this, _, window, cx| this.ext_float_call(key.clone(), op, json!({"plugin": plugin}), window, cx)))
                .into_any_element()
        }).collect();
        absent_body(absent, side::ago(side::now_seconds() - absent.since), buttons)
    }

    /// A caixa de mensagem da conversa aberta está à vista: sem página, visor de arquivo nem terminal cobrindo.
    fn composer_on_screen(&self) -> bool {
        !self.page_open() && !self.main_expanded() && !self.files_visible() && (self.terminal.is_none() || self.terminal_docked())
            && self.selected.as_ref().is_some_and(|s| s.readable() && s.takes_messages())
    }

    /// A conversa aberta desenha as marcas no rodapé dela, onde elas não cobrem nada.
    fn footer_holds_marks(&self) -> bool { self.lean_composer() && self.composer_on_screen() }

    /// Marcas no canto de baixo dos alertas recolhidos ("PPC: 1 problema"); o clique reabre o alerta.
    pub(super) fn render_ext_float_marks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.footer_holds_marks() { return None; }
        let pills: Vec<_> = self.collapsed_alerts().into_iter()
            .map(|(key, float)| reopens(mark_pill(mark_id(&key, float), float), key, float, cx)).collect();
        if pills.is_empty() { return None; }
        Some(popup::anchor(div().absolute().bottom(px(12.)).right(px(MARGIN)).occlude().flex().gap(px(8.)).children(pills), crate::tour::anchors::EXT_FLOAT_MARK)
            .into_any_element())
    }

    /// As mesmas marcas na linha do rodapé; `short` deixa o nome e a conta ("PPC 1"). As que não cabem viram "+N", que
    /// reabre a próxima.
    pub(super) fn render_footer_marks(&self, short: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.footer_holds_marks() { return None; }
        let marks = self.collapsed_alerts();
        if marks.is_empty() { return None; }
        let hidden = &marks[marks.len().min(FOOTER_MARKS)..];
        let rest = hidden.first().map(|(key, float)| {
            let full = hidden.iter().map(|(_, float)| mark_text(float)).collect::<Vec<_>>().join(", ");
            reopens(footer_mark("ext-float-marks-rest".into(), float, format!("+{}", hidden.len()), full), key.clone(), float, cx)
        });
        let pills: Vec<_> = marks.iter().take(FOOTER_MARKS).map(|(key, float)| {
            let full = mark_text(float);
            let label = if short { let (label, count) = mark_count(float); format!("{label} {count}") } else { full.clone() };
            reopens(footer_mark(mark_id(key, float), float, label, full), key.clone(), float, cx)
        }).collect();
        Some(popup::anchor(div().min_w_0().max_w_full().flex().flex_wrap().justify_end().gap_x(px(6.)).gap_y(px(2.)).children(pills).children(rest),
            crate::tour::anchors::EXT_FLOAT_MARK).into_any_element())
    }

    /// Os alertas que viraram marca, os da máquina aberta primeiro.
    fn collapsed_alerts(&self) -> Vec<(String, &Float)> {
        let active = self.active_key();
        let mut marks: Vec<(String, &Float)> = self.ext_floats.iter()
            .flat_map(|(key, board)| board.floats.iter()
                .filter(|f| f.spec.kind == Kind::Alert && f.dismissed && f.spec.severity != Severity::Ok).map(move |f| (key.clone(), f)))
            .collect();
        marks.sort_by(|(ka, a), (kb, b)| (ka != &active, ka, &a.plugin, &a.spec.id).cmp(&(kb != &active, kb, &b.plugin, &b.spec.id)));
        marks
    }
}

fn mark_id(key: &str, float: &Float) -> SharedString { format!("ext-float-mark-{key}-{}-{}", float.plugin, float.spec.id).into() }

/// O clique da marca, que reabre o alerta.
fn reopens(pill: Stateful<Div>, key: String, float: &Float, cx: &mut Context<Hangar>) -> AnyElement {
    let (plugin, id) = (float.plugin.clone(), float.spec.id.clone());
    pill.on_click(cx.listener(move |this, _, window, cx| this.ext_float_call(key.clone(), "reopen", json!({"plugin": plugin, "id": id}), window, cx)))
        .into_any_element()
}

// Peças da janela, sem estado do app: a tela real liga os cliques, e a animação da novidade desenha as mesmas.

/// Texto do botão que dispensa; sem ações o × da barra basta, porque "Agora não" sozinho não diz do que se desiste.
fn dismiss_label(float: &Float) -> Option<String> {
    let spec = &float.spec;
    (spec.dismissible && (!spec.actions.is_empty() || spec.dismiss_label.is_some())).then(|| spec.dismiss_label.clone()
        .unwrap_or_else(|| tr(if spec.kind == Kind::News { "ext_float_dismiss" } else { "ext_float_not_now" })))
}

/// Botão da janela pelo peso que o cliente pediu.
fn float_button(id: &str, label: String, variant: Variant) -> Button {
    let button = Button::new(SharedString::from(format!("ext-float-act-{id}"))).small().label(label);
    match variant { Variant::Primary => button.primary(), Variant::Text => button.ghost(), Variant::Ghost => button.outline() }
}

/// O que o botão faz ao ser clicado.
pub(crate) enum Click<'a> {
    Action(&'a Action),
    Dismiss,
}

/// Para onde vai o clique: a sessão que a ação nomeia abre no app; o resto volta ao cliente por `/api/ext-floats/<op>`.
#[derive(Debug, PartialEq)]
enum ClickRoute {
    Session(String),
    Call(&'static str, serde_json::Value),
}

fn click_route(float: &Float, click: Click<'_>) -> ClickRoute {
    let (plugin, id) = (&float.plugin, &float.spec.id);
    match click {
        Click::Action(Action { session: Some(name), .. }) => ClickRoute::Session(name.clone()),
        Click::Action(action) => ClickRoute::Call("action", json!({"plugin": plugin, "id": id, "action": action.id})),
        Click::Dismiss => ClickRoute::Call("dismiss", json!({"plugin": plugin, "id": id})),
    }
}

/// Os botões da janela, as ações e por último o que dispensa; `wire` liga cada um (o clique, ou o destaque da animação).
pub(crate) fn float_buttons(float: &Float, mut wire: impl FnMut(Click<'_>, Button) -> AnyElement) -> Vec<AnyElement> {
    let mut buttons: Vec<AnyElement> = float.spec.actions.iter()
        .map(|action| wire(Click::Action(action), float_button(&action.id, action.label.clone(), action.variant))).collect();
    if let Some(label) = dismiss_label(float) {
        buttons.push(wire(Click::Dismiss, float_button("dismiss", label, Variant::Text)));
    }
    buttons
}

/// Os controles da barra, sem clique: minimizar só fora da novidade, fechar só na janela que pode ser dispensada.
pub(crate) struct FloatControls {
    pub(crate) minimize: Option<Button>,
    pub(crate) close: Option<Button>,
}

pub(crate) fn float_controls(news: bool, closable: bool, minimized: bool, cx: &App) -> FloatControls {
    FloatControls {
        minimize: (!news).then(|| chrome::icon_button("ext-float-min", if minimized { IconName::ChevronDown } else { IconName::Minus },
            tr(if minimized { "ext_float_expand" } else { "ext_float_minimize" }), cx)),
        close: closable.then(|| chrome::icon_button("ext-float-close", IconName::Close, tr("ext_float_close"), cx)),
    }
}

/// Texto da barra: "Novidade no plugin" ou o nome do plugin, com a máquina quando não é a ativa.
pub(crate) fn bar_title(news: bool, label: &str, machine: Option<&str>) -> String {
    match (news, machine) {
        (true, _) => tr("ext_float_news_bar"),
        (false, Some(machine)) => format!("{label} · {machine}"),
        (false, None) => label.to_owned(),
    }
}

/// Barra da janela: a inicial e o nome do plugin, e os controles que quem desenha liga.
pub(crate) fn float_bar(label: &str, title: String, controls: Vec<AnyElement>) -> Stateful<Div> {
    let initial: String = label.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    div().id("ext-float-bar").h(px(FLOAT_BAR)).flex_shrink_0().flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(6.))
        .bg(theme::inset()).border_b_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::muted())
        .cursor_move()
        .child(div().size(px(16.)).flex_shrink_0().rounded(px(4.)).bg(theme::accent()).flex().items_center().justify_center()
            .text_size(px(9.)).font_weight(FontWeight::EXTRA_BOLD).text_color(theme::on_accent()).child(initial))
        .child(div().flex_1().min_w_0().truncate().child(title))
        .children(controls)
}

/// A moldura da janela: barra, corpo (fora quando minimizada) e a falha do último clique.
pub(crate) fn float_window(width: f32, label: String, bar: Stateful<Div>, body: Option<AnyElement>, error: Option<String>, body_max: Option<f32>) -> AnyElement {
    let error = error.map(|text| div().px(px(14.)).pb(px(10.)).text_xs().text_color(theme::danger()).whitespace_normal().child(text));
    let body = body.map(|body| div().id("ext-float-body").when_some(body_max, |el, max| el.max_h(px(max)).overflow_y_scroll()).child(body));
    let surface = div().id("ext-float").w(px(width)).flex().flex_col().overflow_hidden()
        .role(Role::Dialog).aria_label(label)
        .child(bar).children(body).children(error);
    chrome::popover(surface.into_any_element(), false)
}

fn float_head(icon: AnyElement, color: Hsla, size: f32, title: String, title_size: f32, meta: Option<String>) -> Div {
    div().flex().items_center().gap(px(ICON_GAP))
        .child(div().size(px(size)).flex_shrink_0().rounded(px(7.)).bg(color.opacity(0.16)).flex().items_center().justify_center().child(icon))
        .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).text_size(px(title_size)).whitespace_normal().child(title))
        .when_some(meta, |el, meta| el.child(div().flex_shrink_0().font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).child(meta)))
}

/// Corpo da janela publicada pelo cliente; `buttons` já vêm ligados por quem desenha.
pub(crate) fn float_body(float: &Float, buttons: Vec<AnyElement>) -> AnyElement {
    let float = &float.spec;
    let news = float.kind == Kind::News;
    let color = severity_color(float.severity);
    let icon = if float.busy {
        chrome::Spinner::new("ext-float-busy", IconName::LoaderCircle, px(14.), color).into_any_element()
    } else {
        let glyph = match float.severity { Severity::Err => IconName::CircleX, Severity::Ok => IconName::CircleCheck, Severity::Warn => IconName::TriangleAlert,
            Severity::Info if news => IconName::Star, Severity::Info => IconName::Info };
        chrome::small_icon(glyph, if news { 12. } else { 14. }, color).into_any_element()
    };
    let size = if news { 20. } else { ALERT_ICON };
    let indent = size + ICON_GAP;
    let head = float_head(icon, color, size, float.title.clone(), if news { 13. } else { 13.5 }, float.meta.clone());
    // Um item só vira o título do problema; vários viram a lista com a cor de cada um.
    let items = match float.items.as_slice() {
        [] => None,
        [one] => Some(div().flex().flex_col().gap(px(3.))
            .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(one.title.clone()))
            .when_some(one.detail.clone(), |el, d| el.child(div().text_color(theme::muted()).whitespace_normal().child(d))).into_any_element()),
        many => Some(div().flex().flex_col().gap(px(7.)).children(many.iter().map(|item| div().flex().items_start().gap(px(8.))
            .child(div().mt(px(6.)).size(px(7.)).flex_shrink_0().rounded_full().bg(severity_color(item.severity)))
            .child(div().min_w_0().flex().flex_col()
                .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(item.title.clone()))
                .when_some(item.detail.clone(), |el, d| el.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(d))))))
            .into_any_element()),
    };
    let text = float.body.clone().map(|b| div().text_color(theme::muted()).text_size(px(if news { 12. } else { 13. })).whitespace_normal().child(b));
    div().p(px(if news { 12. } else { 14. })).flex().flex_col().gap(px(10.)).text_size(px(13.))
        .child(head)
        .children(items.map(|el| div().pl(px(indent)).child(el)))
        .children(text.map(|el| div().pl(px(indent)).child(el)))
        .when(!buttons.is_empty(), |el| el.child(div().pl(px(indent)).flex().flex_wrap().gap(px(8.)).children(buttons)))
        .into_any_element()
}

/// Os botões do aviso de ausência com a operação de cada um: o reiniciar, quando o cliente declarou o comando, e depois
/// o agente, que o Hangar abre sozinho porque o cliente caído não recebe clique.
fn absent_buttons(absent: &Absent) -> Vec<(&'static str, Button)> {
    let restart = absent.restart.then(|| {
        let label = absent.restart_label.clone().unwrap_or_else(|| tr("ext_float_restart"));
        ("restart", float_button("restart", label, Variant::Primary).loading(absent.restarting).disabled(absent.restarting))
    });
    // Com o reiniciar à frente, o agente é o segundo caminho e fica com menos peso.
    let help = float_button("help", tr("ext_float_help"), if absent.restart { Variant::Ghost } else { Variant::Primary });
    restart.into_iter().chain([("help", help)]).collect()
}

/// Corpo do aviso que o Hangar mostra pelo cliente que sumiu: há quanto tempo, o porquê, os botões e onde o agente está.
fn absent_body(absent: &Absent, ago: String, buttons: Vec<AnyElement>) -> AnyElement {
    let indent = ALERT_ICON + ICON_GAP;
    let head = float_head(chrome::small_icon(IconName::CircleX, 14., theme::danger()).into_any_element(), theme::danger(), ALERT_ICON,
        absent.title.clone(), 13.5, Some(ago));
    let detail = absent.detail.clone().map(|d| div().pl(px(indent)).text_color(theme::muted()).whitespace_normal().child(d));
    let buttons = div().pl(px(indent)).flex().flex_wrap().items_center().gap(px(8.)).children(buttons)
        .when(absent.restarting, |el| el.child(div().text_xs().text_color(theme::muted()).child(tr("ext_float_restarting"))));
    let note = |text: String, color: Hsla| div().pl(px(indent)).text_xs().text_color(color).whitespace_normal().child(text);
    let failed = absent.restart_error.as_deref().map(|code|
        note(tr(if code == "restart_no_return" { "ext_float_restart_no_return" } else { "ext_float_restart_failed" }), theme::danger()));
    let helping = absent.help_session.as_deref().map(|name| note(tr("ext_float_help_opened").replace("{session}", name), theme::muted()));
    div().p(px(14.)).flex().flex_col().gap(px(10.)).text_size(px(13.))
        .child(head).children(detail).child(buttons).children(failed).children(helping)
        .into_any_element()
}

/// O nome de quem avisa e quantos problemas o alerta junta.
fn mark_count(float: &Float) -> (String, usize) {
    (float.spec.label.clone().unwrap_or_else(|| float.plugin.clone()), float.spec.items.len().max(1))
}

fn mark_text(float: &Float) -> String {
    let (label, count) = mark_count(float);
    tr(if count == 1 { "ext_float_mark_one" } else { "ext_float_mark_many" }).replace("{n}", &count.to_string()).replace("{label}", &label)
}

/// A marca na altura dos itens do rodapé: o nome comprido corta, e `full` fica na dica.
fn footer_mark(id: SharedString, float: &Float, label: String, full: String) -> Stateful<Div> {
    mark_shape(id, float, div().min_w_0().truncate().child(label), full.clone())
        .min_w_0().max_w(px(160.)).h(px(22.)).px(px(9.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))
}

/// Marca do alerta recolhido ("PPC: 1 problema"), na cor da gravidade.
pub(crate) fn mark_pill(id: SharedString, float: &Float) -> Stateful<Div> { mark_shape(id, float, mark_text(float), mark_text(float)) }

fn mark_shape(id: SharedString, float: &Float, label: impl IntoElement, full: String) -> Stateful<Div> {
    let color = severity_color(float.spec.severity);
    div().id(id).flex().items_center().gap(px(6.)).h(px(24.)).px(px(10.)).rounded_full()
        .border_1().border_color(color.opacity(0.35)).bg(color.opacity(0.12)).text_color(color)
        .text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).cursor_pointer()
        .focusable().tab_stop(true).role(Role::Button).aria_label(full)
        .focus_visible(|el| el.border_color(theme::accent_focus()))
        .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn board(value: serde_json::Value) -> Board { parse(&value).expect("quadro válido") }

    #[test]
    fn absence_wins_then_the_worst_alert_and_news_waits() {
        let mut boards = HashMap::new();
        let float = |id: &str, kind: &str, severity: &str, at: f64| json!({"plugin": "ppc", "id": id, "kind": kind, "severity": severity, "title": id, "updated_at": at});
        let floats = vec![float("news-1", "news", "info", 1.), float("warn", "alert", "warn", 3.), float("err", "alert", "err", 2.)];
        boards.insert("a".to_owned(), board(json!({"floats": floats, "absent": []})));
        assert!(matches!(pick(&boards, "a"), Some(Shown::Float(_, f)) if f.spec.id == "err"));

        // Alertas recolhidos liberam a novidade.
        for f in &mut boards.get_mut("a").unwrap().floats { if f.spec.kind == Kind::Alert { f.dismissed = true; } }
        assert!(matches!(pick(&boards, "a"), Some(Shown::Float(_, f)) if f.spec.id == "news-1"));

        let absent = json!({"plugin": "ppc", "title": "Parado", "since": 1.0, "restart": true});
        boards.insert("b".to_owned(), board(json!({"floats": [], "absent": [absent]})));
        assert!(matches!(pick(&boards, "a"), Some(Shown::Absent("b", _))));
    }

    #[test]
    fn empty_board_is_forgotten_and_broken_body_is_refused() {
        let mut boards = HashMap::new();
        let news = json!({"plugin": "p", "id": "x", "kind": "news", "title": "T"});
        assert!(store(&mut boards, "a", parse(&json!({"floats": [news.clone()], "absent": []}))));
        assert!(!store(&mut boards, "a", parse(&json!({"floats": [news], "absent": []}))));
        assert!(store(&mut boards, "a", parse(&json!({"floats": [], "absent": []}))));
        assert!(boards.is_empty());
        assert_eq!(parse(&json!({"floats": [{"id": "x"}]})), None);
    }

    #[test]
    fn action_with_session_opens_it_and_the_others_go_to_the_client() {
        let float = board(json!({"floats": [{"plugin": "ppc", "id": "fix", "kind": "alert", "title": "Corrigindo",
            "actions": [{"id": "sessao", "label": "Ver sessão", "variant": "primary", "session": "pmedico-ajuda-1234"},
                {"id": "painel", "label": "Abrir painel"}]}], "absent": []})).floats.remove(0);
        let [session, panel] = [&float.spec.actions[0], &float.spec.actions[1]];
        assert_eq!(click_route(&float, Click::Action(session)), ClickRoute::Session("pmedico-ajuda-1234".into()));
        assert_eq!(click_route(&float, Click::Action(panel)),
            ClickRoute::Call("action", json!({"plugin": "ppc", "id": "fix", "action": "painel"})));
        assert_eq!(click_route(&float, Click::Dismiss), ClickRoute::Call("dismiss", json!({"plugin": "ppc", "id": "fix"})));
    }
}
