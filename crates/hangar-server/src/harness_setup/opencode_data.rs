//! O OpenCode novo converte o banco do antigo no mesmo lugar, e o serviço dele pode subir (lista de modelos) antes de a
//! pessoa abrir uma conversa: a cópia sai antes de instalar.
use hangar_accounts_service::accounts::{claude_config, environment::AccountEnvironment};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DATABASE: &str = "opencode.db";
const DATABASE_FILES: [&str; 3] = [DATABASE, "opencode.db-wal", "opencode.db-shm"];

/// A pasta com a cópia dos dados de agora; `None` sem dado nenhum. Cópia anterior nunca é apagada nem sobrescrita: pode
/// ser a única de antes da conversão.
pub fn back_up(env: &AccountEnvironment) -> Result<Option<PathBuf>, String> {
    let root = env.base.get("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| env.home.join(".local/share"));
    copy_beside(&root, &env.home.join(".hangar"))
        .map_err(|error| format!("não instalei: a cópia dos dados do OpenCode ({}) falhou: {error}", root.join("opencode").display()))
}

fn copy_beside(root: &Path, state: &Path) -> Result<Option<PathBuf>, Box<dyn Error>> {
    let data = root.join("opencode");
    match fs::metadata(&data) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    // O painel e o comando local copiam em processos diferentes, pela mesma pasta parcial.
    fs::create_dir_all(state)?;
    let lock = fs::File::create(state.join("opencode-backup.lock"))?;
    lock.lock()?;
    let used = last_use(&data)?;
    let mut number = 1;
    let copy = loop {
        let slot = root.join(format!("opencode-hangar-backup-{number}"));
        if !slot.try_exists()? { break slot; }
        if used.is_some() && last_use(&slot)? == used { return Ok(Some(slot)); }
        number += 1;
    };
    let partial = root.join("opencode-hangar-backup.partial");
    if partial.try_exists()? { fs::remove_dir_all(&partial)?; }
    create_private(&partial)?;
    let made = partial.join("opencode");
    claude_config::copy_tree_without(&data, &made, &DATABASE_FILES).map_err(|error| error.to_string())?;
    match fs::symlink_metadata(data.join(DATABASE)) {
        Ok(_) => copy_database(&data.join(DATABASE), &made.join(DATABASE), used)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::rename(&made, &copy)?;
    fs::remove_dir(&partial)?;
    Ok(Some(copy))
}

/// Os arquivos ganham o modo da origem só depois dos bytes: até lá, quem protege as conversas é a pasta.
fn create_private(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    { std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(dir) }
    #[cfg(not(unix))]
    { fs::create_dir(dir) }
}

/// Banco e diário lidos arquivo a arquivo sairiam de instantes diferentes com o OpenCode aberto.
fn copy_database(from: &Path, to: &Path, used: Option<SystemTime>) -> Result<(), Box<dyn Error>> {
    let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.busy_timeout(Duration::from_secs(5))?;
    let mut target = Connection::open(to)?;
    if !matches!(Backup::new(&source, &mut target)?.step(-1)?, StepResult::Done) {
        return Err("o banco está ocupado; feche o OpenCode e tente de novo".into());
    }
    target.close().map_err(|(_, error)| error)?;
    claude_config::copy_stat(to, &fs::metadata(from)?).map_err(|error| error.to_string())?;
    // A data do último uso é o que diz, na próxima vez, se esta cópia ainda serve.
    if let Some(used) = used { fs::File::options().write(true).open(to)?.set_modified(used)?; }
    Ok(())
}

/// A última escrita no banco, no diário dele ou nas chaves de acesso; `None` sem nenhum deles.
fn last_use(dir: &Path) -> std::io::Result<Option<SystemTime>> {
    let database = dir.join(DATABASE);
    // O diário de um banco por link fica ao lado do arquivo de verdade.
    let mut journal = match fs::canonicalize(&database) {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => database.clone(),
        Err(error) => return Err(error),
    }.into_os_string();
    journal.push("-wal");
    let mut last = None;
    for path in [database, journal.into(), dir.join("auth.json")] {
        match fs::metadata(path) {
            // O diário vazio nasce de uma simples leitura.
            Ok(meta) if meta.len() > 0 => last = last.max(Some(meta.modified()?)),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(home: &Path, extra: &[(&str, String)]) -> AccountEnvironment {
        AccountEnvironment::from_pairs([("HOME", home.display().to_string())].into_iter().chain(extra.iter().cloned()))
    }

    /// Um banco como o do OpenCode aberto: a conversa confirmada ainda está só no diário.
    fn open_database(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE session(title TEXT);").unwrap();
        conn
    }

    fn titles(dir: &Path) -> Vec<String> {
        let conn = Connection::open(dir.join(DATABASE)).unwrap();
        let mut query = conn.prepare("SELECT title FROM session ORDER BY rowid").unwrap();
        query.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn data_used_since_the_last_copy_gets_another_one_beside_it() {
        let home = tempfile::tempdir().unwrap();
        let env = env(home.path(), &[]);
        assert_eq!(back_up(&env).unwrap(), None);
        let root = home.path().join(".local/share");
        std::fs::create_dir_all(root.join("opencode/storage")).unwrap();
        std::fs::write(root.join("opencode/storage/a.json"), "um").unwrap();
        // Uma cópia interrompida não vale como cópia.
        std::fs::create_dir_all(root.join("opencode-hangar-backup.partial/lixo")).unwrap();
        let open = open_database(&root.join("opencode").join(DATABASE));
        open.execute_batch("INSERT INTO session VALUES ('primeira')").unwrap();

        let first = back_up(&env).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(first.join("storage/a.json")).unwrap(), "um");
        assert!(!root.join("opencode-hangar-backup.partial").exists());
        assert_eq!(back_up(&env).unwrap(), Some(first.clone()), "nada mudou");

        open.execute_batch("INSERT INTO session VALUES ('segunda')").unwrap();
        // A data do diário é o sinal; duas escritas podem cair no mesmo tique do relógio do disco.
        let later = last_use(&root.join("opencode")).unwrap().unwrap() + Duration::from_secs(1);
        std::fs::File::options().write(true).open(root.join("opencode/opencode.db-wal")).unwrap().set_modified(later).unwrap();
        let second = back_up(&env).unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(titles(&first), ["primeira"]);
        assert_eq!(titles(&second), ["primeira", "segunda"]);

        // Um login novo não passa pelo banco.
        std::fs::write(root.join("opencode/auth.json"), "chave").unwrap();
        std::fs::File::options().write(true).open(root.join("opencode/auth.json")).unwrap()
            .set_modified(later + Duration::from_secs(1)).unwrap();
        let third = back_up(&env).unwrap().unwrap();
        assert_ne!(second, third);
        assert_eq!(back_up(&env).unwrap(), Some(third));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_database_is_copied_and_not_linked_again() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join(".local/share/opencode");
        std::fs::create_dir_all(&data).unwrap();
        let real = home.path().join("outro-disco.db");
        open_database(&real).execute_batch("INSERT INTO session VALUES ('antes')").unwrap();
        std::os::unix::fs::symlink(&real, data.join(DATABASE)).unwrap();
        let copy = back_up(&env(home.path(), &[])).unwrap().unwrap();
        Connection::open(&real).unwrap().execute_batch("UPDATE session SET title = 'convertida'").unwrap();
        assert_eq!(titles(&copy), ["antes"]);
    }

    #[test]
    fn a_database_that_cannot_be_read_stops_the_install() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join(".local/share/opencode");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join(DATABASE), "isto não é um banco de dados, mas ocupa o lugar de um".repeat(20)).unwrap();
        assert!(back_up(&env(home.path(), &[])).unwrap_err().starts_with("não instalei"));
        assert!(!home.path().join(".local/share/opencode-hangar-backup-1").exists());
    }

    #[test]
    fn the_data_folder_follows_xdg() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("dados");
        std::fs::create_dir_all(data.join("opencode")).unwrap();
        let copy = back_up(&env(home.path(), &[("XDG_DATA_HOME", data.display().to_string())])).unwrap().unwrap();
        assert_eq!(copy.parent(), Some(data.as_path()));
    }
}
