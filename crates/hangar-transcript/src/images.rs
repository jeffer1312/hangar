//! A imagem colada na conversa, guardada em base64 no transcript.
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

/// `base64.b64decode` sem `validate`: ignora o que não é do alfabeto; `=` só vale depois do último
/// caractere de dado, e falta de preenchimento é erro.
pub fn py_b64decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let mut data = Vec::with_capacity(text.len());
    let mut pads = 0;
    for b in text.bytes() {
        if b == b'=' {
            pads += 1;
        } else if b.is_ascii_alphanumeric() || b == b'+' || b == b'/' {
            data.push(b);
            pads = 0;
        }
    }
    let ok = match data.len() % 4 {
        0 => true,
        2 => pads >= 2,
        3 => pads >= 1,
        _ => false,
    };
    ok.then(|| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&data).ok()).flatten()
}

/// Só imagem raster passa: SVG executa script e o resto não é imagem.
pub fn served_media(media: Option<&str>) -> &'static str {
    match media.map(str::to_ascii_lowercase).as_deref() {
        None => "image/png",
        Some("image/png") => "image/png",
        Some("image/jpeg") => "image/jpeg",
        Some("image/gif") => "image/gif",
        Some("image/webp") => "image/webp",
        Some(_) => "application/octet-stream",
    }
}

/// A `idx`-ésima imagem base64 de topo da mensagem `uuid`: a primeira linha com esse uuid decide.
pub fn find_image(jsonl: &Path, uuid: &str, idx: i64) -> std::io::Result<Option<(Vec<u8>, &'static str)>> {
    let file = match std::fs::File::open(jsonl) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let needle = memchr::memmem::Finder::new(uuid.as_bytes());
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        // Só a linha que contém o uuid vira JSON: decodificar todas custava segundos por imagem.
        if needle.find(&line).is_none() {
            continue;
        }
        let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&String::from_utf8_lossy(&line)) else { continue };
        if obj.get("uuid").and_then(Value::as_str) != Some(uuid) {
            continue;
        }
        let Some(content) = obj.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else {
            return Ok(None);
        };
        let images: Vec<&Value> = content.iter().filter(|it| it.get("type").and_then(Value::as_str) == Some("image")).collect();
        let Some(image) = usize::try_from(idx).ok().and_then(|i| images.get(i)) else { return Ok(None) };
        let source = image.get("source");
        let Some(data) = source.and_then(|s| s.get("data")).and_then(Value::as_str) else { return Ok(None) };
        let media = served_media(source.and_then(|s| s.get("media_type")).and_then(Value::as_str));
        return Ok(py_b64decode(data).map(|raw| (raw, media)));
    }
}
