//! Capacidade `central_widgets`: permite que conectores externos publiquem widgets declarativos
//! na tela inicial Central usando os mesmos blocos visuais dos widgets nativos.
use std::collections::HashSet;

use hangar_api::central::{WidgetBlock, WidgetStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::protocol::ConnectorError;

pub const CAPABILITY: &str = "central_widgets";
pub const VERSION: u32 = 1;
pub const LIST: &str = "central_widgets.list";
pub const SNAPSHOT: &str = "central_widgets.snapshot";

const MIN_TTL_SECS: u64 = 15;
const MAX_TTL_SECS: u64 = 86_400;
const DEFAULT_TTL_SECS: u64 = 300;
const MAX_WIDGETS: usize = 16;
const MAX_BLOCKS: usize = 12;
const MAX_ITEMS_PER_BLOCK: usize = 16;
const MAX_SPARK_POINTS: usize = 90;
const MAX_FOOTER_ITEMS: usize = 6;
const MAX_URL_BYTES: usize = 2048;

fn valid_text(value: &str, max_chars: usize) -> bool {
    !value.contains('\0') && value.chars().count() <= max_chars
}

fn valid_opt_text(value: &Option<String>, max_chars: usize) -> bool {
    value.as_deref().is_none_or(|s| valid_text(s, max_chars))
}

fn valid_http_url(raw: &str) -> bool {
    if raw.len() > MAX_URL_BYTES || raw.chars().any(char::is_control) {
        return false;
    }
    reqwest::Url::parse(raw)
        .ok()
        .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

fn validate_block(block: &WidgetBlock) -> Result<(), ConnectorError> {
    match block {
        WidgetBlock::MetricSpark { value, secondary, series, footer } => {
            if !valid_text(value, 64)
                || !valid_opt_text(secondary, 120)
                || series.len() > MAX_SPARK_POINTS
                || series.iter().any(|v| !v.is_finite())
                || footer.len() > MAX_FOOTER_ITEMS
                || footer.iter().any(|f| !valid_text(f, 80))
            {
                return Err(ConnectorError::protocol("bloco metric_spark fora do contrato"));
            }
        }
        WidgetBlock::Meters { items } => {
            if items.len() > MAX_ITEMS_PER_BLOCK
                || items.iter().any(|row| {
                    !valid_text(&row.label, 80)
                        || !valid_text(&row.value, 64)
                        || !valid_opt_text(&row.detail, 120)
                        || row.pct.is_some_and(|p| !p.is_finite() || !(0.0..=100.0).contains(&p))
                })
            {
                return Err(ConnectorError::protocol("bloco meters fora do contrato"));
            }
        }
        WidgetBlock::List { items } => {
            if items.len() > MAX_ITEMS_PER_BLOCK
                || items.iter().any(|item| {
                    !valid_text(&item.title, 160)
                        || !valid_opt_text(&item.subtitle, 200)
                        || !valid_opt_text(&item.badge, 48)
                        || !valid_opt_text(&item.meta, 64)
                        || item.url.as_deref().is_some_and(|u| !valid_http_url(u))
                })
            {
                return Err(ConnectorError::protocol("bloco list fora do contrato"));
            }
        }
        WidgetBlock::StatusGrid { items } => {
            if items.len() > MAX_ITEMS_PER_BLOCK
                || items.iter().any(|tile| {
                    !valid_text(&tile.label, 64)
                        || !valid_text(&tile.value, 64)
                        || !valid_opt_text(&tile.detail, 120)
                })
            {
                return Err(ConnectorError::protocol("bloco status_grid fora do contrato"));
            }
        }
        WidgetBlock::Notice { text, .. } => {
            if !valid_text(text, 400) {
                return Err(ConnectorError::protocol("bloco notice fora do contrato"));
            }
        }
    }
    Ok(())
}

/// Declaração de um widget oferecido por um conector externo.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct WidgetSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_ttl")]
    pub ttl_secs: u64,
}

fn default_ttl() -> u64 {
    DEFAULT_TTL_SECS
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub widgets: Vec<WidgetSpec>,
}

/// Retrato devolvido por `central_widgets.snapshot` de um conector externo.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SnapshotReply {
    #[serde(default)]
    pub status: WidgetStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub blocks: Vec<WidgetBlock>,
}

impl Catalog {
    pub fn from_connector(value: Value) -> Result<Self, ConnectorError> {
        let mut catalog: Self = serde_json::from_value(value)
            .map_err(|error| ConnectorError::protocol(format!("widgets fora do contrato: {error}")))?;
        if catalog.widgets.len() > MAX_WIDGETS {
            return Err(ConnectorError::protocol(format!("catálogo acima de {MAX_WIDGETS} widgets")));
        }
        let mut ids = HashSet::new();
        for widget in &mut catalog.widgets {
            if !crate::manifest::valid_id(&widget.id) || !ids.insert(widget.id.clone()) {
                return Err(ConnectorError::protocol("id de widget inválido ou repetido"));
            }
            if widget.title.trim().is_empty() || widget.title.chars().count() > 120 || widget.title.contains('\0') {
                return Err(ConnectorError::protocol("título de widget fora do contrato"));
            }
            if widget.description.chars().count() > 400 || widget.description.contains('\0') {
                return Err(ConnectorError::protocol("descrição de widget fora do contrato"));
            }
            widget.ttl_secs = widget.ttl_secs.clamp(MIN_TTL_SECS, MAX_TTL_SECS);
        }
        Ok(catalog)
    }
}

impl SnapshotReply {
    pub fn from_connector(value: Value) -> Result<Self, ConnectorError> {
        let reply: Self = serde_json::from_value(value)
            .map_err(|error| ConnectorError::protocol(format!("retrato de widget fora do contrato: {error}")))?;
        if reply.blocks.len() > MAX_BLOCKS {
            return Err(ConnectorError::protocol(format!("widget acima de {MAX_BLOCKS} blocos")));
        }
        if reply.message.as_ref().is_some_and(|m| m.chars().count() > 500 || m.contains('\0')) {
            return Err(ConnectorError::protocol("mensagem de widget fora do contrato"));
        }
        for block in &reply.blocks {
            validate_block(block)?;
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_validates_ids_and_clamps_ttl() {
        let cat = Catalog::from_connector(json!({
            "widgets": [
                { "id": "obsidian-notes", "title": "Notas recentes", "ttl_secs": 3 }
            ]
        }))
        .unwrap();
        assert_eq!(cat.widgets.len(), 1);
        assert_eq!(cat.widgets[0].ttl_secs, MIN_TTL_SECS);

        assert!(Catalog::from_connector(json!({
            "widgets": [{ "id": "INVALIDO!", "title": "x" }]
        }))
        .is_err());
    }

    #[test]
    fn snapshot_accepts_declarative_blocks() {
        let snap = SnapshotReply::from_connector(json!({
            "status": "ready",
            "blocks": [
                { "kind": "notice", "text": "Tudo em dia", "tone": "ok" },
                { "kind": "list", "items": [{ "title": "Item", "url": "https://example.com/a" }] }
            ]
        }))
        .unwrap();
        assert_eq!(snap.status, WidgetStatus::Ready);
        assert_eq!(snap.blocks.len(), 2);

        // Decimais não canônicos sob serde_json/arbitrary_precision precisam desserializar sem falha.
        let non_canonical: Value = serde_json::from_str(
            r#"{
                "status": "ready",
                "blocks": [
                    { "kind": "metric_spark", "value": "5", "series": [1.0, 2.00, 3.50] },
                    { "kind": "meters", "items": [{ "label": "Disco", "value": "50%", "pct": 50.00 }] }
                ]
            }"#,
        )
        .unwrap();
        let snap2 = SnapshotReply::from_connector(non_canonical).unwrap();
        assert_eq!(snap2.blocks.len(), 2);
    }

    #[test]
    fn snapshot_rejects_bad_urls_and_oversized_blocks() {
        assert!(SnapshotReply::from_connector(json!({
            "status": "ready",
            "blocks": [
                { "kind": "list", "items": [{ "title": "Bad", "url": "javascript:alert(1)" }] }
            ]
        }))
        .is_err());

        assert!(SnapshotReply::from_connector(json!({
            "status": "ready",
            "blocks": [
                { "kind": "list", "items": [{ "title": "Sem host", "url": "https://" }] }
            ]
        }))
        .is_err());

        let too_many: Vec<_> = (0..20).map(|i| json!({ "title": format!("item-{i}") })).collect();
        assert!(SnapshotReply::from_connector(json!({
            "status": "ready",
            "blocks": [
                { "kind": "list", "items": too_many }
            ]
        }))
        .is_err());
    }
}
