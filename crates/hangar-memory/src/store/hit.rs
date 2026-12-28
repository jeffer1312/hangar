//! Projeção da consulta. O trecho e as relações não integram a revisão persistida.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::{Captures, Regex};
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

impl SearchHit {
    pub(super) fn new(mut note: Note, snippet: String, incoming: Vec<String>, named: Vec<String>) -> Self {
        let links: BTreeSet<String> = note.relations().into_iter().chain(named).collect();
        note.links = links.into_iter().collect();
        note.backlinks = incoming;
        Self {
            snippet: scrub(&snippet[..snippet.floor_char_boundary(1024)]).into_owned(),
            origin: note.origin(),
            evidence_status: if note.evidence.is_some() {
                EvidenceStatus::Unverified
            } else {
                EvidenceStatus::NotProvided
            },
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
    pub(super) fn relations(&self) -> Vec<String> {
        let mut relations = BTreeSet::new();
        for caps in LINK.captures_iter(&self.body) {
            let Some(resolved) = resolve_link(&self.id, &caps[2]) else {
                continue;
            };
            if resolved != self.id && (valid_id(&resolved) || crate::layer::valid_qualified(&resolved)) {
                relations.insert(resolved);
            }
        }
        // Com a pasta no nome, o `[[pasta/nota]]` já diz o ID.
        relations.extend(NAME.captures_iter(&self.body).filter_map(|caps| full_id(&caps[1])).filter(|id| *id != self.id));
        relations.into_iter().collect()
    }

    /// Nomes citados no formato `[[nota]]`, `[[pasta/nota]]`, `[[nota#parte]]` e `[[nota|texto]]`, como o
    /// índice os guarda. Quem resolve o nome para uma nota é o índice.
    pub(super) fn named_targets(&self) -> BTreeSet<String> {
        NAME.captures_iter(&self.body)
            .filter(|caps| full_id(&caps[1]).is_none())
            .filter_map(|caps| name_slug(&caps[1]))
            .collect()
    }
}

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\[([^\]\n]*)\]\(([^()\s\n]+)(?:\s+(?:"[^"\n]*"|'[^'\n]*'))?\)"#).expect("expressão de link OKF")
});
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[([^\[\]|#\n]+)(?:#[^\[\]|\n]*)?(?:\|([^\[\]\n]*))?\]\]").expect("expressão de [[nota]]")
});

fn name_slug(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches(".md");
    super::slug_of(name.rsplit('/').next().unwrap_or(name))
}

/// O ID de um `[[pasta/nota]]`; `None` no nome sem pasta ou que não forma um ID.
fn full_id(name: &str) -> Option<String> {
    let id = name.trim().trim_end_matches(".md");
    (id.contains('/') && valid_id(id)).then(|| id.to_owned())
}

/// Os nomes por que um `[[nota]]` acha a nota, cada um com a precedência dele.
fn claims(id: &str, title: &str) -> impl Iterator<Item = (String, (bool, String))> {
    [(name_slug(id), false), (super::slug_of(title), true)].into_iter().filter_map(move |(name, by_title)| Some((name?, (by_title, id.to_owned()))))
}

/// Notas que saíram do acervo e, de cada uma, o ID (qualificado, se for de camada) da que ficou no lugar.
#[derive(Default)]
pub struct Moved {
    ids: BTreeMap<String, Option<String>>,
    /// Como um `[[nota]]` pode chamar cada uma. Disputado, o nome é de quem o índice escolheria: o do arquivo vale
    /// antes do título, e depois o menor ID.
    names: BTreeMap<String, (bool, String)>,
}

impl Moved {
    pub fn insert(&mut self, id: &str, title: &str, to: Option<String>) {
        for (name, claim) in claims(id, title) {
            match self.names.get(&name) {
                Some(holder) if *holder <= claim => {}
                _ => _ = self.names.insert(name, claim),
            }
        }
        self.ids.insert(id.to_owned(), to);
    }

    /// O nome que o índice já resolvia para uma nota que ficou continua sendo dela.
    pub fn spare<'a>(&mut self, staying: impl IntoIterator<Item = &'a Note>) {
        for note in staying {
            for (name, claim) in claims(&note.id, &note.title) {
                if self.names.get(&name).is_some_and(|holder| claim < *holder) {
                    self.names.remove(&name);
                }
            }
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains_key(id)
    }

    /// Quem saiu, pelo nome de um `[[nota]]`; com a pasta no nome, só o ID inteiro serve.
    fn named(&self, name: &str) -> Option<&str> {
        match full_id(name) {
            Some(id) => self.ids.get_key_value(&id).map(|(id, _)| id.as_str()),
            None => self.names.get(&name_slug(name)?).map(|(_, id)| id.as_str()),
        }
    }

    /// Onde o conteúdo de `id` foi parar: a substituta também pode ter saído.
    pub fn end_of<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let mut at = id;
        for _ in 0..=self.ids.len() {
            match self.ids.get(at) {
                Some(next) => at = next.as_deref()?,
                None => return Some(at),
            }
        }
        None
    }

    /// O corpo de `from` com os links para as que saíram levados à substituta, ou só com o texto deles quando
    /// não há nenhuma. A linha que só dizia "Relacionado" a uma delas sai inteira.
    pub fn retarget(&self, from: &str, body: &str) -> String {
        let href = |id: &str| {
            let (layer, local) = crate::layer::split(self.end_of(id).filter(|to| *to != from)?);
            crate::layer::link(crate::layer::Layer::Project, from, layer, local)
        };
        let mut lines = Vec::new();
        for line in body.split('\n') {
            let mut lost = false;
            let mut swap = |label: &str, id: &str| match href(id) {
                Some(href) => format!("[{label}]({href})"),
                None => {
                    lost = true;
                    label.to_owned()
                }
            };
            let next = LINK.replace_all(line, |caps: &Captures<'_>| match resolve_link(from, &caps[2]) {
                Some(id) if self.ids.contains_key(&id) => swap(&caps[1], &id),
                _ => caps[0].to_owned(),
            });
            let next = NAME.replace_all(&next, |caps: &Captures<'_>| match self.named(&caps[1]) {
                Some(id) => swap(caps.get(2).map_or(&caps[1], |label| label.as_str()).trim(), id),
                None => caps[0].to_owned(),
            });
            // Só a linha que era a referência e mais nada: o que alguém escreveu junto fica.
            let only_link = || line.trim().strip_prefix("Relacionado: ").is_some_and(|rest| LINK.find(rest).is_some_and(|m| m.as_str() == rest));
            if lost && only_link() {
                continue;
            }
            lines.push(next.into_owned());
        }
        lines.join("\n")
    }
}

/// O ID para o qual um link Markdown de `source_id` aponta, sem a âncora; `None` se não for de uma nota.
fn resolve_link(source_id: &str, href: &str) -> Option<String> {
    let target = href.split('#').next().unwrap_or("");
    if target.contains("://") { None } else { resolve_target(source_id, target) }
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
