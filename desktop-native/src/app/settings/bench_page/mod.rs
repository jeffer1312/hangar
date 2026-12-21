//! Configurações › Bancada de agentes: o resultado de uma rodada (veredito, placar, por caso e o detalhe de cada
//! execução) e o andamento da rodada ativa. A rodada é do servidor, nunca da página: abrir ou sair só relê o que o
//! servidor diz, e parar passa por confirmação. O evento `bench` da lista ao vivo mantém a pílula da barra de cima e
//! avisa no sistema quando a rodada termina.
mod cases;
mod competitor_form;
mod detail;
mod live;
mod new_run;
mod result;
pub(crate) use result::verdict_card_view;

use super::*;
use super::super::device::Remote;
use super::page_kit::{Look, Toast, page_head, press};
use crate::api::bench::{Draft, Event, ExecDetail, Overview, RunDetail, RunSummary};
use gpui_kit::base::Button as Press;
use result::Category;

const TIMEOUT: u64 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab { #[default] Result, NewRun, Cases }

/// O que a aba Resultado mostra.
#[derive(Debug, PartialEq)]
pub(super) enum Shown<'a> { Loading, Failed(String), Empty, Live(&'a RunSummary), Done(&'a RunSummary) }

/// O estado da página; mora nas Configurações e sobrevive a sair e voltar.
#[derive(Default)]
pub(in crate::app) struct PageUi {
    tab: Tab,
    overview: Remote<Overview>,
    overview_for: Option<u64>,
    /// A rodada escolhida no seletor; sem escolha, a ativa ou a mais nova.
    chosen: Option<String>,
    run: Remote<RunDetail>,
    run_for: Option<String>,
    category: Category,
    open_case: Option<String>,
    open_competitor: Option<String>,
    exec: Remote<ExecDetail>,
    exec_for: Option<(String, String)>,
    /// De qual (rodada, execução) é o detalhe guardado: outra escolhida não mostra o anterior enquanto o dela chega.
    exec_shown: Option<(String, String)>,
    /// A rodada ativa de cada servidor: a última notícia dela, do evento ou da leitura.
    live: HashMap<String, RunSummary>,
    /// Rodadas vistas ativas neste processo; só elas avisam ao terminar, e uma vez cada.
    seen_active: HashSet<String>,
    notified: HashSet<String>,
    /// Servidores em que a bancada já tem uso (o `available` do evento e do overview): só neles a página, a busca e a dica aparecem.
    available: HashSet<String>,
    /// A rodada que o Parar pediu, esperando a confirmação do diálogo.
    pending_stop: Option<String>,
    /// A rodada e o teto novo que o Continuar pediu, esperando a confirmação.
    pending_continue: Option<(String, Option<f64>)>,
    /// Um evento mudou a rodada ativa depois que a leitura do overview saiu: a resposta dela, mais velha, não mexe na ativa.
    live_after_read: bool,
    /// O campo do teto novo da rodada parada pelo teto, criado no primeiro desenho; `cap_for` é a rodada que ele preencheu.
    cap_input: Option<Entity<InputState>>,
    cap_for: Option<String>,
    /// O teto digitado que não serve, com o motivo.
    cap_error: Option<String>,
    action: Remote<()>,
    toast: Toast,
    new_run: new_run::NewRunUi,
    cases: cases::CasesUi,
}

/// O que o evento `bench` mudou.
#[derive(Debug, Default, PartialEq)]
pub(super) struct EventOutcome { pub changed: bool, pub progressed: bool, pub notify: Option<crate::api::bench::Finished>, pub available: bool }

impl PageUi {
    /// Voltar à página relê tudo do servidor; o que já estava na tela fica até a resposta chegar.
    pub(super) fn opened(&mut self) {
        (self.run_for, self.exec_for, self.pending_stop, self.pending_continue, self.cap_for) = (None, None, None, None, None);
        self.new_run.opened();
        self.cases.opened();
    }

    /// O número da aba Casos: testes que esperam revisão na suíte mostrada.
    pub(super) fn cases_badge(&self) -> Option<usize> { Some(self.cases.review_count()).filter(|n| *n > 0) }

    /// A aba Resultado com a rodada ativa: depois do Começar ou quando ela já existia.
    pub(super) fn show_live(&mut self) {
        (self.tab, self.chosen, self.open_case, self.run_for) = (Tab::Result, None, None, None);
    }

    /// A busca das Configurações escolheu uma das abas.
    pub(super) fn search_result(&mut self, key: &str) {
        self.tab = match key { "bench_tab_new" => Tab::NewRun, "bench_tab_cases" => Tab::Cases, _ => Tab::Result };
    }

    /// Outro servidor na tela: o que era do anterior sai antes de chegar o dele.
    fn switched(&mut self) {
        (self.overview_for, self.run_for, self.exec_for, self.chosen, self.open_case) = (None, None, None, None, None);
        (self.pending_stop, self.pending_continue) = (None, None);
        self.overview.reset();
        self.run.reset();
        self.exec.reset();
        // Parar ou Continuar ainda em voo era do outro servidor: não prende nem avisa aqui.
        self.action.reset();
        self.new_run = new_run::NewRunUi::default();
        // Os campos de texto ficam; o formulário se enche com o rascunho do outro servidor.
        let inputs = std::mem::take(&mut self.cases).into_inputs();
        self.cases.keep_inputs(inputs);
    }

    fn set_live(&mut self, server: &str, active: Option<RunSummary>) -> bool {
        match active {
            Some(run) => {
                self.seen_active.insert(run.run_id.clone());
                self.live.insert(server.to_owned(), run.clone()).as_ref() != Some(&run)
            }
            None => self.live.remove(server).is_some(),
        }
    }

    /// `true` quando mudou.
    fn set_available(&mut self, server: &str, on: bool) -> bool {
        if on { self.available.insert(server.to_owned()) } else { self.available.remove(server) }
    }

    pub(super) fn available(&self, server: &str) -> bool { self.available.contains(server) }

    /// A leitura do overview sai daqui: o evento que chegar depois vale mais que ela para a rodada ativa.
    fn start_overview(&mut self) -> u64 {
        self.live_after_read = false;
        self.overview.start()
    }

    pub(super) fn receive_overview(&mut self, server: &str, seq: u64, result: Result<Overview, String>) {
        let result = result.map(|mut overview| {
            overview.runs.sort_by(|a, b| b.created_ts.total_cmp(&a.created_ts));
            overview
        });
        if !self.overview.finish(seq, result) { return; }
        let active = self.overview.ok().and_then(|o| o.active.clone()).filter(|a| a.state.active());
        if !self.live_after_read { self.set_live(server, active); }
        if let Some(on) = self.overview.ok().map(|o| o.available) { self.set_available(server, on); }
    }

    pub(super) fn receive_event(&mut self, server: &str, event: Event) -> EventOutcome {
        let available = self.set_available(server, event.available);
        let before = self.live.get(server).map(|a| (a.done, a.failed, a.running.len(), a.state));
        let active = event.active.filter(|a| a.state.active());
        let current = active.as_ref().map(|a| a.run_id.clone());
        // Andando de novo, o próximo fim dela avisa outra vez.
        if let Some(id) = &current { self.notified.remove(id); }
        let mut changed = self.set_live(server, active);
        let after = self.live.get(server).map(|a| (a.done, a.failed, a.running.len(), a.state));
        let mut notify = None;
        // Continuar mantém o `run_id`: o fim de antes da retomada não tira a rodada que voltou a andar nem avisa de novo.
        if let Some(finished) = event.finished.filter(|f| current.as_deref() != Some(f.run_id.as_str())) {
            if self.live.get(server).is_some_and(|a| a.run_id == finished.run_id) { changed |= self.set_live(server, None); }
            // Só a rodada que esta tela viu andar avisa: o fim de uma antiga repetido na reconexão não.
            if self.seen_active.contains(&finished.run_id) && self.notified.insert(finished.run_id.clone()) { notify = Some(finished); }
        }
        self.live_after_read |= changed;
        EventOutcome { changed, progressed: before != after, notify, available }
    }

    /// A rodada da pílula: só enquanto há uma ativa no servidor da tela.
    pub(super) fn pill(&self, server: &str) -> Option<&RunSummary> { self.live.get(server).filter(|a| a.state.active()) }

    pub(super) fn shown(&self, server: &str) -> Shown<'_> {
        let active = self.live.get(server);
        let runs = self.overview.ok().map(|o| o.runs.as_slice()).unwrap_or_default();
        if let Some(id) = &self.chosen && active.is_none_or(|a| &a.run_id != id) && let Some(run) = runs.iter().find(|r| &r.run_id == id) {
            return Shown::Done(run);
        }
        if let Some(active) = active { return Shown::Live(active); }
        match &self.overview.value {
            None => Shown::Loading,
            Some(Err(error)) => Shown::Failed(error.clone()),
            Some(Ok(overview)) => overview.interrupted.as_ref().or(overview.runs.first()).map_or(Shown::Empty, Shown::Done),
        }
    }

    pub(super) fn ask_stop(&mut self, run_id: String) { self.pending_stop = Some(run_id); }

    /// O diálogo confirmou: devolve a rodada a parar, uma vez.
    pub(super) fn confirm_stop(&mut self) -> Option<String> { self.pending_stop.take() }

    pub(super) fn ask_continue(&mut self, run_id: String, max_usd: Option<f64>) { self.pending_continue = Some((run_id, max_usd)); }

    /// O diálogo confirmou: devolve a rodada a continuar e o teto novo, uma vez.
    pub(super) fn confirm_continue(&mut self) -> Option<(String, Option<f64>)> { self.pending_continue.take() }
}

/// O texto de uma falha de leitura: servidor sem a rota diz para atualizar.
fn failure(error: &Failure) -> String {
    if error.status == Some(404) { tr("bench_old_server") } else { Hangar::fetch_failure(error) }
}

/// A leitura do rascunho que saiu antes de uma gravação pode voltar com a versão de antes dela, ou com erro: a
/// mostrada fica.
pub(super) fn older_draft(draft: &mut Remote<Draft>, seq: u64, result: &Result<Draft, String>) -> bool {
    let shown = draft.ok().map(|shown| shown.revision);
    let older = match result {
        Ok(got) => shown.is_some_and(|revision| revision > got.revision),
        // A gravação confirmou a mostrada no meio desta leitura (`install_draft` tirou a espera sem trocar o número).
        Err(_) => shown.is_some() && !draft.loading && seq == draft.seq,
    };
    if older && seq == draft.seq { draft.loading = false; }
    older
}

/// O rascunho que uma gravação devolveu. Versão mais velha que a mostrada não volta (a resposta atrasada de antes do
/// Começar traria o `request_id` já usado), e a leitura em voo, que pode trazer uma mais nova, segue valendo.
pub(super) fn install_draft(draft: &mut Remote<Draft>, got: Draft) {
    if draft.ok().is_some_and(|shown| shown.revision > got.revision) { return; }
    if draft.loading { (draft.loading, draft.value) = (false, Some(Ok(got))); } else { draft.set(Ok(got)); }
}

/// A pílula da rodada ativa, sem o clique: a barra de cima e a animação da novidade desenham a mesma.
pub(crate) fn pill_view(run: &RunSummary) -> Button {
    let interrupted = run.state == crate::api::bench::RunState::Interrupted;
    let label = if interrupted { tr("bench_pill_interrupted") } else { tr("bench_pill_running") };
    let count = format!("{}/{}", run.done + run.failed, run.total);
    let progress = if run.total == 0 { 0. } else { (run.done + run.failed) as f32 * 100. / run.total as f32 };
    let color = if interrupted { theme::warning_text() } else { theme::accent() };
    let aria = tr("bench_pill_aria").replace("{feitas}", &(run.done + run.failed).to_string()).replace("{total}", &run.total.to_string());
    Button::new("bench-pill").ghost().h(px(28.)).w(px(170.)).min_w(px(130.)).px(px(6.)).accessibility_label(aria.clone()).tooltip(aria)
        .child(div().w_full().min_w_0().flex().flex_col().gap(px(3.))
            .child(div().w_full().flex().items_center().gap(px(8.)).text_size(px(11.))
                .child(div().flex_1().min_w_0().truncate().text_color(color).child(label))
                .child(div().flex_shrink_0().text_color(theme::muted()).child(count)))
            .child(gpui_kit::component::progress::Progress::new("bench-pill-progress").with_size(px(3.)).value(progress).color(color)))
}

impl Hangar {
    pub(in crate::app) fn bench_page_open(&self) -> bool { self.settings == Some(Page::Bench) && !self.settings_ui.live }

    pub(in crate::app) fn bench_page_opened(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.bench.opened();
        self.load_bench_overview(cx);
    }

    fn load_bench_overview(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let (connection, server) = (self.connection, self.active_key());
        let page = &mut self.settings_ui.bench;
        if page.overview_for.is_some_and(|c| c != connection) { page.switched(); }
        page.overview_for = Some(connection);
        let seq = page.start_overview();
        self.server_get(vec!["bench".into(), "overview".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Overview>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.receive_overview(&server, seq, result);
            cx.notify();
        });
    }

    fn load_bench_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench;
        page.run_for = Some(run_id.clone());
        let seq = page.run.start();
        self.server_get(vec!["bench".into(), "runs".into(), run_id.clone()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let page = &mut this.settings_ui.bench;
            if page.run_for.as_deref() != Some(run_id.as_str()) { return; }
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<RunDetail>(v).map_err(|_| tr("invalid_response")));
            page.run.finish(seq, result);
            cx.notify();
        });
    }

    fn load_bench_exec(&mut self, run_id: String, exec_id: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench;
        let key = (run_id.clone(), exec_id.clone());
        page.exec_for = Some(key.clone());
        let seq = page.exec.start();
        self.server_get(vec!["bench".into(), "runs".into(), run_id, "execs".into(), exec_id], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let page = &mut this.settings_ui.bench;
            if page.exec_for.as_ref() != Some(&key) { return; }
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<ExecDetail>(v).map_err(|_| tr("invalid_response")));
            if page.exec.finish(seq, result) { page.exec_shown = Some(key); }
            cx.notify();
        });
    }

    /// Pedido que muda a bancada. A resposta que chega depois da troca de servidor é do anterior e não toca a página.
    fn bench_send(&mut self, method: reqwest::Method, path: &[&str], body: Option<serde_json::Value>, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<serde_json::Value, Failure>, &mut Context<Self>) + 'static) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let path: Vec<String> = path.iter().map(|part| (*part).to_owned()).collect();
        run_no_window(&self.runtime, async move {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            api.server_send(method, &path, body, TIMEOUT).await
        }, cx, move |this: &mut Self, result, cx| if this.connection == connection { done(this, result, cx) });
    }

    /// Parar ou continuar a rodada; a resposta relê o andamento.
    fn bench_action(&mut self, run_id: String, verb: &'static str, body: serde_json::Value, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.settings_ui.bench.action.start();
        self.bench_send(reqwest::Method::POST, &["bench", "runs", &run_id, verb], Some(body), cx, move |this: &mut Self, result, cx| {
            let ok = result.is_ok();
            let page = &mut this.settings_ui.bench;
            if !page.action.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if ok {
                page.toast.show(tr(if verb == "stop" { "bench_stop_sent" } else { "bench_continue_sent" }), cx);
                this.load_bench_overview(cx);
            }
        });
    }

    fn ask_bench_stop(&mut self, run_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.bench.ask_stop(run_id);
        let weak = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("bench_stop_title"), tr("bench_stop_body"), tr("bench_stop_ok"), ButtonVariant::Danger, move |_, cx| {
            let _ = weak.update(cx, |this, cx| if let Some(id) = this.settings_ui.bench.confirm_stop() { this.bench_action(id, "stop", serde_json::json!({}), cx) });
            true
        });
    }

    /// Continuar a interrompida passa por confirmação; parada pelo teto, manda o teto novo.
    pub(super) fn ask_bench_continue(&mut self, run_id: String, max_usd: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.bench.ask_continue(run_id, max_usd);
        let body = match max_usd {
            Some(max) => tr("bench_continue_body_cap").replace("{teto}", &result::usd(max)),
            None => tr("bench_continue_body"),
        };
        let weak = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("bench_continue_title"), body, tr("bench_continue"), ButtonVariant::Primary, move |_, cx| {
            let _ = weak.update(cx, |this, cx| if let Some((id, max)) = this.settings_ui.bench.confirm_continue() {
                let body = max.map_or_else(|| serde_json::json!({}), |max| serde_json::json!({"max_usd": max}));
                this.bench_action(id, "continue", body, cx);
            });
            true
        });
    }

    /// O evento `bench` da lista ao vivo: a pílula, a página aberta e o aviso do fim. `None` = evento ilegível.
    pub(in crate::app) fn bench_event(&mut self, server: &str, data: &serde_json::Value, cx: &mut Context<Self>) -> Option<bool> {
        let event = serde_json::from_value::<Event>(data.clone()).ok()?;
        let outcome = self.settings_ui.bench.receive_event(server, event);
        if let Some(finished) = outcome.notify {
            let title = format!("Hangar · {}", tr("settings_page_bench"));
            let body = tr(match finished.state {
                crate::api::bench::RunState::Stopped => "bench_notify_stopped",
                crate::api::bench::RunState::Interrupted => "bench_notify_interrupted",
                _ => "bench_notify_done",
            });
            self.runtime.spawn_blocking(move || show_system_notification(&title, &body));
        }
        if self.bench_page_open() && server == self.active_key() && (outcome.changed || outcome.progressed) {
            // A grade relê no próximo desenho; sem rodada ativa, a lista de rodadas também (a que acabou entra nela).
            self.settings_ui.bench.run_for = None;
            if self.settings_ui.bench.live.get(server).is_none() { self.load_bench_overview(cx); }
        }
        // A bancada que passa a ter uso aparece na barra e na busca das Configurações.
        let shown = outcome.changed || outcome.progressed || outcome.available;
        if shown { cx.notify(); }
        Some(shown)
    }

    /// A pílula da barra de cima enquanto há rodada ativa: o progresso, e o clique abre a página.
    pub(in crate::app) fn render_bench_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let run = self.settings_ui.bench.pill(&self.active_key())?;
        Some(pill_view(run).on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Bench, window, cx))).into_any_element())
    }

    pub(in crate::app) fn render_bench_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        if self.settings_ui.bench.overview_for != Some(self.connection) { self.load_bench_overview(cx); }
        let server = self.active_key();
        let tab = self.settings_ui.bench.tab;
        let running = self.settings_ui.bench.pill(&server).is_some();
        self.bench_cases_ensure_list(cx);
        let badge = self.settings_ui.bench.cases_badge();
        let head = page_head(Page::Bench.seal(HERO_SEAL), tr("settings_page_bench"),
            vec![div().mt(px(4.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_subtitle")).into_any_element()], Vec::new());
        let tabs = div().mt(px(18.)).flex().items_center().gap(px(4.)).border_b_1().border_color(theme::border())
            .child(self.bench_tab("bench-tab-result", Tab::Result, tr("bench_tab_result"), running, None, cx))
            .child(self.bench_tab("bench-tab-new", Tab::NewRun, tr("bench_tab_new"), false, None, cx))
            .child(self.bench_tab("bench-tab-cases", Tab::Cases, tr("bench_tab_cases"), false, badge, cx));
        let mut aside = None;
        let body = match tab {
            Tab::Result => {
                let (body, panel) = self.render_bench_result(&server, window, cx);
                aside = panel;
                body
            }
            Tab::NewRun => {
                let (body, panel) = self.render_bench_new_run(&server, window, cx);
                aside = panel;
                body
            }
            Tab::Cases => self.render_bench_cases(window, cx),
        };
        // Sem o cabeçalho fixo, o selo e a troca de servidor das outras páginas de servidor moram aqui.
        let scope = self.render_bare_server_scope(cx.entity().downgrade(), cx);
        let page = div().relative().w_full().flex().flex_col().child(head)
            .when_some(scope, |el, scope| el.child(div().mt(px(14.)).child(scope))).child(tabs).child(body)
            .children(self.settings_ui.bench.toast.render(window, cx));
        let page = SettingsPage::bare(page);
        match aside { Some(panel) => page.aside(panel), None => page }
    }

    fn bench_tab(&self, id: &'static str, tab: Tab, label: String, pulse: bool, badge: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.settings_ui.bench.tab == tab;
        Press::new(id).selected(on).flex().items_center().gap(px(7.)).px(px(12.)).py(px(9.)).mb(px(-1.)).border_b_2()
            .border_color(if on { theme::accent() } else { transparent_black() })
            .text_size(px(13.5)).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .text_color(if on { theme::text() } else { theme::muted() }).cursor_pointer()
            .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.border_color(theme::accent_focus()))
            .when(pulse, |el| el.child(div().size(px(7.)).rounded_full().bg(theme::accent())))
            .child(label)
            .children(badge.map(cases::badge))
            .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.tab = tab; cx.notify(); }))
    }

    /// Botão discreto de tentar de novo depois de uma falha de leitura.
    fn bench_retry(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        press(id, Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, _, cx| {
            let page = &mut this.settings_ui.bench;
            (page.overview_for, page.run_for, page.exec_for) = (None, None, None);
            page.new_run.opened();
            page.cases.opened();
            this.load_bench_overview(cx);
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{PageUi, Shown};
    use crate::api::bench::{Event, Finished, Overview, RunState, RunSummary};

    fn run(id: &str, state: RunState, done: u32) -> RunSummary {
        RunSummary { run_id: id.into(), state, total: 4, done, created_ts: done as f64, ..Default::default() }
    }

    #[test]
    fn reopening_with_an_active_run_shows_its_progress_not_an_empty_page() {
        let mut page = PageUi::default();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(run("r2", RunState::Running, 1)), runs: vec![run("r1", RunState::Done, 4)], ..Default::default() }));
        page.opened();
        assert!(matches!(page.shown("pc"), Shown::Live(r) if r.run_id == "r2"));
        // Reaberto do zero (app reiniciado), o evento da lista já basta, antes da leitura chegar.
        let mut fresh = PageUi::default();
        fresh.receive_event("pc", Event { available: true, active: Some(run("r2", RunState::Stopping, 3)), finished: None });
        assert!(matches!(fresh.shown("pc"), Shown::Live(r) if r.state == RunState::Stopping));
        // Sem rodada nem leitura: carregando, não vazio.
        assert_eq!(PageUi::default().shown("pc"), Shown::Loading);
    }

    #[test]
    fn without_an_active_run_the_newest_finished_one_is_shown_or_the_chosen_one() {
        let mut page = PageUi::default();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: None, runs: vec![run("old", RunState::Done, 1), run("new", RunState::Done, 4)], ..Default::default() }));
        assert!(matches!(page.shown("pc"), Shown::Done(r) if r.run_id == "new"));
        page.chosen = Some("old".into());
        assert!(matches!(page.shown("pc"), Shown::Done(r) if r.run_id == "old"));
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview::default()));
        page.chosen = None;
        assert_eq!(page.shown("pc"), Shown::Empty);
    }

    /// O `available` do evento e do overview, por servidor; servidor sem o campo não tem a bancada.
    #[test]
    fn the_bench_is_available_only_on_servers_that_say_so() {
        let mut page = PageUi::default();
        assert!(!page.available("pc"));
        let old: Event = serde_json::from_value(serde_json::json!({"active": null, "finished": null})).unwrap();
        assert!(!page.receive_event("pc", old).available, "servidor antigo, sem o campo");
        assert!(!page.available("pc"));
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: None }).available, "mudou");
        assert!(page.available("pc") && !page.available("other"));
        assert!(!page.receive_event("pc", Event { available: true, active: None, finished: None }).available, "igual não muda");
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview::default()));
        assert!(!page.available("pc"), "o overview também diz");
    }

    #[test]
    fn the_pill_shows_only_while_a_run_is_active_on_this_server() {
        let mut page = PageUi::default();
        assert!(page.pill("pc").is_none());
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None });
        assert_eq!(page.pill("pc").map(|r| r.done), Some(1));
        assert!(page.pill("other").is_none());
        page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done }) });
        assert!(page.pill("pc").is_none());
    }

    #[test]
    fn the_finish_notifies_once_per_run_and_only_for_a_run_seen_running() {
        let mut page = PageUi::default();
        let finished = || Some(Finished { run_id: "r1".into(), state: RunState::Done });
        // Fim de uma rodada que esta tela nunca viu andar (repetido na reconexão): sem aviso.
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: finished() }).notify.is_none());
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 3)), finished: None });
        assert_eq!(page.receive_event("pc", Event { available: true, active: None, finished: finished() }).notify.map(|f| f.run_id), Some("r1".to_owned()));
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: finished() }).notify.is_none());
    }

    /// Começar com outra rodada já ativa (outro aparelho, outro clique): a tela vai para o andamento dela.
    #[test]
    fn going_live_shows_the_active_run_on_the_result_tab() {
        let mut page = PageUi::default();
        page.tab = super::Tab::NewRun;
        page.chosen = Some("old".into());
        page.receive_event("pc", Event { available: true, active: Some(run("r9", RunState::Running, 0)), finished: None });
        page.show_live();
        assert_eq!(page.tab, super::Tab::Result);
        assert!(matches!(page.shown("pc"), Shown::Live(r) if r.run_id == "r9"));
    }

    /// A interrompida não é ativa: sem pílula nem andamento, a página abre no Resultado dela, onde fica o Continuar.
    #[test]
    fn an_interrupted_run_opens_in_its_result_without_the_pill() {
        let mut page = PageUi::default();
        let stuck = run("r2", RunState::Interrupted, 3);
        page.receive_event("pc", Event { available: true, active: Some(stuck.clone()), finished: None });
        assert!(page.pill("pc").is_none(), "a pílula não conta a interrompida");
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { interrupted: Some(stuck.clone()), runs: vec![run("r1", RunState::Done, 4), stuck], ..Default::default() }));
        assert!(page.pill("pc").is_none());
        assert!(matches!(page.shown("pc"), Shown::Done(r) if r.run_id == "r2" && r.state == RunState::Interrupted));
    }

    #[test]
    fn continuing_needs_the_confirmation_and_carries_the_new_cap() {
        let mut page = PageUi::default();
        assert_eq!(page.confirm_continue(), None, "sem o Continuar, confirmar não manda nada");
        page.ask_continue("r1".into(), Some(15.));
        assert!(!page.action.loading, "o Continuar só abre o diálogo");
        assert_eq!(page.confirm_continue(), Some(("r1".to_owned(), Some(15.))));
        assert_eq!(page.confirm_continue(), None, "uma confirmação, um pedido");
    }

    #[test]
    fn stopping_needs_the_confirmation() {
        let mut page = PageUi::default();
        assert_eq!(page.confirm_stop(), None, "sem o Parar, confirmar não para nada");
        page.ask_stop("r1".into());
        assert!(!page.action.loading, "o Parar só abre o diálogo");
        assert_eq!(page.confirm_stop().as_deref(), Some("r1"));
        assert_eq!(page.confirm_stop(), None, "uma confirmação, um pedido");
    }

    /// A leitura que saiu antes do evento não desfaz o que ele disse: nem tira a rodada que começou, nem devolve a que acabou.
    #[test]
    fn an_older_overview_does_not_undo_the_event() {
        let mut page = PageUi::default();
        let seq = page.start_overview();
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 0)), finished: None });
        page.receive_overview("pc", seq, Ok(Overview { available: true, ..Default::default() }));
        assert!(page.pill("pc").is_some(), "a rodada que começou fica");
        let seq = page.start_overview();
        page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done }) });
        page.receive_overview("pc", seq, Ok(Overview { active: Some(run("r1", RunState::Running, 3)), available: true, ..Default::default() }));
        assert!(page.pill("pc").is_none(), "a que acabou não volta");
        let seq = page.start_overview();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(run("r2", RunState::Running, 0)), available: true, ..Default::default() }));
        assert!(page.pill("pc").is_some_and(|r| r.run_id == "r2"), "sem evento no meio, a leitura vale");
    }

    /// Continuar mantém o `run_id` e o evento ainda traz o fim de antes: a rodada que voltou fica, sem aviso repetido, e o
    /// fim dela de verdade avisa.
    #[test]
    fn a_resumed_run_stays_despite_its_earlier_finish() {
        let mut page = PageUi::default();
        let stopped = || Some(Finished { run_id: "r1".into(), state: RunState::Interrupted });
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None });
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: stopped() }).notify.is_some());
        let resumed = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 2)), finished: stopped() });
        assert!(page.pill("pc").is_some() && resumed.notify.is_none(), "{resumed:?}");
        let next = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 3)), finished: stopped() });
        assert!(next.progressed && page.pill("pc").is_some_and(|r| r.done == 3));
        let end = page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done }) });
        assert_eq!(end.notify.map(|f| f.state), Some(RunState::Done));
        assert!(page.pill("pc").is_none());
    }

    #[test]
    fn progress_in_the_event_asks_for_a_fresh_grid() {
        let mut page = PageUi::default();
        assert!(page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None }).progressed);
        let same = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None });
        assert!(!same.progressed && !same.changed);
        assert!(page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 2)), finished: None }).progressed);
    }
}
