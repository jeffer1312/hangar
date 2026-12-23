//! "Esconder filhas na borda da aba" vale em todas as máquinas e aparelhos do dono: o servidor guarda a escolha e a manda
//! no evento `hide_children` da lista. O `row-layout.json` daqui fica com a última conhecida, para abrir já no jeito certo.
use super::*;
use crate::row_layout::{self, RowOption, View};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
struct Choice { configured: bool, enabled: bool, stamp: i64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Rest,
    Show(bool),
    /// `offer`: a que este computador já tinha, que não pisa em outra.
    Send { enabled: bool, offer: bool },
}

#[derive(Clone, Copy)]
enum Answer { Kept(Choice), NoRoute, Refused }

/// Um envio por vez: enquanto ele não volta, o que chega dos servidores fica anotado, sem desfazer a troca na tela.
#[derive(Default)]
pub(super) struct HideChildren {
    /// O que vale nos servidores; antes de algum responder, o que a tela mostrava antes da primeira troca.
    confirmed: Option<bool>,
    stamp: i64,
    /// Troca feita aqui que nenhum servidor guardou ainda.
    wanted: Option<bool>,
    sending: bool,
    /// Máquinas que mandaram o evento: a que não manda é antiga e não tem a rota.
    routes: HashSet<String>,
}

impl HideChildren {
    fn next(&self) -> Step {
        if self.sending { return Step::Rest; }
        if let Some(enabled) = self.wanted { return Step::Send { enabled, offer: false }; }
        self.confirmed.map_or(Step::Rest, Step::Show)
    }

    /// Cada máquina manda a que tem, e a que esteve desligada manda uma velha: só a mais nova vale.
    fn accept(&mut self, choice: Choice) {
        if choice.stamp > self.stamp { (self.stamp, self.confirmed) = (choice.stamp, Some(choice.enabled)); }
    }

    fn received(&mut self, machine: &str, choice: Choice, shown: bool) -> Step {
        self.routes.insert(machine.to_owned());
        if choice.configured { self.accept(choice); }
        else if self.stamp == 0 && self.wanted.is_none() && !self.sending && shown { return Step::Send { enabled: true, offer: true }; }
        self.next()
    }

    fn chosen(&mut self, enabled: bool) -> Step {
        self.confirmed.get_or_insert(!enabled);
        self.wanted = Some(enabled);
        self.next()
    }

    /// Diz também se a troca feita aqui foi recusada e volta ao que era.
    fn answered(&mut self, machine: &str, enabled: bool, offer: bool, answer: Answer) -> (Step, bool) {
        self.sending = false;
        let current = !offer && self.wanted == Some(enabled);
        match answer {
            Answer::Kept(choice) => self.accept(choice),
            Answer::NoRoute => { self.routes.remove(machine); }
            Answer::Refused => {}
        }
        if current && !matches!(answer, Answer::NoRoute) { self.wanted = None; }
        (self.next(), current && matches!(answer, Answer::Refused))
    }
}

fn hidden() -> bool { row_layout::shared().tabs.options.hide_child_tags }

impl Hangar {
    /// `None` = texto que não se leu; `Some(true)` = as abas mudaram.
    pub(super) fn hide_children_event(&mut self, machine: &str, data: &Value, cx: &mut Context<Self>) -> Option<bool> {
        let choice = Choice::deserialize(data).ok()?;
        let before = hidden();
        let step = self.hide_children.received(machine, choice, before);
        self.hide_children_step(step, cx);
        Some(hidden() != before)
    }

    /// Troca feita no editor, já na tela.
    pub(super) fn choose_hide_children(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let step = self.hide_children.chosen(enabled);
        self.hide_children_step(step, cx);
    }

    fn hide_children_step(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Rest => {}
            Step::Show(enabled) => if hidden() != enabled {
                let mut next = row_layout::get();
                next.set_option(View::Tabs, RowOption::HideChildTags, enabled);
                self.save_row_layout(row_layout::set(next, None).generation);
            },
            Step::Send { enabled, offer } => self.send_hide_children(enabled, offer, cx),
        }
    }

    /// Grava numa máquina do dono que tenha a rota, e ela repassa às outras. Sem nenhuma, a troca vale só neste
    /// computador e espera a primeira que aparecer.
    fn send_hide_children(&mut self, enabled: bool, offer: bool, cx: &mut Context<Self>) {
        let Some((machine, api)) = self.auto_hide_machines(cx).into_iter()
            .filter(|(key, ..)| self.hide_children.routes.contains(key))
            .find_map(|(key, _, api)| Some((key, api.ok()?))) else { return };
        self.hide_children.sending = true;
        let body = json!({"enabled": enabled, "if_absent": offer, "known": self.hide_children.stamp});
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(api.server_send(reqwest::Method::PUT, &["hide-children"], Some(body), 15).await); });
        cx.spawn(async move |this, cx| {
            let Ok(result) = result.await else { return };
            let _ = this.update(cx, |this, cx| {
                let mut reason = String::new();
                let answer = match result {
                    Ok(reply) => Choice::deserialize(&reply).map_or_else(|_| { reason = tr("invalid_response"); Answer::Refused }, Answer::Kept),
                    Err(error) if api::route_missing(&error) => Answer::NoRoute,
                    Err(error) => { reason = Self::fetch_failure(&error); Answer::Refused }
                };
                if !reason.is_empty() { crate::log_line(&format!("hide_children: {reason}")); }
                let (step, refused) = this.hide_children.answered(&machine, enabled, offer, answer);
                this.hide_children_step(step, cx);
                if refused { this.row_layout_not_saved(reason); }
                this.redraw(panes::Area::Nav, cx);
                cx.notify();
            });
        }).detach();
    }

    /// Notificação da janela: a recusa pode chegar com o editor já fechado.
    fn row_layout_not_saved(&self, reason: String) {
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::RowLayoutSaved(Err(reason)) }).await; });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: Choice = Choice { configured: false, enabled: false, stamp: 0 };

    fn sent(enabled: bool, stamp: i64) -> Choice { Choice { configured: true, enabled, stamp } }

    /// O que o app faz ao mandar.
    fn sending(state: &mut HideChildren, step: Step, enabled: bool) {
        assert_eq!(step, Step::Send { enabled, offer: false });
        state.sending = true;
    }

    #[test]
    fn only_the_newest_choice_changes_the_tabs() {
        let mut state = HideChildren::default();
        assert_eq!(state.received("pc", sent(true, 200), false), Step::Show(true));
        assert_eq!(state.received("vps", sent(false, 100), true), Step::Show(true), "a máquina que esteve desligada não traz a velha de volta");
        assert_eq!(state.received("vps", sent(false, 300), true), Step::Show(false));
    }

    #[test]
    fn this_computer_offers_its_choice_only_while_nobody_chose() {
        assert_eq!(HideChildren::default().received("pc", EMPTY, true), Step::Send { enabled: true, offer: true });
        assert_eq!(HideChildren::default().received("pc", EMPTY, false), Step::Rest);
        let mut state = HideChildren::default();
        state.received("pc", sent(true, 200), false);
        assert_eq!(state.received("vps", EMPTY, true), Step::Show(true));
    }

    #[test]
    fn a_refused_change_goes_back_to_what_the_servers_have() {
        let mut state = HideChildren::default();
        let step = state.chosen(true);
        sending(&mut state, step, true);
        assert_eq!(state.chosen(false), Step::Rest, "um envio por vez");
        let (step, refused) = state.answered("pc", true, false, Answer::Refused);
        assert!(!refused, "já há outra troca na fila");
        sending(&mut state, step, false);
        assert_eq!(state.answered("pc", false, false, Answer::Refused), (Step::Show(false), true));
    }

    #[test]
    fn an_answer_or_event_never_undoes_a_newer_change_on_screen() {
        let mut state = HideChildren::default();
        let step = state.chosen(true);
        sending(&mut state, step, true);
        state.chosen(false);
        assert_eq!(state.received("vps", sent(true, 150), false), Step::Rest);
        let (step, _) = state.answered("pc", true, false, Answer::Kept(sent(true, 200)));
        sending(&mut state, step, false);
        assert_eq!(state.answered("pc", false, false, Answer::Kept(sent(false, 201))), (Step::Show(false), false));
    }

    #[test]
    fn a_change_no_machine_could_keep_waits_for_one_that_can() {
        let mut state = HideChildren::default();
        let step = state.chosen(true);
        sending(&mut state, step, true);
        assert_eq!(state.answered("antiga", true, false, Answer::NoRoute), (Step::Send { enabled: true, offer: false }, false));
        assert_eq!(state.received("vps", sent(false, 200), true), Step::Send { enabled: true, offer: false });
    }
}
