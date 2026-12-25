//! Esforço da sessão Claude na linha da lista, pela ordem de `choices`, sem ler transcript na rodada: a
//! leitura do `/effort` no transcript roda numa thread própria, só quando a versão do arquivo muda, e a
//! linha mostra a última leitura até a nova ficar pronta.
use hangar_api::session::SessionRow;
use hangar_transcript::effort::Scan;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use super::choices::{self, Inputs};
use super::procs::ProcessView;

#[derive(Default)]
struct Entry {
    scan: Scan,
    /// Leitura pedida e ainda não feita: no máximo uma por transcript na fila.
    busy: bool,
}

#[derive(Default)]
pub(crate) struct SessionEfforts {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    jobs: OnceLock<Option<Mutex<mpsc::Sender<String>>>>,
    /// Esforço do ambiente e da linha de comando do agente, por (pid, nascimento): não muda na vida dele.
    process: Mutex<HashMap<i64, (Option<f64>, Option<String>)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn version(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl SessionEfforts {
    fn jobs(&self) -> Option<&Mutex<mpsc::Sender<String>>> {
        self.jobs.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<String>();
            let entries = self.entries.clone();
            let spawned = std::thread::Builder::new().name("lista-esforco".into()).spawn(move || {
                for transcript in receiver {
                    let Some(previous) = lock(&entries).get(&transcript).map(|entry| entry.scan.clone()) else { continue };
                    let mut unmatched = Vec::new();
                    let scan = match previous.advance(Path::new(&transcript), &mut unmatched) {
                        Ok(scan) => Some(scan),
                        Err(error) => {
                            if error.kind() != std::io::ErrorKind::NotFound && hangar_core::warn_limit::allow(None, "session_effort_transcript_unreadable") {
                                tracing::warn!(code = "session_effort_transcript_unreadable", kind = ?error.kind(), "transcript ilegível para o esforço");
                            }
                            None
                        }
                    };
                    for text in unmatched {
                        tracing::warn!(code = "session_effort_unmatched", output = %text, "saída do /effort ou do /model sem esforço reconhecível");
                    }
                    if let Some(entry) = lock(&entries).get_mut(&transcript) {
                        if let Some(scan) = scan { entry.scan = scan; }
                        entry.busy = false;
                    }
                }
            });
            match spawned {
                Ok(_) => Some(Mutex::new(sender)),
                Err(error) => {
                    tracing::warn!(code = "session_effort_transcript_unreadable", %error, "lista: thread do esforço não subiu");
                    None
                }
            }
        }).as_ref()
    }

    /// `whole`: a rodada inteira, que também esquece os transcripts e processos que saíram da lista.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill(&self, rows: &mut [SessionRow], whole: bool, pids: &HashMap<String, u32>, procs: &dyn ProcessView,
                       config_dirs: &[PathBuf], now: f64, headless: Option<&BTreeMap<String, Value>>) {
        let jobs = self.jobs();
        let mut live = HashSet::new();
        let mut live_pids = HashSet::new();
        for row in rows.iter_mut().filter(|row| matches!(row.provider.as_str(), "claude" | "opencode")) {
            if super::facts::from_runtime(row) {
                // Sem terminal o esforço é o da vista viva; statusline e transcript seriam de outra hora.
                row.effort = headless.and_then(|views| views.get(&row.name))
                    .and_then(|snapshot| snapshot["view"]["effort"].as_str()).filter(|e| !e.is_empty()).map(str::to_owned);
                continue;
            }
            let pid = pids.get(&row.name).map(|pid| i64::from(*pid));
            // Vivo mesmo quando outra fonte responde antes: senão o cache do processo seria esquecido e refeito.
            if let Some(pid) = pid { live_pids.insert(pid); }
            let birth = pid.and_then(|pid| procs.start_time(pid));
            let stem = row.jsonl.as_deref().and_then(|j| Path::new(j).file_stem()).and_then(|s| s.to_str()).map(str::to_owned);
            let inputs = Inputs { conversation: stem.as_deref(), config_dirs, now, life_start: birth, ..Default::default() };
            let jsonl = row.jsonl.clone().filter(|jsonl| !jsonl.is_empty());
            if let Some(jsonl) = &jsonl { live.insert(jsonl.clone()); }
            let transcript = || {
                let jsonl = jsonl?;
                let mut entries = lock(&self.entries);
                let entry = entries.entry(jsonl.clone()).or_default();
                if entry.scan.version() != version(Path::new(&jsonl)) && !entry.busy
                    && jobs.is_some_and(|jobs| lock(jobs).send(jsonl.clone()).is_ok()) {
                    entry.busy = true;
                }
                entry.scan.choice_since(birth).map(|choice| choice.map(str::to_owned))
            };
            let process = || {
                let pid = pid?;
                let mut cache = lock(&self.process);
                match cache.get(&pid) {
                    Some((seen, effort)) if *seen == birth => effort.clone(),
                    // Leitura que falhou não fica guardada: a próxima rodada tenta de novo.
                    _ => choices::process_effort(procs, pid).ok().inspect(|effort| { cache.insert(pid, (birth, effort.clone())); }).flatten(),
                }
            };
            row.effort = choices::pick(choices::sidecar(&inputs), transcript, process, None).effort;
        }
        if whole {
            lock(&self.entries).retain(|transcript, entry| live.contains(transcript) || entry.busy);
            lock(&self.process).retain(|pid, _| live_pids.contains(pid));
        }
    }
}
