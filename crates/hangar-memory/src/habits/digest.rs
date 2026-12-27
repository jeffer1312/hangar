//! O corte antes do envio: a mensagem do dono, o começo do comando e o começo do erro. O resultado que deu certo não
//! entra, e a ausência de erro depois da ferramenta diz isso ao modelo.
use std::collections::HashMap;
use std::sync::LazyLock;

use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_core::secrets::scrub;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::one_line;

pub const USER_CHARS: usize = 5_000;
pub const TOOL_CHARS: usize = 300;
pub const ERROR_CHARS: usize = 200;
/// Lido antes de mascarar: a máscara precisa ver o segredo inteiro, que o corte final poderia partir.
const RAW_CHARS: usize = 8_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What { User, Tool, Error }

/// Uma observação já cortada e mascarada, como fica no disco e vai ao modelo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub session: String,
    pub what: What,
    pub text: String,
}

/// Lê os eventos de uma conversa em ordem; guarda as ferramentas abertas para o erro dizer de qual delas veio.
pub struct Digest {
    session: String,
    open: HashMap<String, String>,
    pub lines: Vec<Line>,
}

impl Digest {
    pub fn new(session: String) -> Self {
        Self { session, open: HashMap::new(), lines: Vec::new() }
    }

    pub fn observe(&mut self, event: &ChatEvent) {
        match event.kind {
            ChatKind::UserMsg => {
                if let Some(text) = event.text.as_deref() { self.push(What::User, clean(&own_words(text), USER_CHARS)); }
            }
            ChatKind::ToolUse => {
                let name = event.tool_name.as_deref().unwrap_or("ferramenta");
                let call = one_line(&format!("{name}: {}", clean(&input(event.tool_input.as_ref()), TOOL_CHARS)), TOOL_CHARS + 80);
                if let Some(id) = &event.tool_use_id { self.open.insert(id.clone(), name.to_owned()); }
                self.push(What::Tool, call);
            }
            ChatKind::ToolResult => {
                let name = event.tool_use_id.as_ref().and_then(|id| self.open.remove(id));
                if event.is_error == Some(true) {
                    let text = clean(event.result.as_deref().unwrap_or_default(), ERROR_CHARS);
                    self.push(What::Error, match name { Some(name) => format!("{name}: {text}"), None => text });
                }
            }
            _ => {}
        }
    }

    /// Evento já lido noutra volta: só diz de que ferramenta é o erro que vier depois.
    pub fn remember(&mut self, event: &ChatEvent) {
        if event.kind == ChatKind::ToolUse && let (Some(id), Some(name)) = (&event.tool_use_id, &event.tool_name) {
            self.open.insert(id.clone(), name.clone());
        }
    }

    fn push(&mut self, what: What, text: String) {
        if !text.is_empty() { self.lines.push(Line { session: self.session.clone(), what, text }); }
    }
}

/// A mensagem sem o que ela só cita: texto colado, referência a outra conversa e bloco de código não são o dono falando.
fn own_words(text: &str) -> std::borrow::Cow<'_, str> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(||
        Regex::new(r"(?s)<pasted_content\b.*?(?:</pasted_content[^>]*>|\z)|<hangar-ref\b.*?(?:</hangar-ref>|\z)|```.*?(?:```|\z)|(?m:^[ \t]*>[^\n]*$)").unwrap());
    QUOTED.replace_all(text, " ")
}

fn clean(text: &str, limit: usize) -> String {
    let raw: String = text.chars().take(RAW_CHARS).collect();
    let mut text = scrub(&raw).into_owned();
    for (find, put) in MASKS.iter() { text = find.replace_all(&text, *put).into_owned(); }
    one_line(&text, limit)
}

/// Comando de shell traz senha em formas que a máscara comum não pega, e aqui ele sai da máquina. Na dúvida, mascara.
static MASKS: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
    const NAME: &str = r"[\w.-]*(?:password|passwd|passphrase|pwd|pass|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|credentials?|senha)";
    const VALUE: &str = r#"(?:"[^"]*"|'[^']*'|[^\s"',;]+)"#;
    let re = |pattern: String| Regex::new(&pattern).unwrap();
    [
        // DB_PASSWORD=x, "senha": "x", X-Api-Key: x
        (re(format!(r#"(?i)({NAME})(["']?\s*[:=]\s*){VALUE}"#)), "$1$2***"),
        // --password x
        (re(format!(r"(?i)(\s--?{NAME})\s+{VALUE}")), "$1 ***"),
        // curl -u ana:x
        (re(r#"(\s(?:-u|--user|--proxy-user)[\s=]*["']?[^\s:"']+):[^\s"']+"#.into()), "$1:***"),
        // mysql -px, sshpass -p x, sqlcmd -P x, redis-cli -a x
        (re(format!(r"(\b(?:mysql\w*|mariadb[\w-]*|sshpass|sqlcmd|bcp|redis-cli)\b[^|;&\n]*?\s-[pPa])\s*{VALUE}")), "$1 ***"),
    ]
});

/// Onde começa o conteúdo gravado ou o programa escrito na própria linha de comando.
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(||
    Regex::new(r#"<<[-~]?\s*\\?["']?\w+["']?[^\n]*\n|\b(?:python[\d.]*|node|bun|deno|perl|ruby|php)\b[^|;&\n]*?\s(?:-[cer]|--eval)\s"#).unwrap());

/// O comando sem o código que ele carrega: do patch ficam os arquivos; do heredoc e do `python -c`, só o começo.
fn command(text: &str) -> String {
    if text.contains("*** Begin Patch") { return patch_files(text); }
    INLINE_CODE.find(text).map_or(text, |found| &text[..found.end()]).to_owned()
}

fn patch_files(patch: &str) -> String {
    patch.lines().filter(|l| ["*** Update File:", "*** Add File:", "*** Delete File:"].iter().any(|p| l.starts_with(p)))
        .collect::<Vec<_>>().join(" ")
}

/// Do que a ferramenta recebeu, só o que diz o que ela fez: o comando ou o arquivo, nunca o conteúdo gravado.
fn input(input: Option<&Map<String, Value>>) -> String {
    let Some(input) = input else { return String::new() };
    for key in ["command", "cmd"] {
        match &input.get(key) {
            Some(Value::String(text)) => return command(text),
            Some(Value::Array(parts)) => return command(&parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
            _ => {}
        }
    }
    for key in ["file_path", "path", "notebook_path", "filePath", "TargetFile", "AbsolutePath"] {
        match input.get(key) {
            Some(Value::String(path)) => return path.clone(),
            Some(Value::Array(paths)) => return paths.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
            _ => {}
        }
    }
    // O patch do Codex traz o código junto; ficam só os arquivos.
    if let Some(patch) = input.values().filter_map(Value::as_str).find(|v| v.contains("*** Begin Patch")) {
        return patch_files(patch);
    }
    // Conteúdo longo de campo desconhecido não sai: só os campos curtos.
    input.iter().filter_map(|(key, value)| match value {
        Value::String(text) if text.chars().count() <= 120 && !text.contains('\n') => Some(format!("{key}={text}")),
        Value::Number(_) | Value::Bool(_) => Some(format!("{key}={value}")),
        _ => None,
    }).collect::<Vec<_>>().join(" ")
}
