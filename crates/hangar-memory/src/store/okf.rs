//! Serialização e leitura de documentos OKF v0.2 (conceitos, `index.md` e `log.md`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{Kind, Note, Origin, Validity, sanitize};
use crate::Error;

pub(crate) const OKF_VERSION: &str = "0.2";
const MAX_LOG_ENTRIES: usize = 500;

pub(crate) struct Concept {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) kind: Kind,
}

#[derive(Deserialize, Serialize)]
struct Frontmatter {
    #[serde(rename = "type")]
    concept_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated: Option<ActorEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hangar: Option<HangarMeta>,
}

#[derive(Deserialize, Serialize)]
struct ActorEvent {
    by: String,
    at: String,
}

#[derive(Deserialize, Serialize)]
struct SourceEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct HangarMeta {
    id: String,
    revision: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pinned: bool,
    #[serde(default)]
    validity: Validity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reviewed_versions: Vec<String>,
}

trait GeneratedTime {
    fn as_deref_time(&self) -> Option<DateTime<Utc>>;
}

impl GeneratedTime for Option<ActorEvent> {
    fn as_deref_time(&self) -> Option<DateTime<Utc>> {
        let event = self.as_ref()?;
        if event.by.trim().is_empty() {
            return None;
        }
        DateTime::parse_from_rfc3339(&event.at)
            .ok()
            .map(|dt| dt.with_timezone(&Utc))
    }
}

pub(crate) fn kind_to_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "Note",
        Kind::Summary => "Summary",
        Kind::Decision => "Decision",
        Kind::Solution => "Solution",
        Kind::Inbox => "Inbox",
    }
}

/// Constrói um link Markdown relativo OKF entre dois Concept IDs do mesmo bundle.
pub fn relative_link(from_id: &str, to_id: &str) -> String {
    let from_dir = from_id.rsplit_once('/').map(|(d, _)| d);
    let (to_dir, to_file) = match to_id.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, to_id),
    };
    match (from_dir, to_dir) {
        (Some(fd), Some(td)) if fd == td => format!("./{to_file}.md"),
        (Some(_), Some(_)) => format!("../{to_id}.md"),
        (Some(_), None) => format!("../{to_file}.md"),
        (None, _) => format!("./{to_id}.md"),
    }
}

pub(crate) fn clean_label(text: &str) -> String {
    text.replace(['\r', '\n', '[', ']'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Serializa uma nota como documento OKF v0.2 com frontmatter YAML e corpo Markdown.
///
/// # Errors
/// Retorna [Error::Unavailable] se o frontmatter não puder ser serializado com segurança.
pub(crate) fn render_note(note: &Note) -> Result<String, Error> {
    let (sources, extra_evidence) = build_sources(note);
    let frontmatter = Frontmatter {
        concept_type: kind_to_type(note.kind).to_owned(),
        title: Some(note.title.clone()),
        description: one_line_summary(&note.body, 140),
        status: Some(if note.kind == Kind::Inbox && note.validity == Validity::Current {
            "draft".to_owned()
        } else {
            validity_to_status(note.validity).to_owned()
        }),
        generated: Some(ActorEvent {
            by: actor_for(note),
            at: note.updated_at.to_rfc3339(),
        }),
        sources,
        hangar: Some(HangarMeta {
            id: note.id.clone(),
            revision: note.revision,
            pinned: note.pinned,
            validity: note.validity,
            evidence: extra_evidence,
            reviewed_versions: note.reviewed_versions.clone(),
        }),
    };
    let yaml = serde_saphyr::to_string(&frontmatter).map_err(|_| Error::Unavailable)?;
    let yaml = yaml
        .strip_prefix("---\n")
        .unwrap_or(&yaml)
        .trim_end_matches('\n');
    if yaml.is_empty() || yaml.lines().any(|line| line == "---") {
        return Err(Error::Unavailable);
    }
    Ok(format!("---\n{yaml}\n---\n{}", note.body))
}

/// Separa frontmatter YAML delimitado por `---` do corpo Markdown sem alterar quebras do corpo.
pub(crate) fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let stripped = line.strip_suffix('\n').unwrap_or(line);
        let stripped = stripped.strip_suffix('\r').unwrap_or(stripped);
        if stripped == "---" {
            let yaml = rest[..offset].trim_end_matches(['\r', '\n']);
            let body = &rest[offset + line.len()..];
            return Some((yaml, body));
        }
        offset += line.len();
    }
    None
}

/// Lê uma nota armazenada em formato OKF v0.2, validando identidade e revisão.
///
/// # Errors
/// Retorna [Error::Unavailable] para frontmatter ausente, YAML inválido ou metadados divergentes.
pub(crate) fn parse_note(
    text: &str,
    expected_id: &str,
    expected_revision: Option<u64>,
) -> Result<Note, Error> {
    let (yaml, body) = split_frontmatter(text).ok_or(Error::Unavailable)?;
    let meta: Frontmatter = serde_saphyr::from_str(yaml).map_err(|_| Error::Unavailable)?;
    if meta.concept_type.trim().is_empty() {
        return Err(Error::Unavailable);
    }
    let hangar = meta.hangar.ok_or(Error::Unavailable)?;
    if hangar.id != expected_id || hangar.revision == 0 {
        return Err(Error::Unavailable);
    }
    if expected_revision.is_some_and(|rev| hangar.revision != rev) {
        return Err(Error::Unavailable);
    }
    let title = meta
        .title
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::Unavailable)?;
    let updated_at = meta.generated.as_deref_time().ok_or(Error::Unavailable)?;
    let evidence = hangar
        .evidence
        .or_else(|| meta.sources.into_iter().next().map(|s| s.resource));
    let mut note = Note {
        id: hangar.id,
        revision: hangar.revision,
        title,
        body: body.to_owned(),
        kind: type_to_kind(&meta.concept_type),
        evidence,
        pinned: hangar.pinned,
        validity: hangar.validity,
        updated_at,
        links: Vec::new(),
        backlinks: Vec::new(),
        reviewed_versions: hangar.reviewed_versions,
    };
    sanitize(&mut note).map_err(|_| Error::Unavailable)?;
    Ok(note)
}

/// Lê um documento OKF v0.2 externo (para importação). Exige frontmatter YAML com `type` não-vazio.
///
/// # Errors
/// Retorna [Error::Invalid] quando o documento não cumpre os requisitos mínimos do OKF v0.2 (§11).
pub(crate) fn parse_concept(text: &str, fallback_name: Option<&str>) -> Result<Concept, Error> {
    let clean = text.replace("\r\n", "\n");
    let (yaml, raw_body) = split_frontmatter(clean.trim()).ok_or(Error::Invalid)?;
    let meta: Frontmatter = serde_saphyr::from_str(yaml).map_err(|_| Error::Invalid)?;
    if meta.concept_type.trim().is_empty() {
        return Err(Error::Invalid);
    }
    let content = raw_body.trim();
    let (first, rest) = content.split_once('\n').unwrap_or((content, ""));
    let derived_name = fallback_name.map(|name| {
        name.rsplit('/')
            .next()
            .unwrap_or(name)
            .trim_end_matches(".md")
    });
    let title = meta
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| first.strip_prefix("# ").map(str::trim))
        .or(derived_name)
        .unwrap_or("")
        .to_owned();
    let body = if meta.title.is_none() && first.starts_with("# ") && !rest.trim().is_empty() {
        rest.trim().to_owned()
    } else {
        content.to_owned()
    };
    Ok(Concept {
        title,
        body,
        kind: type_to_kind(&meta.concept_type),
    })
}

/// Verifica se o `index.md` da raiz declara `okf_version: "0.2"` no frontmatter (§12).
pub(crate) fn has_version_0_2(index_md: &str) -> bool {
    #[derive(Deserialize)]
    struct IndexMeta {
        okf_version: Option<String>,
    }
    let clean = index_md.replace("\r\n", "\n");
    let Some((yaml, _)) = split_frontmatter(&clean) else {
        return false;
    };
    serde_saphyr::from_str::<IndexMeta>(yaml)
        .ok()
        .and_then(|m| m.okf_version)
        .is_some_and(|v| v.trim() == OKF_VERSION)
}

/// Índices OKF gerados para a raiz (`index.md`) e cada subpasta de categoria (`<pasta>/index.md`).
pub(crate) struct RenderedIndexes {
    pub(crate) root: String,
    pub(crate) categories: std::collections::BTreeMap<String, String>,
}

/// Gera o `index.md` da raiz e o `index.md` de cada subpasta conforme OKF v0.2 (§2, §8 e §12).
pub(crate) fn render_indexes(notes: &[&Note]) -> RenderedIndexes {
    let active: Vec<&Note> = notes
        .iter()
        .copied()
        .filter(|note| note.validity == Validity::Current)
        .collect();
    let mut by_dir: std::collections::BTreeMap<String, Vec<&Note>> =
        std::collections::BTreeMap::new();
    let mut root_notes: Vec<&Note> = Vec::new();
    for note in &active {
        if let Some((dir, _)) = note.id.split_once('/') {
            by_dir.entry(dir.to_owned()).or_default().push(*note);
        } else {
            root_notes.push(*note);
        }
    }
    let mut categories = std::collections::BTreeMap::new();
    for (dir, mut items) in by_dir {
        sort_notes(&mut items);
        let heading = category_heading(&dir);
        let mut out = format!("# {heading}\n\n");
        for note in &items {
            let file = note
                .id
                .split_once('/')
                .map(|(_, f)| f)
                .unwrap_or(&note.id);
            let label = note_label(note);
            if let Some(summary) = one_line_summary(&note.body, 120) {
                out.push_str(&format!("* [{label}]({file}.md) - {summary}\n"));
            } else {
                out.push_str(&format!("* [{label}]({file}.md)\n"));
            }
        }
        categories.insert(dir, out);
    }

    let root = if categories.is_empty() {
        render_index_body(notes, true)
    } else {
        let mut out = format!("---\nokf_version: \"{OKF_VERSION}\"\n---\n# Memory\n");
        let pinned: Vec<&Note> = active.iter().copied().filter(|n| n.pinned).collect();
        if !pinned.is_empty() {
            let mut pinned = pinned;
            sort_notes(&mut pinned);
            out.push_str("\n## Fixadas\n\n");
            for note in pinned {
                let label = note_label(note);
                out.push_str(&format!("* [{label}]({}.md)\n", note.id));
            }
        }
        out.push_str("\n## Categorias\n\n");
        for dir in ["inbox", "decisions", "solutions", "notes", "sessions"] {
            if let Some(cat_md) = categories.get(dir) {
                let count = cat_md.lines().filter(|l| l.starts_with("* ")).count();
                let heading = category_heading(dir);
                out.push_str(&format!(
                    "* [{heading}]({dir}/index.md) ({count})\n"
                ));
            }
        }
        for (dir, cat_md) in &categories {
            if !matches!(
                dir.as_str(),
                "inbox" | "decisions" | "solutions" | "notes" | "sessions"
            ) {
                let count = cat_md.lines().filter(|l| l.starts_with("* ")).count();
                let heading = category_heading(dir);
                out.push_str(&format!("* [{heading}]({dir}/index.md) ({count})\n"));
            }
        }
        if !root_notes.is_empty() {
            sort_notes(&mut root_notes);
            out.push_str("\n## Outras notas\n\n");
            for note in root_notes {
                let label = note_label(note);
                if let Some(summary) = one_line_summary(&note.body, 120) {
                    out.push_str(&format!("* [{label}]({}.md) - {summary}\n", note.id));
                } else {
                    out.push_str(&format!("* [{label}]({}.md)\n", note.id));
                }
            }
        }
        out
    };
    RenderedIndexes { root, categories }
}

/// Gera o `index.md` respeitando um limite máximo em bytes (ex.: pacote portátil).
pub(crate) fn render_index_bounded(notes: &[Note], max_bytes: usize) -> String {
    let notes: Vec<&Note> = notes.iter().collect();
    let full = render_index_body(&notes, true);
    if full.len() <= max_bytes {
        return full;
    }
    let compact = render_index_body(&notes, false);
    if compact.len() <= max_bytes {
        return compact;
    }
    format!("---\nokf_version: \"{OKF_VERSION}\"\n---\n# Memory\n")
}

/// Atualiza o `log.md` no formato cronológico do OKF v0.2 (§9), mantendo as entradas mais recentes.
pub(crate) fn update_log(existing: Option<&str>, date: &str, verb: &str, message: &str) -> String {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(content) = existing {
        for line in content.lines() {
            if let Some(heading) = line.strip_prefix("## ") {
                let day = heading.trim();
                if !day.is_empty() {
                    sections.push((day.to_owned(), Vec::new()));
                }
            } else if line.starts_with("* ")
                && let Some((_, items)) = sections.last_mut()
            {
                items.push(line.to_owned());
            }
        }
    }
    let single_line = message
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let entry = format!("* **{verb}**: {single_line}");
    // A operação refeita depois de uma falha não repete a linha que a tentativa anterior deixou.
    if let Some(content) = existing
        && sections.iter().any(|(_, items)| items.contains(&entry))
    {
        return content.to_owned();
    }
    if let Some((_, items)) = sections.first_mut().filter(|(day, _)| day == date) {
        items.insert(0, entry);
    } else {
        sections.insert(0, (date.to_owned(), vec![entry]));
    }
    let mut out = String::from("# Directory Update Log\n");
    let mut count = 0;
    for (day, items) in sections {
        if count >= MAX_LOG_ENTRIES || items.is_empty() {
            break;
        }
        out.push_str(&format!("\n## {day}\n"));
        for item in items {
            if count >= MAX_LOG_ENTRIES {
                break;
            }
            out.push_str(&item);
            out.push('\n');
            count += 1;
        }
    }
    out
}

pub(crate) fn log_link(note: &Note) -> String {
    let label = clean_label(&note.title);
    let label = if label.is_empty() {
        note.id.as_str()
    } else {
        label.as_str()
    };
    format!("[{label}](/{}.md)", note.id)
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn type_to_kind(value: &str) -> Kind {
    match value.trim().to_ascii_lowercase().as_str() {
        "summary" => Kind::Summary,
        "decision" => Kind::Decision,
        "solution" => Kind::Solution,
        "inbox" => Kind::Inbox,
        // OKF §4.1: consumidores devem tolerar tipos desconhecidos como conceito genérico.
        _ => Kind::Note,
    }
}

fn validity_to_status(validity: Validity) -> &'static str {
    match validity {
        Validity::Current => "stable",
        Validity::Superseded | Validity::Invalid => "deprecated",
        Validity::Conflicted => "draft",
    }
}

fn actor_for(note: &Note) -> String {
    if note.id.starts_with("dream-")
        || note.id.starts_with("sessions/dream-")
        || note
            .evidence
            .as_deref()
            .is_some_and(|s| s.starts_with("Sonho "))
    {
        "process:hangar-dream".to_owned()
    } else if note
        .evidence
        .as_deref()
        .is_some_and(|s| s.starts_with("Importação "))
    {
        "process:hangar-import".to_owned()
    } else {
        format!("hangar/{}", env!("CARGO_PKG_VERSION"))
    }
}

fn build_sources(note: &Note) -> (Vec<SourceEntry>, Option<String>) {
    let Some(evidence) = &note.evidence else {
        return (Vec::new(), None);
    };
    if note.origin() == Origin::Transcript
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(evidence)
        && let (Some(provider), Some(conversation), Some(first), Some(last)) = (
            value["provider"].as_str(),
            value["conversation"].as_str(),
            value["first"].as_str(),
            value["last"].as_str(),
        )
    {
        return (
            vec![SourceEntry {
                id: Some("transcript".to_owned()),
                resource: format!("{provider}/{conversation}#{first}..{last}"),
                title: Some("Transcript".to_owned()),
            }],
            Some(evidence.clone()),
        );
    }
    (
        vec![SourceEntry {
            id: Some("evidence".to_owned()),
            resource: evidence.clone(),
            title: None,
        }],
        None,
    )
}

fn one_line_summary(text: &str, max_bytes: usize) -> Option<String> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let end = collapsed.floor_char_boundary(max_bytes);
    let mut out = collapsed[..end].trim_end().to_owned();
    if end < collapsed.len() {
        out.push('…');
    }
    Some(out)
}

fn category_heading(dir: &str) -> &str {
    match dir {
        "inbox" => "Entrada (Inbox)",
        "decisions" => "Decisões",
        "solutions" => "Soluções",
        "notes" => "Notas",
        "sessions" => "Sessões",
        other => other,
    }
}

fn note_label(note: &Note) -> String {
    let label = clean_label(&note.title);
    if label.is_empty() {
        note.id.clone()
    } else {
        label
    }
}

fn sort_notes(notes: &mut [&Note]) {
    notes.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn render_index_body(notes: &[&Note], include_summary: bool) -> String {
    let mut active: Vec<&Note> = notes
        .iter()
        .copied()
        .filter(|note| note.validity == Validity::Current)
        .collect();
    sort_notes(&mut active);
    let mut out = format!("---\nokf_version: \"{OKF_VERSION}\"\n---\n# Memory\n");
    if !active.is_empty() {
        out.push('\n');
        for note in active {
            let label = note_label(note);
            if include_summary && let Some(summary) = one_line_summary(&note.body, 120) {
                out.push_str(&format!("* [{label}]({}.md) - {summary}\n", note.id));
            } else {
                out.push_str(&format!("* [{label}]({}.md)\n", note.id));
            }
        }
    }
    out
}
