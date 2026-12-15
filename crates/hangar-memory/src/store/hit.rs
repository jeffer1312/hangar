//! Projeção da consulta. O trecho e as relações não integram a revisão persistida.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use hangar_dream::secrets::scrub;

use super::{Kind, Note, valid_id};

#[derive(Debug, Serialize)]
pub struct SearchHit {
    #[serde(flatten)]
    pub note: Note,
    pub snippet: String,
    pub origin: Origin,
    pub evidence_status: EvidenceStatus,
    pub relations: Vec<Relation>,
    pub incoming_relations: Vec<Relation>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Declared,
    Transcript,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    NotProvided,
    Unverified,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Relation {
    pub id: String,
    pub kind: String,
}

impl SearchHit {
    pub(super) fn new(mut note: Note, snippet: String, incoming: Vec<Relation>) -> Self {
        let relations = note.relations();
        note.links = ids(&relations);
        note.backlinks = ids(&incoming);
        Self {
            snippet: scrub(&snippet[..snippet.floor_char_boundary(1024)]).into_owned(),
            origin: note.origin(),
            evidence_status: if note.evidence.is_some() {
                EvidenceStatus::Unverified
            } else {
                EvidenceStatus::NotProvided
            },
            relations,
            incoming_relations: incoming,
            note,
        }
    }
}

impl Note {
    /// O formato identifica a origem relatada. Disponibilidade depende de abrir a fonte com autorização.
    pub fn origin(&self) -> Origin {
        if self.kind == Kind::Summary
            && let Some(raw) = &self.evidence
            && let Ok(reference) = serde_json::from_str::<serde_json::Value>(raw)
            && ["provider", "conversation", "first", "last"]
                .iter()
                .all(|key| reference[*key].as_str().is_some_and(|s| !s.is_empty()))
            && reference["sources"].as_array().is_some_and(|sources| {
                !sources.is_empty()
                    && sources
                        .iter()
                        .all(|s| s.as_str().is_some_and(|v| !v.is_empty()))
            })
        {
            Origin::Transcript
        } else {
            Origin::Declared
        }
    }

    /// Extrai ligações entre conceitos no formato padrão de links Markdown do OKF (§6.1),
    /// resolvendo caminhos relativos (`../decisions/foo.md`, `./bar.md`) e absolutos (`/foo.md`).
    pub(super) fn relations(&self) -> Vec<Relation> {
        static LINK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"\[[^\]\n]*\]\(([^()\s\n]+)(?:\s+(?:"[^"\n]*"|'[^'\n]*'))?\)"#)
                .expect("expressão de link OKF")
        });
        let mut relations = BTreeSet::new();
        for caps in LINK.captures_iter(&self.body) {
            let target = caps[1].split('#').next().unwrap_or("");
            if target.contains("://") {
                continue;
            }
            let Some(resolved) = resolve_target(&self.id, target) else {
                continue;
            };
            if resolved != self.id && (valid_id(&resolved) || crate::layer::valid_qualified(&resolved)) {
                relations.insert(Relation {
                    id: resolved,
                    kind: "link".into(),
                });
            }
        }
        relations.into_iter().collect()
    }
}

fn resolve_target(source_id: &str, target: &str) -> Option<String> {
    let md_path = target.strip_suffix(".md")?;
    let mut parts: Vec<&str> = if md_path.starts_with('/') {
        Vec::new()
    } else if let Some((dir, _)) = source_id.rsplit_once('/') {
        dir.split('/').collect()
    } else {
        Vec::new()
    };
    // Subir além da raiz do store só vale para a pasta reservada de uma camada, um nível acima.
    let mut layer = None;
    let mut escaped = false;
    for piece in md_path.trim_start_matches('/').split('/') {
        match piece {
            "" | "." => {}
            ".." if parts.is_empty() && !escaped && layer.is_none() => escaped = true,
            ".." => {
                parts.pop()?;
            }
            seg if escaped && layer.is_none() => layer = Some(crate::layer::Layer::from_dir(seg)?),
            seg => parts.push(seg),
        }
    }
    if parts.is_empty() || escaped && layer.is_none() {
        return None;
    }
    let local = parts.join("/");
    Some(match layer {
        Some(layer) => crate::layer::qualify(layer, &local),
        None => local,
    })
}

// Ambas as direções vêm ordenadas por ID e tipo.
pub(super) fn ids(relations: &[Relation]) -> Vec<String> {
    let mut ids: Vec<_> = relations
        .iter()
        .map(|relation| relation.id.clone())
        .collect();
    ids.dedup();
    ids
}
