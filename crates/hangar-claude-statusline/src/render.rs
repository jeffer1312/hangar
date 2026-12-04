//! A barra: os dez segmentos na ordem e no formato da `omniroute-statusline.js`, quebrados por
//! `$COLUMNS`. `packages/core/src/statusline.ts` e `desktop-native/src/status.rs` leem os marcadores.
use std::path::Path;

use chrono::{Datelike, Timelike};
use serde_json::Value;

use crate::context::Context;
use crate::js::{self, field};
use crate::usage::Windows;
use crate::{git, kube, mux, sidecar, transcript, usage, width};

const SEPARATOR: &str = " │ ";
const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sab"];
const RESET: &str = "\x1b[0m";

/// O texto para o terminal, ou `None` onde o script antigo não imprimia nada.
pub(crate) fn render(ctx: &Context, input: &str) -> Option<String> {
    let data: Value = serde_json::from_str(input).ok()?;
    if data.is_null() {
        return None;
    }
    let engine = ctx.var("CP_ENGINE").unwrap_or("");
    if engine.is_empty() {
        sidecar::write_cost(ctx, &data);
    }
    let model = model_name(&data)?;
    let dir = directory(ctx, &data)?;
    let branch = repository(&data).map(|repo| git::segment(ctx, Path::new(repo))).unwrap_or_default();
    let tokens = tokens(&data);
    let cache_chip = match field(&data, &["transcript_path"]).and_then(Value::as_str) {
        Some(path) if !engine.is_empty() && !path.is_empty() => transcript::cache_chip(ctx, Path::new(path)),
        _ => String::new(),
    };
    let mut windows = Windows {
        five: field(&data, &["rate_limits", "five_hour", "used_percentage"]).cloned(),
        five_reset: field(&data, &["rate_limits", "five_hour", "resets_at"]).cloned(),
        seven: field(&data, &["rate_limits", "seven_day", "used_percentage"]).cloned(),
        seven_reset: field(&data, &["rate_limits", "seven_day", "resets_at"]).cloned(),
        stale: false,
    };
    if !engine.is_empty() {
        usage::apply(ctx, engine, &mut windows);
    }
    let five_hours = five_hours(ctx, &windows);
    let seven_days = seven_days(ctx, &windows);
    let session = mux::segment(ctx);
    let kube = kube::segment(ctx);
    let effort = field(&data, &["effort", "level"]);
    let thinking = field(&data, &["thinking", "enabled"]).is_some_and(js::truthy);
    let effort_suffix = match effort.filter(|level| js::truthy(level)) {
        Some(level) => format!(" ({}{})", js::string(level), if thinking { "✦" } else { "" }),
        None if thinking => " (thinking)".to_owned(),
        None => String::new(),
    };
    // Em motor o custo vem da tabela de preço da Anthropic e não vale para o provedor.
    let cost = match field(&data, &["cost", "total_cost_usd"]) {
        Some(usd) if engine.is_empty() => format!(" \x1b[32m💵 ${}{RESET}", js::to_fixed(usd.as_f64()?, 2)),
        _ => String::new(),
    };
    let clock = clock(ctx, &data)?;
    let segments: Vec<String> = [
        format!("\x1b[1;35m🤖 {model}{effort_suffix}{RESET}"),
        format!("\x1b[97m📁 {dir}{RESET}{branch}"),
        session,
        kube,
        tokens,
        cache_chip,
        cost,
        five_hours,
        seven_days,
        clock,
    ]
    .iter()
    .map(|segment| js_trim(segment).to_owned())
    .filter(|segment| !segment.is_empty())
    .collect();
    let text = wrap(&segments, columns(ctx)).join("\n");
    let line = width::strip_ansi(&segments.join(SEPARATOR));
    sidecar::write_status(ctx, &data, line, effort.cloned().unwrap_or(Value::Null));
    Some(text)
}

/// "Opus 4.8 (1M context)" vira "Opus4.8·1M". Nome que não é texto: o script antigo não desenhava.
fn model_name(data: &Value) -> Option<String> {
    let name = match field(data, &["model", "display_name"]).filter(|name| js::truthy(name)) {
        None => return Some("Claude".to_owned()),
        Some(Value::String(name)) => name,
        Some(_) => return None,
    };
    let mut out = match name.to_ascii_lowercase().find("(1m context)") {
        Some(at) => {
            let start = name[..at].trim_end_matches(js_space).len();
            format!("{}·1M{}", &name[..start], &name[at + "(1m context)".len()..])
        }
        None => name.clone(),
    };
    let mut from = 0;
    while let Some(found) = out[from..].find("Opus ") {
        let at = from + found;
        if out[at + 5..].starts_with(|c: char| c.is_ascii_digit()) {
            out.replace_range(at + 4..at + 5, "");
            break;
        }
        from = at + 1;
    }
    Some(out)
}

fn directory(ctx: &Context, data: &Value) -> Option<String> {
    match field(data, &["workspace", "current_dir"]).filter(|dir| js::truthy(dir)) {
        Some(Value::String(dir)) => Some(basename(dir)),
        Some(_) => None,
        None => Some(ctx.cwd.as_deref().map(|cwd| basename(&cwd.to_string_lossy())).unwrap_or_default()),
    }
}

/// `path.basename`.
fn basename(path: &str) -> String {
    match Path::new(path).components().next_back() {
        Some(std::path::Component::Normal(name)) => name.to_string_lossy().into_owned(),
        Some(std::path::Component::CurDir) => ".".to_owned(),
        Some(std::path::Component::ParentDir) => "..".to_owned(),
        _ => String::new(),
    }
}

fn repository(data: &Value) -> Option<&str> {
    ["project_dir", "current_dir"]
        .into_iter()
        .find_map(|key| field(data, &["workspace", key]).filter(|dir| js::truthy(dir)))
        .and_then(Value::as_str)
}

fn tokens(data: &Value) -> String {
    let window = |key: &str| field(data, &["context_window", key]);
    let (Some(input), Some(output)) = (window("total_input_tokens"), window("total_output_tokens")) else {
        return String::new();
    };
    // A porcentagem do Claude Code conta sobre a janela de compactação, que pode ser menor que a do
    // modelo; o usado sai dos tokens da conversa, e a porcentagem só serve quando eles não vêm.
    let current = |key: &str| js::number(field(data, &["context_window", "current_usage", key]));
    let counted: Vec<f64> = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
        .map(current).into_iter().filter(|n| n.is_finite()).collect();
    let used = match (counted.is_empty(), window("remaining_percentage"), window("context_window_size")) {
        (false, _, _) => Some(counted.iter().sum()),
        (true, Some(remaining), Some(size)) => Some(js::round((1.0 - js::number(Some(remaining)) / 100.0) * js::number(Some(size)))),
        _ => None,
    };
    let usage = match (used, window("context_window_size")) {
        (Some(used), Some(size)) => format!(" {}/{}", token_count(used, None), token_count(js::number(Some(size)), Some(size))),
        _ => String::new(),
    };
    let (input, output) = (token_count(js::number(Some(input)), Some(input)), token_count(js::number(Some(output)), Some(output)));
    format!(" \x1b[97m💬 {input}/{output}{RESET}\x1b[36m{usage}{RESET}")
}

/// `262k`, `1.5M`; abaixo de mil, o valor como veio.
fn token_count(count: f64, raw: Option<&Value>) -> String {
    if count >= 1_000_000.0 {
        let text = js::to_fixed(count / 1_000_000.0, 1);
        format!("{}M", text.strip_suffix(".0").unwrap_or(&text))
    } else if count >= 1000.0 {
        format!("{}k", js::number_text(js::round(count / 1000.0)))
    } else {
        raw.map_or_else(|| js::number_text(count), js::string)
    }
}

fn five_hours(ctx: &Context, windows: &Windows) -> String {
    let Some(pct) = windows.five.as_ref() else { return String::new() };
    let mut reset = String::new();
    if let Some(at) = windows.five_reset.as_ref().filter(|at| js::truthy(at)) {
        let minutes = (js::max0(js::number(Some(at)) - ctx.now_s()) / 60.0).floor();
        if minutes >= 60.0 {
            reset = format!(" ↺{}", transcript::hours_minutes(minutes));
        } else if minutes > 0.0 {
            reset = format!(" ↺{}m", js::number_text(minutes));
        }
    }
    let pct = js::number(Some(pct));
    let warn = if windows.stale { "⚠" } else { "" };
    format!(" {}⚡5h:{}%{warn}{reset}{RESET}", quota_color(pct), js::number_text(js::round(pct)))
}

/// Hora absoluta em que a janela vence e quanto falta: `↺sex 14h·2d3h`.
fn seven_days(ctx: &Context, windows: &Windows) -> String {
    let Some(pct) = windows.seven.as_ref() else { return String::new() };
    let mut reset = String::new();
    if let Some(at) = windows.seven_reset.as_ref().filter(|at| js::truthy(at)) {
        let at = js::number(Some(at));
        let (day, hour) = match ctx.local(at * 1000.0) {
            Some(moment) => (WEEKDAYS[moment.weekday().num_days_from_sunday() as usize], moment.hour().to_string()),
            None => ("undefined", "NaN".to_owned()),
        };
        let left = js::max0(at - ctx.now_s());
        let days = (left / 86_400.0).floor();
        let hours = ((left % 86_400.0) / 3600.0).floor();
        let days = if days > 0.0 { format!("{}d", js::number_text(days)) } else { String::new() };
        reset = format!(" ↺{day} {hour}h·{days}{}h", js::number_text(hours));
    }
    let pct = js::number(Some(pct));
    let warn = if windows.stale { "⚠" } else { "" };
    format!(" {}📅7d:{}%{warn}{reset}{RESET}", quota_color(pct), js::number_text(js::round(pct)))
}

fn quota_color(pct: f64) -> &'static str {
    if pct < 50.0 {
        "\x1b[32m"
    } else if pct < 75.0 {
        "\x1b[33m"
    } else {
        "\x1b[91m"
    }
}

/// Hora local `HH:MM` e o tempo da sessão.
fn clock(ctx: &Context, data: &Value) -> Option<String> {
    let now = ctx.local(ctx.now_ms as f64)?;
    let session = match field(data, &["cost", "total_duration_ms"]) {
        Some(duration) => format!(" ⏱ {}", transcript::hours_minutes((js::number(Some(duration)) / 60_000.0).floor())),
        None => String::new(),
    };
    Some(format!(" \x1b[1;97m🕐 {:02}:{:02}{session}{RESET}", now.hour(), now.minute()))
}

/// Junta segmentos enquanto cabem em `columns`; 0 é sem quebra.
fn wrap(segments: &[String], columns: usize) -> Vec<String> {
    let separator = width::visible(SEPARATOR);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0;
    for segment in segments {
        let segment_width = width::visible(segment);
        if current.is_empty() {
            current.clone_from(segment);
            current_width = segment_width;
            continue;
        }
        let added = separator + segment_width;
        if columns > 0 && current_width + added > columns {
            lines.push(std::mem::replace(&mut current, segment.clone()));
            current_width = segment_width;
        } else {
            current.push_str(SEPARATOR);
            current.push_str(segment);
            current_width += added;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// `parseInt($COLUMNS, 10) || 0`.
fn columns(ctx: &Context) -> usize {
    let text = ctx.var("COLUMNS").unwrap_or("").trim_start();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    match digits[..end].parse::<usize>() {
        Ok(count) if !negative => count,
        _ => 0,
    }
}

/// O `String.prototype.trim`.
fn js_trim(text: &str) -> &str {
    text.trim_matches(js_space)
}

fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}
