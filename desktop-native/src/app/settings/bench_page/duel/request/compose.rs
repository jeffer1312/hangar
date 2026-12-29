//! A tela de escrever: os agentes em fichas, o pedido digitado ou ditado, os anexos, o projeto e os pedidos anteriores. As
//! escolhas moram no mesmo rascunho do servidor das outras telas da Bancada.
use super::*;
use super::super::super::result::{short_name, strip_effort};
use crate::app::{composer_mic, dictation::{bench_key, voice_request}, send_button};
use crate::composer::basename;

/// Largura da coluna da tela de escrever.
const STAGE: f32 = 820.;
/// Barras da onda da voz, da mais velha para a mais nova.
const WAVE_BARS: usize = 64;

/// O que falta para o pedido ir, em palavras. Texto em branco só apaga o botão.
fn problem(choice: &RequestChoice) -> Option<String> {
    let distinct = choice.competitors.iter().collect::<HashSet<_>>().len();
    if distinct < MIN_AGENTS { return Some(tr("bench_request_pick_agents")); }
    if distinct < choice.competitors.len() { return Some(tr("bench_request_agent_repeated")); }
    (choice.text.trim().chars().count() > MAX_CHARS).then(|| fill("bench_request_long", &[("max", &MAX_CHARS.to_string())]))
}

/// O pedido escrito dá para enviar: tem texto e nada de errado.
fn complete(choice: &RequestChoice) -> bool { !choice.text.trim().is_empty() && problem(choice).is_none() }

/// O corpo do `POST requests`. O `request_id` é o do rascunho, o mesmo a cada clique até o pedido começar.
fn start_body(request_id: Option<&str>, choice: &RequestChoice) -> Option<Value> {
    if !complete(choice) { return None; }
    let mut body = json!({"request_id": request_id?, "competitors": choice.competitors, "text": choice.text.trim()});
    if let Some(project) = &choice.project { body["project"] = json!(project); }
    if !choice.files.is_empty() { body["files"] = json!(choice.files); }
    Some(body)
}

/// As alturas da onda: silêncio nas que a gravação ainda não encheu.
fn wave_heights(bars: &[f32]) -> Vec<f32> {
    let recent = &bars[bars.len().saturating_sub(WAVE_BARS)..];
    std::iter::repeat_n(0., WAVE_BARS - recent.len()).chain(recent.iter().copied()).map(|level| 6. + level.clamp(0., 1.) * 30.).collect()
}

/// Em que pé ficou um pedido da lista.
fn past_note(request: &RequestSummary) -> String {
    match &request.picked {
        Some(Picked { choice: PickChoice::Answer, name, .. }) => fill("bench_request_won", &[("name", &strip_effort(&short_name(name.trim())))]),
        Some(Picked { choice: PickChoice::Tie, .. }) => tr("bench_request_tie"),
        Some(Picked { choice: PickChoice::None, .. }) => tr("bench_request_none"),
        None if request.stage == RequestStage::Choosing => tr("bench_request_to_pick"),
        None if request.phase == RunState::Stopped => tr("bench_request_stopped"),
        None if request.phase == RunState::Interrupted => tr("bench_request_halted"),
        None => ready_count(request.answers_done as usize, request.agents as usize),
    }
}

impl Hangar {
    /// O campo do pedido, com o texto do rascunho.
    fn ensure_request_field(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        let input = match &self.settings_ui.bench.duel.request.field {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 12).submit_on_enter(true).placeholder(tr("bench_request_placeholder")));
                let changed = cx.subscribe_in(&input, window, |this: &mut Self, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        // O texto posto pela tela também avisa: só o digitado muda a escolha.
                        let bench = &this.settings_ui.bench;
                        if bench.new_run.current_request(bench.overview.ok()).text != text { this.edit_bench_request(move |choice| choice.text = text, cx); }
                        cx.notify();
                    }
                    InputEvent::PressEnter { secondary: false, shift: false } => this.send_bench_request(cx),
                    _ => {}
                });
                self.settings_ui.bench.duel.request.field = Some((input.clone(), changed));
                input
            }
        };
        if input.read(cx).value().to_string() != text { input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx)); }
        input
    }

    /// Dá para enviar: o pedido está completo e nada o segura (outra rodada, um anexo subindo, o ditado, uma troca de agente
    /// ou conta sem saldo).
    fn request_ready(&self, choice: &RequestChoice, cx: &App) -> bool {
        let bench = &self.settings_ui.bench;
        let ui = &bench.duel.request;
        if ui.start.loading || ui.files.uploading > 0 || bench.new_run.agents.busy() || bench.pill(&self.active_key()).is_some() { return false; }
        let Some((input, _)) = &ui.field else { return false };
        let mic = self.field_mic(&AnyInputState::Textarea(input.clone()), cx);
        if mic.recording || mic.transcribing || bench.new_run.ask_request().is_none() { return false; }
        // A fala à espera conta como texto: o pedido de transcrevê-la entra quando ela sobe.
        let spoken = self.dictation.sendable(&bench_key()).then(|| RequestChoice { text: format!("{} {}", choice.text, voice_request(None)), ..choice.clone() });
        if !complete(spoken.as_ref().unwrap_or(choice)) { return false; }
        !bench.new_run.no_balance(&choice.competitors, chrono::Utc::now().timestamp() as f64)
    }

    fn request_body(&self, cx: &App) -> Option<Value> {
        let bench = &self.settings_ui.bench;
        let choice = bench.new_run.current_request(bench.overview.ok());
        if !self.request_ready(&choice, cx) { return None; }
        start_body(bench.new_run.ask_request(), &choice)
    }

    /// Envia para todos: já havendo rodada (aqui ou noutro aparelho), a tela vai para ela.
    pub(super) fn send_bench_request(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        if self.dictation.sendable(&bench_key()) {
            let bench = &self.settings_ui.bench;
            if self.request_ready(&bench.new_run.current_request(bench.overview.ok()), cx) { self.attach_request_voices(cx); }
            return;
        }
        let Some(body) = self.request_body(cx) else { return };
        let seq = self.settings_ui.bench.duel.request.start.start();
        self.bench_send(reqwest::Method::POST, &["bench", "requests"], Some(body), cx, move |this: &mut Self, result, cx| {
            let (started, result) = Started::read(result, request_failure);
            let bench = &mut this.settings_ui.bench;
            if !bench.duel.request.start.finish(seq, result) { return; }
            let text = match started {
                Started::Run(id) => {
                    match id { Some(id) => bench.open_request(Some(id)), None => bench.show_live(None) }
                    // O pedido já é do servidor: o próximo começa em branco, com os mesmos agentes e projeto.
                    this.edit_bench_request(|choice| { choice.text.clear(); choice.files.clear(); }, cx);
                    "bench_request_started"
                }
                Started::Running => { bench.show_live(None); "bench_new_already_running" }
                Started::Failed => { cx.notify(); return; }
            };
            this.bench_started(text, cx);
        });
        cx.notify();
    }

    pub(super) fn render_request_new(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let connection = self.connection;
        self.ensure_bench_draft(cx);
        let bench = &self.settings_ui.bench;
        if bench.new_run.competitors_for.as_ref().is_none_or(|(at, _)| *at != connection) {
            let suite = bench.new_run.current(bench.overview.ok()).map(|choice| choice.suite).unwrap_or_default();
            self.load_bench_competitors(suite, cx);
        }
        let top = div().flex().flex_col().child(self.duel_views(window, cx));
        let new_run = &self.settings_ui.bench.new_run;
        // Os agentes de fábrica saem da lista: mexer na escolha antes de ela chegar gravaria menos agentes.
        if new_run.draft.ok().is_none() || new_run.competitors.ok().is_none() {
            return match new_run.draft.failed().or_else(|| new_run.competitors.failed()) {
                Some(error) => top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().mt(px(16.)).flex().child(self.bench_retry("bench-retry-request-draft", cx))),
                None => top.child(note(tr("loading"))),
            }.into_any_element();
        }
        let choice = new_run.current_request(self.settings_ui.bench.overview.ok());
        self.ensure_bench_agents(&choice.competitors, window, cx);
        let input = self.ensure_request_field(&choice.text, window, cx);
        let hero = div().pt(px(54.)).pb(px(26.)).flex().flex_col().gap(px(8.))
            .child(div().text_size(px(29.)).line_height(relative(1.15)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(tr("bench_request_title")))
            .child(div().max_w(px(560.)).text_size(px(15.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_request_intro")));
        let chips = self.bench_agent_chips(&choice.competitors, cx);
        let composer = self.request_composer(&choice, input, window, cx);
        let under = self.request_under(server, &choice, cx);
        top.child(div().w_full().max_w(px(STAGE)).mx_auto().flex().flex_col()
            .child(hero).child(div().mb(px(12.)).child(chips)).child(popup::anchor(div(), crate::tour::anchors::BENCH_REQUEST).child(composer)).child(under).children(self.requests_past(server, cx))).into_any_element()
    }

    /// A caixa do pedido: o texto, os anexos e os botões ou, gravando, a onda da voz.
    fn request_composer(&self, choice: &RequestChoice, input: Entity<TextareaState>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = AnyInputState::Textarea(input.clone());
        let sending = self.settings_ui.bench.duel.request.start.loading;
        let wave = self.field_wave(&field);
        let lit = wave.is_some() || input.read(cx).focus_handle(cx).is_focused(window);
        let files: Vec<Div> = choice.files.iter().enumerate().map(|(ix, file)| {
            let remove = Button::new(SharedString::from(format!("bench-request-file-{ix}"))).ghost().size(px(20.)).icon(chrome::small_icon(IconName::X, 12., theme::muted()))
                .accessibility_label(tr("attach_remove").replace("{name}", &file.name)).disabled(sending)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_request(move |choice| if ix < choice.files.len() { choice.files.remove(ix); }, cx)));
            div().max_w(px(260.)).h(px(28.)).pl(px(9.)).pr(px(4.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::inset()).flex().items_center().gap(px(6.))
                .text_size(px(12.5)).text_color(theme::muted()).child(chrome::small_icon(IconName::Paperclip, 13., theme::faint()))
                .child(div().min_w_0().truncate().child(file.name.clone())).child(remove)
        }).collect();
        let controls = match wave {
            Some((seconds, bars)) => self.request_wave(field, seconds, &bars, cx),
            None => self.request_controls(choice, field, sending, cx),
        };
        div().id("bench-request-composer").w_full().flex().flex_col().pt(px(16.)).pr(px(14.)).pb(px(11.)).pl(px(20.)).rounded(px(19.)).border_1()
            .border_color(if lit { theme::accent() } else { theme::border_strong() }).bg(theme::settings_card())
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent_dim()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.attach_request_files(paths.paths().to_vec(), cx)))
            .child(div().min_h(px(76.)).text_size(px(16.)).line_height(relative(1.5))
                .child(Textarea::new(&input).appearance(false).disabled(sending).aria_label(tr("bench_duel_own_label"))))
            .when(!files.is_empty(), |el| el.child(div().mt(px(8.)).flex().flex_wrap().gap(px(6.)).children(files)))
            .children(self.render_voices(&bench_key(), cx))
            .child(controls).into_any_element()
    }

    /// Gravando: a onda, o tempo e as duas saídas. O texto entra no campo quando a transcrição volta.
    fn request_wave(&self, field: AnyInputState, seconds: u64, bars: &[f32], cx: &mut Context<Self>) -> Div {
        let wave = div().h(px(38.)).mt(px(8.)).mb(px(2.)).flex().items_center().gap(px(3.))
            .children(wave_heights(bars).into_iter().map(|height| div().flex_1().max_w(px(5.)).h(px(height)).rounded(px(3.)).bg(theme::accent())));
        let cancelled = field.clone();
        div().flex().flex_col().child(wave).child(div().mt(px(8.)).ml(px(-8.)).flex().items_center().gap(px(4.))
            .child(press("bench-request-voice-cancel", Look::Plain).child(tr("cancel")).on_click(cx.listener(move |this, _, _, cx| { this.cancel_field_dictation(&cancelled, cx); })))
            .child(note(fill("bench_request_listening", &[("time", &crate::audio::clock(seconds as f64))])).ml(px(8.)))
            .child(div().flex_1())
            .child(chrome::light_button("bench-request-voice-done", true, cx).icon(IconName::Check).label(tr("bench_request_voice_done"))
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_field_dictation(field.clone(), window, cx)))))
    }

    fn request_controls(&self, choice: &RequestChoice, field: AnyInputState, sending: bool, cx: &mut Context<Self>) -> Div {
        let mic = self.field_mic(&field, cx);
        let label = tr(if mic.transcribing { "dictation_working" } else { "bench_request_voice" });
        let microphone = composer_mic(label.clone(), cx).size(px(36.)).rounded(px(10.)).tooltip(format!("{label} · {}", tr("dictation_shortcut")))
            .loading(mic.transcribing).disabled(sending || !mic.ready)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_field_dictation(field.clone(), window, cx)));
        let uploading = self.settings_ui.bench.duel.request.files.uploading > 0;
        let attach = chrome::icon_button("bench-request-attach", IconName::Paperclip, tr("attach"), cx).size(px(36.)).rounded(px(10.))
            .loading(uploading).disabled(sending || uploading).on_click(cx.listener(|this, _, _, cx| this.pick_request_files(cx)));
        let name = choice.project.as_deref().map(|path| basename(path).to_owned());
        let project = Press::new("bench-request-project").disabled(sending).h(px(32.)).max_w(px(280.)).px(px(10.)).rounded(px(9.)).flex().items_center().gap(px(7.))
            .text_size(px(13.)).text_color(theme::muted()).cursor_pointer().hover(|s| s.bg(theme::hover()).text_color(theme::text())).focus_visible(|s| s.bg(theme::hover()))
            .accessibility_label(name.as_ref().map_or_else(|| tr("bench_request_no_project"), |name| fill("bench_request_project", &[("name", name)])))
            .child(chrome::small_icon(IconName::Folder, 15., theme::muted()))
            .child(div().min_w_0().truncate().child(name.clone().unwrap_or_else(|| tr("bench_request_no_project"))))
            .child(chrome::small_icon(IconName::ChevronDown, 12., theme::muted()))
            .on_click(cx.listener(|this, _, window, cx| this.open_request_project(window, cx)));
        let clear = name.is_some().then(|| Button::new("bench-request-project-clear").ghost().size(px(24.)).icon(chrome::small_icon(IconName::X, 13., theme::muted()))
            .accessibility_label(tr("bench_request_project_clear")).tooltip(tr("bench_request_project_clear")).disabled(sending)
            .on_click(cx.listener(|this, _, _, cx| this.edit_bench_request(|choice| choice.project = None, cx))));
        let ready = self.request_ready(choice, cx);
        let send = send_button("bench-request-send", ready, tr("bench_request_send"), cx).size(px(38.)).tooltip(tr("bench_request_send")).loading(sending)
            .on_click(cx.listener(|this, _, _, cx| this.send_bench_request(cx)));
        div().mt(px(8.)).ml(px(-8.)).flex().items_center().gap(px(4.)).child(attach).child(microphone).child(project).children(clear).child(div().flex_1()).child(send)
    }

    /// Embaixo da caixa: para quantos vai ou o que falta, a tecla do envio e o que deu errado.
    fn request_under(&self, server: &str, choice: &RequestChoice, cx: &mut Context<Self>) -> Div {
        let bench = &self.settings_ui.bench;
        let ui = &bench.duel.request;
        let active = bench.pill(server);
        let no_balance = bench.new_run.no_balance(&choice.competitors, chrono::Utc::now().timestamp() as f64);
        let (text, warn) = match active {
            Some(run) => (one_at_a_time(run), false),
            None if ui.files.uploading > 0 => (tr("bench_request_sending_files"), false),
            None if no_balance => (tr("bench_new_no_balance"), true),
            None => problem(choice).map_or_else(|| (tr("bench_request_goes_to").replace("{count}", &choice.competitors.len().to_string()), false), |text| (text, true)),
        };
        let see = active.map(|_| quiet_link("bench-request-see-live", tr("bench_new_see_live"), false)
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.show_live(None); cx.notify(); })));
        let mic = ui.field.as_ref().and_then(|(input, _)| self.field_mic(&AnyInputState::Textarea(input.clone()), cx).error);
        // Uma releitura que falhou não tira a lista da tela, mas aparece.
        let stale = bench.new_run.competitors.failed().or_else(|| bench.new_run.draft.failed());
        let retry = stale.is_some().then(|| div().flex().child(self.bench_retry("bench-retry-request-lists", cx)));
        let problems: Vec<String> = [ui.start.failed(), bench.new_run.save_failure(), mic, stale].into_iter().flatten().chain(ui.files.errors.iter().cloned()).collect();
        div().flex().flex_col()
            .child(div().mt(px(10.)).mx(px(4.)).flex().flex_wrap().gap(px(16.)).text_size(px(12.5)).text_color(theme::faint())
                .child(div().flex_1().min_w(px(240.)).flex().flex_wrap().gap(px(8.)).when(warn, |el| el.text_color(theme::danger_text())).child(text).children(see))
                .child(div().child(tr("bench_request_keys"))))
            .when(!problems.is_empty(), |el| el.child(div().id("bench-request-problems").mt(px(14.)).flex().flex_col().gap(px(8.)).role(Role::Alert)
                .children(problems.into_iter().map(|text| settings_alert_banner(theme::Alert::Danger, text))).children(retry)))
    }

    fn requests_past(&self, server: &str, cx: &mut Context<Self>) -> Option<Div> {
        let rows: Vec<Press> = self.settings_ui.bench.past_requests(server).into_iter().map(|request| {
            let id = request.run_id.clone();
            let title = if request.title.trim().is_empty() { tr("bench_request_untitled") } else { request.title.clone() };
            let logo = request.picked.as_ref().filter(|picked| picked.choice == PickChoice::Answer).map(|picked| chrome::provider_glyph(&picked.harness, 22.));
            Press::new(SharedString::from(format!("bench-request-past-{id}"))).w_full().flex().items_center().gap(px(14.)).py(px(12.)).border_b_1().border_color(theme::border())
                .cursor_pointer().hover(|s| s.bg(theme::hover().opacity(0.4))).focus_visible(|s| s.border_color(theme::accent_focus()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(theme::text()).child(title))
                .child(div().flex_shrink_0().flex().items_center().gap(px(7.)).text_size(px(13.)).text_color(theme::muted()).children(logo).child(past_note(request)))
                .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.open_request(Some(id.clone())); cx.notify(); }))
        }).collect();
        (!rows.is_empty()).then(|| div().mt(px(40.)).flex().flex_col()
            .child(div().mb(px(6.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_request_previous"))).children(rows))
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{WAVE_BARS, past_note, problem, start_body, wave_heights};
    use crate::api::bench::RunState;
    use crate::api::bench_request::{FileRef, MAX_CHARS, PickChoice, Picked, RequestChoice, RequestStage, RequestSummary};
    use serde_json::json;

    fn choice(agents: &[&str], text: &str) -> RequestChoice {
        RequestChoice { competitors: agents.iter().map(|id| (*id).to_owned()).collect(), text: text.into(), ..Default::default() }
    }

    /// Projeto e anexos só vão quando existem; o texto vai aparado e o `request_id` é o do rascunho.
    #[test]
    fn the_send_carries_only_what_was_chosen() {
        let plain = choice(&["a", "b"], "  oi  ");
        assert_eq!(start_body(Some("q"), &plain), Some(json!({"request_id": "q", "competitors": ["a", "b"], "text": "oi"})));
        let full = RequestChoice { project: Some("/srv/app".into()), files: vec![FileRef { file: "f1".into(), name: "foto.png".into() }], ..plain.clone() };
        assert_eq!(start_body(Some("q"), &full), Some(json!({"request_id": "q", "competitors": ["a", "b"], "text": "oi", "project": "/srv/app", "files": [{"file": "f1", "name": "foto.png"}]})));
        assert_eq!(start_body(None, &plain), None, "sem o rascunho lido não há como começar");
        assert_eq!(start_body(Some("q"), &choice(&["a", "b"], " \n ")), None, "em branco não vai");
    }

    #[test]
    fn what_blocks_the_send_is_said() {
        let text = |key: &str| Some(crate::i18n::tr(key));
        assert_eq!(problem(&choice(&["a"], "oi")), text("bench_request_pick_agents"));
        assert_eq!(problem(&choice(&["a", "a"], "oi")), text("bench_request_pick_agents"), "o mesmo agente duas vezes é um só");
        assert_eq!(problem(&choice(&["a", "b", "a"], "oi")), text("bench_request_agent_repeated"));
        assert_eq!(problem(&choice(&["a", "b"], &"é".repeat(MAX_CHARS))), None, "conta letras, não bytes");
        let long = choice(&["a", "b"], &"é".repeat(MAX_CHARS + 1));
        assert!(problem(&long).unwrap().contains(&MAX_CHARS.to_string()) && start_body(Some("q"), &long).is_none());
    }

    #[test]
    fn each_past_request_says_how_it_ended() {
        crate::i18n::english_in_this_thread(false);
        let picked = |choice, name: &str| RequestSummary { stage: RequestStage::Revealed, picked: Some(Picked { choice, name: name.into(), harness: "claude".into() }), ..Default::default() };
        assert_eq!(past_note(&picked(PickChoice::Answer, "Opus 5.6")), "Você preferiu o Opus 5.6");
        assert_ne!(past_note(&picked(PickChoice::Tie, "")), past_note(&picked(PickChoice::None, "")));
        assert_eq!(past_note(&RequestSummary { stage: RequestStage::Choosing, ..Default::default() }), "Falta escolher");
        let halted = |phase| past_note(&RequestSummary { stage: RequestStage::Creating, phase, ..Default::default() });
        assert_ne!(halted(RunState::Stopped), halted(RunState::Interrupted));
    }

    #[test]
    fn the_wave_always_fills_the_line_with_the_newest_voice() {
        assert_eq!(wave_heights(&[]), vec![6.; WAVE_BARS]);
        let long: Vec<f32> = std::iter::repeat_n(0., 100).chain([1.]).collect();
        let heights = wave_heights(&long);
        assert_eq!((heights.len(), heights.last().copied()), (WAVE_BARS, Some(36.)));
    }
}
