//! A cauda da conversa para tela pequena: os mesmos eventos, com os mesmos ids e na mesma ordem, sem o texto que a linha
//! fechada não mostra. A chamada inteira vem à parte, quando a pessoa a abre (`work_detail` com as duas pontas iguais).

use std::collections::{HashMap, HashSet};

use hangar_api::chat::{ChatEvent, ChatKind, LiteCall};
use serde_json::Value;

use crate::wire::clip_page;
use crate::work_summary::{is_loader, is_work, saves_memory};

/// As chamadas mais novas vão inteiras: são as que a pessoa abre enquanto o agente trabalha.
const WHOLE_CALLS: usize = 8;
/// Texto até aqui, em bytes, não compensa a ida ao servidor quando a linha abre.
const KEPT_TEXT: usize = 512;
/// O começo que fica do texto cortado, sem contar espaço repetido: a linha fechada mostra até 72 caracteres dele.
const HEAD_CHARS: usize = 240;
/// Campos que a linha fechada lê até o fim: do caminho saem o nome e a contagem de arquivos, e do comando inteiro sai se
/// ele foi busca, leitura ou listagem (`shellFoldKind` do core).
const READ_TO_THE_END: [&str; 5] = ["file_path", "path", "notebook_path", "command", "cmd"];

/// A página como `clip_page`, com o corte das chamadas comuns por cima.
pub fn lite_page(events: Vec<ChatEvent>, conversation: Option<&str>) -> Vec<ChatEvent> {
    // Antes do corte dos textos gigantes: `work_detail` decide pelo evento inteiro, e os dois têm de concordar.
    let cut = cut_calls(&events);
    let mut events = clip_page(events, conversation);
    for event in &mut events {
        let Some(patched) = event.tool_use_id.as_ref().and_then(|id| cut.get(id)).copied() else { continue };
        event.lite = match event.kind {
            ChatKind::ToolUse => cut_call(event, patched),
            ChatKind::ToolResult => cut_result(event),
            _ => None,
        };
    }
    events
}

/// As chamadas que perdem o texto e se o resultado traz a diferença. Fica inteira a que tem cartão próprio, a que falhou, a
/// que ainda espera resposta e o resultado cuja chamada não está na cauda, porque sem ela não se sabe de que ferramenta é.
fn cut_calls(events: &[ChatEvent]) -> HashMap<String, bool> {
    let calls: Vec<&ChatEvent> = events.iter().filter(|event| event.kind == ChatKind::ToolUse).collect();
    let mut answers: HashMap<&str, Vec<&ChatEvent>> = HashMap::new();
    for event in events.iter().filter(|event| event.kind == ChatKind::ToolResult) {
        if let Some(id) = event.tool_use_id.as_deref() { answers.entry(id).or_default().push(event); }
    }
    let older = calls.len().saturating_sub(WHOLE_CALLS);
    let (mut cut, mut whole) = (HashMap::new(), HashSet::new());
    for (at, call) in calls.into_iter().enumerate() {
        let Some(id) = call.tool_use_id.as_deref() else { continue };
        // A nota guardada é reconhecida pelo JSON do resultado.
        let common = is_work(call) && !is_loader(call) && !call.tool_name.as_deref().is_some_and(saves_memory);
        match answers.get(id).map(Vec::as_slice) {
            Some([answer]) if at < older && common && answer.is_error != Some(true) => {
                let patched = answer.patch.iter().flatten().any(|hunk| hunk.lines.iter().any(|line| drawn(line)));
                cut.insert(id.to_owned(), patched);
            }
            _ => { whole.insert(id); }
        }
    }
    cut.retain(|id, _| !whole.contains(id.as_str()));
    cut
}

fn cut_call(call: &mut ChatEvent, patched: bool) -> Option<LiteCall> {
    let name = call.tool_name.as_deref().unwrap_or_default().to_ascii_lowercase();
    let input = call.tool_input.as_mut()?;
    // Sem a diferença no resultado, a pele Terminal a calcula destes textos com a chamada fechada.
    if !patched {
        match name.as_str() {
            "write" | "edit" | "multiedit" => return None,
            // Com o patch já extraído, ninguém lê o código de onde ele saiu.
            "apply_patch" => {
                let extracted = input.get("patch").is_some_and(Value::is_string);
                return (extracted && input.get_mut("code").is_some_and(shorten)).then(LiteCall::default);
            }
            _ => {}
        }
    }
    let mut cut = false;
    for (key, value) in input.iter_mut() {
        if !READ_TO_THE_END.contains(&key.as_str()) { cut |= shorten(value); }
    }
    cut.then(LiteCall::default)
}

/// Só o texto sai: a diferença a pele Terminal desenha com a linha fechada.
fn cut_result(answer: &mut ChatEvent) -> Option<LiteCall> {
    answer.result.take_if(|text| text.len() > KEPT_TEXT).map(|text| LiteCall { result_lines: Some(count_lines(&text)) })
}

/// As linhas que o `summarizeToolResult` do core conta: o texto sem espaço nas pontas; 0 quando só há espaço.
fn count_lines(text: &str) -> u32 {
    // O mesmo espaço do `trim` do JavaScript.
    let text = text.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}');
    if text.is_empty() { 0 } else { u32::try_from(text.split('\n').count()).unwrap_or(u32::MAX) }
}

/// Corta cada texto grande, no lugar. Nenhum item de lista sai: a linha fechada conta quantos são.
fn shorten(value: &mut Value) -> bool {
    match value {
        Value::String(text) => match head(text) {
            Some(end) => { text.truncate(end); text.shrink_to_fit(); true }
            None => false,
        },
        Value::Array(items) => items.iter_mut().fold(false, |cut, item| shorten(item) | cut),
        Value::Object(fields) => fields.values_mut().fold(false, |cut, field| shorten(field) | cut),
        _ => false,
    }
}

/// Onde o texto grande é cortado; `None` quando ele fica inteiro.
fn head(text: &str) -> Option<usize> {
    if text.len() <= KEPT_TEXT { return None; }
    let (mut shown, mut blank) = (0, true);
    for (at, c) in text.char_indices() {
        if shown == HEAD_CHARS { return Some(at); }
        if !(blank && c.is_whitespace()) { shown += 1; }
        blank = c.is_whitespace();
    }
    None
}

/// Linha que as telas desenham; a que começa por `\` é nota da diferença.
fn drawn(line: &str) -> bool { !line.starts_with('\\') }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_summary::work_detail;
    use serde_json::json;

    fn call(id: &str, name: &str, input: Value) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolUse, id: id.into(), tool_name: Some(name.into()), tool_use_id: Some(format!("t-{id}")),
            tool_input: input.as_object().cloned(), ..Default::default() }
    }
    fn answer(id: &str, result: &str) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolResult, id: format!("r-{id}"), tool_use_id: Some(format!("t-{id}")), result: Some(result.into()), ..Default::default() }
    }
    fn lines(n: usize) -> String { (0..n).map(|i| format!("linha {i} com algum texto\n")).collect() }
    /// Chamadas curtas no fim: as de antes deixam de ser as mais novas.
    fn followed(mut events: Vec<ChatEvent>) -> Vec<ChatEvent> {
        for i in 0..WHOLE_CALLS { events.extend([call(&format!("fim{i}"), "Bash", json!({"command": "true"})), answer(&format!("fim{i}"), "ok")]); }
        events
    }
    fn lite(events: Vec<ChatEvent>) -> Vec<ChatEvent> { lite_page(followed(events), None) }

    /// Os mesmos pares do `liteCall.test.ts` do core, que confere a linha fechada igual nos dois.
    #[test]
    fn shared_pairs_are_cut_as_the_closed_row_expects() {
        let all: Value = serde_json::from_str(include_str!("../../../packages/core/src/liteCall.fixtures.json")).unwrap();
        for case in all["cases"].as_array().unwrap() {
            let side = |key: &str| serde_json::from_value::<Vec<ChatEvent>>(case[key].clone()).unwrap();
            let cut = side("cut");
            assert_eq!(lite(side("whole"))[..cut.len()], cut[..], "{}", case["name"]);
        }
    }

    #[test]
    fn the_newest_calls_go_whole() {
        let big = lines(100);
        let events: Vec<ChatEvent> = (0..10).flat_map(|i| [call(&i.to_string(), "Read", json!({"file_path": "/a"})), answer(&i.to_string(), &big)]).collect();
        let whole = |page: &[ChatEvent]| page.iter().filter(|event| event.result.is_some()).map(|event| event.id.clone()).collect::<Vec<_>>();
        assert_eq!(whole(&lite_page(events, None)), (2..10).map(|i| format!("r-{i}")).collect::<Vec<_>>());
    }

    #[test]
    fn what_the_screen_reads_with_the_row_closed_goes_whole() {
        let big = lines(100);
        let kept = [
            // Cartão próprio, atividade, coordenação, plano, pergunta, página e memória.
            vec![call("a", "Agent", json!({"prompt": big})), answer("a", &big)],
            vec![call("a", "mcp__hangar__html_render", json!({"html": big})), answer("a", &big)],
            vec![call("a", "mcp__hangar__send", json!({"alvo": "x", "texto": big})), answer("a", &big)],
            vec![call("a", "Bash", json!({"command": format!("hangar-send --new x /tmp '{big}'")})), answer("a", &big)],
            vec![call("a", "Bash", json!({"command": big, "run_in_background": true})), answer("a", &big)],
            vec![call("a", "TodoWrite", json!({"todos": [{"content": big}]})), answer("a", &big)],
            vec![call("a", "AskUserQuestion", json!({"questions": [{"question": big}]})), answer("a", &big)],
            vec![call("a", "mcp__hangar__memory_save", json!({"body": big})), answer("a", &big)],
            vec![call("a", "ToolSearch", json!({"query": big})), answer("a", &big)],
            // Falhou, ainda roda, ou a chamada ficou antes da cauda.
            vec![call("a", "Bash", json!({"command": big})), ChatEvent { is_error: Some(true), ..answer("a", &big) }],
            vec![call("a", "Bash", json!({"command": big}))],
            vec![answer("a", &big)],
            // O aviso do fim de um subagente em segundo plano não tem chamada.
            vec![ChatEvent { tool_use_id: Some("task:x".into()), ..answer("a", &big) }],
            vec![ChatEvent { kind: ChatKind::AssistantMsg, text: Some(big.clone()), ..Default::default() }],
        ];
        for events in kept {
            let whole = followed(events);
            assert_eq!(lite_page(whole.clone(), None), whole, "{:?}", whole[0].tool_name);
        }
    }

    /// O pedido que o aplicativo faz ao abrir a linha: as duas pontas iguais, uma chamada.
    #[test]
    fn every_cut_call_is_found_whole_with_its_result() {
        let big = lines(100);
        let events = followed(vec![
            call("a", "REPL", json!({"code": big})), answer("a", &big),
            call("b", "Read", json!({"file_path": "/a"})), call("c", "mcp__x__y", json!({"text": big})), answer("c", "ok"), answer("b", &big),
        ]);
        let page = lite_page(events.clone(), None);
        let cut: HashSet<&str> = page.iter().filter(|event| event.lite.is_some()).filter_map(|event| event.tool_use_id.as_deref()).collect();
        assert_eq!(cut, HashSet::from(["t-a", "t-b", "t-c"]));
        for use_id in cut {
            let of = |kind: ChatKind| events.iter().find(|event| event.kind == kind && event.tool_use_id.as_deref() == Some(use_id)).unwrap().clone();
            let (call, result) = (of(ChatKind::ToolUse), of(ChatKind::ToolResult));
            assert_eq!(work_detail(&events, &call.id, &call.id, Some(1), 0), Some(vec![call, result]));
        }
        assert_eq!(work_detail(&events, "r-a", "r-a", Some(1), 0), Some(vec![]), "o resultado sozinho não é um item: pede-se pela chamada");
    }
}
