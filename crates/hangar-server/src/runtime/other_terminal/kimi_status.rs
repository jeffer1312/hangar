//! Linha de status da sessão Kimi montada pelos arquivos: o Kimi Code não oferece statusline ao Hangar, e a barra
//! da sessão (modelo, contexto, cota) não deve depender do rodapé desenhado na tela.
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// O que a conversa diz do agente principal: modelo e esforço vigentes e os tokens no contexto.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct WireFacts {
    pub alias: Option<String>,
    pub effort: Option<String>,
    pub tokens: Option<f64>,
    pub permission: Option<String>,
    /// Último erro de limite/cota (HTTP 429, rate limit, quota) no turno atual do agente principal.
    pub limit_error: Option<String>,
    /// Hora do erro (ms, a do `wire.jsonl`); sem hora própria, a do último evento datado antes dele.
    pub limit_error_ms: Option<f64>,
    /// Modelo ativo quando o erro foi gravado: uma troca de modelo depois não leva o limite à conta do novo.
    pub limit_error_alias: Option<String>,
    last_time_ms: Option<f64>,
    seen_main: bool,
}

fn kimi_limit_message(event: &Value) -> Option<String> {
    let kind = event["type"].as_str().unwrap_or("");
    let status = event["statusCode"]
        .as_u64()
        .or_else(|| event["status_code"].as_u64())
        .or_else(|| event["status"].as_u64())
        .or_else(|| event["error"]["status"].as_u64())
        .or_else(|| event["error"]["code"].as_u64());
    let text = event["message"]
        .as_str()
        .or_else(|| event["error"].as_str())
        .or_else(|| event["error"]["message"].as_str())
        .or_else(|| event["detail"].as_str())
        .or_else(|| event["reason"].as_str())
        .unwrap_or("");
    let lower = text.to_ascii_lowercase();
    let kind_is_error = kind.contains("error") || kind.contains("failed") || kind == "turn.ended";
    if status == Some(429) {
        return Some(if text.is_empty() { "http_429".to_owned() } else { text.chars().take(160).collect() });
    }
    if kind_is_error
        && (lower.contains("429")
            || lower.contains("rate limit")
            || lower.contains("rate_limit")
            || lower.contains("too many requests")
            || lower.contains("quota")
            || lower.contains("usage_limit")
            || lower.contains("resource_exhausted"))
    {
        return Some(text.chars().take(160).collect());
    }
    None
}

impl WireFacts {
    fn absorb(&mut self, line: &str) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        // Subagente tem o próprio modelo e contexto; a barra é da conversa principal.
        if event["agentId"].as_str().is_some_and(|agent| agent != "main") {
            return;
        }
        // O estado inicial do agente é manual; uma escolha configurada ou feita na TUI
        // grava permission.set_mode. Modo desconhecido continua desconhecido.
        if !self.seen_main {
            self.seen_main = true;
            self.permission = Some("manual".into());
        }
        let time = event["time"].as_f64().filter(|time| time.is_finite());
        if time.is_some() {
            self.last_time_ms = time;
        }
        match event["type"].as_str() {
            Some("turn.prompt" | "turn.steer") => {
                self.limit_error = None;
                self.limit_error_ms = None;
                self.limit_error_alias = None;
            }
            Some("context.append_message")
                if event["message"]["role"].as_str() == Some("assistant")
                    || event["role"].as_str() == Some("assistant") =>
            {
                self.limit_error = None;
                self.limit_error_ms = None;
                self.limit_error_alias = None;
            }
            Some("context.append_loop_event")
                if event["event"]["type"].as_str() == Some("content.part")
                    && event["event"]["part"]["type"].as_str() == Some("text") =>
            {
                self.limit_error = None;
                self.limit_error_ms = None;
                self.limit_error_alias = None;
            }
            Some("permission.set_mode") => {
                self.permission = event["mode"].as_str().filter(|mode| ["manual", "yolo", "auto"].contains(mode)).map(str::to_owned);
            }
            Some("profile.bind" | "config.update") => {
                let alias = event["modelAlias"].as_str().filter(|s| !s.is_empty());
                let switched = alias.is_some_and(|alias| self.alias.as_deref() != Some(alias));
                // Campo presente manda (vazio ou nulo desliga); modelo trocado sem ele não herda o esforço do anterior.
                if event.get("thinkingEffort").is_some() || switched {
                    self.effort = event["thinkingEffort"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                }
                if let Some(alias) = alias {
                    self.alias = Some(alias.to_owned());
                }
            }
            Some("token_counting.measured" | "token_counting.turn_recorded") => {
                if let Some(tokens) = event["tokens"].as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
                    self.tokens = Some(tokens);
                }
            }
            _ => {
                if let Some(msg) = kimi_limit_message(&event) {
                    self.limit_error = Some(msg);
                    self.limit_error_ms = time.or(self.last_time_ms);
                    self.limit_error_alias = self.alias.clone();
                }
            }
        }
    }
}

/// Resolve o ID de credencial `kimi:<provider>` do modelo dado (o da conversa) ou do `default_model`.
pub(crate) fn credential_id(alias: Option<&str>, config: Option<&toml::Table>) -> Option<String> {
    let config = config?;
    let models = config.get("models")?.as_table()?;
    let alias = alias.or_else(|| config.get("default_model").and_then(toml::Value::as_str))?;
    let provider = models
        .get(alias)?
        .as_table()?
        .get("provider")?
        .as_str()
        .filter(|p| !p.is_empty())?;
    Some(format!("kimi:{provider}"))
}

const BLOCK: usize = 256 * 1024;
const MAX_LINE: usize = 1 << 20;

/// Leitura incremental do `wire.jsonl`: só o que cresceu desde a última rodada, e a linha ainda incompleta espera.
#[derive(Default)]
pub(crate) struct WireTail {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    /// A linha em curso passou de `MAX_LINE`: o resto dela é descartado até a quebra.
    skipping: bool,
    facts: WireFacts,
}

impl WireTail {
    pub(crate) fn read(&mut self, path: &Path) -> std::io::Result<&WireFacts> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        // Outro arquivo ou arquivo que encolheu: a conversa mudou, recomeça do zero.
        if self.path != path || len < self.offset {
            *self = Self { path: path.to_owned(), ..Self::default() };
        }
        if len > self.offset {
            // Em blocos: a primeira leitura de uma conversa longa não carrega o arquivo inteiro na memória.
            file.seek(SeekFrom::Start(self.offset))?;
            let mut block = vec![0; BLOCK];
            let mut remaining = len - self.offset;
            while remaining > 0 {
                let want = remaining.min(BLOCK as u64) as usize;
                let read = file.read(&mut block[..want])?;
                if read == 0 {
                    break;
                }
                self.offset += read as u64;
                remaining -= read as u64;
                self.consume(&block[..read]);
            }
        }
        Ok(&self.facts)
    }

    fn consume(&mut self, mut bytes: &[u8]) {
        while let Some(end) = bytes.iter().position(|b| *b == b'\n') {
            if !self.skipping && self.partial.len() + end <= MAX_LINE {
                self.partial.extend_from_slice(&bytes[..end]);
                self.facts.absorb(&String::from_utf8_lossy(&self.partial));
            }
            self.partial.clear();
            self.skipping = false;
            bytes = &bytes[end + 1..];
        }
        if self.skipping {
            return;
        }
        if self.partial.len() + bytes.len() > MAX_LINE {
            self.partial = Vec::new();
            self.skipping = true;
        } else {
            self.partial.extend_from_slice(bytes);
        }
    }
}

/// Arquivo relido só quando muda (data e tamanho); leitura ou parse que falha tenta de novo na rodada seguinte.
pub(crate) struct Stamped<T> {
    stamp: Option<(PathBuf, Option<SystemTime>, u64)>,
    value: Option<T>,
}

impl<T> Default for Stamped<T> {
    fn default() -> Self {
        Self { stamp: None, value: None }
    }
}

impl<T> Stamped<T> {
    pub(crate) fn get(&mut self, path: &Path, parse: impl FnOnce(&[u8]) -> Option<T>) -> Option<&T> {
        let stamp = std::fs::metadata(path).ok().map(|m| (path.to_owned(), m.modified().ok(), m.len()));
        if stamp.is_none() || self.stamp != stamp {
            self.stamp = None;
            self.value = None;
            if let Ok(bytes) = std::fs::read(path) {
                self.value = parse(&bytes);
                self.stamp = stamp.filter(|_| self.value.is_some());
            }
        }
        self.value.as_ref()
    }
}

fn amount(n: f64) -> String {
    // 999,5k já arredonda para 1000k: a faixa do M começa aí.
    if n >= 999_500.0 {
        let m = n / 1e6;
        if (m - m.round()).abs() < 0.05 { format!("{}M", m.round()) } else { format!("{m:.1}M") }
    } else if n >= 1e3 {
        format!("{}k", (n / 1e3).round())
    } else {
        format!("{}", n.round())
    }
}

fn until(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    let minutes = (seconds / 60.0).ceil() as u64;
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    Some(match (days, hours, mins) {
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h{m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d{h}h"),
    })
}

/// A linha no formato que os clientes já leem (`🤖`, `💬 ctx`, `⚡5h`, `📅7d`, `🗓30d`). Sem modelo conhecido, nada.
pub(crate) fn line(facts: &WireFacts, config: Option<&toml::Table>, quotas: Option<&Value>, now: f64) -> Option<String> {
    let alias = facts.alias.as_deref()?;
    let model = config.and_then(|t| t.get("models")?.get(alias)?.as_table().cloned());
    let text = |key: &str| model.as_ref().and_then(|m| m.get(key)?.as_str().map(str::to_owned));
    let name = text("display_name").unwrap_or_else(|| alias.rsplit('/').next().unwrap_or(alias).to_owned());
    let mut head = format!("🤖 {name}");
    if let Some(effort) = &facts.effort {
        head.push_str(&format!(" ({effort})"));
    }
    let mut parts = vec![head];
    let window = model.as_ref().and_then(|m| m.get("max_context_size")?.as_integer()).map(|n| n as f64);
    if let (Some(used), Some(window)) = (facts.tokens, window.filter(|w| *w > 0.0)) {
        parts.push(format!("💬 ctx {}/{}", amount(used), amount(window)));
    }
    // A fonte de cota tem o nome da tabela do provedor (`kimi:<provider>`), que só o modelo diz.
    let windows = text("provider")
        .and_then(|provider| quotas?.get(format!("kimi:{provider}"))?.get("cota").cloned())
        .filter(|quota| quota["estado"] == "lida")
        .and_then(|quota| quota["janelas"].as_array().cloned())
        .unwrap_or_default();
    for window in windows {
        let icon = match window["rotulo"].as_str() {
            Some("5h") => "⚡5h",
            Some("7d") => "📅7d",
            Some("30d") => "🗓30d",
            _ => continue,
        };
        let Some(pct) = window["pct"].as_f64().filter(|p| p.is_finite()) else { continue };
        let reset_ts = window["reset_ts"].as_f64();
        // Janela que já virou: o percentual guardado é da anterior.
        if reset_ts.is_some_and(|ts| ts <= now) {
            continue;
        }
        let mut segment = format!("{icon}:{}%", pct.round());
        if let Some(reset) = reset_ts.and_then(|ts| until(ts - now)) {
            segment.push_str(&format!(" ↺{reset}"));
        }
        parts.push(segment);
    }
    Some(parts.join(" │ "))
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CONFIG: &str = "[models.\"kimi-code/k3-256k\"]\nprovider = \"managed:kimi-code\"\nmodel = \"k3-256k\"\nmax_context_size = 262144\ndisplay_name = \"K3-256k\"\n";

    #[test]
    fn kimi_permissions_follow_the_main_wire_and_keep_partial_events() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("wire.jsonl");
        std::fs::write(&path, "{\"type\":\"permission.set_mode\",\"agentId\":\"main\",\"mode\":\"auto\"}\n{\"type\":\"permission.set_mode\",\"agentId\":\"child\",\"mode\":\"manual\"}\n").unwrap();
        let mut tail = WireTail::default();
        assert_eq!(tail.read(&path).unwrap().permission.as_deref(), Some("auto"));
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"{\"type\":\"permission.set_mode\",\"agentId\":\"main\",\"mode\":\"yolo\"}").unwrap();
        assert_eq!(tail.read(&path).unwrap().permission.as_deref(), Some("auto"));
        file.write_all(b"\n").unwrap();
        assert_eq!(tail.read(&path).unwrap().permission.as_deref(), Some("yolo"));
    }

    #[test]
    fn wire_follows_the_main_agent_model_effort_and_context() {
        let mut facts = WireFacts::default();
        for line in [
            r#"{"type":"profile.bind","agentId":"main","modelAlias":"kimi-code/k3.1-pro","thinkingEffort":"high"}"#,
            r#"{"type":"token_counting.measured","agentId":"main","tokens":18164}"#,
            r#"{"type":"token_counting.measured","agentId":"sub-1","tokens":999999}"#,
            r#"{"type":"config.update","agentId":"main","modelAlias":"kimi-code/k3-256k","thinkingEffort":"max"}"#,
            r#"{"type":"token_counting.turn_recorded","agentId":"main","turnId":5,"tokens":21058}"#,
        ] {
            facts.absorb(line);
        }
        assert_eq!(facts.alias.as_deref(), Some("kimi-code/k3-256k"));
        assert_eq!(facts.effort.as_deref(), Some("max"));
        assert_eq!(facts.tokens, Some(21058.0));
        assert_eq!(facts.permission.as_deref(), Some("manual"));
    }

    #[test]
    fn effort_follows_the_model_that_is_bound() {
        let mut facts = WireFacts::default();
        facts.absorb(r#"{"type":"profile.bind","agentId":"main","modelAlias":"a/x","thinkingEffort":"high"}"#);
        facts.absorb(r#"{"type":"config.update","agentId":"main","modelAlias":"a/x"}"#);
        assert_eq!(facts.effort.as_deref(), Some("high"), "o mesmo modelo sem o campo guarda o esforço");
        facts.absorb(r#"{"type":"config.update","agentId":"main","modelAlias":"a/y"}"#);
        assert_eq!(facts.effort, None, "outro modelo sem o campo não herda o esforço");
        facts.absorb(r#"{"type":"config.update","agentId":"main","thinkingEffort":"low"}"#);
        assert_eq!(facts.effort.as_deref(), Some("low"));
        facts.absorb(r#"{"type":"config.update","agentId":"main","thinkingEffort":null}"#);
        assert_eq!(facts.effort, None, "nulo desliga");
    }

    #[test]
    fn amount_moves_to_millions_before_rounding_to_1000k() {
        assert_eq!((amount(999_700.0), amount(999_400.0), amount(262_144.0)), ("1M".into(), "999k".into(), "262k".into()));
    }

    #[test]
    fn stamped_rereads_only_when_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        let mut stamped = Stamped::<usize>::default();
        assert_eq!(stamped.get(&path, |b| Some(b.len())), None);
        std::fs::write(&path, "abc").unwrap();
        assert_eq!(stamped.get(&path, |b| Some(b.len())), Some(&3));
        assert_eq!(stamped.get(&path, |_| panic!("arquivo igual não é relido")), Some(&3));
        std::fs::write(&path, "abcde").unwrap();
        assert_eq!(stamped.get(&path, |b| Some(b.len())), Some(&5));
    }

    #[test]
    fn tail_reads_only_what_grew_and_waits_for_the_line_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wire.jsonl");
        std::fs::write(&path, "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"a/x\"}\n{\"type\":\"token_counting.measured\",\"agentId\":\"main\",\"tok").unwrap();
        let mut tail = WireTail::default();
        assert_eq!(tail.read(&path).unwrap().tokens, None);
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut file, b"ens\":7}\n").unwrap();
        let facts = tail.read(&path).unwrap();
        assert_eq!((facts.alias.as_deref(), facts.tokens), (Some("a/x"), Some(7.0)));
    }

    #[test]
    fn tail_reads_big_files_in_blocks_and_skips_oversized_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wire.jsonl");
        let filler = format!("{{\"type\":\"context.append_message\",\"agentId\":\"main\",\"text\":\"{}\"}}\n", "x".repeat(300 * 1024));
        let huge = format!("{{\"type\":\"token_counting.measured\",\"agentId\":\"main\",\"tokens\":1,\"pad\":\"{}\"}}\n", "y".repeat(MAX_LINE + 10));
        let mut text = String::from("{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"a/x\"}\n");
        text.push_str(&filler);
        text.push_str(&huge);
        text.push_str("{\"type\":\"token_counting.measured\",\"agentId\":\"main\",\"tokens\":42}\n");
        std::fs::write(&path, text).unwrap();
        let mut tail = WireTail::default();
        let facts = tail.read(&path).unwrap();
        assert_eq!((facts.alias.as_deref(), facts.tokens), (Some("a/x"), Some(42.0)));
        assert!(tail.partial.capacity() <= MAX_LINE + BLOCK, "a linha gigante não fica guardada");
    }

    #[test]
    fn line_joins_model_context_and_plan_windows() {
        let facts = WireFacts { alias: Some("kimi-code/k3-256k".into()), effort: Some("high".into()), tokens: Some(21058.0), ..WireFacts::default() };
        let config = CONFIG.parse::<toml::Table>().unwrap();
        let quotas = json!({"kimi:managed:kimi-code":{"cota":{"estado":"lida","janelas":[
            {"rotulo":"5h","pct":70.6,"reset_ts":1000.0 + 5880.0},
            {"rotulo":"7d","pct":100.0,"reset_ts":900.0},
            {"rotulo":"30d","pct":4.7,"reset_ts":1000.0 + 24.0 * 86400.0}]}}});
        assert_eq!(
            line(&facts, Some(&config), Some(&quotas), 1000.0).as_deref(),
            Some("🤖 K3-256k (high) │ 💬 ctx 21k/262k │ ⚡5h:71% ↺1h38m │ 🗓30d:5% ↺24d"),
            "a janela de 7d já virou e sai da barra"
        );
        assert_eq!(line(&WireFacts::default(), Some(&config), Some(&quotas), 1000.0), None);
        let unknown = WireFacts { alias: Some("p/m".into()), ..WireFacts::default() };
        assert_eq!(line(&unknown, Some(&config), Some(&quotas), 1000.0).as_deref(), Some("🤖 m"));
        let expired = json!({"kimi:managed:kimi-code":{"cota":{"estado":"expirada","janelas":[{"rotulo":"5h","pct":90.0}]}}});
        let no_quota = WireFacts { tokens: None, ..facts };
        assert_eq!(line(&no_quota, Some(&config), Some(&expired), 1000.0).as_deref(), Some("🤖 K3-256k (high)"));
    }

    #[test]
    fn limit_error_clears_after_assistant_message_or_text_content_part() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let error = json!({"type": "turn.error", "agentId": "main", "statusCode": 429, "message": "HTTP 429 rate limit"});
        let recoveries = [
            (
                json!({
                    "type": "context.append_message",
                    "agentId": "main",
                    "message": {"id": "a1", "role": "assistant", "content": [{"type": "text", "text": "Pronto"}]}
                }),
                "resposta real do assistente em message.role deve limpar limit_error",
            ),
            (
                json!({
                    "type": "context.append_loop_event",
                    "agentId": "main",
                    "event": {"type": "content.part", "uuid": "u1", "part": {"type": "text", "text": "Seguindo"}}
                }),
                "content.part de texto do assistente deve limpar limit_error",
            ),
        ];
        for (index, (recovery, why)) in recoveries.into_iter().enumerate() {
            let path = dir.path().join(format!("wire{index}.jsonl"));
            std::fs::write(&path, format!("{error}\n")).unwrap();
            let mut tail = WireTail::default();
            // O 429 sozinho é lido: sem isso a limpeza passaria mesmo com o erro nunca reconhecido.
            assert_eq!(tail.read(&path).unwrap().limit_error.as_deref(), Some("HTTP 429 rate limit"));
            let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(format!("{recovery}\n").as_bytes()).unwrap();
            assert_eq!(tail.read(&path).unwrap().limit_error, None, "{why}");
        }
    }

    #[test]
    fn limit_error_keeps_the_model_bound_when_it_happened() {
        let config = "[models.\"a/x\"]\nprovider = \"managed:kimi-code\"\n[models.\"b/y\"]\nprovider = \"apikey\"\n"
            .parse::<toml::Table>()
            .unwrap();
        let mut facts = WireFacts::default();
        facts.absorb(r#"{"type":"profile.bind","agentId":"main","modelAlias":"a/x"}"#);
        facts.absorb(r#"{"type":"api.error","agentId":"main","statusCode":429,"message":"HTTP 429"}"#);
        facts.absorb(r#"{"type":"config.update","agentId":"main","modelAlias":"b/y"}"#);
        assert_eq!((facts.alias.as_deref(), facts.limit_error_alias.as_deref()), (Some("b/y"), Some("a/x")));
        assert_eq!(credential_id(facts.limit_error_alias.as_deref(), Some(&config)).as_deref(), Some("kimi:managed:kimi-code"));
        assert_eq!(credential_id(facts.alias.as_deref(), Some(&config)).as_deref(), Some("kimi:apikey"));
        facts.absorb(r#"{"type":"turn.prompt","agentId":"main"}"#);
        assert_eq!(facts.limit_error_alias, None);
    }

    #[test]
    fn limit_error_keeps_its_time_or_the_last_dated_event_before_it() {
        let mut facts = WireFacts::default();
        facts.absorb(r#"{"type":"turn.prompt","agentId":"main","time":1000000}"#);
        facts.absorb(r#"{"type":"api.error","agentId":"main","statusCode":429,"message":"HTTP 429"}"#);
        assert_eq!(facts.limit_error_ms, Some(1_000_000.0), "sem hora própria, vale a do último evento datado");
        facts.absorb(r#"{"type":"api.error","agentId":"main","statusCode":429,"message":"HTTP 429","time":1000500}"#);
        assert_eq!(facts.limit_error_ms, Some(1_000_500.0));
        facts.absorb(r#"{"type":"turn.prompt","agentId":"main","time":1002000}"#);
        assert_eq!((facts.limit_error.as_deref(), facts.limit_error_ms), (None, None));
    }
}
