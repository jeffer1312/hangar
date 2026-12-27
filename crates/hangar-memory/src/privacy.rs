//! A sessão do convidado fica fora da memória privada do dono.
use std::path::Path;

use hangar_core::fs::{atomic_write, lock_file};

use crate::{Error, fingerprint, summary};
#[derive(Clone, Copy)]
pub struct Identity<'a> {
    pub name: &'a str,
    pub life: &'a str,
    pub key: Option<&'a str>,
    pub sid: Option<&'a str>,
}

impl<'a> Identity<'a> {
    pub fn life(name: &'a str, life: &'a str) -> Self {
        Self {
            name,
            life,
            key: None,
            sid: None,
        }
    }
}

impl Identity<'_> {
    fn key(self) -> Option<String> {
        self.key
            .filter(|key| !key.is_empty())
            .or_else(|| {
                hangar_api::session::runtime_key(Some(self.life)).filter(|key| !key.is_empty())
            })
            .map(|key| summary::exclusion_key(&format!("k:{key}")))
    }

    fn terminal(self) -> Option<String> {
        (!self.name.is_empty() && self.life.starts_with("t:"))
            .then(|| fingerprint(format!("{}\0{}", self.name, self.life).as_bytes()))
    }
}

/// Pi e omp acrescentam a data ao nome do transcript. O Arquivo usa só o UUID.
pub fn conversation_id(sid: &str) -> &str {
    sid.rsplit_once('_')
        .map(|(_, id)| id)
        .filter(|id| {
            id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        })
        .unwrap_or(sid)
}

fn conversation(sid: &str) -> String {
    fingerprint(format!("sid:{}", conversation_id(sid)).as_bytes())
}

fn file(home: &Path, group: &str, id: &str) -> Result<std::path::PathBuf, Error> {
    let root = home.join("memory");
    let dir = root.join(group);
    let path = dir.join(id);
    if root.is_symlink() || dir.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

fn alias(home: &Path, id: &str) -> Result<Option<String>, Error> {
    match hangar_core::fs::read_replaced(&file(home, "links", id)?) {
        Ok(bytes) if bytes.len() == 64 && bytes.iter().all(u8::is_ascii_hexdigit) => Ok(Some(
            String::from_utf8(bytes).map_err(|_| Error::Unavailable)?,
        )),
        Ok(_) => Err(Error::Unavailable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn put(home: &Path, group: &str, id: &str, bytes: &[u8]) -> Result<(), Error> {
    let path = file(home, group, id)?;
    std::fs::create_dir_all(home.join("memory").join(group))?;
    atomic_write(&path, bytes)?;
    Ok(())
}

// O nome e o segundo de nascimento só localizam a chave atual do pane.
// A conversa ganha outra chave quando o Arquivo a reabre.
fn targets(home: &Path, identity: Identity<'_>, remember: bool) -> Result<Vec<String>, Error> {
    let mut ids = Vec::new();
    let mut key = identity.key();
    let sid = identity.sid.filter(|sid| !sid.is_empty()).map(conversation);
    if let Some(terminal) = identity.terminal() {
        let last = alias(home, &terminal)?;
        if key.is_none() {
            key.clone_from(&last);
        }
        if remember
            && let Some(current) = key.as_ref().or(sid.as_ref())
            && last.as_ref() != Some(current)
        {
            put(home, "links", &terminal, current.as_bytes())?;
        }
    }
    if let Some(key) = key {
        let last = alias(home, &key)?;
        if let Some(sid) = &sid {
            if remember && last.as_ref() != Some(sid) {
                put(home, "links", &key, sid.as_bytes())?;
            }
        } else if let Some(sid) = last {
            ids.push(sid);
        }
        ids.push(key);
    }
    if let Some(sid) = sid {
        ids.push(sid);
    }
    if ids.is_empty() {
        return Err(Error::UnknownProject);
    }
    Ok(ids)
}

fn marked(home: &Path, group: &str, ids: &[String]) -> Result<bool, Error> {
    for id in ids {
        if file(home, group, id)?.try_exists()? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn mark(home: &Path, group: &str, ids: &[String]) -> Result<(), Error> {
    for id in ids {
        if !file(home, group, id)?.try_exists()? {
            put(home, group, id, b"1")?;
        }
    }
    Ok(())
}

/// Exclusão entre quem lê e grava as marcas. É uma trava só delas: abrir, trocar de conta e receber
/// mensagem passam por [bind] e não podem esperar o `access.lock`, que cobre o trabalho num projeto
/// inteiro. Quem já tem o `access.lock` pega esta por dentro dele, e nada aqui pega o `access.lock`.
fn locked(home: &Path, action: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    let root = home.join("memory");
    if root.is_symlink() {
        return Err(Error::Unavailable);
    }
    if !root.try_exists()? {
        return Ok(());
    }
    let _guard = lock_file(&root.join("privacy.lock"))?;
    action()
}

/// Registra a relação antes da abertura e transmite as restrições à nova identidade.
///
/// # Errors
/// Recusa vínculos que não possam ser verificados ou gravados.
pub fn bind(home: &Path, identity: Identity<'_>) -> Result<(), Error> {
    locked(home, || {
        let ids = targets(home, identity, true)?;
        for group in ["disclosed", "excluded"] {
            if marked(home, group, &ids)? {
                mark(home, group, &ids)?;
            }
        }
        Ok(())
    })
}

/// Consulta a conversa no Arquivo, inclusive depois da desativação da beta.
pub fn private_conversation(home: &Path, sid: &str) -> bool {
    !sid.is_empty() && marked(home, "disclosed", &[conversation(sid)]).unwrap_or(true)
}

pub fn disclosed(home: &Path, identity: Identity<'_>) -> bool {
    targets(home, identity, false)
        .and_then(|ids| marked(home, "disclosed", &ids))
        .unwrap_or_else(|error| {
            !matches!(error, Error::UnknownProject) || home.join("memory/disclosed").exists()
        })
}

pub fn excluded(home: &Path, identity: Identity<'_>) -> bool {
    targets(home, identity, false)
        .and_then(|ids| marked(home, "excluded", &ids))
        .unwrap_or(true)
}

/// Chamar antes de devolver uma nota ao agente. A conferência e a marca saem juntas, sob a trava das
/// marcas: um convidado que entrou no meio da leitura faz a resposta ser recusada.
///
/// # Errors
/// Recusa uma conversa exposta a convidados ou sem identidade verificável.
pub fn disclose(home: &Path, identity: Identity<'_>) -> Result<(), Error> {
    std::fs::create_dir_all(home.join("memory"))?;
    locked(home, || {
        let ids = targets(home, identity, true)?;
        if marked(home, "excluded", &ids)? {
            return Err(Error::UnknownProject);
        }
        mark(home, "disclosed", &ids)
    })
}

/// A conversa que chega de outra máquina do dono pode ter recebido memória lá: entra marcada.
///
/// # Errors
/// Recusa sem identidade verificável ou sem gravar a marca.
pub fn mark_disclosed(home: &Path, identity: Identity<'_>) -> Result<(), Error> {
    std::fs::create_dir_all(home.join("memory"))?;
    locked(home, || mark(home, "disclosed", &targets(home, identity, true)?))
}

/// A sessão do convidado não recebe a memória privada do dono, e ele não leva conversa que já a recebeu.
///
/// # Errors
/// Recusa uma conversa que recebeu memória privada ou sem identidade verificável.
pub fn exclude_guest_session(home: &Path, identity: Identity<'_>) -> Result<(), Error> {
    locked(home, || {
        let ids = targets(home, identity, true)?;
        if marked(home, "disclosed", &ids)? {
            return Err(Error::Conflict);
        }
        mark(home, "excluded", &ids)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    fn identity<'a>(
        name: &'a str,
        life: &'a str,
        key: Option<&'a str>,
        sid: Option<&'a str>,
    ) -> Identity<'a> {
        Identity {
            name,
            life,
            key,
            sid,
        }
    }

    #[test]
    fn privacy_separates_terminals_and_survives_the_archive_and_mode_change() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        settings::set(dir, true).unwrap();
        let first = identity("alpha", "t:5", Some("alpha-key"), Some("sid1"));
        disclose(dir, first).unwrap();
        assert!(exclude_guest_session(dir, identity("beta", "t:5", Some("beta-key"), Some("sid2"))).is_ok());
        assert!(exclude_guest_session(dir, identity("alpha", "k:alpha-key", None, None)).is_err());
        assert!(private_conversation(dir, "sid1"));
        bind(dir, identity("new", "k:other", None, Some("sid1"))).unwrap();
        settings::set(dir, false).unwrap();
        assert!(matches!(
            exclude_guest_session(dir, identity("new", "k:other", None, None)),
            Err(Error::Conflict)
        ));
        let next = identity("alpha", "t:5", Some("clean"), Some("sid3"));
        bind(dir, next).unwrap();
        assert!(exclude_guest_session(dir, next).is_ok());
        assert!(!private_conversation(dir, "sid3"));
    }

    #[test]
    fn privacy_binds_while_a_project_holds_the_memory_locks() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let state = settings::set(&dir, true).unwrap();
        let guest = identity("guest", "k:guest", Some("guest"), Some("sid-guest"));
        exclude_guest_session(&dir, guest).unwrap();
        let cwd = dir.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        crate::access::in_project(&dir, state.generation, &cwd, |store| {
            // A pasta do projeto nasce na primeira gravação, e a trava dele mora nela.
            store.save(crate::store::Draft { title: "Nota".into(), body: "Corpo".into(), ..Default::default() })?;
            let _project = store.lock()?;
            let (sender, bound) = std::sync::mpsc::channel();
            let home = dir.clone();
            std::thread::spawn(move || {
                let resumed = identity("again", "k:again", Some("again"), Some("sid-guest"));
                sender.send((bind(&home, resumed).is_ok(), disclose(&home, resumed).is_err())).unwrap();
            });
            // O prazo só estoura se a troca de conta voltar a esperar o trabalho do projeto.
            let answer = bound.recv_timeout(std::time::Duration::from_secs(30));
            assert_eq!(answer, Ok((true, true)), "vincula sem esperar e a conversa do convidado segue recusada");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn privacy_excludes_guest_history_on_resume_without_blocking_an_unrelated_session() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let original = identity("chat", "t:5", Some("first"), Some("sid"));
        exclude_guest_session(dir, original).unwrap();
        assert!(!dir.join("memory").exists());
        settings::set(dir, true).unwrap();
        bind(dir, original).unwrap();
        exclude_guest_session(dir, Identity::life("chat", "t:5")).unwrap();
        let resumed = identity("again", "k:fresh", Some("fresh"), Some("sid"));
        assert!(excluded(dir, resumed));
        assert!(disclose(dir, resumed).is_err());
        assert!(
            disclose(
                dir,
                identity("chat", "t:6", Some("unrelated"), Some("clean"))
            )
            .is_ok()
        );
        assert!(excluded(dir, Identity::life("chat", "k:first")));
    }

    #[test]
    fn memory_separates_disclosed_lives_from_shared_lives() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let session = |life| Identity::life("test", life);
        exclude_guest_session(home, session("k:old")).unwrap();
        assert!(!home.join("memory").exists());
        settings::set(home, true).unwrap();
        exclude_guest_session(home, session("k:shared")).unwrap();
        assert!(summary::excluded(home, "k:shared"));
        assert!(disclose(home, session("k:shared")).is_err());
        disclose(home, session("k:private")).unwrap();
        assert!(exclude_guest_session(home, session("k:private")).is_err());
        settings::set(home, false).unwrap();
        assert!(exclude_guest_session(home, session("k:private")).is_err());
        exclude_guest_session(home, session("k:new")).unwrap();
    }

    #[test]
    fn privacy_terminal_without_a_key_keeps_its_archive_identifier() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let sid = "00000000-0000-4000-8000-000000000003";
        let stem = format!("2026-08-30T20-47-12_{sid}");
        settings::set(dir, true).unwrap();
        disclose(dir, identity("chat", "t:19", None, Some(&stem))).unwrap();
        assert!(private_conversation(dir, sid));
        assert!(matches!(
            exclude_guest_session(dir, Identity::life("chat", "t:19")),
            Err(Error::Conflict)
        ));
    }

    #[test]
    fn a_conversation_moved_in_is_kept_from_guests_even_without_memory_here() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        mark_disclosed(dir, identity("chat", "", Some("moved-key"), Some("sid9"))).unwrap();
        assert!(private_conversation(dir, "sid9"));
        assert!(matches!(
            exclude_guest_session(dir, Identity::life("chat", "k:moved-key")),
            Err(Error::Conflict)
        ));
    }
}
