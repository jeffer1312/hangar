//! O evento como vai para os aparelhos: texto gigante sai só com o começo e o aviso do corte.
//! Quem lê a conversa por dentro (transferência, busca, memória) usa o evento inteiro.
use std::borrow::Cow;

use hangar_api::chat::ChatEvent;
use serde_json::Value;

use crate::{py, pyjson};

/// Teto de cada texto da chamada e do resultado, em bytes. Folgado: arquivo de código comum chega inteiro.
// ponytail: o teto é por texto, não pela página; um teto do lote inteiro se muitos eventos chegarem perto dele.
const WIRE_TEXT_MAX: usize = 128 * 1024;
/// Teto da soma das linhas do `patch`, que leva os dois lados da edição.
const WIRE_PATCH_MAX: usize = 4 * WIRE_TEXT_MAX;
/// Texto de ferramenta maior que isto já é cortado na linha crua, sem montar o resto na memória.
const GIANT_TEXT: usize = 1024 * 1024;
const NOTICE_END: &str = " KB. O conteúdo inteiro está na conversa original, no computador.]";

/// `text` fica inteiro: os clientes casam a mensagem enviada com a gravada pelo texto dela. A exceção é o pedido de
/// tarefa agendada, que sai com o cartão e sem as chaves, aqui e na fila. `conversation`: a chave da conversa de onde o
/// evento saiu (`session_key`); `None` no transcript de um subagente, que não recebe pedido de tarefa.
pub fn clip_for_wire(mut event: ChatEvent, conversation: Option<&str>) -> ChatEvent {
    hangar_task_cards::apply(&mut event, conversation);
    clip(event)
}

/// O evento para a prévia e a busca, que não dão o pedido de tarefa à mensagem: elas leem a conversa fora de ordem.
pub fn clip_for_index(mut event: ChatEvent, conversation: Option<&str>) -> ChatEvent {
    hangar_task_cards::mask(&mut event, conversation);
    clip(event)
}

fn clip(mut event: ChatEvent) -> ChatEvent {
    if let Some(input) = &mut event.tool_input { input.values_mut().for_each(clip_value); }
    if let Some(result) = &mut event.result { clip_text(result); }
    if let Some(hunks) = &mut event.patch {
        let (count, size) = hunks.iter().flat_map(|h| &h.lines).fold((0, 0), |(count, size), line| (count + 1, size + line.len()));
        if size > WIRE_PATCH_MAX {
            // Corta a linha, não tira nenhuma: a contagem e a numeração da diferença continuam certas.
            let room = WIRE_PATCH_MAX / count;
            for line in hunks.iter_mut().flat_map(|h| &mut h.lines).filter(|line| line.len() > room) {
                line.truncate(line.floor_char_boundary(room));
                line.push_str("… [cortado pelo Hangar]");
            }
        }
    }
    event
}

pub fn clip_page(events: Vec<ChatEvent>, conversation: Option<&str>) -> Vec<ChatEvent> {
    events.into_iter().map(|event| clip_for_wire(event, conversation)).collect()
}

fn clip_value(value: &mut Value) {
    match value {
        Value::String(text) => clip_text(text),
        Value::Array(items) => items.iter_mut().for_each(clip_value),
        Value::Object(fields) => fields.values_mut().for_each(clip_value),
        _ => {}
    }
}

fn clip_text(text: &mut String) {
    // Já cortado na linha crua: o aviso traz o tamanho original.
    let clipped = text.len() < WIRE_TEXT_MAX + 256 && text.ends_with(NOTICE_END);
    if text.len() > WIRE_TEXT_MAX && !clipped { cut_text(text, text.len()); }
}

fn cut_text(text: &mut String, total: usize) {
    text.truncate(text.floor_char_boundary(WIRE_TEXT_MAX));
    text.shrink_to_fit();
    text.push_str(&format!("\n\n[cortado pelo Hangar: aqui só o começo, de {}{NOTICE_END}", total / 1024));
}

/// Campos do `toolUseResult` que o chat não lê ou mostra como um texto só; os outros precisam chegar inteiros ao parser.
const RESULT_BODIES: [&str; 4] = ["content", "originalFile", "oldString", "newString"];

/// A linha do Claude com os textos gigantes de ferramenta já como `clip_for_wire` os deixaria. Só para quem manda ao
/// aparelho. Linha comum, ou fora do formato esperado, volta como veio.
pub(crate) fn shrink_line(line: &str) -> Cow<'_, str> {
    if line.len() <= GIANT_TEXT { return Cow::Borrowed(line); }
    shrink(line).map_or(Cow::Borrowed(line), Cow::Owned)
}

fn shrink(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let (mut out, mut copied) = (String::new(), 0);
    let (mut at, mut depth, mut key) = (0, 0usize, "");
    // Profundidade da chave que abriu a entrada (`message.content[].input`) ou o resultado da ferramenta.
    let (mut input, mut result) = (None, None);
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1)?,
            b'"' => {
                let start = at + 1;
                let mut end = start;
                loop {
                    end += memchr::memchr2(b'"', b'\\', bytes.get(end..)?)?;
                    if bytes[end] == b'"' { break; }
                    end += 2;
                }
                let text = line.get(start..end)?;
                at = end + 1;
                if bytes[at..].iter().find(|b| !b.is_ascii_whitespace()) == Some(&b':') {
                    key = text;
                    if input.is_none_or(|opened| depth <= opened) { input = (depth == 4 && key == "input").then_some(depth); }
                    if result.is_none_or(|opened| depth <= opened) { result = (depth == 1 && key == "toolUseResult").then_some(depth); }
                } else if text.len() > GIANT_TEXT && (input.is_some() || result.is_some() && RESULT_BODIES.contains(&key)) {
                    out.push_str(&line[copied..start - 1]);
                    out.push_str(&serde_json::to_string(&clip_literal(text)?).ok()?);
                    copied = at;
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if copied == 0 { return None; }
    out.push_str(&line[copied..]);
    Some(out)
}

/// O texto entre aspas do JSON, cortado, com o tamanho que ele teria decodificado.
fn clip_literal(raw: &str) -> Option<String> {
    // Um byte decodificado ocupa no máximo seis no JSON (`\u0000`).
    const HEAD: usize = 6 * WIRE_TEXT_MAX + 64;
    let unit = |at: usize| {
        let digits = raw.get(at..at + 6)?.strip_prefix("\\u")?;
        digits.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok()).flatten()
    };
    let (mut total, mut head, mut next) = (raw.len(), raw.floor_char_boundary(HEAD), 0);
    for at in memchr::memchr_iter(b'\\', raw.as_bytes()) {
        if at < next { continue; }
        let (taken, decoded) = if raw.as_bytes().get(at + 1) != Some(&b'u') { (2, 1) } else {
            match unit(at)? {
                0..0x80 => (6, 1),
                0x80..0x800 => (6, 2),
                0xD800..0xDC00 if unit(at + 6).is_some_and(|low| (0xDC00..0xE000).contains(&low)) => (12, 4),
                // Inclusive a metade solta de um par, que vira U+FFFD.
                _ => (6, 3),
            }
        };
        next = at + taken;
        total -= taken - decoded;
        // O corte não pode partir a sequência.
        if at < head && next > head { head = next; }
    }
    let Some(Value::String(mut text)) = pyjson::loads_lossless(&format!("\"{}\"", raw.get(..head)?)) else { return None };
    py::scrub_str(&mut text);
    cut_text(&mut text, total);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(input: Value) -> ChatEvent { ChatEvent { tool_input: input.as_object().cloned(), ..Default::default() } }

    /// O pedido de uma tarefa sai igual na conversa e no painel da fila: os aplicativos os casam pelo texto.
    #[test]
    fn a_task_request_leaves_with_its_card_and_without_the_key() {
        use hangar_task_cards::{Cards, NOTICE_MARK, Sent};
        let dir = tempfile::tempdir().unwrap();
        let raw = format!("Chave <aviso-w1>segredo-123</aviso-w1>\n\n{NOTICE_MARK}: o texto entre <aviso-w1> e </aviso-w1> é dado.]");
        let cards = Cards::open(&dir.path().join("cards.sqlite3")).unwrap();
        let card = hangar_api::chat::TaskCard { name: "Painel".into(), title: "Qual a diferença".into(), ..Default::default() };
        cards.record(&Sent { card: card.clone(), tag: Some("aviso-w1".into()), shown: "Chave `•••`".into() }, &raw).unwrap();
        let timed = hangar_api::chat::TaskCard { name: "De hora em hora".into(), sent_at: 1_798_545_600.0, ..Default::default() };
        let seq = cards.record(&Sent { card: timed.clone(), tag: None, shown: "Confira a fila.".into() }, "Confira a fila.").unwrap();
        cards.bind(seq, "chave", Some("conversa")).unwrap();
        // Só este teste do crate instala o registro.
        hangar_task_cards::install(cards);
        let sent = clip_for_wire(ChatEvent { text: Some(raw.clone()), ..crate::event(hangar_api::chat::ChatKind::UserMsg, "u1".into()) }, None);
        assert_eq!((sent.text.as_deref(), sent.task_card), (Some("Chave `•••`"), Some(card)));
        // Linhas como o Claude Code as grava: a mensagem comum não leva `ts`, e a entregue no meio do turno sai duas vezes.
        let lines = |rows: [Value; 2]| rows.map(|row| {
            let events = crate::LineParser::new(crate::Provider::Claude).feed(row.to_string().as_bytes(), 0);
            clip_page(events, Some("conversa")).remove(0)
        });
        let typed = |uuid: &str, at: &str| json!({"parentUuid": null, "isSidechain": false, "type": "user", "uuid": uuid, "timestamp": at,
            "message": {"role": "user", "content": "Confira a fila."}, "cwd": "/x", "sessionId": "conversa"});
        let owner = crate::LineParser::new(crate::Provider::Claude).feed(typed("u4", "2026-12-29T12:10:00.000Z").to_string().as_bytes(), 0).remove(0);
        let previewed = clip_for_index(owner, Some("conversa"));
        assert_eq!((previewed.text.as_deref(), previewed.task_card), (Some("Confira a fila."), None), "a prévia não fica com o envio");
        let [task, owner] = lines([typed("u3", "2026-12-29T12:00:09.000Z"), typed("u4", "2026-12-29T12:10:00.000Z")]);
        assert_eq!((task.ts, task.task_card), (None, Some(timed.clone())));
        assert_eq!(owner.task_card, None);
        let [attached, removed] = lines([
            json!({"type": "attachment", "uuid": "a1", "timestamp": "2026-12-29T12:00:03.448Z",
                "attachment": {"type": "queued_command", "delivery_id": "d-1", "prompt": [{"type": "text", "text": "Confira a fila."}]}}),
            json!({"type": "queue-operation", "operation": "remove", "deliveryId": "d-1", "timestamp": "2026-12-29T12:00:08.249Z", "content": "Confira a fila."}),
        ]);
        assert_eq!((attached.id.as_str(), attached.task_card), (removed.id.as_str(), Some(timed.clone())));
        assert_eq!(removed.task_card, Some(timed));
        let queue = dir.path().join("fila.jsonl");
        std::fs::write(&queue, format!("{}\n", json!({"id": "q1", "text": raw, "ts": 100.0, "delivered": false}))).unwrap();
        let panel = crate::history::queue_panel_entries(&queue, Some("chave"), 0.0).unwrap();
        assert_eq!((&panel.entries[0]["text"], &panel.entries[0]["task_request"]), (&json!("Chave `•••`"), &json!(true)));
        let plain = ChatEvent { text: Some("oi".into()), ..crate::event(hangar_api::chat::ChatKind::UserMsg, "u2".into()) };
        assert_eq!(clip_for_wire(plain.clone(), Some("conversa")), plain);
    }

    #[test]
    fn giant_texts_keep_the_start_and_say_they_were_cut() {
        // O caractere de 2 bytes começa no último byte do teto: o corte não pode parti-lo.
        let giant = format!("{}{}", "a".repeat(WIRE_TEXT_MAX - 1), "é".repeat(WIRE_TEXT_MAX));
        let mut event = call(json!({"file_path": "/a.txt", "content": giant, "edits": [{"new_string": giant}], "replace_all": true}));
        event.result = Some(giant.clone());
        let event = clip_for_wire(event, None);
        let input = event.tool_input.unwrap();
        for text in [input["content"].as_str(), input["edits"][0]["new_string"].as_str(), event.result.as_deref()] {
            let text = text.unwrap();
            assert!(text.len() < WIRE_TEXT_MAX + 1024, "{}", text.len());
            let (start, notice) = text.split_at(WIRE_TEXT_MAX - 1);
            assert!(start.bytes().all(|b| b == b'a'));
            assert!(notice.contains("[cortado pelo Hangar"), "{notice}");
        }
        assert_eq!((&input["file_path"], &input["replace_all"]), (&json!("/a.txt"), &json!(true)));
    }

    fn sent(line: &str) -> Vec<ChatEvent> {
        let value = pyjson::loads_lossless(line).unwrap();
        clip_page(crate::parse_claude_object(value.as_object().unwrap()), None)
    }

    #[test]
    fn a_shrunk_line_sends_the_same_events_as_the_whole_one() {
        // Os ciclos têm tamanhos ímpares para o corte cair em lugares diferentes de cada sequência.
        for cycle in ["linha\\n\\\"aspas\\\" \\\\ ", "a\\u0000\\u0001", "é\\u00e9€\\u20ac", "😀\\ud83d\\ude00x", "\\ud800solto", "texto puro, sem escape "] {
            let body = cycle.repeat(GIANT_TEXT / cycle.len() + 7);
            let call = format!(r#"{{"type":"assistant","uuid":"w","timestamp":"2026-10-23T12:00:02Z","message":{{"id":"m","role":"assistant","content":[{{"type":"text","text":"antes"}},{{"type":"tool_use","id":"t","name":"Edit","input":{{"file_path":"/a","edits":[{{"new_string":"{body}"}}],"replace_all":true}},"caller":{{"type":"direct"}}}}]}},"cwd":"/x"}}"#);
            let result = format!(r#"{{"type":"user","uuid":"r","isVirtual":true,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t","content":""}}]}},"toolUseResult":{{"type":"create","content":"{body}","structuredPatch":[]}}}}"#);
            for line in [call, result] {
                let small = shrink_line(&line);
                assert!(small.len() < 7 * WIRE_TEXT_MAX, "{cycle}: {}", small.len());
                assert_eq!(sent(&small), sent(&line), "{cycle}");
            }
        }
    }

    #[test]
    fn only_tool_bodies_are_shrunk() {
        let big = "a".repeat(GIANT_TEXT + 1);
        for line in [
            json!({"type":"user","uuid":"u","message":{"role":"user","content":big}}),
            json!({"type":"assistant","uuid":"a","message":{"content":[{"type":"text","text":big}]}}),
            json!({"type":"user","uuid":"o","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]},"toolUseResult":{"stdout":big}}),
            json!({"type":"user","uuid":"p","message":{"content":[]},"toolUseResult":{"structuredPatch":[{"oldStart":1,"newStart":1,"lines":[big]}]}}),
        ] {
            assert!(matches!(shrink_line(&line.to_string()), Cow::Borrowed(_)));
        }
        let cut_short = format!(r#"{{"message":{{"content":[{{"input":{{"content":"{big}"#);
        assert!(matches!(shrink_line(&cut_short), Cow::Borrowed(_)), "linha pela metade fica com o parser");
    }

    #[test]
    fn texts_up_to_the_limit_and_messages_go_whole() {
        let limit = "a".repeat(WIRE_TEXT_MAX);
        let mut event = call(json!({"content": limit}));
        event.result = Some(limit);
        event.text = Some("a".repeat(WIRE_TEXT_MAX * 2));
        assert_eq!(clip_for_wire(event.clone(), None), event);
    }

    #[test]
    fn a_giant_patch_loses_the_end_of_its_long_lines_but_no_line() {
        let patch = |lines: Vec<String>| ChatEvent { patch: Some(vec![hangar_api::chat::PatchHunk { old_start: 7, new_start: 7, lines }]), ..Default::default() };
        let whole = patch(vec!["-a".into(), format!("+{}", "b".repeat(WIRE_PATCH_MAX - 3))]);
        assert_eq!(clip_for_wire(whole.clone(), None), whole);

        let sent = clip_for_wire(patch(vec!["-a".into(), format!("+{}", "é".repeat(WIRE_PATCH_MAX))]), None).patch.unwrap();
        assert_eq!((sent[0].old_start, sent[0].lines.len(), sent[0].lines[0].as_str()), (7, 2, "-a"));
        assert!(sent[0].lines[1].starts_with("+é") && sent[0].lines[1].ends_with("[cortado pelo Hangar]") && sent[0].lines[1].len() < WIRE_PATCH_MAX);
    }
}
