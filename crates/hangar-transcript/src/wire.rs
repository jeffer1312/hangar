//! O evento como vai para os aparelhos: texto gigante sai só com o começo e o aviso do corte.
//! Quem lê a conversa por dentro (transferência, busca, memória) usa o evento inteiro.
use hangar_api::chat::ChatEvent;
use serde_json::Value;

/// Teto de cada texto da chamada e do resultado, em bytes. Folgado: arquivo de código comum chega inteiro.
// ponytail: o teto é por texto, não pela página; um teto do lote inteiro se muitos eventos chegarem perto dele.
const WIRE_TEXT_MAX: usize = 128 * 1024;
/// Teto da soma das linhas do `patch`, que leva os dois lados da edição.
const WIRE_PATCH_MAX: usize = 4 * WIRE_TEXT_MAX;

/// `text` fica inteiro: os clientes casam a mensagem enviada com a gravada pelo texto dela.
pub fn clip_for_wire(mut event: ChatEvent) -> ChatEvent {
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
    fn a_giant_patch_loses_the_end_of_its_long_lines_but_no_line() {
        let patch = |lines: Vec<String>| ChatEvent { patch: Some(vec![hangar_api::chat::PatchHunk { old_start: 7, new_start: 7, lines }]), ..Default::default() };
        let whole = patch(vec!["-a".into(), format!("+{}", "b".repeat(WIRE_PATCH_MAX - 3))]);
        assert_eq!(clip_for_wire(whole.clone()), whole);

        let sent = clip_for_wire(patch(vec!["-a".into(), format!("+{}", "é".repeat(WIRE_PATCH_MAX))])).patch.unwrap();
        assert_eq!((sent[0].old_start, sent[0].lines.len(), sent[0].lines[0].as_str()), (7, 2, "-a"));
        assert!(sent[0].lines[1].starts_with("+é") && sent[0].lines[1].ends_with("[cortado pelo Hangar]") && sent[0].lines[1].len() < WIRE_PATCH_MAX);
    }
}
