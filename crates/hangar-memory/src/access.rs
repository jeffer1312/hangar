//! O servidor fornece o diretório da sessão autorizada. O agente nunca escolhe a pasta de memória.
use std::path::Path;

use crate::{Error, project, settings, store::Store};

/// Mantém a resolução de vínculo e o acesso à nota sob a mesma trava do dono.
///
/// # Errors
/// Recusa geração inválida, projeto incerto ou falha do armazenamento.
pub fn in_project<T>(
    hangar_dir: &Path,
    generation: u64,
    cwd: &Path,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<T, Error> {
    settings::with_enabled(hangar_dir, generation, |root| {
        let project = project::resolve(root, cwd)?;
        let private = root.join("private");
        if private.is_symlink() {
            return Err(Error::Unavailable);
        }
        action(&Store::new(&private.join(project)))
    })
}

#[cfg(test)]
mod tests {
    use crate::{settings, store::Draft};

    use super::*;

    #[test]
    fn private_operation_rejects_stale_generation_and_separates_homonyms() {
        let home = tempfile::tempdir().unwrap();
        let first = home.path().join("a/app");
        let second = home.path().join("b/app");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let root = home.path().join(".hangar");
        let state = settings::set(&root, true).unwrap();
        let save = |store: &Store| {
            store.save(Draft {
                title: "Entrega".into(),
                body: "Usar uma chave por operação.".into(),
                ..Draft::default()
            })
        };
        let note = in_project(&root, state.generation, &first, save).unwrap();
        let read = |store: &Store| store.history(&note.id);
        assert_eq!(
            in_project(&root, state.generation, &first, read).unwrap()[0].id,
            note.id
        );
        assert!(matches!(
            in_project(&root, state.generation, &second, read),
            Err(Error::NotFound)
        ));
        settings::set(&root, false).unwrap();
        assert!(matches!(
            in_project(&root, state.generation, &first, save),
            Err(Error::Disabled)
        ));
    }
}
