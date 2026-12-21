//! Pílula flutuante e painel de coordenação no canto inferior esquerdo da conversa (Beta "Nova coordenação").
//! Segue o mockup aprovado: pílula 30 px / raio 15 px a 16 px da esquerda (54 px com MessageRail) e 10 px do fundo,
//! expandindo para cima até 420×480 px com abas sublinhadas, barra de estado com "Abrir sessão", linha do tempo
//! bilateral conectada por ícones circulares e interruptor "Mostrar tudo na conversa" por sessão.
use super::*;
use super::sidebar::Target;
use crate::conversation::{is_internal_coord_reply, needs_coord_prefix_buffer, strip_internal_coord_prefix};

const LEFT_PLAIN: f32 = 16.;
const LEFT_WITH_RAIL: f32 = 54.;
const BOTTOM_BASE: f32 = 10.;
const JUMP_RESERVE: f32 = 46.;
const PANEL_MAX_W: f32 = 420.;
const PANEL_MAX_H: f32 = 480.;
const TOP_MARGIN: f32 = 12.;
const RIGHT_MARGIN: f32 = 16.;
const PLUGIN_GAP: f32 = 8.;
const MIN_COMFORT_PANEL_H: f32 = 220.;

/// Estado local da pílula/painel flutuante de coordenação.
#[derive(Default)]
pub(super) struct CoordinationFloatUi {
    /// Painel expandido (substitui a pílula enquanto aberto).
    pub open: bool,
    /// Aba selecionada: `None` = "Todas", `Some(nome)` = filtrada para aquela filha.
    pub tab: Option<String>,
    /// Sessões em que a pessoa ligou "Mostrar tudo na conversa" (desligado por padrão = filtro ativo).
    pub show_all: HashSet<Target>,
    pub scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutboundKind {
    NewSession,
    Send,
    Answer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedKind {
    FromChild,
    ToChild(OutboundKind),
    Internal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlertKind {
    Question,
    Error,
}

struct FeedItem {
    kind: FeedKind,
    child: Option<String>,
    text: String,
    ts: Option<String>,
    alert: Option<AlertKind>,
}

struct ChildSummary {
    name: String,
    target: Option<Target>,
    state: String,
    has_question: bool,
    has_error: bool,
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
    let raw_child = ["alvo", "nome", "session", "name", "sessao", "child", "filha"]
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

/// Calcula largura e altura máxima do painel respeitando trilho, `jump-latest` e plugin externo.
pub(crate) fn solve_panel_geometry(
    viewport_w: f32,
    viewport_h: f32,
    rail_shown: bool,
    jump_center: bool,
    plugin_overlap_h: f32,
) -> (f32, f32, f32, f32, bool) {
    let left = if rail_shown { LEFT_WITH_RAIL } else { LEFT_PLAIN };
    let bottom = BOTTOM_BASE + if jump_center { JUMP_RESERVE } else { 0. };
    let avail_w = if viewport_w > 0. {
        (viewport_w - left - RIGHT_MARGIN).clamp(240., PANEL_MAX_W)
    } else {
        PANEL_MAX_W
    };
    let top_reserved = TOP_MARGIN + if plugin_overlap_h > 0. { plugin_overlap_h + PLUGIN_GAP } else { 0. };
    let avail_h = if viewport_h > 0. {
        (viewport_h - bottom - top_reserved).max(0.)
    } else {
        PANEL_MAX_H
    };
    let occluded = plugin_overlap_h > 0. && avail_h < MIN_COMFORT_PANEL_H;
    let max_h = avail_h.clamp(160., PANEL_MAX_H);
    (left, bottom, avail_w, max_h, occluded)
}

impl Hangar {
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

    /// Limpa `[coord-interno]` do resumo de última resposta nas vistas de sessão quando o Beta está ligado.
    pub(super) fn clean_session_reply(&self, reply: &str, max_chars: usize) -> String {
        let text = if self.coordination_beta_enabled() {
            strip_internal_coord_prefix(reply).unwrap_or(reply)
        } else {
            reply
        };
        conversation::one_line(text, max_chars)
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

    /// Oculta a prévia ao vivo enquanto começa com `[coord-interno]` ou ainda está nos primeiros chars do prefixo.
    pub(super) fn preview_hidden_by_coord(&self) -> bool {
        if !self.should_filter_child_chatter() {
            return false;
        }
        let text = &self.visible_preview.text;
        is_internal_coord_reply(text) || needs_coord_prefix_buffer(text)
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

    /// Coleta filhas vivas (locais e remotas) e o feed bilateral em duas passadas para não perder
    /// os envios iniciais (`new_session`/`send`) feitos antes do primeiro retorno de filhas encerradas.
    /// Quando `need_items == false` (painel fechado), evita alocar e formatar `FeedItem` a cada quadro.
    fn collect_coordination_data(&self, need_items: bool) -> (Vec<ChildSummary>, Vec<FeedItem>, usize) {
        let Some(selected) = &self.selected else {
            return (Vec::new(), Vec::new(), 0);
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

        // Passada 1 sobre o histórico: descobrir TODAS as filhas (inclusive já encerradas) antes de filtrar envios.
        let mut known_names: HashSet<String> = live_children.keys().cloned().collect();
        for ev in &self.chat.events {
            if ev.kind == "user_msg"
                && let Some(text) = ev.text.as_deref()
                && let Some(peer) = crate::cards::peer_message(text)
                && peer.scope == crate::cards::PeerScope::Peer
                && peer.canal.as_deref() == Some(crate::conversation::COORD_CHILD_CHANNEL)
            {
                known_names.insert(peer.from.to_owned());
            } else if let Some((child, _, OutboundKind::Answer)) = outbound_child_call(ev) {
                known_names.insert(child);
            }
        }

        // Passada 2: montar o feed bilateral em ordem cronológica completa (ou só contar quando o painel está fechado).
        let mut items = Vec::new();
        let mut hidden_count = 0usize;

        for ev in &self.chat.events {
            if ev.kind == "user_msg"
                && let Some(text) = ev.text.as_deref()
                && let Some(peer) = crate::cards::peer_message(text)
                && peer.scope == crate::cards::PeerScope::Peer
                && peer.canal.as_deref() == Some(crate::conversation::COORD_CHILD_CHANNEL)
            {
                hidden_count += 1;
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
                        kind: FeedKind::FromChild,
                        child: Some(sender),
                        text: body.to_owned(),
                        ts: format_clock(ev.ts),
                        alert,
                    });
                }
                continue;
            }
            if ev.kind == "assistant_msg"
                && let Some(text) = ev.text.as_deref()
                && let Some(clean) = strip_internal_coord_prefix(text)
            {
                hidden_count += 1;
                if need_items {
                    items.push(FeedItem {
                        kind: FeedKind::Internal,
                        child: None,
                        text: clean.to_owned(),
                        ts: format_clock(ev.ts),
                        alert: None,
                    });
                }
                continue;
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
                    kind: FeedKind::ToChild(kind),
                    child: Some(child),
                    text,
                    ts: format_clock(ev.ts),
                    alert: None,
                });
            }
        }

        let mut children: Vec<ChildSummary> = live_children.into_values().collect();
        children.sort_by(|a, b| a.name.cmp(&b.name));
        (children, items, hidden_count)
    }

    /// Desenha a pílula flutuante ou o painel expandido de coordenação sobre a área de mensagens.
    pub(super) fn render_coordination_float(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.coordination_beta_enabled() {
            return None;
        }
        let selected = self.selected.as_ref()?.clone();
        let session_target = Target::new(&self.open_server(), &selected.name);
        let (children, items, hidden_count) = self.collect_coordination_data(self.coord_float.open);
        if children.is_empty() && items.is_empty() && hidden_count == 0 {
            self.coord_float.open = false;
            return None;
        }

        let viewport = self.list_state.viewport_bounds().size;
        let rail_shown = self.rail_shown();
        let jump_center = !rail_shown && self.jump_buttons().latest;
        let plugin_overlap = self.ext_float_vertical_overlap(window);
        let (left, panel_bottom, panel_w, panel_h, occluded) = solve_panel_geometry(
            f32::from(viewport.width),
            f32::from(viewport.height),
            rail_shown,
            jump_center,
            plugin_overlap,
        );

        let show_all = self.coord_float.show_all.contains(&session_target);
        let live_count = children.iter().filter(|c| c.target.is_some() && c.state != "dead").count();
        let working_children: Vec<&ChildSummary> = children
            .iter()
            .filter(|c| c.target.is_some() && !matches!(c.state.as_str(), "idle" | "dead" | "awaiting_input") && !c.has_question && !c.has_error)
            .collect();
        let question_child = children.iter().find(|c| c.has_question);
        let question_count = children.iter().filter(|c| c.has_question).count();
        let error_child = children.iter().find(|c| c.has_error);
        let error_count = children.iter().filter(|c| c.has_error).count();

        if !self.coord_float.open {
            let alert_target = error_child
                .or(question_child)
                .map(|c| c.name.clone());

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
                let primary_label = if live_count == 0 {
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

                let stat: Option<(IconName, String)> = if show_all {
                    Some((IconName::Eye, tr_shared("coord_pill_all_visible", &[])))
                } else if hidden_count > 0 {
                    let msg = if hidden_count == 1 {
                        tr_shared("coord_pill_messages_one", &[])
                    } else {
                        tr_shared("coord_pill_messages_many", &[("n", &hidden_count.to_string())])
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
                        this.coord_float.tab = Some(target_child.clone());
                    }
                    cx.notify();
                }));

            let wrapped = div()
                .absolute()
                .left(px(left))
                .bottom(px(BOTTOM_BASE))
                .child(super::popup::anchor(div().child(floating_material(pill, 15.)), crate::tour::anchors::COORD_FLOAT));
            return Some(wrapped.into_any_element());
        }

        // Painel expandido: substitui a pílula e abre para cima.
        if let Some(active_tab) = &self.coord_float.tab
            && !children.iter().any(|c| &c.name == active_tab)
        {
            self.coord_float.tab = None;
        }
        let active_tab = self.coord_float.tab.clone();
        let selected_child = active_tab
            .as_deref()
            .and_then(|name| children.iter().find(|c| c.name == name));
        let targets_by_name: HashMap<&str, Target> = children
            .iter()
            .filter_map(|c| c.target.as_ref().map(|t| (c.name.as_str(), t.clone())))
            .collect();

        let streaming_internal = active_tab.is_none()
            && self.preview_hidden_by_coord()
            && is_internal_coord_reply(&self.chat.preview.text);
        let streaming_body = streaming_internal
            .then(|| strip_internal_coord_prefix(&self.chat.preview.text).unwrap_or("").to_owned());

        let visible_items: Vec<&FeedItem> = items
            .iter()
            .filter(|item| match &active_tab {
                None => true,
                Some(name) => item.child.as_deref() == Some(name.as_str()),
            })
            .collect();

        // Cabeçalho (.phead): ícone de grupo + "Coordenação" + contador sutil à direita + fechar X.
        let header_meta = if show_all {
            Some(tr_shared("coord_pill_all_visible", &[]))
        } else if hidden_count == 1 {
            Some(tr_shared("coord_panel_hidden_one", &[]))
        } else if hidden_count > 1 {
            Some(tr_shared("coord_panel_hidden_many", &[("n", &hidden_count.to_string())]))
        } else {
            None
        };

        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(10.))
            .pt(px(9.))
            .pb(px(5.))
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

        // Abas sublinhadas (.tabs) com rolagem horizontal para >= 4 filhas.
        let all_selected = active_tab.is_none();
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
                    .id("coord-tab-all")
                    .flex_shrink_0()
                    .px(px(9.))
                    .pt(px(8.))
                    .pb(px(9.))
                    .border_b_2()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(all_selected, |el| el.border_color(theme::accent()).text_color(theme::text()))
                    .when(!all_selected, |el| {
                        el.border_color(gpui::transparent_black())
                            .text_color(theme::muted())
                            .hover(|h| h.text_color(theme::text()).bg(theme::hover()))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.coord_float.tab = None;
                        cx.notify();
                    }))
                    .child(tr_shared("coord_panel_tab_all", &[])),
            )
            .children(children.iter().enumerate().map(|(i, child)| {
                let is_active = active_tab.as_deref() == Some(child.name.as_str());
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
                        this.coord_float.tab = Some(name.clone());
                        cx.notify();
                    }))
                    .child(div().size(px(7.)).rounded_full().bg(dot))
                    .child(div().max_w(px(120.)).truncate().child(child.name.clone()))
            }));

        // Barra de estado abaixo das abas (.subhead) + link "Abrir sessão ↗".
        let (sub_dot, sub_text, open_target): (Hsla, String, Option<Target>) = if let Some(child) = selected_child {
            (child_dot_color(child), child_state_label(child), child.target.clone())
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

        // Linha do tempo bilateral (.feed / .entry) com ícones circulares 21px e trilho vertical 1px.
        let total_rows = visible_items.len() + usize::from(streaming_body.is_some());
        let role_coord = tr_shared("coord_panel_role_coordinator", &[]);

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
                        .child(div().text_size(px(13.)).text_color(theme::muted()).child(tr_shared("coord_panel_empty", &[]))),
                )
            })
            .children(visible_items.into_iter().enumerate().map(|(idx, item)| {
                let is_last = idx + 1 == total_rows;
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
                    FeedKind::FromChild => match item.alert {
                        Some(AlertKind::Question) => {
                            (IconName::CircleQuestionMark, theme::warning_text(), Some(theme::warning().alpha(0.16)), None)
                        }
                        Some(AlertKind::Error) => {
                            (IconName::TriangleAlert, theme::danger_text(), Some(theme::danger().alpha(0.16)), None)
                        }
                        None => (IconName::ArrowLeft, theme::text(), Some(theme::border_strong()), None),
                    },
                    FeedKind::Internal => (IconName::FileText, theme::muted(), None, Some(theme::border_strong())),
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

                let by_left: AnyElement = match item.kind {
                    FeedKind::Internal => div()
                        .text_color(theme::text())
                        .child(tr_shared("coord_panel_dir_internal", &[]))
                        .into_any_element(),
                    FeedKind::FromChild => div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(child_el(item.child.as_deref().unwrap_or(""), idx))
                        .child(chrome::small_icon(IconName::ArrowRight, 11.5, theme::muted()))
                        .child(div().text_color(theme::text()).child(role_coord.clone()))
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
                            .gap(px(2.))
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
                                    .line_height(px(19.))
                                    .text_color(if is_note { theme::muted() } else { theme::text() })
                                    .child(conversation::one_line(&item.text, 360)),
                            ),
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
                                    .when(!body.is_empty(), |el| el.child(conversation::one_line(&body, 260)))
                                    .child(div().w(px(2.)).h(px(13.)).bg(theme::accent())),
                            ),
                    )
            }));

        // Rodapé (.switchrow): linha inteira clicável com interruptor estilo pílula 31×18px.
        let toggle_key = session_target.clone();
        let footer = div()
            .id("coord-toggle-show-all")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(16.))
            .py(px(12.))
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

        let panel = div()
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
            .child(subhead)
            .child(feed)
            .child(footer);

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
            );

        Some(overlay.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::solve_panel_geometry;

    #[::core::prelude::v1::test]
    fn geometry_respects_rail_jump_center_and_plugin_collision() {
        let (left, bottom, w, h, occluded) = solve_panel_geometry(1200., 800., false, false, 0.);
        assert_eq!((left, bottom, w, h, occluded), (16., 10., 420., 480., false));

        let (left, bottom, _, _, _) = solve_panel_geometry(1200., 800., true, true, 0.);
        assert_eq!((left, bottom), (54., 56.));

        // Em 728 px com plugin ocupando 520 px, sinaliza oclusão para oferecer "Minimizar plugin e abrir".
        let (_, _, _, _, occluded) = solve_panel_geometry(900., 728., false, true, 520.);
        assert!(occluded);

        // Com plugin moderado (200 px), recalcula espaço disponível com 8 px de folga sem oclusão.
        let (_, _, _, h, occluded) = solve_panel_geometry(900., 728., false, true, 200.);
        assert!(!occluded);
        assert_eq!(h, 728. - 56. - (12. + 200. + 8.));
    }
}
