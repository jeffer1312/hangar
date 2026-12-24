//! A máquina que sonha conversa com as outras por rotas de dono (o token do `peers.json` é o de dono
//! de lá): pede o inventário, o texto das transcrições e a memória, e devolve a memória consolidada.
//! O corpo de cada chamada fica abaixo de 1 MiB, o teto do `PeerClient`.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use hangar_dream::state::Month;
use reqwest::Method;
use serde_json::{json, Value};

use super::inventory::SessionRef;
use super::round::{self, RunSummary};
use super::{load_config, load_state, this_machine, Paths};
use crate::host::MemoryState;

fn enc(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

fn failed(machine: &str, e: impl std::fmt::Debug) -> String {
    format!("dream_peer_failed: {machine}: {e:?}")
}

pub async fn inventory(st: &MemoryState, machine: &str, since: Option<DateTime<Utc>>) -> Result<Vec<SessionRef>, String> {
    let since = since.map(|t| enc(&t.to_rfc3339())).unwrap_or_default();
    let value = st.peers.call(machine, Method::GET, &format!("/api/dream/inventory?since={since}"), None).await.map_err(|e| failed(machine, e))?;
    serde_json::from_value(value.unwrap_or(Value::Null)["sessions"].clone()).map_err(|e| failed(machine, e))
}

/// Todas as partes do texto novo de uma sessão de lá, e até onde ela foi lida.
/// As partes, o fim e onde cada parte termina; máquina que ainda não diz isso devolve a lista vazia,
/// e a sessão só anda inteira.
pub async fn transcript(st: &MemoryState, machine: &str, path: &str, from: usize) -> Result<(Vec<String>, usize, Vec<usize>), String> {
    let mut parts = Vec::new();
    let mut part_ends = Some(Vec::new());
    let mut part = 0;
    // A primeira resposta fixa até onde ler; as outras partes param no mesmo evento.
    let mut until: Option<u64> = None;
    loop {
        let to = until.map(|u| format!("&to={u}")).unwrap_or_default();
        let url = format!("/api/dream/transcript?path={}&from={from}&part={part}{to}", enc(path));
        let value = st.peers.call(machine, Method::GET, &url, None).await.map_err(|e| failed(machine, e))?.unwrap_or(Value::Null);
        let total = value["parts"].as_u64().unwrap_or(0) as usize;
        let end = value["end_event"].as_u64().unwrap_or(from as u64);
        until.get_or_insert(end);
        if let Some(text) = value["text"].as_str() {
            parts.push(text.to_string());
            part_ends = part_ends.zip(value["part_end"].as_u64()).map(|(mut ends, e)| {
                ends.push(e as usize);
                ends
            });
        }
        part += 1;
        if part >= total {
            return Ok((parts, until.unwrap_or(end) as usize, part_ends.unwrap_or_default()));
        }
    }
}

pub async fn memory_get(st: &MemoryState, machine: &str, root: &str) -> Result<hangar_dream::memory::Snapshot, String> {
    let value = st.peers.call(machine, Method::GET, &format!("/api/dream/memory?root={}", enc(root)), None).await.map_err(|e| failed(machine, e))?.unwrap_or(Value::Null);
    let files: BTreeMap<String, String> = serde_json::from_value(value["files"].clone()).map_err(|e| failed(machine, e))?;
    let digest = value["digest"].as_str().unwrap_or_default().to_string();
    Ok(hangar_dream::memory::Snapshot { files, digest })
}

pub async fn memory_put(st: &MemoryState, machine: &str, root: &str, files: &BTreeMap<String, String>, expect: &str, from: &str) -> Result<(), String> {
    let body = json!({"root": root, "files": files, "expect_digest": expect, "from_machine": from});
    st.peers.call(machine, Method::PUT, "/api/dream/memory", Some(&body)).await.map(|_| ()).map_err(|e| failed(machine, e))
}

/// `expect`: o peer só grava se o arquivo de lá ainda for este (`dream_memory_changed`, senão).
pub async fn user_put(st: &MemoryState, machine: &str, content: &str, expect: Option<&str>, from: &str) -> Result<(), String> {
    let body = json!({"content": content, "expect": expect, "from_machine": from});
    st.peers.call(machine, Method::PUT, "/api/dream/user-memory", Some(&body)).await.map(|_| ()).map_err(|e| failed(machine, e))
}

/// O que a página da memória lê do Sonho numa chamada só: as rodadas e o gasto do mês.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DreamerView {
    pub runs: Vec<RunSummary>,
    pub month: MonthSpend,
}

/// Rodadas guardadas lá desde `since` (segundos Unix), com o mês e o teto de lá.
pub(crate) async fn runs(st: &MemoryState, machine: &str, since: i64, now: DateTime<Utc>) -> Result<DreamerView, String> {
    let value = st.peers.call(machine, Method::GET, &format!("/api/dream/runs?since={since}"), None).await.map_err(|e| failed(machine, e))?.unwrap_or(Value::Null);
    let runs = serde_json::from_value(value["runs"].clone()).map_err(|e| failed(machine, e))?;
    let state_month: Month = serde_json::from_value(value["month"].clone()).map_err(|e| failed(machine, e))?;
    let mut month = MonthSpend::of(&state_month, value["month_cap_usd"].as_f64(), now);
    // Campo ausente é teto desconhecido, não "sem teto".
    month.cap_known = value.get("month_cap_usd").is_some();
    Ok(DreamerView { runs, month })
}

/// A máquina que sonha, quando é outra; sem escolha, os dados são os daqui.
fn dreamer(st: &MemoryState) -> Result<Option<String>, String> {
    let machine = load_config(st)?.machine;
    Ok((!machine.is_empty() && machine != this_machine(st)).then_some(machine))
}

/// Rodadas, mês e teto desta máquina, como a rota `/api/dream/runs` responde.
pub(crate) async fn local_runs(st: &MemoryState, since: i64) -> Result<(Vec<RunSummary>, Month, Option<f64>), String> {
    let private = hangar_memory::settings::read(&st.hangar_dir).map_err(|_| "dream_io".to_string())?.enabled;
    let paths = Paths::of(st);
    let runs = tokio::task::spawn_blocking(move || round::run_summaries(&paths, since, private)).await.map_err(|_| "dream_io".to_string())??;
    Ok((runs, load_state(st)?.month, load_config(st)?.month_cap_usd))
}

/// As rodadas desde `since` e o mês, lidos na máquina que sonha.
pub(crate) async fn dreamer_view(st: &MemoryState, since: i64, now: DateTime<Utc>) -> Result<DreamerView, String> {
    match dreamer(st)? {
        Some(machine) => runs(st, &machine, since, now).await,
        None => {
            let (runs, month, cap) = local_runs(st, since).await?;
            Ok(DreamerView { runs, month: MonthSpend::of(&month, cap, now) })
        }
    }
}

/// Gasto do mês no Sonho e o teto, em dólares. `cap_known` falso: a máquina que sonha não disse o teto.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MonthSpend {
    pub key_usd: f64,
    pub account_usd: f64,
    pub cap_usd: Option<f64>,
    pub cap_known: bool,
}

impl MonthSpend {
    /// O estado só zera o mês na próxima rodada: o de um mês passado já não é gasto deste.
    pub(crate) fn of(month: &Month, cap_usd: Option<f64>, now: DateTime<Utc>) -> Self {
        let current = month.month == now.format("%Y-%m").to_string();
        let (key_usd, account_usd) = if current { (month.key_usd, month.account_usd) } else { (0.0, 0.0) };
        Self { key_usd, account_usd, cap_usd, cap_known: true }
    }
}
