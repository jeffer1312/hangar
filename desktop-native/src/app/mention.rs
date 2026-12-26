use super::*;
use super::grouping::identity_of;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::input::{Rope, RopeExt};
use hangar_api::assistant::{MAX_MENTIONS, MENTION_LABEL_MAX, SessionMention};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

/// Identidade da menção sob o cursor sem clonar o texto inteiro do compositor.
type TokenSnapshot = (u64, u64, Range<usize>, String);

/// Teto de sessões mostradas ao mesmo tempo no popup `@`.
const SESSION_SUGGEST_MAX: usize = 10;
/// Largura máxima do popover `@` (estilo Raycast/Linear, compacto e ancorado à esquerda).
const POPUP_WIDTH: f32 = 436.;
/// Duração do deslizamento do realce entre linhas (estilo `ui-dm__glow` do affectUI).
const GLIDE_SECS: f32 = 0.14;
/// Duração do pulso de confirmação quando o dono menciona uma sessão já presente na bandeja.
const DUPLICATE_FLASH_SECS: f32 = 0.42;

/// Recuo óptico de uma ponta de pílula (`Pílula Óptica`): ícone/botão concêntrico com a curva.
#[inline]
fn pill_inset_icon(h: f32, size: f32) -> Pixels { px(((h - size) / 2.).max(0.)) }

#[derive(Default)]
struct GlideState {
    active: Option<String>,
    from: Option<(f32, f32)>,
    since: Option<Instant>,
    last_drawn: Option<(f32, f32)>,
}

/// Fundo deslizante da linha selecionada no popup `@`: lê os limites reais de cada linha via `canvas`
/// e interpola posição Y + altura suavemente em 140 ms (`ease-out-quint`), respeitando `reduce_motion`.
#[derive(Default)]
struct HighlightGlide {
    state: RefCell<GlideState>,
    container_top: Rc<Cell<f32>>,
    /// Posição na lista e altura de cada linha, do último desenho.
    rows: Rc<RefCell<HashMap<String, (f32, f32)>>>,
}

/// Guarda o lugar da linha na lista que começa em `top` e diz se ele mudou.
fn note_row(rows: &RefCell<HashMap<String, (f32, f32)>>, key: String, top: f32, y: f32, h: f32) -> bool {
    let y = (y - top).max(0.);
    rows.borrow_mut().insert(key, (y, h)).is_none_or(|old| (old.0 - y).abs() > 0.5 || (old.1 - h).abs() > 0.5)
}

impl HighlightGlide {
    fn reset(&self) {
        *self.state.borrow_mut() = GlideState::default();
        self.rows.borrow_mut().clear();
    }

    fn container_probe(&self) -> AnyElement {
        let top = self.container_top.clone();
        canvas(move |bounds, _, _| top.set(f32::from(bounds.origin.y)), |_, _, _, _| {})
            .absolute().top_0().left_0().size_0().into_any_element()
    }

    fn row_probe(&self, key: String, active: bool) -> AnyElement {
        let (rows, top) = (self.rows.clone(), self.container_top.clone());
        canvas(move |bounds, window, cx| {
            let moved = note_row(&rows, key, top.get(), f32::from(bounds.origin.y), f32::from(bounds.size.height));
            // O destaque deste quadro saiu da medida anterior: a linha dele que mudou de lugar pede outro para ele a alcançar.
            if active && moved { motion::request_frame(window, cx); }
        }, |_, _, _, _| {}).absolute().inset_0().into_any_element()
    }

    /// Resolve `(y, height)` relativos ao contêiner da lista para o `active_key` atual.
    fn resolve(&self, active_key: &str, window: &mut Window, cx: &App) -> Option<(f32, f32)> {
        let (ty, th) = self.rows.borrow().get(active_key).copied()?;
        let mut st = self.state.borrow_mut();
        if st.active.as_deref() != Some(active_key) {
            if !cx.reduce_motion() && let Some(prev) = st.last_drawn {
                st.from = Some(prev);
                st.since = Some(Instant::now());
            } else {
                st.from = None;
                st.since = None;
            }
            st.active = Some(active_key.to_owned());
        }
        let (y, h) = if !cx.reduce_motion() && let (Some((fy, fh)), Some(since)) = (st.from, st.since) {
            let raw = (since.elapsed().as_secs_f32() / GLIDE_SECS).clamp(0., 1.);
            let t = cubic_bezier(0.22, 1., 0.36, 1.)(raw);
            if raw < 1. {
                motion::request_frame(window, cx);
            } else {
                st.from = None;
                st.since = None;
            }
            (fy + (ty - fy) * t, fh + (th - fh) * t)
        } else {
            st.from = None;
            st.since = None;
            (ty, th)
        };
        st.last_drawn = Some((y, h));
        Some((y, h))
    }
}

/// Fundo deslizante pintado atrás das linhas da lista.
fn render_glide_backdrop(y: f32, h: f32) -> Div {
    div().absolute().left_0().right_0().top(px(y)).h(px(h)).rounded(px(8.))
        .bg(theme::hover()).border_1().border_color(theme::border())
        .child(div().absolute().left(px(1.)).top(px(6.)).bottom(px(6.)).w(px(2.5)).rounded_full().bg(theme::accent()))
}

/// Estado do mini-cartão Peek aberto ao clicar numa pílula de menção na conversa.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MentionPeek {
    pub(super) anchor: String,
    pub(super) mention: SessionMention,
    pub(super) fallback_server: Option<String>,
}

/// Uma sessão viva elegível para menção `@` (no Assistente ou numa sessão normal).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SessionCandidate {
    /// Alvo canônico relativo à máquina hospedeira: `nome` (local) ou `server_id::nome` (remota).
    pub(super) target: String,
    pub(super) name: String,
    /// `None` quando mora na máquina hospedeira/dona sem identidade carregada; `Some(server_id)` quando conhecida.
    pub(super) machine: Option<String>,
    /// Chave local da máquina de origem no app (para preservar a origem mesmo antes da identidade carregar).
    pub(super) source_key: Option<String>,
    pub(super) machine_label: String,
    pub(super) state: String,
    pub(super) awaiting_reply: bool,
    pub(super) description: String,
    pub(super) last_activity: f64,
    /// Duas ou mais sessões vivas compartilham o mesmo `name` em máquinas diferentes.
    pub(super) ambiguous: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct MentionSync {
    redraw: bool,
    search: Option<(u64, String)>,
}

/// Um item selecionável no popup `@` unificado das sessões normais.
#[derive(Clone)]
enum SessionPopupItem {
    Model(super::model_mention::Choice),
    Session(SessionCandidate),
    File(String),
}

#[derive(Default)]
pub(super) struct Mention {
    snapshot: Option<TokenSnapshot>,
    range: Option<Range<usize>>,
    query: String,
    pub(super) serial: u64,
    pub(super) task: Option<JoinHandle<()>>,
    result: Option<Result<Vec<String>, Failure>>,
    pick: usize,
    scroll: ScrollHandle,
    glide: HighlightGlide,
    /// Onde cada item escolhível está entre os filhos da lista desenhada, para a rolagem.
    child_ixs: RefCell<Vec<usize>>,
    pub(super) groups: RefCell<Option<(u64, Rc<Vec<super::model_mention::Group>>)>>,
    #[cfg(debug_assertions)]
    pub(super) preview_candidates: Option<Vec<SessionCandidate>>,
}

impl Mention {
    pub(super) fn query(&self) -> &str { &self.query }

    pub(super) fn range(&self) -> Option<Range<usize>> { self.range.clone() }

    pub fn close(&mut self) {
        self.serial += 1;
        self.range = None;
        self.query.clear();
        self.result = None;
        self.glide.reset();
        // A escolha volta ao primeiro item, e ele tem de estar à vista.
        self.scroll.set_offset(Point::default());
        if let Some(task) = self.task.take() { task.abort(); }
    }

    /// Atualiza o estado do popup a partir do token `@...` sob o cursor.
    /// Sem `@` e com o popup fechado, não agenda busca nem pede redesenho.
    fn sync_token(&mut self, connection: u64, selection: u64, token: Option<(Range<usize>, String)>, has_target: bool) -> MentionSync {
        let was_open = self.range.is_some();
        let Some((range, query)) = token else {
            self.snapshot = None;
            if was_open {
                self.close();
                self.pick = 0;
                return MentionSync { redraw: true, search: None };
            }
            return MentionSync { redraw: false, search: None };
        };
        let next = (connection, selection, range.clone(), query);
        if self.snapshot.as_ref() == Some(&next) {
            return MentionSync { redraw: false, search: None };
        }
        self.close();
        let query = next.3.clone();
        self.snapshot = Some(next);
        self.pick = 0;
        if !has_target {
            return MentionSync { redraw: was_open, search: None };
        }
        self.range = Some(range);
        self.query = query.clone();
        let search = (!query.is_empty()).then_some((self.serial, query));
        MentionSync { redraw: true, search }
    }
}

impl Drop for Mention {
    fn drop(&mut self) { self.close(); }
}

/// Estado do `@` exclusivo do compositor do Assistente (só sessões vivas + bandeja de chips).
#[derive(Default)]
pub(super) struct AssistantMention {
    snapshot: Option<(Range<usize>, String)>,
    range: Option<Range<usize>>,
    query: String,
    pick: usize,
    scroll: ScrollHandle,
    glide: HighlightGlide,
    /// Pulso breve quando o dono escolhe uma sessão que já está na bandeja (estilo affectUI Tag Input).
    duplicate_flash: Option<(String, Instant)>,
    pub(super) chosen: Vec<SessionMention>,
    /// Chave local da máquina de origem por token, para recalcular o alvo se a dona mudar antes da identidade carregar.
    pub(super) source_keys: HashMap<String, String>,
    /// Tokens cuja máquina de origem não pôde ser resolvida após troca da dona; impedem envio ambíguo.
    pub(super) unresolved: HashSet<String>,
    #[cfg(debug_assertions)]
    pub(super) preview_candidates: Option<Vec<SessionCandidate>>,
}

impl AssistantMention {
    pub(super) fn close(&mut self) {
        self.range = None;
        self.query.clear();
        self.pick = 0;
        self.glide.reset();
        // A escolha volta ao primeiro item, e ele tem de estar à vista.
        self.scroll.set_offset(Point::default());
    }

    fn prune_tracking(&mut self) {
        let alive: HashSet<&str> = self.chosen.iter().map(|m| m.token.as_str()).collect();
        self.source_keys.retain(|tok, _| alive.contains(tok.as_str()));
        self.unresolved.retain(|tok| alive.contains(tok.as_str()));
    }

    /// Ao trocar a máquina dona do Assistente, preserva os chips do rascunho e recalcula `target` relativo à nova dona.
    /// Se a máquina de origem for outra e a identidade dela estiver indisponível, marca o token em `unresolved`
    /// para impedir que o envio aponte para uma sessão homônima na nova dona.
    pub(super) fn retarget_for_owner(&mut self, old_owner_key: Option<&str>, new_owner_key: Option<&str>, ids: &HashMap<String, String>) {
        self.snapshot = None;
        self.duplicate_flash = None;
        self.close();
        let new_owner_id = new_owner_key.and_then(|k| identity_of(k, ids));
        self.unresolved.clear();
        for m in &mut self.chosen {
            let source_key = self.source_keys.get(&m.token).map(String::as_str).or(old_owner_key);
            if source_key.is_some() && source_key == new_owner_key {
                m.target = m.name.clone();
                if let Some(id) = new_owner_id {
                    m.machine = Some(id.to_owned());
                }
                continue;
            }
            let machine_id = m.machine.as_deref().filter(|s| !s.is_empty())
                .or_else(|| source_key.and_then(|k| identity_of(k, ids)))
                .map(str::to_owned);
            match (machine_id, new_owner_id) {
                (Some(mid), Some(new_id)) if mid == new_id => {
                    m.target = m.name.clone();
                    m.machine = Some(mid);
                }
                (Some(mid), _) => {
                    m.target = format!("{mid}::{}", m.name);
                    m.machine = Some(mid);
                }
                (None, _) => {
                    // Sem identidade da máquina de origem após troca da dona: não rebaixa para nome nu.
                    self.unresolved.insert(m.token.clone());
                }
            }
        }
    }

    fn sync_token(&mut self, token: Option<(Range<usize>, String)>) -> bool {
        let was_open = self.range.is_some();
        let Some((range, query)) = token else {
            self.snapshot = None;
            if was_open { self.close(); return true; }
            return false;
        };
        let next = (range.clone(), query.clone());
        if self.snapshot.as_ref() == Some(&next) { return false; }
        self.snapshot = Some(next);
        self.range = Some(range);
        self.query = query;
        self.pick = 0;
        self.scroll.set_offset(Point::default());
        true
    }
}

/// Extrai `@consulta` sob o cursor diretamente do `Rope` sem clonar o texto inteiro quando não há `@` na linha.
fn mention_query_in_rope(rope: &Rope, selected: &Range<usize>) -> Option<(Range<usize>, String)> {
    if !selected.is_empty() || selected.end == 0 || selected.end > rope.len() {
        return None;
    }
    let point = rope.offset_to_point(selected.end);
    let line_start = rope.line_start_offset(point.row);
    let line = rope.slice_line(point.row);
    let before = line.slice(..point.column.min(line.len()));
    if !before.chunks().any(|chunk| chunk.contains('@')) {
        return None;
    }
    let before_text = before.to_string();
    let (range, query) = composer::mention_query(&before_text, before_text.len())?;
    Some(((line_start + range.start)..(line_start + range.end), query.to_owned()))
}

/// Normaliza caixa e acentos mais comuns do português para busca tolerante.
pub(super) fn fold_text(value: &str) -> String {
    value.chars().map(|c| match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        other => other,
    }).collect()
}

/// Marca `ambiguous = true` nos candidatos cujo nome aparece em mais de uma máquina.
pub(super) fn mark_ambiguous(candidates: &mut [SessionCandidate]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for c in candidates.iter() { *counts.entry(c.name.to_lowercase()).or_default() += 1; }
    for c in candidates.iter_mut() { c.ambiguous = counts.get(&c.name.to_lowercase()).copied().unwrap_or(0) > 1; }
}

/// Filtra e ordena candidatos: prefixo do nome → substring no nome → target/máquina → descrição;
/// desempate por atividade mais recente.
fn filter_session_candidates(mut candidates: Vec<SessionCandidate>, query: &str, limit: usize) -> Vec<SessionCandidate> {
    mark_ambiguous(&mut candidates);
    let needle = fold_text(query.trim());
    let mut scored: Vec<(u8, SessionCandidate)> = candidates.into_iter().filter_map(|c| {
        if needle.is_empty() { return Some((0, c)); }
        let name = fold_text(&c.name);
        let target = fold_text(&c.target);
        let machine = fold_text(&c.machine_label);
        let machine_id = c.machine.as_deref().map(fold_text).unwrap_or_default();
        let qualified = if machine_id.is_empty() { String::new() } else { format!("{machine_id}::{name}") };
        let desc = fold_text(&c.description);
        let rank = if name.starts_with(&needle) { 0 }
            else if name.contains(&needle) { 1 }
            else if target.contains(&needle) || qualified.contains(&needle) || machine.contains(&needle) || machine_id.contains(&needle) { 2 }
            else if desc.contains(&needle) { 3 }
            else { return None };
        Some((rank, c))
    }).collect();
    scored.sort_by(|(ra, a), (rb, b)| ra.cmp(rb)
        .then_with(|| b.last_activity.total_cmp(&a.last_activity))
        .then_with(|| a.name.cmp(&b.name)));
    scored.into_iter().take(limit).map(|(_, c)| c).collect()
}

/// Limite após um `@token`: ponto só conta como pontuação final se NÃO for seguido por caractere de nome de sessão.
fn after_mention_boundary(after: &str) -> bool {
    let mut chars = after.chars();
    let Some(first) = chars.next() else { return true };
    if first.is_whitespace() || matches!(first, ')' | ']' | ',' | '!' | '?' | ';' | ':') {
        return true;
    }
    if first == '.' {
        return chars.next().is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')));
    }
    false
}

/// Recorta rótulo de máquina ao limite aceito pelo servidor (`MENTION_LABEL_MAX`).
fn clamp_mention_label(label: &str) -> String {
    let trimmed = label.trim();
    if trimmed.chars().count() <= MENTION_LABEL_MAX {
        trimmed.to_owned()
    } else {
        trimmed.chars().take(MENTION_LABEL_MAX).collect()
    }
}

/// Token inserido no campo: reutiliza o token já registrado para o mesmo `target`; senão `@nome` se único
/// ou `@nome (Máquina)` quando repetido entre máquinas, caindo para `@target` só se o rótulo colidir.
pub(super) fn mention_token_for(candidate: &SessionCandidate, existing: &[(String, String)]) -> String {
    if let Some((tok, _)) = existing.iter().find(|(t, tgt)| tgt == &candidate.target && t.starts_with('@')) {
        return tok.clone();
    }
    let short = format!("@{}", candidate.name);
    let collides = |tok: &str| existing.iter().any(|(t, tgt)| t == tok && tgt != &candidate.target);
    if !candidate.ambiguous && !collides(&short) { return short; }
    let label = clamp_mention_label(&candidate.machine_label);
    if !label.is_empty() {
        let friendly = format!("@{} ({label})", candidate.name);
        if !collides(&friendly) { return friendly; }
    }
    if candidate.target.contains("::") { return format!("@{}", candidate.target); }
    if let Some(machine) = candidate.machine.as_deref().filter(|m| !m.is_empty()) {
        return format!("@{machine}::{}", candidate.name);
    }
    short
}

/// Segmenta `text` usando pares `(token, target)` priorizando os tokens mais longos.
fn split_token_spans<'a>(text: &'a str, tokens: &'a [(String, String)]) -> Vec<Result<&'a str, (&'a str, &'a str)>> {
    if text.is_empty() || tokens.is_empty() {
        return if text.is_empty() { Vec::new() } else { vec![Ok(text)] };
    }
    let mut ordered: Vec<(&str, &str)> = tokens.iter()
        .filter(|(t, _)| t.starts_with('@') && t.len() > 1)
        .map(|(t, tgt)| (t.as_str(), tgt.as_str()))
        .collect();
    ordered.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
    if ordered.is_empty() { return vec![Ok(text)]; }
    let mut out = Vec::new();
    let mut i = 0;
    let mut plain = 0;
    while i < text.len() {
        let before_ok = i == 0 || text[..i].chars().next_back().is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | ','));
        let hit = if before_ok && text[i..].starts_with('@') {
            ordered.iter().copied().find(|(tok, _)| {
                text[i..].starts_with(tok) && after_mention_boundary(&text[i + tok.len()..])
            })
        } else { None };
        if let Some((tok, tgt)) = hit {
            if i > plain { out.push(Ok(&text[plain..i])); }
            out.push(Err((tok, tgt)));
            i += tok.len();
            plain = i;
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if plain < text.len() { out.push(Ok(&text[plain..])); }
    out
}

/// Targets cujo token completo aparece reconhecido no texto (sem casar prefixo de outro nome como `@api-v2`).
pub(super) fn present_session_targets<'a>(text: &'a str, tokens: &'a [(String, String)]) -> HashSet<&'a str> {
    split_token_spans(text, tokens).into_iter().filter_map(|span| span.err().map(|(_, tgt)| tgt)).collect()
}

/// Mantém apenas as menções cujo token completo continua reconhecido no texto.
pub(super) fn reconcile_mentions(text: &str, mentions: Vec<SessionMention>) -> Vec<SessionMention> {
    if mentions.is_empty() { return mentions; }
    let present: HashSet<String> = split_mention_pieces(text, &mentions).into_iter().filter_map(|piece| match piece {
        MentionPiece::Mention(m) => Some(m.target.clone()),
        MentionPiece::Text(_) => None,
    }).collect();
    mentions.into_iter().filter(|m| present.contains(&m.target)).collect()
}

/// Remove ocorrências do `target` preservando tokens mais longos (ex.: remover `@api` não corta `@api.v2`).
pub(super) fn strip_target_preserving(text: &str, tokens: &[(String, String)], target: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for span in split_token_spans(text, tokens) {
        match span {
            Err((_, tgt)) if tgt == target => {}
            Err((tok, _)) => out.push_str(tok),
            Ok(mut chunk) => {
                if out.ends_with(' ') && chunk.starts_with(' ') { chunk = &chunk[1..]; }
                out.push_str(chunk);
            }
        }
    }
    let mut collapsed = String::with_capacity(out.len());
    let mut prev_space = false;
    for ch in out.chars() {
        if matches!(ch, ' ' | '\t') {
            if !prev_space { collapsed.push(' '); prev_space = true; }
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    collapsed.trim_start_matches([' ', '\t']).to_owned()
}

/// Fallback para servidor antigo (`api_level < MENTIONS_API`): expande tokens em uma única passagem sem cascata.
pub(super) fn expand_mentions_for_legacy(text: &str, mentions: &[SessionMention]) -> String {
    if text.is_empty() || mentions.is_empty() { return text.to_owned(); }
    let mut out = String::with_capacity(text.len() + 16);
    for piece in split_mention_pieces(text, mentions) {
        match piece {
            MentionPiece::Text(chunk) => out.push_str(chunk),
            MentionPiece::Mention(m) => {
                out.push('@');
                out.push_str(&m.target);
            }
        }
    }
    out
}

/// Pedaço de uma mensagem do dono com menções inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MentionPiece<'a> { Text(&'a str), Mention(&'a SessionMention) }

/// Fatiamento da bolha do dono em texto e chips inline de menção (tokens mais longos primeiro).
pub(super) fn split_mention_pieces<'a>(text: &'a str, mentions: &'a [SessionMention]) -> Vec<MentionPiece<'a>> {
    if text.is_empty() || mentions.is_empty() { return if text.is_empty() { Vec::new() } else { vec![MentionPiece::Text(text)] }; }
    let mut ordered: Vec<&SessionMention> = mentions.iter().filter(|m| m.token.starts_with('@') && m.token.len() > 1).collect();
    ordered.sort_by_key(|m| std::cmp::Reverse(m.token.len()));
    if ordered.is_empty() { return vec![MentionPiece::Text(text)]; }
    let mut out = Vec::new();
    let mut i = 0;
    let mut plain = 0;
    while i < text.len() {
        let before_ok = i == 0 || text[..i].chars().next_back().is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | ','));
        let hit = if before_ok && text[i..].starts_with('@') {
            ordered.iter().copied().find(|m| {
                text[i..].starts_with(&m.token) && after_mention_boundary(&text[i + m.token.len()..])
            })
        } else { None };
        if let Some(m) = hit {
            if i > plain { out.push(MentionPiece::Text(&text[plain..i])); }
            out.push(MentionPiece::Mention(m));
            i += m.token.len();
            plain = i;
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if plain < text.len() { out.push(MentionPiece::Text(&text[plain..])); }
    out
}

/// Rótulo curto e cor do ponto de estado de uma sessão na lista `@`.
fn session_state_visual(state: &str, awaiting_reply: bool) -> (Hsla, Option<String>, bool, bool) {
    if state == "awaiting_input" || awaiting_reply {
        (theme::warning(), Some(tr_shared("mention_state_awaiting", &[])), false, true)
    } else if state == "working" {
        (theme::success(), Some(tr_shared("mention_state_working", &[])), false, true)
    } else if state == "asleep" {
        (theme::faint(), Some(tr_shared("mention_state_asleep", &[])), true, false)
    } else {
        (theme::muted().opacity(0.65), None, false, false)
    }
}

/// Cor de identidade da máquina para pontinhos discretos nos chips e nomes repetidos.
fn machine_dot_color(machine: Option<&str>, label: Option<&str>) -> Hsla {
    machine.filter(|v| !v.trim().is_empty())
        .or_else(|| label.filter(|v| !v.trim().is_empty()))
        .map(theme::server_color)
        .unwrap_or_else(theme::accent)
}

/// Rótulo de exibição de uma menção para acessibilidade/tooltip.
fn mention_chip_label(m: &SessionMention) -> String {
    let place = m.machine_label.as_deref().filter(|v| !v.trim().is_empty())
        .or_else(|| m.machine.as_deref().filter(|v| !v.trim().is_empty()));
    match place {
        Some(place) => format!("@{} · {place}", m.name),
        None => format!("@{}", m.name),
    }
}

/// Descrição curta de uma sessão viva: `description`, senão `pair_task`, senão pasta curta.
fn session_short_desc(s: &SessionInfo) -> String {
    for raw in [s.description.as_deref(), s.pair_task.as_deref()] {
        if let Some(text) = raw.map(str::trim).filter(|t| !t.is_empty()) {
            return text.to_owned();
        }
    }
    s.cwd.as_deref().map(|p| composer::basename(p).to_owned()).unwrap_or_default()
}

/// Separa `dir/arquivo.rs` em `(Some("dir"), "arquivo.rs")` para exibir o nome em destaque e a pasta apagada.
fn split_file_path(path: &str) -> (Option<&str>, &str) {
    match path.rsplit_once('/') {
        Some((dir, file)) if !file.is_empty() => (Some(dir), file),
        _ => (None, path),
    }
}

/// Tecla discreta no rodapé ou na ponta da linha ativa (estilo Raycast).
pub(super) fn mention_kbd(keys: &'static str) -> Div {
    div().flex_none().h(px(18.)).px(px(5.)).rounded(px(5.))
        .bg(theme::inset()).border_1().border_color(theme::border())
        .flex().items_center().justify_center()
        .font_family(theme::MONO).text_size(px(10.)).text_color(theme::muted())
        .child(keys)
}

/// Rodapé fininho estilo Raycast com atalhos de teclado e eventuais máquinas offline.
fn render_popup_footer(offline: &[String]) -> Div {
    let hint = |keys: &'static str, text: String| div().flex().items_center().gap(px(4.))
        .child(mention_kbd(keys))
        .child(div().text_size(px(10.5)).text_color(theme::faint()).child(text));
    div().w_full().flex().flex_col()
        .child(popup::separator())
        .child(div().w_full().px(px(8.)).pt(px(4.)).pb(px(3.)).flex().items_center().gap(px(10.))
            .child(hint("↑↓", tr_shared("mention_key_nav", &[])))
            .child(hint("↵", tr_shared("mention_key_pick", &[])))
            .child(hint("Esc", tr_shared("mention_key_close", &[])))
            .child(div().flex_1())
            .when(!offline.is_empty(), |el| {
                el.child(div().max_w(px(150.)).truncate().text_size(px(10.5)).text_color(theme::faint())
                    .child(tr_shared("mention_machines_offline", &[("machines", &offline.join(", "))])))
            }))
}

/// Linha de sessão no popup `@` (compartilhada entre Assistente e sessões normais).
#[allow(clippy::too_many_arguments)]
fn render_session_row(
    id: SharedString,
    c: &SessionCandidate,
    selected: bool,
    fallback_bg: bool,
    probe: AnyElement,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (dot_color, state_label, hollow, has_halo) = session_state_visual(&c.state, c.awaiting_reply);
    let dot = div().size(px(7.)).flex_shrink_0().rounded_full()
        .map(|el| if hollow { el.border_1().border_color(dot_color) } else { el.bg(dot_color) });
    let leading = div().w(px(18.)).h(px(18.)).flex_shrink_0().flex().items_center().justify_center()
        .child(if has_halo {
            div().size(px(13.)).rounded_full().bg(dot_color.opacity(0.20)).flex().items_center().justify_center().child(dot)
        } else {
            dot
        });
    let machine_badge_text = c.machine_label.clone();
    let machine_el = (!machine_badge_text.is_empty()).then(|| {
        if c.ambiguous {
            let dot_col = machine_dot_color(c.machine.as_deref(), Some(&c.machine_label));
            div().flex_shrink_0().h(px(18.)).px(px(6.)).rounded(px(5.))
                .bg(theme::inset()).border_1().border_color(theme::border())
                .flex().items_center().gap(px(5.))
                .child(div().size(px(5.)).rounded_full().bg(dot_col))
                .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(machine_badge_text))
                .into_any_element()
        } else {
            div().flex_shrink_0().flex().items_center().gap(px(4.)).text_size(px(11.5)).text_color(theme::faint())
                .child("·")
                .child(machine_badge_text)
                .into_any_element()
        }
    });
    let trailing: Option<AnyElement> = if selected {
        Some(mention_kbd("↵").into_any_element())
    } else {
        state_label.map(|label| {
            let color = if c.state == "awaiting_input" || c.awaiting_reply { theme::warning() }
                else if c.state == "working" { theme::success() }
                else { theme::faint() };
            div().flex_shrink_0().text_size(px(11.)).text_color(color).child(label).into_any_element()
        })
    };
    let top = div().w_full().min_w_0().flex().items_center().gap(px(6.))
        .child(div().flex_shrink_0().max_w(px(180.)).truncate().text_size(px(13.))
            .font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(c.name.clone()))
        .children(machine_el)
        .child(div().flex_1())
        .children(trailing);
    let sub = (!c.description.is_empty()).then(|| {
        div().min_w_0().truncate().text_size(px(11.5)).text_color(theme::muted()).child(c.description.clone())
    });
    div().id(id).relative().w_full().px(px(8.)).py(px(7.)).rounded(px(8.)).cursor_pointer()
        .when(selected && fallback_bg, |el| el.bg(theme::hover()).border_1().border_color(theme::border()))
        .on_hover(on_hover)
        .on_click(on_pick)
        .child(probe)
        .child(div().w_full().min_w_0().flex().items_start().gap(px(8.))
            .child(leading)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(top).children(sub)))
        .into_any_element()
}

/// Linha de arquivo no popup `@` das sessões normais — mesma coluna de ícone e ritmo das sessões.
#[allow(clippy::too_many_arguments)]
fn render_file_row(
    id: SharedString,
    path: &str,
    selected: bool,
    fallback_bg: bool,
    probe: AnyElement,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (dir, file) = split_file_path(path);
    let icon_color = if selected { theme::accent_text() } else { theme::faint() };
    let leading = div().w(px(18.)).h(px(18.)).flex_shrink_0().flex().items_center().justify_center()
        .child(chrome::small_icon(IconName::File, 13., icon_color));
    div().id(id).relative().w_full().px(px(8.)).py(px(6.)).rounded(px(8.)).cursor_pointer()
        .when(selected && fallback_bg, |el| el.bg(theme::hover()).border_1().border_color(theme::border()))
        .on_hover(on_hover)
        .on_click(on_pick)
        .child(probe)
        .child(div().w_full().min_w_0().flex().items_center().gap(px(8.))
            .child(leading)
            .child(div().flex_shrink_0().max_w(px(190.)).truncate().text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(file.to_owned()))
            .children(dir.map(|d| div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(theme::faint()).child(d.to_owned())))
            .when(dir.is_none(), |el| el.child(div().flex_1()))
            .when(selected, |el| el.child(mention_kbd("↵"))))
        .into_any_element()
}

/// Máquina cujas sessões entram só pelo nome na tela sem sessão. A conversa ainda pode nascer em outra: com várias, o alvo
/// leva a máquina e a criação o encurta. Sem identificador não há outro alvo, e a sessão sumiria da lista.
fn new_chat_host(born: String, machines: usize, ids: &HashMap<String, String>) -> String {
    if machines > 1 && identity_of(&born, ids).is_some() { String::new() } else { born }
}

#[derive(serde::Deserialize)]
struct Search { hits: Vec<Hit> }
#[derive(serde::Deserialize)]
struct Hit { path: String }

impl Hangar {
    /// Sessões vivas de todas as máquinas próprias, normalizadas relativamente a `host_key`.
    /// Devolve `(candidatos, máquinas offline, alguma máquina ainda carregando)`.
    pub(super) fn collect_session_candidates(
        &self,
        host_key: &str,
        exclude_name: Option<&str>,
        cx: &App,
    ) -> (Vec<SessionCandidate>, Vec<String>, bool) {
        let ids = self.identities();
        let mut out = Vec::new();
        let mut offline = Vec::new();
        let mut loading = false;
        let active = self.active_key();
        for key in self.group_machines() {
            let label = self.machine_label(&key, cx);
            let is_host = key == host_key;
            let (sessions, is_loading, is_offline) = if key == active {
                (self.sessions.as_slice(), false, self.api.is_none() && self.sessions.is_empty())
            } else if let Some(remote) = self.remote.get(&key) {
                (remote.sessions.as_slice(), !remote.loaded && remote.error.is_none(), !remote.online && remote.sessions.is_empty())
            } else {
                (&[][..], true, false)
            };
            if is_loading { loading = true; }
            if is_offline { offline.push(label.clone()); continue; }
            let machine_id = identity_of(&key, &ids).map(str::to_owned);
            // Sessão remota precisa da identidade da máquina para montar `servidor::nome`.
            if !is_host && machine_id.is_none() { continue; }
            for s in sessions {
                if s.state == "dead" || s.outside.is_some() { continue; }
                if is_host && exclude_name == Some(s.name.as_str()) { continue; }
                let target = if is_host {
                    s.name.clone()
                } else {
                    format!("{}::{}", machine_id.as_deref().unwrap_or_default(), s.name)
                };
                out.push(SessionCandidate {
                    target,
                    name: s.name.clone(),
                    machine: machine_id.clone(),
                    source_key: Some(key.clone()),
                    machine_label: label.clone(),
                    state: s.state.clone(),
                    awaiting_reply: s.awaiting_reply,
                    description: session_short_desc(s),
                    last_activity: s.last_activity.unwrap_or(0.0),
                    ambiguous: false,
                });
            }
        }
        mark_ambiguous(&mut out);
        (out, offline, loading)
    }

    /// Abre uma sessão pelo alvo canônico (`nome` ou `servidor::nome`) usando `fallback_server` para alvo local.
    pub(super) fn open_session_mention_target(&mut self, target: &str, fallback_server: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let host = fallback_server.map(str::to_owned).unwrap_or_else(|| self.open_server());
        let (server_key, name) = match target.split_once("::") {
            Some((machine, name)) => {
                let ids = self.identities();
                let key = ids.keys().find(|k| identity_of(k, &ids) == Some(machine)).cloned().unwrap_or_else(|| machine.to_owned());
                (key, name.to_owned())
            }
            None => (host, target.to_owned()),
        };
        let target = super::sidebar::Target::new(&server_key, &name);
        if self.target_session(&target).is_some() {
            self.assistant.open = false;
            self.open_target(&target, window, cx);
        } else if self.is_active_key(&server_key) {
            window.push_notification(Notification::warning(tr("search_session_gone").replace("{name}", &name)), cx);
        } else {
            self.assistant.open = false;
            self.open_remote(&server_key, name, window, cx);
        }
    }

    // ── Sessões normais: popup `@` unificado (Sessões vivas + Arquivos do projeto) ──

    fn mention_token_snapshot(&self, cx: &App) -> Option<TokenSnapshot> {
        let input = self.composer.read(cx);
        let selected = input.selected_range();
        let (range, query) = mention_query_in_rope(input.text(), &selected)?;
        Some((self.connection, self.selection, range, query))
    }

    fn session_mention_items(&self, cx: &App) -> (Vec<SessionCandidate>, Vec<String>, bool, Vec<String>) {
        let (candidates, offline, loading) = {
            #[cfg(debug_assertions)]
            let preview = self.mention.preview_candidates.clone();
            #[cfg(not(debug_assertions))]
            let preview: Option<Vec<SessionCandidate>> = None;
            if let Some(list) = preview {
                (list, Vec::new(), false)
            } else {
                let host = if self.selected.is_some() { self.open_server() } else {
                    let born = self.new_chat_api(cx).map_or_else(|| self.active_key(), |api| super::servers::norm(api.identity_str()));
                    new_chat_host(born, self.group_machines().len(), &self.identities())
                };
                let exclude = self.selected.as_ref().map(|s| s.name.as_str());
                self.collect_session_candidates(&host, exclude, cx)
            }
        };
        let sessions = filter_session_candidates(candidates, &self.mention.query, SESSION_SUGGEST_MAX);
        let files = self.mention.result.as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default();
        (sessions, offline, loading, files)
    }

    fn session_popup_list(&self, cx: &App) -> Vec<SessionPopupItem> {
        let (sessions, _, _, files) = self.session_mention_items(cx);
        self.model_groups(cx).iter().flat_map(|group| group.rows.iter().cloned().map(SessionPopupItem::Model)).collect::<Vec<_>>().into_iter()
            .chain(sessions.into_iter().map(SessionPopupItem::Session))
            .chain(files.into_iter().map(SessionPopupItem::File))
            .collect()
    }

    pub(super) fn refresh_mention(&mut self, cx: &mut Context<Self>) {
        // Os trechos do ditado seguem o texto pela mesma observação do campo.
        self.follow_dictation(cx);
        let key = self.composer_key();
        // Menção apagada do texto sai da bandeja. Com o envio em voo o campo está vazio e a bandeja espera a resposta dele,
        // para a falha devolver o texto com as menções.
        if let Some(key) = &key {
            if !self.delivery.pending(key) && !self.uploading.contains_key(key) {
                let text = self.composer.read(cx).value().to_string();
                if self.reconcile_mention_refs(key, &text) {
                    self.redraw(panes::Area::Bottom, cx);
                }
            }
            self.sync_model_tags(key, cx);
        }
        let token = {
            let input = self.composer.read(cx);
            let selected = input.selected_range();
            mention_query_in_rope(input.text(), &selected)
        };
        let chosen_tokens = key.as_ref().map(|k| self.session_ref_tokens(k)).unwrap_or_default();
        let token = token.filter(|(_, q)| !chosen_tokens.iter().any(|(tok, _)| tok.strip_prefix('@') == Some(q.as_str())));
        let has_target = token.is_some() && key.is_some() && (self.open_api.is_some() || self.api.is_some());
        if has_target { self.ensure_agent_models(cx); }
        let sync = self.mention.sync_token(self.connection, self.selection, token, has_target);
        if sync.redraw {
            self.redraw(panes::Area::Bottom, cx);
        }
        let Some((seq, query)) = sync.search else { return };
        let (Some(api), Some(session)) = (self.session_api(), self.selected.as_ref()) else { return };
        let name = session.name.clone();
        let (connection, selection, tx) = (self.connection, self.selection, self.tx.clone());
        self.mention.task = Some(self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let result = api.read(&name, &["files", "search"], &[("q", &query), ("mode", "names")], 15).await
                .and_then(|value| serde_json::from_value::<Search>(value).map_err(|_| Failure::local("invalid_response")))
                .map(|search| search.hits.into_iter().take(8).map(|hit| hit.path).collect());
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::Mentions(seq, result) }).await;
        }));
    }

    pub(super) fn mention_is_open(&self, cx: &App) -> bool {
        if self.mention.range.is_none() { return false; }
        let Some(expected) = self.mention.snapshot.as_ref() else { return false };
        if expected.0 != self.connection || expected.1 != self.selection { return false; }
        self.mention_token_snapshot(cx).as_ref() == Some(expected)
    }

    pub(super) fn receive_mentions(&mut self, seq: u64, result: Result<Vec<String>, Failure>, cx: &mut Context<Self>) {
        if seq != self.mention.serial || !self.mention_is_open(cx) { return; }
        self.mention.result = Some(result);
        self.redraw(panes::Area::Bottom, cx);
    }

    pub(super) fn move_mention(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        if !self.mention_is_open(cx) { return false; }
        let total = self.session_popup_list(cx).len();
        if total > 0 {
            let cur = self.mention.pick.min(total - 1);
            let next = (cur as isize + step).rem_euclid(total as isize) as usize;
            self.mention.pick = next;
            let child_ix = self.mention.child_ixs.borrow().get(next).copied();
            if let Some(child_ix) = child_ix { self.mention.scroll.scroll_to_item(child_ix); }
        }
        self.redraw(panes::Area::Bottom, cx);
        true
    }

    pub(super) fn accept_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mention_is_open(cx) { return false; }
        let items = self.session_popup_list(cx);
        if !items.is_empty() {
            let ix = self.mention.pick.min(items.len() - 1);
            match items[ix].clone() {
                SessionPopupItem::Model(choice) => self.pick_model(choice, window, cx),
                SessionPopupItem::Session(candidate) => self.pick_session_mention(candidate, window, cx),
                SessionPopupItem::File(path) => self.pick_mention(path, window, cx),
            }
        }
        true
    }

    fn pick_mention(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mention_is_open(cx) { return; }
        let range = self.mention.range.clone().unwrap();
        self.replace_composer(range, at_mention(&path), window, cx);
        self.settle_mention(cx);
    }

    /// O escolhido já está no texto: a lista fecha e não reabre no mesmo lugar.
    pub(super) fn settle_mention(&mut self, cx: &mut Context<Self>) {
        self.mention.snapshot = self.mention_token_snapshot(cx);
        self.mention.close();
        self.redraw(panes::Area::Bottom, cx);
        self.tour_event(crate::tour::TourEvent::ContextAdded, cx);
    }

    fn pick_session_mention(&mut self, candidate: SessionCandidate, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mention_is_open(cx) { return; }
        let range = self.mention.range.clone().unwrap();
        let key = self.composer_key();
        let existing = key.as_ref().map(|k| self.session_ref_tokens(k)).unwrap_or_default();
        let token = mention_token_for(&candidate, &existing);
        self.replace_composer(range, token.clone(), window, cx);
        if let Some(key) = key {
            self.add_session_ref(&key, crate::context_refs::Session {
                target: candidate.target,
                name: candidate.name,
                machine: candidate.machine.unwrap_or_default(),
                machine_label: candidate.machine_label,
                token,
                comment: String::new(),
            }, cx);
        }
        self.settle_mention(cx);
    }

    fn hover_mention(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.mention.pick != ix {
            self.mention.pick = ix;
            self.redraw(panes::Area::Bottom, cx);
        }
    }

    pub(super) fn render_mentions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.mention_is_open(cx) { return None; }
        let (sessions, offline, loading, files) = self.session_mention_items(cx);
        let groups = self.model_groups(cx);
        let models: usize = groups.iter().map(|group| group.rows.len()).sum();
        let total = models + sessions.len() + files.len();
        let active_pick = if total > 0 { self.mention.pick.min(total - 1) } else { 0 };
        let empty_query = self.mention.query.trim().is_empty();
        let active_key = if active_pick < models {
            groups.iter().flat_map(|group| &group.rows).nth(active_pick).map(super::model_mention::Choice::key)
        } else if active_pick < models + sessions.len() {
            Some(format!("s:{}", sessions[active_pick - models].target))
        } else {
            files.get(active_pick.saturating_sub(models + sessions.len())).map(|p| format!("f:{p}"))
        };
        let glide = active_key.as_deref().and_then(|key| self.mention.glide.resolve(key, window, cx));
        let fallback_bg = glide.is_none();
        let enter_t = motion::enter("session-mention-popup-in", motion::MENU_IN, window, cx);
        let mut rows: Vec<AnyElement> = vec![self.mention.glide.container_probe(), match glide {
            Some((y, h)) => render_glide_backdrop(y, h).into_any_element(),
            None => div().absolute().size_0().into_any_element(),
        }];
        let mut child_ixs = Vec::with_capacity(total);
        let note = |text: String| div().px(px(8.)).py(px(6.)).text_xs().text_color(theme::muted()).child(text).into_any_element();
        // Modelos primeiro: só aparecem quando a busca casa com um. As outras seções, então, só com resultado.
        for group in groups.iter() {
            rows.push(super::model_mention::render_group_title(&group.name).into_any_element());
            for choice in &group.rows {
                let (ix, picked) = (child_ixs.len(), choice.clone());
                child_ixs.push(rows.len());
                rows.push(super::model_mention::render_row(choice, ix == active_pick, fallback_bg, self.mention.glide.row_probe(choice.key(), ix == active_pick),
                    cx.listener(move |this, hovered: &bool, _, cx| if *hovered { this.hover_mention(ix, cx); }),
                    cx.listener(move |this, _, window, cx| this.pick_model(picked.clone(), window, cx))));
            }
        }
        rows.extend(self.model_note(models > 0, total == 0, cx).map(note));
        // Sessões vivas
        if models == 0 || !sessions.is_empty() {
            if models > 0 { rows.push(popup::separator().into_any_element()); }
            rows.push(popup::title(tr_shared("mention_sessions_heading", &[]), None).into_any_element());
        }
        if sessions.is_empty() && models == 0 {
            let msg = if loading { tr_shared("mention_sessions_loading", &[]) }
                else if empty_query { tr_shared("mention_sessions_empty", &[]) }
                else { tr_shared("mention_sessions_no_match", &[("query", self.mention.query.trim())]) };
            rows.push(note(msg));
        } else {
            for candidate in &sessions {
                let (ix, picked) = (child_ixs.len(), candidate.clone());
                child_ixs.push(rows.len());
                let key = format!("s:{}", candidate.target);
                let probe = self.mention.glide.row_probe(key, ix == active_pick);
                rows.push(render_session_row(
                    SharedString::from(format!("mention-session-{ix}-{}", candidate.target)),
                    candidate,
                    ix == active_pick,
                    fallback_bg,
                    probe,
                    cx.listener(move |this, hovered: &bool, _, cx| if *hovered { this.hover_mention(ix, cx); }),
                    cx.listener(move |this, _, window, cx| this.pick_session_mention(picked.clone(), window, cx)),
                ).into_any_element());
            }
        }
        // Arquivos do projeto; a busca é por sessão, e a conversa por nascer ainda não tem uma.
        if self.selected.is_some() && (models == 0 || !files.is_empty()) {
            rows.push(popup::separator().into_any_element());
            rows.push(popup::title(tr_shared("mention_files_heading", &[]), None).into_any_element());
            let file_note = match &self.mention.result {
                None if empty_query => Some(tr_shared("mention_files_hint", &[])),
                None => Some(tr("mention_loading")),
                Some(Err(error)) => Some(Self::fetch_failure(error)),
                Some(Ok(paths)) if paths.is_empty() => Some(tr("mention_empty")),
                _ => None,
            };
            if let Some(text) = file_note {
                rows.push(note(text));
            } else {
                for (ix, path) in files.iter().enumerate() {
                    let picked = path.clone();
                    let global_ix = child_ixs.len();
                    child_ixs.push(rows.len());
                    let key = format!("f:{path}");
                    let probe = self.mention.glide.row_probe(key, global_ix == active_pick);
                    rows.push(render_file_row(
                        SharedString::from(format!("mention-file-{ix}-{path}")),
                        path,
                        global_ix == active_pick,
                        fallback_bg,
                        probe,
                        cx.listener(move |this, hovered: &bool, _, cx| if *hovered { this.hover_mention(global_ix, cx); }),
                        cx.listener(move |this, _, window, cx| this.pick_mention(picked.clone(), window, cx)),
                    ).into_any_element());
                }
            }
        }
        if empty_query && self.has_agent_models(cx) { rows.push(note(tr_shared("mention_models_hint", &[]))); }
        *self.mention.child_ixs.borrow_mut() = child_ixs;
        let list = div().id("session-mention-popup").relative().w_full().max_h(px(330.))
            .overflow_y_scroll().track_scroll(&self.mention.scroll).flex().flex_col().gap(px(1.)).children(rows);
        let body = div().w(px(POPUP_WIDTH)).max_w_full().flex().flex_col().p(px(popup::INSET))
            .child(list)
            .child(render_popup_footer(&offline));
        let animated = div().relative().opacity(0.2 + 0.8 * enter_t).top(px(6. * (1. - enter_t)))
            .child(chrome::popover(body.into_any_element(), false));
        Some(animated.into_any_element())
    }

    // ── Assistente: popup `@` (só sessões vivas) + bandeja de chips + chips clicáveis na bolha ──

    fn assistant_mention_candidates(&self, cx: &App) -> (Vec<SessionCandidate>, Vec<String>, bool) {
        #[cfg(debug_assertions)]
        if let Some(list) = &self.assistant.mention.preview_candidates {
            let filtered = filter_session_candidates(list.clone(), &self.assistant.mention.query, SESSION_SUGGEST_MAX);
            return (filtered, Vec::new(), false);
        }
        let host = self.assistant.owner.clone().unwrap_or_else(|| self.active_key());
        let (candidates, offline, loading) = self.collect_session_candidates(&host, None, cx);
        (filter_session_candidates(candidates, &self.assistant.mention.query, SESSION_SUGGEST_MAX), offline, loading)
    }

    pub(super) fn refresh_assistant_mention(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.input.clone() else { return };
        let (text, token) = {
            let state = input.read(cx);
            let selected = state.selected_range();
            (state.value().to_string(), mention_query_in_rope(state.text(), &selected))
        };
        let before = self.assistant.mention.chosen.len();
        let kept = reconcile_mentions(&text, std::mem::take(&mut self.assistant.mention.chosen));
        let reconciled = kept.len() != before;
        self.assistant.mention.chosen = kept;
        self.assistant.mention.prune_tracking();
        let token = token.filter(|(_, q)| !self.assistant.mention.chosen.iter().any(|m| m.token.strip_prefix('@') == Some(q.as_str())));
        let synced = self.assistant.mention.sync_token(token);
        if reconciled || synced { cx.notify(); }
    }

    pub(super) fn assistant_mention_is_open(&self, cx: &App) -> bool {
        if self.assistant.mention.range.is_none() { return false; }
        let Some(input) = &self.assistant.input else { return false };
        let state = input.read(cx);
        let selected = state.selected_range();
        mention_query_in_rope(state.text(), &selected).as_ref() == self.assistant.mention.snapshot.as_ref()
    }

    pub(super) fn move_assistant_mention(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        if !self.assistant_mention_is_open(cx) { return false; }
        let (items, _, _) = self.assistant_mention_candidates(cx);
        if !items.is_empty() {
            let cur = self.assistant.mention.pick.min(items.len() - 1);
            let next = (cur as isize + step).rem_euclid(items.len() as isize) as usize;
            self.assistant.mention.pick = next;
            self.assistant.mention.scroll.scroll_to_item(3 + next);
        }
        cx.notify();
        true
    }

    pub(super) fn close_assistant_mention(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.assistant_mention_is_open(cx) { return false; }
        self.assistant.mention.close();
        cx.notify();
        true
    }

    pub(super) fn accept_assistant_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.assistant_mention_is_open(cx) { return false; }
        let (items, _, _) = self.assistant_mention_candidates(cx);
        if !items.is_empty() {
            let ix = self.assistant.mention.pick.min(items.len() - 1);
            self.pick_assistant_mention(items[ix].clone(), window, cx);
        }
        true
    }

    pub(super) fn pick_assistant_mention(&mut self, candidate: SessionCandidate, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant_mention_is_open(cx) { return; }
        let already_chosen = self.assistant.mention.chosen.iter().any(|m| m.target == candidate.target);
        if !already_chosen && self.assistant.mention.chosen.len() >= MAX_MENTIONS {
            let max = MAX_MENTIONS.to_string();
            self.assistant.notice = Some(tr_shared("mention_limit", &[("max", &max)]).into());
            self.assistant.mention.close();
            cx.notify();
            return;
        }
        let Some(range) = self.assistant.mention.range.clone() else { return };
        let Some(input) = self.assistant.input.clone() else { return };
        let existing: Vec<(String, String)> = self.assistant.mention.chosen.iter().map(|m| (m.token.clone(), m.target.clone())).collect();
        let token = mention_token_for(&candidate, &existing);
        let current = input.read(cx).value().to_string();
        let next_after = current.get(range.end..).is_some_and(|rest| rest.starts_with(' '));
        let replacement = if next_after { token.clone() } else { format!("{token} ") };
        let cursor = range.start + replacement.len() + usize::from(next_after);
        let mut updated = String::with_capacity(current.len() + replacement.len());
        updated.push_str(&current[..range.start]);
        updated.push_str(&replacement);
        updated.push_str(&current[range.end..]);
        input.update(cx, |state, cx| {
            state.set_value(updated, window, cx);
            state.set_selected_range(cursor..cursor, cx);
            state.focus(window, cx);
        });
        let label = clamp_mention_label(&candidate.machine_label);
        let source_key = candidate.source_key.or_else(|| self.assistant.owner.clone());
        if let Some(key) = source_key {
            self.assistant.mention.source_keys.insert(token.clone(), key);
        }
        self.assistant.mention.unresolved.remove(&token);
        let mention = SessionMention {
            token,
            target: candidate.target,
            name: candidate.name,
            machine: candidate.machine,
            machine_label: (!label.is_empty()).then_some(label),
        };
        if let Some(slot) = self.assistant.mention.chosen.iter_mut().find(|m| m.target == mention.target) {
            let target = mention.target.clone();
            *slot = mention;
            self.assistant.mention.duplicate_flash = Some((target, Instant::now()));
        } else {
            self.assistant.mention.chosen.push(mention);
        }
        let state = input.read(cx);
        let selected = state.selected_range();
        self.assistant.mention.snapshot = mention_query_in_rope(state.text(), &selected);
        self.assistant.mention.close();
        cx.notify();
    }

    pub(super) fn remove_assistant_mention(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant.mention.chosen.iter().any(|m| m.target == target) { return; }
        let all_tokens: Vec<(String, String)> = self.assistant.mention.chosen.iter().map(|m| (m.token.clone(), m.target.clone())).collect();
        self.assistant.mention.chosen.retain(|m| m.target != target);
        self.assistant.mention.prune_tracking();
        if let Some(input) = self.assistant.input.clone() {
            let current = input.read(cx).value().to_string();
            let next = strip_target_preserving(&current, &all_tokens, &target);
            if next != current {
                input.update(cx, |state, cx| state.set_value(next, window, cx));
            }
        }
        cx.notify();
    }

    fn hover_assistant_mention(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.assistant.mention.pick != ix {
            self.assistant.mention.pick = ix;
            cx.notify();
        }
    }

    /// Popup `@` flutuante acima do compositor do Assistente.
    pub(super) fn render_assistant_mention_popup(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.assistant_mention_is_open(cx) { return None; }
        let (sessions, offline, loading) = self.assistant_mention_candidates(cx);
        let active_pick = if !sessions.is_empty() { self.assistant.mention.pick.min(sessions.len() - 1) } else { 0 };
        let empty_query = self.assistant.mention.query.trim().is_empty();
        let active_key = sessions.get(active_pick).map(|c| format!("a:{}", c.target));
        let glide = active_key.as_deref().and_then(|key| self.assistant.mention.glide.resolve(key, window, cx));
        let fallback_bg = glide.is_none();
        let enter_t = motion::enter("assistant-mention-popup-in", motion::MENU_IN, window, cx);
        let mut list = div().id("assistant-mention-popup").relative().w_full().max_h(px(300.))
            .overflow_y_scroll().track_scroll(&self.assistant.mention.scroll).flex().flex_col().gap(px(1.))
            .child(self.assistant.mention.glide.container_probe())
            .child(match glide {
                Some((y, h)) => render_glide_backdrop(y, h).into_any_element(),
                None => div().absolute().size_0().into_any_element(),
            });
        list = list.child(popup::title(tr_shared("mention_sessions_heading", &[]), None));
        if sessions.is_empty() {
            let msg = if loading { tr_shared("mention_sessions_loading", &[]) }
                else if empty_query { tr_shared("mention_sessions_empty", &[]) }
                else { tr_shared("mention_sessions_no_match", &[("query", self.assistant.mention.query.trim())]) };
            list = list.child(div().px(px(8.)).py(px(8.)).text_xs().text_color(theme::muted()).child(msg));
        } else {
            for (ix, candidate) in sessions.iter().enumerate() {
                let picked = candidate.clone();
                let key = format!("a:{}", candidate.target);
                let probe = self.assistant.mention.glide.row_probe(key, ix == active_pick);
                list = list.child(render_session_row(
                    SharedString::from(format!("assistant-mention-{ix}-{}", candidate.target)),
                    candidate,
                    ix == active_pick,
                    fallback_bg,
                    probe,
                    cx.listener(move |this, hovered: &bool, _, cx| if *hovered { this.hover_assistant_mention(ix, cx); }),
                    cx.listener(move |this, _, window, cx| this.pick_assistant_mention(picked.clone(), window, cx)),
                ));
            }
        }
        let body = div().w(px(POPUP_WIDTH)).max_w_full().flex().flex_col().p(px(popup::INSET))
            .child(list)
            .child(render_popup_footer(&offline));
        let animated = div().relative().opacity(0.2 + 0.8 * enter_t).top(px(6. * (1. - enter_t)))
            .child(chrome::popover(body.into_any_element(), false));
        Some(animated.into_any_element())
    }

    /// Bandeja de chips em pílula óptica acima do campo do Assistente.
    pub(super) fn render_assistant_mention_tray(&self, sending: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.assistant.mention.chosen.is_empty() { return None; }
        let chip_h = 26.;
        let chips = self.assistant.mention.chosen.iter().enumerate().map(|(ix, m)| {
            let full_label = mention_chip_label(m);
            let remove_target = m.target.clone();
            let remove_label = tr_shared("mention_remove", &[("name", &full_label)]);
            let place = m.machine_label.as_deref().filter(|v| !v.trim().is_empty())
                .or_else(|| m.machine.as_deref().filter(|v| !v.trim().is_empty()));
            let dot_col = machine_dot_color(m.machine.as_deref(), m.machine_label.as_deref());
            let enter_t = motion::enter(SharedString::from(format!("assistant-chip-in-{}", m.target)), motion::ASSISTANT_CHIP, window, cx);
            let flash_strength = if !cx.reduce_motion() {
                self.assistant.mention.duplicate_flash.as_ref()
                    .filter(|(tgt, _)| tgt == &m.target)
                    .map(|(_, since)| {
                        let p = (since.elapsed().as_secs_f32() / DUPLICATE_FLASH_SECS).clamp(0., 1.);
                        if p < 1. { motion::request_frame(window, cx); }
                        (1. - p).powi(2)
                    })
                    .unwrap_or(0.)
            } else { 0. };
            let bg = if flash_strength > 0.01 { theme::accent().opacity(0.16 + 0.20 * flash_strength) } else { theme::inset() };
            let border = if flash_strength > 0.01 { theme::accent().opacity(0.35 + 0.45 * flash_strength) } else { theme::border_strong() };
            div().id(SharedString::from(format!("assistant-mention-chip-{ix}"))).relative()
                .opacity(enter_t).top(px(4. * (1. - enter_t)))
                .h(px(chip_h)).rounded(px(chip_h / 2.))
                .pl(pill_inset_icon(chip_h, 6.)).pr(pill_inset_icon(chip_h, 18.))
                .bg(bg).border_1().border_color(border)
                .hover(|s| s.border_color(theme::accent().opacity(0.45)))
                .flex().items_center().gap(px(6.))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(dot_col))
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(m.name.clone()))
                .children(place.map(|p| div().text_size(px(11.5)).text_color(theme::muted()).child(format!("· {p}"))))
                .child(Button::new(SharedString::from(format!("assistant-mention-remove-{ix}"))).ghost().xsmall()
                    .size(px(18.)).rounded_full().disabled(sending)
                    .icon(chrome::small_icon(IconName::Close, 10.5, theme::muted()))
                    .tooltip(remove_label.clone()).accessibility_label(remove_label)
                    .on_click(cx.listener(move |this, _, window, cx| this.remove_assistant_mention(remove_target.clone(), window, cx))))
        });
        Some(div().id("assistant-mention-tray").role(Role::Group).aria_label(tr_shared("mention_tray_aria", &[]))
            .pb(px(6.)).flex().flex_wrap().gap(px(6.)).children(chips).into_any_element())
    }

    /// Alterna o mini-cartão Peek ancorado à pílula de menção clicada na conversa.
    pub(super) fn toggle_mention_peek(
        &mut self,
        anchor: String,
        mention: SessionMention,
        fallback_server: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.mention_peek.as_ref().is_some_and(|p| p.anchor == anchor) {
            self.mention_peek = None;
        } else {
            self.close_popups();
            self.mention_peek = Some(MentionPeek { anchor, mention, fallback_server });
        }
        cx.notify();
    }

    /// Resolve estado e descrição ao vivo de uma sessão mencionada para exibir no mini-cartão Peek.
    fn resolve_peek_live(&self, peek: &MentionPeek, cx: &App) -> Option<(String, String, String, bool)> {
        #[cfg(debug_assertions)]
        if let Some(list) = &self.assistant.mention.preview_candidates
            && let Some(c) = list.iter().find(|c| c.target == peek.mention.target)
        {
            return Some((c.machine_label.clone(), c.state.clone(), c.description.clone(), c.awaiting_reply));
        }
        let host = peek.fallback_server.clone().unwrap_or_else(|| self.open_server());
        let (server_key, name) = match peek.mention.target.split_once("::") {
            Some((machine, name)) => {
                let ids = self.identities();
                let key = ids.keys().find(|k| identity_of(k, &ids) == Some(machine)).cloned().unwrap_or_else(|| machine.to_owned());
                (key, name)
            }
            None => (host, peek.mention.target.as_str()),
        };
        let label = self.machine_label(&server_key, cx);
        let session = if server_key == self.active_key() {
            self.sessions.iter().find(|s| s.name == name)
        } else {
            self.remote.get(&server_key).and_then(|r| r.sessions.iter().find(|s| s.name == name))
        }?;
        if session.state == "dead" { return None; }
        Some((label, session.state.clone(), session_short_desc(session), session.awaiting_reply))
    }

    /// Mini-cartão Peek exibido sobre a pílula de menção (Estilo A aprovado): mostra estado vivo, descrição e "Abrir sessão ↗".
    pub(super) fn render_mention_peek_panel(&self, peek: &MentionPeek, cx: &mut Context<Self>) -> AnyElement {
        let live = self.resolve_peek_live(peek, cx);
        let place = live.as_ref().map(|(l, _, _, _)| l.clone())
            .or_else(|| peek.mention.machine_label.clone())
            .or_else(|| peek.mention.machine.clone())
            .unwrap_or_default();
        let (state_text, state_color) = match &live {
            Some((_, st, _, awaiting)) => {
                let (color, label, _, _) = session_state_visual(st, *awaiting);
                let text = label.unwrap_or_else(|| tr_shared("mention_state_idle", &[]));
                (text, if st == "working" || st == "awaiting_input" || *awaiting { color } else { theme::muted() })
            }
            None => (tr_shared("mention_peek_closed", &[]), theme::faint()),
        };
        let desc = live.as_ref().map(|(_, _, d, _)| d.clone()).unwrap_or_default();
        let dot_col = machine_dot_color(peek.mention.machine.as_deref(), Some(&place));
        let meta = if place.is_empty() { state_text } else { format!("{place} · {state_text}") };
        let open_target = peek.mention.target.clone();
        let open_host = peek.fallback_server.clone();
        let can_open = live.is_some() || open_target.contains("::");
        div().w(px(300.)).p(px(12.)).flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(7.)).min_w_0()
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(dot_col))
                .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                    .child(peek.mention.name.clone()))
                .child(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(theme::inset()).border_1().border_color(theme::border())
                    .text_size(px(11.)).text_color(state_color).child(meta)))
            .when(!desc.is_empty(), |el| {
                el.child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(desc))
            })
            .child(div().pt(px(2.)).flex().items_center().justify_between().gap(px(8.))
                .child(Button::new("mention-peek-open").primary().small().disabled(!can_open)
                    .icon(IconName::ExternalLink).label(tr("assistant_open_session"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.mention_peek = None;
                        this.open_session_mention_target(&open_target, open_host.as_deref(), window, cx);
                    })))
                .child(Button::new("mention-peek-close").ghost().small().label(tr_shared("mention_peek_close", &[]))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mention_peek = None;
                        cx.notify();
                    }))))
            .into_any_element()
    }

    /// Texto da bolha do dono com pílulas amigáveis clicáveis (Estilo A): preserva blocos Markdown,
    /// linhas vazias entre parágrafos e formatação inline (`**... @api ...**`) atravessando a pílula.
    pub(super) fn render_owner_mention_text(&mut self, msg_id: &str, text: &str, mentions: &[SessionMention], cx: &mut Context<Self>) -> AnyElement {
        let owner_server = self.assistant.owner.clone();
        let mut stack = div().flex().flex_col().gap_1();
        let lines: Vec<&str> = text.split('\n').collect();
        let mut i = 0;
        let mut block_ix = 0usize;
        while i < lines.len() {
            // Agrupa linhas consecutivas sem menção num bloco Markdown único (preserva parágrafos, listas e blocos ```).
            let mut plain_lines = Vec::new();
            while i < lines.len() {
                let line = lines[i];
                let has_mention = !line.trim().is_empty()
                    && split_mention_pieces(line, mentions).iter().any(|p| matches!(p, MentionPiece::Mention(_)));
                if has_mention { break; }
                plain_lines.push(line);
                i += 1;
            }
            if !plain_lines.is_empty() {
                let block = plain_lines.join("\n");
                if block.trim().is_empty() {
                    // Preserva linha vazia explícita entre linhas com menção.
                    stack = stack.child(div().h(px(6. * plain_lines.len().min(3) as f32)));
                } else {
                    let view = self.assistant_text_view(&format!("{msg_id}-blk-{block_ix}"), &block, cx);
                    stack = stack.child(chat_text(&view, cx));
                }
                block_ix += 1;
            }
            if i >= lines.len() { break; }
            let line = lines[i];
            let line_ix = i;
            i += 1;
            let pieces = split_mention_pieces(line, mentions);
            let balanced = balance_inline_markdown(&pieces);
            let mut row = div().flex().flex_wrap().items_center().gap_x(px(5.)).gap_y(px(4.));
            for (ix, item) in balanced.into_iter().enumerate() {
                match item {
                    BalancedPiece::Text(md) => {
                        if !md.trim().is_empty() {
                            let view = self.assistant_text_view(&format!("{msg_id}-seg-{line_ix}-{ix}"), &md, cx);
                            row = row.child(chat_text(&view, cx));
                        }
                    }
                    BalancedPiece::Mention(m) => {
                        let full_label = mention_chip_label(m);
                        let open_label = tr_shared("mention_open_session", &[("name", &full_label)]);
                        let anchor_id = format!("owner-mention-{msg_id}-{line_ix}-{ix}");
                        let click_anchor = anchor_id.clone();
                        let click_mention = m.clone();
                        let host = owner_server.clone();
                        let place = m.machine_label.as_deref().filter(|v| !v.trim().is_empty())
                            .or_else(|| m.machine.as_deref().filter(|v| !v.trim().is_empty()));
                        let dot_col = machine_dot_color(m.machine.as_deref(), m.machine_label.as_deref());
                        let active = self.mention_peek.as_ref().is_some_and(|p| p.anchor == anchor_id);
                        let pill = Button::new(SharedString::from(anchor_id.clone()))
                            .custom(ButtonCustomVariant::new(cx)
                                .color(if active { theme::accent().opacity(0.24) } else { theme::accent_dim() })
                                .foreground(theme::accent_text())
                                .hover(theme::accent().opacity(0.22))
                                .active(theme::accent().opacity(0.30)))
                            .h(px(24.)).pl(px(8.)).pr(px(8.)).rounded(px(12.))
                            .border_1().border_color(if active { theme::accent().opacity(0.55) } else { theme::accent().opacity(0.26) })
                            .tooltip(open_label.clone()).accessibility_label(open_label)
                            .child(div().flex().items_center().gap(px(5.))
                                .child(div().size(px(5.5)).flex_shrink_0().rounded_full().bg(dot_col))
                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(m.name.clone()))
                                .children(place.map(|p| div().text_size(px(11.)).text_color(theme::muted()).child(format!("· {p}"))))
                                .child(div().text_size(px(11.)).text_color(theme::accent_text().opacity(0.7)).child("↗")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_mention_peek(click_anchor.clone(), click_mention.clone(), host.clone(), cx);
                            }));
                        row = row.child(popup::anchor(div(), SharedString::from(anchor_id)).child(pill));
                    }
                }
            }
            stack = stack.child(row);
        }
        stack.into_any_element()
    }
}

enum BalancedPiece<'a> { Text(String), Mention(&'a SessionMention) }

/// Fecha marcadores inline abertos (`**`, `__`, `~~`, `*`, `` ` ``) antes de uma pílula e reabre-os no trecho seguinte,
/// para que `**atenção @api agora**` mantenha a formatação Markdown nos dois lados sem mostrar `**` cru.
fn balance_inline_markdown<'a>(pieces: &[MentionPiece<'a>]) -> Vec<BalancedPiece<'a>> {
    let mut open: Vec<&'static str> = Vec::new();
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece {
            MentionPiece::Mention(m) => out.push(BalancedPiece::Mention(m)),
            MentionPiece::Text(raw) => {
                let prefix: String = open.iter().copied().collect();
                // Atualiza a pilha de marcadores abertos varrendo o trecho original.
                let bytes = raw.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() { i += 2; continue; }
                    let marker = if raw[i..].starts_with("**") { Some("**") }
                        else if raw[i..].starts_with("__") { Some("__") }
                        else if raw[i..].starts_with("~~") { Some("~~") }
                        else if bytes[i] == b'`' { Some("`") }
                        else if bytes[i] == b'*' { Some("*") }
                        else { None };
                    if let Some(m) = marker {
                        if open.last() == Some(&m) { open.pop(); }
                        else if !open.contains(&"`") || m == "`" { open.push(m); }
                        i += m.len();
                    } else {
                        i += raw[i..].chars().next().map_or(1, char::len_utf8);
                    }
                }
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    out.push(BalancedPiece::Text(String::new()));
                } else {
                    let suffix: String = open.iter().rev().copied().collect();
                    out.push(BalancedPiece::Text(format!("{prefix}{trimmed}{suffix}")));
                }
            }
        }
    }
    out
}

/// O `@` como o autocompletar do Claude Code grava: caminho com espaço entre aspas, senão o leitor o corta no espaço.
pub(super) fn at_mention(path: &str) -> String {
    if path.contains(' ') { format!("@\"{path}\"") } else { format!("@{path}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob de `super::*` traz o `#[test]` da gpui; o nome explícito restaura o atributo padrão.
    use core::prelude::v1::test;

    #[test]
    fn new_chat_sessions_keep_the_machine_only_when_it_can_be_named() {
        let ids: HashMap<String, String> = [("http://a".to_owned(), "casa".to_owned())].into();
        assert_eq!(new_chat_host("http://a".into(), 2, &ids), "");
        assert_eq!(new_chat_host("http://a".into(), 1, &ids), "http://a");
        assert_eq!(new_chat_host("http://b".into(), 2, &ids), "http://b");
    }

    #[test]
    fn a_row_asks_for_a_frame_only_when_its_place_in_the_list_changes() {
        let rows = RefCell::default();
        let moved = |top, y| note_row(&rows, "a".into(), top, y, 36.);
        assert!(moved(100., 120.), "medida nova");
        assert!(!moved(100., 120.));
        assert!(!moved(60., 80.), "rolar leva a lista e a linha juntas");
        assert!(moved(60., 95.), "o que está acima cresceu");
    }

    fn cand(name: &str, target: &str, machine: Option<&str>, label: &str, desc: &str, at: f64) -> SessionCandidate {
        SessionCandidate {
            target: target.into(), name: name.into(), machine: machine.map(str::to_owned),
            source_key: None, machine_label: label.into(), state: "idle".into(), awaiting_reply: false,
            description: desc.into(), last_activity: at, ambiguous: false,
        }
    }

    #[test]
    fn path_with_a_space_goes_quoted() {
        assert_eq!(super::at_mention("src/main.rs"), "@src/main.rs");
        assert_eq!(super::at_mention("docs/Área de trabalho/a.md"), "@\"docs/Área de trabalho/a.md\"");
    }

    #[test]
    fn mention_query_in_rope_matches_plain_text_and_skips_lines_without_at() {
        let plain = Rope::from("primeira linha\nsegunda linha sem arroba");
        assert_eq!(mention_query_in_rope(&plain, &(plain.len()..plain.len())), None);

        let email = Rope::from("contato user@exemplo.com");
        assert_eq!(mention_query_in_rope(&email, &(email.len()..email.len())), None);

        let multiline = Rope::from("olá mundo\nveja @src/app.rs");
        let end = multiline.len();
        let expected = crate::composer::mention_query(&multiline.to_string(), end)
            .map(|(r, q)| (r, q.to_owned()));
        assert_eq!(mention_query_in_rope(&multiline, &(end..end)), expected);
        assert_eq!(mention_query_in_rope(&multiline, &(end - 2..end)), None);
    }

    #[test]
    fn mention_sync_fast_path_skips_redraw_when_closed_and_without_mention() {
        let mut mention = Mention::default();
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });

        let open_hint = mention.sync_token(1, 1, Some((0..1, String::new())), true);
        assert_eq!(open_hint, MentionSync { redraw: true, search: None });
        assert_eq!(mention.range, Some(0..1));

        assert_eq!(mention.sync_token(1, 1, Some((0..1, String::new())), true), MentionSync { redraw: false, search: None });

        let search = mention.sync_token(1, 1, Some((0..4, "app".into())), true);
        assert!(search.redraw);
        assert_eq!(search.search.map(|(_, q)| q), Some("app".into()));

        mention.close();
        assert_eq!(mention.sync_token(1, 1, Some((0..4, "app".into())), true), MentionSync { redraw: false, search: None });
        assert!(mention.range.is_none());

        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
        assert!(mention.sync_token(1, 1, Some((0..4, "app".into())), true).redraw);

        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: true, search: None });
        assert!(mention.range.is_none());
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
    }

    #[test]
    fn repeated_session_names_are_marked_ambiguous_and_qualified() {
        let list = filter_session_candidates(vec![
            cand("hangar", "hangar", Some("notebook-jefferson"), "Notebook", "Menções @", 200.0),
            cand("hangar", "delphi-02::hangar", Some("delphi-02"), "Delphi 02", "PR #1082", 150.0),
            cand("site", "tardis::site", Some("tardis"), "Tardis", "Landing page", 100.0),
        ], "", 10);
        assert!(list[0].ambiguous && list[1].ambiguous && !list[2].ambiguous);
        assert_eq!(mention_token_for(&list[0], &[]), "@hangar (Notebook)");
        assert_eq!(mention_token_for(&list[1], &[]), "@hangar (Delphi 02)");
        assert_eq!(mention_token_for(&list[2], &[]), "@site");
    }

    #[test]
    fn legacy_expansion_and_bubble_split_preserve_exact_targets() {
        let m = SessionMention {
            token: "@site".into(), target: "tardis::site".into(), name: "site".into(),
            machine: Some("tardis".into()), machine_label: Some("Tardis".into()),
        };
        assert_eq!(expand_mentions_for_legacy("manda pra @site atualizar", &[m.clone()]), "manda pra @tardis::site atualizar");
        let mentions = [m.clone()];
        let pieces = split_mention_pieces("manda pra @site atualizar", &mentions);
        assert_eq!(pieces, vec![MentionPiece::Text("manda pra "), MentionPiece::Mention(&mentions[0]), MentionPiece::Text(" atualizar")]);
        assert_eq!(strip_target_preserving("manda pra @site atualizar", &[("@site".into(), "tardis::site".into())], "tardis::site"), "manda pra atualizar");
    }

    #[test]
    fn mention_reuses_token_preserves_dotted_prefix_and_avoids_cascade() {
        let api = SessionMention {
            token: "@api".into(), target: "dev::api".into(), name: "api".into(),
            machine: Some("dev".into()), machine_label: Some("Dev".into()),
        };
        let api_v2 = SessionMention {
            token: "@api.v2".into(), target: "other::api.v2".into(), name: "api.v2".into(),
            machine: Some("other".into()), machine_label: Some("Other".into()),
        };
        let dev = SessionMention {
            token: "@dev".into(), target: "other::dev".into(), name: "dev".into(),
            machine: Some("other".into()), machine_label: Some("Other".into()),
        };
        // T5: reutiliza o token já registrado para o mesmo target mesmo que agora seja ambíguo
        let mut dup = cand("api", "dev::api", Some("dev"), "Dev", "", 10.0);
        dup.ambiguous = true;
        assert_eq!(mention_token_for(&dup, &[("@api".into(), "dev::api".into())]), "@api");
        // T6: remover @api preserva @api.v2
        let tokens = vec![("@api".into(), "dev::api".into()), ("@api.v2".into(), "other::api.v2".into())];
        assert_eq!(strip_target_preserving("@api e @api.v2", &tokens, "dev::api"), "e @api.v2");
        // T7: expansão em uma única passagem sem corromper @api.v2 nem cascatear @dev
        assert_eq!(expand_mentions_for_legacy("@api e @api.v2", &[api.clone(), api_v2.clone()]), "@dev::api e @other::api.v2");
        assert_eq!(expand_mentions_for_legacy("@api", &[api.clone(), dev]), "@dev::api");
        // T9: reconciliação exige token completo (descarta @api em @api-v2, preserva em @api,)
        assert!(reconcile_mentions("@api-v2", vec![api.clone()]).is_empty());
        assert_eq!(reconcile_mentions("veja @api, agora", vec![api.clone()]).len(), 1);
        assert_eq!(reconcile_mentions("veja @api.", vec![api.clone()]).len(), 1);
        // T3: retarget ao trocar dona (com identidade conhecida e com identidade ausente)
        let mut ids = HashMap::new();
        ids.insert("k-note".into(), "notebook".into());
        ids.insert("k-delphi".into(), "delphi".into());
        let mut am = AssistantMention::default();
        am.chosen.push(SessionMention {
            token: "@api".into(), target: "api".into(), name: "api".into(),
            machine: Some("notebook".into()), machine_label: Some("Notebook".into()),
        });
        am.source_keys.insert("@api".into(), "k-note".into());
        am.retarget_for_owner(Some("k-note"), Some("k-delphi"), &ids);
        assert_eq!(am.chosen[0].target, "notebook::api");
        assert!(am.unresolved.is_empty());
        am.retarget_for_owner(Some("k-delphi"), Some("k-note"), &ids);
        assert_eq!(am.chosen[0].target, "api");

        // Identidade ausente ao trocar para outra dona: marca como unresolved sem rebaixar para nome nu na nova dona
        let mut missing = AssistantMention::default();
        missing.chosen.push(SessionMention {
            token: "@api".into(), target: "api".into(), name: "api".into(),
            machine: None, machine_label: Some("Notebook".into()),
        });
        missing.source_keys.insert("@api".into(), "k-unknown".into());
        missing.retarget_for_owner(Some("k-unknown"), Some("k-delphi"), &ids);
        assert!(missing.unresolved.contains("@api"));
        // Quando a identidade carrega depois, retarget resolve e libera
        ids.insert("k-unknown".into(), "tardis".into());
        missing.retarget_for_owner(None, Some("k-delphi"), &ids);
        assert!(missing.unresolved.is_empty());
        assert_eq!(missing.chosen[0].target, "tardis::api");

        // T12: Markdown inline cruzando a pílula preserva negrito nos dois lados
        let one = [api.clone()];
        let pieces = split_mention_pieces("**atenção @api agora**", &one);
        let balanced = balance_inline_markdown(&pieces);
        assert!(matches!(&balanced[0], BalancedPiece::Text(t) if t == "**atenção**"));
        assert!(matches!(&balanced[1], BalancedPiece::Mention(_)));
        assert!(matches!(&balanced[2], BalancedPiece::Text(t) if t == "**agora**"));
    }
}
