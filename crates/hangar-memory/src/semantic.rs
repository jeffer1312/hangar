//! Índice local e descartável. O servidor confere a permissão antes de cada operação.

mod source;
mod storage;

use rusqlite::params;

use crate::Error;
use crate::store::Store;

use self::source::Source;

pub const MODEL: &str = "qwen/qwen3-embedding-8b";
pub const DIMENSIONS: usize = 4096;
pub const PROFILE: &str =
    "qwen/qwen3-embedding-8b:4096:l2-f32le:markdown-h2-groups64-22000-overlap512:v1";

#[derive(PartialEq)]
pub struct Unit {
    pub hash: String,
    pub text: String,
}

pub struct Plan {
    project: Option<String>,
    pub fingerprint: String,
    pub total: usize,
    pub indexed: usize,
    pub pending_bytes: usize,
    pub batch: Vec<Unit>,
    pub ready: bool,
}

/// Estima o acervo inteiro sem criar ou modificar o índice vetorial.
///
/// # Errors
/// Recusa um projeto ilegível ou revisões inválidas.
pub fn estimate(store: &Store) -> Result<(usize, usize, String), Error> {
    let _lock = store.lock()?;
    let manifest = Source::read(store)?.manifest(store)?;
    Ok((manifest.distinct, manifest.bytes, manifest.fingerprint))
}

/// Normaliza inclusive vetores cuja soma dos quadrados não cabe em f32.
///
/// # Errors
/// Retorna [Error::Invalid] se a dimensão divergir, a norma for zero ou um valor não for finito.
pub fn normalize(mut values: Vec<f32>) -> Result<Vec<f32>, Error> {
    if values.len() != DIMENSIONS {
        return Err(Error::Invalid);
    }
    let norm = values
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    if norm == 0. || !norm.is_finite() {
        return Err(Error::Invalid);
    }
    for value in &mut values {
        *value = (f64::from(*value) / norm) as f32;
    }
    Ok(values)
}

/// Prepara o próximo lote ou publica o conjunto completo sob a trava das notas.
///
/// # Errors
/// Falha se o índice ou a fonte estiverem indisponíveis, ou se o conteúdo mudar durante a leitura.
pub fn plan(store: &Store) -> Result<Plan, Error> {
    let _lock = store.lock()?;
    let source = Source::read(store)?;
    let mut db = storage::open(store, true)?;
    if let Some(active) = storage::active(&db, &source.stamp)? {
        return Ok(active);
    }
    let tx = db.transaction()?;
    let mut manifest = None;
    if !storage::prepared(&tx, &source.stamp)? {
        let current = source.manifest(store)?;
        storage::prepare(&tx, &source.stamp, &current)?;
        manifest = Some(current);
    }
    let mut plan = storage::pending(&tx, store)?;
    if plan.indexed == plan.total {
        // A montagem pode atravessar várias chamadas externas. Na troca, conferir o
        // conteúdo integral até das notas cujo vetor foi reaproveitado.
        let current = match manifest {
            Some(current) => current,
            None => source.manifest(store)?,
        };
        if current.fingerprint != plan.fingerprint {
            return Err(Error::Conflict);
        }
        storage::publish(&tx)?;
        plan.ready = true;
    }
    tx.commit()?;
    Ok(plan)
}

/// Grava o lote validado em uma transação. A publicação fica para [plan].
///
/// # Errors
/// Retorna [Error::Conflict] para trabalho obsoleto e [Error::Invalid] para resposta inválida.
/// Falhas de armazenamento retornam [Error::Unavailable].
pub fn apply(store: &Store, plan: &Plan, vectors: Vec<Vec<f32>>) -> Result<(), Error> {
    if vectors.is_empty() || vectors.len() != plan.batch.len() {
        return Err(Error::Invalid);
    }
    let _lock = store.lock()?;
    let mut db = storage::open(store, false)?;
    let tx = db.transaction()?;
    if plan.project.as_deref() != Some(store.project_id()?) {
        return Err(Error::Conflict);
    }
    let source = Source::read(store)?;
    if !storage::prepared(&tx, &source.stamp)? {
        storage::prepare(&tx, &source.stamp, &source.manifest(store)?)?;
    }
    // Alterar outra nota durante o envio não justifica recomprar os textos intactos.
    let mut retained = 0;
    for (unit, vector) in plan.batch.iter().zip(vectors) {
        if crate::fingerprint(unit.text.as_bytes()) != unit.hash {
            return Err(Error::Invalid);
        }
        let current: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM parts WHERE active=0 AND hash=?)",
            [&unit.hash],
            |row| row.get(0),
        )?;
        if !current {
            continue;
        }
        retained += 1;
        let blob: Vec<u8> = normalize(vector)?
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        tx.execute(
            "INSERT OR REPLACE INTO vectors(profile, hash, value) VALUES (?, ?, ?)",
            params![PROFILE, unit.hash, blob],
        )?;
    }
    tx.commit()?;
    if retained == 0 {
        return Err(Error::Conflict);
    }
    Ok(())
}

/// Ordena cada nota pelo maior cosseno entre seus trechos e a consulta.
///
/// # Errors
/// Recusa uma consulta inválida ou um índice incompatível, obsoleto ou incompleto.
pub fn rank(store: &Store, query: &[f32], limit: usize) -> Result<Vec<String>, Error> {
    Ok(scores(store, query, limit)?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

// Uma posição sem o cosseno não basta para decidir se há evidência para uma entrega automática.
pub(crate) fn scores(
    store: &Store,
    query: &[f32],
    limit: usize,
) -> Result<Vec<(String, f64)>, Error> {
    let query = normalize(query.to_vec())?;
    let _lock = store.lock()?;
    let db = storage::open(store, false)?;
    storage::active(&db, &Source::read(store)?.stamp)?.ok_or(Error::Conflict)?;
    let mut statement = db.prepare(
        "SELECT p.id,v.value,p.hash FROM parts p JOIN vectors v
         ON v.hash=p.hash AND v.profile=? WHERE p.active=1",
    )?;
    let mut rows = statement.query([PROFILE])?;
    let mut scores = std::collections::BTreeMap::<String, f64>::new();
    while let Some(row) = rows.next()? {
        let Ok(score) = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| Error::Unavailable)
            .and_then(|blob| cosine(&query, blob))
        else {
            // A busca cai no FTS. O próximo lote recompõe só a unidade avariada.
            let hash: String = row.get(2)?;
            drop(rows);
            db.execute(
                "DELETE FROM vectors WHERE profile=? AND hash=?",
                params![PROFILE, hash],
            )?;
            return Err(Error::Unavailable);
        };
        let id: String = row.get(0)?;
        scores
            .entry(id)
            .and_modify(|best| *best = best.max(score))
            .or_insert(score);
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(limit);
    Ok(ranked)
}

/// Cancela a construção preservando apenas os vetores da última publicação.
///
/// # Errors
/// Retorna [Error::Unavailable] se o índice não puder ser atualizado.
pub fn clear_pending(store: &Store) -> Result<(), Error> {
    let path = store.runtime_dir().join(storage::FILE);
    if !path.try_exists()? && !store.root.join(storage::FILE).try_exists()? {
        return Ok(());
    }
    // O banco antigo da raiz só passa para `.hangar/` sob a trava.
    let _lock = store.lock()?;
    if !path.try_exists()? {
        // A migração não moveu o banco antigo: a geração pendente continua nele.
        if store.root.join(storage::FILE).try_exists()? {
            return Err(Error::Unavailable);
        }
        return Ok(());
    }
    let mut db = storage::open(store, false)?;
    let tx = db.transaction()?;
    storage::discard_pending(&tx)?;
    tx.commit()?;
    Ok(())
}

fn cosine(query: &[f32], blob: &[u8]) -> Result<f64, Error> {
    let (values, tail) = blob.as_chunks::<4>();
    if values.len() != DIMENSIONS || !tail.is_empty() {
        return Err(Error::Unavailable);
    }
    let mut score = 0.;
    let mut norm = 0.;
    for (&bytes, &q) in values.iter().zip(query) {
        let v = f64::from(f32::from_le_bytes(bytes));
        score += v * f64::from(q);
        norm += v * v;
    }
    if !norm.is_finite() || (norm - 1.).abs() > 1e-5 {
        return Err(Error::Unavailable);
    }
    Ok(score)
}

#[cfg(test)]
mod tests;
