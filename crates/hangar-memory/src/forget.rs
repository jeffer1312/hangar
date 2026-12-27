//! Projetos esquecidos: lista que só cresce e vale em todas as máquinas do dono. Um id esquecido
//! perde as pastas e nunca mais é aberto, oferecido ou aceito pela sincronização. A lista fica fora
//! da geração da memória: chega mesmo com ela desligada e a limpeza roda quando ela voltar.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hangar_core::fs::{atomic_write, lock_file, read_replaced};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::layer::Layer;

const FILE: &str = "forgotten.json";
const LOCK: &str = "forgotten.lock";

// Sem `deny_unknown_fields`: a máquina que volta de versão lê a lista de uma versão nova sem parar a memória.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Forgotten {
    #[serde(default)]
    pub ids: BTreeSet<String>,
    /// Quantos ids cada máquina da frota já confirmou: a lista só cresce, então o tamanho é a versão.
    #[serde(default)]
    pub pushed: BTreeMap<String, usize>,
}

/// Id de projeto que pode ser esquecido. As camadas também têm 64 hex e nunca entram: esquecer uma
/// apagaria as notas pessoais ou de conhecimento em toda a frota.
pub fn valid(id: &str) -> bool {
    crate::project::is_hex64(id) && Layer::from_id(id).is_none()
}

/// # Errors
/// Arquivo ilegível é [Error::Unavailable], nunca uma lista vazia que deixaria tudo voltar.
pub fn read(memory_root: &Path) -> Result<Forgotten, Error> {
    let path = memory_root.join(FILE);
    crate::store::reject_symlink(&path)?;
    match read_replaced(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Forgotten::default()),
        Err(e) => Err(e.into()),
    }
}

/// # Errors
/// Mesmas recusas de [read].
pub fn forgotten(memory_root: &Path, id: &str) -> Result<bool, Error> {
    Ok(read(memory_root)?.ids.contains(id))
}

/// Lê, muda e grava a lista sob a trava dela.
///
/// # Errors
/// Recusa lista ilegível e falha de gravação.
pub fn update<T>(memory_root: &Path, change: impl FnOnce(&mut Forgotten) -> T) -> Result<T, Error> {
    std::fs::create_dir_all(memory_root)?;
    let _guard = lock_file(&memory_root.join(LOCK))?;
    let mut list = read(memory_root)?;
    let before = list.clone();
    let result = change(&mut list);
    if list != before {
        let data = serde_json::to_vec(&list).map_err(|_| Error::Unavailable)?;
        atomic_write(&memory_root.join(FILE), &data)?;
    }
    Ok(result)
}

/// Junta `ids` à lista. Um id inválido recusa todos.
///
/// # Errors
/// [Error::Invalid] para id inválido; as recusas de [update].
pub fn add(memory_root: &Path, ids: &[String]) -> Result<(), Error> {
    if ids.iter().any(|id| !valid(id)) {
        return Err(Error::Invalid);
    }
    update(memory_root, |list| list.ids.extend(ids.iter().cloned()))
}

/// Ids da lista que ainda deixaram pasta ou registro nesta máquina: a limpeza de cada volta só
/// mexe neles, e uma remoção que falhou volta a aparecer aqui.
///
/// # Errors
/// Lista ou registro ilegível.
pub fn leftovers(memory_root: &Path) -> Result<Vec<String>, Error> {
    let list = read(memory_root)?;
    if list.ids.is_empty() {
        return Ok(Vec::new());
    }
    let private = crate::settings::private_root(memory_root)?;
    let mut present: BTreeSet<String> = crate::project::list_projects(memory_root)?
        .into_iter()
        .map(|project| project.id)
        .collect();
    present.extend(crate::project::registered(&private)?);
    // A listagem pula link simbólico e arquivo com o nome do id: a remoção os recusa e precisa ver a falha.
    let refused = |id: &str| {
        std::fs::symlink_metadata(private.join(id)).is_ok_and(|meta| meta.is_symlink() || !meta.is_dir())
    };
    Ok(list.ids.into_iter().filter(|id| present.contains(id) || refused(id)).collect())
}

/// Apaga nesta máquina as pastas e o registro de um projeto esquecido. Chamar sob a trava de acesso.
///
/// # Errors
/// Recusa id inválido, link simbólico e falha de remoção.
pub fn forget_local(memory_root: &Path, id: &str) -> Result<(), Error> {
    if !valid(id) {
        return Err(Error::Invalid);
    }
    let habits = crate::habits::files::forget(memory_root, id);
    // Defeito nos hábitos não segura as notas do projeto na máquina.
    crate::project::remove(&crate::settings::private_root(memory_root)?, id)?;
    habits
}

#[cfg(test)]
mod tests;
