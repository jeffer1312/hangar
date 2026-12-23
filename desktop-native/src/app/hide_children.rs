//! "Esconder filhas na borda da aba" vale em todas as máquinas e aparelhos do dono: o servidor guarda a escolha e a manda
//! no evento `hide_children` da lista. O `row-layout.json` daqui fica com a última conhecida, para abrir já no jeito certo.
use super::*;
use crate::row_layout::{self, RowOption, View};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
struct Choice {
    enabled: bool,
    /// 0: ninguém escolheu ainda.
    stamp: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Rest,
    Show(bool),
    /// `offer`: a que este computador já tinha, que não pisa em outra.
    Send { enabled: bool, offer: bool },
}

#[derive(Clone, Copy)]
enum Answer {
    Kept(Choice),
    NoRoute,
    /// `another`: há outra máquina para tentar.
    Refused { another: bool },
}

/// `seen`: o maior carimbo conhecido, sem o que esta própria tela gravou antes, que pode vir de um relógio adiantado.
#[derive(Clone, Copy)]
struct Change { enabled: bool, at: i64, seen: i64 }

/// Um envio por vez: enquanto ele não volta, o que chega dos servidores fica anotado, sem desfazer a troca na tela.
#[derive(Default)]
pub(super) struct HideChildren {
    /// O que vale nos servidores; antes de algum responder, o que a tela mostrava antes da primeira troca.
    confirmed: Option<bool>,
    stamp: i64,
    /// Troca feita aqui que nenhum servidor guardou ainda.
    wanted: Option<Change>,
    sending: bool,
    /// Máquinas que mandaram o evento: a que não manda é antiga e não tem a rota.
    routes: HashSet<String>,
    /// As que falharam nesta troca.
    failed: HashSet<String>,
}

impl HideChildren {
    fn next(&mut self) -> Step {
        if self.sending { return Step::Rest; }
        // A troca ainda não gravada perde para a escolha feita depois dela em outro aparelho.
        self.wanted = self.wanted.filter(|change| self.stamp <= change.at.max(change.seen));
        if let Some(change) = self.wanted { return Step::Send { enabled: change.enabled, offer: false }; }
        self.confirmed.map_or(Step::Rest, Step::Show)
    }

    /// Cada máquina manda a que tem, e a que esteve desligada manda uma velha: só a mais nova vale.
    fn accept(&mut self, choice: Choice) {
        if choice.stamp > self.stamp { (self.stamp, self.confirmed) = (choice.stamp, Some(choice.enabled)); }
    }

    fn received(&mut self, machine: &str, choice: Choice, shown: bool) -> Step {
        self.routes.insert(machine.to_owned());
        self.failed.remove(machine);
        self.accept(choice);
        if self.stamp == 0 && self.wanted.is_none() && !self.sending && shown { return Step::Send { enabled: true, offer: true }; }
        self.next()
    }

    fn chosen(&mut self, enabled: bool, at: i64) -> Step {
        self.confirmed.get_or_insert(!enabled);
        self.wanted = Some(Change { enabled, at, seen: self.stamp });
        self.failed.clear();
        self.next()
    }

    /// Diz também se a troca feita aqui foi recusada e volta ao que era.
    fn answered(&mut self, machine: &str, enabled: bool, offer: bool, answer: Answer) -> (Step, bool) {
        self.sending = false;
        let current = !offer && self.wanted.is_some_and(|change| change.enabled == enabled);
        let waits = match answer {
            Answer::Kept(choice) => {
                self.accept(choice);
                self.failed.clear();
                if let Some(change) = &mut self.wanted { change.seen = self.stamp; }
                false
            }
            Answer::NoRoute => { self.routes.remove(machine); true }
            Answer::Refused { another } => {
                if current && another { self.failed.insert(machine.to_owned()); } else { self.failed.clear(); }
                another
            }
        };
        if current && !waits { self.wanted = None; }
        (self.next(), current && matches!(answer, Answer::Refused { another: false }))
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
        let step = self.hide_children.chosen(enabled, chrono::Utc::now().timestamp_millis());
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

    /// A ativa antes; fora as que já falharam nesta troca e `except`.
    fn hide_children_machine(&self, except: Option<&str>, cx: &App) -> Option<(String, Api)> {
        let state = &self.hide_children;
        self.auto_hide_machines(cx).into_iter()
            .filter(|(key, ..)| state.routes.contains(key) && !state.failed.contains(key) && except != Some(key.as_str()))
            .find_map(|(key, _, api)| Some((key, api.ok()?)))
    }

    /// Grava numa máquina do dono que tenha a rota, e ela repassa às outras. Sem nenhuma, a troca vale só neste
    /// computador e espera a primeira que aparecer.
    fn send_hide_children(&mut self, enabled: bool, offer: bool, cx: &mut Context<Self>) {
        let Some((machine, api)) = self.hide_children_machine(None, cx) else { return };
        self.hide_children.sending = true;
        let body = json!({"enabled": enabled, "if_absent": offer, "known": self.hide_children.stamp});
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(api.server_send(reqwest::Method::PUT, &["hide-children"], Some(body), 15).await); });
        cx.spawn(async move |this, cx| {
            let Ok(result) = result.await else { return };
            let _ = this.update(cx, |this, cx| {
                let mut reason = String::new();
                let another = this.hide_children_machine(Some(&machine), cx).is_some();
                let answer = match result {
                    Ok(reply) => Choice::deserialize(&reply).map_or_else(|_| { reason = tr("invalid_response"); Answer::Refused { another } }, Answer::Kept),
                    Err(error) if api::route_missing(&error) => Answer::NoRoute,
                    Err(error) => { reason = Self::fetch_failure(&error); Answer::Refused { another } }
                };
                if !reason.is_empty() { crate::log_line(&format!("hide_children: {reason}")); }
                let (step, refused) = this.hide_children.answered(&machine, enabled, offer, answer);
                this.hide_children_step(step, cx);
                if refused { this.row_layout_not_saved(reason); }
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
    use super::{Answer, Choice, HideChildren, Step};

    const EMPTY: Choice = Choice { enabled: false, stamp: 0 };
    const NOW: i64 = 250;
    const REFUSED: Answer = Answer::Refused { another: false };

    fn sent(enabled: bool, stamp: i64) -> Choice { Choice { enabled, stamp } }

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
        let step = state.chosen(true, NOW);
        sending(&mut state, step, true);
        assert_eq!(state.chosen(false, NOW), Step::Rest, "um envio por vez");
        let (step, refused) = state.answered("pc", true, false, REFUSED);
        assert!(!refused, "já há outra troca na fila");
        sending(&mut state, step, false);
        assert_eq!(state.answered("pc", false, false, REFUSED), (Step::Show(false), true));
    }

    #[test]
    fn an_answer_or_event_never_undoes_a_newer_change_on_screen() {
        let mut state = HideChildren::default();
        let step = state.chosen(true, NOW);
        sending(&mut state, step, true);
        state.chosen(false, NOW);
        assert_eq!(state.received("vps", sent(true, 150), false), Step::Rest);
        let (step, _) = state.answered("pc", true, false, Answer::Kept(sent(true, 300)));
        sending(&mut state, step, false);
        assert_eq!(state.answered("pc", false, false, Answer::Kept(sent(false, 301))), (Step::Show(false), false));
    }

    #[test]
    fn a_retry_never_undoes_what_another_device_chose_meanwhile() {
        let mut state = HideChildren::default();
        let step = state.chosen(true, NOW);
        sending(&mut state, step, true);
        assert_eq!(state.received("vps", sent(false, 300), true), Step::Rest);
        assert_eq!(state.answered("pc", true, false, Answer::Refused { another: true }), (Step::Show(false), false));
    }

    #[test]
    fn a_change_no_machine_could_keep_waits_for_one_that_can() {
        let mut state = HideChildren::default();
        let step = state.chosen(true, NOW);
        sending(&mut state, step, true);
        assert_eq!(state.answered("antiga", true, false, Answer::NoRoute), (Step::Send { enabled: true, offer: false }, false));
        assert_eq!(state.received("vps", sent(false, 200), true), Step::Send { enabled: true, offer: false });
        assert_eq!(state.received("vps", sent(false, 300), true), Step::Show(false), "escolhida depois, em outro aparelho");
    }

    #[test]
    fn a_change_goes_to_the_next_machine_before_giving_up() {
        let mut state = HideChildren::default();
        let step = state.chosen(true, NOW);
        sending(&mut state, step, true);
        let (step, refused) = state.answered("pc", true, false, Answer::Refused { another: true });
        assert!(!refused && state.failed.contains("pc"));
        sending(&mut state, step, true);
        assert_eq!(state.answered("vps", true, false, REFUSED), (Step::Show(false), true));
        assert!(state.failed.is_empty(), "a próxima troca tenta todas de novo");
    }
}
