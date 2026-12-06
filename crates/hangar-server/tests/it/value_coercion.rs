//! Coerção escalar isolada dos handlers.
proptest::proptest! {
    #[test]
    fn login_guests_path_normalization_is_idempotent(value in ".*", windows in proptest::bool::ANY) {
        let once=hangar_server::value_coercion::path_text(&value,windows);
        proptest::prop_assert_eq!(hangar_server::value_coercion::path_text(&once,windows),once);
    }
}
