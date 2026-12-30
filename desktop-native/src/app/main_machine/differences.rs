//! O que Configurações › Máquinas diz da máquina principal: a frase de cada linha, o painel do alto (o que falta decidir, conflitos
//! e falhas) e os dois controles da máquina (tornar principal, receber ou não).
use super::*;
use super::stage;
use crate::{api::machine_send as missing, app::settings::section_head};
use gpui_kit::component::switch::Switch;
use rules::Reply;

#[derive(Default)]
pub(super) struct Panel {
    busy: bool,
    error: Option<String>,
    /// O erro já foi à tela: antes disso, nada o apaga.
    shown: std::cell::Cell<bool>,
}

impl Panel {
    pub(super) fn asked(&mut self) {
        self.busy = true;
        self.forget_shown();
    }

    pub(super) fn failed(&mut self, error: String) {
        self.forget_shown();
        self.error = Some(match self.error.take() { Some(unseen) if unseen != error => format!("{unseen}\n{error}"), _ => error });
    }

    fn forget_shown(&mut self) { if self.shown.take() { self.error = None; } }

    /// O erro, para desenhar agora.
    fn show(&self) -> Option<String> {
        self.shown.set(self.error.is_some());
        self.error.clone()
    }

    pub(super) fn answered(&mut self) { self.busy = false; }

    /// Um pedido às máquinas ainda não voltou.
    pub(super) fn busy(&self) -> bool { self.busy }
}

/// O que a linha de uma máquina diz sobre a principal.
pub(in crate::app) struct MachineNote { pub text: String, pub color: Hsla, pub pill: Option<(String, Hsla, Hsla)> }

impl MachineNote {
    pub(in crate::app) fn spoken(&self) -> String {
        match &self.pill { Some((pill, ..)) => format!("{pill}. {}", self.text), None => self.text.clone() }
    }

    pub(in crate::app) fn chip(&self) -> Option<Div> { self.pill.clone().map(|(text, ink, fill)| pill(text, ink, fill)) }
}

fn warning_pill(text: String) -> (String, Hsla, Hsla) { (text, theme::warning_text(), theme::warning().opacity(0.16)) }

impl Hangar {
    /// Há uma principal escolhida, e mais de uma máquina.
    pub(in crate::app) fn main_machine_chosen(&self) -> bool { self.main_machine.progress.is_some() }

    /// O que espera um toque em Máquinas: algo a decidir ou só a enviar.
    pub(in crate::app) fn machines_waiting(&self) -> Option<String> {
        let m = &self.main_machine;
        if m.differences.is_empty() { return None; }
        Some(if m.reads.keys().any(|server| missing::machine_decides(&m.reads, server)) { rules::pending_text() } else { tr_shared("main_machine_send_missing", &[]) })
    }

    /// `ids`: as entradas deste aparelho que são a mesma máquina.
    pub(in crate::app) fn main_machine_note(&self, ids: &[String]) -> Option<MachineNote> {
        let m = &self.main_machine;
        let machine = m.progress.as_ref()?.machines.iter().find(|machine| ids.contains(&machine.server))?;
        let text = |key: &str| tr_shared(key, &[]);
        let or = |reason: &str, key: &str| if reason.is_empty() { text(key) } else { reason.to_owned() };
        let count = if machine.role == MachineRole::Receives { missing::machine_send_count(&m.reads, &machine.server) } else { 0 };
        let (line, color) = match machine.state {
            state if count > 0 && state != MachineState::Sending && machine.reason.is_empty() => (missing::machine_send_count_text(count), theme::muted()),
            MachineState::Done if machine.reason.is_empty() => (text(if machine.differences > 0 { "main_machine_unequal_text" } else { "main_machine_up_to_date" }), theme::muted()),
            MachineState::Done | MachineState::Failed | MachineState::Unlinked => (or(&machine.reason, "main_machine_step_failed"), theme::warning_text()),
            MachineState::Waiting => (or(&machine.reason, "main_machine_waiting"), theme::muted()),
            MachineState::Sending => (text("main_machine_syncing"), theme::muted()),
            MachineState::Later => (or(&machine.reason, "main_machine_later"), theme::muted()),
            MachineState::Apart => (text("main_machine_apart"), theme::muted()),
        };
        let pill = match (machine.role, machine.state) {
            (MachineRole::Main, _) => Some((text("main_machine_badge"), theme::accent_text(), theme::accent().opacity(0.18))),
            (_, MachineState::Unlinked) => Some(warning_pill(text("main_machine_unlinked"))),
            _ if count > 0 => Some(warning_pill(text("main_machine_send_missing"))),
            _ if machine.differences > 0 => Some(warning_pill(rules::pending_text())),
            _ if self.just_sent(&machine.server) => Some((text("main_machine_all_equal"), theme::success_text(), theme::success().opacity(0.15))),
            _ => None,
        };
        Some(MachineNote { text: line, color, pill })
    }

    /// Página aberta: os cartões já resolvidos saem, e as máquinas são lidas de novo.
    pub(in crate::app) fn main_machine_page_opened(&mut self, cx: &mut Context<Self>) {
        self.main_machine.panel.forget_shown();
        self.main_machine.save_error = None;
        self.read_main_machine(Duration::ZERO, cx);
    }

    fn understood(&mut self, conflict: rules::Conflict, cx: &mut Context<Self>) {
        if self.main_machine.panel.busy || self.main_machine.sample { return; }
        self.main_machine.wait_for_reply();
        let servers = self.servers.clone();
        let job = self.runtime.spawn(async move { rules::acknowledge_conflict(&servers, &conflict).await });
        cx.spawn(async move |this, cx| {
            let reply: Option<Reply> = job.await.ok();
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.main_machine;
                m.panel.answered();
                match reply {
                    Some(reply) => {
                        m.reads.extend(reply.reads);
                        if !reply.failed.is_empty() { m.panel.failed(reply.failed.iter().map(not_received).collect::<Vec<_>>().join("\n")); }
                    }
                    None => m.panel.failed(tr_shared("main_machine_err_failed", &[])),
                }
                this.refresh_main_machine(cx);
                this.read_main_machine(Duration::from_secs(1), cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// O painel no alto do detalhe. `only`: as entradas da máquina aberta, para os conflitos e as falhas dela; `None` é este
    /// servidor, que mostra os de todas. O que falta decidir vale para todas as máquinas, e aparece em qualquer uma; com `sending`, o
    /// envio em cima já leva a ele.
    pub(in crate::app) fn render_main_machine_panel(&self, only: Option<&[String]>, sending: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = &self.main_machine;
        let here = |server: &str| only.is_none_or(|ids| ids.iter().any(|id| id == server));
        let conflicts: Vec<_> = m.conflicts.iter().filter(|conflict| here(&conflict.server)).map(|conflict| self.conflict_card(conflict, cx)).collect();
        let failures: Vec<_> = m.failures.iter().filter(|failure| here(&failure.machine.server)).collect();
        let decision = self.decision_panel(sending, cx);
        let error = m.panel.show();
        if decision.is_empty() && conflicts.is_empty() && failures.is_empty() && error.is_none() && m.save_error.is_none() { return None; }
        Some(div().id("main-machine-panel").flex().flex_col().gap(px(14.)).pb(px(18.)).mb(px(18.)).border_b_1().border_color(theme::border())
            .when_some(m.save_error.clone(), |el, error| el.child(settings_alert_banner(theme::Alert::Danger, div().flex().flex_col().child(error.text).child(error.reason))
                .id("main-machine-page-error").role(Role::Alert)))
            .when_some(error, |el, error| el.child(settings_alert_banner(theme::Alert::Danger, error).id("main-machine-panel-error").role(Role::Alert)))
            .children(decision)
            .children(conflicts)
            .when(!failures.is_empty(), |el| el.child(settings_alert_banner(theme::Alert::Warning, div().flex().flex_col().gap(px(3.))
                .children(failures.iter().map(|failure| div().whitespace_normal().child(format!("{} · {}: {}", failure.label, failure.machine.name, failure.machine.reason)))))
                .id("main-machine-failures").role(Role::Status)))
            .into_any_element())
    }

    fn conflict_card(&self, conflict: &rules::Conflict, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = format!("main-machine-conflict-{}-{}", conflict.server, conflict.entry);
        let seen = conflict.clone();
        card().id(SharedString::from(id.clone())).role(Role::Group).aria_label(conflict.text.clone())
            .child(icon_box(IconName::TriangleAlert, theme::warning_text(), theme::warning().opacity(0.16)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).text_size(px(13.))
                .child(div().whitespace_normal().child(conflict.text.clone()))
                .when(!conflict.backup.is_empty(), |el| el.child(div().text_color(theme::muted()).whitespace_normal().child(conflict.backup.clone()))))
            .child(Button::new(SharedString::from(format!("{id}-seen"))).outline().small().label(tr_shared("main_machine_understood", &[]))
                .disabled(self.main_machine.panel.busy).on_click(cx.listener(move |this, _, _, cx| this.understood(seen.clone(), cx))))
    }

    /// "Tornar principal" e "Receber ajustes da principal" no detalhe de uma máquina.
    pub(in crate::app) fn main_machine_controls(&self, ids: &[String], cx: &mut Context<Self>) -> Option<Div> {
        let m = &self.main_machine;
        let progress = m.progress.as_ref()?;
        let machine = progress.machines.iter().find(|machine| ids.contains(&machine.server))?;
        let main = progress.machines.iter().find(|machine| machine.role == MachineRole::Main).map(|machine| machine.server.clone());
        let apart: Vec<String> = progress.machines.iter().filter(|machine| machine.role == MachineRole::Apart).map(|machine| machine.server.clone()).collect();
        let note = self.main_machine_note(ids)?;
        let head = section_head(IconName::RefreshCw, tr_shared("main_machine_sync_title", &[]), Some(note.text.clone()), note.chip().map(IntoElement::into_any_element), px(16.));
        if machine.role == MachineRole::Main { return Some(settings_box().child(head)); }
        let server = machine.server.clone();
        let reachable = matches!(m.reads.get(&server), Some(rules::Read::Ok(_)));
        let promote = {
            let (server, name) = (server.clone(), machine.name.clone());
            let apart: Vec<String> = apart.iter().filter(|id| **id != server).cloned().collect();
            Button::new("main-machine-promote").outline().small().label(tr_shared("main_machine_make_main", &[])).loading(m.saving).disabled(m.saving || !reachable)
                .on_click(cx.listener(move |_, _, window, cx| {
                    let (this, server, apart) = (cx.entity().downgrade(), server.clone(), apart.clone());
                    confirm_promotion(&name, window, cx, move |cx| { let _ = this.update(cx, |this, cx| this.save_main_machine(server.clone(), apart.clone(), cx)); });
                }))
        };
        let toggle = main.map(|main| {
            let name = tr_shared("main_machine_receive_toggle", &[]);
            let (open, hint) = receive_state(&self.servers, &m.reads, m.remembered.as_ref(), &machine.server);
            let switch = Switch::new("main-machine-receive").checked(machine.role == MachineRole::Receives).disabled(m.saving || !open).accessibility_label(name.clone())
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    let mut apart = apart.clone();
                    apart.retain(|id| *id != server);
                    if !*on { apart.push(server.clone()); }
                    this.save_main_machine(main.clone(), apart, cx);
                }));
            setting_row_plain(false, name, div().whitespace_normal().child(tr_shared(hint, &[])), true, switch.into_any_element())
        });
        Some(settings_box().child(head.child(promote)).children(toggle))
    }
}

/// Trocar a principal muda todas as outras: um clique só não basta.
fn confirm_promotion(name: &str, window: &mut Window, cx: &mut App, act: impl Fn(&mut App) + 'static) {
    chrome::confirm_alert(window, cx, tr_shared("main_machine_make_main_confirm_title", &[("machine", name)]), tr_shared("main_machine_make_main_confirm_body", &[]),
        tr_shared("main_machine_make_main", &[]), ButtonVariant::Primary, move |_, cx| { act(cx); true });
}

/// Se dá para trocar "Receber ajustes", e a frase embaixo. A escolha guarda identificadores: sem o dela, nada mudaria.
fn receive_state(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>, server: &str) -> (bool, &'static str) {
    let known = rules::gate(servers, reads, remembered).machines.iter().any(|machine| machine.server == server && machine.separable);
    (known, if known { "main_machine_receive_toggle_hint" } else { "main_machine_receive_unknown" })
}

pub(super) fn not_received(failure: &MachineFailure) -> String {
    tr_shared("main_machine_not_received", &[("machine", failure.name.as_str()), ("reason", failure.reason.as_str())])
}

pub(super) fn card() -> Div {
    div().flex().items_center().gap(px(13.)).p(px(13.)).rounded(px(13.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
}

pub(super) fn icon_box(icon: IconName, ink: Hsla, fill: Hsla) -> Div {
    div().size(px(40.)).flex_shrink_0().rounded(px(11.)).bg(fill).flex().items_center().justify_center().child(chrome::small_icon(icon, 20., ink))
}

/// Botão alto do painel; a cor é de quem chama.
pub(super) fn press(id: impl Into<ElementId>, label: &str, enabled: bool) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(label.to_owned()).h(px(46.)).min_w(px(130.)).px(px(12.)).rounded(px(12.)).flex().items_center().justify_center()
        .text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(div().truncate().child(label.to_owned()))
        .when(enabled, |el| el.focusable().tab_stop(true).cursor_pointer().focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)])))
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::super::preview;
    use super::{Panel, confirm_promotion, receive_state};
    use ::gpui::{App, AppContext, Context, IntoElement, KeyUpEvent, Keystroke, Render, TestAppContext, VisualTestContext, Window, div};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn a_machine_the_app_can_not_name_can_not_change_who_receives() {
        let (mut servers, reads) = (preview::servers(), preview::sent(["done"; 3]));
        assert_eq!(receive_state(&servers, &reads, None, "office"), (true, "main_machine_receive_toggle_hint"));
        servers.last_mut().unwrap().lan = None;
        assert_eq!(receive_state(&servers, &reads, None, "office"), (false, "main_machine_receive_unknown"));
        assert!(receive_state(&servers, &reads, None, "pc").0);
    }

    #[test]
    fn an_error_waits_for_the_page_to_show_it() {
        let mut panel = Panel::default();
        panel.failed("a".into());
        panel.forget_shown();
        panel.failed("b".into());
        panel.asked();
        assert_eq!(panel.show().as_deref(), Some("a\nb"), "abrir a página ou mandar outro pedido não apaga o que ninguém viu");
        panel.forget_shown();
        assert_eq!(panel.show(), None);
    }

    struct Host;
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
    }

    #[::gpui::test]
    fn making_a_machine_the_main_one_waits_for_the_confirmation(cx: &mut TestAppContext) {
        waits_for_the_confirmation(cx, |window, cx, count| confirm_promotion("Notebook", window, cx, move |_| count.set(count.get() + 1)));
    }

    fn waits_for_the_confirmation(cx: &mut TestAppContext, ask: fn(&mut Window, &mut App, Rc<Cell<u32>>)) {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let (_, cx) = cx.add_window_view(|window, cx| { let view = cx.new(|_| Host); gpui_kit::component::Root::new(view, window, cx) });
        let done = Rc::new(Cell::new(0));
        let draw = |cx: &mut VisualTestContext| { cx.run_until_parked(); cx.update(|window, cx| { let _ = window.draw(cx); }); };
        let open = |cx: &mut VisualTestContext| {
            let count = done.clone();
            cx.update(|window, cx| ask(window, cx, count));
            draw(cx);
            draw(cx);
        };
        let enter = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("enter");
            // O clique de teclado sai ao soltar a tecla.
            cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
            draw(cx);
        };
        open(cx);
        assert_eq!(done.get(), 0, "abrir a pergunta não faz nada");
        enter(cx);
        assert_eq!(done.get(), 0, "o foco começa no Cancelar");
        open(cx);
        cx.simulate_keystrokes("right");
        enter(cx);
        assert_eq!(done.get(), 1);
    }
}
