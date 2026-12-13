use std::sync::Mutex;

use futures_util::future::BoxFuture;
use zeroize::Zeroizing;

use crate::{KEY_LEN, Key, KeyError, KeyStore, create, key::acquire_memory_key, open};

#[derive(Default)]
struct MemoryStore {
    key: Mutex<Option<Key>>,
    writes: Mutex<usize>,
    read_error: Option<KeyError>,
    write_error: Option<KeyError>,
}

impl KeyStore for MemoryStore {
    fn read(&self) -> BoxFuture<'_, Result<Option<Key>, KeyError>> {
        Box::pin(async move {
            match self.read_error {
                Some(error) => Err(error),
                None => Ok(self.key.lock().unwrap().clone()),
            }
        })
    }

    fn write(&self, key: Key) -> BoxFuture<'_, Result<(), KeyError>> {
        Box::pin(async move {
            if let Some(error) = self.write_error {
                return Err(error);
            }
            *self.key.lock().unwrap() = Some(key);
            *self.writes.lock().unwrap() += 1;
            Ok(())
        })
    }
}

#[tokio::test]
async fn memory_key_loss_requires_a_new_authorization_before_writing() {
    let store = MemoryStore::default();
    let first = acquire_memory_key(&store, true).await.unwrap();
    assert!(first == acquire_memory_key(&store, false).await.unwrap());
    *store.key.lock().unwrap() = None;
    assert!(matches!(
        acquire_memory_key(&store, false).await,
        Err(KeyError::Lost)
    ));
    assert_eq!(*store.writes.lock().unwrap(), 1);
    let second = acquire_memory_key(&store, true).await.unwrap();
    assert!(first != second);
    assert!(second == acquire_memory_key(&store, false).await.unwrap());
    assert_eq!(*store.writes.lock().unwrap(), 2);
}

#[tokio::test]
async fn missing_key_distinguishes_an_absent_vault_from_a_lost_key() {
    let store = MemoryStore::default();
    assert_eq!(open(&store, false).await.unwrap_err(), KeyError::Absent);
    assert_eq!(open(&store, true).await.unwrap_err(), KeyError::Lost);
    assert_eq!(*store.writes.lock().unwrap(), 0);
}

#[tokio::test]
async fn existing_key_is_opened_and_reused_without_a_write() {
    let store = MemoryStore {
        key: Mutex::new(Some(Zeroizing::new([7; KEY_LEN]))),
        ..Default::default()
    };
    assert_eq!(*open(&store, true).await.unwrap(), [7; KEY_LEN]);
    assert_eq!(*create(&store).await.unwrap(), [7; KEY_LEN]);
    assert_eq!(*store.writes.lock().unwrap(), 0);
}

#[tokio::test]
async fn new_key_is_persisted_and_read_back() {
    let store = MemoryStore::default();
    let key = create(&store).await.unwrap();
    assert_eq!(*store.writes.lock().unwrap(), 1);
    assert_eq!(*open(&store, true).await.unwrap(), *key);
    assert_eq!(*create(&store).await.unwrap(), *key);
    assert_eq!(*store.writes.lock().unwrap(), 1);
}

#[tokio::test]
async fn wrong_size_leftover_is_replaced_only_when_creating_a_vault() {
    let store = MemoryStore {
        read_error: Some(KeyError::Lost),
        ..Default::default()
    };
    assert_eq!(open(&store, true).await.unwrap_err(), KeyError::Lost);
    assert_eq!(*store.writes.lock().unwrap(), 0);
    let key = create(&store).await.unwrap();
    assert_eq!(*store.key.lock().unwrap().as_ref().unwrap(), key);
    assert_eq!(*store.writes.lock().unwrap(), 1);
}

#[tokio::test]
async fn keyring_refusals_propagate_without_replacing_the_key() {
    for error in [
        KeyError::Locked,
        KeyError::Bus,
        KeyError::Unsupported,
        KeyError::Absent,
    ] {
        let store = MemoryStore {
            read_error: Some(error),
            ..Default::default()
        };
        assert_eq!(open(&store, true).await.unwrap_err(), error);
        assert_eq!(create(&store).await.unwrap_err(), error);
        assert_eq!(*store.writes.lock().unwrap(), 0);
    }
}

#[tokio::test]
async fn failed_write_does_not_return_an_unpersisted_key() {
    let store = MemoryStore {
        write_error: Some(KeyError::Bus),
        ..Default::default()
    };
    assert_eq!(create(&store).await.unwrap_err(), KeyError::Bus);
    assert!(store.key.lock().unwrap().is_none());
}

#[tokio::test]
async fn a_store_without_recovery_support_reports_unsupported() {
    let store = MemoryStore::default();
    assert_eq!(
        store.read_recovery().await.unwrap_err(),
        KeyError::Unsupported
    );
    assert_eq!(
        store
            .write_recovery(Zeroizing::new(vec![1, 2, 3]))
            .await
            .unwrap_err(),
        KeyError::Unsupported
    );
}
