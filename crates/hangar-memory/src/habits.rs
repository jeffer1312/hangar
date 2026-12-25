//! Hábitos: o que se repete nas conversas do dono, com confiança pela contagem. O modelo só aponta as linhas em
//! que viu cada padrão; quem conta, decide a confiança e grava é este módulo. Mora em `memory/habits/`, fora da
//! pasta privada: não replica entre máquinas, não entra no Sonho nem no export.
pub mod digest;
pub mod files;
pub mod reply;
pub mod skill;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub use crate::brief::one_line;

/// Observações que justificam uma chamada ao modelo, e o teto de cada uma.
pub const MIN_LINES: usize = 20;
pub const MAX_LINES: usize = 500;
/// Letras de um lote: mensagem longa colada não pode passar do contexto do modelo.
pub const BATCH_CHARS: usize = 200_000;
/// Espera entre duas análises do mesmo projeto.
pub const INTERVAL_S: i64 = 5 * 60;
/// Repetições para o padrão aparecer ao dono.
pub const WATCH_FROM: u32 = 3;
/// Confiança a partir da qual o hábito entra na abertura das conversas, e quantos cabem nela.
pub const ACTIVE_FROM: f64 = 0.7;
pub const SHOWN_MAX: usize = 6;
/// Conversas distintas para valer. Numa tarefa só, o agente repete o mesmo comando dezenas de vezes, e isso não é hábito.
/// Duas bastam quando a própria pessoa o disse nas duas.
const ACTIVE_SESSIONS: usize = 3;
const ACTIVE_SESSIONS_SAID: usize = 2;
/// Até onde sobe a confiança de quem ainda não apareceu em conversas bastantes.
const NARROW_MAX: f64 = 0.65;
pub const ACTION_CHARS: usize = 200;
pub const TRIGGER_CHARS: usize = 100;
const QUOTE_CHARS: usize = 120;
const WEEK_S: i64 = 7 * 86_400;
const SESSIONS_KEPT: usize = 50;
/// Padrão ainda sem repetição bastante sai depois deste tempo sem reaparecer.
const CANDIDATE_TTL_S: i64 = 14 * 86_400;
const CANDIDATES_MAX: usize = 60;
const HABITS_MAX: usize = 200;
const PROJECT_BOOST: f64 = 0.25;
const TOPIC_BOOST: f64 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Visto poucas vezes: só o modelo sabe dele, para somar no próximo lote.
    Candidate,
    Watching,
    Active,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    pub id: String,
    pub trigger: String,
    pub action: String,
    pub count: u32,
    #[serde(default)]
    pub against: u32,
    /// Conversas distintas em que apareceu.
    #[serde(default)]
    pub sessions: BTreeSet<String>,
    /// O que o dono disse, quando o padrão veio de uma mensagem dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Conversas em que foi a pessoa que disse.
    #[serde(default)]
    pub said: BTreeSet<String>,
    pub last_seen: i64,
    /// Quantas aberturas de conversa o receberam.
    #[serde(default)]
    pub delivered: u64,
    /// O dono mandou valer: não depende mais da contagem.
    #[serde(default)]
    pub approved: bool,
    /// Apagado pelo dono: fica só para não ser aprendido de novo.
    #[serde(default)]
    pub dismissed: bool,
    /// Já virou skill: a oferta não volta.
    #[serde(default)]
    pub skill: bool,
}

impl Habit {
    /// Sobe com as repetições, e só passa a valer com conversas distintas; cai quando o dono contraria e a cada semana sem aparecer.
    pub fn confidence(&self, now: i64) -> f64 {
        let n = f64::from(self.count);
        let base = match self.count {
            0..=2 => 0.3,
            3..=5 => 0.5 + 0.05 * (n - 3.),
            6..=10 => 0.7 + 0.03 * (n - 6.),
            _ => (0.85 + 0.01 * (n - 11.)).min(0.95),
        };
        let weeks = (now.saturating_sub(self.last_seen).max(0) / WEEK_S) as f64;
        let value = (base - 0.1 * f64::from(self.against) - 0.02 * weeks).max(0.);
        // Arredondado para 0,7 não virar 0,6999 na comparação.
        let value = (value * 100.).round() / 100.;
        if self.approved { return value.max(ACTIVE_FROM); }
        // Até 24/12/2026 a conversa era outra coisa, com 12 letras: somada à de agora, a mesma contaria duas vezes.
        let distinct = |of: &BTreeSet<String>| of.iter().filter(|s| s.len() != 12).count();
        let spread = distinct(&self.sessions) >= ACTIVE_SESSIONS || distinct(&self.said) >= ACTIVE_SESSIONS_SAID;
        if spread { value } else { value.min(NARROW_MAX) }
    }

    pub fn state(&self, now: i64) -> State {
        if self.confidence(now) >= ACTIVE_FROM {
            State::Active
        } else if self.count < WATCH_FROM {
            State::Candidate
        } else {
            State::Watching
        }
    }
}

/// Os hábitos de um projeto, ou os que valem em todos.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub habits: Vec<Habit>,
}

impl Book {
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Habit> {
        self.habits.iter_mut().find(|h| h.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Habit> {
        self.habits.iter().find(|h| h.id == id)
    }

    pub fn live(&self) -> impl Iterator<Item = &Habit> {
        self.habits.iter().filter(|h| !h.dismissed)
    }

    /// Tira o que envelheceu sem se confirmar e segura o tamanho do arquivo.
    fn trim(&mut self, now: i64) {
        self.habits.retain(|h| {
            if h.dismissed || h.approved { return true; }
            let one_off = h.said.is_empty() && h.quote.is_none() && reply::one_off(&format!("{} {}", h.trigger, h.action));
            !one_off && (h.state(now) != State::Candidate || now - h.last_seen < CANDIDATE_TTL_S)
        });
        self.habits.sort_by(|a, b| b.last_seen.cmp(&a.last_seen).then_with(|| a.id.cmp(&b.id)));
        let mut candidates = 0;
        self.habits.retain(|h| {
            if h.dismissed || h.state(now) != State::Candidate {
                return true;
            }
            candidates += 1;
            candidates <= CANDIDATES_MAX
        });
        // O que o dono apagou ou mandou valer fica: cortado, o apagado seria aprendido de novo.
        let mut kept = 0;
        self.habits.retain(|h| {
            if h.dismissed || h.approved {
                return true;
            }
            kept += 1;
            kept <= HABITS_MAX
        });
    }
}

fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(str::to_owned).collect()
}

const HEADER: &str = "Hábitos que o Hangar aprendeu com o trabalho do dono. Siga cada um quando a situação dele aparecer; o pedido atual e as instruções do projeto prevalecem.";

/// Os hábitos que valem, do mais forte ao mais fraco, e o texto da abertura. Os do projeto e os que falam da
/// tecnologia dele passam na frente. Devolve também os entregues, com `true` nos que são de todos os projetos.
pub fn opening(project: &Book, global: &Book, topics: &BTreeSet<String>, now: i64) -> (String, Vec<(bool, String)>) {
    let mut ranked: Vec<(f64, bool, &Habit)> = Vec::new();
    for (everywhere, book) in [(false, project), (true, global)] {
        for habit in book.live().filter(|h| h.state(now) == State::Active) {
            // O do projeto vence o global de mesmo nome.
            if everywhere && project.live().any(|h| h.id == habit.id && h.state(now) == State::Active) {
                continue;
            }
            let about = words(&format!("{} {}", habit.trigger, habit.action));
            let mut score = habit.confidence(now);
            if !everywhere { score += PROJECT_BOOST; }
            if topics.iter().any(|t| t != "geral" && about.contains(t)) { score += TOPIC_BOOST; }
            ranked.push((score, everywhere, habit));
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then_with(|| a.2.id.cmp(&b.2.id)));
    ranked.truncate(SHOWN_MAX);
    if ranked.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut text = HEADER.to_owned();
    let mut shown = Vec::new();
    for (_, everywhere, habit) in ranked {
        text.push_str(&format!("\n- {}: {}", habit.trigger, habit.action));
        shown.push((everywhere, habit.id.clone()));
    }
    (text, shown)
}

#[cfg(test)]
mod tests;
