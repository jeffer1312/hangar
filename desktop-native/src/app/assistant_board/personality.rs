//! A personalidade na folha Aparência: as três prontas e o texto próprio, que mora no `personality.md` da máquina dona.
use super::super::*;
use super::look::read_body;
use super::model::Change;
use super::super::page::TYPING_PAUSE;
use gpui_kit::base::Button as Press;
use hangar_api::assistant::PERSONALITY_API;
use hangar_assistant_look::{PERSONALITY_MAX, Personality, PersonalityText};

const CHOICES: [(Personality, &str); 4] = [(Personality::Direct, "assistant_personality_direct"), (Personality::Cheerful, "assistant_personality_cheerful"),
    (Personality::Calm, "assistant_personality_calm"), (Personality::Own, "assistant_personality_own")];

#[derive(Clone, Debug, PartialEq)]
enum Trouble {
    Unread(String),
    Unsaved(String),
    /// O texto mudou na dona enquanto se escrevia outro aqui: a pessoa escolhe qual fica.
    Moved,
}

impl Trouble {
    fn text(&self) -> String {
        match self {
            Self::Unread(error) | Self::Unsaved(error) => tr_shared("assistant_personality_failed", &[("error", error)]),
            Self::Moved => tr_shared("assistant_personality_moved", &[]),
        }
    }
}

/// O texto que está na dona e o andamento dele; o digitado fica no campo, que nada aqui apaga.
#[derive(Default)]
struct Script {
    saved: Option<PersonalityText>,
    /// Os textos mandados sem resposta certa: achado na dona, um deles saiu daqui, e não de outro lugar.
    lost: Vec<String>,
    reading: bool,
    saving: bool,
    trouble: Option<Trouble>,
}

impl Script {
    /// Chegou o texto da dona. Devolve o que pôr no campo, quando nada se escreveu por cima do anterior.
    fn arrived(&mut self, now: PersonalityText, typed: &str) -> Option<String> {
        self.reading = false;
        let before = self.saved.replace(now.clone());
        let moved = before.as_ref().is_some_and(|before| before.rev != now.rev);
        let ours = self.lost.contains(&now.text);
        // Com outro `rev` na dona, nenhum envio anterior entra mais.
        if moved { self.lost.clear(); }
        // O que voltou ao texto de antes depois de mandar outro também foi escrito aqui.
        let untouched = !ours && typed == before.as_ref().map_or("", |text| text.text.as_str());
        if untouched || typed == now.text {
            self.trouble = None;
            return (typed != now.text).then_some(now.text);
        }
        if moved && !ours { self.trouble = Some(Trouble::Moved); }
        else if ours || matches!(self.trouble, Some(Trouble::Unread(_))) { self.trouble = None; }
        None
    }

    /// A gravação que falhou diz mais do que a leitura depois dela, e com o texto na tela a releitura não avisa.
    fn unread(&mut self, reason: String) {
        self.reading = false;
        if self.saved.is_none() { self.trouble.get_or_insert(Trouble::Unread(reason)); }
    }

    fn can_save(&self, typed: &str) -> bool {
        !self.saving && self.trouble != Some(Trouble::Moved) && typed.chars().count() <= PERSONALITY_MAX && self.saved.as_ref().is_some_and(|saved| saved.text != typed)
    }

    /// Começa a gravar: o `rev` sobre o qual o texto vale.
    fn start(&mut self, typed: &str) -> Option<String> {
        if !self.can_save(typed) { return None; }
        (self.saving, self.reading, self.trouble) = (true, false, None);
        self.lost.push(typed.to_owned());
        self.saved.as_ref().map(|saved| saved.rev.clone())
    }

    fn kept(&mut self, text: PersonalityText) {
        (self.saving, self.saved) = (false, Some(text));
        self.lost.clear();
    }

    /// `uncertain`: sem resposta certa, o texto pode ter entrado.
    fn failed(&mut self, reason: String, uncertain: bool) {
        (self.saving, self.trouble) = (false, Some(Trouble::Unsaved(reason)));
        if !uncertain { self.lost.pop(); }
    }

    /// Escolheu o daqui: ele vale sobre o que está na dona.
    fn keep_mine(&mut self) { self.trouble = None; }

    /// Escolheu o da dona, no lugar do digitado.
    fn take_theirs(&mut self) -> Option<String> {
        self.trouble = None;
        self.saved.as_ref().map(|saved| saved.text.clone())
    }
}

/// O campo do texto próprio de uma máquina dona. Fica guardado com a folha fechada e quando a dona troca, e grava na máquina dele.
pub(super) struct Editor {
    input: Entity<TextareaState>,
    window: AnyWindowHandle,
    script: Script,
    /// A resposta de um pedido anterior não conta.
    seq: u64,
    /// Sobe a cada tecla: a pausa de uma anterior não grava.
    typing: u64,
    /// Uma gravação falhou: a leitura que vem depois diz se isso ainda vale, e então a pessoa é avisada.
    unsaved: bool,
    _events: [Subscription; 2],
}

impl Editor {
    fn put(&self, text: String, cx: &mut App) {
        let (input, window) = (self.input.clone(), self.window);
        cx.defer(move |cx| { let _ = cx.update_window(window, |_, window, cx| input.update(cx, |input, cx| input.set_value(text, window, cx))); });
    }
}

impl Hangar {
    /// Abre o campo da dona de agora.
    pub(super) fn open_personality(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant.owner.clone() else { return };
        if !self.assistant.board.editors.contains_key(&owner) {
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10).placeholder(tr_shared("assistant_personality_placeholder", &[])));
            // A página é guardada: a contagem só acompanha o que se digita se ela for redesenhada.
            let redraw = cx.observe(&input, |this, _, cx| this.redraw(panes::Area::Assistant, cx));
            let key = owner.clone();
            let typed = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { this.personality_typed(&key, cx); });
            let editor = Editor { input, window: window.window_handle(), script: Script::default(), seq: 0, typing: 0, unsaved: false, _events: [redraw, typed] };
            self.assistant.board.editors.insert(owner, editor);
        }
        self.refresh_personality(cx);
    }

    /// Relê o texto enquanto a folha o mostra.
    pub(super) fn refresh_personality(&mut self, cx: &mut Context<Self>) {
        if let Some(owner) = self.assistant.owner.clone().filter(|owner| self.personality_in_sight(owner)) { self.load_personality(&owner, cx); }
    }

    /// O campo da máquina `owner` está à vista.
    fn personality_in_sight(&self, owner: &str) -> bool {
        self.assistant.owner.as_deref() == Some(owner) && self.assistant.board.sheet && self.assistant_board_shown() && self.board_look().personality == Personality::Own
    }

    fn personality_api(&self, owner: &str) -> Option<Api> {
        self.assistant.machines.iter().find(|m| m.key == owner).map(|m| m.api.clone()).or_else(|| self.machine_api(owner))
    }

    fn personality_typed(&mut self, owner: &str, cx: &mut Context<Self>) {
        let Some(editor) = self.assistant.board.editors.get_mut(owner) else { return };
        editor.typing += 1;
        let (owner, typing) = (owner.to_owned(), editor.typing);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if this.assistant.board.editors.get(&owner).is_some_and(|editor| editor.typing == typing) { this.save_personality(&owner, cx); }
            });
        }).detach();
    }

    fn load_personality(&mut self, owner: &str, cx: &mut Context<Self>) {
        let api = self.personality_api(owner).ok_or_else(|| self.machine_error(owner));
        // A gravação em curso relê quando acabar.
        let Some(editor) = self.assistant.board.editors.get_mut(owner).filter(|editor| !editor.script.saving) else { return };
        let api = match api {
            Ok(api) => api,
            Err(reason) => { editor.script.unread(reason); return self.warn_personality(owner, cx); }
        };
        editor.seq += 1;
        editor.script.reading = true;
        let (seq, owner) = (editor.seq, owner.to_owned());
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "look", "personality"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, cx| {
            let Some(editor) = this.assistant.board.editors.get_mut(&owner).filter(|editor| editor.seq == seq) else { return };
            match result.and_then(|value| read_body::<PersonalityText>("personality", value)) {
                Ok(text) => {
                    let typed = editor.input.read(cx).value();
                    if let Some(text) = editor.script.arrived(text, &typed) { editor.put(text, cx); }
                }
                Err(error) => {
                    crate::log_line(&format!("assistant: personality not read: {}", error.detail));
                    editor.script.unread(Self::assistant_failure(&error));
                }
            }
            // O que se digitou durante a gravação, ou com a dona fora do ar, ainda não foi.
            if editor.script.trouble.is_none() && editor.script.can_save(&editor.input.read(cx).value()) { this.save_personality(&owner, cx); }
            this.warn_personality(&owner, cx);
        });
    }

    fn save_personality(&mut self, owner: &str, cx: &mut Context<Self>) {
        let api = self.personality_api(owner).ok_or_else(|| self.machine_error(owner));
        let Some(editor) = self.assistant.board.editors.get_mut(owner) else { return };
        let text = editor.input.read(cx).value().to_string();
        let Some(rev) = editor.script.start(&text) else { return };
        editor.seq += 1;
        editor.unsaved = false;
        let api = match api {
            Ok(api) => api,
            Err(reason) => {
                editor.script.failed(reason, false);
                editor.unsaved = true;
                return self.warn_personality(owner, cx);
            }
        };
        let (seq, owner, body) = (editor.seq, owner.to_owned(), json!({ "rev": rev, "text": text }));
        let send = async move { api.server_send(reqwest::Method::PUT, &["assistant", "look", "personality"], Some(body), TIMEOUT).await };
        run_no_window(&self.runtime, send, cx, move |this: &mut Self, result, cx| {
            let Some(editor) = this.assistant.board.editors.get_mut(&owner).filter(|editor| editor.seq == seq) else { return };
            match result.and_then(|value| read_body("personality", value)) {
                Ok(text) => editor.script.kept(text),
                Err(error) => {
                    editor.script.failed(Self::assistant_failure(&error), error.uncertain || error.status.is_none());
                    editor.unsaved = true;
                }
            }
            // A recusa e a resposta perdida não dizem o que ficou lá.
            this.load_personality(&owner, cx);
        });
        cx.notify();
    }

    /// A gravação que falhou com o campo fora da vista avisa fora da página.
    fn warn_personality(&mut self, owner: &str, cx: &mut Context<Self>) {
        let seen = self.personality_in_sight(owner);
        let Some(editor) = self.assistant.board.editors.get_mut(owner) else { return };
        if std::mem::take(&mut editor.unsaved) && !seen && let Some(trouble) = &editor.script.trouble {
            let (window, notice) = (editor.window, format!("{}: {}", tr_shared("assistant_personality_title", &[]), trouble.text()));
            cx.defer(move |cx| { let _ = cx.update_window(window, |_, window, cx| window.push_notification(Notification::error(notice), cx)); });
        }
        cx.notify();
    }

    fn retry_personality(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(editor) = self.assistant.board.editors.get(&owner) else { return };
        if editor.script.can_save(&editor.input.read(cx).value()) { self.save_personality(&owner, cx); } else { self.load_personality(&owner, cx); }
        cx.notify();
    }

    /// Entre o texto daqui e o que outro lugar gravou no meio.
    fn choose_personality_text(&mut self, mine: bool, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(editor) = self.assistant.board.editors.get_mut(&owner) else { return };
        if mine {
            editor.script.keep_mine();
            self.save_personality(&owner, cx);
        } else if let Some(text) = editor.script.take_theirs() { editor.put(text, cx); }
        cx.notify();
    }

    /// As quatro escolhas e, na própria, o campo; nada com a dona anterior a `PERSONALITY_API`. `locked`: o arquivo da aparência está
    /// quebrado e recusa a troca.
    pub(super) fn render_personality(&self, chosen: Personality, locked: bool, cx: &mut Context<Self>) -> Option<Div> {
        self.assistant_owner().and_then(|owner| owner.api_level).filter(|level| *level >= PERSONALITY_API)?;
        let choices = div().flex().flex_wrap().gap(px(8.)).children(CHOICES.into_iter().map(|(choice, name)| {
            let (selected, label) = (choice == chosen, tr_shared(name, &[]));
            Press::new(SharedString::from(name)).h(px(34.)).px(px(12.)).flex().items_center().rounded(px(10.)).border_1().cursor_pointer()
                .border_color(if selected { theme::accent() } else { theme::border() }).bg(if selected { theme::accent_dim() } else { theme::raised() })
                .text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
                .accessibility_label(label.clone()).aria_selected(selected).disabled(locked).focus_visible(|s| s.opacity(0.8))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.board_look().personality == choice { return; }
                    this.change_look(Change::Personality(choice), cx);
                    this.refresh_personality(cx);
                }))
        }));
        Some(div().flex().flex_col().gap(px(10.)).child(choices).when(chosen == Personality::Own, |el| el.children(self.render_personality_text(cx))))
    }

    fn render_personality_text(&self, cx: &mut Context<Self>) -> Option<Div> {
        let editor = self.assistant.board.editors.get(self.assistant.owner.as_ref()?)?;
        let script = &editor.script;
        let typed = editor.input.read(cx).value();
        let count = typed.chars().count();
        let over = count > PERSONALITY_MAX;
        let trouble = script.trouble.as_ref().map(|trouble| {
            let choice = |id: &'static str, label: &str| Button::new(id).small().outline().label(tr_shared(label, &[]));
            let buttons = match trouble {
                Trouble::Unread(_) | Trouble::Unsaved(_) => vec![
                    Button::new("assistant-personality-retry").small().outline().label(tr("retry")).loading(script.reading).on_click(cx.listener(|this, _, _, cx| this.retry_personality(cx)))],
                Trouble::Moved => vec![
                    choice("assistant-personality-mine", "assistant_personality_keep_mine").on_click(cx.listener(|this, _, _, cx| this.choose_personality_text(true, cx))),
                    choice("assistant-personality-theirs", "assistant_personality_take_theirs").on_click(cx.listener(|this, _, _, cx| this.choose_personality_text(false, cx)))],
            };
            // O que outro lugar gravou aparece antes da escolha.
            let theirs = script.saved.as_ref().filter(|saved| *trouble == Trouble::Moved && !saved.text.is_empty())
                .map(|saved| div().text_color(theme::muted()).whitespace_normal().line_clamp(6).child(saved.text.clone()));
            div().flex().flex_col().items_start().gap(px(8.)).text_size(px(13.))
                .child(div().id("assistant-personality-trouble").role(Role::Alert).w_full().text_color(theme::warning_text()).whitespace_normal().child(trouble.text()))
                .children(theirs).child(div().flex().flex_wrap().gap(px(8.)).children(buttons))
        });
        // Antes da primeira leitura não se sabe o que há lá, e escrever por cima o perderia.
        if script.saved.is_none() {
            return Some(div().children(trouble.or_else(|| Some(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"))))));
        }
        let field = div().w_full().px(px(10.)).py(px(8.)).rounded(px(10.)).border_1().border_color(if over { theme::warning() } else { theme::border_strong() })
            .bg(theme::inset()).text_size(px(13.5)).text_color(theme::text())
            .child(Textarea::new(&editor.input).appearance(false).aria_label(tr_shared("assistant_personality_label", &[])));
        let waiting = script.saving || script.saved.as_ref().is_some_and(|saved| *saved.text != *typed);
        let status = if over { tr_shared("assistant_personality_too_long", &[]) } else if trouble.is_some() { String::new() }
            else { tr_shared(if waiting { "assistant_page_saving" } else { "assistant_page_saved_auto" }, &[]) };
        let under = div().flex().items_start().gap(px(10.)).text_size(px(12.5)).text_color(if over { theme::warning_text() } else { theme::muted() })
            .child(div().flex_1().min_w_0().whitespace_normal().child(status))
            .child(div().font_features(chrome::tabular()).child(tr_shared("assistant_page_count", &[("count", &count.to_string()), ("max", &PERSONALITY_MAX.to_string())])));
        Some(div().flex().flex_col().gap(px(8.)).child(field).child(under).children(trouble))
    }
}

#[cfg(test)]
mod tests {
    use super::{PERSONALITY_MAX, PersonalityText, Script, Trouble};

    fn text(rev: &str, text: &str) -> PersonalityText { PersonalityText { text: text.into(), rev: rev.into() } }

    fn read(rev: &str, saved: &str) -> Script {
        let mut script = Script::default();
        script.arrived(text(rev, saved), "");
        script
    }

    #[test]
    fn the_text_of_the_machine_fills_a_field_nobody_touched() {
        let mut script = Script::default();
        assert_eq!(script.arrived(text("r1", "Fale pouco."), ""), Some("Fale pouco.".into()));
        assert_eq!(script.arrived(text("r2", "Fale muito."), "Fale pouco."), Some("Fale muito.".into()), "mudou em outro aparelho");
        assert_eq!(script.trouble, None);
    }

    #[test]
    fn what_was_typed_survives_a_failed_save_and_goes_again() {
        let mut script = read("r1", "Fale pouco.");
        assert_eq!(script.start("Me chame de Ana.").as_deref(), Some("r1"));
        script.failed("sem rede".into(), true);
        script.unread("sem rede".into());
        assert_eq!(script.trouble, Some(Trouble::Unsaved("sem rede".into())));
        assert_eq!(script.arrived(text("r1", "Fale pouco."), "Me chame de Ana."), None, "o campo fica como está");
        assert_eq!(script.trouble, Some(Trouble::Unsaved("sem rede".into())), "voltou a rede, mas o texto não foi gravado");
        assert_eq!(script.start("Me chame de Ana.").as_deref(), Some("r1"));
        script.kept(text("r2", "Me chame de Ana."));
        assert_eq!((script.trouble.clone(), script.can_save("Me chame de Ana.")), (None, false));
    }

    #[test]
    fn a_save_without_answer_that_landed_is_not_another_device() {
        let mut script = read("r1", "");
        script.start("Me chame de Ana.");
        script.failed("sem resposta".into(), true);
        assert_eq!(script.arrived(text("r2", "Me chame de Ana."), "Me chame de Ana. E seja breve."), None);
        assert_eq!(script.trouble, None);
        assert_eq!(script.start("Me chame de Ana. E seja breve.").as_deref(), Some("r2"));
    }

    #[test]
    fn every_save_without_answer_is_remembered() {
        let mut script = read("r1", "Fale pouco.");
        script.start("Me chame de Ana.");
        script.failed("sem resposta".into(), true);
        script.start("Me chame de Bia.");
        script.failed("mudou".into(), false);
        assert_eq!(script.arrived(text("r2", "Me chame de Ana."), "Me chame de Bia."), None);
        assert_eq!(script.trouble, None, "é o primeiro envio, que tinha entrado");
        assert_eq!(script.start("Me chame de Bia.").as_deref(), Some("r2"));
    }

    #[test]
    fn going_back_to_the_old_text_after_a_lost_save_is_kept() {
        let mut script = read("r1", "Fale pouco.");
        script.start("Me chame de Ana.");
        script.failed("sem resposta".into(), true);
        assert_eq!(script.arrived(text("r2", "Me chame de Ana."), "Fale pouco."), None, "o campo fica como está");
        assert_eq!(script.start("Fale pouco.").as_deref(), Some("r2"), "e vai por cima do envio que entrou");
    }

    #[test]
    fn a_text_refused_here_and_written_elsewhere_is_from_elsewhere() {
        let mut script = read("r1", "Fale pouco.");
        script.start("Me chame de Ana.");
        script.failed("recusado".into(), false);
        assert_eq!(script.arrived(text("r2", "Me chame de Ana."), "Fale pouco."), Some("Me chame de Ana.".into()));
    }

    #[test]
    fn a_text_changed_elsewhere_waits_for_a_choice() {
        let mut script = read("r1", "Fale pouco.");
        script.start("Me chame de Ana.");
        script.failed("mudou".into(), false);
        assert_eq!(script.arrived(text("r2", "Fale muito."), "Me chame de Ana."), None);
        assert_eq!(script.trouble, Some(Trouble::Moved));
        assert_eq!(script.start("Me chame de Ana."), None, "a pausa na digitação não grava por cima");
        script.keep_mine();
        assert_eq!(script.start("Me chame de Ana.").as_deref(), Some("r2"), "escolheu o daqui");
        script.failed("mudou".into(), false);
        script.arrived(text("r3", "Fale alto."), "Me chame de Ana.");
        assert_eq!(script.take_theirs().as_deref(), Some("Fale alto."));
        assert!(script.trouble.is_none() && !script.can_save("Fale alto."));
    }

    #[test]
    fn a_text_over_the_limit_or_before_the_first_reading_is_not_sent() {
        assert!(!Script::default().can_save("Fale pouco."));
        let script = read("r1", "");
        assert!(script.can_save(&"é".repeat(PERSONALITY_MAX)));
        assert!(!script.can_save(&"é".repeat(PERSONALITY_MAX + 1)));
    }

    #[test]
    fn a_read_failure_shows_until_a_reading_works() {
        let mut script = Script::default();
        script.unread("sem rede".into());
        assert_eq!(script.trouble, Some(Trouble::Unread("sem rede".into())));
        script.arrived(text("r1", ""), "");
        assert_eq!(script.trouble, None);
        script.unread("sem rede".into());
        assert_eq!(script.trouble, None, "com o texto na tela, a releitura não avisa");
    }
}
