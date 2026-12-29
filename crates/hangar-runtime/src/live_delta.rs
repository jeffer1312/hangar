//! A diferença dos quadros ao vivo do chat, para o aparelho que a anunciou (`live_delta=1`).
use bytes::Bytes;

use crate::tail::sse_frame;

const LIVE: [&str; 3] = ["preview", "pensamento", "ferramenta"];
/// Menos que isto em comum não é a mesma janela.
const SLIDE_MIN: usize = 32;
/// Cabe a janela da ferramenta com cada caractere escapado (`\\uXXXX`); a busca num texto repetitivo cresce com o quadrado disto.
const SLIDE_MAX: usize = 64 * 1024;

/// O último quadro ao vivo que uma conexão escreveu, por evento: a diferença parte dele, nunca do último produzido.
#[derive(Default)]
pub struct LiveSent([Option<Bytes>; 3]);

impl LiveSent {
    /// O que escrever no lugar de `frame`: `<evento>_delta` quando é menor, senão ele mesmo. Só o `reset` zera a base.
    pub fn encode(&mut self, frame: Bytes) -> Bytes {
        let Some((event, data)) = split(&frame) else { return frame };
        if event == "reset" {
            *self = Self::default();
            return frame;
        }
        let Some(slot) = LIVE.iter().position(|live| *live == event) else { return frame };
        // Dado em várias linhas `data:` chega ao app remontado: não serve de base.
        if data.contains('\r') {
            self.0[slot] = None;
            return frame;
        }
        let delta = self.0[slot].as_ref().and_then(split)
            .map(|(_, base)| sse_frame(&format!("{event}_delta"), &live_delta(base, data), None))
            .filter(|delta| delta.len() < frame.len());
        self.0[slot] = Some(frame.clone());
        delta.unwrap_or(frame)
    }
}

/// Evento e dado de um quadro sem `id`, como o `sse_frame` os escreve.
fn split(frame: &Bytes) -> Option<(&str, &str)> {
    let (event, data) = std::str::from_utf8(frame).ok()?.strip_prefix("event: ")?.split_once("\r\ndata: ")?;
    Some((event, data.strip_suffix("\r\n\r\n")?))
}

fn utf16_len(text: &str) -> usize { text.chars().map(char::len_utf16).sum() }

/// `{"base", "ops": [[from, del, ins], …]}`: `base` é o tamanho do dado anterior, e cada troca vale sobre o resultado da de
/// antes. Tamanhos em UTF-16, a conta do texto no app; os cortes caem entre caracteres, nunca dentro de um.
fn live_delta(base: &str, now: &str) -> String {
    let mut head = base.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    while !now.is_char_boundary(head) { head -= 1; }
    let (old, new) = (&base[head..], &now[head..]);
    let mut tail = old.bytes().rev().zip(new.bytes().rev()).take_while(|(a, b)| a == b).count();
    while !new.is_char_boundary(new.len() - tail) { tail -= 1; }
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let from = utf16_len(&base[..head]);
    let ops = if old.is_empty() && new.is_empty() {
        Vec::new()
    } else if let Some(gone) = slid(old, new) {
        let kept = &old[gone..];
        vec![(from, utf16_len(&old[..gone]), ""), (from + utf16_len(kept), 0, &new[kept.len()..])]
    } else {
        vec![(from, utf16_len(old), new)]
    };
    serde_json::json!({"base": utf16_len(base), "ops": ops}).to_string()
}

/// Quantos bytes saíram do começo quando `new` é o resto de `old` com mais texto no fim: a janela da ferramenta longa andou.
fn slid(old: &str, new: &str) -> Option<usize> {
    if old.len() > SLIDE_MAX { return None; }
    old.char_indices().map(|(at, _)| at).take_while(|at| old.len() - at >= SLIDE_MIN).find(|at| new.starts_with(&old[*at..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Como o app aplica: um par UTF-16 partido não volta a ser texto.
    fn apply(base: &str, delta: &str) -> String {
        let delta: Value = serde_json::from_str(delta).unwrap();
        let mut text: Vec<u16> = base.encode_utf16().collect();
        assert_eq!(delta["base"].as_u64(), Some(text.len() as u64));
        for op in delta["ops"].as_array().unwrap() {
            let at = |i: usize| op[i].as_u64().unwrap() as usize;
            drop(text.splice(at(0)..at(0) + at(1), op[2].as_str().unwrap().encode_utf16()));
            String::from_utf16(&text).unwrap();
        }
        String::from_utf16(&text).unwrap()
    }

    #[test]
    fn shared_cases_match_the_app() {
        let cases: Value = serde_json::from_str(include_str!("../../../packages/core/src/liveDelta.fixtures.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let (name, base, next) = (case["name"].as_str().unwrap(), case["base"].as_str().unwrap(), case["next"].as_str().unwrap());
            let delta = live_delta(base, next);
            assert_eq!(serde_json::from_str::<Value>(&delta).unwrap(), case["delta"], "{name}");
            assert_eq!(apply(base, &delta), next, "{name}");
        }
    }

    #[test]
    fn a_growing_tool_input_is_rebuilt_exactly_and_its_window_stays_small() {
        // A régua se parece com ela mesma em todo lugar: o quanto a janela andou só se acha olhando cada posição.
        let ruler = format!("{} ", "=-".repeat(300));
        for (start, end, lines, small) in [("linha ", " \"ação\" 😀\n", 600, 400), (ruler.as_str(), "\n", 60, 1_500),
            // Fora do ASCII o dado leva `\\uXXXX`, e a mesma janela pesa sete vezes mais.
            ("第", "：这一行说明没有空格，每次只多出一点点文字，用来检查窗口移动的距离。\n", 260, 1_500)] {
            let (mut sent, mut content, mut seen, mut big) = (LiveSent::default(), String::new(), String::new(), 0);
            for line in 0..lines {
                content.push_str(&format!("{start}{line}{end}"));
                let tool = hangar_claude_engine::live_buffer::live_tool_text("Write", json!({"content": content}));
                let data = json!({"text": tool}).to_string();
                let wrote = sent.encode(sse_frame("ferramenta", &data, None));
                let (event, body) = split(&wrote).unwrap();
                seen = if event == "ferramenta" { body.to_owned() } else {
                    assert_eq!(event, "ferramenta_delta");
                    apply(&seen, body)
                };
                assert_eq!(seen, data, "linha {line}");
                if line > 0 && wrote.len() >= small { big += 1; }
            }
            assert!(content.chars().count() > 9_000);
            assert_eq!(big, 1, "depois do primeiro quadro, só pesa o que vira janela");
        }
    }

    #[test]
    fn whole_frame_when_the_difference_is_not_smaller_and_after_a_reset() {
        let frame = |event: &str, text: &str| sse_frame(event, &json!({"text": text}).to_string(), None);
        let (long, longer) = ("a".repeat(200), "a".repeat(201));
        let mut sent = LiveSent::default();
        assert_eq!(sent.encode(frame("preview", &long)), frame("preview", &long));
        assert_eq!(sent.encode(frame("preview", "outro")), frame("preview", "outro"));
        assert_eq!(sent.encode(frame("preview", "")), frame("preview", ""));
        assert_eq!(sent.encode(frame("preview", &long)), frame("preview", &long));
        assert_eq!(sent.encode(frame("pensamento", &longer)), frame("pensamento", &longer), "cada evento tem a sua base");
        assert_eq!(sent.encode(frame("state", &long)), frame("state", &long));
        assert!(sent.encode(frame("preview", &longer)).starts_with(b"event: preview_delta\r\n"));
        let reset = crate::tail::reset_frame();
        assert_eq!(sent.encode(reset.clone()), reset);
        assert_eq!(sent.encode(frame("preview", &longer)), frame("preview", &longer));
    }
}
