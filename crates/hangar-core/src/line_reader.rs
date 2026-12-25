//! Leitura de JSONL linha a linha com teto de memória.
use std::io::{BufRead, Read};

/// O que `next_line` leu: uma linha inteira em `raw`, o fim sem `\n` (linha ainda sendo escrita) ou
/// uma linha maior que o teto, pulada com o tamanho dela.
pub enum Line { Full, Partial, Skipped(u64) }

/// A próxima linha até `cap` bytes; a maior é descartada até o `\n` sem guardar o resto.
pub fn next_line(rd: &mut impl BufRead, raw: &mut Vec<u8>, cap: usize) -> std::io::Result<Line> {
    raw.clear();
    let read = rd.by_ref().take(cap as u64 + 1).read_until(b'\n', raw)?;
    if raw.ends_with(b"\n") { return Ok(Line::Full); }
    if read <= cap { return Ok(Line::Partial); }
    raw.clear();
    let mut skipped = read as u64;
    loop {
        let buf = rd.fill_buf()?;
        if buf.is_empty() { return Ok(Line::Partial); }
        let (used, done) = match buf.iter().position(|b| *b == b'\n') { Some(i) => (i + 1, true), None => (buf.len(), false) };
        rd.consume(used);
        skipped += used as u64;
        if done { return Ok(Line::Skipped(skipped)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_line_is_skipped_without_being_kept() {
        // Linha acima do teto: o resto é descartado sem guardar e o offset passa dela; sem o `\n` final
        // ela ainda está sendo escrita e espera a próxima passada.
        let mut rd = std::io::Cursor::new(b"0123456789abcdef\n{\"ok\":1}\n0123456789".to_vec());
        let mut raw = Vec::new();
        assert!(matches!(next_line(&mut rd, &mut raw, 4).unwrap(), Line::Skipped(17)));
        assert!(raw.capacity() <= 64, "o resto da linha não foi guardado");
        assert!(matches!(next_line(&mut rd, &mut raw, 4).unwrap(), Line::Skipped(9)));
        assert!(matches!(next_line(&mut rd, &mut raw, 40).unwrap(), Line::Partial));
        let mut rd = std::io::Cursor::new(b"{\"ok\":1}\n".to_vec());
        assert!(matches!(next_line(&mut rd, &mut raw, 40).unwrap(), Line::Full));
        assert_eq!(raw, b"{\"ok\":1}\n");
        assert!(matches!(next_line(&mut rd, &mut raw, 40).unwrap(), Line::Partial));
    }
}
