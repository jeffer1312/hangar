use gpui_kit::ImageFormat;
use crate::api::dto::{ChatEventExt, CommandInfo, Uploaded};

// Os parsers do core e do backend só reconhecem o marcador em português, qualquer que seja o idioma da tela.
pub const IMAGE_MARK: &str = "📎 imagem: ";
pub const FILE_MARK: &str = "📎 arquivo: ";
const SUGGEST_MAX: usize = 8;

const INPUT_HISTORY_MAX: usize = 10;

#[derive(Default)]
enum SeedState {
    #[default]
    None,
    Partial { source: String, had_entries: bool },
    Complete(String),
}

/// Últimos envios do campo; os rascunhos da navegação não alteram o que foi enviado.
#[derive(Default)]
pub struct InputHistory {
    entries: Vec<(u64, String)>,
    edits: std::collections::HashMap<u64, String>,
    position: Option<u64>,
    draft: String,
    next_id: u64,
    seeded: SeedState,
}

impl InputHistory {
    pub fn reset_navigation(&mut self) {
        self.edits.clear();
        self.position = None;
        self.draft.clear();
    }

    pub fn record(&mut self, text: &str) {
        if text.trim().is_empty() { return; }
        self.next_id += 1;
        self.entries.push((self.next_id, text.to_owned()));
        if self.entries.len() > INPUT_HISTORY_MAX { self.entries.remove(0); }
        self.edits.retain(|id, _| Some(*id) == self.position || self.entries.iter().any(|(entry, _)| entry == id));
    }

    /// Nada que venha desta conversa muda mais o histórico.
    pub fn seed_complete(&self, source: &str) -> bool { matches!(&self.seeded, SeedState::Complete(seen) if seen == source) }

    /// Semeia o histórico com as mensagens do usuário já carregadas da conversa, sem duplicar envios locais nem
    /// perder rascunho ou edição em curso.
    pub fn seed(&mut self, source: &str, prior: &[String], complete: bool) {
        if source.is_empty() || self.seed_complete(source) { return; }
        let same_partial_with_entries = matches!(&self.seeded, SeedState::Partial { source: seen, had_entries: true } if seen == source);
        // Transcript novo da mesma sessão (recriada com o nome, /clear) é mais recente que tudo o que já estava.
        let newer_source = matches!(&self.seeded, SeedState::Partial { source: seen, .. } | SeedState::Complete(seen) if seen != source);
        let prior: Vec<&str> = prior.iter().map(String::as_str).filter(|text| !text.trim().is_empty()).collect();
        if !prior.is_empty() {
            let live: Vec<&str> = self.entries.iter().map(|(_, text)| text.as_str()).collect();
            let same_text = |a: &&str, b: &&str| a.trim() == b.trim();
            let (before, after): (&[&str], &[&str]) = if live.is_empty() {
                (&prior[..], &[])
            } else if let Some(at) = prior.windows(live.len()).rposition(|window| {
                window.iter().zip(&live).all(|(a, b)| same_text(a, b))
            }) {
                (&prior[..at], &prior[at + live.len()..])
            } else {
                let max_overlap = prior.len().min(live.len());
                let suffix_overlap = (1..=max_overlap).rev().find(|&len| {
                    prior[prior.len() - len..].iter().zip(&live[..len]).all(|(a, b)| same_text(a, b))
                });
                let prefix_overlap = (1..=max_overlap).rev().find(|&len| {
                    live[live.len() - len..].iter().zip(&prior[..len]).all(|(a, b)| same_text(a, b))
                });
                match (suffix_overlap, prefix_overlap) {
                    (Some(s), Some(p)) if p > s || (p == s && same_partial_with_entries) => (&[], &prior[p..]),
                    (Some(s), _) => (&prior[..prior.len() - s], &[]),
                    (None, Some(p)) => (&[], &prior[p..]),
                    // Janela que deslizou com um envio local ainda fora dela: só o que vem depois do trecho já guardado entra.
                    (None, None) if same_partial_with_entries || newer_source => {
                        let known = (1..=max_overlap).rev().filter(|_| same_partial_with_entries).find(|&len| {
                            live.windows(len).any(|window| window.iter().zip(&prior[..len]).all(|(a, b)| same_text(a, b)))
                        });
                        (&[], &prior[known.unwrap_or(0)..])
                    }
                    (None, None) => (&prior[..], &[]),
                }
            };
            let room = INPUT_HISTORY_MAX.saturating_sub(self.entries.len());
            let take = before.len().min(room);
            if take > 0 {
                let mut prepended = Vec::with_capacity(take + self.entries.len());
                for &text in &before[before.len() - take..] {
                    self.next_id += 1;
                    prepended.push((self.next_id, text.to_owned()));
                }
                prepended.append(&mut self.entries);
                self.entries = prepended;
            }
            for &text in after {
                self.record(text);
            }
        }
        let had_entries = same_partial_with_entries || !prior.is_empty();
        self.seeded = if complete || self.entries.len() >= INPUT_HISTORY_MAX {
            SeedState::Complete(source.to_owned())
        } else {
            SeedState::Partial { source: source.to_owned(), had_entries }
        };
    }

    pub fn navigate(&mut self, previous: bool, current: &str) -> Option<String> {
        if self.entries.is_empty() { return None; }
        if let Some(id) = self.position { self.edits.insert(id, current.to_owned()); }
        else { self.draft = current.to_owned(); }
        let index = self.position.and_then(|id| self.entries.iter().position(|(entry, _)| *entry == id));
        let next = match (previous, self.position, index) {
            (true, None, _) => Some(self.entries.len() - 1),
            (true, Some(_), Some(index)) => Some(index.saturating_sub(1)),
            // O aceite pode remover a entrada que está no campo: ↑ a conserva e ↓ segue para a mais antiga restante.
            (true, Some(_), None) => return Some(current.to_owned()),
            (false, None, _) => return None,
            (false, Some(_), Some(index)) => (index + 1 < self.entries.len()).then_some(index + 1),
            (false, Some(_), None) => Some(0),
        };
        self.position = next.map(|index| self.entries[index].0);
        Some(match next {
            Some(index) => {
                let (id, text) = &self.entries[index];
                self.edits.get(id).unwrap_or(text).clone()
            }
            None => self.draft.clone(),
        })
    }
}

/// Texto digitado pelo usuário num evento da conversa: ignora recados entre sessões, cartões automáticos, tarefas agendadas,
/// anexos e referências.
pub fn history_entry_from_event(event: &crate::api::dto::ChatEvent) -> Option<String> {
    if event.kind != "user_msg" || event.queued() || event.id.starts_with("held:") || event.task_card.is_some() { return None; }
    let body = event.body();
    if crate::cards::codex_subagent(&body).is_some() || crate::cards::baton(&body).is_some()
        || body.trim_start().starts_with(crate::cards::BATON_PREFIX) { return None; }
    let without_marks = parse_marked(&body).map(|marked| marked.caption).unwrap_or(body);
    if crate::cards::peer_message(&without_marks).is_some() { return None; }
    let text = if without_marks.contains("<hangar-ref") {
        let segments = crate::context_refs::parse(&without_marks);
        if segments.iter().any(|segment| matches!(segment, crate::context_refs::Segment::Ref(_))) {
            segments.into_iter().filter_map(|segment| match segment {
                crate::context_refs::Segment::Text(text) => Some(text),
                crate::context_refs::Segment::Ref(_) => None,
            }).collect::<String>().trim().to_owned()
        } else {
            without_marks
        }
    } else {
        without_marks
    };
    (!text.trim().is_empty()).then_some(text)
}

/// `encodeURIComponent`: o backend decodifica o X-Filename com a mesma regra.
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) { out.push(byte as char); }
        else { out.push_str(&format!("%{byte:02X}")); }
    }
    out
}

pub fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

/// csv/tsv/txt: anexo quando citados com pasta; o nome solto e o lido pela ferramenta seguem como texto (`isTextData` do core).
pub fn is_text_data(name: &str) -> bool {
    matches!(extension(name).as_str(), "csv" | "tsv" | "txt")
}

pub fn image_format(name: &str) -> Option<ImageFormat> {
    Some(match extension(name).as_str() {
        "png" => ImageFormat::Png, "jpg" | "jpeg" => ImageFormat::Jpeg, "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif, "bmp" => ImageFormat::Bmp, "tif" | "tiff" => ImageFormat::Tiff,
        _ => return None,
    })
}

/// Tem prévia como imagem: os formatos de `image_format` e o SVG, desenhado aqui sem rede nem arquivo do disco.
pub fn previewable(name: &str) -> bool { image_format(name).is_some() || extension(name) == "svg" }

pub fn mime_for(name: &str) -> &'static str {
    if let Some(format) = image_format(name) { return format.mime_type(); }
    match extension(name).as_str() {
        "svg" => "image/svg+xml", "pdf" => "application/pdf", "txt" | "log" => "text/plain", "md" => "text/markdown",
        "json" => "application/json", "csv" => "text/csv", "html" | "htm" => "text/html",
        "mp4" | "m4v" => "video/mp4", "mov" => "video/quicktime", "webm" => "video/webm", "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg", "wav" => "audio/wav", "ogg" => "audio/ogg", "m4a" => "audio/mp4",
        "zip" => "application/zip", _ => "application/octet-stream",
    }
}

pub fn is_audio(name: &str) -> bool { mime_for(name).starts_with("audio/") }

/// Abrir com o programa do sistema só vale para tipo passivo conhecido: imagem, vídeo, áudio, pdf, texto e dados,
/// documento de escritório sem macro, pacote compactado e psd. O resto só salva: o arquivo pode vir de outra máquina, e
/// a lista do que o sistema executaria (ou abre num programa que roda script) nunca fica completa.
pub fn openable(name: &str) -> bool {
    matches!(extension(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tiff" | "tif" | "heic" | "avif" | "ico"
        | "mp4" | "mov" | "webm" | "mkv" | "m4v" | "avi"
        | "mp3" | "wav" | "m4a" | "ogg" | "flac" | "aac" | "opus"
        | "pdf"
        | "txt" | "log" | "md" | "csv" | "tsv" | "json" | "yaml" | "yml" | "toml"
        | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "epub"
        | "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar"
        | "psd")
}

/// O nome conferido tem de ser o do arquivo que o sistema vai receber: um symlink `a.pdf` pode apontar para `x.bat`.
pub fn openable_path(path: &std::path::Path) -> bool {
    path.file_name().is_some_and(|name| openable(&name.to_string_lossy()))
}

/// Nome de arquivo seguro para gravar no disco local: só o último componente, sem controle nem ponto inicial.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let clean = clean.trim().trim_start_matches('.').to_owned();
    // O corte preserva a extensão: é por ela que se decide se o arquivo pode abrir.
    let clean = match clean.rsplit_once('.') {
        _ if clean.chars().count() <= 120 => clean,
        Some((stem, ext)) if !ext.is_empty() && ext.chars().count() <= 16 => {
            format!("{}.{ext}", stem.chars().take(120 - ext.chars().count() - 1).collect::<String>())
        }
        _ => clean.chars().take(120).collect(),
    };
    if clean.is_empty() { "arquivo".into() } else { clean }
}

pub fn basename(path: &str) -> &str { path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path) }

/// Mesma linha que o compositor web monta: legenda, " — ", e os marcadores separados por espaço.
pub fn compose_prompt(caption: &str, uploads: &[(bool, Uploaded)], speech: impl Fn(&str) -> String) -> String {
    let mut parts = Vec::new();
    for (image, upload) in uploads {
        parts.push(format!("{}{}", if *image { IMAGE_MARK } else { FILE_MARK }, upload.path));
        for frame in &upload.frames { parts.push(format!("{IMAGE_MARK}{frame}")); }
        if let Some(text) = upload.transcript.as_deref().filter(|t| !t.is_empty()) { parts.push(speech(text)); }
    }
    let caption = caption.trim();
    let attached = parts.join(" ");
    if caption.is_empty() { attached } else if attached.is_empty() { caption.to_owned() } else { format!("{caption} — {attached}") }
}

/// Marcadores de anexo e se são foto. O web grava no idioma da tela de quem enviou (`image:`/`file:` em inglês).
const MARKS: [(&str, bool); 4] = [("imagem:", true), ("image:", true), ("arquivo:", false), ("file:", false)];

/// Legenda canônica (porta de `_cap` do core): o transcript pode gravar só ela.
pub fn caption(text: &str) -> &str {
    let floor = crate::context_refs::refs_end(text);
    let at = text[floor..].find("📎").map(|i| i + floor)
        .filter(|&i| { let rest = text[i..].trim_start_matches("📎").trim_start(); MARKS.iter().any(|(mark, _)| rest.starts_with(mark)) });
    let Some(at) = at else { return text.trim(); };
    let head = text[..at].trim_end();
    head.strip_suffix('—').unwrap_or(head).trim()
}

/// Anexos de uma mensagem do usuário: legenda e nomes no cofre (porta de `parseImageMessage`, com arquivos também).
pub struct Marked { pub caption: String, pub files: Vec<(bool, String)>, pub image_marks: usize }

pub fn parse_marked(text: &str) -> Option<Marked> {
    // Um `📎` dentro de um trecho citado é texto: só valem os marcadores depois do último bloco de referência.
    let floor = crate::context_refs::refs_end(text);
    let mut found = Vec::new();
    for (mark, image) in MARKS {
        let mut from = floor;
        while let Some(i) = text[from..].find("📎").map(|i| i + from) {
            let rest = text[i + "📎".len()..].trim_start();
            if rest.starts_with(mark) { found.push((i, image, text.len() - rest.len() + mark.len())); }
            from = i + "📎".len();
        }
    }
    if found.is_empty() { return None; }
    found.sort_by_key(|f| f.0);
    let mut files = Vec::new();
    for (n, &(_, image, start)) in found.iter().enumerate() {
        let end = found.get(n + 1).map(|f| f.0).unwrap_or(text.len());
        let value = text[start..end].trim();
        // O Claude Code apaga o caminho da foto que absorveu como anexo: marcador sem nome fica sem arquivo.
        let name = value.split_whitespace().next().map(basename).unwrap_or("");
        if !name.is_empty() { files.push((image, name.to_owned())); }
    }
    let mut caption = text[..found[0].0].trim().to_owned();
    while let Some(rest) = caption.strip_prefix("[Image #").and_then(|r| r.split_once(']')).map(|(_, r)| r.trim_start().to_owned()) { caption = rest; }
    if let Some(head) = caption.strip_suffix('—') { caption = head.trim().to_owned(); }
    let image_marks = found.iter().filter(|f| f.1).count();
    Some(Marked { caption, files, image_marks })
}

const EXTS: [&str; 45] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp", "mp4", "mov", "webm", "mkv", "m4v", "avi",
    "mp3", "wav", "m4a", "ogg", "flac", "aac", "html", "htm", "pdf", "tiff", "tif", "json",
    "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp",
    "csv", "tsv", "txt", "zip", "tar", "gz", "tgz", "7z", "rar"];

fn ends_path(text: &str, end: usize) -> bool {
    let rest = &text[end..];
    match rest.chars().next() {
        None => true,
        Some('.') => rest[1..].chars().next().is_none_or(char::is_whitespace),
        Some(c) => c.is_whitespace() || ")]\"'`,;:*>".contains(c),
    }
}

// Candidato termina numa extensão conhecida seguida de fim, espaço ou delimitador (regras de `parseFilePaths`).
fn close_path(text: &str, start: usize, spaces: bool) -> Option<usize> {
    for (i, ch) in text[start..].char_indices() {
        let at = start + i;
        if ch == '\n' || ch == '`' || (!spaces && ch.is_whitespace()) { return None; }
        // Nome do Windows não tem `:`: outra unidade no meio abre outro caminho, e a linha não é varrida a cada `X:\`.
        if at > start && drive(&text[at..]) { return None; }
        // Espaço seguido de `/` (ou de outra unidade do Windows) abre outro caminho: "/tmp/app.ts e /tmp/a.png" são dois.
        if ch.is_whitespace() && { let next = &text[at + ch.len_utf8()..]; next.starts_with('/') || next.starts_with("~/") || drive(next) } { return None; }
        if ch != '.' || at == start { continue; }
        let tail = &text[at + 1..];
        for ext in EXTS {
            if tail.get(..ext.len()).is_some_and(|t| t.eq_ignore_ascii_case(ext)) && ends_path(text, at + 1 + ext.len()) {
                return Some(at + 1 + ext.len());
            }
        }
    }
    None
}

/// Começa com unidade do Windows (`C:\` ou `C:/`), o caminho que uma sessão numa máquina Windows cita.
fn drive(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Converte um destino `file:///...` (de link Markdown, como os do Antigravity) em caminho local e linha opcional (`#L10` / `#L10-L20`).
fn parse_file_url(raw: &str) -> Option<(String, Option<u32>)> {
    let raw = link_destination(raw);
    if !raw.starts_with("file://") { return None; }
    let parsed = url::Url::parse(raw).ok().filter(|u| u.scheme() == "file")?;
    if !matches!(parsed.host_str(), None | Some("") | Some("localhost")) { return None; }
    let mut path = percent_decode(parsed.path())?;
    let bytes = path.as_bytes();
    if bytes.len() > 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' && bytes[3] == b'/' {
        path.remove(0);
    }
    if path.is_empty() || path.contains(['\0', '\n', '\r']) { return None; }
    let line = parsed.fragment().and_then(|frag| {
        let digits = frag.strip_prefix('L').or_else(|| frag.strip_prefix('l')).unwrap_or(frag);
        let digits = digits.split('-').next().unwrap_or(digits);
        digits.parse::<u32>().ok().filter(|n| *n > 0)
    });
    Some((path, line))
}

pub(crate) fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16))
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// O destino de um link Markdown sem `<>` e sem título (`[a](file:///x.pdf "t")`). Espaço sem aspas depois
/// fica no destino: modelo escreve `file:///tmp/meu doc.pdf` sem codificar.
fn link_destination(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some(inside) = raw.strip_prefix('<') {
        return inside.split_once('>').map_or(raw, |(dest, _)| dest.trim());
    }
    for quote in ['"', '\''] {
        if let Some(body) = raw.strip_suffix(quote)
            && let Some(open) = body.rfind(quote)
            && body[..open].ends_with([' ', '\t'])
        {
            return body[..open].trim_end();
        }
    }
    raw
}

/// Onde fecha o link depois do destino: `)` direto ou depois de um título entre aspas (`"t")`).
fn link_title_end(after: &str) -> Option<usize> {
    let blank = |s: &str| s.len() - s.trim_start_matches([' ', '\t']).len();
    let gap = blank(after);
    let tail = &after[gap..];
    let title = match *tail.as_bytes().first()? {
        b')' => 0,
        quote @ (b'"' | b'\'') => {
            let shut = tail[1..].find([quote as char, '\n'])? + 1;
            if tail.as_bytes()[shut] != quote { return None; }
            shut + 1 + blank(&tail[shut + 1..])
        }
        _ => return None,
    };
    tail[title..].starts_with(')').then_some(gap + title)
}

/// Fim do destino de um link Markdown logo após `](`, suportando `<...>` e parênteses balanceados (sem cruzar `\n`).
fn markdown_link_dest_end(rest: &str) -> Option<usize> {
    if let Some(after_lt) = rest.strip_prefix('<') {
        let close = after_lt.find(['>', '\n'])?;
        if after_lt.as_bytes()[close] != b'>' { return None; }
        let after = &after_lt[close + 1..];
        return link_title_end(after).map(|end| 1 + close + 1 + end);
    }
    let mut depth = 0usize;
    for (i, b) in rest.bytes().enumerate() {
        match b {
            b'\n' => return None,
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(i),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Caminhos citados com extensão conhecida: absolutos (`/`, `~/`, `C:\`), relativos com diretório e links Markdown `file:///...`.
pub fn cited_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // csv/txt seguido de `:linha` é referência a código (chip), não anexo.
    let mut push = |path: &str, end: usize| {
        let line = text[end..].strip_prefix(':').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        if !(line && is_text_data(path)) && !out.iter().any(|p| p == path) { out.push(path.to_owned()); }
    };
    let prev = |i: usize| text[..i].chars().next_back();
    let mut skip_to = 0;
    for (i, ch) in text.char_indices() {
        if i < skip_to { continue; }
        if ch == '[' {
            let rest = &text[i + 1..];
            if let Some(close) = rest.find(['[', ']', '\n']).filter(|&c| rest[c..].starts_with("](")) {
                let target_start = i + 1 + close + 2;
                if let Some(end_rel) = markdown_link_dest_end(&text[target_start..]) {
                    let target = &text[target_start..target_start + end_rel];
                    if let Some((path, line)) = parse_file_url(target) {
                        let ext = extension(&path);
                        if EXTS.contains(&ext.as_str()) && !(line.is_some() && is_text_data(&path)) {
                            push(&path, target_start + end_rel + 1);
                        }
                        skip_to = target_start + end_rel + 1;
                        continue;
                    }
                }
            }
        }
        let absolute = ch == '/' || (ch == '~' && text[i + 1..].starts_with('/')) || drive(&text[i..]);
        // `*` antes vale: caminho em negrito (`**/tmp/x.jpg**`) também é citado.
        if absolute && prev(i).is_none_or(|p| !(p.is_alphanumeric() || "_.~:/".contains(p))) {
            if let Some(end) = close_path(text, i, true) { push(&text[i..end], end); skip_to = end; continue; }
        }
        let word = |c: char| c.is_alphanumeric() || "_.-".contains(c);
        if word(ch) && prev(i).is_none_or(|p| !(p.is_alphanumeric() || "_/~.:*-\\".contains(p))) {
            if let Some(end) = close_path(text, i, false) {
                let candidate = &text[i..end];
                if candidate.contains('/') && candidate.chars().all(|c| word(c) || c == '/') && !candidate.contains("//") {
                    push(candidate, end);
                    skip_to = end;
                }
            }
        }
    }
    out
}

/// Caminhos citados que a bolha já mostra como anexo embaixo e por isso saem do texto. O `.json` fica de fora: ele
/// vira chip de citação, que já mostra só o nome.
pub fn attachment_paths(text: &str) -> Vec<String> {
    cited_paths(text).into_iter().filter(|path| extension(path) != "json").collect()
}

/// Trecho de `line` em `at` que cita um anexo escondido (`hideAttachmentPaths` do core): link (ou imagem) de
/// markdown, caminho entre crases ou solto. Devolve quanto ele ocupa e o que fica no lugar: o rótulo do link ou o nome.
fn hidden_at(line: &str, at: usize, hidden: &[String]) -> Option<(usize, String)> {
    let rest = &line[at..];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let bang = usize::from(rest.starts_with("!["));
    if rest[bang..].starts_with('[') {
        let inner = &rest[bang + 1..];
        let close = inner.find(['[', ']', '\n']).filter(|i| inner[*i..].starts_with(']'))?;
        let target = inner[close..].strip_prefix("](")?;
        if let Some(end_paren) = markdown_link_dest_end(target) {
            if let Some((decoded, line)) = parse_file_url(&target[..end_paren]) {
                if !(line.is_some() && is_text_data(&decoded)) && hidden.iter().any(|path| path == &decoded) {
                    return Some((bang + 1 + close + 2 + end_paren + 1, inner[..close].to_owned()));
                }
            }
        }
        for path in hidden {
            for (open, shut) in [("<", ">)"), ("", ")")] {
                if target.strip_prefix(open).and_then(|t| t.strip_prefix(path.as_str())).is_some_and(|t| t.starts_with(shut)) {
                    return Some((bang + 1 + close + 2 + open.len() + path.len() + shut.len(), inner[..close].to_owned()));
                }
            }
        }
        return None;
    }
    let tick = rest.starts_with('`');
    let body = &rest[usize::from(tick)..];
    if !tick && line[..at].chars().next_back().is_some_and(|c| word(c) || ".~/-".contains(c)) { return None; }
    hidden.iter().find_map(|path| {
        let after = body.strip_prefix(path.as_str())?;
        let mut next = after.chars();
        let ends = match next.next() {
            None => true,
            Some('.') => !next.next().is_some_and(word),
            // `caminho:12` é referência a código: fica como está.
            Some(':') => !next.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => !(word(c) || c == '-'),
        };
        if !ends || (tick && !after.starts_with('`')) { return None; }
        let name = basename(path);
        Some(if tick { (path.len() + 2, format!("`{name}`")) } else { (path.len(), name.to_owned()) })
    })
}

/// A linha só tem anexos escondidos (e pontuação, marcador de lista): ela some inteira.
fn only_hidden(line: &str, hidden: &[String]) -> bool {
    let (mut at, mut found) = (0, false);
    while at < line.len() {
        if let Some((used, _)) = hidden_at(line, at, hidden) { found = true; at += used; continue; }
        let ch = line[at..].chars().next().unwrap();
        if ch.is_alphanumeric() { return false; }
        at += ch.len_utf8();
    }
    found
}

const CODE_EXTS: &str = "svelte|tsx|ts|jsx|js|mjs|cjs|py|pas|dfm|cs|dart|md|json|yaml|yml|toml|scss|css|html|sql|sh|fish|ps1|env|lock|txt|csv|xml|ini|cfg|conf";

#[derive(Clone, Debug, PartialEq)]
pub struct CodeReference { pub path: String, pub line: Option<u32>, pub start: usize, pub end: usize }

fn code_path(path: &str, absolute: bool) -> bool {
    if path.contains("://") || path.split('/').any(|part| matches!(part, ".git" | "node_modules")) { return false; }
    let name = basename(path);
    if matches!(name, "Dockerfile" | "Makefile") { return true; }
    let Some((stem, ext)) = name.rsplit_once('.') else { return false; };
    ((absolute || !stem.is_empty()) && CODE_EXTS.split('|').any(|known| ext == known)) || (absolute && !stem.is_empty() && !stem.ends_with('.')
        && (1..=12).contains(&ext.len()) && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        && ext.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)))
}

/// Posições e ocorrências do core; nome puro só é reconhecido em código ou destino de link.
pub fn code_references(text: &str) -> Vec<CodeReference> {
    let mut out = Vec::new();
    let mut consumed = 0;
    for (start, ch) in text.char_indices() {
        if start < consumed { continue; }
        // Absoluto entre aspas pode ter espaço ("/home/x/Área de trabalho/a.sql"); sem espaço, a regra de baixo já pega.
        if matches!(ch, '"' | '\'') && let Some(len) = text[start + 1..].find(ch) {
            let path = &text[start + 1..start + 1 + len];
            if (path.starts_with('/') || path.starts_with("~/")) && path.contains(' ') && !path.contains(['\n', '\t']) && code_path(path, true) {
                out.push(CodeReference { path: path.to_owned(), line: None, start: start + 1, end: start + 1 + len });
                consumed = start + 1 + len;
                continue;
            }
        }
        let previous = text[..start].chars().next_back();
        let absolute = ch == '/' || (ch == '~' && text[start..].starts_with("~/"));
        let word = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        if absolute {
            if previous.is_some_and(|c| c.is_alphanumeric() || "_.~:/*".contains(c)) { continue; }
        } else if !word(ch) || previous.is_some_and(|c| c.is_alphanumeric() || "_/~.:*-".contains(c)) { continue; }
        for (offset, next) in text[start..].char_indices().skip(1).chain(std::iter::once((text.len() - start, ' '))) {
            let end = start + offset;
            let path = &text[start..end];
            if ends_path(text, end) && code_path(path, absolute)
                && (absolute || (path.contains('/') && !path.contains("//") && path.chars().all(|c| word(c) || c == '/'))) {
                let (line, suffix) = citation_line(&text[end..]);
                consumed = end + suffix;
                out.push(CodeReference { path: path.to_owned(), line, start, end: consumed });
                break;
            }
            if next.is_whitespace() || "\"'`)]".contains(next) { break; }
        }
    }
    out
}

/// Caminhos absolutos sem aspas que terminam em `tail` e têm espaço no meio ("/home/j/Área de trabalho/x.sql"): o
/// leitor normal corta no espaço. Um candidato por começo possível na linha, do mais longo ao mais curto; quem confere
/// qual existe é o disco ou o backend.
pub fn spaced_paths(text: &str, tail: &str) -> Vec<String> {
    let mut out = Vec::new();
    if tail.is_empty() { return out; }
    for (at, _) in text.match_indices(tail) {
        let end = at + tail.len();
        let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        for (start, ch) in text[line_start..at].char_indices().map(|(ix, c)| (line_start + ix, c)) {
            let opens = ch == '/' || (ch == '~' && text[start..].starts_with("~/"));
            let previous = text[..start].chars().next_back();
            if !opens || previous.is_some_and(|c| !c.is_whitespace() && !"\"'(=`".contains(c)) { continue; }
            let path = &text[start..end];
            if path.contains(' ') && !out.iter().any(|p: &String| p == path) { out.push(path.to_owned()); }
        }
    }
    out
}

/// Pastas absolutas dos `cd` de um comando (`cd "/a b/c" && …`, `cd /x;`): caminho relativo citado depois dele é dali.
pub fn cd_dirs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices("cd ") {
        if text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') { continue; }
        let rest = text[at + 3..].trim_start();
        let dir = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].find(quote).map(|end| &rest[1..1 + end]),
            _ => Some(rest.split(|c: char| c.is_whitespace() || ";&|)".contains(c)).next().unwrap_or("")),
        };
        if let Some(dir) = dir.map(|d| d.trim_end_matches('/')).filter(|d| (d.starts_with('/') || d.starts_with("~/")) && !d.contains('\n')) {
            if !out.iter().any(|d2: &String| d2 == dir) { out.push(dir.to_owned()); }
        }
    }
    out
}

fn citation_line(tail: &str) -> (Option<u32>, usize) {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let Some(rest) = tail.strip_prefix(':') else { return (None, 0); };
    let count = digits(rest);
    if count == 0 { return (None, 0); }
    let mut used = count + 1;
    if let Some(column) = tail[used..].strip_prefix(':') {
        let count = digits(column);
        if count > 0 { used += count + 1; }
    }
    (rest[..count].parse::<u32>().ok().filter(|line| *line > 0), used)
}

fn inline_reference(value: &str, link: bool) -> Option<CodeReference> {
    let value = if link { link_destination(value) } else { value.strip_prefix('<').and_then(|s| s.strip_suffix('>')).unwrap_or(value) };
    if value.is_empty() || value.starts_with(['#', '?']) { return None; }
    if link && let Some((path, line)) = parse_file_url(value) {
        return Some(CodeReference { path, line, start: 0, end: value.len() });
    }
    if value.contains("://") { return None; }
    let suffix = value.rfind(':').and_then(|_| value.char_indices().find_map(|(at, c)| {
        let (line, used) = citation_line(&value[at..]);
        (c == ':' && used > 0 && at + used == value.len()).then_some((at, line))
    }));
    let (path, line) = suffix.map_or((value, None), |(at, line)| (&value[..at], line));
    if path.contains(':') || (path.starts_with('.') && !path.contains('/') && path != ".env") { return None; }
    if !link && path.contains(char::is_whitespace) && !path.starts_with('/') && !path.starts_with("~/") { return None; }
    if !link {
        let candidate = format!("{}{}", if path.starts_with('/') || path.starts_with("~/") { "" } else { "/" }, path.replace(' ', "%20"));
        if !code_references(&candidate).first().is_some_and(|r| r.start == 0 && r.end == candidate.len()) { return None; }
    }
    Some(CodeReference { path: path.to_owned(), line, start: 0, end: value.len() })
}

/// Isola as citações para o plugin inline do kit sem transformar código cercado ou URLs.
pub fn citation_markdown(source: &str) -> String { citation_markdown_with(source, &|_| false) }

/// Caminho e linha (maior que zero) de um link de citação `hangar-file:`; `None` em qualquer outro endereço.
pub fn citation_target(url: &str) -> Option<(String, Option<u32>)> {
    let url = url::Url::parse(url).ok().filter(|url| url.scheme() == "hangar-file")?;
    let path = url.query_pairs().find(|(key, _)| key == "path")?.1.into_owned();
    let line = url.query_pairs().find(|(key, _)| key == "line").and_then(|(_, value)| value.parse::<u32>().ok()).filter(|n| *n > 0);
    Some((path, line))
}

/// O texto que o chip de citação mostra: `caminho:linha`.
pub fn citation_text(path: &str, line: Option<u32>) -> String { format!("{path}{}", line.map(|n| format!(":{n}")).unwrap_or_default()) }

/// Os caminhos que viraram chip num texto já passado por `citation_markdown`.
pub fn citation_paths(markdown: &str) -> Vec<String> {
    markdown.match_indices("](hangar-file:?").filter_map(|(at, _)| {
        let rest = &markdown[at + 2..];
        citation_target(&rest[..rest.find(')')?]).map(|(path, _)| path)
    }).collect()
}

/// Como `citation_markdown`, mas o caminho que `dead` diz que não abre fica como texto: chip que não abre não se clica.
pub fn citation_markdown_with(source: &str, dead: &dyn Fn(&str) -> bool) -> String {
    citation_markdown_mapped(source, dead, &[], &mut crate::source_map::Edits::default())
}

/// Como `citation_markdown_with`, anotando em `edits` cada trecho trocado por um chip. Os caminhos de `hidden` já
/// aparecem como anexo: a linha que só os tinha some e, no meio da frase, fica o nome do arquivo.
pub fn citation_markdown_mapped(source: &str, dead: &dyn Fn(&str) -> bool, hidden: &[String], edits: &mut crate::source_map::Edits) -> String {
    citation_markdown_resumed(source, dead, hidden, edits, &mut None)
}

/// Cerca de código aberta no fim de um texto: o marcador e o tamanho dele.
pub type CitationFence = Option<(char, usize)>;

/// Como `citation_markdown_mapped`, para um texto que continua outro em fim de linha: parte da cerca em `fence` e
/// deixa nela a do fim deste.
pub fn citation_markdown_resumed(source: &str, dead: &dyn Fn(&str) -> bool, hidden: &[String], edits: &mut crate::source_map::Edits, fence: &mut CitationFence) -> String {
    let mut hidden = hidden.to_vec();
    hidden.sort_by_key(|path| std::cmp::Reverse(path.len()));
    let mut output = String::with_capacity(source.len());
    let mut line_start = 0;
    let mut squeeze = false;
    for line in source.split_inclusive('\n') {
        let line_at = line_start;
        line_start += line.len();
        if squeeze && line.trim().is_empty() { edits.push(line_at..line_start, output.len()..output.len()); continue; }
        squeeze = false;
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        if let Some(marker) = marker {
            let count = trimmed.chars().take_while(|c| *c == marker).count();
            if count >= 3 && line.len() - trimmed.len() <= 3 {
                match *fence {
                    None => *fence = Some((marker, count)),
                    Some((open, length)) if marker == open && count >= length && trimmed[count..].trim().is_empty() => *fence = None,
                    _ => {},
                }
                output.push_str(line); continue;
            }
        }
        if fence.is_some() || line.starts_with("    ") || line.starts_with('\t') { output.push_str(line); continue; }
        if !hidden.is_empty() && only_hidden(line, &hidden) {
            let last = output.strip_suffix('\n').unwrap_or(&output);
            squeeze = output.is_empty() || last.rsplit('\n').next().is_none_or(|l| l.trim().is_empty());
            edits.push(line_at..line_start, output.len()..output.len());
            continue;
        }
        let refs = code_references(line);
        let mut at = 0;
        while at < line.len() {
            if let Some((used, text)) = hidden_at(line, at, &hidden) {
                let out_from = output.len();
                output.push_str(&text);
                edits.push(line_at + at..line_at + at + used, out_from..output.len());
                at += used;
                continue;
            }
            let rest = &line[at..];
            let code = rest.starts_with('`').then(|| {
                let run = rest.bytes().take_while(|b| *b == b'`').count();
                rest[run..].find(&rest[..run]).map(|end| (run + end + run, &rest[run..run + end]))
            }).flatten();
            let link = rest.starts_with('[').then(|| {
                let close = rest.find(']')?;
                if !rest[close..].starts_with("](") { return None; }
                let end = markdown_link_dest_end(&rest[close + 2..])? + close + 2;
                Some((end + 1, &rest[close + 2..end]))
            }).flatten();
            let protected = code.or(link);
            let reference = match protected {
                Some((_, value)) => inline_reference(value, link.is_some()),
                None => refs.iter().find(|reference| reference.start == at).cloned(),
            };
            let used = protected.map(|(used, _)| used).or_else(|| reference.as_ref().map(|reference| reference.end - at));
            if let Some(used) = used {
                if let Some(reference) = reference.filter(|r| {
                    let ext = extension(&r.path);
                    !EXTS.contains(&ext.as_str()) || matches!(ext.as_str(), "json" | "tif" | "tiff")
                        || is_text_data(&r.path) && (!r.path.contains('/') || r.line.is_some())
                })
                    .filter(|_| at == 0 || !line[..at].ends_with('!'))
                    .filter(|r| !dead(&r.path)) {
                    let suffix = reference.line.map(|n| format!(":{n}")).unwrap_or_default();
                    let out_from = output.len();
                    output.push_str(&format!("[{}{}](hangar-file:?path={}&line={})", basename(&reference.path).replace('[', "\\[").replace(']', "\\]"), suffix,
                        encode_component(&reference.path).replace('(', "%28").replace(')', "%29"), reference.line.unwrap_or(0)));
                    edits.push(line_at + at..line_at + at + used, out_from..output.len());
                } else { output.push_str(&rest[..used]); }
                at += used;
            } else if rest.starts_with("http://") || rest.starts_with("https://") {
                let used = rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len());
                output.push_str(&rest[..used]); at += used;
            } else {
                let ch = rest.chars().next().unwrap(); output.push(ch); at += ch.len_utf8();
            }
        }
    }
    output
}

/// URLs http(s) de imagem (`parseMediaUrls` do core, só imagem): a miniatura é buscada sem o token do servidor.
pub fn image_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut skip_to = 0;
    for (i, _) in text.match_indices("http") {
        let rest = &text[i..];
        if i < skip_to || !(rest.starts_with("http://") || rest.starts_with("https://")) { continue; }
        let end = rest.find(|c: char| c.is_whitespace() || "<>\"'`])".contains(c)).unwrap_or(rest.len());
        skip_to = i + end;
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if image_format(url_name(url)).is_some() && !out.iter().any(|u| u == url) { out.push(url.to_owned()); }
    }
    out
}

/// Nome do arquivo de uma URL, sem consulta nem âncora.
pub fn url_name(url: &str) -> &str { basename(url.split(['?', '#']).next().unwrap_or(url)) }

/// Onde começa a palavra que termina no fim de `before`.
fn word_start(before: &str) -> usize { before.trim_end_matches(|c: char| !c.is_whitespace()).len() }

/// `/nome` sob o cursor, em qualquer ponto do texto (gêmea do `slashTokenAt` do core). `query` vai da barra até o
/// cursor e `range` é a palavra inteira; `whole` diz se a palavra é a mensagem toda, o único caso em que escolher
/// roteia o comando. Segunda barra (caminho, URL) não é nome de comando.
pub struct SlashToken<'a> { pub range: std::ops::Range<usize>, pub query: &'a str, pub whole: bool }

pub fn slash_token(text: &str, cursor: usize) -> Option<SlashToken<'_>> {
    let start = word_start(text.get(..cursor)?);
    if start >= cursor || !text[start..].starts_with('/') { return None; }
    let end = text[cursor..].find(char::is_whitespace).map_or(text.len(), |at| cursor + at);
    if !text[start + 1..end].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-')) { return None; }
    let whole = text[..start].trim().is_empty() && text[end..].trim().is_empty();
    Some(SlashToken { range: start..end, query: &text[start + 1..cursor], whole })
}

/// O campo é só um `/nome` sendo digitado (nem argumento nem outro texto).
pub fn only_command(text: &str) -> bool { slash_token(text, text.len()).is_some_and(|token| token.whole) }

/// Trecho a trocar e texto que entra para completar o token com `name` (gêmea do `replaceSlashToken` do core): o espaço
/// que já vinha depois é reaproveitado, para o cursor sair da palavra e a lista não reabrir com o nome pronto.
pub fn slash_replacement(text: &str, token: &SlashToken, name: &str) -> (std::ops::Range<usize>, String) {
    let end = token.range.end + usize::from(text[token.range.end..].starts_with(' '));
    (token.range.start..end, format!("/{name} "))
}

/// Menção sob o cursor; e-mail não abre o popup. Aceita `@` no início ou após espaço, `(`, `[` ou `,`,
/// sem cortar caminhos que contenham pontuação como `@src/foo(bar`.
pub fn mention_query(text: &str, cursor: usize) -> Option<(std::ops::Range<usize>, &str)> {
    let before = text.get(..cursor)?;
    let token_start = before.trim_end_matches(|c: char| !c.is_whitespace()).len();
    let slice = &before[token_start..];
    let at_rel = slice.rfind('@')?;
    if at_rel > 0 && !matches!(slice[..at_rel].chars().next_back(), Some('(' | '[' | ',')) {
        return None;
    }
    let start = token_start + at_rel;
    let query = before.get(start + 1..)?;
    if query.contains('@') { return None; }
    Some((start..cursor, query))
}

pub fn suggestions<'a>(commands: &'a [CommandInfo], query: &str) -> Vec<&'a CommandInfo> {
    let token = query.to_lowercase();
    let mut ranked: Vec<(u8, &CommandInfo)> = commands.iter().filter_map(|c| {
        let name = c.name.to_lowercase();
        if token.is_empty() { Some((1, c)) } else if name.starts_with(&token) { Some((0, c)) } else if name.contains(&token) { Some((1, c)) } else { None }
    }).collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().take(SUGGEST_MAX).map(|(_, c)| c).collect()
}

pub fn command_description(command: &CommandInfo) -> Option<String> {
    let key = if command.source == "builtin" {
        match command.name.as_str() {
            "goal" => Some("cmd_goal"),
            "plan" => Some("cmd_plan"),
            "pwd" | "cwd" => Some("cmd_pwd"),
            _ => None,
        }
    } else { None };
    key.and_then(|key| crate::i18n::tr_web(key, &Default::default())).or_else(|| command.description.clone())
}

/// Comando que o texto enviado dispara, para exigir a confirmação dos destrutivos mesmo quando digitados.
pub fn typed_command<'a>(commands: &'a [CommandInfo], text: &str) -> Option<&'a CommandInfo> {
    let name = text.trim_start().strip_prefix('/')?.split_whitespace().next()?;
    commands.iter().find(|c| c.name == name)
}

/// `/btw` (ou o `/hangar-btw` que vai à sessão sem terminal), com ou sem pergunta: respondido num painel, fora
/// da conversa.
pub fn side_question(text: &str) -> bool {
    let rest = text.trim_start();
    let rest = rest.strip_prefix("/hangar-btw").or_else(|| rest.strip_prefix("/btw"));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

/// Sem terminal o Claude Code responde o `/btw` embutido como comando local antes de qualquer hook: vai como
/// `/hangar-btw`, que nenhum comando atende e o plugin do Hangar pega e descarta antes do transcript.
pub fn surface_side_question(text: &str) -> String {
    let start = text.len() - text.trim_start().len();
    match text[start..].strip_prefix("/btw") {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => format!("{}/hangar-btw{rest}", &text[..start]),
        _ => text.to_owned(),
    }
}

/// Comando que esta janela não atende aqui: a chave do aviso, ou `None` para enviar. `/model` e `/effort`
/// abrem tela só do terminal; `/btw` só vai com o plugin da sessão anunciando que o responde num painel,
/// senão abriria no terminal um overlay que o app não mostra.
pub fn blocked_command(provider: &str, command: &CommandInfo, btw_ready: bool) -> Option<&'static str> {
    let builtin = provider != "codex" || command.source == "builtin";
    if builtin && matches!(command.name.as_str(), "model" | "effort") { return Some("command_other_surface"); }
    (provider == "claude" && command.name == "btw" && !btw_ready).then_some("command_btw_unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn input_history_keeps_ten_sends_and_restores_the_draft() {
        let mut history = InputHistory::default();
        assert_eq!(history.navigate(true, "rascunho"), None);
        for n in 1..=12 { history.record(&format!("Mensagem {n}")); }
        let mut text = "rascunho com acentuação".to_owned();
        for expected in (3..=12).rev() {
            text = history.navigate(true, &text).unwrap();
            assert_eq!(text, format!("Mensagem {expected}"));
        }
        assert_eq!(history.navigate(true, &text).as_deref(), Some("Mensagem 3"));
        for expected in 4..=12 {
            text = history.navigate(false, &text).unwrap();
            assert_eq!(text, format!("Mensagem {expected}"));
        }
        assert_eq!(history.navigate(false, &text).as_deref(), Some("rascunho com acentuação"));
    }

    #[test]
    fn input_history_edits_do_not_change_sends_or_lose_the_draft() {
        let mut history = InputHistory::default();
        history.record("primeira\nsegunda linha");
        history.record("última");
        assert_eq!(history.navigate(false, "rascunho"), None);
        assert_eq!(history.navigate(true, "rascunho").as_deref(), Some("última"));
        assert_eq!(history.navigate(true, "última editada").as_deref(), Some("primeira\nsegunda linha"));
        assert_eq!(history.navigate(false, "primeira\nsegunda linha").as_deref(), Some("última editada"));
        assert_eq!(history.navigate(false, "última editada").as_deref(), Some("rascunho"));
        history.reset_navigation();
        history.record("nova");
        assert_eq!(history.navigate(true, "").as_deref(), Some("nova"));
        assert_eq!(history.navigate(true, "nova").as_deref(), Some("última"));
        history.reset_navigation();
        history.record(" \n ");
        assert_eq!(history.navigate(true, "").as_deref(), Some("nova"));
    }

    #[test]
    fn input_history_acknowledgment_preserves_an_active_draft() {
        let mut history = InputHistory::default();
        history.record("anterior");
        assert_eq!(history.navigate(true, "rascunho novo").as_deref(), Some("anterior"));
        history.record("envio aceito");
        assert_eq!(history.navigate(false, "anterior editada").as_deref(), Some("envio aceito"));
        assert_eq!(history.navigate(false, "envio aceito").as_deref(), Some("rascunho novo"));
        assert_eq!(history.navigate(true, "rascunho novo").as_deref(), Some("envio aceito"));
        assert_eq!(history.navigate(true, "envio aceito").as_deref(), Some("anterior editada"));
    }

    #[test]
    fn input_history_eviction_keeps_the_active_draft_and_moves_to_the_oldest_remaining_entry() {
        let mut history = InputHistory::default();
        for n in 1..=10 { history.record(&format!("Mensagem {n}")); }
        let mut text = "rascunho".to_owned();
        for _ in 0..10 { text = history.navigate(true, &text).unwrap(); }
        assert_eq!(text, "Mensagem 1");
        history.record("Mensagem 11");
        assert_eq!(history.navigate(false, "Mensagem 1 editada").as_deref(), Some("Mensagem 2"));
        for expected in 3..=11 { assert_eq!(history.navigate(false, &format!("Mensagem {}", expected - 1)).as_deref(), Some(format!("Mensagem {expected}").as_str())); }
        assert_eq!(history.navigate(false, "Mensagem 11").as_deref(), Some("rascunho"));
    }

    #[test]
    fn input_history_seed_loads_prior_messages_without_duplicating_live_sends() {
        let mut history = InputHistory::default();
        let all: Vec<String> = (1..=12).map(|n| format!("Mensagem {n}")).collect();
        history.seed("/brain/a/transcript_full.jsonl", &all, true);
        let mut text = String::new();
        for expected in (3..=12).rev() {
            text = history.navigate(true, &text).unwrap();
            assert_eq!(text, format!("Mensagem {expected}"));
        }
        assert_eq!(history.navigate(true, &text).as_deref(), Some("Mensagem 3"));

        // Primeiro envio já gravado na criação (ex.: Antigravity/Codex/Kimi sem jsonl) não duplica quando o histórico chega.
        let mut created = InputHistory::default();
        created.record("Primeira mensagem");
        created.seed("/brain/b/transcript_full.jsonl", &["Primeira mensagem".into()], true);
        assert_eq!(created.navigate(true, "rascunho").as_deref(), Some("Primeira mensagem"));
        assert_eq!(created.navigate(true, "Primeira mensagem").as_deref(), Some("Primeira mensagem"));
        assert_eq!(created.navigate(false, "Primeira mensagem").as_deref(), Some("rascunho"));

        // Retomada com envio novo: mensagens antigas entram antes do envio local e preservam a navegação aberta.
        let mut resumed = InputHistory::default();
        resumed.record("Mensagem 12");
        assert_eq!(resumed.navigate(true, "rascunho").as_deref(), Some("Mensagem 12"));
        resumed.seed("/brain/c/transcript_full.jsonl", &all, true);
        assert_eq!(resumed.navigate(true, "Mensagem 12 editada").as_deref(), Some("Mensagem 11"));
        assert_eq!(resumed.navigate(false, "Mensagem 11").as_deref(), Some("Mensagem 12 editada"));
        assert_eq!(resumed.navigate(false, "Mensagem 12 editada").as_deref(), Some("rascunho"));
    }

    #[test]
    fn input_history_seed_backfills_second_page_and_stops_once_complete() {
        let mut history = InputHistory::default();
        let page1: Vec<String> = (9..=10).map(|n| format!("Mensagem {n}")).collect();
        let page2: Vec<String> = (1..=10).map(|n| format!("Mensagem {n}")).collect();
        history.seed("/brain/d/transcript_full.jsonl", &page1, false);
        history.record("Mensagem 11");
        history.seed("/brain/d/transcript_full.jsonl", &page2, true);
        let mut seen = Vec::new();
        let mut text = String::new();
        for _ in 0..10 {
            text = history.navigate(true, &text).unwrap();
            seen.push(text.clone());
        }
        let expected: Vec<String> = (2..=11).rev().map(|n| format!("Mensagem {n}")).collect();
        assert_eq!(seen, expected);

        // Após completa, nova leitura da mesma fonte (ex.: volta de outra aba com mensagem de outro aparelho) não repete.
        history.reset_navigation();
        let later: Vec<String> = (1..=12).map(|n| format!("Mensagem {n}")).collect();
        history.seed("/brain/d/transcript_full.jsonl", &later, true);
        assert_eq!(history.navigate(true, "").as_deref(), Some("Mensagem 11"));

        // Antes de completar a página inicial, outra mensagem chegada de fora não duplica as já carregadas.
        let mut partial = InputHistory::default();
        partial.seed("/brain/e/transcript_full.jsonl", &["Mensagem 9".into(), "Mensagem 10".into()], false);
        partial.seed("/brain/e/transcript_full.jsonl", &later, true);
        let mut seen = Vec::new();
        let mut text = String::new();
        for _ in 0..10 {
            text = partial.navigate(true, &text).unwrap();
            seen.push(text.clone());
        }
        let expected: Vec<String> = (3..=12).rev().map(|n| format!("Mensagem {n}")).collect();
        assert_eq!(seen, expected);

        // Janela fixa da prévia avançando (`[A, B]` -> `[B, C]`) anexa só `C` em ordem cronológica, sem duplicar `B`.
        let mut sliding = InputHistory::default();
        sliding.seed("/brain/f/transcript_full.jsonl", &["A".into(), "B".into()], false);
        sliding.seed("/brain/f/transcript_full.jsonl", &["B".into(), "C".into()], false);
        assert_eq!(sliding.navigate(true, "rascunho").as_deref(), Some("C"));
        assert_eq!(sliding.navigate(true, "C").as_deref(), Some("B"));
        assert_eq!(sliding.navigate(true, "B").as_deref(), Some("A"));
        assert_eq!(sliding.navigate(true, "A").as_deref(), Some("A"));
        assert_eq!(sliding.navigate(false, "A").as_deref(), Some("B"));
        assert_eq!(sliding.navigate(false, "B").as_deref(), Some("C"));
        assert_eq!(sliding.navigate(false, "C").as_deref(), Some("rascunho"));

        // Mensagens repetidas: contenção completa (`windows`) vence casamento espúrio de 1 item no sufixo.
        let mut repeated_backfill = InputHistory::default();
        repeated_backfill.seed("/brain/g/transcript_full.jsonl", &["ok".into(), "faz A".into()], false);
        repeated_backfill.seed("/brain/g/transcript_full.jsonl", &["inicio".into(), "ok".into(), "faz A".into(), "ok".into()], true);
        assert_eq!(repeated_backfill.navigate(true, "").as_deref(), Some("ok"));
        assert_eq!(repeated_backfill.navigate(true, "ok").as_deref(), Some("faz A"));
        assert_eq!(repeated_backfill.navigate(true, "faz A").as_deref(), Some("ok"));
        assert_eq!(repeated_backfill.navigate(true, "ok").as_deref(), Some("inicio"));
        assert_eq!(repeated_backfill.navigate(true, "inicio").as_deref(), Some("inicio"));

        // Janela deslizante com mensagem repetida nas pontas: casamento maior (ou empate na mesma parcial) vence.
        let mut repeated_slide = InputHistory::default();
        repeated_slide.seed("/brain/h/transcript_full.jsonl", &["ok".into(), "ajusta A".into(), "ajusta B".into()], false);
        repeated_slide.seed("/brain/h/transcript_full.jsonl", &["ajusta A".into(), "ajusta B".into(), "ok".into()], false);
        assert_eq!(repeated_slide.navigate(true, "").as_deref(), Some("ok"));
        assert_eq!(repeated_slide.navigate(true, "ok").as_deref(), Some("ajusta B"));
        assert_eq!(repeated_slide.navigate(true, "ajusta B").as_deref(), Some("ajusta A"));
        assert_eq!(repeated_slide.navigate(true, "ajusta A").as_deref(), Some("ok"));
        assert_eq!(repeated_slide.navigate(true, "ok").as_deref(), Some("ok"));

        let mut tie_slide = InputHistory::default();
        tie_slide.seed("/brain/i/transcript_full.jsonl", &["ok".into(), "faz A".into()], false);
        tie_slide.seed("/brain/i/transcript_full.jsonl", &["faz A".into(), "ok".into()], false);
        assert_eq!(tie_slide.navigate(true, "").as_deref(), Some("ok"));
        assert_eq!(tie_slide.navigate(true, "ok").as_deref(), Some("faz A"));
        assert_eq!(tie_slide.navigate(true, "faz A").as_deref(), Some("ok"));
        assert_eq!(tie_slide.navigate(true, "ok").as_deref(), Some("ok"));

        // Envio local fora do transcript (em voo ou comando que não vira mensagem) com a janela deslizando não regrava a página.
        let mut unechoed = InputHistory::default();
        unechoed.seed("/brain/j/transcript_full.jsonl", &(6..=10).map(|n| format!("Mensagem {n}")).collect::<Vec<_>>(), false);
        unechoed.record("/compact");
        unechoed.seed("/brain/j/transcript_full.jsonl", &(7..=10).map(|n| format!("Mensagem {n}")).collect::<Vec<_>>(), false);
        unechoed.seed("/brain/j/transcript_full.jsonl", &(8..=11).map(|n| format!("Mensagem {n}")).collect::<Vec<_>>(), false);
        let mut seen = Vec::new();
        let mut text = String::new();
        for _ in 0..8 {
            text = unechoed.navigate(true, &text).unwrap();
            seen.push(text.clone());
        }
        let expected: Vec<String> = ["Mensagem 11", "/compact", "Mensagem 10", "Mensagem 9", "Mensagem 8", "Mensagem 7", "Mensagem 6", "Mensagem 6"]
            .map(String::from).to_vec();
        assert_eq!(seen, expected);

        // Transcript novo sem nada em comum (sessão recriada com o mesmo nome) entra depois do que já estava.
        let mut recreated = InputHistory::default();
        recreated.seed("/brain/k/transcript_full.jsonl", &["a1".into(), "a2".into()], true);
        recreated.seed("/brain/l/transcript_full.jsonl", &["a1".into(), "n2".into()], true);
        assert_eq!(recreated.navigate(true, "").as_deref(), Some("n2"));
        assert_eq!(recreated.navigate(true, "n2").as_deref(), Some("a1"));
        assert_eq!(recreated.navigate(true, "a1").as_deref(), Some("a2"));
    }

    #[test]
    fn history_entry_from_event_keeps_user_text_and_drops_relays_and_markup() {
        use crate::api::dto::ChatEvent;
        let user = |id: &str, text: &str| ChatEvent { kind: "user_msg".into(), id: id.into(), text: Some(text.into()), ..Default::default() };
        assert_eq!(history_entry_from_event(&user("u1", "Corrige o agy")).as_deref(), Some("Corrige o agy"));
        assert_eq!(history_entry_from_event(&user("u2", "Olha o erro — 📎 imagem: /tmp/a.png")).as_deref(), Some("Olha o erro"));
        assert_eq!(history_entry_from_event(&user("u3", "📎 arquivo: /tmp/a.pdf")), None);
        assert_eq!(history_entry_from_event(&user("u4", "[de: irma] faz isso")), None);
        assert_eq!(history_entry_from_event(&user("u5", "[grupo: irma] pronto")), None);
        assert_eq!(history_entry_from_event(&user("u6", "[painel: grupo de trabalho] aviso")), None);
        assert_eq!(history_entry_from_event(&user("queued-1", "na fila")), None);
        let assistant = ChatEvent { kind: "assistant_msg".into(), id: "a1".into(), text: Some("ok".into()), ..Default::default() };
        assert_eq!(history_entry_from_event(&assistant), None);
        let quote = crate::context_refs::ContextRef::Quote(crate::context_refs::Quote {
            source: "a1".into(), before: String::new(), after: String::new(), text: "foo".into(), comment: String::new(),
        });
        let quoted = crate::context_refs::compose(std::slice::from_ref(&quote), "Ajusta esse trecho");
        assert_eq!(history_entry_from_event(&user("u7", &quoted)).as_deref(), Some("Ajusta esse trecho"));
        let quote_only = crate::context_refs::compose(&[quote], "");
        assert_eq!(history_entry_from_event(&user("u8", &quote_only)), None);
        let codex_sub = "<subagent_notification>{\"agent_id\":\"a1\",\"status\":{\"completed\":\"feito\"}}</subagent_notification>";
        assert_eq!(history_entry_from_event(&user("u9", codex_sub)), None);
        let baton = "[hangar: passagem de bastão]\nVocê continua o trabalho da sessão `origem`. Leia o plano e o resumo do trabalho em `/tmp/dossie.md`. Ela vinha de Claude — a anterior continua VIVA e NÃO move esses vínculos.";
        assert_eq!(history_entry_from_event(&user("u10", baton)), None);
        assert_eq!(history_entry_from_event(&user("held:1", "esperando")), None);
        let task = crate::api::dto::ChatEvent { task_card: Some(Default::default()), ..user("u11", "Pedido da tarefa") };
        assert_eq!(history_entry_from_event(&task), None);
    }

    #[test]
    fn citations_preserve_web_boundaries_lines_and_markdown() {
        let text = "é /tmp/a.rs:12:3, src/a.ts:7 e src/a.rs; /tmp/b.service.";
        let refs = code_references(text);
        assert_eq!(refs.iter().map(|r| (r.path.as_str(), r.line)).collect::<Vec<_>>(),
            [("/tmp/a.rs", Some(12)), ("src/a.ts", Some(7)), ("/tmp/b.service", None)]);
        assert_eq!(&text[refs[0].start..refs[0].end], "/tmp/a.rs:12:3");
        assert!(code_references("https://h/repo.git /a/node_modules/x.ts /a/.git/config.py ~/.hangar config.py").is_empty());
        let source = "Veja `main.rs:12`, /tmp/a.rs:7 e [arquivo](<src/a b.ts:3>). `settings.json`";
        let converted = citation_markdown(source);
        assert_eq!(converted.matches("hangar-file:").count(), 4);
        assert!(converted.contains("path=main.rs&line=12"));
        assert!(converted.contains("path=src%2Fa%20b.ts&line=3"));
        for source in ["```rust\n/tmp/a.rs\n```", "~~~\n/tmp/a.rs\n~~~", "    /tmp/a.rs\n",
            "https://h/a.ts", "[site](https://h/a.ts)", "![foto](/tmp/a.png)", "`foto.png`", "`word two.txt`", "`.gitignore`"] {
            assert_eq!(citation_markdown(source), source);
        }
        assert_eq!(citation_markdown("`/a/(b).rs` /a/x.ts /a/x.ts").matches("hangar-file:").count(), 2);
        assert!(citation_markdown("[run](bin/run) `.env`").contains("path=bin%2Frun"));
        assert!(citation_markdown("[nota] veja [arquivo](src/a.ts)").starts_with("[nota] veja [a.ts]"));
        let fenced = "````rust\n```\n/tmp/a.rs\n````\n";
        assert_eq!(citation_markdown(fenced), fenced);
    }

    #[test]
    fn quoted_absolute_path_keeps_its_spaces() {
        let refs = code_references("scp -q \"/home/j/Área de trabalho/ddl/02-x.sql\" vm:C:/temp && cat '~/a b/c.rs'");
        assert_eq!(refs.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), ["/home/j/Área de trabalho/ddl/02-x.sql", "~/a b/c.rs"]);
        assert!(code_references("diz \"olá mundo\" e 'it is'").is_empty());
        let found = "ok\n/home/j/Área de trabalho/ddl/02-x.sql\n";
        assert_eq!(spaced_paths(found, "/02-x.sql"), ["/home/j/Área de trabalho/ddl/02-x.sql"]);
        assert_eq!(spaced_paths(found, "trabalho/ddl/02-x.sql"), ["/home/j/Área de trabalho/ddl/02-x.sql"]);
        assert!(spaced_paths("/a/b/02-x.sql", "/02-x.sql").is_empty());
        assert_eq!(cd_dirs("cd \"/home/j/Área de trabalho/P\" && sed x ../a.pas; cd /tmp/x/; abcd /no; cd rel"),
            ["/home/j/Área de trabalho/P", "/tmp/x"]);
    }

    fn command(name: &str) -> CommandInfo { CommandInfo { name: name.into(), ..Default::default() } }

    #[test]
    fn btw_goes_only_with_the_plugin_answering_it() {
        assert_eq!(blocked_command("claude", &command("btw"), false), Some("command_btw_unavailable"));
        assert_eq!(blocked_command("claude", &command("btw"), true), None);
        assert_eq!(blocked_command("claude", &command("model"), true), Some("command_other_surface"));
        assert_eq!(blocked_command("codex", &command("btw"), false), None);
        assert_eq!(blocked_command("claude", &command("clear"), false), None);
        assert!(side_question("/btw") && side_question("  /btw o que mudou?") && side_question("/btw\nlinha"));
        assert!(!side_question("/btwx") && !side_question("fala /btw") && !side_question("/clear"));
        assert!(side_question("/hangar-btw o que mudou?"));
        assert_eq!(surface_side_question("/btw o que mudou?"), "/hangar-btw o que mudou?");
        assert_eq!(surface_side_question("  /btw"), "  /hangar-btw");
        assert_eq!(surface_side_question("/btwx a"), "/btwx a");
    }

    #[test]
    fn filename_header_matches_encode_uri_component() {
        assert_eq!(encode_component("foto 1 (cópia).png"), "foto%201%20(c%C3%B3pia).png");
        assert_eq!(encode_component("a+b&c/d.txt"), "a%2Bb%26c%2Fd.txt");
    }

    #[test]
    fn prompt_uses_backend_paths_frames_and_speech_like_web() {
        let image = Uploaded { path: "/srv/up/1-a.png".into(), frames: vec![], transcript: None, note: None };
        let video = Uploaded { path: "/srv/up/2-b.mp4".into(), frames: vec!["/srv/up/2-b-1.jpg".into()], transcript: Some("oi".into()), note: None };
        let speech = |t: &str| format!("fala do vídeo: \"{t}\"");
        assert_eq!(compose_prompt(" olha ", &[(true, image.clone()), (false, video)], speech),
            "olha — 📎 imagem: /srv/up/1-a.png 📎 arquivo: /srv/up/2-b.mp4 📎 imagem: /srv/up/2-b-1.jpg fala do vídeo: \"oi\"");
        assert_eq!(compose_prompt("", &[(true, image)], speech), "📎 imagem: /srv/up/1-a.png");
        assert_eq!(caption("olha — 📎 imagem: /x.png"), "olha");
        assert_eq!(caption("sem anexo"), "sem anexo");
    }

    #[test]
    fn received_markers_keep_caption_and_basenames() {
        let marked = parse_marked("[Image #1] veja — 📎 imagem: /a/1.png 📎 arquivo: C:\\u\\2.zip 📎 imagem:").unwrap();
        assert_eq!(marked.caption, "veja");
        assert_eq!(marked.files, vec![(true, "1.png".into()), (false, "2.zip".into())]);
        assert!(parse_marked("texto").is_none());
        // Composer em inglês: o marcador sai traduzido.
        let en = parse_marked("look — 📎 image: /a/1.png 📎 file: /a/2.txt").unwrap();
        assert_eq!((en.caption.as_str(), en.files.clone(), en.image_marks), ("look", vec![(true, "1.png".into()), (false, "2.txt".into())], 1));
        assert_eq!(caption("look — 📎 file: /a/2.txt"), "look");
        // A fala do vídeo vem colada ao último caminho e pode ter `/`: o nome é só o caminho, como no core.
        let video = parse_marked("veja — 📎 arquivo: /u/1-v.mp4 fala do vídeo: \"abre src/app\"").unwrap();
        assert_eq!(video.files, vec![(false, "1-v.mp4".into())]);
        let frames = parse_marked("veja — 📎 arquivo: /u/1-v.mp4 📎 imagem: /u/f1.jpg fala do vídeo: \"a/b c\"").unwrap();
        assert_eq!(frames.files, vec![(false, "1-v.mp4".into()), (true, "f1.jpg".into())]);
    }

    #[test]
    fn markers_inside_a_reference_block_are_text() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!("../../packages/core/src/contextRefs.fixtures.json")).unwrap();
        let case = fixtures["parse"].as_array().unwrap().iter().find(|c| c["name"] == "marcador de anexo dentro do bloco").unwrap();
        let message = case["message"].as_str().unwrap();
        let block_end = message.find("\n</hangar-ref>").unwrap() + "\n</hangar-ref>".len();
        let marked = parse_marked(message).unwrap();
        assert_eq!(marked.files, vec![(true, "a.png".to_owned())]);
        assert_eq!(marked.caption, format!("{}\n\noi", &message[..block_end]));
        // Anexo de verdade depois do bloco: só ele conta.
        let with_file = format!("{} 📎 arquivo: /srv/up/b.zip", message);
        let marked = parse_marked(&with_file).unwrap();
        assert_eq!(marked.files, vec![(true, "a.png".to_owned()), (false, "b.zip".to_owned())]);
        assert_eq!(marked.image_marks, 1);
        assert_eq!(caption(&with_file), format!("{}\n\noi", &message[..block_end]));
        // Só o bloco, sem anexo depois: nenhum marcador.
        assert!(parse_marked(&message[..block_end]).is_none());
    }

    #[test]
    fn cited_paths_follow_core_rules() {
        let text = "Veja /tmp/a b.png, **/tmp/x.jpg** e ./out/r.pdf. Não: https://h/x.png nem nome.png nem ~/d/v.MP4";
        assert_eq!(cited_paths(text), vec!["/tmp/a b.png", "/tmp/x.jpg", "./out/r.pdf", "~/d/v.MP4"]);
        assert_eq!(cited_paths("sub/dir/f.html fim"), vec!["sub/dir/f.html"]);
        assert!(cited_paths("veja /tmp/a.óculos e ./b.çã e /x/y.ó").is_empty());
        // Imagem em markdown: o caminho local vira anexo; a URL fica para `image_urls`.
        assert_eq!(cited_paths("![a](/tmp/a.png) ![](out/b.gif) ![r](https://h/r.png)"), vec!["/tmp/a.png", "out/b.gif"]);
    }

    #[test]
    fn cited_documents_use_save_actions_and_preserve_code_links() {
        for ext in ["pdf", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"] {
            let absolute = format!("/tmp/relatório final.{ext}");
            let relative = format!("out/report.{ext}");
            let home = format!("~/out/report.{}", ext.to_uppercase());
            let source = format!("[Documento](<{absolute}>) `{relative}` {home}");
            assert_eq!(cited_paths(&source), [absolute, relative, home]);
            assert_eq!(citation_markdown(&source), source);
            assert!(openable(&format!("report.{ext}")), "{ext} abre no programa do sistema");
            let ignored = format!("https://h/report.{ext} [remoto](https://h/report.{ext}) report.{ext}");
            assert!(cited_paths(&ignored).is_empty());
        }
        let code = "[fonte](src/main.rs) `/tmp/config.py:12`";
        assert!(cited_paths(code).is_empty());
        assert_eq!(citation_markdown(code).matches("hangar-file:").count(), 2);
    }

    #[test]
    fn markdown_file_urls_become_attachments_for_documents_and_chips_for_code() {
        let md = "- [atestado.pdf](file:///home/u/docs/atestado%20final.pdf)\n- ![print](file:///tmp/tela.png)\n- [main.rs](file:///home/u/src/main.rs#L10-L20)";
        assert_eq!(cited_paths(md), vec!["/home/u/docs/atestado final.pdf", "/tmp/tela.png"]);
        let chips = citation_markdown(md);
        assert_eq!(citation_paths(&chips), vec!["/home/u/src/main.rs"]);
        assert!(chips.contains("line=10"), "{chips}");
        let hidden = attachment_paths(md);
        let cleaned = citation_markdown_mapped(
            "Veja [atestado.pdf](file:///home/u/docs/atestado%20final.pdf) aqui.",
            &|_| false,
            &hidden,
            &mut crate::source_map::Edits::default(),
        );
        assert_eq!(cleaned, "Veja atestado.pdf aqui.");

        // Literal `%` no nome continua reconhecido; citação `.txt` com `#L` não vira anexo nem perde o chip.
        let tricky = "Veja [relatorio 100%.pdf](file:///home/u/relatorio_100%.pdf), [docs/notes.txt](file:///home/u/docs/notes.txt#L10), [log.txt](file:///tmp/log.txt) e [log.txt](file:///tmp/log.txt#L42).";
        assert_eq!(cited_paths(tricky), vec!["/home/u/relatorio_100%.pdf", "/tmp/log.txt"]);
        let hidden_tricky = attachment_paths(tricky);
        let mapped = citation_markdown_mapped(
            "Veja [log.txt](file:///tmp/log.txt) e o erro em [log.txt](file:///tmp/log.txt#L42).",
            &|_| false,
            &hidden_tricky,
            &mut crate::source_map::Edits::default(),
        );
        assert!(mapped.contains("Veja log.txt e o erro em ["), "{mapped}");
        assert!(mapped.contains("line=42"), "{mapped}");

        // Parênteses balanceados e delimitadores `<...>` no destino Markdown preservam o caminho inteiro.
        let parens = "Veja [copia](file:///x/a%20(1).pdf) e [doc](<file:///x/b (2).pdf>) e [src](file:///x/mod(1).rs#L7).";
        assert_eq!(cited_paths(parens), vec!["/x/a (1).pdf", "/x/b (2).pdf"]);
        let parens_chips = citation_markdown(parens);
        assert_eq!(citation_paths(&parens_chips), vec!["/x/mod(1).rs"]);
        assert!(parens_chips.contains("line=7"), "{parens_chips}");

        // O título do link não entra no caminho.
        let titled = "Veja [a](file:///tmp/a.pdf \"Atestado\") e [b](<file:///tmp/b c.pdf> \"t\").";
        assert_eq!(cited_paths(titled), vec!["/tmp/a.pdf", "/tmp/b c.pdf"]);
        assert_eq!(cited_paths("[c](file:///tmp/meu doc.pdf)"), vec!["/tmp/meu doc.pdf"]);
    }

    #[test]
    fn windows_paths_are_cited_like_the_core() {
        let (a, b) = (r"C:\Users\Admin\Temp\1-externo-card.png", r"C:\Users\Admin\Área de trabalho\2-documento aberto.png");
        assert_eq!(cited_paths(&format!("Card: {a} {b}. Não: x{a}")), vec![a, b]);
        assert_eq!(basename(b), "2-documento aberto.png");
        assert_eq!(cited_paths(r"Print: C:\Users\Admin\shots/a.png"), vec![r"C:\Users\Admin\shots/a.png"], "barra misturada é um caminho só");
        assert!(cited_paths("file:///C:/a/b.png https://x.com/C:/a.png").is_empty(), "dentro de URL não é caminho");
        assert!(cited_paths(&r"C:\".repeat(10000)).is_empty(), "linha cheia de unidades sem caminho válido");
    }

    #[test]
    fn spaced_absolute_path_stops_before_the_next_one() {
        assert_eq!(cited_paths("Ver /tmp/app.ts e /tmp/a.png"), vec!["/tmp/a.png"]);
        assert_eq!(cited_paths("/a/06 x.png /b/07.png"), vec!["/a/06 x.png", "/b/07.png"]);
    }

    #[test]
    fn downloads_become_attachments_not_code_chips() {
        let text = "/tmp/pacote.zip /tmp/dados.csv /tmp/notas.txt /tmp/LEIA.md /tmp/app.ts";
        assert_eq!(cited_paths(text), vec!["/tmp/pacote.zip", "/tmp/dados.csv", "/tmp/notas.txt"]);
        let chips = citation_markdown(text);
        assert_eq!(citation_paths(&chips), vec!["/tmp/LEIA.md", "/tmp/app.ts"]);
    }

    // Os mesmos casos do `hideAttachmentPaths` do core.
    #[test]
    fn attachment_paths_leave_the_text() {
        let hide = |t: &str| citation_markdown_mapped(t, &|_| false, &attachment_paths(t), &mut crate::source_map::Edits::default());
        assert_eq!(hide("Prints prontos.\n\n/home/j/pdf/06-viewer.png /home/j/pdf/07-leitor.png\n\nConfere?"), "Prints prontos.\n\nConfere?");
        assert_eq!(hide("Salvei em /tmp/print.png. Veja."), "Salvei em print.png. Veja.");
        assert_eq!(hide("Gerei `docs/rel.pdf` agora"), "Gerei `rel.pdf` agora");
        assert_eq!(hide("O [relatório](</tmp/Relatório final.docx>) saiu"), "O relatório saiu");
        assert_eq!(hide("Arquivos:\n- /tmp/a.png\n- `/tmp/b.zip`\nFim"), "Arquivos:\nFim");
        let fenced = hide("```\n/tmp/a.png\n```\nVer /tmp/app.ts e /tmp/a.png");
        assert!(fenced.starts_with("```\n/tmp/a.png\n```\nVer [app.ts](hangar-file:") && fenced.ends_with(" e a.png"), "{fenced}");
        // O mais longo segue o caminho dele: aqui, chip de citação.
        assert!(hide("Ver /tmp/a.png e /tmp/a.png.bak").starts_with("Ver a.png e [a.png.bak](hangar-file:?path=%2Ftmp%2Fa.png.bak"));
        assert_eq!(hide("Veja ![a](/tmp/a.png) aqui"), "Veja a aqui");
        assert_eq!(hide("Rode `rsync /tmp/a.zip host:` e pronto"), "Rode `rsync /tmp/a.zip host:` e pronto");
        let bare = hide("abre `dados.csv` e `/tmp/rel.csv`");
        assert!(bare.starts_with("abre [dados.csv](hangar-file:") && bare.ends_with(" e `rel.csv`"), "{bare}");
        assert_eq!(cited_paths("veja /tmp/log.txt:12 e /tmp/dados.csv"), vec!["/tmp/dados.csv"]);
        let both = hide("Gerei /tmp/a.csv; a linha ruim é /tmp/a.csv:12");
        assert!(both.starts_with("Gerei a.csv; a linha ruim é [a.csv:12](hangar-file:"), "{both}");
        assert!(hide("veja logs/app.txt:12").starts_with("veja [app.txt:12](hangar-file:"), "{}", hide("veja logs/app.txt:12"));
    }

    #[test]
    fn image_urls_take_only_remote_images() {
        let text = "![r](https://h.io/a/r.png?x=1). Veja http://h.io/b.GIF, https://h.io/doc.pdf e /tmp/c.png; de novo https://h.io/a/r.png?x=1";
        assert_eq!(image_urls(text), vec!["https://h.io/a/r.png?x=1", "http://h.io/b.GIF"]);
        assert!(image_urls("httpx://h/a.png e http:/a.png").is_empty());
    }

    #[test]
    fn slash_suggestions_rank_prefix_first_and_stop_at_arguments() {
        let list = vec![command("review"), command("clear"), command("compact")];
        assert!(only_command("  /co"));
        assert!(!only_command("/compact agora") && !only_command("/home/x/y.py") && !only_command("oi /co"));
        let names: Vec<_> = suggestions(&list, "c").iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["clear", "compact"]);
        assert_eq!(typed_command(&list, "/clear já").map(|c| c.name.as_str()), Some("clear"));
    }

    #[test]
    fn slash_token_finds_the_command_under_the_cursor_anywhere() {
        let at = |text: &str, cursor: usize| slash_token(text, cursor).map(|t| (t.range, t.query.to_owned(), t.whole));
        assert_eq!(at("/co", 3), Some((0..3, "co".into(), true)));
        assert_eq!(at("  /co", 5), Some((2..5, "co".into(), true)));
        assert_eq!(at("revise com /sim", 15), Some((11..15, "sim".into(), false)));
        assert_eq!(at("ação\n/", "ação\n/".len()), Some((7..8, "".into(), false)));
        assert_eq!(at("/pmedico:help", 13), Some((0..13, "pmedico:help".into(), true)));
        assert_eq!(at("/compact agora", 3), Some((0..8, "co".into(), false)));
        for (text, cursor) in [("abre /home/user/x", 17), ("veja https://a/b", 16), ("src/app", 7), ("/compact agora", 14),
            ("/compact ", 9), ("a /co", 2), ("", 0)] {
            assert!(slash_token(text, cursor).is_none(), "{text:?} em {cursor}");
        }
        let replace = |text: &str, cursor: usize| slash_replacement(text, &slash_token(text, cursor).unwrap(), "compact");
        assert_eq!(replace("use /co e depois", 7), (4..8, "/compact ".into()));
        assert_eq!(replace("use /co\nfim", 7), (4..7, "/compact ".into()));
    }

    #[test]
    fn mentions_preserve_unicode_and_surrounding_text() {
        let text = "ação @src depois";
        let cursor = text.find(" depois").unwrap();
        let (range, query) = mention_query(text, cursor).unwrap();
        assert_eq!(query, "src");
        let mut replaced = text.to_owned();
        replaced.replace_range(range, "@src/main.rs");
        assert_eq!(replaced, "ação @src/main.rs depois");
        assert_eq!(mention_query("@", 1), Some((0..1, "")));
        assert_eq!(mention_query("@src/foo(bar", 12), Some((0..12, "src/foo(bar")));
        assert_eq!(mention_query("veja (@api", 10), Some((6..10, "api")));
        assert!(mention_query("a@b", 3).is_none());
        assert!(mention_query("/co", 3).is_none());
        assert!(mention_query("@src ", 5).is_none());
        assert!(mention_query("é", 1).is_none());
    }

    #[test]
    fn local_names_never_escape_the_folder_and_active_docs_do_not_open() {
        assert_eq!(safe_name("../../.bashrc"), "bashrc");
        assert_eq!(safe_name("C:\\x\\a<b>.txt"), "ab.txt");
        assert!(openable("r.pdf") && !openable("p.html") && !openable("i.svg") && !openable("run.desktop"));
        for passive in ["a.png", "b.JPG", "c.jpeg", "d.gif", "e.webp", "f.bmp", "g.tiff", "h.tif", "i.heic", "j.avif", "k.ico",
            "l.MP4", "m.mov", "n.webm", "o.mkv", "p.m4v", "q.avi", "r.mp3", "s.wav", "t.m4a", "u.ogg", "v.flac", "w.aac", "x.opus",
            "y.pdf", "z.txt", "a.log", "b.md", "c.csv", "d.tsv", "e.json", "f.yaml", "g.yml", "h.toml",
            "i.doc", "j.docx", "k.xls", "l.xlsx", "m.ppt", "n.pptx", "o.odt", "p.ods", "q.odp", "r.rtf", "s.epub",
            "t.zip", "u.tar", "v.tar.gz", "w.tgz", "x.bz2", "y.xz", "z.7z", "a.rar", "b.psd"] {
            assert!(openable(passive), "{passive} abre");
        }
        for active in ["a.sh", "b.EXE", "c.bat", "d.ps1", "e.lnk", "f.jar", "g.app", "h.py", "i.js", "j.htm", "k.html", "l.svg", "m.xml",
            "n.xlsm", "o.xlsb", "p.xll", "q.scf", "r.sct", "s.vhdx", "t.iso", "u.img", "v.one", "w.diagcab", "x.search-ms", "y.fileloc",
            "z.inetloc", "a.docm", "b.AppImage", "c.msi", "d.desktop", "semextensao", "ponto."] {
            assert!(!openable(active), "{active} só salva");
        }
        // Vale o nome do arquivo que o sistema recebe, já resolvido: `a.pdf` que aponta para `run.bat` não abre.
        assert!(openable_path(std::path::Path::new("/tmp/x/a.pdf")));
        assert!(!openable_path(std::path::Path::new("/tmp/x/run.bat")) && !openable_path(std::path::Path::new("/")));
        assert!(openable_path(std::path::Path::new("/tmp/x/b.xlsx")) && !openable_path(std::path::Path::new("/tmp/x/b.xlsb")));
        // O corte nunca troca a extensão: o nome gravado é o mesmo tipo que o botão decidiu abrir.
        let tricky = safe_name(&format!("{}.html.pdf", "a".repeat(115)));
        assert!(tricky.ends_with(".pdf") && tricky.chars().count() == 120);
        let odd = safe_name(&format!("{}.html.{}", "a".repeat(115), "p".repeat(20)));
        assert!(!openable(&odd));
        let long = safe_name(&format!("{}.pdf", "b".repeat(200)));
        assert!(long.ends_with(".pdf") && long.chars().count() == 120);
    }
}
