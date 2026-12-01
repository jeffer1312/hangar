//! A semântica do JavaScript que a linha antiga tinha (`||`, `Number()`, `Math.round`, `toFixed`,
//! `Date.parse`): a barra tem que sair igual, byte a byte, para os leitores dos marcadores.
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::Value;

use crate::context::Context;

/// O campo no caminho, com `null` valendo ausente (o `?.` seguido de `?? null`).
pub(crate) fn field<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut at = value;
    for key in path {
        at = at.get(key)?;
    }
    (!at.is_null()).then_some(at)
}

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Number(x)`; ausente é `NaN`.
pub(crate) fn number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(flag)) => f64::from(u8::from(*flag)),
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(text)) => string_number(text),
        Some(Value::Array(items)) => match items.as_slice() {
            [] => 0.0,
            [one] => number(Some(one)),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

fn string_number(text: &str) -> f64 {
    let text = text.trim();
    match text {
        "" => 0.0,
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) => text.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// `String(x)`, para o que a linha antiga concatenava.
pub(crate) fn string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number_text(number.as_f64().unwrap_or(f64::NAN)),
        Value::String(text) => text.clone(),
        Value::Array(items) => join(items, ","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// `Array.prototype.join`: `null` vira texto vazio.
pub(crate) fn join(items: &[Value], separator: &str) -> String {
    let parts: Vec<String> = items.iter().map(|item| if item.is_null() { String::new() } else { string(item) }).collect();
    parts.join(separator)
}

/// `Number.prototype.toString()` na faixa que a barra usa.
pub(crate) fn number_text(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

/// `Math.round`: o meio vai para cima, também no negativo.
pub(crate) fn round(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let floor = value.floor();
    if value - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.max(0, x)`: `NaN` continua `NaN`.
pub(crate) fn max0(value: f64) -> f64 {
    if value.is_nan() { value } else { value.max(0.0) }
}

/// `Number.prototype.toFixed`: decide pelo valor exato do double e, no empate, o maior.
pub(crate) fn to_fixed(value: f64, digits: usize) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.abs() >= 1e21 {
        return number_text(value);
    }
    let negative = value < 0.0;
    // 1100 casas cobrem a expansão decimal inteira de qualquer double: a casa seguinte é exata.
    let exact = format!("{:.1100}", value.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = whole.bytes().chain(fraction.bytes().take(digits)).collect();
    if fraction.as_bytes().get(digits).is_some_and(|next| *next >= b'5') {
        let mut at = kept.len();
        loop {
            if at == 0 {
                kept.insert(0, b'1');
                break;
            }
            at -= 1;
            if kept[at] == b'9' {
                kept[at] = b'0';
            } else {
                kept[at] += 1;
                break;
            }
        }
    }
    let split = kept.len() - digits;
    let mut out = String::with_capacity(kept.len() + 2);
    if negative {
        out.push('-');
    }
    out.push_str(std::str::from_utf8(&kept[..split]).unwrap_or("0"));
    if digits > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&kept[split..]).unwrap_or(""));
    }
    out
}

/// `Date.parse` nos formatos ISO que os transcripts e os provedores mandam; data e hora sem fuso é
/// hora local, só data é UTC. Fora disso, `NaN`.
pub(crate) fn date_parse(ctx: &Context, value: Option<&Value>) -> f64 {
    let Some(Value::String(text)) = value else { return f64::NAN };
    let text = text.trim();
    if let Ok(moment) = DateTime::parse_from_rfc3339(text) {
        return moment.timestamp_millis() as f64;
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
            return ctx.local_to_epoch_ms(naive).unwrap_or(f64::NAN);
        }
    }
    if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return day.and_hms_opt(0, 0, 0).map_or(f64::NAN, |naive| naive.and_utc().timestamp_millis() as f64);
    }
    f64::NAN
}
