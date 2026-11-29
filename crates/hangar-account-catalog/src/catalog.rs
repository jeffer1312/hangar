use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use hangar_core::account_env::{
    AccountEnvironment, display_account_path as displayed, expand, resolve_account_path as resolved,
};

use crate::{Account, AccountError, Provider, canonical_account_home, storage, valid_name};

/// Leitura do catálogo sobre o ambiente atual do servidor, sem guardar uma cópia dele.
pub struct AccountCatalog<'a> {
    env: &'a AccountEnvironment,
}

impl<'a> AccountCatalog<'a> {
    pub fn new(env: &'a AccountEnvironment) -> Self {
        Self { env }
    }
    pub fn target(&self, provider: Provider, name: &str) -> PathBuf {
        self.env.home.join(format!(".{}-{name}", provider.as_str()))
    }
    pub fn managed(&self, provider: Provider, path: &Path, name: &str) -> bool {
        if !storage::real_dir(path) || storage::pending(path) {
            return false;
        }
        let marker = path.join(match provider {
            Provider::Claude => storage::CLAUDE_MARKER,
            Provider::Codex => storage::CODEX_MARKER,
        });
        if !storage::real_file(&marker) {
            return false;
        }
        if provider == Provider::Claude {
            return true;
        }
        fs::read(marker)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|data| {
                data["version"].as_u64() == Some(1) && data["id"].as_str() == Some(name)
            })
    }
    /// Lista as contas publicadas, mantendo a padrão Codex antes das contas nomeadas.
    ///
    /// # Errors
    /// Retorna `account_storage_unavailable` quando não é possível ler a pasta de contas.
    pub fn snapshot(&self, provider: Provider) -> Result<Vec<Account>, AccountError> {
        let mut accounts = vec![];
        if provider == Provider::Codex {
            accounts.push(Account {
                id: "default".into(),
                home: resolved(&self.env.codex_default),
                is_default: true,
            });
        }
        let prefix = format!(".{}-", provider.as_str());
        let entries = fs::read_dir(&self.env.home).map_err(|_| AccountError::io())?;
        let mut managed = vec![];
        for entry in entries {
            let entry = entry.map_err(|_| AccountError::io())?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_prefix(&prefix)) else {
                continue;
            };
            if valid_name(id)
                && !(provider == Provider::Codex && id == "default")
                && self.managed(provider, &entry.path(), id)
            {
                managed.push(Account {
                    id: id.into(),
                    home: resolved(&entry.path()),
                    is_default: false,
                });
            }
        }
        managed.sort_by(|a, b| a.id.cmp(&b.id));
        accounts.extend(managed);
        Ok(accounts)
    }
    /// Resolve uma conta nomeada sem criar pastas ou iniciar autenticação.
    ///
    /// # Errors
    /// Recusa nome inválido, conta ausente e marcador Codex inválido, com os códigos do provedor.
    pub fn resolve(&self, provider: Provider, id: &str) -> Result<Account, AccountError> {
        if !valid_name(id) {
            return Err(if provider == Provider::Codex {
                AccountError::codex(400, "codex_account_invalid_name", None)
            } else {
                AccountError::new(
                    400,
                    "erro_conta_nome_invalido",
                    "nome: use minúsculas, números, '-' ou '_' (até 32 caracteres)",
                    json!({}),
                )
            });
        }
        if provider == Provider::Codex && id == "default" {
            return Ok(Account {
                id: id.into(),
                home: resolved(&self.env.codex_default),
                is_default: true,
            });
        }
        let path = self.target(provider, id);
        if !storage::real_dir(&path)
            || (provider == Provider::Claude && !self.managed(provider, &path, id))
        {
            return Err(if provider == Provider::Codex {
                AccountError::codex(404, "codex_account_not_found", Some(id))
            } else {
                AccountError::new(
                    404,
                    "erro_conta_inexistente",
                    format!("{} não é uma conta criada pelo hangar", displayed(&path)),
                    json!({"nome":id}),
                )
            });
        }
        if !self.managed(provider, &path, id) {
            return Err(AccountError::codex(
                409,
                "codex_account_invalid_marker",
                Some(id),
            ));
        }
        Ok(Account {
            id: id.into(),
            home: resolved(&path),
            is_default: false,
        })
    }
    /// Lista as configurações Claude efetivas, com apelido e indicação da conta ativa.
    ///
    /// # Errors
    /// Retorna `account_storage_unavailable` se a descoberta ou a identidade dos caminhos falhar.
    pub fn claude_catalog(&self) -> Result<Value, AccountError> {
        let mut entries = vec![];
        if !self.env.claude_fixed.trim().is_empty() {
            for item in self
                .env
                .claude_fixed
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                let pair = item.split_once(':').filter(|(label, tail)| {
                    !(cfg!(windows)
                        && label.len() == 1
                        && label.as_bytes()[0].is_ascii_alphabetic()
                        && tail.starts_with(['\\', '/']))
                });
                let (label, path) = pair.unwrap_or(("", item));
                let path = resolved(&expand(path, &self.env.home));
                if !storage::pending(&path) {
                    entries.push((label.trim().to_owned(), path));
                }
            }
        } else {
            let mut found = vec![];
            // HOME ausente não tem conta a listar, como o glob do Python; outro erro é falha.
            let listing = match fs::read_dir(&self.env.home) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                other => Some(other.map_err(|_| AccountError::io())?),
            };
            for entry in listing.into_iter().flatten() {
                let entry = entry.map_err(|_| AccountError::io())?;
                let path = entry.path();
                if !entry.file_name().to_string_lossy().starts_with(".claude")
                    || !storage::real_dir(&path)
                    || storage::pending(&path)
                {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let managed = self.managed(
                    Provider::Claude,
                    &path,
                    name.strip_prefix(".claude-").unwrap_or(""),
                );
                let unmarked = fs::symlink_metadata(path.join(storage::CLAUDE_MARKER)).is_err();
                if managed
                    || (unmarked
                        && storage::real_file(&path.join(".credentials.json"))
                        && storage::real_dir(&path.join("projects")))
                {
                    found.push(resolved(&path));
                }
            }
            // Empate (sem `projects`) desempata pelo caminho: a ordem do disco muda de máquina para máquina.
            found.sort_by_cached_key(|path| {
                (
                    std::cmp::Reverse(projects_mtime(&path.join("projects"))),
                    path.clone(),
                )
            });
            let base = resolved(&self.env.claude_base);
            if !found.contains(&base) && !storage::pending(&base) {
                found.insert(0, base);
            }
            entries.extend(found.into_iter().map(|path| (String::new(), path)));
        }
        let aliases: Value = fs::read(hangar_core::fs::legacy_sidecar_path(
            self.env.home.join(".claude/.hangar-apelidos.json"),
        ))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null);
        let active = canonical(Provider::Claude, &self.env.claude_base)?;
        let mut seen = std::collections::HashSet::new();
        let mut output = vec![];
        for (label, path) in entries {
            let canonical = canonical(Provider::Claude, &path)?;
            if !seen.insert(canonical.clone()) {
                continue;
            }
            let path_text = displayed(&path);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let default_label = name.strip_prefix(".claude-").unwrap_or(&name);
            let default_label = default_label
                .strip_prefix(".claude")
                .unwrap_or(default_label);
            let label = aliases
                .get(format!("claude:{path_text}"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(if label.is_empty() {
                    if default_label.is_empty() {
                        "default"
                    } else {
                        default_label
                    }
                } else {
                    &label
                });
            output.push(json!({"path":path_text,"label":label,"active":canonical == active}));
        }
        Ok(json!(output))
    }
    /// Confere as proteções da conta padrão, ativa e da lista fixa antes da exclusão.
    ///
    /// # Errors
    /// Retorna a recusa específica da proteção ou falha de armazenamento ao resolver os caminhos.
    pub fn protect_delete(
        &self,
        provider: Provider,
        account: &Account,
    ) -> Result<(), AccountError> {
        let key = canonical(provider, &account.home)?;
        if provider == Provider::Codex {
            if account.is_default || key == canonical(provider, &self.env.codex_default)? {
                return Err(AccountError::codex(
                    409,
                    "codex_account_default_protected",
                    Some(&account.id),
                ));
            }
        } else {
            if key == canonical(provider, &self.env.claude_base)?
                || key == canonical(provider, &self.env.home.join(".claude"))?
            {
                return Err(AccountError::new(
                    409,
                    "erro_conta_ativa_backend",
                    "esta conta é a configuração ativa do backend — não dá pra apagar por aqui",
                    json!({}),
                ));
            }
            if !self.env.claude_fixed.trim().is_empty()
                && self
                    .claude_catalog()?
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| {
                        row["path"].as_str().is_some_and(|path| {
                            canonical(provider, Path::new(path)).is_ok_and(|path| path == key)
                        })
                    })
            {
                return Err(AccountError::new(
                    409,
                    "erro_conta_lista_fixa",
                    "CP_CLAUDE_CONFIG_DIRS está setado: esta conta está na lista fixa por ambiente. Remova-a da variável antes de apagar.",
                    json!({}),
                ));
            }
        }
        Ok(())
    }
}

fn canonical(_provider: Provider, path: &Path) -> Result<PathBuf, AccountError> {
    canonical_account_home(path).map_err(|_| AccountError::io())
}

/// A varredura só ordena a lista por recência: um minuto de atraso na ordem não aparece, a
/// varredura inteira a cada busca de conta sim. O Python guarda o mesmo minuto.
pub fn projects_mtime(path: &Path) -> std::time::SystemTime {
    use std::{
        collections::HashMap,
        sync::{LazyLock, Mutex},
        time::{Duration, Instant, SystemTime},
    };
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, (Instant, SystemTime)>>> =
        LazyLock::new(Default::default);
    if let Some((at, value)) = CACHE.lock().unwrap().get(path)
        && at.elapsed() < Duration::from_secs(60)
    {
        return *value;
    }
    // Pasta ilegível não entra no cache: congelaria a ordem errada por um minuto.
    let Ok(entries) = fs::read_dir(path) else {
        return std::time::UNIX_EPOCH;
    };
    let value = latest_mtime(entries);
    CACHE
        .lock()
        .unwrap()
        .insert(path.to_owned(), (Instant::now(), value));
    value
}

fn latest_mtime(entries: fs::ReadDir) -> std::time::SystemTime {
    let mut latest = std::time::UNIX_EPOCH;
    for entry in entries.flatten() {
        if let Ok(meta) = fs::symlink_metadata(entry.path()) {
            if meta.file_type().is_symlink() {
                continue;
            }
            let time = if meta.is_dir() {
                fs::read_dir(entry.path()).map_or(latest, latest_mtime)
            } else {
                meta.modified().unwrap_or(latest)
            };
            latest = latest.max(time);
        }
    }
    latest
}
