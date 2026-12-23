//! Respostas da Bancada de agentes (`/api/bench`, só do dono) e o evento `bench` da lista ao vivo. Tudo tolerante:
//! campo ausente, nulo ou de outro tipo vira o padrão, e item de lista que não se lê fica de fora, para a página
//! seguir de pé enquanto o contrato do servidor se ajusta.
use super::bench_duel::{DuelChoice, DuelMark, DuelSummary, duel_list};
use super::bench_request::{RequestChoice, RequestSummary, request_list};
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

pub(super) fn list<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    let value = Value::deserialize(d)?;
    Ok(value.as_array().map(|items| items.iter().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect()).unwrap_or_default())
}

/// Número ou lista: a lista conta pelo tamanho.
pub(super) fn count<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64().map_or(0, |n| n.max(0.).round() as u32),
        Value::Array(items) => items.len() as u32,
        _ => 0,
    })
}

/// Tokens como número ou como as quatro parcelas do registro (entrada, cache lido, cache gravado, saída).
fn tokens<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64(),
        Value::Array(items) => Some(items.iter().filter_map(Value::as_f64).sum()),
        Value::Object(parts) => Some(parts.values().filter_map(Value::as_f64).sum()),
        _ => None,
    })
}

/// Arquivos como texto ou como o registro grava (`{path, status}`).
fn paths<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items.iter().filter_map(|item| item.as_str().or_else(|| item["path"].as_str()).map(str::to_owned)).collect(),
        _ => Vec::new(),
    })
}

pub(super) fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Null => false,
    })
}

/// Texto, ou o objeto/lista em JSON compacto: o detalhe de uma falha não some por vir num formato inesperado.
fn text_or_json<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => Some(s).filter(|s| !s.is_empty()),
        other => Some(other.to_string()),
    })
}

/// A sessão da execução: o nome, direto ou dentro de um objeto.
fn session<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => Some(s).filter(|s| !s.is_empty()),
        Value::Object(map) => ["name", "session", "id"].iter().find_map(|k| map.get(*k).and_then(Value::as_str)).map(str::to_owned),
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState { Running, Stopping, Interrupted, Stopped, Done, #[default] #[serde(other)] Unknown }

impl RunState {
    /// Ainda é a rodada ativa do servidor: andando ou parando. A interrompida espera o Continuar no Resultado.
    pub fn active(self) -> bool { matches!(self, RunState::Running | RunState::Stopping) }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Competitor {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub harness: String,
    #[serde(deserialize_with = "lenient")] pub effort: Option<String>,
    /// A nota média até agora, de 0 a 100; sem execução com nota, nula.
    #[serde(deserialize_with = "lenient")] pub mean_pct: Option<f64>,
}

/// Quem não conseguiu iniciar: fica parado, sem nota, até a pessoa tentar de novo ou seguir sem ele.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Paused {
    #[serde(deserialize_with = "lenient")] pub competitor: String,
    #[serde(deserialize_with = "text_or_json")] pub reason: Option<String>,
    #[serde(deserialize_with = "lenient")] pub since_ts: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunningExec {
    #[serde(deserialize_with = "lenient")] pub exec_id: String,
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub competitor: String,
    #[serde(deserialize_with = "lenient")] pub since_ts: Option<f64>,
    /// A sessão aberta agora; nula enquanto a cópia é preparada.
    #[serde(deserialize_with = "lenient")] pub session: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunSummary {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    /// `duel` no duelo de layout, `request` no pedido livre; vazio na comparação por testes.
    #[serde(deserialize_with = "lenient")] pub kind: String,
    #[serde(deserialize_with = "lenient")] pub created_ts: f64,
    #[serde(deserialize_with = "lenient")] pub suite_name: String,
    #[serde(deserialize_with = "lenient")] pub suite_path: String,
    #[serde(deserialize_with = "lenient")] pub state: RunState,
    #[serde(deserialize_with = "count")] pub total: u32,
    #[serde(deserialize_with = "count")] pub done: u32,
    #[serde(deserialize_with = "count")] pub failed: u32,
    #[serde(deserialize_with = "list")] pub running: Vec<RunningExec>,
    #[serde(deserialize_with = "lenient")] pub cost_usd: f64,
    /// Parte do gasto não tem preço conhecido.
    #[serde(deserialize_with = "truthy")] pub cost_partial: bool,
    #[serde(deserialize_with = "lenient")] pub estimate_usd: Option<f64>,
    #[serde(deserialize_with = "list")] pub competitors: Vec<Competitor>,
    #[serde(deserialize_with = "count")] pub cases: u32,
    #[serde(deserialize_with = "lenient")] pub env: String,
    #[serde(deserialize_with = "text_or_json")] pub error: Option<String>,
    /// O teto em US$; nulo sem teto.
    #[serde(deserialize_with = "lenient")] pub max_usd: Option<f64>,
    /// Interrompida pelo teto: o Continuar pede um maior.
    #[serde(deserialize_with = "truthy")] pub capped: bool,
    #[serde(deserialize_with = "list")] pub paused: Vec<Paused>,
    /// Quem saiu pelo "Seguir sem ele".
    #[serde(deserialize_with = "lenient")] pub dropped: Vec<String>,
    /// O veredito da rodada toda, para a lista de comparações.
    #[serde(deserialize_with = "lenient")] pub verdict: Option<Verdict>,
}

impl RunSummary {
    /// Duelo de layout: sem nota nem veredito, e quem escolhe é a pessoa.
    pub fn is_duel(&self) -> bool { self.kind == "duel" }}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Suite {
    #[serde(deserialize_with = "lenient")] pub path: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "count")] pub cases: u32,
    #[serde(deserialize_with = "count")] pub front: u32,
    #[serde(deserialize_with = "count")] pub back: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Overview {
    #[serde(deserialize_with = "lenient")] pub active: Option<RunSummary>,
    /// A interrompida que nenhuma rodada seguiu: a página abre nela, com o Continuar.
    #[serde(deserialize_with = "lenient")] pub interrupted: Option<RunSummary>,
    #[serde(deserialize_with = "list")] pub runs: Vec<RunSummary>,
    #[serde(deserialize_with = "list")] pub suites: Vec<Suite>,
    /// Os duelos de layout; nulo quando o servidor é de antes deles, que não tem as rotas.
    #[serde(deserialize_with = "duel_list")] pub duels: Option<Vec<DuelSummary>>,
    /// Os pedidos livres; nulo quando o servidor é de antes deles.
    #[serde(deserialize_with = "request_list")] pub requests: Option<Vec<RequestSummary>>,
    /// A bancada já tem uso no servidor: a página, a busca e a dica aparecem.
    #[serde(deserialize_with = "lenient")] pub available: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerdictKind { Tie, Exact, Win, #[default] #[serde(other)] None }

/// A comparação entre os dois primeiros competidores num recorte; a margem é a do acaso calculada pelo servidor.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Verdict {
    #[serde(deserialize_with = "lenient")] pub kind: VerdictKind,
    #[serde(deserialize_with = "lenient")] pub a: String,
    #[serde(deserialize_with = "lenient")] pub b: String,
    #[serde(deserialize_with = "lenient")] pub mean_a: f64,
    #[serde(deserialize_with = "lenient")] pub mean_b: f64,
    #[serde(deserialize_with = "lenient")] pub diff: f64,
    #[serde(deserialize_with = "lenient")] pub margin: f64,
    #[serde(deserialize_with = "count")] pub n_paired: u32,
    #[serde(deserialize_with = "count")] pub differ: u32,
    #[serde(deserialize_with = "count")] pub graded_a: u32,
    #[serde(deserialize_with = "count")] pub total_a: u32,
    #[serde(deserialize_with = "count")] pub graded_b: u32,
    #[serde(deserialize_with = "count")] pub total_b: u32,
    #[serde(deserialize_with = "lenient")] pub cost_a: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub cost_b: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub time_a: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub time_b: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub repeat_cost_usd: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Verdicts {
    #[serde(deserialize_with = "lenient")] pub all: Option<Verdict>,
    #[serde(deserialize_with = "lenient")] pub front: Option<Verdict>,
    #[serde(deserialize_with = "lenient")] pub back: Option<Verdict>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecState { Queue, Running, Done, Failed, #[default] #[serde(other)] Unknown }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Exec {
    #[serde(deserialize_with = "lenient")] pub exec_id: String,
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub competitor: String,
    #[serde(deserialize_with = "lenient")] pub state: ExecState,
    /// De 0 a 100; sem nota quando a sessão caiu.
    #[serde(deserialize_with = "lenient")] pub pct: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub ok: Option<u32>,
    #[serde(deserialize_with = "lenient")] pub total: Option<u32>,
    #[serde(deserialize_with = "count")] pub regressions: u32,
    #[serde(deserialize_with = "lenient")] pub cost_usd: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub agent_s: Option<f64>,
    #[serde(deserialize_with = "truthy")] pub leak: bool,
    #[serde(deserialize_with = "lenient")] pub since_ts: Option<f64>,
    /// Fora do contrato atual: usado quando o servidor mandar.
    #[serde(deserialize_with = "tokens")] pub tokens: Option<f64>,
}

impl Exec {
    /// A nota, só da execução que terminou com nota.
    pub fn graded(&self) -> Option<f64> { self.pct.filter(|_| self.state == ExecState::Done) }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaseInfo {
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub title: String,
    #[serde(deserialize_with = "lenient")] pub repo: String,
    #[serde(deserialize_with = "lenient")] pub category: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Reading { #[serde(deserialize_with = "lenient")] pub pct: Option<f64> }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct QuotaRow {
    #[serde(deserialize_with = "lenient")] pub label: Option<String>,
    #[serde(deserialize_with = "lenient")] pub competitors: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub start: Option<Reading>,
    #[serde(deserialize_with = "lenient")] pub end: Option<Reading>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Quota { #[serde(deserialize_with = "list")] pub accounts: Vec<QuotaRow> }

/// Um caso em que todos os competidores com nota erraram os mesmos testes: pode ser o teste, não o agente.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuspectCase {
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub tests: Vec<String>,
}

/// Só o que a página usa do placar do hangar-bench.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Report {
    #[serde(deserialize_with = "lenient")] pub quota: Quota,
    #[serde(deserialize_with = "list")] pub suspect_tests: Vec<SuspectCase>,
}

/// A nota total de um competidor na prova final escondida.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct HoldoutRow {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub mean_pct: Option<f64>,
    #[serde(deserialize_with = "count")] pub graded: u32,
    #[serde(deserialize_with = "count")] pub executions: u32,
}

/// A prova final escondida da rodada: quantos casos e só a nota total por competidor.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Holdout {
    #[serde(deserialize_with = "count")] pub cases: u32,
    #[serde(deserialize_with = "list")] pub competitors: Vec<HoldoutRow>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunDetail {
    #[serde(deserialize_with = "lenient")] pub summary: RunSummary,
    #[serde(deserialize_with = "lenient")] pub report: Report,
    #[serde(deserialize_with = "lenient")] pub verdict: Verdicts,
    #[serde(deserialize_with = "list")] pub execs: Vec<Exec>,
    #[serde(deserialize_with = "list")] pub cases: Vec<CaseInfo>,
    #[serde(deserialize_with = "lenient")] pub holdout: Option<Holdout>,
}

/// Um competidor do arquivo do servidor (`GET competitors`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CompetitorEntry {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub harness: String,
    #[serde(deserialize_with = "lenient")] pub model: String,
    #[serde(deserialize_with = "lenient")] pub effort: Option<String>,
    #[serde(deserialize_with = "lenient")] pub account: Option<String>,
    #[serde(deserialize_with = "lenient")] pub engine: Option<String>,
    /// Os ambientes que o harness aceita.
    #[serde(deserialize_with = "lenient")] pub envs: Vec<String>,
    #[serde(deserialize_with = "truthy")] pub ran_suite: bool,
    /// Já entrou em alguma rodada: não sai mais da lista pela tela.
    #[serde(deserialize_with = "truthy")] pub ran: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CompetitorList {
    #[serde(deserialize_with = "lenient")] pub file: String,
    #[serde(deserialize_with = "list")] pub competitors: Vec<CompetitorEntry>,
    #[serde(deserialize_with = "text_or_json")] pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct EstimateCompetitor {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
    #[serde(deserialize_with = "lenient")] pub usd: f64,
    /// Execuções sem base de custo.
    #[serde(deserialize_with = "count")] pub unestimated: u32,
    /// Tempo de agente somado das execuções com base.
    #[serde(deserialize_with = "lenient")] pub agent_s: Option<f64>,
    #[serde(deserialize_with = "count")] pub time_unestimated: u32,
    #[serde(deserialize_with = "lenient")] pub account: Option<String>,
}

/// A semana de uma assinatura agora e depois da rodada; `pct_after` nulo = sem base.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct EstimateAccount {
    #[serde(deserialize_with = "lenient")] pub account: String,
    #[serde(deserialize_with = "lenient")] pub label: Option<String>,
    #[serde(deserialize_with = "lenient")] pub provider: Option<String>,
    #[serde(deserialize_with = "truthy")] pub default: bool,
    #[serde(deserialize_with = "lenient")] pub competitors: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub pct_now: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub pct_after: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub reset_ts: Option<f64>,
}

/// `POST estimate`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Estimate {
    #[serde(deserialize_with = "count")] pub cases: u32,
    #[serde(deserialize_with = "count")] pub executions: u32,
    #[serde(deserialize_with = "count")] pub parallel: u32,
    #[serde(deserialize_with = "lenient")] pub holdout_cases: Option<u32>,
    #[serde(deserialize_with = "lenient")] pub total_usd: f64,
    #[serde(deserialize_with = "count")] pub unestimated: u32,
    #[serde(deserialize_with = "lenient")] pub max_usd: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub time_s: Option<f64>,
    #[serde(deserialize_with = "count")] pub time_unestimated: u32,
    #[serde(deserialize_with = "list")] pub competitors: Vec<EstimateCompetitor>,
    #[serde(deserialize_with = "list")] pub accounts: Vec<EstimateAccount>,
    #[serde(deserialize_with = "text_or_json")] pub quota_error: Option<String>,
    /// Repositórios das tarefas sem pasta conhecida no servidor.
    #[serde(deserialize_with = "lenient")] pub missing_repos: Vec<String>,
}

/// As escolhas da Nova rodada, como ficam no rascunho do servidor.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct NewRunChoice {
    #[serde(deserialize_with = "lenient")] pub suite: String,
    /// `all`, `back` ou `front`.
    #[serde(deserialize_with = "lenient")] pub category: String,
    #[serde(deserialize_with = "lenient")] pub competitors: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub env: String,
    #[serde(deserialize_with = "lenient")] pub repeat: u32,
    #[serde(deserialize_with = "truthy")] pub holdout: bool,
    /// Só estes casos da suíte; vazio, todos.
    #[serde(deserialize_with = "lenient")] pub cases: Vec<String>,
}

/// O Escrever caso, como fica no rascunho do servidor.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct CaseForm {
    #[serde(deserialize_with = "lenient")] pub suite: String,
    #[serde(deserialize_with = "lenient")] pub repo: String,
    /// Clone local do repositório; vazio, o da última rodada da suíte.
    #[serde(deserialize_with = "lenient")] pub clone: String,
    #[serde(deserialize_with = "lenient")] pub base_commit: String,
    /// `back`, `front` ou vazio.
    #[serde(deserialize_with = "lenient")] pub category: String,
    #[serde(deserialize_with = "lenient")] pub prompt: String,
    /// Arquivos de teste, um por linha.
    #[serde(deserialize_with = "lenient")] pub tests: String,
    #[serde(deserialize_with = "lenient")] pub solution_commit: String,
    #[serde(deserialize_with = "lenient")] pub id: String,
    /// Os competidores do "Rodar este caso em"; nulo até a pessoa mexer, e aí valem os da Nova rodada.
    #[serde(deserialize_with = "lenient")] pub run_on: Option<Vec<String>>,
}

/// `GET|PUT draft`: o rascunho único do servidor; o `request_id` é o da próxima rodada.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Draft {
    #[serde(deserialize_with = "lenient")] pub revision: u64,
    #[serde(deserialize_with = "lenient")] pub request_id: String,
    #[serde(deserialize_with = "lenient")] pub new_run: Option<NewRunChoice>,
    #[serde(deserialize_with = "lenient")] pub case: Option<CaseForm>,
    #[serde(deserialize_with = "lenient")] pub new_duel: Option<DuelChoice>,
    /// O `request_id` do próximo duelo: o da comparação é outro.
    #[serde(deserialize_with = "lenient")] pub duel_request_id: String,
    #[serde(deserialize_with = "lenient")] pub new_request: Option<RequestChoice>,
    /// O `request_id` do próximo pedido livre.
    #[serde(deserialize_with = "lenient")] pub ask_request_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuiteRef {
    #[serde(deserialize_with = "lenient")] pub path: String,
    #[serde(deserialize_with = "lenient")] pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunRef {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    #[serde(deserialize_with = "lenient")] pub created_ts: f64,
}

/// Um caso da suíte: aprovado (`approved`) ou rascunho do gerador (`draft`), com a nota de cada competidor na última
/// rodada.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuiteCase {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub title: Option<String>,
    #[serde(deserialize_with = "lenient")] pub repo: Option<String>,
    #[serde(deserialize_with = "lenient")] pub category: Option<String>,
    #[serde(deserialize_with = "count")] pub new_tests: u32,
    #[serde(deserialize_with = "lenient")] pub state: String,
    #[serde(deserialize_with = "lenient")] pub scores: std::collections::BTreeMap<String, Option<f64>>,
    #[serde(deserialize_with = "truthy")] pub hidden: bool,
}

/// Um teste que todos os competidores erraram na última rodada.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReviewItem {
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub test: String,
    #[serde(deserialize_with = "lenient")] pub title: Option<String>,
    #[serde(deserialize_with = "lenient")] pub repo: Option<String>,
    #[serde(deserialize_with = "lenient")] pub category: Option<String>,
    #[serde(deserialize_with = "lenient")] pub failed_by: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub run_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneratorNote {
    #[serde(deserialize_with = "lenient")] pub case: String,
    #[serde(deserialize_with = "lenient")] pub warnings: Vec<String>,
}

/// `GET suites/cases`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuiteCases {
    #[serde(deserialize_with = "lenient")] pub suite: SuiteRef,
    #[serde(deserialize_with = "lenient")] pub repos: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub clones: std::collections::BTreeMap<String, String>,
    #[serde(deserialize_with = "lenient")] pub run: Option<RunRef>,
    #[serde(deserialize_with = "list")] pub competitors: Vec<Competitor>,
    #[serde(deserialize_with = "list")] pub cases: Vec<SuiteCase>,
    #[serde(deserialize_with = "list")] pub review: Vec<ReviewItem>,
    #[serde(deserialize_with = "list")] pub generator: Vec<GeneratorNote>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct HiddenFile {
    #[serde(deserialize_with = "lenient")] pub path: String,
    #[serde(deserialize_with = "lenient")] pub text: String,
    #[serde(deserialize_with = "truthy")] pub truncated: bool,
}

/// `GET suites/case`: o pedido e os testes escondidos, para "Ver teste e pedido".
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaseDetail {
    #[serde(deserialize_with = "lenient")] pub id: String,
    #[serde(deserialize_with = "lenient")] pub prompt: String,
    #[serde(deserialize_with = "lenient")] pub interface: Option<String>,
    #[serde(deserialize_with = "list")] pub hidden: Vec<HiddenFile>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckPhase { Running, Passed, Failed, Interrupted, Saved, #[default] #[serde(other)] Unknown }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CheckResult {
    #[serde(deserialize_with = "lenient")] pub new: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub passing: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub broken_with_solution: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub warnings: Vec<String>,
}

/// O que a conferência recebeu; a tela compara com o formulário para saber se o resultado ainda vale.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CheckRequest {
    #[serde(deserialize_with = "lenient")] pub suite: String,
    #[serde(deserialize_with = "lenient")] pub repo: String,
    #[serde(deserialize_with = "lenient")] pub clone: Option<String>,
    #[serde(deserialize_with = "lenient")] pub base_commit: String,
    #[serde(deserialize_with = "lenient")] pub category: Option<String>,
    #[serde(deserialize_with = "lenient")] pub prompt: String,
    #[serde(deserialize_with = "lenient")] pub tests: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub solution_commit: String,
    #[serde(deserialize_with = "lenient")] pub id: Option<String>,
}

/// `GET cases/check[/{id}]`: a conferência do caso escrito, que mora no servidor.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaseCheck {
    #[serde(deserialize_with = "lenient")] pub check_id: String,
    #[serde(deserialize_with = "lenient")] pub state: CheckPhase,
    #[serde(deserialize_with = "lenient")] pub request: CheckRequest,
    #[serde(deserialize_with = "lenient")] pub case_id: String,
    #[serde(deserialize_with = "lenient")] pub grade_command: String,
    #[serde(deserialize_with = "lenient")] pub base_sha: Option<String>,
    #[serde(deserialize_with = "lenient")] pub result: Option<CheckResult>,
    #[serde(deserialize_with = "text_or_json")] pub error: Option<String>,
    #[serde(deserialize_with = "lenient")] pub saved_path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ExecDetail {
    #[serde(deserialize_with = "lenient")] pub failed: Vec<String>,
    #[serde(deserialize_with = "paths")] pub files: Vec<String>,
    #[serde(deserialize_with = "lenient")] pub diff: String,
    #[serde(deserialize_with = "truthy")] pub diff_truncated: bool,
    #[serde(deserialize_with = "lenient")] pub reply: String,
    #[serde(deserialize_with = "lenient")] pub turns: Option<u32>,
    #[serde(deserialize_with = "tokens")] pub tokens: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub cost_usd: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub agent_s: Option<f64>,
    #[serde(deserialize_with = "lenient")] pub status: String,
    #[serde(deserialize_with = "text_or_json")] pub invalid_reason: Option<String>,
    #[serde(deserialize_with = "text_or_json")] pub detail: Option<String>,
    #[serde(deserialize_with = "session")] pub session: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Finished {
    #[serde(deserialize_with = "lenient")] pub run_id: String,
    /// `duel` no duelo de layout, `request` no pedido livre.
    #[serde(deserialize_with = "lenient")] pub kind: String,
    #[serde(deserialize_with = "lenient")] pub state: RunState,
}

/// O evento `bench` da lista ao vivo do dono.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Event {
    #[serde(deserialize_with = "lenient")] pub active: Option<RunSummary>,
    #[serde(deserialize_with = "lenient")] pub finished: Option<Finished>,
    /// O mesmo `available` do overview; servidor sem o campo não tem a bancada.
    #[serde(deserialize_with = "lenient")] pub available: bool,
    /// O duelo cujos votos mudaram, aqui ou noutro aparelho.
    #[serde(deserialize_with = "lenient")] pub duel: Option<DuelMark>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_null_or_odd_fields_fall_back_instead_of_failing() {
        let overview: Overview = serde_json::from_value(json!({
            "active": {"run_id": "r1", "state": "running", "total": 4, "done": 1, "cases": ["a", "b"], "competitors": [{"id": "x", "name": "X"}, 7]},
            "runs": [{"run_id": "r0", "state": "new_state", "cost_usd": "free"}, "junk"],
        })).unwrap();
        let active = overview.active.unwrap();
        assert_eq!((active.state, active.total, active.done, active.cases, active.competitors.len()), (RunState::Running, 4, 1, 2, 1));
        assert_eq!(overview.runs.len(), 1);
        assert_eq!((overview.runs[0].state, overview.runs[0].cost_usd), (RunState::Unknown, 0.));
        assert!(overview.suites.is_empty() && overview.interrupted.is_none());
    }

    #[test]
    fn the_interrupted_run_comes_apart_from_the_active_one_with_its_cap() {
        let overview: Overview = serde_json::from_value(json!({
            "active": null, "interrupted": {"run_id": "r1", "state": "interrupted", "error": "teto de US$ 5.00 atingido", "max_usd": 5.0, "capped": true},
        })).unwrap();
        let run = overview.interrupted.unwrap();
        assert_eq!((run.state.active(), run.max_usd, run.capped, run.error.as_deref()), (false, Some(5.), true, Some("teto de US$ 5.00 atingido")));
        assert!(RunState::Running.active() && RunState::Stopping.active());
    }

    #[test]
    fn exec_detail_reads_tokens_and_session_in_either_shape() {
        let detail: ExecDetail = serde_json::from_value(json!({"tokens": [10, 20, 0, 5], "session": {"name": "bench-a"}, "detail": {"code": 1}, "files": [{"path": "src/a.ts", "status": "M"}, "src/b.ts"]})).unwrap();
        assert_eq!(detail.files, ["src/a.ts", "src/b.ts"]);
        assert_eq!((detail.tokens, detail.session.as_deref(), detail.detail.as_deref()), (Some(35.), Some("bench-a"), Some("{\"code\":1}")));
        let exec: Exec = serde_json::from_value(json!({"state": "failed", "pct": 50.0, "leak": "read"})).unwrap();
        assert_eq!((exec.graded(), exec.leak), (None, true));
    }

    /// O rascunho novo vem com `new_run` nulo; a estimativa sem base, com nulos no tempo e na semana.
    #[test]
    fn the_new_run_answers_read_their_nulls() {
        let draft: Draft = serde_json::from_value(json!({"revision": 1, "request_id": "req-1", "new_run": null, "case": null})).unwrap();
        assert_eq!((draft.revision, draft.request_id.as_str(), draft.new_run), (1, "req-1", None));
        let estimate: Estimate = serde_json::from_value(json!({"total_usd": 0.0, "unestimated": 2, "max_usd": 5.0, "time_s": null, "parallel": 2,
            "competitors": [{"id": "a", "usd": 0.0, "unestimated": 1, "agent_s": null, "account": "claude:/x"}],
            "accounts": [{"account": "claude:/x", "default": true, "pct_now": 30.0, "pct_after": null}], "quota_error": null})).unwrap();
        assert_eq!((estimate.time_s, estimate.max_usd, estimate.competitors[0].agent_s, estimate.accounts[0].pct_after), (None, Some(5.), None, None));
        let detail: RunDetail = serde_json::from_value(json!({"holdout": {"cases": 2, "competitors": [{"id": "a", "mean_pct": 75.0, "graded": 2, "executions": 2}]}})).unwrap();
        assert_eq!(detail.holdout.unwrap().competitors[0].mean_pct, Some(75.));
    }

    #[test]
    fn the_list_event_carries_active_and_finished() {
        let event: Event = serde_json::from_value(json!({"active": null, "finished": {"run_id": "r9", "state": "done"}})).unwrap();
        assert_eq!(event.active, None);
        assert_eq!(event.finished, Some(Finished { run_id: "r9".into(), state: RunState::Done, ..Default::default() }));
    }
}
