//! O registro das sessões caídas: em memória atrás de `MAP`, espelhado em `~/.hangar/fallen-sessions.json`.
//! As rotas do Reabrir e do Dispensar e a leitura do journal ficam em `fallen`.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hangar_api::session::SessionRow;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::AgentProvider;
use super::restore_snapshot::Entry;

pub const FILE: &str = "fallen-sessions.json";
pub const OOM: &str = "terminal_out_of_memory";
pub const OTHER: &str = "terminal_died";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fallen {
    /// A chave do spec (`session-specs/<key>.json`).
    pub key: String,
    pub provider: AgentProvider,
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// A pasta do spec, para a linha da lista.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub died_at: f64,
    /// O `<r>` de `Failed with result '<r>'` (`oom-kill`, …), `psmux_orphan`, ou `terminal_died` sem a linha.
    pub cause: String,
    /// O servidor do psmux que perdeu a ficha e segue de pé: Reabrir e Dispensar o encerram antes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_birth: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphan_descendants: Vec<(u32, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_transcript: Option<String>,
    /// O convidado com login dono da sessão quando ela caiu (`restore::Entry::guest`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<String>,
}

impl Fallen {
    /// O problema da linha na lista.
    pub fn problem(&self) -> &'static str { if self.cause == "oom-kill" { OOM } else { OTHER } }

    /// A entrada da fotografia com que o restore a reabre.
    pub fn entry(&self, name: &str) -> Entry {
        Entry { name: name.to_owned(), provider: self.provider, conversation: self.conversation.clone(),
            transcript: self.orphan_transcript.clone(), permission_mode: self.permission_mode.clone(), missing_since: None, unit: None,
            turn_open: false, last_line: None, guest: self.guest.clone() }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored { version: u32, sessions: BTreeMap<String, Fallen> }

/// O mapa e a pasta de onde veio: outra pasta (os testes) relê do disco.
static MAP: std::sync::Mutex<Option<(PathBuf, BTreeMap<String, Fallen>)>> = std::sync::Mutex::new(None);

fn path(home: &Path) -> PathBuf { home.join(".hangar").join(FILE) }

/// Ausente = vazio; ilegível também, com aviso.
fn load(home: &Path) -> BTreeMap<String, Fallen> {
    match std::fs::read(path(home)) {
        Ok(raw) => serde_json::from_slice::<Stored>(&raw).map(|s| s.sessions).unwrap_or_else(|error| {
            tracing::warn!(code = "fallen_unreadable", error = &error as &dyn std::error::Error, "registro das sessões caídas ilegível; começa vazio");
            BTreeMap::new()
        }),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "fallen_unreadable", kind = ?error.kind(), "registro das sessões caídas ilegível");
            }
            BTreeMap::new()
        }
    }
}

/// Aplica `change` sob a trava; `true` dele grava o arquivo, ainda sob a trava.
fn with<T>(home: &Path, change: impl FnOnce(&mut BTreeMap<String, Fallen>) -> (T, bool)) -> T {
    with_persisted(home, change).0
}

fn with_persisted<T>(home: &Path, change: impl FnOnce(&mut BTreeMap<String, Fallen>) -> (T, bool)) -> (T, bool) {
    let mut guard = MAP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.as_ref().is_some_and(|(from, _)| from != home) { *guard = None; }
    let (_, map) = guard.get_or_insert_with(|| (home.to_owned(), load(home)));
    let (out, changed) = change(map);
    if changed {
        let stored = Stored { version: 1, sessions: map.clone() };
        let written = std::fs::create_dir_all(home.join(".hangar"))
            .and_then(|()| crate::runtime::queue::atomic_write(&path(home), &serde_json::to_vec_pretty(&stored)?));
        if let Err(error) = written {
            tracing::warn!(code = "fallen_unwritten", kind = ?error.kind(), "registro das sessões caídas não gravado; vale até o restart");
            return (out, false);
        }
    }
    (out, true)
}

/// O motivo do `session.end` do Claude quando a pessoa sai pelo próprio agente (`/exit`, Ctrl+D). O pane
/// derrubado (SIGHUP, SIGTERM) chega como `other`.
pub const USER_EXIT: &str = "prompt_input_exit";

/// Quando cada nome avisou a saída pela pessoa. À parte do estado do plugin (`plugin::Store`), que a morte da
/// sessão apaga antes de o laço do restore ver a sumida.
static LEFT: std::sync::Mutex<BTreeMap<String, (std::time::Instant, String)>> = std::sync::Mutex::new(BTreeMap::new());

/// Cada estado que o plugin manda: `fim` com `USER_EXIT` marca a saída daquela vida (a chave da sessão); qualquer
/// outro a desfaz.
pub fn note_state(name: &str, key: &str, state: &str, reason: Option<&str>) {
    let mut left = LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    left.retain(|_, (at, _)| at.elapsed() < LEFT_FOR);
    if state == "fim" && reason == Some(USER_EXIT) { left.insert(name.to_owned(), (std::time::Instant::now(), key.to_owned())); } else { left.remove(name); }
}

/// A sessão sumida foi encerrada pela pessoa: a marca é do Claude, de perto da saída e da mesma vida. A chave
/// atravessa o `/clear` e o `/resume`, que trocam a conversa; a sessão nova com o nome nasce com outra.
pub fn left_by_user(name: &str, provider: AgentProvider, key: &str) -> bool {
    provider == AgentProvider::Claude && LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name)
        .is_some_and(|(at, left)| at.elapsed() < LEFT_FOR && left == key)
}

const LEFT_FOR: Duration = Duration::from_secs(300);

pub fn get(home: &Path, name: &str) -> Option<Fallen> { with(home, |map| (map.get(name).cloned(), false)) }

#[cfg(windows)]
pub(super) fn remember_orphan_descendants(home: &Path, name: &str, expected: &Fallen, descendants: &[(u32, u64)]) -> bool {
    let (matched, saved) = with_persisted(home, |map| {
        let Some(row) = map.get_mut(name).filter(|row| *row == expected) else { return (false, false); };
        row.orphan_descendants = descendants.to_vec();
        (true, true)
    });
    matched && saved
}

#[cfg(test)]
fn insert(home: &Path, name: &str, fallen: Fallen) {
    with(home, |map| ((), map.insert(name.to_owned(), fallen.clone()).as_ref() != Some(&fallen)));
}

/// Grava só se o nome não foi fechado de propósito desde `since`. Conferido sob a trava do mapa: o `forget`
/// marca antes de remover, então ou ele vê o registro e o tira, ou a gravação vê a marca e desiste.
pub fn insert_unless_forgotten(home: &Path, name: &str, since: std::time::Instant, fallen: Fallen) -> bool {
    let cause = fallen.problem();
    let (inserted, new) = with(home, |map| {
        if forgotten_since(name, since) { return ((false, false), false); }
        // O órfão do psmux guarda o pid que o Reabrir e o Dispensar encerram: a morte comum do pane não o troca.
        if fallen.cause != super::orphans::CAUSE && map.get(name).is_some_and(|old| old.cause == super::orphans::CAUSE) {
            return ((false, false), false);
        }
        let changed = map.insert(name.to_owned(), fallen.clone()).as_ref() != Some(&fallen);
        ((true, changed), changed)
    });
    // Só a queda nova: a mesma relida não conta de novo.
    if new && let Some(telemetry) = crate::telemetry_hooks::installed() {
        use hangar_telemetry::events::{Code, Dims, Event};
        telemetry.count(Event::SessionFallen, Dims::new().with("cause", Code::fixed(cause)), 1);
        // O contador não sai do aparelho; o registro leva a hora e o retrato da máquina (memória, swap, carga).
        if let Some(health) = health_cause(&fallen.cause) {
            crate::telemetry_hooks::report_health("terminal_fallen", health, hangar_usage_diary::Severity::Error, None,
                vec![("provider", fallen.provider.name().to_owned()), ("surface", "terminal".to_owned())], None);
        }
    }
    inserted
}

/// O relatório de erro só sai com a queda que o journal provou: sem a linha, a sumida pode ser a saída normal de
/// um agente que não avisa (o `/quit` do Codex).
fn health_cause(cause: &str) -> Option<&'static str> {
    match cause { "oom-kill" => Some("out_of_memory"), OTHER => None, _ => Some("died") }
}

pub fn remember_provider_switch(home: &Path, name: &str, fallen: Fallen) -> bool {
    with_persisted(home, |map| {
        map.insert(name.to_owned(), fallen);
        ((), true)
    }).1
}

pub fn remove(home: &Path, name: &str) -> Option<Fallen> {
    with(home, |map| { let gone = map.remove(name); let changed = gone.is_some(); (gone, changed) })
}

/// Nome com sessão viva (com ou sem terminal) não está caído: a sessão voltou por outro caminho.
pub fn forget_live(home: &Path, live: &HashSet<String>) {
    with(home, |map| { let before = map.len(); map.retain(|name, _| !live.contains(name)); ((), map.len() != before) });
}

/// As caídas sem sessão viva com o nome, como linhas `dead` da lista que o dono vê. Só na publicação: a foto
/// da lista (`Produced`) segue só com as vivas, que é o que push, grupos e as rotas leem. O registro na
/// memória é o que o laço do restore carregou na subida.
pub fn rows(home: &Path, live: &[&SessionRow]) -> Vec<SessionRow> {
    let names: HashSet<&str> = live.iter().map(|r| r.name.as_str()).collect();
    with(home, |map| (map.iter().filter(|(name, _)| !names.contains(name.as_str())).filter_map(|(name, fallen)| {
        let lifecycle = super::orphans::lifecycle(fallen);
        if fallen.cause == super::orphans::CAUSE && lifecycle.is_none() { return None; }
        let row = json!({"name": name, "provider": fallen.provider.name(), "state": "dead", "problema": fallen.problem(),
            "cwd": fallen.cwd, "last_activity": fallen.died_at, "lifecycle_id": lifecycle});
        serde_json::from_value::<SessionRow>(row)
            .inspect_err(|error| tracing::warn!(code = "fallen_row_invalid", %error, session = %name, "linha da sessão caída não montada"))
            .ok()
    }).collect(), false))
}

/// Quando cada nome foi fechado de propósito pela última vez: a confirmação que começou antes disso não
/// grava (o nome pode ter sido aberto e fechado de novo enquanto o journal era lido).
static FORGOTTEN: std::sync::Mutex<BTreeMap<String, std::time::Instant>> = std::sync::Mutex::new(BTreeMap::new());

pub fn mark_forgotten(name: &str) {
    let now = std::time::Instant::now();
    let mut forgotten = FORGOTTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A confirmação em voo dura no máximo o journal (~20 s): marca mais velha que isso não decide mais nada.
    forgotten.retain(|_, at| now.duration_since(*at) < Duration::from_secs(120));
    forgotten.insert(name.to_owned(), now);
}

fn forgotten_since(name: &str, since: std::time::Instant) -> bool {
    FORGOTTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name).is_some_and(|at| *at >= since)
}

/// Uma queda por falta de memória, para os testes daqui e do `fallen` do servidor.
#[cfg(any(test, feature = "test-support"))]
pub fn oom(key: &str) -> Fallen {
    Fallen { key: key.into(), provider: AgentProvider::Claude, conversation: Some("c1".into()), permission_mode: None,
        cwd: Some("/home/x".into()), died_at: 10.0, cause: "oom-kill".into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: None, guest: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> SessionRow { serde_json::from_value(json!({"name": name, "provider": "claude", "state": "idle"})).unwrap() }

    /// A caída vira linha `dead` com o problema e a pasta; com sessão viva do mesmo nome, nenhuma linha.
    #[test]
    fn a_fallen_session_is_a_dead_row_until_a_live_one_takes_the_name() {
        let home = tempfile::tempdir().unwrap();
        insert(home.path(), "connect", oom("k1"));
        let other = row("outra");
        let dead = rows(home.path(), &[&other]);
        assert_eq!(dead.iter().map(|r| (r.name.as_str(), r.state.as_str(), r.problema.as_deref(), r.cwd.as_deref())).collect::<Vec<_>>(),
            vec![("connect", "dead", Some(OOM), Some("/home/x"))]);
        assert!(rows(home.path(), &[&row("connect")]).is_empty(), "a viva com o nome esconde a caída");
    }

    /// O registro sobrevive ao restart (arquivo) e sai quando a sessão volta viva ou é dispensada.
    #[test]
    fn the_record_survives_a_restart_and_leaves_when_the_name_lives_again() {
        let home = tempfile::tempdir().unwrap();
        insert(home.path(), "a", oom("k1"));
        insert(home.path(), "b", oom("k2"));
        *MAP.lock().unwrap() = None;
        assert_eq!(get(home.path(), "a"), Some(oom("k1")), "relido do arquivo");
        forget_live(home.path(), &HashSet::from(["a".to_owned()]));
        assert_eq!(get(home.path(), "a"), None);
        assert_eq!(remove(home.path(), "b"), Some(oom("k2")));
        *MAP.lock().unwrap() = None;
        assert_eq!(get(home.path(), "b"), None, "relido do arquivo, sem a dispensada");
    }

    /// Dispensada (ou reaberta e fechada) enquanto o journal era lido: a confirmação que começou antes não grava.
    #[test]
    fn a_name_closed_after_the_check_started_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        assert!(insert_unless_forgotten(home.path(), "antes", started, oom("k1")));
        mark_forgotten("depois");
        assert!(!insert_unless_forgotten(home.path(), "depois", started, oom("k2")));
        assert_eq!(get(home.path(), "depois"), None);
        assert_eq!(get(home.path(), "antes"), Some(oom("k1")));
    }

    /// Só a queda que o journal provou vai como erro de saúde: a sumida sem a linha pode ser o `/quit` do Codex.
    #[test]
    fn only_a_fall_the_journal_proved_is_reported_as_an_error() {
        assert_eq!(health_cause("oom-kill"), Some("out_of_memory"));
        assert_eq!(health_cause("signal"), Some("died"));
        assert_eq!(health_cause(OTHER), None);
    }

    /// A morte do pane não troca o registro do servidor do psmux órfão: sem o pid dele o Reabrir não o encerra.
    #[tokio::test(start_paused = true)]
    async fn a_plain_death_does_not_replace_a_psmux_orphan() {
        let home = tempfile::tempdir().unwrap();
        let orphan = Fallen { cause: super::super::orphans::CAUSE.into(), orphan_pid: Some(7), ..oom("k1") };
        let started = tokio::time::Instant::now().into_std();
        assert!(insert_unless_forgotten(home.path(), "orfa", started, orphan.clone()));
        insert_unless_forgotten(home.path(), "orfa", started, Fallen { cause: OTHER.into(), ..oom("k1") });
        assert_eq!(get(home.path(), "orfa"), Some(orphan));
    }

    #[test]
    fn the_problem_tells_memory_from_any_other_failure() {
        let fallen = |cause: &str| Fallen { key: "k".into(), provider: AgentProvider::Claude, conversation: None,
            permission_mode: None, cwd: None, died_at: 0.0, cause: cause.into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: None, guest: None };
        assert_eq!(fallen("oom-kill").problem(), OOM);
        assert_eq!(fallen("signal").problem(), OTHER);
    }
}
