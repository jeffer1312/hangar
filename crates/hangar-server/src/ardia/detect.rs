//! Detecção do navegador Ardia, da CLI `ardia` e da skill dos agentes nesta máquina.
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallState {
    Absent,
    External { path: PathBuf, version: Option<String> },
    Managed { path: PathBuf, version: Option<String> },
}

impl InstallState {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::External { .. } => "external",
            Self::Managed { .. } => "managed",
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Absent => None,
            Self::External { version, .. } | Self::Managed { version, .. } => version.as_deref(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Absent => None,
            Self::External { path, .. } | Self::Managed { path, .. } => Some(path.as_path()),
        }
    }

    pub fn installed(&self) -> bool {
        !matches!(self, Self::Absent)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    pub state: InstallState,
    pub cli_path: Option<PathBuf>,
    pub skill_installed: bool,
    pub bundled_cli_dir: Option<PathBuf>,
    pub platform_supported: bool,
}

pub fn detect(home: &Path, hangar_dir: &Path) -> Detection {
    detect_with_path(home, hangar_dir, std::env::var_os("PATH").as_deref())
}

pub fn detect_with_path(home: &Path, hangar_dir: &Path, path_env: Option<&OsStr>) -> Detection {
    let state = detect_browser(home, hangar_dir);
    let bundled_cli_dir = state.path().and_then(find_bundled_cli_dir);
    let cli_path = find_cli(home, path_env);
    let skill_installed = has_skill(home);
    Detection {
        state,
        cli_path,
        skill_installed,
        bundled_cli_dir,
        platform_supported: platform_supported(),
    }
}

/// Plataformas com instalação completa em um clique (navegador + CLI `ardia`).
pub fn platform_supported() -> bool {
    matches!(
        (std::env::consts::OS, std::env::consts::ARCH),
        ("linux", "x86_64" | "aarch64") | ("macos", "aarch64" | "x86_64")
    )
}

/// Pasta raiz onde o Hangar guarda a instalação gerenciada do Ardia (`~/.hangar/ardia`).
pub fn managed_root(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("ardia")
}

/// Localiza o navegador Ardia instalado pelo Hangar ou pelo sistema/usuário.
pub fn detect_browser(home: &Path, hangar_dir: &Path) -> InstallState {
    #[cfg(target_os = "linux")]
    {
        detect_browser_linux(
            home,
            hangar_dir,
            &[Path::new("/usr/lib/ardia/ardia"), Path::new("/opt/ardia/ardia")],
        )
    }
    #[cfg(target_os = "macos")]
    {
        detect_browser_macos(home, hangar_dir, &[Path::new("/Applications/Ardia.app")])
    }
    #[cfg(target_os = "windows")]
    {
        detect_browser_windows(home, hangar_dir)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (home, hangar_dir);
        InstallState::Absent
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn detect_browser_linux(home: &Path, hangar_dir: &Path, system_candidates: &[&Path]) -> InstallState {
    let managed = managed_root(hangar_dir).join("current").join("ardia");
    if is_executable(&managed) {
        let version = read_version_sibling(&managed);
        return InstallState::Managed { path: managed, version };
    }
    let user_candidates = [
        home.join(".local/lib/ardia/ardia"),
        home.join(".local/share/ardia/ardia"),
    ];
    for path in system_candidates.iter().copied().chain(user_candidates.iter().map(PathBuf::as_path)) {
        if is_executable(path) {
            let version = read_version_sibling(path);
            return InstallState::External { path: path.to_path_buf(), version };
        }
    }
    InstallState::Absent
}

#[cfg(target_os = "macos")]
fn detect_browser_macos(home: &Path, hangar_dir: &Path, system_candidates: &[&Path]) -> InstallState {
    let managed = managed_root(hangar_dir).join("Ardia.app");
    if managed.join("Contents/MacOS/Ardia").is_file() {
        return InstallState::Managed { version: read_macos_version(&managed), path: managed };
    }
    let user_app = home.join("Applications/Ardia.app");
    if user_app.join("Contents/MacOS/Ardia").is_file() {
        let version = read_macos_version(&user_app);
        // Marca fora do .app para preservar a assinatura de código/notarização do bundle.
        if managed_root(hangar_dir).join("macos-managed").is_file() {
            return InstallState::Managed { path: user_app, version };
        }
        return InstallState::External { path: user_app, version };
    }
    for app in system_candidates {
        if app.join("Contents/MacOS/Ardia").is_file() {
            return InstallState::External { path: app.to_path_buf(), version: read_macos_version(app) };
        }
    }
    InstallState::Absent
}

#[cfg(target_os = "macos")]
fn read_macos_version(app: &Path) -> Option<String> {
    let plist = fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let key = "<key>CFBundleShortVersionString</key>";
    let rest = plist.split_once(key)?.1;
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")?;
    let ver = rest[start..start + end].trim();
    (!ver.is_empty()).then(|| ver.to_owned())
}

#[cfg(target_os = "windows")]
fn detect_browser_windows(home: &Path, _hangar_dir: &Path) -> InstallState {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Local"));
    for candidate in [
        local_app_data.join("Programs").join("Ardia").join("Ardia.exe"),
        local_app_data.join("Ardia").join("Application").join("Ardia.exe"),
        local_app_data.join("Ardia").join("Application").join("ardia.exe"),
    ] {
        if candidate.is_file() {
            let version = read_version_sibling(&candidate);
            return InstallState::External { path: candidate, version };
        }
    }
    InstallState::Absent
}

fn read_version_sibling(bin: &Path) -> Option<String> {
    let dir = bin.parent()?;
    for name in ["VERSION", "version"] {
        if let Ok(raw) = fs::read_to_string(dir.join(name)) {
            let trimmed = raw.trim().trim_start_matches('v');
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// Pasta `cli/` empacotada dentro do pacote oficial do Ardia (contém `ardia-cli-install.sh` + tarball).
pub fn find_bundled_cli_dir(browser_path: &Path) -> Option<PathBuf> {
    let dir = if browser_path.is_dir() {
        browser_path.join("Contents/Resources/cli")
    } else {
        browser_path.parent()?.join("cli")
    };
    dir.join("ardia-cli-install.sh").is_file().then_some(dir)
}

/// Localiza a CLI `ardia` (automação `ardia browse`), sem confundir com `/usr/bin/ardia` que é o lançador do app.
pub fn find_cli(home: &Path, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "ardia.exe" } else { "ardia" };
    let direct = [
        home.join(".local/bin").join(bin_name),
        home.join(".local/share/ardia/cli/current/bin").join(bin_name),
        home.join("Library/Application Support/Ardia/CLI/current/bin").join(bin_name),
    ];
    for candidate in direct {
        if is_executable(&candidate) && !is_browser_launcher(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            let candidate = dir.join(bin_name);
            if is_executable(&candidate) && !is_browser_launcher(&candidate) {
                return Some(candidate);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(found) = hangar_core::process::resolve_program(bin_name, std::iter::empty::<(&String, &String)>())
            && is_executable(&found) && !is_browser_launcher(&found)
        {
            return Some(found);
        }
    }
    None
}

/// O pacote Linux do Ardia instala `/usr/bin/ardia` como um shell script de ~58 bytes chamando `ardia-launch`.
/// Esse script abre a janela do navegador e NÃO é a CLI `ardia browse`.
fn is_browser_launcher(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if meta.len() > 2048 {
        return false;
    }
    let Ok(bytes) = fs::read(path) else { return false };
    let text = String::from_utf8_lossy(&bytes);
    text.contains("ardia-launch") || text.contains("/usr/lib/ardia/ardia")
}

pub fn has_skill(home: &Path) -> bool {
    let agy = hangar_antigravity::Account::default();
    [
        home.join(".claude/skills/ardia/SKILL.md"),
        home.join(".agents/skills/ardia/SKILL.md"),
        agy.data_dir(home).join("skills/ardia/SKILL.md"),
    ]
    .iter()
    .any(|p| p.is_file())
}

/// Garante que o Antigravity também enxergue a skill `ardia` instalada pelo CLI do Ardia em `~/.claude/skills/ardia`,
/// sem jamais sobrescrever uma pasta real criada pela pessoa.
pub fn sync_agent_skills(home: &Path) {
    let source = home.join(".claude/skills/ardia");
    if !source.join("SKILL.md").is_file() {
        return;
    }
    let agy = hangar_antigravity::Account::default();
    let agy_root = agy.data_dir(home);
    if !agy_root.is_dir() {
        return;
    }
    let target = agy_root.join("skills/ardia");
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if fs::read_link(&target).is_ok_and(|link| link == source) {
                return;
            }
            // Só refaz link quebrado; link da pessoa para outra pasta fica intacto.
            if target.try_exists().unwrap_or(true) {
                return;
            }
            #[cfg(windows)]
            let removed = if meta.is_dir() { fs::remove_dir(&target) } else { fs::remove_file(&target) };
            #[cfg(not(windows))]
            let removed = fs::remove_file(&target);
            if let Err(error) = removed {
                tracing::warn!(%error, path = %target.display(), "ardia: não consegui remover link quebrado da skill");
                return;
            }
        }
        Ok(_) => return,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(%error, path = %target.display(), "ardia: erro ao inspecionar pasta de skill do Antigravity");
            return;
        }
    }
    if let Some(parent) = target.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            tracing::warn!(%error, path = %parent.display(), "ardia: não consegui criar pasta de skills do Antigravity");
            return;
        }
    }
    #[cfg(unix)]
    if let Err(error) = std::os::unix::fs::symlink(&source, &target) {
        tracing::warn!(%error, "ardia: não consegui ligar a skill para o Antigravity");
    }
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_dir(&source, &target) {
        tracing::warn!(%error, "ardia: não consegui ligar a skill para o Antigravity");
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_exec(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn distinguishes_system_browser_launcher_from_ardia_cli() {
        let dir = tempfile::tempdir().unwrap();
        let bin_name = if cfg!(windows) { "ardia.exe" } else { "ardia" };
        let usr_bin = dir.path().join("usr-bin");
        make_exec(&usr_bin.join(bin_name), "#!/usr/bin/env sh\nexec \"/usr/lib/ardia/ardia-launch\" \"$@\"\n");
        assert_eq!(find_cli(dir.path(), Some(usr_bin.as_os_str())), None, "o launcher do app não é a CLI");

        let cli = dir.path().join(".local/bin").join(bin_name);
        make_exec(&cli, "#!/bin/sh\necho ardia-cli\n");
        assert_eq!(find_cli(dir.path(), Some(usr_bin.as_os_str())), Some(cli));
    }

    #[test]
    fn detects_managed_then_external_linux_browser_and_version() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let hangar = home.join(".hangar");
        let sys = dir.path().join("sys/ardia/ardia");

        assert_eq!(detect_browser_linux(&home, &hangar, &[&sys]), InstallState::Absent);

        make_exec(&sys, "#!/bin/sh\n");
        fs::write(sys.parent().unwrap().join("VERSION"), "0.2.52\n").unwrap();
        assert_eq!(
            detect_browser_linux(&home, &hangar, &[&sys]),
            InstallState::External { path: sys.clone(), version: Some("0.2.52".into()) }
        );

        let managed = hangar.join("ardia/current/ardia");
        make_exec(&managed, "#!/bin/sh\n");
        fs::write(managed.parent().unwrap().join("VERSION"), "0.2.53\n").unwrap();
        assert_eq!(
            detect_browser_linux(&home, &hangar, &[&sys]),
            InstallState::Managed { path: managed, version: Some("0.2.53".into()) }
        );
    }

    #[test]
    fn sync_agent_skills_links_to_antigravity_without_overwriting_user_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::create_dir_all(home.join(".claude/skills/ardia")).unwrap();
        fs::write(home.join(".claude/skills/ardia/SKILL.md"), "# Ardia\n").unwrap();
        fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();

        sync_agent_skills(home);
        let agy_skill = home.join(".gemini/antigravity-cli/skills/ardia");
        // No Windows sem Developer Mode, `symlink_dir` falha com permissão e o código só loga.
        #[cfg(windows)]
        if !agy_skill.exists() {
            return;
        }
        assert!(agy_skill.join("SKILL.md").is_file());

        // Se a pessoa tiver uma pasta própria, nunca sobrescreve.
        #[cfg(windows)]
        fs::remove_dir(&agy_skill).unwrap();
        #[cfg(not(windows))]
        fs::remove_file(&agy_skill).unwrap();
        fs::create_dir_all(&agy_skill).unwrap();
        fs::write(agy_skill.join("SKILL.md"), "# Minha skill\n").unwrap();
        sync_agent_skills(home);
        assert_eq!(fs::read_to_string(agy_skill.join("SKILL.md")).unwrap(), "# Minha skill\n");
    }
}
