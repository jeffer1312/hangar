use std::collections::{BTreeSet, HashMap, HashSet};

use hangar_core::pycompat::{pyjson, truthy};
use serde_json::{Value, json};

use crate::TransferError;

type Result<T> = std::result::Result<T, TransferError>;
const SCHEMA: &str = "session_transfer_invalid_source_schema";
pub const MAX_REQUEST_BYTES: usize = 7 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedContext {
    pub items: Vec<Value>,
    pub selected_uuids: BTreeSet<String>,
    pub source_digest: String,
    pub max_output_bytes: usize,
    pub source_limitations: Vec<String>,
    /// Mensagens com imagem cuja imagem não vai ao destino; a conversa avisa quem continuou.
    pub omitted_images: usize,
}

pub fn reconstruct_chain(records: &[Value]) -> Result<Vec<&Value>> {
    let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, row) in records.iter().enumerate() {
        if !row.is_object() {
            return Err(TransferError::new(SCHEMA));
        }
        string(&row["type"], SCHEMA)?;
        for flag in ["isSidechain", "isCompactSummary", "isMeta"] {
            if row.get(flag).is_some_and(|v| !v.is_boolean()) {
                return Err(TransferError::new(SCHEMA));
            }
        }
        if !row["uuid"].is_null() {
            positions
                .entry(string(&row["uuid"], SCHEMA)?)
                .or_default()
                .push(i);
        }
    }
    let explicit = records
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| r["type"] == "last-prompt" && !truthy(&r["isSidechain"]));
    let mut leaf = if let Some((index, row)) = explicit {
        let reference = string(&row["leafUuid"], "session_transfer_source_leaf_invalid")?;
        positions
            .get(reference)
            .and_then(|v| v.iter().rev().find(|&&i| i < index))
            .copied()
            .ok_or_else(|| TransferError::new("session_transfer_source_leaf_invalid"))?
    } else {
        records
            .iter()
            .rposition(|r| {
                matches!(r["type"].as_str(), Some("user" | "assistant"))
                    && !truthy(&r["isSidechain"])
            })
            .ok_or_else(|| TransferError::new("session_transfer_no_source_leaf"))?
    };
    let mut indices = Vec::new();
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(leaf) {
            return Err(TransferError::new("session_transfer_source_cycle"));
        }
        let row = &records[leaf];
        if truthy(&row["isSidechain"]) || row.get("parentUuid").is_none() {
            return Err(TransferError::new(
                "session_transfer_unsupported_source_topology",
            ));
        }
        string(&row["uuid"], SCHEMA)?;
        indices.push(leaf);
        let mut parent = &row["parentUuid"];
        if parent.is_null() && row["subtype"] == "compact_boundary" {
            string(
                &row["logicalParentUuid"],
                "session_transfer_source_parent_missing",
            )?;
            parent = &row["logicalParentUuid"];
        } else if !row["logicalParentUuid"].is_null() && row["subtype"] != "compact_boundary" {
            return Err(TransferError::new(
                "session_transfer_unsupported_source_topology",
            ));
        }
        if parent.is_null() {
            break;
        }
        let versions = positions.get(string(parent, SCHEMA)?);
        leaf = versions
            .and_then(|v| v.iter().rev().find(|&&i| i < leaf))
            .copied()
            .ok_or_else(|| {
                TransferError::new(
                    if versions.is_some_and(|v| v.iter().any(|i| seen.contains(i))) {
                        "session_transfer_source_cycle"
                    } else {
                        "session_transfer_source_parent_missing"
                    },
                )
            })?;
    }
    let chain: Vec<_> = indices
        .into_iter()
        .rev()
        .map(|i| &records[i])
        .filter(|r| !truthy(&r["isCompactSummary"]))
        .collect();
    if !chain
        .iter()
        .any(|r| matches!(r["type"].as_str(), Some("user" | "assistant")))
    {
        return Err(TransferError::new("session_transfer_no_source_leaf"));
    }
    Ok(chain)
}

pub fn serialized_batches(items: &[Value], max_request_bytes: usize) -> Result<Vec<Vec<Value>>> {
    if max_request_bytes == 0 {
        return Err(TransferError::new(
            "session_transfer_invalid_transport_limit",
        ));
    }
    let limit = max_request_bytes.min(MAX_REQUEST_BYTES);
    let envelope = json!({"jsonrpc":"2.0","id":u64::MAX,"method":"thread/inject_items","params":{"threadId":"f".repeat(36),"items":[]}});
    let overhead = pyjson::dumps(&envelope, false).len() + 1;
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    let mut size = overhead;
    for item in items {
        let item_size = pyjson::dumps(item, false).len();
        if overhead + item_size > limit {
            return Err(TransferError::new("session_transfer_source_item_too_large"));
        }
        if size + item_size + if batch.is_empty() { 0 } else { 2 } > limit {
            batches.push(std::mem::take(&mut batch));
            size = overhead;
        }
        size += item_size + if batch.is_empty() { 0 } else { 2 };
        batch.push(item.clone());
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    Ok(batches)
}

fn string<'a>(value: &'a Value, code: &str) -> Result<&'a str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| TransferError::new(code))
}
