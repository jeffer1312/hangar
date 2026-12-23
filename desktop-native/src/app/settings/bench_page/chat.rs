//! A conversa de um agente ao lado da comparação que roda: só leitura, relida do servidor enquanto o painel está aberto. O
//! painel segue o agente, não a sessão: a próxima tarefa dele entra no lugar da que terminou.
use super::*;
use super::result::Agents;
use crate::api::bench::RunningExec;
use crate::app::rows::{failed_count, family_title};
use crate::conversation::{Tool, pair_results};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(3);
const EVENTS: usize = 300;
/// Mensagens e grupos de ferramentas desenhados: os mais novos.
const SHOWN: usize = 60;
const ASIDE_WIDTH: f32 = 520.;

#[derive(Default)]
pub(in crate::app) struct ChatUi {
    /// O agente aberto.
    pub(super) open: Option<String>,
    /// De qual sessão são os eventos guardados.
    session: Option<String>,
    events: Vec<ChatEvent>,
    pieces: Vec<Piece>,
    etag: Option<String>,
    error: Option<String>,
    /// Muda a cada abrir e fechar: a leitura de antes não volta.
    seq: u64,
    prompt_open: bool,
    scroll: ScrollHandle,
}

impl ChatUi {
    pub(super) fn close(&mut self) {
        self.seq += 1;
        (self.open, self.session, self.etag, self.error, self.prompt_open) = (None, None, None, None, false);
        self.events.clear();
        self.pieces.clear();
    }

    fn show(&mut self, competitor: String) -> u64 {
        self.close();
        self.open = Some(competitor);
        self.seq
    }

    /// Outra tarefa do mesmo agente é outra sessão: a conversa recomeça.
    fn follow(&mut self, session: Option<&str>) {
        if self.session.as_deref() == session { return; }
        self.session = session.map(str::to_owned);
        (self.etag, self.error, self.prompt_open) = (None, None, false);
        self.events.clear();
        self.pieces.clear();
    }
}

/// Um trecho da conversa: o que o agente escreveu ou as ferramentas que usou em seguida.
#[derive(Debug, PartialEq)]
pub(super) enum Piece { Said(usize), Tools(Vec<Tool>) }

/// A conversa em trechos; o pedido (a primeira mensagem), o raciocínio e os avisos ficam de fora.
pub(super) fn pieces(events: &[ChatEvent]) -> Vec<Piece> {
    let (results, _) = pair_results(events);
    let mut out: Vec<Piece> = Vec::new();
    for (ix, event) in events.iter().enumerate() {
        match event.kind.as_str() {
            _ if event.is_agent_speech() && event.text.as_deref().is_some_and(|text| !text.trim().is_empty()) => out.push(Piece::Said(ix)),
            "tool_use" => {
                let tool = Tool { call: ix, result: results.get(&ix).copied() };
                if let Some(Piece::Tools(tools)) = out.last_mut() { tools.push(tool); } else { out.push(Piece::Tools(vec![tool])); }
            }
            _ => {}
        }
    }
    out
}

impl Hangar {
    fn bench_agent_running(&self, competitor: &str) -> Option<RunningExec> {
        self.settings_ui.bench.pill(&self.active_key())?.running.iter().find(|r| r.competitor == competitor).cloned()
    }

    fn bench_chat_session(&self, competitor: &str) -> Option<String> {
        self.bench_agent_running(competitor).and_then(|r| r.session).filter(|name| !name.is_empty())
    }

    pub(super) fn open_bench_chat(&mut self, competitor: String, cx: &mut Context<Self>) {
        let seq = self.settings_ui.bench.chat.show(competitor);
        self.read_bench_chat(seq, cx);
        cx.notify();
    }

    /// Esc ditando o pedido cancela a gravação; com a conversa ou a tarefa aberta ao lado, fecha só ela. A página fica.
    pub(in crate::app) fn bench_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(field) = self.bench_ask_field() && self.cancel_field_dictation(&field, cx) { return true; }
        let server = self.active_key();
        if !self.bench_page_open() || !self.settings_ui.bench.close_side(&server) { return false; }
        cx.notify();
        true
    }

    /// Lê a conversa e marca a próxima leitura; para quando o painel fecha, a página sai ou o servidor muda.
    fn read_bench_chat(&mut self, seq: u64, cx: &mut Context<Self>) {
        if self.settings_ui.bench.chat.seq != seq || !self.bench_page_open() { return; }
        let Some(competitor) = self.settings_ui.bench.chat.open.clone() else { return };
        let session = self.bench_chat_session(&competitor);
        self.settings_ui.bench.chat.follow(session.as_deref());
        let (Some(api), Some(name)) = (self.api.clone(), session) else { return self.schedule_bench_chat(seq, cx) };
        let etag = self.settings_ui.bench.chat.etag.clone();
        let asked = name.clone();
        run_no_window(&self.runtime, async move { api.history_quiet(&name, EVENTS, etag.as_deref()).await }, cx, move |this: &mut Self, result, cx| {
            this.schedule_bench_chat(seq, cx);
            // O agente pode ter passado para outra tarefa durante a leitura.
            let current = this.bench_chat_session(&competitor);
            let chat = &mut this.settings_ui.bench.chat;
            if chat.seq != seq { return; }
            chat.follow(current.as_deref());
            if chat.session.as_deref() != Some(asked.as_str()) { return cx.notify(); }
            let changed = match result {
                Ok(history) => {
                    let news = chat.error.take().is_some() || history.events.is_some();
                    if let Some(events) = history.events {
                        // Quem rolou para cima está lendo: só segue o fim quem estava nele.
                        let at_end = chat.events.is_empty() || chat.scroll.offset().y <= -chat.scroll.max_offset().y + px(40.);
                        chat.pieces = pieces(&events);
                        chat.events = events;
                        chat.etag = history.etag;
                        if at_end { chat.scroll.scroll_to_bottom(); }
                    }
                    news
                }
                // A sessão que acabou de nascer ou de fechar ainda não tem conversa para ler.
                Err(error) if error.status == Some(404) => chat.error.take().is_some(),
                Err(error) => {
                    let text = Hangar::fetch_failure(&error);
                    if chat.error.as_ref() != Some(&text) { crate::log_line(&format!("bench: conversa de {asked} não foi lida: {text}")); }
                    chat.error = Some(text);
                    true
                }
            };
            if changed { cx.notify(); }
        });
    }

    /// Só depois da leitura anterior: duas ao mesmo tempo poderiam voltar fora de ordem.
    fn schedule_bench_chat(&mut self, seq: u64, cx: &mut Context<Self>) {
        if self.settings_ui.bench.chat.seq != seq { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(POLL).await;
            let _ = this.update(cx, |this, cx| this.read_bench_chat(seq, cx));
        }).detach();
    }

    pub(super) fn render_bench_chat(&self, run: &RunSummary, detail: Option<&RunDetail>, agents: &Agents, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = &self.settings_ui.bench.chat;
        let open = chat.open.clone()?;
        let tabs = super::super::page_kit::seg(agents.0.iter().enumerate().map(|(ix, agent)| {
            let id = agent.id.clone();
            super::super::page_kit::seg_option(SharedString::from(format!("bench-chat-agent-{ix}")), String::new(), agent.id == open, false, window, cx)
                .accessibility_label(agent.name.clone()).flex().items_center().gap(px(7.)).py(px(4.))
                .child(chrome::provider_glyph(&agent.harness, 18.)).child(agent.name.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.open_bench_chat(id.clone(), cx))).into_any_element()
        }).collect()).flex_wrap().flex_shrink(1.);
        let mut head = div().flex().flex_col().gap(px(12.)).px(px(20.)).pt(px(18.)).pb(px(14.)).border_b_1().border_color(theme::border())
            .child(div().flex().items_start().gap(px(8.)).child(div().flex_1().min_w_0().flex().child(tabs))
                .child(Button::new("bench-chat-close").ghost().size(px(26.)).icon(chrome::small_icon(IconName::X, 15., theme::muted())).accessibility_label(tr("close"))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.chat.close(); cx.notify(); }))));
        let exec = run.running.iter().find(|r| r.competitor == open);
        if let Some(exec) = exec {
            let title = detail.and_then(|d| d.cases.iter().find(|c| c.case == exec.case)).map(|c| c.title.clone()).unwrap_or_default();
            head = head.child(div().flex().flex_col().gap(px(3.))
                .child(div().text_size(px(12.)).text_color(theme::faint()).child(tr("bench_chat_task").replace("{codigo}", &exec.case)))
                .when(!title.is_empty(), |el| el.child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title))));
        }
        let note = |text: String| div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text);
        let mut body = div().flex().flex_col().gap(px(14.)).px(px(20.)).py(px(16.));
        if let Some(paused) = run.paused.iter().find(|p| p.competitor == open) {
            body = body.child(settings_alert_banner(theme::Alert::Danger, div().flex().flex_col().gap(px(4.)).whitespace_normal()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("bench_paused_title").replace("{nome}", &agents.name(&open))))
                .child(super::live::paused_reason(paused))));
        } else if exec.is_none() {
            body = body.child(note(tr("bench_chat_idle")));
        } else if self.bench_chat_session(&open) != chat.session || (chat.events.is_empty() && chat.error.is_none()) {
            body = body.child(note(tr("bench_chat_preparing")));
        } else if let Some(error) = chat.error.as_ref().filter(|_| chat.events.is_empty()) {
            let agent = open.clone();
            body = body.child(note(error.clone())).child(div().flex().child(press("bench-chat-retry", Look::Plain).child(tr("retry"))
                .on_click(cx.listener(move |this, _, _, cx| this.open_bench_chat(agent.clone(), cx)))));
        } else {
            let prefix = format!("bench-chat-{}", chat.session.as_deref().unwrap_or_default());
            // A releitura que falha com a conversa na tela tenta de novo sozinha: a falha fica no log.
            body = body.children(prompt_fold("bench-chat-prompt", &chat.events, Some("bench_chat_prompt_note"), chat.prompt_open, |this| {
                let chat = &mut this.settings_ui.bench.chat;
                chat.prompt_open = !chat.prompt_open;
            }, cx)).children(chat.pieces[chat.pieces.len().saturating_sub(SHOWN)..].iter().map(|piece| piece_view(&prefix, &chat.events, piece))).child(div().flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
                .child(chrome::Spinner::new("bench-chat-working", IconName::LoaderCircle, px(14.), theme::muted())).child(tr("bench_chat_working")));
        }
        Some(chat_panel("bench-chat", head, body, tr("bench_chat_read_only"), &chat.scroll, |this| this.settings_ui.bench.chat.close(), cx))
    }
}

/// O painel de uma conversa só de leitura, por cima da página; o clique fora dele fecha.
pub(super) fn chat_panel(id: &'static str, head: Div, body: Div, foot: String, scroll: &ScrollHandle, close: fn(&mut Hangar), cx: &mut Context<Hangar>) -> AnyElement {
    let panel = div().relative().occlude().w(px(ASIDE_WIDTH)).max_w_full().flex_shrink_0().h_full().flex().flex_col().border_l_1().border_color(theme::border()).bg(theme::settings_panel())
        .child(head)
        .child(div().id(id).flex_1().min_h_0().overflow_y_scroll().track_scroll(scroll).child(body))
        .child(div().px(px(20.)).py(px(12.)).border_t_1().border_color(theme::border()).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(foot));
    let dim = div().id(SharedString::from(format!("{id}-dim"))).absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(0.45))
        .on_click(cx.listener(move |this, _, _, cx| { close(this); cx.notify(); }));
    div().absolute().top_0().left_0().size_full().flex().justify_end().child(dim).child(panel).into_any_element()
}

/// O pedido que abriu a conversa, recolhido; o texto só se copia aberto. `note`: a chave da frase em cima dele.
pub(super) fn prompt_fold(id: &'static str, events: &[ChatEvent], note: Option<&str>, open: bool, toggle: fn(&mut Hangar), cx: &mut Context<Hangar>) -> Option<Div> {
    let prompt = events.iter().find(|event| event.kind == "user_msg")?.text.as_deref()?;
    Some(div().flex().flex_col()
        .child(fold_row(id, tr("bench_chat_prompt"), None, open).on_click(cx.listener(move |this, _, _, cx| { toggle(this); cx.notify(); })))
        .when(open, |el| el.child(div().px(px(12.)).py(px(10.)).rounded(px(10.)).bg(theme::inset()).text_size(px(13.))
            .when_some(note, |el, note| el.flex().flex_col().gap(px(8.)).child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr(note))))
            .child(markdown_block(format!("{id}-text"), prompt.to_owned())))))
}

/// Um trecho da conversa: a mensagem ou a linha das ferramentas. `prefix` separa os de uma conversa dos de outra.
pub(super) fn piece_view(prefix: &str, events: &[ChatEvent], piece: &Piece) -> Div {
    match piece {
        Piece::Said(ix) => div().text_size(px(13.5)).child(markdown_block(format!("{prefix}-{ix}"), events[*ix].text.clone().unwrap_or_default())),
        Piece::Tools(tools) => tools_line(events, tools),
    }
}

/// "Leu 2 arquivos · rodou 1 comando", com o que ainda corre ou falhou.
fn tools_line(events: &[ChatEvent], tools: &[Tool]) -> Div {
    let running = tools.iter().any(|t| t.result.is_none());
    let failed = tools.iter().filter(|t| t.result.is_some_and(|ix| events[ix].is_error == Some(true))).count();
    let icon = if running { chrome::Spinner::new(SharedString::from(format!("bench-chat-tools-{}", tools[0].call)), IconName::LoaderCircle, px(13.), theme::muted()).into_any_element() }
        else { chrome::small_icon(if failed > 0 { IconName::TriangleAlert } else { IconName::Check }, 13., if failed > 0 { theme::warning_text() } else { theme::success_text() }).into_any_element() };
    div().flex().items_center().gap(px(8.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(theme::inset()).text_size(px(12.5)).text_color(theme::muted())
        .child(icon).child(div().flex_1().min_w_0().truncate().child(family_title(events, tools)))
        .when(failed > 0, |el| el.child(div().flex_shrink_0().text_color(theme::warning_text()).child(failed_count(failed))))
}

#[cfg(test)]
mod tests {
    use super::{ChatUi, Piece, pieces};
    use crate::api::dto::ChatEvent;

    fn event(kind: &str, text: &str) -> ChatEvent { ChatEvent { kind: kind.into(), text: Some(text.into()), ..Default::default() } }

    #[test]
    fn the_conversation_reads_as_messages_and_tool_groups() {
        let tool = ChatEvent { tool_name: Some("Read".into()), ..event("tool_use", "") };
        let update = ChatEvent { progress_update: Some(true), ..event("thinking", "achei o arquivo") };
        let events = [event("user_msg", "o pedido"), event("thinking", "hm"), event("assistant_msg", "vou ler"), tool.clone(), tool.clone(), update, tool, event("assistant_msg", " "), event("assistant_msg", "pronto")];
        let got = pieces(&events);
        assert!(matches!(&got[..], [Piece::Said(2), Piece::Tools(before), Piece::Said(5), Piece::Tools(after), Piece::Said(8)] if before.len() == 2 && after.len() == 1), "{got:?}");
    }

    /// A tarefa seguinte do agente é outra sessão: nada da anterior fica no painel.
    #[test]
    fn the_panel_follows_the_agent_to_its_next_task() {
        let mut chat = ChatUi::default();
        let seq = chat.show("a".into());
        chat.follow(Some("s1"));
        chat.events = vec![event("assistant_msg", "oi")];
        chat.follow(Some("s1"));
        assert_eq!(chat.events.len(), 1);
        chat.follow(Some("s2"));
        assert!(chat.events.is_empty() && chat.open.as_deref() == Some("a") && chat.seq == seq);
        chat.close();
        assert!(chat.open.is_none() && chat.seq != seq, "a leitura em voo não volta");
    }
}
