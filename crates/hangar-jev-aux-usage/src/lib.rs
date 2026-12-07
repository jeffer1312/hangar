//! Soma dos tokens que o modelo auxiliar do Jev gastou por chave de API. As chamadas passam pelo proxy do
//! servidor, que lê o `usage` de cada resposta (chat completions) e soma aqui, por modelo, em
//! `~/.hangar/jev-aux-usage.json`. Trocar a chave zera a soma. A chave nunca é gravada: só a impressão
//! dela (SHA-256) e a máscara.

mod proxy;
mod scan;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use proxy::{ProxyAccess, is_proxy_url, proxy_token, token_matches};
pub use scan::StreamScan;

/// Os quatro números de um modelo, como o provedor manda: `entrada` é o `prompt_tokens` cru (já inclui o cache lido).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    #[serde(rename = "entrada")]
    pub input: u64,
    #[serde(rename = "saida")]
    pub output: u64,
    #[serde(rename = "cache_escrita")]
    pub cache_write: u64,
    #[serde(rename = "cache_leitura")]
    pub cache_read: u64,
}

impl Counts {
    fn add(&mut self, other: Counts) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
    }
}

/// O `usage` de uma resposta (ou do pedaço final do streaming). Provedor que não manda os campos de cache
/// (a compatibilidade OpenAI da Anthropic) deixa o cache em 0.
pub fn usage_of(response: &Value) -> Option<Counts> {
    response.get("usage").and_then(counts_of)
}

/// Os números de um objeto `usage`; `null` (pedaço do streaming antes do fim) não é `usage`.
pub(crate) fn counts_of(usage: &Value) -> Option<Counts> {
    if !usage.is_object() {
        return None;
    }
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let details = &usage["prompt_tokens_details"];
    Some(Counts {
        input: number(&usage["prompt_tokens"]),
        output: number(&usage["completion_tokens"]),
        cache_write: number(&details["cache_write_tokens"]),
        cache_read: number(&details["cached_tokens"]),
    })
}

/// O modelo que respondeu; sem ele, o do pedido.
pub fn model_of(response: &Value, asked: Option<&str>) -> String {
    response["model"].as_str().filter(|m| !m.trim().is_empty()).or(asked).unwrap_or("").trim().to_owned()
}

/// Quatro primeiros e quatro últimos caracteres; chave curta demais para isso não mostra nada dela.
pub fn mask(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() < 12 {
        return "••••••••".to_owned();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••••••{tail}")
}

fn fingerprint(key: &str) -> String {
    hangar_core::ids::sha256_hex(key.trim().as_bytes())
}

/// O que `GET /api/jev/aux/uso` devolve, no formato combinado com a ferramenta que lê o total.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    #[serde(rename = "chave_mascara")]
    pub key_mask: String,
    #[serde(rename = "inicio_contagem")]
    pub counting_since: u64,
    #[serde(rename = "modelos")]
    pub models: BTreeMap<String, Counts>,
}

#[derive(Default, Serialize, Deserialize)]
struct Doc {
    /// Impressão SHA-256 da chave, nunca a chave.
    #[serde(rename = "chave", default)]
    key_print: String,
    #[serde(rename = "chave_mascara", default)]
    key_mask: String,
    #[serde(rename = "inicio_contagem", default)]
    counting_since: u64,
    #[serde(rename = "modelos", default)]
    models: BTreeMap<String, Counts>,
}

impl Doc {
    fn report(self) -> Report {
        Report { key_mask: self.key_mask, counting_since: self.counting_since, models: self.models }
    }
}

pub fn path(home: &Path) -> PathBuf {
    home.join(".hangar").join("jev-aux-usage.json")
}

/// Soma uma resposta à chave `key`; chave diferente da gravada começa a contagem de novo em `now`.
pub fn record(home: &Path, key: &str, model: &str, counts: Counts, now: u64) -> io::Result<()> {
    update(home, key, now, |doc| {
        doc.models.entry(model.to_owned()).or_default().add(counts);
        true
    })
    .map(drop)
}

/// O total da chave `key`. Chave trocada desde a última soma zera e grava o novo início, para o início não
/// andar a cada leitura.
pub fn report(home: &Path, key: &str, now: u64) -> io::Result<Report> {
    update(home, key, now, |_| false).map(Doc::report)
}

/// `change` diz se mudou o documento; só então (ou com a chave trocada) ele é regravado.
fn update(home: &Path, key: &str, now: u64, change: impl FnOnce(&mut Doc) -> bool) -> io::Result<Doc> {
    let path = path(home);
    std::fs::create_dir_all(path.parent().ok_or_else(|| io::Error::other("sem pasta"))?)?;
    // Chamadas em paralelo (navegador e Computer Use): a leitura e a gravação de cada uma não se intercalam.
    let _lock = hangar_core::fs::lock_file(&path.with_extension("lock"))?;
    let print = fingerprint(key);
    let mut doc = match hangar_core::fs::read_replaced(&path) {
        Ok(raw) => serde_json::from_slice::<Doc>(&raw).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Doc::default(),
        Err(error) => return Err(error),
    };
    let fresh = doc.key_print != print;
    if fresh {
        doc = Doc { key_print: print, key_mask: mask(key), counting_since: now, models: BTreeMap::new() };
    }
    if change(&mut doc) || fresh {
        let bytes = serde_json::to_vec(&doc).map_err(io::Error::other)?;
        hangar_core::fs::atomic_write(&path, &bytes)?;
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "chave-de-exemplo-0123456789";

    fn counts(input: u64, output: u64, write: u64, read: u64) -> Counts {
        Counts { input, output, cache_write: write, cache_read: read }
    }

    #[test]
    fn usage_reads_prompt_completion_and_both_cache_fields() {
        let openrouter = json!({"model": "m", "usage": {"prompt_tokens": 1300, "completion_tokens": 40,
            "prompt_tokens_details": {"cached_tokens": 900, "cache_write_tokens": 300}}});
        assert_eq!(usage_of(&openrouter), Some(counts(1300, 40, 300, 900)));
        let anthropic = json!({"usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15, "prompt_tokens_details": null}});
        assert_eq!(usage_of(&anthropic), Some(counts(12, 3, 0, 0)), "sem os campos, o cache é 0");
        assert_eq!(usage_of(&json!({"usage": null})), None);
        assert_eq!(usage_of(&json!({"choices": []})), None);
    }

    #[test]
    fn model_comes_from_the_response_then_the_request() {
        assert_eq!(model_of(&json!({"model": "claude-haiku-5-5"}), Some("pedido")), "claude-haiku-5-5");
        assert_eq!(model_of(&json!({"model": ""}), Some("pedido")), "pedido");
        assert_eq!(model_of(&json!({}), None), "");
    }

    #[test]
    fn mask_shows_only_four_and_four() {
        assert_eq!(mask(KEY), "chav••••••••6789");
        assert_eq!(mask("curta-123"), "••••••••", "chave curta não aparece nem em parte");
        assert!(!mask(KEY).contains("exemplo"));
    }

    #[test]
    fn records_sum_per_model_and_survive_a_reread() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), KEY, "a", counts(10, 2, 1, 4), 100).unwrap();
        record(home.path(), KEY, "a", counts(5, 1, 0, 2), 200).unwrap();
        record(home.path(), KEY, "b", counts(7, 7, 7, 7), 300).unwrap();
        let report = report(home.path(), KEY, 400).unwrap();
        assert_eq!(report.counting_since, 100, "o início é o da primeira soma desta chave");
        assert_eq!(report.key_mask, "chav••••••••6789");
        assert_eq!(report.models["a"], counts(15, 3, 1, 6));
        assert_eq!(report.models["b"], counts(7, 7, 7, 7));
        let raw = std::fs::read_to_string(path(home.path())).unwrap();
        assert!(!raw.contains(KEY), "a chave inteira nunca vai ao arquivo: {raw}");
    }

    #[test]
    fn another_key_zeroes_the_totals_and_starts_a_new_count() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), KEY, "a", counts(10, 2, 0, 0), 100).unwrap();
        let fresh = report(home.path(), "outra-chave-de-exemplo-99", 500).unwrap();
        assert_eq!(fresh.counting_since, 500);
        assert!(fresh.models.is_empty());
        assert_eq!(report(home.path(), "outra-chave-de-exemplo-99", 900).unwrap().counting_since, 500, "ler de novo não anda o início");
        assert!(report(home.path(), KEY, 1000).unwrap().models.is_empty(), "voltar à chave antiga também começa do zero");
    }

    #[test]
    fn unreadable_file_is_an_error_and_is_not_overwritten() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(path(home.path()).parent().unwrap()).unwrap();
        std::fs::write(path(home.path()), b"{\"modelos\": [").unwrap();
        assert!(report(home.path(), KEY, 1).is_err());
        assert!(record(home.path(), KEY, "a", counts(1, 1, 1, 1), 1).is_err());
        assert_eq!(std::fs::read(path(home.path())).unwrap(), b"{\"modelos\": [");
    }
}
