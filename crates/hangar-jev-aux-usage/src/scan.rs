//! O `usage` de uma resposta em streaming (SSE): vem num pedaço `data:` perto do fim, e os pedaços chegam
//! cortados em qualquer ponto.

use serde_json::Value;

use crate::{Counts, counts_of};

/// Linha maior que isto não é um pedaço de `usage` (é texto do modelo): descartada sem crescer a memória.
const MAX_LINE: usize = 1 << 20;

#[derive(serde::Deserialize)]
struct Chunk {
    model: Option<String>,
    usage: Option<Value>,
}

#[derive(Default)]
pub struct StreamScan {
    line: Vec<u8>,
    skipping: bool,
    model: Option<String>,
    usage: Option<Counts>,
}

impl StreamScan {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                if !self.skipping {
                    let line = std::mem::take(&mut self.line);
                    self.line(&line);
                }
                self.line.clear();
                self.skipping = false;
            } else if !self.skipping {
                self.line.push(byte);
                if self.line.len() > MAX_LINE {
                    self.line.clear();
                    self.skipping = true;
                }
            }
        }
    }

    fn line(&mut self, line: &[u8]) {
        let Some(data) = line.strip_prefix(b"data:") else { return };
        // Só os dois campos: o texto do modelo em cada pedaço é pulado sem ser copiado.
        let Ok(chunk) = serde_json::from_slice::<Chunk>(data.trim_ascii()) else { return };
        if let Some(model) = chunk.model.filter(|m| !m.trim().is_empty())
            && self.model.as_deref() != Some(model.trim())
        {
            self.model = Some(model.trim().to_owned());
        }
        if let Some(usage) = chunk.usage.as_ref().and_then(counts_of) {
            self.usage = Some(usage);
        }
    }

    /// O último `usage` visto e o modelo, com o pedido como reserva; stream cortado antes do fim não tem `usage`.
    pub fn finish(mut self, asked: Option<&str>) -> Option<(String, Counts)> {
        if !self.skipping && !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.line(&line);
        }
        let usage = self.usage?;
        Some((self.model.or_else(|| asked.map(str::to_owned)).unwrap_or_default(), usage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = concat!(
        "data: {\"model\":\"gpt-x\",\"choices\":[{\"delta\":{\"content\":\"oi\"}}],\"usage\":null}\n\n",
        "data: {\"model\":\"gpt-x\",\"choices\":[],\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":5,",
        "\"prompt_tokens_details\":{\"cached_tokens\":8}}}\n\n",
        "data: [DONE]\n\n",
    );

    #[test]
    fn usage_is_found_whatever_the_cut_between_pieces() {
        let expected = Some(("gpt-x".to_owned(), Counts { entrada: 20, saida: 5, cache_escrita: 0, cache_leitura: 8 }));
        for size in [1, 3, 7, 64, STREAM.len()] {
            let mut scan = StreamScan::default();
            for piece in STREAM.as_bytes().chunks(size) {
                scan.feed(piece);
            }
            assert_eq!(scan.finish(Some("pedido")), expected, "pedaços de {size} bytes");
        }
    }

    #[test]
    fn a_stream_cut_before_the_usage_counts_nothing() {
        let mut scan = StreamScan::default();
        scan.feed(STREAM.split("data: {\"model\":\"gpt-x\",\"choices\":[],").next().unwrap().as_bytes());
        assert_eq!(scan.finish(Some("pedido")), None);
    }

    #[test]
    fn a_huge_line_is_skipped_without_losing_the_next_one() {
        let mut scan = StreamScan::default();
        scan.feed(b"data: ");
        scan.feed(&vec![b'a'; MAX_LINE + 10]);
        scan.feed(b"\ndata: {\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2}}\n");
        assert_eq!(scan.finish(Some("m")), Some(("m".to_owned(), Counts { entrada: 1, saida: 2, cache_escrita: 0, cache_leitura: 0 })));
    }
}
