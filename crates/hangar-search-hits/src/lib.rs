//! Correspondência, trechos e ordenação dos resultados de busca de conversas.
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use memchr::memmem;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use hangar_core::pycompat::py;

pub const MAX_HITS: usize = 50;
const MAX_QUERY_CHARS: usize = 200;
const SNIPPET_CHARS: usize = 240;

// Trechos que o parser apaga ou monta (lembrete, colado, imagem, recado com o nome da sessão, colega,
// ANSI do Pi): o texto da mensagem tem o que a linha crua não tem contínuo, e só o parser da linha diz.
const REWRITTEN: [&[u8]; 7] = [
    b"<system-reminder",
    b"<pasted_content",
    b"[image #",
    b"<teammate-message",
    b"<cross-session-message",
    b"\"peer\"",
    b"\x1b",
];

/// Um trecho achado: os 10 campos do Python mais agente e conta (N1).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub project: String,
    pub session_id: String,
    pub session_name: Option<String>,
    pub cwd: Option<String>,
    pub line: String,
    pub mtime: f64,
    pub live: bool,
    pub role: Option<String>,
    pub event_id: Option<String>,
    pub ts: Option<f64>,
    pub provider: String,
    pub conta: String,
    pub config_dir: Option<String>,
    pub codex_account: Option<String>,
    /// Todos os termos aparecem como palavra inteira na mensagem (D28).
    pub whole: bool,
    /// Nome da sessão ao ser fechada (D29).
    pub name: Option<String>,
    /// 1ª mensagem do usuário da conversa (D29).
    pub preview: Option<String>,
}

/// Os termos dobrados, prontos para procurar nas linhas e mensagens.
pub struct Needles(Vec<memmem::Finder<'static>>);

impl Needles {
    pub fn new(folded: &[String]) -> Self {
        Self(
            folded
                .iter()
                .map(|t| memmem::Finder::new(t.as_bytes()).into_owned())
                .collect(),
        )
    }

    /// Todos os termos ocorrem no texto já dobrado.
    pub fn matches(&self, folded: &[u8]) -> bool {
        self.0.iter().all(|n| n.find(folded).is_some())
    }

    /// Pré-filtro da linha JSON: `None` exige o parser que reescreve a mensagem.
    /// O chamador aplica o teto de linha do próprio parser antes desta consulta.
    pub fn prefilter(&self, raw: &[u8], buf: &mut Vec<u8>) -> Option<bool> {
        if fold_json(raw, buf) {
            if self.matches(buf) {
                return Some(true);
            }
            let rewritten = REWRITTEN.iter().any(|m| memmem::find(buf, m).is_some())
                // O Codex junta os blocos de texto sem separador.
                || memmem::find_iter(buf, b"_text\"").nth(1).is_some();
            if !rewritten {
                return Some(false);
            }
        }
        None
    }
}

/// Palavras da busca: minúsculas, cortadas em 200 caracteres, sem repetir, na ordem.
pub fn terms(q: &str) -> Vec<String> {
    let lower: String = q.to_lowercase().chars().take(MAX_QUERY_CHARS).collect();
    let mut out: Vec<String> = Vec::new();
    for word in lower.split(py::is_space).filter(|w| !w.is_empty()) {
        if !out.iter().any(|o| o == word) {
            out.push(word.to_owned());
        }
    }
    out
}

/// Janela legível em volta do 1º termo: sem quebras, sem cortar palavra, `…` no lado cortado.
pub fn snippet(text: &str, terms: &[String]) -> String {
    let joined = text
        .split(py::is_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let chars: Vec<char> = joined.chars().collect();
    if chars.len() <= SNIPPET_CHARS {
        return joined;
    }
    // Posição achada no texto em minúsculas, levada ao caractere do original: minúscula que alarga
    // (`İ` vira dois) deixaria o índice além do fim.
    let origin: Vec<usize> = chars
        .iter()
        .enumerate()
        .flat_map(|(k, c)| std::iter::repeat_n(k, c.to_lowercase().count()))
        .collect();
    let i = terms
        .first()
        .and_then(|t| find(&joined.to_lowercase().chars().collect::<Vec<_>>(), t))
        .and_then(|at| origin.get(at).copied())
        .unwrap_or(0);
    let mut start = i.saturating_sub(60);
    if start > 0 {
        if let Some(space) = (start..chars.len())
            .find(|&k| chars[k] == ' ')
            .filter(|&s| s < i)
        {
            start = space + 1;
        }
    }
    let mut end = start + SNIPPET_CHARS;
    if end < chars.len() {
        if let Some(space) = (start..end)
            .rev()
            .find(|&k| chars[k] == ' ')
            .filter(|&s| s > i)
        {
            end = space;
        }
    }
    let body: String = chars[start..end.min(chars.len())].iter().collect();
    format!(
        "{}{body}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" }
    )
}

/// Todos os termos dobrados aparecem em `text` como palavra inteira: com a dobra de `fold`, e
/// fronteira no começo, no fim ou em caractere que não é letra nem dígito.
pub fn whole(text: &str, folded: &[String]) -> bool {
    whole_in_folded(&fold(text), folded)
}

/// Confere as fronteiras quando o texto e os termos já estão dobrados.
pub fn whole_in_folded(text: &str, folded: &[String]) -> bool {
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    folded.iter().all(|t| {
        if t.is_empty() {
            return true;
        }
        let mut from = 0;
        while let Some(at) = text[from..].find(t.as_str()).map(|k| from + k) {
            if edge(text[..at].chars().next_back()) && edge(text[at + t.len()..].chars().next()) {
                return true;
            }
            from = at + text[at..].chars().next().map_or(1, char::len_utf8);
        }
        false
    })
}

/// Remove repetições e ordena os trechos, priorizando as conversas encontradas pelo nome.
pub fn rank(hits: Vec<Hit>, named: &HashSet<String>, limit: usize) -> Vec<Hit> {
    let mut hits = order(without_repeats(hits), usize::MAX);
    hits.sort_by_key(|h| !named.contains(&h.session_id));
    hits.truncate(limit);
    hits
}

/// Minúsculas e sem marca combinante: o que o índice ignora na correspondência.
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Ordena os trechos pela data da conversa, da mais nova para a mais antiga.
pub fn by_mtime(hits: &mut [Hit]) {
    hits.sort_by(|a, b| {
        b.mtime
            .partial_cmp(&a.mtime)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

fn find(hay: &[char], needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len())
        .position(|w| w == needle.as_slice())
}

/// D28: conversas com algum trecho de palavra inteira primeiro, cada grupo da mais nova para a mais
/// velha; dentro da conversa os inteiros antes, na ordem em que vieram. Corta em `limit`.
fn order(mut hits: Vec<Hit>, limit: usize) -> Vec<Hit> {
    fn conv(h: &Hit) -> (&str, &str, u64) {
        (&h.project, &h.session_id, h.mtime.to_bits())
    }
    let led: HashSet<(String, String, u64)> = hits
        .iter()
        .filter(|h| h.whole)
        .map(|h| {
            let (p, s, m) = conv(h);
            (p.to_owned(), s.to_owned(), m)
        })
        .collect();
    let is_led =
        |h: &Hit| led.contains(&(h.project.clone(), h.session_id.clone(), h.mtime.to_bits()));
    hits.sort_by(|a, b| {
        is_led(b)
            .cmp(&is_led(a))
            .then(
                b.mtime
                    .partial_cmp(&a.mtime)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then_with(|| conv(a).cmp(&conv(b)))
            .then(b.whole.cmp(&a.whole))
    });
    hits.truncate(limit);
    hits
}

/// `fold` da linha inteira com os escapes do JSON resolvidos: o texto de cada string aparece nela
/// contínuo, como o parser o entrega. `false`: surrogate solto, que o parser troca por outro caractere.
fn fold_json(raw: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let text = String::from_utf8_lossy(raw);
    let b = text.as_bytes();
    let hex = |at: usize| {
        b.get(at..at + 4)
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())
    };
    let mut i = 0;
    while i < b.len() {
        // ASCII sem escape, a maior parte da linha: copiado em bloco.
        let plain = b[i..]
            .iter()
            .position(|&c| c == b'\\' || !c.is_ascii())
            .unwrap_or(b.len() - i);
        out.extend(b[i..i + plain].iter().map(u8::to_ascii_lowercase));
        i += plain;
        if i == b.len() {
            break;
        }
        let c = match (b[i], b.get(i + 1)) {
            (b'\\', Some(b'u')) => match hex(i + 2) {
                Some(hi @ 0xD800..=0xDBFF) => match (b.get(i + 6..i + 8), hex(i + 8)) {
                    (Some(br"\u"), Some(lo @ 0xDC00..=0xDFFF)) => {
                        let c = char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00));
                        i += 12;
                        c
                    }
                    _ => return false,
                },
                Some(0xDC00..=0xDFFF) => return false,
                Some(code) => {
                    i += 6;
                    char::from_u32(code)
                }
                None => {
                    i += 1;
                    Some('\\')
                }
            },
            (b'\\', Some(&e)) if e.is_ascii() => {
                i += 2;
                Some(match e {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'b' => '\u{8}',
                    b'f' => '\u{c}',
                    _ => e as char,
                })
            }
            (b'\\', _) => {
                i += 1;
                Some('\\')
            }
            _ => {
                let c = text[i..].chars().next();
                i += c.map_or(1, char::len_utf8);
                c
            }
        };
        match c {
            Some(c) if c.is_ascii() => out.push(c.to_ascii_lowercase() as u8),
            Some(c) => unicode_normalization::char::decompose_canonical(c, |d| {
                if !unicode_normalization::char::is_combining_mark(d) {
                    for l in d.to_lowercase() {
                        out.extend_from_slice(l.encode_utf8(&mut [0; 4]).as_bytes());
                    }
                }
            }),
            None => {}
        }
    }
    true
}

/// O mesmo trecho em duas pastas de projeto (sessão que mudou de pasta) fica uma vez, o mais novo.
fn without_repeats(hits: Vec<Hit>) -> Vec<Hit> {
    let mut seen = HashSet::new();
    hits.into_iter()
        .filter(|h| seen.insert((h.session_id.clone(), h.event_id.clone())))
        .collect()
}
