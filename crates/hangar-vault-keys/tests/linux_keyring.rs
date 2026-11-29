#![cfg(target_os = "linux")]

use hangar_vault_keys::{KEY_LEN, KeyError, create, open, system};
use zeroize::Zeroizing;

/// Só roda com a feature explícita, num barramento e chaveiro descartáveis e novos a cada execução:
/// grava itens com os atributos do cofre real e não os apaga.
#[tokio::test]
async fn system_keyring_round_trips_the_vault_and_recovery_items() {
    let isolated = std::env::var("HANGAR_VAULT_KEYS_TEST_HOME")
        .expect("execute a prova com HOME e barramento isolados");
    assert_eq!(std::env::var("HOME").unwrap(), isolated);
    // O Secret Service vem pelo barramento, não pelo HOME: fora da pasta isolada, gravaria no chaveiro real.
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .expect("execute a prova com DBUS_SESSION_BUS_ADDRESS no barramento isolado");
    let root = isolated.trim_end_matches('/');
    assert!(
        !root.is_empty() && bus.starts_with(&format!("unix:path={root}/")),
        "o barramento {bus} fica fora de {isolated}"
    );
    let store = system();
    assert_eq!(open(&*store, false).await.unwrap_err(), KeyError::Absent);
    let key = create(&*store).await.unwrap();
    assert_eq!(*open(&*system(), true).await.unwrap(), *key);
    store.write(Zeroizing::new([9; KEY_LEN])).await.unwrap();
    assert_eq!(*open(&*system(), true).await.unwrap(), [9; KEY_LEN]);
    assert!(store.read_recovery().await.unwrap().is_none());
    store
        .write_recovery(Zeroizing::new(vec![1, 2, 3]))
        .await
        .unwrap();
    assert_eq!(
        system().read_recovery().await.unwrap().unwrap().as_slice(),
        &[1, 2, 3]
    );
}
