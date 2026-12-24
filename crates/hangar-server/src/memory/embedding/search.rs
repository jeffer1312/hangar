use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use hangar_memory::settings::SemanticGrant;
use hangar_memory::store::{Kind, LocalSearch, SearchHit, Store};
use hangar_memory::{Error, access, privacy, semantic};
use serde_json::{Value, json};

use super::super::{MemoryState, Scope, recall::Attempt};
use super::{key, openrouter, permission, valid};

// Constante do RRF. Com 60, o 1º e o 10º lugar de uma lista quase empatam, e a nota que aparece
// em posição mediana nas duas listas passa à frente do 1º lugar da busca por significado.
const RRF_K: f64 = 10.0;
// Resumos de sessão cobrem muitos assuntos e aparecem nas duas listas: o resumo achado pelas duas
// buscas conta metade na fusão. Achado por uma só, mantém o peso cheio e o 1º lugar dela.
const SUMMARY_WEIGHT: f64 = 0.5;

pub(in crate::memory) struct Query {
    grant: SemanticGrant,
    vector: Vec<f32>,
}

// A consulta explícita pode usar rede. Listagem, contexto inicial e escrita sempre ficam locais.
pub(in crate::memory) async fn query(
    st: &Arc<MemoryState>,
    scope: &Scope,
    text: &str,
    owner_consent: Option<&str>,
) -> Option<Query> {
    run(st, scope, text, owner_consent, None).await
}

pub(in crate::memory) async fn automatic(
    st: &Arc<MemoryState>,
    scope: &Scope,
    text: &str,
    grant: &SemanticGrant,
    attempt: Arc<Attempt>,
) -> Option<Vec<f32>> {
    if !grant.first_prompt {
        return None;
    }
    let consent = super::active_consent(&scope.project, grant);
    run(st, scope, text, Some(&consent), Some(attempt))
        .await
        .map(|q| q.vector)
}

async fn run(
    st: &Arc<MemoryState>,
    scope: &Scope,
    text: &str,
    owner_consent: Option<&str>,
    attempt: Option<Arc<Attempt>>,
) -> Option<Query> {
    let input = openrouter::prepare_query(text)?;
    let grant = permission(st, &scope.project)?;
    if owner_consent.is_some_and(|seen| seen != super::active_consent(&scope.project, &grant))
        || matches!(
            super::blocked(st, &grant),
            Some(failure) if !matches!(failure, openrouter::Failure::InvalidKey | openrouter::Failure::Quota)
        )
    {
        return None;
    }
    let _permit = st.embeddings.queries.try_acquire().ok()?;
    if super::super::scope(st, &scope.name).await.ok()?.ne(scope) {
        return None;
    }
    let credential = key(st).await?;
    let state = st.clone();
    let checked = scope.clone();
    let expected = grant.clone();
    let submitted = text.trim().to_owned();
    let watcher = attempt.clone();
    let sending = tokio::task::spawn_blocking(move || {
        let dir = &state.hangar_dir;
        access::in_project(dir, checked.generation, &checked.cwd, |store| {
            if store.project_id()? != checked.project
                || !valid(&state, checked.generation, &checked.project, &expected)
                || privacy::excluded(dir, checked.identity())
                || hangar_machine_move::guard::blocks(&state.env.home, &checked.name)
            {
                return Ok(None);
            }
            if !submitted.contains(char::is_whitespace)
                && !matches!(store.get(&submitted), Err(Error::Invalid | Error::NotFound))
            {
                return Ok(None);
            }
            let plan = semantic::plan(store)?;
            if !plan.ready || plan.total == 0 {
                return Ok(None);
            }
            let timeout = if attempt.is_some() {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(8)
            };
            if credential._vault_lease.is_some() {
                let start = || state.embeddings.start(credential, vec![input], timeout);
                return Ok(match attempt {
                    Some(attempt) => attempt.admit(start),
                    None => Some(start()),
                });
            }
            // Revalida a chave central vigente sob a trava de alterações antes de admitir o POST.
            Ok(crate::api_keys::with_semantic_key_lock(&state, |fresh| {
                let fresh_cred = super::ResolvedCredential::from(fresh?);
                state.embeddings.observed(&super::version(&fresh_cred));
                if !valid(&state, checked.generation, &checked.project, &expected) {
                    return None;
                }
                let start = || state.embeddings.start(fresh_cred, vec![input], timeout);
                match attempt {
                    Some(attempt) => attempt.admit(start),
                    None => Some(start()),
                }
            }))
        })
    })
    .await
    .ok()?
    .ok()??;
    let answer = match watcher {
        Some(attempt) => attempt.until_closed(sending.response).await?,
        None => sending.response.await,
    };
    match answer {
        Ok(mut vectors) => Some(Query {
            grant,
            vector: vectors.pop()?,
        }),
        Err(failure) => {
            failed(st, &grant, failure, sending.version);
            None
        }
    }
}

/// Um envio avulso (consulta ou rascunho) que falhou: não é reenviado pelo trabalhador.
fn failed(st: &MemoryState, grant: &SemanticGrant, failure: openrouter::Failure, version: super::Version) {
    let failure = match failure {
        openrouter::Failure::Rejected(_) | openrouter::Failure::Unconfirmed => openrouter::Failure::Unavailable,
        other => other,
    };
    if failure == openrouter::Failure::Unavailable {
        super::diagnostic(st);
    }
    st.embeddings.remember(grant, failure, version);
}

/// Os vetores dos rascunhos da revisão durável, para compará-los com as notas já indexadas. Vale a
/// mesma permissão da indexação: gravados, eles iriam ao provedor do mesmo jeito. `None` sem a busca
/// por significado, sem chave ou com o provedor fora do ar.
pub(in crate::memory) async fn drafts(
    st: &Arc<MemoryState>,
    generation: u64,
    project: &str,
    texts: Vec<String>,
) -> Option<Vec<Vec<f32>>> {
    let grant = permission(st, project)?;
    let credential = key(st).await?;
    let sending = super::in_project(st, generation, project, &grant, move |st, store, grant| {
        let timeout = Duration::from_secs(20);
        let allowed = || -> Result<(), Error> {
            valid(st, generation, store.project_id()?, grant).then_some(()).ok_or(Error::Disabled)
        };
        if credential._vault_lease.is_some() {
            allowed()?;
            return Ok(st.embeddings.start(credential, texts, timeout));
        }
        crate::api_keys::with_semantic_key_lock(st, |fresh| {
            let fresh = super::ResolvedCredential::from(fresh.ok_or(Error::Disabled)?);
            st.embeddings.observed(&super::version(&fresh));
            allowed()?;
            Ok(st.embeddings.start(fresh, texts, timeout))
        })
    })
    .await
    .ok()?;
    match sending.response.await {
        Ok(vectors) => Some(vectors),
        Err(failure) => {
            failed(st, &grant, failure, sending.version);
            None
        }
    }
}

pub(in crate::memory) fn local_results(
    mut local: LocalSearch,
    text: &str,
    limit: Option<usize>,
) -> Value {
    let limit = limit.unwrap_or(10).clamp(1, 30);
    let trimmed = text.trim();
    let mode = if !local.hits.is_empty()
        && (local.identifier
            || openrouter::identifier(trimmed)
            || local.hits[0].note.id == trimmed)
    {
        "identifier"
    } else {
        "text"
    };
    local.hits.truncate(limit);
    json!({"notes": local.hits, "search_mode": mode})
}

pub(in crate::memory) fn results_with_local(
    st: &MemoryState,
    store: &Store,
    text: &str,
    limit: Option<usize>,
    local: LocalSearch,
    query: Option<Query>,
) -> Result<Value, Error> {
    let limit = limit.unwrap_or(10).clamp(1, 30);
    let candidates = limit.max(30);
    let mut mode = "text";
    // Quando a busca local não teve confiança e escalou para o vetor, dá peso maior ao cosseno
    // para que ruído lexical não vença o Top-1 semântico no desempate.
    let vector_weight = if local.confident { 1.0 } else { 2.5 };
    // A espera pela rede ocorreu fora da trava: uma nota apagada nesse intervalo não pode voltar.
    let mut local = store.search_local_bounded(text, limit, candidates)?;
    if let Some(query) = query
        && permission(st, store.project_id()?).as_ref() == Some(&query.grant)
        && let Ok(ids) = semantic::rank(store, &query.vector, candidates)
        && !ids.is_empty()
        && let Ok(merged) = fuse(store, &mut local.hits, ids, limit, vector_weight)
    {
        local.hits = merged;
        mode = "hybrid";
    } else if !local.hits.is_empty()
        && (local.identifier
            || openrouter::identifier(text.trim())
            || local.hits[0].note.id == text.trim())
    {
        mode = "identifier";
    }
    local.hits.truncate(limit);
    Ok(json!({"notes": local.hits, "search_mode": mode}))
}

// FTS e cosseno têm escalas diferentes. Em empate, a posição por palavras decide.
fn fuse(
    store: &Store,
    text: &mut Vec<SearchHit>,
    vector: Vec<String>,
    limit: usize,
    vector_weight: f64,
) -> Result<Vec<SearchHit>, Error> {
    // Por id: pontuação, posição na lista por palavras e se a nota é resumo de sessão.
    let mut scores = BTreeMap::<String, (f64, usize, bool)>::new();
    for (i, hit) in text.iter().enumerate() {
        let score = 1.0 / (RRF_K + 1.0 + i as f64);
        let summary = hit.note.kind == Kind::Summary;
        scores.insert(hit.note.id.clone(), (score, i, summary));
    }
    // A lista vetorial não repete id, e só quem veio da lista por palavras é marcado como resumo.
    for (i, id) in vector.into_iter().enumerate() {
        let entry = scores.entry(id).or_insert((0.0, usize::MAX, false));
        entry.0 += vector_weight / (RRF_K + 1.0 + i as f64);
        if entry.2 {
            entry.0 *= SUMMARY_WEIGHT;
        }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_by(|(_, a), (_, b)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    // Ler e verificar todas as notas vetoriais antes de consumir qualquer resultado local.
    let mut extra = BTreeMap::new();
    for (id, (_, position, _)) in ranked.iter().take(limit) {
        if *position == usize::MAX {
            let hit = store.read_hit(id)?;
            if hit.note.validity != hangar_memory::store::Validity::Current {
                return Err(Error::Conflict);
            }
            extra.insert(id.clone(), hit);
        }
    }
    extra.extend(text.drain(..).map(|hit| (hit.note.id.clone(), hit)));
    Ok(ranked
        .into_iter()
        .take(limit)
        .filter_map(|(id, _)| extra.remove(&id))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::store::Draft;

    #[test]
    fn memory_embedding_fusion_uses_both_positions_and_keeps_text_on_bad_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let add = |title: &str| {
            store
                .save(Draft {
                    title: title.into(),
                    body: "Conteúdo".into(),
                    ..Draft::default()
                })
                .unwrap()
                .id
        };
        let a = add("A");
        let b = add("B");
        let c = add("C");
        let mut text = vec![store.read_hit(&a).unwrap(), store.read_hit(&b).unwrap()];
        assert!(fuse(&store, &mut text, vec!["missing".into()], 3, 1.0).is_err());
        assert_eq!(text.len(), 2);
        let merged = fuse(&store, &mut text, vec![c.clone(), b.clone()], 3, 1.0).unwrap();
        assert_eq!(
            merged
                .into_iter()
                .map(|hit| hit.note.id)
                .collect::<Vec<_>>(),
            [b, a, c]
        );
    }

    #[test]
    fn memory_embedding_fusion_keeps_semantic_top_over_summary_in_both_lists() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let add = |id: &str, kind: Kind| {
            store
                .save(Draft {
                    id: Some(id.into()),
                    title: id.into(),
                    body: "Conteúdo".into(),
                    kind,
                    ..Draft::default()
                })
                .unwrap()
                .id
        };
        let lexical = add("notes/palavras-iguais", Kind::Note);
        let summary = add("sessions/resumo-longo", Kind::Summary);
        let target = add("notes/nota-certa", Kind::Note);
        let mut text = vec![
            store.read_hit(&lexical).unwrap(),
            store.read_hit(&summary).unwrap(),
        ];
        let merged = fuse(
            &store,
            &mut text,
            vec![target.clone(), summary.clone()],
            3,
            2.5,
        )
        .unwrap();
        assert_eq!(
            merged
                .into_iter()
                .map(|hit| hit.note.id)
                .collect::<Vec<_>>(),
            [target, summary, lexical]
        );
    }

    #[test]
    fn memory_embedding_fusion_keeps_summary_found_by_one_list_on_top() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let add = |id: &str, kind: Kind| {
            store
                .save(Draft {
                    id: Some(id.into()),
                    title: id.into(),
                    body: "Conteúdo".into(),
                    kind,
                    ..Draft::default()
                })
                .unwrap()
                .id
        };
        let summary = add("sessions/resumo-certo", Kind::Summary);
        let first = add("notes/outra-a", Kind::Note);
        let second = add("notes/outra-b", Kind::Note);
        let merged = fuse(
            &store,
            &mut Vec::new(),
            vec![summary.clone(), first.clone(), second],
            2,
            2.5,
        )
        .unwrap();
        assert_eq!(
            merged
                .into_iter()
                .map(|hit| hit.note.id)
                .collect::<Vec<_>>(),
            [summary, first]
        );
    }
}
