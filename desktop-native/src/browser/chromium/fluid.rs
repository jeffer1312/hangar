//! O navegador que mostra o assistente próprio sem engasgo: um Electron que entrega cada quadro como textura da placa de
//! vídeo. O app o baixa só para quem tem um assistente próprio ligado; sem ele, ou se ele falhar, segue o Chromium de sempre.
use std::{
    env,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

const VERSION: &str = "45.8.3";
const SHA256: &str = "274b637d90afc70e027efac2423161769b4ccc953c3af248d0287af6e6fe5d4c";
const MAIN: &str = include_str!("../../../assistant-browser/main.cjs");
const PACKAGE: &str = r#"{"name":"hangar-assistant","main":"main.cjs"}"#;
const STAGING: &str = ".downloading";
pub const PROFILE: &str = "assistant-browser";
/// No perfil: quantas vezes já se tentou trazer os logins do Chromium. No limite, não se pergunta mais.
const LOGINS: &str = ".chromium-logins";
const TRIES: u32 = 3;

/// Falhou nesta execução do app: até reabrir, o assistente fica no Chromium.
static FAILED: AtomicBool = AtomicBool::new(false);

fn home() -> Option<PathBuf> { Some(PathBuf::from(env::var_os("HOME")?).join(".hangar/native/assistant-browser")) }

/// Quem aponta o próprio Chromium quer ele também aqui.
fn wanted() -> bool { cfg!(target_arch = "x86_64") && env::var_os("HANGAR_CHROMIUM").is_none() && !failed() && super::texture::supported() }

pub fn failed() -> bool { FAILED.load(Ordering::SeqCst) }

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

/// Deixa de usá-lo nesta execução: o próximo pedido do assistente abre o Chromium.
pub fn give_up(why: &str) {
    if !FAILED.swap(true, Ordering::SeqCst) { crate::log_line(&format!("assistant: fluid browser dropped, back to Chromium: {why}")); }
}

pub fn args(profile: &Path, scale: &str) -> Vec<String> {
    let display = if env::var_os("WAYLAND_DISPLAY").is_some() { "wayland" } else { "x11" };
    vec![format!("--ozone-platform={display}"), format!("--hangar-profile={}", profile.display()), format!("--hangar-scale={scale}")]
}

/// O perfil dele e o que o assistente tinha no Chromium.
fn profiles() -> Option<(PathBuf, PathBuf)> {
    let dir = crate::appearance::dir()?;
    Some((dir.join(PROFILE), dir.join(super::pipe::Kind::Assistant.folder())))
}

/// Antes de ele subir, fora da thread da interface: o que a página guardou no Chromium vem junto na primeira vez.
pub fn prepare() {
    // Aba e faixa podem abrir juntas: a segunda espera a cópia da primeira.
    static COPYING: Mutex<()> = Mutex::new(());
    let _copying = COPYING.lock().unwrap_or_else(PoisonError::into_inner);
    if find().is_some() && let Some((profile, chromium)) = profiles() { seed(&profile, &chromium); }
}

fn seed(profile: &Path, chromium: &Path) {
    for name in ["Local Storage", "IndexedDB"] {
        let (from, to, part) = (chromium.join("Default").join(name), profile.join(name), profile.join(format!("{name}.part")));
        if !from.is_dir() || to.exists() { continue; }
        let _ = std::fs::remove_dir_all(&part);
        if let Err(error) = copy_folder(&from, &part).and_then(|()| std::fs::rename(&part, &to)) {
            crate::log_line(&format!("assistant: {name} not brought from Chromium: {error}"));
            let _ = std::fs::remove_dir_all(&part);
        }
    }
}

/// O banco de cookies do Chromium que falta trazer (`carry::bring`), com o processo já de pé: o Electron não lê os que o Chromium cifrou.
pub fn pending_logins() -> Option<PathBuf> {
    // Uma tentativa por execução: com o chaveiro trancado, aba e faixa gastariam juntas as que restam.
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ASKED.swap(true, Ordering::SeqCst) { return None; }
    profiles().and_then(|(profile, chromium)| pending(&profile, &chromium))
}

fn pending(profile: &Path, chromium: &Path) -> Option<PathBuf> {
    if tries(profile) >= TRIES { return None; }
    super::carry::cookies_file(&chromium.join("Default"))
}

fn tries(profile: &Path) -> u32 { std::fs::read_to_string(profile.join(LOGINS)).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0) }

pub fn brought(done: bool) { if let Some((profile, _)) = profiles() { count(&profile, done); } }

fn count(profile: &Path, done: bool) {
    let tries = if done { TRIES } else { tries(profile) + 1 };
    if let Err(error) = std::fs::write(profile.join(LOGINS), tries.to_string()) { crate::log_line(&format!("assistant: {LOGINS}: {error}")); }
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
    // Outro Hangar com a mesma pasta pessoal divide esta instalação.
    let lock = std::fs::File::create(home.join(".lock")).map_err(|error| error.to_string())?;
    lock.try_lock().map_err(|error| format!("another Hangar is installing it: {error}"))?;
    if super::launch::usable(&home.join(VERSION).join("electron")) { return Ok(()); }
    // Na mesma pasta do destino: a troca final é um rename, que não deixa pasta pela metade.
    let staging = home.join(STAGING);
    let clean = |folder: PathBuf| async move {
        tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&folder) { Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()), _ => Ok(()) })
            .await.map_err(|error| error.to_string())?
    };
    // Sobra de um download que o app não chegou a terminar.
    clean(staging.clone()).await?;
    let done = unpack(home, &staging).await;
    let cleaned = clean(staging).await;
    done.and(cleaned)
}

async fn unpack(home: &Path, staging: &Path) -> Result<(), String> {
    std::fs::create_dir_all(staging).map_err(|error| format!("{}: {error}", staging.display()))?;
    let zip = staging.join("electron.zip");
    fetch(&format!("https://github.com/electron/electron/releases/download/v{VERSION}/electron-v{VERSION}-linux-x64.zip"), &zip).await?;
    let (home, unpacked) = (home.to_owned(), staging.join("app"));
    tokio::task::spawn_blocking(move || {
        let failed = |error: std::io::Error| error.to_string();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip).map_err(failed)?).map_err(|error| error.to_string())?;
        archive.extract(&unpacked).map_err(|error| error.to_string())?;
        for old in std::fs::read_dir(&home).map_err(failed)? {
            let old = old.map_err(failed)?;
            if !old.file_name().to_string_lossy().starts_with('.') { std::fs::remove_dir_all(old.path()).map_err(failed)?; }
        }
        std::fs::rename(&unpacked, home.join(VERSION)).map_err(failed)
    }).await.map_err(|error| error.to_string())?
}

/// Grava direto no disco, conferindo a soma: o pacote não precisa caber na memória.
async fn fetch(url: &str, to: &Path) -> Result<(), String> {
    let client = reqwest::Client::builder().https_only(true).connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(60))
        .build().map_err(crate::update::cause)?;
    let mut response = client.get(url).send().await.and_then(reqwest::Response::error_for_status).map_err(crate::update::cause)?;
    let disk = |error: crate::api::download::DownloadError| format!("{error:?}");
    let (mut file, mut sum) = (crate::api::download::PartWriter::create(to.to_owned()).await.map_err(disk)?, ring::digest::Context::new(&ring::digest::SHA256));
    while let Some(chunk) = response.chunk().await.map_err(crate::update::cause)? {
        sum.update(&chunk);
        file.write(&chunk).await.map_err(disk)?;
    }
    let got = sum.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    if got != SHA256 { return Err(format!("sha256 {got}")); }
    file.finish().await.map(|_| ()).map_err(disk)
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
        seed(&new, &old);
        assert_eq!(std::fs::read(new.join("Local Storage/leveldb/000003.log")).unwrap(), b"chave");
        // O que a página gravou no novo não é trocado pelo velho.
        std::fs::write(new.join("Local Storage/leveldb/000003.log"), "nova").unwrap();
        seed(&new, &old);
        assert_eq!(std::fs::read(new.join("Local Storage/leveldb/000003.log")).unwrap(), b"nova");
        // Chaveiro trancado: tenta de novo nas próximas aberturas, até o limite. Trazidos, não pergunta mais.
        for _ in 0..TRIES {
            assert_eq!(pending(&new, &old), Some(old.join("Default/Cookies")));
            count(&new, false);
        }
        assert_eq!(pending(&new, &old), None);
        std::fs::remove_file(new.join(LOGINS)).unwrap();
        count(&new, true);
        assert_eq!(pending(&new, &old), None);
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
