//! Contratos públicos do catálogo, com arquivos isolados e sem servidor.
use serde_json::json;

#[test]
fn peer_writers_preserve_each_other_and_refusals_preserve_bytes() {
    use hangar_peer_store::Store;
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("peers.json");
    std::thread::scope(|scope| {
        for n in 0..20 {
            let path = path.clone();
            scope.spawn(move ||{Store::new(path).put_from(&json!({"id":format!("m{n}"),"base_url":"https://peer.invalid","token":"contract"}),None).unwrap();});
        }
    });
    let store = Store::new(path.clone());
    assert_eq!(store.list().as_array().unwrap().len(), 20);
    let before = std::fs::read(&path).unwrap();
    assert!(store.put_from(&json!({"id":"BAD"}), None).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::write(&path, b"{broken").unwrap();
    assert!(store.app_list().is_err());
    assert!(
        store
            .put_from(&json!({"id":"valid","base_url":"https://p","token":"t"}), None)
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

proptest::proptest! {
    #[test]
    fn peer_id_validation_matches_public_grammar(value in ".{0,100}") {
        let expected=!value.is_empty()&&value.len()<=32&&value.bytes().next().is_some_and(|c|c.is_ascii_lowercase()||c.is_ascii_digit())&&value.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'-'||c==b'_');
        proptest::prop_assert_eq!(hangar_peer_store::valid_id(&json!(value)).is_ok(),expected);
    }
}
