//! Subagentes do Hangar: filhas ligadas que ficam fora de toda lista de sessões. Saem da lista na chegada, moram aqui e
//! aparecem só de dentro da conversa de quem as abriu: a linha no ponto da chamada, a aba ao lado e a seção do Contexto.
use super::{agent_group::{GROUP_MAX_W, TIME_W, ending_text, line_button}, panes::Area, sidebar::Target, *};
use crate::conversation::LinkedCall;

const ROW: f32 = 40.;
const MARK: f32 = 9.;
/// A linha chega à lista pouco depois da volta da chamada; a chamada que nunca voltou não fica abrindo para sempre.
const LISTED_WITHIN: f64 = 20.;
const OPENS_WITHIN: f64 = 180.;
/// Parada e sem resposta nenhuma logo depois de abrir, a sessão ainda não recebeu o pedido.
const STARTS_WITHIN: f64 = 120.;
/// Só o que cortou o trabalho: aviso da lista ou de configuração não é "parou com erro" (`STOPPED_BY` do core).
const STOPPED_BY: [&str; 13] = ["headless_turno_erro", "headless_processo_caiu", "headless_caiu", "headless_nao_subiu", "headless_sem_login", "runtime_falhou",
    "codex_turno_cortado", "codex_abertura_falhou", "codex_headless_nao_subiu", "codex_conversa_nao_abriu", "codex_sem_conexao", "codex_sem_login", "codex_limite_uso"];

/// Os subagentes de cada máquina, fora de `sessions` e de `remote`: quem lista ou conta sessões não os vê.
#[derive(Default)]
pub(super) struct LinkedSubagents {
    rows: HashMap<String, Vec<SessionInfo>>,
    /// Começo do trabalho de agora; o primeiro conta do pedido que abriu.
    turns: HashMap<Target, f64>,
    /// O nome novo de quem trocou, para a aba aberta segui-lo.
    renamed: HashMap<Target, String>,
}

/// A lista nova de uma máquina, já sem os subagentes.
pub(super) struct ListSplit {
    pub(super) sessions: Vec<SessionInfo>,
    /// Quem estava aberto, na lista ou como subagente, e não veio.
    pub(super) gone: Vec<String>,
    /// Os pais cujos subagentes entraram, saíram ou mudaram.
    pub(super) parents: Vec<String>,
}

impl LinkedSubagents {
    pub(super) fn of(&self, server: &str) -> &[SessionInfo] { self.rows.get(&servers::norm(server)).map_or(&[][..], Vec::as_slice) }

    /// Tira os subagentes da lista que chegou de `server` (chave da máquina) e os guarda; `visible` é a lista de antes.
    pub(super) fn split(&mut self, server: &str, visible: &[SessionInfo], sessions: Vec<SessionInfo>) -> ListSplit {
        let before = self.rows.remove(server).unwrap_or_default();
        let mut gone = servers::left_list(visible, &sessions);
        gone.extend(servers::left_list(&before, &sessions));
        let (rows, mut sessions): (Vec<_>, Vec<_>) = sessions.into_iter().partition(SessionInfo::is_subagent);
        let mut parents: Vec<String> = before.iter().filter(|row| !rows.contains(row)).chain(rows.iter().filter(|row| !before.contains(row)))
            .filter_map(|row| row.linked_by.clone()).collect();
        parents.dedup();
        for row in rows.iter().filter(|row| sidebar::working(row)) {
            if before.iter().any(|old| old.name == row.name && !sidebar::working(old)) { self.turns.insert(Target::new(server, &row.name), side::now_seconds()); }
        }
        // Nome antigo em uso de novo é de outra sessão.
        self.renamed.retain(|target, _| target.server != server || !rows.iter().chain(&sessions).any(|row| row.name == target.name));
        for row in rows.iter().filter(|row| !before.iter().any(|old| old.name == row.name)) {
            let Some(old) = before.iter().find(|old| old.linked_by == row.linked_by && old.opening_name() == row.opening_name()
                && !rows.iter().chain(&sessions).any(|row| row.name == old.name)) else { continue };
            let from = Target::new(server, &old.name);
            if let Some(since) = self.turns.remove(&from) { self.turns.insert(Target::new(server, &row.name), since); }
            self.renamed.insert(from, row.name.clone());
        }
        self.turns.retain(|target, _| target.server != server || rows.iter().any(|row| row.name == target.name));
        if !rows.is_empty() {
            for row in &mut sessions { ungroup(row, &rows); }
            self.rows.insert(server.to_owned(), rows);
        }
        ListSplit { sessions, gone, parents }
    }

    /// O nome de agora de quem se chamava `target`; nada se ele não mudou.
    pub(super) fn renamed_to(&self, target: &Target) -> Option<Target> {
        let mut now = target.clone();
        while let Some(name) = self.renamed.get(&now) { now.name = name.clone(); }
        (now != *target).then_some(now)
    }

    /// A lista guardada, de volta com os subagentes: quem a recebe separa de novo.
    pub(super) fn join(&self, server: &str, mut sessions: Vec<SessionInfo>) -> Vec<SessionInfo> {
        sessions.extend(self.of(server).iter().cloned());
        sessions
    }

    /// Máquina que não volta: os nomes dos subagentes dela, já esquecidos.
    pub(super) fn forget(&mut self, server: &str) -> Vec<String> {
        self.turns.retain(|target, _| target.server != server);
        self.renamed.retain(|target, _| target.server != server);
        self.rows.remove(server).into_iter().flatten().map(|row| row.name).collect()
    }
}

/// O vínculo com o subagente é um grupo no servidor; sem ele na lista, o pai apareceria agrupado com ninguém.
fn ungroup(row: &mut SessionInfo, subagents: &[SessionInfo]) {
    let Some(peers) = row.pair_peers.as_mut() else { return };
    let before = peers.len();
    peers.retain(|peer| !subagents.iter().any(|subagent| subagent.name == *peer));
    if peers.len() == before || !peers.is_empty() || row.pair_external.is_some() || row.pair_externals.as_ref().is_some_and(|pairs| !pairs.is_empty()) { return; }
    (row.pair_peers, row.pair_gid, row.pair_task) = (None, None, None);
    (row.pair_tag, row.pair_owner, row.pair_lead) = (None, None, None);
}

/// `parent` abriu esta sessão como subagente. Sem o pai ela volta à lista, e a linha segue mostrando a mesma.
fn opened_by(row: &SessionInfo, parent: &str) -> bool {
    row.is_subagent() && row.linked_by.as_deref() == Some(parent) || row.orphaned_from.as_deref() == Some(parent)
}

/// A sessão que a chamada abriu como `name`: a que ainda tem esse nome, senão a que mudou de nome depois. Com `later`
/// chamadas mais novas de mesmo nome, as primeiras são delas (`subagentRowOf` do core).
fn opened_row<'a>(rows: impl Iterator<Item = &'a SessionInfo> + Clone, name: &str, later: usize) -> Option<&'a SessionInfo> {
    rows.clone().filter(|row| row.name == name && row.opened_as.is_none()).chain(rows.filter(|row| row.opened_as.as_deref() == Some(name))).nth(later)
}

/// O que a linha diz do trabalho (`subagentTitle` do core): a descrição da sessão, senão o nome sem os hífens.
fn subagent_title(name: &str, row: Option<&SessionInfo>) -> String {
    let said = row.and_then(|row| [&row.description, &row.description_suggestion].into_iter().flatten().map(|text| text.trim()).find(|text| !text.is_empty()));
    if let Some(said) = said { return said.to_owned(); }
    let words = name.split(['-', '_', ' ']).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => name.to_owned(),
    }
}

/// Quem pediu e o pedido que abriu a sessão, sem a linha de instruções da filha (`childRequest` do core); nada em
/// mensagem que não a traz.
fn child_request(message: &str) -> Option<(&str, &str)> {
    let (parent, rest) = message.strip_prefix("Você é filha ligada de '")?.split_once("': sua resposta final volta sozinha ao pai;")?;
    let (_, request) = rest.split_once("que chega ao pai.")?;
    let waiting = request.strip_prefix(" Turno que só registra espera ").and_then(|rest| rest.split_once("a entrega vai sem o marcador."));
    Some((parent, waiting.map_or(request, |(_, request)| request).trim_start()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase { Opening, Working, Waiting, Done, Failed, Closed, Unknown }

/// A regra é a `subagentPhase` do core. `opened`: a chamada já voltou; `age`: segundos desde ela, se a hora é conhecida;
/// `listed`: a lista da máquina já chegou.
fn phase(row: Option<&SessionInfo>, opened: bool, listed: bool, age: Option<f64>) -> Phase {
    let Some(row) = row else {
        return if !opened { if age.is_none_or(|age| age < OPENS_WITHIN) { Phase::Opening } else { Phase::Unknown } }
            else if age.is_some_and(|age| age < LISTED_WITHIN) { Phase::Opening }
            else if listed { Phase::Closed } else { Phase::Unknown };
    };
    if sidebar::fallen(row) { return Phase::Failed; }
    if row.state == "dead" { return Phase::Closed; }
    if row.waits_for_user() { return Phase::Waiting; }
    if row.state == "working" { return Phase::Working; }
    if row.limited == Some(true) || row.problema.as_deref().is_some_and(|problem| STOPPED_BY.contains(&problem)) { return Phase::Failed; }
    let answered = row.last_reply.as_deref().is_some_and(|text| !text.trim().is_empty());
    if answered || age.is_none_or(|age| age >= STARTS_WITHIN) { Phase::Done } else { Phase::Opening }
}

/// Um subagente como a linha, a aba e o Contexto o mostram.
struct Line {
    /// O nome da chamada, que não muda com o da sessão.
    key: String,
    target: Target,
    /// Sem a sessão na lista não há conversa para abrir: o servidor só lê a de quem está nela.
    opens: bool,
    provider: String,
    title: String,
    model: Option<String>,
    account: Option<String>,
    phase: Phase,
    since: Option<f64>,
    took: Option<Duration>,
    ended: Option<f64>,
    /// A ação de agora, a primeira frase da resposta ou o motivo da falha.
    note: Option<String>,
}

impl Line {
    fn running(&self) -> bool { matches!(self.phase, Phase::Opening | Phase::Working) }

    fn summary(&self) -> (String, Hsla) {
        let note = |fallback: &str| self.note.clone().unwrap_or_else(|| tr_shared(fallback, &[]));
        match self.phase {
            Phase::Opening => (tr_shared("subagent_row_opening", &[]), theme::muted()),
            Phase::Working => (self.note.clone().unwrap_or_else(|| tr("working_line")), theme::muted()),
            Phase::Waiting => (tr_shared("subagent_row_waiting", &[]), theme::ask_highlight_text()),
            Phase::Done => (note("subagent_row_done"), theme::muted()),
            Phase::Failed => (note("subagent_row_failed"), theme::danger_text()),
            Phase::Closed => (tr_shared("subagent_row_closed", &[]), theme::faint()),
            Phase::Unknown => (tr("no_data"), theme::faint()),
        }
    }

    /// "modelo · conta"; com `agent`, "Modelo · Agente · conta".
    fn who(&self, agent: bool) -> String {
        let agent = agent.then(|| agent_name(&self.provider).to_owned());
        [self.model.clone(), agent, self.account.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// Para quem ouve a tela: a ação, a tarefa e o estado, que a cor e o girador dizem a quem vê.
    fn spoken(&self) -> String { format!("{}. {}", tr_shared("subagent_open", &[("name", &self.title)]), self.summary().0) }
}

/// O subagente que a conversa carregada não mostra abrindo (o pedido ficou antes do trecho lido).
fn unseen_call(name: &str) -> LinkedCall { LinkedCall { name: name.to_owned(), provider: None, model: None, account: None, ts: None, opened: true } }

/// A caixa do grupo com o cabeçalho; quem chama põe as linhas. A miniatura das novidades usa a mesma.
pub(crate) fn linked_group_frame(title: String, counts: Vec<(String, Hsla)>) -> Div {
    div().w_full().max_w(px(GROUP_MAX_W)).flex().flex_col().p(px(5.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed()).font_family(theme::ui_font())
        .child(div().h(px(32.)).px(px(9.)).min_w_0().flex().items_center().gap(px(8.)).text_size(px(12.5))
            .child(chrome::small_icon(IconName::Bot, 15., theme::muted()))
            .child(div().flex_shrink_0().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(counts.into_iter().map(|(text, color)| div().min_w_0().truncate().text_color(color).child(text))))
}

/// O miolo da linha, sem o botão em volta; ocupa a altura de quem o recebe.
pub(crate) fn linked_row_face(provider: &str, title: String, who: String, mark: Option<AnyElement>, summary: String, color: Hsla, time: Option<AnyElement>) -> Div {
    div().size_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(12.5))
        .child(chrome::provider_glyph(provider, 22.))
        .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
        .child(div().min_w_0().truncate().text_color(theme::faint()).child(who))
        .child(div().flex_1().min_w(px(90.)).flex().items_center().justify_end().gap(px(7.))
            .children(mark)
            .child(div().min_w_0().truncate().text_color(color).child(summary)))
        .children(time)
        .child(chrome::small_icon(IconName::ChevronRight, 14., theme::faint()))
}

/// O pedido de quem abriu, no lugar da bolha da pessoa: não foi ela que escreveu.
pub(super) fn request_bubble(parent: &str, content: impl IntoElement) -> Div {
    div().w_full().flex().flex_col().gap(px(8.))
        .child(div().flex().items_center().gap(px(7.)).text_size(px(12.)).font_family(theme::ui_font()).text_color(theme::muted())
            .child(chrome::small_icon(IconName::Bot, 13., theme::muted()))
            .child(div().min_w_0().truncate().child(tr_shared("subagent_request_from", &[("name", parent)]))))
        .child(div().w_full().px(px(13.)).py(px(10.)).rounded(px(12.)).bg(theme::user_bubble()).child(content))
}

impl Hangar {
    /// A sessão que a chamada `name` da conversa abriu, com `later` mais novas de mesmo nome.
    fn linked_row(&self, name: &str, later: usize) -> Option<&SessionInfo> {
        let (parent, server) = (self.selected.as_ref()?.name.as_str(), self.open_server());
        opened_row(self.sessions_of(&server).iter().chain(self.linked.of(&server)).filter(|row| opened_by(row, parent)), name, later)
    }

    fn linked_line(&self, call: &LinkedCall, row: Option<&SessionInfo>) -> Line {
        let server = self.open_server();
        let target = Target::new(&server, row.map_or(call.name.as_str(), |row| row.name.as_str()));
        let phase = phase(row, call.opened, self.list_fresh(&server), call.ts.map(|ts| side::now_seconds() - ts));
        let since = self.linked.turns.get(&target).copied().or(call.ts);
        let ended = row.and_then(|row| row.last_reply_at);
        let named = |text: Option<String>| text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
        let provider = named(row.map(|row| row.provider.clone())).or_else(|| call.provider.clone()).unwrap_or_else(|| "claude".into());
        let model = named(row.and_then(|row| row.model.clone())).or_else(|| call.model.clone()).or_else(|| named(row.and_then(|row| row.engine.clone())));
        let account = row.and_then(|row| row.conta.as_deref()).and_then(|conta| self.tags.get(&server).and_then(|tags| tags.accounts.get(conta)).map(|badge| badge.name.clone())
            .or_else(|| account_chip(Some(conta)).filter(|_| !default_account(Some(conta))).map(|(label, _)| label)));
        let note = row.and_then(|row| match phase {
            Phase::Working => doing_label(row.current_tool.as_ref(), row.label.as_deref()),
            Phase::Done => row.last_reply.as_deref().and_then(ending_text),
            Phase::Failed if row.limited == Some(true) => Some(tr_shared("estado_limite", &[])),
            Phase::Failed => row.problema.as_deref().and_then(problem_text),
            _ => None,
        });
        Line {
            key: call.name.clone(), opens: row.is_some() && phase != Phase::Closed, title: subagent_title(&target.name, row), provider, model: model.map(|id| crate::status::model_label(&id)), account: named(account).or_else(|| call.account.clone()),
            phase, since, took: since.zip(ended).and_then(|(start, end)| Duration::try_from_secs_f64(end - start).ok()), ended, note, target,
        }
    }

    /// Na prévia por cima da aba o que anima seria pintado por baixo dela.
    pub(super) fn linked_still(&self) -> bool { self.in_tab_preview && !self.side_in_place() }

    fn linked_mark(&self, area: Area, key: &str, line: &Line) -> Option<AnyElement> {
        match line.phase {
            Phase::Opening | Phase::Working if self.linked_still() => Some(div().size(px(MARK)).flex_shrink_0().rounded_full().bg(theme::accent()).into_any_element()),
            Phase::Opening | Phase::Working => Some(self.working_mark_slot(area, format!("{key}-mark"), MARK, theme::accent())),
            Phase::Done => Some(chrome::small_icon(IconName::Check, 13., theme::success()).into_any_element()),
            _ => None,
        }
    }

    /// O tempo à direita: corre enquanto trabalha; terminado, quanto levou.
    fn linked_time(&self, area: Area, key: &str, line: &Line, size: f32) -> Option<AnyElement> {
        let place = div().w(px(TIME_W)).h(px(16.)).flex_shrink_0().flex().items_center().justify_end().text_size(px(size)).text_color(theme::muted());
        if line.running() {
            let since = line.since.and_then(activity::since_wall)?;
            let running = if self.linked_still() { place.child(chrome::format_elapsed(since.elapsed())) }
                else { place.child(self.ago_slot(area, format!("{key}-time"), since, None, chrome::ElapsedLook::End { size, color: theme::muted() })) };
            return Some(running.into_any_element());
        }
        line.took.filter(|_| line.phase == Phase::Done).map(|took| place.child(chrome::format_elapsed(took)).into_any_element())
    }

    /// Os subagentes que as chamadas `tools` abriram, no ponto delas; nada se nenhuma abriu um.
    pub(super) fn render_linked_group(&self, id: &str, tools: &[Tool], cx: &mut Context<Self>) -> Option<AnyElement> {
        let events = &self.chat.events;
        let lines: Vec<Line> = tools.iter().filter_map(|tool| {
            let call = conversation::linked_call(events, *tool)?;
            let later = self.conversation.linked_calls_named(events, &call.name).take_while(|(at, _)| *at > tool.call)
                .filter(|(at, _)| events[*at].id != events[tool.call].id).count();
            Some(self.linked_line(&call, self.linked_row(&call.name, later)))
        }).collect();
        if lines.is_empty() { return None; }
        let working = lines.iter().filter(|line| line.running()).count();
        let waiting = lines.iter().filter(|line| line.phase == Phase::Waiting).count();
        let title = chrome::subagents_label(lines.len());
        let counts = [(waiting, "subagent_group_waiting", theme::ask_highlight_text()), (working, "subagent_group_working", theme::muted())].into_iter()
            .filter(|(count, ..)| *count > 0).map(|(count, key, color)| (tr_shared(key, &[("count", &count.to_string())]), color)).collect::<Vec<_>>();
        let spoken = std::iter::once(title.clone()).chain(counts.iter().map(|(text, _)| text.clone())).collect::<Vec<_>>().join(", ");
        // Duas linhas podem ter o mesmo nome: o lugar no grupo as distingue.
        let rows = lines.iter().enumerate().map(|(n, line)| self.render_linked_row(&format!("{id}-{n}"), line, cx)).collect::<Vec<_>>();
        Some(linked_group_frame(title, counts).id(SharedString::from(format!("{id}-linked"))).role(Role::Group).aria_label(spoken).children(rows)
            .when(!self.in_tab_preview, |el| popup::anchor(el, crate::tour::anchors::SUBAGENT_GROUP)).into_any_element())
    }

    fn render_linked_row(&self, group: &str, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("{group}-linked-{}", line.key);
        let open = line.opens && self.linked_tab_shown() == Some(&line.target);
        let (summary, color) = line.summary();
        let target = line.target.clone();
        let (mark, time) = (self.linked_mark(Area::Conversation, &key, line), self.linked_time(Area::Conversation, &key, line, 12.));
        let head = linked_row_face(&line.provider, line.title.clone(), line.who(false), mark, summary, color, time);
        div().w_full().rounded(px(8.)).when(open, |el| el.bg(theme::hover())).when(line.phase == Phase::Waiting, |el| el.bg(theme::ask_highlight().opacity(0.14)))
            .child(line_button(key, ROW, cx).toggled(open).disabled(!line.opens).accessibility_label(line.spoken()).child(head)
                .on_click(cx.listener(move |this, _, window, cx| this.open_subagent(&target, window, cx))))
            .into_any_element()
    }

    /// "Subagentes" e "Anteriores" da aba Contexto; nada em conversa que não abriu nenhum.
    pub(super) fn render_linked_section(&self, beta: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let parent = self.selected.as_ref()?.name.as_str();
        // Do mais novo ao mais antigo; no nome usado de novo, cada chamada sabe quantas mais novas o têm.
        let mut newer = HashMap::<String, usize>::new();
        let mut calls = self.conversation.linked_calls(&self.chat.events);
        calls.reverse();
        let called: Vec<_> = calls.iter().map(|call| {
            let count = newer.entry(call.name.clone()).or_default();
            let later = std::mem::replace(count, *count + 1);
            (call, self.linked_row(&call.name, later), later)
        }).collect();
        let shown: HashSet<&str> = called.iter().filter_map(|(_, row, _)| row.map(|row| row.name.as_str())).collect();
        let older = self.linked.of(&self.open_server()).iter().filter(|row| row.linked_by.as_deref() == Some(parent) && !shown.contains(row.name.as_str()))
            .map(|row| Line { key: format!("older-{}", row.name), ..self.linked_line(&unseen_call(&row.name), Some(row)) });
        let lines: Vec<Line> = called.iter().map(|(call, row, later)| Line { key: format!("{}-{later}", call.name), ..self.linked_line(call, *row) }).chain(older).collect();
        if lines.is_empty() { return None; }
        let (past, now): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|line| matches!(line.phase, Phase::Done | Phase::Failed | Phase::Closed));
        let mut body = div().flex().flex_col();
        for (key, lines) in [("subagent_section", now), ("subagent_section_previous", past)] {
            if lines.is_empty() { continue; }
            let title = tr_shared(key, &[]);
            let rows = lines.iter().map(|line| self.render_linked_entry(line, cx)).collect::<Vec<_>>();
            body = body.child(div().when(key == "subagent_section_previous", |el| el.mt(px(12.)))
                .child(if beta { side::beta_title(title.clone()).mb(px(4.)) } else { chrome::section_label(title.clone()).mb(px(4.)) })
                // A linha tem recuo próprio para o fundo do hover; o texto fica na margem da seção.
                .child(div().id(key).role(Role::Group).aria_label(title).mx(px(-9.)).flex().flex_col().children(rows)));
        }
        Some(body.into_any_element())
    }

    fn render_linked_entry(&self, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("side-linked-{}", line.key);
        let target = line.target.clone();
        let faint = |text: String| div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(text).into_any_element();
        let status = match line.phase {
            Phase::Working | Phase::Opening => self.linked_time(Area::Side, &key, line, 12.),
            Phase::Done | Phase::Closed if line.ended.is_some() => line.ended.map(|at| faint(side::ago(side::now_seconds() - at))),
            _ => None,
        };
        let (summary, color) = line.summary();
        // Sem tempo a mostrar, o estado em palavras: a falha e a espera nunca ficam só na cor.
        let status = status.unwrap_or_else(|| div().flex_shrink_0().max_w(px(130.)).truncate().text_size(px(12.)).text_color(color).child(summary).into_any_element());
        let who = line.who(false);
        line_button(key, 46., cx).disabled(!line.opens).accessibility_label(line.spoken())
            .child(div().size_full().min_w_0().flex().items_center().gap(px(10.))
                .child(chrome::provider_glyph(&line.provider, 20.))
                .child(div().flex_1().min_w_0().flex().flex_col().items_start()
                    .child(div().w_full().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(line.title.clone()))
                    .when(!who.is_empty(), |el| el.child(div().w_full().truncate().text_size(px(12.)).text_color(theme::muted()).child(who))))
                .child(status))
            .on_click(cx.listener(move |this, _, window, cx| this.open_subagent(&target, window, cx))).into_any_element()
    }

    fn linked_line_of(&self, target: &Target) -> Line {
        let row = self.target_session(target).filter(|row| self.selected.as_ref().is_some_and(|open| opened_by(row, &open.name)));
        let name = row.map_or(target.name.as_str(), SessionInfo::opening_name);
        // Nome usado de novo: a chamada é a que abriu esta sessão, não a mais nova.
        let call = self.conversation.linked_calls_named(&self.chat.events, name).enumerate()
            .find(|(later, _)| row.is_none_or(|row| self.linked_row(name, *later).is_some_and(|found| found.name == row.name))).map(|(_, (_, call))| call);
        self.linked_line(&call.unwrap_or_else(|| unseen_call(&target.name)), row)
    }

    /// Agente e título da aba do subagente.
    pub(super) fn linked_tab_face(&self) -> Option<(String, String)> {
        let line = self.linked_line_of(self.linked_tab()?);
        Some((line.provider, line.title))
    }

    /// O corpo do painel com a aba do subagente à vista: quem é, a conversa e o campo dele.
    pub(super) fn render_linked_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.linked_tab_shown()?.clone();
        let line = self.linked_line_of(&target);
        let listed = self.target_session(&target).is_some();
        // Saindo, o painel ainda desenha: a conversa que o fechar encerrou não abre de novo.
        if listed && !self.side_closing() { self.ensure_beside(&target, window, cx); }
        let expand = target.clone();
        let header = div().flex_shrink_0().px(px(16.)).py(px(11.)).flex().items_center().gap(px(11.)).border_b_1().border_color(theme::border())
            .child(chrome::provider_glyph(&line.provider, 24.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(line.title.clone()))
                .child(div().truncate().text_size(px(12.)).text_color(theme::muted()).child(line.who(true))))
            .children(self.linked_mark(Area::Side, "linked-head", &line))
            .map(|el| match self.linked_time(Area::Side, "linked-head", &line, 12.5) {
                Some(time) => el.child(time),
                None => { let (text, color) = line.summary(); el.child(div().flex_shrink_0().max_w(px(150.)).truncate().text_size(px(12.5)).text_color(color).child(text)) }
            })
            .when(listed, |el| el.child(chrome::icon_button("linked-expand", IconName::Maximize, tr_shared("subagent_expand", &[]), cx).flex_shrink_0()
                .on_click(cx.listener(move |this, _, window, cx| this.expand_subagent(&expand, window, cx)))));
        let body = if listed && self.beside_target() == Some(&target) { self.render_embedded_conversation(window, cx) } else {
            let text = if self.side_closing() { String::new() } else if line.phase == Phase::Closed { tr("session_gone") } else { line.summary().0 };
            div().size_full().p_4().flex().items_center().justify_center().text_center().text_sm().text_color(theme::faint()).child(text).into_any_element()
        };
        Some(div().flex_1().min_h_0().flex().flex_col().child(header).child(div().flex_1().min_h_0().child(body)).into_any_element())
    }

    /// Mostra o subagente ao lado da conversa de quem o abriu, abrindo-a antes se for outra a da tela. Sem o pai ou sem
    /// largura para o painel, ele abre na tela principal.
    pub(super) fn open_subagent(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        // Clique vindo de dentro da conversa ao lado: a que decide é a principal.
        self.leave_tab_preview_event();
        let parent = self.target_session(target).and_then(|row| row.linked_by.as_deref()).map(|parent| Target::new(&target.server, parent));
        let Some(parent) = parent.filter(|parent| self.target_session(parent).is_some()) else { return self.expand_subagent(target, window, cx) };
        if self.selected_target().as_ref() != Some(&parent) && self.select_target(&parent, window, cx).is_none() { return; }
        if !self.side_fits(window) { return self.expand_subagent(target, window, cx); }
        // Arquivo ou cartão expandido esconde o painel: sem recolher, o clique não mostraria nada.
        self.restore_files();
        self.close_plugin_expanded(window, cx);
        self.show_linked_tab(target.clone(), cx);
        self.ensure_beside(target, window, cx);
        self.with_tab_preview_slot(cx, |this, cx| this.composer.update(cx, |input, cx| input.focus(window, cx)));
    }

    /// A mesma sessão na tela principal; o caminho de volta é o botão do cabeçalho dela.
    fn expand_subagent(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.select_target(target, window, cx) { self.focus_composer_for(&session, window, cx); }
    }

    /// Os subagentes da conversa aberta mudaram: ela é a de um dos `parents` da máquina `server`, ou a lista parou ou
    /// voltou (`fresh` é como ela estava).
    pub(super) fn subagents_shown(&self, server: &str, parents: &[String], fresh: bool) -> bool {
        self.selected_target().is_some_and(|open| open.server == server && (parents.contains(&open.name) || self.list_fresh(server) != fresh))
    }

    /// Quem abriu o subagente que está na tela principal.
    pub(super) fn open_subagent_parent(&self) -> Option<Target> {
        let parent = self.selected.as_ref().filter(|row| row.is_subagent())?.linked_by.as_deref()?;
        Some(Target::new(&self.open_server(), parent))
    }

    /// O Esc no campo ao lado devolve o foco ao da conversa principal, e a aba fica.
    pub(super) fn leave_subagent_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.subagent_beside() { return false; }
        self.leave_tab_preview_event();
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        true
    }

    /// Quem pediu e o pedido, quando a mensagem `markdown` é a que abriu o subagente da conversa no lugar.
    pub(super) fn subagent_request(&self, markdown: &str) -> Option<(String, String)> {
        self.selected.as_ref().filter(|row| row.is_subagent())?;
        child_request(markdown).map(|(parent, request)| (parent.to_owned(), request.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn session(name: &str, state: &str) -> SessionInfo { SessionInfo { name: name.into(), state: state.into(), ..Default::default() } }

    fn child(name: &str, state: &str) -> SessionInfo { SessionInfo { linked_by: Some("pai".into()), subagent: true, ..session(name, state) } }

    fn paired(name: &str, peers: &[&str]) -> SessionInfo {
        SessionInfo { pair_peers: Some(peers.iter().map(|peer| (*peer).to_owned()).collect()), pair_gid: Some("g".into()), ..session(name, "idle") }
    }

    #[test]
    fn subagents_leave_the_list_and_do_not_leave_their_parent_in_a_group_of_one() {
        let mut linked = LinkedSubagents::default();
        let list = linked.split("pc", &[], vec![paired("pai", &["sub"]), child("sub", "idle"), paired("outra", &["amiga", "sub"])]);
        assert_eq!(list.parents, ["pai"]);
        let list = list.sessions;
        assert_eq!(list.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["pai", "outra"]);
        assert_eq!((list[0].pair_peers.clone(), list[0].pair_gid.clone()), (None, None));
        assert_eq!((list[1].peers().to_vec(), list[1].pair_gid.as_deref()), (vec!["amiga".to_owned()], Some("g")), "o grupo de verdade fica");
        assert_eq!(linked.of("pc").len(), 1);
        assert!(linked.of("outro").is_empty());
        let again = linked.split("pc", &list, linked.join("pc", list.clone()));
        assert!(again.parents.is_empty() && again.gone.is_empty(), "a troca de servidor não perde os subagentes");
    }

    #[test]
    fn a_closed_subagent_is_gone_and_a_session_turned_subagent_is_not() {
        let mut linked = LinkedSubagents::default();
        linked.split("pc", &[], vec![child("sub", "idle"), child("orfa", "idle")]);
        let promoted = SessionInfo { linked_by: None, subagent: false, orphaned_from: Some("pai".into()), ..child("orfa", "idle") };
        let visible = [session("comum", "idle"), session("fechada", "idle")];
        let list = linked.split("pc", &visible, vec![promoted, child("comum", "idle")]);
        assert_eq!(list.sessions.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["orfa"], "sem pai, volta à lista");
        assert_eq!(list.gone, ["fechada", "sub"]);
        assert_eq!(list.parents, ["pai"]);
        assert_eq!(linked.forget("pc"), ["comum"]);
        assert!(linked.of("pc").is_empty());
    }

    #[test]
    fn a_call_finds_the_session_that_still_has_its_name_and_then_the_renamed_one() {
        let renamed = SessionInfo { opened_as: Some("rever".into()), ..child("conferir", "idle") };
        let found = |rows: &[SessionInfo], name: &str| [0, 1].map(|later| opened_row(rows.iter(), name, later).map(|row| row.name.clone()));
        let is = |name: &str| Some(name.to_owned());
        assert_eq!(found(&[renamed.clone(), child("buscar", "idle")], "rever"), [is("conferir"), None]);
        assert_eq!(found(&[child("rever", "idle")], "rever"), [is("rever"), None], "nome usado de novo: a viva é da chamada mais nova");
        assert_eq!(found(&[renamed.clone(), child("rever", "idle")], "rever"), [is("rever"), is("conferir")], "a anterior tem a que mudou de nome");
        assert_eq!(found(&[renamed], "conferir"), [None, None], "o nome de agora não é o de uma chamada");
        assert!(opened_by(&child("s", "idle"), "pai") && !opened_by(&child("s", "idle"), "outra"));
        assert!(opened_by(&SessionInfo { orphaned_from: Some("pai".into()), ..session("s", "idle") }, "pai"));
    }

    #[test]
    fn a_rename_is_followed_until_the_old_name_is_used_again() {
        let mut linked = LinkedSubagents::default();
        let named = |name: &str| SessionInfo { opened_as: (name != "a").then(|| "a".into()), ..child(name, "working") };
        let now = |linked: &LinkedSubagents| linked.renamed_to(&Target::new("pc", "a")).map(|target| target.name);
        linked.split("pc", &[], vec![child("a", "idle"), child("irma", "idle")]);
        linked.split("pc", &[], vec![child("a", "working"), child("irma", "idle")]);
        linked.split("pc", &[], vec![named("b"), child("irma", "idle")]);
        assert_eq!(now(&linked).as_deref(), Some("b"));
        assert!(linked.turns.contains_key(&Target::new("pc", "b")), "o relógio segue o nome");
        linked.split("pc", &[], vec![named("c")]);
        assert_eq!(now(&linked).as_deref(), Some("c"));
        assert_eq!(linked.renamed_to(&Target::new("pc", "irma")), None, "quem fechou não vira outro");
        linked.split("pc", &[], vec![named("c"), child("a", "idle")]);
        assert_eq!(now(&linked), None);
    }

    #[test]
    fn the_clock_restarts_when_a_stopped_subagent_works_again() {
        let mut linked = LinkedSubagents::default();
        let target = Target::new("pc", "sub");
        linked.split("pc", &[], vec![child("sub", "working")]);
        assert!(!linked.turns.contains_key(&target), "o primeiro trabalho conta do pedido");
        linked.split("pc", &[], vec![child("sub", "idle")]);
        linked.split("pc", &[], vec![child("sub", "working")]);
        assert!(linked.turns.contains_key(&target));
        linked.split("pc", &[], Vec::new());
        assert!(linked.turns.is_empty());
    }

    #[test]
    fn the_title_is_the_description_or_the_name_without_hyphens() {
        assert_eq!(subagent_title("revisar-plano", None), "Revisar plano");
        assert_eq!(subagent_title("x", Some(&SessionInfo { description: Some(" Procurar furos ".into()), ..Default::default() })), "Procurar furos");
        assert_eq!(subagent_title("x", Some(&SessionInfo { description: Some(" ".into()), description_suggestion: Some("Ler o log".into()), ..Default::default() })), "Ler o log");
        assert_eq!(subagent_title("--", None), "--");
    }

    #[test]
    fn the_request_comes_without_the_child_instructions() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("../../../packages/core/src/childRequest.fixtures.json")).unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            assert_eq!(child_request(case["message"].as_str().unwrap()), case["parent"].as_str().zip(case["request"].as_str()), "{}", case["name"]);
        }
    }

    // Os casos são os do `subagentPhase` em `packages/core/src/subagents.test.ts`.
    #[test]
    fn a_call_out_of_the_list_opens_for_a_while_and_then_closed_or_unknown() {
        let absent = |opened, age, listed| phase(None, opened, listed, age);
        assert_eq!([absent(false, None, true), absent(false, Some(179.), true), absent(false, Some(180.), true)], [Phase::Opening, Phase::Opening, Phase::Unknown]);
        assert_eq!([absent(true, Some(19.), true), absent(true, Some(20.), true), absent(true, None, true)], [Phase::Opening, Phase::Closed, Phase::Closed]);
        assert_eq!([absent(true, Some(19.), false), absent(true, Some(20.), false)], [Phase::Opening, Phase::Unknown]);
    }

    #[test]
    fn a_listed_subagent_has_the_state_of_its_session_and_fails_only_when_the_work_was_cut() {
        let seen = |row: SessionInfo, age| phase(Some(&row), true, true, age);
        let problem = |state: &str, code: &str| SessionInfo { problema: Some(code.into()), ..child("s", state) };
        assert_eq!(seen(child("s", "dead"), Some(3.)), Phase::Closed);
        assert_eq!(seen(problem("dead", "terminal_died"), Some(3.)), Phase::Failed);
        assert_eq!(seen(child("s", "awaiting_input"), Some(3.)), Phase::Waiting);
        assert_eq!(seen(SessionInfo { pending_questions: 1, ..child("s", "working") }, Some(3.)), Phase::Waiting);
        assert_eq!(seen(problem("working", "codex_limite_uso"), Some(3.)), Phase::Working);
        assert_eq!(seen(SessionInfo { limited: Some(true), ..child("s", "idle") }, Some(3.)), Phase::Failed);
        assert_eq!(seen(problem("idle", "codex_limite_uso"), Some(3.)), Phase::Failed);
        let said = |text: &str| SessionInfo { last_reply: Some(text.into()), ..child("s", "idle") };
        assert_eq!(seen(SessionInfo { problema: Some("aviso_da_lista".into()), ..said("ok") }, Some(3.)), Phase::Done);
        assert_eq!([seen(child("s", "idle"), Some(3.)), seen(child("s", "idle"), Some(119.)), seen(said(" "), Some(3.))], [Phase::Opening; 3], "ainda não recebeu o pedido");
        assert_eq!([seen(said("ok"), Some(3.)), seen(child("s", "idle"), Some(120.)), seen(child("s", "idle"), None)], [Phase::Done; 3]);
    }
}
