//! Custo de uma sessão, com agrupamento independente dos dias do índice.

use crate::costs::{claude, collect::{CollectError, Collector}, pricing::Pricing, rows::UsageRow};
use crate::costs::report_costs::{cost_sum, row_cost};
use indexmap::IndexMap;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionCost {
    pub cost_usd: Option<f64>,
    pub missing_models: Vec<String>,
    pub has_usage: bool,
}

pub fn estimate(rows: Vec<UsageRow>, pricing: &Pricing) -> SessionCost {
    let mut grouped: IndexMap<(String, bool), UsageRow> = IndexMap::new();
    for row in rows {
        if row.input == 0 && row.output == 0 && row.cache_write == 0 && row.cache_read == 0 {
            continue;
        }
        let key = (row.model.clone(), row.codex_long_context);
        if let Some(before) = grouped.get_mut(&key) {
            before.input += row.input;
            before.output += row.output;
            before.cache_write += row.cache_write;
            before.cache_read += row.cache_read;
        } else {
            grouped.insert(key, row);
        }
    }
    let has_usage = !grouped.is_empty();
    let mut total = 0.0;
    let mut missing_models = BTreeSet::new();
    for row in grouped.into_values() {
        if let Some(parts) = row_cost(&row, pricing) {
            total += cost_sum(parts);
        } else {
            missing_models.insert(pricing.canonizar(&row.model));
        }
    }
    SessionCost {
        cost_usd: (has_usage && missing_models.is_empty()).then_some(total),
        missing_models: missing_models.into_iter().collect(),
        has_usage,
    }
}

/// Sem reagrupar: a dobra do Claude já agrupa por dia, modelo, pasta e Fast, e o agrupamento só por
/// modelo de `estimate` perderia o cache de 1 h e a tarifa Fast.
pub fn estimate_rows(rows: Vec<UsageRow>, pricing: &Pricing) -> SessionCost {
    let mut has_usage = false;
    let mut total = 0.0;
    let mut missing_models = BTreeSet::new();
    for row in rows {
        if row.input == 0 && row.output == 0 && row.cache_write == 0 && row.cache_read == 0 {
            continue;
        }
        has_usage = true;
        if let Some(parts) = row_cost(&row, pricing) {
            total += cost_sum(parts);
        } else {
            missing_models.insert(pricing.canonizar(&row.model));
        }
    }
    SessionCost {
        cost_usd: (has_usage && missing_models.is_empty()).then_some(total),
        missing_models: missing_models.into_iter().collect(),
        has_usage,
    }
}

/// Custo de uma conversa do Claude pelo transcript e pelas tarifas, sem iniciar a coleta global.
pub fn claude(collector: &Collector, transcript: &Path) -> Result<SessionCost, CollectError> {
    let index = collector.index()?;
    let rows = claude::try_session_rows(index, transcript, collector.areas(), &collector.claude_roots())
        .map_err(CollectError::Index)?;
    // Reler tarifas só depois do índice, como o custo do Codex.
    let mut pricing = collector.pricing();
    pricing.reload_if_changed();
    Ok(estimate_rows(rows, &pricing))
}
