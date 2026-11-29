//! Composição iterativa dos arquivos de instruções e das suas importações.
use crate::Error;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn lines(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0;
    for (offset, character) in text.char_indices() {
        if matches!(
            character,
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            let end = offset + character.len_utf8();
            result.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        result.push(&text[start..]);
    }
    result
}

fn text(path: &Path) -> Result<String, Error> {
    Ok(fs::read_to_string(path)?
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

/// Expande importações sem recursão; ciclos permanecem como texto da fonte.
/// O hospedeiro resolve importações e a identidade de cada caminho.
///
/// # Erros
/// Propaga falhas na leitura das fontes e na resolução dos caminhos.
pub fn render(
    source: &Path,
    imported: impl Fn(&str, &Path) -> Option<PathBuf>,
    resolve: impl Fn(&Path) -> Result<PathBuf, Error>,
) -> Result<Vec<u8>, Error> {
    struct Frame {
        path: PathBuf,
        lines: Vec<String>,
        next: usize,
        output: String,
    }
    let frame = |path: &Path| -> Result<Frame, Error> {
        Ok(Frame {
            path: path.into(),
            lines: lines(&text(path)?).into_iter().map(str::to_owned).collect(),
            next: 0,
            output: String::new(),
        })
    };
    let mut stack = vec![frame(source)?];
    let mut seen = BTreeSet::from([resolve(source)?]);
    loop {
        let current = stack.last_mut().unwrap();
        if current.next == current.lines.len() {
            let finished = stack.pop().unwrap();
            seen.remove(&resolve(&finished.path)?);
            if let Some(parent) = stack.last_mut() {
                parent.output.push_str(&finished.output);
                if !finished.output.ends_with('\n') {
                    parent.output.push('\n');
                }
                continue;
            }
            return Ok(finished.output.into_bytes());
        }
        let line = current.lines[current.next].clone();
        current.next += 1;
        if let Some(path) = imported(&line, current.path.parent().unwrap()) {
            let resolved = resolve(&path)?;
            if !seen.contains(&resolved) {
                let child = frame(&path)?;
                seen.insert(resolved);
                stack.push(child);
                continue;
            }
        }
        stack.last_mut().unwrap().output.push_str(&line);
    }
}
