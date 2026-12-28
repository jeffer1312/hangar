//! A pasta em que a sessão sobe, sem deixar a do convidado sair da pasta dele.
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::protocol::RuntimeError;
use crate::accounts::environment::AccountEnvironment;
use crate::login_guests::store::Store;

/// `hangar_session_base::runtime::launch_cwd::resolve`, com a origem da worktree apagada conferida contra a raiz do
/// convidado dono da sessão: a religação sozinha não passa pelas rotas que conferem a pasta. Bloqueante.
pub fn resolve(env: &AccountEnvironment, name: &str, key: &str, meta: &Value) -> Result<PathBuf, RuntimeError> {
    hangar_session_base::runtime::launch_cwd::resolve(&env.home, meta, |origin| {
        // Cadastro ilegível não prova que a sessão é do dono; fora do `launch_*`, a religação tenta de novo.
        let root = Store::shared(env.claude_base.join("guests.json")).session_root(name, key)
            .map_err(|_| RuntimeError::new("session_cwd_unreadable", "o arquivo de convidados está ilegível; a pasta de origem não pôde ser conferida"))?;
        // Sem a chave na vida gravada, a pasta decide: a sessão de um convidado nasce sempre dentro da raiz dele.
        let cwd = Path::new(meta["cwd"].as_str().unwrap_or_default());
        Ok(root.is_none_or(|(root, same_life)| inside(origin, &root) || !(same_life || inside(cwd, &root))))
    })
}

/// `path` fica em `root`, com os links resolvidos; pasta apagada vale pela primeira acima dela que existe.
fn inside(path: &Path, root: &Path) -> bool {
    let path = hangar_workspace::worktrees::normpath(path);
    let real = path.ancestors().find_map(|above| above.canonicalize().ok());
    matches!((real, root.canonicalize()), (Some(path), Ok(root)) if path.starts_with(&root))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::resolve;
    use crate::accounts::environment::AccountEnvironment;

    fn env(home: &Path) -> AccountEnvironment {
        AccountEnvironment::from_map([("HOME".to_owned(), home.to_str().unwrap().to_owned())].into_iter().collect())
    }

    /// A worktree do convidado foi apagada: a sessão dele só volta ao repositório que está na pasta dele.
    #[test]
    fn a_guest_session_never_moves_out_of_the_guest_folder() {
        let home = tempfile::tempdir().unwrap();
        let env = env(home.path());
        let (root, own, outside) = (home.path().join("ana"), home.path().join("ana/app"), home.path().join("dono/app"));
        for dir in [&own, &outside, &env.claude_base] { std::fs::create_dir_all(dir).unwrap(); }
        let guests = env.claude_base.join("guests.json");
        std::fs::write(&guests, json!({"guests": [{"id": "g1", "name": "ana", "root": root, "token_hash": "h"}],
            "sessions": {"s": {"guest": "g1", "life": "k:a1"}}}).to_string()).unwrap();
        let meta = |origin: &Path| json!({"cwd": root.join("apagada"), "worktree_origin": origin});

        assert_eq!(resolve(&env, "s", "a1", &meta(&outside)).unwrap_err().code, "launch_cwd_missing");
        assert_eq!(resolve(&env, "s", "a1", &meta(&own)).unwrap(), own);
        assert_eq!(resolve(&env, "do-dono", "b2", &meta(&outside)).unwrap(), outside);
        let key = "a1".repeat(16);
        crate::login_guests::store::Store::shared(guests.clone()).set_life("s", Some(&format!("k:{key}:g:3"))).unwrap();
        assert_eq!(resolve(&env, "s", &key, &meta(&outside)).unwrap_err().code, "launch_cwd_missing", "a geração não muda o dono");
        assert_eq!(resolve(&env, "s", "b2", &meta(&outside)).unwrap(), outside, "outra vida com o nome é do dono");

        // Vida de terminal: no meio da troca a pasta é a do convidado; a que sobrou de uma sessão dele não prende a do dono.
        crate::login_guests::store::Store::shared(guests.clone()).set_life("s", Some("t:1700000000")).unwrap();
        assert_eq!(resolve(&env, "s", &key, &meta(&outside)).unwrap_err().code, "launch_cwd_missing");
        let of_owner = json!({"cwd": home.path().join("dono/apagada"), "worktree_origin": outside});
        assert_eq!(resolve(&env, "s", &key, &of_owner).unwrap(), outside);

        std::fs::write(&guests, "{torto").unwrap();
        assert_eq!(resolve(&env, "do-dono", "b2", &meta(&outside)).unwrap_err().code, "session_cwd_unreadable");
    }
}
