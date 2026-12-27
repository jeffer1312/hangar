//! As citações autorizam o arquivo; coincidência com um sufixo não autoriza outro caminho.
use crate::{Result, error, real};
use serde_json::{Value, json};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

/// Linhas da conversa: o arquivo, ou as já em memória (histórico de uma transferência).
#[derive(Clone, Copy)]
pub enum Transcript<'a> {
    File(&'a Path),
    Rows(&'a [String]),
}

/// Uma linha da conversa. O `cwd` dela só sai do JSON para quem achou algo, uma vez.
struct Line<'a> {
    text: &'a str,
    cwd: OnceCell<Option<String>>,
}
impl<'a> Line<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, cwd: OnceCell::new() }
    }
    fn cwd(&self) -> Option<&str> {
        self.cwd
            .get_or_init(|| {
                serde_json::from_str::<Value>(self.text)
                    .ok()
                    .and_then(|v| v.get("cwd").and_then(Value::as_str).map(str::to_owned))
            })
            .as_deref()
    }
}

const KEEP_ABSOLUTE: usize = 50;
const KEEP_RELATIVE: usize = 20;

/// O que uma pergunta já achou até certo ponto da conversa; cada tipo de pergunta usa as suas listas.
#[derive(Clone, Default)]
struct Found {
    seen: bool,
    folders: Vec<String>,
    absolute: Vec<String>,
    relative: Vec<String>,
}
impl Found {
    /// Junta o que apareceu depois na conversa.
    fn then(&mut self, newer: Found) {
        self.seen |= newer.seen;
        self.folders.retain(|folder| !newer.folders.contains(folder));
        self.folders.extend(newer.folders);
        self.absolute.extend(newer.absolute);
        self.relative.extend(newer.relative);
        if self.absolute.len() + self.relative.len() > 1024 {
            self.trim();
        }
    }
    /// Junta o que apareceu antes na conversa.
    fn after(&mut self, older: Found) {
        let newer = std::mem::replace(self, older);
        self.then(newer);
    }
    /// Só os mais recentes entram na resposta: o resto não precisa ficar guardado.
    fn trim(&mut self) {
        for (list, limit) in [(&mut self.absolute, KEEP_ABSOLUTE), (&mut self.relative, KEEP_RELATIVE)] {
            let mut kept = recent(std::mem::take(list), limit);
            kept.reverse();
            *list = kept;
        }
    }
}

/// Os `limit` mais recentes sem repetição, do mais novo ao mais antigo.
fn recent(values: Vec<String>, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .rev()
        .filter(|s| seen.insert(s.clone()))
        .take(limit)
        .collect()
}

enum Kind {
    /// `longer`: os outros caminhos pedidos que começam por este. Onde um deles casa, este não conta.
    /// `path`: o caminho pedido, que também vale escrito como link `file://` com `%XX` (o Antigravity escreve assim).
    Cited { escaped: String, longer: Vec<String>, path: String },
    /// `bare`: nome sem pasta, que também se procura em caminho relativo (`relative`, montada só se for usada).
    Mentions { name: String, suffix: String, bare: bool, relative: OnceCell<Option<regex::Regex>> },
}

/// Uma pergunta à conversa e o que já achou nela (`found`). A `key` diz quando duas perguntas são a mesma.
struct Query {
    key: String,
    kind: Kind,
    /// Nas menções, a pergunta `Cited` do mesmo caminho: resolvido por ela, elas não são usadas.
    unless: Option<usize>,
    found: Found,
}
impl Query {
    /// O texto que a linha precisa conter para esta pergunta achar algo nela.
    fn needle(&self) -> &str {
        match &self.kind {
            Kind::Cited { escaped, .. } => escaped,
            Kind::Mentions { name, .. } => name,
        }
    }
    /// O que esta linha responde à pergunta.
    fn line(&self, line: &Line<'_>) -> Option<Found> {
        let text = line.text;
        let mut found = Found::default();
        match &self.kind {
            Kind::Cited { escaped, longer, path } => {
                let mut from = 0;
                loop {
                    let Some(at) = text[from..].find(escaped.as_str()).map(|at| from + at) else {
                        if cited_as_file_url(text, path) {
                            break;
                        }
                        return None;
                    };
                    if !longer.iter().any(|other| text[at..].starts_with(other.as_str())) {
                        break;
                    }
                    from = at + text[at..].chars().next().map_or(1, char::len_utf8);
                }
                found.seen = true;
                found.folders.extend(line.cwd().filter(|s| !s.is_empty()).map(str::to_owned));
            }
            Kind::Mentions { name, suffix, bare, relative } => {
                if !text.contains(name.as_str()) {
                    return None;
                }
                for (start, c) in text.char_indices() {
                    if c != '/' || !beginning(&text[..start]) {
                        continue;
                    }
                    let rest = &text[start..];
                    let allowed = rest
                        .char_indices()
                        .find(|(_, c)| "\\\n\"`'<>|*?".contains(*c))
                        .map(|(p, _)| p)
                        .unwrap_or(rest.len());
                    let rest = &rest[..allowed];
                    for (index, _) in rest.match_indices(suffix.as_str()) {
                        if index == 0 {
                            continue;
                        }
                        let end = index + suffix.len();
                        if rest[..index].chars().count() > 401 {
                            break;
                        }
                        if end_boundary(&rest[end..]) {
                            found.absolute.push(rest[..end].into());
                            break;
                        }
                    }
                }
                let pattern = || regex::Regex::new(&format!(r"(?:[\p{{L}}\p{{N}}_.-]+/)+{}", regex::escape(name))).ok();
                if *bare && let Some(relative) = relative.get_or_init(pattern) {
                    for hit in relative.find_iter(text) {
                        let prefix = &text[..hit.start()];
                        if prefix
                            .chars()
                            .last()
                            .is_some_and(|c| c.is_alphanumeric() || "_./-".contains(c))
                        {
                            continue;
                        }
                        if end_boundary(&text[hit.end()..]) {
                            found.relative.push(hit.as_str().to_owned());
                        }
                    }
                }
                if found.absolute.is_empty() && found.relative.is_empty() {
                    return None;
                }
            }
        }
        Some(found)
    }
}

/// Se a citação de um caminho já basta e o que vem antes dela não muda a resposta: com a pasta de quem citou, da
/// mais nova à mais antiga, ou com `None`, pelo simples fato de ter sido citado.
pub type Enough<'a> = &'a dyn Fn(&str, Option<&str>) -> bool;

/// As linhas do Claude terminam quase iguais: a folga alcança o `uuid` e o horário, que mudam em cada uma.
const ANCHOR: u64 = 4096;
// ponytail: ao encher, esvazia tudo; passando de 64 conversas com citação ao mesmo tempo, despejar uma por vez.
const MAX_FILES: usize = 64;
const MAX_QUERIES: usize = 2048;

#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = ();
fn file_id(meta: &std::fs::Metadata) -> FileId {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
    }
}

/// O que já foi lido de uma conversa. Ela só cresce por acréscimo: o trecho até `checked` vale enquanto o arquivo
/// for o mesmo e os bytes logo antes desse ponto forem os de `anchor`. Trocou: `generation` nova, e quem lia a
/// anterior não grava mais aqui.
struct Slot {
    generation: u64,
    id: FileId,
    checked: u64,
    anchor: Vec<u8>,
    /// Por pergunta: o trecho que ela leu, de começo a fim de linhas inteiras, e o que achou nele.
    queries: HashMap<String, (Span, Found)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    low: u64,
    high: u64,
}
#[derive(Default)]
struct Scanned {
    generations: u64,
    files: HashMap<PathBuf, Slot>,
}
static SCANNED: LazyLock<Mutex<Scanned>> = LazyLock::new(Mutex::default);

#[cfg(test)]
thread_local! {
    /// Bytes de arquivo lidos por `scan` nesta thread.
    static READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn anchor_at(mut file: &File, end: u64) -> Option<Vec<u8>> {
    let len = end.min(ANCHOR);
    let mut bytes = vec![0; len as usize];
    file.seek(SeekFrom::Start(end - len)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// O que cada pergunta já leu e achou neste arquivo, e a geração em que isso se guarda depois.
fn resume(path: &Path, file: &File, meta: &std::fs::Metadata, queries: Vec<Query>) -> (u64, Vec<Search>) {
    let id = file_id(meta);
    let mut scanned = SCANNED.lock().unwrap_or_else(|e| e.into_inner());
    let valid = scanned.files.get(path).is_some_and(|slot| {
        slot.id == id
            && meta.len() >= slot.checked
            && anchor_at(file, slot.checked).is_some_and(|anchor| anchor == slot.anchor)
    });
    if !valid {
        if !scanned.files.contains_key(path) && scanned.files.len() >= MAX_FILES {
            scanned.files.clear();
        }
        scanned.generations += 1;
        let slot = Slot {
            generation: scanned.generations,
            id,
            checked: 0,
            anchor: Vec::new(),
            queries: HashMap::new(),
        };
        scanned.files.insert(path.to_owned(), slot);
    }
    let slot = &scanned.files[path];
    let searches = queries
        .into_iter()
        .map(|mut query| {
            let known = slot.queries.get(&query.key).map(|(span, found)| {
                query.found = found.clone();
                *span
            });
            Search { query, known, low: known.map_or(meta.len(), |span| span.low), tail: Found::default(), partial: Found::default(), settled: false }
        })
        .collect();
    (slot.generation, searches)
}

fn store(path: &Path, generation: u64, end: u64, anchor: Vec<u8>, read: Vec<(String, Span, Found)>) {
    let mut scanned = SCANNED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(slot) = scanned.files.get_mut(path).filter(|slot| slot.generation == generation) else {
        return;
    };
    if end > slot.checked {
        slot.checked = end;
        slot.anchor = anchor;
    }
    // Antes de gravar: o pedido não apaga as próprias perguntas.
    if slot.queries.len() + read.len() > MAX_QUERIES {
        slot.queries.clear();
    }
    for (key, span, found) in read {
        // Outro pedido pode ter lido mais com a mesma pergunta: fica o dele.
        if slot.queries.get(&key).is_some_and(|(kept, _)| kept.high - kept.low >= span.high - span.low) {
            continue;
        }
        slot.queries.insert(key, (span, found));
    }
}

/// Uma pergunta durante a leitura, que anda do fim para o começo da conversa.
struct Search {
    query: Query,
    /// O trecho que ela já tinha lido.
    known: Option<Span>,
    /// Até onde ela desceu.
    low: u64,
    /// O que entrou na conversa depois de `known`.
    tail: Found,
    /// A última linha ainda sem `\n` (escrita em curso): entra só nesta resposta e é relida inteira depois.
    partial: Found,
    /// O que vem antes não muda a resposta.
    settled: bool,
}
impl Search {
    /// O fim da próxima linha que ela precisa, com tudo a partir de `at` já visto.
    fn next(&self, at: u64) -> Option<u64> {
        if self.known.is_some_and(|known| at > known.high) {
            return Some(at);
        }
        (!self.settled).then(|| self.low.min(at)).filter(|next| *next > 0)
    }
    /// O começo do trecho que ela ainda pode precisar.
    fn floor(&self, at: u64) -> Option<u64> {
        self.next(at)?;
        Some(if self.settled || self.low == 0 { self.known.map_or(0, |known| known.high) } else { 0 })
    }
    fn is_new(&self, start: u64) -> bool {
        self.known.is_some_and(|known| start >= known.high)
    }
    /// Se a linha `[start, end)` ainda interessa.
    fn wants(&self, start: u64, end: u64, whole: bool) -> bool {
        !whole || self.is_new(start) || (!self.settled && end <= self.low)
    }
    /// Uma linha que interessa e o que ela responde.
    fn take(&mut self, start: u64, whole: bool, hit: Option<Found>, enough: Enough<'_>) {
        let new = self.is_new(start);
        if whole && !new {
            self.low = start;
        }
        let Some(hit) = hit else { return };
        // Só o que ainda não foi perguntado: o caminho pode ser citado em centenas de linhas da mesma pasta.
        if !self.settled && let Kind::Cited { path, .. } = &self.query.kind {
            let first = !self.all().any(|found| found.seen);
            let asked = |folder: &String| self.all().any(|found| found.folders.contains(folder));
            self.settled = first && enough(path, None) || hit.folders.iter().any(|folder| !asked(folder) && enough(path, Some(folder)));
        }
        let found = if !whole {
            &mut self.partial
        } else if new {
            &mut self.tail
        } else {
            &mut self.query.found
        };
        found.after(hit);
    }
    fn all(&self) -> impl Iterator<Item = &Found> {
        [&self.partial, &self.tail, &self.query.found].into_iter()
    }
    /// Se o que já estava guardado basta.
    fn answered(&self, enough: Enough<'_>) -> bool {
        let Kind::Cited { path, .. } = &self.query.kind else { return false };
        let found = &self.query.found;
        found.seen && (enough(path, None) || found.folders.iter().any(|folder| enough(path, Some(folder))))
    }
}

/// As linhas da conversa, da última à primeira.
struct Backward<'a> {
    file: &'a File,
    /// Onde `buffer` começa no arquivo.
    start: u64,
    buffer: Vec<u8>,
    read: u64,
}
impl Backward<'_> {
    /// O começo da linha que termina em `end`, com ela em `buffer[..]` a partir do índice devolvido. Nada antes de
    /// `floor`, que é começo de linha, é lido.
    fn line_before(&mut self, end: u64, floor: u64) -> std::io::Result<(u64, usize)> {
        match end.checked_sub(self.start).and_then(|kept| usize::try_from(kept).ok()).filter(|kept| *kept <= self.buffer.len()) {
            Some(kept) => self.buffer.truncate(kept),
            None => (self.start, self.buffer) = (end, Vec::new()),
        }
        loop {
            // O último byte é o `\n` da própria linha.
            let inside = &self.buffer[..self.buffer.len().saturating_sub(1)];
            if let Some(at) = memchr::memrchr(b'\n', inside) {
                return Ok((self.start + at as u64 + 1, at + 1));
            }
            if self.start <= floor {
                return Ok((self.start, 0));
            }
            // O bloco dobra: a linha enorme não é copiada de novo a cada pedaço.
            let block = self.read.clamp(64 * 1024, 1 << 20).max(self.buffer.len() as u64).min(self.start - floor);
            let mut bytes = vec![0; block as usize];
            self.file.seek(SeekFrom::Start(self.start - block))?;
            self.file.read_exact(&mut bytes)?;
            bytes.append(&mut self.buffer);
            self.buffer = bytes;
            self.start -= block;
            self.read += block;
            #[cfg(test)]
            READ.with(|total| total.set(total.get() + block));
        }
    }
}

/// Bytes lidos numa passada antes de valer a pena montar o padrão. Nos testes vale desde a primeira linha,
/// para as conversas pequenas deles passarem pelo atalho.
const PREFILTER_AFTER: u64 = if cfg!(test) { 0 } else { 256 * 1024 };

/// Uma procura só, nos bytes da linha, pelo texto de todas as perguntas: a linha sem nenhum não muda a resposta
/// de nenhuma, e deixa de custar a conversão para texto e uma procura por pergunta. `None` (sem atalho) se o
/// padrão não couber ou se algum texto tiver U+FFFD: a conversão põe esse caractere no lugar de byte inválido, e
/// só aí o texto da linha poderia ter o que os bytes dela não têm.
fn any_needle(queries: &[&Query]) -> Option<regex::bytes::Regex> {
    if queries.iter().any(|query| query.needle().contains('\u{FFFD}')) {
        return None;
    }
    let mut needles = queries.iter().map(|query| regex::escape(query.needle())).collect::<Vec<_>>();
    if queries.iter().any(|query| matches!(query.kind, Kind::Cited { .. })) {
        needles.push(regex::escape("file://"));
    }
    // Sem o erro no log: ele pode trazer o padrão, que é feito dos caminhos procurados.
    regex::bytes::Regex::new(&needles.join("|"))
        .inspect_err(|_| tracing::warn!(code = "citations_needle_pattern_failed", queries = queries.len(), "padrão das perguntas não coube; a leitura segue sem o atalho"))
        .ok()
}

/// Passa a conversa pelas perguntas. No arquivo, a leitura vai do fim para o começo e cada pergunta para quando
/// `enough` a dá por respondida; na volta seguinte ela lê o que entrou depois e, se precisar, continua de onde parou.
fn scan(source: Transcript<'_>, mut queries: Vec<Query>, enough: Enough<'_>) -> Vec<Query> {
    let path = match source {
        Transcript::Rows(rows) => {
            for row in rows {
                let line = Line::new(row);
                for query in &mut queries {
                    if let Some(hit) = query.line(&line) {
                        query.found.then(hit);
                    }
                }
            }
            return queries;
        }
        Transcript::File(path) => path,
    };
    if queries.is_empty() {
        return queries;
    }
    let opened = File::open(path).and_then(|file| file.metadata().map(|meta| (file, meta)));
    let (file, meta) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            // Conversa que ainda não existe é resposta vazia, não defeito.
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "citations_transcript_unreadable", kind = ?error.kind(), "conversa não abriu; nenhuma citação lida");
            }
            return queries;
        }
    };
    let (generation, mut searches) = resume(path, &file, &meta, queries);
    for search in &mut searches {
        search.settled = search.answered(enough);
    }
    let mut at = meta.len();
    let mut end = at;
    let mut reader = Backward { file: &file, start: at, buffer: Vec::new(), read: 0 };
    // O padrão só é montado depois de `PREFILTER_AFTER` bytes lidos: no trecho curto que a conversa
    // cresceu entre dois pedidos, montá-lo custa mais do que ele poupa.
    let any = OnceCell::new();
    let mut failed = false;
    loop {
        for index in 0..searches.len() {
            if searches[index].query.unless.is_some_and(|cited| searches[cited].settled) {
                searches[index].settled = true;
            }
        }
        let Some(next) = searches.iter().filter_map(|search| search.next(at)).max() else { break };
        let floor = searches.iter().filter_map(|search| search.floor(at)).min().unwrap_or(0);
        let (start, from) = match reader.line_before(next, floor) {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!(code = "citations_transcript_read_failed", kind = ?error.kind(), at = next, "leitura da conversa falhou no meio; a resposta vai só até ali");
                failed = true;
                break;
            }
        };
        let bytes = &reader.buffer[from..];
        let whole = bytes.ends_with(b"\n");
        if !whole {
            // Só a última linha pode estar incompleta: outra assim é arquivo regravado durante a leitura.
            if next != meta.len() {
                failed = true;
                break;
            }
            end = start;
        }
        let any = (reader.read >= PREFILTER_AFTER)
            .then(|| any.get_or_init(|| any_needle(&searches.iter().map(|search| &search.query).collect::<Vec<_>>())).as_ref())
            .flatten();
        let text = any.is_none_or(|any| any.is_match(bytes)).then(|| String::from_utf8_lossy(bytes));
        let line = text.as_deref().map(Line::new);
        for search in searches.iter_mut().filter(|search| search.wants(start, next, whole)) {
            let hit = line.as_ref().and_then(|line| search.query.line(line));
            search.take(start, whole, hit, enough);
        }
        at = start;
    }
    let mut read = Vec::new();
    let queries = searches
        .into_iter()
        .map(|Search { mut query, known, low, tail, partial, settled }| {
            query.found.then(tail);
            let span = Span { low: low.min(end), high: end };
            if !failed && known != Some(span) {
                query.found.trim();
                read.push((query.key.clone(), span, query.found.clone()));
            }
            query.found.then(partial);
            if settled && query.unless.is_some() {
                query.found = Found::default();
            }
            query
        })
        .collect();
    if !read.is_empty()
        && let Some(anchor) = anchor_at(&file, end)
    {
        store(path, generation, end, anchor, read);
    }
    queries
}
/// Uma leitura da conversa para tudo o que o pedido pergunta: as pastas de quem citou cada caminho de `cited`,
/// da mais nova à mais antiga, e, na ordem pedida, as menções de cada caminho de `mentioned`. Do caminho que
/// `enough` deu por respondido, as pastas param ali e as menções podem vir vazias.
pub fn trace(jsonl: Transcript<'_>, cited: &[String], mentioned: &[String], enough: Enough<'_>) -> (Value, Vec<Value>) {
    // A linha é JSON cru: caminho do Windows aparece com a contrabarra dobrada (`C:\\Users\\x.png`). Procura-se a
    // forma escapada de cada caminho e o achado volta com o caminho original.
    let mut wanted = cited
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| (json_escaped(s), s.clone()))
        .collect::<Vec<_>>();
    wanted.sort();
    wanted.dedup();
    let mut queries = wanted
        .iter()
        .map(|(escaped, path)| {
            // Na mesma posição vale o caminho mais longo: os que começam por este o escondem ali.
            let longer = wanted
                .iter()
                .filter(|(other, _)| other.len() > escaped.len() && other.starts_with(escaped.as_str()))
                .map(|(other, _)| other.clone())
                .collect::<Vec<_>>();
            Query {
                key: format!("cited\0{escaped}\0{}", longer.join("\0")),
                kind: Kind::Cited { escaped: escaped.clone(), longer, path: path.clone() },
                unless: None,
                found: Found::default(),
            }
        })
        .collect::<Vec<_>>();
    // `None`: caminho que não se procura (vazio ou com `..`).
    let asked = mentioned
        .iter()
        .map(|path| {
            let unless = wanted.iter().position(|(_, needle)| needle == path);
            mentions(path).map(|query| queries.push(Query { unless, ..query })).is_some()
        })
        .collect::<Vec<_>>();
    let mut answers = scan(jsonl, queries, enough).into_iter();
    let mut map = serde_json::Map::new();
    for ((_, needle), query) in wanted.iter().zip(answers.by_ref()) {
        if query.found.seen {
            let mut list = query.found.folders;
            list.reverse();
            map.insert(needle.clone(), json!(list));
        }
    }
    let mentions = asked
        .into_iter()
        .map(|asked| {
            let found = asked.then(|| answers.next()).flatten().map(|query| query.found).unwrap_or_default();
            let absolute = recent(found.absolute, KEEP_ABSOLUTE)
                .into_iter()
                .filter(|p| Path::new(p).is_file())
                .collect::<Vec<_>>();
            let relative = recent(found.relative, KEEP_RELATIVE)
                .into_iter()
                .filter(|p| !p.split('/').any(|s| s == ".."))
                .collect::<Vec<_>>();
            json!([absolute, relative])
        })
        .collect();
    (Value::Object(map), mentions)
}
/// O caminho pedido escrito como link `file://` codificado, lido como o cliente lê: destino inteiro (com espaço
/// dentro de `<...>` ou antes do `)`), sem host local, sem `#`/`?`, sem `.`/`..` e com `%XX` decodificado.
/// Só o caminho inteiro vale.
fn cited_as_file_url(text: &str, path: &str) -> bool {
    text.match_indices("file://").any(|(at, scheme)| {
        let angled = text[..at].ends_with('<');
        // Espaço só fica no caminho dentro de `<...>` ou do destino de um link Markdown; solto no texto, termina.
        let linked = angled || text[..at].ends_with("](");
        let rest = &text[at + scheme.len()..];
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let mut depth = 0usize;
        let end = rest
            .char_indices()
            .find(|&(_, c)| match c {
                '>' | '\n' => true,
                _ if angled => false,
                '(' => {
                    depth += 1;
                    false
                }
                ')' if depth > 0 => {
                    depth -= 1;
                    false
                }
                _ => c == ')' || (!linked && c.is_whitespace()) || "\"\\]<".contains(c),
            })
            .map_or(rest.len(), |(end, _)| end);
        let token = rest[..end].split(['#', '?']).next().unwrap_or_default().trim_end();
        // O parser do cliente troca `\\` por `/`: com ela no link, o arquivo aberto seria outro.
        if !token.starts_with('/') || !token.contains('%') || token.contains('\\') {
            return false;
        }
        percent_decoded(&without_dot_segments(token)).is_some_and(|decoded| {
            let local = match decoded.as_bytes() {
                [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => &decoded[1..],
                _ => decoded.as_str(),
            };
            local == path
        })
    })
}
/// `.` e `..` (também `%2e`) saem como o parser de URL do cliente tira.
fn without_dot_segments(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for segment in path.split('/').skip(1) {
        match segment.to_ascii_lowercase().as_str() {
            "." | "%2e" => {}
            // A letra da unidade (`C:`) nunca sai, como no parser do cliente.
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                if !(kept.len() == 1 && is_drive(kept[0])) {
                    kept.pop();
                }
            }
            _ => kept.push(segment),
        }
    }
    format!("/{}", kept.join("/"))
}
fn is_drive(segment: &str) -> bool {
    matches!(segment.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (hex(i + 1), hex(i + 2))
        {
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
fn json_escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_default();
    quoted.get(1..quoted.len().saturating_sub(1)).unwrap_or_default().to_owned()
}
fn end_boundary(rest: &str) -> bool {
    let mut cs = rest.chars();
    match cs.next() {
        Some(c) if c.is_alphanumeric() || c == '_' || c == '-' => false,
        Some('.') => !cs.next().is_some_and(|c| c.is_alphanumeric() || c == '_'),
        _ => true,
    }
}
fn beginning(prefix: &str) -> bool {
    prefix.is_empty()
        || prefix.ends_with("\\n")
        || prefix.ends_with("\\t")
        || prefix
            .chars()
            .last()
            .is_some_and(|c| c.is_whitespace() || "\"`'([=:,".contains(c))
}
/// A pergunta pelas menções de `path`; `None` para caminho vazio ou com `..`.
fn mentions(path: &str) -> Option<Query> {
    let tail = path
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_owned();
    if tail.is_empty() || tail.split('/').any(|p| p == "..") {
        return None;
    }
    let name = tail.rsplit('/').next().unwrap().to_owned();
    let bare = !tail.contains('/');
    Some(Query {
        key: format!("mentions\0{tail}"),
        kind: Kind::Mentions { suffix: format!("/{tail}"), name, bare, relative: OnceCell::new() },
        unless: None,
        found: Found::default(),
    })
}
/// O arquivo que as menções de `path` (resposta de `trace`) apontam, procurado nas pastas da sessão.
pub fn locate(result: &Value, cwd: &Path, path: &str, worked: &[String], siblings: bool) -> Option<PathBuf> {
    if let Some(p) = result[0].as_array()?.first().and_then(Value::as_str) {
        return Some(PathBuf::from(p));
    }
    let rel = path.replace('\\', "/").trim_start_matches("./").to_owned();
    if rel.split('/').any(|p| p == "..") {
        return None;
    }
    let relatives = if rel.contains('/') {
        vec![rel]
    } else {
        result[1]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let mut folders = worked
        .iter()
        .map(|p| real(Path::new(p)))
        .collect::<Vec<_>>();
    let root = real(cwd);
    if !folders.contains(&root) {
        folders.push(root.clone());
    }
    if siblings
        && let Some(parent) = root.parent()
        && let Ok(entries) = std::fs::read_dir(parent)
    {
        let mut extra = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && !folders.contains(p))
            .collect::<Vec<_>>();
        extra.sort();
        folders.extend(extra.into_iter().take(200));
    }
    for rel in relatives {
        for folder in &folders {
            let candidate = real(&folder.join(&rel));
            if candidate != *folder && candidate.starts_with(folder) && candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
pub fn resolve(cwd: &Path, jsonl: Transcript<'_>, path: &str, write: bool) -> Result<PathBuf> {
    if path.is_empty() || path.contains('\0') {
        return Err(error(400, "invalid path"));
    }
    let expanded = crate::expand_home(path);
    let relative = !expanded.is_absolute() && !path.replace('\\', "/").split('/').any(|p| p == "..");
    let inside = |base: &Path| {
        let target = real(&base.join(&expanded));
        (target != *base && target.starts_with(base) && target.is_file()).then_some(target)
    };
    let asked = [path.to_owned()];
    // Só quem não resolve nas pastas da sessão pergunta pelas menções.
    let mentioned: &[String] = if relative && inside(&real(cwd)).is_none() { &asked } else { &[] };
    let (cited, mentions) = trace(jsonl, &asked, mentioned, &|_, folder| {
        !relative || folder.is_some_and(|folder| inside(&real(Path::new(folder))).is_some())
    });
    let Some(bases) = cited.get(path).and_then(Value::as_array) else {
        return Err(crate::WorkspaceError {
            status: 403,
            detail: json!({"code":"erro_arquivo_nao_citado","params":{},"msg":"file not referenced in this conversation"}),
            code: None,
        });
    };
    let target = if expanded.is_absolute() {
        real(&expanded)
    } else {
        if !relative {
            return Err(crate::WorkspaceError {
                status: 403,
                detail: json!({"code":"erro_caminho_fora_cwd","params":{},"msg":"path escapes session cwd"}),
                code: None,
            });
        }
        let worked = bases
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut folders = worked
            .iter()
            .map(|s| real(Path::new(s)))
            .collect::<Vec<_>>();
        folders.push(real(cwd));
        folders
            .iter()
            .find_map(|base| inside(base))
            // Caminho real antes da trava do `.git`: um atalho citado não pode escapar dela.
            .or_else(|| locate(mentions.first()?, cwd, path, &worked, !write).map(|p| real(&p)))
            .ok_or_else(not_found)?
    };
    if !target.is_file() {
        return Err(not_found());
    }
    if target.components().any(|p| p.as_os_str() == ".git") {
        return Err(crate::file_error(
            403,
            "erro_arq_area_do_git",
            "área interna do git",
        ));
    }
    Ok(target)
}
fn not_found() -> crate::WorkspaceError {
    crate::WorkspaceError {
        status: 404,
        detail: json!({"code":"erro_arquivo_nao_encontrado","params":{},"msg":"file not found"}),
        code: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{READ, Transcript, resolve, trace};
    use serde_json::{Value, json};
    use std::{io::Write, path::Path};

    #[test]
    fn windows_path_is_found_with_its_backslashes_escaped() {
        let path = r"C:\Users\Admin\Temp\shot 1.png".to_owned();
        let line = json!({"cwd": r"C:\Sistemas\web", "message": {"content": format!("Print: {path}")}}).to_string();
        assert!(line.contains(r"C:\\Users"), "o JSON da conversa dobra a contrabarra");
        let rows = [line];
        assert_eq!(cwds(Transcript::Rows(&rows), &[path.clone(), "/tmp/a.png".into()]), json!({path: [r"C:\Sistemas\web"]}));
    }

    fn row(cwd: &str, text: &str) -> String {
        json!({"cwd": cwd, "message": {"content": text}}).to_string() + "\n"
    }
    fn append(path: &Path, text: &str) {
        let mut file = std::fs::OpenOptions::new().append(true).create(true).open(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }
    fn rows(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path).unwrap().split_inclusive('\n').map(str::to_owned).collect()
    }
    /// A resposta pelo arquivo tem de ser a de quem lê a conversa inteira de novo.
    fn cited(path: &Path, needles: &[String]) -> Value {
        let found = cwds(Transcript::File(path), needles);
        assert_eq!(found, cwds(Transcript::Rows(&rows(path)), needles), "diferente da leitura completa");
        found
    }
    /// Todas as pastas de quem citou cada caminho, da mais nova à mais antiga.
    fn cwds(jsonl: Transcript<'_>, needles: &[String]) -> Value {
        trace(jsonl, needles, &[], &|_, _| false).0
    }
    fn elsewhere_many(jsonl: Transcript<'_>, paths: &[String]) -> Vec<Value> {
        trace(jsonl, &[], paths, &|_, _| false).1
    }
    fn elsewhere(jsonl: Transcript<'_>, path: &str) -> Value {
        elsewhere_many(jsonl, &[path.to_owned()]).remove(0)
    }
    fn read_by(run: impl FnOnce()) -> u64 {
        READ.with(|total| total.set(0));
        run();
        READ.with(|total| total.get())
    }

    #[test]
    fn a_percent_encoded_file_link_cites_exactly_the_decoded_path() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        let path = "/home/u/Área de trabalho/a (1).pdf".to_owned();
        let sibling = "/home/u/Área de trabalho/a.pdf".to_owned();
        append(&jsonl, &row("/proj", "nada aqui"));
        append(&jsonl, &row("/proj/a", "[a](file:///home/u/%C3%81rea%20de%20trabalho/a%20(1).pdf#L2)"));
        assert_eq!(cited(&jsonl, &[path.clone(), sibling]), json!({path: ["/proj/a"]}));
        let spaced = "/home/u/Área de trabalho/b.pdf".to_owned();
        let parent = "/tmp/a b.pdf".to_owned();
        append(&jsonl, &row("/proj/b", "[b](<file:///home/u/%C3%81rea de trabalho/b.pdf>) e [c](file:///tmp/sub/../a%20b.pdf \"t\")"));
        assert_eq!(cited(&jsonl, &[spaced.clone(), parent.clone()]), json!({spaced: ["/proj/b"], parent: ["/proj/b"]}));
        assert_eq!(cwds(Transcript::Rows(&[row("/w", "<file:///tmp/a\\b%20c.pdf>")]), &["/tmp/a\\b c.pdf".to_owned()]), json!({}));
        assert_eq!(cwds(Transcript::Rows(&[row("/w", "[d](file:///C:/../etc/d%20e.pdf)")]), &["/etc/d e.pdf".to_owned()]), json!({}));
        let prose = "/tmp/solto e.pdf".to_owned();
        assert_eq!(cwds(Transcript::Rows(&[row("/w", "veja file:///tmp/solto%20e.pdf agora")]), &[prose.clone()]), json!({prose: ["/w"]}));
        let windows = "C:/Users/Ana Lu/x.pdf".to_owned();
        let rows = [row("/w", "[x](file:///C:/Users/Ana%20Lu/x.pdf)")];
        assert_eq!(cwds(Transcript::Rows(&rows), &[windows.clone()]), json!({windows: ["/w"]}));
    }

    #[test]
    fn citation_appended_later_is_found_reading_only_the_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        let needles = ["/tmp/a.png".to_owned(), "/tmp/b.png".to_owned()];
        let first = row("/proj/a", "veja /tmp/a.png");
        append(&jsonl, &first);
        let whole = read_by(|| assert_eq!(cited(&jsonl, &needles), json!({"/tmp/a.png": ["/proj/a"]})));
        assert_eq!(whole, first.len() as u64);
        let second = row("/proj/b", "e /tmp/b.png, de novo /tmp/a.png");
        append(&jsonl, &second);
        let grown = read_by(|| {
            assert_eq!(cited(&jsonl, &needles), json!({"/tmp/a.png": ["/proj/b", "/proj/a"], "/tmp/b.png": ["/proj/b"]}));
        });
        assert_eq!(grown, second.len() as u64, "releu o que já tinha lido");
        assert_eq!(read_by(|| drop(cited(&jsonl, &needles))), 0, "sem linha nova, nada a ler");
    }

    #[test]
    fn replaced_or_truncated_conversation_is_read_again_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        let needles = ["/tmp/old.png".to_owned(), "/tmp/new.png".to_owned()];
        append(&jsonl, &row("/proj/a", "veja /tmp/old.png"));
        assert_eq!(cited(&jsonl, &needles), json!({"/tmp/old.png": ["/proj/a"]}));
        // Regravado no lugar e maior que antes: o mesmo arquivo, com outro conteúdo.
        std::fs::write(&jsonl, row("/proj/b", "agora só /tmp/new.png, com texto de sobra para passar do tamanho de antes")).unwrap();
        assert_eq!(cited(&jsonl, &needles), json!({"/tmp/new.png": ["/proj/b"]}), "citação do conteúdo antigo sobreviveu");
        std::fs::write(&jsonl, row("/p", "nada")).unwrap();
        assert_eq!(cited(&jsonl, &needles), json!({}), "arquivo truncado");
        let other = dir.path().join("other.jsonl");
        std::fs::write(&other, row("/proj/c", "volta /tmp/old.png")).unwrap();
        std::fs::rename(&other, &jsonl).unwrap();
        assert_eq!(cited(&jsonl, &needles), json!({"/tmp/old.png": ["/proj/c"]}), "arquivo trocado");
    }

    #[test]
    fn line_still_being_written_counts_now_and_is_read_whole_later() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        let needles = ["/tmp/a.png".to_owned(), "/tmp/early.png".to_owned(), "/tmp/shot.png".to_owned()];
        let second = row("/proj/b", "ref /tmp/early.png e print /tmp/shot.png pronto");
        // O corte cai no meio de um caminho.
        let cut = second.find("shot.png").unwrap() + 3;
        append(&jsonl, &row("/proj/a", "veja /tmp/a.png"));
        append(&jsonl, &second[..cut]);
        assert_eq!(cited(&jsonl, &needles), json!({"/tmp/a.png": ["/proj/a"], "/tmp/early.png": []}));
        append(&jsonl, &second[cut..]);
        assert_eq!(
            cited(&jsonl, &needles),
            json!({"/tmp/a.png": ["/proj/a"], "/tmp/early.png": ["/proj/b"], "/tmp/shot.png": ["/proj/b"]}),
            "a linha completada perdeu o começo"
        );
    }

    #[test]
    fn many_questions_take_one_reading_and_answer_like_one_each() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        let text = row("/proj/a", "veja src/a.rs e docs/b.md") + &row("/proj/b", "depois web/src/a.rs, c.png e docs/b.md");
        append(&jsonl, &text);
        let paths = ["a.rs".to_owned(), "docs/b.md".to_owned(), "../fora.rs".to_owned(), "c.png".to_owned(), "nada.txt".to_owned()];
        let lines = rows(&jsonl);
        let alone: Vec<Value> = paths.iter().map(|path| elsewhere(Transcript::Rows(&lines), path)).collect();
        assert_eq!(alone[0][1], json!(["web/src/a.rs", "src/a.rs"]));
        let read = read_by(|| assert_eq!(elsewhere_many(Transcript::File(&jsonl), &paths), alone));
        assert_eq!(read, text.len() as u64, "cada pergunta leu a conversa de novo");
        assert_eq!(elsewhere_many(Transcript::Rows(&lines), &paths), alone);
    }

    #[test]
    fn bytes_that_are_not_text_do_not_change_what_a_full_reading_finds() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("c.jsonl");
        // Um byte inválido no meio de um caminho: no texto da linha ele vira U+FFFD.
        let mut bytes = br#"{"cwd":"/proj","m":"veja /tmp/a"#.to_vec();
        bytes.push(0xFF);
        bytes.extend_from_slice(b".png e /tmp/b.png\"}\n");
        std::fs::write(&jsonl, &bytes).unwrap();
        let lines = [String::from_utf8_lossy(&bytes).into_owned()];
        for needles in [
            vec!["/tmp/a.png".to_owned(), "/tmp/b.png".to_owned()],
            vec!["/tmp/a\u{FFFD}.png".to_owned(), "/tmp/b.png".to_owned()],
            vec!["/tmp/a\u{FFFD}.png".to_owned()],
        ] {
            let found = cwds(Transcript::File(&jsonl), &needles);
            assert_eq!(found, cwds(Transcript::Rows(&lines), &needles), "{needles:?}");
            assert_eq!(found.get("/tmp/a.png"), None);
        }
        assert_eq!(cwds(Transcript::File(&jsonl), &["/tmp/a\u{FFFD}.png".to_owned()]), json!({"/tmp/a\u{FFFD}.png": ["/proj"]}));
    }

    /// Uma conversa longa com o caminho citado só no começo e no fim, na pasta que o tem.
    fn long_conversation(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf, u64) {
        let (jsonl, project) = (dir.join("c.jsonl"), dir.join("proj"));
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a.txt"), "a").unwrap();
        let cwd = project.to_string_lossy().into_owned();
        let filler = row(&cwd, &"x".repeat(2000)).repeat(500);
        append(&jsonl, &(row("/antes", "veja a.txt") + &filler + &row(&cwd, "de novo a.txt")));
        let size = std::fs::metadata(&jsonl).unwrap().len();
        (jsonl, project, size)
    }

    #[test]
    fn a_recent_citation_is_resolved_without_reading_the_whole_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let (jsonl, project, size) = long_conversation(dir.path());
        let target = crate::real(&project.join("a.txt"));
        let ask = || assert_eq!(resolve(&project, Transcript::File(&jsonl), "a.txt", false).unwrap(), target);
        let first = read_by(ask);
        assert!(first <= 64 * 1024 && first < size / 10, "leu {first} de {size}");
        assert_eq!(read_by(ask), 0);
        let more = row("/depois", "nada");
        append(&jsonl, &more);
        assert_eq!(read_by(ask), more.len() as u64, "releu o que já tinha lido");
    }

    #[test]
    fn a_path_that_does_not_exist_reads_the_conversation_once() {
        let dir = tempfile::tempdir().unwrap();
        let (jsonl, project, size) = long_conversation(dir.path());
        let ask = |path: &str, status: u16| {
            assert_eq!(resolve(&project, Transcript::File(&jsonl), path, false).unwrap_err().status, status);
        };
        assert_eq!(read_by(|| ask("nunca.txt", 403)), size);
        assert_eq!(read_by(|| ask("nunca.txt", 403)), 0);
        std::fs::remove_file(project.join("a.txt")).unwrap();
        assert_eq!(read_by(|| ask("a.txt", 404)), size, "a citação e as menções saem da mesma leitura");
        assert_eq!(read_by(|| ask("a.txt", 404)), 0);
        let more = row("/depois", "nada");
        append(&jsonl, &more);
        assert_eq!(read_by(|| ask("a.txt", 404)), more.len() as u64);
        assert_eq!(read_by(|| ask("nunca.txt", 403)), more.len() as u64);
    }

    #[test]
    fn a_reading_that_stopped_early_continues_from_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (jsonl, project, size) = long_conversation(dir.path());
        let paths = ["a.txt".to_owned()];
        let recent = project.to_string_lossy().into_owned();
        let early = read_by(|| {
            let (cited, _) = trace(Transcript::File(&jsonl), &paths, &[], &|_, folder| folder == Some(recent.as_str()));
            assert_eq!(cited, json!({"a.txt": [recent]}));
        });
        let more = row("/depois", "e a.txt");
        append(&jsonl, &more);
        // A pasta mais nova já não basta: falta o que ficou antes do ponto em que a leitura parou.
        let rest = read_by(|| assert_eq!(cited(&jsonl, &paths), json!({"a.txt": ["/depois", recent, "/antes"]})));
        assert!(rest <= size + more.len() as u64 && early < size / 10, "leu {early} e depois {rest} de {size}");
    }

    /// Números repetíveis para o ensaio abaixo.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % sides
        }
        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[self.roll(from.len())]
        }
    }

    #[test]
    fn any_order_of_questions_on_a_growing_conversation_matches_a_full_reading() {
        // Caminhos que começam um pelo outro, com espaço, acento e contrabarra, citados e nunca citados.
        let paths = [
            "/tmp/a.png", "/tmp/a.png.bak", "/tmp/a", "/tmp/dir/a.png", r"C:\Users\Ana\shot 1.png", r"C:\Users\Ana",
            "docs/ação.md", "ação.md", "src/app.rs", "app.rs", "web/src/app.rs", "/var/log/nunca.txt", "x", "ab",
        ];
        let filler = ["veja", "print em", "depois de", "e também", "```", "\\n", "(", "nada aqui", "/", "./"];
        let mut dice = Dice(7);
        for case in 0..200 {
            let dir = tempfile::tempdir().unwrap();
            let jsonl = dir.path().join("c.jsonl");
            for step in 0..6 {
                let mut text = String::new();
                for _ in 0..dice.roll(12) {
                    let words: Vec<&str> = (0..1 + dice.roll(6))
                        .map(|_| if dice.roll(3) == 0 { dice.pick(&paths) } else { dice.pick(&filler) })
                        .collect();
                    text += &row(dice.pick(&["/proj/a", "/proj/b", ""]), &words.join(dice.pick(&[" ", "", ": "])));
                }
                match dice.roll(12) {
                    // Regravado no lugar: tudo o que estava guardado deixa de valer.
                    0 => std::fs::write(&jsonl, &text).unwrap(),
                    // Linha ainda sendo escrita.
                    1 => append(&jsonl, text.trim_end_matches('\n')),
                    _ => append(&jsonl, &text),
                }
                for _ in 0..1 + dice.roll(3) {
                    let asked: Vec<String> = (0..1 + dice.roll(4)).map(|_| dice.pick(&paths).to_owned()).collect();
                    let lines = rows(&jsonl);
                    assert_eq!(
                        cwds(Transcript::File(&jsonl), &asked),
                        cwds(Transcript::Rows(&lines), &asked),
                        "caso {case}, passo {step}: {asked:?}"
                    );
                    // Parar cedo não muda a pasta escolhida: é a mais nova das que bastam.
                    let good = dice.pick(&["/proj/a", "/proj/b", "/nenhuma"]);
                    let chosen = |source: Transcript<'_>| {
                        let (cited, _) = trace(source, &asked, &asked, &|_, folder| folder == Some(good));
                        let first = |path: &String| cited[path].as_array().map(|folders| folders.iter().any(|folder| folder == good));
                        asked.iter().map(first).collect::<Vec<_>>()
                    };
                    assert_eq!(chosen(Transcript::File(&jsonl)), chosen(Transcript::Rows(&lines)), "caso {case}, passo {step}: {asked:?}");
                    assert_eq!(
                        elsewhere_many(Transcript::File(&jsonl), &asked),
                        elsewhere_many(Transcript::Rows(&lines), &asked),
                        "menções, caso {case}, passo {step}: {asked:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn mentions_match_a_full_scan_as_the_conversation_grows() {
        let dir = tempfile::tempdir().unwrap();
        let (jsonl, shot) = (dir.path().join("c.jsonl"), dir.path().join("shots").join("final.png"));
        std::fs::create_dir_all(shot.parent().unwrap()).unwrap();
        std::fs::write(&shot, b"png").unwrap();
        // Mais menções do que a resposta leva: o que fica guardado é cortado no caminho.
        append(&jsonl, &(0..1100).map(|i| row("/proj", &format!("rascunho em pasta{i}/final.png"))).collect::<String>());
        for round in 0..3 {
            append(&jsonl, &row("/proj", &format!("print em {} e em shots/final.png, rodada {round}", shot.display())));
            let found = elsewhere(Transcript::File(&jsonl), "final.png");
            assert_eq!(found, elsewhere(Transcript::Rows(&rows(&jsonl)), "final.png"), "rodada {round}");
            // No Windows o caminho absoluto leva contrabarra, e este casamento só olha `/`.
            if cfg!(unix) {
                assert_eq!(found[0], json!([shot.to_string_lossy()]));
            }
            assert_eq!(found[1][0], "shots/final.png");
        }
    }
}
