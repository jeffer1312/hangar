//! "Fazer um pedido": a pessoa escreve ou dita um pedido, cada agente responde uma vez sem ver os outros, e ela escolhe a
//! resposta de que mais gostou. Só depois da escolha os nomes aparecem. O pedido é do servidor, como o duelo: a versão que
//! ele manda vale sobre a da tela.
mod attach;
mod chat;
mod choose;
mod compose;
mod creating;
mod done;

pub(crate) use choose::like_button;
pub(crate) use creating::waiting_card;
pub(crate) use done::{made_head, marked};

use super::*;
use super::vote::{letter_tile, veil};
use crate::api::bench_request::{Answer, AnswerKind, AnswerState, FileRef, MAX_CHARS, MAX_FILES, MIN_AGENTS, PickChoice, Picked, Request, RequestChoice, RequestStage, RequestSummary, Step};
use gpui_kit::component::input::AnyInputState;
use serde_json::Value;

const LETTERS: [&str; 6] = ["A", "B", "C", "D", "E", "F"];

/// A letra de uma resposta: a posição dela na lista do servidor.
fn letter(ix: usize) -> &'static str { LETTERS.get(ix).copied().unwrap_or("?") }

/// O que cada agente já fez muda sem evento da bancada: enquanto as respostas nascem, a tela relê neste passo.
const POLL: Duration = Duration::from_secs(10);

/// O que a sub-aba mostra agora.
#[derive(Debug, PartialEq)]
enum RequestScreen {
    New, Loading, Failed(String),
    /// Os agentes estão respondendo.
    Creating,
    /// Parou antes de todos responderem: o Continuar segue de onde estava.
    Halted,
    Choosing, Revealed,
}

#[derive(Default)]
pub(super) struct RequestUi {
    /// O pedido aberto e a escolha dele; sem ele, a tela de escrever um.
    ballot: Ballot<Request>,
    /// A última releitura falhou; a que der certo o apaga.
    reread_error: Option<String>,
    start: Remote<()>,
    field: Option<(Entity<TextareaState>, Subscription)>,
    files: attach::AttachUi,
    panes: choose::PanesUi,
    chat: chat::AnswerChat,
    poll: Option<Task<()>>,
}

impl RequestUi {
    /// O que se leu pode ser de antes: a próxima vez na tela relê.
    pub(super) fn stale(&mut self) { self.ballot.stale(); }

    /// Outro servidor na tela. O campo fica, e o texto dele passa a ser o do rascunho de lá.
    pub(super) fn switched(&mut self) {
        self.open(None);
        self.start.reset();
        self.files = Default::default();
    }

    pub(super) fn is_open(&self) -> bool { self.ballot.open.is_some() }

    /// Abre um pedido, ou volta para a tela de escrever um.
    pub(super) fn open(&mut self, run_id: Option<String>) {
        self.ballot.open(run_id);
        self.reread_error = None;
        self.panes.solo = None;
        self.chat.close();
        self.rest();
    }

    pub(super) fn close_chat(&mut self) -> bool { self.chat.close() }

    /// Fora da criação das respostas, ninguém relê de tempos em tempos.
    pub(super) fn rest(&mut self) { self.poll = None; }

    /// O pedido aberto, quando a resposta que chegou é dele.
    fn shown(&self) -> Option<&Rc<Request>> { self.ballot.shown() }

    /// A leitura respondeu. Uma que falha não tira o pedido já na tela: o erro aparece em cima dele.
    fn receive(&mut self, seq: u64, result: Result<Request, String>) {
        let current = seq == self.ballot.read.seq;
        let error = self.ballot.receive(seq, result);
        if current { self.reread_error = error; }
    }

    /// Uma recusa da escolha; devolve o aviso quando quem mudou foi outro aparelho.
    fn refused(&mut self, seq: u64, refusal: Refusal<Request>) -> Option<String> {
        let notice = match refusal.failure.code.as_deref() {
            Some("bench_duel_vote_conflict") => Some(tr("bench_request_other_device")),
            Some("bench_duel_stale" | "bench_duel_not_revealed" | "bench_duel_not_ready") => Some(tr("bench_request_changed")),
            _ => None,
        };
        self.ballot.refused(seq, refusal, notice, request_failure)
    }
}

/// O texto de uma falha: o pedido que sumiu do servidor não é servidor antigo.
fn request_failure(error: &Failure) -> String {
    if matches!(error.code.as_deref(), Some("bench_run_not_found" | "bench_not_found")) { return tr("bench_request_gone"); }
    if crate::api::route_missing(error) || error.code.as_deref() == Some("not_found") { return tr("bench_request_old_server"); }
    Hangar::fetch_failure(error)
}

/// "2 de 4 prontas".
pub(crate) fn ready_count(ready: usize, total: usize) -> String {
    tr(if total == 1 { "bench_request_ready_one" } else { "bench_request_ready_many" }).replace("{n}", &ready.to_string()).replace("{total}", &total.to_string())
}

/// O pedido como balão de conversa, com o projeto e os anexos dele.
pub(crate) fn prompt_bubble(request: &Request) -> Div {
    let extras = request.project.iter().chain(&request.files).cloned().collect::<Vec<_>>().join(" · ");
    // Pedido comprido rola no balão, sem empurrar as respostas para fora da tela.
    div().flex().justify_end().mb(px(22.)).child(div().id("bench-request-prompt").max_w(px(720.)).max_h(px(260.)).overflow_y_scroll().px(px(17.)).py(px(13.)).rounded(px(17.)).rounded_br(px(5.)).bg(theme::raised())
        .text_size(px(15.)).line_height(relative(1.5)).text_color(theme::text()).whitespace_normal().child(request.prompt.clone())
        .when(!extras.is_empty(), |el| el.child(div().mt(px(4.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(extras))))
}

/// O título de uma etapa do pedido, a frase dela e, à direita, o que dá para fazer.
pub(crate) fn request_head(title: String, sub: String, actions: Vec<AnyElement>) -> Div {
    div().flex().flex_wrap().items_end().gap(px(14.)).mb(px(16.))
        .child(div().flex_1().min_w(px(260.)).flex().flex_col()
            .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title))
            .child(note(sub)))
        .child(div().flex().flex_wrap().items_center().gap(px(10.)).children(actions))
}

/// O cartão de uma resposta, com o cabeçalho que a etapa pede.
pub(crate) fn answer_card(head: Div) -> Div {
    div().min_w_0().flex().flex_col().overflow_hidden().rounded(px(16.)).border_1().border_color(theme::border_strong()).bg(theme::settings_card())
        .child(head.flex().items_center().gap(px(10.)).px(px(13.)).py(px(10.)).min_h(px(52.)).border_b_1().border_color(theme::border()))
}

pub(crate) fn answer_foot() -> Div { div().flex().gap(px(9.)).px(px(13.)).py(px(11.)).border_t_1().border_color(theme::border()) }

pub(crate) fn answers_grid(columns: u16, cards: Vec<AnyElement>) -> Div { div().grid().grid_cols(columns).gap(px(18.)).children(cards) }

/// O texto da resposta, com o mesmo desenhador das mensagens.
pub(crate) fn answer_text(request: &Request, answer: &Answer) -> Div {
    div().flex_1().px(px(19.)).py(px(17.)).text_size(px(15.)).line_height(relative(1.55)).text_color(theme::body_text())
        .child(markdown_block(format!("bench-answer-{}-{}", request.run_id, answer.id), answer.text.clone().unwrap_or_default()))
}

/// O corpo de quem não entregou.
fn answer_missing(why: Option<String>) -> Div {
    div().flex_1().min_h(px(200.)).flex().flex_col().items_center().justify_center().gap(px(6.)).px(px(24.)).text_center()
        .child(div().text_size(px(14.)).text_color(theme::muted()).child(tr("bench_request_failed")))
        .children(why.map(|why| div().text_size(px(13.)).text_color(theme::warning_text()).whitespace_normal().child(why)))
}

impl PageUi {
    fn request_screen(&self, server: &str) -> RequestScreen {
        let ui = &self.duel.request;
        let Some(id) = &ui.ballot.open else { return RequestScreen::New };
        let live = self.live.get(server).is_some_and(|run| &run.run_id == id);
        let Some(request) = ui.shown() else { return ui.ballot.read.failed().map_or(RequestScreen::Loading, RequestScreen::Failed) };
        match request.stage {
            RequestStage::Choosing => RequestScreen::Choosing,
            RequestStage::Revealed => RequestScreen::Revealed,
            RequestStage::Creating | RequestStage::Unknown if live || request.phase.active() => RequestScreen::Creating,
            // Acabou de começar ou de terminar: a leitura nova ainda vai dizer.
            RequestStage::Creating | RequestStage::Unknown if ui.ballot.read.loading => RequestScreen::Loading,
            RequestStage::Creating | RequestStage::Unknown => RequestScreen::Halted,
        }
    }

    /// Os pedidos já feitos, na ordem do servidor; o que anda tem a tela dele.
    fn past_requests(&self, server: &str) -> Vec<&RequestSummary> {
        let live = self.live.get(server).map(|run| run.run_id.as_str());
        self.overview.ok().and_then(|o| o.requests.as_ref()).into_iter().flatten().filter(|request| live != Some(request.run_id.as_str())).collect()
    }
}

impl Hangar {
    /// O campo do pedido, quando é ele que está na tela: o ditado e o atalho dele vão para cá.
    pub(in crate::app) fn bench_ask_field(&self) -> Option<AnyInputState> {
        let bench = &self.settings_ui.bench;
        // Sem isto tudo lido, a tela mostra um aviso no lugar do campo.
        let drawn = bench.overview.ok().is_some_and(|o| o.requests.is_some()) && bench.new_run.draft.ok().is_some() && bench.new_run.competitors.ok().is_some();
        let writing = drawn && self.bench_page_open() && bench.tab == Tab::Duel && !bench.duel.is_open() && bench.duel.view == View::Request;
        bench.duel.request.field.as_ref().filter(|_| writing).map(|(input, _)| AnyInputState::Textarea(input.clone()))
    }

    /// O ditado escreveu no campo do pedido: o rascunho acompanha.
    pub(in crate::app) fn bench_ask_written(&mut self, field: &AnyInputState, cx: &mut Context<Self>) {
        let AnyInputState::Textarea(input) = field else { return };
        if self.settings_ui.bench.duel.request.field.as_ref().is_none_or(|(known, _)| known != input) { return; }
        let text = input.read(cx).value().to_string();
        self.edit_bench_request(move |choice| choice.text = text, cx);
    }

    fn edit_bench_request(&mut self, change: impl FnOnce(&mut RequestChoice), cx: &mut Context<Self>) {
        let bench = &mut self.settings_ui.bench;
        let seq = bench.new_run.edit_request(bench.overview.ok(), change);
        self.save_bench_choice_later(seq, cx);
    }

    fn load_bench_request(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let ui = &mut self.settings_ui.bench.duel;
        let Some((id, seq)) = ui.request.ballot.start_read(ui.heard.as_ref()) else { return };
        self.server_get(vec!["bench".into(), "requests".into(), id], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| request_failure(&e)).and_then(|v| serde_json::from_value::<Request>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.duel.request.receive(seq, result);
            cx.notify();
        });
    }

    /// Escolher (`pick`) e escolher de novo (`restart`): a resposta já é o pedido inteiro. A que chega com outro pedido na
    /// tela não a toca.
    fn change_request(&mut self, verb: &'static str, body: Value, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let ballot = &mut self.settings_ui.bench.duel.request.ballot;
        let Some(id) = ballot.open.clone().filter(|_| !ballot.action.loading) else { return };
        let seq = ballot.action.start();
        let asked = id.clone();
        run_no_window(&self.runtime, async move {
            Ok(api.request_send(reqwest::Method::POST, &[id.as_str(), verb], Some(body), TIMEOUT).await)
        }, cx, move |this: &mut Self, answer: Result<Result<Request, Box<Refusal<Request>>>, Failure>, cx| {
            let duel = &mut this.settings_ui.bench.duel;
            let ui = &mut duel.request;
            if this.connection != connection || ui.ballot.open.as_ref() != Some(&asked) || ui.ballot.action.seq != seq { return; }
            let notice = match answer.unwrap_or_else(|failure| Err(Box::new(Refusal { failure, duel: None }))) {
                Ok(request) => {
                    ui.ballot.action.finish(seq, Ok(()));
                    ui.reread_error = None;
                    ui.ballot.adopt(request);
                    // A escolha conta no ranking na hora.
                    duel.ranking_for = None;
                    None
                }
                Err(refusal) => ui.refused(seq, *refusal),
            };
            if let Some(text) = notice { this.settings_ui.bench.toast.show(text, cx); }
            cx.notify();
        });
        cx.notify();
    }

    /// Relê o pedido daqui a pouco, enquanto a tela da criação estiver aberta.
    fn poll_request(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui.bench.duel.request;
        if ui.poll.is_some() { return; }
        ui.poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(POLL).await;
            let _ = this.update(cx, |this, cx| {
                let ui = &mut this.settings_ui.bench.duel.request;
                ui.stale();
                ui.poll = None;
                cx.notify();
            });
        }));
    }

    /// A sub-aba inteira e, com uma conversa aberta, o painel dela por cima da página.
    pub(super) fn render_bench_request(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Side) {
        if self.settings_ui.bench.overview.ok().is_some_and(|o| o.requests.is_none()) {
            self.release_request_panes(cx);
            let old = settings_alert_banner(theme::Alert::Warning, tr("bench_request_old_server"));
            return (div().flex().flex_col().child(self.duel_views(window, cx)).child(old).into_any_element(), Side::None);
        }
        let duel = &self.settings_ui.bench.duel;
        if duel.request.ballot.must_read(duel.heard.as_ref()) { self.load_bench_request(cx); }
        let screen = self.settings_ui.bench.request_screen(server);
        if !matches!(screen, RequestScreen::Choosing | RequestScreen::Revealed) { self.release_request_panes(cx); }
        // Escolher de novo, aqui ou noutro aparelho, volta a esconder quem fez cada resposta.
        if screen != RequestScreen::Revealed { self.settings_ui.bench.duel.request.chat.close(); }
        if screen == RequestScreen::Creating { self.poll_request(cx); } else { self.settings_ui.bench.duel.request.rest(); }
        let body = match screen {
            RequestScreen::New => self.render_request_new(server, window, cx),
            RequestScreen::Loading => note(tr("loading")).into_any_element(),
            RequestScreen::Failed(error) => div().flex().flex_col().gap(px(16.)).child(self.duel_back(cx)).child(settings_alert_banner(theme::Alert::Danger, error))
                .child(div().flex().child(self.bench_retry("bench-retry-request", cx))).into_any_element(),
            RequestScreen::Creating => self.render_request_creating(server, cx),
            RequestScreen::Halted => self.render_request_halted(window, cx),
            RequestScreen::Choosing => self.render_request_choosing(window, cx),
            RequestScreen::Revealed => self.render_request_done(window, cx),
        };
        let chat = self.render_answer_chat(cx).map_or(Side::None, Side::Over);
        (body, chat)
    }

    /// O pedido aberto e a falha da última ação ou releitura, com o Tentar de novo dela.
    fn request_error(&self, cx: &mut Context<Self>) -> Option<Div> {
        let ui = &self.settings_ui.bench.duel.request;
        let error = ui.ballot.action.failed().or_else(|| ui.reread_error.clone())?;
        Some(div().flex().flex_col().gap(px(10.)).mb(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error))
            .child(div().flex().child(press("bench-request-reread", Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.settings_ui.bench.duel.request;
                ui.ballot.action.reset();
                ui.reread_error = None;
                ui.stale();
                cx.notify();
            })))))
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{LETTERS, RequestScreen, RequestUi, letter, ready_count, request_failure};
    use super::super::super::{PageUi, Tab};
    use crate::api::Failure;
    use crate::api::bench::{Kind, Overview, RunState, RunSummary};
    use crate::api::bench_duel::{DuelMark, Refusal};
    use crate::api::bench_request::{MAX_AGENTS, Request, RequestStage, RequestSummary};

    fn request(revision: u64, stage: RequestStage) -> Request { Request { run_id: "r1".into(), phase: RunState::Done, stage, revision, ..Default::default() } }

    fn opened(shown: Request) -> RequestUi {
        let mut ui = RequestUi::default();
        ui.open(Some("r1".into()));
        let (_, seq) = ui.ballot.start_read(None).unwrap();
        ui.receive(seq, Ok(shown));
        ui
    }

    /// Outro aparelho escolheu primeiro: o pedido que vem no 409 vale, com o aviso e sem erro na tela.
    #[test]
    fn a_pick_from_another_device_is_adopted_with_a_notice() {
        let mut ui = opened(request(1, RequestStage::Choosing));
        let seq = ui.ballot.action.start();
        let failure = Failure { status: Some(409), code: Some("bench_duel_vote_conflict".into()), ..Failure::local("x") };
        let notice = ui.refused(seq, Refusal { failure, duel: Some(request(2, RequestStage::Revealed)) });
        assert_eq!(notice, Some(crate::i18n::tr("bench_request_other_device")));
        assert_eq!((ui.shown().unwrap().stage, ui.ballot.action.failed(), ui.ballot.action.loading), (RequestStage::Revealed, None, false));
    }

    #[test]
    fn a_failed_pick_keeps_the_answers_and_reads_them_again() {
        let mut ui = opened(request(1, RequestStage::Choosing));
        let seq = ui.ballot.action.start();
        assert_eq!(ui.refused(seq, Refusal { failure: Failure::local("caiu"), duel: None }), None);
        assert!(ui.ballot.action.failed().is_some() && ui.ballot.must_read(None));
        let (_, seq) = ui.ballot.start_read(None).unwrap();
        ui.receive(seq, Err("caiu".into()));
        assert!(ui.shown().is_some() && ui.ballot.action.failed().is_some(), "o erro aparece por cima das respostas");
    }

    /// A rede que caiu numa releitura da criação e voltou na seguinte não deixa erro na tela.
    #[test]
    fn a_good_read_clears_the_error_of_the_one_before() {
        let mut ui = opened(request(0, RequestStage::Creating));
        let mut read = |result| {
            ui.stale();
            let (_, seq) = ui.ballot.start_read(None).unwrap();
            ui.receive(seq, result);
            ui.reread_error.clone()
        };
        assert_eq!(read(Err("sem rede".into())).as_deref(), Some("sem rede"));
        assert_eq!(read(Ok(request(0, RequestStage::Creating))), None);
    }

    #[test]
    fn an_older_answer_does_not_undo_the_pick() {
        let mut ui = opened(request(5, RequestStage::Revealed));
        ui.ballot.adopt(request(4, RequestStage::Choosing));
        let (_, seq) = ui.ballot.start_read(None).unwrap();
        ui.receive(seq, Ok(request(4, RequestStage::Choosing)));
        assert_eq!((ui.shown().map(|r| r.revision), ui.ballot.read.loading), (Some(5), false));
    }

    /// O aviso do servidor pede uma leitura só, e só quando fala deste pedido numa versão mais nova que a mostrada.
    #[test]
    fn the_event_asks_for_one_read_per_new_revision() {
        let mark = |run_id: &str, revision| DuelMark { run_id: run_id.into(), revision };
        let mut ui = opened(request(3, RequestStage::Choosing));
        assert!(!ui.ballot.must_read(Some(&mark("r1", 3))) && !ui.ballot.must_read(Some(&mark("outro", 9))));
        let news = mark("r1", 4);
        assert!(ui.ballot.must_read(Some(&news)));
        let seq = ui.ballot.action.start();
        assert!(!ui.ballot.must_read(Some(&news)), "a resposta da escolha daqui já traz o pedido");
        ui.ballot.action.finish(seq, Ok(()));
        let (_, seq) = ui.ballot.start_read(Some(&news)).unwrap();
        ui.receive(seq, Ok(request(3, RequestStage::Choosing)));
        assert!(!ui.ballot.must_read(Some(&news)), "um servidor que ainda responde o de antes não vira laço");
    }

    #[test]
    fn the_screen_follows_the_request_from_the_field_to_the_names() {
        let mut page = PageUi::default();
        page.open_request(None);
        assert_eq!((page.tab, page.request_screen("pc")), (Tab::Duel, RequestScreen::New));
        page.open_request(Some("r1".into()));
        assert_eq!(page.request_screen("pc"), RequestScreen::Loading);
        for (stage, screen) in [(RequestStage::Creating, RequestScreen::Halted), (RequestStage::Choosing, RequestScreen::Choosing), (RequestStage::Revealed, RequestScreen::Revealed)] {
            page.duel.request = opened(request(1, stage));
            assert_eq!(page.request_screen("pc"), screen, "{stage:?}");
        }
        page.duel.request = opened(request(1, RequestStage::Creating));
        page.live.insert("pc".into(), RunSummary { run_id: "r1".into(), kind: Kind::Request, state: RunState::Running, ..Default::default() });
        assert_eq!(page.request_screen("pc"), RequestScreen::Creating);
        page.duel.request.open(Some("r1".into()));
        let (_, seq) = page.duel.request.ballot.start_read(None).unwrap();
        page.duel.request.receive(seq, Err("sem rede".into()));
        assert_eq!(page.request_screen("pc"), RequestScreen::Failed("sem rede".into()));
    }

    /// O pedido que anda tem a tela dele: na lista ficam os outros, na ordem do servidor.
    #[test]
    fn the_running_request_is_not_among_the_previous_ones() {
        let summary = |id: &str| RequestSummary { run_id: id.into(), ..Default::default() };
        let mut page = PageUi::default();
        page.overview.set(Ok(Overview { requests: Some(vec![summary("novo"), summary("r1"), summary("velho")]), ..Default::default() }));
        page.live.insert("pc".into(), RunSummary { run_id: "r1".into(), kind: Kind::Request, state: RunState::Running, ..Default::default() });
        assert_eq!(page.past_requests("pc").iter().map(|r| r.run_id.as_str()).collect::<Vec<_>>(), ["novo", "velho"]);
    }

    #[test]
    fn a_missing_request_is_not_an_old_server() {
        let refused = |code: &str| Failure { status: Some(404), code: Some(code.into()), ..Failure::local("x") };
        assert_eq!(request_failure(&refused("bench_run_not_found")), crate::i18n::tr("bench_request_gone"));
        assert_eq!(request_failure(&refused("not_found")), crate::i18n::tr("bench_request_old_server"));
    }

    #[test]
    fn every_agent_has_a_letter_and_the_count_reads_as_a_sentence() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!((LETTERS.len(), letter(0), letter(MAX_AGENTS - 1)), (MAX_AGENTS, "A", "F"));
        assert_eq!((ready_count(2, 4), ready_count(0, 1)), ("2 de 4 prontas".to_owned(), "0 de 1 pronta".to_owned()));
    }
}
