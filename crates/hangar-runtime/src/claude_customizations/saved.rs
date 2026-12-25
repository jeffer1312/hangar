//! As escolhas de plugins e skills guardadas por conversa (`~/.hangar/claude-customizations`), sem o estado do servidor.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, io::{self, Read, Write}, path::{Path, PathBuf}};

pub const MAX_BODY: usize = 256 * 1024;
pub const MAX_SOURCE: usize = 1024 * 1024;
pub const MAX_ITEMS: usize = 4096;

#[derive(Debug, Serialize)]
pub struct CustomizationError {
    pub status: u16,
    pub code: &'static str,
    pub detail: &'static str,
}
pub type Result<T> = std::result::Result<T, CustomizationError>;
pub fn error(status: u16, code: &'static str, detail: &'static str) -> CustomizationError {
    CustomizationError { status, code, detail }
}
pub fn invalid() -> CustomizationError {
    error(400, "claude_customizations_invalid", "Escolha de plugins ou skills inválida.")
}
pub fn valid_part(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name != "." && name != ".."
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
pub fn valid_skill(name: &str) -> bool {
    name.len() <= 256 && name.split(':').all(valid_part)
}
pub fn valid_plugin(id: &str) -> bool {
    id.len() <= 256 && id.split_once('@').is_some_and(|(name, origin)| valid_part(name) && valid_part(origin))
}
pub fn session_key(id: &str) -> Result<String> {
    let bytes = id.as_bytes();
    if bytes.len() != 36 || bytes.iter().enumerate().any(|(i, b)| {
        if [8, 13, 18, 23].contains(&i) { *b != b'-' } else { !b.is_ascii_hexdigit() }
    }) { return Err(invalid()); }
    Ok(id.to_ascii_lowercase())
}
pub fn read_source(path: &Path) -> io::Result<Option<String>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::symlink_metadata(path) {
            Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "link")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        },
        Err(error) => return Err(error),
    };
    if !metadata.is_file() { return Err(io::Error::new(io::ErrorKind::InvalidData, "tipo")); }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // Um FIFO colocado entre a conferência e a abertura não pode prender a vaga de consulta.
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.custom_flags(libc::O_NONBLOCK); }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() { return Err(io::Error::new(io::ErrorKind::InvalidData, "tipo")); }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take((MAX_SOURCE + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_SOURCE { return Err(io::Error::new(io::ErrorKind::InvalidData, "limite")); }
    String::from_utf8(bytes).map(|s| Some(s.trim_start_matches('\u{feff}').to_owned()))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "encoding"))
}
pub fn restricted_settings(settings: &Value) -> Result<()> {
    let object = settings.as_object().ok_or_else(invalid)?;
    let mut items = 0;
    for (key, value) in object {
        match key.as_str() {
            "enabledPlugins" => {
                let plugins = value.as_object().ok_or_else(invalid)?;
                items += plugins.len();
                if plugins.iter().any(|(id, enabled)| !valid_plugin(id) || !enabled.is_boolean()) { return Err(invalid()); }
            },
            "skillOverrides" => {
                let skills = value.as_object().ok_or_else(invalid)?;
                items += skills.len();
                if skills.iter().any(|(name, state)| !valid_skill(name) || !matches!(state.as_str(), Some("on" | "off"))) { return Err(invalid()); }
            },
            "permissions" => {
                let permissions = value.as_object().ok_or_else(invalid)?;
                if permissions.len() != 1 { return Err(invalid()); }
                let deny = permissions.get("deny").and_then(Value::as_array).ok_or_else(invalid)?;
                items += deny.len();
                for rule in deny {
                    let name = rule.as_str().and_then(|rule| rule.strip_prefix("Skill(")).and_then(|rule| rule.strip_suffix(')')).ok_or_else(invalid)?;
                    let name = name.strip_suffix(" *").unwrap_or(name);
                    if !valid_skill(name) || !name.contains(':') { return Err(invalid()); }
                }
            },
            _ => return Err(invalid()),
        }
    }
    if items > MAX_ITEMS { return Err(invalid()); }
    Ok(())
}
/// O `remember` do Python: as escolhas da sessão passam à conversa nova (o `/clear` sem terminal). Vazio não
/// grava nada. A falha volta como código e frase.
pub fn remember(session_id: &str, settings: &Value) -> std::result::Result<(), (&'static str, &'static str)> {
    if settings.is_null() || settings.as_object().is_some_and(|object| object.is_empty()) { return Ok(()); }
    save_settings(&store_root().map_err(|e| (e.code, e.detail))?, session_id, settings).map_err(|e| (e.code, e.detail))
}
/// As escolhas guardadas da conversa `session_id` (`stored_settings` do Python); `None` sem registro.
pub fn stored(home: &Path, session_id: &str) -> std::result::Result<Option<Value>, (&'static str, &'static str)> {
    let settings = load_settings(&home.join(".hangar/claude-customizations"), session_id).map_err(|e| (e.code, e.detail))?;
    Ok(settings.as_object().is_some_and(|object| !object.is_empty()).then_some(settings))
}
/// O arquivo das escolhas da conversa `session_id` sob `root` (`~/.hangar/claude-customizations`); `None` para id inválido.
pub fn record_path(root: &Path, session_id: &str) -> Option<PathBuf> {
    session_key(session_id).ok().map(|key| root.join(format!("{key}.json")))
}
pub fn store_root() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty()).ok_or_else(|| error(500, "claude_customizations_store_unavailable", "Diretório das escolhas da conversa indisponível."))?;
    let home = PathBuf::from(home);
    if !home.is_absolute() { return Err(error(500, "claude_customizations_store_unavailable", "Diretório das escolhas da conversa indisponível.")); }
    Ok(home.join(".hangar/claude-customizations"))
}
pub fn save_settings(root: &Path, id: &str, settings: &Value) -> Result<()> {
    let key = session_key(id)?;
    restricted_settings(settings)?;
    let bytes = serde_json::to_vec(&json!({"settings":settings})).map_err(|_| invalid())?;
    if bytes.len() > MAX_BODY { return Err(invalid()); }
    let write = || -> io::Result<()> {
        fs::create_dir_all(root)?;
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(root.join(format!("{key}.json"))).map_err(|error| error.error)?;
        #[cfg(unix)] { fs::File::open(root)?.sync_all()?; }
        Ok(())
    };
    write().map_err(|_| error(500, "claude_customizations_write_failed", "Não deu para guardar as escolhas da conversa."))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSettings { settings: Value }
pub fn load_settings(root: &Path, id: &str) -> Result<Value> {
    let key = session_key(id)?;
    let Some(text) = read_source(&root.join(format!("{key}.json")))
        .map_err(|_| error(500, "claude_customizations_read_failed", "Não deu para ler as escolhas desta conversa."))? else { return Ok(json!({})); };
    let saved: SavedSettings = serde_json::from_str(&text)
        .map_err(|_| error(422, "claude_customizations_record_invalid", "As escolhas guardadas desta conversa estão inválidas."))?;
    restricted_settings(&saved.settings)
        .map_err(|_| error(422, "claude_customizations_record_invalid", "As escolhas guardadas desta conversa estão inválidas."))?;
    Ok(saved.settings)
}
