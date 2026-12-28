//! A pasta pré-confiada no `config.toml` da conta Codex, antes de a sessão abrir nela.
use std::path::Path;

const PRETRUST_ATTEMPTS: usize = 5;

/// Onde a ponte de skills começa o bloco dela no `config.toml`: a confiança entra antes.
const MANAGED_BLOCK: &str = "# >>> hangar:";

/// `sessions.pretrust_cwd`: sem a pasta confiada a TUI nasce presa no "Do you trust…?", sem
/// thread e sem sidecar. Lê o TOML de verdade (tabela escrita de outro jeito também conta) e só
/// insere a que falta; nunca impede a abertura.
pub fn pretrust(codex_home: &Path, cwd: &str) {
    // `_pretrust_lock`: ler e regravar sem ela, duas aberturas juntas perdem a confiança de uma.
    static PRETRUST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PRETRUST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let config = hangar_core::fs::through_links(&codex_home.join("config.toml"));
    let result = (|| -> std::io::Result<()> {
        // O Codex e a integração também gravam este arquivo: texto que mudou desde a leitura é lido de novo.
        for _ in 0..PRETRUST_ATTEMPTS {
            let raw = match std::fs::read_to_string(&config) {
                Ok(raw) => raw,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error),
            };
            let parsed: toml::Table = toml::from_str(&raw).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
            if parsed.get("projects").and_then(|p| p.as_table()).is_some_and(|p| p.contains_key(cwd)) { return Ok(()); }
            let entry = format!("[projects.{}]\ntrust_level = \"trusted\"\n\n", serde_json::to_string(cwd).unwrap_or_default());
            let text = match raw.find(MANAGED_BLOCK) {
                Some(at) => format!("{}{entry}{}", &raw[..at], &raw[at..]),
                None => format!("{raw}\n{entry}"),
            };
            std::fs::create_dir_all(codex_home)?;
            match std::fs::read_to_string(&config) {
                Ok(current) if current != raw => continue,
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            return hangar_core::fs::write_preserving(&config, text.as_bytes());
        }
        Err(std::io::Error::other("o config.toml mudou durante a escrita"))
    })();
    if let Err(error) = result {
        tracing::warn!(target: "hangar_server::session_open::codex", config = %config.display(), %error, "pré-confiar a pasta no Codex falhou; a TUI pergunta na abertura");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aberturas ao mesmo tempo na mesma conta não perdem a confiança uma da outra.
    #[test]
    fn simultaneous_pretrusts_keep_every_folder() {
        let home = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(24));
        let threads: Vec<_> = (0..24).map(|i| {
            let (home, barrier) = (home.path().to_owned(), barrier.clone());
            std::thread::spawn(move || { barrier.wait(); pretrust(&home, &format!("/w/{i}")); })
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(home.path().join("config.toml")).unwrap()).unwrap();
        assert_eq!(parsed["projects"].as_table().unwrap().len(), 24);
    }

    /// A conta por atalho confia no arquivo da padrão, sem virar uma cópia dele.
    #[cfg(unix)]
    #[test]
    fn pretrust_through_a_link_keeps_the_link() {
        let home = tempfile::tempdir().unwrap();
        let (default, account) = (home.path().join("default.toml"), home.path().join("account"));
        std::fs::create_dir(&account).unwrap();
        std::fs::write(&default, "model = \"m\"\n").unwrap();
        std::os::unix::fs::symlink(&default, account.join("config.toml")).unwrap();
        pretrust(&account, "/w/proj");
        assert_eq!(std::fs::read_link(account.join("config.toml")).unwrap(), default);
        let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(&default).unwrap()).unwrap();
        assert_eq!(parsed["projects"]["/w/proj"]["trust_level"].as_str(), Some("trusted"));
    }

    #[cfg(unix)]
    #[test]
    fn pretrust_inserts_before_the_managed_block_once_and_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config.toml");
        std::fs::write(&config, "model = \"m\"\n# >>> hangar: skills\n[x]\n").unwrap();
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o640)).unwrap();
        pretrust(home.path(), "/w/proj");
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(text, "model = \"m\"\n[projects.\"/w/proj\"]\ntrust_level = \"trusted\"\n\n# >>> hangar: skills\n[x]\n");
        assert_eq!(std::fs::metadata(&config).unwrap().permissions().mode() & 0o777, 0o640);
        pretrust(home.path(), "/w/proj");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text, "idempotente");
        // Tabela escrita de outro jeito também é a mesma pasta: nunca redefinir.
        std::fs::write(&config, "[projects]\n\"/w/b\" = { trust_level = \"trusted\" }\n").unwrap();
        pretrust(home.path(), "/w/b");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[projects]\n\"/w/b\" = { trust_level = \"trusted\" }\n");
        // Config quebrado não é sobrescrito e não derruba a abertura.
        std::fs::write(&config, "[[[").unwrap();
        pretrust(home.path(), "/w/c");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[[[");
        let fresh = tempfile::tempdir().unwrap();
        pretrust(&fresh.path().join(".codex"), "/w/d");
        assert_eq!(std::fs::read_to_string(fresh.path().join(".codex/config.toml")).unwrap(), "\n[projects.\"/w/d\"]\ntrust_level = \"trusted\"\n\n");
    }
}
