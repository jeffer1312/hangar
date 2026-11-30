//! O Gerenciador de Credenciais de verdade, em itens próprios de cada teste que somem no fim.
use super::{self as key, CredentialManager, KeyError, KeyStore};
use zeroize::Zeroizing;

struct Items(String);

impl Items {
    fn new(test: &str) -> Self { Self(format!("hangar-vault-keys-test-{}-{test}", std::process::id())) }
    fn store(&self) -> CredentialManager { CredentialManager::with_prefix(self.0.clone()) }
}

impl Drop for Items {
    fn drop(&mut self) {
        let removed = self.store().remove_all();
        if !std::thread::panicking() {
            removed.expect("não foi possível apagar as credenciais do teste");
        }
    }
}

#[tokio::test]
async fn new_vault_key_is_read_back() {
    let items = Items::new("create");
    let store = items.store();
    assert_eq!(key::open(&store, false).await.unwrap_err(), KeyError::Absent);
    let created = key::create(&store).await.unwrap();
    assert_eq!(*key::open(&store, true).await.unwrap(), *created);
}

#[tokio::test]
async fn write_replaces_the_key() {
    let items = Items::new("replace");
    let store = items.store();
    store.write(Zeroizing::new([7u8; key::KEY_LEN])).await.unwrap();
    store.write(Zeroizing::new([9u8; key::KEY_LEN])).await.unwrap();
    assert_eq!(*store.read().await.unwrap().unwrap(), [9u8; key::KEY_LEN]);
}

#[tokio::test]
async fn recovery_item_round_trips() {
    let items = Items::new("recovery");
    let store = items.store();
    assert!(store.read_recovery().await.unwrap().is_none());
    store.write_recovery(Zeroizing::new(vec![1, 2, 3])).await.unwrap();
    assert_eq!(store.read_recovery().await.unwrap().unwrap().as_slice(), &[1, 2, 3]);
}
