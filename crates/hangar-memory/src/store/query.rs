//! Análise linguística, pontuação local (IDF + título + BM25 + proximidade) e gatilho de confiança
//! para busca textual local sem depender de modelo externo.

use std::collections::HashSet;

const MAX_QUERY_TERMS: usize = 12;

const STOPWORDS: &[&str] = &[
    "a", "about", "ainda", "ali", "an", "and", "antes", "ao", "aos", "apenas", "aquela", "aquele",
    "aqui", "aquilo", "are", "as", "at", "ate", "be", "been", "being", "but", "by", "can", "coisa",
    "com", "como", "consegue", "consigo", "contra", "could", "cuja", "cujo", "da", "das", "de",
    "depois", "did", "do", "does", "dos", "e", "em", "entre", "era", "essa", "essas", "esse",
    "esses", "esta", "estao", "estar", "estas", "estava", "este", "estes", "faz", "fazer", "fez",
    "foi", "for", "foram", "forma", "from", "funciona", "funcionar", "get", "had", "has", "have",
    "how", "if", "in", "into", "is", "isso", "isto", "ja", "jeito", "la", "mais", "make", "mas",
    "menos", "mesma", "mesmo", "meu", "minha", "modo", "muito", "na", "nao", "nas", "no", "nos",
    "nossa", "nosso", "not", "o", "of", "on", "onde", "or", "os", "ou", "para", "pela", "pelas",
    "pelo", "pelos", "pode", "podem", "por", "porem", "porque", "posso", "pq", "pra", "precisa",
    "preciso", "quais", "qual", "quando", "que", "quem", "quero", "sao", "se", "sem", "ser", "set",
    "seu", "should", "sim", "so", "sob", "sobre", "somente", "sua", "tambem", "tem", "ter", "that",
    "the", "these", "this", "those", "tinha", "tipo", "to", "toda", "todas", "todo", "todos", "um",
    "uma", "umas", "uns", "usa", "usando", "usar", "use", "using", "vezes", "via", "volta", "was",
    "were", "what", "when", "where", "which", "who", "why", "will", "with", "work", "works",
    "would", "yes",
];

#[derive(Clone, Debug)]
pub(super) struct QueryTerm {
    pub(super) term: String,
    pub(super) stem: Option<String>,
    pub(super) fuzzy: Vec<String>,
    pub(super) df: usize,
    pub(super) idf: f64,
}

#[derive(Clone, Debug)]
pub(super) struct ParsedQuery {
    pub(super) raw_trimmed: String,
    pub(super) whole_identifier: bool,
    pub(super) terms: Vec<QueryTerm>,
}

#[derive(Clone, Debug)]
pub(super) struct CandidateScore {
    pub(super) id: String,
    pub(super) snippet: String,
    pub(super) score: f64,
    pub(super) idf_cov: f64,
    pub(super) title_cov: f64,
    pub(super) matched: usize,
    pub(super) exact_or_stem: usize,
    pub(super) exact_id: bool,
}

/// Remove acentos comuns (PT-BR e latinos) e converte para minúsculas.
pub(super) fn normalize_fold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    // Na forma decomposta (NFD) o acento vem como marca combinante. O FTS5 descarta sem quebrar a
    // palavra só as marcas da tabela dele; as demais separam palavras lá, inclusive as que o Rust
    // conta como letra (U+0345), e aqui também.
    for ch in input.chars() {
        if fts_diacritic(ch) {
            continue;
        }
        if ('\u{0300}'..='\u{036F}').contains(&ch) {
            out.push(' ');
            continue;
        }
        for lower in ch.to_lowercase() {
            out.push(fold_char(lower));
        }
    }
    out
}

/// Mesma tabela de `sqlite3Fts5UnicodeIsdiacritic`, usada pelo `unicode61` com `remove_diacritics`.
fn fts_diacritic(c: char) -> bool {
    const LOW: u32 = 0x0802_9FDF;
    const HIGH: u32 = 0x0003_61F8;
    match u32::from(c) {
        c @ 768..=799 => LOW & (1 << (c - 768)) != 0,
        c @ 800..=817 => HIGH & (1 << (c - 800)) != 0,
        _ => false,
    }
}

/// Tokeniza em palavras alfanuméricas normalizadas (mesma fronteira do FTS5 `unicode61`).
pub(super) fn tokenize_alnum(text: &str) -> Vec<String> {
    let folded = normalize_fold(text);
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// As palavras de quatro letras ou mais que não são de ligação, sem repetir e na ordem do texto.
pub(crate) fn content_words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    tokenize_alnum(text)
        .into_iter()
        .filter(|word| word.chars().count() >= 4 && !is_stopword(word) && seen.insert(word.clone()))
        .collect()
}

/// Detecta identificadores técnicos (snake_case, camelCase, códigos com dígito, caminhos ou chaves).
pub(super) fn is_identifier_word(word: &str) -> bool {
    !word.is_empty()
        && !word.chars().any(char::is_whitespace)
        && (word.contains(['_', '/', '\\', '.', ':', '-'])
            || word.chars().any(|c| c.is_ascii_digit())
            || (word.len() >= 16 && word.bytes().all(|b| b.is_ascii_hexdigit()))
            || word.chars().skip(1).any(|c| c.is_ascii_uppercase()))
}

/// Analisa a consulta preservando identificadores, removendo stopwords e derivando raízes seguras.
pub(super) fn parse_query(raw: &str) -> ParsedQuery {
    let trimmed = raw.trim();
    let whole_identifier = !trimmed.is_empty()
        && !trimmed.chars().any(char::is_whitespace)
        && is_identifier_word(trimmed);

    let mut raw_tokens = Vec::new();
    let mut seen = HashSet::new();
    for chunk in trimmed.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | '!' | '?' | '(' | ')' | '"' | '\'' | '[' | ']' | '{' | '}')
    }) {
        if chunk.is_empty() {
            continue;
        }
        let ident = is_identifier_word(chunk);
        for part in tokenize_alnum(chunk) {
            if part.is_empty() || !seen.insert(part.clone()) {
                continue;
            }
            let stop = !ident && is_stopword(&part);
            raw_tokens.push((part, ident, stop));
        }
    }

    let mut content: Vec<(String, bool)> = raw_tokens
        .iter()
        .filter(|(t, _, stop)| !*stop && (t.chars().count() >= 2 || t.chars().all(|c| c.is_ascii_digit())))
        .map(|(t, ident, _)| (t.clone(), *ident))
        .collect();
    if content.is_empty() {
        content = raw_tokens
            .into_iter()
            .map(|(t, ident, _)| (t, ident))
            .collect();
    }
    if content.len() > MAX_QUERY_TERMS {
        content.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.0.len().cmp(&a.0.len()))
        });
        content.truncate(MAX_QUERY_TERMS);
    }

    let terms = content
        .into_iter()
        .map(|(term, identifier)| {
            let stem = if identifier {
                None
            } else {
                stem_pt_en(&term)
            };
            QueryTerm {
                term,
                stem,
                fuzzy: Vec::new(),
                df: 0,
                idf: 1.0,
            }
        })
        .collect();

    ParsedQuery {
        raw_trimmed: trimmed.to_owned(),
        whole_identifier,
        terms,
    }
}

/// Stemming conservador PT-BR e EN para expansão por prefixo FTS5 (mínimo 4 caracteres na raiz).
pub(super) fn stem_pt_en(term: &str) -> Option<String> {
    let char_len = term.chars().count();
    if char_len < 4 || term.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if char_len >= 5 {
        const RULES: &[(&str, &str, usize)] = &[
            ("acoes", "ac", 4),
            ("icoes", "ic", 4),
            ("ucoes", "uc", 4),
            ("coes", "c", 4),
            ("soes", "s", 4),
            ("acao", "ac", 4),
            ("icao", "ic", 4),
            ("ucao", "uc", 4),
            ("cao", "", 4),
            ("sao", "", 4),
            ("mentos", "ment", 4),
            ("mento", "ment", 4),
            ("aveis", "av", 4),
            ("iveis", "iv", 4),
            ("avel", "av", 4),
            ("ivel", "iv", 4),
            ("ando", "", 4),
            ("endo", "", 4),
            ("indo", "", 4),
            ("adores", "ad", 4),
            ("ador", "ad", 4),
            ("eiros", "eir", 4),
            ("eiro", "eir", 4),
            ("istas", "ist", 4),
            ("ista", "ist", 4),
            ("ais", "a", 4),
            ("eis", "e", 4),
            ("ois", "o", 4),
            ("uis", "u", 4),
            ("ns", "m", 4),
            ("res", "r", 4),
            ("zes", "z", 4),
            ("ses", "s", 4),
            ("ing", "", 4),
            ("ies", "y", 4),
            ("ed", "", 5),
            ("ar", "", 4),
            ("er", "", 4),
            ("ir", "", 4),
            ("es", "", 4),
        ];
        for &(suffix, replacement, min_stem) in RULES {
            if let Some(prefix) = term.strip_suffix(suffix) {
                let candidate = format!("{prefix}{replacement}");
                if candidate.chars().count() >= min_stem && candidate != term {
                    return Some(candidate);
                }
            }
        }
    }
    if term.ends_with('s')
        && !term.ends_with("ss")
        && !term.ends_with("us")
        && !term.ends_with("is")
        && char_len >= 5
    {
        return Some(term[..term.len() - 1].to_owned());
    }
    None
}

/// Distância Damerau-Levenshtein limitada (transposições adjacentes contam como 1).
pub(super) fn damerau_levenshtein(a: &str, b: &str, max_dist: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max_dist {
        return max_dist + 1;
    }
    let mut prev2 = vec![0usize; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        let mut row_min = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev2[j - 2] + 1);
            }
            cur[j] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if row_min > max_dist {
            return max_dist + 1;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Monta cláusula FTS5 segura para um termo (exato + prefixo da raiz + correções fuzzy).
pub(super) fn fts_clause(term: &QueryTerm) -> String {
    let mut parts = vec![format!("\"{}\"", term.term)];
    if let Some(stem) = &term.stem {
        parts.push(format!("\"{stem}\"*"));
    }
    for corr in &term.fuzzy {
        parts.push(format!("\"{corr}\""));
    }
    if parts.len() == 1 {
        parts.pop().unwrap_or_default()
    } else {
        format!("({})", parts.join(" OR "))
    }
}

/// Pontua um candidato combinando cobertura ponderada por IDF, match no título, BM25, proximidade,
/// hierarquia de camadas OKF (decisões > soluções > notas > sessões/inbox), recência e autoridade no grafo.
#[allow(clippy::too_many_arguments)]
pub(super) fn score_candidate(
    parsed: &ParsedQuery,
    id: String,
    title: &str,
    body: &str,
    evidence: Option<&str>,
    pinned: bool,
    kind: Option<&str>,
    updated_at: Option<&str>,
    backlinks: usize,
    now_ts: i64,
    bm25_pos: f64,
    snippet: String,
) -> CandidateScore {
    let title_words = tokenize_alnum(title);
    let mut body_words = tokenize_alnum(body);
    if let Some(ev) = evidence {
        body_words.extend(tokenize_alnum(ev));
    }
    let title_set: HashSet<&str> = title_words.iter().map(String::as_str).collect();
    let mut all_set: HashSet<&str> = title_set.clone();
    all_set.extend(body_words.iter().map(String::as_str));

    let total_idf: f64 = parsed.terms.iter().map(|t| t.idf).sum();
    let mut idf_hit = 0.0;
    let mut title_idf_hit = 0.0;
    let mut matched = 0usize;
    let mut exact_or_stem = 0usize;

    for term in &parsed.terms {
        let tq = term_match_quality(term, &title_set);
        let bq = term_match_quality(term, &all_set);
        let q = tq.max(bq);
        if q > 0.0 {
            matched += 1;
            idf_hit += term.idf * q;
            if q >= 0.85 {
                exact_or_stem += 1;
            }
        }
        if tq > 0.0 {
            title_idf_hit += term.idf * tq;
        }
    }

    let idf_cov = if total_idf > 0.0 {
        idf_hit / total_idf
    } else {
        0.0
    };
    let title_cov = if total_idf > 0.0 {
        title_idf_hit / total_idf
    } else {
        0.0
    };
    let bm25_norm = bm25_pos / (bm25_pos + 12.0);
    let prox = proximity_score(&parsed.terms, &title_words)
        .max(0.7 * proximity_score(&parsed.terms, &body_words));
    let exact_id = id == parsed.raw_trimmed;
    let pin_bonus = if pinned { 0.03 } else { 0.0 };
    let (tier_bonus, half_life_days) = match kind {
        Some("decision") => (0.025, 180.0),
        Some("solution") => (0.015, 90.0),
        Some("summary" | "inbox") => (-0.020, 30.0),
        Some("note") => (0.0, 90.0),
        _ if id.starts_with("decisions/") => (0.025, 180.0),
        _ if id.starts_with("solutions/") => (0.015, 90.0),
        _ if id.starts_with("sessions/") || id.starts_with("inbox/") => (-0.020, 30.0),
        _ => (0.0, 90.0),
    };
    let recency_bonus = updated_at
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map_or(0.0, |dt| {
            let age_days = ((now_ts - dt.timestamp()).max(0) as f64) / 86_400.0;
            0.030 / (1.0 + age_days / half_life_days)
        });
    let graph_bonus = if backlinks > 0 {
        0.020 * ((backlinks as f64).ln_1p() / 3.0).min(1.0)
    } else {
        0.0
    };
    let exact_id_bonus = if exact_id { 10.0 } else { 0.0 };

    let score = 0.48 * idf_cov
        + 0.24 * title_cov
        + 0.18 * bm25_norm
        + 0.10 * prox
        + pin_bonus
        + tier_bonus
        + recency_bonus
        + graph_bonus
        + exact_id_bonus;

    CandidateScore {
        id,
        snippet,
        score,
        idf_cov,
        title_cov,
        matched,
        exact_or_stem,
        exact_id,
    }
}

/// Decide se o resultado local tem confiança suficiente para evitar uma chamada externa ao Qwen.
pub(super) fn is_confident(parsed: &ParsedQuery, ranked: &[CandidateScore]) -> bool {
    let Some(top) = ranked.first() else {
        return false;
    };
    if top.exact_id {
        return true;
    }
    if parsed.whole_identifier && top.idf_cov >= 0.90 {
        return true;
    }
    let n_terms = parsed.terms.len();
    let gap = ranked
        .get(1)
        .map_or(1.0, |second| top.score - second.score);
    match n_terms {
        0 => true,
        1 => top.title_cov >= 0.80 && top.exact_or_stem >= 1,
        2 => {
            top.idf_cov >= 0.80
                && top.matched == 2
                && (top.title_cov >= 0.35 || gap >= 0.08)
        }
        _ => {
            let min_matched = ((n_terms * 3).div_ceil(5)).max(2);
            top.idf_cov >= 0.72
                && top.matched >= min_matched
                && top.exact_or_stem >= 2
                && (top.title_cov >= 0.30 || (top.idf_cov >= 0.85 && gap >= 0.06))
        }
    }
}

/// Limite superior exclusivo para busca por prefixo lexicográfico em `notes_vocab`.
pub(super) fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        if let Some(next) = char::from_u32(u32::from(last).saturating_add(1)) {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

fn fold_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

fn term_match_quality(term: &QueryTerm, words: &HashSet<&str>) -> f64 {
    if words.contains(term.term.as_str()) {
        return 1.0;
    }
    if let Some(stem) = &term.stem
        && words.iter().any(|w| w.starts_with(stem.as_str()))
    {
        return 0.85;
    }
    if term.fuzzy.iter().any(|c| words.contains(c.as_str())) {
        return 0.78;
    }
    0.0
}

fn proximity_score(terms: &[QueryTerm], words: &[String]) -> f64 {
    if terms.len() < 2 || words.is_empty() {
        return 0.0;
    }
    let positions: Vec<Vec<usize>> = terms
        .iter()
        .map(|t| {
            words
                .iter()
                .enumerate()
                .filter_map(|(i, w)| {
                    let hit = w == &t.term
                        || t.stem.as_deref().is_some_and(|s| w.starts_with(s))
                        || t.fuzzy.iter().any(|c| c == w);
                    hit.then_some(i)
                })
                .collect()
        })
        .collect();
    let mut near = 0usize;
    for pair in positions.windows(2) {
        let (p1, p2) = (&pair[0], &pair[1]);
        if p1.is_empty() || p2.is_empty() {
            continue;
        }
        let mut j = 0usize;
        for &a in p1 {
            while j < p2.len() && p2[j] + 5 < a {
                j += 1;
            }
            if j < p2.len() && p2[j].abs_diff(a) <= 5 {
                near += 1;
                break;
            }
        }
    }
    near as f64 / (terms.len() - 1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_list_is_sorted_for_binary_search() {
        assert!(STOPWORDS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn parse_query_drops_stopwords_preserves_identifiers_and_folds_accents() {
        let parsed = parse_query("Como funciona a publicação de build no pBuilder?");
        let terms: Vec<&str> = parsed.terms.iter().map(|t| t.term.as_str()).collect();
        assert_eq!(terms, vec!["publicacao", "build", "pbuilder"]);
        assert!(!parsed.whole_identifier);
        assert_eq!(parsed.terms[2].stem, None, "identificador não perde o sufixo");
        assert_eq!(parsed.terms[0].stem.as_deref(), Some("publicac"));

        let ident = parse_query("CONVERT_IMPLICIT");
        assert!(ident.whole_identifier);
        assert_eq!(ident.terms.len(), 2);
    }

    #[test]
    fn decomposed_accents_fold_like_precomposed_ones() {
        let decomposed = "a\u{0063}\u{0327}a\u{0303}o";
        assert_eq!(tokenize_alnum(decomposed), vec!["acao"]);
        assert_eq!(tokenize_alnum("ação"), vec!["acao"]);
        assert_eq!(tokenize_alnum("chave_api"), vec!["chave", "api"]);
        // Fora da tabela do FTS5 a marca separa as palavras, como no índice.
        assert_eq!(tokenize_alnum("foo\u{0338}bar"), vec!["foo", "bar"]);
        assert_eq!(tokenize_alnum("foo\u{0301}bar"), vec!["foobar"]);
    }

    #[test]
    fn parse_query_keeps_tokens_when_query_has_only_stopwords() {
        let parsed = parse_query("como usar");
        let terms: Vec<&str> = parsed.terms.iter().map(|t| t.term.as_str()).collect();
        assert_eq!(terms, vec!["como", "usar"]);
    }

    #[test]
    fn stem_pt_en_handles_plurals_and_inflections_conservatively() {
        assert_eq!(stem_pt_en("certificados").as_deref(), Some("certificado"));
        assert_eq!(stem_pt_en("servidores").as_deref(), Some("servidor"));
        assert_eq!(stem_pt_en("credenciais").as_deref(), Some("credencia"));
        assert_eq!(stem_pt_en("mensagens").as_deref(), Some("mensagem"));
        assert_eq!(stem_pt_en("quadros").as_deref(), Some("quadro"));
        // A raiz de três letras de `docs` casaria `doctorate` por prefixo.
        assert_eq!(stem_pt_en("docs"), None);
        assert_eq!(stem_pt_en("pss"), None);
        assert_eq!(stem_pt_en("pm2"), None);
    }

    #[test]
    fn damerau_levenshtein_matches_typos_within_budget() {
        assert_eq!(damerau_levenshtein("authetik", "authentik", 2), 1);
        assert_eq!(damerau_levenshtein("madexept", "madexcept", 2), 1);
        assert_eq!(damerau_levenshtein("ab", "ba", 1), 1);
        assert!(damerau_levenshtein("abcdef", "zzzzzz", 2) > 2);
    }
}
