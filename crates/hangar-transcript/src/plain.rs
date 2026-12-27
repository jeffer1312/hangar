//! Texto de mensagem sem marcação, para prévias e resumos.
use std::sync::LazyLock;

use regex::Regex;

use crate::py::{is_space, py_re};

// archive.py:90-92
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| py_re(r"\[([^\]]+)\]\([^)]*\)"));
static MD_MARK: LazyLock<Regex> = LazyLock::new(|| py_re(r"[*_`~]{1,3}"));
static MD_START: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?m)^\s{0,3}(?:[#>]+\s*|[-*+]\s+|\d+\.\s+)"));

/// `archive._texto_simples`: tira link, início de bloco e marcação do markdown, junta os espaços.
pub fn plain_text(text: &str) -> String {
    let text = MD_LINK.replace_all(text, "${1}");
    let text = MD_START.replace_all(&text, "");
    let text = MD_MARK.replace_all(&text, "");
    text.split(is_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}
