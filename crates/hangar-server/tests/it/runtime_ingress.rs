use hangar_server::runtime::gateway::RuntimeRegistry;

#[tokio::test]
async fn writable_is_none_without_an_entry() {
    let registry = RuntimeRegistry::new("i".into());
    assert!(registry.writable("s").await.is_none());
}
