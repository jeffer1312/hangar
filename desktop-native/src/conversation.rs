use std::collections::{HashMap, HashSet};
use serde_json::{Map, Value};
use crate::{api::dto::ChatEvent, appearance::{ThinkingTools, ToolLook}};

pub mod incremental;
mod mid_turn;

/// One visible row. Holds indices into `Chat::events`, never the row's own position in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Event(usize),
    Tool(Tool),
    Group { id: String, tools: Vec<Tool> },
    /// Subagentes lançados juntos, depois que o último termina.
    Agents { id: String, tools: Vec<Tool> },
    Thinking { id: String, parts: Vec<usize> },
    Orphan(usize),
    /// Bloco de progresso da lista de tarefas, no lugar da última chamada TaskCreate/TaskUpdate.
    /// A lista vem dobrada aqui: o desenho só a lê.
    Tasks { id: String, tasks: Vec<Task> },
}

/// Escolhas de Aparência que mudam quais linhas a conversa tem. `merge_thinking` (visual Árvore): raciocínio e
/// chamadas seguidas viram um grupo só, de qualquer tamanho, e o `thinking` deixa de valer. `every_run_groups` (visual
/// Terminal): chamadas seguidas viram grupo de qualquer tamanho, para a linha dobrada somá-las como o Claude Code.
/// `thinking_capsule`: agrupa pensamentos e chamadas intercaladas do turno num grupo quando há pelo menos um pensamento.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View { pub thinking: ThinkingTools, pub tasks: bool, pub merge_thinking: bool, pub every_run_groups: bool, pub thinking_capsule: bool, pub filter_child_chatter: bool, pub show_internal: bool }

impl Default for View {
    fn default() -> Self { Self { thinking: ThinkingTools::Search, tasks: false, merge_thinking: false, every_run_groups: false, thinking_capsule: false, filter_child_chatter: false, show_internal: false } }
}

impl View {
    /// As linhas que cada visual de ferramentas pede; a conversa principal, a prévia da aba e o subagente montam por aqui.
    pub fn for_look(look: ToolLook, thinking: ThinkingTools, tasks: bool) -> Self {
        Self::for_look_with_capsule(look, thinking, tasks, false)
    }

    /// Igual a `for_look`, informando explicitamente se "Agrupar pensamento" (cápsula de turno) está ligado.
    pub fn for_look_with_capsule(look: ToolLook, thinking: ThinkingTools, tasks: bool, thinking_capsule: bool) -> Self {
        Self {
            thinking,
            tasks,
            merge_thinking: look == ToolLook::Tree,
            every_run_groups: matches!(look, ToolLook::Terminal | ToolLook::ClaudeDesktop),
            thinking_capsule,
            filter_child_chatter: false,
            show_internal: false,
        }
    }

    /// Ativa ou desativa o filtro O(1) de trocas internas da Nova coordenação (`[filha]` e `[coord-interno]`).
    pub fn with_child_filter(mut self, filter_child_chatter: bool) -> Self {
        self.filter_child_chatter = filter_child_chatter;
        self
    }

    /// `[coord-interno]` fica oculto mesmo sem a Nova coordenação: conversa gravada com a antiga conferência automática também o traz.
    pub fn with_internal_replies(mut self, show_internal: bool) -> Self {
        self.show_internal = show_internal;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool { pub call: usize, pub result: Option<usize> }

impl Item {
    pub fn id(&self, events: &[ChatEvent]) -> String {
        match self {
            Item::Event(i) | Item::Orphan(i) | Item::Tool(Tool { call: i, .. }) => events[*i].id.clone(),
            Item::Group { id, .. } | Item::Agents { id, .. } | Item::Thinking { id, .. } | Item::Tasks { id, .. } => id.clone(),
        }
    }
}

const GROUP_MIN: usize = 3;

/// Aviso de subagente que só parou para esperar o próprio trabalho de fundo: ele segue vivo. Só o
/// `<summary>`: o `<result>` do fim de verdade pode citar a frase.
fn interim_notification(text: &str) -> bool {
    text.split_once("<summary>").and_then(|(_, rest)| rest.split_once("</summary>"))
        .is_some_and(|(summary, _)| summary.contains("is waiting on its own background work"))
}

pub const COORD_CHILD_CHANNEL: &str = "filha";
pub const COORD_CHILD_DIRECT_CHANNEL: &str = "filha-recado";
/// Relato de um subagente do próprio agente.
pub const COORD_SUBAGENT_CHANNEL: &str = "subagente";
pub const COORD_INTERNAL_PREFIX: &str = "[coord-interno]";
pub const COORD_UPDATE_PREFIX: &str = "[coord-update]";
/// Remetente da antiga conferência automática (`[painel: parada]`), que as conversas gravadas ainda trazem.
const STOP_CHECK_PANEL: &str = "parada";

/// `true` quando o canal de um `[de: ...]` é de filha ligada (retorno automático ou recado direto).
pub fn is_coord_child_channel(canal: Option<&str>) -> bool {
    matches!(canal, Some(COORD_CHILD_CHANNEL | COORD_CHILD_DIRECT_CHANNEL))
}

/// `true` quando a resposta do assistente começa com o marcador interno da coordenadora.
pub fn is_internal_coord_reply(text: &str) -> bool {
    text.trim_start().starts_with(COORD_INTERNAL_PREFIX)
}

/// `true` quando a resposta do assistente é um boletim periódico de andamento da coordenadora.
pub fn is_update_coord_reply(text: &str) -> bool {
    text.trim_start().starts_with(COORD_UPDATE_PREFIX)
}

/// `true` quando a resposta pertence apenas ao painel de coordenação (`[coord-interno]` ou `[coord-update]`).
pub fn is_coord_only_reply(text: &str) -> bool {
    is_internal_coord_reply(text) || is_update_coord_reply(text)
}

fn strip_coord_tag<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut rest = text.trim_start().strip_prefix(prefix)?;
    // Remove separadores na mesma linha após o prefixo; preserva `-` em números negativos ou flags (`-5%`, `--foo`).
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = rest
            .strip_prefix(':')
            .or_else(|| rest.strip_prefix('—'))
            .or_else(|| rest.strip_prefix('–'))
        {
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix('-')
            && (after.is_empty() || after.starts_with([' ', '\t', '\r', '\n']))
        {
            rest = after;
            continue;
        }
        break;
    }
    Some(rest.trim_start_matches(['\r', '\n']))
}

/// Remove `[coord-interno]` do começo para exibição limpa no painel flutuante.
pub fn strip_internal_coord_prefix(text: &str) -> Option<&str> {
    strip_coord_tag(text, COORD_INTERNAL_PREFIX)
}

/// Remove `[coord-update]` do começo para exibição limpa na aba Atualizações.
pub fn strip_update_coord_prefix(text: &str) -> Option<&str> {
    strip_coord_tag(text, COORD_UPDATE_PREFIX)
}

/// Remove `[coord-interno]` ou `[coord-update]` do começo da resposta.
pub fn strip_coord_reply_prefix(text: &str) -> Option<&str> {
    strip_internal_coord_prefix(text).or_else(|| strip_update_coord_prefix(text))
}

/// Durante streaming ao vivo, segura a prévia enquanto só chegou espaço/quebra inicial
/// ou enquanto o começo casa com prefixo incompleto de `[coord-interno]` ou `[coord-update]`.
pub fn needs_coord_prefix_buffer(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return !text.is_empty() && text.len() < 32;
    }
    if !trimmed.starts_with('[') {
        return false;
    }
    [COORD_INTERNAL_PREFIX, COORD_UPDATE_PREFIX]
        .iter()
        .any(|prefix| trimmed.len() < prefix.len() && prefix.starts_with(trimmed))
}

/// O recado que mora no painel de coordenação, e não na conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordPeer {
    /// Aviso automático do Hangar, do vigia ou de plugin (`[painel: …]`), ou relato de subagente.
    Notice,
    /// Retorno automático de filha ligada (`[filha]`).
    Return,
    /// Recado ou marco de grupo mandado por filha.
    Direct,
}

/// Recado de uma mensagem, com o relato de subagente (Antigravity, equipe do Claude, Codex) na forma de aviso do painel.
pub fn coord_message(text: &str) -> Option<crate::cards::PeerMessage> {
    use crate::cards::{PeerMessage, PeerScope};
    let notice = |name: &str, body| PeerMessage { from: format!("{COORD_SUBAGENT_CHANNEL} {name}"), scope: PeerScope::Panel, canal: None, body };
    if let Some(card) = crate::cards::codex_subagent(text) {
        let name: String = card.agent_path.rsplit('/').next().unwrap_or("").chars().take(24).collect();
        // O aviso não tem a cor do cartão: a falha vai escrita.
        let report = if card.failed() { format!("{}\n\n{}", crate::i18n::tr_shared("subagente_card_falhou", &[]), card.report) } else { card.report };
        return Some(notice(if name.is_empty() { "Codex" } else { &name }, report));
    }
    let peer = crate::cards::peer_message(text)?;
    if peer.scope == PeerScope::Peer && peer.canal.as_deref() == Some(COORD_SUBAGENT_CHANNEL) { return Some(notice(&peer.from, peer.body)); }
    Some(peer)
}

/// O filtro da conversa e o painel decidem por aqui: o que some de um aparece no outro.
pub fn coord_peer(peer: &crate::cards::PeerMessage, known_children: &HashSet<String>) -> Option<CoordPeer> {
    use crate::cards::PeerScope;
    let known = || known_children.contains(peer.from.as_str());
    match (peer.scope, peer.canal.as_deref()) {
        (PeerScope::Panel, _) => Some(CoordPeer::Notice),
        (PeerScope::Peer, Some(COORD_CHILD_CHANNEL)) => Some(CoordPeer::Return),
        (PeerScope::Peer, Some(COORD_CHILD_DIRECT_CHANNEL)) => Some(CoordPeer::Direct),
        (PeerScope::Peer, None) | (PeerScope::Group, _) => known().then_some(CoordPeer::Direct),
        (PeerScope::Peer, Some(_)) | (PeerScope::External, _) => None,
    }
}

fn hidden_message(event: &ChatEvent, view: View, known_children: &HashSet<String>) -> bool {
    let text = event.text.as_deref().or(event.result.as_deref()).unwrap_or("");
    match event.kind.as_str() {
        _ if event.is_agent_speech() => {
            if !view.show_internal && is_internal_coord_reply(text) { return true; }
            if view.filter_child_chatter && is_coord_only_reply(text) { return true; }
            text.trim().is_empty() && event.tool_input.is_none() && event.orq.is_none()
                && event.image_count.unwrap_or(0) == 0 && event.is_error != Some(true)
        }
        "user_msg" => coord_message(text).is_some_and(|peer| {
            (peer.scope == crate::cards::PeerScope::Panel && peer.from.eq_ignore_ascii_case("revisão do PR"))
                || (!view.show_internal && peer.scope == crate::cards::PeerScope::Panel && peer.from == STOP_CHECK_PANEL)
                || (view.filter_child_chatter && coord_peer(&peer, known_children).is_some())
        }),
        _ => false,
    }
}

fn tool_key(event: &ChatEvent) -> Option<&str> {
    event.tool_use_id.as_deref().map(str::trim).filter(|id| !id.is_empty())
}

/// Busca na web e o carregador de ferramentas que costuma vir antes dela.
pub fn is_search(name: Option<&str>) -> bool {
    matches!(name, Some("WebSearch" | "WebFetch" | "ToolSearch"))
}

fn is_task_call(name: Option<&str>) -> bool { matches!(name, Some("TaskCreate" | "TaskUpdate" | "TodoWrite")) }

pub(crate) fn is_codex_agent_spawn(name: Option<&str>) -> bool {
    matches!(name, Some("spawn_agent" | "collaboration.spawn_agent" | "multi_agent.spawn_agent" | "functions.spawn_agent"))
}

fn is_codex_agent_followup(name: Option<&str>) -> bool {
    matches!(name, Some("followup_task" | "collaboration.followup_task" | "multi_agent.followup_task" | "functions.followup_task"))
}

/// Chamada feita de dentro de um script do Code Mode: `repl_` nas versões antigas do Claude Code, `toolu_cc_` nas de hoje.
pub(crate) fn is_script_call(id: &str) -> bool { id.starts_with("repl_") || id.starts_with("toolu_cc_") }

pub(crate) fn is_agent_call(name: Option<&str>) -> bool { matches!(name, Some("Agent" | "AgentSwarm")) || is_codex_agent_spawn(name) }

/// Página publicada pelo agente: servidor `hangar`, tool `html_render`, separados por `__`, `.` ou `/`, com o
/// `mcp__` do Claude e do Codex opcional. Mesma regra do `packages/core/src/htmlPage.ts`.
pub fn is_page_call(name: Option<&str>) -> bool { hangar_tool(name) == Some("html_render") }

/// Nome da ferramenta do MCP do Hangar sem o servidor (`memory_save` de `mcp__hangar__memory_save`, `hangar.memory_save`
/// ou `hangar/memory_save`); a mesma regra do `is_page_call`. Outra ferramenta, `None`.
pub fn hangar_tool(name: Option<&str>) -> Option<&str> {
    let name = name?;
    let rest = name.strip_prefix("mcp__").unwrap_or(name).strip_prefix("hangar")?;
    rest.strip_prefix("__").or_else(|| rest.strip_prefix('.')).or_else(|| rest.strip_prefix('/')).filter(|tool| !tool.is_empty())
}

/// Um subagente do Hangar aberto nesta conversa: a sessão-filha que não entra na lista (`subagentCalls` do core).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedCall { pub name: String, pub provider: Option<String>, pub model: Option<String>, pub account: Option<String>, pub ts: Option<f64>,
    /// A chamada já voltou: sem linha na lista, o subagente fechou; antes disso, ainda abre.
    pub opened: bool }

/// Os comandos de uma linha de shell, cada um em palavras já sem as aspas (`shellCommands` do core).
fn shell_commands(line: &str) -> Vec<Vec<String>> {
    let line = line.replace("\\\r\n", "").replace("\\\n", "");
    let (mut commands, mut words, mut word, mut quote) = (Vec::new(), Vec::<String>::new(), None::<String>, None::<char>);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(open) = quote {
            if c == open { quote = None; continue; }
            let escaped = if c == '\\' && open == '"' { chars.next_if(|next| matches!(*next, '"' | '\\' | '$' | '`')) } else { None };
            word.get_or_insert_default().push(escaped.unwrap_or(c));
            continue;
        }
        let ends = matches!(c, ';' | '|' | '\n' | '(' | ')') || c == '&' && chars.next_if_eq(&'&').is_some();
        if ends || c.is_whitespace() {
            words.extend(word.take());
            if ends { commands.push(std::mem::take(&mut words)); }
            continue;
        }
        match c {
            '#' if word.is_none() => while chars.next_if(|next| *next != '\n').is_some() {},
            '"' | '\'' => { quote = Some(c); word.get_or_insert_default(); }
            '\\' => word.get_or_insert_default().extend(chars.next()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    commands.push(words);
    commands
}

/// O comando da chamada que pode abrir um subagente pelo `hangar-send`.
fn shell_line(event: &ChatEvent) -> Option<&str> {
    let input = event.tool_input.as_ref()?;
    input.get("command").or_else(|| input.get("cmd")).and_then(Value::as_str).filter(|line| line.contains("--como-subagente") && line.contains("hangar-send"))
}

/// O que vem antes do programa no mesmo comando: variável, palavra do shell e `timeout 900` (`BEFORE_PROGRAM` do core).
fn before_program(word: &str) -> bool {
    let number = word.strip_suffix(['s', 'm', 'h']).unwrap_or(word);
    matches!(word, "do" | "then" | "env" | "nohup" | "timeout") || !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        || word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// O comando foi para o segundo plano: a saída dele chega noutra chamada (`STILL_RUNNING` do core).
fn still_running(answer: &str) -> bool {
    ["running in background with ID", "running with session ID", "session_id"].iter().any(|mark| answer.contains(mark))
}

/// As sessões que a linha manda o `hangar-send` abrir, na ordem, e se cada uma é subagente. Citar o comando não é rodá-lo.
fn shell_requests(line: &str) -> Vec<(bool, LinkedCall)> {
    shell_commands(line).into_iter().filter_map(|command| {
        let words: Vec<String> = command.into_iter().skip_while(|word| before_program(word)).collect();
        if words.first()?.rsplit('/').next() != Some("hangar-send") { return None; }
        let after = |flag: &str| words.iter().position(|word| word == flag).and_then(|at| words.get(at + 1)).map(|value| value.trim())
            .filter(|value| !value.is_empty() && !value.starts_with("--")).map(str::to_owned);
        Some((words.iter().any(|word| word == "--como-subagente"), LinkedCall { name: after("--new")?, provider: after("--provider"), model: after("--model"),
            account: after("--conta").filter(|account| account != "auto"), ts: None, opened: false }))
    }).collect()
}

/// O pedido de abertura, com o nome pedido; `None` para qualquer outra chamada (`subagentAsk` do core).
fn linked_request(event: &ChatEvent) -> Option<LinkedCall> {
    if event.kind != "tool_use" { return None; }
    let input = event.tool_input.as_ref()?;
    let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    if hangar_tool(event.tool_name.as_deref()) == Some("new_session") {
        if input.get("subagent") != Some(&Value::Bool(true)) { return None; }
        return Some(LinkedCall { name: text("nome")?, provider: text("provider"), model: text("model"), account: text("conta").or_else(|| text("codex_account")), ts: event.ts, opened: false });
    }
    shell_requests(shell_line(event)?).into_iter().find(|(subagent, _)| *subagent).map(|(_, call)| LinkedCall { ts: event.ts, ..call })
}

pub(crate) fn is_linked_call(event: &ChatEvent) -> bool { linked_request(event).is_some() }

/// O nome com que a sessão de fato abriu, na resposta da ferramenta: o servidor troca o pedido quando ele já existe.
fn opened_name(result: &str) -> Option<String> {
    let rest = result.split_once("\"name\"")?.1.trim_start().strip_prefix(':')?;
    let name = serde_json::Deserializer::from_str(rest).into_iter::<String>().next()?.ok()?;
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// O nome com que o subagente da linha abriu, na saída do `hangar-send`; sem ele ali, não abriu. O servidor muda o nome:
/// sem o pedido na saída, vale o lugar dele quando todas as sessões da linha abriram.
fn created_name(output: &str, line: &str) -> Option<String> {
    let asked = shell_requests(line);
    let at = asked.iter().position(|(subagent, _)| *subagent)?;
    let created: Vec<&str> = output.split("sessão criada: ").skip(1).filter_map(|rest| rest.lines().next()?.split(" (").next()).map(str::trim).collect();
    created.iter().find(|name| **name == asked[at].1.name).or_else(|| created.get(at).filter(|_| created.len() == asked.len()))
        .filter(|name| !name.is_empty()).map(|name| (*name).to_owned())
}

/// O subagente que a chamada abriu ou está abrindo. A recusada não abre nada: segue como ferramenta que falhou.
pub fn linked_call(events: &[ChatEvent], tool: Tool) -> Option<LinkedCall> {
    let event = events.get(tool.call)?;
    let mut call = linked_request(event)?;
    let Some(result) = tool.result.and_then(|at| events.get(at)) else { return Some(call) };
    if result.is_error == Some(true) { return None; }
    call.opened = true;
    let answer = result.result.as_deref().or(result.text.as_deref()).unwrap_or_default();
    match shell_line(event) {
        Some(line) => match created_name(answer, line) {
            Some(name) => call.name = name,
            None if still_running(answer) => call.opened = false,
            None => return None,
        },
        None => if let Some(name) = opened_name(answer) { call.name = name; },
    }
    Some(call)
}

/// Chamada do Computer Use com etapas próprias.
pub(crate) fn is_computer_call(event: &ChatEvent) -> bool {
    event.kind == "tool_use" && hangar_api::computer_use::is_computer_run(event.tool_name.as_deref(), event.tool_use_id.as_deref())
}

/// Fica fora dos grupos de ferramenta em todo visual: o cartão abre uma conversa ou uma página, ou mostra as etapas do
/// Computer Use, e dentro de um grupo fechado o que ainda roda ficaria escondido.
pub(crate) fn opens_card(events: &[ChatEvent], tool: Tool) -> bool {
    let event = events.get(tool.call);
    let name = event.and_then(|event| event.tool_name.as_deref());
    is_agent_call(name) || is_page_call(name) || event.is_some_and(is_computer_call) || linked_call(events, tool).is_some()
}

// Como no web: as chamadas de tarefa nunca entram no pensamento, nem no "Tudo"; o bloco de tarefas as substitui.
// A página publicada também não: ela existe para ser vista.
fn joins_thinking(mode: ThinkingTools, name: Option<&str>) -> bool {
    match mode {
        ThinkingTools::None => false,
        _ if is_task_call(name) || is_page_call(name) => false,
        ThinkingTools::All => true,
        ThinkingTools::Search => is_search(name),
    }
}

/// Pairs each tool_result with the earliest earlier tool_use still without a result under the
/// same tool_use_id; a result never binds to a call that comes after it.
pub fn pair_results(events: &[ChatEvent]) -> (HashMap<usize, usize>, HashSet<usize>) {
    let mut open: HashMap<&str, std::collections::VecDeque<usize>> = HashMap::new();
    let mut paired = HashMap::new();
    let mut orphans = HashSet::new();
    for (i, event) in events.iter().enumerate() {
        match event.kind.as_str() {
            "tool_use" => if let Some(key) = tool_key(event) { open.entry(key).or_default().push_back(i); },
            "tool_result" => match tool_key(event).and_then(|key| open.get_mut(key)).and_then(|calls| calls.pop_front()) {
                Some(call) => { paired.insert(call, i); }
                None => { orphans.insert(i); }
            },
            _ => {}
        }
    }
    (paired, orphans)
}

/// Evento `thinking` que tem conteúdo visível (descarta blocos vazios ou só com espaços).
pub(crate) fn is_visible_thinking(event: &ChatEvent) -> bool {
    event.kind == "thinking" && event.text.as_deref().is_some_and(|t| !t.trim().is_empty())
}

/// Pelo menos uma parte do grupo é um pensamento visível (não vazio).
pub(crate) fn has_visible_thinking(events: &[ChatEvent], tools: &[Tool]) -> bool {
    tools.iter().any(|t| events.get(t.call).is_some_and(is_visible_thinking))
}

/// `pinned`: chamadas de agente ainda rodando. Saem do meio da conversa (e do grupo) porque o cartão delas fica fixo no fim.
pub fn build(events: &[ChatEvent], view: View, pinned: &HashSet<usize>) -> Vec<Item> {
    build_with_children(events, view, pinned, &HashSet::new())
}

/// Com a cápsula ligada, o pensamento vazio não aparece em estilo nenhum.
fn dropped_thinking(event: &ChatEvent, view: View) -> bool {
    view.thinking_capsule && event.kind == "thinking" && !event.is_progress_update() && !is_visible_thinking(event)
}

/// O que separa dois subagentes em lotes diferentes: qualquer coisa que aparece entre eles.
fn breaks_batch(event: &ChatEvent, hidden: bool, orphan: bool) -> bool {
    match event.kind.as_str() {
        "tool_use" => true,
        "tool_result" => orphan && !tool_key(event).is_some_and(|key| key.starts_with("task:")),
        _ => !hidden,
    }
}

/// O lote de cada subagente: a chamada e a primeira do lote dela. `open` leva se o lote é de subagentes do Hangar, que têm
/// linha própria e não se misturam com os do agente.
#[derive(Default)]
struct AgentBatches { first: HashMap<usize, usize>, open: Option<(usize, bool)> }

impl AgentBatches {
    fn push(&mut self, i: usize, event: &ChatEvent, hidden: bool, orphan: bool) {
        let agent = event.kind == "tool_use" && is_agent_call(event.tool_name.as_deref());
        let linked = !agent && is_linked_call(event);
        if agent || linked {
            let first = self.open.filter(|(_, kind)| *kind == linked).map_or(i, |(first, _)| first);
            self.open = Some((first, linked));
            self.first.insert(i, first);
        } else if breaks_batch(event, hidden, orphan) { self.open = None; }
    }

    /// Os lotes com alguém rodando: esperam inteiros fora da conversa, para o grupo não aparecer em dois lugares.
    fn held(&self, pinned: &HashSet<usize>) -> HashSet<usize> { pinned.iter().filter_map(|call| self.first.get(call).copied()).collect() }

    fn is_held(&self, call: usize, held: &HashSet<usize>) -> bool { self.first.get(&call).is_some_and(|first| held.contains(first)) }

    /// Põe o subagente no item do lote que ele continua; `false` quando ele abre um item próprio.
    fn join(&self, last: Option<&mut Item>, tool: Tool, events: &[ChatEvent]) -> bool {
        let Some(&first) = self.first.get(&tool.call).filter(|first| **first != tool.call) else { return false };
        // A abertura recusada volta a ser ferramenta comum: ninguém se junta a ela.
        let same = |other: &Tool| self.first.get(&other.call) == Some(&first) && opens_card(events, *other);
        match last {
            Some(Item::Agents { tools, .. }) if tools.first().is_some_and(same) => {
                if tools.iter().all(|other| events[other.call].id != events[tool.call].id) { tools.push(tool); }
                true
            }
            Some(item) => {
                let Item::Tool(other) = item else { return false };
                let other = *other;
                if !same(&other) { return false; }
                if events[other.call].id == events[tool.call].id { return true; }
                *item = Item::Agents { id: format!("a-{}", events[other.call].id), tools: vec![other, tool] };
                true
            }
            None => false,
        }
    }
}

/// Variante de `build` que também oculta recados diretos sem etiqueta (`[de: <filha>] ...`) de filhas conhecidas.
pub fn build_with_children(events: &[ChatEvent], view: View, pinned: &HashSet<usize>, known_children: &HashSet<String>) -> Vec<Item> {
    let (paired, orphans) = pair_results(events);
    let turn = if view.filter_child_chatter { mid_turn::MidTurn::of(events, known_children) } else { Default::default() };
    let hidden: Vec<bool> = events.iter().enumerate().map(|(i, event)| hidden_message(event, view, known_children) || turn.holds(i, false)).collect();
    let mut batches = AgentBatches::default();
    for (i, event) in events.iter().enumerate() { batches.push(i, event, hidden[i] || dropped_thinking(event, view), orphans.contains(&i)); }
    let held = batches.held(pinned);
    let mut items = Vec::new();
    let mut run: Vec<Tool> = Vec::new();
    let mut thinking: Vec<usize> = Vec::new();
    // Posição e id do bloco de tarefas: onde estava a última chamada de tarefa, com o id da primeira.
    let mut tasks: Option<(usize, String)> = None;
    let merge = view.merge_thinking || view.thinking_capsule;
    let flush_run = |run: &mut Vec<Tool>, items: &mut Vec<Item>| {
        let has_thinking = view.thinking_capsule && has_visible_thinking(events, run);
        if run.len() >= GROUP_MIN || (view.merge_thinking || view.every_run_groups || has_thinking) && !run.is_empty() {
            let id = format!("g-{}", events[run[0].call].id);
            items.push(Item::Group { id, tools: std::mem::take(run) });
        } else { items.extend(run.drain(..).map(Item::Tool)); }
    };
    let flush_thinking = |thinking: &mut Vec<usize>, items: &mut Vec<Item>| {
        if let Some(&first) = thinking.first() {
            items.push(Item::Thinking { id: format!("p-{}", events[first].id), parts: std::mem::take(thinking) });
        }
    };
    for (i, event) in events.iter().enumerate() {
        if pinned.contains(&i) || batches.is_held(i, &held) { continue; }
        match event.kind.as_str() {
            "tool_result" if !orphans.contains(&i) => continue,
            // Sinal sintético de fim de tarefa em segundo plano: não é saída de ferramenta.
            "tool_result" if tool_key(event).is_some_and(|key| key.starts_with("task:")) => continue,
            // Na Árvore ou com a cápsula de turno ligada, o raciocínio entra no grupo junto das chamadas.
            // Com cápsula ligada, pensamento vazio (ex.: bloco redacted) é descartado em todos os estilos.
            "thinking" if event.is_progress_update() => {}
            "thinking" if merge => {
                if is_visible_thinking(event) || (view.merge_thinking && !view.thinking_capsule) {
                    run.push(Tool { call: i, result: None });
                }
                continue;
            }
            "thinking" => { flush_run(&mut run, &mut items); thinking.push(i); continue; }
            "tool_use" if view.tasks && is_task_call(event.tool_name.as_deref()) => {
                flush_thinking(&mut thinking, &mut items);
                flush_run(&mut run, &mut items);
                let id = tasks.take().map_or_else(|| format!("tasks-{}", event.id), |(_, id)| id);
                tasks = Some((items.len(), id));
                continue;
            }
            "tool_use" if !thinking.is_empty() && joins_thinking(view.thinking, event.tool_name.as_deref()) && !is_linked_call(event) && !is_computer_call(event) => { thinking.push(i); continue; }
            _ => {}
        }
        // O que não aparece também não parte o grupo: sem isto, chamadas vizinhas na tela viravam uma linha cada.
        if hidden[i] { continue; }
        flush_thinking(&mut thinking, &mut items);
        if event.kind == "tool_use" {
            let tool = Tool { call: i, result: paired.get(&i).copied() };
            if opens_card(events, tool) {
                flush_run(&mut run, &mut items);
                if !batches.join(items.last_mut(), tool, events) { items.push(Item::Tool(tool)); }
            } else { run.push(tool); }
            continue;
        }
        flush_run(&mut run, &mut items);
        items.push(if event.kind == "tool_result" { Item::Orphan(i) } else { Item::Event(i) });
    }
    flush_run(&mut run, &mut items);
    flush_thinking(&mut thinking, &mut items);
    if let Some((at, id)) = tasks {
        let tasks = fold_tasks(events, &paired);
        if !tasks.is_empty() {
            let slot = if has_open_tasks(&tasks) { active_tasks_slot(items.len()) } else { at };
            items.insert(slot, Item::Tasks { id, tasks });
        }
    }
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.id(events)));
    items
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus { Pending, InProgress, Completed, Skipped, Failed }

/// Ainda há ao menos um passo em aberto (nem concluído nem pulado): a lista continua acompanhando o fim da conversa.
pub fn has_open_tasks(tasks: &[Task]) -> bool {
    tasks.iter().any(|t| !matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped))
}

/// Posição da lista de tarefas enquanto há passos abertos: sempre no fim absoluto da conversa, abaixo das
/// mensagens, pensamentos e ações, para ficar colada acima do "Trabalhando" e nunca ser ultrapassada.
pub(crate) fn active_tasks_slot(len: usize) -> usize { len }

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    /// Identidade estável do passo: o número do "Task #N", ou o id da chamada enquanto o resultado não chegou.
    /// A posição na lista muda quando uma tarefa sai; esta chave não.
    pub key: String,
    pub subject: String, pub description: String, pub active_form: String, pub status: TaskStatus,
}

/// A lista de tarefas do agente, dobrando os TaskCreate/TaskUpdate na ordem. O id nasce no resultado
/// do create ("Task #2 created successfully"); update de id desconhecido é de outra sessão e fica de fora.
pub fn fold_tasks(events: &[ChatEvent], paired: &HashMap<usize, usize>) -> Vec<Task> {
    // `true` quando a chave é o número da tarefa: só essas recebem TaskUpdate.
    let mut order: Vec<(bool, Task)> = Vec::new();
    for (i, event) in events.iter().enumerate().filter(|(_, e)| e.kind == "tool_use") {
        let text = |key: &str| event.tool_input.as_ref().and_then(|v| v.get(key)).and_then(Value::as_str).unwrap_or("").to_owned();
        match event.tool_name.as_deref() {
            Some("TaskCreate") => {
                let result = paired.get(&i).and_then(|&r| events[r].result.as_deref()).unwrap_or("");
                let id = created_task_id(result);
                let known = !id.is_empty();
                let key = if known { id } else { format!("call:{}", event.id) };
                order.push((known, Task { key, subject: text("subject"), description: text("description"), active_form: text("activeForm"), status: TaskStatus::Pending }));
            }
            Some("TaskUpdate") => {
                let id = text("taskId");
                let Some(at) = order.iter().position(|(known, task)| *known && task.key == id) else { continue };
                let status = text("status");
                if status == "deleted" { order.remove(at); continue; }
                let task = &mut order[at].1;
                match status.as_str() {
                    "pending" => task.status = TaskStatus::Pending,
                    "in_progress" => task.status = TaskStatus::InProgress,
                    "completed" => task.status = TaskStatus::Completed,
                    "skipped" => task.status = TaskStatus::Skipped,
                    "failed" => task.status = TaskStatus::Failed,
                    _ => {}
                }
                for (key, field) in [("subject", &mut task.subject), ("description", &mut task.description), ("activeForm", &mut task.active_form)] {
                    let value = text(key);
                    if !value.is_empty() { *field = value; }
                }
            }
            Some("TodoWrite") => {
                let Some(items) = whole_list(event.tool_input.as_ref(), "todos", "content") else { continue };
                order = items.into_iter().filter(|(_, deleted)| !deleted).enumerate().map(|(idx, (item, _))| {
                    (false, Task {
                        key: format!("todo:{idx}"),
                        subject: item.title,
                        description: String::new(),
                        active_form: item.active_form.unwrap_or_default(),
                        status: item.status,
                    })
                }).collect();
            }
            _ => {}
        }
    }
    order.into_iter().map(|(_, task)| task).collect()
}

/// Subagente lançado por Agent/AgentSwarm. `call` é o índice do tool_use nos eventos.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentRun {
    pub call: usize, pub id: String, pub description: String,
    pub subagent_type: Option<String>, pub model: Option<String>, pub prompt: Option<String>, pub running: bool,
    /// `prompt_key` do prompt, feito uma vez: a Atividade casa Agents e subagentes pelo prompt várias vezes por quadro.
    pub prompt_key: Option<String>,
    /// Rodando, mas parado esperando o próprio trabalho de fundo (`task:waiting:<id>`).
    pub waiting: bool,
    /// O `agentId` que o resultado do Agent traz: o nome do arquivo do subagente no disco.
    pub agent_id: Option<String>,
    pub agent_path: Option<String>,
    pub started_at: Option<f64>,
    pub finished_at: Option<f64>,
    /// Lançado com `run_in_background: true`: só esse o TaskStop do Claude Code para.
    pub background: bool,
}

fn codex_agent_identity(text: &str) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(text) else { return (None, None) };
    let id = value.get("agent_id").and_then(Value::as_str);
    let path = value.get("task_name").or_else(|| value.get("agent_path")).and_then(Value::as_str)
        .or_else(|| id.filter(|id| id.starts_with('/')));
    (id.filter(|id| !id.starts_with('/')).map(str::to_owned), path.map(str::to_owned))
}

fn agent_run(event: &ChatEvent, call: usize, id: &str) -> AgentRun {
    let text = |key: &str| event.tool_input.as_ref().and_then(|v| v.get(key)).and_then(Value::as_str).map(str::to_owned);
    let codex = is_codex_agent_spawn(event.tool_name.as_deref());
    let desc = if codex { text("task_name").or_else(|| text("description")).or_else(|| text("agent_type")) }
        else { text("description").or_else(|| text("subagent_type")) }
        .unwrap_or_else(|| crate::i18n::tr_web("atividade_agente", &HashMap::new()).unwrap_or_else(|| "Agente".into()));
    let items = event.tool_input.as_ref().and_then(|v| v.get("items")).and_then(Value::as_array).map_or(0, Vec::len);
    let description = if items > 0 {
        let params = HashMap::from([("desc".to_owned(), desc.clone()), ("n".to_owned(), items.to_string())]);
        crate::i18n::tr_web("atividade_swarm_itens", &params).unwrap_or(desc)
    } else { desc };
    let prompt = text(if codex { "message" } else { "prompt" })
        .filter(|prompt| !codex || !prompt.starts_with("gAAAA"));
    let key = prompt.as_deref().map(prompt_key);
    AgentRun { call, id: id.to_owned(), description, subagent_type: text(if codex { "agent_type" } else { "subagent_type" }),
        model: text("model"), prompt, prompt_key: key, running: false, waiting: false, agent_id: None, agent_path: None, started_at: event.ts, finished_at: None,
        background: event.tool_input.as_ref().and_then(|v| v.get("run_in_background")).and_then(Value::as_bool) == Some(true) }
}

/// Prompt sem diferença de espaços e de caixa, para casar o Agent com o registro do subagente no disco.
pub fn prompt_key(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }

impl AgentRun {
    pub fn elapsed(&self, now: f64) -> Option<std::time::Duration> {
        let start = self.started_at.filter(|at| at.is_finite() && *at > 0.)?;
        let end = if self.running { now } else { self.finished_at? };
        if !end.is_finite() { return None; }
        std::time::Duration::try_from_secs_f64((end - start).max(0.)).ok()
    }
}

/// Bash com `run_in_background: true`: o comando cru e o rótulo sem o encanamento.
#[derive(Clone, Debug, PartialEq)]
/// `task_id`: o id de fundo que o resultado devolve ("Command running in background with ID:"), o que a parada pede.
pub struct ShellRun { pub id: String, pub command: String, pub label: String, pub description: Option<String>, pub ts: Option<f64>, pub running: bool,
    pub task_id: Option<String> }

/// Tarefa da aba Atividade: TaskCreate/TaskUpdate/TaskStop pelo número sequencial, ou a lista inteira do último
/// TodoWrite/`update_plan`, como o fold do web (não o da lista de tarefas da conversa, que lê o id no resultado).
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityTask { pub title: String, pub active_form: Option<String>, pub status: TaskStatus }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity { pub agents: Vec<AgentRun>, pub shells: Vec<ShellRun>, pub tasks: Vec<ActivityTask> }

impl Activity {
    pub fn running_agents(&self) -> impl Iterator<Item = &AgentRun> { self.agents.iter().filter(|a| a.running) }
    pub fn running_shells(&self) -> impl Iterator<Item = &ShellRun> { self.shells.iter().filter(|s| s.running) }
    /// O número do botão Atividade: tarefas em andamento, agentes e shells rodando.
    pub fn badge(&self) -> usize {
        self.tasks.iter().filter(|t| t.status == TaskStatus::InProgress).count() + self.running_agents().count() + self.running_shells().count()
    }
}

/// `pending` para o que não for um dos estados conhecidos; `None` é a tarefa apagada.
fn task_status(value: Option<&Value>) -> Option<TaskStatus> {
    match value.and_then(Value::as_str) {
        Some("in_progress") => Some(TaskStatus::InProgress),
        Some("completed") => Some(TaskStatus::Completed),
        Some("skipped") => Some(TaskStatus::Skipped),
        Some("failed") => Some(TaskStatus::Failed),
        Some("deleted") => None,
        _ => Some(TaskStatus::Pending),
    }
}

/// O `String(x ?? y ?? '')` do web para ids que chegam como texto ou número.
fn loose_id(input: Option<&Map<String, Value>>, keys: &[&str]) -> String {
    let value = keys.iter().find_map(|key| input.and_then(|v| v.get(*key)).filter(|v| !v.is_null()));
    match value { Some(Value::String(s)) => s.clone(), Some(other) => other.to_string(), None => String::new() }
}

/// Lista inteira de um TodoWrite (`todos[].content`) ou `update_plan` (`plan[].step`); `None` quando o campo não é lista.
fn whole_list(input: Option<&Map<String, Value>>, list: &str, title: &str) -> Option<Vec<(ActivityTask, bool)>> {
    let raw = input.and_then(|v| v.get(list))?;
    let parsed = raw.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
    let items = parsed.as_ref().unwrap_or(raw).as_array()?;
    Some(items.iter().filter_map(|item| {
        let title = item.get(title)?.as_str()?.to_owned();
        let status = task_status(item.get("status"));
        let active_form = item.get("activeForm").and_then(Value::as_str).map(str::to_owned);
        Some((ActivityTask { title, active_form, status: status.unwrap_or(TaskStatus::Pending) }, status.is_none()))
    }).collect())
}

/// Se o SendMessage acorda `key` (agentId ou "teammate:<nome>"): pelo id, pelo nome ou por `*`. Pedido de
/// encerramento não abre rodada, porque nenhum aviso de ocioso viria fechá-la. Para o agentId, só o resultado do
/// SendMessage sem erro confirma a retomada (`fold_activity`).
fn wakes(input: Option<&serde_json::Map<String, Value>>, key: &str) -> bool {
    let shutdown = input.and_then(|v| v.get("message")).and_then(|m| m.get("type")).and_then(Value::as_str)
        .is_some_and(|t| t.starts_with("shutdown"));
    let to = input.and_then(|v| v.get("to").or_else(|| v.get("recipient"))).and_then(Value::as_str).unwrap_or("");
    // Agente de fundo comum é retomado pelo SendMessage endereçado ao agentId dele.
    !shutdown && (to == key || key.strip_prefix("teammate:").is_some_and(|name| to == "*" || name == to))
}

fn record_completion<K: Eq + std::hash::Hash>(map: &mut HashMap<K, Option<f64>>, key: K, at: Option<f64>) -> bool {
    use std::collections::hash_map::Entry;
    match map.entry(key) {
        Entry::Vacant(entry) => { entry.insert(at); true }
        Entry::Occupied(mut entry) if entry.get().is_none() && at.is_some() => { entry.insert(at); true }
        Entry::Occupied(_) => false,
    }
}

/// Agentes e shells de fundo, dobrados dos eventos como o `createActivityFolder` do web. Refeito a cada troca do
/// conjunto de eventos, então `/clear` e histórico novo não carregam nada do anterior.
pub fn fold_activity(events: &[ChatEvent]) -> Activity {
    let mut resulted: HashMap<&str, Option<f64>> = HashMap::new();
    // Id do trabalho em segundo plano (agentId, id do shell) -> tool_use_id do lançamento.
    let mut background: HashMap<String, &str> = HashMap::new();
    // Fim que chegou antes do lançamento: o par fecha quando ele aparecer.
    let mut finished_early: HashMap<String, Option<f64>> = HashMap::new();
    // Bash de fundo esperando a resposta de lançamento; outro resultado com a mesma frase não conta.
    let mut shell_pending: HashSet<&str> = HashSet::new();
    // Colega de equipe -> hora do último SendMessage para ele; aviso de ocioso anterior chegou atrasado.
    let mut woken: HashMap<String, f64> = HashMap::new();
    // SendMessage a um agentId esperando o resultado: tool_use_id -> (agentId, hora do envio). Recusado não retoma.
    let mut resume_pending: HashMap<&str, Vec<(String, Option<f64>)>> = HashMap::new();
    // agentId parado esperando o próprio trabalho de fundo; sai no fim ou na retomada.
    let mut waiting: HashSet<String> = HashSet::new();
    let mut agent_calls: HashSet<&str> = HashSet::new();
    // Agent/AgentSwarm sem tool_result ainda: em primeiro plano bloqueia o pai; se o pai seguiu ou foi interrompido, acabou.
    let mut foreground_pending: HashSet<&str> = HashSet::new();
    let mut codex_calls: HashSet<&str> = HashSet::new();
    let mut agent_ids: HashMap<&str, &str> = HashMap::new();
    let mut agent_descs: HashMap<&str, String> = HashMap::new();
    let mut agents = Vec::new();
    // Início do último script do Code Mode: as chamadas de dentro dele só são gravadas quando ele termina.
    let mut script_start: Option<f64> = None;
    let mut shells: Vec<ShellRun> = Vec::new();
    // Tarefas pelo número sequencial do TaskCreate; o `bool` marca a apagada. A lista do último TodoWrite vence.
    let mut created: Vec<(ActivityTask, bool)> = Vec::new();
    let mut whole: Option<Vec<(ActivityTask, bool)>> = None;
    fn finish<'a>(id: String, at: Option<f64>, background: &HashMap<String, &'a str>, resulted: &mut HashMap<&'a str, Option<f64>>, early: &mut HashMap<String, Option<f64>>) {
        match background.get(&id) { Some(&call) => { record_completion(resulted, call, at); } None => { record_completion(early, id, at); } }
    }
    for (i, event) in events.iter().enumerate() {
        let clears_foreground = matches!(event.kind.as_str(), "assistant_msg" | "thinking")
            || (event.kind == "notice" && matches!(event.text.as_deref(), Some("interrupted" | "turn_aborted")))
            || (event.reached_agent()
                && !event.text.as_deref().is_some_and(|t| t.contains("<task-notification>")));
        if clears_foreground && !foreground_pending.is_empty() {
            for call in foreground_pending.drain() { record_completion(&mut resulted, call, event.ts); }
        }
        match event.kind.as_str() {
            "tool_result" => {
                let Some(id) = tool_key(event) else { continue };
                foreground_pending.remove(id);
                if let Some(keys) = resume_pending.remove(id) {
                    if event.is_error != Some(true) {
                        for (key, at) in keys {
                            if let Some(&call) = background.get(&key) { resulted.remove(call); }
                            waiting.remove(&key);
                            if let Some(at) = at { woken.insert(key, at); }
                        }
                    }
                    continue;
                }
                // Parada pelo usuário: o aviso do Claude Code traz só a descrição, sem task-id. Cada citação fecha o
                // lançamento aberto mais antigo com ela; dois com a mesma descrição não saem juntos.
                if let Some(stopped) = id.strip_prefix("task:stopped:") {
                    let open = agents.iter().map(|a: &AgentRun| a.id.as_str()).find(|call| agent_descs.get(call).is_some_and(|d| d == stopped)
                        && background.values().any(|c| c == call) && !resulted.contains_key(call));
                    if let Some(call) = open.and_then(|call| agent_descs.get_key_value(call).map(|(k, _)| *k)) {
                        record_completion(&mut resulted, call, event.ts);
                    }
                    continue;
                }
                if let Some(task) = id.strip_prefix("task:waiting:") {
                    if !matches!((woken.get(task), event.ts), (Some(&since), Some(at)) if at < since) { waiting.insert(task.to_owned()); }
                    continue;
                }
                if let Some(task) = id.strip_prefix("task:") {
                    if matches!((woken.get(task), event.ts), (Some(&since), Some(at)) if at < since) { continue; }
                    waiting.remove(task);
                    finish(task.to_owned(), event.ts, &background, &mut resulted, &mut finished_early);
                    continue;
                }
                let text = event.result.as_deref().unwrap_or("");
                if codex_calls.contains(id) && event.is_error != Some(true) {
                    let (agent_id, agent_path) = codex_agent_identity(text);
                    let key = agent_id.as_ref().or(agent_path.as_ref()).cloned();
                    if let Some(agent) = agents.iter_mut().find(|agent| agent.id == id) {
                        agent.agent_id = agent_id;
                        agent.agent_path = agent_path;
                    }
                    if let Some(key) = key {
                        if let Some(at) = finished_early.remove(&key) { record_completion(&mut resulted, id, at); }
                        background.insert(key, id);
                    } else {
                        record_completion(&mut resulted, id, event.ts);
                    }
                    continue;
                }
                // Só o resultado de um Agent é lido: a conta é refeita a cada evento e as saídas de ferramenta são grandes.
                if agent_calls.contains(id) {
                    // O campo estruturado vence o texto, que muda entre versões do Claude Code.
                    let text_launch = text.to_lowercase().contains("async agent launched");
                    let launched = event.bg_agent_id.as_deref().or_else(|| if text_launch { word_after(text, "agentId:") } else { None });
                    if let Some(agent) = shown_agent_id(launched, text) { agent_ids.insert(id, agent); }
                    if text_launch || launched.is_some() {
                        if let Some(agent) = launched {
                            if let Some(at) = finished_early.remove(agent) { record_completion(&mut resulted, id, at); }
                            background.insert(agent.to_owned(), id);
                        }
                        continue;
                    }
                }
                if shell_pending.remove(id) {
                    if let Some(shell) = word_after(text, "Command running in background with ID:") {
                        if let Some(at) = finished_early.remove(shell) { record_completion(&mut resulted, id, at); }
                        if let Some(run) = shells.iter_mut().find(|s| s.id == id) { run.task_id = Some(shell.to_owned()); }
                        background.insert(shell.to_owned(), id);
                        continue;
                    }
                    // Pediu fundo e não foi: este resultado já é o final.
                }
                record_completion(&mut resulted, id, event.ts);
            }
            "user_msg" => {
                let text = event.text.as_deref().unwrap_or("");
                if let Some(notice) = crate::cards::codex_subagent(text) {
                    if matches!(notice.status.as_str(), "completed" | "errored" | "failed" | "shutdown" | "not_found") {
                        finish(notice.agent_path, event.ts, &background, &mut resulted, &mut finished_early);
                    }
                    continue;
                }
                if !text.contains("<task-notification>") { continue; }
                if interim_notification(text) { continue; }
                let Some(task) = text.split_once("<task-id>").and_then(|(_, rest)| rest.split_once("</task-id>")).map(|(id, _)| id.trim()) else { continue };
                waiting.remove(task);
                finish(task.to_owned(), event.ts, &background, &mut resulted, &mut finished_early);
            }
            "tool_use" => {
                let input = event.tool_input.as_ref();
                let text = |key: &str| input.and_then(|v| v.get(key)).and_then(Value::as_str).map(str::to_owned);
                if is_codex_agent_followup(event.tool_name.as_deref()) {
                    if let Some(target) = text("target").or_else(|| text("agent_id"))
                        && background.contains_key(&target) && let Some(send) = tool_key(event) {
                        resume_pending.entry(send).or_default().push((target, event.ts));
                    }
                    continue;
                }
                // Tarefas não dependem do id da chamada.
                match event.tool_name.as_deref() {
                    Some("TodoWrite") => { if let Some(list) = whole_list(input, "todos", "content") { whole = Some(list); } continue; }
                    Some("update_plan") => { if let Some(list) = whole_list(input, "plan", "step") { whole = Some(list); } continue; }
                    // Colega de equipe trabalha em rodadas: a mensagem reabre o que o aviso de ocioso fechou.
                    Some("SendMessage") => {
                        for (key, &call) in &background {
                            if !wakes(input, key) { continue; }
                            if !key.starts_with("teammate:") {
                                if let Some(send) = tool_key(event) { resume_pending.entry(send).or_default().push((key.clone(), event.ts)); }
                                continue;
                            }
                            resulted.remove(call);
                            waiting.remove(key);
                            if let Some(at) = event.ts { woken.insert(key.clone(), at); }
                        }
                        continue;
                    }
                    Some("TaskCreate") => {
                        let title = text("subject").or_else(|| text("content"))
                            .unwrap_or_else(|| crate::i18n::tr_web("atividade_tarefa_fallback", &HashMap::new()).unwrap_or_else(|| "Tarefa".into()));
                        created.push((ActivityTask { title, active_form: text("activeForm"), status: TaskStatus::Pending }, false));
                        continue;
                    }
                    Some(name @ ("TaskUpdate" | "TaskStop")) => {
                        let keys: &[&str] = if name == "TaskStop" { &["task_id", "taskId", "id"] } else { &["taskId", "id"] };
                        let id = loose_id(input, keys);
                        if let Some(task) = created.iter_mut().enumerate().find(|(k, _)| (k + 1).to_string() == id).map(|(_, t)| t) {
                            match (name, task_status(input.and_then(|v| v.get("status")))) {
                                ("TaskStop", _) | (_, None) => task.1 = true,
                                (_, Some(status)) => (task.0.status, task.1) = (status, false),
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
                let Some(id) = tool_key(event) else { continue };
                match event.tool_name.as_deref() {
                    Some("REPL") => { script_start = event.ts; }
                    name if is_agent_call(name) => {
                        agent_calls.insert(id);
                        if is_codex_agent_spawn(name) { codex_calls.insert(id); } else { foreground_pending.insert(id); }
                        if let Some(raw) = text("description") { agent_descs.insert(id, raw); }
                        let mut run = agent_run(event, i, id);
                        // Lançado de dentro de um script: a linha tem a hora do fim do script, e o começo de verdade é
                        // o do script.
                        if is_script_call(id) && script_start.is_some() { run.started_at = script_start; }
                        agents.push(run);
                    }
                    Some("Bash") if input.and_then(|v| v.get("run_in_background")).and_then(Value::as_bool) == Some(true) => {
                        shell_pending.insert(id);
                        let command = text("command").unwrap_or_default();
                        shells.push(ShellRun { id: id.to_owned(), label: command_label(&command), command,
                            description: text("description"), ts: event.ts, running: false, task_id: None });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let waiting_calls: HashSet<&str> = waiting.iter().filter_map(|id| background.get(id).copied()).collect();
    for agent in &mut agents {
        agent.running = !resulted.contains_key(agent.id.as_str());
        agent.waiting = agent.running && waiting_calls.contains(agent.id.as_str());
        agent.finished_at = resulted.get(agent.id.as_str()).copied().flatten();
        if let Some(id) = agent_ids.get(agent.id.as_str()) { agent.agent_id = Some((*id).to_owned()); }
    }
    for shell in &mut shells { shell.running = !resulted.contains_key(shell.id.as_str()); }
    agents.sort_by_key(|a| !a.running);
    shells.sort_by_key(|s| !s.running);
    let tasks = whole.unwrap_or(created).into_iter().filter(|(_, deleted)| !deleted).map(|(task, _)| task).collect();
    Activity { agents, shells, tasks }
}

/// Id do subagente que o painel casa com o transcript dele. O do colega de equipe ("teammate:<nome>")
/// só serve pra fechar o par; o id de verdade vem no texto do spawn.
fn shown_agent_id<'a>(launched: Option<&'a str>, text: &'a str) -> Option<&'a str> {
    match launched {
        Some(a) if a.starts_with("teammate:") => word_after(text, "agent_id:"),
        _ => launched.or_else(|| word_after(text, "agentId:")),
    }
}

/// A palavra `[A-Za-z0-9_-]+` logo depois do marcador (espaços no meio à vontade).
fn word_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = text[text.find(marker)? + marker.len()..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// O comando sem o encanamento que não diz o que ele faz: o `cd … &&` da frente, as redireções e o `| tail -N` do fim.
/// É poda, não interpretação; comando que era só encanamento volta cru.
pub fn command_label(command: &str) -> String {
    let mut s = command.to_owned();
    // cd <caminho> && no começo.
    let head = s.trim_start();
    if let Some(after) = head.strip_prefix("cd").filter(|rest| rest.starts_with(char::is_whitespace)) {
        let after = after.trim_start();
        let path_end = match after.chars().next() {
            Some(q @ ('"' | '\'')) => after[1..].find(q).map(|at| at + 2),
            // O `\S+` do web recua até um `&&` colado (`cd /a&&make`) quando não há `&&` depois do espaço.
            Some(_) => {
                let word = after.find(char::is_whitespace).unwrap_or(after.len());
                if after[word..].trim_start().starts_with("&&") { Some(word) } else { after[..word].rfind("&&").filter(|&at| at > 0) }
            }
            None => None,
        };
        if let Some(rest) = path_end.map(|end| after[end..].trim_start()).and_then(|rest| rest.strip_prefix("&&")) {
            s = format!(" {}", rest.trim_start());
        }
    }
    // >/dev/null, 2>&1, 2>/dev/null em qualquer lugar.
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(at) = rest.find('>') {
        let after = rest[at + 1..].trim_start();
        let target = if after.starts_with('&') && after[1..].starts_with(|c: char| c.is_ascii_digit()) { Some(2) }
            else if after.starts_with("/dev/null") { Some("/dev/null".len()) } else { None };
        let Some(len) = target else { out.push_str(&rest[..=at]); rest = &rest[at + 1..]; continue };
        let mut start = at;
        if rest[..start].ends_with(|c: char| c.is_ascii_digit()) { start -= 1; }
        out.push_str(rest[..start].trim_end());
        out.push(' ');
        rest = &after[len..];
    }
    out.push_str(rest);
    // | tail -N / | head -N no fim.
    let trimmed = out.trim_end();
    if let Some(pipe) = trimmed.rfind('|') {
        let tail = trimmed[pipe + 1..].trim_start();
        let tool = tail.strip_prefix("tail").or_else(|| tail.strip_prefix("head")).filter(|r| r.starts_with(char::is_whitespace));
        let flag = tool.map(str::trim_start).and_then(|r| r.strip_prefix('-'));
        if let Some(flag) = flag {
            let word = flag.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(flag.len());
            let left = flag[word..].trim_start().trim_start_matches(|c: char| c.is_ascii_digit()).trim();
            if word > 0 && left.is_empty() { out.truncate(pipe); }
        }
    }
    let label = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if label.is_empty() { command.trim().to_owned() } else { label }
}

/// O número depois de "Task #" (com espaço à vontade e sem caixa), como a regra do web; outro "#" do texto não conta.
fn created_task_id(result: &str) -> String {
    result.match_indices('#').find_map(|(at, _)| {
        let before = result[..at].trim_end();
        let word = before.get(before.len().saturating_sub(4)..)?;
        let digits: String = result[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        (word.eq_ignore_ascii_case("task") && before.len() < result[..at].len() && !digits.is_empty()).then_some(digits)
    }).unwrap_or_default()
}

/// Família da chamada no modo Chips: dá o verbo da linha e a contagem do título do grupo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family { Read, Search, Edit, Create, Run, Other }

pub fn family(name: Option<&str>) -> Family {
    match name.unwrap_or("") {
        "Read" | "NotebookRead" => Family::Read,
        // Mesma lista do `is_search`, mais Grep e Glob: o carregador de ferramentas é busca também aqui.
        "Grep" | "Glob" | "WebSearch" | "WebFetch" | "ToolSearch" => Family::Search,
        "Edit" | "MultiEdit" | "NotebookEdit" => Family::Edit,
        "Write" => Family::Create,
        "Bash" | "PowerShell" | "exec" | "exec_command" | "REPL" => Family::Run,
        _ => Family::Other,
    }
}

/// Contagem por família na ordem do título do grupo ("Leu 2 arquivos · fez 1 busca · …"). O título nasce
/// sempre daqui: o `description` do Bash não o substitui.
pub fn family_counts(events: &[ChatEvent], tools: &[Tool]) -> Vec<(Family, usize)> {
    const ORDER: [Family; 6] = [Family::Read, Family::Search, Family::Edit, Family::Create, Family::Run, Family::Other];
    ORDER.iter().map(|&f| (f, tools.iter().filter(|t| family(events[t.call].tool_name.as_deref()) == f).count()))
        .filter(|&(_, n)| n > 0).collect()
}

/// `mcp__hangar-computer-control__objetivo` vira "computer-control · objetivo"; o resto fica como veio.
pub fn tool_display_name(name: &str) -> String {
    match mcp_parts(name) {
        Some((server, tool)) => format!("{} · {tool}", server.trim_start_matches("hangar-")),
        None => name.to_owned(),
    }
}

/// `mcp__<servidor>__<ferramenta>`: o servidor como está no nome e a ferramenta, que pode ter `__` no meio.
pub fn mcp_parts(name: &str) -> Option<(&str, &str)> { name.strip_prefix("mcp__")?.split_once("__") }

const SUMMARY_MAX: usize = 96;

pub fn one_line(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max { return line; }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

pub fn summarize_input(name: Option<&str>, input: Option<&Map<String, Value>>) -> String {
    let Some(map) = input else { return String::new(); };
    let text = |key: &str| match map.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(Value::Array(list)) => list.iter().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))
            .collect::<Vec<_>>().join(", "),
        Some(other) => other.to_string(),
    };
    let first = |keys: &[&str]| keys.iter().map(|k| text(k)).find(|v| !v.is_empty()).unwrap_or_default();
    if is_codex_agent_spawn(name) {
        let label = ["task_name", "description", "agent_type"].iter().filter_map(|key| map.get(*key).and_then(Value::as_str))
            .find(|value| !value.trim().is_empty() && !value.starts_with("gAAAA")).unwrap_or_default();
        return one_line(label, SUMMARY_MAX);
    }
    let found = match name.unwrap_or("") {
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => first(&["file_path", "path", "notebook_path"]),
        "Bash" | "BashOutput" | "PowerShell" => first(&["command"]),
        // Script do Code Mode: a descrição; sem ela, a primeira linha do código.
        "REPL" => match text("description") {
            d if d.is_empty() => text("code").lines().next().unwrap_or_default().to_owned(),
            d => d,
        },
        "exec" | "exec_command" | "write_stdin" => first(&["command", "cmd", "code"]),
        "Grep" | "Glob" => {
            let pattern = text("pattern");
            let path = text("path");
            if pattern.is_empty() { String::new() } else if path.is_empty() { format!("\"{pattern}\"") } else { format!("\"{pattern}\" {path}") }
        }
        "WebSearch" => first(&["query", "queries"]),
        "WebFetch" => first(&["url", "urls"]),
        "update_plan" => map.get("plan").and_then(Value::as_array).and_then(|plan| {
            plan.iter().find(|step| step.get("status").and_then(Value::as_str) == Some("in_progress")).or(plan.first())
        }).and_then(|step| step.get("step")).and_then(Value::as_str).unwrap_or_default().to_owned(),
        _ => String::new(),
    };
    let found = if found.is_empty() {
        first(&["file_path", "path", "command", "query", "url", "pattern", "name", "description", "prompt"])
    } else { found };
    let found = if found.is_empty() { map.values().next().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default() } else { found };
    one_line(&found, SUMMARY_MAX)
}

pub fn pretty_input(input: Option<&Map<String, Value>>) -> String {
    match input {
        Some(map) if !map.is_empty() => serde_json::to_string_pretty(map).unwrap_or_default(),
        _ => String::new(),
    }
}

/// First sentence of the thought when it is short, otherwise the flattened start. Markdown marks (`**`, `__`,
/// crases) saem: a linha fechada é texto corrido, e a pele Clássica as mostraria cruas.
pub fn thought_summary(text: &str) -> String {
    let plain = text.replace("**", "").replace("__", "").replace('`', "");
    let flat = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = flat.char_indices().find(|&(i, ch)| matches!(ch, '.' | '!' | '?')
        && flat[i + ch.len_utf8()..].chars().next().is_none_or(char::is_whitespace)).map(|(i, _)| i + 1);
    match end { Some(end) if flat[..end].chars().count() < 140 => flat[..end].to_owned(), _ => one_line(&flat, 140) }
}

/// Code fence that survives backtick runs inside the content.
pub fn fenced(source: &str) -> String { fenced_as(source, "text") }

/// Como `fenced`, com a linguagem do bloco (quem chama garante que ela não tem espaço nem crase).
pub fn fenced_as(source: &str, lang: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for ch in source.chars() {
        if ch == '`' { run += 1; longest = longest.max(run); } else { run = 0; }
    }
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{lang}\n{source}\n{fence}")
}

/// Bounded view of a long text; the full text stays in the event and in the copy action.
pub fn clip(source: &str, max: usize) -> (&str, bool) {
    match source.char_indices().nth(max) {
        Some((cut, _)) => (&source[..cut], true),
        None => (source, false),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_agent_with_the_current_script_call_id_counts_from_the_script_start() {
        let call = |id: &str, name: &str, ts: f64| ChatEvent { kind: "tool_use".into(), id: format!("e-{id}"), tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: json!({"description": "busca"}).as_object().cloned(), ts: Some(ts), ..Default::default() };
        let events = vec![call("toolu_01script", "REPL", 100.0), call("toolu_cc_f2d6", "Agent", 160.0),
            ChatEvent { kind: "tool_result".into(), id: "r1".into(), tool_use_id: Some("toolu_cc_f2d6".into()), result: Some("feito".into()),
                ts: Some(160.0), ..Default::default() }];
        let agent = fold_activity(&events).agents.into_iter().find(|a| a.id == "toolu_cc_f2d6").unwrap();
        assert_eq!((agent.started_at, agent.finished_at), (Some(100.0), Some(160.0)));
    }

    #[test]
    fn an_agent_launched_inside_a_script_counts_from_the_script_start() {
        let call = |id: &str, name: &str, ts: f64| ChatEvent { kind: "tool_use".into(), id: format!("e-{id}"), tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: json!({"description": "busca"}).as_object().cloned(), ts: Some(ts), ..Default::default() };
        let events = vec![call("toolu_script", "REPL", 100.0), call("repl_agent", "Agent", 160.0),
            ChatEvent { kind: "tool_result".into(), id: "r1".into(), tool_use_id: Some("repl_agent".into()), result: Some("feito".into()),
                ts: Some(160.0), ..Default::default() }];
        let agent = fold_activity(&events).agents.into_iter().find(|a| a.id == "repl_agent").unwrap();
        assert_eq!((agent.started_at, agent.finished_at), (Some(100.0), Some(160.0)));
    }

    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use serde_json::json;

    fn ev(kind: &str, id: &str) -> ChatEvent { ChatEvent { kind: kind.into(), id: id.into(), text: Some(id.into()), ..Default::default() } }

    #[test]
    fn thought_summary_drops_markdown_marks() {
        assert_eq!(thought_summary("**Lendo o `app.rs`** com __calma__. Depois testo."), "Lendo o app.rs com calma.");
    }
    fn call(id: &str, tool: &str, name: &str) -> ChatEvent {
        ChatEvent { tool_use_id: Some(tool.into()), tool_name: Some(name.into()), ..ev("tool_use", id) }
    }
    fn result(id: &str, tool: &str) -> ChatEvent { ChatEvent { tool_use_id: Some(tool.into()), ..ev("tool_result", id) } }
    // Os testes antigos valem para o padrão da Aparência.
    fn build(events: &[ChatEvent]) -> Vec<Item> { super::build(events, View::default(), &HashSet::new()) }
    fn with_input(mut event: ChatEvent, input: Value) -> ChatEvent { event.tool_input = input.as_object().cloned(); event }
    fn answered(id: &str, tool: &str, text: &str) -> ChatEvent { ChatEvent { result: Some(text.into()), ..result(id, tool) } }

    #[test]
    fn published_page_stays_out_of_groups_and_thinking() {
        const PAGE: &str = "mcp__hangar__html_render";
        let events = vec![call("a", "1", "Bash"), call("b", "2", "Read"), call("c", "3", "Grep"), call("h", "4", PAGE), call("d", "5", "Bash")];
        let items = build(&events);
        assert!(matches!(&items[0], Item::Group { tools, .. } if tools.len() == 3));
        assert_eq!(items[1], Item::Tool(Tool { call: 3, result: None }));
        let events = vec![ev("thinking", "t1"), call("h", "1", PAGE)];
        let items = super::build(&events, View { thinking: ThinkingTools::All, ..View::default() }, &HashSet::new());
        assert_eq!(items[1], Item::Tool(Tool { call: 1, result: None }));
    }

    #[test]
    fn a_computer_run_is_its_own_row_in_every_look() {
        const GOAL: &str = "mcp__hangar-computer-control__objetivo";
        let running = vec![ev("thinking", "t1"), call("a", "1", "Bash"), call("b", "2", "Read"), call("c", "3", "Grep"), call("run", "toolu_4", GOAL),
            call("d", "5", "Bash"), ev("thinking", "t2"), call("e", "6", "Read")];
        let done = running.iter().cloned().chain([answered("r", "toolu_4", "concluído: ok")]).collect::<Vec<_>>();
        for look in [ToolLook::Terminal, ToolLook::Classic, ToolLook::Chips, ToolLook::Tree, ToolLook::ClaudeDesktop] {
            for capsule in [true, false] {
                let view = View::for_look_with_capsule(look, ThinkingTools::All, false, capsule);
                for (events, result) in [(&running, None), (&done, Some(8))] {
                    let items = super::build(events, view, &HashSet::new());
                    let at = items.iter().position(|item| *item == Item::Tool(Tool { call: 4, result }));
                    assert!(at.is_some_and(|at| at > 0 && at + 1 < items.len()), "{look:?} {capsule}: {items:?}");
                    let mut fold = super::incremental::Incremental::default();
                    fold.update(events, 0, view);
                    assert_eq!(fold.items, items, "{look:?} {capsule}");
                }
            }
        }
        // Chamada de dentro de um script não grava etapa: segue no grupo.
        let script = vec![call("a", "1", "Bash"), call("run", "repl_2", GOAL), call("c", "3", "Grep")];
        assert!(matches!(&build(&script)[..], [Item::Group { tools, .. }] if tools.len() == 3));
    }

    #[test]
    fn hangar_subagents_batch_together_and_a_refused_one_is_an_ordinary_call() {
        const NEW: &str = "mcp__hangar__new_session";
        let open = |id: &str, name: &str| with_input(call(id, id, NEW), json!({"nome": name, "subagent": true, "provider": "claude", "model": "opus", "conta": "casa"}));
        let refused = |id: &str, tool: &str| ChatEvent { is_error: Some(true), ..answered(id, tool, "erro") };
        let events = vec![
            open("a", "revisar-plano"), answered("ar", "a", r#"{"name": "revisar-plano-2"}"#),
            with_input(call("b", "b", NEW), json!({"nome": "filha-comum"})), answered("br", "b", r#"{"name": "filha-comum"}"#),
            open("c", "recusada"), refused("cr", "c"),
            open("d", "abrindo"),
            with_input(call("e", "e", "Bash"), json!({"command": "~/.local/bin/hangar-send --new procurar-furos /tmp --provider codex --como-subagente --prompt 'x'"})),
            call("g", "g", "Agent"),
        ];
        let tool = |call, result| Tool { call, result };
        let name = |at: usize, result| super::linked_call(&events, tool(at, result)).map(|call| call.name);
        assert_eq!(name(0, Some(1)).as_deref(), Some("revisar-plano-2"), "o nome é o da resposta");
        assert_eq!(name(0, None).as_deref(), Some("revisar-plano"), "abrindo, vale o pedido");
        assert_eq!((name(2, Some(3)), name(4, Some(5))), (None, None), "filha comum e recusada não são subagente");
        assert_eq!(super::linked_call(&events, tool(7, None)).map(|call| (call.name, call.provider)), Some(("procurar-furos".into(), Some("codex".into()))));
        assert_eq!(build(&events), vec![
            Item::Tool(tool(0, Some(1))), Item::Tool(tool(2, Some(3))), Item::Tool(tool(4, Some(5))),
            Item::Agents { id: "a-d".into(), tools: vec![tool(6, None), tool(7, None)] },
            Item::Tool(tool(8, None)),
        ]);
    }

    #[test]
    fn a_command_sent_to_the_background_is_still_opening_the_subagent() {
        let after = |answer: &str| {
            let events = [with_input(call("a", "a", "Bash"), json!({"command": "hangar-send --new x --como-subagente"})), answered("ar", "a", answer)];
            super::linked_call(&events, Tool { call: 0, result: Some(1) }).map(|call| (call.name, call.opened))
        };
        assert_eq!(after("Command running in background with ID: b1. Output is being written to: /tmp/o"), Some(("x".into(), false)));
        assert_eq!(after("Process running with session ID 7\nOutput:\n"), Some(("x".into(), false)));
        assert_eq!(after("Process running with session ID 7\nOutput:\nsessão criada: x-2 (/tmp)"), Some(("x-2".into(), true)));
    }

    #[test]
    fn only_a_command_that_runs_hangar_send_opens_a_subagent() {
        let opens = |command: &str, output: Option<&str>| {
            let mut events = vec![with_input(call("a", "a", "Bash"), json!({"command": command}))];
            events.extend(output.map(|text| answered("ar", "a", text)));
            super::linked_call(&events, Tool { call: 0, result: output.map(|_| 1) }).map(|call| (call.name, call.account))
        };
        let named = |name: &str| Some((name.to_owned(), None));
        for command in ["rg -n \"hangar-send --new <nome> --como-subagente\" crates",
            "git commit -m \"docs: hangar-send --new x --como-subagente; hangar-send --new y --como-subagente\"",
            "echo 'a && hangar-send --new x --como-subagente'", "# hangar-send --new x --como-subagente",
            "hangar-send --new x; echo --como-subagente", "hangar-send --new --como-subagente"] {
            assert_eq!(opens(command, None), None, "{command}");
        }
        assert_eq!(opens("CP_X=1 ~/bin/hangar-send --new \"x\" --conta auto \\\n  --como-subagente", None), named("x"));
        let piped = "hangar-send --new x --como-subagente 2>&1 | tail -3";
        assert_eq!(opens(piped, None), named("x"));
        for refused in ["erro: conta não encontrada", r#"{"name": "x"}"#, ""] { assert_eq!(opens(piped, Some(refused)), None, "{refused}"); }
        assert_eq!(opens(piped, Some("sessão criada: x-2 (/tmp) — fala com ela")), named("x-2"));
        for command in ["(cd /repo && hangar-send --new x --como-subagente)", "id=$(hangar-send --new x --como-subagente)",
            "timeout 900 hangar-send --new x --como-subagente", "for n in 1; do hangar-send --new x --como-subagente; done"] {
            assert_eq!(opens(command, None), named("x"), "{command}");
        }
        let both = "hangar-send --new a && hangar-send --new b --como-subagente";
        assert_eq!(opens(both, None), named("b"));
        assert_eq!(opens(both, Some("sessão criada: a (/tmp)\nsessão criada: b (/tmp)")), named("b"));
        assert_eq!(opens(both, Some("sessão criada: a (/tmp)\nsessão criada: b-2 (/tmp)")), named("b-2"));
        assert_eq!(opens(both, Some("sessão criada: a (/tmp)\nerro: recusada")), None, "só a outra abriu");
    }

    #[test]
    fn page_call_accepts_any_separator_and_only_the_hangar_server() {
        for n in ["mcp__hangar__html_render", "hangar__html_render", "hangar.html_render", "hangar/html_render", "mcp__hangar.html_render"] {
            assert!(super::is_page_call(Some(n)), "{n}");
        }
        for n in ["mcp__outro__html_render", "mcp__xhangar__html_render", "hangar_html_render", "html_render", "Read"] {
            assert!(!super::is_page_call(Some(n)), "{n}");
        }
        assert!(!super::is_page_call(None));
    }

    #[test]
    fn hangar_tool_strips_the_server_with_any_separator() {
        for n in ["mcp__hangar__memory_save", "hangar__memory_save", "hangar.memory_save", "hangar/memory_save", "mcp__hangar.memory_save"] {
            assert_eq!(super::hangar_tool(Some(n)), Some("memory_save"), "{n}");
        }
        for n in ["mcp__hangar-computer-control__objetivo", "mcp__xhangar__memory_save", "hangar_memory_save", "mcp__hangar__", "memory_save", "Read"] {
            assert_eq!(super::hangar_tool(Some(n)), None, "{n}");
        }
        assert_eq!(super::hangar_tool(None), None);
    }

    #[test]
    fn thinking_mode_decides_which_calls_fold_in() {
        let events = vec![ev("thinking", "t1"), call("s", "1", "WebSearch"), call("b", "2", "Bash"), call("k", "3", "TaskCreate")];
        let parts = |mode| match &super::build(&events, View { thinking: mode, ..View::default() }, &HashSet::new())[0] {
            Item::Thinking { parts, .. } => parts.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(parts(ThinkingTools::None), vec![0]);
        assert_eq!(parts(ThinkingTools::Search), vec![0, 1]);
        // Tudo leva o Bash, mas nunca a chamada de tarefa.
        assert_eq!(parts(ThinkingTools::All), vec![0, 1, 2]);
    }

    #[test]
    fn tree_groups_thinking_with_calls_from_one_call_and_leaves_agents_out() {
        let events = vec![ev("thinking", "t"), call("s", "1", "WebSearch"), result("r", "1"), ev("assistant_msg", "a"),
            call("b", "2", "Bash"), call("g", "3", "Agent"), ev("thinking", "t2")];
        let tool = |call, result| Tool { call, result };
        // O "Nada" do pensamento não vale na Árvore: o raciocínio entra no grupo de qualquer jeito.
        let view = View { thinking: ThinkingTools::None, merge_thinking: true, ..View::default() };
        assert_eq!(super::build(&events, view, &HashSet::new()), vec![
            Item::Group { id: "g-t".into(), tools: vec![tool(0, None), tool(1, Some(2))] }, Item::Event(3),
            Item::Group { id: "g-b".into(), tools: vec![tool(4, None)] }, Item::Tool(tool(5, None)),
            Item::Group { id: "g-t2".into(), tools: vec![tool(6, None)] },
        ]);
    }

    #[test]
    fn terminal_groups_runs_of_any_size_but_thinking_still_splits_them() {
        let events = vec![call("a", "1", "Bash"), call("b", "2", "Read"), ev("thinking", "t"), call("c", "3", "Bash")];
        let tool = |call| Tool { call, result: None };
        let view = View { every_run_groups: true, ..View::default() };
        assert_eq!(super::build(&events, view, &HashSet::new()), vec![
            Item::Group { id: "g-a".into(), tools: vec![tool(0), tool(1)] },
            Item::Thinking { id: "p-t".into(), parts: vec![2] },
            Item::Group { id: "g-c".into(), tools: vec![tool(3)] },
        ]);
    }

    #[test]
    fn hidden_notices_and_child_messages_do_not_split_a_run() {
        let said = |id: &str, kind: &str, text: &str| ChatEvent { text: Some(text.into()), ..ev(kind, id) };
        let events = vec![
            call("a", "1", "Bash"),
            said("n1", "user_msg", "The pmedico plugin sent a message: [pmedico] build verde"),
            said("n2", "user_msg", "[painel: parada] Conferência automática"),
            said("n3", "assistant_msg", "[coord-interno] conferido"),
            said("n4", "user_msg", "[grupo: filha-1] terminei a parte 1"),
            call("b", "2", "Bash"),
            said("g", "user_msg", "[grupo: outra] marco"),
            call("c", "3", "Bash"),
        ];
        let tool = |call| Tool { call, result: None };
        let children = HashSet::from(["filha-1".to_owned()]);
        let view = View { every_run_groups: true, ..View::default() };
        assert_eq!(super::build_with_children(&events, view.with_child_filter(true), &HashSet::new(), &children), vec![
            Item::Group { id: "g-a".into(), tools: vec![tool(0), tool(5)] },
            Item::Event(6),
            Item::Group { id: "g-c".into(), tools: vec![tool(7)] },
        ]);
        assert_eq!(super::build_with_children(&events, view.with_internal_replies(true), &HashSet::new(), &children).len(), events.len(), "sem o filtro tudo aparece");
    }

    #[test]
    fn desktop_groups_runs_of_any_size_and_agent_splits() {
        let events = vec![call("a", "1", "Bash"), call("b", "2", "Read"), call("g", "3", "Agent"), call("c", "4", "Grep"),
            ev("thinking", "t"), call("d", "5", "Bash")];
        let tool = |call| Tool { call, result: None };
        let view = View::for_look(crate::appearance::ToolLook::ClaudeDesktop, ThinkingTools::Search, false);
        assert_eq!(super::build(&events, view, &HashSet::new()), vec![
            Item::Group { id: "g-a".into(), tools: vec![tool(0), tool(1)] },
            Item::Tool(tool(2)),
            Item::Group { id: "g-c".into(), tools: vec![tool(3)] },
            Item::Thinking { id: "p-t".into(), parts: vec![4] },
            Item::Group { id: "g-d".into(), tools: vec![tool(5)] },
        ]);
    }

    #[test]
    fn agent_calls_never_join_a_group_in_any_look() {
        let events = vec![call("a", "1", "Bash"), call("b", "2", "Read"), call("g", "3", "Agent"), call("c", "4", "Grep"),
            call("d", "5", "Grep"), call("e", "6", "Grep")];
        let tool = |call| Tool { call, result: None };
        assert_eq!(super::build(&events, View::default(), &HashSet::new()), vec![
            Item::Tool(tool(0)), Item::Tool(tool(1)), Item::Tool(tool(2)),
            Item::Group { id: "g-c".into(), tools: vec![tool(3), tool(4), tool(5)] },
        ]);
    }

    #[test]
    fn task_calls_become_one_block_where_the_last_one_was() {
        let events = vec![
            ev("user_msg", "u"),
            with_input(call("c1", "1", "TaskCreate"), json!({"subject": "Ler", "activeForm": "Lendo"})), answered("r1", "1", "Task #1 created successfully: Ler"),
            with_input(call("c2", "2", "TaskCreate"), json!({"subject": "Trocar"})), answered("r2", "2", "Task #2 created successfully: Trocar"),
            ev("assistant_msg", "a"),
            with_input(call("up", "3", "TaskUpdate"), json!({"taskId": "1", "status": "completed"})),
            with_input(call("x", "4", "TaskUpdate"), json!({"taskId": "9", "status": "completed"})),
            ev("assistant_msg", "b"),
        ];
        let items = super::build(&events, View { tasks: true, ..View::default() }, &HashSet::new());
        let tasks = fold_tasks(&events, &pair_results(&events).0);
        // Com passo pendente, a lista acompanha o fim do chat para não sumir lá em cima.
        assert_eq!(items, vec![Item::Event(0), Item::Event(5), Item::Event(8), Item::Tasks { id: "tasks-c1".into(), tasks: tasks.clone() }]);
        assert_eq!(tasks.iter().map(|t| (t.key.as_str(), t.subject.as_str(), t.status)).collect::<Vec<_>>(),
            [("1", "Ler", TaskStatus::Completed), ("2", "Trocar", TaskStatus::Pending)]);
        // Sem a opção, as chamadas de tarefa continuam como ferramentas.
        assert!(build(&events).iter().any(|item| matches!(item, Item::Tool(Tool { call: 1, .. }))));
    }

    #[test]
    fn open_task_list_stays_at_the_bottom_and_settles_when_done() {
        let todo = |id: &str, statuses: &[(&str, &str)]| with_input(
            call(id, id, "TodoWrite"),
            json!({"todos": statuses.iter().map(|(c, s)| json!({"content": c, "status": s})).collect::<Vec<_>>()}),
        );
        let events = vec![
            ev("user_msg", "u1"),
            todo("td1", &[("Passo 1", "completed"), ("Passo 2", "in_progress")]), answered("rtd1", "td1", "OK"),
            call("b1", "b1", "Read"), answered("rb1", "b1", "ok"),
            ev("user_msg", "u2"),
            call("b2", "b2", "Read"), answered("rb2", "b2", "ok"),
            call("b3", "b3", "Bash"), answered("rb3", "b3", "ok"),
        ];
        let view = View::for_look(ToolLook::Terminal, ThinkingTools::Search, true);
        let items = super::build(&events, view, &HashSet::new());
        // Sempre no fim absoluto, abaixo da mensagem `u2` e do grupo final de ações (`b2`, `b3`).
        assert!(matches!(items.as_slice(), [
            Item::Event(0),
            Item::Group { .. },
            Item::Event(5),
            Item::Group { .. },
            Item::Tasks { .. },
        ]), "esperava Tasks no fim absoluto abaixo das ações, veio {items:?}");

        // Concluídos todos os passos, a lista fica na posição da chamada que fechou o último passo.
        let mut done = events;
        done.push(todo("td2", &[("Passo 1", "completed"), ("Passo 2", "completed")]));
        done.push(answered("rtd2", "td2", "OK"));
        done.push(ev("assistant_msg", "fim"));
        let items = super::build(&done, view, &HashSet::new());
        assert!(matches!(items.as_slice(), [
            Item::Event(0),
            Item::Group { .. },
            Item::Event(5),
            Item::Group { .. },
            Item::Tasks { .. },
            Item::Event(12),
        ]), "concluída, a lista deve ficar na posição do último update, veio {items:?}");
    }

    #[test]
    fn deleted_task_leaves_the_list_and_chips_helpers_read_the_input() {
        let events = vec![with_input(call("c", "1", "TaskCreate"), json!({"subject": "A"})), answered("r", "1", "Task #7 created"),
            with_input(call("d", "2", "TaskUpdate"), json!({"taskId": "7", "status": "deleted"}))];
        assert!(fold_tasks(&events, &pair_results(&events).0).is_empty());
        assert!(!super::build(&events, View { tasks: true, ..View::default() }, &HashSet::new()).iter().any(|i| matches!(i, Item::Tasks { .. })));
        assert_eq!(tool_display_name("mcp__hangar-computer-control__objetivo"), "computer-control · objetivo");
        assert_eq!(family(Some("Glob")), Family::Search);
    }

    #[test]
    fn task_key_survives_the_deletion_of_an_earlier_task() {
        let create = |n: &str, subject: &str| [with_input(call(&format!("c{n}"), &format!("t{n}"), "TaskCreate"), json!({"subject": subject})),
            answered(&format!("r{n}"), &format!("t{n}"), &format!("Task #{n} created successfully"))];
        let mut events: Vec<ChatEvent> = create("1", "A").into_iter().chain(create("2", "B")).collect();
        let keys = |events: &[ChatEvent]| fold_tasks(events, &pair_results(events).0).into_iter().map(|t| (t.key, t.subject)).collect::<Vec<_>>();
        assert_eq!(keys(&events), [("1".to_owned(), "A".to_owned()), ("2".to_owned(), "B".to_owned())]);
        // A tarefa 1 sai: a B muda de posição, mas continua com a chave 2 (é dela o estado aberto na tela).
        events.push(with_input(call("d1", "u1", "TaskUpdate"), json!({"taskId": "1", "status": "deleted"})));
        assert_eq!(keys(&events), [("2".to_owned(), "B".to_owned())]);
        // Sem resultado ainda, a chave é a da chamada, e nenhum TaskUpdate a alcança.
        let pending = vec![with_input(call("c9", "t9", "TaskCreate"), json!({"subject": "C"})),
            with_input(call("u9", "u9", "TaskUpdate"), json!({"taskId": "", "status": "completed"}))];
        let folded = fold_tasks(&pending, &pair_results(&pending).0);
        assert_eq!((folded[0].key.as_str(), folded[0].status), ("call:c9", TaskStatus::Pending));
    }

    #[test]
    fn group_title_counts_families_even_with_a_bash_description() {
        let events = vec![call("a", "1", "ToolSearch"), call("b", "2", "WebSearch"), call("c", "3", "Grep"),
            with_input(call("d", "4", "Bash"), json!({"command": "ls", "description": "Listar"}))];
        let tools: Vec<Tool> = (0..4).map(|call| Tool { call, result: None }).collect();
        assert_eq!(family_counts(&events, &tools), [(Family::Search, 3), (Family::Run, 1)]);
    }

    #[test]
    fn task_id_comes_from_task_number_not_the_first_hash() {
        assert_eq!(created_task_id("Task list #3 has 2 items; Task #4 created successfully: X"), "4");
        assert_eq!(created_task_id("task   #12 created"), "12");
        assert_eq!(created_task_id("#5 sem a palavra"), "");
        assert_eq!(created_task_id("Task#7"), "");
    }

    #[test]
    fn result_pairs_by_tool_use_id_not_event_id() {
        let events = vec![call("evt-a", "toolu_1", "Bash"), result("evt-b", " toolu_1 ")];
        assert_eq!(build(&events), vec![Item::Tool(Tool { call: 0, result: Some(1) })]);
    }

    #[test]
    fn repeated_tool_id_pairs_in_order_and_extra_result_stays_visible() {
        let events = vec![call("a", "same", "Read"), call("b", "same", "Read"), result("r1", "same"), result("r2", "same"), result("r3", "same")];
        let (paired, orphans) = pair_results(&events);
        assert_eq!(paired.get(&0), Some(&2));
        assert_eq!(paired.get(&1), Some(&3));
        assert!(orphans.contains(&4));
        assert!(build(&events).contains(&Item::Orphan(4)));
    }

    #[test]
    fn earlier_result_never_binds_to_a_later_call() {
        let events = vec![result("old", "x"), call("new", "x", "Bash"), result("new-r", "x")];
        let (paired, orphans) = pair_results(&events);
        assert!(orphans.contains(&0));
        assert_eq!(paired.get(&1), Some(&2));
    }

    #[test]
    fn page_that_starts_mid_pair_pairs_after_older_page_arrives() {
        let tail = vec![result("r", "x"), ev("assistant_msg", "m")];
        assert_eq!(build(&tail)[0], Item::Orphan(0));
        let full = vec![call("c", "x", "Read"), result("r", "x"), ev("assistant_msg", "m")];
        assert_eq!(build(&full)[0], Item::Tool(Tool { call: 0, result: Some(1) }));
    }

    #[test]
    fn three_consecutive_calls_group_under_stable_first_id() {
        let events = vec![call("a", "1", "Read"), result("ra", "1"), call("b", "2", "Read"), call("c", "3", "Bash"), ev("assistant_msg", "m")];
        let items = build(&events);
        assert!(matches!(&items[0], Item::Group { id, tools } if id == "g-a" && tools.len() == 3 && tools[0].result == Some(1)));
        assert_eq!(items[1], Item::Event(4));
    }

    #[test]
    fn a_progress_update_is_speech_and_stays_out_of_the_thinking_block() {
        let say = |id: &str, text: &str, progress_update| ChatEvent { text: Some(text.into()), progress_update, ..ev("thinking", id) };
        let events = vec![say("t1", "hm", None), say("u", "Publicado.", Some(true)), say("t2", " ", Some(true))];
        assert_eq!(build(&events), vec![Item::Thinking { id: "p-t1".into(), parts: vec![0] }, Item::Event(1),
            Item::Thinking { id: "p-t2".into(), parts: vec![2] }]);
        let note = say("c", "[coord-interno] aguardando a filha", Some(true));
        assert!(hidden_message(&note, View::default(), &HashSet::new()));
        assert!(!hidden_message(&note, View::default().with_internal_replies(true), &HashSet::new()));
        let check = ChatEvent { text: Some("[painel: parada] Conferência automática do Hangar".into()), ..ev("user_msg", "k") };
        assert!(hidden_message(&check, View::default(), &HashSet::new()));
        assert!(!hidden_message(&check, View::default().with_internal_replies(true), &HashSet::new()));
    }

    #[test]
    fn thinking_swallows_search_but_not_bash() {
        let events = vec![ev("thinking", "t1"), call("s", "1", "WebSearch"), ev("thinking", "t2"), call("b", "2", "Bash")];
        let items = build(&events);
        assert_eq!(items[0], Item::Thinking { id: "p-t1".into(), parts: vec![0, 1, 2] });
        assert_eq!(items[1], Item::Tool(Tool { call: 3, result: None }));
    }

    #[test]
    fn synthetic_task_signal_is_not_an_orphan_row() {
        let events = vec![result("x", "task:abc"), ev("assistant_msg", "m")];
        assert_eq!(build(&events), vec![Item::Event(1)]);
    }

    #[test]
    fn summaries_pick_salient_field() {
        assert_eq!(summarize_input(Some("Bash"), json!({"command": "ls   -la\n/tmp"}).as_object()), "ls -la /tmp");
        assert_eq!(summarize_input(Some("PowerShell"), json!({"description": "Listar", "command": "Get-ChildItem"}).as_object()), "Get-ChildItem");
        assert_eq!(family(Some("PowerShell")), Family::Run);
        assert_eq!(summarize_input(Some("Grep"), json!({"pattern": "foo", "path": "src"}).as_object()), "\"foo\" src");
        assert_eq!(summarize_input(Some("mcp_x"), json!({"other": 3}).as_object()), "3");
        for name in ["spawn_agent", "collaboration.spawn_agent", "multi_agent.spawn_agent", "functions.spawn_agent"] {
            assert_eq!(summarize_input(Some(name), json!({"message":"gAAAA-ciphertext","task_name":"review","description":"Revisar"}).as_object()), "review");
            assert_eq!(summarize_input(Some(name), json!({"message":"gAAAA-ciphertext"}).as_object()), "");
        }
    }

    fn agent(id: &str, tool: &str, input: Value) -> ChatEvent { with_input(call(id, tool, "Agent"), input) }
    fn note(id: &str, task: &str) -> ChatEvent {
        ChatEvent { text: Some(format!("<task-notification>\n<task-id> {task} </task-id>\n<status>completed</status></task-notification>")), ..ev("user_msg", id) }
    }
    fn running(events: &[ChatEvent]) -> Vec<String> { fold_activity(events).running_agents().map(|a| a.id.clone()).collect() }

    #[test]
    fn stop_by_the_user_ends_the_background_agent_by_its_description() {
        let launch = answered("r", "t1", "Async agent launched successfully.\nagentId: ag-1 (use it)");
        let mut events = vec![agent("a", "t1", json!({"description": "Validar a tela"})), launch,
            agent("b", "t2", json!({"description": "Outra"})), answered("q", "t2", "Async agent launched successfully.\nagentId: ag-2 (use it)"),
            agent("c", "t3", json!({"description": "Validar a tela"})), answered("p", "t3", "Async agent launched successfully.\nagentId: ag-3 (use it)")];
        let stop = |id: &str, at: f64| ChatEvent { tool_use_id: Some("task:stopped:Validar a tela".into()), result: Some("task-notification".into()),
            ts: Some(at), ..ev("tool_result", id) };
        events.push(stop("s", 9.0));
        assert_eq!(running(&events), vec!["t2".to_string(), "t3".to_string()], "a citação fecha só o mais antigo com a descrição");
        assert_eq!(fold_activity(&events).agents.iter().find(|a| a.id == "t1").unwrap().finished_at, Some(9.0));
        events.push(stop("s2", 10.0));
        assert_eq!(running(&events), vec!["t2".to_string()]);
    }

    #[test]
    fn foreground_agent_runs_until_its_result() {
        let mut events = vec![agent("a", "t1", json!({"description": "Ler o fold", "subagent_type": "Explore", "model": "haiku", "prompt": "p"}))];
        let run = &fold_activity(&events).agents[0];
        assert_eq!((run.call, run.description.as_str(), run.subagent_type.as_deref(), run.model.as_deref(), run.prompt.as_deref(), run.running),
            (0, "Ler o fold", Some("Explore"), Some("haiku"), Some("p"), true));
        events.push(answered("r", "t1", "pronto"));
        assert!(running(&events).is_empty());
        assert_eq!(fold_activity(&events).agents[0].agent_id, None);
    }

    #[test]
    fn agent_result_names_the_subagent_on_disk_in_either_plane() {
        let events = vec![agent("a", "t1", json!({})), answered("r", "t1", "pronto\nagentId: ab12 (for resuming)"),
            agent("b", "t2", json!({})), answered("s", "t2", "Async agent launched successfully.\nagentId: cd34 (use it)")];
        let ids: Vec<_> = fold_activity(&events).agents.iter().map(|a| (a.id.clone(), a.agent_id.clone(), a.running)).collect();
        assert_eq!(ids, vec![("t2".into(), Some("cd34".into()), true), ("t1".into(), Some("ab12".into()), false)]);
    }

    #[test]
    fn background_agent_survives_its_launch_and_ends_by_either_signal_in_either_order() {
        let launch = |id: &str, tool: &str, agent_id: &str| answered(id, tool, &format!("Async agent launched successfully.\nagentId: {agent_id} (use it)"));
        let start = vec![agent("a", "t1", json!({})), launch("r", "t1", "ag-1")];
        assert_eq!(running(&start), vec!["t1"]);
        // Fim pelo resultado sintético do backend.
        let mut ended = start.clone();
        ended.push(result("x", "task:ag-1"));
        assert!(running(&ended).is_empty());
        // Fim pela notificação na mensagem do usuário.
        let mut ended = start.clone();
        ended.push(note("n", "ag-1"));
        assert!(running(&ended).is_empty());
        // Recado retoma o agente encerrado só quando o resultado do SendMessage confirma; o fim seguinte fecha de novo.
        let mut resumed = ended.clone();
        resumed.push(with_input(call("m", "sm1", "SendMessage"), json!({"to": "ag-1", "message": "continua"})));
        assert!(running(&resumed).is_empty(), "sem resultado ainda, nada de retomada");
        let mut refused = resumed.clone();
        refused.push(ChatEvent { is_error: Some(true), ..answered("mr", "sm1", "agente não encontrado") });
        assert!(running(&refused).is_empty(), "SendMessage recusado não reabre o agente");
        resumed.push(answered("mr", "sm1", "Message sent"));
        assert_eq!(running(&resumed), vec!["t1"]);
        resumed.push(note("n2", "ag-1"));
        assert!(running(&resumed).is_empty());
        // Fim antes do lançamento, pelos dois caminhos.
        for end in [result("x", "task:ag-1"), note("n", "ag-1")] {
            let events = vec![agent("a", "t1", json!({})), end, launch("r", "t1", "ag-1")];
            assert!(running(&events).is_empty());
        }
        // Fim de outro agente não fecha este.
        let mut other = start.clone();
        other.push(result("x", "task:ag-2"));
        assert_eq!(running(&other), vec!["t1"]);
    }

    #[test]
    fn swarm_counts_items_and_description_falls_back_to_the_type() {
        let events = vec![with_input(call("a", "t1", "AgentSwarm"), json!({"description": "Revisar", "items": [1, 2, 3]})),
            agent("b", "t2", json!({"subagent_type": "Explore"})), agent("c", "t3", json!({}))];
        let descriptions: Vec<String> = fold_activity(&events).agents.into_iter().map(|a| a.description).collect();
        let swarm = crate::i18n::tr_web("atividade_swarm_itens", &HashMap::from([("desc".into(), "Revisar".into()), ("n".into(), "3".into())])).unwrap();
        assert_eq!(descriptions, vec![swarm, "Explore".into(), crate::i18n::tr_web("atividade_agente", &HashMap::new()).unwrap()]);
    }

    #[test]
    fn background_shell_ends_by_notification_and_a_refused_one_ends_on_its_result() {
        let shell = |id: &str, tool: &str, command: &str| with_input(call(id, tool, "Bash"), json!({"command": command, "run_in_background": true}));
        let events = vec![
            shell("a", "s1", "cd /tmp/x && cargo build 2>&1 | tail -5"),
            answered("r1", "s1", "Command running in background with ID: bg1"),
            shell("b", "s2", "sleep 9"),
            answered("r2", "s2", "Error: background refused"),
            with_input(call("c", "s3", "Bash"), json!({"command": "grep x"})),
            answered("r3", "s3", "Command running in background with ID: bg9"),
        ];
        let activity = fold_activity(&events);
        let shells: Vec<(&str, &str, bool, Option<&str>)> = activity.shells.iter().map(|s| (s.id.as_str(), s.label.as_str(), s.running, s.task_id.as_deref())).collect();
        assert_eq!(shells, vec![("s1", "cargo build", true, Some("bg1")), ("s2", "sleep 9", false, None)]);
        let mut ended = events.clone();
        ended.push(result("x", "task:bg1"));
        assert!(fold_activity(&ended).shells.iter().all(|s| !s.running));
    }

    #[test]
    fn fold_starts_over_on_a_new_event_set() {
        let old = vec![agent("a", "t1", json!({}))];
        assert_eq!(running(&old), vec!["t1"]);
        let fresh = vec![ev("assistant_msg", "m")];
        assert_eq!(fold_activity(&fresh), Activity::default());
    }

    #[test]
    fn running_agent_leaves_the_middle_and_its_group() {
        let events = vec![call("a", "t1", "Read"), agent("b", "t2", json!({})), call("c", "t3", "Read"), call("d", "t4", "Read")];
        let pinned: HashSet<usize> = fold_activity(&events).running_agents().map(|a| a.call).collect();
        let items = super::build(&events, View::default(), &pinned);
        assert_eq!(items, vec![Item::Group { id: "g-a".into(), tools: vec![Tool { call: 0, result: None }, Tool { call: 2, result: None }, Tool { call: 3, result: None }] }]);
    }

    #[test]
    fn command_label_prunes_plumbing_only() {
        assert_eq!(command_label("cd \"/a b\" && npm test >/dev/null 2>&1"), "npm test");
        assert_eq!(command_label("make 2>/dev/null | head -n 20"), "make");
        assert_eq!(command_label("echo a > out.txt | tail -f log"), "echo a > out.txt | tail -f log");
        assert_eq!(command_label("  >/dev/null "), ">/dev/null");
        assert_eq!(command_label("cd /a&&make"), "make");
        assert_eq!(command_label("cd /a && b&&c"), "b&&c");
    }

    #[test]
    fn activity_tasks_follow_the_web_fold() {
        let task = |id: &str, tool: &str, name: &str, input: Value| with_input(call(id, tool, name), input);
        let titles = |events: &[ChatEvent]| fold_activity(events).tasks.into_iter().map(|t| (t.title, t.status)).collect::<Vec<_>>();
        let events = vec![
            task("a", "1", "TaskCreate", json!({"subject": "Ler"})),
            task("b", "2", "TaskCreate", json!({"content": "Codar", "activeForm": "Codando"})),
            task("c", "3", "TaskCreate", json!({})),
            task("d", "4", "TaskUpdate", json!({"taskId": 2, "status": "in_progress"})),
            task("e", "5", "TaskUpdate", json!({"taskId": "1", "status": "completed"})),
            task("f", "6", "TaskStop", json!({"task_id": "3"})),
            task("g", "7", "TaskUpdate", json!({"taskId": "9", "status": "completed"})),
        ];
        assert_eq!(titles(&events), vec![("Ler".into(), TaskStatus::Completed), ("Codar".into(), TaskStatus::InProgress)]);
        let fallback = crate::i18n::tr_web("atividade_tarefa_fallback", &HashMap::new()).unwrap();
        assert_eq!(titles(&events[..3]).last(), Some(&(fallback, TaskStatus::Pending)));
        assert_eq!(fold_activity(&events).badge(), 1);
        // A lista inteira do último TodoWrite (mesmo em texto JSON) ou update_plan vence as TaskCreate.
        let mut todo = events.clone();
        todo.push(task("h", "8", "TodoWrite", json!({"todos": "[{\"content\": \"A\", \"status\": \"completed\"}, {\"content\": \"B\", \"status\": \"deleted\"}]"})));
        assert_eq!(titles(&todo), vec![("A".into(), TaskStatus::Completed)]);
        todo.push(task("i", "9", "update_plan", json!({"plan": [{"step": "P", "status": "in_progress"}, {"nope": 1}]})));
        assert_eq!(titles(&todo), vec![("P".into(), TaskStatus::InProgress)]);
    }

    #[test]
    fn todowrite_folds_into_inline_tasks_with_skipped_and_failed_states() {
        let events = vec![
            with_input(call("u1", "t1", "TodoWrite"), json!({
                "todos": [
                    {"content": "Ler código", "status": "completed"},
                    {"content": "Aplicar patch", "status": "in_progress"},
                    {"content": "Etapa opcional", "status": "skipped"},
                    {"content": "Etapa com erro", "status": "failed"}
                ]
            })),
            answered("r1", "t1", "OK"),
        ];
        let items = super::build(&events, View::for_look(ToolLook::Chips, ThinkingTools::Search, true), &HashSet::new());
        assert_eq!(items.len(), 1);
        let Item::Tasks { tasks, .. } = &items[0] else { panic!("esperava Item::Tasks, veio {:?}", items[0]) };
        assert_eq!(tasks.len(), 4);
        assert_eq!(tasks[0].status, TaskStatus::Completed);
        assert_eq!(tasks[1].status, TaskStatus::InProgress);
        assert_eq!(tasks[2].status, TaskStatus::Skipped);
        assert_eq!(tasks[3].status, TaskStatus::Failed);
    }

    #[test]
    fn fence_outgrows_backticks_and_clip_keeps_char_boundaries() {
        assert!(fenced("a ``` b").starts_with("````text"));
        assert_eq!(clip("ação", 2), ("aç", true));
        assert_eq!(clip("ab", 5), ("ab", false));
    }

    #[test]
    fn blank_thinking_does_not_become_phantom_tool_in_capsule_view() {
        let blank = ChatEvent { kind: "thinking".into(), id: "t0".into(), text: Some("   \n ".into()), ..Default::default() };
        let events = vec![blank.clone(), call("c1", "k1", "Read"), answered("r1", "k1", "ok")];
        for look in [ToolLook::Classic, ToolLook::Chips, ToolLook::Tree, ToolLook::Terminal, ToolLook::ClaudeDesktop] {
            let view = View::for_look_with_capsule(look, ThinkingTools::Search, false, true);
            let only_blank = super::build(std::slice::from_ref(&blank), view, &HashSet::new());
            assert!(only_blank.is_empty(), "pensamento vazio não pode virar item em {look:?}");
            let with_call = super::build(&events, view, &HashSet::new());
            assert_eq!(with_call.len(), 1, "só a chamada real deve sobrar em {look:?}");
            let mut inc = super::incremental::Incremental::default();
            inc.update(&events, events.len(), view);
            assert_eq!(inc.items, with_call, "builder incremental precisa bater com build em {look:?}");
        }
    }

    #[test]
    fn foreground_agent_without_result_closes_on_interrupt_or_parent_progress() {
        let spawn = with_input(call("u1", "a1", "Agent"), json!({"description": "explorar"}));
        let interrupted = ChatEvent { kind: "notice".into(), id: "n1".into(), text: Some("interrupted".into()), ts: Some(12.0), ..Default::default() };
        assert!(fold_activity(std::slice::from_ref(&spawn)).agents[0].running);
        let after_interrupt = fold_activity(&[spawn.clone(), interrupted]);
        assert!(!after_interrupt.agents[0].running);
        assert_eq!(after_interrupt.agents[0].finished_at, Some(12.0));

        let reply = ChatEvent { kind: "assistant_msg".into(), id: "m1".into(), text: Some("ok".into()), ts: Some(15.0), ..Default::default() };
        let after_reply = fold_activity(&[spawn, reply]);
        assert!(!after_reply.agents[0].running);
    }

    #[test]
    fn child_chatter_filter_hides_only_filha_recado_coord_prefixes_and_matches_incremental() {
        let events = vec![
            ChatEvent { kind: "user_msg".into(), id: "u1".into(), text: Some("Pergunta do dono".into()), ..Default::default() },
            ChatEvent { kind: "user_msg".into(), id: "u2".into(), text: Some("[de: dev-api] [filha] Rota pronta".into()), ..Default::default() },
            ChatEvent { kind: "user_msg".into(), id: "u2b".into(), text: Some("[de: dev-api] [filha-recado] ANDAMENTO P1".into()), ..Default::default() },
            ChatEvent { kind: "user_msg".into(), id: "u2c".into(), text: Some("[de: dev-web] ANDAMENTO W1 sem tag".into()), ..Default::default() },
            call("c1", "k1", "Read"),
            answered("r1", "k1", "ok"),
            ChatEvent { kind: "assistant_msg".into(), id: "a1".into(), text: Some("[coord-interno] conferindo".into()), ..Default::default() },
            ChatEvent { kind: "assistant_msg".into(), id: "a1b".into(), text: Some("[coord-update] C5 conferido".into()), ..Default::default() },
            ChatEvent { kind: "user_msg".into(), id: "u3".into(), text: Some("[de: par] [contrato] aviso horizontal".into()), ..Default::default() },
            ChatEvent { kind: "user_msg".into(), id: "u4".into(), text: Some("[de: colega] recado horizontal sem tag".into()), ..Default::default() },
            ChatEvent { kind: "assistant_msg".into(), id: "a2".into(), text: Some("Resposta verificada ao dono.".into()), ..Default::default() },
        ];
        let known: HashSet<String> = ["dev-web".to_owned()].into_iter().collect();
        let view = View::for_look_with_capsule(ToolLook::Classic, ThinkingTools::Search, false, true).with_child_filter(true);
        let built = super::build_with_children(&events, view, &HashSet::new(), &known);
        let ids: Vec<String> = built.iter().map(|i| i.id(&events)).collect();
        assert_eq!(ids, vec!["u1", "c1", "u3", "u4", "a2"]);

        let mut inc = super::incremental::Incremental::default();
        inc.set_known_children(known.clone());
        inc.update(&events, events.len(), view);
        assert_eq!(inc.items, built, "builder incremental precisa bater com build_with_children");

        let ids_of = |view| super::build_with_children(&events, view, &HashSet::new(), &known).iter().map(|i| i.id(&events)).collect::<Vec<_>>();
        let beta_off = view.with_child_filter(false);
        assert_eq!(ids_of(beta_off), vec!["u1", "u2", "u2b", "u2c", "c1", "a1b", "u3", "u4", "a2"]);
        assert_eq!(ids_of(beta_off.with_internal_replies(true)), vec!["u1", "u2", "u2b", "u2c", "c1", "a1", "a1b", "u3", "u4", "a2"]);
    }
}
