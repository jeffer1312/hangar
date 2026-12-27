//! Leitores e validação: a fonte da lista e a confirmação da sessão têm papéis diferentes.
use super::ModelError;
use num_bigint::BigInt;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

pub const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}
fn fallback(value: Option<&Value>, default: Value) -> Value {
    value.filter(|v| truthy(v)).cloned().unwrap_or(default)
}
pub fn sidecar_path(jsonl: &str, config: &Path) -> PathBuf {
    config.join(".hangar-pi/models").join(format!(
        "{}.json",
        Path::new(jsonl)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
    ))
}
pub fn pi_catalog(jsonl: &str, config: &Path) -> Option<Value> {
    parse_pi_catalog(&hangar_core::fs::read_replaced(&sidecar_path(jsonl, config)).ok()?)
}
pub fn parse_pi_catalog(bytes: &[u8]) -> Option<Value> {
    let data = hangar_transcript::pyjson::loads_lossless(std::str::from_utf8(bytes).ok()?)?;
    (data.is_object() && data.get("models").is_some_and(Value::is_array)).then_some(data)
}
type CurrentProvider = (f64, Option<String>);
static CURRENT_PROVIDERS: LazyLock<Mutex<std::collections::HashMap<PathBuf, CurrentProvider>>> =
    LazyLock::new(Mutex::default);
pub fn pi_provider(jsonl: &str, config: &Path) -> Option<String> {
    let path = sidecar_path(jsonl, config);
    let time = std::fs::metadata(&path).ok()?.modified().ok()?;
    let modified = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_secs_f64(),
        Err(error) => -error.duration().as_secs_f64(),
    };
    let mut cache = CURRENT_PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((seen, provider)) = cache.get(&path).filter(|(seen, _)| *seen == modified) {
        let _ = seen;
        return provider.clone();
    }
    // A lista pede só o provedor; o catálogo inteiro permanece no disco até mudar de versão.
    let provider = pi_catalog(jsonl, config).and_then(|v| {
        v["current"]["provider"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
    });
    cache.insert(path, (modified, provider.clone()));
    provider
}
pub fn pi_response(catalog: &Value) -> Value {
    json!({"models":catalog.get("models").cloned().unwrap_or(json!([])),"current":catalog.get("current"),"thinking":catalog.get("thinking"),"levels":catalog.get("levels").cloned().unwrap_or(json!([]))})
}
pub fn parse_pi(output: &str) -> Vec<Value> {
    output.lines().filter_map(|line| {
        let c:Vec<_>=line.split_whitespace().collect();
        (c.len()==6&&c[0]!="provider").then(||json!({"provider":c[0],"id":c[1],"context":c[2],"max_out":c[3],"thinking":c[4]=="yes","images":c[5]=="yes"}))
    }).collect()
}
fn integer(value: &Value) -> BigInt {
    hangar_core::orq_codec::integers::coerced_integer(value).map(|n|n.0).unwrap_or_default()
}
fn label(value: &Value) -> String {
    let n = integer(value);
    let thousand = BigInt::from(1000);
    let million = BigInt::from(1_000_000);
    if n >= million && &n % &million == BigInt::default() {
        format!("{}M", n / million)
    } else if n >= thousand {
        format!("{}K", n / thousand)
    } else {
        n.to_string()
    }
}
pub fn parse_omp(output: &str) -> Result<Vec<Value>, ModelError> {
    let Some(value) = hangar_core::orq_codec::codec::loads(output) else {
        return Ok(vec![]);
    };
    let entries: Vec<&Value> = match value.get("models") {
        Some(Value::Array(v)) => v.iter().collect(),
        _ => vec![],
    };
    let mut out = Vec::new();
    for m in entries.into_iter().filter(|m|m.is_object()&&truthy(&m["provider"])&&truthy(&m["id"])) {
        if ["contextWindow","maxTokens"].iter().any(|key|hangar_core::orq_codec::codec::infinite(&m[*key])) {
            return Err(ModelError::text(500,"cannot convert float infinity to integer"));
        }
        let image=match m.get("input"){Some(Value::String(s))=>s.contains("image"),Some(Value::Array(v))=>v.contains(&json!("image")),Some(Value::Object(m))=>m.contains_key("image"),_=>false};
        out.push(json!({"provider":m["provider"],"id":m["id"],"context":label(&m["contextWindow"]),"max_out":label(&m["maxTokens"]),"thinking":truthy(&m["thinking"]),"images":image}));
    }
    Ok(out)
}

pub fn kimi_catalog(home: &Path) -> Option<Value> {
    read_kimi(&home.join(".kimi-code/config.toml"))
}
/// O `kimi_catalog` vazio foi falha de leitura ou de formato; sem arquivo ou sem modelo configurado não há falha.
pub fn kimi_unreadable(home: &Path) -> bool {
    match hangar_core::fs::read_replaced_to_string(&home.join(".kimi-code/config.toml")) {
        Ok(text) => toml::from_str::<toml::Value>(&text).is_err(),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}
pub fn read_kimi(path: &Path) -> Option<Value> {
    parse_kimi(&hangar_core::fs::read_replaced_to_string(path).ok()?)
}
pub fn parse_kimi(text: &str) -> Option<Value> {
    let value: toml::Value = toml::from_str(text).ok()?;
    let table = value.get("models")?.as_table()?;
    if table.is_empty() {
        return None;
    }
    let mut sorted: Vec<_> = table.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let models:Vec<Value>=sorted.into_iter().filter_map(|(alias,model)|{
        let model=model.as_table()?;
        let get=|key:&str|model.get(key).and_then(|v|serde_json::to_value(v).ok());
        let (provider,mid)=alias.split_once('/').unwrap_or((alias,""));
        Some(json!({"alias":alias,"provider":provider,"id":fallback(get("model").as_ref(),json!(mid)),"name":fallback(get("display_name").as_ref(),json!(mid)),"context_length":get("max_context_size"),"efforts":fallback(get("support_efforts").as_ref(),json!([])),"default_effort":get("default_effort")}))
    }).collect();
    Some(
        json!({"default":value.get("default_model").and_then(|v|serde_json::to_value(v).ok()),"models":models}),
    )
}
fn space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}
pub fn repr(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c)
            }
            c if c < ' ' || c == '\u{7f}' => out.push_str(&format!("\\x{:02x}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
}
pub fn clean(value: &str, field: &str) -> Result<String, ModelError> {
    let value2 = value.trim_matches(space);
    if value2.is_empty() || value2.chars().any(|c| space(c) || (c as u32) < 32) {
        return Err(ModelError::text(
            422,
            format!("{field} invalido: {}", repr(value)),
        ));
    }
    Ok(value2.into())
}
pub fn model_command(provider: &str, model: &str) -> Result<String, ModelError> {
    Ok(format!(
        "/cp-model {} {}",
        clean(provider, "provider")?,
        clean(model, "model")?
    ))
}
pub fn think_command(level: &str) -> Result<String, ModelError> {
    let v = level.trim_matches(space).to_lowercase();
    if !LEVELS.contains(&v.as_str()) {
        return Err(ModelError::text(
            422,
            format!("nivel desconhecido: {}", repr(level)),
        ));
    }
    Ok(format!("/cp-think {v}"))
}
pub fn check_pi(catalog: &Value, provider: &str, model: &str) -> Result<(), ModelError> {
    if catalog["models"].as_array().is_some_and(|v| {
        v.iter()
            .any(|m| m.is_object() && m["provider"] == provider && m["id"] == model)
    }) {
        Ok(())
    } else {
        Err(ModelError::text(
            422,
            format!("modelo fora do catalogo: {provider}/{model}"),
        ))
    }
}
pub fn check_kimi(catalog: &Value, alias: &str) -> Result<Value, ModelError> {
    let a = clean(alias, "alias")?;
    catalog["models"]
        .as_array()
        .and_then(|v| v.iter().find(|m| m["alias"] == a))
        .cloned()
        .ok_or_else(|| ModelError::text(422, format!("modelo fora do catalogo: {a}")))
}
/// Outros aliases do catálogo com o mesmo nome exibido: o picker só busca pelo nome, e a troca poderia cair no vizinho.
pub fn kimi_name_twins(catalog: &Value, entry: &Value) -> Vec<String> {
    catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["name"] == entry["name"] && m["alias"] != entry["alias"])
        .filter_map(|m| m["alias"].as_str().map(str::to_owned))
        .collect()
}
/// O texto que a troca digita na busca do picker, que só casa com o nome exibido. Sem nome não há o que buscar, e um
/// vizinho com o mesmo nome receberia a troca.
pub fn kimi_search_name(catalog: &Value, entry: &Value) -> Result<String, ModelError> {
    let alias = entry["alias"].as_str().unwrap_or_default();
    let Some(name) = entry["name"].as_str().filter(|n| !n.trim().is_empty()) else {
        return Err(ModelError::coded(409, "kimi_model_name_missing",
            &format!("o modelo {alias} não tem nome exibido (display_name) no config.toml: o picker do Kimi só busca por ele"),
            json!({"alias": alias})));
    };
    let twins = kimi_name_twins(catalog, entry);
    if !twins.is_empty() {
        return Err(ModelError::coded(409, "kimi_model_name_duplicate",
            &format!("outro modelo do Kimi também se chama {name} ({}): o picker não distingue os dois; dê nomes diferentes no config.toml", twins.join(", ")),
            json!({"aliases": twins})));
    }
    Ok(name.to_owned())
}
pub fn check_effort(entry: &Value, level: &str) -> Result<String, ModelError> {
    let normalized = level.trim_matches(space).to_lowercase();
    let levels: Vec<String> = entry["efforts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
                .to_lowercase()
        })
        .collect();
    if !levels.contains(&normalized) {
        let hint = if levels.is_empty() {
            "nenhum — modelo sem níveis".into()
        } else {
            levels.join(", ")
        };
        return Err(ModelError::text(
            422,
            format!(
                "nível fora do suporte de {}: {} (use um de {hint})",
                entry["alias"].as_str().unwrap_or("None"),
                repr(level)
            ),
        ));
    }
    Ok(normalized)
}
pub fn confirms(
    catalog: &Value,
    provider: Option<&str>,
    model: Option<&str>,
    level: Option<&str>,
) -> bool {
    if let Some(model) = model.filter(|v| !v.is_empty()) {
        if !catalog["current"].is_object()
            || catalog["current"]["provider"].as_str() != provider
            || catalog["current"]["id"] != model
        {
            return false;
        }
    }
    if let Some(level) = level.filter(|v| !v.is_empty()) {
        let v = level.trim_matches(space).to_lowercase();
        if catalog["levels"]
            .as_array()
            .is_some_and(|levels| levels.contains(&json!(v)))
            && catalog["thinking"] != v
        {
            return false;
        }
    }
    true
}
static SWITCHED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Switched to (.+?) with thinking (\S+?)( for this session only)?\.\s*$").unwrap()
});
static THINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Thinking set to (\S+?) for this session only\.\s*$").unwrap());
static BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\s*([A-Za-z]+)\s*\]").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]+").unwrap());
pub fn parse_switched(pane: &str) -> Option<Value> {
    pane.lines().filter_map(|line|SWITCHED.captures(line).map(|m|json!({"name":m[1].to_owned(),"level":m[2].to_owned(),"session_only":m.get(3).is_some(),"raw":line.trim()}))).last()
}
pub fn parse_thinking_set(pane: &str) -> Option<Value> {
    pane.lines()
        .filter_map(|line| {
            THINK
                .captures(line)
                .map(|m| json!({"level":m[1].to_owned(),"raw":line.trim()}))
        })
        .last()
}
pub fn parse_thinking_row(pane: &str) -> Option<Value> {
    let lines: Vec<_> = pane.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !line.contains("Thinking") || !line.contains("switch") {
            continue;
        }
        for next in lines.iter().skip(i + 1).take(2) {
            if let Some(m) = BRACKET.captures(next) {
                let levels: Vec<_> = WORD.find_iter(next).map(|m| m.as_str()).collect();
                if levels.contains(&&m[1]) {
                    return Some(json!({"levels":levels,"current":m[1].to_owned()}));
                }
            }
        }
    }
    None
}

/// Onde começa o picker do `/model` do Kimi: a última linha que abre com o título. Conversa que só cita o título não conta.
fn kimi_picker_start(pane: &str) -> Option<usize> {
    let (mut start, mut offset) = (None, 0);
    for line in pane.split_inclusive('\n') {
        if line.trim_start().starts_with("Select a model") {
            start = Some(offset);
        }
        offset += line.len();
    }
    start
}
pub fn kimi_picker_open(pane: &str) -> bool {
    kimi_picker_start(pane).is_some()
}
/// O nome da linha marcada pelo cursor no picker do `/model` do Kimi, sem a coluna do provedor.
pub fn kimi_picker_cursor(pane: &str) -> Option<String> {
    let start = kimi_picker_start(pane)?;
    pane[start..].lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix('❯')?;
        let name = rest.trim().split("  ").next()?.trim();
        (!name.is_empty()).then(|| name.to_owned())
    })
}

pub fn new_line_matches(
    line: Option<&Value>,
    before: Option<&Value>,
    field: &str,
    expected: &str,
) -> bool {
    line.is_some_and(|line| Some(line) != before && line[field].as_str() == Some(expected))
}

#[cfg(test)]
mod numeric_contract_tests {
    #[test]
    fn python_context_labels_reject_invalid_separators_and_accept_unicode_digits() {
        let f:serde_json::Value=serde_json::from_str(include_str!("../../../hangar-server/src/orchestration/fixtures/bigint.json")).unwrap();
        for case in f["labels"].as_array().unwrap() {
            let result = super::parse_omp(case["raw"].as_str().unwrap());
            if case.get("error").is_some(){assert_eq!(result.unwrap_err().status,500);}
            else {assert_eq!(serde_json::json!(result.unwrap()),case["output"],"{case}");}
        }
    }
}
