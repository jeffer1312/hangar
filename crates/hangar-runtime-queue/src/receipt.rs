use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchCursor {
    pub conversation: String,
    pub file_identity: Option<String>,
    pub offset: u64,
    pub anchor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absent_since: Option<f64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Occurrence {
    pub id: String,
    pub conversation: String,
    pub file_identity: String,
    pub offset: u64,
    pub end_offset: u64,
    pub text: String,
    pub kind: String,
    pub timestamp: Option<f64>,
    #[serde(default)]
    pub recorded_conversation: Option<String>,
    /// Rollout do Codex sem `session_meta`: a conversa não tem como ser provada.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identity_unprovable: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptProof {
    pub cursor: DispatchCursor,
    pub occurrence: Occurrence,
    pub normalized_text: String,
    pub observed_anchor: String,
}

/// Só o necessário para continuar a leitura: identidade, até onde leu e os 256 bytes antes disso.
/// Guardar o transcript inteiro custava o tamanho dele em memória e uma cópia a cada leitura.
pub struct ReceiptIndex {
    provider: String,
    conversation: String,
    identity: Option<String>,
    tail: Vec<u8>,
    occurrences: Vec<Occurrence>,
    /// Claude: entradas que a CLI guardou na fila dela (`queue-operation enqueue`), com o início da linha.
    enqueued: Vec<Occurrence>,
    scan_offset: u64,
    /// Conversa do `session_meta` do rollout: o Codex não grava a conversa em cada linha.
    meta_conversation: Option<String>,
    /// Claude: início e carimbo da última linha de fim de turno (`assistant` com `end_turn`, `stop_hook_summary`).
    turn_end: Option<(u64,Option<f64>)>,
    other_rows: Option<std::sync::Arc<super::queue::State>>,
}

/// Id da mensagem no OpenCode a partir do id da linha da fila: repetir o envio devolve a mesma mensagem.
pub fn opencode_message_id(row_id: &str) -> String {
    format!("msg_{}",sha1_smol::Sha1::from(row_id).digest())
}

fn anchor(data: &[u8]) -> String {
    sha1_smol::Sha1::from(data).digest().to_string()
}

/// Os até 256 bytes que terminam em `offset`; None se o arquivo é menor que isso.
fn bytes_before(file: &mut File, offset: u64) -> io::Result<Option<Vec<u8>>> {
    if offset > file.metadata()?.len() { return Ok(None); }
    let mut data = vec![0;offset.min(256) as usize];
    file.seek(SeekFrom::Start(offset - data.len() as u64))?;
    file.read_exact(&mut data)?;
    Ok(Some(data))
}

#[cfg_attr(windows, allow(unsafe_code))]
fn identity(file: &File) -> io::Result<String> {
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        let stat = file.metadata()?;
        Ok(format!("{:x}:{:x}",stat.dev(),stat.ino()))
    }
    #[cfg(windows)] {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        struct FileIdInfo { volume:u64, file_id:[u8;16] }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandleEx(handle:*mut std::ffi::c_void, class:i32, buffer:*mut std::ffi::c_void, size:u32) -> i32;
        }
        let mut info = FileIdInfo { volume:0,file_id:[0;16] };
        // A estrutura e o handle permanecem válidos durante a chamada síncrona.
        let result = unsafe { GetFileInformationByHandleEx(file.as_raw_handle(),18,
            (&mut info as *mut FileIdInfo).cast(),std::mem::size_of::<FileIdInfo>() as u32) };
        if result == 0 { return Err(io::Error::last_os_error()); }
        Ok(format!("{:x}:{:x}",info.volume,u128::from_le_bytes(info.file_id)))
    }
    #[cfg(not(any(unix,windows)))] {
        let _ = file;
        Err(io::Error::new(io::ErrorKind::Unsupported,"identidade de arquivo indisponível"))
    }
}

impl ReceiptIndex {
    pub fn new(provider: &str, conversation: &str) -> Self {
        Self { provider:provider.into(),conversation:conversation.into(),identity:None,tail:Vec::new(),occurrences:Vec::new(),enqueued:Vec::new(),scan_offset:0,meta_conversation:None,turn_end:None,other_rows:None }
    }

    pub fn set_other_rows(&mut self, state: std::sync::Arc<super::queue::State>) {
        if matches!(self.provider.as_str(), "pi" | "omp" | "kimi" | "antigravity") {
            self.other_rows = Some(state);
        }
    }

    /// Há alguma mensagem de usuário posterior ao cursor de disparo (ou posterior a `after_ts`)
    /// já gravada no transcript desta conversa?
    pub fn has_user_after(&self, path: &Path, cursor: Option<&DispatchCursor>, after_ts: Option<f64>) -> bool {
        let anchor_ok = cursor.and_then(|cur| {
            if cur.conversation != self.conversation {
                return Some(false);
            }
            if cur.file_identity.is_some() {
                return Some(
                    self.cursor_anchor(path, cur)
                        .ok()
                        .flatten()
                        .is_some_and(|observed| observed == cur.anchor),
                );
            }
            None
        });
        if anchor_ok == Some(false) {
            return false;
        }
        self.occurrences.iter().any(|occ| {
            if occ.identity_unprovable || occ.conversation != self.conversation {
                return false;
            }
            if let Some(cur) = cursor
                && cur.conversation == self.conversation
                && (cur.file_identity.is_some() || cur.absent_since.is_some())
            {
                return cursor_accepts(cur, occ) && occ.offset >= cur.offset;
            }
            after_ts.is_some_and(|ts| occ.timestamp.is_some_and(|occ_ts| occ_ts > ts + 1.0))
        })
    }

    pub fn matching_text(&self, row: &Value, text: &str) -> Option<String> {
        if let Some(state) = &self.other_rows {
            return other_matching_text(row, text, &state.rows);
        }
        let committed = hangar_transcript::history::chaves_de_commit(text);
        super::queue::entry_lines(row).into_iter().find(|candidate| committed.contains(candidate))
    }

    /// O transcript lido termina num fim de turno (nenhuma mensagem da pessoa depois da última linha de fim):
    /// `Some` com o início dessa linha e o carimbo dela, quando ela o tem.
    pub fn turn_ended(&self) -> Option<(u64,Option<f64>)> {
        let (end,stamp) = self.turn_end?;
        self.occurrences.last().is_none_or(|last|last.offset < end).then_some((end,stamp))
    }

    /// Troca de conversa (a TUI adotou outra thread): o que foi lido e os cursores antigos não provam nada nela.
    pub fn rebind(&mut self, conversation: &str) {
        if self.conversation == conversation { return; }
        *self = Self::new(&self.provider,conversation);
    }

    /// Caminho vazio = rollout ainda não existe (thread sem turno): ausência comprovada, sem abrir nada.
    /// Caminho que existe e não é arquivo é inválido, nunca ausência.
    pub fn capture(&self, path: &Path) -> io::Result<DispatchCursor> {
        let opened = if path.as_os_str().is_empty() { Err(io::ErrorKind::NotFound.into()) } else { File::open(path) };
        let (identity, data, offset) = match opened {
            Ok(mut file) => {
                if !file.metadata()?.is_file() { return Err(io::Error::new(io::ErrorKind::InvalidInput,"transcript não é arquivo")); }
                let id = identity(&file)?;
                let offset = file.seek(SeekFrom::End(0))?;
                let data = bytes_before(&mut file,offset)?.unwrap_or_default();
                (Some(id),data,offset)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (None,Vec::new(),0),
            Err(error) => return Err(error),
        };
        let absent_since = if identity.is_none() { Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?.as_secs_f64()) } else { None };
        Ok(DispatchCursor { conversation:self.conversation.clone(),file_identity:identity,offset,anchor:anchor(&data),absent_since })
    }

    /// Lê só o que foi acrescentado desde a última vez; troca de arquivo ou reescrita relê do início.
    pub fn scan(&mut self, path: &Path) -> io::Result<&[Occurrence]> {
        let opened = if path.as_os_str().is_empty() { Err(io::ErrorKind::NotFound.into()) } else { File::open(path) };
        let mut file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.tail.clear(); self.identity = None; self.occurrences.clear(); self.enqueued.clear(); self.scan_offset = 0; self.meta_conversation = None; self.turn_end = None;
                return Ok(&self.occurrences);
            }
            Err(error) => return Err(error),
        };
        let id = identity(&file)?;
        let unchanged = self.identity.as_deref() == Some(id.as_str())
            && bytes_before(&mut file,self.scan_offset)?.is_some_and(|tail|tail == self.tail);
        if !unchanged { self.occurrences.clear(); self.enqueued.clear(); self.scan_offset = 0; self.meta_conversation = None; self.turn_end = None; }
        file.seek(SeekFrom::Start(self.scan_offset))?;
        let mut reader = io::BufReader::with_capacity(1 << 16,&mut file);
        let provider = hangar_transcript::Provider::parse(&self.provider).unwrap_or(hangar_transcript::Provider::Claude);
        let other = matches!(provider, hangar_transcript::Provider::Pi | hangar_transcript::Provider::Omp | hangar_transcript::Provider::Kimi | hangar_transcript::Provider::Antigravity);
        let mut parser = hangar_transcript::LineParser::new(provider);
        if provider == hangar_transcript::Provider::Antigravity { parser = parser.with_path(path); }
        let mut offset = self.scan_offset;
        let mut raw = Vec::new();
        loop {
            raw.clear();
            if reader.read_until(b'\n',&mut raw)? == 0 || raw.last() != Some(&b'\n') { break; }
            let start = offset; offset += raw.len() as u64;
            let Some(obj) = hangar_transcript::decode_line(&raw) else { continue };
            if !obj.is_object() { continue; }
            if other {
                self.record_other(parser.feed(&raw, start), &id, offset);
                continue;
            }
            if self.provider == "codex" && obj["type"] == "session_meta" {
                self.meta_conversation = obj["payload"]["id"].as_str().map(str::to_owned);
                continue;
            }
            let (text,kind) = if self.provider == "codex" {
                (parser.feed(&raw,start).into_iter().filter(|e|e.kind == hangar_api::chat::ChatKind::UserMsg)
                    .filter_map(|e|e.text).collect::<Vec<_>>().join("\n"),"user")
            } else {
                if obj["isSidechain"] != true {
                    if obj["type"] == "assistant" && obj["message"]["stop_reason"] == "end_turn" || obj["type"] == "system" && obj["subtype"] == "stop_hook_summary" {
                        self.turn_end = Some((start,obj["timestamp"].as_str().and_then(hangar_transcript::ts_of_iso)));
                        continue;
                    }
                    // O turno seguiu depois do fim (hook de parada que bloqueou): o fim de antes não vale mais.
                    let tool_result = obj["message"]["content"].as_array().is_some_and(|blocks|blocks.iter().any(|b|b["type"] == "tool_result"));
                    if obj["type"] == "assistant" || obj["type"] == "user" && tool_result { self.turn_end = None; }
                }
                match obj["type"].as_str() {
                    Some("user") => (content_text(&obj["message"]["content"]),"user"),
                    // `remove` (absorbed_mid_turn): a CLI tirou a mensagem da fila interna porque o turno a consumiu.
                    Some("queue-operation") if obj["operation"] == "dequeue" || obj["operation"] == "remove" => (obj["content"].as_str().unwrap_or("").to_owned(),"dequeue"),
                    Some("attachment") if obj["attachment"]["type"] == "queued_command" => (content_text(&obj["attachment"]["prompt"]),"steer"),
                    // Guardada na fila da CLI ainda não é entrega: só diz que o turno em curso vai puxá-la.
                    Some("queue-operation") if obj["operation"] == "enqueue" => {
                        if let Some(text) = obj["content"].as_str() {
                            self.enqueued.push(Occurrence { id:String::new(),conversation:self.conversation.clone(),file_identity:id.clone(),
                                offset:start,end_offset:offset,text:text.to_owned(),kind:"enqueue".into(),
                                timestamp:obj["timestamp"].as_str().and_then(hangar_transcript::ts_of_iso),
                                recorded_conversation:obj["sessionId"].as_str().map(str::to_owned),identity_unprovable:false });
                        }
                        continue;
                    }
                    _ => continue,
                }
            };
            if text.trim().is_empty() { continue; }
            let provider_id = obj["uuid"].as_str().or_else(||obj["id"].as_str()).or_else(||obj["payload"]["id"].as_str());
            let record = provider_id.filter(|s|!s.is_empty()).map_or_else(||format!("offset:{start}"),|id|format!("id:{id}"));
            let timestamp = obj["timestamp"].as_str().and_then(hangar_transcript::ts_of_iso);
            let recorded_conversation = if self.provider == "codex" { self.meta_conversation.clone() }
                else { obj["sessionId"].as_str().map(str::to_owned) };
            let identity_unprovable = self.provider == "codex" && recorded_conversation.is_none();
            // Mensagens que chegaram durante o turno: a CLI as junta num `user` só, um bloco de texto por entrada (cada
            // entrada do Hangar é um bloco). Cada bloco é uma ocorrência, senão a primeira gasta o registro.
            let blocks = if self.provider != "codex" && kind == "user" { text_blocks(&obj["message"]["content"]) } else { Vec::new() };
            let image_receipt=(self.provider!="codex" && kind=="user").then(||image_receipt(&text,&obj["message"]["content"])).flatten();
            let records = if blocks.len() > 1 { blocks } else { vec![text] };
            let tagged = records.len() > 1;
            let mut parts:Vec<(String,String)> = Vec::new();
            if let Some(receipt)=image_receipt {
                parts.push(("#images".into(),receipt));
            }
            for (b,record) in records.into_iter().enumerate() {
                let tag = if tagged { format!("#block{b}") } else { String::new() };
                // Vários recados num registro só: cada um é uma ocorrência, senão o primeiro gasta o registro e os outros nunca confirmam.
                let peers:Vec<String> = if kind == "user" { hangar_transcript::history::peer_bodies(&record).into_iter().map(str::to_owned).collect() } else { Vec::new() };
                parts.extend(peers.into_iter().enumerate().map(|(n,body)|(format!("{tag}#peer{n}"),body)));
                // O registro inteiro vem por último: o que foi digitado junto com os recados também confirma.
                if !record.trim().is_empty() { parts.push((tag,record)); }
            }
            for (suffix,text) in parts {
                self.occurrences.push(Occurrence { id:format!("{}|{id}|{record}{suffix}",self.conversation),conversation:self.conversation.clone(),
                    file_identity:id.clone(),offset:start,end_offset:offset,text,kind:kind.into(),timestamp,recorded_conversation:recorded_conversation.clone(),identity_unprovable });
            }
        }
        if other { self.record_other(parser.flush(), &id, offset); }
        drop(reader);
        let current = File::open(path)?;
        if identity(&current)? != id || current.metadata()?.len() < offset {
            self.identity = None;
            return Err(io::Error::new(io::ErrorKind::InvalidData,"transcript mudou durante a leitura"));
        }
        self.tail = bytes_before(&mut file,offset)?.unwrap_or_default();
        self.identity = Some(id); self.scan_offset = offset;
        Ok(&self.occurrences)
    }

    fn record_other(&mut self, events: Vec<hangar_api::chat::ChatEvent>, identity: &str, end_offset: u64) {
        for event in events {
            if event.kind != hangar_api::chat::ChatKind::UserMsg { continue; }
            let Some(text) = event.text.filter(|text| !text.trim().is_empty()) else { continue; };
            // O `agy` no modo plano grava a mensagem como `/plan <texto>`: a prova é do texto enviado.
            let text = match text.strip_prefix("/plan ") {
                Some(sent) if self.provider == "antigravity" => sent.to_owned(),
                _ => text,
            };
            let offset = event.offset.unwrap_or(self.scan_offset);
            self.occurrences.push(Occurrence {
                id: format!("{}|{identity}|{}", self.conversation, event.id),
                conversation: self.conversation.clone(), file_identity: identity.into(), offset, end_offset,
                text, kind: "user".into(), timestamp: event.ts,
                recorded_conversation: Some(self.conversation.clone()), identity_unprovable: false,
            });
        }
    }

    /// A âncora do cursor é relida do arquivo: confere que os bytes antes do despacho não mudaram.
    pub fn match_after(&self, path: &Path, cursor: &DispatchCursor, row: &Value, used: &BTreeMap<String,Value>) -> io::Result<Option<ReceiptProof>> {
        let Some(observed) = self.cursor_anchor(path, cursor)? else { return Ok(None) };
        for occurrence in &self.occurrences {
            if used.contains_key(&occurrence.id) || occurrence.offset < cursor.offset { continue; }
            if !cursor_accepts(cursor,occurrence) || !self.same_message(row,occurrence) { continue; }
            if let Some(normalized_text) = self.matching_text(row, &occurrence.text) {
                return Ok(Some(ReceiptProof { cursor:cursor.clone(),occurrence:occurrence.clone(),normalized_text,observed_anchor:observed }));
            }
        }
        Ok(None)
    }

    /// O OpenCode grava a mensagem com o id que o Hangar deu a ela: texto igual com outro id é outra mensagem.
    fn same_message(&self, row: &Value, occurrence: &Occurrence) -> bool {
        self.provider != "opencode" || row["id"].as_str().is_some_and(|id|occurrence.id.contains(&format!("id:{}",opencode_message_id(id))))
    }

    /// A CLI guardou a entrada na fila dela depois do despacho: o turno em curso a puxa sozinho na próxima pausa
    /// entre ferramentas (`absorbed_mid_turn`), sem tecla. O Claude Code que não desenha a dica
    /// "ctrl+x ctrl+s to send now" deixa este registro como a prova de que ele está com ela.
    pub fn enqueued_after(&self, path: &Path, cursor: &DispatchCursor, row: &Value) -> io::Result<bool> {
        if self.cursor_anchor(path, cursor)?.is_none() { return Ok(false); }
        Ok(self.enqueued.iter().any(|o| o.offset >= cursor.offset && cursor_accepts(cursor,o) && self.matching_text(row, &o.text).is_some()))
    }

    /// O cursor vale para o arquivo lido: mesma conversa, mesmo arquivo e os bytes antes do despacho intactos.
    /// Devolve a âncora relida.
    fn cursor_anchor(&self, path: &Path, cursor: &DispatchCursor) -> io::Result<Option<String>> {
        // Cursor sem arquivo: o despacho veio antes de o transcript existir (primeira mensagem da
        // sessão), então tudo no arquivo da mesma conversa é posterior a ele.
        let born_after = cursor.file_identity.is_none() && cursor.offset == 0;
        if cursor.conversation != self.conversation || self.identity.is_none() || !born_after && cursor.file_identity != self.identity { return Ok(None); }
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let current = Some(identity(&file)?);
        if current != self.identity || !born_after && current != cursor.file_identity || cursor.offset > self.scan_offset { return Ok(None); }
        let Some(before) = bytes_before(&mut file,cursor.offset)? else { return Ok(None) };
        let observed = anchor(&before);
        Ok((observed == cursor.anchor).then_some(observed))
    }

    /// Entrada entregue antes de o Rust assumir a sessão não tem cursor: prova pela primeira
    /// ocorrência livre com o texto dela, da mesma conversa e registrada depois do envio.
    pub fn match_legacy(&self, row: &Value, used: &BTreeMap<String,Value>) -> Option<(Occurrence,String)> {
        self.identity.as_ref()?;
        let sent = row["ts"].as_f64()?;
        self.occurrences.iter().filter(|o|!used.contains_key(&o.id) && legacy_accepts(o,sent) && self.same_message(row,o)).find_map(|occurrence| {
            self.matching_text(row, &occurrence.text).map(|text|(occurrence.clone(),text))
        })
    }
}

/// Folga do relógio entre o carimbo da fila e o do transcript, a mesma do app.
const LEGACY_CLOCK_SLACK_S: f64 = 2.0;

pub(crate) fn legacy_accepts(occurrence: &Occurrence, sent: f64) -> bool {
    matches!(occurrence.kind.as_str(),"user" | "dequeue" | "steer")
        && occurrence.timestamp.is_some_and(|ts|ts + LEGACY_CLOCK_SLACK_S >= sent)
        && (occurrence.identity_unprovable || occurrence.recorded_conversation.as_deref() == Some(occurrence.conversation.as_str()))
}

fn text_blocks(content: &Value) -> Vec<String> {
    content.as_array().map(|blocks| blocks.iter().filter(|b|b["type"] == "text")
        .filter_map(|b|b["text"].as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn content_text(content: &Value) -> String {
    if let Some(text) = content.as_str() { return text.into(); }
    content.as_array().map(|blocks| blocks.iter().filter(|b|b["type"] == "text")
        .filter_map(|b|b["text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

impl ReceiptProof {
    fn validates_cursor(&self, cursor: &DispatchCursor) -> bool {
        self.cursor == *cursor && cursor_accepts(cursor,&self.occurrence)
            && self.occurrence.conversation == cursor.conversation && self.occurrence.offset >= cursor.offset
            && self.occurrence.end_offset > self.occurrence.offset && self.observed_anchor == cursor.anchor
            && matches!(self.occurrence.kind.as_str(),"user" | "dequeue" | "steer")
    }

    pub fn validates(&self, cursor: &DispatchCursor, row: &Value) -> bool {
        self.validates_cursor(cursor)
            && super::queue::entry_lines(row).contains(&self.normalized_text)
            && hangar_transcript::history::chaves_de_commit(&self.occurrence.text).contains(&self.normalized_text)
    }

    pub(super) fn validates_other(&self, cursor: &DispatchCursor, row: &Value, rows: &[Value]) -> bool {
        self.validates_cursor(cursor)
            && other_matching_text(row, &self.occurrence.text, rows).as_deref() == Some(self.normalized_text.as_str())
    }
}

/// Um eco com sufixo pertence ao texto exato ou ao maior prefixo, nunca à entrada mais genérica.
pub(super) fn other_matching_text(row: &Value, text: &str, rows: &[Value]) -> Option<String> {
    if row["delivered"] != true || row["confirmed"] == true { return None; }
    let candidates = super::queue::entry_lines(row);
    let committed = hangar_transcript::history::chaves_de_commit(text);
    if let Some(exact) = candidates.iter().find(|candidate| committed.contains(candidate)) {
        return Some(exact.clone());
    }
    let eligible = rows.iter().filter(|row| row["delivered"] == true && row["confirmed"] != true)
        .flat_map(super::queue::entry_lines).collect::<std::collections::BTreeSet<_>>();
    candidates.into_iter().filter(|candidate| candidate.chars().count() >= 8).find(|candidate| {
        committed.iter().any(|echo| echo.starts_with(candidate.as_str())
            && !eligible.contains(echo)
            && eligible.iter().filter(|other| echo.starts_with(other.as_str()))
                .all(|other| other.chars().count() <= candidate.chars().count()))
    })
}

fn cursor_accepts(cursor:&DispatchCursor,occurrence:&Occurrence)->bool {
    if let Some(identity) = &cursor.file_identity { return identity == &occurrence.file_identity; }
    if cursor.offset != 0 { return false; }
    let Some(since) = cursor.absent_since else {
        // Cursor gravado antes do `absent_since`: tudo no arquivo da conversa é posterior a ele.
        return true;
    };
    // Rollout do Codex sem `session_meta`: não há como provar a conversa; vale o cursor sem arquivo.
    if occurrence.identity_unprovable { return true; }
    // Arquivo novo só comprova a conversa explícita e uma ocorrência posterior ao despacho.
    // Carimbo em segundos inteiros (o `created_at` do `agy`) ou pequena deriva de relógio cai antes do despacho.
    occurrence.recorded_conversation.as_deref() == Some(cursor.conversation.as_str())
        && occurrence.timestamp.is_some_and(|ts| ts + LEGACY_CLOCK_SLACK_S >= since)
}

/// O texto inteiro e os bytes de todas as imagens formam uma prova só, mesmo quando a TUI tira os paths.
pub fn image_receipt(text:&str,content:&Value) -> Option<String> {
    let images:Vec<_>=content.as_array()?.iter().filter(|block|block["type"]=="image")
        .map(|block|block["source"]["data"].as_str().map(|data|sha1_smol::Sha1::from(data).digest().to_string())).collect::<Option<_>>()?;
    if images.is_empty() {return None;}
    static PREFIX:std::sync::LazyLock<regex::Regex>=std::sync::LazyLock::new(||regex::Regex::new(r"\A(?:\[Image #\d+\])+\s*").unwrap());
    let text=PREFIX.replace(text.trim(),"");
    Some(format!("hangar-image-receipt:{}:{}",sha1_smol::Sha1::from(text.trim()).digest(),images.join(":")))
}
