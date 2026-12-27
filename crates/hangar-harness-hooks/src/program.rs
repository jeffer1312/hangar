//! O binário que os hooks gravados nos agentes chamam: a cópia estável ou, sem ela, este servidor.
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub use hangar_core::install_root::persistent_server;

/// O programa dos hooks gravados nos agentes e dos atalhos `.cmd`: `~/.hangar/bin/hangar-hooks`, cópia
/// deste servidor. Versão anterior a ela não a conhece nem a troca (o `hangar-launcher` ela troca), então
/// o comando gravado segue funcionando na volta de versão. Só no pacote, quando o lançador É este
/// servidor (mesmos bytes): no checkout e no modo desenvolvedor a atualização não o renova. Fora disso,
/// o `persistent_server`.
pub fn hook_server(home: &Path) -> Result<PathBuf, String> {
    let running = std::env::current_exe().map_err(|error| error.to_string())?;
    hook_server_with(home, cfg!(windows), &running, persistent_server)
}

pub fn hook_server_with(home: &Path, windows: bool, running: &Path, fallback: impl FnOnce() -> Result<PathBuf, String>) -> Result<PathBuf, String> {
    let launcher = launcher_path(home, windows);
    if !same_bytes(&launcher, running) { return fallback(); }
    let copy = hooks_path(home, windows);
    match renew_hooks_copy(&copy, running, running_version(running).as_deref()) {
        Ok(()) => Ok(copy),
        Err(error) => {
            // O aviso segue contado como do `codex_setup` na telemetria.
            tracing::warn!(target: "hangar_server::codex_setup::hook_command", code = "hooks_copy_failed", "a cópia dos hooks não foi renovada: {error}");
            // A cópia que já existe segue nos hooks (trocá-los pelo lançador perderia a volta de versão);
            // sem nenhuma, o lançador ainda é este servidor.
            Ok(if copy.is_file() { copy } else { launcher })
        }
    }
}

/// `~/.hangar/bin/hangar-hooks`: a cópia do servidor que só os hooks e os atalhos chamam.
pub fn hooks_path(home: &Path, windows: bool) -> PathBuf {
    home.join(".hangar").join("bin").join(if windows { "hangar-hooks.exe" } else { "hangar-hooks" })
}

/// A versão do binário em execução: o `manifest.json` da pasta da versão dele (`<versão>/bin/hangar-server`).
/// O `current` pode já apontar outra versão durante a troca.
fn running_version(running: &Path) -> Option<String> {
    let bin = running.parent().filter(|dir| dir.file_name().is_some_and(|name| name == "bin"))?;
    let path = bin.parent()?.join(hangar_package::MANIFEST_FILE);
    let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    manifest.get("version").and_then(serde_json::Value::as_str).map(str::to_owned)
}

fn version_key(version: &str) -> Option<Vec<u64>> {
    version.trim().split('.').map(|part| part.parse().ok()).collect()
}

static RENEW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Copia `running` para `copy` quando difere, nunca por cima de uma versão mais nova (a volta entre
/// duas versões que já têm a cópia a deixaria sem os subcomandos da mais nova). A versão gravada mora
/// em `hangar-hooks.version`, gravada só depois da troca. Sem saber a versão deste binário, só a
/// primeira cópia nasce; cópia marcada com versão ilegível também fica.
pub fn renew_hooks_copy(copy: &Path, running: &Path, version: Option<&str>) -> Result<(), String> {
    let _guard = RENEW_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if same_bytes(copy, running) { return Ok(()); }
    let marker = copy.with_extension("version");
    let running_key = version.and_then(version_key);
    if copy.is_file() {
        let recorded = match std::fs::read_to_string(&marker) {
            Ok(text) => Some(version_key(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("{}: {error}", marker.display())),
        };
        let keep = match (recorded, &running_key) {
            (_, None) => true,
            (Some(None), _) => true,
            (Some(Some(recorded)), Some(running)) => recorded > *running,
            (None, Some(_)) => false,
        };
        if keep { return Ok(()); }
    }
    write_launcher(running, copy)?;
    match (version, running_key) {
        (Some(version), Some(_)) => hangar_core::fs::atomic_write(&marker, format!("{version}\n").as_bytes())
            .map_err(|error| format!("{}: {error}", marker.display())),
        _ => Ok(()),
    }
}

/// Os dois arquivos têm o mesmo conteúdo; ilegível ou ausente é "não". A resposta fica guardada por
/// caminho, tamanho e data dos dois: o reparo do Kimi pergunta uma vez por entrada.
fn same_bytes(a: &Path, b: &Path) -> bool {
    type Key = (PathBuf, PathBuf, u64, Option<std::time::SystemTime>, u64, Option<std::time::SystemTime>);
    static SEEN: std::sync::Mutex<Vec<(Key, bool)>> = std::sync::Mutex::new(Vec::new());
    let (Ok(meta_a), Ok(meta_b)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    if !meta_a.is_file() || meta_a.len() != meta_b.len() {
        return false;
    }
    let key: Key = (a.to_owned(), b.to_owned(), meta_a.len(), meta_a.modified().ok(), meta_b.len(), meta_b.modified().ok());
    if let Some((_, same)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return *same;
    }
    let same = compare(a, b);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() > 16 { seen.clear(); }
    seen.push((key, same));
    same
}

fn compare(a: &Path, b: &Path) -> bool {
    let (Ok(file_a), Ok(file_b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut file_a, mut file_b) = (io::BufReader::new(file_a), io::BufReader::new(file_b));
    let (mut buf_a, mut buf_b) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let Ok(n) = file_a.read(&mut buf_a) else { return false };
        if n == 0 {
            return true;
        }
        if file_b.read_exact(&mut buf_b[..n]).is_err() || buf_a[..n] != buf_b[..n] {
            return false;
        }
    }
}

/// `"<programa dos hooks>" <subcomando>`, sem sufixo.
pub fn hook_command(home: &Path, mode: &str) -> Result<String, String> {
    let program = hook_server(home)?;
    let program = program.to_str().ok_or("O caminho do servidor não está em UTF-8")?;
    Ok(format!("\"{program}\" {mode}"))
}

/// `~/.hangar/bin/hangar-launcher`: o lançador estável que a unit e as tarefas chamam.
pub fn launcher_path(home: &Path, windows: bool) -> PathBuf {
    home.join(".hangar").join("bin").join(if windows { "hangar-launcher.exe" } else { "hangar-launcher" })
}

/// Nome temporário próprio de cada escrita, ao lado do alvo: duas escritas ao mesmo tempo (a subida e
/// o instalador) não gravam no mesmo arquivo nem renomeiam o pela metade da outra.
pub fn temp_path(target: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    target.with_file_name(format!(".{name}.{}-{nanos}-{seq}.new", std::process::id()))
}

/// Copia o lançador com nome temporário e `rename`: um lançador pela metade nunca tem o nome final.
pub fn write_launcher(source: &Path, launcher: &Path) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|e| format!("não consegui ler o lançador {}: {e}", source.display()))?;
    let tmp = temp_path(launcher);
    std::fs::write(&tmp, &bytes).and_then(|()| {
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?; }
        std::fs::rename(&tmp, launcher).or_else(|error| {
            if !cfg!(windows) || !launcher.exists() { return Err(error); }
            replace_aside(&tmp, launcher, &mut |from, to| std::fs::rename(from, to))
        })
    }).map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("não consegui gravar o lançador {}: {e}", launcher.display()) })
}

/// No Windows o lançador em execução não pode ser substituído, mas pode mudar de nome: ele vai para
/// `.old` e o novo entra. Se o novo não entra, o de antes volta ao nome: a tarefa nunca fica sem lançador.
pub fn replace_aside(tmp: &Path, target: &Path, rename: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let aside = target.with_extension("old");
    let _ = std::fs::remove_file(&aside);
    rename(target, &aside)?;
    rename(tmp, target).map_err(|error| match rename(&aside, target) {
        Ok(()) => error,
        Err(back) => std::io::Error::other(format!("{error}; e o lançador anterior não voltou de {}: {back}", aside.display())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lançador mais velho que o servidor (checkout ou modo desenvolvedor, que a
    /// atualização não renova) recusaria o subcomando novo; os hooks ficam no servidor em execução.
    #[test]
    fn hooks_use_the_launcher_only_when_it_is_this_server() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let launcher = launcher_path(&home, cfg!(windows));
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        let running = temp.path().join("hangar-server");
        std::fs::write(&running, b"servidor novo com state-hook").unwrap();
        let fallback = || Ok(PathBuf::from("persistente"));
        assert_eq!(hook_server_with(&home, cfg!(windows), &running, fallback).unwrap(), PathBuf::from("persistente"), "sem lançador");
        std::fs::write(&launcher, b"servidor velho sem state-hook").unwrap();
        assert_eq!(hook_server_with(&home, cfg!(windows), &running, fallback).unwrap(), PathBuf::from("persistente"), "lançador velho");
        std::fs::write(&launcher, b"servidor novo com state-hook").unwrap();
        let copy = hooks_path(&home, cfg!(windows));
        assert_eq!(hook_server_with(&home, cfg!(windows), &running, fallback).unwrap(), copy, "o mesmo binário: a cópia dos hooks");
        assert_eq!(std::fs::read(&copy).unwrap(), b"servidor novo com state-hook");
    }

    /// Decisão 30: a versão antiga troca o lançador pelo binário dela; a cópia dos hooks ela não conhece.
    /// Os comandos gravados apontam para a cópia, que fica na volta de versão.
    #[test]
    fn the_hooks_copy_survives_a_launcher_swapped_by_an_older_version() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let launcher = launcher_path(&home, cfg!(windows));
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        let running = temp.path().join("hangar-server");
        std::fs::write(&running, b"versao nova").unwrap();
        std::fs::write(&launcher, b"versao nova").unwrap();
        let copy = hook_server_with(&home, cfg!(windows), &running, || Ok(PathBuf::from("persistente"))).unwrap();
        std::fs::write(&launcher, b"versao antiga, sem state-hook").unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"versao nova", "a volta de versão não toca a cópia");
    }

    /// Volta entre duas versões que já têm a cópia: a mais velha nunca a troca pela dela; a igual ou mais
    /// nova troca e grava a versão ao lado.
    #[test]
    fn the_hooks_copy_is_never_downgraded() {
        let temp = tempfile::tempdir().unwrap();
        let copy = temp.path().join("hangar-hooks");
        let (new, old) = (temp.path().join("new"), temp.path().join("old"));
        std::fs::write(&new, b"0.1.0.20").unwrap();
        std::fs::write(&old, b"0.1.0.9").unwrap();
        renew_hooks_copy(&copy, &new, Some("0.1.0.20")).unwrap();
        assert_eq!(std::fs::read_to_string(copy.with_extension("version")).unwrap(), "0.1.0.20\n");
        renew_hooks_copy(&copy, &old, Some("0.1.0.9")).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"0.1.0.20", "versão menor não troca");
        let same = temp.path().join("same");
        std::fs::write(&same, b"0.1.0.20 refeita").unwrap();
        renew_hooks_copy(&copy, &same, Some("0.1.0.20")).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"0.1.0.20 refeita", "a mesma versão troca");
    }

    /// Sem saber a versão deste binário (ou com a marca ilegível), a cópia que existe fica; só a primeira nasce.
    #[test]
    fn an_unknown_version_keeps_the_existing_copy() {
        let temp = tempfile::tempdir().unwrap();
        let copy = temp.path().join("hangar-hooks");
        let (new, other) = (temp.path().join("new"), temp.path().join("other"));
        std::fs::write(&new, b"nova").unwrap();
        std::fs::write(&other, b"outra").unwrap();
        renew_hooks_copy(&copy, &new, Some("0.1.0.20")).unwrap();
        renew_hooks_copy(&copy, &other, None).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"nova", "versão deste binário desconhecida");
        assert_eq!(std::fs::read_to_string(copy.with_extension("version")).unwrap(), "0.1.0.20\n");
        std::fs::write(copy.with_extension("version"), "ilegível").unwrap();
        renew_hooks_copy(&copy, &other, Some("0.1.0.30")).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"nova", "marca ilegível");
        let fresh = temp.path().join("fresh-hooks");
        renew_hooks_copy(&fresh, &other, None).unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"outra", "a primeira cópia nasce");
        assert!(!fresh.with_extension("version").exists(), "sem versão, sem marca");
    }

    /// Troca da cópia que falha (pasta sem escrita): os hooks seguem na cópia que já existe, não voltam
    /// ao lançador; sem cópia nenhuma, o lançador.
    #[cfg(unix)]
    #[test]
    fn a_failed_renewal_keeps_the_hooks_on_the_existing_copy() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let launcher = launcher_path(&home, false);
        let bin = launcher.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&bin).unwrap();
        // Binário de versão conhecida (`<versão>/bin/hangar-server` com o manifesto): a troca é tentada.
        let running = temp.path().join("v/bin/hangar-server");
        std::fs::create_dir_all(running.parent().unwrap()).unwrap();
        std::fs::write(temp.path().join("v/manifest.json"), r#"{"version":"0.1.0.5"}"#).unwrap();
        std::fs::write(&running, b"servidor").unwrap();
        std::fs::write(&launcher, b"servidor").unwrap();
        let copy = hooks_path(&home, false);
        std::fs::write(&copy, b"copia de antes").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o555)).unwrap();
        let chosen = hook_server_with(&home, false, &running, || Ok(PathBuf::from("persistente")));
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        if std::fs::read(&copy).unwrap() == b"servidor" { return; } // root escreve mesmo sem permissão
        assert_eq!(chosen.unwrap(), copy, "a cópia de antes segue nos hooks");
        std::fs::remove_file(&copy).unwrap();
        std::fs::create_dir(&copy).unwrap();
        assert_eq!(hook_server_with(&home, false, &running, || Ok(PathBuf::from("persistente"))).unwrap(), launcher, "sem cópia: o lançador");
    }

    /// Cada escrita tem o próprio temporário, ao lado do alvo e nunca o `.new` comum.
    #[test]
    fn each_writer_gets_its_own_temp_file() {
        let target = Path::new("/h/.hangar/bin/hangar-hooks");
        let (a, b) = (temp_path(target), temp_path(target));
        assert_ne!(a, b);
        assert_eq!(a.parent(), target.parent());
        assert_ne!(a, target.with_extension("new"));
    }
}
