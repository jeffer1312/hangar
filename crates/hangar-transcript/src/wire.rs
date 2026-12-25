//! O evento como vai para os aparelhos: texto gigante sai só com o começo e o aviso do corte.
//! Quem lê a conversa por dentro (transferência, busca, memória) usa o evento inteiro.
use hangar_api::chat::ChatEvent;
use serde_json::Value;

/// Teto de cada texto da chamada e do resultado, em bytes. Folgado: arquivo de código comum chega inteiro.
// ponytail: o teto é por texto, não pela página; um teto do lote inteiro se muitos eventos chegarem perto dele.
pub const WIRE_TEXT_MAX: usize = 128 * 1024;

/// `text` fica inteiro: os clientes casam a mensagem enviada com a gravada pelo texto dela.
pub fn clip_for_wire(mut event: ChatEvent) -> ChatEvent {
    if let Some(input) = &mut event.tool_input { input.values_mut().for_each(clip_value); }
    if let Some(result) = &mut event.result { clip_text(result); }
    // Sem os trechos, o cliente monta a diferença pela chamada, que traz o aviso do corte.
    if event.patch.as_ref().is_some_and(|hunks| hunks.iter().flat_map(|h| &h.lines).map(String::len).sum::<usize>() > WIRE_TEXT_MAX) {
        event.patch = None;
    }
    event
}

pub fn clip_page(events: Vec<ChatEvent>) -> Vec<ChatEvent> { events.into_iter().map(clip_for_wire).collect() }

fn clip_value(value: &mut Value) {
    match value {
        Value::String(text) => clip_text(text),
        Value::Array(items) => items.iter_mut().for_each(clip_value),
        Value::Object(fields) => fields.values_mut().for_each(clip_value),
        _ => {}
    }
}

fn clip_text(text: &mut String) {
    if text.len() <= WIRE_TEXT_MAX { return; }
    let total_kb = text.len() / 1024;
    text.truncate(text.floor_char_boundary(WIRE_TEXT_MAX));
    text.shrink_to_fit();
    text.push_str(&format!("\n\n[cortado pelo Hangar: aqui só o começo, de {total_kb} KB. O conteúdo inteiro está na conversa original, no computador.]"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(input: Value) -> ChatEvent { ChatEvent { tool_input: input.as_object().cloned(), ..Default::default() } }

    #[test]
    fn giant_texts_keep_the_start_and_say_they_were_cut() {
        // O caractere de 2 bytes começa no último byte do teto: o corte não pode parti-lo.
        let giant = format!("{}{}", "a".repeat(WIRE_TEXT_MAX - 1), "é".repeat(WIRE_TEXT_MAX));
        let mut event = call(json!({"file_path": "/a.txt", "content": giant, "edits": [{"new_string": giant}], "replace_all": true}));
        event.result = Some(giant.clone());
        let event = clip_for_wire(event);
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

    #[test]
    fn texts_up_to_the_limit_and_messages_go_whole() {
        let limit = "a".repeat(WIRE_TEXT_MAX);
        let mut event = call(json!({"content": limit}));
        event.result = Some(limit);
        event.text = Some("a".repeat(WIRE_TEXT_MAX * 2));
        assert_eq!(clip_for_wire(event.clone()), event);
    }

    #[test]
    fn a_giant_patch_leaves_the_diff_to_the_clipped_call() {
        let patch = |line: String| Some(vec![hangar_api::chat::PatchHunk { old_start: 1, new_start: 1, lines: vec![line] }]);
        let small = ChatEvent { patch: patch("+x".into()), ..Default::default() };
        assert_eq!(clip_for_wire(small.clone()), small);
        assert_eq!(clip_for_wire(ChatEvent { patch: patch("+".repeat(WIRE_TEXT_MAX + 1)), ..Default::default() }).patch, None);
    }
}
