//! O que o render lê do processo (ambiente, pastas, relógio, fuso) e o disparo das cópias destacadas,
//! separados para o teste montar os seus.
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

/// As variáveis que o render e as renovações consultam.
const VARS: &[&str] = &[
    "CP_ENGINE", "CLAUDE_CONFIG_DIR", "TMUX", "TMUX_PANE", "COLUMNS", "CP_STATUSLINE_NO_REFRESH", "CP_SESSION_KEY",
    "KUBECONFIG", "CP_ENGINES_FILE", "PSMUX_DATA_DIR", "USERPROFILE",
];

/// Maior instante que o `Date` do JavaScript representa.
const MAX_DATE_MS: f64 = 8.64e15;

pub(crate) type Spawn = Box<dyn Fn(&[&str]) -> io::Result<()>>;

pub(crate) struct Context {
    pub(crate) home: Option<PathBuf>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) tmp: PathBuf,
    pub(crate) vars: BTreeMap<String, String>,
    pub(crate) now_ms: i64,
    /// Relógio de verdade para o carimbo das cópias destacadas; no teste, `now_ms` parado.
    pub(crate) live: bool,
    pub(crate) zone: Zone,
    /// Sobe `claude-statusline <args>` destacado; o render nunca espera por ele.
    pub(crate) spawn: Spawn,
}

/// Fuso da hora mostrada: o da máquina, ou fixo (segundos a leste de UTC) no teste.
#[derive(Clone, Copy)]
pub(crate) enum Zone {
    Local,
    #[cfg_attr(not(test), allow(dead_code))]
    Fixed(i32),
}

impl Context {
    pub(crate) fn from_process() -> Self {
        let vars = VARS
            .iter()
            .filter_map(|key| std::env::var_os(key).map(|value| ((*key).to_owned(), value.to_string_lossy().into_owned())))
            .collect();
        Self {
            home: std::env::home_dir(),
            cwd: std::env::current_dir().ok(),
            tmp: std::env::temp_dir(),
            vars,
            now_ms: system_ms(),
            live: true,
            zone: Zone::Local,
            spawn: Box::new(crate::spawn::detached),
        }
    }

    /// O valor não vazio: o `process.env.X || …` do script antigo.
    pub(crate) fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// `CLAUDE_CONFIG_DIR`, senão `~/.claude`.
    pub(crate) fn config_dir(&self) -> Option<PathBuf> {
        self.var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(self.home.as_ref()?.join(".claude")))
    }

    /// A hora de agora para carimbar o que a cópia destacada grava depois da rede ou do `git`.
    pub(crate) fn current_ms(&self) -> i64 {
        if self.live { system_ms() } else { self.now_ms }
    }

    pub(crate) fn now_s(&self) -> f64 {
        (self.now_ms as f64 / 1000.0).floor()
    }

    /// Data e hora no fuso da barra para um instante em milissegundos, como o `new Date(ms)`.
    pub(crate) fn local(&self, epoch_ms: f64) -> Option<NaiveDateTime> {
        if !epoch_ms.is_finite() || epoch_ms.abs() > MAX_DATE_MS {
            return None;
        }
        let ms = epoch_ms.trunc() as i64;
        match self.zone {
            Zone::Local => Some(Local.timestamp_millis_opt(ms).single()?.naive_local()),
            Zone::Fixed(offset) => Some(DateTime::from_timestamp_millis(ms)?.naive_utc() + chrono::Duration::seconds(offset.into())),
        }
    }

    pub(crate) fn local_to_epoch_ms(&self, naive: NaiveDateTime) -> Option<f64> {
        let ms = match self.zone {
            Zone::Local => Local.from_local_datetime(&naive).earliest()?.timestamp_millis(),
            Zone::Fixed(offset) => (naive - chrono::Duration::seconds(offset.into())).and_utc().timestamp_millis(),
        };
        Some(ms as f64)
    }
}

fn system_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}
