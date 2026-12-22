//! O primeiro pedido só sugere notas com evidência suficiente.
use std::collections::BTreeMap;

use hangar_dream::secrets::scrub;

use crate::layer::{Layer, qualify, split};
use crate::store::{Note, Store, Validity};
use crate::{Error, fingerprint, semantic, summary};

const MAX_TERMS: usize = 8;
const MAX_HITS: usize = 2;
const MAX_LINKED: usize = 2;
const IGNORED: &str = "sim não nao oi olá ola ok boa bom dia noite tarde tudo bem continua continue continuar segue siga seguir faça faca fazer pode podes vamos isso aquilo assim valeu obrigado obrigada por favor simplesmente agora para você voce quero preciso aqui sobre qual onde com como porquê que dos das uma uns nas nos esse essa este esta aquela aquele meu minha the and with how this that what where why please thanks okay yes go certo prosseguir prossiga combinado perfeito beleza correto vale segue prossiga adiante aprovado aprovo pode vale blz feito vai manda bora ótimo otimo tranquilo tranquilo concordo finalize";

pub struct Prompt {
    query: String,
    terms: Vec<String>,
}

impl Prompt {
    pub fn remote_query(&self) -> Option<&str> {
        (!self.terms.iter().any(|term| is_identifier(term))).then_some(&self.query)
    }
}

pub struct Hit {
    pub id: String,
    pub revision: u64,
    digest: String,
    /// Veio por link de um acerto, não pelo pedido.
    linked: bool,
}

pub fn useful(text: &str) -> Option<Prompt> {
    if text.len() > 1024 {
        return None;
    }
    let text = text.trim();
    if text.is_empty()
        || summary::injected(text)
        || text.starts_with(['/', '!', '#', '['])
        || text.contains([
            '\0', '\n', '\r', ':', '@', '/', '\\', '<', '>', '\x60', '=', '{', '}',
        ])
        || scrub(text) != text
    {
        return None;
    }
    let mut terms = Vec::new();
    let mut identifier = false;
    for word in words(text) {
        if word.len() > 48 || word.chars().any(|c| c.is_ascii_digit()) && word.len() >= 24 {
            return None;
        }
        if word.chars().count() < 3 {
            continue;
        }
        let lower = word.to_lowercase();
        if lower.split(['_', '-']).any(|part| {
            matches!(
                part,
                "senha"
                    | "token"
                    | "password"
                    | "passwd"
                    | "secret"
                    | "chave"
                    | "segredo"
                    | "authorization"
                    | "bearer"
                    | "apikey"
                    | "key"
                    | "credential"
                    | "credencial"
            )
        }) || lower.ends_with("token")
            || lower.ends_with("secret")
            || lower.ends_with("apikey")
            || lower.ends_with("password")
            || lower.ends_with("passwd")
            || lower.ends_with("senha")
        {
            return None;
        }
        if IGNORED.split_whitespace().any(|w| w == lower)
            || terms.contains(&lower)
            || !word.chars().any(char::is_alphabetic)
        {
            continue;
        }
        identifier |= is_identifier(word);
        terms.push(lower);
    }
    if terms.iter().filter(|term| is_identifier(term)).count() > MAX_TERMS {
        return None;
    }
    terms.sort_by_key(|term| !is_identifier(term));
    terms.truncate(MAX_TERMS);
    if terms.is_empty() || (terms.len() == 1 && !identifier && terms[0].chars().count() < 5) {
        return None;
    }
    Some(Prompt {
        query: terms.join(" "),
        terms,
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|s| s.trim_matches(['-', '_']))
}

fn is_identifier(word: &str) -> bool {
    word.contains('_') || word.contains('-') && word.chars().any(|c| c.is_ascii_digit())
}

fn digest(note: &Note) -> String {
    fingerprint(format!("{}\0{}", note.title, note.body).as_bytes())
}

/// # Errors
/// Falhas no índice de texto ou na releitura da nota impedem a sugestão.
pub fn select(store: &Store, prompt: &Prompt, vector: Option<&[f32]>) -> Result<Vec<Hit>, Error> {
    let mut candidates = BTreeMap::<String, (usize, f64, bool)>::new();
    for term in &prompt.terms {
        for note in store.search(term, 12)? {
            let candidate = candidates.entry(note.id.clone()).or_default();
            candidate.0 += 1;
            candidate.2 |= is_identifier(term)
                && (note.id.eq_ignore_ascii_case(term)
                    || words(&note.title)
                        .chain(words(&note.body))
                        .any(|w| w.to_lowercase() == *term));
        }
    }
    if let Some(query) = vector
        && let Ok(neighbors) = semantic::scores(store, query, MAX_HITS)
    {
        if let Some((id, score)) = neighbors.first()
            && *score >= 0.65
            && neighbors
                .get(1)
                .is_none_or(|(_, next)| score - next >= 0.04)
        {
            candidates.entry(id.clone()).or_default().1 = *score;
        }
    }
    let has_identifier = prompt.remote_query().is_none();
    let mut ranked = candidates
        .into_iter()
        .filter_map(|(id, (matches, cosine, identifier))| {
            let enough = matches >= 2 || (matches == 1 && (identifier || prompt.terms.len() == 1));
            if (has_identifier && !identifier) || (!enough && cosine == 0.) {
                return None;
            }
            let score = matches as f64 / prompt.terms.len() as f64 + cosine;
            Some((id, score))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    let mut hits = Vec::new();
    for (id, _) in ranked.into_iter().take(MAX_HITS) {
        let note = store.get(&id)?;
        if note.validity == Validity::Current {
            hits.push(Hit {
                id,
                revision: note.revision,
                digest: digest(&note),
                linked: false,
            });
        }
    }
    Ok(hits)
}

/// Os canais de instrução recebem só referências geradas pelo servidor.
///
/// # Errors
/// Recusa falhas de leitura. Alterações ou exclusões descartam o resultado.
pub fn render(
    store: &Store,
    hits: &[Hit],
    provider: &str,
    opened: &[(String, u64)],
) -> Result<String, Error> {
    if hits.is_empty() {
        return Ok(String::new());
    }
    let mut notes = Vec::new();
    for hit in hits.iter().take(MAX_HITS) {
        match store.get(&hit.id) {
            Ok(note)
                if note.revision == hit.revision
                    && note.validity == Validity::Current
                    && digest(&note) == hit.digest =>
            {
                notes.push(note)
            }
            Ok(_) | Err(Error::NotFound) => return Ok(String::new()),
            Err(error) => return Err(error),
        }
    }
    Ok(render_notes(&notes, provider, opened))
}

fn already_opened(note: &Note, opened: &[(String, u64)]) -> bool {
    opened.iter().any(|(id, v)| note.id == *id && *v == note.revision)
}

/// O Claude recebe o texto das notas novas; os outros provedores, só referências.
fn renders_text(provider: &str, notes: &[Note], opened: &[(String, u64)]) -> bool {
    provider == "claude" && notes.iter().any(|n| !already_opened(n, opened))
}

fn render_notes(notes: &[Note], provider: &str, opened: &[(String, u64)]) -> String {
    let fresh: Vec<_> = notes.iter().filter(|n| !already_opened(n, opened)).cloned().collect();
    if provider == "claude" && !fresh.is_empty() {
        return crate::brief::render(&fresh);
    }
    // Fora do Claude só vão referências, e as que a abertura já mostrou (Codex) ficam de fora.
    let listed = if provider == "claude" { notes } else { fresh.as_slice() };
    if listed.is_empty() {
        return String::new();
    }
    let mut message="Memória privada do projeto no Hangar. Há referências históricas relacionadas ao pedido. Confira a fonte antes de agir.".to_owned();
    for note in listed {
        let method = match provider {
            "codex" | "claude" => format!("memory_read com id {}", note.id),
            "pi" | "omp" => format!("hangar-send --memory read {}", note.id),
            _ => return String::new(),
        };
        message.push_str(&format!("\n- {method} (revisão {})", note.revision));
    }
    message
}

/// Seleção nas três camadas: projeto primeiro, depois Pessoal e Conhecimento, até [MAX_HITS]
/// acertos e mais [MAX_LINKED] notas ligadas a eles (um nível). IDs de camada vêm qualificados.
/// A camada que falha fica de fora, com aviso no log.
///
/// # Errors
/// Como [select], para o projeto.
pub fn select_layers(
    project: &Store,
    memory_root: &std::path::Path,
    prompt: &Prompt,
    vector: Option<&[f32]>,
) -> Result<Vec<Hit>, Error> {
    let layers = crate::layer::available(memory_root);
    let mut hits = select(project, prompt, vector)?;
    for (layer, store) in &layers {
        if hits.len() >= MAX_HITS {
            break;
        }
        let found = match select(store, prompt, None) {
            Ok(found) => found,
            Err(error) => {
                crate::layer::left_out(*layer, &error);
                continue;
            }
        };
        for mut hit in found {
            hit.id = qualify(*layer, &hit.id);
            hits.push(hit);
        }
    }
    hits.truncate(MAX_HITS);
    let mut linked: Vec<Hit> = Vec::new();
    for index in 0..hits.len() {
        let Some(note) = resolve(project, &layers, &hits[index].id)? else { continue };
        let (layer, _) = split(&hits[index].id);
        for link in &note.links {
            if linked.len() == MAX_LINKED {
                break;
            }
            let target = match split(link) {
                (Layer::Project, local) => qualify(layer, local),
                _ => link.clone(),
            };
            if hits.iter().chain(&linked).any(|h| h.id == target) {
                continue;
            }
            // Uma ligada que não pôde ser lida não custa os acertos do pedido.
            if let Ok(Some(found)) = resolve(project, &layers, &target)
                && found.validity == Validity::Current
            {
                linked.push(Hit { id: target, revision: found.revision, digest: digest(&found), linked: true });
            }
        }
    }
    hits.extend(linked);
    Ok(hits)
}

/// Como [render], resolvendo cada ID qualificado na camada dele.
///
/// # Errors
/// Como [render].
pub fn render_layers(
    project: &Store,
    memory_root: &std::path::Path,
    hits: &[Hit],
    provider: &str,
    opened: &[(String, u64)],
) -> Result<String, Error> {
    Ok(render_layers_read(project, memory_root, hits, provider, opened)?.0)
}

/// Como [render_layers], com os IDs das notas lidas: acertos do pedido que foram inteiros no
/// texto. Nota já mostrada pela abertura, nota ligada e simples referência não são leitura.
///
/// # Errors
/// Como [render].
pub fn render_layers_read(
    project: &Store,
    memory_root: &std::path::Path,
    hits: &[Hit],
    provider: &str,
    opened: &[(String, u64)],
) -> Result<(String, Vec<String>), Error> {
    let layers = crate::layer::available(memory_root);
    let mut notes = Vec::new();
    for hit in hits.iter().take(MAX_HITS + MAX_LINKED) {
        match resolve(project, &layers, &hit.id)? {
            Some(note)
                if note.revision == hit.revision
                    && note.validity == Validity::Current
                    && digest(&note) == hit.digest =>
            {
                notes.push(note)
            }
            _ => return Ok((String::new(), Vec::new())),
        }
    }
    let text = render_notes(&notes, provider, opened);
    let read = if !text.is_empty() && renders_text(provider, &notes, opened) {
        hits.iter()
            .zip(&notes)
            .filter(|(hit, note)| !hit.linked && !already_opened(note, opened))
            .map(|(hit, _)| hit.id.clone())
            .collect()
    } else {
        Vec::new()
    };
    Ok((text, read))
}

/// A nota com o ID qualificado no lugar do local; camada ausente ou que falhou e nota apagada são `None`.
fn resolve(project: &Store, layers: &[(Layer, Store)], id: &str) -> Result<Option<Note>, Error> {
    let (layer, local) = split(id);
    let store = match layer {
        Layer::Project => project,
        _ => match layers.iter().find(|(l, _)| *l == layer) {
            Some((_, store)) => store,
            None => return Ok(None),
        },
    };
    match store.get(local) {
        Ok(mut note) => {
            note.id = id.to_owned();
            Ok(Some(note))
        }
        Err(Error::NotFound | Error::Invalid) => Ok(None),
        Err(error) if layer != Layer::Project => {
            crate::layer::left_out(layer, &error);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
