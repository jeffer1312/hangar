//! Estado, modelo, tela e cliques dos mods do Claude Code no Hangar.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

pub use hangar_claude_engine::{surface, tree};

pub mod click;
pub mod model;
pub mod screen;
pub mod state;

pub const MAX_MODS_HOLD: Duration = Duration::from_secs(10);
pub const REQUEST_BUDGET: Duration = Duration::from_millis(7500);
pub const TOASTS_KEPT: usize = 20;
pub const TOAST_MAX_MS: f64 = 5.0 * 60.0 * 1000.0;

/// A âncora da faixa dos mods (`tree::anchor`, o começo do primeiro texto dela): o elo do `Mods` a
/// escreve a cada `/ui` do plugin, e o executor a lê para reconhecer na tela a faixa inteira focada.
pub type ModsAnchor=std::sync::Arc<std::sync::Mutex<Option<String>>>;

/// Tempo que resta a um aviso: o 0 seria "sem prazo" para o app, então quem está no último
/// milissegundo ainda leva 1.
pub fn remaining_ms(until: Instant, now: Instant) -> u64 {
    (until.saturating_duration_since(now).as_millis() as u64).max(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneFormats {
    pub mouse: bool,
    pub in_mode: bool,
    pub columns: u16,
    pub rows: u16,
}

/// `|` e não tab: o psmux devolve vazio para formato que não conhece, e o campo vazio precisa sobrar.
pub const MODS_FORMATS: &str =
    "#{mouse_sgr_flag}|#{alternate_on}|#{pane_in_mode}|#{window_width}|#{window_height}";

impl PaneFormats {
    /// Valor vazio nunca vale 0: sem `mouse_sgr_flag` (psmux) o sinal do mouse é a tela alternativa, que o
    /// Claude Code só usa em tela cheia; `pane_in_mode` vazio é ilegível, não "fora de modo".
    pub fn parse(text: &str) -> Option<Self> {
        let fields: Vec<&str> = text.trim_end_matches(['\n', '\r']).split('|').collect();
        let [sgr, alternate, mode, columns, rows] = fields.as_slice() else {
            return None;
        };
        if !matches!(*mode, "0" | "1") {
            return None;
        }
        let mouse = if sgr.is_empty() {
            *alternate == "1"
        } else {
            *sgr == "1"
        };
        Some(Self {
            mouse,
            in_mode: *mode == "1",
            columns: columns.parse().ok()?,
            rows: rows.parse().ok()?,
        })
    }
}

/// Entrega de eventos de mods para os hubs de clientes conectados (`side::WeakHubs` no servidor).
pub trait ModsDelivery: Send + Sync {
    fn deliver_mods(&self, name: &str, event: &str, data: &str);
    fn deliver_external_mods(&self, name: &str, event: &str, data: &str);
    fn deliver_external_ui(&self, name: &str, with_native: &str, ext_only: &str);
    fn forget_mods(&self, name: &str, replacement_ui: &str);
}
