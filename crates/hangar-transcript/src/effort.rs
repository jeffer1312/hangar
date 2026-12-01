//! O esforço que a pessoa escolheu na conversa do Claude, pela saída do `/effort` ou do `/model` gravada
//! no transcript (`<local-command-stdout>` num registro de topo `type:"user"`). Lido linha a linha uma vez
//! e depois só o que cresceu.
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;

const OPEN: &str = "<local-command-stdout>";
const CLOSE: &str = "</local-command-stdout>";

/// O que uma saída de comando diz do esforço.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Effort(String),
    /// `auto`/`default`: o esforço voltou ao padrão do Claude.
    Default,
    /// Saída do `/effort` ou do `/model` que fala de esforço e não foi entendida; o valor é o texto.
    Unmatched(String),
}

/// O esforço dito numa saída de comando local já sem as marcas; `None` quando ela não fala de esforço.
pub fn from_output(output: &str) -> Option<Said> {
    let text = strip_ansi(output);
    let text = text.trim();
    let value = if let Some(rest) = text.strip_prefix("Set effort level to ") {
        word(rest)
    } else if text.starts_with("Set model to ") {
        // "… with `high` effort" ou "… with high effort"; sem "effort", o `/model` não mexeu no esforço.
        let at = text.rfind(" effort")?;
        text[..at].rsplit_once(" with ").and_then(|(_, value)| word(value.trim().trim_matches('`')))
    } else {
        return None;
    };
    Some(match value.as_deref() {
        None => Said::Unmatched(text.to_owned()),
        Some("auto" | "default") => Said::Default,
        Some(_) => Said::Effort(value.unwrap_or_default()),
    })
}

/// A linha do transcript, quando é a saída de um comando local na voz da pessoa, com a hora dela.
pub fn from_line(line: &str) -> Option<(Said, Option<f64>)> {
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
    let said = from_output(inner.split(CLOSE).next().unwrap_or(inner))?;
    let ts = record.get("timestamp").and_then(Value::as_str).and_then(hangar_core::pycompat::py::ts_of_iso);
    Some((said, ts))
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

/// A leitura de um transcript: a última escolha de esforço (com a hora) e onde parou.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    /// `None` dentro: a escolha foi voltar ao padrão.
    last: Option<(Option<String>, Option<f64>)>,
    offset: u64,
    version: Option<(SystemTime, u64)>,
}

impl Scan {
    /// A última escolha desta vida da sessão (registro com hora a partir de `life_start`), `Some(None)`
    /// quando ela foi voltar ao padrão; escolha de outra vida ou sem hora não vale.
    pub fn choice_since(&self, life_start: Option<f64>) -> Option<Option<&str>> {
        let (effort, ts) = self.last.as_ref()?;
        if let Some(start) = life_start && !ts.is_some_and(|ts| ts >= start) { return None; }
        Some(effort.as_deref())
    }

    /// A versão do arquivo que esta leitura já cobre.
    pub fn version(&self) -> Option<(SystemTime, u64)> { self.version }

    /// Continua a leitura de `path` do ponto em que `self` parou (do começo quando o arquivo encolheu).
    /// `unmatched` recebe as saídas sobre esforço que não casaram, para quem chama registrar.
    pub fn advance(mut self, path: &Path, unmatched: &mut Vec<String>) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        let version = Some((meta.modified()?, meta.len()));
        if version == self.version { return Ok(self); }
        if meta.len() < self.offset { self = Self::default(); }
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        let mut partial = false;
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if read == 0 { break; }
            // A linha que está sendo escrita fica para a próxima.
            if line.last() != Some(&b'\n') { partial = true; break; }
            self.offset += read as u64;
            match from_line(&String::from_utf8_lossy(&line)) {
                Some((Said::Effort(effort), ts)) => self.last = Some((Some(effort), ts)),
                Some((Said::Default, ts)) => self.last = Some((None, ts)),
                Some((Said::Unmatched(text), _)) => unmatched.push(text.chars().take(200).collect()),
                None => {}
            }
        }
        self.version = if partial { None } else { version };
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn user(text: &str, ts: &str) -> String {
        serde_json::json!({"type": "user", "timestamp": ts, "message": {"role": "user", "content": text}}).to_string()
    }
    fn effort(value: &str) -> String { format!("<local-command-stdout>Set effort level to {value}</local-command-stdout>") }

    #[test]
    fn effort_and_model_outputs_are_read() {
        assert_eq!(from_output("Set effort level to high (this session only): Comprehensive implementation"),
            Some(Said::Effort("high".into())));
        assert_eq!(from_output("\u{1b}[1mSet effort level to xhigh\u{1b}[22m"), Some(Said::Effort("xhigh".into())));
        assert_eq!(from_output("Set model to Sonnet 4.6 for this session only with high effort"), Some(Said::Effort("high".into())));
        assert_eq!(from_output("Set model to Opus 5 with `max` effort"), Some(Said::Effort("max".into())));
        assert_eq!(from_output("Set effort level to auto"), Some(Said::Default));
        assert_eq!(from_output("Set model to opus"), None);
        assert_eq!(from_output("Total cost: $0"), None);
        assert!(matches!(from_output("Set effort level to ???"), Some(Said::Unmatched(_))));
    }

    #[test]
    fn only_a_user_record_that_starts_with_the_output_counts() {
        assert_eq!(from_line(&user(&effort("low"), "1970-01-01T00:01:40Z")), Some((Said::Effort("low".into()), Some(100.0))));
        assert_eq!(from_line(&user(&format!("veja: {}", effort("low")), "1970-01-01T00:01:40Z")), None);
        let assistant = serde_json::json!({"type": "assistant", "message": {"content": effort("low")}});
        assert_eq!(from_line(&assistant.to_string()), None);
    }

    #[test]
    fn the_scan_keeps_the_last_choice_of_this_life_and_reads_only_what_grew() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(file, "{}", user(&effort("low"), "1970-01-01T00:01:40Z")).unwrap();
        writeln!(file, "{}", user("oi", "1970-01-01T00:01:41Z")).unwrap();
        let mut unmatched = Vec::new();
        let scan = Scan::default().advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.choice_since(None), Some(Some("low")));
        assert_eq!(scan.choice_since(Some(150.0)), None, "escolha de outra vida não vale");
        writeln!(file, "{}", user(&effort("xhigh"), "1970-01-01T00:03:20Z")).unwrap();
        write!(file, "{}", &user(&effort("max"), "1970-01-01T00:03:21Z")[..20]).unwrap();
        let scan = scan.advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.choice_since(Some(150.0)), Some(Some("xhigh")), "a linha pela metade fica para depois");
        assert!(unmatched.is_empty());
        writeln!(file).unwrap();
        writeln!(file, "{}", user(&effort("auto"), "1970-01-01T00:03:22Z")).unwrap();
        let scan = scan.advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.choice_since(None), Some(None), "voltar ao padrão é uma escolha");
        std::fs::write(&path, format!("{}\n", user(&effort("?"), "1970-01-01T00:03:23Z"))).unwrap();
        let scan = scan.advance(&path, &mut unmatched).unwrap();
        assert_eq!(scan.choice_since(None), None, "arquivo trocado por um menor é lido do começo");
        assert_eq!(unmatched.len(), 1);
    }
}
