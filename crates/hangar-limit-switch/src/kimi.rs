//! O provedor de cada alias no `config.toml` do Kimi Code: a conta do Kimi é o provedor.

/// O id de credencial (`kimi:<provedor>`) do alias no `config.toml`.
pub fn kimi_provider_for_alias(table: &toml::Table, alias: &str) -> Option<String> {
    table
        .get("models")
        .and_then(toml::Value::as_table)
        .and_then(|models| models.get(alias))
        .and_then(toml::Value::as_table)
        .and_then(|entry| entry.get("provider"))
        .and_then(toml::Value::as_str)
        .filter(|provider| !provider.is_empty())
        .map(|provider| format!("kimi:{provider}"))
}

/// O alias que leva o Kimi ao provedor `credential_id`: o padrão salvo, se for dele; senão o `default_model` ou o
/// primeiro alias do provedor. `None`: nenhum alias usa esse provedor.
pub fn kimi_alias_for(
    config: &str,
    credential_id: &str,
    saved: Option<&str>,
) -> Option<String> {
    let table = config.parse::<toml::Table>().ok()?;
    let of_provider = |alias: &str| kimi_provider_for_alias(&table, alias).as_deref() == Some(credential_id);
    let default = table.get("default_model").and_then(toml::Value::as_str);
    [saved, default]
        .into_iter()
        .flatten()
        .find(|alias| of_provider(*alias))
        .map(str::to_owned)
        .or_else(|| {
            table
                .get("models")
                .and_then(toml::Value::as_table)?
                .keys()
                .find(|alias| of_provider(alias.as_str()))
                .cloned()
        })
}
