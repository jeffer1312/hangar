//! O modo noite dentro da conversa: a nota da escolha feita sem o dono, com o Trocar, e a contagem na pergunta aberta.
use super::*;
use std::cell::RefCell;

/// O servidor recusa resposta maior que isto.
const ANSWER_CHARS: usize = 2000;
/// A releitura depois de uma pergunta aparecer: o servidor põe o prazo nela na próxima volta dele.
const DEADLINE_WAIT: Duration = Duration::from_secs(6);

pub(in crate::app) fn is_night_choice(event: &ChatEvent) -> bool {
    event.notice_meta.as_ref().and_then(|meta| meta.get("kind")).and_then(Value::as_str) == Some("night_choice")
}

/// A noite e a escolha que a nota traz.
fn choice_of(event: &ChatEvent) -> Option<(String, NightChoice)> {
    let meta = event.notice_meta.as_ref()?;
    let text = |field: &str| meta.get(field).and_then(Value::as_str).map(str::to_owned);
    let options = meta.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    Some((text("report_id")?, NightChoice { id: text("choice_id")?, at: meta.get("at").and_then(Value::as_f64).unwrap_or_default(),
        question: text("question").unwrap_or_default(), answer: text("answer"), options, changed_to: text("changed_to"), ..Default::default() }))
}

/// O que a nota diz: a opção seguida (ou a pergunta, quando a sessão decidiu) e como foi.
fn note_text(choice: &NightChoice) -> (String, String) {
    let time = local(choice.at).map(|at| calc::clock(&at)).unwrap_or_default();
    let what = choice.answer.clone().unwrap_or_else(|| choice.question.clone());
    let how = match (&choice.changed_to, &choice.answer) {
        (Some(answer), _) => tr_shared("night_note_changed", &[("answer", answer)]),
        (None, Some(_)) => tr_shared("night_note_recommended", &[("time", &time)]),
        (None, None) => tr_shared("night_note_decided", &[("time", &time)]),
    };
    (what, how)
}

/// A resposta a mandar: a opção marcada ou, depois delas, o texto livre.
fn chosen(options: &[String], picked: Option<usize>, typed: &str) -> Option<String> {
    let picked = picked?;
    if let Some(option) = options.get(picked) { return Some(option.clone()); }
    let typed = typed.trim();
    (!typed.is_empty() && typed.chars().count() <= ANSWER_CHARS).then(|| typed.to_owned())
}

/// Quanto falta e se há recomendada; prazo que já passou não conta.
fn deadline(machine: &Machine, name: &str) -> Option<(f64, bool)> {
    let session = machine.sessions().iter().find(|session| session.name == name && session.included)?;
    Some((session.deadline? - machine.now(), session.recommended)).filter(|(left, _)| *left > 0.)
}

impl Hangar {
    pub(in crate::app) fn render_night_note(&self, event: &ChatEvent, cx: &mut Context<Self>) -> AnyElement {
        let Some((report, choice)) = choice_of(event) else { return div().into_any_element() };
        let server = self.open_server();
        let acting = self.night.acting(&server, &report, &choice.id);
        let (what, how) = note_text(&choice);
        let failed = match acting { Some(Acting::Failed(why)) => Some(why.clone()), _ => None };
        let busy = acting == Some(&Acting::Busy);
        // Na sessão de convite a troca não é minha: a nota fica só para ler.
        let mine = self.night.machine(&server).is_some();
        let change = mine.then(|| Button::new(SharedString::from(format!("night-note-{report}-{}", choice.id))).ghost().xsmall().flex_shrink_0().loading(busy).disabled(busy)
            .accessibility_label(tr_shared("night_change", &[]))
            .child(div().text_size(px(13.5)).text_color(theme::accent_text()).child(tr_shared("night_change", &[])))
            .on_click(cx.listener(move |this, _, window, cx| this.open_night_change(server.clone(), report.clone(), choice.clone(), window, cx))));
        div().w_full().flex().flex_col()
            .child(div().w_full().min_h(px(40.)).px(px(13.)).flex().items_center().gap(px(9.)).rounded(px(10.)).border_1()
                .border_color(theme::accent().opacity(0.35)).bg(theme::text().opacity(0.05)).text_size(px(13.5)).text_color(theme::text())
                .child(chrome::small_icon(IconName::Moon, 15., theme::accent_text()))
                .child(div().min_w_0().truncate().child(what))
                .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).font_features(tabular()).child(how))
                .children(change))
            .children(failed.map(|why| div().mt(px(4.)).px(px(13.)).text_size(px(12.5)).text_color(theme::warning_text()).whitespace_normal().child(why)))
            .into_any_element()
    }

    /// Trocar a escolha: as outras opções da pergunta e a resposta livre.
    pub(super) fn open_night_change(&mut self, server: String, report: String, choice: NightChoice, window: &mut Window, cx: &mut Context<Self>) {
        let options: Rc<[String]> = calc::other_options(&choice).into();
        let free = options.len();
        // Sem outra opção na pergunta só resta escrever.
        let picked = Rc::new(Cell::new((free == 0).then_some(0)));
        let typed = Rc::new(RefCell::new(String::new()));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("night_change_other", &[])));
        self.night._change_events = Some(cx.subscribe_in(&input, window, {
            let typed = typed.clone();
            move |_, input, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) {
                *typed.borrow_mut() = input.read(cx).value().to_string();
                window.refresh();
            }
        }));
        let body = {
            let (options, picked, question) = (options.clone(), picked.clone(), choice.question.clone());
            move |_: &mut Window, _: &mut App| {
                let row = |at: usize, label: String| {
                    let (picked, input) = (picked.clone(), input.clone());
                    Radio::new(SharedString::from(format!("night-option-{at}"))).label(label).checked(picked.get() == Some(at)).on_click(move |_, window, cx| {
                        picked.set(Some(at));
                        if at == free { input.update(cx, |input, cx| input.focus(window, cx)); }
                        window.refresh();
                    })
                };
                div().flex().flex_col().gap(px(10.)).text_size(px(13.5))
                    .child(div().text_color(theme::muted()).whitespace_normal().child(question.clone()))
                    .children(options.iter().enumerate().map(|(at, option)| row(at, option.clone())))
                    .child(row(free, tr_shared("night_change_other", &[])))
                    .when(picked.get() == Some(free), |el| el.child(Input::new(&input).w_full().aria_label(tr_shared("night_change_other", &[]))))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr_shared("night_change_hint", &[])))
                    .into_any_element()
            }
        };
        let enabled = { let (options, picked, typed) = (options.clone(), picked.clone(), typed.clone()); move || chosen(&options, picked.get(), &typed.borrow()).is_some() };
        let weak = cx.entity().downgrade();
        chrome::confirm_dialog(window, cx, px(460.), px(230. + 30. * free as f32), Some(tr_shared("night_change_title", &[])), Rc::new(body), Rc::new(enabled),
            tr_shared("night_change_send", &[]), None, |dialog| dialog, move |_, cx| {
                let Some(answer) = chosen(&options, picked.get(), &typed.borrow()) else { return false };
                let action = NightAction::Change { id: report.clone(), item: choice.id.clone(), answer };
                let _ = weak.update(cx, |this, cx| this.night_act(server.clone(), action, cx));
                true
            });
    }

    /// A contagem acima da pergunta aberta. `ask` diz qual é a pergunta: numa nova o prazo guardado ainda é o da anterior.
    /// `area` é onde ela está desenhada, a única que o relógio redesenha.
    pub(in crate::app) fn night_countdown(&mut self, server: &str, name: &str, ask: &str, area: panes::Area, window: &mut Window, cx: &mut Context<Self>)
        -> Option<AnyElement> {
        let machine = self.night.machine(server).filter(|machine| machine.on())?;
        let since = self.night.asked.get(ask).copied();
        let Some((left, recommended)) = deadline(machine, name).filter(|_| since.is_some_and(|since| machine.at.is_some_and(|at| at > since))) else {
            if since.is_none() { self.night_asked(ask.to_owned(), window, cx); }
            return None;
        };
        self.night_tick(area, cx);
        let title = tr_shared(if recommended { "night_ask_recommended" } else { "night_ask_decide" }, &[("time", &crate::audio::clock(left.ceil()))]);
        Some(div().w_full().px(px(14.)).py(px(12.)).rounded(px(12.)).border_1().border_color(theme::accent().opacity(0.35)).bg(theme::accent().opacity(0.08))
            .text_size(px(13.5)).text_color(theme::text())
            .child(div().font_weight(FontWeight::BOLD).font_features(tabular()).text_color(theme::accent_text()).whitespace_normal().child(title))
            .child(div().whitespace_normal().child(tr_shared("night_ask_hint", &[]))).into_any_element())
    }

    /// Pergunta nova: lê agora e, para o servidor que ainda não tinha o prazo, mais uma vez.
    fn night_asked(&mut self, ask: String, window: &mut Window, cx: &mut Context<Self>) {
        self.night.asked.insert(ask, Instant::now());
        cx.spawn_in(window, async move |this, cx| {
            for wait in [Duration::ZERO, DEADLINE_WAIT] {
                cx.background_executor().timer(wait).await;
                if this.update_in(cx, |this, window, cx| if !this.night.busy { this.night_read(window, cx); }).is_err() { break; }
            }
        }).detach();
    }

    /// A contagem só anda enquanto está na tela: cada desenho dela marca o segundo seguinte.
    fn night_tick(&mut self, area: panes::Area, cx: &mut Context<Self>) {
        let waiting = self.night.ticking != panes::AreaSet::NONE;
        self.night.ticking |= panes::AreaSet::from_area(area);
        if waiting { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                let marked = std::mem::take(&mut this.night.ticking);
                for area in [panes::Area::Bottom, panes::Area::Side] { if marked.contains(area) { this.redraw(area, cx); } }
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn event(meta: Value) -> ChatEvent { ChatEvent { notice_meta: meta.as_object().cloned(), ..Default::default() } }

    #[test]
    fn the_note_carries_the_night_and_the_choice() {
        let note = event(json!({"kind": "night_choice", "report_id": "n-1", "choice_id": "c-1", "at": 100.0, "question": "Qual?", "answer": "A",
            "options": ["A", "B"], "changed_to": null}));
        assert!(is_night_choice(&note));
        let (report, choice) = choice_of(&note).unwrap();
        assert_eq!((report.as_str(), choice.id.as_str(), choice.answer.as_deref(), choice.changed_to.as_deref()), ("n-1", "c-1", Some("A"), None));
        assert_eq!(calc::other_options(&choice), ["B"]);
        assert_eq!(note_text(&choice).0, "A");
        assert_eq!(note_text(&NightChoice { answer: None, ..choice }).0, "Qual?", "sem opção seguida a nota mostra a pergunta");
    }

    #[test]
    fn a_note_without_its_ids_has_nothing_to_change() {
        assert!(choice_of(&event(json!({"kind": "night_choice", "question": "Qual?"}))).is_none());
        assert!(!is_night_choice(&event(json!({"kind": "auto_continue"}))));
    }

    #[test]
    fn a_free_answer_needs_text() {
        let options = ["B".to_owned()];
        assert_eq!(chosen(&options, Some(0), "").as_deref(), Some("B"));
        assert_eq!(chosen(&options, Some(1), "  outra  ").as_deref(), Some("outra"));
        assert!(chosen(&options, Some(1), "  ").is_none() && chosen(&options, None, "outra").is_none());
        assert!(chosen(&options, Some(1), &"x".repeat(ANSWER_CHARS + 1)).is_none());
    }

    #[test]
    fn only_a_running_deadline_of_an_included_session_counts() {
        let session = |included, deadline| NightSession { name: "site".into(), included, deadline, recommended: true, ..Default::default() };
        let machine = |s| Machine { view: Some(NightView { now: 100., sessions: vec![s], ..Default::default() }), ..Default::default() };
        assert_eq!(deadline(&machine(session(true, Some(160.))), "site"), Some((60., true)));
        assert!(deadline(&machine(session(true, Some(90.))), "site").is_none());
        assert!(deadline(&machine(session(false, Some(160.))), "site").is_none());
        assert!(deadline(&machine(session(true, None)), "site").is_none() && deadline(&machine(session(true, Some(160.))), "docs").is_none());
    }
}
