//! O esforço que a pessoa escolheu na conversa do Claude, pela saída do `/effort` ou do `/model` gravada
//! no transcript (`<local-command-stdout>` num registro de topo `type:"user"`). Lido inteiro uma vez e
//! depois só o que cresceu.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;

const OPEN: &str = "<local-command-stdout>";
const CLOSE: &str = "</local-command-stdout>";

/// O que uma linha do transcript diz do esforço.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Effort(String),
    /// Saída do `/effort` ou do `/model` que fala de esforço e não foi entendida; o valor é o texto.
    Unmatched(String),
}

/// O esforço dito numa saída de comando local já sem as marcas; `None` quando ela não fala de esforço.
pub fn from_output(output: &str) -> Option<Said> {
    let text = strip_ansi(output);
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("Set effort level to ") {
        return Some(word(rest).map_or_else(|| Said::Unmatched(text.to_owned()), Said::Effort));
    }
    if text.starts_with("Set model to ") {
        // "… with `high` effort" ou "… with high effort"; sem "effort", o `/model` não mexeu no esforço.
        let at = text.rfind(" effort")?;
        let before = &text[..at];
        let value = before.rsplit_once(" with ").map(|(_, value)| value.trim().trim_matches('`'));
        return Some(value.and_then(word).map_or_else(|| Said::Unmatched(text.to_owned()), Said::Effort));
    }
    None
}

/// A linha do transcript, quando é a saída de um comando local na voz da pessoa.
pub fn from_line(line: &str) -> Option<Said> {
    if !line.contains(OPEN) { return None; }
    let record: Value = serde_json::from_str(line).ok()?;
    if record.get("type").and_then(Value::as_str) != Some("user") { return None; }
    let content = &record["message"]["content"];
    let text = match content {
        Value::String(text) => text.as_str(),
        Value::Array(blocks) => blocks.iter().find_map(|block| block.get("text").and_then(Value::as_str))?,
        _ => return None,
    };
    let inner = text.trim_start().strip_prefix(OPEN)?;
    from_output(inner.split(CLOSE).next().unwrap_or(inner))
}

fn word(text: &str) -> Option<String> {
    let value: String = text.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    (!value.is_empty()).then(|| value.to_ascii_lowercase())
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: até a letra final.
            if chars.next() == Some('[') { for c in chars.by_ref() { if c.is_ascii_alphabetic() { break; } } }
            continue;
        }
        out.push(c);
    }
    out
}

/// A leitura de um transcript: o último esforço dito e onde parou.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub effort: Option<String>,
    offset: u64,
    version: Option<(SystemTime, u64)>,
}

impl Scan {
    /// Continua a leitura de `path` do ponto em que `self` parou (do começo quando o arquivo encolheu).
    /// `unmatched` recebe as saídas sobre esforço que não casaram, para quem chama registrar.
    pub fn advance(mut self, path: &Path, unmatched: &mut Vec<String>) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        let version = Some((meta.modified()?, meta.len()));
        if version == self.version { return Ok(self); }
        if meta.len() < self.offset { self = Self::default(); }
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        file.take(meta.len() - self.offset).read_to_end(&mut bytes)?;
        // Só linhas inteiras: a que está sendo escrita fica para a próxima.
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
        for line in String::from_utf8_lossy(&bytes[..whole]).lines() {
            match from_line(line) {
                Some(Said::Effort(effort)) => self.effort = Some(effort),
                Some(Said::Unmatched(text)) => unmatched.push(text.chars().take(200).collect()),
                None => {}
            }
        }
        self.offset += whole as u64;
        self.version = if whole == bytes.len() { version } else { None };
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn user(text: &str) -> String {
        serde_json::json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
    }

    #[test]
    fn effort_and_model_outputs_are_read() {
        assert_eq!(from_output("Set effort level to high (this session only): Comprehensive implementation"),
            Some(Said::Effort("high".into())));
        assert_eq!(from_output("\u{1b}[1mSet effort level to xhigh\u{1b}[22m"), Some(Said::Effort("xhigh".into())));
        assert_eq!(from_output("Set model to Sonnet 4.6 for this session only with high effort"), Some(Said::Effort("high".into())));
        assert_eq!(from_output("Set model to Opus 5 with `max` effort"), Some(Said::Effort("max".into())));
        assert_eq!(from_output("Set model to opus"), None);
        assert_eq!(from_output("Total cost: $0"), None);
        assert!(matches!(from_output("Set effort level to ???"), Some(Said::Unmatched(_))));
    }

    #[test]
    fn only_a_user_record_that_starts_with_the_output_counts() {
        assert_eq!(from_line(&user("<local-command-stdout>Set effort level to low</local-command-stdout>")),
            Some(Said::Effort("low".into())));
        assert_eq!(from_line(&user("veja: <local-command-stdout>Set effort level to low</local-command-stdout>")), None);
        let assistant = serde_json::json!({"type": "assistant", "message": {"content": "<local-command-stdout>Set effort level to low</local-command-stdout>"}});
        assert_eq!(from_line(&assistant.to_string()), None);
    }

    #[test]
    fn the_scan_keeps_the_last_effort_and_reads_only_what_grew() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(file, "{}", user("<local-command-stdout>Set effort level to low</local-command-stdout>")).unwrap();
        writeln!(file, "{}", user("oi")).unwrap();
        let mut unmatched = Vec::new();
        let scan = Scan::default().advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.effort.as_deref(), Some("low"));
        writeln!(file, "{}", user("<local-command-stdout>Set effort level to xhigh</local-command-stdout>")).unwrap();
        write!(file, "{}", &user("<local-command-stdout>Set effort level to max</local-command-stdout>")[..20]).unwrap();
        let scan = scan.advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.effort.as_deref(), Some("xhigh"), "a linha pela metade fica para depois");
        assert!(unmatched.is_empty());
        std::fs::write(&path, format!("{}\n", user("<local-command-stdout>Set effort level to ?</local-command-stdout>"))).unwrap();
        let scan = scan.advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.effort, None, "arquivo trocado por um menor é lido do começo");
        assert_eq!(unmatched.len(), 1);
    }
}
