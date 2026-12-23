//! Configurações › Bancada de agentes: monta uma comparação (Nova comparação), lista as que já rodaram e mostra a aberta
//! (Comparações) e cuida das tarefas (Tarefas). A comparação é do servidor, nunca da página: abrir ou sair só relê o que
//! ele diz, e parar passa por confirmação. O evento `bench` da lista ao vivo mantém a pílula da barra de cima e avisa no
//! sistema quando ela termina. As sessões que a bancada abre ficam fora da lista de sessões: aparecem só aqui.
mod agents;
mod cases;
mod chat;
mod detail;
mod duel;
mod live;
mod new_run;
mod result;
mod runs;
pub(crate) use duel::view as duel_view;
pub(crate) use result::verdict_card_view;

use super::*;
use super::super::device::Remote;
use super::page_kit::{Look, Toast, page_head, press};
use crate::api::dto::SessionInfo;
use crate::api::bench::{Draft, Event, ExecDetail, Overview, RunDetail, RunSummary};
use gpui_kit::base::Button as Press;
use result::Category;
use runs::Side;

const TIMEOUT: u64 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab { #[default] NewRun, Runs, Duel, Cases }

/// O que a rodada faz: cada tipo tem a sua tela e as suas frases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind { Run, Duel, Request }

impl Kind {
    pub(super) fn of(run: &RunSummary) -> Self { Self::named(&run.kind) }

    fn named(kind: &str) -> Self { match kind { "duel" => Kind::Duel, "request" => Kind::Request, _ => Kind::Run } }

    /// O texto deste tipo entre os três.
    pub(super) fn text(self, run: &str, duel: &str, request: &str) -> String { tr(match self { Kind::Run => run, Kind::Duel => duel, Kind::Request => request }) }
}

/// Por que não dá para começar outra agora.
fn one_at_a_time(run: &RunSummary) -> String { Kind::of(run).text("bench_new_one_at_a_time", "bench_duel_one_at_a_time", "bench_request_one_at_a_time") }

/// O que a aba Comparações mostra: a lista ou a comparação aberta.
#[derive(Debug, PartialEq)]
pub(super) enum Shown<'a> { Loading, Failed(String), Empty, List, Live(&'a RunSummary), Done(&'a RunSummary) }

/// O estado da página; mora nas Configurações e sobrevive a sair e voltar.
#[derive(Default)]
pub(in crate::app) struct PageUi {
    tab: Tab,
    overview: Remote<Overview>,
    overview_for: Option<u64>,
    /// A comparação aberta na aba Comparações; sem ela, a lista.
    open_run: Option<String>,
    /// A página acabou de abrir (ou o Começar respondeu): vai direto para a comparação que anda ou espera o Continuar.
    landing: bool,
    /// As sessões que a bancada abriu em cada servidor, tiradas da lista de sessões.
    sessions: HashMap<String, Vec<SessionInfo>>,
    chat: chat::ChatUi,
    /// "Na espera" e "Mesma nota" abertos.
    waiting_open: bool,
    same_open: bool,
    alone_open: bool,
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
    duel: duel::DuelUi,
}

/// O que o evento `bench` mudou.
#[derive(Debug, Default, PartialEq)]
pub(super) struct EventOutcome { pub changed: bool, pub progressed: bool, pub notify: Option<crate::api::bench::Finished>, pub available: bool }

impl PageUi {
    /// Voltar à página relê tudo do servidor; o que já estava na tela fica até a resposta chegar.
    pub(super) fn opened(&mut self) {
        (self.run_for, self.exec_for, self.pending_stop, self.pending_continue, self.cap_for) = (None, None, None, None, None);
        self.landing = true;
        self.new_run.opened();
        self.cases.opened();
        self.duel.opened();
    }

    /// O número da aba Tarefas: testes que esperam revisão na suíte mostrada.
    pub(super) fn cases_badge(&self) -> Option<usize> { Some(self.cases.review_count()).filter(|n| *n > 0) }

    /// A aba Comparações na que acabou de começar; sem o id dela, na que estiver andando.
    pub(super) fn show_live(&mut self, run_id: Option<String>) {
        (self.tab, self.open_case, self.run_for) = (Tab::Runs, None, None);
        (self.landing, self.open_run) = (run_id.is_none(), run_id);
    }

    /// Abre uma comparação da lista, ou volta para a lista.
    pub(super) fn open(&mut self, run_id: Option<String>) {
        (self.tab, self.open_run, self.landing) = (Tab::Runs, run_id, false);
        (self.open_case, self.category, self.waiting_open, self.same_open, self.alone_open) = (None, Category::All, false, false, false);
        self.chat.close();
    }

    /// Ao abrir a página: com comparação, duelo ou pedido andando ou esperando o Continuar, a tela já é a dele.
    pub(super) fn land(&mut self, server: &str) {
        if !self.landing { return; }
        let settled = !self.overview.loading && self.overview.ok().is_some();
        let waiting = self.overview.ok().filter(|_| settled).and_then(|o| o.interrupted.as_ref());
        match self.pill(server).or(waiting).map(|run| (run.run_id.clone(), Kind::of(run))) {
            Some((id, Kind::Request)) => self.open_request(Some(id)),
            Some((id, Kind::Duel)) => self.open_duel(Some(id)),
            Some((id, Kind::Run)) => self.open(Some(id)),
            None => if settled { self.landing = false; },
        }
    }

    /// A busca das Configurações escolheu uma das abas.
    pub(super) fn search_result(&mut self, key: &str) {
        self.landing = false;
        self.tab = match key { "bench_tab_runs" => Tab::Runs, "bench_tab_duel" => Tab::Duel, "bench_tab_cases" => Tab::Cases, _ => Tab::NewRun };
    }

    /// Fecha o painel ao lado do corpo; falso sem nenhum na tela.
    pub(super) fn close_side(&mut self, server: &str) -> bool {
        if self.tab == Tab::Duel { return self.duel.close_chat(); }
        if self.tab != Tab::Runs { return false; }
        if !matches!(self.shown(server), Shown::Live(_)) { return self.open_case.take().is_some(); }
        let open = self.chat.open.is_some();
        if open { self.chat.close(); }
        open
    }

    /// Tira da lista as sessões que a bancada abriu e guarda para a página; o segundo valor diz se elas mudaram.
    pub(in crate::app) fn split_sessions(&mut self, server: &str, sessions: Vec<SessionInfo>) -> (Vec<SessionInfo>, bool) {
        let (bench, rest): (Vec<_>, Vec<_>) = sessions.into_iter().partition(|s| s.bench_env.is_some());
        let changed = self.sessions.get(server).map_or(&[][..], Vec::as_slice) != bench.as_slice();
        if changed { self.sessions.insert(server.to_owned(), bench); }
        (rest, changed)
    }

    /// A lista guardada sem as da bancada, de volta com elas: quem a recebe separa de novo.
    pub(in crate::app) fn join_sessions(&self, server: &str, mut sessions: Vec<SessionInfo>) -> Vec<SessionInfo> {
        sessions.extend(self.sessions.get(server).into_iter().flatten().cloned());
        sessions
    }

    pub(super) fn session(&self, server: &str, name: &str) -> Option<&SessionInfo> { self.sessions.get(server)?.iter().find(|s| s.name == name) }

    /// Outro servidor na tela: o que era do anterior sai antes de chegar o dele.
    fn switched(&mut self) {
        (self.overview_for, self.run_for, self.exec_for, self.open_run, self.open_case) = (None, None, None, None, None);
        self.chat.close();
        (self.pending_stop, self.pending_continue) = (None, None);
        self.overview.reset();
        self.run.reset();
        self.exec.reset();
        // Parar ou Continuar ainda em voo era do outro servidor: não prende nem avisa aqui.
        self.action.reset();
        self.new_run = new_run::NewRunUi::default();
        self.duel.switched();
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
        if !self.live_after_read && self.set_live(server, active) { self.duel.run_moved(); }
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
        // O duelo e o pedido têm a aba deles.
        let active = self.live.get(server).filter(|run| Kind::of(run) == Kind::Run);
        let overview = self.overview.ok();
        if let Some(id) = &self.open_run {
            if let Some(active) = active.filter(|a| &a.run_id == id) { return Shown::Live(active); }
            let read = overview.and_then(|o| o.runs.iter().chain(o.interrupted.as_ref()).find(|r| &r.run_id == id && Kind::of(r) == Kind::Run));
            if let Some(run) = read { return Shown::Done(run); }
            // Acabou de começar ou de terminar: a leitura nova ainda vai trazê-la.
            if self.overview.loading { return Shown::Loading; }
        }
        match &self.overview.value {
            None => Shown::Loading,
            Some(Err(error)) => Shown::Failed(error.clone()),
            Some(Ok(o)) if o.runs.is_empty() && active.is_none() => Shown::Empty,
            Some(Ok(_)) => Shown::List,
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

/// O título de uma parte da página, com a frase que a explica.
fn section(title: String, sub: Option<String>) -> Div {
    div().flex().flex_col().gap(px(3.))
        .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .children(sub.map(|sub| div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(sub)))
}

/// A linha que abre e fecha uma parte recolhida.
fn fold_row(id: &'static str, title: String, note: Option<String>, open: bool) -> Press {
    Press::new(id).selected(open).w_full().flex().items_center().gap(px(8.)).py(px(8.)).cursor_pointer().text_size(px(13.)).text_color(theme::muted())
        .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
        .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted()))
        .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
        .child(div().flex_1())
        .children(note.map(|note| div().min_w_0().truncate().child(note)))
}

/// Uma barra fina de 0 a 100, com a parte prevista mais clara.
fn thin_bar(now: f64, after: Option<f64>, color: Hsla) -> Div {
    let share = |pct: f64| (pct / 100.).clamp(0., 1.) as f32;
    let (now, after) = (share(now), after.map(share));
    div().relative().w_full().h(px(6.)).rounded_full().bg(theme::hover()).overflow_hidden()
        .children(after.map(|after| div().absolute().left_0().top_0().h_full().w(relative(after)).rounded_full().bg(color.opacity(0.4))))
        .child(div().absolute().left_0().top_0().h_full().w(relative(now)).rounded_full().bg(color))
}

/// A pílula da rodada ativa, sem o clique: a barra de cima e a animação da novidade desenham a mesma.
pub(crate) fn pill_view(run: &RunSummary) -> Button {
    let interrupted = run.state == crate::api::bench::RunState::Interrupted;
    // O que conta como pronto muda: tarefas numa comparação, páginas num duelo, respostas num pedido.
    let (done, total) = (run.done.to_string(), run.total.to_string());
    let aria = Kind::of(run).text("bench_pill_aria", "bench_duel_pill_aria", "bench_request_pill_aria").replace("{feitas}", &done).replace("{n}", &done).replace("{total}", &total);
    let label = if interrupted { tr("bench_pill_interrupted") } else { tr("bench_pill_running") };
    let count = format!("{}/{}", run.done, run.total);
    let progress = if run.total == 0 { 0. } else { run.done as f32 * 100. / run.total as f32 };
    let color = if interrupted { theme::warning_text() } else { theme::accent() };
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

    /// "Mostrar no app" da novidade do duelo: a aba dela, também com uma comparação andando.
    pub(in crate::app) fn show_bench_duel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Bench, window, cx);
        self.settings_ui.bench.search_result("bench_tab_duel");
    }

    pub(in crate::app) fn show_bench_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_bench_duel(window, cx);
        self.settings_ui.bench.open_request(None);
    }

    fn load_bench_overview(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let (connection, server) = (self.connection, self.active_key());
        if self.settings_ui.bench.overview_for.is_some_and(|c| c != connection) {
            // As páginas abertas são do servidor anterior.
            self.bench_page_left(cx);
            self.settings_ui.bench.switched();
        }
        let page = &mut self.settings_ui.bench;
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
    fn bench_action(&mut self, run_id: String, kind: Kind, verb: &'static str, body: serde_json::Value, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.settings_ui.bench.action.start();
        self.bench_send(reqwest::Method::POST, &["bench", "runs", &run_id, verb], Some(body), cx, move |this: &mut Self, result, cx| {
            let ok = result.is_ok();
            let page = &mut this.settings_ui.bench;
            if !page.action.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if ok {
                page.toast.show(if verb == "stop" { tr("bench_stop_sent") } else { kind.text("bench_continue_sent", "bench_duel_continue_sent", "bench_request_continue_sent") }, cx);
                this.load_bench_overview(cx);
            }
        });
    }

    /// Tentar de novo ou seguir sem quem não conseguiu iniciar.
    fn bench_paused_action(&mut self, run_id: String, competitor: String, verb: &'static str, cx: &mut Context<Self>) {
        if self.api.is_none() || self.settings_ui.bench.action.loading { return; }
        let seq = self.settings_ui.bench.action.start();
        self.bench_send(reqwest::Method::POST, &["bench", "runs", &run_id, "competitors", &competitor, verb], Some(serde_json::json!({})), cx, move |this: &mut Self, result, cx| {
            // Outro aparelho já resolveu: a releitura mostra como ficou.
            let gone = result.as_ref().err().is_some_and(|error| error.code.as_deref() == Some("bench_competitor_not_paused"));
            let result = if gone { Ok(()) } else { result.map(|_| ()).map_err(|e| failure(&e)) };
            let ok = result.is_ok();
            let page = &mut this.settings_ui.bench;
            if !page.action.finish(seq, result) { return; }
            if ok {
                page.toast.show(tr(if gone { "bench_paused_gone" } else if verb == "drop" { "bench_drop_sent" } else { "bench_retry_sent" }), cx);
                page.run_for = None;
                this.load_bench_overview(cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn ask_bench_stop(&mut self, run_id: String, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.bench.ask_stop(run_id);
        let weak = cx.entity().downgrade();
        let title = kind.text("bench_stop_title", "bench_duel_stop_title", "bench_request_stop_title");
        let body = kind.text("bench_stop_body", "bench_duel_stop_body", "bench_request_stop_body");
        chrome::confirm_alert(window, cx, title, body, tr("bench_stop_ok"), ButtonVariant::Danger, move |_, cx| {
            let _ = weak.update(cx, |this, cx| if let Some(id) = this.settings_ui.bench.confirm_stop() { this.bench_action(id, kind, "stop", serde_json::json!({}), cx) });
            true
        });
    }

    /// Continuar a interrompida passa por confirmação; parada pelo teto, manda o teto novo.
    pub(super) fn ask_bench_continue(&mut self, run_id: String, kind: Kind, max_usd: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.bench.ask_continue(run_id, max_usd);
        let body = match max_usd {
            Some(max) => tr("bench_continue_body_cap").replace("{teto}", &result::usd(max)),
            None => kind.text("bench_continue_body", "bench_duel_continue_body", "bench_request_continue_body"),
        };
        let title = kind.text("bench_continue_title", "bench_duel_continue_title", "bench_request_continue_title");
        let weak = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, title, body, tr("bench_continue"), ButtonVariant::Primary, move |_, cx| {
            let _ = weak.update(cx, |this, cx| if let Some((id, max)) = this.settings_ui.bench.confirm_continue() {
                let body = max.map_or_else(|| serde_json::json!({}), |max| serde_json::json!({"max_usd": max}));
                this.bench_action(id, kind, "continue", body, cx);
            });
            true
        });
    }

    /// O evento `bench` da lista ao vivo: a pílula, a página aberta e o aviso do fim. `None` = evento ilegível.
    pub(in crate::app) fn bench_event(&mut self, server: &str, data: &serde_json::Value, cx: &mut Context<Self>) -> Option<bool> {
        let event = serde_json::from_value::<Event>(data.clone()).ok()?;
        let mark = event.duel.clone();
        let outcome = self.settings_ui.bench.receive_event(server, event);
        if let Some(finished) = outcome.notify {
            let title = format!("Hangar · {}", tr("settings_page_bench"));
            use crate::api::bench::RunState;
            let kind = Kind::named(&finished.kind);
            let body = match finished.state {
                RunState::Stopped => kind.text("bench_notify_stopped", "bench_duel_notify_stopped", "bench_request_notify_stopped"),
                RunState::Interrupted => kind.text("bench_notify_interrupted", "bench_duel_notify_interrupted", "bench_request_notify_interrupted"),
                _ => kind.text("bench_notify_done", "bench_duel_notify_ready", "bench_request_notify_ready"),
            };
            self.runtime.spawn_blocking(move || show_system_notification(&title, &body));
        }
        let here = self.bench_page_open() && server == self.active_key();
        // Votos ou escolha de outro aparelho: o duelo ou pedido aberto se relê no próximo desenho; fora dele, muda a lista do que falta.
        let voted = server == self.active_key() && mark.is_some_and(|mark| self.settings_ui.bench.duel.heard(mark));
        let mut stale = voted && !self.settings_ui.bench.duel.is_open();
        if here && (outcome.changed || outcome.progressed) {
            // A grade relê no próximo desenho; sem rodada ativa, a lista de rodadas também (a que acabou entra nela).
            let page = &mut self.settings_ui.bench;
            page.run_for = None;
            let live = page.live.get(server);
            stale |= live.is_none();
            if live.is_none_or(|run| Kind::of(run) != Kind::Run) { page.duel.run_moved(); }
        }
        if here && stale { self.load_bench_overview(cx); }
        // A bancada que passa a ter uso aparece na barra e na busca das Configurações.
        let shown = outcome.changed || outcome.progressed || outcome.available || (here && voted);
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
        self.settings_ui.bench.land(&server);
        #[cfg(debug_assertions)]
        self.bench_state_from_env(cx);
        let tab = self.settings_ui.bench.tab;
        if tab != Tab::Duel { self.bench_page_left(cx); }
        let running = self.settings_ui.bench.pill(&server).map(Kind::of);
        self.bench_cases_ensure_list(cx);
        let badge = self.settings_ui.bench.cases_badge();
        let head = page_head(Page::Bench.seal(HERO_SEAL), tr("settings_page_bench"),
            vec![div().mt(px(4.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_subtitle")).into_any_element()],
            self.bench_server_picker(cx).into_iter().collect());
        let tabs = div().mt(px(18.)).flex().items_center().gap(px(4.)).border_b_1().border_color(theme::border())
            .child(self.bench_tab("bench-tab-new", Tab::NewRun, tr("bench_tab_new"), false, None, cx))
            .child(self.bench_tab("bench-tab-runs", Tab::Runs, tr("bench_tab_runs"), running == Some(Kind::Run), None, cx))
            .child(popup::anchor(div().flex().flex_shrink_0().child(self.bench_tab("bench-tab-duel", Tab::Duel, tr("bench_tab_duel"), running.is_some_and(|kind| kind != Kind::Run), None, cx)), crate::tour::anchors::BENCH_DUEL))
            .child(self.bench_tab("bench-tab-cases", Tab::Cases, tr("bench_tab_cases"), false, badge, cx));
        let (body, aside) = match tab {
            Tab::NewRun => (self.render_bench_new_run(&server, window, cx), Side::None),
            Tab::Runs => self.render_bench_runs(&server, window, cx),
            Tab::Duel => self.render_bench_duel(&server, window, cx),
            Tab::Cases => (self.render_bench_cases(window, cx), Side::None),
        };
        let page = div().relative().w_full().flex().flex_col().child(head).child(tabs).child(body)
            .children(self.settings_ui.bench.toast.render(window, cx));
        let page = SettingsPage::bare(page);
        match aside { Side::Beside(panel) => page.aside(panel), Side::Over(panel) => page.over(panel), Side::None => page }
    }

    /// Só para fotografar no build de debug: `HANGAR_NATIVE_BENCH=new|runs|cases|duel|request|ranking|run:<id>|duel:<id>|request:<id>|chat:<agente>` abre a página nesse estado.
    #[cfg(debug_assertions)]
    fn bench_state_from_env(&mut self, cx: &mut Context<Self>) {
        let Ok(state) = std::env::var("HANGAR_NATIVE_BENCH") else { return };
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let page = &mut self.settings_ui.bench;
        if page.landing || OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        match state.split_once(':') {
            Some(("run", id)) => page.open(Some(id.to_owned())),
            Some(("duel", id)) => page.open_duel(Some(id.to_owned())),
            Some(("request", id)) => page.open_request(Some(id.to_owned())),
            Some(("chat", agent)) => self.open_bench_chat(agent.to_owned(), cx),
            _ => match state.as_str() { "runs" => page.open(None), "cases" => page.tab = Tab::Cases, "duel" => page.open_duel(None), "request" => page.open_request(None), "ranking" => page.show_ranking(), _ => page.tab = Tab::NewRun },
        }
    }

    /// "Roda no <máquina>": em qual servidor a comparação roda; com mais de um, o menu troca.
    fn bench_server_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scope = self.server_scope_context(cx);
        if scope.label.is_empty() { return None; }
        let text = div().flex().items_center().gap(px(8.)).text_size(px(13.))
            .children(scope.dot.map(|color| div().size(px(8.)).flex_shrink_0().rounded_full().bg(color)))
            .child(div().text_color(theme::muted()).child(tr("bench_runs_on")))
            .child(div().max_w(px(200.)).truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(scope.label.clone()));
        if !scope.has_switch_target() {
            return Some(text.px(px(12.)).py(px(8.)).rounded(px(10.)).border_1().border_color(theme::border()).into_any_element());
        }
        let (entries, active, weak) = (scope.eligible.clone(), scope.active_id.clone(), cx.entity().downgrade());
        Some(Button::new("bench-server").outline().rounded(px(10.)).accessibility_label(format!("{} {}", tr("bench_runs_on"), scope.label))
            .child(text.child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
            .dropdown_menu(move |menu, _, _| entries.iter().cloned().fold(menu, |menu, entry| {
                let (weak, on) = (weak.clone(), active.as_deref() == Some(entry.id.as_str()));
                menu.item(PopupMenuItem::new(server_entry_label(&entry)).checked(on).on_click(move |_, window, cx| if !on {
                    let entry = entry.clone();
                    let _ = weak.update(cx, |this, cx| this.activate_server(entry, window, cx));
                }))
            })).into_any_element())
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
            .on_click(cx.listener(move |this, _, _, cx| {
                let page = &mut this.settings_ui.bench;
                page.landing = false;
                // Clicar na aba de novo volta da comparação aberta para a lista, e do duelo ou pedido aberto para o começo da aba.
                if tab == Tab::Runs && (page.tab == Tab::Runs || page.open_run.is_none()) { page.open(None); }
                else if tab == Tab::Duel && page.tab == Tab::Duel { this.leave_bench_duel(cx); }
                else { page.tab = tab; }
                cx.notify();
            }))
    }

    /// Botão discreto de tentar de novo depois de uma falha de leitura.
    fn bench_retry(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        press(id, Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, _, cx| {
            let page = &mut this.settings_ui.bench;
            (page.overview_for, page.run_for, page.exec_for) = (None, None, None);
            page.new_run.opened();
            page.cases.opened();
            page.duel.opened();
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
    fn reopening_with_an_active_run_goes_to_it() {
        let mut page = PageUi::default();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(run("r2", RunState::Running, 1)), runs: vec![run("r1", RunState::Done, 4)], ..Default::default() }));
        page.opened();
        page.land("pc");
        assert!(matches!(page.shown("pc"), Shown::Live(r) if r.run_id == "r2"));
        // Reaberto do zero (app reiniciado), o evento da lista já basta, antes da leitura chegar.
        let mut fresh = PageUi::default();
        fresh.opened();
        fresh.receive_event("pc", Event { available: true, active: Some(run("r2", RunState::Stopping, 3)), finished: None, ..Default::default() });
        fresh.land("pc");
        assert!(matches!(fresh.shown("pc"), Shown::Live(r) if r.state == RunState::Stopping));
        // Quem volta para a lista fica nela enquanto a rodada anda.
        fresh.open(None);
        fresh.land("pc");
        assert!(fresh.open_run.is_none());
        assert_eq!(PageUi::default().shown("pc"), Shown::Loading, "sem rodada nem leitura: carregando, não vazio");
    }

    #[test]
    fn without_an_active_run_the_page_opens_on_the_new_comparison_and_the_list_opens_one() {
        let mut page = PageUi::default();
        page.opened();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: None, runs: vec![run("old", RunState::Done, 1), run("new", RunState::Done, 4)], ..Default::default() }));
        page.land("pc");
        assert_eq!((page.tab, page.shown("pc")), (super::Tab::NewRun, Shown::List));
        page.open(Some("old".into()));
        assert!(matches!(page.shown("pc"), Shown::Done(r) if r.run_id == "old"));
        page.open(None);
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview::default()));
        assert_eq!(page.shown("pc"), Shown::Empty);
    }

    /// "Mostrar no app" da novidade do duelo, com uma comparação andando: a tela fica na aba do duelo, onde está a dica.
    #[test]
    fn asking_for_the_duel_tab_wins_over_the_run_in_progress() {
        let mut page = PageUi::default();
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None, ..Default::default() });
        page.opened();
        page.search_result("bench_tab_duel");
        page.land("pc");
        assert_eq!((page.tab, page.open_run.as_deref()), (super::Tab::Duel, None));
    }

    /// As sessões da bancada saem da lista de sessões e ficam para a página, por servidor.
    #[test]
    fn bench_sessions_leave_the_session_list() {
        use crate::api::dto::SessionInfo;
        let session = |name: &str, env: Option<&str>| SessionInfo { name: name.into(), bench_env: env.map(Into::into), ..Default::default() };
        let mut page = PageUi::default();
        let (rest, changed) = page.split_sessions("pc", vec![session("minha", None), session("bench-1", Some("user"))]);
        assert_eq!((rest.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), changed), (vec!["minha"], true));
        assert!(page.session("pc", "bench-1").is_some() && page.session("outro", "bench-1").is_none());
        assert!(!page.split_sessions("pc", vec![session("bench-1", Some("user"))]).1, "igual não muda");
        let whole = page.join_sessions("pc", vec![session("minha", None)]);
        assert!(!page.split_sessions("pc", whole).1, "a troca de servidor não perde as da bancada");
        assert!(page.split_sessions("pc", Vec::new()).1 && page.session("pc", "bench-1").is_none(), "fechada, sai");
    }

    /// O `available` do evento e do overview, por servidor; servidor sem o campo não tem a bancada.
    #[test]
    fn the_bench_is_available_only_on_servers_that_say_so() {
        let mut page = PageUi::default();
        assert!(!page.available("pc"));
        let old: Event = serde_json::from_value(serde_json::json!({"active": null, "finished": null})).unwrap();
        assert!(!page.receive_event("pc", old).available, "servidor antigo, sem o campo");
        assert!(!page.available("pc"));
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: None, ..Default::default() }).available, "mudou");
        assert!(page.available("pc") && !page.available("other"));
        assert!(!page.receive_event("pc", Event { available: true, active: None, finished: None, ..Default::default() }).available, "igual não muda");
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview::default()));
        assert!(!page.available("pc"), "o overview também diz");
    }

    #[test]
    fn the_pill_shows_only_while_a_run_is_active_on_this_server() {
        let mut page = PageUi::default();
        assert!(page.pill("pc").is_none());
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None, ..Default::default() });
        assert_eq!(page.pill("pc").map(|r| r.done), Some(1));
        assert!(page.pill("other").is_none());
        page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done, ..Default::default() }), ..Default::default() });
        assert!(page.pill("pc").is_none());
    }

    #[test]
    fn the_finish_notifies_once_per_run_and_only_for_a_run_seen_running() {
        let mut page = PageUi::default();
        let finished = || Some(Finished { run_id: "r1".into(), state: RunState::Done, ..Default::default() });
        // Fim de uma rodada que esta tela nunca viu andar (repetido na reconexão): sem aviso.
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: finished(), ..Default::default() }).notify.is_none());
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 3)), finished: None, ..Default::default() });
        assert_eq!(page.receive_event("pc", Event { available: true, active: None, finished: finished(), ..Default::default() }).notify.map(|f| f.run_id), Some("r1".to_owned()));
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: finished(), ..Default::default() }).notify.is_none());
    }

    /// Começar com outra rodada já ativa (outro aparelho, outro clique): a tela vai para o andamento dela.
    #[test]
    fn going_live_shows_the_active_run() {
        let mut page = PageUi::default();
        page.open_run = Some("old".into());
        page.receive_event("pc", Event { available: true, active: Some(run("r9", RunState::Running, 0)), finished: None, ..Default::default() });
        page.show_live(None);
        page.land("pc");
        assert_eq!(page.tab, super::Tab::Runs);
        assert!(matches!(page.shown("pc"), Shown::Live(r) if r.run_id == "r9"));
    }

    #[test]
    fn escape_closes_only_the_open_side() {
        let mut page = PageUi::default();
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 0)), finished: None, ..Default::default() });
        page.show_live(None);
        page.land("pc");
        assert!(!page.close_side("pc"), "sem painel, o Esc é da página");
        page.chat.open = Some("a".into());
        assert!(page.close_side("pc"));
        assert!(page.chat.open.is_none() && !page.close_side("pc"));
    }

    /// A interrompida não é ativa: sem pílula, a página abre nela, onde fica o Continuar.
    #[test]
    fn an_interrupted_run_opens_without_the_pill() {
        let mut page = PageUi::default();
        page.opened();
        let stuck = run("r2", RunState::Interrupted, 3);
        page.receive_event("pc", Event { available: true, active: Some(stuck.clone()), finished: None, ..Default::default() });
        assert!(page.pill("pc").is_none(), "a pílula não conta a interrompida");
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { interrupted: Some(stuck.clone()), runs: vec![run("r1", RunState::Done, 4), stuck], ..Default::default() }));
        page.land("pc");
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
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 0)), finished: None, ..Default::default() });
        page.receive_overview("pc", seq, Ok(Overview { available: true, ..Default::default() }));
        assert!(page.pill("pc").is_some(), "a rodada que começou fica");
        let seq = page.start_overview();
        page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done, ..Default::default() }), ..Default::default() });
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
        let stopped = || Some(Finished { run_id: "r1".into(), state: RunState::Interrupted, ..Default::default() });
        page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None, ..Default::default() });
        assert!(page.receive_event("pc", Event { available: true, active: None, finished: stopped(), ..Default::default() }).notify.is_some());
        let resumed = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 2)), finished: stopped(), ..Default::default() });
        assert!(page.pill("pc").is_some() && resumed.notify.is_none(), "{resumed:?}");
        let next = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 3)), finished: stopped(), ..Default::default() });
        assert!(next.progressed && page.pill("pc").is_some_and(|r| r.done == 3));
        let end = page.receive_event("pc", Event { available: true, active: None, finished: Some(Finished { run_id: "r1".into(), state: RunState::Done, ..Default::default() }), ..Default::default() });
        assert_eq!(end.notify.map(|f| f.state), Some(RunState::Done));
        assert!(page.pill("pc").is_none());
    }

    /// O duelo que anda aparece na pílula e na aba dele, nunca na lista de comparações; o fim dele avisa como duelo.
    #[test]
    fn a_running_duel_stays_out_of_the_comparisons() {
        let duel = |state| RunSummary { kind: "duel".into(), ..run("d1", state, 1) };
        let mut page = PageUi::default();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(duel(RunState::Running)), ..Default::default() }));
        assert_eq!((page.pill("pc").map(RunSummary::is_duel), page.shown("pc")), (Some(true), Shown::Empty));
        let finished = Finished { run_id: "d1".into(), kind: "duel".into(), state: RunState::Done };
        let end = page.receive_event("pc", Event { available: true, finished: Some(finished.clone()), ..Default::default() });
        assert_eq!(end.notify, Some(finished));
        page.opened();
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { interrupted: Some(duel(RunState::Interrupted)), ..Default::default() }));
        page.land("pc");
        assert!(page.tab == super::Tab::Duel && page.duel.is_open(), "a que parou no meio abre na aba dela");
    }

    /// O pedido livre anda na aba do duelo, fora da lista de comparações, e ao abrir a página é a ele que ela vai.
    #[test]
    fn a_running_request_opens_on_the_duel_tab_and_not_among_the_comparisons() {
        let request = |state| RunSummary { kind: "request".into(), ..run("q1", state, 1) };
        let mut page = PageUi::default();
        page.opened();
        page.receive_event("pc", Event { available: true, active: Some(request(RunState::Running)), ..Default::default() });
        page.land("pc");
        assert_eq!((page.tab, page.duel.is_open(), page.open_run.as_deref()), (super::Tab::Duel, true, None));
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(request(RunState::Running)), ..Default::default() }));
        assert_eq!(page.shown("pc"), Shown::Empty);
        let end = page.receive_event("pc", Event { available: true, finished: Some(Finished { run_id: "q1".into(), kind: "request".into(), state: RunState::Done }), ..Default::default() });
        assert_eq!(end.notify.map(|f| super::Kind::named(&f.kind)), Some(super::Kind::Request));
    }

    /// Cada tipo de rodada fala do que faz; um que este app não conhece fala como comparação.
    #[test]
    fn each_kind_of_run_has_its_own_words() {
        use super::Kind;
        assert_eq!(["run", "duel", "request", "novo"].map(Kind::named), [Kind::Run, Kind::Duel, Kind::Request, Kind::Run]);
        let busy = |kind: &str| super::one_at_a_time(&RunSummary { kind: kind.into(), ..Default::default() });
        assert_eq!(busy("request"), crate::i18n::tr("bench_request_one_at_a_time"));
        assert_ne!(busy("request"), busy("duel"));
    }

    #[test]
    fn progress_in_the_event_asks_for_a_fresh_grid() {
        let mut page = PageUi::default();
        assert!(page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None, ..Default::default() }).progressed);
        let same = page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 1)), finished: None, ..Default::default() });
        assert!(!same.progressed && !same.changed);
        assert!(page.receive_event("pc", Event { available: true, active: Some(run("r1", RunState::Running, 2)), finished: None, ..Default::default() }).progressed);
    }
}
