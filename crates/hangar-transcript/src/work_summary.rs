//! A parte antiga da conversa para tela pequena: as falas inteiras e, no lugar das ferramentas, o resumo de cada
//! trecho. O detalhe de um trecho vem à parte, quando a pessoa o abre.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use hangar_api::chat::{ChatEvent, ChatKind, WorkSummary};
use serde_json::Value;

/// `kind` do evento de resumo.
pub const WORK_KIND: &str = "work";

/// Ferramentas que a tela usa fora do trecho: cartão próprio, lista de tarefas, atividade ou coordenação. Pelo nome curto,
/// em minúsculas, sem o servidor do MCP.
const SHOWN_WHOLE: &[&str] = &[
    // Subagentes, fluxos deles e recados.
    "agent", "agentswarm", "workflow", "spawn_agent", "followup_task", "sendmessage",
    // Tarefas.
    "taskcreate", "taskupdate", "taskstop", "todowrite", "update_plan",
    // Perguntas e o que é posto diante da pessoa.
    "askuserquestion", "ask_question", "exitplanmode", "request_user_input", "question", "ask", "senduserfile",
    "html_render", "notify_owner", "request_secret",
    // Sessões do Hangar.
    "new_session", "send", "child_answer", "session_rename",
];

fn short_name(name: &str) -> String {
    let name = name.rsplit_once("__").map_or(name, |(_, tool)| tool);
    name.rsplit(['.', '/']).next().unwrap_or(name).to_ascii_lowercase()
}

fn shown_whole(call: &ChatEvent) -> bool {
    if SHOWN_WHOLE.contains(&short_name(call.tool_name.as_deref().unwrap_or_default()).as_str()) {
        return true;
    }
    let Some(input) = &call.tool_input else { return false };
    let command = input.get("command").or_else(|| input.get("cmd")).and_then(Value::as_str);
    input.get("run_in_background") == Some(&Value::Bool(true)) || command.is_some_and(|line| line.contains("hangar-send"))
}

fn is_work(event: &ChatEvent) -> bool {
    match event.kind {
        ChatKind::Thinking => !event.is_progress_update(),
        ChatKind::ToolUse => !shown_whole(event),
        _ => false,
    }
}

/// O carregador de ferramentas é encanamento: as telas não o contam nem o mostram.
fn is_loader(event: &ChatEvent) -> bool {
    event.tool_name.as_deref() == Some("ToolSearch")
}

/// Só o servidor MCP `hangar`: outro que comece igual não grava nota nossa.
fn saves_memory(name: &str) -> bool {
    let tool = name.strip_prefix("mcp__").unwrap_or(name).strip_prefix("hangar");
    matches!(tool, Some("__memory_save" | ".memory_save" | "/memory_save"))
}

/// O `memory_save` que virou nota; o texto pode vir como JSON dentro de JSON.
fn saved_a_note(call: &ChatEvent, result: &ChatEvent) -> bool {
    call.tool_name.as_deref().is_some_and(saves_memory)
        && result.result.as_deref().is_some_and(|text| text.contains("note\":") || text.contains("note\\\":"))
}

/// Mesmas famílias do `familiaTool` do core, conferidas pelos casos de `workSummary.fixtures.json`: o resumo não pode mudar
/// quando o trecho sai da parte recente.
fn count(summary: &mut WorkSummary, event: &ChatEvent, result: Option<&ChatEvent>) {
    if event.kind == ChatKind::Thinking {
        summary.thoughts += 1;
        return;
    }
    let family = match event.tool_name.as_deref().unwrap_or_default() {
        "Read" | "NotebookRead" => &mut summary.read,
        "Grep" | "Glob" | "WebSearch" | "WebFetch" => &mut summary.searched,
        "Edit" | "MultiEdit" | "NotebookEdit" => &mut summary.edited,
        "Write" => &mut summary.created,
        "Bash" | "PowerShell" | "exec" | "exec_command" | "REPL" => &mut summary.ran,
        _ => &mut summary.other,
    };
    *family += 1;
    match result {
        Some(result) if result.is_error == Some(true) => summary.failures += 1,
        Some(result) if saved_a_note(event, result) => summary.memories += 1,
        _ => {}
    }
}

fn results(events: &[ChatEvent]) -> HashMap<&str, &ChatEvent> {
    events.iter().filter(|event| event.kind == ChatKind::ToolResult)
        .filter_map(|event| Some((event.tool_use_id.as_deref()?, event))).collect()
}

/// Os `limit` eventos logo antes do de id `before`. `None` quando ele não está no histórico.
pub fn page_before(mut events: Vec<ChatEvent>, before: &str, limit: Option<usize>) -> Option<Vec<ChatEvent>> {
    let end = events.iter().position(|event| event.id == before)?;
    events.truncate(end);
    if let Some(limit) = limit { events.drain(..events.len().saturating_sub(limit)); }
    Some(events)
}

/// `page_before` lida só da cauda da conversa. `None` quando falta conversa para trás.
pub fn page_before_in_tail(tail: Vec<ChatEvent>, before: &str, limit: Option<usize>) -> Option<Vec<ChatEvent>> {
    let calls = calls(&tail);
    let end = tail.iter().position(|event| event.id == before)?;
    let start = end.checked_sub(limit?).filter(|start| *start > 0)?;
    // Do resultado de script entregue mais de uma vez vale a primeira, que pode estar antes da cauda.
    let settled = tail[start..end].iter().all(|event| !event.id.starts_with("repl-eval:") || answers(event, &calls));
    settled.then(|| tail[start..end].to_vec())
}

fn calls(events: &[ChatEvent]) -> HashSet<&str> {
    events.iter().filter(|event| event.kind == ChatKind::ToolUse).filter_map(|event| event.tool_use_id.as_deref()).collect()
}

fn answers(result: &ChatEvent, calls: &HashSet<&str>) -> bool {
    result.tool_use_id.as_deref().is_none_or(|id| calls.contains(id))
}

/// Os últimos `limit` itens antes do evento `before`, com cada trecho de ferramentas resumido num evento só. `None` quando
/// `before` não está no histórico.
pub fn summarized_page(events: &[ChatEvent], before: &str, limit: Option<usize>) -> Option<Vec<ChatEvent>> {
    summarize(events, before, limit).map(|(page, _)| page)
}

/// `summarized_page` lida só da cauda da conversa. `None` quando falta conversa para trás.
pub fn summarized_page_in_tail(tail: &[ChatEvent], before: &str, limit: Option<usize>) -> Option<Vec<ChatEvent>> {
    let (page, after_a_message) = summarize(tail, before, limit)?;
    // Resultado sem a chamada na cauda: só ela diz se ele já está num resumo ou aparece sozinho.
    let calls = calls(tail);
    (after_a_message && page.iter().all(|event| event.kind != ChatKind::ToolResult || answers(event, &calls))).then_some(page)
}

/// A página e se ela começa depois do primeiro item, numa fala ou num trecho que `events` traz desde o começo.
fn summarize(events: &[ChatEvent], before: &str, limit: Option<usize>) -> Option<(Vec<ChatEvent>, bool)> {
    let end = events.iter().position(|event| event.id == before)?;
    // Lidos da conversa inteira: o resultado pode estar depois do cursor.
    let results = results(events);
    let older: Vec<(&ChatEvent, bool)> = events[..end].iter().map(|event| (event, is_work(event))).collect();
    let folded: HashSet<&str> = older.iter().filter(|(_, work)| *work).filter_map(|(event, _)| event.tool_use_id.as_deref()).collect();
    // Emprestados até o corte: a página fica com poucos itens de uma conversa inteira.
    let mut page: Vec<Cow<ChatEvent>> = Vec::new();
    // Onde está o resumo do trecho em curso. Ele entra no começo do trecho, antes dos resultados que caem no meio: depois
    // deles, a página seguinte, que corta no começo do trecho, os perderia.
    let mut open: Option<usize> = None;
    let mut first_whole: Option<usize> = None;
    for (event, work) in older {
        if work {
            if is_loader(event) { continue; }
            let at = *open.get_or_insert_with(|| {
                page.push(Cow::Owned(ChatEvent { kind: WORK_KIND.into(), id: event.id.clone(), work: Some(WorkSummary::default()), ..ChatEvent::default() }));
                page.len() - 1
            });
            let head = page[at].to_mut();
            head.ts = head.ts.or(event.ts);
            let summary = head.work.get_or_insert_default();
            summary.to.clone_from(&event.id);
            count(summary, event, event.tool_use_id.as_deref().and_then(|id| results.get(id).copied()));
        } else if event.kind == ChatKind::ToolResult {
            if !event.tool_use_id.as_deref().is_some_and(|id| folded.contains(id)) { page.push(Cow::Borrowed(event)); }
        } else {
            open = None;
            first_whole.get_or_insert(page.len());
            page.push(Cow::Borrowed(event));
        }
    }
    let mut start = limit.map_or(0, |limit| page.len().saturating_sub(limit));
    // Resultado no começo da página viraria o cursor no meio de um trecho, que seria contado de novo.
    while start > 0 && page[start].kind == ChatKind::ToolResult { start -= 1; }
    let after_a_message = start > 0 && first_whole.is_some_and(|whole| start >= whole);
    Some((page.drain(start..).map(Cow::into_owned).collect(), after_a_message))
}

/// Os primeiros `limit` raciocínios e chamadas de um trecho resumido, a partir do item `from`, com os resultados das chamadas
/// no fim. `None` quando uma das pontas não está no histórico.
pub fn work_detail(events: &[ChatEvent], from: &str, to: &str, limit: Option<usize>) -> Option<Vec<ChatEvent>> {
    let start = events.iter().position(|event| event.id == from)?;
    let len = events[start..].iter().position(|event| event.id == to)?;
    let results = results(events);
    let mut detail: Vec<ChatEvent> = events[start..=start + len].iter().filter(|event| is_work(event) && !is_loader(event))
        .take(limit.unwrap_or(usize::MAX)).cloned().collect();
    let answers: Vec<ChatEvent> = detail.iter().filter_map(|event| results.get(event.tool_use_id.as_deref()?).copied().cloned()).collect();
    detail.extend(answers);
    Some(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(kind: ChatKind, id: &str) -> ChatEvent {
        ChatEvent { kind, id: id.into(), text: Some(id.into()), ..Default::default() }
    }
    fn call(id: &str, name: &str) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolUse, id: id.into(), tool_name: Some(name.into()), tool_use_id: Some(format!("t-{id}")), ..Default::default() }
    }
    fn answer(id: &str, error: bool) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolResult, id: format!("r-{id}"), tool_use_id: Some(format!("t-{id}")), is_error: Some(error), ..Default::default() }
    }
    fn command(id: &str, input: Value) -> ChatEvent {
        ChatEvent { tool_input: input.as_object().cloned(), ..call(id, "Bash") }
    }
    fn ids(page: &[ChatEvent]) -> Vec<&str> {
        page.iter().map(|event| event.id.as_str()).collect()
    }

    /// Os mesmos casos do `workSummary.test.ts` do core.
    #[test]
    fn families_match_the_ones_the_screens_use() {
        let all: Value = serde_json::from_str(include_str!("../../../packages/core/src/workSummary.fixtures.json")).unwrap();
        for case in all["cases"].as_array().unwrap() {
            let (name, family) = (case["name"].as_str().unwrap(), case["family"].as_str().unwrap());
            let page = summarized_page(&[call("a", name), said(ChatKind::UserMsg, "u")], "u", None).unwrap();
            let mut expected = WorkSummary { to: "a".into(), ..Default::default() };
            match family {
                "read" => expected.read = 1,
                "searched" => expected.searched = 1,
                "edited" => expected.edited = 1,
                "created" => expected.created = 1,
                "ran" => expected.ran = 1,
                "other" => expected.other = 1,
                other => panic!("família desconhecida: {other}"),
            }
            assert_eq!(page[0].work, Some(expected), "{name}");
        }
    }

    fn conversation() -> Vec<ChatEvent> {
        vec![
            said(ChatKind::UserMsg, "u1"),
            said(ChatKind::Thinking, "p1"), call("a", "Read"), answer("a", false), call("b", "Bash"), answer("b", true), call("c", "Edit"),
            said(ChatKind::AssistantMsg, "m1"),
            call("d", "ToolSearch"), answer("d", false), call("e", "mcp__hangar__sessions"), answer("e", false),
            said(ChatKind::AssistantMsg, "m2"),
            answer("c", false),
            said(ChatKind::UserMsg, "u2"),
        ]
    }

    #[test]
    fn a_run_of_tools_becomes_one_summary_between_the_messages() {
        let page = summarized_page(&conversation(), "u2", None).unwrap();
        assert_eq!(ids(&page), ["u1", "p1", "m1", "e", "m2"]);
        assert!(page[1].kind == WORK_KIND);
        assert_eq!(page[1].work, Some(WorkSummary { to: "c".into(), thoughts: 1, read: 1, ran: 1, edited: 1, failures: 1, ..Default::default() }));
        assert_eq!(page[3].work, Some(WorkSummary { to: "e".into(), other: 1, ..Default::default() }), "o carregador de ferramentas não conta");
    }

    #[test]
    fn pages_cut_at_a_summary_never_repeat_or_lose_a_message() {
        let events = conversation();
        let mut before = "u2".to_owned();
        let mut seen: Vec<String> = Vec::new();
        loop {
            let page = summarized_page(&events, &before, Some(2)).unwrap();
            let Some(first) = page.first() else { break };
            before.clone_from(&first.id);
            seen.splice(0..0, page.into_iter().map(|event| event.id));
        }
        assert_eq!(seen, ["u1", "p1", "m1", "e", "m2"]);
        assert_eq!(summarized_page(&events, "sumiu", Some(2)), None);
    }

    #[test]
    fn a_tail_that_cannot_prove_the_page_asks_for_more() {
        let events = conversation();
        let tail = |from: usize, limit| summarized_page_in_tail(&events[from..], "u2", Some(limit));
        assert_eq!(tail(3, 3), summarized_page(&events, "u2", Some(3)));
        assert_eq!(tail(3, 4), None, "a cauda começa no meio do trecho, que sairia com a contagem errada");
        assert_eq!(tail(7, 2), None, "o resultado de c não pode ser julgado sem a chamada dele");
        assert_eq!(summarized_page_in_tail(&events[13..], "m2", Some(1)), None, "o cursor está antes da cauda");
        assert_eq!(page_before_in_tail(events[3..].to_vec(), "u2", Some(5)), page_before(events.clone(), "u2", Some(5)));
        assert_eq!(page_before_in_tail(events[3..].to_vec(), "u2", Some(11)), None);
    }

    #[test]
    fn a_failure_after_the_cursor_still_counts() {
        let events = vec![call("a", "Bash"), said(ChatKind::AssistantMsg, "m"), answer("a", true)];
        assert_eq!(summarized_page(&events, "m", None).unwrap()[0].work.as_ref().map(|work| work.failures), Some(1));
    }

    #[test]
    fn what_the_screen_draws_on_its_own_stays_whole_with_its_result() {
        let events = vec![
            call("agent", "Agent"), call("a", "Read"), answer("agent", false), answer("a", false),
            call("page", "mcp__hangar__html_render"), answer("page", false),
            call("question", "ask_question"),
            command("child", serde_json::json!({"command": "hangar-send --new x /tmp --como-subagente"})),
            command("back", serde_json::json!({"command": "sleep 1", "run_in_background": true})),
            command("plain", serde_json::json!({"command": "ls"})),
            said(ChatKind::UserMsg, "u"),
        ];
        let page = summarized_page(&events, "u", None).unwrap();
        assert_eq!(ids(&page), ["agent", "a", "r-agent", "page", "r-page", "question", "child", "back", "plain"]);
        let work: Vec<&str> = page.iter().filter(|event| event.work.is_some()).map(|event| event.id.as_str()).collect();
        assert_eq!(work, ["a", "plain"]);
        // A página não começa pelo resultado: o cursor cairia no meio do trecho.
        assert_eq!(ids(&summarized_page(&events, "page", Some(1)).unwrap()), ["a", "r-agent"]);
    }

    #[test]
    fn a_result_whose_call_is_already_on_screen_is_not_dropped() {
        let events = vec![answer("a", false), said(ChatKind::UserMsg, "u"), call("a", "Read")];
        assert_eq!(ids(&summarized_page(&events, "a", None).unwrap()), ["r-a", "u"]);
    }

    #[test]
    fn a_saved_memory_counts_once_and_only_when_it_became_a_note() {
        let saved = |id: &str, text: &str| ChatEvent { result: Some(text.into()), ..answer(id, false) };
        let events = vec![
            call("a", "mcp__hangar__memory_save"), saved("a", r#"{"note":{"id":"x"}}"#),
            call("b", "mcp__hangar__memory_save"), saved("b", r#"[{"type":"text","text":"{\"note\":{\"id\":\"x\"}}"}]"#),
            call("c", "mcp__hangar__memory_save"), saved("c", "recusada"),
            call("d", "mcp__hangar-outro__memory_save"), saved("d", r#"{"note":{"id":"x"}}"#),
            said(ChatKind::UserMsg, "u"),
        ];
        assert_eq!(summarized_page(&events, "u", None).unwrap()[0].work.as_ref().map(|work| (work.other, work.memories)), Some((4, 2)));
    }

    #[test]
    fn the_detail_brings_only_the_items_of_the_run_and_their_results() {
        let detail = work_detail(&conversation(), "p1", "c", None).unwrap();
        assert_eq!(ids(&detail), ["p1", "a", "b", "c", "r-a", "r-b", "r-c"]);
        // Em partes, a seguinte começa no último item já recebido.
        assert_eq!(ids(&work_detail(&conversation(), "p1", "c", Some(2)).unwrap()), ["p1", "a", "r-a"]);
        assert_eq!(ids(&work_detail(&conversation(), "a", "c", Some(2)).unwrap()), ["a", "b", "r-a", "r-b"]);
        assert_eq!(work_detail(&conversation(), "p1", "sumiu", None), None);
    }
}
