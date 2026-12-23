//! Arquivos da prévia e gancho do transcript integrados pelo servidor.
use std::collections::HashMap;
use std::path::PathBuf;

use hangar_api::chat::ChatEvent;

use crate::list::facts_files::{FileKey, RACY_WINDOW, file_key};

pub use hangar_terminal_monitor::preview::{FAST, HookFile, MAX_AGE, SUBDIR, Slot, committed_changed, crop, from_pane, hook_text, is_committed, norm, parse_hook, tick};

/// Arquivos do hook relidos só quando a versão (mtime, tamanho) muda.
#[derive(Default)]
pub struct HookFiles {
    cache: HashMap<PathBuf, (FileKey, Option<HookFile>)>,
    #[cfg(test)]
    reads: usize,
}

impl HookFiles {
    /// `<pasta>/.hangar-preview/<stem>.json` de cada pasta de config, na ordem; E/S bloqueante.
    pub fn read(&mut self, dirs: &[PathBuf], stem: &str) -> Vec<HookFile> {
        let mut previous = std::mem::take(&mut self.cache);
        let mut out = Vec::new();
        for dir in dirs {
            let path = dir.join(SUBDIR).join(format!("{stem}.json"));
            // Ausente é o caso normal: sessão sem o hook.
            let meta = match std::fs::metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    read_failed(stem, &e);
                    continue;
                }
            };
            let Some(key) = file_key(&meta) else { continue };
            let settled = key.0.elapsed().is_ok_and(|age| age > RACY_WINDOW);
            let parsed = match previous.remove(&path) {
                Some((k, parsed)) if k == key && settled => parsed,
                _ => {
                    #[cfg(test)]
                    { self.reads += 1; }
                    match std::fs::read(&path) {
                        Ok(raw) => parse_hook(&raw),
                        // Erro de E/S não entra no cache: a versão igual não pode prendê-lo.
                        Err(e) => {
                            read_failed(stem, &e);
                            continue;
                        }
                    }
                }
            };
            out.extend(parsed.clone());
            self.cache.insert(path, (key, parsed));
        }
        out
    }
}

fn read_failed(stem: &str, e: &std::io::Error) {
    if e.kind() != std::io::ErrorKind::NotFound && crate::warn_limit::allow(Some(stem), "preview_hook_read") {
        tracing::warn!(stem, code = "preview_hook_read", kind = ?e.kind(), "prévia: arquivo do hook ilegível");
    }
}

/// Gancho do leitor do transcript: a resposta que um quadro `message` acabou de gravar.
pub fn committed_from_frame(frame: &[u8]) -> Option<String> {
    // Barato antes do serde: o leitor manda todo quadro, inclusive resultado de ferramenta grande.
    if [&b"\"assistant_msg\""[..], b"\"progress_update\""].iter().all(|mark| memchr::memmem::find(frame, mark).is_none()) {
        return None;
    }
    let frame = std::str::from_utf8(frame).ok()?;
    let mut event = None;
    let mut data = Vec::new();
    for line in frame.split("\r\n") {
        if let Some(e) = line.strip_prefix("event: ") {
            event = Some(e);
        } else if let Some(d) = line.strip_prefix("data: ") {
            data.push(d);
        }
    }
    if event != Some("message") {
        return None;
    }
    let ev: ChatEvent = match serde_json::from_str(&data.join("\n")) {
        Ok(ev) => ev,
        Err(e) => {
            // Sem isto a supressão pararia calada e a resposta gravada voltaria como prévia.
            if crate::warn_limit::allow(None, "preview_committed_parse") {
                tracing::warn!(code = "preview_committed_parse", category = ?e.classify(), "prévia: quadro do transcript ilegível");
            }
            return None;
        }
    };
    committed_from_event(ev)
}

/// A resposta que o evento grava, normalizada como a prévia compara.
pub fn committed_from_event(ev: ChatEvent) -> Option<String> {
    (ev.is_agent_speech() && !crate::transcript::is_cli_note(&ev.id)).then_some(ev.text).flatten().filter(|t| !t.is_empty()).map(|t| norm(&t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hook_files_reread_only_on_new_version() {
        let dir = std::env::temp_dir().join(format!("hangar-preview-{}", std::process::id()));
        let file = dir.join(SUBDIR).join("sid.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"text": "um", "ts": 1}"#).unwrap();
        let old = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        let mut files = HookFiles::default();
        let dirs = [dir.clone(), dir.join("sem-arquivo")];
        assert_eq!(files.read(&dirs, "sid"), [HookFile { text: "um".into(), ts: Some(1.0) }]);
        assert_eq!(files.reads, 1);
        assert_eq!(files.read(&dirs, "sid").len(), 1);
        assert_eq!(files.reads, 1, "versão igual e velha: sem reler");
        std::fs::write(&file, r#"{"text": "dois", "ts": 2}"#).unwrap();
        assert_eq!(files.read(&dirs, "sid")[0].text, "dois");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn committed_frames_skip_user_messages_and_cli_notes() {
        let frame = tail_frame("assistant_msg", "**Pronto**, terminei.");
        assert_eq!(committed_from_frame(&frame).as_deref(), Some("Pronto, terminei."));
        assert_eq!(committed_from_frame(&tail_frame("user_msg", "oi")), None);
        assert_eq!(committed_from_frame(&tail_frame("thinking", "raciocínio")), None);
        let update = crate::tail::sse_frame("message", &serde_json::json!({"kind": "thinking", "id": "u", "text": "Publicado.",
            "progress_update": true}).to_string(), Some("k:3"));
        assert_eq!(committed_from_frame(&update).as_deref(), Some("Publicado."));
        // O aviso da CLI sai depois da resposta, no mesmo formato: não pode tomar o lugar dela.
        let note = crate::tail::sse_frame("message", &serde_json::json!({"kind": "assistant_msg", "id": "retry-ok:u1",
            "text": "⚙️ A API voltou na 3ª tentativa"}).to_string(), Some("k:2"));
        assert_eq!(committed_from_frame(&note), None);
    }

    fn tail_frame(kind: &str, text: &str) -> bytes::Bytes {
        let data = serde_json::json!({"kind": kind, "id": "x", "text": text}).to_string();
        crate::tail::sse_frame("message", &data, Some("k:1"))
    }
}
