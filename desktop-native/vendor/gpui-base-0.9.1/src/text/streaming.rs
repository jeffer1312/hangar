//! Incremental block-level Markdown splitting and bounded LRU syntax-highlight cache
//! for streaming responses in `TextViewState`.

use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

use gpui::{HighlightStyle, SharedString};

use crate::text::{CodeBlockHighlighterFn, node::BlockNode};

/// Teto de entradas no cache LRU global de destaques de blocos de código.
const CODE_HIGHLIGHT_CACHE_MAX_ENTRIES: usize = 128;
/// Teto de memória aproximada (texto + intervalos) retida pelo cache LRU de destaques.
const CODE_HIGHLIGHT_CACHE_MAX_BYTES: usize = 2 * 1024 * 1024;
/// Bloco individual maior que este limite não entra no cache para não expulsar os demais.
const CODE_HIGHLIGHT_MAX_SINGLE_CODE_BYTES: usize = 128 * 1024;

/// Estatísticas de parsing incremental acumuladas por uma `TextViewState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamingParseStats {
    pub total_parses: usize,
    pub incremental_parses: usize,
    pub full_parses: usize,
    pub reused_blocks: usize,
    pub reparsed_blocks: usize,
}

/// Estatísticas globais do cache LRU de syntax highlighting de blocos de código.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeHighlightCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub entries: usize,
    pub bytes: usize,
}

/// Estado de containers abertos ao longo do prefixo já validado de um documento Markdown.
///
/// Mantido entre passos do streaming para validar novas fronteiras em tempo proporcional
/// apenas ao trecho novo (`O(delta)`), sem re-escanear o documento desde o byte zero.
#[derive(Clone, Debug)]
pub(crate) struct BlockScannerState {
    fence: Option<(u8, usize)>,
    html_end_marker: Option<HtmlBlockEnd>,
    frontmatter: Option<(u8, usize)>,
    at_start: bool,
    scanned_len: usize,
}

impl Default for BlockScannerState {
    fn default() -> Self {
        Self {
            fence: None,
            html_end_marker: None,
            frontmatter: None,
            at_start: true,
            scanned_len: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlBlockEnd {
    Literal(&'static str),
    ClosingTag(&'static str),
}

struct HighlightCacheEntry {
    highlighter: Weak<CodeBlockHighlighterFn>,
    lang: Option<SharedString>,
    meta: Option<SharedString>,
    code: SharedString,
    styles: Arc<[(Range<usize>, HighlightStyle)]>,
    approx_bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct CodeHighlightCache {
    entries: HashMap<u64, Vec<HighlightCacheEntry>>,
    total_entries: usize,
    total_bytes: usize,
    tick: u64,
}

static CODE_HIGHLIGHT_CACHE: OnceLock<Mutex<CodeHighlightCache>> = OnceLock::new();
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
static CACHE_EVICTIONS: AtomicU64 = AtomicU64::new(0);

impl BlockScannerState {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.fence.is_some() || self.html_end_marker.is_some() || self.frontmatter.is_some()
    }

    /// Avança o estado de containers até `target_offset` (que deve estar em início de linha
    /// ou no fim da string). Se `target_offset` recuou antes de `scanned_len`, reinicia do zero.
    pub(crate) fn advance_to(
        &mut self,
        source: &str,
        target_offset: usize,
        frontmatter_enabled: bool,
    ) {
        let target = target_offset.min(source.len());
        if target < self.scanned_len {
            self.reset();
        }
        if target == self.scanned_len {
            return;
        }
        let slice = &source[self.scanned_len..target];
        for line in slice.split_inclusive('\n') {
            self.feed_line(line, frontmatter_enabled);
        }
        self.scanned_len = target;
    }

    fn feed_line(&mut self, raw_line: &str, frontmatter_enabled: bool) {
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let is_first_line = self.at_start;
        self.at_start = false;

        if let Some((marker, len)) = self.frontmatter {
            if is_closing_frontmatter(line, marker, len) {
                self.frontmatter = None;
            }
            return;
        }

        if is_first_line
            && frontmatter_enabled
            && let Some(fm) = parse_opening_frontmatter(line)
        {
            self.frontmatter = Some(fm);
            return;
        }

        if let Some((marker, len)) = self.fence {
            if is_closing_fence(line, marker, len) {
                self.fence = None;
            }
            return;
        }

        if let Some(end_marker) = self.html_end_marker {
            if html_end_matches(line, end_marker) {
                self.html_end_marker = None;
            }
            return;
        }

        if let Some(opening) = parse_opening_fence(line) {
            self.fence = Some(opening);
            return;
        }

        if let Some(end_marker) = parse_opening_html_block(line)
            && !html_end_matches(line, end_marker)
        {
            self.html_end_marker = Some(end_marker);
        }
    }
}

/// Comprimento em bytes do maior prefixo comum entre `a` e `b`, alinhado em fronteira UTF-8.
pub(crate) fn common_prefix_len(a: &str, b: &str) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let min_len = ab.len().min(bb.len());

    // Compara blocos de 8 bytes primeiro para reduzir o custo em mensagens extensas.
    let mut i = 0;
    while i + 8 <= min_len && ab[i..i + 8] == bb[i..i + 8] {
        i += 8;
    }
    while i < min_len && ab[i] == bb[i] {
        i += 1;
    }
    while i > 0 && !a.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Encontra o maior prefixo de blocos já parseados em `prev_blocks` que permanece 100% imutável
/// ao trocar `prev_source` por `new_source`, dado que ambos coincidem nos primeiros `common_prefix`
/// bytes.
///
/// Retorna `Some((keep_blocks, tail_start))`, onde `prev_blocks[..keep_blocks]` podem ser
/// reaproveitados diretamente e apenas `&new_source[tail_start..]` precisa ser re-parseado.
pub(crate) fn find_stable_prefix(
    prev_source: &str,
    prev_blocks: &[BlockNode],
    new_source: &str,
    common_prefix: usize,
    frontmatter_enabled: bool,
    scanner: &mut BlockScannerState,
) -> Option<(usize, usize)> {
    if prev_blocks.is_empty() || common_prefix == 0 {
        return None;
    }

    // Só blocos cujo span inteiro cai dentro do prefixo comum podem sobreviver sem re-parse.
    let mut limit = prev_blocks.partition_point(|block| {
        block
            .span()
            .is_some_and(|span| span.end <= common_prefix && span.end <= prev_source.len())
    });

    while limit > 0 {
        let candidate = &prev_blocks[limit - 1];
        let Some(candidate_span) = candidate.span() else {
            limit -= 1;
            continue;
        };

        if !is_sealable_block(candidate, prev_source, candidate_span) {
            limit -= 1;
            continue;
        }

        let tail_start = candidate_tail_start(
            prev_blocks,
            limit,
            candidate_span.end,
            new_source,
            common_prefix,
        );
        let Some(tail_start) = tail_start else {
            limit -= 1;
            continue;
        };

        // Valida containers abertos apenas uma vez no primeiro candidato com separador limpo;
        // se estiver aberto (ex.: cerca dentro de lista interpretada como abertura), cai direto
        // no parse completo em vez de re-escanear desde o byte 0 a cada bloco anterior.
        scanner.advance_to(new_source, tail_start, frontmatter_enabled);
        if !scanner.is_open() {
            return Some((limit, tail_start));
        }
        return None;
    }

    None
}

/// Consulta o cache LRU global de highlights para um bloco de código.
pub(crate) fn lookup_code_highlight(
    highlighter: &Arc<CodeBlockHighlighterFn>,
    lang: Option<&SharedString>,
    meta: Option<&SharedString>,
    code: &SharedString,
) -> Option<Arc<[(Range<usize>, HighlightStyle)]>> {
    if code.len() > CODE_HIGHLIGHT_MAX_SINGLE_CODE_BYTES {
        return None;
    }
    let key = highlight_key_hash(
        highlighter,
        lang.map(SharedString::as_ref),
        meta.map(SharedString::as_ref),
        code.as_ref(),
    );
    let mut cache = cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    cache.tick = cache.tick.wrapping_add(1);
    let tick = cache.tick;

    let mut expired = 0usize;
    let mut freed_bytes = 0usize;
    let mut found = None;

    if let Some(bucket) = cache.entries.get_mut(&key) {
        let mut idx = 0;
        while idx < bucket.len() {
            let Some(live) = bucket[idx].highlighter.upgrade() else {
                let removed = bucket.swap_remove(idx);
                expired += 1;
                freed_bytes += removed.approx_bytes;
                continue;
            };
            if Arc::ptr_eq(&live, highlighter)
                && bucket[idx].lang.as_ref() == lang
                && bucket[idx].meta.as_ref() == meta
                && bucket[idx].code == *code
            {
                bucket[idx].last_used = tick;
                found = Some(bucket[idx].styles.clone());
                break;
            }
            idx += 1;
        }
        if bucket.is_empty() {
            cache.entries.remove(&key);
        }
    }

    cache.total_entries = cache.total_entries.saturating_sub(expired);
    cache.total_bytes = cache.total_bytes.saturating_sub(freed_bytes);

    if found.is_some() {
        CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
    found
}

/// Armazena os estilos destacados de um bloco de código no cache LRU global com teto de memória.
pub(crate) fn store_code_highlight(
    highlighter: &Arc<CodeBlockHighlighterFn>,
    lang: Option<SharedString>,
    meta: Option<SharedString>,
    code: SharedString,
    styles: Arc<[(Range<usize>, HighlightStyle)]>,
) {
    if code.len() > CODE_HIGHLIGHT_MAX_SINGLE_CODE_BYTES {
        return;
    }
    let approx_bytes = code.len()
        + lang.as_ref().map_or(0, |l| l.len())
        + meta.as_ref().map_or(0, |m| m.len())
        + styles.len() * std::mem::size_of::<(Range<usize>, HighlightStyle)>();
    if approx_bytes > CODE_HIGHLIGHT_CACHE_MAX_BYTES {
        return;
    }

    let key = highlight_key_hash(
        highlighter,
        lang.as_ref().map(SharedString::as_ref),
        meta.as_ref().map(SharedString::as_ref),
        code.as_ref(),
    );
    let mut cache = cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    cache.tick = cache.tick.wrapping_add(1);
    let tick = cache.tick;

    // Atualiza no lugar se já existir entrada equivalente, descartando referências expiradas.
    let mut updated_old_bytes = None;
    let mut expired = 0usize;
    let mut freed_bytes = 0usize;
    if let Some(bucket) = cache.entries.get_mut(&key) {
        let mut idx = 0;
        while idx < bucket.len() {
            let Some(live) = bucket[idx].highlighter.upgrade() else {
                let removed = bucket.swap_remove(idx);
                expired += 1;
                freed_bytes += removed.approx_bytes;
                continue;
            };
            if Arc::ptr_eq(&live, highlighter)
                && bucket[idx].lang == lang
                && bucket[idx].meta == meta
                && bucket[idx].code == code
            {
                updated_old_bytes = Some(bucket[idx].approx_bytes);
                bucket[idx].styles = styles.clone();
                bucket[idx].approx_bytes = approx_bytes;
                bucket[idx].last_used = tick;
                break;
            }
            idx += 1;
        }
    }
    cache.total_entries = cache.total_entries.saturating_sub(expired);
    cache.total_bytes = cache.total_bytes.saturating_sub(freed_bytes);
    if let Some(old_bytes) = updated_old_bytes {
        cache.total_bytes = cache
            .total_bytes
            .saturating_sub(old_bytes)
            .saturating_add(approx_bytes);
        evict_if_needed(&mut cache);
        return;
    }

    cache
        .entries
        .entry(key)
        .or_default()
        .push(HighlightCacheEntry {
            highlighter: Arc::downgrade(highlighter),
            lang,
            meta,
            code,
            styles,
            approx_bytes,
            last_used: tick,
        });
    cache.total_entries += 1;
    cache.total_bytes += approx_bytes;

    evict_if_needed(&mut cache);
}

/// Retorna as métricas atuais do cache LRU de syntax highlighting.
pub fn code_highlight_cache_stats() -> CodeHighlightCacheStats {
    let cache = cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    CodeHighlightCacheStats {
        hits: CACHE_HITS.load(Ordering::Relaxed),
        misses: CACHE_MISSES.load(Ordering::Relaxed),
        evictions: CACHE_EVICTIONS.load(Ordering::Relaxed),
        entries: cache.total_entries,
        bytes: cache.total_bytes,
    }
}

/// Limpa o cache LRU global de highlights e zera os contadores (útil em testes e troca de tema).
pub fn reset_code_highlight_cache() {
    let mut cache = cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    cache.entries.clear();
    cache.total_entries = 0;
    cache.total_bytes = 0;
    cache.tick = 0;
    CACHE_HITS.store(0, Ordering::Relaxed);
    CACHE_MISSES.store(0, Ordering::Relaxed);
    CACHE_EVICTIONS.store(0, Ordering::Relaxed);
}

fn cache_mutex() -> &'static Mutex<CodeHighlightCache> {
    CODE_HIGHLIGHT_CACHE.get_or_init(|| Mutex::new(CodeHighlightCache::default()))
}

fn highlight_key_hash(
    highlighter: &Arc<CodeBlockHighlighterFn>,
    lang: Option<&str>,
    meta: Option<&str>,
    code: &str,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    let ptr = Arc::as_ptr(highlighter) as *const () as usize;
    ptr.hash(&mut hasher);
    lang.hash(&mut hasher);
    meta.hash(&mut hasher);
    code.hash(&mut hasher);
    hasher.finish()
}

fn evict_if_needed(cache: &mut CodeHighlightCache) {
    // Primeiro descarta referências expiradas (temas antigos que já saíram da memória).
    if cache.total_entries > CODE_HIGHLIGHT_CACHE_MAX_ENTRIES
        || cache.total_bytes > CODE_HIGHLIGHT_CACHE_MAX_BYTES
    {
        let mut empty_keys = Vec::new();
        for (&key, bucket) in cache.entries.iter_mut() {
            let mut idx = 0;
            while idx < bucket.len() {
                if bucket[idx].highlighter.strong_count() == 0 {
                    let removed = bucket.swap_remove(idx);
                    cache.total_entries = cache.total_entries.saturating_sub(1);
                    cache.total_bytes = cache.total_bytes.saturating_sub(removed.approx_bytes);
                } else {
                    idx += 1;
                }
            }
            if bucket.is_empty() {
                empty_keys.push(key);
            }
        }
        for key in empty_keys {
            cache.entries.remove(&key);
        }
    }

    while cache.total_entries > CODE_HIGHLIGHT_CACHE_MAX_ENTRIES
        || cache.total_bytes > CODE_HIGHLIGHT_CACHE_MAX_BYTES
    {
        let victim = cache
            .entries
            .iter()
            .flat_map(|(&key, bucket)| {
                bucket
                    .iter()
                    .enumerate()
                    .map(move |(idx, entry)| (entry.last_used, key, idx))
            })
            .min_by_key(|(last_used, _, _)| *last_used);
        let Some((_, key, idx)) = victim else {
            break;
        };
        if let Some(bucket) = cache.entries.get_mut(&key) {
            let removed = bucket.swap_remove(idx);
            cache.total_entries = cache.total_entries.saturating_sub(1);
            cache.total_bytes = cache.total_bytes.saturating_sub(removed.approx_bytes);
            CACHE_EVICTIONS.fetch_add(1, Ordering::Relaxed);
            if bucket.is_empty() {
                cache.entries.remove(&key);
            }
        }
    }
}

/// Verifica se o bloco anterior pode ser selado após uma linha em branco sem risco de
/// fundir-se com o conteúdo que vier depois dela em CommonMark/GFM.
fn is_sealable_block(
    block: &BlockNode,
    source: &str,
    span: crate::text::node::Span,
) -> bool {
    let Some(slice) = source.get(span.start..span.end) else {
        return false;
    };
    match block {
        BlockNode::Paragraph(_)
        | BlockNode::Heading { .. }
        | BlockNode::Blockquote { .. }
        | BlockNode::Surface { .. }
        | BlockNode::Table(_)
        | BlockNode::HorizontalRule { .. } => true,
        // Apenas blocos de código cercados (``` ou ~~~) ou math $$ fecham definitivamente;
        // blocos recuados (4+ espaços/tab) podem se fundir através de linhas em branco.
        BlockNode::CodeBlock(_) | BlockNode::Custom { .. } => starts_with_fence(slice),
        // Listas podem virar loose lists se o próximo bloco for item ou continuação recuada;
        // HTML blocks, definições e blocos desconhecidos também recuam por segurança.
        BlockNode::List { .. }
        | BlockNode::ListItem { .. }
        | BlockNode::Root { .. }
        | BlockNode::Definition { .. }
        | BlockNode::Break { .. }
        | BlockNode::Unknown => false,
    }
}

fn starts_with_fence(slice: &str) -> bool {
    let first_line = slice.lines().next().unwrap_or("");
    parse_opening_fence(first_line).is_some()
}

/// Encontra o offset `tail_start` em início de linha após uma linha em branco entre `prev_end`
/// e `common_prefix`, garantindo que o intervalo `prev_end..tail_start` contenha apenas espaços
/// e quebras de linha.
fn candidate_tail_start(
    prev_blocks: &[BlockNode],
    limit: usize,
    prev_end: usize,
    new_source: &str,
    common_prefix: usize,
) -> Option<usize> {
    if limit < prev_blocks.len()
        && let Some(next_span) = prev_blocks[limit].span()
        && next_span.start <= common_prefix
        && next_span.start > prev_end
        && next_span.start <= new_source.len()
    {
        let gap = new_source.get(prev_end..next_span.start)?;
        if is_blank_line_separator(gap) {
            // Alinha ao início da linha onde `next_span` começa (ex.: se o próximo bloco
            // tem 1..=3 espaços de indentação antes do marcador).
            let line_start = line_start_at(new_source, next_span.start);
            if line_start >= prev_end
                && line_start <= common_prefix
                && is_blank_line_separator(new_source.get(prev_end..line_start)?)
            {
                return Some(line_start);
            }
        }
    }

    // Caso o bloco candidato seja o último conhecido (ou o próximo já tenha sofrido mutação),
    // procura a primeira linha em branco inteira ainda dentro de `common_prefix`.
    let gap_slice = new_source.get(prev_end..common_prefix)?;
    let offset = first_blank_line_end(gap_slice)?;
    let tail_start = prev_end + offset;
    if tail_start <= common_prefix && (tail_start == 0 || new_source.as_bytes()[tail_start - 1] == b'\n') {
        Some(tail_start)
    } else {
        None
    }
}

fn line_start_at(source: &str, offset: usize) -> usize {
    source[..offset].rfind('\n').map_or(0, |pos| pos + 1)
}

/// Retorna `true` se `gap` contém apenas espaços/tabs/quebras de linha e pelo menos uma linha
/// em branco completa (isto é, um `\n` encerrando a linha do bloco anterior e outro `\n` de uma
/// linha vazia em seguida).
fn is_blank_line_separator(gap: &str) -> bool {
    let mut saw_newline = false;
    let mut saw_blank_line = false;
    for byte in gap.bytes() {
        match byte {
            b' ' | b'\t' | b'\r' => {}
            b'\n' => {
                if saw_newline {
                    saw_blank_line = true;
                } else {
                    saw_newline = true;
                }
            }
            _ => return false,
        }
    }
    saw_blank_line
}

/// Retorna o fim (offset relativo a `gap`) da primeira linha em branco completa composta apenas
/// de espaços/tabs/quebras de linha a partir do início de `gap`.
fn first_blank_line_end(gap: &str) -> Option<usize> {
    let mut saw_newline = false;
    for (idx, byte) in gap.bytes().enumerate() {
        match byte {
            b' ' | b'\t' | b'\r' => {}
            b'\n' => {
                if saw_newline {
                    return Some(idx + 1);
                }
                saw_newline = true;
            }
            _ => return None,
        }
    }
    None
}

fn leading_spaces_up_to_3(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut spaces = 0;
    while spaces < bytes.len() && bytes[spaces] == b' ' {
        spaces += 1;
        if spaces > 3 {
            return None;
        }
    }
    Some(&line[spaces..])
}

/// Reconhece abertura de cerca de código (```` ``` ```` ou `~~~`, mínimo 3) ou bloco matemático
/// (`$$`, mínimo 2), seguindo a mesma regra do `markdown-rs`: crases e cifrões não podem aparecer
/// novamente no restante da linha de abertura.
fn parse_opening_fence(line: &str) -> Option<(u8, usize)> {
    let rest = leading_spaces_up_to_3(line)?;
    let first = *rest.as_bytes().first()?;
    let min_len = match first {
        b'`' | b'~' => 3,
        b'$' => 2,
        _ => return None,
    };
    let count = rest.bytes().take_while(|&b| b == first).count();
    if count < min_len {
        return None;
    }
    if first != b'~' && rest[count..].as_bytes().contains(&first) {
        return None;
    }
    Some((first, count))
}

fn is_closing_fence(line: &str, marker: u8, open_len: usize) -> bool {
    let Some(rest) = leading_spaces_up_to_3(line) else {
        return false;
    };
    let count = rest.bytes().take_while(|&b| b == marker).count();
    count >= open_len && rest[count..].bytes().all(|b| b == b' ' || b == b'\t')
}

fn parse_opening_frontmatter(line: &str) -> Option<(u8, usize)> {
    let first = *line.as_bytes().first()?;
    if first != b'-' && first != b'+' {
        return None;
    }
    let count = line.bytes().take_while(|&b| b == first).count();
    if count == 3 && line[count..].bytes().all(|b| b == b' ' || b == b'\t') {
        Some((first, count))
    } else {
        None
    }
}

fn is_closing_frontmatter(line: &str, marker: u8, open_len: usize) -> bool {
    let count = line.bytes().take_while(|&b| b == marker).count();
    count == open_len && line[count..].bytes().all(|b| b == b' ' || b == b'\t')
}

fn parse_opening_html_block(line: &str) -> Option<HtmlBlockEnd> {
    let rest = leading_spaces_up_to_3(line)?;
    if !rest.starts_with('<') {
        return None;
    }
    if rest.starts_with("<!--") {
        // Comentários curtos auto-fechados na mesma linha (`<!-->` e `<!--->`) não permanecem abertos.
        if rest.starts_with("<!-->") || rest.starts_with("<!--->") {
            return None;
        }
        return Some(HtmlBlockEnd::Literal("-->"));
    }
    if rest.starts_with("<?") {
        return Some(HtmlBlockEnd::Literal("?>"));
    }
    if rest.starts_with("<![CDATA[") {
        return Some(HtmlBlockEnd::Literal("]]>"));
    }
    if rest.starts_with("<!")
        && rest
            .as_bytes()
            .get(2)
            .is_some_and(u8::is_ascii_alphabetic)
    {
        return Some(HtmlBlockEnd::Literal(">"));
    }
    if rest.starts_with("<hangar-ref")
        && rest
            .as_bytes()
            .get("<hangar-ref".len())
            .is_none_or(|b| matches!(b, b' ' | b'\t' | b'>'))
    {
        return Some(HtmlBlockEnd::ClosingTag("</hangar-ref>"));
    }

    for (tag, closing) in [
        ("pre", "</pre>"),
        ("script", "</script>"),
        ("style", "</style>"),
        ("textarea", "</textarea>"),
    ] {
        let Some(candidate) = rest.get(1..1 + tag.len()) else {
            continue;
        };
        if candidate.eq_ignore_ascii_case(tag)
            && rest
                .as_bytes()
                .get(1 + tag.len())
                .is_none_or(|b| matches!(b, b' ' | b'\t' | b'>'))
        {
            return Some(HtmlBlockEnd::ClosingTag(closing));
        }
    }
    None
}

fn html_end_matches(line: &str, end: HtmlBlockEnd) -> bool {
    match end {
        HtmlBlockEnd::Literal(marker) => line.contains(marker),
        HtmlBlockEnd::ClosingTag(tag) => contains_ascii_case_insensitive(line, tag),
    }
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() || nb.len() > hb.len() {
        return false;
    }
    hb.windows(nb.len())
        .any(|window| window.eq_ignore_ascii_case(nb))
}
