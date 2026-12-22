//! A conversa falada do `agy` (`/voice live`): o `voice_chats/<conversa>.json` que o CLI grava (`Account::voice_chat_path`),
//! com cada conversa falada (`chats`) e as falas transcritas dela, de quem fala (`ROLE_USER`) e da voz (`ROLE_VOICE`).
//! O `ROLE_HANDOFF` marca a passagem ao agente e não tem texto.
use serde_json::Value;

use crate::py;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceSpeaker {
    Person,
    Voice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceLine {
    pub speaker: VoiceSpeaker,
    pub text: String,
    /// Desde o começo da primeira conversa falada do arquivo.
    pub offset_ms: i64,
}

/// O que o arquivo traz das conversas faladas.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VoiceChat {
    /// Só as falas finais, na ordem.
    pub lines: Vec<VoiceLine>,
    /// A última conversa falada já fechou (`stoppedAt`): o `agy` não acrescenta mais nada a ela.
    pub stopped: bool,
}

/// As falas do arquivo. Numa conversa ainda aberta a última fala pode estar crescendo (a transcrição de quem fala, ou a
/// voz no meio da frase): só conta a fala que já tem outra depois dela. Arquivo ilegível não traz fala nenhuma.
#[must_use]
pub fn voice_chat(text: &str) -> VoiceChat {
    let Ok(value) = serde_json::from_str::<Value>(text) else { return VoiceChat::default() };
    let chats = value["chats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let start = chats.iter().find_map(|chat| seconds(&chat["startedAt"]));
    let mut lines = Vec::new();
    for chat in chats {
        let stopped = chat["stoppedAt"].as_str().is_some();
        let said = chat["lines"].as_array().map(Vec::as_slice).unwrap_or_default();
        let finals = if stopped { said } else { &said[..said.len().saturating_sub(1)] };
        for line in finals {
            let speaker = match line["role"].as_str() {
                Some("ROLE_USER") => VoiceSpeaker::Person,
                Some("ROLE_VOICE") => VoiceSpeaker::Voice,
                _ => continue,
            };
            let text = line["text"].as_str().map(str::trim).unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            let offset_ms = match (start, seconds(&line["time"])) {
                (Some(start), Some(at)) => ((at - start) * 1000.0).round().max(0.0) as i64,
                _ => 0,
            };
            lines.push(VoiceLine { speaker, text: text.to_owned(), offset_ms });
        }
    }
    VoiceChat { lines, stopped: chats.last().is_some_and(|chat| chat["stoppedAt"].as_str().is_some()) }
}

/// Segundos desde 1970 de uma hora RFC 3339 do `agy` (com `Z` e até nanossegundos).
fn seconds(value: &Value) -> Option<f64> {
    value.as_str().and_then(py::iso_timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-voice/voice_chat.json");
        std::fs::read_to_string(path).unwrap()
    }

    /// A conversa falada fechada: as falas de cada lado na ordem, com o tempo desde o começo dela; a passagem ao agente e a
    /// fala em branco ficam fora.
    #[test]
    fn a_stopped_voice_chat_gives_every_final_line_of_both_sides() {
        let chat = voice_chat(&fixture());
        assert!(chat.stopped);
        let lines: Vec<(VoiceSpeaker, &str, i64)> = chat.lines.iter().map(|line| (line.speaker, line.text.as_str(), line.offset_ms)).collect();
        assert_eq!(lines, [
            (VoiceSpeaker::Person, "Oi, aqui é o Bruno.", 16_276),
            (VoiceSpeaker::Voice, "Olá, Bruno! Qual é o recado?", 16_316),
            (VoiceSpeaker::Person, "O servidor da loja caiu, pede para ele me ligar.", 29_164),
            (VoiceSpeaker::Voice, "Anotado: o servidor da loja caiu e você pede retorno. O recado chega a ele.", 34_760),
        ]);
    }

    /// Na conversa ainda aberta, a última fala pode estar no meio: só entram as que já têm outra depois.
    #[test]
    fn the_last_line_of_an_open_voice_chat_is_left_out() {
        let open = json!({"chats": [{"startedAt": "2026-12-20T13:45:07Z", "lines": [
            {"role": "ROLE_USER", "text": "Pede para ele me ligar", "time": "2026-12-20T13:45:09Z"},
            {"role": "ROLE_VOICE", "text": "Anot", "time": "2026-12-20T13:45:10Z"},
        ]}]});
        let chat = voice_chat(&open.to_string());
        assert!(!chat.stopped);
        assert_eq!(chat.lines, [VoiceLine { speaker: VoiceSpeaker::Person, text: "Pede para ele me ligar".into(), offset_ms: 2_000 }]);
        assert_eq!(voice_chat("{}"), VoiceChat::default());
        assert_eq!(voice_chat("não é json"), VoiceChat::default());
    }
}
