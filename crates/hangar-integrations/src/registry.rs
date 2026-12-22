//! Persistência atômica do catálogo `<hangar_dir>/integrations/config.json`.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use hangar_core::fs::{chmod, lock_file, read_replaced, replace};
use hangar_core::warn_limit;

use crate::model::{
    AuthConfig, IntegrationConfig, IntegrationShare, PermissionPolicy, Transport, ValidationError,
    valid_tool_name,
};

const FORMAT_VERSION: u32 = 1;
static TEMP_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Erros de leitura e escrita do catálogo de integrações.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    Validation(ValidationError),
    AlreadyExists(String),
    NotFound(String),
    /// Só esta entrada do catálogo não se leu; as outras seguem valendo.
    Unreadable { id: String, reason: String },
    Corrupted(String),
    Io(String),
}

/// Campos opcionais para atualização parcial de uma integração existente.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IntegrationUpdate {
    pub name: Option<String>,
    pub preset: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub transport: Option<Transport>,
    pub auth: Option<AuthConfig>,
    pub policy: Option<PermissionPolicy>,
    pub pinned: Option<bool>,
    pub projects: Option<Vec<String>>,
    pub allowed_tools: Option<BTreeSet<String>>,
    pub share: Option<IntegrationShare>,
    pub updated_at: Option<f64>,
}

/// Catálogo persistido em `<hangar_dir>/integrations/config.json` sob trava exclusiva.
pub struct IntegrationRegistry {
    path: PathBuf,
    lock: Mutex<()>,
}

/// Entrada do catálogo que não se leu (campo inválido, tipo de uma versão mais nova, `id` repetido): não funciona,
/// aparece com o motivo e continua gravada como está.
#[derive(Clone, Debug, PartialEq)]
pub struct UnreadIntegration {
    pub id: String,
    pub name: String,
    pub reason: String,
    raw: Value,
}

#[derive(Default)]
struct RegistryFile {
    integrations: Vec<IntegrationConfig>,
    unread: Vec<UnreadIntegration>,
}

#[derive(Deserialize)]
struct StoredFile {
    version: u32,
    integrations: Vec<Value>,
}

#[derive(Serialize)]
struct StoredFileOut<'a> {
    version: u32,
    integrations: Vec<StoredEntry<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum StoredEntry<'a> {
    Read(&'a IntegrationConfig),
    Unread(&'a Value),
}

impl UnreadIntegration {
    fn new(raw: Value, reason: String) -> Self {
        // Sem `id` legível, um tirado do conteúdo deixa a pessoa apagar a entrada pela tela.
        let id = raw["id"].as_str().filter(|id| !id.trim().is_empty()).map_or_else(
            || {
                let mut hasher = DefaultHasher::new();
                raw.to_string().hash(&mut hasher);
                format!("ilegivel-{:016x}", hasher.finish())
            },
            str::to_owned,
        );
        let name = raw["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(&id).to_owned();
        Self { id, name, reason, raw }
    }
}

impl RegistryFile {
    /// O `id` que está no arquivo mas não se leu não é "não encontrado": quem apaga o que sumiu apagaria o login dele.
    fn unread_error(&self, id: &str) -> Option<RegistryError> {
        self.unread
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| RegistryError::Unreadable { id: entry.id.clone(), reason: entry.reason.clone() })
    }
}

impl IntegrationRegistry {
    /// Cria o manipulador de catálogo apontando para `<hangar_dir>/integrations/config.json`.
    pub fn new(hangar_dir: impl AsRef<Path>) -> Self {
        Self {
            path: config_path(hangar_dir.as_ref()),
            lock: Mutex::new(()),
        }
    }

    /// Retorna o caminho do arquivo `config.json`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Carrega as integrações legíveis, ordenadas por `id`.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Corrupted`] se `config.json` existir ilegível ou com versão
    /// desconhecida, ou [`RegistryError::Io`] em falhas de leitura do disco.
    pub fn load(&self) -> Result<Vec<IntegrationConfig>, RegistryError> {
        Ok(self.load_with_unread()?.0)
    }

    /// As integrações legíveis e as entradas que não se leram, uma por `id`.
    ///
    /// # Errors
    ///
    /// Os de [`Self::load`].
    pub fn load_with_unread(&self) -> Result<(Vec<IntegrationConfig>, Vec<UnreadIntegration>), RegistryError> {
        let mut file = self.read_locked()?;
        file.unread.sort_by(|left, right| left.id.cmp(&right.id));
        file.unread.dedup_by(|right, left| left.id == right.id);
        Ok((file.integrations, file.unread))
    }

    fn read_locked(&self) -> Result<RegistryFile, RegistryError> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| RegistryError::Io("trava interna indisponível".into()))?;
        self.read_unlocked()
    }

    /// Lista as integrações cadastradas em ordem determinística por `id`.
    ///
    /// # Errors
    ///
    /// Propaga os erros de [`Self::load`].
    pub fn list(&self) -> Result<Vec<IntegrationConfig>, RegistryError> {
        self.load()
    }

    /// Busca uma integração pelo `id` sem alterar o catálogo.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Unreadable`] se a entrada existe mas não se leu, ou os erros de [`Self::load`].
    pub fn get(&self, id: &str) -> Result<Option<IntegrationConfig>, RegistryError> {
        let file = self.read_locked()?;
        if let Some(error) = file.unread_error(id) {
            return Err(error);
        }
        Ok(file.integrations.into_iter().find(|entry| entry.id == id))
    }

    /// Cadastra uma nova integração validada e persiste atomicamente em `config.json`.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Validation`] se o registro for inválido,
    /// [`RegistryError::AlreadyExists`] se o `id` já existir, ou erros de corrupção/E/S.
    pub fn create(&self, mut config: IntegrationConfig) -> Result<IntegrationConfig, RegistryError> {
        config.normalize();
        config.validate_for_write(None)?;
        self.mutate(|file| {
            if let Some(error) = file.unread_error(&config.id) {
                return Err(error);
            }
            if file.integrations.iter().any(|entry| entry.id == config.id) {
                return Err(RegistryError::AlreadyExists(config.id.clone()));
            }
            file.integrations.push(config.clone());
            Ok((config, true))
        })
    }

    /// Atualiza os campos informados de uma integração existente e valida o resultado antes de gravar.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se o `id` não existir, [`RegistryError::Validation`]
    /// se o estado atualizado violar regras de domínio, ou erros de corrupção/E/S.
    pub fn update(
        &self,
        id: &str,
        change: IntegrationUpdate,
    ) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let mut next = entry.clone();
            if let Some(name) = change.name {
                next.name = name;
            }
            if let Some(preset) = change.preset {
                next.preset = preset;
            }
            if let Some(enabled) = change.enabled {
                next.enabled = enabled;
            }
            let mut destination_changed = false;
            if let Some(transport) = change.transport {
                destination_changed = transport_destination_changed(&entry.transport, &transport);
                next.transport = transport;
            }
            if let Some(auth) = change.auth {
                next.auth = auth;
            }
            if let Some(policy) = change.policy {
                next.policy = policy;
            }
            if let Some(pinned) = change.pinned {
                next.pinned = pinned;
            }
            if let Some(projects) = change.projects {
                next.projects = projects;
            }
            if let Some(share) = change.share {
                next.share = share;
            }
            if let Some(allowed_tools) = change.allowed_tools {
                next.allowed_tools = allowed_tools;
            } else if destination_changed {
                // Troca de destino não herda liberações permanentes do servidor/comando anterior.
                next.allowed_tools.clear();
            }
            next.normalize();
            next.updated_at = change.updated_at.unwrap_or_else(now_secs);
            next.validate_for_write(Some(&*entry))?;
            let changed = *entry != next;
            *entry = next.clone();
            Ok((next, changed))
        })
    }

    /// Aplica um delta atômico em `allowed_tools` sob a trava do catálogo.
    ///
    /// Remove primeiro os itens de `remove` e depois insere os de `add`, de forma determinística
    /// caso uma mesma ferramenta apareça nas duas listas.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Validation`] se algum nome em `add` for inválido,
    /// [`RegistryError::NotFound`] se a integração não existir, ou erros de corrupção/E/S.
    pub fn patch_allowed_tools(
        &self,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<IntegrationConfig, RegistryError> {
        if add.iter().any(|tool| !valid_tool_name(tool)) {
            return Err(RegistryError::Validation(
                ValidationError::InvalidAllowedTool,
            ));
        }
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let before = entry.allowed_tools.clone();
            for tool in remove {
                entry.allowed_tools.remove(tool.as_str());
            }
            for tool in add {
                entry.allowed_tools.insert(tool.clone());
            }
            let changed = entry.allowed_tools != before;
            if changed {
                entry.updated_at = now_secs();
            }
            Ok((entry.clone(), changed))
        })
    }

    /// Libera permanentemente uma ferramenta na integração (`allowed_tools`).
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Validation`] se `tool_name` for inválido,
    /// [`RegistryError::NotFound`] se a integração não existir, ou erros de corrupção/E/S.
    pub fn add_allowed_tool(
        &self,
        id: &str,
        tool_name: &str,
    ) -> Result<IntegrationConfig, RegistryError> {
        if !valid_tool_name(tool_name) {
            return Err(RegistryError::Validation(
                ValidationError::InvalidAllowedTool,
            ));
        }
        let tool = tool_name.to_owned();
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let inserted = entry.allowed_tools.insert(tool);
            if inserted {
                entry.updated_at = now_secs();
            }
            Ok((entry.clone(), inserted))
        })
    }

    /// Grava o rótulo da conta conectada (sem segredo), sem mexer no resto da configuração.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::Validation`] para rótulo inválido, [`RegistryError::NotFound`] se a
    /// integração não existir, ou erros de corrupção/E/S.
    pub fn set_account_label(
        &self,
        id: &str,
        label: Option<String>,
    ) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            if entry.account_label == label {
                return Ok((entry.clone(), false));
            }
            let mut next = entry.clone();
            next.account_label = label;
            next.updated_at = now_secs();
            next.validate()?;
            *entry = next.clone();
            Ok((next, true))
        })
    }

    /// Põe a integração no grupo de login `candidate` se ela ainda não tem um; devolve a integração com o grupo dela.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se a integração não existir, ou erros de corrupção/E/S.
    pub fn ensure_login_group(&self, id: &str, candidate: String) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            if entry.login_group.is_some() {
                return Ok((entry.clone(), false));
            }
            let mut next = entry.clone();
            next.login_group = Some(candidate);
            next.validate()?;
            *entry = next.clone();
            Ok((next, true))
        })
    }

    /// Acrescenta `members` (`server_id`) às máquinas com cópia deste login; vazio é ignorado.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se a integração não existir, [`RegistryError::Validation`] se a lista
    /// passar do limite, ou erros de corrupção/E/S.
    pub fn add_login_members(&self, id: &str, members: &[String]) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let mut next = entry.clone();
            for member in members.iter().filter(|m| !m.trim().is_empty()) {
                if !next.login_members.contains(member) {
                    next.login_members.push(member.clone());
                }
            }
            next.login_members.sort();
            if next.login_members == entry.login_members {
                return Ok((entry.clone(), false));
            }
            next.validate()?;
            *entry = next.clone();
            Ok((next, true))
        })
    }

    /// Tira `members` das máquinas com cópia deste login.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se a integração não existir, ou erros de corrupção/E/S.
    pub fn remove_login_members(&self, id: &str, members: &[String]) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let before = entry.login_members.len();
            entry.login_members.retain(|member| !members.contains(member));
            Ok((entry.clone(), entry.login_members.len() != before))
        })
    }

    /// Remove uma ferramenta da lista `allowed_tools` da integração.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se a integração não existir, ou erros de corrupção/E/S.
    pub fn remove_allowed_tool(
        &self,
        id: &str,
        tool_name: &str,
    ) -> Result<IntegrationConfig, RegistryError> {
        self.mutate(|file| {
            let entry = file
                .integrations
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| RegistryError::NotFound(id.to_owned()))?;
            let removed = entry.allowed_tools.remove(tool_name);
            if removed {
                entry.updated_at = now_secs();
            }
            Ok((entry.clone(), removed))
        })
    }

    /// Remove uma integração cadastrada pelo `id`, também a que não se leu: é a pessoa quem pede.
    ///
    /// # Errors
    ///
    /// Retorna [`RegistryError::NotFound`] se o `id` não existir, ou erros de corrupção/E/S.
    pub fn delete(&self, id: &str) -> Result<(), RegistryError> {
        self.mutate(|file| {
            let before = file.integrations.len() + file.unread.len();
            file.integrations.retain(|entry| entry.id != id);
            file.unread.retain(|entry| entry.id != id);
            if file.integrations.len() + file.unread.len() == before {
                return Err(RegistryError::NotFound(id.to_owned()));
            }
            Ok(((), true))
        })
    }

    fn read_unlocked(&self) -> Result<RegistryFile, RegistryError> {
        let bytes = match read_replaced(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(RegistryFile::default());
            }
            Err(error) => return Err(RegistryError::Io(format!("{:?}", error.kind()))),
        };
        let stored: StoredFile = serde_json::from_slice(&bytes)
            .map_err(|error| RegistryError::Corrupted(format!("JSON inválido: {error}")))?;
        if stored.version != FORMAT_VERSION {
            return Err(RegistryError::Corrupted(format!(
                "versão {} desconhecida",
                stored.version
            )));
        }
        let mut ids: HashMap<String, usize> = HashMap::with_capacity(stored.integrations.len());
        for id in stored.integrations.iter().filter_map(|raw| raw["id"].as_str()) {
            *ids.entry(id.to_owned()).or_default() += 1;
        }
        let mut file = RegistryFile::default();
        for raw in stored.integrations {
            // O login é guardado por `id`: com dois iguais, não dá para saber de qual ele é.
            let repeated = raw["id"].as_str().is_some_and(|id| ids[id] > 1);
            let entry = if repeated {
                Err("há mais de uma integração com este id".to_owned())
            } else {
                read_entry(&raw)
            };
            match entry {
                Ok(entry) => file.integrations.push(entry),
                Err(reason) => {
                    let entry = UnreadIntegration::new(raw, reason);
                    if warn_limit::allow(Some(&entry.id), "integrations_entry_unreadable") {
                        tracing::warn!(code = "integrations_entry_unreadable", integration = %entry.id, reason = %entry.reason, "integração ilegível no catálogo; as outras seguem");
                    }
                    file.unread.push(entry);
                }
            }
        }
        file.integrations
            .sort_by(|left, right| left.id.cmp(&right.id));
        Ok(file)
    }

    fn mutate<T>(
        &self,
        change: impl FnOnce(&mut RegistryFile) -> Result<(T, bool), RegistryError>,
    ) -> Result<T, RegistryError> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| RegistryError::Io("trava interna indisponível".into()))?;
        let parent = self
            .path
            .parent()
            .ok_or_else(|| RegistryError::Io("catálogo sem pasta pai".into()))?;
        std::fs::create_dir_all(parent)
            .map_err(|error| RegistryError::Io(format!("criar pasta: {:?}", error.kind())))?;
        chmod(parent, 0o700).map_err(|error| {
            RegistryError::Io(format!("permissão da pasta: {:?}", error.kind()))
        })?;
        let _file_lock = lock_file(&self.path.with_extension("lock"))
            .map_err(|error| RegistryError::Io(format!("trava do catálogo: {:?}", error.kind())))?;

        // Se o arquivo existir corrompido, falhamos antes de tocar nele para nunca apagar dados do usuário.
        let mut file = self.read_unlocked()?;
        let (value, changed) = change(&mut file).map_err(|error| match &error {
            RegistryError::NotFound(id) => file.unread_error(id).unwrap_or(error),
            _ => error,
        })?;
        if changed {
            file.integrations
                .sort_by(|left, right| left.id.cmp(&right.id));
            // A que não se leu volta ao arquivo como estava: gravar outra integração não a apaga.
            let stored = StoredFileOut {
                version: FORMAT_VERSION,
                integrations: file
                    .integrations
                    .iter()
                    .map(StoredEntry::Read)
                    .chain(file.unread.iter().map(|entry| StoredEntry::Unread(&entry.raw)))
                    .collect(),
            };
            let bytes = serde_json::to_vec_pretty(&stored)
                .map_err(|error| RegistryError::Io(format!("serialização: {error}")))?;
            write_private_atomic(&self.path, &bytes).map_err(|error| {
                RegistryError::Io(format!("gravação atômica: {:?}", error.kind()))
            })?;
            chmod(&self.path, 0o600).map_err(|error| {
                RegistryError::Io(format!("permissão do arquivo: {:?}", error.kind()))
            })?;
        }
        Ok(value)
    }
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(error) => write!(f, "{error}"),
            Self::AlreadyExists(id) => write!(f, "integração '{id}' já existe"),
            Self::NotFound(id) => write!(f, "integração '{id}' não encontrada"),
            Self::Unreadable { id, reason } => write!(f, "integração '{id}' ilegível no catálogo: {reason}"),
            Self::Corrupted(reason) => write!(f, "catálogo de integrações corrompido: {reason}"),
            Self::Io(reason) => write!(f, "erro de E/S no catálogo de integrações: {reason}"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<ValidationError> for RegistryError {
    fn from(error: ValidationError) -> Self {
        Self::Validation(error)
    }
}

fn read_entry(raw: &Value) -> Result<IntegrationConfig, String> {
    let entry = IntegrationConfig::deserialize(raw).map_err(|error| error.to_string())?;
    entry.validate().map_err(|error| error.to_string())?;
    Ok(entry)
}

/// Retorna `<hangar_dir>/integrations/config.json`.
pub fn config_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("integrations").join("config.json")
}

fn transport_destination_changed(old: &Transport, new: &Transport) -> bool {
    match (old, new) {
        (
            Transport::RemoteHttp { url: old_url, .. },
            Transport::RemoteHttp { url: new_url, .. },
        ) => old_url != new_url,
        (
            Transport::LocalStdio {
                command: old_cmd,
                cwd: old_cwd,
                ..
            },
            Transport::LocalStdio {
                command: new_cmd,
                cwd: new_cwd,
                ..
            },
        ) => old_cmd != new_cmd || old_cwd != new_cwd,
        (Transport::Builtin { service: old }, Transport::Builtin { service: new }) => old != new,
        _ => true,
    }
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "arquivo sem pasta pai"))?;
    let tick = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(".config-{}-{tick}-{seq}.tmp", std::process::id()));
    let mut created = false;
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        created = true;
        // Garante modo 0o600 no arquivo temporário antes do rename, preservando o arquivo atual em erro.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        drop(file);
        replace(&temp, path)?;
        #[cfg(unix)]
        {
            if let Err(error) = std::fs::File::open(parent).and_then(|dir| dir.sync_all()) {
                tracing::warn!(
                    path = %path.display(),
                    kind = ?error.kind(),
                    "integrações: falha ao sincronizar pasta pai após gravação atômica de config.json"
                );
            }
        }
        Ok(())
    })();
    if created {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}
