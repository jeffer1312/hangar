//! Leitura da origem congelada e dos turnos novos de uma conversa transferida, sem importar duas vezes.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use hangar_api::{chat::{ChatEvent, ChatKind, HandoffDivider}, session::SessionRow};
use serde_json::Value;

use hangar_transcript::{InternalInfo, LineParser, Provider, pyjson};

/// Todo agente entra numa troca de agente ou de máquina; o orquestrador e o canal sem terminal do Claude, não.
pub(crate) fn is_agent(provider: Provider) -> bool {
    !matches!(provider, Provider::Orq | Provider::ClaudeHeadless)
}

fn agent_name(provider: &str) -> bool {
    Provider::parse(provider).is_some_and(is_agent)
}

fn valid_source_provider(provider: &Value) -> bool {
    provider.as_str().is_some_and(agent_name)
}

fn source_prefix_tag<'a>(source: &'a Value, dest_provider: &str) -> &'a str {
    let provider = source["provider"]
        .as_str()
        .filter(|p| agent_name(p))
        .unwrap_or("claude");
    if provider == "codex" && dest_provider == "codex" {
        "origin"
    } else {
        provider
    }
}

fn strip_inline_event(event: &mut ChatEvent) {
    if event.kind == ChatKind::UserMsg
        && let Some(text) = &mut event.text
    {
        let stripped = hangar_conversation_transfer::strip_inline_dossier(text);
        if stripped != *text {
            *text = stripped;
        }
    }
}

/// A fila guarda a mensagem com o dossiê na frente: a chave do texto cru também confirma a linha dela.
fn commit_inline_keys(event: &ChatEvent, committed: &mut HashMap<String, f64>) {
    if event.kind != ChatKind::UserMsg {
        return;
    }
    let Some(text) = event.text.as_deref() else { return };
    if hangar_conversation_transfer::strip_inline_dossier(text) == text {
        return;
    }
    let ts = event.ts.unwrap_or(0.);
    for key in hangar_transcript::history::chaves_de_commit(text) {
        let value = committed.entry(key).or_default();
        if ts > *value {
            *value = ts;
        }
    }
}

fn inline_life_matches(dest_meta: &Value, lifecycle_id: Option<&str>) -> bool {
    let dest_key = dest_meta["key"].as_str().filter(|s| !s.is_empty());
    let dest_life = dest_meta["lifecycle_id"].as_str().filter(|s| !s.is_empty());
    if dest_key.is_none() && dest_life.is_none() {
        return true;
    }
    let Some(life) = lifecycle_id.filter(|s| !s.is_empty()) else {
        return false;
    };
    if dest_life == Some(life) {
        return true;
    }
    let current_key = hangar_api::session::runtime_key(Some(life));
    let recorded_key = dest_key.or_else(|| hangar_api::session::runtime_key(dest_life));
    current_key.is_some() && current_key == recorded_key
}

fn bind_inline_boundary(home: &Path, id: &str, conversation: &str, path: &Path) -> Option<Value> {
    let st = hangar_conversation_transfer::Store::new(store(home));
    // Sob a trava do registro: gravar uma cópia lida antes devolveria o dossiê que a entrada já consumiu.
    let record = st
        .bind_boundary(
            id,
            hangar_conversation_transfer::ImportBoundary {
                thread_id: conversation.to_owned(),
                rollout_path: path.to_string_lossy().into_owned(),
                min_offset: 0,
                imported_item_ids: Vec::new(),
                prefix_digest: None,
            },
        )
        .ok()??;
    serde_json::to_value(record).ok()
}

/// Os registros da sessão, do mais novo ao mais antigo.
fn session_records(home: &Path, name: &str) -> io::Result<impl Iterator<Item = io::Result<hangar_conversation_transfer::TransferRecord>>> {
    let st = hangar_conversation_transfer::Store::new(store(home));
    let ids = st.session_ids(name).map_err(|_| invalid("O índice de transferência está inválido."))?;
    Ok(ids.into_iter().rev().filter_map(move |id| {
        st.load(&id).map_err(|_| invalid("O registro da transferência está ilegível.")).transpose()
    }))
}

fn record_value(record: hangar_conversation_transfer::TransferRecord) -> io::Result<Value> {
    serde_json::to_value(record).map_err(|_| invalid("O registro da transferência está inválido."))
}

/// O registro mais recente da sessão que chegou de outra máquina; só ele leva o envelope sem ser troca de agente.
fn latest_machine_move(home: &Path, name: &str) -> io::Result<Option<Value>> {
    for record in session_records(home, name)? {
        let record = record?;
        if record.is_machine_move() {
            return record_value(record).map(Some);
        }
    }
    Ok(None)
}

/// Troca de agente de uma sessão nova sem histórico anterior: não há fonte congelada nem prefixo injetado.
fn is_empty_complete(record: &Value) -> bool {
    record["phase"] == "complete" && record["source"].is_null() && record["boundary"].is_null()
}

/// Troca de agente de uma sessão nova em qualquer fase publicada (`imported`, `publishing`, `complete`).
fn is_empty_published(record: &Value) -> bool {
    matches!(record["phase"].as_str(), Some("imported" | "publishing" | "complete"))
        && record["source"].is_null()
        && record["boundary"].is_null()
}

fn latest_inline_for_session(
    home: &Path,
    name: &str,
    provider: &str,
    conversation: &str,
    lifecycle_id: Option<&str>,
    path: Option<&Path>,
) -> io::Result<Option<Value>> {
    use hangar_conversation_transfer::TransferPhase;
    for record in session_records(home, name)? {
        let record = record?;
        if !matches!(record.phase, TransferPhase::Imported | TransferPhase::Publishing | TransferPhase::Complete)
            || record.is_machine_move()
            || record.destination_meta.as_ref().and_then(|meta| meta["provider"].as_str()) != Some(provider)
        {
            continue;
        }
        let id = record.id.clone();
        let mut record = record_value(record)?;
        if !inline_life_matches(&record["destination_meta"], lifecycle_id) {
            continue;
        }
        // Transferência vazia mais recente neste destino encerra a busca: não pode alcançar
        // uma transferência anterior da mesma chave e ressuscitar histórico antigo.
        if is_empty_published(&record) {
            return Ok(None);
        }
        if record["source"].is_null() {
            continue;
        }
        if let Some(thread) = record["boundary"]["thread_id"].as_str().filter(|s| !s.is_empty()) {
            if !conversation.is_empty() && thread != conversation {
                continue;
            }
            return Ok(Some(record));
        }
        if !conversation.is_empty() && let Some(jsonl) = path {
            // O histórico composto só pode aparecer depois da proteção da conversa de destino.
            if let Some(key) = record["destination_meta"]["key"].as_str().filter(|key| !key.is_empty())
                .or_else(|| hangar_api::session::runtime_key(lifecycle_id))
            {
                crate::session_open::record::remember_privacy(home, key, Some(conversation))?;
            }
            if let Some(updated) = bind_inline_boundary(home, &id, conversation, jsonl) {
                record = updated;
            }
        }
        return Ok(Some(record));
    }
    Ok(None)
}

fn inline_record_for(
    home: &Path,
    name: &str,
    provider: &str,
    conversation: &str,
    lifecycle_id: Option<&str>,
    path: Option<&Path>,
    transfer_id: Option<&str>,
) -> io::Result<Option<Value>> {
    if let Some(id) = transfer_id {
        let Some(record) = load_record(home, id)? else {
            return Err(invalid("A transferência desapareceu."));
        };
        if !matches!(record["phase"].as_str(), Some("imported" | "publishing" | "complete"))
            || record["destination_meta"]["provider"].as_str() != Some(provider)
        {
            return Err(invalid("A transferência não pertence à sessão."));
        }
        if is_empty_published(&record) {
            return Ok(None);
        }
        return Ok(Some(record));
    }
    let st = hangar_conversation_transfer::Store::new(store(home));
    if !conversation.is_empty()
        && let Some(record) = st
            .for_conversation(provider, conversation)
            .map_err(|_| invalid("O registro da transferência está ilegível."))?
    {
        if matches!(
            record.phase,
            hangar_conversation_transfer::TransferPhase::Imported
                | hangar_conversation_transfer::TransferPhase::Publishing
                | hangar_conversation_transfer::TransferPhase::Complete
        ) {
            if record.source.is_none() && record.boundary.is_none() {
                return Ok(None);
            }
            return serde_json::to_value(record)
                .map(Some)
                .map_err(|_| invalid("O registro da transferência está inválido."));
        }
    }
    latest_inline_for_session(home, name, provider, conversation, lifecycle_id, path)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn required<'a>(value: &'a Value, name: &str) -> io::Result<&'a str> {
    value[name]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("O registro da transferência perdeu um campo obrigatório."))
}
fn hex_digest(digest: ring::digest::Digest) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
type Signature = (
    u64,
    Option<std::time::SystemTime>,
    Option<std::time::SystemTime>,
    u64,
    i64,
    i64,
);

fn signature(metadata: &std::fs::Metadata) -> Signature {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (
            metadata.len(),
            metadata.modified().ok(),
            metadata.created().ok(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec(),
        )
    }
    #[cfg(not(unix))]
    {
        (
            metadata.len(),
            metadata.modified().ok(),
            metadata.created().ok(),
            0,
            0,
            0,
        )
    }
}
fn stable_read<T>(
    path: &Path,
    mut read: impl FnMut(&mut BufReader<File>, u64) -> io::Result<T>,
) -> io::Result<T> {
    for _ in 0..3 {
        let file = File::open(path)?;
        let before = signature(&file.metadata()?);
        if signature(&std::fs::metadata(path)?) != before {
            continue;
        }
        let cap = before.0.clamp(8 * 1024, 256 * 1024) as usize;
        let mut reader = BufReader::with_capacity(cap, file);
        // O tamanho observado limita cada tentativa; um escritor não prolonga a leitura indefinidamente.
        let result = read(&mut reader, before.0);
        if signature(&reader.get_ref().metadata()?) == before
            && signature(&std::fs::metadata(path)?) == before
        {
            return result;
        }
    }
    Err(invalid("A fonte da transferência mudou durante a leitura."))
}

pub(super) fn read(
    row: &SessionRow,
    home: &Path,
    info: &InternalInfo,
    limit: usize,
) -> io::Result<Option<Vec<ChatEvent>>> {
    if row.provider == "claude" {
        let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
        let Some(record) = store.for_conversation("claude",&info.session_key)
            .map_err(|_|invalid("O registro da transferência está ilegível."))? else {return Ok(None)};
        let mut destination = row.clone(); destination.transfer_id = Some(record.id);
        return with_stable_queue(info,||read_claude_transfer(&destination,home,info,limit));
    }
    if row.provider == "codex" {
        if row.transfer_id.is_none() { return Ok(None); }
        return with_stable_queue(info, || read_once(row, home, info, limit));
    }
    // Os demais agentes recebem a troca como dossiê inline na primeira mensagem.
    if !agent_name(&row.provider) { return Ok(None); }
    with_stable_queue(info, || read_inline_transfer(row, home, info, limit))
}

/// Histórico publicado na conversa: a fonte completa e somente os turnos novos do destino.
pub(crate) fn published_history(home:&Path,name:&str,info:&InternalInfo,limit:usize) -> io::Result<Option<Vec<ChatEvent>>> {
    if !agent_name(&info.provider) { return Ok(None); }
    if !matches!(info.provider.as_str(), "claude" | "codex") {
        let Some(record) = inline_record_for(
            home,
            name,
            &info.provider,
            &info.session_key,
            info.lifecycle_id.as_deref(),
            info.jsonl.as_deref(),
            None,
        )? else {
            return Ok(None);
        };
        let id = required(&record, "id")?;
        let row: SessionRow = serde_json::from_value(serde_json::json!({
            "name": name,
            "provider": info.provider,
            "transfer_id": id,
            "jsonl": info.jsonl,
            "lifecycle_id": info.lifecycle_id,
        }))
        .map_err(|_| invalid("A sessão transferida está inválida."))?;
        return read(&row, home, info, limit);
    }
    let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
    let Some(record) = store.for_conversation(&info.provider,&info.session_key).map_err(|_|invalid("O registro da transferência está ilegível."))? else {return Ok(None)};
    let meta = record.destination_meta.as_ref();
    let row:SessionRow = serde_json::from_value(serde_json::json!({"name":name,"provider":info.provider,"transfer_id":record.id,
        "jsonl":info.jsonl,"codex_home":meta.and_then(|v|v["codex_home"].as_str()),"conta":meta.and_then(|v|v["config_dir"].as_str()).map(|path|format!("claude:{path}"))}))
        .map_err(|_|invalid("A sessão transferida está inválida."))?;
    let Some(mut events) = read(&row,home,info,limit)? else { return Ok(None) };
    if info.provider == "codex" {
        let record_val = serde_json::to_value(&record).map_err(|_|invalid("A transferência está inválida."))?;
        let tag = source_prefix_tag(&record_val["source"], "codex");
        if events.iter().any(|e|e.id.starts_with(&format!("transfer:{}:{tag}:",record.id))) {
            let at = events.iter().position(|e|e.id.starts_with(&format!("transfer:{}:codex:",record.id))).unwrap_or(events.len());
            events.insert(at,handoff_divider(&record_val,&record.id));
        }
    }
    Ok(Some(events))
}

fn read_inline_transfer(row: &SessionRow, home: &Path, info: &InternalInfo, limit: usize) -> io::Result<Option<Vec<ChatEvent>>> {
    let life = info.lifecycle_id.as_deref().or(row.lifecycle_id.as_deref());
    let Some(record) = inline_record_for(
        home,
        &row.name,
        &row.provider,
        &info.session_key,
        life,
        info.jsonl.as_deref(),
        row.transfer_id.as_deref(),
    )? else {
        return Ok(None);
    };
    let id = required(&record, "id")?;
    if let Some(thread) = record["boundary"]["thread_id"].as_str().filter(|s| !s.is_empty())
        && !info.session_key.is_empty()
        && thread != info.session_key
    {
        return Ok(None);
    }
    let (mut old, previous, start) = source_events_tagged(&record["source"], id, source_prefix_tag(&record["source"], &row.provider), limit)?;
    let old_count = old.len();
    let provider = Provider::parse(&row.provider).ok_or_else(|| invalid("A sessão transferida tem um agente desconhecido."))?;
    let (mut items, committed, previous) = match info.jsonl.as_deref() {
        Some(path) if path.is_file() => stable_read(path, |reader, length| {
            let mut active = reader.take(length);
            let mut parser = LineParser::new(provider).with_path(path);
            let mut items = Vec::new();
            let mut committed = HashMap::new();
            let mut previous = previous;
            let mut pos = 0u64;
            let mut line = Vec::new();
            loop {
                line.clear();
                if active.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
                    break;
                }
                let mut events = parser.feed(&line, pos);
                // Em Pi/Omp `feed` pode devolver primeiro um evento retido de offset anterior: lê o relógio só da linha atual.
                let clock = events
                    .iter()
                    .rev()
                    .filter(|e| e.offset == Some(pos))
                    .filter_map(|e| e.ts)
                    .find(|t| *t != 0.)
                    .unwrap_or_else(|| {
                        object(&line, "")
                            .ok()
                            .map(|v| super::timestamp(&v))
                            .unwrap_or(0.)
                    });
                if clock != 0. {
                    previous = clock;
                }
                for event in &mut events {
                    event.ts = Some(event.ts.filter(|t| *t != 0.).unwrap_or(previous));
                    commit_inline_keys(event, &mut committed);
                    strip_inline_event(event);
                }
                super::absorb(events, previous, pos, &mut items, &mut committed);
                retain_latest(&mut items, limit);
                pos += line.len() as u64;
            }
            let mut flushed = parser.flush();
            for event in &mut flushed {
                if let Some(t) = event.ts.filter(|t| *t != 0.) {
                    previous = t;
                }
                event.ts = Some(event.ts.filter(|t| *t != 0.).unwrap_or(previous));
                commit_inline_keys(event, &mut committed);
                strip_inline_event(event);
            }
            if !flushed.is_empty() {
                super::absorb(flushed, previous, pos, &mut items, &mut committed);
                retain_latest(&mut items, limit);
            }
            Ok((items, committed, previous))
        })?,
        _ => (Vec::new(), HashMap::new(), previous),
    };
    let queued_from = items.len();
    super::merge_queue(info, &mut items, &committed, previous, start)?;
    // A linha da fila guarda o texto com o dossiê; a bolha pendente mostra só o que a pessoa escreveu.
    for (_, _, event) in &mut items[queued_from..] {
        strip_inline_event(event);
    }
    retain_latest(&mut items, limit);
    old.extend(items.into_iter().map(|(_, _, event)| event));
    let cut = old.len().saturating_sub(limit);
    if cut < old_count {
        old.insert(old_count, handoff_divider(&record, id));
    }
    if cut > 0 {
        old.drain(..cut);
    }
    Ok(Some(old))
}

fn read_claude_transfer(row:&SessionRow,home:&Path,info:&InternalInfo,limit:usize) -> io::Result<Option<Vec<ChatEvent>>> {
    let Some(id) = row.transfer_id.as_deref() else {return Ok(None)};
    let record = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers")).load(id)
        .map_err(|_|invalid("O registro da transferência está ilegível."))?.ok_or_else(||invalid("A transferência desapareceu."))?;
    // A fronteira existe desde a importação: o chat aberto durante a publicação já lê o histórico composto.
    if !matches!(record.phase, hangar_conversation_transfer::TransferPhase::Imported | hangar_conversation_transfer::TransferPhase::Publishing | hangar_conversation_transfer::TransferPhase::Complete)
        || record.destination_meta.as_ref().is_none_or(|meta|meta["provider"] != "claude") { return Err(invalid("A transferência não pertence à sessão.")); }
    if record.source.is_none() && record.boundary.is_none() { return Ok(None); }
    let record = serde_json::to_value(record).map_err(|_|invalid("O registro da transferência está inválido."))?;
    let Some(path) = info.jsonl.as_deref() else {return Ok(None)};
    let boundary = &record["boundary"];
    if info.session_key != required(boundary,"thread_id")? { return Ok(None); }
    let (mut old,previous,start) = source_events(&record["source"],id,limit)?;
    let old_count = old.len();
    let (mut items,committed,previous) = stable_read(path,|reader,length| {
        let offset = check_claude_prefix(reader,length,boundary)?;
        let mut active = reader.take(length-offset);
        let mut parser = LineParser::new(Provider::Claude);
        let mut items = Vec::new(); let mut committed = HashMap::new(); let mut previous = previous; let mut pos = offset; let mut line = Vec::new();
        loop {
            line.clear();
            if active.read_until(b'\n',&mut line)? == 0 || !line.ends_with(b"\n") {break;}
            let object = object(&line,"A conversa ativa contém uma linha inválida.")?;
            let clock = super::timestamp(&object); if clock != 0. {previous = clock;}
            let mut events = parser.feed(&line,pos);
            for event in &mut events { event.ts = Some(event.ts.filter(|t|*t != 0.).unwrap_or(previous)); }
            super::absorb(events,previous,pos,&mut items,&mut committed); retain_latest(&mut items,limit); pos += line.len() as u64;
        }
        Ok((items,committed,previous))
    })?;
    super::merge_queue(info,&mut items,&committed,previous,start)?; retain_latest(&mut items,limit);
    old.extend(items.into_iter().map(|(_,_,event)|event));
    let cut = old.len().saturating_sub(limit);
    if cut < old_count {old.insert(old_count,handoff_divider(&record,id));}
    if cut > 0 {old.drain(..cut);}
    Ok(Some(old))
}

fn check_claude_prefix(reader:&mut BufReader<File>,length:u64,boundary:&Value) -> io::Result<u64> {
    let offset = boundary["min_offset"].as_u64().filter(|n|*n > 0 && *n <= length).ok_or_else(||invalid("A fronteira da transferência está inválida."))?;
    let header = prefix(reader,offset,required(boundary,"prefix_digest")?)?;
    if header["sessionId"].as_str() != Some(required(boundary,"thread_id")?) {return Err(invalid("A conversa ativa diverge da transferência."));}
    Ok(offset)
}

fn with_stable_queue<T>(
    info: &InternalInfo,
    mut read: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    for _ in 0..3 {
        // Só guardamos commits que reconciliam esta fila; uma troca dela exige refazer essa projeção.
        let before = queue_signature(info)?;
        let result = read();
        if queue_signature(info)? == before {
            return result;
        }
    }
    Err(invalid("A fila da transferência mudou durante a leitura."))
}

fn queue_signature(info: &InternalInfo) -> io::Result<Option<Signature>> {
    let Some(path) = info.history.get("queue").and_then(Value::as_str) else {
        return Ok(None);
    };
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(Some(signature(&metadata))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_once(
    row: &SessionRow,
    home: &Path,
    info: &InternalInfo,
    limit: usize,
) -> io::Result<Option<Vec<ChatEvent>>> {
    if row.provider != "codex" {
        return Ok(None);
    }
    let Some(id) = &row.transfer_id else {
        return Ok(None);
    };
    if id.len() != 36
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        return Err(invalid("A identidade da transferência é inválida."));
    }
    let record: Value = serde_json::from_slice(&hangar_core::fs::read_replaced(
        &home
            .join(".hangar/conversation-transfers")
            .join(format!("{id}.json")),
    )?)
    .map_err(|_| invalid("O registro da transferência está ilegível."))?;
    if record["id"].as_str() != Some(id)
        || record["name"].as_str().is_none_or(str::is_empty)
        || !matches!(record["phase"].as_str(), Some("imported" | "publishing" | "complete"))
    {
        return Err(invalid(
            "A transferência não possui uma conversa concluída desta sessão.",
        ));
    }
    if is_empty_published(&record) {
        return Ok(None);
    }
    let source = &record["source"];
    let boundary = &record["boundary"];
    if !valid_source_provider(&source["provider"]) {
        return Err(invalid(
            "A fonte da transferência possui um provedor inválido.",
        ));
    }
    let Some(path) = info.jsonl.as_deref() else {
        return Ok(None);
    };
    let rollout = Path::new(required(boundary, "rollout_path")?);
    let thread = required(boundary, "thread_id")?;
    let same = |a: &Path, b: &Path| {
        a.canonicalize()
            .ok()
            .zip(b.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
    };
    if !same(path, rollout) {
        let account = record["destination_meta"]["codex_home"]
            .as_str()
            .filter(|v| !v.is_empty());
        if hangar_transcript::location::session_key(&path.to_string_lossy()) != thread
            || !row
                .codex_home
                .as_deref()
                .zip(account)
                .is_some_and(|(a, b)| same(Path::new(a), Path::new(b)))
        {
            // /clear conserva a vida da sessão, mas a conversa seguinte não herda a origem antiga.
            return Ok(None);
        }
    }
    let (mut old, previous, start) = source_events_tagged(source, id, source_prefix_tag(source, "codex"), limit)?;
    let queue_keys: HashSet<String> = info
        .history
        .get("queue")
        .and_then(Value::as_str)
        .map(|path| super::load_queue(Path::new(path)))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| entry.get("text").and_then(Value::as_str).map(str::to_owned))
        .flat_map(|text| {
            [
                hangar_transcript::py::strip(&text).to_owned(),
                hangar_transcript::py::strip(&hangar_transcript::history::strip_attach(&text))
                    .to_owned(),
            ]
        })
        .collect();
    let (mut items, committed, previous) =
        active_events(path, boundary, id, previous, limit, &queue_keys)?;
    super::merge_queue(info, &mut items, &committed, previous, start)?;
    retain_latest(&mut items, limit);
    old.extend(items.into_iter().map(|(_, _, event)| event));
    if old.len() > limit {
        old.drain(..old.len() - limit);
    }
    Ok(Some(old))
}

/// A fronteira conferida no rollout: o prefixo importado intacto e a thread do cabeçalho; devolve
/// onde os turnos novos começam.
fn check_prefix(reader: &mut BufReader<File>, length: u64, boundary: &Value) -> io::Result<u64> {
    let thread = required(boundary, "thread_id")?;
    let offset = boundary["min_offset"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= length)
        .ok_or_else(|| invalid("A fronteira da transferência está inválida."))?;
    let header = prefix(reader, offset, required(boundary, "prefix_digest")?)?;
    if header["type"] != "session_meta"
        || header["payload"]
            .get("id")
            .or_else(|| header["payload"].get("session_id"))
            .and_then(Value::as_str)
            != Some(thread)
    {
        return Err(invalid("A thread do rollout diverge da transferência."));
    }
    Ok(offset)
}

/// Os turnos novos do rollout depois da fronteira, sem as linhas importadas da origem.
fn active_events(
    path: &Path,
    boundary: &Value,
    id: &str,
    previous: f64,
    limit: usize,
    queue_keys: &HashSet<String>,
) -> io::Result<(Vec<super::Item>, HashMap<String, f64>, f64)> {
    let imported = imported_ids(boundary)?;
    stable_read(path, |reader, length| {
        let offset = check_prefix(reader, length, boundary)?;
        let mut items = Vec::new();
        let mut committed = HashMap::new();
        let mut previous = previous;
        let mut parser = LineParser::new(Provider::Codex);
        let mut position = offset;
        let mut active = reader.take(length - offset);
        let mut line = Vec::new();
        loop {
            line.clear();
            if active.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
                break;
            }
            let row = object(&line, "O rollout ativo contém uma linha inválida.")?;
            let imported_row = [&row["id"], &row["payload"]["id"]]
                .into_iter()
                .filter_map(Value::as_str)
                .any(|id| imported.contains(id));
            let current = position;
            position += line.len() as u64;
            if imported_row {
                continue;
            }
            let clock = super::timestamp(&row);
            if clock != 0. {
                previous = clock;
            }
            let mut events = parser.feed(&line, current);
            for event in &mut events {
                event.ts = Some(event.ts.filter(|t| *t != 0.).unwrap_or(previous));
                prefix_event(event, id, "codex");
            }
            super::absorb(events, previous, current, &mut items, &mut committed);
            committed.retain(|key, _| queue_keys.contains(key));
            retain_latest(&mut items, limit);
        }
        Ok((items, committed, previous))
    })
}

/// O divisor entre a conversa de origem e a do agente novo: quem respondia antes e quem responde agora.
fn handoff_divider(record: &Value, id: &str) -> ChatEvent {
    let text = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let (origin, destination) = (&record["origin_meta"], &record["destination_meta"]);
    let handoff = HandoffDivider { from_provider: text(&origin["provider"]).or_else(||text(&record["source"]["provider"])), from_model: text(&origin["model"]),
        to_provider: text(&destination["provider"]).or_else(||Some("codex".into())), to_model: text(&destination["model"]), to_effort: text(&destination["effort"]),
        images_omitted: destination["images_omitted"] == true };
    ChatEvent { kind: ChatKind::Other("handoff".into()), id: format!("transfer:{id}:handoff"), handoff: Some(handoff), ..ChatEvent::default() }
}

/// O divisor da troca de agente no `/history` do chat, antes do primeiro evento depois da fronteira (no fim,
/// sem turno novo ainda). Conversa que não veio de transferência fica igual; registro ilegível também, com
/// aviso no log: o histórico não falha por causa do divisor. `false`: o registro ainda não pôde ser lido (troca
/// publicando agora), e a resposta não deve valer como cache.
pub(crate) fn insert_handoff_divider(home: &Path, name: &str, jsonl: &Path, events: &mut Vec<ChatEvent>) -> bool {
    // Um contexto por sessão, como o do chat ao vivo: o prefixo importado só é conferido de novo quando o arquivo muda.
    static CONTEXTS: std::sync::OnceLock<Mutex<HashMap<(PathBuf, String), LiveContext>>> = std::sync::OnceLock::new();
    let contexts = CONTEXTS.get_or_init(Default::default);
    let slot = (home.to_owned(), name.to_owned());
    let context = {
        let mut all = contexts.lock().unwrap_or_else(|e| e.into_inner());
        // ponytail: sessão fechada não sai sozinha; zerar com muitas só custa reler o registro de cada uma.
        if all.len() >= 256 && !all.contains_key(&slot) { all.clear(); }
        all.entry(slot.clone()).or_insert_with(|| LiveContext::new(home.to_owned(), name.to_owned())).clone()
    };
    let filter = match context.filter(jsonl) {
        Ok(Some(filter)) => filter,
        // Conversa sem transferência fica no mapa também: a ausência guardada poupa reler o índice e o sidecar.
        Ok(None) => return true,
        Err(error) => {
            tracing::warn!(session=%name, kind=?error.kind(), code="handoff_divider_unreadable", "divisor da troca de agente fora do histórico");
            return false;
        }
    };
    // Envelope inline (troca de agente ou mudança de máquina): só ele sai, sem divisor.
    if filter.strip_inline {
        events.iter_mut().for_each(strip_inline_event);
        return true;
    }
    // Offsets são o início da linha. Janela sem nada da conversa de origem (histórico cortado no meio do
    // Codex): o divisor não é desta página.
    if !events.iter().any(|event| event.offset.is_some_and(|start| start < filter.offset)) { return true; }
    let at = events.iter().position(|event| event.offset.is_some_and(|start| start >= filter.offset)).unwrap_or(events.len());
    let mut divider = filter.divider.clone();
    divider.ts = at.checked_sub(1).and_then(|before| events[before].ts).or_else(|| events.get(at).and_then(|after| after.ts));
    events.insert(at, divider);
    true
}

fn prefix_event(event: &mut ChatEvent, id: &str, provider: &str) {
    event.id = format!("transfer:{id}:{provider}:{}", event.id);
    if let Some(tool) = &mut event.tool_use_id {
        *tool = format!("transfer:{id}:{provider}:{tool}");
    }
}

fn object(bytes: &[u8], message: &str) -> io::Result<Value> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(pyjson::loads_lossless)
        .filter(Value::is_object)
        .ok_or_else(|| invalid(message))
}

fn prefix(reader: &mut BufReader<File>, offset: u64, expected: &str) -> io::Result<Value> {
    let mut prefix = reader.take(offset);
    let mut header = Vec::new();
    prefix.read_until(b'\n', &mut header)?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    hash.update(&header);
    let mut last = header.last().copied();
    let mut buffer = [0; 8192];
    loop {
        let n = prefix.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        last = Some(buffer[n - 1]);
    }
    if prefix.limit() != 0 || last != Some(b'\n') || hex_digest(hash.finish()) != expected {
        return Err(invalid("O prefixo importado do rollout mudou."));
    }
    object(&header, "O rollout perdeu a identidade da thread.")
}

fn source_index(
    reader: &mut BufReader<File>,
    length: u64,
    expected: &str,
) -> io::Result<(Vec<Value>, Vec<u64>)> {
    let mut scan = (&mut *reader).take(length);
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut metadata = Vec::new();
    let mut offsets = Vec::new();
    let mut position = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        if scan.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        hash.update(&line);
        if !line.ends_with(b"\n") {
            return Err(invalid(
                "O snapshot da origem da transferência mudou ou contém uma linha incompleta.",
            ));
        }
        let mut row = object(&line, "O snapshot possui uma linha inválida.")?;
        // O ramo precisa da topologia inteira, mas não dos textos, imagens ou resultados de ferramenta.
        row.as_object_mut().unwrap().retain(|key, _| {
            matches!(
                key.as_str(),
                "type"
                    | "uuid"
                    | "parentUuid"
                    | "logicalParentUuid"
                    | "subtype"
                    | "isSidechain"
                    | "isCompactSummary"
                    | "isMeta"
                    | "leafUuid"
            )
        });
        metadata.push(row);
        offsets.push(position);
        position += line.len() as u64;
    }
    if position == 0 || hex_digest(hash.finish()) != expected {
        return Err(invalid(
            "O snapshot da origem da transferência mudou ou contém uma linha incompleta.",
        ));
    }
    Ok((metadata, offsets))
}

/// O ramo selecionado do snapshot conferido: a topologia, onde cada linha começa e os índices do ramo.
fn selected_chain(
    reader: &mut BufReader<File>,
    length: u64,
    source: &Value,
) -> io::Result<(Vec<Value>, Vec<u64>, Vec<usize>)> {
    let (metadata, offsets) = source_index(reader, length, required(source, "digest")?)?;
    let selected = chain(&metadata)?;
    let selected_ids: HashSet<_> = selected
        .iter()
        .filter_map(|index| metadata[*index]["uuid"].as_str())
        .collect();
    let expected_ids: HashSet<_> = source["selected_uuids"]
        .as_array()
        .ok_or_else(|| invalid("O ramo da origem está inválido."))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| invalid("O ramo da origem está inválido."))
        })
        .collect::<Result<_, _>>()?;
    if selected_ids != expected_ids {
        return Err(invalid(
            "O ramo da origem diverge do snapshot da transferência.",
        ));
    }
    Ok((metadata, offsets, selected))
}

fn source_events(source: &Value, id: &str, limit: usize) -> io::Result<(Vec<ChatEvent>, f64, f64)> {
    source_events_tagged(source, id, source_prefix_tag(source, ""), limit)
}

const SOURCE_CACHE_MAX_ENTRIES: usize = 8;
const SOURCE_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
const SOURCE_CACHE_DEFAULT_CAP: usize = 800;

#[derive(Clone, Eq, Hash, PartialEq)]
struct SourceCacheKey {
    path: PathBuf,
    signature: Signature,
    digest: String,
    selected_digest: String,
    id: String,
    tag: String,
}

struct CachedSource {
    events: Arc<Vec<ChatEvent>>,
    previous: f64,
    start: f64,
    cap: usize,
    complete: bool,
    approx_bytes: usize,
    touched: u64,
}

static SOURCE_CACHE_TICK: AtomicU64 = AtomicU64::new(1);
static SOURCE_SNAPSHOT_CACHE: LazyLock<Mutex<HashMap<SourceCacheKey, CachedSource>>> =
    LazyLock::new(Default::default);

fn seek_buffered(reader: &mut BufReader<File>, cursor: &mut u64, target: u64) -> io::Result<()> {
    if *cursor != target {
        if let Ok(delta) = i64::try_from(target).and_then(|t| i64::try_from(*cursor).map(|c| t - c))
        {
            reader.seek_relative(delta)?;
        } else {
            reader.seek(SeekFrom::Start(target))?;
        }
        *cursor = target;
    }
    Ok(())
}

fn approx_map_bytes(map: &serde_json::Map<String, Value>) -> usize {
    48 + map.iter().map(|(k, v)| 24 + k.len() + approx_value_bytes(v)).sum::<usize>()
}

fn approx_value_bytes(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 16,
        Value::String(s) => 24 + s.len(),
        Value::Array(items) => 24 + items.iter().map(approx_value_bytes).sum::<usize>(),
        Value::Object(map) => approx_map_bytes(map),
    }
}

fn approx_event_bytes(event: &ChatEvent) -> usize {
    let mut total = std::mem::size_of::<ChatEvent>()
        + event.id.len()
        + event.text.as_deref().map_or(0, str::len)
        + event.result.as_deref().map_or(0, str::len)
        + event.tool_name.as_deref().map_or(0, str::len)
        + event.tool_use_id.as_deref().map_or(0, str::len)
        + event.hook_error.as_deref().map_or(0, str::len)
        + event.bg_agent_id.as_deref().map_or(0, str::len);
    if let Some(handoff) = &event.handoff {
        total += [&handoff.from_provider, &handoff.from_model, &handoff.to_provider, &handoff.to_model, &handoff.to_effort]
            .into_iter()
            .map(|field| field.as_deref().map_or(0, str::len))
            .sum::<usize>();
    }
    if let Some(input) = &event.tool_input {
        total += approx_map_bytes(input);
    }
    if let Some(hunks) = &event.patch {
        total += hunks.iter().map(|h| {
            std::mem::size_of_val(h) + h.lines.iter().map(|l| 24 + l.len()).sum::<usize>()
        }).sum::<usize>();
    }
    if let Some(blocks) = &event.commit_blocks {
        total += blocks.iter().map(|b| 24 + b.len()).sum::<usize>();
    }
    if let Some(meta) = &event.notice_meta {
        total += approx_map_bytes(meta);
    }
    if let Some(skill) = &event.skill {
        total += approx_map_bytes(skill);
    }
    if let Some(orq) = &event.orq {
        total += approx_map_bytes(orq);
    }
    total
}

fn selected_uuids_digest(source: &Value) -> Option<String> {
    let items = source.get("selected_uuids")?.as_array()?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    for item in items {
        let s = item.as_str()?;
        hash.update(s.as_bytes());
        hash.update(&[0]);
    }
    Some(hex_digest(hash.finish()))
}

fn source_events_tagged(source: &Value, id: &str, tag: &str, limit: usize) -> io::Result<(Vec<ChatEvent>, f64, f64)> {
    let path = Path::new(required(source, "path")?);
    let digest = required(source, "digest")?;
    // Leituras pontuais de `limit <= 1` (ex.: varredura da aba Arquivo) não inflam nem expulsam sessões ativas do cache.
    let use_cache = limit > 1;
    let selected_digest = use_cache.then(|| selected_uuids_digest(source)).flatten();
    let current_sig = if use_cache && selected_digest.is_some() {
        std::fs::metadata(path).ok().map(|m| signature(&m))
    } else {
        None
    };
    if let (Some(sig), Some(sel_digest)) = (current_sig, selected_digest.clone()) {
        let key = SourceCacheKey {
            path: path.to_path_buf(),
            signature: sig,
            digest: digest.to_owned(),
            selected_digest: sel_digest,
            id: id.to_owned(),
            tag: tag.to_owned(),
        };
        let hit = SOURCE_SNAPSHOT_CACHE.lock().ok().and_then(|mut cache| {
            let entry = cache.get_mut(&key)?;
            if entry.complete || limit <= entry.cap {
                entry.touched = SOURCE_CACHE_TICK.fetch_add(1, Ordering::Relaxed);
                Some((entry.events.clone(), entry.previous, entry.start))
            } else {
                None
            }
        });
        if let Some((shared, previous, start)) = hit {
            let slice_start = shared.len().saturating_sub(limit);
            return Ok((shared[slice_start..].to_vec(), previous, start));
        }
    }

    let cache_limit = if !use_cache || limit == usize::MAX {
        limit
    } else {
        limit.max(SOURCE_CACHE_DEFAULT_CAP)
    };
    let (events, previous, start, complete, verified_sig, approx_bytes, over_budget) =
        stable_read(path, |reader, length| {
            let verified_sig = signature(&reader.get_ref().metadata()?);
            let (_, offsets, selected) = selected_chain(reader, length, source)?;
            let mut line = Vec::new();
            let mut old = VecDeque::new();
            let mut seen = HashSet::new();
            let mut repl = hangar_transcript::ReplLinks::default();
            let mut previous = 0.;
            let mut start = 0.;
            let mut dropped = false;
            let mut old_bytes = 0usize;
            let mut effective_limit = cache_limit;
            let mut over_budget = false;
            let mut cursor = reader.stream_position()?;
            for index in selected {
                let target = offsets[index];
                seek_buffered(reader, &mut cursor, target)?;
                line.clear();
                let end = offsets.get(index + 1).copied().unwrap_or(length);
                let read_n = (&mut *reader)
                    .take(end - target)
                    .read_until(b'\n', &mut line)?;
                cursor += read_n as u64;
                let row = object(&line, "O snapshot possui uma linha inválida.")?;
                let clock = super::timestamp(&row);
                if clock != 0. {
                    previous = clock;
                }
                if start == 0. {
                    start = previous;
                }
                let mut events = if let Some(value) = row.get("hangar_handoff") {
                    let handoff: HandoffDivider = serde_json::from_value(value.clone())
                        .map_err(|_| invalid("A fronteira histórica está inválida."))?;
                    vec![ChatEvent {
                        kind: ChatKind::Other("handoff".into()),
                        id: required(&row, "uuid")?.into(),
                        handoff: Some(handoff),
                        ..ChatEvent::default()
                    }]
                } else {
                    hangar_transcript::parse_claude_object(row.as_object().unwrap())
                };
                repl.apply(&mut events, None, 0);
                for mut event in events {
                    if (event.id.starts_with("held:") || event.id.starts_with("delivery:"))
                        && !seen.insert(event.id.clone())
                    {
                        continue;
                    }
                    event.ts = Some(event.ts.filter(|t| *t != 0.).unwrap_or(previous));
                    prefix_event(&mut event, id, tag);
                    let ev_bytes = if use_cache && !over_budget {
                        approx_event_bytes(&event)
                    } else {
                        0
                    };
                    old_bytes = old_bytes.saturating_add(ev_bytes);
                    old.push_back(event);
                    loop {
                        while old.len() > effective_limit {
                            if let Some(ev) = old.pop_front()
                                && use_cache
                                && !over_budget
                            {
                                old_bytes = old_bytes.saturating_sub(approx_event_bytes(&ev));
                            }
                            dropped = true;
                        }
                        // Se a janela especulativa que fica passar do orçamento do cache, volta imediatamente para a pedida.
                        if use_cache && !over_budget && old_bytes > SOURCE_CACHE_MAX_BYTES && effective_limit > limit {
                            effective_limit = limit;
                            over_budget = true;
                            continue;
                        }
                        break;
                    }
                }
            }
            Ok((
                old.into_iter().collect::<Vec<_>>(),
                previous,
                start,
                !dropped,
                verified_sig,
                old_bytes,
                over_budget,
            ))
        })?;

    if !use_cache || over_budget {
        return Ok((events, previous, start));
    }

    if let Some(sel_digest) = selected_digest
        && approx_bytes <= SOURCE_CACHE_MAX_BYTES
    {
        let shared = Arc::new(events);
        let slice_start = shared.len().saturating_sub(limit);
        let out = shared[slice_start..].to_vec();
        if let Ok(mut cache) = SOURCE_SNAPSHOT_CACHE.lock() {
            let key = SourceCacheKey {
                path: path.to_path_buf(),
                signature: verified_sig,
                digest: digest.to_owned(),
                selected_digest: sel_digest,
                id: id.to_owned(),
                tag: tag.to_owned(),
            };
            let should_store = cache.get(&key).is_none_or(|existing| {
                complete || (!existing.complete && cache_limit >= existing.cap)
            });
            if should_store {
                let touched = SOURCE_CACHE_TICK.fetch_add(1, Ordering::Relaxed);
                cache.insert(key, CachedSource {
                    events: shared,
                    previous,
                    start,
                    cap: cache_limit,
                    complete,
                    approx_bytes,
                    touched,
                });
                let mut total_bytes: usize = cache.values().map(|e| e.approx_bytes).sum();
                while cache.len() > SOURCE_CACHE_MAX_ENTRIES || (total_bytes > SOURCE_CACHE_MAX_BYTES && cache.len() > 1) {
                    let Some(victim) = cache.iter().min_by_key(|(_, e)| e.touched).map(|(k, _)| k.clone()) else { break };
                    if let Some(removed) = cache.remove(&victim) {
                        total_bytes = total_bytes.saturating_sub(removed.approx_bytes);
                    }
                }
            }
        }
        return Ok((out, previous, start));
    }

    let mut events = events;
    let cut = events.len().saturating_sub(limit);
    events.drain(..cut);
    Ok((events, previous, start))
}

fn retain_latest(items: &mut Vec<super::Item>, limit: usize) {
    items.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    if items.len() > limit {
        items.drain(..items.len() - limit);
    }
}

fn chain(rows: &[Value]) -> io::Result<Vec<usize>> {
    let mut positions = HashMap::<&str, Vec<usize>>::new();
    for (index, row) in rows.iter().enumerate() {
        required(row, "type")?;
        for flag in ["isSidechain", "isCompactSummary", "isMeta"] {
            if row.get(flag).is_some_and(|value| !value.is_boolean()) {
                return Err(invalid("O ramo da origem possui um marcador inválido."));
            }
        }
        if !row["uuid"].is_null() {
            positions
                .entry(required(row, "uuid")?)
                .or_default()
                .push(index);
        }
    }
    let mut leaf = None;
    for (index, row) in rows.iter().enumerate().rev() {
        if row["type"] == "last-prompt" && row["isSidechain"] != true {
            let reference = required(row, "leafUuid")?;
            leaf = Some(
                *positions
                    .get(reference)
                    .and_then(|values| values.iter().rev().find(|value| **value < index))
                    .ok_or_else(|| invalid("O ramo da origem perdeu a folha selecionada."))?,
            );
            break;
        }
    }
    if leaf.is_none() {
        leaf = rows.iter().rposition(|row| {
            matches!(row["type"].as_str(), Some("user" | "assistant")) && row["isSidechain"] != true
        });
    }
    let mut leaf = leaf.ok_or_else(|| invalid("A origem não possui uma mensagem selecionada."))?;
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(leaf) {
            return Err(invalid("O ramo da origem possui um ciclo."));
        }
        let row = &rows[leaf];
        if row["isSidechain"] == true || row.get("parentUuid").is_none() {
            return Err(invalid("A topologia da origem não pode ser reconstruída."));
        }
        required(row, "uuid")?;
        selected.push(leaf);
        let parent = if row["parentUuid"].is_null() && row["subtype"] == "compact_boundary" {
            Some(required(row, "logicalParentUuid")?)
        } else {
            if !row["logicalParentUuid"].is_null() && row["subtype"] != "compact_boundary" {
                return Err(invalid("A origem possui uma ligação lógica inesperada."));
            }
            row["parentUuid"].as_str()
        };
        let Some(parent) = parent else {
            if !row["parentUuid"].is_null() {
                return Err(invalid("A origem possui uma ligação inválida."));
            }
            break;
        };
        leaf = *positions
            .get(parent)
            .and_then(|values| values.iter().rev().find(|index| **index < leaf))
            .ok_or_else(|| invalid("O ramo da origem perdeu uma mensagem anterior."))?;
    }
    selected.reverse();
    selected.retain(|index| rows[*index]["isCompactSummary"] != true);
    if !selected
        .iter()
        .any(|index| matches!(rows[*index]["type"].as_str(), Some("user" | "assistant")))
    {
        return Err(invalid("A origem não possui conversa."));
    }
    Ok(selected)
}

fn store(home: &Path) -> std::path::PathBuf {
    home.join(".hangar").join("conversation-transfers")
}

/// `load_transfer`: ausência é `None`; registro ilegível ou de outro id é erro.
pub(crate) fn load_record(home: &Path, id: &str) -> io::Result<Option<Value>> {
    let raw = match hangar_core::fs::read_replaced(&store(home).join(format!("{id}.json"))) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let record: Value = serde_json::from_slice(&raw)
        .map_err(|_| invalid("O registro da transferência está ilegível."))?;
    if record["id"].as_str() != Some(id) || !record["phase"].is_string() {
        return Err(invalid("O registro da transferência está ilegível."));
    }
    Ok(Some(record))
}

/// `_thread_key`: a mesma chave da lista, sem o `\\?\` que o canonicalize põe no Windows.
fn thread_key(codex_home: &Path, thread: &str) -> String {
    crate::list::local_transfers::thread_key(&codex_home.to_string_lossy(), thread)
}

/// `_destination`: a conta e a thread de destino gravadas no registro.
fn destination(record: &Value) -> Option<(&str, &str)> {
    fn text(v: &Value) -> Option<&str> { v.as_str().filter(|s| !s.is_empty()) }
    let home = text(&record["destination_meta"]["codex_home"])?;
    let thread = text(&record["destination_meta"]["thread_id"])
        .or_else(|| text(&record["boundary"]["thread_id"]))?;
    Some((home, thread))
}

/// `archive_transfer`: o registro mais novo desta conta e thread, pelo índice; registro achado que não
/// está concluído é erro.
/// O UUID da conversa independe do nome da sessão e da pasta da conta.
pub(crate) fn native_record(home: &Path, provider: &str, thread: &str) -> io::Result<Option<Value>> {
    let record = hangar_conversation_transfer::Store::new(store(home)).for_conversation(provider, thread)
        .map_err(|_| invalid("O registro da transferência está ilegível."))?;
    record.and_then(|record| {
        if record.phase != hangar_conversation_transfer::TransferPhase::Complete {
            return Some(Err(invalid("A preparação ainda não é uma conversa concluída.")));
        }
        if record.source.is_none() && record.boundary.is_none() {
            return None;
        }
        Some(serde_json::to_value(record).map_err(|_| invalid("A transferência está inválida.")))
    }).transpose()
}

pub(crate) fn archive_record(home: &Path, codex_home: &Path, thread: &str) -> io::Result<Option<Value>> {
    if let Some(record) = native_record(home,"codex",thread)? {return Ok(Some(record));}
    indexed_record(home, codex_home, thread, false)
}

fn indexed_record(home: &Path, codex_home: &Path, thread: &str, require_records: bool) -> io::Result<Option<Value>> {
    let key = thread_key(codex_home, thread);
    let name = format!(
        "thread-{}.json",
        hex_digest(ring::digest::digest(&ring::digest::SHA256, key.as_bytes()))
    );
    let raw = match hangar_core::fs::read_replaced(&store(home).join("indexes").join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let ids: Vec<String> = serde_json::from_slice(&raw)
        .map_err(|_| invalid("O índice de transferência está inválido."))?;
    for id in ids.iter().rev() {
        let Some(record) = load_record(home, id)? else {
            if require_records { return Err(invalid("O índice aponta para um registro de transferência indisponível.")); }
            continue;
        };
        if destination(&record).is_some_and(|(h, t)| thread_key(Path::new(h), t) == key) {
            if record["phase"] != "complete" {
                return Err(invalid("A preparação da thread não é uma conversa concluída."));
            }
            if is_empty_complete(&record) {
                continue;
            }
            return Ok(Some(record));
        }
    }
    Ok(None)
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize()
        .ok()
        .zip(b.canonicalize().ok())
        .is_some_and(|(a, b)| a == b)
}

/// `_matches_rollout` e o início de `verify_boundary`: registro concluído, com origem Claude, e o
/// rollout é o da fronteira ou o mesmo movido dentro da conta de destino.
fn check_record(record: &Value, path: &Path, owner_home: &Path) -> io::Result<()> {
    let boundary = &record["boundary"];
    if record["phase"] != "complete" || !record["source"].is_object() || !boundary.is_object() {
        return Err(invalid("A transferência não possui história concluída."));
    }
    if !valid_source_provider(&record["source"]["provider"]) {
        return Err(invalid("A fonte da transferência possui um provedor inválido."));
    }
    if !matches_rollout(record, path, owner_home) {
        return Err(invalid("O rollout não pertence à transferência."));
    }
    Ok(())
}

fn matches_rollout(record: &Value, path: &Path, owner_home: &Path) -> bool {
    let boundary = &record["boundary"];
    (record["destination_meta"]["provider"] == "claude" && boundary["thread_id"].as_str() == Some(hangar_transcript::location::session_key(&path.to_string_lossy()).as_str()))
        || boundary["rollout_path"].as_str().is_some_and(|r| same(path, Path::new(r)))
        || (record["destination_meta"]["codex_home"].as_str().is_some_and(|h| same(owner_home, Path::new(h)))
            && boundary["thread_id"].as_str() == Some(hangar_transcript::location::session_key(&path.to_string_lossy()).as_str()))
}

fn imported_ids(boundary: &Value) -> io::Result<HashSet<&str>> {
    boundary["imported_item_ids"].as_array()
        .ok_or_else(|| invalid("A fronteira perdeu os identificadores importados."))?
        .iter().map(|v| v.as_str().ok_or_else(|| invalid("A fronteira possui um identificador inválido.")))
        .collect()
}

/// As linhas da origem conferida precedem as do rollout ativo; o bastão conserva o parser de cada trecho.
pub(crate) struct SelectedRows {
    pub rows: Vec<String>,
    pub source_len: usize,
    pub transfer_id: String,
}

/// Citações precisam das linhas originais do ramo, inclusive campos que não viram `ChatEvent`.
pub(crate) fn citation_rows(row: &SessionRow, home: &Path) -> io::Result<Option<Vec<String>>> {
    selected_rows(row, home).map(|selected| selected.map(|selected| selected.rows))
}

/// A origem completa e os turnos novos, com a fronteira anterior para a próxima troca.
pub(crate) fn portable_source_rows(row:&SessionRow,home:&Path) -> io::Result<Option<Vec<String>>> {
    let Some(mut selected) = selected_rows(row,home)? else {return Ok(None)};
    if selected.source_len < selected.rows.len() {
        let record = load_record(home,&selected.transfer_id)?.ok_or_else(||invalid("A transferência anterior desapareceu."))?;
        let divider = handoff_divider(&record,&selected.transfer_id);
        let marker = serde_json::json!({"type":"system","subtype":"hangar_handoff","uuid":format!("handoff_{}",selected.transfer_id),"parentUuid":null,"hangar_handoff":divider.handoff});
        selected.rows.insert(selected.source_len,format!("{marker}\n"));
    }
    Ok(Some(selected.rows))
}

/// Linhas congeladas da origem anterior e o marcador `hangar_handoff` pronto para encadeamento.
pub(crate) fn previous_source_rows_and_marker(
    home: &Path,
    record_id: &str,
) -> io::Result<(Vec<String>, String)> {
    let record = load_record(home, record_id)?
        .ok_or_else(|| invalid("A transferência anterior desapareceu."))?;
    let source = &record["source"];
    if !source.is_object() {
        return Err(invalid("A transferência anterior não possui fonte congelada."));
    }
    let rows = stable_read(Path::new(required(source, "path")?), |reader, length| {
        let (_, offsets, selected) = selected_chain(reader, length, source)?;
        let mut rows = Vec::with_capacity(selected.len());
        let mut cursor = reader.stream_position()?;
        for index in selected {
            let target = offsets[index];
            seek_buffered(reader, &mut cursor, target)?;
            let end = offsets.get(index + 1).copied().unwrap_or(length);
            let mut line = String::new();
            (&mut *reader)
                .take(end - target)
                .read_to_string(&mut line)?;
            cursor += line.len() as u64;
            rows.push(line);
        }
        Ok(rows)
    })?;
    let divider = handoff_divider(&record, record_id);
    let marker = serde_json::json!({
        "type": "system",
        "subtype": "hangar_handoff",
        "uuid": format!("handoff_{record_id}"),
        "parentUuid": null,
        "hangar_handoff": divider.handoff
    });
    Ok((rows, format!("{marker}\n")))
}

/// Apenas as linhas novas do rollout Codex após `boundary.min_offset` e fora de `imported_item_ids`.
pub(crate) fn codex_active_suffix_bytes(
    home: &Path,
    record_id: &str,
    path: &Path,
    codex_home: &Path,
) -> io::Result<Vec<u8>> {
    let record = load_record(home, record_id)?
        .ok_or_else(|| invalid("A transferência anterior desapareceu."))?;
    if !matches_rollout(&record, path, codex_home) {
        return Err(invalid("O rollout ativo não pertence à transferência anterior."));
    }
    check_record(&record, path, codex_home)?;
    let boundary = &record["boundary"];
    let imported = imported_ids(boundary)?;
    stable_read(path, |reader, length| {
        let offset = check_prefix(reader, length, boundary)?;
        let mut active = reader.take(length - offset);
        let mut out = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            if active.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
                break;
            }
            let row = object(&line, "O rollout ativo contém uma linha inválida.")?;
            if [&row["id"], &row["payload"]["id"]]
                .into_iter()
                .filter_map(Value::as_str)
                .any(|id| imported.contains(id))
            {
                continue;
            }
            out.extend_from_slice(&line);
        }
        Ok(out)
    })
}

fn selected_rows(row: &SessionRow, home: &Path) -> io::Result<Option<SelectedRows>> {
    if !matches!(row.provider.as_str(),"codex" | "claude") { return Ok(None); }
    let Some(path) = row.jsonl.as_deref().map(Path::new) else { return Ok(None) };
    let owner = if row.provider == "claude" {home} else {
        row.codex_home.as_deref().map(Path::new).ok_or_else(|| invalid("A conta da conversa está indisponível."))?
    };
    let record = match row.transfer_id.as_deref() {
        Some(id) => Some(load_record(home, id)?.ok_or_else(|| invalid("O registro da transferência desapareceu."))?),
        None if row.provider == "claude" => hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"))
            .for_conversation("claude",&hangar_transcript::location::session_key(&path.to_string_lossy()))
            .map_err(|_|invalid("A transferência está ilegível."))?.map(serde_json::to_value).transpose().map_err(|_|invalid("A transferência está inválida."))?,
        None => indexed_record(home, owner, &hangar_transcript::location::session_key(&path.to_string_lossy()), true)?,
    };
    let Some(record) = record else { return Ok(None) };
    if is_empty_complete(&record) {
        return Ok(None);
    }
    if record["phase"] != "complete" || !record["source"].is_object() || !record["boundary"].is_object() {
        return Err(invalid("A transferência não possui história concluída."));
    }
    // /clear inicia outra conversa; só a thread da transferência herda a origem congelada.
    if !matches_rollout(&record, path, owner) { return Ok(None); }
    check_record(&record, path, owner)?;
    let source = &record["source"];
    let mut rows = stable_read(Path::new(required(source, "path")?), |reader, length| {
        let (_, offsets, selected) = selected_chain(reader, length, source)?;
        let mut rows = Vec::with_capacity(selected.len());
        let mut cursor = reader.stream_position()?;
        for index in selected {
            let target = offsets[index];
            seek_buffered(reader, &mut cursor, target)?;
            let end = offsets.get(index + 1).copied().unwrap_or(length);
            let mut line = String::new();
            (&mut *reader).take(end - target).read_to_string(&mut line)?;
            cursor += line.len() as u64;
            rows.push(line);
        }
        Ok(rows)
    })?;
    let source_len = rows.len();
    let boundary = &record["boundary"];
    let imported = imported_ids(boundary)?;
    rows.extend(stable_read(path, |reader, length| {
        let offset = if row.provider == "claude" { check_claude_prefix(reader,length,boundary)? } else { check_prefix(reader, length, boundary)? };
        let mut active = reader.take(length - offset);
        let mut rows = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            if active.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") { break; }
            let row = object(&line, "O rollout ativo contém uma linha inválida.")?;
            if [&row["id"], &row["payload"]["id"]].into_iter().filter_map(Value::as_str).any(|id| imported.contains(id)) {
                continue;
            }
            rows.push(String::from_utf8(line.clone()).map_err(|_| invalid("O rollout ativo contém uma linha inválida."))?);
        }
        Ok(rows)
    })?);
    Ok(Some(SelectedRows { rows, source_len, transfer_id: required(&record, "id")?.to_owned() }))
}

/// A mesma seleção alimenta os eventos e os campos crus do bastão, sem reler por seção.
pub(crate) struct BatonWindow {
    pub rows: Vec<String>,
    pub events: Vec<ChatEvent>,
    pub since: Option<f64>,
}

/// O teto de `_plano_citado` do Python: o plano citado e a janela de eventos cabem nele.
const BATON_TAIL: u64 = 8 * 1024 * 1024;

pub(crate) struct BatonReadError {
    pub verification: bool,
    pub cause: io::Error,
}

pub(crate) fn baton_window(row: &SessionRow, home: &Path, claude: &Path) -> Result<BatonWindow, BatonReadError> {
    let info = crate::list::info::info_of(row, claude);
    let mut verification = false;
    with_stable_queue(&info, || {
        verification = false;
        let selected = if row.provider == "codex" && row.codex_home.is_none() && row.transfer_id.is_none() {None} else {
            selected_rows(row, home).map_err(|cause| { verification = true; cause })?
        };
        let transferred = selected.is_some();
        let (rows, source_len, id, base) = match selected {
            Some(selected) => (selected.rows, selected.source_len, selected.transfer_id, 0),
            None => {
                let Some(path) = row.jsonl.as_deref() else { return Ok(BatonWindow { rows:Vec::new(), events:Vec::new(), since:None }); };
                let (rows, base) = match stable_read(Path::new(path), |reader, length| {
                    // Só o fim: o bastão quer a janela recente e o último plano citado, como o Python.
                    // ponytail: teto fixo; 600 eventos além dele ficam de fora, crescer a janela se aparecer.
                    // Um byte antes do corte: se ele já fecha uma linha, a seguinte entra inteira.
                    let mut base = length.saturating_sub(BATON_TAIL + 1);
                    reader.seek(SeekFrom::Start(base))?;
                    let mut raw = Vec::new();
                    reader.by_ref().take(length - base).read_to_end(&mut raw)?;
                    if base > 0 {
                        match raw.iter().position(|b| *b == b'\n') {
                            Some(end) if end + 1 < raw.len() => { raw.drain(..=end); base += end as u64 + 1; }
                            // A última linha sozinha passa da janela: lê o arquivo todo em vez de nada.
                            _ => {
                                reader.seek(SeekFrom::Start(0))?;
                                raw.clear();
                                reader.take(length).read_to_end(&mut raw)?;
                                base = 0;
                            }
                        }
                    }
                    Ok((String::from_utf8_lossy(&raw).split_inclusive('\n').map(str::to_owned).collect::<Vec<_>>(), base))
                }) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (Vec::new(), 0),
                    other => other?,
                };
                (rows, 0, String::new(), base)
            }
        };
        let provider = Provider::parse(&row.provider).filter(|provider| *provider != Provider::Orq).unwrap_or(Provider::Claude);
        let mut parser = LineParser::new(provider);
        // O despacho de script anterior à cauda é procurado no próprio arquivo.
        if !transferred && let Some(path) = row.jsonl.as_deref() {
            parser = parser.with_path(Path::new(path));
        }
        let mut repl = hangar_transcript::ReplLinks::default();
        let (mut parsed, mut position, mut previous, mut start, mut seen) = (Vec::new(), base, 0., 0., HashSet::new());
        for (index, raw) in rows.iter().enumerate() {
            let offset = position;
            position += raw.len() as u64;
            let Some(value) = pyjson::loads_lossless(raw).filter(Value::is_object) else { continue; };
            let clock = super::timestamp(&value);
            if clock > 0. { previous = clock; if start == 0. { start = clock; } }
            let source = transferred && index < source_len;
            let mut events = if source {
                let mut events = hangar_transcript::parse_claude_object(value.as_object().unwrap());
                repl.apply(&mut events, None, 0);
                events
            } else { parser.feed(raw.as_bytes(), offset) };
            events.retain(|event| !(event.id.starts_with("held:") || event.id.starts_with("delivery:")) || seen.insert(event.id.clone()));
            if transferred && (source || row.provider != "claude") { for event in &mut events { prefix_event(event, &id, if source {"claude"} else {row.provider.as_str()}); } }
            for event in events { parsed.push((event.ts.filter(|t| *t != 0.).unwrap_or(previous), event.offset.unwrap_or(offset), event)); }
        }
        for event in parser.flush() { parsed.push((event.ts.unwrap_or(previous), event.offset.unwrap_or(position), event)); }
        // `merged_history(limit=600)` conserva a janela inteira, não só seiscentos eventos.
        let mut span = hangar_transcript::TAIL_WINDOW;
        let offset = if transferred { 0 } else { loop {
            let lower = position.saturating_sub(span);
            let mut cursor = base;
            let offset = if lower == 0 {0} else { rows.iter().find_map(|raw| { let old=cursor; cursor+=raw.len() as u64; (old>=lower).then_some(old) }).unwrap_or(position) };
            if offset == 0 || parsed.iter().filter(|(_,pos,_)| *pos >= offset).count() >= 600 { break offset; }
            span = span.saturating_mul(4);
        }};
        let mut items = Vec::new(); let mut committed = HashMap::new();
        for (ts,pos,event) in parsed.into_iter().filter(|(_,pos,_)| *pos >= offset) {
            super::absorb(vec![event], ts, pos, &mut items, &mut committed);
        }
        super::merge_queue(&info, &mut items, &committed, previous, start)?;
        items.sort_by(|a,b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if transferred { retain_latest(&mut items, 600); }
        Ok(BatonWindow { rows, events:items.into_iter().map(|(_,_,event)|event).collect(), since:(start>0.).then_some(start) })
    }).map_err(|cause| BatonReadError {verification,cause})
}

/// Associação da sessão ao histórico importado, resolvida uma vez por lote de leitura.
#[derive(Clone)]
pub(crate) struct LiveContext {
    home: std::path::PathBuf,
    name: String,
    lifecycle_id: Option<String>,
    /// Arquivo, identidade, tamanho visto, geração das transferências na leitura e o filtro achado (ou a ausência).
    cache: Arc<Mutex<Option<(PathBuf, (u64, u64), u64, u64, Option<Arc<LiveFilter>>)>>>,
}

pub(crate) struct LiveFilter { provider:String, id:String, offset:u64, imported:HashSet<String>, divider:ChatEvent, strip_inline:bool }
impl LiveContext {
    pub(crate) fn new(home: PathBuf, name: String) -> Self {
        Self { home, name, lifecycle_id: None, cache: Default::default() }
    }
    pub(crate) fn with_lifecycle(mut self, lifecycle_id: Option<String>) -> Self {
        self.lifecycle_id = lifecycle_id;
        self
    }
    /// Resolvido uma vez por arquivo de rollout: o registro concluído e o prefixo importado não mudam
    /// enquanto o arquivo só cresce. Arquivo substituído ou encolhido refaz. A ausência vale até a próxima
    /// gravação de transferência deste processo: a troca termina gravando o registro concluído.
    pub(crate) fn filter(&self,path:&Path)->io::Result<Option<Arc<LiveFilter>>> {
        let meta=std::fs::metadata(path)?;
        let file=file_id(&meta);
        let len=meta.len();
        let generation=hangar_conversation_transfer::Store::generation();
        {
            let mut cache=self.cache.lock().unwrap_or_else(|e|e.into_inner());
            if let Some(file)=file && let Some((cached,id,seen,at,filter))=&mut *cache
                && cached==path && *id==file && len>=*seen && (filter.is_some() || *at==generation) {*seen=len;return Ok(filter.clone());}
        }
        let filter=self.resolve(path)?.map(Arc::new);
        if let Some(file)=file {*self.cache.lock().unwrap_or_else(|e|e.into_inner())=Some((path.to_owned(),file,len,generation,filter.clone()));}
        Ok(filter)
    }
    fn resolve(&self,path:&Path)->io::Result<Option<LiveFilter>> {
        if let Some(filter) = self.resolve_transfer(path)? { return Ok(Some(filter)); }
        // A sessão que chegou de outra máquina só tem o envelope do primeiro turno a tirar, em qualquer provedor.
        let Some(record) = latest_machine_move(&self.home, &self.name)? else { return Ok(None) };
        // Outra vida com o mesmo nome (a que voltou ou uma nova) não é a sessão que chegou.
        if self.lifecycle_id.is_some() && !inline_life_matches(&record["destination_meta"], self.lifecycle_id.as_deref()) { return Ok(None); }
        let id = required(&record, "id")?;
        Ok(Some(LiveFilter {
            provider: record["destination_meta"]["provider"].as_str().unwrap_or_default().into(),
            id: id.into(),
            offset: 0,
            imported: HashSet::new(),
            divider: handoff_divider(&record, id),
            strip_inline: true,
        }))
    }
    fn resolve_transfer(&self,path:&Path)->io::Result<Option<LiveFilter>> {
        let store = hangar_conversation_transfer::Store::new(self.home.join(".hangar/conversation-transfers"));
        let conversation = hangar_transcript::location::session_key(&path.to_string_lossy());
        if let Some(record) = store.for_conversation("claude",&conversation).map_err(|_|invalid("A transferência está ilegível."))?
            && record.source.is_some()
        {
            let record = serde_json::to_value(record).map_err(|_|invalid("A transferência está inválida."))?;
            let offset = stable_read(path,|reader,length|check_claude_prefix(reader,length,&record["boundary"]))?;
            let id = required(&record,"id")?;
            return Ok(Some(LiveFilter {provider:"claude".into(),id:id.into(),offset,imported:HashSet::new(),divider:handoff_divider(&record,id),strip_inline:false}));
        }
        for provider in ["antigravity", "kimi", "opencode"] {
            if let Some(record) = store.for_conversation(provider, &conversation).map_err(|_| invalid("A transferência está ilegível."))?
                && record.source.is_some()
                && matches!(record.phase, hangar_conversation_transfer::TransferPhase::Imported | hangar_conversation_transfer::TransferPhase::Publishing | hangar_conversation_transfer::TransferPhase::Complete)
            {
                let record = serde_json::to_value(record).map_err(|_| invalid("A transferência está inválida."))?;
                let id = required(&record, "id")?;
                return Ok(Some(LiveFilter {
                    provider: provider.into(),
                    id: id.into(),
                    offset: 0,
                    imported: HashSet::new(),
                    divider: handoff_divider(&record, id),
                    strip_inline: true,
                }));
            }
        }
        let inferred_inline = match path.file_name().and_then(|n| n.to_str()) {
            Some("transcript_full.jsonl") => Some("antigravity"),
            Some("wire.jsonl") => Some("kimi"),
            _ => None,
        };
        if let Some(provider) = inferred_inline
            && let Some(record) = latest_inline_for_session(
                &self.home,
                &self.name,
                provider,
                &conversation,
                self.lifecycle_id.as_deref(),
                Some(path),
            )?
        {
            let id = required(&record, "id")?;
            return Ok(Some(LiveFilter {
                provider: provider.into(),
                id: id.into(),
                offset: 0,
                imported: HashSet::new(),
                divider: handoff_divider(&record, id),
                strip_inline: true,
            }));
        }
        let sidecar=crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(&self.home),&self.name);
        let Some(meta)=crate::runtime::codex_sidecar::read(&sidecar)? else {return Ok(None)};
        let owner=meta.get("codex_home").and_then(Value::as_str).map(Path::new);
        let record=match meta.get("transfer_id").and_then(Value::as_str).filter(|s|!s.is_empty()) {
            Some(id)=>Some(load_record(&self.home,id)?.ok_or_else(||invalid("O registro da transferência desapareceu."))?),
            // Sessão que nunca foi transferida não perde a cauda por um índice ilegível.
            None=>match owner {
                Some(owner)=>indexed_record(&self.home,owner,&hangar_transcript::location::session_key(&path.to_string_lossy()),false).unwrap_or_else(|error| {
                    tracing::warn!(session=%self.name,kind=?error.kind(),code="transfer_index_unreadable","índice de transferência ilegível; cauda sem filtro");
                    None
                }),
                None=>None,
            },
        };
        let Some(record)=record else {return Ok(None)};
        if is_empty_published(&record) {return Ok(None);}
        let owner=owner.ok_or_else(||invalid("A conta da conversa transferida está indisponível."))?;
        // Uma conversa nova por /clear não herda a associação antiga conservada no sidecar.
        if !matches_rollout(&record,path,owner) {return Ok(None)};
        check_record(&record,path,owner)?;
        let offset=stable_read(path,|reader,length|check_prefix(reader,length,&record["boundary"]))?;
        let id=required(&record,"id")?;
        Ok(Some(LiveFilter {provider:"codex".into(),id:id.into(),offset,imported:imported_ids(&record["boundary"])?.into_iter().map(str::to_owned).collect(),divider:handoff_divider(&record,id),strip_inline:false}))
    }
}
#[cfg(unix)]
fn file_id(meta:&std::fs::Metadata)->Option<(u64,u64)> {use std::os::unix::fs::MetadataExt;Some((meta.dev(),meta.ino()))}
// A data de criação não identifica o arquivo: o Windows a herda no arquivo que substitui outro pelo mesmo nome.
#[cfg(not(unix))]
fn file_id(_meta:&std::fs::Metadata)->Option<(u64,u64)> {None}
impl LiveFilter {
    pub(crate) fn includes(&self,line:&[u8],offset:u64)->io::Result<bool> {
        if self.strip_inline { return Ok(true); }
        if offset<self.offset {return Ok(false)};
        let row=object(line,"O rollout ativo contém uma linha inválida.")?;
        Ok(![&row["id"],&row["payload"]["id"]].into_iter().filter_map(Value::as_str).any(|id|self.imported.contains(id)))
    }
    pub(crate) fn decorate(&self,event:&mut ChatEvent) {
        if self.strip_inline {
            strip_inline_event(event);
            return;
        }
        if self.provider != "claude" {prefix_event(event,&self.id,&self.provider);}
    }
}

/// `verify_boundary`: o rollout ainda tem o prefixo importado e a thread da transferência.
pub(crate) fn verify_boundary(record: &Value, path: &Path, owner_home: &Path) -> io::Result<()> {
    check_record(record, path, owner_home)?;
    stable_read(path, |reader, length| if record["destination_meta"]["provider"] == "claude" {check_claude_prefix(reader,length,&record["boundary"]).map(|_|())} else {check_prefix(reader, length, &record["boundary"]).map(|_| ())})
}

/// Janela limitada para os metadados do Arquivo e a primeira passada do índice.
pub(crate) fn archived_claude_tail(record:&Value,path:&Path,home:&Path,limit:usize) -> io::Result<Vec<ChatEvent>> {
    let row: SessionRow = serde_json::from_value(serde_json::json!({"name":required(record,"name")?,"provider":"claude","jsonl":path,"transfer_id":required(record,"id")?}))
        .map_err(|_| invalid("A sessão transferida está inválida."))?;
    let mut info = crate::list::info::info_of(&row,home);
    info.history = serde_json::json!({});
    read_claude_transfer(&row,home,&info,limit)?.ok_or_else(||invalid("A conversa transferida está indisponível."))
}

/// `composed_history(..., include_queue=False)` do Arquivo: a origem congelada e só os turnos novos.
pub(crate) fn archived_history(record: &Value, path: &Path, owner_home: &Path) -> io::Result<Vec<ChatEvent>> {
    if record["destination_meta"]["provider"] == "claude" {return archived_claude_tail(record,path,owner_home,usize::MAX); }

    check_record(record, path, owner_home)?;
    let id = required(record, "id")?;
    let (mut old, previous, _) = source_events(&record["source"], id, usize::MAX)?;
    let (items, _, _) = active_events(path, &record["boundary"], id, previous, usize::MAX, &HashSet::new())?;
    old.extend(items.into_iter().map(|(_, _, event)| event));
    Ok(old)
}

/// `historical_image`: a `index`-ésima imagem base64 da mensagem da origem congelada que o id aponta.
pub(crate) fn historical_image(record: &Value, event_id: &str, index: i64) -> io::Result<Option<(Vec<u8>, String)>> {
    let id = required(record, "id")?;
    let Some(rest) = event_id.strip_prefix(&format!("transfer:{id}:")) else { return Ok(None) };
    let Some((provider, uuid)) = rest.split_once(':') else { return Ok(None) };
    if !agent_name(provider) && provider != "origin" {
        return Ok(None);
    }
    if is_empty_complete(&record) {
        return Ok(None);
    }
    let source = &record["source"];
    let row = stable_read(Path::new(required(source, "path")?), |reader, length| {
        let (metadata, offsets, selected) = selected_chain(reader, length, source)?;
        let Some(&index) = selected.iter().find(|i| metadata[**i]["uuid"] == uuid) else { return Ok(None) };
        reader.seek(SeekFrom::Start(offsets[index]))?;
        let end = offsets.get(index + 1).copied().unwrap_or(length);
        let mut line = Vec::new();
        (&mut *reader).take(end - offsets[index]).read_until(b'\n', &mut line)?;
        object(&line, "O snapshot possui uma linha inválida.").map(Some)
    })?;
    let Some(row) = row else { return Ok(None) };
    let images: Vec<&Value> = row["message"]["content"].as_array().into_iter().flatten()
        .filter(|block| block["type"] == "image").collect();
    let Some(image) = usize::try_from(index).ok().and_then(|i| images.get(i)) else { return Ok(None) };
    let source = &image["source"];
    let Some(data) = source["data"].as_str().filter(|_| source["type"] == "base64") else { return Ok(None) };
    let Ok(raw) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data) else { return Ok(None) };
    Ok(Some((raw, hangar_transcript::images::served_media(source["media_type"].as_str()).to_owned())))
}

#[cfg(test)]
#[path = "transfer_history_tests.rs"]
mod tests;

#[cfg(test)]
mod citation_index_contract {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_indexed_record_is_strict_only_for_citation_authorization() {
        let dir=tempfile::tempdir().unwrap(); let home=dir.path(); let owner=home.join("codex"); std::fs::create_dir(&owner).unwrap();
        let thread="019f99de-9572-7221-89c0-80c62f883d44";
        let key=format!("[{}, {}]",json!(hangar_core::account_env::resolve_account_path(&owner)),json!(thread));
        let indexes=home.join(".hangar/conversation-transfers/indexes"); std::fs::create_dir_all(&indexes).unwrap();
        std::fs::write(indexes.join(format!("thread-{}.json",hex_digest(ring::digest::digest(&ring::digest::SHA256,key.as_bytes())))),json!(["a563a017-af37-42e8-a8e5-2bd837584f8e"]).to_string()).unwrap();
        assert!(archive_record(home,&owner,thread).unwrap().is_none(),"Arquivo mantém a seleção anterior que pula ausência");
        let row:SessionRow=serde_json::from_value(json!({"name":"resumed","provider":"codex","codex_home":owner,
            "jsonl":home.join(format!("rollout-fixture-{thread}.jsonl"))})).unwrap();
        assert_eq!(citation_rows(&row,home).unwrap_err().kind(),io::ErrorKind::InvalidData);
    }

    #[test]
    fn unreadable_index_leaves_a_never_transferred_tail_unfiltered() {
        let dir=tempfile::tempdir().unwrap(); let home=dir.path(); let owner=home.join("codex"); std::fs::create_dir(&owner).unwrap();
        let thread="019f99de-9572-7221-89c0-80c62f883d44";
        let path=owner.join(format!("rollout-fixture-{thread}.jsonl")); std::fs::write(&path,b"{}\n").unwrap();
        assert_eq!(hangar_transcript::location::session_key(&path.to_string_lossy()),thread);
        let key=format!("[{}, {}]",json!(hangar_core::account_env::resolve_account_path(&owner)),json!(thread));
        let indexes=home.join(".hangar/conversation-transfers/indexes"); std::fs::create_dir_all(&indexes).unwrap();
        std::fs::write(indexes.join(format!("thread-{}.json",hex_digest(ring::digest::digest(&ring::digest::SHA256,key.as_bytes())))),b"{").unwrap();
        assert!(indexed_record(home,&owner,thread,false).is_err());
        crate::runtime::codex_sidecar::put(&crate::runtime::codex_sidecar::dir(home),"session",json!({"name":"session","codex_home":owner}).as_object().unwrap()).unwrap();
        assert!(LiveContext::new(home.into(),"session".into()).filter(&path).unwrap().is_none());
    }
}
