//! JSON e texto do cofre com as regras do Python: inteiros largos, não finitos e surrogates.
use crate::pycompat::{py, pyjson};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;
fn repr_string(text: &str, marker: &str) -> String {
    static PRINTABLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}\p{P}\p{S} ]$").unwrap());
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    let mut at = 0;
    let prefix = format!("{marker}surrogate:");
    while at < text.len() {
        if text[at..].starts_with(&prefix) {
            let end = at + prefix.len() + 5;
            out.push_str(&format!("\\u{}", &text[at + prefix.len()..end - 1]));
            at = end;
            continue;
        }
        let ch = text[at..].chars().next().unwrap();
        at += ch.len_utf8();
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c)
            }
            c if !PRINTABLE.is_match(c.encode_utf8(&mut [0; 4])) => {
                let n = c as u32;
                out.push_str(&if n < 0x100 {
                    format!("\\x{n:02x}")
                } else if n < 0x10000 {
                    format!("\\u{n:04x}")
                } else {
                    format!("\\U{n:08x}")
                });
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}
fn py_repr(v: &Value, marker: &str) -> String {
    enum Part<'a> {
        Value(&'a Value),
        Key(&'a str),
        Text(&'static str),
    }
    let mut output = String::new();
    let mut pending = vec![Part::Value(v)];
    while let Some(part) = pending.pop() {
        let value = match part {
            Part::Text(text) => { output.push_str(text); continue; }
            Part::Key(key) => { output.push_str(&repr_string(key, marker)); continue; }
            Part::Value(value) => value,
        };
        match value {
            Value::Array(items) => {
                output.push('[');
                pending.push(Part::Text("]"));
                for (index, item) in items.iter().enumerate().rev() {
                    pending.push(Part::Value(item));
                    if index > 0 { pending.push(Part::Text(", ")); }
                }
            }
            Value::Object(items) => {
                output.push('{');
                pending.push(Part::Text("}"));
                for (index, (key, item)) in items.iter().enumerate().rev() {
                    pending.push(Part::Value(item));
                    pending.push(Part::Text(": "));
                    pending.push(Part::Key(key));
                    if index > 0 { pending.push(Part::Text(", ")); }
                }
            }
            scalar => output.push_str(&match scalar {
        Value::String(text)
            if ["NaN", "Infinity", "-Infinity"]
                .iter()
                .any(|token| text == &format!("{marker}{token}")) =>
        {
            text[marker.len()..]
                .to_lowercase()
                .replace("infinity", "inf")
        }
        Value::String(text) if integer_text(text, marker).is_some() => {
            integer_text(text, marker).unwrap().to_owned()
        }
        Value::String(text) => repr_string(text, marker),
        Value::Number(n) if !n.to_string().contains(['.', 'e', 'E']) => n.to_string(),
        Value::Number(n) if n.as_f64().is_none_or(|f| !f.is_finite()) => {
            if n.to_string().starts_with('-') {
                "-inf".into()
            } else {
                "inf".into()
            }
        }
                _ => py::py_repr(scalar),
            }),
        }
    }
    output
}
pub fn py_str(v: &Value, marker: &str) -> String {
    match v {
        Value::String(s)
            if integer_text(s, marker).is_none()
                && !["NaN", "Infinity", "-Infinity"]
                    .iter()
                    .any(|token| s == &format!("{marker}{token}")) =>
        {
            s.clone()
        }
        _ => py_repr(v, marker),
    }
}
fn integer_text<'a>(value: &'a str, marker: &str) -> Option<&'a str> {
    value
        .strip_prefix(marker)?
        .strip_prefix("integer:")?
        .strip_suffix(';')
}
fn integer_value(text: &str, _marker: &str) -> Option<Value> {
    let canonical = text.parse::<num_bigint::BigInt>().ok()?.to_string();
    Some(Value::Number(canonical.parse().ok()?))
}
pub fn decimal(c: char) -> Option<u8> {
    let n = c as u32;
    const STARTS: &[u32] = &[
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x10d40, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450,
        0x114d0, 0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730, 0x118e0, 0x11950, 0x11bf0, 0x11c50,
        0x11d50, 0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50, 0x16d70, 0x1ccf0, 0x1d7ce,
        0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e5f1, 0x1e950, 0x1fbf0,
    ];
    STARTS
        .iter()
        .find_map(|start| (n >= *start && n < *start + 10).then(|| (n - start) as u8))
}
// json.loads aceita os três tokens; o restante da gramática continua estrito.
fn valid_number(text: &str) -> bool {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$").unwrap()
    });
    NUMBER.is_match(text)
}
fn key_follows(bytes: &[u8], after: usize) -> bool {
    bytes[after..]
        .iter()
        .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        == Some(&b':')
}
pub fn load(text: &str, marker: &str) -> Option<Value> {
    let bytes = text.as_bytes();
    let (mut i, mut inside, mut escape) = (0, false, false);
    let mut raw = String::new();
    while i < bytes.len() {
        if inside {
            let ch = text[i..].chars().next()?;
            raw.push(ch);
            i += ch.len_utf8();
            if escape {
                escape = false
            } else if ch == '\\' {
                escape = true
            } else if ch == '"' {
                inside = false
            }
        } else if bytes[i] == b'"' {
            raw.push('"');
            inside = true;
            i += 1
        } else if bytes[i].is_ascii_digit()
            || (bytes[i] == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1
            }
            let token = &text[start..i];
            // A expansão só representa valores; uma chave sem aspas precisa continuar inválida.
            if key_follows(bytes, i) {
                raw.push_str(token);
                continue;
            }
            let digits = token.strip_prefix('-').unwrap_or(token);
            let integer = !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && (digits.len() == 1 || !digits.starts_with('0'));
            if integer {
                if digits.len() > 4300 {
                    return None;
                }
                raw.push_str(&integer_value(token, marker)?.to_string());
            } else if valid_number(token)
                && let Ok(number) = token.parse::<f64>()
            {
                if !number.is_finite() {
                    raw.push_str(
                        &serde_json::to_string(&format!(
                            "{marker}{}",
                            if number.is_sign_negative() {
                                "-Infinity"
                            } else {
                                "Infinity"
                            }
                        ))
                        .ok()?,
                    )
                } else {
                    raw.push_str(token)
                }
            } else {
                raw.push_str(token)
            }
        } else if let Some(token) = ["-Infinity", "Infinity", "NaN"]
            .into_iter()
            .find(|token| text[i..].starts_with(token))
        {
            if key_follows(bytes, i + token.len()) {
                raw.push_str(token)
            } else {
                raw.push_str(&serde_json::to_string(&format!("{marker}{token}")).ok()?)
            }
            i += token.len()
        } else {
            let ch = text[i..].chars().next()?;
            raw.push(ch);
            i += ch.len_utf8()
        }
    }
    pyjson::decode_raw(&raw).or_else(|| {
        raw.contains("\\u")
            .then(|| {
                pyjson::decode_raw(&pyjson::mark_lone_surrogates_using(&raw, |code| {
                    format!("{marker}surrogate:{code:04x};")
                }))
            })
            .flatten()
    })
}
