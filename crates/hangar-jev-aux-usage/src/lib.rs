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

pub use proxy::{ProxyAccess, ROUTE, is_proxy_url, proxy_token, token_matches};
pub use scan::StreamScan;

/// Os quatro números de um modelo, como o provedor manda: `entrada` é o `prompt_tokens` cru (já inclui o cache lido).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub entrada: u64,
    pub saida: u64,
    pub cache_escrita: u64,
    pub cache_leitura: u64,
}

impl Counts {
    fn add(&mut self, other: Counts) {
        self.entrada = self.entrada.saturating_add(other.entrada);
        self.saida = self.saida.saturating_add(other.saida);
        self.cache_escrita = self.cache_escrita.saturating_add(other.cache_escrita);
        self.cache_leitura = self.cache_leitura.saturating_add(other.cache_leitura);
    }
}

/// O `usage` de uma resposta (ou do pedaço final do streaming). Provedor que não manda os campos de cache
/// (a compatibilidade OpenAI da Anthropic) deixa o cache em 0.
pub fn usage_of(response: &Value) -> Option<Counts> {
    let usage = response.get("usage").filter(|u| u.is_object())?;
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let details = &usage["prompt_tokens_details"];
    Some(Counts {
        entrada: number(&usage["prompt_tokens"]),
        saida: number(&usage["completion_tokens"]),
        cache_escrita: number(&details["cache_write_tokens"]),
        cache_leitura: number(&details["cached_tokens"]),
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
    hex(ring::digest::digest(&ring::digest::SHA256, key.trim().as_bytes()).as_ref())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// O que `GET /api/jev/aux/uso` devolve, no formato combinado com a ferramenta que lê o total.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub chave_mascara: String,
    pub inicio_contagem: u64,
    pub modelos: BTreeMap<String, Counts>,
}

#[derive(Default, Serialize, Deserialize)]
struct Doc {
    #[serde(default)]
    chave: String,
    #[serde(default)]
    chave_mascara: String,
    #[serde(default)]
    inicio_contagem: u64,
    #[serde(default)]
    modelos: BTreeMap<String, Counts>,
}

impl Doc {
    fn report(self) -> Report {
        Report { chave_mascara: self.chave_mascara, inicio_contagem: self.inicio_contagem, modelos: self.modelos }
    }
}

pub fn path(home: &Path) -> PathBuf {
    home.join(".hangar").join("jev-aux-usage.json")
}

/// Soma uma resposta à chave `key`; chave diferente da gravada começa a contagem de novo em `now`.
pub fn record(home: &Path, key: &str, model: &str, counts: Counts, now: u64) -> io::Result<()> {
    update(home, key, now, |doc| doc.modelos.entry(model.to_owned()).or_default().add(counts)).map(drop)
}

/// O total da chave `key`. Chave trocada desde a última soma zera e grava o novo início, para o início não
/// andar a cada leitura.
pub fn report(home: &Path, key: &str, now: u64) -> io::Result<Report> {
    update(home, key, now, |_| ()).map(Doc::report)
}

fn update(home: &Path, key: &str, now: u64, change: impl FnOnce(&mut Doc)) -> io::Result<Doc> {
    let path = path(home);
    std::fs::create_dir_all(path.parent().ok_or_else(|| io::Error::other("sem pasta"))?)?;
    // Chamadas em paralelo (navegador e Computer Use): a leitura e a gravação de cada uma não se intercalam.
    let lock = std::fs::OpenOptions::new().read(true).append(true).create(true).open(path.with_extension("lock"))?;
    lock.lock()?;
    let print = fingerprint(key);
    let mut doc = match hangar_core::fs::read_replaced(&path) {
        Ok(raw) => serde_json::from_slice::<Doc>(&raw).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Doc::default(),
        Err(error) => return Err(error),
    };
    let fresh = doc.chave != print;
    if fresh {
        doc = Doc { chave: print, chave_mascara: mask(key), inicio_contagem: now, modelos: BTreeMap::new() };
    }
    let before = serde_json::to_vec(&doc.modelos).map_err(io::Error::other)?;
    change(&mut doc);
    if fresh || serde_json::to_vec(&doc.modelos).map_err(io::Error::other)? != before {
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

    fn counts(entrada: u64, saida: u64, escrita: u64, leitura: u64) -> Counts {
        Counts { entrada, saida, cache_escrita: escrita, cache_leitura: leitura }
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
        assert_eq!(report.inicio_contagem, 100, "o início é o da primeira soma desta chave");
        assert_eq!(report.chave_mascara, "chav••••••••6789");
        assert_eq!(report.modelos["a"], counts(15, 3, 1, 6));
        assert_eq!(report.modelos["b"], counts(7, 7, 7, 7));
        let raw = std::fs::read_to_string(path(home.path())).unwrap();
        assert!(!raw.contains(KEY), "a chave inteira nunca vai ao arquivo: {raw}");
    }

    #[test]
    fn another_key_zeroes_the_totals_and_starts_a_new_count() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), KEY, "a", counts(10, 2, 0, 0), 100).unwrap();
        let fresh = report(home.path(), "outra-chave-de-exemplo-99", 500).unwrap();
        assert_eq!(fresh.inicio_contagem, 500);
        assert!(fresh.modelos.is_empty());
        assert_eq!(report(home.path(), "outra-chave-de-exemplo-99", 900).unwrap().inicio_contagem, 500, "ler de novo não anda o início");
        assert!(report(home.path(), KEY, 1000).unwrap().modelos.is_empty(), "voltar à chave antiga também começa do zero");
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
