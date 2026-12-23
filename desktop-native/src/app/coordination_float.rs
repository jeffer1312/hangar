//! Pílula flutuante e painel de coordenação no canto inferior esquerdo da conversa (Beta "Nova coordenação").
//! Segue o layout aprovado (Proposta B): pílula discreta desviando do MessageRail, painel largo
//! com abas sublinhadas (Atualizações, Recados, Avisos, Todas e cada filha), boletins em Markdown, linha do tempo
//! bilateral com selos Recado/Retorno, barra de estado com "Abrir sessão" e interruptor "Mostrar tudo na conversa".
use super::*;
use super::sidebar::Target;
use crate::conversation::{
    CoordPeer, is_coord_child_channel, is_coord_only_reply,
    is_internal_coord_reply, is_update_coord_reply, needs_coord_prefix_buffer, strip_coord_reply_prefix,
    strip_internal_coord_prefix, strip_update_coord_prefix,
};

const LEFT_PLAIN: f32 = 16.;
const LEFT_WITH_RAIL: f32 = 54.;
const BOTTOM_BASE: f32 = 10.;
const JUMP_RESERVE: f32 = 46.;
const PANEL_MAX_W: f32 = 860.;
const PANEL_MAX_H: f32 = 580.;
const PANEL_MIN_W: f32 = 300.;
const PANEL_MIN_H: f32 = 160.;
const TOP_MARGIN: f32 = 12.;
const RIGHT_MARGIN: f32 = 16.;
const PLUGIN_GAP: f32 = 8.;
const MIN_COMFORT_PANEL_H: f32 = 220.;
const FEED_BODY_MAX_CHARS: usize = 900;
/// Espaço que a pílula ocupa no fim da conversa.
pub(super) const PILL_RESERVE: f32 = 46.;
const RESIZE_STEP: f32 = 24.;

/// Aba selecionada no painel expandido de coordenação.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum CoordTab {
    #[default]
    All,
    Updates,
    Messages,
    Notices,
    Child(String),
}

/// Estado local da pílula/painel flutuante de coordenação.
#[derive(Default)]
pub(super) struct CoordinationFloatUi {
    /// Painel expandido (substitui a pílula enquanto aberto).
    pub open: bool,
    /// Aba selecionada (`All`, `Updates`, `Messages`, `Notices` ou `Child(nome)`).
    pub tab: CoordTab,
    /// `true` após escolha manual de aba nesta conversa (evita trocar de aba ao reabrir).
    pub tab_touched: bool,
    /// ID estável do boletim selecionado na aba Atualizações (`None` = mais recente).
    pub selected_update_id: Option<String>,
    /// Sessões em que a pessoa ligou "Mostrar tudo na conversa" (desligado por padrão = filtro ativo).
    pub show_all: HashSet<Target>,
    /// Mensagens longas que a pessoa abriu inteiras, pelo id do evento.
    opened: HashSet<String>,
    pub scroll: ScrollHandle,
    /// A conversa já guarda no fim o espaço da pílula.
    pub reserved: bool,
    resize: Option<PanelResize>,
}

/// Arrasto da borda do painel: começa no ponto e no tamanho do clique; só a medida puxada muda.
#[derive(Clone, Copy)]
struct PanelResize {
    start: Point<Pixels>,
    from: [f32; 2],
    max: [f32; 2],
    wide: bool,
    tall: bool,
    now: [f32; 2],
}

impl CoordinationFloatUi {
    pub(super) fn reset_scroll(&self) {
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    pub(super) fn reset_view(&mut self) {
        self.open = false;
        self.tab = CoordTab::All;
        self.tab_touched = false;
        self.selected_update_id = None;
        self.opened.clear();
        self.resize = None;
        self.reset_scroll();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutboundKind {
    NewSession,
    Send,
    Answer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedKind {
    /// Retorno automático de filha ligada (`[filha]`).
    FromChild,
    /// Recado direto enviado via `send` por filha ligada (`[filha-recado]` ou `[de: <filha conhecida>]`).
    DirectFromChild,
    ToChild(OutboundKind),
    Internal,
    /// Aviso automático do Hangar, do vigia ou de plugin (`[painel: …]`).
    Notice,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlertKind {
    Question,
    Error,
}

struct FeedItem {
    /// Id do evento; vazio quando a mensagem não tem.
    id: String,
    kind: FeedKind,
    child: Option<String>,
    /// Quem mandou o aviso automático.
    source: Option<String>,
    text: String,
    ts: Option<String>,
    alert: Option<AlertKind>,
}

struct UpdateEntry {
    id: String,
    text: String,
    ts: Option<String>,
    chip: String,
}

struct ChildSummary {
    name: String,
    target: Option<Target>,
    state: String,
    has_question: bool,
    has_error: bool,
}

struct CoordinationSnapshot {
    children: Vec<ChildSummary>,
    items: Vec<FeedItem>,
    updates: Vec<UpdateEntry>,
    hidden_count: usize,
    direct_count: usize,
    updates_count: usize,
    notices_count: usize,
}

/// Remove rodapé interno `[regras de coordenação]` e `[coord: ...]` ao exibir no painel para o dono.
fn strip_coord_metadata(body: &str) -> &str {
    let mut out = body;
    for marker in ["\n\n[regras de coordenação]", "\n\n[coord: ", "\n[coord: "] {
        if let Some((head, _)) = out.split_once(marker) {
            out = head;
        }
    }
    out.trim()
}

/// Preserva quebras de linha curtindo só quando o corpo passa do limite de leitura do feed.
fn truncate_body(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    }
}

/// Quem mandou o aviso: o plugin, o vigia de uma PM ou o próprio Hangar.
fn notice_source(from: &str) -> String {
    if let Some(name) = from.strip_prefix("plugin ") {
        return tr_shared("coord_panel_notice_plugin", &[("name", name)]);
    }
    if let Some(what) = from.strip_prefix("vigia ") {
        return tr_shared("coord_panel_notice_watch", &[("name", what)]);
    }
    if let Some(name) = from.strip_prefix(conversation::COORD_SUBAGENT_CHANNEL).and_then(|rest| rest.strip_prefix(' ')) {
        return tr_shared("coord_panel_notice_subagent", &[("name", name)]);
    }
    format!("Hangar · {from}")
}

fn update_chip_label(ts: Option<&str>, body: &str, ordinal: usize) -> String {
    let summary = conversation::one_line(body, 28);
    match (ts, summary.is_empty()) {
        (Some(clock), false) => format!("{clock} · {summary}"),
        (Some(clock), true) => clock.to_owned(),
        (None, false) => summary,
        (None, true) => format!("#{ordinal}"),
    }
}

fn classify_alert(body: &str) -> Option<AlertKind> {
    let lower = body.to_ascii_lowercase();
    if lower.contains("pergunta (interaction_id") || lower.contains("está esperando resposta") {
        return Some(AlertKind::Question);
    }
    if lower.contains("não voltou sozinha") || lower.contains("não pôde ser conferida") {
        return Some(AlertKind::Error);
    }
    None
}

fn summarize_answers(val: &serde_json::Value) -> Option<String> {
    let items = val.as_array()?;
    let mut parts = Vec::new();
    for item in items {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(s.to_owned());
            continue;
        }
        if let Some(obj) = item.as_object() {
            if let Some(v) = obj.get("value").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(v.to_owned());
            } else if let Some(labels) = obj.get("labels").and_then(|v| v.as_array()) {
                let joined: Vec<&str> = labels.iter().filter_map(|v| v.as_str()).filter(|s| !s.trim().is_empty()).collect();
                if !joined.is_empty() {
                    parts.push(joined.join(", "));
                }
            } else if let Some(label) = obj.get("label").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(label.to_owned());
            }
        }
    }
    if parts.is_empty() { None } else { Some(parts.join(" · ")) }
}

fn outbound_child_call(event: &ChatEvent) -> Option<(String, String, OutboundKind)> {
    if event.kind != "tool_use" {
        return None;
    }
    let tool = event.tool_name.as_deref()?.to_ascii_lowercase();
    let short = tool.rsplit_once("__").map_or(tool.as_str(), |(_, s)| s);
    let kind = match short {
        "new_session" => OutboundKind::NewSession,
        "send" => OutboundKind::Send,
        "child_answer" => OutboundKind::Answer,
        _ => return None,
    };
    let input = event.tool_input.as_ref()?;
    let raw_child = ["alvo", "nome", "session", "name", "child"]
        .iter()
        .find_map(|k| input.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let child = if kind == OutboundKind::NewSession
        && !raw_child.contains("::")
        && let Some(machine) = input.get("machine").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
    {
        format!("{machine}::{raw_child}")
    } else {
        raw_child.to_owned()
    };
    let text = ["texto", "initial_prompt", "message", "text", "prompt", "answer", "resposta"]
        .iter()
        .find_map(|k| input.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| input.get("answers").and_then(summarize_answers))?;
    Some((child, text, kind))
}

fn format_clock(ts: Option<f64>) -> Option<String> {
    let secs = ts.filter(|&t| t > 0.0)? as i64;
    let dt = chrono::DateTime::from_timestamp(secs, 0)?.with_timezone(&chrono::Local);
    Some(dt.format("%H:%M").to_string())
}

fn child_dot_color(child: &ChildSummary) -> Hsla {
    if child.has_error {
        theme::danger_text()
    } else if child.has_question {
        theme::warning_text()
    } else if child.state == "idle" {
        theme::success_text()
    } else if child.state == "dead" {
        theme::faint()
    } else {
        theme::accent_text()
    }
}

fn child_state_label(child: &ChildSummary) -> String {
    if child.has_error {
        tr_shared("coord_panel_state_error", &[])
    } else if child.has_question {
        tr_shared("coord_panel_state_question", &[])
    } else if child.state == "dead" {
        tr_shared("coord_panel_state_closed", &[])
    } else if child.state == "idle" {
        tr_shared("coord_panel_state_ready", &[])
    } else {
        tr_shared("coord_panel_state_working", &[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelGeometry {
    left: f32,
    bottom: f32,
    w: f32,
    h: f32,
    /// O maior tamanho que a janela comporta agora: o teto do arrasto.
    max: [f32; 2],
    occluded: bool,
}

/// Calcula largura e altura do painel respeitando trilho, `jump-latest` e plugin externo. `wanted` é o tamanho escolhido
/// pela pessoa: janela menor o encolhe sem apagar a escolha.
pub(crate) fn solve_panel_geometry(
    viewport_w: f32,
    viewport_h: f32,
    rail_shown: bool,
    jump_center: bool,
    plugin_overlap_h: f32,
    wanted: Option<[f32; 2]>,
) -> PanelGeometry {
    let left = if rail_shown { LEFT_WITH_RAIL } else { LEFT_PLAIN };
    let bottom = BOTTOM_BASE + if jump_center { JUMP_RESERVE } else { 0. };
    let max_w = if viewport_w > 0. { (viewport_w - left - RIGHT_MARGIN).max(PANEL_MIN_W) } else { PANEL_MAX_W };
    let top_reserved = TOP_MARGIN + if plugin_overlap_h > 0. { plugin_overlap_h + PLUGIN_GAP } else { 0. };
    let avail_h = if viewport_h > 0. {
        (viewport_h - bottom - top_reserved).max(0.)
    } else {
        PANEL_MAX_H
    };
    let occluded = plugin_overlap_h > 0. && avail_h < MIN_COMFORT_PANEL_H;
    let max_h = avail_h.max(PANEL_MIN_H);
    let [want_w, want_h] = wanted.filter(|size| size.iter().all(|v| v.is_finite())).unwrap_or([PANEL_MAX_W, PANEL_MAX_H]);
    PanelGeometry {
        left,
        bottom,
        w: want_w.clamp(PANEL_MIN_W, max_w),
        h: want_h.clamp(PANEL_MIN_H, max_h),
        max: [max_w, max_h],
        occluded,
    }
}

/// Junta a medida mexida com a que já estava guardada: esticar só a altura numa janela estreita não grava a largura dela.
fn merge_size(now: [f32; 2], wide: bool, tall: bool) -> [f32; 2] {
    let saved = appearance::get().coord_panel_size.unwrap_or([PANEL_MAX_W, PANEL_MAX_H]);
    [if wide { now[0] } else { saved[0] }, if tall { now[1] } else { saved[1] }]
}

/// O último pedido veio da coordenadora `parent`: recado dela ou a abertura da filha. O retorno de uma neta e o "continue"
/// que o Hangar manda sozinho não são pedido, como no `link_return` do servidor; sem pedido à vista, o aviso sai.
/// `here` é o id da máquina da filha: a coordenadora de lá pode assinar com ele na frente.
fn asked_by_parent(events: &[ChatEvent], parent: &str, here: Option<&str>) -> bool {
    let is_parent = |name: &str| name == parent
        || here.is_some_and(|here| name.strip_prefix(here).and_then(|rest| rest.strip_prefix("::")) == Some(parent));
    let mut answered = false;
    for (at, event) in events.iter().enumerate().rev().filter(|(_, e)| e.kind == "user_msg" && !e.queued()) {
        let text = event.text.as_deref().unwrap_or("").trim_start();
        if hangar_api::auto_continue::is_auto_continue(text) { continue; }
        let Some(peer) = crate::cards::peer_message(text) else {
            return text.strip_prefix("Você é filha ligada de '").and_then(|rest| rest.split_once('\''))
                .is_some_and(|(name, _)| !answered && is_parent(name));
        };
        if is_coord_child_channel(peer.canal.as_deref()) {
            answered |= ends_in_answer(&events[..at]);
            continue;
        }
        return !answered && peer.scope == crate::cards::PeerScope::Peer && is_parent(&peer.from);
    }
    false
}

/// O que veio antes do recado da neta já era a resposta final do pedido, e o recado não o reabre.
fn ends_in_answer(events: &[ChatEvent]) -> bool {
    let blank = |e: &ChatEvent| e.kind == "assistant_msg" && e.text.as_deref().is_none_or(|text| text.trim().is_empty());
    events.iter().rev().find(|e| e.kind != "notice" && !blank(e)).is_some_and(|last| {
        let text = last.text.as_deref().unwrap_or("");
        last.kind == "assistant_msg" && !is_coord_only_reply(text) && !text.trim_start().starts_with("API Error")
            && last.notice_meta.as_ref().is_none_or(|meta| meta.get("level").and_then(|level| level.as_str()) != Some("error"))
    })
}

impl Hangar {
    /// O aviso desta filha aberta chega sozinho à coordenadora, que é quem fala com o dono na Nova coordenação.
    /// A mesma regra do servidor: a pergunta só chega a coordenadora desta máquina, e o fim, só do turno que ela pediu.
    pub(super) fn speaks_through_parent(&self, session: &SessionInfo, message: &str) -> bool {
        let Some(parent) = session.linked_by.as_deref().filter(|_| self.coordination_beta_enabled()) else { return false };
        hangar_api::session::reply_returns_to_parent(&session.provider)
            && if message == "notify_awaiting" { !parent.contains("::") } else { asked_by_parent(&self.chat.events, parent, self.identities().get(&self.open_server()).map(String::as_str)) }
    }

    /// Alça de uma borda (ou do canto) do painel. Dois cliques voltam ao tamanho padrão; no canto, as setas também ajustam.
    fn coord_resize_handle(&self, id: &'static str, wide: bool, tall: bool, size: [f32; 2], max: [f32; 2], cx: &mut Context<Self>) -> AnyElement {
        let cursor = match (wide, tall) {
            (true, true) => gpui::CursorStyle::ResizeUpRightDownLeft,
            (true, false) => gpui::CursorStyle::ResizeLeftRight,
            _ => gpui::CursorStyle::ResizeUpDown,
        };
        div()
            .id(id)
            .absolute()
            .top_0()
            .right_0()
            .when(wide && tall, |el| el.size(px(14.)).rounded_tr(px(12.)).tab_index(0).role(Role::Splitter).aria_label(tr_shared("coord_panel_resize", &[])))
            .when(wide && !tall, |el| el.w(px(6.)).bottom_0())
            .when(tall && !wide, |el| el.h(px(6.)).left_0())
            .cursor(cursor)
            .hover(|el| el.bg(theme::accent_dim()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count == 2 {
                    this.coord_float.resize = None;
                    this.save_coord_size(None, cx);
                } else {
                    this.coord_float.resize = Some(PanelResize { start: event.position, from: size, max, wide, tall, now: size });
                }
                cx.notify();
            }))
            .when(wide && tall, |el| el.on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let (dw, dh) = match event.keystroke.key.as_str() {
                    "left" => (-RESIZE_STEP, 0.),
                    "right" => (RESIZE_STEP, 0.),
                    "up" => (0., RESIZE_STEP),
                    "down" => (0., -RESIZE_STEP),
                    _ => return,
                };
                let next = [(size[0] + dw).clamp(PANEL_MIN_W, max[0]), (size[1] + dh).clamp(PANEL_MIN_H, max[1])];
                this.save_coord_size(Some(merge_size(next, dw != 0., dh != 0.)), cx);
                cx.stop_propagation();
            })))
            .into_any_element()
    }

    fn save_coord_size(&mut self, size: Option<[f32; 2]>, cx: &mut Context<Self>) {
        let mut next = appearance::get();
        if next.coord_panel_size == size { return; }
        next.coord_panel_size = size;
        self.apply_appearance(next, true, cx);
    }

    fn drag_coord_panel(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.coord_float.resize else { return };
        let before = drag.now;
        // O painel é preso embaixo e à esquerda: cresce para a direita e para cima.
        if drag.wide { drag.now[0] = (drag.from[0] + f32::from(at.x - drag.start.x)).clamp(PANEL_MIN_W, drag.max[0]); }
        if drag.tall { drag.now[1] = (drag.from[1] - f32::from(at.y - drag.start.y)).clamp(PANEL_MIN_H, drag.max[1]); }
        let drag = *drag;
        if pressed && drag.now == before { return; }
        if !pressed {
            self.coord_float.resize = None;
            // Clique sem arrastar não grava tamanho.
            if drag.now != drag.from { self.save_coord_size(Some(merge_size(drag.now, drag.wide, drag.tall)), cx); }
        }
        cx.notify();
    }

    /// Segue o ponteiro na janela toda durante o arrasto: o painel cobre a raiz, que não receberia o movimento.
    fn coord_resize_watch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        canvas(|_, _, _| (), move |_, _, window, _| {
            let moved = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture { return; }
                moved.update(cx, |this, cx| this.drag_coord_panel(event.position, event.pressed_button == Some(MouseButton::Left), cx)).ok();
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left { return; }
                view.update(cx, |this, cx| this.drag_coord_panel(event.position, false, cx)).ok();
            });
        }).absolute().size_0()
    }

    /// Subtítulo "Aguardando N filhas" compartilhado entre barra lateral, abas e bandeja de máquinas.
    pub(super) fn coord_waiting_subtitle(&self, server: &str, session_name: &str, state: &str) -> Option<String> {
        if !self.coordination_beta_enabled() || state != "idle" {
            return None;
        }
        let active = self.sessions_of(server)
            .iter()
            .filter(|s| {
                s.linked_by.as_deref() == Some(session_name)
                    && matches!(s.shown_state(), "working" | "awaiting_input")
            })
            .count();
        if active == 0 {
            return None;
        }
        Some(if active == 1 {
            tr_shared("coord_row_waiting_one", &[])
        } else {
            tr_shared("coord_row_waiting_many", &[("n", &active.to_string())])
        })
    }

    /// Limpa `[coord-interno]` ou `[coord-update]` do resumo de última resposta nas vistas de sessão.
    pub(super) fn clean_session_reply(&self, reply: &str, max_chars: usize) -> String {
        let text = if self.coordination_beta_enabled() {
            strip_coord_reply_prefix(reply).unwrap_or(reply)
        } else {
            reply
        };
        conversation::one_line(text, max_chars)
    }

    /// Resposta `[coord-interno]` com o Beta desligado: a linha da sessão segue com a resposta anterior.
    pub(super) fn hides_session_reply(&self, reply: &str) -> bool {
        !self.coordination_beta_enabled() && is_internal_coord_reply(reply)
    }

    /// Só o "Mostrar tudo na conversa", que existe com o Beta ligado, põe `[coord-interno]` na conversa.
    pub(super) fn shows_internal_replies(&self) -> bool {
        self.coordination_beta_enabled() && !self.should_filter_child_chatter()
    }

    /// Filtro O(1) ativo nesta conversa: Beta ligado e "Mostrar tudo na conversa" desligado para esta sessão.
    pub(super) fn should_filter_child_chatter(&self) -> bool {
        if !self.coordination_beta_enabled() {
            return false;
        }
        let Some(selected) = &self.selected else { return false };
        let key = Target::new(&self.open_server(), &selected.name);
        !self.coord_float.show_all.contains(&key)
    }

    /// Oculta a prévia ao vivo enquanto começa com `[coord-interno]` / `[coord-update]` ou prefixo incompleto, e a de um
    /// turno aberto por aviso automático, que pode ser do meio dele.
    pub(super) fn preview_hidden_by_coord(&self) -> bool {
        if self.shows_internal_replies() {
            return false;
        }
        let text = &self.visible_preview.text;
        is_internal_coord_reply(text)
            || needs_coord_prefix_buffer(text)
            || (self.should_filter_child_chatter()
                && (is_coord_only_reply(text) || self.chat.state.state == "working" && self.conversation.automatic_turn()))
    }

    /// Fecha o painel flutuante pelo Esc; devolve `true` se estava aberto.
    pub(super) fn close_coord_float(&mut self) -> bool {
        if self.coord_float.open {
            self.coord_float.open = false;
            true
        } else {
            false
        }
    }

    /// Coleta filhas vivas (locais e remotas) vinculadas à sessão selecionada.
    fn collect_live_children(&self) -> HashMap<String, ChildSummary> {
        let Some(selected) = &self.selected else {
            return HashMap::new();
        };
        let open_server = self.open_server();
        let mut live_children: HashMap<String, ChildSummary> = HashMap::new();

        // 1a. Filhas vivas na mesma máquina.
        for s in self.sessions_of(&open_server) {
            if s.linked_by.as_deref() == Some(selected.name.as_str()) {
                let st = s.shown_state().to_owned();
                let has_question = st == "awaiting_input" || s.pending_questions > 0;
                let has_error = st == "dead" || s.problema.as_deref().is_some_and(|p| !p.trim().is_empty());
                live_children.insert(
                    s.name.clone(),
                    ChildSummary {
                        name: s.name.clone(),
                        target: Some(Target::new(&open_server, &s.name)),
                        state: st,
                        has_question,
                        has_error,
                    },
                );
            }
        }

        // 1b. Filhas vivas em outras máquinas conectadas (vinculadas via `<servidor>::<pai>`).
        let open_ident = self.identities().get(&open_server).cloned();
        let remote_suffix = format!("::{}", selected.name);
        for machine in self.group_machines() {
            if machine == open_server {
                continue;
            }
            let machine_ident = self.identities().get(&machine).cloned().unwrap_or_else(|| machine.clone());
            for s in self.sessions_of(&machine) {
                let Some(parent) = s.linked_by.as_deref() else { continue };
                let matches_parent = parent.ends_with(&remote_suffix)
                    && parent.strip_suffix(&remote_suffix).is_some_and(|prefix| {
                        prefix == open_server || open_ident.as_deref() == Some(prefix)
                    });
                if matches_parent {
                    let st = s.shown_state().to_owned();
                    let has_question = st == "awaiting_input" || s.pending_questions > 0;
                    let has_error = st == "dead" || s.problema.as_deref().is_some_and(|p| !p.trim().is_empty());
                    let display = format!("{machine_ident}::{}", s.name);
                    live_children.insert(
                        display.clone(),
                        ChildSummary {
                            name: display,
                            target: Some(Target::new(&machine, &s.name)),
                            state: st,
                            has_question,
                            has_error,
                        },
                    );
                }
            }
        }

        live_children
    }

    /// Coleta nomes de filhas comprovadas no histórico: mensagens marcadas com `[filha]`/`[filha-recado]`
    /// e chamadas `child_answer` com `tool_result` confirmado sem erro (pareadas sob demanda numa passada).
    fn collect_history_children(events: &[ChatEvent], names: &mut HashSet<String>) {
        let mut pending_answers: HashMap<&str, std::collections::VecDeque<String>> = HashMap::new();
        for ev in events {
            if ev.kind == "user_msg"
                && let Some(text) = ev.text.as_deref()
                && let Some(peer) = crate::cards::peer_message(text)
                && peer.scope == crate::cards::PeerScope::Peer
                && is_coord_child_channel(peer.canal.as_deref())
            {
                names.insert(peer.from.to_owned());
            } else if let Some((child, _, OutboundKind::Answer)) = outbound_child_call(ev)
                && let Some(id) = ev.tool_use_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                pending_answers.entry(id).or_default().push_back(child);
            } else if !pending_answers.is_empty()
                && ev.kind == "tool_result"
                && let Some(id) = ev.tool_use_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
                && let Some(child) = pending_answers.get_mut(id).and_then(|q| q.pop_front())
                && ev.is_error != Some(true)
                && !ev
                    .result
                    .as_deref()
                    .or(ev.text.as_deref())
                    .is_some_and(|t| t.contains("erro_nao_ligada"))
            {
                names.insert(child);
            }
        }
    }

    /// Conjunto de nomes de filhas conhecidas (vivas ou já identificadas no histórico) para ocultar
    /// também recados diretos sem etiqueta (`[de: <filha>] ...`) enviados antes do servidor atualizar.
    pub(super) fn coord_known_children(&self) -> HashSet<String> {
        let mut names: HashSet<String> = self.collect_live_children().into_keys().collect();
        Self::collect_history_children(&self.chat.events, &mut names);
        names
    }

    /// Coleta filhas vivas (locais e remotas), boletins `[coord-update]` e o feed bilateral em duas passadas
    /// para preservar envios iniciais e recados diretos mesmo de filhas já encerradas.
    /// Quando `need_items == false` (painel fechado), evita alocar e formatar itens a cada quadro.
    fn collect_coordination_data(&self, need_items: bool) -> CoordinationSnapshot {
        let mut live_children = self.collect_live_children();

        // Passada 1 sobre o histórico: descobrir TODAS as filhas (inclusive já encerradas).
        let mut known_names: HashSet<String> = live_children.keys().cloned().collect();
        Self::collect_history_children(&self.chat.events, &mut known_names);

        // Passada 2: montar feed bilateral + boletins em ordem cronológica (ou só contar com painel fechado).
        let mut items = Vec::new();
        let mut updates = Vec::new();
        let mut hidden_count = 0usize;
        let mut direct_count = 0usize;
        let mut updates_count = 0usize;
        let mut notices_count = 0usize;

        for (ev_idx, ev) in self.chat.events.iter().enumerate() {
            if ev.kind == "user_msg"
                && let Some(text) = ev.text.as_deref()
                && let Some(peer) = conversation::coord_message(text)
            {
                let kind = match conversation::coord_peer(&peer, &known_names) {
                    Some(CoordPeer::Notice) => {
                        hidden_count += 1;
                        notices_count += 1;
                        if need_items {
                            items.push(FeedItem {
                                id: ev.id.clone(),
                                kind: FeedKind::Notice,
                                child: None,
                                source: Some(notice_source(&peer.from)),
                                text: peer.body,
                                ts: format_clock(ev.ts),
                                alert: None,
                            });
                        }
                        continue;
                    }
                    Some(CoordPeer::Return) => Some(FeedKind::FromChild),
                    Some(CoordPeer::Direct) => Some(FeedKind::DirectFromChild),
                    None => None,
                };
                if let Some(kind) = kind {
                    hidden_count += 1;
                    if kind == FeedKind::DirectFromChild {
                        direct_count += 1;
                    }
                    let sender = peer.from.to_owned();
                    let body = strip_coord_metadata(&peer.body);
                    let alert = classify_alert(body);
                    live_children.entry(sender.clone()).or_insert_with(|| ChildSummary {
                        name: sender.clone(),
                        target: None,
                        state: "dead".to_owned(),
                        has_question: alert == Some(AlertKind::Question),
                        has_error: alert == Some(AlertKind::Error),
                    });
                    if need_items {
                        items.push(FeedItem {
                            id: ev.id.clone(),
                            kind,
                            child: Some(sender),
                            source: None,
                            text: body.to_owned(),
                            ts: format_clock(ev.ts),
                            alert,
                        });
                    }
                }
                continue;
            }
            if ev.is_agent_speech()
                && let Some(text) = ev.text.as_deref()
            {
                if let Some(clean) = strip_update_coord_prefix(text) {
                    hidden_count += 1;
                    updates_count += 1;
                    if need_items {
                        let ts = format_clock(ev.ts);
                        let chip = update_chip_label(ts.as_deref(), clean, updates_count);
                        let id = if ev.id.is_empty() {
                            format!("upd-{ev_idx}")
                        } else {
                            ev.id.clone()
                        };
                        updates.push(UpdateEntry {
                            id,
                            text: clean.to_owned(),
                            ts,
                            chip,
                        });
                    }
                    continue;
                }
                if let Some(clean) = strip_internal_coord_prefix(text).or_else(|| self.conversation.is_mid_turn(ev_idx).then_some(text)) {
                    hidden_count += 1;
                    if need_items {
                        items.push(FeedItem {
                            id: ev.id.clone(),
                            kind: FeedKind::Internal,
                            child: None,
                            source: None,
                            text: clean.to_owned(),
                            ts: format_clock(ev.ts),
                            alert: None,
                        });
                    }
                    continue;
                }
            }
            if need_items
                && let Some((child, text, kind)) = outbound_child_call(ev)
                && known_names.contains(&child)
            {
                live_children.entry(child.clone()).or_insert_with(|| ChildSummary {
                    name: child.clone(),
                    target: None,
                    state: "dead".to_owned(),
                    has_question: false,
                    has_error: false,
                });
                items.push(FeedItem {
                    id: ev.id.clone(),
                    kind: FeedKind::ToChild(kind),
                    child: Some(child),
                    source: None,
                    text,
                    ts: format_clock(ev.ts),
                    alert: None,
                });
            }
        }

        // Boletins mais recentes primeiro na aba Atualizações.
        updates.reverse();

        let mut children: Vec<ChildSummary> = live_children.into_values().collect();
        children.sort_by(|a, b| a.name.cmp(&b.name));
        CoordinationSnapshot {
            children,
            items,
            updates,
            hidden_count,
            direct_count,
            updates_count,
            notices_count,
        }
    }

    /// Desenha a pílula flutuante ou o painel expandido de coordenação sobre a área de mensagens.
    pub(super) fn render_coordination_float(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.coordination_beta_enabled() {
            return None;
        }
        let selected = self.selected.as_ref()?.clone();
        let session_target = Target::new(&self.open_server(), &selected.name);
        let snap = self.collect_coordination_data(self.coord_float.open);
        let streaming_update_live = self.preview_hidden_by_coord() && is_update_coord_reply(&self.chat.preview.text);
        if snap.children.is_empty() && snap.items.is_empty() && snap.hidden_count == 0 && !streaming_update_live {
            self.coord_float.open = false;
            return None;
        }

        let viewport = self.list_state.viewport_bounds().size;
        let rail_shown = self.rail_shown();
        let jump_center = !rail_shown && self.jump_buttons().latest;
        let plugin_overlap = self.ext_float_vertical_overlap(window);
        let wanted = self.coord_float.resize.map(|drag| drag.now).or(appearance::get().coord_panel_size);
        let PanelGeometry { left, bottom: panel_bottom, w: panel_w, h: panel_h, max: panel_max, occluded } = solve_panel_geometry(
            f32::from(viewport.width),
            f32::from(viewport.height),
            rail_shown,
            jump_center,
            plugin_overlap,
            wanted,
        );

        let show_all = self.coord_float.show_all.contains(&session_target);
        let live_count = snap.children.iter().filter(|c| c.target.is_some() && c.state != "dead").count();
        let working_children: Vec<&ChildSummary> = snap
            .children
            .iter()
            .filter(|c| c.target.is_some() && !matches!(c.state.as_str(), "idle" | "dead" | "awaiting_input") && !c.has_question && !c.has_error)
            .collect();
        let question_child = snap.children.iter().find(|c| c.has_question);
        let question_count = snap.children.iter().filter(|c| c.has_question).count();
        let error_child = snap.children.iter().find(|c| c.has_error);
        let error_count = snap.children.iter().filter(|c| c.has_error).count();

        // Sessão sem filhas que só recebeu avisos: a pílula conta os avisos, em vez de falar em histórico de coordenação.
        let only_notices = snap.children.is_empty() && snap.notices_count > 0 && snap.hidden_count == snap.notices_count;

        if !self.coord_float.open {
            let alert_target = error_child.or(question_child).map(|c| c.name.clone());
            let has_updates = snap.updates_count > 0 || streaming_update_live;

            let border = if error_count > 0 {
                theme::danger().alpha(0.55)
            } else if question_count > 0 {
                theme::warning().alpha(0.55)
            } else {
                theme::border_strong()
            };

            let pill_inner = if occluded {
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(super::grouping::glyph(15., theme::text()))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(tr_shared("coord_pill_minimize_plugin", &[])))
            } else {
                let primary_label = if only_notices {
                    if snap.notices_count == 1 {
                        tr_shared("coord_pill_notices_one", &[])
                    } else {
                        tr_shared("coord_pill_notices_many", &[("n", &snap.notices_count.to_string())])
                    }
                } else if live_count == 0 {
                    tr_shared("coord_pill_history", &[])
                } else if live_count == 1 {
                    tr_shared("coord_pill_children_one", &[])
                } else {
                    tr_shared("coord_pill_children_many", &[("n", &live_count.to_string())])
                };

                let signal: Option<AnyElement> = if error_count > 0 {
                    let txt = if error_count == 1 {
                        tr_shared("coord_pill_error_one", &[])
                    } else {
                        tr_shared("coord_pill_error_many", &[("n", &error_count.to_string())])
                    };
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(theme::danger_text())
                            .child(chrome::small_icon(IconName::TriangleAlert, 13.5, theme::danger_text()))
                            .child(txt)
                            .into_any_element(),
                    )
                } else if question_count > 0 {
                    let txt = if question_count == 1 {
                        tr_shared("coord_pill_question_one", &[])
                    } else {
                        tr_shared("coord_pill_question_many", &[("n", &question_count.to_string())])
                    };
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(theme::warning_text())
                            .child(chrome::small_icon(IconName::CircleQuestionMark, 13.5, theme::warning_text()))
                            .child(txt)
                            .into_any_element(),
                    )
                } else if !working_children.is_empty() {
                    let txt = if working_children.len() == 1 {
                        tr_shared("coord_pill_working_one", &[])
                    } else {
                        tr_shared("coord_pill_working_many", &[("n", &working_children.len().to_string())])
                    };
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(12.))
                            .text_color(theme::accent_text())
                            .child(div().size(px(7.)).rounded_full().bg(theme::accent()))
                            .child(txt)
                            .into_any_element(),
                    )
                } else {
                    None
                };

                let pill_updates_count = snap.updates_count + usize::from(streaming_update_live);
                let updates_pill: Option<String> = if pill_updates_count == 1 {
                    Some(tr_shared("coord_pill_updates_one", &[]))
                } else if pill_updates_count > 1 {
                    Some(tr_shared("coord_pill_updates_many", &[("n", &pill_updates_count.to_string())]))
                } else {
                    None
                };

                let stat: Option<(IconName, String)> = if show_all {
                    Some((IconName::Eye, tr_shared("coord_pill_all_visible", &[])))
                } else if snap.hidden_count > 0 && !only_notices {
                    let msg = if snap.hidden_count == 1 {
                        tr_shared("coord_pill_messages_one", &[])
                    } else {
                        tr_shared("coord_pill_messages_many", &[("n", &snap.hidden_count.to_string())])
                    };
                    Some((IconName::EyeOff, msg))
                } else {
                    None
                };

                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(super::grouping::glyph(15., theme::text()))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(primary_label))
                    .children(signal)
                    .when_some(updates_pill, |el, label| {
                        el.child(div().w(px(1.)).h(px(12.)).bg(theme::border_strong()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(12.))
                                    .text_color(theme::accent_text())
                                    .child(chrome::small_icon(IconName::Sparkles, 12.5, theme::accent_text()))
                                    .child(label),
                            )
                    })
                    .when_some(stat, |el, (icon, label)| {
                        el.child(div().w(px(1.)).h(px(12.)).bg(theme::border_strong()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(12.))
                                    .text_color(theme::muted())
                                    .child(chrome::small_icon(icon, 13., theme::muted()))
                                    .child(label),
                            )
                    })
                    .child(chrome::small_icon(IconName::ChevronUp, 13., theme::muted()))
            };

            let pill = floating_pill("coord-float-pill", border, cx)
                .pl(px(11.))
                .pr(px(12.))
                .child(pill_inner)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if occluded {
                        this.minimize_ext_float();
                    }
                    this.coord_float.open = true;
                    if let Some(target_child) = &alert_target {
                        this.coord_float.tab = CoordTab::Child(target_child.clone());
                    } else if !this.coord_float.tab_touched && has_updates {
                        this.coord_float.tab = CoordTab::Updates;
                    } else if !this.coord_float.tab_touched && only_notices {
                        this.coord_float.tab = CoordTab::Notices;
                    }
                    this.coord_float.reset_scroll();
                    cx.notify();
                }));

            let wrapped = div()
                .absolute()
                .left(px(left))
                .bottom(px(BOTTOM_BASE))
                .child(super::popup::anchor(div().child(floating_material(pill, 15.)), crate::tour::anchors::COORD_FLOAT));
            return Some(wrapped.into_any_element());
        }

        // Painel expandido: substitui a pílula e abre para cima com largura confortável.
        if let CoordTab::Child(name) = &self.coord_float.tab
            && !snap.children.iter().any(|c| &c.name == name)
        {
            self.coord_float.tab = CoordTab::All;
        }
        if let Some(sel_id) = &self.coord_float.selected_update_id
            && !snap.updates.iter().any(|u| &u.id == sel_id)
        {
            self.coord_float.selected_update_id = None;
        }
        let active_tab = self.coord_float.tab.clone();
        let selected_child = match &active_tab {
            CoordTab::Child(name) => snap.children.iter().find(|c| &c.name == name),
            _ => None,
        };
        let targets_by_name: HashMap<&str, Target> = snap
            .children
            .iter()
            .filter_map(|c| c.target.as_ref().map(|t| (c.name.as_str(), t.clone())))
            .collect();

        let preview_text = &self.chat.preview.text;
        let streaming_internal = active_tab == CoordTab::All
            && self.preview_hidden_by_coord()
            && !preview_text.trim().is_empty()
            && !is_update_coord_reply(preview_text)
            && !needs_coord_prefix_buffer(preview_text);
        let streaming_body = streaming_internal
            .then(|| strip_internal_coord_prefix(preview_text).unwrap_or(preview_text).to_owned());

        let streaming_update = active_tab == CoordTab::Updates
            && self.preview_hidden_by_coord()
            && is_update_coord_reply(preview_text);
        let streaming_update_body = streaming_update
            .then(|| strip_update_coord_prefix(preview_text).unwrap_or("").to_owned());

        let header_meta = if show_all {
            Some(tr_shared("coord_pill_all_visible", &[]))
        } else if snap.hidden_count == 1 {
            Some(tr_shared("coord_panel_hidden_one", &[]))
        } else if snap.hidden_count > 1 {
            Some(tr_shared("coord_panel_hidden_many", &[("n", &snap.hidden_count.to_string())]))
        } else {
            None
        };

        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(10.))
            .pt(px(10.))
            .pb(px(6.))
            .child(super::grouping::glyph(16., theme::text()))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("coord_panel_title", &[])))
            .child(div().flex_1())
            .children(header_meta.map(|meta| div().text_size(px(12.)).text_color(theme::muted()).child(meta)))
            .child(
                div()
                    .id("coord-panel-close")
                    .size(px(28.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|h| h.bg(theme::hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.coord_float.open = false;
                        cx.notify();
                    }))
                    .child(chrome::small_icon(IconName::Close, 15., theme::muted())),
            );

        let count_pill = |n: usize, active: bool| -> Option<AnyElement> {
            if n == 0 {
                return None;
            }
            Some(
                div()
                    .px(px(5.))
                    .py(px(0.5))
                    .rounded_full()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if active { theme::accent_dim() } else { theme::hover() })
                    .text_color(if active { theme::accent_text() } else { theme::muted() })
                    .child(n.to_string())
                    .into_any_element(),
            )
        };

        // Abas sublinhadas (Proposta B): Atualizações | Recados | Avisos | Todas | <filhas>
        let updates_selected = active_tab == CoordTab::Updates;
        let notices_selected = active_tab == CoordTab::Notices;
        let tab = |id: &'static str, target: CoordTab, label: String, count: usize| {
            let selected = active_tab == target;
            div()
                .id(id)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .pt(px(8.))
                .pb(px(9.))
                .border_b_2()
                .cursor_pointer()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .when(selected, |el| el.border_color(theme::accent()).text_color(theme::text()))
                .when(!selected, |el| {
                    el.border_color(gpui::transparent_black())
                        .text_color(theme::muted())
                        .hover(|h| h.text_color(theme::text()).bg(theme::hover()))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.coord_float.tab = target.clone();
                    this.coord_float.tab_touched = true;
                    this.coord_float.reset_scroll();
                    cx.notify();
                }))
                .child(label)
                .children(count_pill(count, selected))
        };

        let tabs = div()
            .id("coord-panel-tabs")
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .overflow_x_scroll()
            .child(
                div()
                    .id("coord-tab-updates")
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(9.))
                    .pt(px(8.))
                    .pb(px(9.))
                    .border_b_2()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(updates_selected, |el| el.border_color(theme::accent()).text_color(theme::text()))
                    .when(!updates_selected, |el| {
                        el.border_color(gpui::transparent_black())
                            .text_color(theme::muted())
                            .hover(|h| h.text_color(theme::text()).bg(theme::hover()))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.coord_float.tab = CoordTab::Updates;
                        this.coord_float.tab_touched = true;
                        this.coord_float.reset_scroll();
                        cx.notify();
                    }))
                    .child(chrome::small_icon(
                        IconName::Sparkles,
                        12.5,
                        if updates_selected { theme::accent_text() } else { theme::muted() },
                    ))
                    .child(tr_shared("coord_panel_tab_updates", &[]))
                    .children(count_pill(snap.updates_count, updates_selected)),
            )
            .child(tab("coord-tab-messages", CoordTab::Messages, tr_shared("coord_panel_tab_messages", &[]), snap.direct_count))
            .child(tab("coord-tab-notices", CoordTab::Notices, tr_shared("coord_panel_tab_notices", &[]), snap.notices_count))
            .child(tab("coord-tab-all", CoordTab::All, tr_shared("coord_panel_tab_all", &[]), 0))
            .children(snap.children.iter().enumerate().map(|(i, child)| {
                let is_active = matches!(&active_tab, CoordTab::Child(n) if n == &child.name);
                let name = child.name.clone();
                let dot = child_dot_color(child);
                div()
                    .id(SharedString::from(format!("coord-tab-{i}")))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(9.))
                    .pt(px(8.))
                    .pb(px(9.))
                    .border_b_2()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(is_active, |el| el.border_color(theme::accent()).text_color(theme::text()))
                    .when(!is_active, |el| {
                        el.border_color(gpui::transparent_black())
                            .text_color(theme::muted())
                            .hover(|h| h.text_color(theme::text()).bg(theme::hover()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.coord_float.tab = CoordTab::Child(name.clone());
                        this.coord_float.tab_touched = true;
                        this.coord_float.reset_scroll();
                        cx.notify();
                    }))
                    .child(div().size(px(7.)).rounded_full().bg(dot))
                    .child(div().max_w(px(220.)).truncate().child(child.name.clone()))
            }));

        // Corpo principal: aba Atualizações (boletins em Markdown) ou Feed bilateral (Recados / Todas / Filha).
        let body: AnyElement = if active_tab == CoordTab::Updates {
            let selected_idx = self
                .coord_float
                .selected_update_id
                .as_deref()
                .and_then(|id| snap.updates.iter().position(|u| u.id == id))
                .unwrap_or(0);
            let md_style = theme::conversation_markdown(cx);
            let chips = if snap.updates.len() > 1 {
                Some(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .pb(px(10.))
                        .children(snap.updates.iter().enumerate().map(|(idx, entry)| {
                            let active = idx == selected_idx;
                            let entry_id = entry.id.clone();
                            div()
                                .id(SharedString::from(format!("coord-upd-chip-{idx}")))
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .border_1()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                .when(active, |el| {
                                    el.border_color(theme::accent())
                                        .bg(theme::accent_dim())
                                        .text_color(theme::text())
                                })
                                .when(!active, |el| {
                                    el.border_color(theme::border())
                                        .text_color(theme::muted())
                                        .hover(|h| h.text_color(theme::text()).bg(theme::hover()))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.coord_float.selected_update_id = if idx == 0 { None } else { Some(entry_id.clone()) };
                                    this.coord_float.reset_scroll();
                                    cx.notify();
                                }))
                                .child(entry.chip.clone())
                        })),
                )
            } else {
                None
            };

            div()
                .id("coord-panel-updates")
                .track_scroll(&self.coord_float.scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(18.))
                .py(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(streaming_update_body.map(|body| {
                    div()
                        .p(px(12.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(theme::accent().alpha(0.35))
                        .bg(theme::accent_dim().alpha(0.35))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::accent_text())
                                .child(chrome::small_icon(IconName::Sparkles, 12.5, theme::accent_text()))
                                .child(tr_shared("coord_panel_streaming_update", &[])),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .text_color(theme::text())
                                .child(truncate_body(&body, 1600)),
                        )
                }))
                .children(chips)
                .when_some(snap.updates.get(selected_idx), |el, entry| {
                    el.children(entry.ts.as_ref().map(|clock| {
                        div()
                            .font_family(theme::CODE_MONO)
                            .text_size(px(11.))
                            .text_color(theme::muted())
                            .child(clock.clone())
                    }))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(theme::text())
                            .child(
                                gpui_kit::base::TextView::markdown(
                                    SharedString::from(format!("coord-upd-md-{selected_idx}-{}", entry.text.len())),
                                    entry.text.clone(),
                                )
                                .selectable(true)
                                .scrollable(false)
                                .on_link_click(super::open_web_link)
                                .style(md_style),
                            ),
                    )
                })
                .when(snap.updates.is_empty() && !streaming_update, |el| {
                    el.child(
                        div()
                            .py(px(40.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(chrome::small_icon(IconName::Sparkles, 20., theme::muted()))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme::muted())
                                    .child(tr_shared("coord_panel_updates_empty", &[])),
                            ),
                    )
                })
                .into_any_element()
        } else {
            let mut visible_items: Vec<&FeedItem> = snap
                .items
                .iter()
                .filter(|item| match &active_tab {
                    CoordTab::All => true,
                    CoordTab::Messages => item.kind == FeedKind::DirectFromChild,
                    CoordTab::Notices => item.kind == FeedKind::Notice,
                    CoordTab::Child(name) => item.child.as_deref() == Some(name.as_str()),
                    CoordTab::Updates => false,
                })
                .collect();
            // Os avisos se acumulam às dezenas: o mais recente vem primeiro, como nos boletins.
            if notices_selected { visible_items.reverse(); }

            // Barra de estado abaixo das abas + link "Abrir sessão ↗".
            let (sub_dot, sub_text, open_target): (Hsla, String, Option<Target>) = if let Some(child) = selected_child {
                (child_dot_color(child), child_state_label(child), child.target.clone())
            } else if active_tab == CoordTab::Messages {
                (theme::accent(), tr_shared("coord_panel_status_messages_only", &[]), None)
            } else if notices_selected {
                (theme::accent(), tr_shared("coord_panel_status_notices", &[]), None)
            } else if live_count == 0 {
                (theme::faint(), tr_shared("coord_panel_status_closed_all", &[]), None)
            } else if let Some(err_c) = error_child {
                (theme::danger_text(), tr_shared("coord_panel_status_child_error", &[("name", &err_c.name)]), err_c.target.clone())
            } else if let Some(ask_c) = question_child {
                (theme::warning_text(), tr_shared("coord_panel_status_child_question", &[("name", &ask_c.name)]), ask_c.target.clone())
            } else if let Some(work_c) = working_children.first() {
                let txt = if working_children.len() == 1 {
                    tr_shared("coord_panel_status_child_working", &[("name", &work_c.name)])
                } else {
                    tr_shared("coord_pill_working_many", &[("n", &working_children.len().to_string())])
                };
                (theme::accent(), txt, None)
            } else {
                let txt = if live_count == 1 {
                    tr_shared("coord_panel_status_ready_one", &[])
                } else {
                    tr_shared("coord_panel_status_ready_many", &[("n", &live_count.to_string())])
                };
                (theme::success_text(), txt, None)
            };

            let subhead = div()
                .flex()
                .items_center()
                .gap(px(7.))
                .min_h(px(36.))
                .px(px(15.))
                .py(px(7.))
                .border_b_1()
                .border_color(theme::border())
                .bg(theme::inset().alpha(0.35))
                .child(div().size(px(7.)).rounded_full().bg(sub_dot))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(sub_text))
                .children(open_target.map(|target| {
                    div()
                        .id("coord-open-child")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(5.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent_text())
                        .hover(|h| h.bg(theme::hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.coord_float.open = false;
                            this.open_target(&target, window, cx);
                        }))
                        .child(tr_shared("coord_panel_open_session", &[]))
                        .child(chrome::small_icon(IconName::ExternalLink, 12., theme::accent_text()))
                }));

            let total_rows = visible_items.len() + usize::from(streaming_body.is_some());
            let role_coord = tr_shared("coord_panel_role_coordinator", &[]);
            let badge_direct = tr_shared("coord_panel_badge_direct", &[]);
            let badge_return = tr_shared("coord_panel_badge_return", &[]);
            let empty_msg = if active_tab == CoordTab::Messages {
                tr_shared("coord_panel_messages_empty", &[])
            } else if notices_selected {
                tr_shared("coord_panel_notices_empty", &[])
            } else {
                tr_shared("coord_panel_empty", &[])
            };

            let feed = div()
                .id("coord-panel-feed")
                .track_scroll(&self.coord_float.scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(16.))
                .pt(px(9.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .when(total_rows == 0, |el| {
                    el.child(
                        div()
                            .py(px(36.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(7.))
                            .child(chrome::small_icon(IconName::MessageSquare, 20., theme::muted()))
                            .child(div().text_size(px(13.)).text_color(theme::muted()).child(empty_msg)),
                    )
                })
                .children(visible_items.into_iter().enumerate().map(|(idx, item)| {
                    let is_last = idx + 1 == total_rows;
                    let long = !item.id.is_empty() && item.text.trim().chars().nth(FEED_BODY_MAX_CHARS).is_some();
                    let opened = long && self.coord_float.opened.contains(&item.id);
                    let (sym_icon, sym_fg, sym_bg, sym_border) = match item.kind {
                        FeedKind::ToChild(OutboundKind::NewSession) => {
                            (IconName::Plus, theme::accent_text(), Some(theme::accent_dim()), None)
                        }
                        FeedKind::ToChild(OutboundKind::Send) => {
                            (IconName::ArrowRight, theme::accent_text(), Some(theme::accent_dim()), None)
                        }
                        FeedKind::ToChild(OutboundKind::Answer) => {
                            (IconName::MessageSquare, theme::accent_text(), Some(theme::accent_dim()), None)
                        }
                        FeedKind::DirectFromChild => match item.alert {
                            Some(AlertKind::Question) => {
                                (IconName::CircleQuestionMark, theme::warning_text(), Some(theme::warning().alpha(0.16)), None)
                            }
                            Some(AlertKind::Error) => {
                                (IconName::TriangleAlert, theme::danger_text(), Some(theme::danger().alpha(0.16)), None)
                            }
                            None => (IconName::MessageSquare, theme::accent_text(), Some(theme::accent_dim()), None),
                        },
                        FeedKind::FromChild => match item.alert {
                            Some(AlertKind::Question) => {
                                (IconName::CircleQuestionMark, theme::warning_text(), Some(theme::warning().alpha(0.16)), None)
                            }
                            Some(AlertKind::Error) => {
                                (IconName::TriangleAlert, theme::danger_text(), Some(theme::danger().alpha(0.16)), None)
                            }
                            None => (IconName::ArrowLeft, theme::success_text(), Some(theme::success().alpha(0.14)), None),
                        },
                        FeedKind::Internal => (IconName::FileText, theme::muted(), None, Some(theme::border_strong())),
                        FeedKind::Notice => (IconName::Bell, theme::muted(), None, Some(theme::border_strong())),
                    };

                    let sym = div()
                        .size(px(21.))
                        .flex_shrink_0()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(sym_bg, |el, bg| el.bg(bg))
                        .when_some(sym_border, |el, border| el.border_1().border_color(border))
                        .child(chrome::small_icon(sym_icon, 12., sym_fg));

                    let child_el = |child_name: &str, row_idx: usize| -> AnyElement {
                        if let Some(target) = targets_by_name.get(child_name).cloned() {
                            div()
                                .id(SharedString::from(format!("coord-entry-jump-{row_idx}")))
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .px(px(2.))
                                .rounded(px(3.))
                                .cursor_pointer()
                                .text_color(theme::accent_text())
                                .hover(|h| h.bg(theme::hover()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.coord_float.open = false;
                                    this.open_target(&target, window, cx);
                                }))
                                .child(child_name.to_owned())
                                .child(chrome::small_icon(IconName::ExternalLink, 11., theme::accent_text()))
                                .into_any_element()
                        } else {
                            div().text_color(theme::text()).child(child_name.to_owned()).into_any_element()
                        }
                    };

                    let kind_badge = |label: String, fg: Hsla, bg: Hsla| -> AnyElement {
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(bg)
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(label)
                            .into_any_element()
                    };

                    let by_left: AnyElement = match item.kind {
                        FeedKind::Internal => div()
                            .text_color(theme::text())
                            .child(tr_shared("coord_panel_dir_internal", &[]))
                            .into_any_element(),
                        FeedKind::Notice => div()
                            .text_color(theme::text())
                            .child(item.source.clone().unwrap_or_default())
                            .into_any_element(),
                        FeedKind::FromChild => div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(child_el(item.child.as_deref().unwrap_or(""), idx))
                            .child(chrome::small_icon(IconName::ArrowRight, 11.5, theme::muted()))
                            .child(div().text_color(theme::text()).child(role_coord.clone()))
                            .child(kind_badge(badge_return.clone(), theme::success_text(), theme::success().alpha(0.14)))
                            .into_any_element(),
                        FeedKind::DirectFromChild => div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(child_el(item.child.as_deref().unwrap_or(""), idx))
                            .child(chrome::small_icon(IconName::ArrowRight, 11.5, theme::muted()))
                            .child(div().text_color(theme::text()).child(role_coord.clone()))
                            .child(kind_badge(badge_direct.clone(), theme::accent_text(), theme::accent_dim()))
                            .into_any_element(),
                        FeedKind::ToChild(_) => div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().text_color(theme::text()).child(role_coord.clone()))
                            .child(chrome::small_icon(IconName::ArrowRight, 11.5, theme::muted()))
                            .child(child_el(item.child.as_deref().unwrap_or(""), idx))
                            .into_any_element(),
                    };

                    let is_note = item.kind == FeedKind::Internal;
                    div()
                        .flex()
                        .items_stretch()
                        .gap(px(10.))
                        .pt(px(8.))
                        .child(
                            div()
                                .w(px(21.))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(sym)
                                .when(!is_last, |el| {
                                    el.child(
                                        div()
                                            .flex_1()
                                            .w(px(1.))
                                            .min_h(px(16.))
                                            .mt(px(4.))
                                            .bg(theme::border_strong()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pb(px(10.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .min_h(px(21.))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(by_left)
                                        .child(div().flex_1())
                                        .children(item.ts.as_ref().map(|t| {
                                            div()
                                                .font_family(theme::CODE_MONO)
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::NORMAL)
                                                .text_color(theme::muted())
                                                .child(t.clone())
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(19.5))
                                        .text_color(if is_note { theme::muted() } else { theme::text() })
                                        .child(if opened { item.text.trim().to_owned() } else { truncate_body(&item.text, FEED_BODY_MAX_CHARS) }),
                                )
                                .when(long, |el| {
                                    let id = item.id.clone();
                                    el.child(div().flex().child(super::more_button(("coord-feed-more", idx), opened).on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.coord_float.opened.remove(&id) { this.coord_float.opened.insert(id.clone()); }
                                        cx.notify();
                                    }))))
                                }),
                        )
                }))
                .children(streaming_body.map(|body| {
                    div()
                        .relative()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .pt(px(9.))
                        .pb(px(5.))
                        .child(
                            div()
                                .size(px(21.))
                                .flex_shrink_0()
                                .rounded_full()
                                .border_1()
                                .border_color(theme::border_strong())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(chrome::small_icon(IconName::FileText, 12., theme::muted())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .min_h(px(21.))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .child(tr_shared("coord_panel_streaming", &[])),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_size(px(13.))
                                        .line_height(px(19.))
                                        .text_color(theme::muted())
                                        .when(!body.is_empty(), |el| el.child(truncate_body(&body, 360)))
                                        .child(div().w(px(2.)).h(px(13.)).bg(theme::accent())),
                                ),
                        )
                }));

            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(subhead)
                .child(feed)
                .into_any_element()
        };

        // Rodapé (.switchrow): linha inteira clicável com interruptor estilo pílula.
        let toggle_key = session_target.clone();
        let footer = div()
            .id("coord-toggle-show-all")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(16.))
            .py(px(11.))
            .border_t_1()
            .border_color(theme::border())
            .cursor_pointer()
            .hover(|h| h.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.coord_float.show_all.contains(&toggle_key) {
                    this.coord_float.show_all.remove(&toggle_key);
                } else {
                    this.coord_float.show_all.insert(toggle_key.clone());
                }
                this.sync_rows(cx);
                cx.notify();
            }))
            .child(div().text_size(px(13.)).text_color(theme::text()).child(tr_shared("coord_panel_show_all_in_chat", &[])))
            .child(
                div()
                    .w(px(31.))
                    .h(px(18.))
                    .rounded(px(11.))
                    .p(px(3.))
                    .flex()
                    .items_center()
                    .when(show_all, |el| el.bg(theme::accent()).justify_end())
                    .when(!show_all, |el| el.bg(theme::border_strong()).justify_start())
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_full()
                            .bg(if show_all { theme::on_accent() } else { theme::text() }),
                    ),
            );

        let size = [panel_w, panel_h];
        let handles = [("coord-resize-top", false, true), ("coord-resize-right", true, false), ("coord-resize-corner", true, true)]
            .map(|(id, wide, tall)| self.coord_resize_handle(id, wide, tall, size, panel_max, cx));
        let panel = div()
            .relative()
            .w(px(panel_w))
            .h(px(panel_h))
            .rounded(px(12.))
            .border_1()
            .border_color(theme::glass_border())
            .bg(theme::raised())
            .occlude()
            .shadow(theme::popover_shadow())
            .overflow_hidden()
            .font_family(theme::ui_font())
            .text_color(theme::text())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tabs)
            .child(body)
            .child(footer)
            .children(handles);

        // Clique fora do painel recolhe de volta para a pílula.
        let overlay = div()
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.coord_float.open = false;
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .bottom(px(panel_bottom))
                    .child(super::popup::anchor(panel, crate::tour::anchors::COORD_FLOAT)),
            )
            .when(self.coord_float.resize.is_some(), |el| el.child(self.coord_resize_watch(cx)));

        Some(overlay.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatEvent, asked_by_parent, notice_source, solve_panel_geometry};

    #[::core::prelude::v1::test]
    fn only_a_turn_the_coordinator_asked_for_stays_quiet() {
        let said = |kind: &str, text: &str| ChatEvent { kind: kind.into(), text: Some(text.into()), ..Default::default() };
        let after = |texts: &[&str]| {
            let events: Vec<ChatEvent> = texts.iter().map(|text| said("user_msg", text)).collect();
            asked_by_parent(&events, "mae", Some("casa"))
        };
        assert!(after(&["[de: casa::mae] roda o build"]));
        assert!(!after(&["[de: trabalho::mae] roda o build"]), "mesmo nome noutra máquina");
        let nested = |reply: &str| asked_by_parent(&[said("user_msg", "[de: mae] faz"), said("assistant_msg", reply),
            said("user_msg", "[de: neta] [filha-recado] terminei")], "mae", None);
        assert!(!nested("pronto, está feito"), "o pedido já tinha resposta final");
        assert!(nested("[coord-interno] esperando a neta"));
        assert!(after(&["roda o build", "[de: mae] roda o build"]));
        assert!(after(&["Você é filha ligada de 'mae': roda o build"]));
        assert!(after(&["[de: mae] faz", "[de: neta] [filha] pronto", hangar_api::auto_continue::TRANSIENT]));
        assert!(!after(&["[de: mae] faz", "roda o build e me avisa"]));
        assert!(!after(&["[de: mae] faz", "<hangar-ref kind=\"quote\">x</hangar-ref> corrige isso"]));
        assert!(!after(&["[de: mae] faz", "[de: irma] ajusta o contrato"]));
        assert!(!after(&[]));
    }

    #[::core::prelude::v1::test]
    fn geometry_respects_rail_jump_center_and_plugin_collision() {
        let g = solve_panel_geometry(1200., 800., false, false, 0., None);
        assert_eq!((g.left, g.bottom, g.w, g.h, g.occluded), (16., 10., 860., 580., false));

        // Janela estreita encolhe o painel sem estourar a margem direita.
        assert_eq!(solve_panel_geometry(600., 800., false, false, 0., None).w, 600. - 16. - 16.);

        let g = solve_panel_geometry(1200., 800., true, true, 0., None);
        assert_eq!((g.left, g.bottom), (54., 56.));

        // Plugin alto numa janela baixa: sinaliza oclusão para oferecer "Minimizar plugin e abrir".
        assert!(solve_panel_geometry(900., 728., false, true, 520., None).occluded);

        // Plugin moderado: recalcula o espaço disponível, com a folga, sem oclusão.
        let g = solve_panel_geometry(900., 728., false, true, 200., None);
        assert!(!g.occluded);
        assert_eq!(g.h, 728. - 56. - (12. + 200. + 8.));
    }

    #[::core::prelude::v1::test]
    fn chosen_size_is_kept_and_only_the_window_limits_it() {
        let size = |w, h, wanted| { let g = solve_panel_geometry(w, h, false, false, 0., Some(wanted)); (g.w, g.h) };
        assert_eq!(size(1600., 1000., [1200., 900.]), (1200., 900.), "passa do tamanho padrão");
        assert_eq!(size(1600., 1000., [420., 240.]), (420., 240.));
        assert_eq!(size(800., 500., [1200., 900.]), (800. - 32., 500. - 22.), "a janela menor encolhe");
        assert_eq!(size(1600., 1000., [10., 10.]), (300., 160.));
        assert_eq!(size(1600., 1000., [f32::NAN, 400.]), (860., 580.), "valor estragado cai no padrão");
    }

    #[::core::prelude::v1::test]
    fn notice_names_who_sent_it() {
        assert!(notice_source("plugin pmedico").contains("pmedico"));
        assert!(notice_source("vigia PM-1").contains("PM-1"));
        assert_eq!(notice_source("parada"), "Hangar · parada");
    }
}
