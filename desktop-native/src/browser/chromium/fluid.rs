//! O navegador que mostra o assistente próprio sem engasgo: um Electron que entrega cada quadro como textura da placa de
//! vídeo. O app o baixa só para quem tem um assistente próprio ligado; sem ele, ou se ele falhar, segue o Chromium de sempre.
use std::{
    env,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const VERSION: &str = "45.8.3";
const SHA256: &str = "274b637d90afc70e027efac2423161769b4ccc953c3af248d0287af6e6fe5d4c";
const MAIN: &str = include_str!("../../../assistant-browser/main.cjs");
const PACKAGE: &str = r#"{"name":"hangar-assistant","main":"main.cjs"}"#;
const STAGING: &str = ".baixando-";
pub const PROFILE: &str = "assistant-browser";
/// O arquivo que diz que o perfil já recebeu os logins do Chromium.
const BROUGHT: &str = ".logins-do-chromium";

/// Falhou nesta execução do app: até reabrir, o assistente fica no Chromium.
static FAILED: AtomicBool = AtomicBool::new(false);

fn home() -> Option<PathBuf> { Some(PathBuf::from(env::var_os("HOME")?).join(".hangar/native/assistant-browser")) }

/// Quem aponta o próprio Chromium quer ele também aqui.
fn wanted() -> bool { cfg!(target_arch = "x86_64") && env::var_os("HANGAR_CHROMIUM").is_none() && !FAILED.load(Ordering::SeqCst) }

pub fn find() -> Option<PathBuf> {
    let folder = home().filter(|_| wanted())?.join(VERSION);
    let bin = folder.join("electron");
    if !super::launch::usable(&bin) { return None; }
    match write_app(&folder) {
        Ok(()) => Some(bin),
        Err(error) => { give_up(&format!("{}: {error}", folder.display())); None }
    }
}

/// A página que o Electron abre vem com o app, e não com o download: atualizar o app a troca.
fn write_app(folder: &Path) -> std::io::Result<()> {
    let app = folder.join("resources/app");
    std::fs::create_dir_all(&app)?;
    for (name, content) in [("package.json", PACKAGE), ("main.cjs", MAIN)] {
        let path = app.join(name);
        if std::fs::read(&path).is_ok_and(|old| old == content.as_bytes()) { continue; }
        std::fs::write(&path, content)?;
    }
    Ok(())
}

pub fn is(bin: &Path) -> bool { bin.file_name().is_some_and(|name| name == "electron") }

/// Deixa de usá-lo nesta execução. Diz se era ele que estava em uso.
pub fn give_up(why: &str) -> bool {
    if FAILED.swap(true, Ordering::SeqCst) { return false; }
    crate::log_line(&format!("assistant: fluid browser dropped, back to Chromium: {why}"));
    true
}

pub fn args(profile: &Path, scale: &str) -> Vec<String> {
    let display = if env::var_os("WAYLAND_DISPLAY").is_some() { "wayland" } else { "x11" };
    vec![format!("--ozone-platform={display}"), format!("--hangar-profile={}", profile.display()), format!("--hangar-scale={scale}")]
}

/// Na primeira vez, o que a página guardou no Chromium vem junto; os cookies vêm depois, com o processo de pé
/// (`carry::bring`), porque o Electron não lê os que o Chromium cifrou. Devolve o banco deles.
pub fn seed(profile: &Path, chromium: &Path) -> Option<PathBuf> {
    if profile.join(BROUGHT).exists() { return None; }
    let (from, to) = (chromium.join("Default"), profile.join("Default"));
    for name in ["Local Storage", "IndexedDB"] {
        if !from.join(name).is_dir() || to.join(name).exists() { continue; }
        if let Err(error) = copy_folder(&from.join(name), &to.join(name)) {
            crate::log_line(&format!("assistant: {name} not brought from Chromium: {error}"));
            let _ = std::fs::remove_dir_all(to.join(name));
        }
    }
    Some([from.join("Network/Cookies"), from.join("Cookies")].into_iter().find(|file| file.is_file()).unwrap_or_default())
}

pub fn brought(profile: &Path) {
    if let Err(error) = std::fs::write(profile.join(BROUGHT), "") { crate::log_line(&format!("assistant: {BROUGHT}: {error}")); }
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() { copy_folder(&entry.path(), &target)?; } else { std::fs::copy(entry.path(), &target)?; }
    }
    Ok(())
}

/// Baixa o que falta. Vale para a próxima vez que o assistente abrir: a página à vista não é trocada no meio.
pub async fn install() {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let Some(home) = home().filter(|home| wanted() && !super::launch::usable(&home.join(VERSION).join("electron"))) else { return };
    if RUNNING.swap(true, Ordering::SeqCst) { return; }
    match download(&home).await {
        Ok(()) => crate::log_line(&format!("assistant: fluid browser {VERSION} installed")),
        Err(error) => crate::log_line(&format!("assistant: fluid browser {VERSION} not installed: {error}")),
    }
    RUNNING.store(false, Ordering::SeqCst);
}

async fn download(home: &Path) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|error| format!("{}: {error}", home.display()))?;
    // Sobra de um download que o app não chegou a terminar.
    for left in std::fs::read_dir(home).map_err(|error| error.to_string())?.flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(STAGING)) {
        let _ = std::fs::remove_dir_all(left.path());
    }
    // Na mesma pasta do destino: a troca final é um rename, que não deixa pasta pela metade.
    let staging = tempfile::Builder::new().prefix(STAGING).tempdir_in(home).map_err(|error| error.to_string())?;
    let zip = staging.path().join("electron.zip");
    let url = format!("https://github.com/electron/electron/releases/download/v{VERSION}/electron-v{VERSION}-linux-x64.zip");
    fetch(&url, &zip).await?;
    let (home, unpacked) = (home.to_owned(), staging.path().join("app"));
    tokio::task::spawn_blocking(move || {
        let _staging = staging;
        let failed = |error: std::io::Error| error.to_string();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip).map_err(failed)?).map_err(|error| error.to_string())?;
        archive.extract(&unpacked).map_err(|error| error.to_string())?;
        for old in std::fs::read_dir(&home).map_err(failed)?.flatten().filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')) {
            std::fs::remove_dir_all(old.path()).map_err(failed)?;
        }
        std::fs::rename(&unpacked, home.join(VERSION)).map_err(failed)
    }).await.map_err(|error| error.to_string())?
}

/// Grava direto no disco, conferindo a soma: são mais de cem megabytes.
async fn fetch(url: &str, to: &Path) -> Result<(), String> {
    use std::io::Write as _;
    let client = reqwest::Client::builder().https_only(true).connect_timeout(std::time::Duration::from_secs(15)).read_timeout(std::time::Duration::from_secs(60))
        .build().map_err(|error| error.to_string())?;
    let mut response = client.get(url).send().await.and_then(reqwest::Response::error_for_status).map_err(|error| error.without_url().to_string())?;
    let (mut file, mut sum) = (std::fs::File::create(to).map_err(|error| error.to_string())?, ring::digest::Context::new(&ring::digest::SHA256));
    while let Some(chunk) = response.chunk().await.map_err(|error| error.without_url().to_string())? {
        sum.update(&chunk);
        file.write_all(&chunk).map_err(|error| error.to_string())?;
    }
    let got = sum.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    if got == SHA256 { Ok(()) } else { Err(format!("sha256 {got}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_page_kept_comes_once_and_cookies_wait_for_the_process() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("chromium"), dir.path().join("fluid"));
        std::fs::create_dir_all(old.join("Default/Local Storage/leveldb")).unwrap();
        std::fs::write(old.join("Default/Local Storage/leveldb/000003.log"), "chave").unwrap();
        std::fs::write(old.join("Default/Cookies"), "banco").unwrap();
        assert_eq!(seed(&new, &old), Some(old.join("Default/Cookies")));
        assert_eq!(std::fs::read(new.join("Default/Local Storage/leveldb/000003.log")).unwrap(), b"chave");
        // O que a página gravou no novo não é trocado pelo velho, mesmo antes de os cookies chegarem.
        std::fs::write(new.join("Default/Local Storage/leveldb/000003.log"), "nova").unwrap();
        assert!(seed(&new, &old).is_some());
        assert_eq!(std::fs::read(new.join("Default/Local Storage/leveldb/000003.log")).unwrap(), b"nova");
        brought(&new);
        assert_eq!(seed(&new, &old), None);
    }

    #[test]
    fn the_app_folder_follows_the_app_and_not_the_download() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("resources/app")).unwrap();
        std::fs::write(dir.path().join("resources/app/main.cjs"), "velho").unwrap();
        write_app(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("resources/app/main.cjs")).unwrap(), MAIN);
    }

    #[test]
    fn it_never_gets_the_flags_that_break_it() {
        let args = args(Path::new("/p"), "1.25");
        assert!(args.contains(&"--hangar-profile=/p".to_owned()) && args.contains(&"--hangar-scale=1.25".to_owned()));
        // Os dois são do Chromium: com eles o processo não lê o pipe do app.
        assert!(!args.iter().any(|arg| arg == "--headless" || arg == "--remote-debugging-pipe"));
    }
}
