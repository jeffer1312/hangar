//! O chip de cache do provedor (só em motor): taxa de acerto do último turno e o intervalo que o
//! antecedeu. Fato consumado, nunca contagem regressiva: a barra não redesenha com a sessão parada.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use crate::context::Context;
use crate::js;

/// Só a cauda: transcript de sessão longa é enorme.
const TAIL_BYTES: u64 = 262_144;

struct Turn {
    id: Option<Value>,
    at: f64,
    read: f64,
    fresh: f64,
}

/// ` ♻NN% ⏳gap` colorido, ou vazio sem turno medido.
pub(crate) fn cache_chip(ctx: &Context, path: &Path) -> String {
    let Some(tail) = read_tail(path) else { return String::new() };
    let text = String::from_utf8_lossy(&tail);
    let mut turns: Vec<Turn> = Vec::with_capacity(2);
    for line in text.split('\n').rev() {
        if turns.len() >= 2 {
            break;
        }
        if !line.starts_with('{') {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
        let message = entry.get("message");
        let Some(usage) = message.and_then(|m| m.get("usage")).filter(|u| js::truthy(u)) else { continue };
        let tokens = |key: &str| usage.get(key).filter(|v| js::truthy(v));
        // Turno sintético (hook barrou a continuação) tem usage zerado e id próprio: entraria como
        // turno de verdade e encurtaria o intervalo medido.
        if tokens("cache_read_input_tokens").or(tokens("input_tokens")).or(tokens("cache_creation_input_tokens")).is_none() {
            continue;
        }
        let id = message.and_then(|m| m.get("id")).filter(|v| js::truthy(v)).or_else(|| entry.get("uuid")).cloned();
        // O transcript repete o mesmo turno 2-4 vezes.
        if turns.iter().any(|turn| turn.id == id) {
            continue;
        }
        let amount = |key: &str| tokens(key).map_or(0.0, |v| js::number(Some(v)));
        turns.push(Turn {
            id,
            at: js::date_parse(ctx, entry.get("timestamp")),
            read: amount("cache_read_input_tokens"),
            fresh: amount("input_tokens") + amount("cache_creation_input_tokens"),
        });
    }
    let Some(last) = turns.first() else { return String::new() };
    if !(last.read + last.fresh > 0.0) {
        return String::new();
    }
    let pct = js::round(last.read / (last.read + last.fresh) * 100.0);
    // Verde: pagou 10%. Vermelho: re-prefill, o contexto inteiro cobrado como input novo.
    let color = if pct >= 80.0 { "\x1b[32m" } else if pct >= 40.0 { "\x1b[33m" } else { "\x1b[91m" };
    let mut chip = format!(" {color}♻{}%", js::number_text(pct));
    let gap = match turns.get(1) {
        Some(before) if last.at.is_finite() && before.at.is_finite() => js::round((last.at - before.at) / 60_000.0),
        _ => 0.0,
    };
    if gap >= 5.0 {
        chip.push_str(" ⏳");
        chip.push_str(&hours_minutes(gap));
    }
    chip.push_str("\x1b[0m");
    chip
}

/// `1h5m`, `2h`, `12m`.
pub(crate) fn hours_minutes(minutes: f64) -> String {
    if minutes >= 60.0 {
        let rest = minutes % 60.0;
        let rest = if rest != 0.0 && !rest.is_nan() { format!("{}m", js::number_text(rest)) } else { String::new() };
        format!("{}h{rest}", js::number_text((minutes / 60.0).floor()))
    } else {
        format!("{}m", js::number_text(minutes))
    }
}

fn read_tail(path: &Path) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let len = size.min(TAIL_BYTES);
    file.seek(SeekFrom::Start(size - len)).ok()?;
    let mut tail = Vec::with_capacity(usize::try_from(len).ok()?);
    file.take(len).read_to_end(&mut tail).ok()?;
    Some(tail)
}
