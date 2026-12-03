//! Escritas comparadas e backups restritos; uma colisão conserva o arquivo externo.
use crate::accounts::environment::AccountEnvironment;
pub(crate) fn replace_preserving(source:&std::path::Path,target:&std::path::Path,expected:Option<&[u8]>,link:Option<&std::path::Path>)->Result<(),Error>{
    hangar_core::fs_replace::replace(source,target,expected,link).map_err(|error| match error {
        hangar_core::fs_replace::Error::Io(e) => Error::Io(e),
        hangar_core::fs_replace::Error::Changed(e) => Error::Changed(e),
        hangar_core::fs_replace::Error::Displaced(e) => Error::Displaced(e),
    })
}
use serde_json::{Value, json};

use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::Duration,
};

#[cfg(test)]
#[path = "files_contract_tests.rs"]
mod contract_tests;

pub use hangar_codex_instructions::Error;
pub(super) use hangar_codex_instructions::projects::matches_json_record;
pub fn read(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if path.is_symlink() {Err(Error::Invalid(format!("Link sem destino: {}",path.display())))}
            else {Ok(None)}
        },
        Err(e) => Err(e.into()),
    }
}
pub fn object(path: &Path) -> Result<Value, Error> {
    match read(path)? {
        None => Ok(json!({})),
        Some(raw) => {
            let invalid = || Error::Invalid(format!("Objeto JSON esperado em {}", path.display()));
            let value = crate::orchestration::body::parse(&raw).map_err(|_| invalid())?;
            if value.is_object() { Ok(value) }
            else { crate::orchestration::codec::discard(value); Err(invalid()) }
        },
    }
}
pub fn bytes(data: &Value) -> Result<Vec<u8>, Error> {
    let text = crate::orchestration::codec::dumps_indented_utf8(data,2).map_err(|error|Error::Invalid(error.into()))?;
    Ok(format!("{text}\n").into_bytes())
}
pub fn hash(raw: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, raw)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn restricted_directory(path: &Path) -> Result<(), Error> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(error.into()),
    }
}
pub fn backup(path: &Path, raw: &[u8], root: &Path) -> Result<(), Error> {
    restricted_directory(root)?;
    let name = hash(std::path::absolute(path)?.to_string_lossy().as_bytes());
    let data = json!({"path":path,"conteudo_hex":raw.iter().map(|b|format!("{b:02x}")).collect::<String>(),"symlink":fs::read_link(path).ok()});
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(root.join(format!("{name}.json"))) {
        Ok(mut file) => file.write_all(&bytes(&data)?)?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
/// Cópia por conteúdo: cada versão substituída fica, não só a primeira.
pub fn backup_version(path: &Path, raw: &[u8], root: &Path) -> Result<(), Error> {
    restricted_directory(root)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let target = root.join(format!("{name}.{}.bak", hash(raw)));
    if target.exists() {
        return Ok(());
    }
    // Só a cópia inteira ganha o nome final: uma pela metade nunca passaria por backup feito.
    let mut temporary = tempfile::Builder::new().prefix(".hangar-backup-").tempfile_in(root)?;
    temporary.write_all(raw)?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&target) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error.into()),
    }
}
#[cfg(test)]
mod backup_version_tests {
    #[test]
    fn each_version_is_kept_whole_and_once() {
        let dir = tempfile::tempdir().unwrap();
        let (file, root) = (dir.path().join("hooks.json"), dir.path().join("backups"));
        for raw in [&b"a"[..], b"b", b"a"] {
            super::backup_version(&file, raw, &root).unwrap();
        }
        let mut saved: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| std::fs::read(e.unwrap().path()).unwrap()).collect();
        saved.sort();
        assert_eq!(saved, vec![b"a".to_vec(), b"b".to_vec()]);
    }
}
pub fn write(
    path: &Path,
    raw: &[u8],
    expected: Option<&[u8]>,
    backups: Option<&Path>,
) -> Result<bool, Error> {
    if expected == Some(raw) {
        if read(path)?.as_deref() != expected {
            return Err(Error::Changed(format!("Arquivo alterado durante a integração: {}", path.file_name().unwrap_or_default().to_string_lossy())));
        }
        return Ok(false);
    }
    let parent = path
        .parent()
        .ok_or_else(|| Error::Invalid("arquivo sem diretório".into()))?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".hangar-config-")
        .tempfile_in(parent)?;
    temporary.write_all(raw)?;
    temporary.as_file().sync_all()?;
    if let Ok(meta) = fs::metadata(path) {
        fs::set_permissions(temporary.path(), meta.permissions())?;
    }
    let check = || -> Result<(), Error> {
        if read(path)?.as_deref() != expected {
            Err(Error::Changed(format!(
                "Arquivo alterado durante a integração: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )))
        } else {
            Ok(())
        }
    };
    check()?;
    if let (Some(backups), Some(previous)) = (backups, expected) {
        backup(path, previous, backups)?;
    }
    check()?;
    let link=fs::read_link(path).ok();
    let temporary=temporary.into_temp_path();
    replace_preserving(&temporary, path, expected, link.as_deref())?;
    Ok(true)
}
pub fn transform(
    path: &Path,
    backups: &Path,
    mut change: impl FnMut(Option<&[u8]>) -> Result<Vec<u8>, Error>,
) -> Result<bool, Error> {
    for _ in 0..3 {
        let previous = read(path)?;
        let raw = change(previous.as_deref())?;
        match write(path, &raw, previous.as_deref(), Some(backups)) {
            Err(Error::Changed(_)) => continue,
            result => return result,
        }
    }
    Err(Error::Changed(format!(
        "Arquivo continua mudando: {}; tentar novamente",
        path.file_name().unwrap_or_default().to_string_lossy()
    )))
}
pub struct ExclusiveGuard {
    file: fs::File,
}
impl Drop for ExclusiveGuard {
    fn drop(&mut self) {
        // Fechar só o descritor mantém a trava quando um filho herdou a referência.
        if let Err(error) = self.file.unlock() {
            tracing::warn!(
                code = "codex_integration_unlock_failed",
                io_kind = ?error.kind(),
                "não foi possível liberar a trava da integração; o descritor será fechado"
            );
        }
    }
}
pub async fn exclusive(path: &Path) -> Result<ExclusiveGuard, Error> {
    restricted_directory(
        path.parent()
            .ok_or_else(|| Error::Invalid("lock sem diretório".into()))?,
    )?;
    Ok(ExclusiveGuard {
        file: hangar_core::fs::lock_exclusive(path).await?,
    })
}
pub fn remap(value: &Value, old: &Path, new: &Path) -> Value {
    match value {
        Value::String(s) => json!(
            s.replace(
                old.to_string_lossy().as_ref(),
                new.to_string_lossy().as_ref()
            )
            .replace(
                &old.to_string_lossy().replace('\\', "/"),
                &new.to_string_lossy().replace('\\', "/")
            )
        ),
        Value::Array(a) => Value::Array(a.iter().map(|v| remap(v, old, new)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), remap(v, old, new)))
                .collect(),
        ),
        v => v.clone(),
    }
}

async fn edit_config_inner(
    env: &AccountEnvironment,
    path: &Path,
    backups: &Path,
    work_dir: &Path,
    mut prepare: impl FnMut(&Value) -> Result<Vec<Value>, String>,
    mut cancel:Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<(), super::native::OperationError> {
    super::cancellation::check(&cancel)?;
    restricted_directory(work_dir).map_err(|e| e.to_string())?;
    for _ in 0..3 {
        let raw = read(path).map_err(|e| e.to_string())?;
        let current = match raw.as_deref().filter(|b| !b.is_empty()) {
            None => json!({}),
            Some(b) => super::instructions_toml::parse(
                std::str::from_utf8(b).map_err(|_| "config.toml não é UTF-8")?,
            )
            .map_err(|_| "config.toml inválido")?,
        };
        let edits = prepare(&current)?;
        if edits.is_empty() {
            return Ok(());
        }
        let home = tempfile::Builder::new()
            .prefix("hangar-config-")
            .tempdir_in(work_dir)
            .map_err(|e| e.to_string())?;
        let codex = home.path().join(".codex");
        fs::create_dir(&codex).map_err(|e| e.to_string())?;
        let copy = codex.join("config.toml");
        write(&copy, raw.as_deref().unwrap_or(b""), None, None).map_err(|e| e.to_string())?;
        let mut native = super::native::Native::open_isolated(env,home,cancel.clone()).await?;
        let result = super::cancellation::run(&mut cancel,native
            .request(
                "config/batchWrite",
                json!({"edits":edits,"reloadUserConfig":false}),
                Duration::from_secs(60),
            )).await;
        let updated = result.and_then(|_| fs::read(copy).map_err(|e|super::native::OperationError::Failed(e.to_string())));
        native.close().await?;
        let updated = updated?;
        super::cancellation::check(&cancel)?;
        match write(path, &updated, raw.as_deref(), Some(backups)) {
            Ok(_) => return Ok(()),
            Err(Error::Changed(_)) => continue,
            Err(e) => return Err(e.to_string().into()),
        }
    }
    Err("config.toml continua mudando; nova leitura necessária".into())
}

pub async fn edit_config(env:&AccountEnvironment,path:&Path,backups:&Path,work_dir:&Path,prepare:impl FnMut(&Value)->Result<Vec<Value>,String>)->Result<(),String>{
 edit_config_inner(env,path,backups,work_dir,prepare,None).await.map_err(|error|error.to_string())
}
pub async fn edit_config_controlled(env:&AccountEnvironment,path:&Path,backups:&Path,work_dir:&Path,prepare:impl FnMut(&Value)->Result<Vec<Value>,String>,cancel:tokio::sync::watch::Receiver<bool>)->Result<(),super::native::OperationError>{
 edit_config_inner(env,path,backups,work_dir,prepare,Some(cancel)).await
}
