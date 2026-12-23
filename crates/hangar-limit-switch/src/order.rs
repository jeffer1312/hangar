//! Ordem das contas escolhida pelo dono, separada por agente.
//!
//! Fica fora de `limit-switch.json`: os apps regravam aquele arquivo inteiro, e um app antigo apagaria a ordem.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use hangar_core::fs;
use serde::{Deserialize, Serialize};

use crate::config::Harness;

/// Contas em ordem, por agente; a que não está na lista segue a escolha automática.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountOrder {
    pub claude: Vec<String>,
    pub codex: Vec<String>,
    pub antigravity: Vec<String>,
}

impl AccountOrder {
    /// Cada conta com a posição dela no agente (1 = primeira).
    pub fn positions(&self) -> impl Iterator<Item = (&str, u32)> {
        [&self.claude, &self.codex, &self.antigravity]
            .into_iter()
            .flat_map(|accounts| accounts.iter().map(String::as_str).zip(1..))
    }
}

/// Falha ao ler ou gravar a ordem das contas.
#[derive(Debug, thiserror::Error)]
pub enum AccountOrderError {
    #[error("falha de E/S na ordem das contas: {0}")]
    Io(#[from] io::Error),
    #[error("ordem das contas ilegível: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("a ordem das contas só vale para Claude, Codex e Antigravity")]
    Unsupported,
    #[error("a conta '{0}' não é deste agente")]
    WrongProvider(String),
    #[error("a conta '{0}' aparece mais de uma vez na ordem")]
    Duplicate(String),
}

/// Armazenamento em disco de [`AccountOrder`].
#[derive(Clone, Debug)]
pub struct AccountOrderStore {
    path: PathBuf,
}

impl AccountOrderStore {
    /// Cria um armazenamento no caminho padrão `<home>/.hangar/account-order.json`.
    pub fn for_home(home: &Path) -> Self {
        Self {
            path: home.join(".hangar").join("account-order.json"),
        }
    }

    /// Caminho do arquivo gerenciado por este armazenamento.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Carrega a ordem; sem arquivo, nenhuma conta está posicionada.
    ///
    /// # Errors
    ///
    /// [`AccountOrderError::Io`] ou [`AccountOrderError::InvalidJson`] se o arquivo existir e não puder ser lido.
    pub fn load(&self) -> Result<AccountOrder, AccountOrderError> {
        match fs::read_replaced(&self.path) {
            Ok(raw) => Ok(serde_json::from_slice(&raw)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(AccountOrder::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Troca a ordem de um agente, sem mexer na dos outros; lista vazia volta ao automático.
    ///
    /// # Errors
    ///
    /// - [`AccountOrderError::Unsupported`] para agente sem ordem de contas.
    /// - [`AccountOrderError::WrongProvider`] ou [`AccountOrderError::Duplicate`] se a lista for inválida.
    /// - [`AccountOrderError::Io`] ou [`AccountOrderError::InvalidJson`] se a ordem gravada não puder ser lida ou trocada.
    pub fn set(
        &self,
        harness: Harness,
        accounts: Vec<String>,
    ) -> Result<AccountOrder, AccountOrderError> {
        static WRITE: Mutex<()> = Mutex::new(());
        let prefix = match harness {
            Harness::Claude => "claude:",
            Harness::Codex => "codex:",
            Harness::Antigravity => "antigravity:",
            Harness::Kimi => return Err(AccountOrderError::Unsupported),
        };
        let mut seen = BTreeSet::new();
        for id in &accounts {
            if id.strip_prefix(prefix).is_none_or(str::is_empty) {
                return Err(AccountOrderError::WrongProvider(id.clone()));
            }
            if !seen.insert(id) {
                return Err(AccountOrderError::Duplicate(id.clone()));
            }
        }

        let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut order = self.load()?;
        match harness {
            Harness::Claude => order.claude = accounts,
            Harness::Codex => order.codex = accounts,
            Harness::Antigravity => order.antigravity = accounts,
            Harness::Kimi => return Err(AccountOrderError::Unsupported),
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        fs::atomic_write(&self.path, &serde_json::to_vec_pretty(&order)?)?;
        Ok(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn each_provider_keeps_its_own_order() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = AccountOrderStore::for_home(home.path());
        assert_eq!(store.load().expect("sem arquivo"), AccountOrder::default());

        store
            .set(Harness::Claude, ids(&["claude:/b", "claude:/a"]))
            .expect("ordem Claude");
        store
            .set(Harness::Codex, ids(&["codex:/x"]))
            .expect("ordem Codex");
        let order = store.load().expect("ordem gravada");
        assert_eq!(
            order.positions().collect::<Vec<_>>(),
            [("claude:/b", 1), ("claude:/a", 2), ("codex:/x", 1)]
        );

        store.set(Harness::Claude, vec![]).expect("volta ao automático");
        let order = store.load().expect("ordem gravada");
        assert_eq!((order.claude, order.codex), (vec![], ids(&["codex:/x"])));
    }

    #[test]
    fn an_invalid_list_or_file_changes_nothing() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = AccountOrderStore::for_home(home.path());
        assert!(matches!(
            store.set(Harness::Claude, ids(&["codex:/x"])),
            Err(AccountOrderError::WrongProvider(_))
        ));
        assert!(matches!(
            store.set(Harness::Codex, ids(&["codex:/x", "codex:/x"])),
            Err(AccountOrderError::Duplicate(_))
        ));
        assert!(matches!(
            store.set(Harness::Kimi, vec![]),
            Err(AccountOrderError::Unsupported)
        ));
        assert!(!store.path().exists());

        std::fs::create_dir_all(store.path().parent().expect("parent")).expect("mkdir");
        std::fs::write(store.path(), b"{ quebrado").expect("write");
        assert!(matches!(
            store.set(Harness::Claude, ids(&["claude:/a"])),
            Err(AccountOrderError::InvalidJson(_))
        ));
        assert_eq!(std::fs::read(store.path()).expect("read"), b"{ quebrado");
    }
}
