//! Aba Duelo: quatro agentes criam as mesmas páginas, a pessoa vota em duplas sem saber de quem é cada uma e só
//! depois do último voto vê os nomes. A votação é do servidor: outro aparelho pode votar no mesmo duelo, e a versão que
//! ele manda vale sobre a da tela. Na mesma aba, "Fazer um pedido" (`request`) compara uma resposta de cada agente.
mod ballot;
mod new;
mod pane;
mod ranking;
mod request;
mod result;
mod vote;
pub(super) use new::ask_title;

/// As peças da votação e do resultado com dados simples, para a animação da novidade desenhar as mesmas.
pub(crate) mod view {
    pub(crate) use super::{choice_button, thumb_frame};
    pub(crate) use super::result::result_card;
    pub(crate) use super::request::{answer_card, answer_foot, answer_text, answers_grid, like_button, made_head, marked, prompt_bubble, ready_count, request_head, waiting_card};
    pub(crate) use super::vote::{letter_tile, side_card};
}

use super::*;
use super::super::page_kit::{ICON_CHECK, glide, seg, seg_option, svg_icon};
use super::live::elapsed;
use super::result::{Agents, bench_card, cost_text, fill};
use ballot::Ballot;
use crate::api::bench::{Competitor, RunState};
use crate::api::bench_duel::{Ask, Asks, Choice, Duel, DuelChoice, DuelMark, DuelResult, DuelSummary, MATCHES_PER_ASK, OWN_ASK, Ranking, Refusal, SIDES, Stage};
use gpui_kit::component::input::{Textarea, TextareaState};
use serde_json::json;
use std::rc::Rc;

/// Altura dos botões do voto.
const CHOICE_HEIGHT: f32 = 54.;
/// O servidor não tem navegador para tirar a imagem das páginas: tentar de novo não resolve.
const NO_IMAGE: &str = "bench_duel_no_image";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View { #[default] Request, New, Ranking }

/// O que a aba mostra agora.
#[derive(Debug, PartialEq)]
pub(super) enum Screen {
    /// O pedido livre, com as telas dele.
    Request,
    New, Ranking, Loading, Failed(String),
    /// Os agentes estão criando as páginas.
    Creating(RunSummary),
    /// Parou antes de todas ficarem prontas: o Continuar segue de onde estava.
    Halted,
    Voting, Counted, Revealed,
}

/// A imagem de uma página pronta, para as telas em que ela só ilustra.
enum Thumb { Loading, Ready(Arc<RenderImage>), NoImage, Failed }

#[derive(Default)]
pub(super) struct DuelUi {
    view: View,
    /// O duelo aberto e os votos dele; sem ele, uma das três sub-abas.
    ballot: Ballot<Duel>,
    asks: Remote<Asks>,
    asks_for: Option<u64>,
    own: Option<(Entity<TextareaState>, Subscription)>,
    start: Remote<()>,
    /// A última gravação de votos que o servidor avisou.
    heard: Option<DuelMark>,
    ranking: Remote<Ranking>,
    ranking_for: Option<u64>,
    vote: vote::VoteUi,
    thumbs: HashMap<String, Thumb>,
    request: request::RequestUi,
}

impl DuelUi {
    /// Voltar à página relê os pedidos, o que estiver aberto e o ranking.
    pub(super) fn opened(&mut self) {
        (self.asks_for, self.ranking_for) = (None, None);
        self.run_moved();
    }

    /// Outro servidor na tela. Os pedidos em voo eram do anterior: `reset` os descarta. Os painéis já foram soltos.
    pub(super) fn switched(&mut self) {
        self.opened();
        self.open(None);
        (self.view, self.heard) = (View::default(), None);
        self.request.switched();
        self.asks.reset();
        self.start.reset();
        self.ranking.reset();
    }

    pub(super) fn ready_asks(&self) -> &[Ask] { self.asks.ok().map_or(&[], |asks| asks.asks.as_slice()) }

    /// Um duelo ou um pedido está aberto.
    pub(super) fn is_open(&self) -> bool { self.ballot.open.is_some() || self.request.is_open() }

    /// Fecha a conversa de quem fez uma resposta; falso sem nenhuma na tela.
    pub(super) fn close_chat(&mut self) -> bool { self.request.close_chat() }

    /// Abre um duelo, ou volta para o Novo duelo.
    pub(super) fn open(&mut self, run_id: Option<String>) {
        self.view = View::New;
        self.ballot.open(run_id);
        self.vote.reset();
        self.request.open(None);
    }

    /// O duelo aberto, quando a resposta que chegou é dele.
    fn shown(&self) -> Option<&Rc<Duel>> { self.ballot.shown() }

    /// O servidor avisou uma gravação de votos; `true` quando é notícia.
    pub(super) fn heard(&mut self, mark: DuelMark) -> bool {
        if self.heard.as_ref() == Some(&mark) { return false; }
        // Revelado noutro aparelho, o duelo já conta no ranking.
        (self.heard, self.ranking_for) = (Some(mark), None);
        true
    }

    /// A rodada andou ou terminou: o que se leu do duelo ou do pedido pode ser de antes.
    pub(super) fn run_moved(&mut self) {
        self.ballot.stale();
        self.request.stale();
    }

    /// O voto aceito que ainda está à vista já trouxe a votação inteira.
    fn must_read(&self) -> bool { !self.vote.holding() && self.ballot.must_read(self.heard.as_ref()) }

    fn start_read(&mut self) -> Option<(String, u64)> { self.ballot.start_read(self.heard.as_ref()) }

    /// A leitura respondeu. Uma que falha com a votação já na tela é acompanhamento: ela fica, e a falha vai ao diário e ao log.
    /// Antes da votação não há o que manter: a falha aparece, senão a tela esperaria para sempre.
    fn receive(&mut self, seq: u64, result: Result<Duel, String>) {
        let Some(error) = self.ballot.receive(seq, result) else { return };
        if self.shown().is_some_and(|duel| matches!(duel.stage, Stage::Creating | Stage::Unknown)) {
            self.ballot.read.set(Err(error));
            return;
        }
        let line = format!("[duelo] releitura da votação falhou: {error}");
        eprintln!("{line}");
        crate::log_line(&line);
    }

    /// A votação que uma gravação devolveu.
    fn adopt(&mut self, duel: Duel) { self.ballot.adopt(duel); }

    /// Uma recusa da votação; devolve o aviso quando quem mudou foi outro aparelho.
    fn refused(&mut self, seq: u64, refusal: Refusal) -> Option<String> {
        let notice = match refusal.failure.code.as_deref() {
            Some("bench_duel_vote_conflict" | "bench_duel_not_last_vote") => Some(tr("bench_duel_other_device")),
            Some("bench_duel_revealed" | "bench_duel_stale" | "bench_duel_votes_missing" | "bench_duel_not_revealed" | "bench_duel_not_ready") => Some(tr("bench_duel_changed")),
            _ => None,
        };
        self.ballot.refused(seq, refusal, notice, duel_failure)
    }

    fn action_error(&self) -> Option<String> { self.ballot.action.failed() }
}

/// O texto de uma falha: o duelo que sumiu do servidor não é servidor antigo.
fn duel_failure(error: &Failure) -> String {
    if matches!(error.code.as_deref(), Some("bench_run_not_found" | "bench_not_found")) { return tr("bench_duel_gone"); }
    if crate::api::route_missing(error) || error.code.as_deref() == Some("not_found") { return tr("bench_duel_old_server"); }
    Hangar::fetch_failure(error)
}

/// Singular ou plural pela quantidade.
fn counted(n: usize, one: &str, many: &str) -> String { tr(if n == 1 { one } else { many }).replace("{count}", &n.to_string()) }

/// "1 pedido" ou "3 pedidos".
pub(super) fn asks_count(n: usize) -> String { counted(n, "bench_duel_asks_one", "bench_duel_asks_many") }

/// O que o servidor respondeu ao Começar de um duelo ou ao envio de um pedido.
enum Started {
    /// Com o id da rodada, quando ele veio.
    Run(Option<String>),
    /// Já havia uma rodada, aqui ou noutro aparelho.
    Running,
    Failed,
}

impl Started {
    /// O desfecho e o que fica no `start` da tela.
    fn read(result: Result<serde_json::Value, Failure>, failure: fn(&Failure) -> String) -> (Self, Result<(), String>) {
        match result {
            Ok(run) => (Self::Run(run["run_id"].as_str().map(str::to_owned)), Ok(())),
            Err(error) if error.code.as_deref() == Some("bench_run_active") => (Self::Running, Ok(())),
            Err(error) => (Self::Failed, Err(failure(&error))),
        }
    }
}

fn note(text: String) -> Div { div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text) }

/// O botão da votação, do tamanho de um alvo que se acerta sem olhar. `strong` é o claro; o Empate fica só com a borda.
pub(crate) fn choice_button(id: &'static str, strong: bool, disabled: bool) -> Press {
    let (fill, ink, line, hover) = if strong { (theme::text(), theme::settings_card(), transparent_black(), theme::text().opacity(0.9)) }
        else { (transparent_black(), theme::text(), theme::border_strong(), theme::hover()) };
    Press::new(id).disabled(disabled).h(px(CHOICE_HEIGHT)).px(px(28.)).rounded(px(13.)).flex().items_center().justify_center().gap(px(10.))
        .bg(fill).border(px(if strong { 2. } else { 1. })).border_color(line).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
        .when(disabled, |el| el.opacity(0.5))
        .when(!disabled, |el| el.cursor_pointer().hover(move |s| s.bg(hover)).active(|s| s.opacity(0.8)))
        .focus_visible(|s| s.border_color(theme::accent_focus()))
}

/// A moldura da miniatura, na proporção de uma janela de computador.
pub(crate) fn thumb_frame(width: f32) -> Div {
    div().w(px(width)).h(px((width * 0.62).round())).flex_shrink_0().overflow_hidden().rounded(px(10.)).border_1().border_color(theme::border_strong())
}

/// Uma ação discreta, sublinhada.
fn quiet_link(id: &'static str, text: String, disabled: bool) -> Press {
    Press::new(id).disabled(disabled).text_color(theme::muted()).underline()
        .when(!disabled, |el| el.cursor_pointer().hover(|s| s.text_color(theme::text()))).focus_visible(|s| s.text_color(theme::accent_text()))
        .child(text)
}

impl PageUi {
    /// A escolha do Novo duelo que está na tela.
    pub(super) fn duel_choice(&self) -> DuelChoice { self.new_run.current_duel(self.overview.ok(), self.duel.ready_asks()) }

    /// A aba no duelo pedido; sem ele, no Novo duelo.
    pub(super) fn open_duel(&mut self, run_id: Option<String>) {
        (self.tab, self.landing) = (Tab::Duel, false);
        self.duel.open(run_id);
    }

    /// A aba no pedido livre pedido; sem ele, na tela de escrever um.
    pub(super) fn open_request(&mut self, run_id: Option<String>) {
        self.open_duel(None);
        self.duel.view = View::Request;
        self.duel.request.open(run_id);
    }

    /// O ranking, relido: o duelo que acabou de ser revelado já conta nele.
    pub(super) fn show_ranking(&mut self) {
        self.open_duel(None);
        (self.duel.view, self.duel.ranking_for) = (View::Ranking, None);
    }

    /// Os duelos que esperam a pessoa: por votar, por revelar ou parados no meio.
    pub(super) fn waiting_duels(&self, server: &str) -> Vec<&DuelSummary> {
        let live = self.live.get(server).map(|run| run.run_id.as_str());
        self.overview.ok().and_then(|o| o.duels.as_ref()).into_iter().flatten().filter(|duel| live != Some(duel.run_id.as_str())).filter(|duel| match duel.stage {
            Stage::Voting | Stage::Counted => true,
            Stage::Creating => matches!(duel.phase, RunState::Interrupted | RunState::Stopped),
            Stage::Revealed | Stage::Unknown => false,
        }).collect()
    }

    /// Os duelos já revelados, o mais novo em cima: é por aqui que o resultado reabre.
    fn revealed_duels(&self) -> Vec<&DuelSummary> {
        let mut duels: Vec<&DuelSummary> = self.overview.ok().and_then(|o| o.duels.as_ref()).into_iter().flatten().filter(|duel| duel.stage == Stage::Revealed).collect();
        duels.sort_by(|a, b| b.created_ts.total_cmp(&a.created_ts));
        duels
    }

    /// Os pedidos de um duelo numa linha, no idioma da tela quando são dos prontos.
    fn duel_titles(&self, duel: &DuelSummary) -> String {
        let asks = self.duel.ready_asks();
        duel.asks.iter().map(|title| asks.iter().find(|ask| &ask.title == title).map_or_else(|| title.clone(), |ask| new::ask_title(&ask.id, &ask.title))).collect::<Vec<_>>().join(", ")
    }

    pub(super) fn duel_screen(&self, server: &str) -> Screen {
        let ui = &self.duel;
        let Some(id) = &ui.ballot.open else { return match ui.view { View::Request => Screen::Request, View::New => Screen::New, View::Ranking => Screen::Ranking } };
        if let Some(run) = self.live.get(server).filter(|run| &run.run_id == id) { return Screen::Creating(run.clone()); }
        let Some(duel) = ui.shown() else { return ui.ballot.read.failed().map_or(Screen::Loading, Screen::Failed) };
        match duel.stage {
            Stage::Voting if duel.next_match().is_some() => Screen::Voting,
            Stage::Voting | Stage::Counted => Screen::Counted,
            Stage::Revealed => Screen::Revealed,
            // Acabou de começar ou de terminar: o evento ou a leitura nova ainda vão dizer.
            Stage::Creating | Stage::Unknown if ui.ballot.read.loading || duel.phase.active() => Screen::Loading,
            Stage::Creating | Stage::Unknown => Screen::Halted,
        }
    }
}

impl Hangar {
    fn load_bench_duel(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let Some((id, seq)) = self.settings_ui.bench.duel.start_read() else { return };
        self.server_get(vec!["bench".into(), "duels".into(), id], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| duel_failure(&e)).and_then(|v| serde_json::from_value::<Duel>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.duel.receive(seq, result);
            cx.notify();
        });
    }

    /// Um pedido que muda a votação do duelo aberto, um por vez. A resposta que chega com outro duelo na tela não a toca.
    fn send_duel(&mut self, method: reqwest::Method, tail: Vec<String>, body: Option<serde_json::Value>, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, u64, Result<Duel, Box<Refusal>>, &mut Context<Self>) + 'static) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let ui = &mut self.settings_ui.bench.duel;
        let Some(id) = ui.ballot.open.clone() else { return };
        if ui.ballot.action.loading || ui.vote.holding() { return; }
        let seq = ui.ballot.action.start();
        let asked = id.clone();
        run_no_window(&self.runtime, async move {
            let path: Vec<&str> = std::iter::once(id.as_str()).chain(tail.iter().map(String::as_str)).collect();
            Ok(api.duel_send(method, &path, body, TIMEOUT).await)
        }, cx, move |this: &mut Self, answer: Result<Result<Duel, Box<Refusal>>, Failure>, cx| {
            let ballot = &this.settings_ui.bench.duel.ballot;
            if this.connection != connection || ballot.open.as_ref() != Some(&asked) || ballot.action.seq != seq { return; }
            done(this, seq, answer.unwrap_or_else(|failure| Err(Box::new(Refusal { failure, duel: None }))), cx);
        });
        cx.notify();
    }

    /// Desfazer, revelar e votar de novo: a resposta já é a votação inteira.
    fn change_duel(&mut self, method: reqwest::Method, tail: Vec<String>, body: Option<serde_json::Value>, cx: &mut Context<Self>) {
        self.send_duel(method, tail, body, cx, |this, seq, answer, cx| {
            let ui = &mut this.settings_ui.bench.duel;
            let notice = match answer {
                Ok(duel) => { ui.ballot.action.finish(seq, Ok(())); ui.adopt(duel); None }
                Err(refusal) => ui.refused(seq, *refusal),
            };
            if let Some(text) = notice { this.settings_ui.bench.toast.show(text, cx); }
            cx.notify();
        });
    }

    fn undo_duel_vote(&mut self, cx: &mut Context<Self>) {
        let duel = self.settings_ui.bench.duel.shown();
        let Some(id) = duel.and_then(|duel| duel.last_vote.clone()) else { return };
        self.change_duel(reqwest::Method::DELETE, vec!["votes".into(), id], None, cx);
    }

    /// Do duelo aberto, volta ao Novo duelo; do resto, ao "Fazer um pedido". Relê as listas: votar e escolher mudam o que falta.
    pub(super) fn leave_bench_duel(&mut self, cx: &mut Context<Self>) {
        let bench = &mut self.settings_ui.bench;
        if bench.duel.ballot.open.is_some() { bench.open_duel(None); } else { bench.open_request(None); }
        self.load_bench_overview(cx);
        cx.notify();
    }

    /// A página saiu da tela: o voto aceito que ainda era mostrado entra, e os motores e as imagens das páginas caem.
    pub(in crate::app) fn bench_page_left(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.bench.duel.settle(None);
        self.release_duel_panes(cx);
        self.release_duel_thumbs(cx);
        self.release_request_panes(cx);
        self.settings_ui.bench.duel.request.rest();
    }

    fn release_duel_thumbs(&mut self, cx: &mut Context<Self>) {
        let images: Vec<Arc<RenderImage>> = self.settings_ui.bench.duel.thumbs.drain().filter_map(|(_, thumb)| match thumb { Thumb::Ready(image) => Some(image), _ => None }).collect();
        if !images.is_empty() { cx.defer(move |cx| for image in images { cx.drop_image(image, None); }); }
    }

    fn duel_views(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let view = self.settings_ui.bench.duel.view;
        div().flex().mb(px(22.)).child(seg([(View::Request, "bench-duel-view-request", "bench_request_tab_ask"), (View::New, "bench-duel-view-new", "bench_request_tab_list"), (View::Ranking, "bench-duel-view-ranking", "bench_duel_ranking")].into_iter().map(|(value, id, key)| {
            seg_option(SharedString::from(id), tr(key), view == value, false, window, cx).on_click(cx.listener(move |this, _, _, cx| {
                let ui = &mut this.settings_ui.bench.duel;
                if value == View::Ranking && ui.view != value { ui.ranking_for = None; }
                ui.view = value;
                cx.notify();
            })).into_any_element()
        }).collect()))
    }

    pub(super) fn render_bench_duel(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Side) {
        let top = div().mt(px(22.)).flex().flex_col();
        let bench = &self.settings_ui.bench;
        let known = bench.overview.ok().map(|o| o.duels.is_some());
        if known != Some(true) {
            let body = match (known, bench.overview.failed()) {
                (Some(_), _) => settings_alert_banner(theme::Alert::Warning, tr("bench_duel_old_server")).into_any_element(),
                (None, Some(error)) => div().flex().flex_col().gap(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error))
                    .child(div().flex().child(self.bench_retry("bench-retry-duel-overview", cx))).into_any_element(),
                (None, None) => note(tr("loading")).into_any_element(),
            };
            return (top.child(body).into_any_element(), Side::None);
        }
        let live = bench.live.get(server).is_some_and(|run| Some(&run.run_id) == bench.duel.ballot.open.as_ref());
        if !live && bench.duel.must_read() { self.load_bench_duel(cx); }
        let screen = self.settings_ui.bench.duel_screen(server);
        if screen != Screen::Voting { self.release_duel_panes(cx); }
        if !matches!(screen, Screen::Counted | Screen::Revealed) { self.release_duel_thumbs(cx); }
        if screen != Screen::Request { self.release_request_panes(cx); }
        let mut side = Side::None;
        let body = match screen {
            Screen::Request => {
                let (body, chat) = self.render_bench_request(server, window, cx);
                side = chat;
                body
            }
            Screen::New => self.render_duel_new(server, window, cx),
            Screen::Ranking => self.render_duel_ranking(window, cx),
            Screen::Loading => note(tr("loading")).into_any_element(),
            Screen::Failed(error) => div().flex().flex_col().gap(px(16.)).child(self.duel_back(cx)).child(settings_alert_banner(theme::Alert::Danger, error))
                .child(div().flex().child(self.bench_retry("bench-retry-duel", cx))).into_any_element(),
            Screen::Creating(run) => self.render_duel_creating(server, &run, cx),
            Screen::Halted => self.render_duel_halted(window, cx),
            Screen::Voting => self.render_duel_voting(window, cx),
            Screen::Counted => self.render_duel_counted(window, cx),
            Screen::Revealed => self.render_duel_result(window, cx),
        };
        (top.child(body).into_any_element(), side)
    }

    /// O caminho de volta à sub-aba de onde o que está aberto veio.
    fn duel_back(&self, cx: &mut Context<Self>) -> Div {
        let to = if self.settings_ui.bench.duel.ballot.open.is_some() { "bench_request_tab_list" } else { "bench_request_tab_ask" };
        div().flex().child(Press::new("bench-duel-back").flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(theme::muted()).cursor_pointer()
            .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
            .child(chrome::small_icon(IconName::ChevronLeft, 15., theme::muted())).child(tr(to))
            .on_click(cx.listener(|this, _, _, cx| this.leave_bench_duel(cx))))
    }

    /// A criação das páginas, na mesma tela da comparação que roda. Quando ela termina, a aba vai sozinha para a votação.
    fn render_duel_creating(&mut self, server: &str, run: &RunSummary, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_bench_run(&run.run_id, cx);
        let detail = self.bench_detail_for(&run.run_id).cloned();
        let agents = Agents::of(run, detail.as_ref());
        let live = self.render_bench_live(server, run, detail.as_ref(), &agents, cx);
        div().flex().flex_col().gap(px(16.)).child(self.duel_back(cx)).child(live).into_any_element()
    }

    fn render_duel_halted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.settings_ui.bench.duel.ballot.open.clone() else { return div().into_any_element() };
        let halted = self.halted_run(id, Kind::Duel, "bench-retry-duel-run", cx);
        let top = div().flex().flex_col().gap(px(16.)).child(self.duel_back(cx));
        let detail = match halted { Ok(detail) => detail, Err(waiting) => return top.child(waiting).into_any_element() };
        let run = &detail.summary;
        let agents = Agents::of(run, Some(&detail));
        let stuck = self.render_bench_interrupted(run, &agents, window, cx);
        let now = chrono::Utc::now().timestamp() as f64;
        top.child(stuck).child(self.bench_live_tasks(run, Some(&detail), &agents, now, cx)).into_any_element()
    }

    /// A rodada que parou antes de tudo ficar pronto, para o Continuar; sem ela lida, o que mostrar no lugar.
    fn halted_run(&mut self, id: String, kind: Kind, retry: &'static str, cx: &mut Context<Self>) -> Result<RunDetail, AnyElement> {
        self.ensure_bench_run(&id, cx);
        let Some(mut detail) = self.bench_detail_for(&id).cloned() else {
            return Err(match self.settings_ui.bench.run.failed() {
                Some(error) => div().flex().flex_col().gap(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry(retry, cx))),
                None => note(tr("loading")),
            }.into_any_element());
        };
        // A resposta de uma rodada pode vir sem o id no resumo; o Continuar precisa dele.
        (detail.summary.run_id, detail.summary.kind) = (id, kind);
        Ok(detail)
    }

    /// Começou, ou já havia rodada: o aviso, e o rascunho relido, que girou o `request_id` para o próximo.
    fn bench_started(&mut self, text: &str, cx: &mut Context<Self>) {
        self.settings_ui.bench.toast.show(tr(text), cx);
        self.load_bench_draft(cx);
        self.load_bench_overview(cx);
        cx.notify();
    }

    fn load_duel_thumb(&mut self, page: String, cx: &mut Context<Self>) {
        let (Some(api), Some(run)) = (self.api.clone(), self.settings_ui.bench.duel.ballot.open.clone()) else { return };
        self.settings_ui.bench.duel.thumbs.insert(page.clone(), Thumb::Loading);
        let id = page.clone();
        run_no_window(&self.runtime, async move {
            let bytes = api.duel_shot(&run, &id, pane::DESKTOP as u32, true, pane::SHOT_SECONDS).await?;
            // A largura da miniatura em tela de densidade dupla basta.
            Ok(tokio::task::spawn_blocking(move || crate::media::decode(&bytes, 480, 8192, None)).await.ok().flatten())
        }, cx, move |this: &mut Self, result: Result<Option<Arc<RenderImage>>, Failure>, cx| {
            let thumbs = &mut this.settings_ui.bench.duel.thumbs;
            // Saiu da tela no meio: ninguém mais a desenharia nem soltaria.
            if !matches!(thumbs.get(&page), Some(Thumb::Loading)) { return; }
            thumbs.insert(page, match result {
                Ok(Some(image)) => Thumb::Ready(image),
                Err(error) if error.code.as_deref() == Some(NO_IMAGE) => Thumb::NoImage,
                _ => Thumb::Failed,
            });
            cx.notify();
        });
    }

    /// A miniatura de uma página, cortada no topo; sem imagem, o cartão com o nome ou a letra.
    fn duel_thumb(&mut self, page: Option<&str>, name: String, width: f32, cx: &mut Context<Self>) -> Div {
        let frame = thumb_frame(width);
        let plain = |frame: Div, name: String, why: Option<String>| frame.bg(theme::inset()).flex().flex_col().items_center().justify_center().gap(px(6.)).px(px(12.))
            .child(div().max_w_full().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(name))
            .children(why.map(|why| div().text_size(px(11.5)).text_center().text_color(theme::faint()).whitespace_normal().child(why)));
        let Some(page) = page else { return plain(frame, name, Some(tr("bench_duel_no_page"))) };
        if !self.settings_ui.bench.duel.thumbs.contains_key(page) { self.load_duel_thumb(page.to_owned(), cx); }
        match self.settings_ui.bench.duel.thumbs.get(page) {
            Some(Thumb::Ready(image)) => {
                let natural = image.size(0);
                let ratio = natural.height.0 as f32 / natural.width.0.max(1) as f32;
                let image = image.clone();
                // Pintada à mão: o recorte do cartão é reto, e a imagem é mais alta que ele.
                frame.child(gpui_kit::canvas(|_, _, _| {}, move |bounds, _, window, _| {
                    let whole = gpui_kit::Bounds { origin: bounds.origin, size: gpui_kit::size(bounds.size.width, bounds.size.width * ratio) };
                    let corners = gpui_kit::Corners::all(px(9.));
                    window.paint_quad(gpui_kit::fill(bounds, gpui_kit::white()).corner_radii(corners));
                    if let Err(error) = window.paint_image(bounds, whole, corners, image, 0, false) { eprintln!("[duelo] miniatura: {error}"); }
                }).size_full())
            }
            Some(Thumb::NoImage) => plain(frame, name, Some(tr("bench_duel_no_image"))),
            Some(Thumb::Failed) => {
                let again = page.to_owned();
                plain(frame, name, Some(tr("bench_duel_image_failed"))).child(press(SharedString::from(format!("bench-duel-thumb-{page}")), Look::Ghost).child(tr("retry"))
                    .on_click(cx.listener(move |this, _, _, cx| { this.load_duel_thumb(again.clone(), cx); cx.notify(); })))
            }
            _ => plain(frame, name, Some(tr("loading"))),
        }
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{DuelUi, Screen, duel_failure};
    use super::super::{PageUi, Tab};
    use crate::api::Failure;
    use crate::api::bench::{Kind, Overview, RunState, RunSummary};
    use crate::api::bench_duel::{Choice, Duel, DuelMark, DuelSummary, Match, Refusal, Stage};

    fn duel(revision: u64, stage: Stage, votes: &[Option<Choice>]) -> Duel {
        let matches = votes.iter().enumerate().map(|(ix, vote)| Match { id: format!("m{ix}"), vote: *vote, ..Default::default() }).collect();
        Duel { run_id: "r1".into(), phase: RunState::Done, stage, revision, matches, ..Default::default() }
    }

    fn opened(shown: Duel) -> DuelUi {
        let mut ui = DuelUi::default();
        ui.open(Some("r1".into()));
        let (_, seq) = ui.start_read().unwrap();
        ui.receive(seq, Ok(shown));
        ui
    }

    /// O 409 traz a votação de agora: a tela a adota, avisa e segue no próximo sem voto.
    #[test]
    fn a_vote_from_another_device_is_adopted_with_a_notice() {
        crate::i18n::english_in_this_thread(false);
        let mut ui = opened(duel(1, Stage::Voting, &[None, None]));
        let seq = ui.ballot.action.start();
        let failure = Failure { status: Some(409), code: Some("bench_duel_vote_conflict".into()), ..Failure::local("x") };
        let notice = ui.refused(seq, Refusal { failure, duel: Some(duel(2, Stage::Voting, &[Some(Choice::B), None])) });
        assert_eq!(notice, Some(crate::i18n::tr("bench_duel_other_device")));
        assert_eq!((ui.shown().unwrap().next_match(), ui.action_error(), ui.ballot.action.loading), (Some(1), None, false));
    }

    #[test]
    fn a_failed_vote_shows_the_error_and_reads_the_ballot_again() {
        let mut ui = opened(duel(1, Stage::Voting, &[None]));
        let seq = ui.ballot.action.start();
        assert_eq!(ui.refused(seq, Refusal { failure: Failure::local("caiu"), duel: None }), None);
        assert!(ui.action_error().is_some() && ui.must_read());
        assert!(ui.shown().is_some(), "a votação continua na tela");
        let (_, seq) = ui.start_read().unwrap();
        ui.ballot.action.reset();
        ui.receive(seq, Err("caiu".into()));
        assert!(ui.shown().is_some() && ui.action_error().is_none(), "uma releitura que falha não a tira nem vira aviso");
    }

    #[test]
    fn a_failed_read_when_the_creation_ends_shows_the_error_instead_of_waiting() {
        let mut page = PageUi::default();
        page.duel = opened(Duel { phase: RunState::Running, ..duel(1, Stage::Creating, &[]) });
        assert_eq!(page.duel_screen("pc"), Screen::Loading);
        page.duel.run_moved();
        let (_, seq) = page.duel.start_read().unwrap();
        page.duel.receive(seq, Err("caiu".into()));
        assert_eq!(page.duel_screen("pc"), Screen::Failed("caiu".into()));
    }

    #[test]
    fn an_older_answer_does_not_undo_a_newer_ballot() {
        let mut ui = opened(duel(5, Stage::Voting, &[Some(Choice::A), None]));
        ui.adopt(duel(4, Stage::Voting, &[None, None]));
        assert_eq!(ui.shown().map(|d| d.revision), Some(5));
        let (_, seq) = ui.start_read().unwrap();
        ui.receive(seq, Ok(duel(4, Stage::Voting, &[None, None])));
        assert_eq!((ui.shown().map(|d| d.revision), ui.ballot.read.loading), (Some(5), false));
    }

    /// O aviso do servidor pede uma leitura só quando fala de uma versão mais nova que a mostrada, e uma vez por versão.
    #[test]
    fn the_event_asks_for_one_read_per_new_revision() {
        let mark = |revision| DuelMark { run_id: "r1".into(), revision };
        let mut ui = opened(duel(3, Stage::Voting, &[None]));
        assert!(ui.heard(mark(3)) && !ui.must_read());
        assert!(!ui.heard(mark(3)), "repetido na reconexão");
        assert!(ui.heard(mark(4)) && ui.must_read());
        let seq = ui.ballot.action.start();
        assert!(!ui.must_read(), "a resposta do voto daqui já traz a votação");
        ui.ballot.action.finish(seq, Ok(()));
        let (_, seq) = ui.start_read().unwrap();
        ui.receive(seq, Ok(duel(3, Stage::Voting, &[None])));
        assert!(!ui.must_read(), "um servidor que ainda responde a de antes não vira laço");
        ui.heard(DuelMark { run_id: "outro".into(), revision: 9 });
        assert!(!ui.must_read());
    }

    #[test]
    fn the_screen_follows_the_duel_from_creation_to_the_names() {
        let mut page = PageUi::default();
        page.open_duel(Some("r1".into()));
        assert_eq!(page.duel_screen("pc"), Screen::Loading);
        let run = RunSummary { run_id: "r1".into(), kind: Kind::Duel, state: RunState::Running, ..Default::default() };
        page.live.insert("pc".into(), run.clone());
        assert_eq!(page.duel_screen("pc"), Screen::Creating(run));
        page.live.clear();
        for (stage, votes, screen) in [(Stage::Voting, vec![None], Screen::Voting), (Stage::Counted, vec![Some(Choice::A)], Screen::Counted),
            (Stage::Counted, Vec::new(), Screen::Counted), (Stage::Revealed, vec![Some(Choice::A)], Screen::Revealed), (Stage::Creating, Vec::new(), Screen::Halted)] {
            page.duel = opened(duel(1, stage, &votes));
            assert_eq!(page.duel_screen("pc"), screen, "{stage:?}");
        }
        page.open_duel(None);
        assert_eq!(page.duel_screen("pc"), Screen::New);
        assert_eq!(PageUi::default().duel_screen("pc"), Screen::Request, "a aba abre no Fazer um pedido");
    }

    /// Ao abrir a página, a rodada que anda leva à aba dela, e o duelo por votar aparece no Novo duelo.
    #[test]
    fn opening_the_page_goes_to_the_duel_that_runs_and_lists_what_waits() {
        let duels = vec![
            DuelSummary { run_id: "voto".into(), phase: RunState::Done, stage: Stage::Voting, ..Default::default() },
            DuelSummary { run_id: "visto".into(), created_ts: 1., phase: RunState::Done, stage: Stage::Revealed, ..Default::default() },
            DuelSummary { run_id: "novo".into(), created_ts: 2., phase: RunState::Done, stage: Stage::Revealed, ..Default::default() },
            DuelSummary { run_id: "parou".into(), phase: RunState::Interrupted, stage: Stage::Creating, ..Default::default() },
        ];
        let mut page = PageUi::default();
        page.opened();
        let active = RunSummary { run_id: "r1".into(), kind: Kind::Duel, state: RunState::Running, ..Default::default() };
        let seq = page.overview.start();
        page.receive_overview("pc", seq, Ok(Overview { active: Some(active), duels: Some(duels), ..Default::default() }));
        page.land("pc");
        assert_eq!((page.tab, page.duel.ballot.open.as_deref()), (Tab::Duel, Some("r1")));
        assert_eq!(page.waiting_duels("pc").iter().map(|d| d.run_id.as_str()).collect::<Vec<_>>(), ["voto", "parou"]);
        assert_eq!(page.revealed_duels().iter().map(|d| d.run_id.as_str()).collect::<Vec<_>>(), ["novo", "visto"], "o revelado reabre pelo ranking");
    }

    #[test]
    fn a_missing_duel_is_not_an_old_server() {
        let refused = |code: &str| Failure { status: Some(404), code: Some(code.into()), ..Failure::local("x") };
        assert_eq!(duel_failure(&refused("bench_run_not_found")), crate::i18n::tr("bench_duel_gone"));
        assert_eq!(duel_failure(&refused("not_found")), crate::i18n::tr("bench_duel_old_server"));
    }
}
