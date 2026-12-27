//! O que difere entre as máquinas, em Configurações › Máquinas: a frase de cada linha, o painel com o envio e os dois
//! controles da máquina (tornar principal, receber ou não).
use super::*;
use super::stage::{Badge, Curve, Node, Ring, Spot, Stroke};
use crate::app::settings::section_head;
use crate::motion::{self, MAIN_MACHINE_GLIDE as GLIDE};
use gpui_kit::component::switch::Switch;
use rules::{ChangeKind, Difference, DifferenceOption, Group, Keep, Reply, Sync, SyncState};
use std::collections::BTreeSet;

/// Um envio que a pessoa pediu: a diferença some da lista quando termina, e o cartão fica para mostrar o fim.
struct Sent {
    difference: Difference,
    option: DifferenceOption,
    at: Instant,
    sync: Option<Sync>,
    done: Option<Instant>,
    /// Desde quando a máquina responde sem saber deste envio.
    lost: Option<Instant>,
    /// A última vez em que ele, ou outro da mesma máquina, estava andando.
    active: Instant,
    /// A máquina que recebeu o pedido não responde agora.
    away: bool,
    /// Os envios desta entrada que já tinham falhado na hora do toque: não são este.
    old: Vec<String>,
}

impl Sent {
    fn new(difference: Difference, option: DifferenceOption) -> Self {
        let now = Instant::now();
        Self { difference, option, at: now, sync: None, done: None, lost: None, active: now, away: false, old: Vec::new() }
    }

    fn deletes(&self) -> bool { self.option.keep == Keep::Delete }

    fn text(&self) -> (String, Hsla) {
        let key = match self.done {
            None => return (self.label(), theme::muted()),
            Some(_) if self.deletes() => "main_machine_deleted_all",
            Some(_) => "main_machine_sent_all",
        };
        (tr_shared(key, &[]), theme::success_text())
    }

    /// Em que pé está, em uma palavra.
    fn label(&self) -> String {
        tr_shared(match (self.done.is_some(), self.deletes()) {
            (false, false) => "main_machine_sending",
            (false, true) => "main_machine_deleting",
            (true, false) => "main_machine_synced",
            (true, true) => "main_machine_deleted",
        }, &[])
    }
}

/// Sem notícia do envio depois disso, a tela para de perguntar a cada segundo.
const SENDING_FOR: Duration = Duration::from_secs(60);

/// O servidor guarda os envios só na memória: reiniciado, ele os esquece. A folga é a volta em que o fim de um envio chega
/// antes de a diferença sair da lista.
const LOST_AFTER: Duration = Duration::from_secs(15);

/// Passa da volta de um minuto das máquinas: a que ainda vê a diferença não alcança a principal, e a pessoa pode tocar de novo.
const APPLY_FOR: Duration = Duration::from_secs(90);

/// As linhas que abrem: um tipo de ajuste, ou as versões diferentes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section { Group(Group), Versions }

/// O que o alto do painel diz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Headline {
    /// Falta algo em alguma.
    Ask,
    Copying,
    Deleting,
    /// O que faltava já foi; resta escolher entre versões.
    Copied,
    Choose,
    Equal,
}

#[derive(Default)]
pub(super) struct Panel {
    /// O que a pessoa desmarcou, ou mandou apagar: o resto vem marcado.
    skipped: BTreeSet<String>,
    open: Option<Section>,
    sent: Vec<Sent>,
    busy: bool,
    error: Option<String>,
}

impl Panel {
    /// Junta uma leitura nova aos envios em curso. `true`: algo mudou na tela.
    pub(super) fn follow(&mut self, servers: &[ServerEntry], reads: &Reads, differences: &[Difference]) -> bool {
        self.follow_at(servers, reads, differences, Instant::now())
    }

    fn follow_at(&mut self, servers: &[ServerEntry], reads: &Reads, differences: &[Difference], now: Instant) -> bool {
        let before = self.sent.len();
        // Voltou à lista depois de terminar: é outra diferença, de uma máquina que ligou agora.
        self.sent.retain(|sent| sent.done.is_none() || !differences.iter().any(|difference| difference.entry == sent.difference.entry));
        let mut changed = false;
        for sent in &mut self.sent {
            if sent.done.is_some() { continue; }
            let sync = rules::sync_of(servers, reads, &sent.difference.entry, &sent.old);
            let differs = differences.iter().any(|difference| difference.entry == sent.difference.entry);
            // Só com a confirmação: fora da lista porque a máquina caiu não é enviado.
            if !differs && sync.as_ref().is_some_and(|sync| sync.state == SyncState::Done) { sent.done = Some(now); changed = true; }
            if sent.sync != sync { sent.sync = sync; changed = true; }
            let away = !matches!(reads.get(&sent.option.server), Some(rules::Read::Ok(_)));
            if sent.away != away { sent.away = away; changed = true; }
        }
        changed |= self.drop_lost(reads, differences, now);
        // O motivo da falha já vem na diferença, que voltou a valer.
        self.sent.retain(|sent| sent.done.is_some() || sent.sync.as_ref().is_none_or(|sync| sync.state != SyncState::Failed));
        changed || before != self.sent.len()
    }

    /// O envio que a máquina esqueceu devolve os botões, com o aviso; o que não chegou a todas no prazo, sem ele.
    fn drop_lost(&mut self, reads: &Reads, differences: &[Difference], now: Instant) -> bool {
        // Com outro envio andando nela, este pode só esperar o fim do lote.
        let moving: Vec<String> = self.sent.iter().filter(|sent| sent.done.is_none() && sent.sync.as_ref().is_some_and(|sync| sync.state == SyncState::Sending))
            .map(|sent| sent.option.server.clone()).collect();
        let (busy, mut lost, mut late) = (self.busy, Vec::new(), Vec::new());
        for sent in self.sent.iter_mut().filter(|sent| sent.done.is_none()) {
            let idle = !busy && !moving.contains(&sent.option.server) && sent.sync.as_ref().is_none_or(|sync| sync.state != SyncState::Sending)
                && differences.iter().any(|difference| difference.entry == sent.difference.entry);
            if !idle { sent.active = now; }
            let unknown = idle && sent.sync.is_none() && matches!(reads.get(&sent.option.server), Some(rules::Read::Ok(_)));
            if !unknown {
                sent.lost = None;
                if idle && now.duration_since(sent.active) >= APPLY_FOR { late.push(sent.difference.entry.clone()); }
            } else if now.duration_since(*sent.lost.get_or_insert(now)) >= LOST_AFTER {
                lost.push((sent.difference.entry.clone(), sent.difference.name.clone()));
            }
        }
        if lost.is_empty() && late.is_empty() { return false; }
        self.sent.retain(|sent| sent.done.is_some() || !late.iter().chain(lost.iter().map(|(entry, _)| entry)).any(|entry| *entry == sent.difference.entry));
        if !lost.is_empty() { self.error = Some(lost_text(lost.into_iter().map(|(_, name)| name).collect())); }
        true
    }

    /// Página aberta de novo: o que já terminou e o aviso da vez anterior saem.
    fn reopened(&mut self) {
        self.sent.retain(|sent| sent.done.is_none());
        (self.skipped, self.open, self.error) = (self.sent.iter().filter(|sent| sent.deletes()).map(|sent| sent.difference.entry.clone()).collect(), None, None);
    }

    fn done(&self, difference: &Difference) -> bool { self.sent(&difference.entry).is_some_and(|sent| sent.done.is_some()) }

    /// Os envios de cópia, sem os de apagar.
    fn copies<'a>(&'a self, missing: &'a [&Difference]) -> impl Iterator<Item = &'a Sent> {
        missing.iter().filter_map(|difference| self.sent(&difference.entry)).filter(|sent| !sent.deletes())
    }

    fn headline(&self, missing: &[&Difference], versions: &[&Difference]) -> Headline {
        let unsent = |list: &[&Difference]| list.iter().any(|difference| self.sent(&difference.entry).is_none());
        let going = |sent: &Sent| sent.done.is_none();
        if missing.iter().chain(versions).all(|difference| self.done(difference)) { return Headline::Equal; }
        // A máquina que desligou no meio não segura o que ainda dá para copiar das outras.
        if self.copies(missing).any(|sent| going(sent) && (!sent.away || self.chosen(missing).is_empty())) { return Headline::Copying; }
        if unsent(missing) { return Headline::Ask; }
        if unsent(versions) { return if self.copies(missing).next().is_some() { Headline::Copied } else { Headline::Choose }; }
        if self.copies(versions).any(going) { Headline::Copying } else { Headline::Deleting }
    }

    /// O que "Deixar todas iguais" manda: só o que falta em alguma, menos o desmarcado.
    fn chosen(&self, missing: &[&Difference]) -> Vec<(String, usize)> {
        missing.iter().filter(|difference| difference.missing() && self.sent(&difference.entry).is_none() && !self.skipped.contains(&difference.entry))
            .map(|difference| (difference.entry.clone(), 0)).collect()
    }

    /// Um pedido às máquinas ainda não voltou.
    pub(super) fn busy(&self) -> bool { self.busy }

    pub(super) fn sending(&self) -> bool { self.sent.iter().any(|sent| sent.done.is_none() && sent.at.elapsed() < SENDING_FOR) }

    fn sent(&self, entry: &str) -> Option<&Sent> { self.sent.iter().find(|sent| sent.difference.entry == entry) }

    /// Desmarca, ou marca de novo.
    fn skip(&mut self, entry: &str) { if !self.skipped.remove(entry) { self.skipped.insert(entry.to_owned()); } }
}

/// Uma frase só, com os três primeiros nomes: um lote perdido inteiro encheria a tela.
fn lost_text(mut names: Vec<String>) -> String {
    let more = names.len().saturating_sub(3);
    if more > 0 { names.truncate(3); names.push(format!("+{more}")); }
    tr_shared("main_machine_send_lost", &[("name", and_list(&names).as_str())])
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
    /// Alguma coisa espera um toque em Máquinas.
    pub(in crate::app) fn machines_differ(&self) -> bool { !self.main_machine.differences.is_empty() }

    /// `ids`: as entradas deste aparelho que são a mesma máquina.
    pub(in crate::app) fn main_machine_note(&self, ids: &[String]) -> Option<MachineNote> {
        let m = &self.main_machine;
        let machine = m.progress.as_ref()?.machines.iter().find(|machine| ids.contains(&machine.server))?;
        let text = |key: &str| tr_shared(key, &[]);
        let or = |reason: &str, key: &str| if reason.is_empty() { text(key) } else { reason.to_owned() };
        let sent = m.panel.sent.iter().any(|sent| sent.done.is_some() && sent.difference.machines.iter().any(|one| one.server == machine.server));
        let (line, color) = match machine.state {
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
            _ if machine.differences > 0 => Some(warning_pill(rules::equal_text(false))),
            _ if sent => Some((rules::equal_text(true), theme::success_text(), theme::success().opacity(0.15))),
            _ => None,
        };
        Some(MachineNote { text: line, color, pill })
    }

    /// Página aberta: os cartões já resolvidos saem, e as máquinas são lidas de novo.
    pub(in crate::app) fn main_machine_page_opened(&mut self, cx: &mut Context<Self>) {
        self.main_machine.panel.reopened();
        self.main_machine.save_error = None;
        self.read_main_machine(Duration::ZERO, cx);
    }

    fn send_to_machines(&mut self, reply: impl Future<Output = Reply> + Send + 'static, cx: &mut Context<Self>) {
        let panel = &mut self.main_machine.panel;
        (panel.busy, panel.error) = (true, None);
        // Uma leitura começada antes do pedido não saberia dele.
        self.main_machine.poll = None;
        let job = self.runtime.spawn(reply);
        cx.spawn(async move |this, cx| {
            let reply = job.await.ok();
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.main_machine;
                m.panel.busy = false;
                match reply {
                    Some(reply) => {
                        m.reads.extend(reply.reads);
                        // Quem não aceitou o pedido não tem envio nenhum em curso.
                        m.panel.sent.retain(|sent| !reply.failed.iter().any(|failure| failure.server == sent.option.server));
                        if !reply.failed.is_empty() { m.panel.error = Some(reply.failed.iter().map(not_received).collect::<Vec<_>>().join("\n")); }
                    }
                    None => { m.panel.sent.retain(|sent| sent.done.is_some()); m.panel.error = Some(tr_shared("main_machine_err_failed", &[])); }
                }
                this.refresh_main_machine(cx);
                this.read_main_machine(Duration::from_secs(1), cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn sync_picked(&mut self, picks: Vec<(String, usize)>, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        if m.panel.busy || m.sample { return; }
        let chosen: Vec<(Difference, DifferenceOption)> = picks.into_iter().filter_map(|(entry, option)| {
            let difference = m.differences.iter().find(|difference| difference.entry == entry)?;
            Some((difference.clone(), difference.options.get(option)?.clone()))
        }).collect();
        if chosen.is_empty() { return; }
        let list: Vec<(String, DifferenceOption)> = chosen.iter().map(|(difference, option)| (difference.entry.clone(), option.clone())).collect();
        // Com outro envio andando, o que já chegou fica à vista: é a contagem dele.
        let running = m.panel.sent.iter().any(|sent| sent.done.is_none());
        m.panel.sent.retain(|sent| (running || sent.done.is_none()) && !list.iter().any(|(entry, _)| *entry == sent.difference.entry));
        for (difference, option) in chosen {
            let old = rules::failed_syncs(&m.reads, &difference.entry);
            // A falha do envio anterior não aparece embaixo deste.
            m.panel.sent.push(Sent { old, ..Sent::new(Difference { sync: None, ..difference }, option) });
        }
        let servers = self.servers.clone();
        self.send_to_machines(async move { rules::sync_differences(&servers, &list).await }, cx);
    }

    /// "⋯": guarda o "Apagar em todas", que só acontece depois de confirmar.
    fn more_button(&self, difference: &Difference, cx: &mut Context<Self>) -> Option<AnyElement> {
        let label = difference.options.iter().find(|option| option.keep == Keep::Delete)?.text.clone();
        let panel = &self.main_machine.panel;
        if panel.busy || panel.sent(&difference.entry).is_some() { return None; }
        let (this, entry, name) = (cx.entity().downgrade(), difference.entry.clone(), difference.name.clone());
        Some(Button::new(SharedString::from(format!("main-machine-more-{entry}"))).ghost().small().icon(IconName::Ellipsis).flex_shrink_0()
            .accessibility_label(tr_shared("main_machine_more", &[("name", name.as_str())]))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (this, entry, name) = (this.clone(), entry.clone(), name.clone());
                sidebar::menu_style(menu).item(PopupMenuItem::new(label.clone()).danger().on_click(move |_, window, cx| {
                    let (this, gone) = (this.clone(), entry.clone());
                    confirm_deletion(&entry, &name, window, cx, move |cx| { let _ = this.update(cx, |this, cx| this.delete_everywhere(&gone, cx)); });
                }))
            }).into_any_element())
    }

    /// A lista pode ter mudado com a pergunta aberta: vale a opção de agora.
    fn delete_everywhere(&mut self, entry: &str, cx: &mut Context<Self>) {
        let option = self.main_machine.differences.iter().find(|difference| difference.entry == entry)
            .and_then(|difference| difference.options.iter().position(|option| option.keep == Keep::Delete));
        let Some(option) = option else { return };
        // Quem mandou apagar não quer o item copiado, mesmo que apagar falhe.
        self.main_machine.panel.skipped.insert(entry.to_owned());
        self.sync_picked(vec![(entry.to_owned(), option)], cx);
    }

    /// As versões da principal nas entradas dadas, só depois da confirmação.
    fn use_main_versions(&mut self, entries: &[String], cx: &mut Context<Self>) {
        let picks = self.main_machine.differences.iter().filter(|difference| entries.contains(&difference.entry))
            .filter_map(|difference| Some((difference.entry.clone(), main_version(difference)?))).collect();
        self.sync_picked(picks, cx);
    }

    fn leave_picked(&mut self, entries: Vec<String>, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        if m.panel.busy || m.sample { return; }
        let list: Vec<Difference> = m.differences.iter().filter(|difference| entries.contains(&difference.entry)).cloned().collect();
        if list.is_empty() { return; }
        let servers = self.servers.clone();
        self.send_to_machines(async move { rules::leave_differences(&servers, &list).await }, cx);
    }

    fn understood(&mut self, conflict: rules::Conflict, cx: &mut Context<Self>) {
        if self.main_machine.panel.busy || self.main_machine.sample { return; }
        let servers = self.servers.clone();
        self.send_to_machines(async move { rules::acknowledge_conflicts(&servers, &[conflict]).await }, cx);
    }

    /// O painel no alto do detalhe. `only`: as entradas da máquina aberta; `None` é este servidor, que mostra tudo.
    pub(in crate::app) fn render_main_machine_panel(&self, only: Option<&[String]>, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = &self.main_machine;
        let here = |server: &str| only.is_none_or(|ids| ids.iter().any(|id| id == server));
        let about = |difference: &Difference| difference.machines.iter().any(|machine| here(&machine.server)) || difference.options.iter().any(|option| here(&option.server));
        // O que está indo ou acabou de ir fica no lugar, mesmo já fora da lista.
        let everything: Vec<&Difference> = m.panel.sent.iter().map(|sent| &sent.difference)
            .chain(m.differences.iter().filter(|difference| m.panel.sent(&difference.entry).is_none())).collect();
        let mut shown: Vec<&Difference> = everything.iter().copied().filter(|difference| about(difference)).collect();
        // O botão vale para todas: com mais de uma, a página da máquina mostra a lista inteira, igual à outra.
        if shown.len() > 1 { shown = everything; }
        shown.sort_by(|a, b| a.entry.cmp(&b.entry));
        let conflicts: Vec<_> = m.conflicts.iter().filter(|conflict| here(&conflict.server)).map(|conflict| self.conflict_card(conflict, cx)).collect();
        let failures: Vec<_> = m.failures.iter().filter(|failure| here(&failure.machine.server)).collect();
        if shown.is_empty() && conflicts.is_empty() && failures.is_empty() && m.panel.error.is_none() && m.save_error.is_none() { return None; }
        let body = match shown.as_slice() {
            [] => None,
            [only] => Some(self.one_difference(only, width, cx)),
            many => Some(self.many_differences(many, width, cx)),
        };
        Some(div().id("main-machine-panel").flex().flex_col().gap(px(14.)).pb(px(18.)).mb(px(18.)).border_b_1().border_color(theme::border())
            .when_some(m.save_error.clone(), |el, error| el.child(settings_alert_banner(theme::Alert::Danger, div().flex().flex_col().child(error.text).child(error.reason))
                .id("main-machine-page-error").role(Role::Alert)))
            .when_some(m.panel.error.clone(), |el, error| el.child(settings_alert_banner(theme::Alert::Danger, error).id("main-machine-panel-error").role(Role::Alert)))
            .children(conflicts)
            .when(!failures.is_empty(), |el| el.child(settings_alert_banner(theme::Alert::Warning, div().flex().flex_col().gap(px(3.))
                .children(failures.iter().map(|failure| div().whitespace_normal().child(format!("{} · {}: {}", failure.label, failure.machine.name, failure.machine.reason)))))
                .id("main-machine-failures").role(Role::Status)))
            .children(body)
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

    /// Uma só: o palco pequeno com o caminho dela, o item e os botões.
    fn one_difference(&self, difference: &Difference, width: f32, cx: &mut Context<Self>) -> Div {
        let panel = &self.main_machine.panel;
        let sent = panel.sent(&difference.entry);
        let done = sent.is_some_and(|sent| sent.done.is_some());
        let entry = difference.entry.clone();
        let detail = sent.map_or_else(|| (difference.detail.clone(), theme::muted()), Sent::text);
        let leave = {
            let entry = entry.clone();
            press("main-machine-leave", &tr_shared("main_machine_leave", &[]), sent.is_none() && !panel.busy).flex_1().border_1().border_color(theme::border_strong())
                .font_weight(FontWeight::MEDIUM).opacity(if sent.is_some() { 0.35 } else { 1. })
                .when(sent.is_none() && !panel.busy, |el| el.on_click(cx.listener(move |this, _, _, cx| this.leave_picked(vec![entry.clone()], cx))))
        };
        let buttons = if let Some(sent) = sent {
            let (fill, ink) = if done { (theme::success().opacity(0.16), theme::success_text()) } else { (theme::accent_dim(), theme::accent_text()) };
            vec![press("main-machine-sync", &sent.label(), false).role(Role::Status).flex_1().bg(fill).text_color(ink)]
        } else {
            let single = difference.simple();
            difference.options.iter().enumerate().filter(|(_, option)| option.keep != Keep::Delete).map(|(index, option)| {
                let entry = entry.clone();
                let el = press(SharedString::from(format!("main-machine-option-{index}")), &option.text, !panel.busy).flex_1();
                let el = if single { el.bg(stage::accent_fill()).text_color(theme::on_accent()) } else {
                    el.border_1().border_color(theme::border_strong())
                };
                el.when(!panel.busy, |el| el.on_click(cx.listener(move |this, _, _, cx| this.sync_picked(vec![(entry.clone(), index)], cx))))
            }).collect()
        };
        div().flex().flex_col()
            .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(difference.title.clone()))
            .child(div().mt(px(4.)).text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(rules::manual_text(&difference.item)))
            .child(div().my(px(8.)).flex().justify_center().child(self.route(difference, sent, width)))
            .child(card()
                .child(icon_box(item_icon(&difference.item), theme::accent_text(), theme::accent().opacity(0.17)))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(difference.name.clone()))
                    .child(div().id("main-machine-item").role(Role::Status).text_size(px(13.)).text_color(detail.1).whitespace_normal().child(detail.0)))
                .children(self.more_button(difference, cx)))
            .children(failure_lines(difference))
            .child(div().mt(px(14.)).flex().flex_wrap().gap(px(10.)).child(leave).children(buttons))
    }

    /// Por onde a diferença vai: de quem a tem para a principal, e dela para as outras.
    fn route(&self, difference: &Difference, sent: Option<&Sent>, width: f32) -> Route {
        let machines = self.main_machine.progress.as_ref().map(|progress| progress.machines.as_slice()).unwrap_or_default();
        let main = machines.iter().find(|machine| machine.role == MachineRole::Main);
        let main_id = main.map(|machine| machine.server.as_str()).unwrap_or_default();
        let source = match sent {
            Some(sent) => sent.option.server.as_str(),
            None => difference.options.first().map(|option| option.server.as_str()).unwrap_or(main_id),
        };
        let stop = |server: &str, more: usize| {
            let name = machines.iter().find(|machine| machine.server == server).map(|machine| machine.name.clone()).unwrap_or_default();
            Stop { name: if more > 0 { format!("{name} +{more}") } else { name }, icon: self.main_machine_icon(server), main: server == main_id }
        };
        let others: Vec<&str> = machines.iter().filter(|machine| machine.role == MachineRole::Receives && machine.server != source).map(|machine| machine.server.as_str()).collect();
        let (stops, hops) = if source == main_id {
            match others.as_slice() {
                [] => (vec![stop(main_id, 0)], Vec::new()),
                [one] => (vec![stop(main_id, 0), stop(one, 0)], vec![(0, 1)]),
                [one, rest @ ..] => (vec![stop(one, 0), stop(main_id, 0), stop(rest[0], rest.len() - 1)], vec![(1, 0), (1, 2)]),
            }
        } else {
            let mut stops = vec![stop(source, 0), stop(main_id, 0)];
            let mut hops = vec![(0, 1)];
            if let [first, rest @ ..] = others.as_slice() { stops.push(stop(first, rest.len())); hops.push((1, 2)); }
            (stops, hops)
        };
        // Apagar não leva nada de uma a outra: o palco fica parado.
        let sent = sent.filter(|sent| !sent.deletes());
        Route { key: SharedString::from(format!("main-machine-route-{}", difference.entry)).into(), width: width.clamp(220., 640.),
            path: Trip { stops, hops, icons: vec![item_icon(&difference.item)], repeat: false, back: false, sent: sent.map(|sent| sent.at), done: sent.and_then(|sent| sent.done) } }
    }

    /// Várias: uma pergunta só no alto, e embaixo o que falta por tipo, para quem quiser ver ou deixar algo de fora.
    fn many_differences(&self, shown: &[&Difference], width: f32, cx: &mut Context<Self>) -> Div {
        let m = &self.main_machine;
        let panel = &m.panel;
        let text = |key: &str| tr_shared(key, &[]);
        // Fora da lista do app, o identificador dela, como em `rules::differences`.
        let main = m.progress.as_ref().and_then(|progress| {
            let named = progress.machines.iter().find(|machine| machine.role == MachineRole::Main).map(|machine| machine.name.clone());
            named.or_else(|| progress.choice.as_ref().map(|choice| choice.main.clone()))
        }).unwrap_or_default();
        let (missing, versions): (Vec<&Difference>, Vec<&Difference>) = shown.iter().copied().partition(|difference| difference.missing());
        let headline = panel.headline(&missing, &versions);
        let (title, body) = match headline {
            Headline::Equal => (rules::equal_text(true), text("main_machine_equal_body")),
            Headline::Copying => (text("main_machine_copying_title"), text("main_machine_copying_body")),
            Headline::Deleting => (text("main_machine_deleting"), text("main_machine_copying_body")),
            Headline::Copied => (text("main_machine_copied_title"), text("main_machine_copied_body")),
            Headline::Choose => (text("main_machine_choices_title"), text("main_machine_choices_body")),
            Headline::Ask => {
                let waiting: Vec<&Difference> = missing.iter().copied().filter(|difference| panel.sent(&difference.entry).is_none()).collect();
                (text("main_machine_match_title"), tr_shared("main_machine_match_body", &[("machines", rules::missing_sources(&waiting, &main).as_str())]))
            }
        };
        let copying = headline == Headline::Copying && panel.copies(&missing).any(|sent| sent.done.is_none());
        let groups: Vec<(Group, Vec<&Difference>)> = Group::ALL.into_iter()
            .map(|group| (group, missing.iter().copied().filter(|difference| Group::of(&difference.item) == group).collect::<Vec<_>>())).filter(|(_, list)| !list.is_empty()).collect();
        let rows: Vec<Div> = groups.iter().enumerate().map(|(index, (group, list))| {
            let section = Section::Group(*group);
            div().when(index > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(self.section_row(section, group_icon(*group), group.text(), list, cx))
                .when(panel.open == Some(section), |el| el.child(div().pb(px(6.)).children(list.iter().map(|difference| self.missing_row(difference, cx)))))
        }).collect();
        div().flex().flex_col()
            .child(div().mb(px(4.)).flex().justify_center().child(self.batch_route(&missing, &versions, &groups, headline, width)))
            .child(div().id("main-machine-batch").role(Role::Status).flex().flex_col().gap(px(5.))
                .child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
                .child(div().text_size(px(14.5)).text_color(theme::muted()).whitespace_normal().child(body)))
            .when(copying || headline == Headline::Ask, |el| el.child(self.match_buttons(&missing, copying, cx)))
            .when(!rows.is_empty(), |el| el.child(settings_box().mt(px(14.)).children(rows)))
            .when(!versions.is_empty(), |el| {
                let alone = groups.is_empty();
                let open = alone || panel.open == Some(Section::Versions);
                el.child(settings_box().mt(px(14.))
                    .when(!alone, |el| el.child(self.section_row(Section::Versions, IconName::GitCompare, text("main_machine_choices"), &versions, cx)))
                    .when(open, |el| el.child(self.version_choices(&versions, &main, !alone, cx))))
            })
    }

    fn match_buttons(&self, missing: &[&Difference], sending: bool, cx: &mut Context<Self>) -> Div {
        let panel = &self.main_machine.panel;
        let chosen = panel.chosen(missing);
        let left: Vec<String> = missing.iter().filter(|difference| panel.sent(&difference.entry).is_none()).map(|difference| difference.entry.clone()).collect();
        let (ready, can_leave) = (!sending && !panel.busy && !chosen.is_empty(), !panel.busy && !left.is_empty());
        let note = if sending || !chosen.is_empty() { "main_machine_match_note" } else { "main_machine_match_none" };
        div().child(div().mt(px(14.)).flex().flex_wrap().gap(px(10.))
                .child(press("main-machine-match", &tr_shared(if sending { "main_machine_copying" } else { "main_machine_match_go" }, &[]), ready).w(px(230.))
                    .map(|el| if sending { el.bg(theme::accent_dim()).text_color(theme::accent_text()) }
                        else if ready { el.bg(stage::accent_fill()).text_color(theme::on_accent()) } else { el.bg(theme::text().opacity(0.07)).text_color(theme::faint()) })
                    .when(ready, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                        let m = &mut this.main_machine;
                        m.panel.open = None;
                        // A lista de agora: o que ganhou outra versão desde o desenho já não é cópia do que falta.
                        let now = m.panel.chosen(&m.differences.iter().collect::<Vec<_>>());
                        this.sync_picked(chosen.iter().filter(|pick| now.contains(pick)).cloned().collect(), cx);
                    }))))
                .when(!sending, |el| el.child(press("main-machine-leave", &tr_shared("main_machine_leave", &[]), can_leave).w(px(180.)).border_1().border_color(theme::border_strong())
                    .font_weight(FontWeight::MEDIUM).opacity(if can_leave { 1. } else { 0.45 })
                    .when(can_leave, |el| el.on_click(cx.listener(move |this, _, _, cx| this.leave_picked(left.clone(), cx)))))))
            .child(div().mt(px(9.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared(note, &[])))
    }

    /// O caminho da cópia: de uma das que têm o que falta, pela principal, até as outras.
    fn batch_route(&self, missing: &[&Difference], versions: &[&Difference], groups: &[(Group, Vec<&Difference>)], headline: Headline, width: f32) -> Route {
        let panel = &self.main_machine.panel;
        let first = |difference: &&&Difference| difference.options.first().is_some_and(|option| option.keep == Keep::Here);
        let from = missing.iter().find(first).or(missing.first()).or(versions.first()).expect("o painel só abre com diferença");
        let mut route = self.route(from, None, width);
        let source = from.options.first().map(|option| option.server.as_str());
        let icons = |sent: bool| groups.iter().filter(|(_, list)| !sent || panel.copies(list).next().is_some()).map(|(group, _)| group_icon(*group)).collect::<Vec<_>>();
        let (moving, mut all) = (icons(true), icons(false));
        if all.is_empty() { all = route.path.icons.clone(); }
        let equal = headline == Headline::Equal;
        route.key = "main-machine-route-all".into();
        route.path = Trip {
            back: route.path.hops == [(0, 1), (1, 2)] && missing.iter().any(|difference| difference.options.first().map(|option| option.server.as_str()) != source),
            icons: if moving.is_empty() { all } else { moving }, repeat: true,
            sent: panel.copies(missing).map(|sent| sent.at).min().filter(|_| equal || headline == Headline::Copying),
            done: panel.copies(missing).filter_map(|sent| sent.done).max().filter(|_| equal),
            ..route.path
        };
        route
    }

    /// A linha de um grupo: quantas faltam, ou quantas já foram, e o visto no fim.
    fn section_row(&self, section: Section, icon: IconName, label: String, list: &[&Difference], cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = &self.main_machine.panel;
        let open = panel.open == Some(section);
        let done = list.iter().filter(|difference| panel.done(difference)).count();
        let sent = list.iter().filter(|difference| panel.sent(&difference.entry).is_some()).count();
        let failed = list.iter().filter(|difference| panel.sent(&difference.entry).is_none() && difference.sync.as_ref().is_some_and(|sync| sync.state == SyncState::Failed)).count();
        let failed = match failed {
            0 => None,
            1 => Some(tr_shared("main_machine_group_failed_one", &[])),
            count => Some(tr_shared("main_machine_group_failed_many", &[("count", count.to_string().as_str())])),
        };
        let all = done == list.len();
        let count = if all { rules::equal_text(true) }
            else if sent > done { tr_shared("main_machine_group_progress", &[("done", done.to_string().as_str()), ("total", sent.to_string().as_str())]) }
            else { (list.len() - done).to_string() };
        let spoken = [Some(label.clone()), failed.clone(), Some(count.clone())].into_iter().flatten().collect::<Vec<_>>().join(", ");
        div().id(SharedString::from(format!("main-machine-section-{section:?}"))).role(Role::Button).aria_label(spoken).aria_expanded(open)
            .focusable().tab_stop(true).cursor_pointer().min_h(px(46.)).px(px(14.)).py(px(8.)).flex().items_center().gap(px(12.))
            .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = &mut this.main_machine.panel.open;
                *open = if *open == Some(section) { None } else { Some(section) };
                cx.notify();
            }))
            .child(chrome::small_icon(icon, 18., theme::muted()))
            .child(div().flex_1().min_w_0().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).child(label))
            .children(failed.map(|text| div().flex_shrink_0().text_size(px(13.)).text_color(theme::warning_text()).child(text)))
            .map(|el| if all { el.child(chrome::small_icon(IconName::Check, 18., theme::success())) } else {
                el.child(div().flex_shrink_0().text_size(px(14.)).text_color(theme::muted()).child(count))
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 16., theme::faint()))
            })
    }

    /// Um item que falta em alguma: vem marcado, e desmarcar é deixar de fora.
    fn missing_row(&self, difference: &Difference, cx: &mut Context<Self>) -> Div {
        let panel = &self.main_machine.panel;
        let sent = panel.sent(&difference.entry);
        let entry = difference.entry.clone();
        let text = match sent {
            Some(sent) if sent.deletes() || sent.done.is_some() => sent.text().0,
            Some(_) => tr_shared("main_machine_copying", &[]),
            None => difference.detail.clone(),
        };
        div().min_h(px(38.)).pl(px(44.)).pr(px(10.)).py(px(3.))
            .child(div().flex().items_center().gap(px(12.))
                .map(|el| if panel.done(difference) { el.child(chrome::small_icon(IconName::Check, 16., theme::success())) } else {
                    el.child(Checkbox::new(SharedString::from(format!("main-machine-pick-{entry}"))).checked(!panel.skipped.contains(&entry)).disabled(panel.busy || sent.is_some())
                        .accessibility_label(difference.name.clone())
                        .on_click(cx.listener(move |this, _: &bool, _, cx| { this.main_machine.panel.skip(&entry); cx.notify(); })))
                })
                .child(div().min_w_0().truncate().text_size(px(14.)).child(difference.name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::muted()).child(text))
                .children(self.more_button(difference, cx)))
            .children(failure_lines(difference))
    }

    /// O que existe em mais de uma máquina e não é igual: nada vai sem a pessoa dizer qual versão vale.
    fn version_choices(&self, versions: &[&Difference], main: &str, explain: bool, cx: &mut Context<Self>) -> Div {
        let panel = &self.main_machine.panel;
        let mains: Vec<String> = versions.iter().filter(|difference| panel.sent(&difference.entry).is_none() && main_version(difference).is_some())
            .map(|difference| difference.entry.clone()).collect();
        let rows: Vec<Div> = versions.iter().map(|difference| self.version_row(difference, cx)).collect();
        div().when(explain, |el| el.child(div().px(px(14.)).pb(px(10.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("main_machine_choices_body", &[]))))
            .when(mains.len() > 1, |el| {
                let name = main.to_owned();
                el.child(div().px(px(14.)).pt(px(if explain { 0. } else { 12. })).pb(px(12.)).flex()
                    .child(Button::new("main-machine-versions-main").outline().small().label(tr_shared("main_machine_choices_main", &[("machine", main)])).disabled(panel.busy)
                        .on_click(cx.listener(move |_, _, window, cx| {
                            let (this, mains) = (cx.entity().downgrade(), mains.clone());
                            confirm_main_versions(&name, mains.len(), window, cx, move |cx| { let _ = this.update(cx, |this, cx| this.use_main_versions(&mains, cx)); });
                        }))))
            })
            .children(rows)
    }

    fn version_row(&self, difference: &Difference, cx: &mut Context<Self>) -> Div {
        let panel = &self.main_machine.panel;
        let sent = panel.sent(&difference.entry);
        let entry = difference.entry.clone();
        let (text, color) = match sent {
            Some(sent) => sent.text(),
            None if difference.kind == ChangeKind::Gone => (format!("{}. {}", difference.title, difference.detail), theme::muted()),
            None => (and_list(&difference.machines.iter().map(|machine| machine.name.as_str()).collect::<Vec<_>>()), theme::muted()),
        };
        let leave = {
            let entry = entry.clone();
            Button::new(SharedString::from(format!("main-machine-leave-{entry}"))).ghost().small().label(tr_shared("main_machine_leave", &[])).text_color(theme::muted()).disabled(panel.busy)
                .on_click(cx.listener(move |this, _, _, cx| this.leave_picked(vec![entry.clone()], cx)))
        };
        div().border_t_1().border_color(theme::border()).px(px(14.)).py(px(10.)).flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(12.))
                .child(chrome::small_icon(if panel.done(difference) { IconName::Check } else { item_icon(&difference.item) }, 16., if panel.done(difference) { theme::success() } else { theme::muted() }))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(difference.name.clone()))
                    .child(div().text_size(px(12.5)).text_color(color).whitespace_normal().child(text)))
                .children(self.more_button(difference, cx)))
            .when(sent.is_none(), |el| el.child(div().pl(px(28.)).flex().flex_wrap().items_center().gap(px(6.))
                .children(difference.options.iter().enumerate().filter(|(_, option)| option.keep != Keep::Delete).map(|(index, option)| {
                    let entry = entry.clone();
                    Button::new(SharedString::from(format!("main-machine-pick-{entry}-{index}"))).outline().small().label(option.text.clone()).disabled(panel.busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.sync_picked(vec![(entry.clone(), index)], cx)))
                }).collect::<Vec<_>>()).child(leave)))
            .children(failure_lines(difference))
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

/// A opção que faz valer a versão da principal, quando as duas existem.
fn main_version(difference: &Difference) -> Option<usize> {
    if difference.kind != ChangeKind::Changed { return None; }
    difference.options.iter().position(|option| option.keep == Keep::Main)
}

/// Troca a versão das outras máquinas em tudo o que está na lista.
fn confirm_main_versions(main: &str, count: usize, window: &mut Window, cx: &mut App, act: impl Fn(&mut App) + 'static) {
    chrome::confirm_alert(window, cx, tr_shared("main_machine_choices_main_confirm_title", &[("machine", main), ("count", count.to_string().as_str())]),
        tr_shared("main_machine_choices_main_confirm_body", &[]), tr_shared("main_machine_choices_main_go", &[]), ButtonVariant::Primary, move |_, cx| { act(cx); true });
}

/// O programa de um plugin não tem cópia: para voltar, instala-se de novo.
fn deletion_effect(entry: &str) -> &'static str {
    if entry.starts_with("claude_plugins/") { "main_machine_delete_confirm_plugin" } else { "main_machine_delete_confirm_body" }
}

/// Apagar alcança todas as máquinas, inclusive as que não estão nesta tela.
fn confirm_deletion(entry: &str, name: &str, window: &mut Window, cx: &mut App, act: impl Fn(&mut App) + 'static) {
    chrome::confirm_alert(window, cx, tr_shared("main_machine_delete_confirm_title", &[("name", name)]), tr_shared(deletion_effect(entry), &[]),
        tr_shared("main_machine_delete_all", &[]), ButtonVariant::Danger, move |_, cx| { act(cx); true });
}

/// Se dá para trocar "Receber ajustes", e a frase embaixo. A escolha guarda identificadores: sem o dela, nada mudaria.
fn receive_state(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>, server: &str) -> (bool, &'static str) {
    let known = rules::gate(servers, reads, remembered).machines.iter().any(|machine| machine.server == server && machine.separable);
    (known, if known { "main_machine_receive_toggle_hint" } else { "main_machine_receive_unknown" })
}

fn not_received(failure: &MachineFailure) -> String {
    tr_shared("main_machine_not_received", &[("machine", failure.name.as_str()), ("reason", failure.reason.as_str())])
}

/// Quem não recebeu no último envio, com o motivo e o que o programa respondeu.
fn failure_lines(difference: &Difference) -> Option<Stateful<Div>> {
    let failures = &difference.sync.as_ref().filter(|sync| sync.state == SyncState::Failed)?.failures;
    (!failures.is_empty()).then(|| div().id(SharedString::from(format!("main-machine-failed-{}", difference.entry))).role(Role::Alert).mt(px(8.)).flex().flex_col().gap(px(2.)).text_size(px(12.5))
        .children(failures.iter().map(|failure| div().flex().flex_col()
            .child(div().text_color(theme::danger_text()).whitespace_normal().child(not_received(failure)))
            .when(!failure.detail.is_empty(), |el| el.child(div().text_color(theme::muted()).whitespace_normal().child(failure.detail.clone()))))))
}

fn card() -> Div {
    div().flex().items_center().gap(px(13.)).p(px(13.)).rounded(px(13.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
}

fn icon_box(icon: IconName, ink: Hsla, fill: Hsla) -> Div {
    div().size(px(40.)).flex_shrink_0().rounded(px(11.)).bg(fill).flex().items_center().justify_center().child(chrome::small_icon(icon, 20., ink))
}

/// Botão alto do painel; a cor é de quem chama.
fn press(id: impl Into<ElementId>, label: &str, enabled: bool) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(label.to_owned()).h(px(46.)).min_w(px(130.)).px(px(12.)).rounded(px(12.)).flex().items_center().justify_center()
        .text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(div().truncate().child(label.to_owned()))
        .when(enabled, |el| el.focusable().tab_stop(true).cursor_pointer().focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)])))
}

fn group_icon(group: Group) -> IconName {
    match group {
        Group::Keys => IconName::Key,
        Group::Skills => IconName::Blocks,
        Group::Plugins => IconName::Puzzle,
        Group::Agents => IconName::Bot,
        Group::Other => IconName::SlidersHorizontal,
    }
}

fn item_icon(item: &str) -> IconName {
    match item {
        "claude_skills" => IconName::Blocks,
        "claude_plugins" => IconName::Puzzle,
        "claude_hooks" => IconName::Webhook,
        "claude_agents" => IconName::Bot,
        "claude_mcp" => IconName::Plug,
        "claude_env" => IconName::Terminal,
        "claude_instructions" => IconName::FileText,
        "codex" => IconName::FileCode,
        "engines" => IconName::Boxes,
        "api_keys" => IconName::Key,
        "claude_settings" | "hangar_prefs" | "hangar_settings" => IconName::SlidersHorizontal,
        _ => IconName::Package,
    }
}

// ---- O palco pequeno ----

#[derive(Clone, Debug, PartialEq)]
struct Stop { name: String, icon: IconName, main: bool }

/// As paradas e os saltos entre elas, na ordem em que acontecem. Com `repeat`, a viagem recomeça até o envio terminar, cada uma com um
/// dos ícones; `back`: também há o que trazer no sentido contrário.
#[derive(Clone, Debug, PartialEq)]
struct Trip { stops: Vec<Stop>, hops: Vec<(usize, usize)>, icons: Vec<IconName>, repeat: bool, back: bool, sent: Option<Instant>, done: Option<Instant> }

impl Trip {
    fn length(&self) -> f32 { HOPS[self.hops.len().clamp(1, 2) - 1] + HOP_SECS }

    /// Quantas viagens cabem: depois do teto o palco para, para um envio parado não animar para sempre. `done`: segundos até o fim do envio.
    fn trips(&self, done: Option<f32>) -> f32 {
        if !self.repeat { return 1.; }
        done.map_or(MAX_TRIPS, |done| (done / self.length()).ceil().clamp(1., MAX_TRIPS))
    }
}

const ROUTE_HEIGHT: f32 = 150.;
const ROUTE_Y: f32 = 84.;
/// Quando cada salto parte, depois do toque, em segundos.
const HOPS: [f32; 2] = [0.15, 1.1];
const HOP_SECS: f32 = 0.95;
const MAX_TRIPS: f32 = 30.;

/// Desenhado numa view própria, guardada entre quadros: a viagem redesenha só ela, não a página.
#[derive(IntoElement)]
struct Route { key: ElementId, width: f32, path: Trip }

struct RouteView { width: f32, path: Trip }

impl RenderOnce for Route {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { key, width, path } = self;
        let first = path.clone();
        let view = chrome::keyed_view(key, window, cx, |_| RouteView { width, path: first });
        view.update(cx, |view, cx| if view.width != width || view.path != path { (view.width, view.path) = (width, path); cx.notify(); });
        view.cached(StyleRefinement::default().w(px(width)).h(px(ROUTE_HEIGHT)))
    }
}

/// Um arco por cima, saindo do lado de uma parada e chegando ao lado da outra.
fn hop(from: Spot, to: Spot) -> Curve {
    let way = if to.0 >= from.0 { 1. } else { -1. };
    [(from.0 + 30. * way, from.1), (from.0 + 50. * way, from.1 - 34.), (to.0 - 50. * way, to.1 - 34.), (to.0 - 30. * way, to.1)]
}

impl Render for RouteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Trip { stops, hops, icons, repeat, back, sent, done } = &self.path;
        let still = !chrome::motion_allowed(cx);
        let now = sent.map_or(0., |sent| sent.elapsed().as_secs_f32());
        let clock = Clock { now, still };
        let last = HOPS[hops.len().clamp(1, 2) - 1];
        let ended = sent.zip(*done).map(|(sent, done)| done.saturating_duration_since(sent).as_secs_f32());
        let (length, trips) = (self.path.length(), self.path.trips(ended));
        // O selo só entra com a confirmação, e nunca antes de o ícone pousar.
        let landed = ended.map(|ended| if *repeat { trips * length } else { (last + 0.8).max(ended) });
        let moving = sent.is_some() && !still && now < landed.map_or(if *repeat { trips * length } else { stage::RELEASE }, |at| at + 1.);
        if moving { window.request_animation_frame(); }
        let share: &[f32] = match stops.len() { 1 => &[0.5], 2 => &[0.3, 0.7], _ => &[0.15, 0.5, 0.85] };
        let spots: Vec<Spot> = share.iter().map(|x| (x * self.width, ROUTE_Y)).collect();
        let start = |order: usize| sent.map(|_| HOPS[order.min(1)]);
        let (mut strokes, mut rings, mut parcels) = (Vec::new(), Vec::new(), Vec::new());
        for (order, (from, to)) in hops.iter().enumerate() {
            let curve = hop(spots[*from], spots[*to]);
            strokes.push(Stroke { parts: stage::dotted(&curve, if moving { now * 14. } else { 0. }), width: 1.8, color: theme::accent_text().opacity(0.5) });
            strokes.push(Stroke { parts: stage::solid(&curve, clock.since(start(order), GLIDE)), width: 2.6, color: theme::accent() });
        }
        // Dali em diante, só a viagem de agora.
        let trip = (now / length).floor().min(trips - 1.);
        let now = now - trip * length;
        let clock = Clock { now, still };
        let landed = landed.map(|at| at - trip * length);
        let icon = icons[trip as usize % icons.len()];
        let hops: Vec<(usize, usize)> = if *back && trip as usize % 2 == 1 { hops.iter().rev().map(|(from, to)| (*to, *from)).collect() } else { hops.clone() };
        for (order, (from, to)) in hops.iter().enumerate() {
            let curve = hop(spots[*from], spots[*to]);
            let Some(at) = start(order).filter(|_| !still) else { continue };
            let u = (now - at - 0.75) / 0.9;
            if (0. ..1.).contains(&u) {
                rings.push(Ring { center: spots[*to], radius: 30. + motion::ease_out(u) * 40., color: theme::accent().opacity((1. - u) * 0.7), width: 1.4 });
            }
            if let Some((at, shown, scale)) = stage::flight(clock, at, false, &curve) { parcels.push(stage::parcel(at, scale, shown, icon)); }
        }
        let room = self.width * if stops.len() > 2 { 0.33 } else { 0.4 };
        let nodes: Vec<Div> = stops.iter().enumerate().map(|(i, stop)| {
            let arrives = hops.iter().position(|(_, to)| *to == i).and_then(start);
            let bump = |peak: f32, secs: f32| arrives.map_or(0., |at| clock.bump(at + peak, secs));
            stage::node(Node { at: spots[i], size: stage::TILE * (1. + 0.09 * bump(0.72, 0.34)), icon: stop.icon, opacity: 1.,
                lit: if stop.main { 1. } else { 0.8 * bump(0.7, 0.7) }, label: Some((stop.name.clone(), room, 1.)), side: None,
                badge: landed.map(|at| (Badge::Done, clock.spring(at, 0.45))) })
        }).collect();
        div().relative().w(px(self.width)).h(px(ROUTE_HEIGHT)).child(stage::drawing(rings, strokes)).children(nodes).children(parcels)
    }
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::super::preview;
    use super::{APPLY_FOR, Headline, LOST_AFTER, MAX_TRIPS, Panel, Sent, Trip, confirm_deletion, confirm_main_versions, confirm_promotion, lost_text, receive_state};
    use crate::{api::main_machine as rules, i18n::tr_shared};
    use gpui_kit::assets::IconName;
    use ::gpui::{App, AppContext, Context, IntoElement, KeyUpEvent, Keystroke, Render, TestAppContext, VisualTestContext, Window, div};
    use rules::{Keep, SyncState};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn the_button_takes_only_what_is_missing_and_still_checked() {
        let (servers, reads) = preview::many();
        let differences = rules::differences(&servers, &reads);
        let all: Vec<&rules::Difference> = differences.iter().collect();
        let mut panel = Panel::default();
        let entries = |panel: &Panel| panel.chosen(&all).into_iter().map(|(entry, _)| entry).collect::<Vec<_>>();
        assert_eq!(entries(&panel), ["claude_mcp/figma", "claude_mcp/linear", "claude_skills/skills/hooked-ux", "claude_skills/skills/impeccable"]);
        for (entry, option) in panel.chosen(&all) {
            let option = &differences.iter().find(|difference| difference.entry == entry).unwrap().options[option];
            assert!(option.missing && option.keep != Keep::Delete, "{entry}");
        }
        panel.skip("claude_mcp/figma");
        assert_eq!(entries(&panel).len(), 3);
        panel.skip("claude_mcp/figma");
        assert_eq!(entries(&panel).len(), 4);
    }

    fn split(differences: &[rules::Difference]) -> (Vec<&rules::Difference>, Vec<&rules::Difference>) { differences.iter().partition(|difference| difference.missing()) }
    fn send(panel: &mut Panel, list: &[&rules::Difference]) {
        for difference in list { panel.sent.push(Sent::new((*difference).clone(), difference.options[0].clone())); }
    }
    fn finish(panel: &mut Panel) { for sent in &mut panel.sent { sent.done = Some(sent.at); } }

    #[test]
    fn the_headline_follows_the_copy_and_then_the_choices() {
        let (servers, reads) = preview::many();
        let differences = rules::differences(&servers, &reads);
        let (missing, versions) = split(&differences);
        let mut panel = Panel::default();
        assert_eq!((panel.headline(&missing, &versions), panel.headline(&[], &versions)), (Headline::Ask, Headline::Choose));
        send(&mut panel, &missing);
        assert_eq!(panel.headline(&missing, &versions), Headline::Copying);
        let last = panel.sent.len() - 1;
        for sent in &mut panel.sent[..last] { sent.done = Some(sent.at); }
        assert_eq!(panel.headline(&missing, &versions), Headline::Copying, "só termina quando todas confirmam");
        finish(&mut panel);
        assert_eq!((panel.headline(&missing, &versions), panel.headline(&missing, &[])), (Headline::Copied, Headline::Equal));
        send(&mut panel, &versions);
        assert_eq!(panel.headline(&missing, &versions), Headline::Copying);
        finish(&mut panel);
        assert_eq!((panel.headline(&missing, &versions), panel.headline(&[], &versions)), (Headline::Equal, Headline::Equal));
    }

    #[test]
    fn deleting_is_not_called_copying() {
        let (servers, reads) = preview::many();
        let differences = rules::differences(&servers, &reads);
        let (missing, versions) = split(&differences);
        let skill = missing.iter().copied().find(|difference| difference.options.iter().any(|option| option.keep == Keep::Delete)).unwrap();
        let option = skill.options.iter().find(|option| option.keep == Keep::Delete).unwrap().clone();
        let mut panel = Panel::default();
        panel.sent.push(Sent::new(skill.clone(), option));
        assert_eq!((panel.headline(&[skill], &[]), panel.headline(&[skill], &versions)), (Headline::Deleting, Headline::Choose));
        finish(&mut panel);
        assert_eq!(panel.headline(&[skill], &versions), Headline::Choose);
    }

    #[test]
    fn a_machine_that_goes_off_does_not_hold_what_the_others_can_still_copy() {
        let (servers, mut reads) = preview::many();
        let differences = rules::differences(&servers, &reads);
        let (missing, _) = split(&differences);
        let (from_pc, rest): (Vec<&rules::Difference>, Vec<&rules::Difference>) = missing.iter().copied().partition(|difference| difference.options[0].server == "pc");
        let mut panel = Panel::default();
        send(&mut panel, &from_pc);
        reads.insert("pc".into(), rules::Read::Offline);
        panel.follow(&servers, &reads, &rules::differences(&servers, &reads));
        assert_eq!(panel.sent.len(), from_pc.len(), "continua esperando a máquina voltar");
        assert_eq!((panel.headline(&missing, &[]), panel.headline(&from_pc, &[])), (Headline::Ask, Headline::Copying));
        assert_eq!(panel.chosen(&missing).len(), rest.len());
    }

    #[test]
    fn what_differs_again_after_the_copy_is_shown_again() {
        let (servers, reads) = preview::one(None);
        let differences = rules::differences(&servers, &reads);
        let mut panel = Panel::default();
        send(&mut panel, &differences.iter().collect::<Vec<_>>());
        finish(&mut panel);
        assert!(panel.follow(&servers, &reads, &differences) && panel.sent.is_empty());
    }

    #[test]
    fn a_long_batch_counts_the_deadline_from_its_last_activity() {
        let (servers, sending) = preview::one(Some("sending"));
        let differences = rules::differences(&servers, &sending);
        let mut panel = Panel::default();
        send(&mut panel, &differences.iter().collect::<Vec<_>>());
        let start = panel.sent[0].at;
        panel.follow_at(&servers, &sending, &differences, start + APPLY_FOR * 3);
        let (servers, done) = preview::one(Some("done"));
        panel.follow_at(&servers, &done, &differences, start + APPLY_FOR * 3 + APPLY_FOR / 2);
        assert_eq!(panel.sent.len(), 1, "a outra máquina ainda tem a vez dela");
    }

    #[test]
    fn what_was_unchecked_stays_so_when_its_machine_goes_away_and_returns() {
        let (servers, reads) = preview::many();
        let mut panel = Panel::default();
        panel.skip("claude_mcp/figma");
        panel.follow(&servers, &rules::Reads::new(), &[]);
        let differences = rules::differences(&servers, &reads);
        panel.follow(&servers, &reads, &differences);
        assert!(panel.chosen(&differences.iter().collect::<Vec<_>>()).iter().all(|(entry, _)| entry != "claude_mcp/figma"));
    }

    #[test]
    fn the_trip_repeats_until_the_copy_ends_and_never_forever() {
        let mut trip = Trip { stops: Vec::new(), hops: vec![(0, 1), (1, 2)], icons: vec![IconName::Key], repeat: true, back: false, sent: None, done: None };
        let length = trip.length();
        assert_eq!([Some(0.), Some(length * 2.5), Some(length * 1000.), None].map(|done| trip.trips(done)), [1., 3., MAX_TRIPS, MAX_TRIPS]);
        trip.repeat = false;
        assert_eq!(trip.trips(None), 1.);
    }

    #[test]
    fn a_whole_batch_that_got_lost_is_one_short_warning() {
        let names: Vec<String> = ["a", "b", "c", "d", "e"].map(str::to_owned).to_vec();
        let text = lost_text(names);
        assert!(text.contains("+2") && !text.contains('\n'), "{text}");
    }

    #[test]
    fn a_sent_difference_is_done_only_when_the_machines_confirm() {
        let (servers, reads) = preview::one(None);
        let differences = rules::differences(&servers, &reads);
        let difference = differences[0].clone();
        let mut panel = Panel::default();
        panel.sent.push(Sent::new(difference.clone(), difference.options[0].clone()));

        let (servers, sending) = preview::one(Some("sending"));
        panel.follow(&servers, &sending, &rules::differences(&servers, &sending));
        assert!(panel.sent[0].done.is_none() && panel.sent[0].sync.is_some());

        // A máquina caiu: a diferença sumiu da leitura, mas ninguém confirmou nada.
        panel.follow(&servers, &rules::Reads::new(), &[]);
        assert!(panel.sent[0].done.is_none());

        let (servers, done) = preview::one(Some("done"));
        assert!(panel.follow(&servers, &done, &rules::differences(&servers, &done)));
        assert!(panel.sent[0].done.is_some());
    }

    #[test]
    fn a_failed_send_gives_the_buttons_back() {
        let (servers, reads) = preview::one(None);
        let difference = rules::differences(&servers, &reads).remove(0);
        let mut panel = Panel::default();
        panel.sent.push(Sent::new(difference.clone(), difference.options[0].clone()));
        let (servers, failed) = preview::one(Some("failed"));
        let differences = rules::differences(&servers, &failed);
        assert!(panel.follow(&servers, &failed, &differences) && panel.sent.is_empty());
        assert!(!differences[0].sync.as_ref().unwrap().failures.is_empty(), "o motivo continua na diferença");
    }

    #[test]
    fn a_send_the_machine_forgot_gives_the_buttons_back_with_a_warning() {
        let (servers, sending) = preview::one(Some("sending"));
        let difference = rules::differences(&servers, &sending).remove(0);
        let mut panel = Panel::default();
        panel.sent.push(Sent::new(difference.clone(), difference.options[0].clone()));
        let start = panel.sent[0].at;
        panel.follow_at(&servers, &sending, &rules::differences(&servers, &sending), start);
        assert_eq!(panel.sent[0].sync.as_ref().map(|sync| sync.state), Some(SyncState::Sending));

        // Fora do ar ela não disse nada: continua valendo, por mais que demore.
        let gone = rules::Reads::from([(difference.options[0].server.clone(), rules::Read::Offline)]);
        panel.follow_at(&servers, &gone, &[], start + LOST_AFTER * 10);
        assert_eq!(panel.sent.len(), 1);

        // Voltou, ainda vê a diferença e não sabe do envio.
        let (servers, back) = preview::one(None);
        let differences = rules::differences(&servers, &back);
        panel.follow_at(&servers, &back, &differences, start + LOST_AFTER * 11);
        assert_eq!((panel.sent.len(), panel.error.is_none()), (1, true), "a primeira leitura sem ele ainda não prova nada");
        assert!(panel.follow_at(&servers, &back, &differences, start + LOST_AFTER * 12));
        assert!(panel.sent.is_empty() && panel.error.is_some());
    }

    #[test]
    fn a_machine_that_never_gets_it_gives_the_buttons_back_after_the_deadline() {
        let (servers, reads) = preview::one(None);
        let differences = rules::differences(&servers, &reads);
        let mut panel = Panel::default();
        panel.sent.push(Sent::new(differences[0].clone(), differences[0].options[0].clone()));
        let start = panel.sent[0].at;
        // O PC terminou, e outra máquina continua vendo a diferença.
        let (servers, done) = preview::one(Some("done"));
        panel.follow_at(&servers, &done, &differences, start + APPLY_FOR / 2);
        assert_eq!(panel.sent[0].sync.as_ref().map(|sync| sync.state), Some(SyncState::Done));
        assert!(panel.follow_at(&servers, &done, &differences, start + APPLY_FOR));
        assert!(panel.sent.is_empty() && panel.error.is_none(), "nada reiniciou: sem aviso");
    }

    #[test]
    fn an_older_failure_does_not_end_the_new_send() {
        let (servers, failed) = preview::one(Some("failed"));
        let difference = rules::differences(&servers, &failed).remove(0);
        let old = rules::failed_syncs(&failed, &difference.entry);
        assert_eq!(old.len(), 1);
        let mut panel = Panel::default();
        panel.sent.push(Sent { old, ..Sent::new(difference.clone(), difference.options[0].clone()) });
        let start = panel.sent[0].at;
        panel.follow_at(&servers, &failed, std::slice::from_ref(&difference), start);
        assert_eq!(panel.sent.len(), 1);
    }

    #[test]
    fn the_warning_of_the_last_time_leaves_when_the_page_opens_again() {
        let mut panel = Panel { error: Some("x".into()), ..Default::default() };
        panel.reopened();
        assert!(panel.error.is_none());
    }

    #[test]
    fn a_finished_deletion_says_it_was_deleted() {
        let (servers, reads) = preview::many();
        let gone = rules::differences(&servers, &reads).into_iter().find(|difference| difference.options.iter().any(|option| option.keep == Keep::Delete)).unwrap();
        let option = gone.options.iter().find(|option| option.keep == Keep::Delete).unwrap().clone();
        let original = gone.detail.clone();
        let mut sent = Sent::new(gone, option);
        assert_eq!((sent.text().0, sent.label()), (tr_shared("main_machine_deleting", &[]), tr_shared("main_machine_deleting", &[])));
        sent.done = Some(sent.at);
        assert_eq!(sent.label(), tr_shared("main_machine_deleted", &[]));
        assert_eq!(sent.text().0, tr_shared("main_machine_deleted_all", &[]));
        assert_ne!(sent.text().0, original);
    }

    #[test]
    fn a_machine_the_app_can_not_name_can_not_change_who_receives() {
        let (mut servers, reads) = (preview::servers(), preview::sent(["done"; 3]));
        assert_eq!(receive_state(&servers, &reads, None, "office"), (true, "main_machine_receive_toggle_hint"));
        servers.last_mut().unwrap().lan = None;
        assert_eq!(receive_state(&servers, &reads, None, "office"), (false, "main_machine_receive_unknown"));
        assert!(receive_state(&servers, &reads, None, "pc").0);
    }

    struct Host;
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
    }

    #[::gpui::test]
    fn making_a_machine_the_main_one_waits_for_the_confirmation(cx: &mut TestAppContext) {
        waits_for_the_confirmation(cx, |window, cx, count| confirm_promotion("Notebook", window, cx, move |_| count.set(count.get() + 1)));
    }

    #[::gpui::test]
    fn replacing_the_other_versions_waits_for_the_confirmation(cx: &mut TestAppContext) {
        waits_for_the_confirmation(cx, |window, cx, count| confirm_main_versions("Notebook", 2, window, cx, move |_| count.set(count.get() + 1)));
    }

    #[::gpui::test]
    fn deleting_on_all_waits_for_the_confirmation(cx: &mut TestAppContext) {
        waits_for_the_confirmation(cx, |window, cx, count| confirm_deletion("claude_skills/skills/foto", "foto", window, cx, move |_| count.set(count.get() + 1)));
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
