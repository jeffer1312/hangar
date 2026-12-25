//! Custo da sessão Claude na linha da lista, calculado pelo servidor (transcript × tarifas), sem
//! depender do texto da statusline.
//!
//! O índice é SQLite e pode esperar a varredura dos custos: a conta roda numa thread própria, uma
//! por vez, e a linha mostra o último valor calculado até a versão nova dos arquivos ficar pronta.

use crate::costs::collect::Collector;
use hangar_api::session::SessionRow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use super::facts_files::FileKey;

/// Transcript e subagentes com tamanho e mtime: muda quando qualquer um deles muda.
type Version = Vec<(PathBuf, Option<FileKey>)>;

#[derive(Default)]
struct Entry {
    /// Versão dos arquivos que deu `cost`.
    done: Option<Version>,
    cost: Option<f64>,
    /// Conta pedida e ainda não feita: no máximo uma por transcript na fila.
    busy: bool,
    /// Depois de uma falha (índice ainda não pronto, SQLite ocupado), a próxima tentativa só a partir daqui.
    retry_at: Option<std::time::Instant>,
    /// Quando `cost` foi calculado.
    computed_at: Option<std::time::Instant>,
    /// A versão da pasta dos subagentes e os arquivos listados nela.
    listed: Option<(Option<FileKey>, Vec<PathBuf>)>,
}

#[derive(Default)]
pub(crate) struct SessionCosts {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    jobs: OnceLock<Mutex<mpsc::Sender<(String, Version)>>>,
}

const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(30);
/// A tarifa muda sem o transcript mudar.
const RATES_AGE: std::time::Duration = std::time::Duration::from_secs(600);
/// Sessão trabalhando grava o transcript sem parar, e cada conta reescreve as linhas dele no índice.
const GROWTH_AGE: std::time::Duration = std::time::Duration::from_secs(15);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn version(files: &[PathBuf]) -> Version {
    files.iter().map(|path| {
        let key = std::fs::metadata(path).ok().and_then(|m| super::facts_files::file_key(&m));
        (path.clone(), key)
    }).collect()
}

/// Os arquivos da sessão, relistados só quando a pasta dos subagentes muda (ou mudou há pouco: o mtime não
/// separa duas escritas no mesmo instante).
fn files<'a>(listed: &'a mut Option<(Option<FileKey>, Vec<PathBuf>)>, transcript: &Path) -> &'a [PathBuf] {
    let dir = std::fs::metadata(transcript.with_extension("").join("subagents")).ok();
    let key = dir.as_ref().and_then(super::facts_files::file_key);
    let racy = key.is_some_and(|(modified, _)| modified.elapsed().is_ok_and(|age| age < super::facts_files::RACY_WINDOW));
    if racy || listed.as_ref().is_none_or(|(seen, _)| *seen != key) {
        *listed = Some((key, crate::costs::claude::session_files(transcript)));
    }
    listed.as_ref().map_or(&[], |(_, files)| files.as_slice())
}

impl SessionCosts {
    /// Uma vez, na montagem do estado. Sem coletor a linha fica sem o campo, e o app lê a statusline.
    pub(crate) fn bind(&self, collector: Arc<Collector>) {
        self.bind_notifying(collector, None);
    }

    /// `computed` recebe um aviso a cada conta guardada.
    fn bind_notifying(&self, collector: Arc<Collector>, computed: Option<mpsc::Sender<()>>) {
        let (sender, receiver) = mpsc::channel::<(String, Version)>();
        if self.jobs.set(Mutex::new(sender)).is_err() { return; }
        let entries = self.entries.clone();
        let spawned = std::thread::Builder::new().name("lista-custo".into()).spawn(move || {
            for (transcript, version) in receiver {
                let result = crate::costs::session_cost::claude(&collector, Path::new(&transcript));
                if let Err(error) = &result && crate::warn_limit::allow(None, "list_session_cost_failed") {
                    tracing::warn!(code = "list_session_cost_failed", %error, "lista: custo da sessão Claude indisponível; a linha fica com o último valor");
                }
                if let Some(entry) = lock(&entries).get_mut(&transcript) {
                    entry.busy = false;
                    match result {
                        Ok(cost) if cost.missing_models.is_empty() =>
                            (entry.done, entry.cost, entry.retry_at, entry.computed_at) =
                                (Some(version), cost.cost_usd.filter(|value| value.is_finite()), None, Some(std::time::Instant::now())),
                        // Falha passageira ou modelo ainda sem tarifa (a tabela chega depois) não apaga o custo nem
                        // marca a versão como feita: a conta volta depois.
                        _ => entry.retry_at = Some(std::time::Instant::now() + RETRY_AFTER),
                    }
                }
                if let Some(computed) = &computed { let _ = computed.send(()); }
            }
        });
        if let Err(error) = spawned {
            tracing::warn!(code = "list_session_cost_failed", %error, "lista: thread do custo da sessão não subiu");
        }
    }

    /// `whole`: a rodada inteira, que também esquece os transcripts que saíram da lista.
    pub(crate) fn fill(&self, rows: &mut [SessionRow], whole: bool) {
        self.fill_at(rows, whole, std::time::Instant::now());
    }

    fn fill_at(&self, rows: &mut [SessionRow], whole: bool, now: std::time::Instant) {
        let Some(jobs) = self.jobs.get() else { return };
        let jobs = lock(jobs);
        let mut entries = lock(&self.entries);
        let mut live = HashSet::new();
        for row in rows.iter_mut().filter(|row| row.provider == "claude") {
            // Motor: a tarifa da Anthropic não vale para o modelo do provedor; a statusline também esconde o 💵.
            if row.engine.as_deref().is_some_and(|engine| !engine.is_empty()) { continue; }
            let Some(transcript) = row.jsonl.clone().filter(|jsonl| !jsonl.is_empty()) else { continue };
            let entry = entries.entry(transcript.clone()).or_default();
            let version = version(files(&mut entry.listed, Path::new(&transcript)));
            // Transcript ainda não gravado (ou apagado): sem custo, e a versão nova pede a conta quando ele aparecer.
            if version.first().is_some_and(|(_, key)| key.is_none())
                && matches!(std::fs::metadata(&transcript), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                row.cost_usd = None;
                live.insert(transcript);
                continue;
            }
            let waiting = entry.retry_at.is_some_and(|at| now < at);
            // O transcript que parou antes do prazo segue diferente de `done`: a rodada seguinte a ele pede a conta final.
            // Sem valor anterior para mostrar, a primeira resposta da sessão não espera.
            let limit = if entry.done.as_ref() == Some(&version) { RATES_AGE }
                else if entry.cost.is_some() { GROWTH_AGE } else { std::time::Duration::ZERO };
            let stale = entry.computed_at.is_none_or(|at| now.saturating_duration_since(at) >= limit);
            if stale && !entry.busy && !waiting && jobs.send((transcript.clone(), version)).is_ok() {
                entry.busy = true;
            }
            row.cost_usd = entry.cost;
            live.insert(transcript);
        }
        if whole { entries.retain(|transcript, _| live.contains(transcript)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::costs::collect::{CollectError, Scopes, ScopeSource};
    use serde_json::json;

    struct NoScopes;
    impl ScopeSource for NoScopes {
        fn fetch(&self) -> Result<Scopes, CollectError> { Err(CollectError::NoScopes) }
    }

    fn assistant(id: &str, usage: serde_json::Value) -> String {
        format!("{}\n", json!({"type": "assistant", "timestamp": "2026-10-01T12:00:00Z", "cwd": "/repo", "requestId": id,
            "message": {"id": id, "model": "claude-opus-5", "usage": usage}}))
    }

    fn row(name: &str, transcript: &Path, engine: Option<&str>) -> SessionRow {
        serde_json::from_value(json!({"name": name, "provider": "claude", "jsonl": transcript, "engine": engine})).unwrap()
    }

    #[test]
    fn row_gets_server_cost_of_transcript_and_subagents_and_follows_growth_but_not_engine() {
        let dir = tempfile::tempdir().unwrap();
        let pricing = dir.path().join("pricing");
        std::fs::create_dir_all(&pricing).unwrap();
        std::fs::write(pricing.join("models.dev.json"), json!({"modelos": {
            "claude-opus-5": {"input": 5, "output": 25, "cache_write": 6.25, "cache_read": 0.5, "provider": "anthropic"}
        }}).to_string()).unwrap();
        let transcript = dir.path().join("projects/-repo/s1.jsonl");
        std::fs::create_dir_all(dir.path().join("projects/-repo/s1/subagents")).unwrap();
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        let collector = Arc::new(Collector::new(dir.path().join("index"), pricing, dir.path().join("areas.json"), Arc::new(NoScopes)));

        let costs = SessionCosts::default();
        let mut rows = vec![row("s", &transcript, None), row("motor", &transcript, Some("kimi"))];
        costs.fill(&mut rows, true);
        assert!(rows.iter().all(|r| r.cost_usd.is_none()), "sem coletor ligado, sem campo");

        let (computed, done) = mpsc::channel();
        costs.bind_notifying(collector, Some(computed));
        costs.fill(&mut rows, true);
        done.recv().expect("a thread da conta terminou sem guardar");
        let asked = || lock(&costs.entries)[transcript.to_str().unwrap()].busy;
        let due = || lock(&costs.entries)[transcript.to_str().unwrap()].computed_at.unwrap() + GROWTH_AGE;

        std::fs::write(&transcript, assistant("a", json!({"input_tokens": 1_000_000, "output_tokens": 0}))).unwrap();
        std::fs::write(dir.path().join("projects/-repo/s1/subagents/agent-x.jsonl"),
            assistant("b", json!({"input_tokens": 0, "output_tokens": 1_000_000}))).unwrap();
        // No instante da conta anterior: sem custo ainda, a primeira resposta não espera o prazo.
        costs.fill_at(&mut rows, true, due() - GROWTH_AGE);
        assert_eq!(rows[0].cost_usd, None, "a conta não roda na rodada");
        done.recv().expect("a thread da conta terminou sem guardar");
        costs.fill(&mut rows, true);
        assert_eq!(rows[0].cost_usd, Some(30.0), "transcript 5 + subagente 25");
        assert_eq!(rows[1].cost_usd, None, "sessão de motor fica sem o campo");

        let mut grown = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
        std::io::Write::write_all(&mut grown, assistant("c", json!({"input_tokens": 1_000_000, "output_tokens": 0})).as_bytes()).unwrap();
        drop(grown);
        costs.fill_at(&mut rows, true, due() - std::time::Duration::from_millis(1));
        assert!(!asked(), "o transcript cresceu, mas a conta anterior é recente");
        costs.fill_at(&mut rows, true, due());
        assert_eq!(rows[0].cost_usd, Some(30.0), "até a conta nova, o valor anterior");
        done.recv().expect("a thread da conta terminou sem guardar");
        costs.fill(&mut rows, true);
        assert_eq!(rows[0].cost_usd, Some(35.0));

        let mut unpriced = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
        std::io::Write::write_all(&mut unpriced, format!("{}\n", json!({"type": "assistant", "timestamp": "2026-10-01T12:00:00Z",
            "requestId": "d", "message": {"id": "d", "model": "modelo-sem-tarifa", "usage": {"input_tokens": 10}}})).as_bytes()).unwrap();
        drop(unpriced);
        costs.fill_at(&mut rows, true, due());
        done.recv().expect("a thread da conta terminou sem guardar");
        costs.fill(&mut rows, true);
        assert_eq!(rows[0].cost_usd, Some(35.0), "modelo sem tarifa não apaga o custo");
    }

    #[test]
    fn row_of_a_transcript_not_written_yet_does_not_ask_for_the_cost() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("projects/-repo/novo.jsonl");
        let collector = Arc::new(Collector::new(dir.path().join("index"), dir.path().join("pricing"), dir.path().join("areas.json"), Arc::new(NoScopes)));
        let costs = SessionCosts::default();
        costs.bind(collector);
        let mut rows = vec![row("nova", &transcript, None)];
        lock(&costs.entries).entry(transcript.to_str().unwrap().to_owned()).or_default().cost = Some(1.0);
        costs.fill(&mut rows, true);
        assert_eq!(rows[0].cost_usd, None, "transcript apagado não mostra o custo de antes");
        let entries = lock(&costs.entries);
        let entry = &entries[transcript.to_str().unwrap()];
        // Os três mudam juntos sob a trava quando a conta roda: com a conta pedida, um deles fica marcado.
        assert!(!entry.busy && entry.done.is_none() && entry.retry_at.is_none(), "sem transcript, nenhuma conta pedida");
    }
}
