//! A nota aberta no explorador: de onde veio, o arquivo, para quem vale, o uso pelos agentes com o minigráfico dos 7 dias
//! e as mudanças; Corrigir (no próprio texto), Fixar, Histórico, Compartilhar com a equipe e segurar para esquecer.
use super::*;
use super::super::page_kit::{Look, hold_button, hold_level, press, s2, s3, svg_icon};
use super::api::{Note, PlaceHistory};
use super::explorer::{Busy, PlaceKey};
use super::notes::{focus_ring, kind_chip, parse_when, ring, tag};
use super::places::ICON_BULB;
use chrono::{DateTime, Datelike, Local, Weekday};
use serde_json::json;

/// "agora há pouco", "há 2 h", "ontem", "seg", "10/12" ou "10/12/25", do mais perto ao mais longe.
pub(super) fn when_short(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let days = (now.date_naive() - at.date_naive()).num_days();
    if (now - at).num_minutes() < 60 && days == 0 { return tr("memory_page_when_now"); }
    if days == 0 { return tr("memory_page_when_hours").replace("{n}", &(now - at).num_hours().max(1).to_string()); }
    if days == 1 { return tr("memory_page_when_yesterday"); }
    if (2..7).contains(&days) {
        return tr(match at.weekday() {
            Weekday::Mon => "memory_page_when_mon", Weekday::Tue => "memory_page_when_tue", Weekday::Wed => "memory_page_when_wed",
            Weekday::Thu => "memory_page_when_thu", Weekday::Fri => "memory_page_when_fri", Weekday::Sat => "memory_page_when_sat",
            Weekday::Sun => "memory_page_when_sun",
        });
    }
    if at.year() == now.year() { at.format("%d/%m").to_string() } else { at.format("%d/%m/%y").to_string() }
}

/// O nome do agente como a tela mostra.
pub(super) fn provider_name(provider: &str) -> String {
    match provider {
        "omp" => "omp".into(),
        _ => {
            let mut chars = provider.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    }
}

/// Um nome de conversa legível; id (uuid, hex comprido) não diz nada a quem lê.
fn readable_conversation(name: &str) -> bool {
    let name = name.trim();
    let hexish = name.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').count() == name.len();
    !name.is_empty() && name.len() <= 48 && !(hexish && name.len() >= 16)
}

/// "De onde veio": a conversa que o resumo leu, a importação, ou o texto livre como está.
pub(super) fn evidence_line(evidence: Option<&str>, date: Option<String>) -> String {
    let Some(raw) = evidence.map(str::trim).filter(|e| !e.is_empty()) else { return tr("memory_page_from_unknown") };
    let date = date.unwrap_or_default();
    let dated = |text: String| if date.is_empty() { text.replace(" · {data}", "") } else { text.replace("{data}", &date) };
    if raw.starts_with('{') && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        && let (Some(provider), Some(conversation)) = (value["provider"].as_str(), value["conversation"].as_str()) {
        let agent = provider_name(provider);
        return if readable_conversation(conversation) {
            dated(tr("memory_page_from_conversation").replace("{conversa}", conversation.trim()).replace("{agente}", &agent))
        } else {
            dated(tr("memory_page_from_agent").replace("{agente}", &agent))
        };
    }
    if raw.starts_with("Importação ") { return dated(tr("memory_page_from_import")); }
    raw.to_owned()
}

/// O caminho do .md dentro da pasta do lugar: o id local (sem a camada) com a extensão.
pub(super) fn file_label(id: &str) -> String {
    let local = id.split_once(':').map_or(id, |(_, local)| local);
    format!("{local}.md")
}

/// A linha "Uso" da nota.
fn uses_line(reads: u64, last_at: Option<i64>, provider: Option<&str>, now: DateTime<Local>) -> String {
    if reads == 0 { return tr("memory_page_uses_none"); }
    let mut text = if reads == 1 { tr("memory_page_uses_read_one") } else { tr("memory_page_uses_read").replace("{n}", &reads.to_string()) };
    if let Some(at) = last_at.and_then(|at| DateTime::from_timestamp(at, 0)) {
        text.push_str(&tr("memory_page_uses_last").replace("{quando}", &when_short(at.with_timezone(&Local), now)));
        if let Some(provider) = provider.filter(|p| !p.is_empty()) {
            text.push_str(&tr("memory_page_uses_by").replace("{agente}", &provider_name(provider)));
        }
    }
    text
}

/// Uma linha dos fatos: o rótulo à esquerda, o valor à direita.
fn fact(label: String, value: impl IntoElement) -> Div {
    div().flex().gap(px(10.)).text_size(px(12.5))
        .child(div().w(px(110.)).flex_shrink_0().text_color(theme::faint()).child(label))
        .child(div().flex_1().min_w_0().text_color(theme::body_text()).whitespace_normal().child(value))
}

/// O texto sem os `**` e os trechos que eles marcavam, para destacar no meio da frase.
pub(super) fn bold_marked(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let (mut plain, mut ranges) = (String::new(), Vec::new());
    for (n, part) in text.split("**").enumerate() {
        let start = plain.len();
        plain.push_str(part);
        if n % 2 == 1 && !part.is_empty() { ranges.push(start..plain.len()); }
    }
    (plain, ranges)
}

/// As linhas de baixo da nota: o que cada botão faz, com o nome do botão destacado na frase.
pub(super) fn what_can(lines: Vec<String>) -> Div {
    let strong = HighlightStyle { color: Some(theme::body_text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
    div().flex().flex_col().gap(px(4.)).pt(px(12.)).border_t_1().border_color(theme::settings_card_border()).text_size(px(12.)).text_color(theme::faint())
        .children(lines.into_iter().map(move |line| {
            let (plain, ranges) = bold_marked(&line);
            div().whitespace_normal().child(StyledText::new(plain).with_highlights(ranges.into_iter().map(move |r| (r, strong))))
        }))
}

/// A caixa de confirmação entra deslizando e acendendo, como no desenho.
pub(super) fn entering(key: SharedString, el: Div, window: &mut Window, cx: &App) -> Div {
    let t = motion::enter(key, motion::PAGE_TOGGLE, window, cx);
    let still = cx.reduce_motion();
    div().relative().opacity(t).when(!still, |d| d.top(px(-4. * (1. - t)))).child(el)
}

/// O botão pequeno arredondado das ações.
pub(super) fn small(id: impl Into<ElementId>, look: Look) -> gpui_kit::base::Button {
    press(id, look).px(px(11.)).py(px(5.)).rounded_full().text_size(px(12.5))
}

/// A caixa que pergunta antes de agir: título, explicação e os dois botões.
pub(super) fn confirm_box(title: String, text: String, cancel: AnyElement, go: AnyElement) -> Div {
    div().flex().flex_col().gap(px(10.)).px(px(14.)).py(px(12.)).rounded(px(12.)).bg(s2()).shadow(vec![ring(theme::settings_card_border())])
        .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(title))
        .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text))
        .child(div().flex().justify_end().gap(px(8.)).child(cancel).child(go))
}

impl Hangar {
    pub(super) fn render_memory_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pane = div().flex().flex_col().min_w_0();
        if self.settings_ui.memory_page.explorer.place == Some(PlaceKey::Team) {
            return pane.child(self.render_memory_team_detail(window, cx));
        }
        let ex = &self.settings_ui.memory_page.explorer;
        let Some((listed, read)) = ex.current() else { return pane.child(empty_detail()) };
        let note = read.map_or(&listed.note, |r| &r.note).clone();
        let reads = listed.uses.reads.max(read.map_or(0, |r| r.uses.uses.reads));
        let (last_at, provider) = read.map_or((listed.uses.last_at, listed.uses.last_provider.clone()), |r| (r.uses.uses.last_at, r.uses.uses.last_provider.clone()));
        let days: Vec<u32> = read.map(|r| r.uses.days.clone()).unwrap_or_default();
        let file = read.map(|r| r.file.clone());
        let now = Local::now();
        let updated = parse_when(&note.updated_at);
        let place = ex.place.clone();
        let project_label = match &place { Some(PlaceKey::Project(id)) => ex.project(id).map(|p| p.label.clone()).unwrap_or_default(), _ => String::new() };
        let applies = match &place {
            Some(PlaceKey::Project(_)) => tr("memory_page_applies_project").replace("{projeto}", &project_label),
            Some(PlaceKey::Knowledge) => tr("memory_page_applies_knowledge"),
            _ => tr("memory_page_applies_personal"),
        };
        let changes = if note.revision > 1 { tr("memory_page_changes_many").replace("{n}", &note.revision.to_string()) } else { tr("memory_page_changes_one") };
        let busy = ex.busy;
        let share = matches!(place, Some(PlaceKey::Project(_))) && ex.team_supported();
        let ask_replace = ex.ask_replace;
        let failure = ex.failure.clone();
        let history = ex.history.clone();
        let editor = ex.editor.clone();
        let hold_key = format!("note:{}", note.id);
        let holding = ex.hold.as_ref().is_some_and(|h| h.key == hold_key);
        let level_hold = ex.hold.as_ref().filter(|h| h.key == hold_key).map(|h| h.since);
        let level_released = ex.released.as_ref().filter(|(k, _, _)| *k == hold_key).map(|(_, at, level)| (*at, *level));
        let local = file.as_deref().and_then(|f| self.memory_local_path(f)).is_some();

        let mut spark = None;
        if reads > 0 && days.len() == 7 {
            let top = days.iter().copied().max().unwrap_or(0).max(1) as f32;
            let bar = theme::border_strong().blend(theme::accent().opacity(0.6));
            spark = Some(div().flex_shrink_0().ml(px(8.)).mb(px(3.)).h(px(14.)).flex().items_end().gap(px(2.)).children(days.iter().map(|d| {
                let ratio = (*d as f32 / top).clamp(0.12, 1.);
                div().w(px(3.)).h(px(14. * ratio)).rounded(px(1.)).bg(bar)
            })));
        }
        let uses = div().flex().items_end().gap(px(2.)).child(div().min_w_0().whitespace_normal().child(uses_line(reads, last_at, provider.as_deref(), now))).children(spark);
        let file_value = div().flex().flex_wrap().items_center().gap(px(6.)).min_w_0()
            .child(div().min_w_0().max_w_full().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(s2()).font_family(theme::MONO).text_size(px(11.5)).text_color(theme::body_text())
                .whitespace_normal().child(file_label(&note.id)))
            .children(file.map(|path| div().id("memory-detail-open-file").px(px(2.)).text_size(px(12.)).text_color(theme::accent_text()).cursor_pointer()
                .hover(|s| s.underline()).child(tr(if local { "memory_page_open" } else { "memory_page_copy_path" }))
                .on_click(cx.listener(move |this, _, _, cx| this.memory_open_or_copy(path.clone(), cx)))));
        let facts = div().flex().flex_col().gap(px(8.)).px(px(14.)).py(px(12.)).rounded(px(12.)).bg(s2()).shadow(vec![ring(theme::settings_card_border())])
            // Depois de corrigida, a data da nota é a da correção, não a de onde ela veio.
            .child(fact(tr("memory_page_fact_source"), evidence_line(note.evidence.as_deref(),
                updated.filter(|_| note.revision <= 1).map(|d| d.format("%d/%m").to_string()))))
            .child(fact(tr("memory_page_fact_file"), file_value))
            .child(fact(tr("memory_page_fact_applies"), applies))
            .child(fact(tr("memory_page_fact_uses"), uses))
            .child(fact(tr("memory_page_fact_changes"), changes));

        let text = match &editor {
            Some(input) => {
                let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
                div().px(px(12.)).py(px(10.)).rounded(px(10.)).bg(theme::page_backdrop()).shadow(focus_ring(focused)).text_size(px(13.5))
                    .child(Textarea::new(input).appearance(false).aria_label(tr("memory_page_fix_label")))
            }
            None => div().text_size(px(13.5)).line_height(relative(1.6)).text_color(theme::body_text()).whitespace_normal().child(note.body.clone()),
        };
        let editing = editor.is_some();
        let fix = small("memory-detail-fix", if editing { Look::Primary } else { Look::Plain }).disabled(busy.is_some())
            .child(tr(if busy == Some(Busy::Save) { "memory_page_saving" } else if editing { "memory_page_fix_save" } else { "memory_page_fix" }))
            .on_click(cx.listener(|this, _, window, cx| if this.settings_ui.memory_page.explorer.editor.is_some() { this.memory_save_fix(cx) } else { this.memory_start_fix(window, cx) }));
        let pin = small("memory-detail-pin", Look::Plain).disabled(busy.is_some())
            .child(tr(if note.pinned { "memory_page_unpin" } else { "memory_page_pin" }))
            .on_click(cx.listener(|this, _, _, cx| this.memory_toggle_pin(cx)));
        let history_el = match history {
            Some(Ok(notes)) => div().text_size(px(12.)).text_color(theme::faint()).child(history_line(note.revision, &notes)).into_any_element(),
            Some(Err(error)) => div().text_size(px(12.)).text_color(theme::danger_text()).child(error).into_any_element(),
            None => small("memory-detail-history", Look::Ghost).disabled(busy.is_some()).child(tr("memory_page_history"))
                .on_click(cx.listener(|this, _, _, cx| this.memory_history(cx))).into_any_element(),
        };
        let share_el = share.then(|| small("memory-detail-share", Look::Ghost).disabled(busy.is_some())
            .child(tr(if busy == Some(Busy::Share) { "memory_page_sharing" } else { "memory_page_share" }))
            .on_click(cx.listener(|this, _, _, cx| this.memory_share(false, cx))));
        let level = hold_level(level_hold, level_released, window, cx);
        let forget = hold_button(SharedString::from(format!("memory-detail-forget-{}", note.id)), tr("memory_page_forget_hold"),
            tr("memory_page_forget_label").replace("{titulo}", &note.title), level, holding, window, cx,
            move |this: &mut Hangar, focus, window, cx| this.memory_start_hold(hold_key.clone(), focus, window, cx),
            |this: &mut Hangar, cx| this.memory_stop_hold(cx));
        let acts = div().flex().flex_wrap().items_center().gap(px(6.))
            .child(fix).child(pin).child(history_el).children(share_el).child(forget.ml_auto());
        let replace = ask_replace.then(|| confirm_box(tr("memory_page_replace_title"), tr("memory_page_replace_text"),
            small("memory-detail-replace-no", Look::Ghost).child(tr("memory_page_cancel"))
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.explorer.ask_replace = false; cx.notify(); })).into_any_element(),
            small("memory-detail-replace-yes", Look::Primary).child(tr("memory_page_replace_go"))
                .on_click(cx.listener(|this, _, _, cx| this.memory_share(true, cx))).into_any_element()));
        let replace = replace.map(|el| entering(SharedString::from(format!("memory-detail-replace-{}", note.id)), el, window, cx));
        let what = what_can(vec![tr("memory_page_what_fix"), tr("memory_page_what_pin"), tr("memory_page_what_forget")]);
        pane.child(div().flex().flex_col().gap(px(14.)).px(px(24.)).py(px(22.))
            .child(div().flex().items_center().gap(px(8.)).child(kind_chip(&note.kind)).when(note.pinned, |el| el.child(tag(tr("memory_page_pinned"), true))))
            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).text_color(theme::text()).whitespace_normal().child(note.title.clone()))
            .child(text)
            .child(facts)
            .children(failure.map(|f| div().text_size(px(12.5)).text_color(theme::danger_text()).whitespace_normal().child(f)))
            .child(acts)
            .children(replace)
            .child(what))
    }

    fn memory_start_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(body) = self.settings_ui.memory_page.explorer.current().map(|(l, r)| r.map_or(&l.note, |r| &r.note).body.clone()) else { return };
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 14).default_value(body));
        input.update(cx, |input, cx| input.focus(window, cx));
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.editor, ex.failure) = (Some(input), None);
        cx.notify();
    }

    /// A nota atual como o servidor quer na gravação, com o texto novo.
    fn memory_current_note(&self) -> Option<Note> {
        self.settings_ui.memory_page.explorer.current().map(|(l, r)| r.map_or(&l.note, |r| &r.note).clone())
    }

    /// A nota voltou do servidor: a lista e a leitura passam a mostrar a revisão nova.
    fn memory_note_saved(&mut self, note: Note) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        if let Some(item) = ex.list.notes.iter_mut().find(|n| n.note.id == note.id) { item.note = note.clone(); }
        if let Some(Ok(read)) = ex.read.value.as_mut() && read.note.id == note.id { read.note = note; }
    }

    fn memory_save_fix(&mut self, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let (Some(editor), Some(note)) = (ex.editor.clone(), self.memory_current_note()) else { return };
        let body = editor.read(cx).value().trim().to_owned();
        if body.is_empty() {
            self.settings_ui.memory_page.explorer.failure = Some(tr("memory_page_fix_empty"));
            cx.notify();
            return;
        }
        let draft = json!({"id": note.id, "expected_revision": note.revision, "title": note.title, "body": body, "kind": note.kind,
            "evidence": note.evidence, "pinned": note.pinned, "validity": note.validity});
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Save), None);
        cx.notify();
        self.memory_place_post(json!({"action": "save", "note": draft}), cx, |this, result, cx| {
            this.settings_ui.memory_page.explorer.busy = None;
            match parse_note(result) {
                Ok(note) => {
                    this.memory_note_saved(note);
                    this.settings_ui.memory_page.explorer.editor = None;
                    this.memory_page_toast(tr("memory_page_fixed"), cx);
                }
                Err(error) => this.settings_ui.memory_page.explorer.failure = Some(error),
            }
            cx.notify();
        });
    }

    fn memory_toggle_pin(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.memory_current_note() else { return };
        let pinned = !note.pinned;
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Pin), None);
        cx.notify();
        self.memory_place_post(json!({"action": "pin", "id": note.id, "pinned": pinned, "expected_revision": note.revision}), cx, move |this, result, cx| {
            this.settings_ui.memory_page.explorer.busy = None;
            match parse_note(result) {
                Ok(note) => {
                    this.memory_note_saved(note);
                    this.memory_page_toast(tr(if pinned { "memory_page_pinned_toast" } else { "memory_page_unpinned_toast" }), cx);
                }
                Err(error) => this.settings_ui.memory_page.explorer.failure = Some(error),
            }
            cx.notify();
        });
    }

    fn memory_history(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.memory_current_note() else { return };
        self.settings_ui.memory_page.explorer.busy = Some(Busy::History);
        cx.notify();
        self.memory_place_post(json!({"action": "history", "id": note.id}), cx, |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            ex.history = Some(result.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|v| serde_json::from_value::<PlaceHistory>(v).map(|h| h.notes).map_err(|_| tr("invalid_response"))));
            cx.notify();
        });
    }

    /// Prepara o rascunho da equipe com esta nota; com rascunho no projeto, pergunta antes de trocar.
    fn memory_share(&mut self, replace: bool, cx: &mut Context<Self>) {
        let Some(note) = self.memory_current_note() else { return };
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure, ex.ask_replace) = (Some(Busy::Share), None, false);
        cx.notify();
        self.memory_place_post(json!({"action": "share", "id": note.id, "replace": replace}), cx, |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(_) => {
                    ex.team.reset();
                    this.memory_page_toast(tr("memory_page_shared"), cx);
                    this.load_memory_places(cx);
                }
                Err(error) if error.code.as_deref() == Some("memory_team_draft_exists") => ex.ask_replace = true,
                Err(error) => ex.failure = Some(tr("memory_page_share_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }

    /// Segurou até o fim: some de todas as máquinas, e a linha sai da lista.
    pub(super) fn memory_forget(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(note) = self.memory_current_note().filter(|n| n.id == id) else { return };
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Forget), None);
        cx.notify();
        self.memory_place_post(json!({"action": "forget", "id": id, "expected_revision": note.revision, "confirm": true}), cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(_) => {
                    ex.leaving = Some((id.clone(), Instant::now()));
                    let gone = id.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(200)).await;
                        let _ = this.update(cx, |this, cx| {
                            let ex = &mut this.settings_ui.memory_page.explorer;
                            ex.list.notes.retain(|n| n.note.id != gone);
                            ex.list.total = ex.list.total.saturating_sub(1);
                            ex.leaving = None;
                            if ex.selected.as_deref() == Some(gone.as_str()) { ex.selected = None; ex.read.reset(); }
                            cx.notify();
                        });
                    }).detach();
                    this.memory_page_toast(tr("memory_page_forgotten"), cx);
                    this.memory_counts_changed(cx);
                }
                Err(error) => ex.failure = Some(tr("memory_page_forget_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }
}

/// A nota de uma resposta `{note}`; conflito vira o aviso de que ela mudou noutro lugar.
fn parse_note(result: Result<serde_json::Value, Failure>) -> Result<Note, String> {
    match result {
        Ok(value) => serde_json::from_value::<Note>(value["note"].clone()).map_err(|_| tr("invalid_response")),
        Err(error) if error.code.as_deref() == Some("memory_conflict") => Err(tr("memory_page_conflict")),
        Err(error) => Err(Hangar::fetch_failure(&error)),
    }
}

/// "Versão 3 (atual) · versão 2 de 10/12", ou só a atual quando não há outra.
fn history_line(revision: u64, notes: &[Note]) -> String {
    let mut text = tr("memory_page_history_current").replace("{n}", &revision.to_string());
    if let Some(previous) = notes.iter().filter(|n| n.revision < revision).max_by_key(|n| n.revision) {
        let date = parse_when(&previous.updated_at).map(|d| d.format("%d/%m").to_string()).unwrap_or_default();
        text.push_str(&tr("memory_page_history_previous").replace("{n}", &previous.revision.to_string()).replace("{data}", &date));
    }
    text
}

/// Nenhuma nota escolhida (o lugar vazio, ou a nota acabou de ser esquecida).
fn empty_detail() -> Div {
    div().flex_1().min_h(px(240.)).p(px(30.)).flex().items_center().justify_center()
        .child(div().flex().flex_col().items_center().text_size(px(13.)).text_color(theme::faint()).text_center()
            .child(div().size(px(44.)).mb(px(10.)).rounded(px(14.)).bg(s3()).flex().items_center().justify_center().child(svg_icon(ICON_BULB, 20., theme::muted())))
            .child(div().mb(px(4.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(tr("memory_page_pick_note")))
            .children(tr("memory_page_pick_note_text").lines().map(|line| div().child(line.to_owned())).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::{bold_marked, evidence_line, file_label, provider_name, when_short};
    use chrono::{Local, TimeZone};

    #[test]
    fn the_time_of_a_note_reads_from_near_to_far() {
        crate::i18n::english_in_this_thread(false);
        let now = Local.with_ymd_and_hms(2026, 12, 16, 15, 0, 0).unwrap();
        let at = |d: i64, h: i64| now - chrono::Duration::days(d) - chrono::Duration::hours(h);
        assert_eq!(when_short(at(0, 0), now), "agora há pouco");
        assert_eq!(when_short(at(0, 2), now), "há 2 h");
        assert_eq!(when_short(at(1, 0), now), "ontem");
        // 16/12/2026 é quarta: dois dias antes, segunda.
        assert_eq!(when_short(at(2, 0), now), "seg");
        assert_eq!(when_short(at(10, 0), now), "06/12");
        assert_eq!(when_short(at(400, 0), now), "11/11/25");
    }

    #[test]
    fn where_it_came_from_translates_the_conversation_and_the_import() {
        crate::i18n::english_in_this_thread(false);
        let summary = r#"{"provider":"claude","conversation":"hangar-assistente-proativo","first":"a","last":"b","sources":[]}"#;
        assert_eq!(evidence_line(Some(summary), Some("12/12".into())), "conversa hangar-assistente-proativo · 12/12");
        let by_id = r#"{"provider":"codex","conversation":"0b7e6d2c-1f00-4a9e-9a55-3a2f5e1c9d11"}"#;
        assert_eq!(evidence_line(Some(by_id), Some("12/12".into())), "uma conversa no Codex · 12/12");
        assert_eq!(evidence_line(Some("Importação 4f2a"), Some("02/12".into())), "importada · 02/12");
        assert_eq!(evidence_line(Some("AGENTS.md"), None), "AGENTS.md");
        assert_eq!(evidence_line(None, None), "sem origem registrada");
    }

    #[test]
    fn the_marked_words_are_highlighted_without_the_marks() {
        let (plain, ranges) = bold_marked("Um agente pode **preparar** um rascunho; só você **publica**.");
        assert_eq!(plain, "Um agente pode preparar um rascunho; só você publica.");
        assert_eq!(ranges.iter().map(|r| &plain[r.clone()]).collect::<Vec<_>>(), ["preparar", "publica"]);
        assert_eq!(bold_marked("sem marca").1.len(), 0);
    }

    #[test]
    fn the_file_is_the_local_id_with_the_extension() {
        assert_eq!(file_label("decisions/build-pesado"), "decisions/build-pesado.md");
        assert_eq!(file_label("pessoal:notes/curtas"), "notes/curtas.md");
        assert_eq!(provider_name("claude"), "Claude");
        assert_eq!(provider_name("omp"), "omp");
    }
}
