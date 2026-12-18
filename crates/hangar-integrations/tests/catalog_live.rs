//! Descoberta do login contra os servidores reais do catálogo. Usa a rede, por isso só roda pedida:
//! `cargo test -p hangar-integrations --test catalog_live -- --ignored`.

use std::collections::BTreeSet;
use std::sync::Arc;

use hangar_integrations::{
    AuthConfig, IntegrationConfig, IntegrationRegistry, MemoryKeyStore, OAuthManager, OAuthOrigin,
    OAuthStartInput, OAuthStartOutcome, PermissionPolicy, PresetAuthKind, SecretStore, Transport,
    catalog,
};

#[tokio::test]
#[ignore = "consulta os servidores reais do catálogo"]
async fn every_oauth_preset_discovers_its_login_on_the_real_server() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(IntegrationRegistry::new(dir.path()));
    let secrets = Arc::new(SecretStore::new(dir.path(), Arc::new(MemoryKeyStore::new())));
    let oauth = OAuthManager::new(registry.clone(), secrets);

    let mut failures = Vec::new();
    for preset in catalog() {
        if !matches!(preset.auth_kind, PresetAuthKind::OAuthDcr | PresetAuthKind::OAuthManualClient) {
            continue;
        }
        // Cliente manual de mentira: confere a descoberta sem registrar app nenhum no fornecedor.
        registry
            .create(IntegrationConfig {
                id: preset.id.clone(),
                name: preset.name.clone(),
                preset: Some(preset.id.clone()),
                enabled: true,
                transport: Transport::RemoteHttp { url: preset.url.clone(), header_names: vec![] },
                auth: AuthConfig::OAuthManualClient {
                    client_id: "hangar-catalog-check".to_owned(),
                    scopes: vec![],
                },
                policy: PermissionPolicy::AllowAll,
                pinned: false,
                projects: vec![],
                allowed_tools: BTreeSet::new(),
                account_label: None,
                created_at: 1_700_000_000.0,
                updated_at: 1_700_000_000.0,
                share: Default::default(),
                login_group: None,
                login_members: Vec::new(),
            })
            .unwrap();
        let input = OAuthStartInput {
            origin_client: OAuthOrigin::Desktop,
            local_port: 8765,
            public_base_url: None,
            cimd_client_id_url: None,
        };
        match oauth.start(&preset.id, input).await {
            Ok(OAuthStartOutcome::OpenUrl { .. } | OAuthStartOutcome::HandoffDesktop { .. }) => {}
            Err(err) => failures.push(format!("{}: {err}", preset.id)),
        }
    }
    assert!(failures.is_empty(), "login sem descoberta:\n{}", failures.join("\n"));
}
