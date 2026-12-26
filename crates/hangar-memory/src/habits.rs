//! Hábitos: o que o dono pede aos agentes, aprendido das mensagens dele. O modelo aponta as linhas e diz se é regra
//! permanente; quem confere que a linha é do dono, decide a confiança e grava é este módulo. Mora em `memory/habits/`,
//! fora da pasta privada: não replica entre máquinas, não entra no Sonho nem no export.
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
/// Confiança a partir da qual o hábito entra na abertura das conversas, e quantos cabem nela.
pub const ACTIVE_FROM: f64 = 0.7;
pub const SHOWN_MAX: usize = 12;
/// Letras da lista: ela sai do mesmo teto das notas Pessoais.
const SHOWN_CHARS: usize = 2_000;
pub const ACTION_CHARS: usize = 200;
pub const TRIGGER_CHARS: usize = 100;
const QUOTE_CHARS: usize = 120;
const WEEK_S: i64 = 7 * 86_400;
const SESSIONS_KEPT: usize = 50;
/// Pedido que não se repetiu neste tempo era de uma tarefa só.
const WATCHING_TTL_S: i64 = 60 * 86_400;
const HABITS_MAX: usize = 200;
/// Pequeno de propósito: a regra que vale em todo projeto não pode perder a vaga só por não ser deste.
const PROJECT_BOOST: f64 = 0.1;
const TOPIC_BOOST: f64 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Watching,
    Active,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    pub id: String,
    pub trigger: String,
    pub action: String,
    /// Só para a versão anterior conseguir ler o arquivo se a atualização voltar: ela o exige.
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub against: u32,
    /// A última mensagem do dono que o pediu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Conversas distintas em que o dono disse.
    #[serde(default)]
    pub said: BTreeSet<String>,
    /// Dito como regra para daqui em diante ("sempre", "nunca", "não quero"): vale desde a primeira vez.
    #[serde(default)]
    pub rule: bool,
    /// Projeto em que nasceu o que vale em todos: esquecê-lo leva junto o que veio dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub last_seen: i64,
    /// Quantas aberturas de conversa o receberam.
    #[serde(default)]
    pub delivered: u64,
    /// O dono mandou valer: não depende mais das conversas.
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
    /// Regra vale na primeira vez; pedido comum, na segunda conversa. Cai quando o dono contraria; o
    /// pedido comum cai também com o tempo. A regra não: agente que a segue não dá motivo para o dono repetir.
    pub fn confidence(&self, now: i64) -> f64 {
        let first = match (self.said.len(), self.rule) { (0, _) => 0., (_, true) => 0.8, (1, _) => 0.5, _ => 0.7 };
        let again = self.said.len().saturating_sub(1);
        let weeks = (now.saturating_sub(self.last_seen).max(0) / WEEK_S) as f64 * if self.rule { 0. } else { 1. };
        let value = ((first + 0.05 * again as f64).min(0.95) - 0.3 * f64::from(self.against) - 0.01 * weeks).max(0.);
        // Arredondado para 0,7 não virar 0,6999 na comparação.
        let value = (value * 100.).round() / 100.;
        if self.approved { value.max(ACTIVE_FROM) } else { value }
    }

    pub fn state(&self, now: i64) -> State {
        if self.confidence(now) >= ACTIVE_FROM { State::Active } else { State::Watching }
    }

    /// O que só o agente repetiu, guardado pela regra antiga, não é do dono.
    pub(crate) fn from_owner(&self) -> bool { self.approved || !self.said.is_empty() }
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

    /// Tira o pedido que não se repetiu e segura o tamanho do arquivo; o que já vale é o último a sair.
    fn trim(&mut self, now: i64) {
        self.habits.retain(|h| h.dismissed || h.state(now) == State::Active || now - h.last_seen < WATCHING_TTL_S);
        self.habits.sort_by(|a, b| (b.state(now) == State::Active).cmp(&(a.state(now) == State::Active)).then(b.last_seen.cmp(&a.last_seen)).then_with(|| a.id.cmp(&b.id)));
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

const HEADER: &str = "Hábitos que o Hangar aprendeu com o que o dono pediu. Siga cada um quando a situação dele aparecer; o pedido atual e as instruções do projeto prevalecem.";

/// Os hábitos que valem, do mais forte ao mais fraco, e o texto da abertura. Os do projeto e os que falam da
/// tecnologia dele passam na frente. Devolve também os entregues, com `true` nos que são de todos os projetos.
pub fn opening(project: &Book, global: &Book, topics: &BTreeSet<String>, now: i64) -> (String, Vec<(bool, String)>) {
    let mut ranked: Vec<(f64, bool, &Habit)> = Vec::new();
    for (everywhere, book) in [(false, project), (true, global)] {
        for habit in book.live().filter(|h| h.state(now) == State::Active) {
            // O do projeto vence o global de mesmo nome, e o que o dono apagou no projeto não volta por ele.
            if everywhere && project.get(&habit.id).is_some_and(|h| h.dismissed || h.state(now) == State::Active) {
                continue;
            }
            let about = words(&format!("{} {}", habit.trigger, habit.action));
            let mut score = habit.confidence(now);
            if !everywhere { score += PROJECT_BOOST; }
            if topics.iter().any(|t| t != "geral" && about.contains(t)) { score += TOPIC_BOOST; }
            ranked.push((score, everywhere, habit));
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(b.2.last_seen.cmp(&a.2.last_seen)).then_with(|| a.2.id.cmp(&b.2.id)));
    ranked.truncate(SHOWN_MAX);
    if ranked.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut text = HEADER.to_owned();
    let mut shown = Vec::new();
    for (_, everywhere, habit) in ranked {
        let line = format!("\n- {}: {}", habit.trigger, habit.action);
        if text.chars().count() + line.chars().count() > SHOWN_CHARS { break; }
        text.push_str(&line);
        shown.push((everywhere, habit.id.clone()));
    }
    (text, shown)
}

#[cfg(test)]
mod tests;
