//! Detecção e abertura de editores externos instalados nesta máquina (VS Code e Zed).
//! A sondagem roda fora da thread da janela; só os editores encontrados entram nos menus.
use gpui_kit::{Img, SharedString, Styled, img, px};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorKind {
    VsCode,
    Zed,
}

impl EditorKind {
    pub(crate) fn asset_path(self) -> &'static str {
        match self {
            Self::VsCode => "editors/vscode.svg",
            Self::Zed => "editors/zed.svg",
        }
    }

    pub(crate) fn menu_label_key(self) -> &'static str {
        match self {
            Self::VsCode => "tree_open_vscode",
            Self::Zed => "tree_open_zed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExternalEditor {
    pub kind: EditorKind,
    pub program: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DetectedEditors {
    pub vscode: Option<ExternalEditor>,
    pub zed: Option<ExternalEditor>,
}

impl DetectedEditors {
    /// Lista dos editores encontrados na ordem de exibição do menu.
    pub(crate) fn available(&self) -> Vec<ExternalEditor> {
        self.vscode.iter().chain(self.zed.iter()).cloned().collect()
    }
}

/// Ícone colorido do editor, preservando as cores do SVG.
pub(crate) fn editor_icon(kind: EditorKind) -> Img {
    img(SharedString::from(kind.asset_path())).size(px(14.)).flex_shrink_0()
}

/// Procura VS Code e Zed instalados nesta máquina. Bloqueante: rode fora da thread da UI.
pub(crate) fn detect_installed() -> DetectedEditors {
    let path_env = std::env::var_os("PATH");
    let home = super::home_dir();
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let program_files = std::env::var_os("PROGRAMFILES").map(PathBuf::from);
    detect_with(
        path_env.as_deref(),
        home.as_deref(),
        local_app_data.as_deref(),
        program_files.as_deref(),
        is_executable,
    )
}

fn detect_with(
    path_env: Option<&OsStr>,
    home: Option<&Path>,
    local_app_data: Option<&Path>,
    program_files: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> DetectedEditors {
    let vscode = find_editor(
        EditorKind::VsCode,
        path_env,
        vscode_names(),
        &vscode_fallback_paths(home, local_app_data, program_files),
        &exists,
    );
    let zed = find_editor(
        EditorKind::Zed,
        path_env,
        zed_names(),
        &zed_fallback_paths(home, local_app_data),
        &exists,
    );
    DetectedEditors { vscode, zed }
}

fn find_editor(
    kind: EditorKind,
    path_env: Option<&OsStr>,
    names: &[&str],
    fallbacks: &[PathBuf],
    exists: &impl Fn(&Path) -> bool,
) -> Option<ExternalEditor> {
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            for name in names {
                let candidate = dir.join(name);
                if exists(&candidate) {
                    return Some(ExternalEditor { kind, program: candidate });
                }
            }
        }
    }
    for candidate in fallbacks {
        if exists(candidate) {
            return Some(ExternalEditor { kind, program: candidate.clone() });
        }
    }
    None
}

fn vscode_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["code.cmd", "code.exe"]
    } else {
        &["code"]
    }
}

fn zed_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["zed.exe", "zed.cmd"]
    } else if cfg!(target_os = "macos") {
        &["zed"]
    } else {
        // No Linux, o instalador oficial cria `zed` e o pacote do Arch instala `zeditor`.
        &["zed", "zeditor"]
    }
}

fn vscode_fallback_paths(
    home: Option<&Path>,
    local_app_data: Option<&Path>,
    program_files: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(windows) {
        if let Some(base) = local_app_data {
            paths.push(base.join("Programs").join("Microsoft VS Code").join("bin").join("code.cmd"));
            paths.push(base.join("Programs").join("Microsoft VS Code").join("Code.exe"));
        }
        if let Some(base) = program_files {
            paths.push(base.join("Microsoft VS Code").join("bin").join("code.cmd"));
            paths.push(base.join("Microsoft VS Code").join("Code.exe"));
        }
    } else if cfg!(target_os = "macos") {
        paths.push(PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"));
        if let Some(home) = home {
            paths.push(home.join("Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"));
        }
    } else {
        paths.push(PathBuf::from("/usr/bin/code"));
        paths.push(PathBuf::from("/usr/local/bin/code"));
        paths.push(PathBuf::from("/snap/bin/code"));
        paths.push(PathBuf::from("/var/lib/flatpak/exports/bin/com.visualstudio.code"));
        if let Some(home) = home {
            paths.push(home.join(".local/share/flatpak/exports/bin/com.visualstudio.code"));
        }
    }
    paths
}

fn zed_fallback_paths(home: Option<&Path>, local_app_data: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(windows) {
        if let Some(base) = local_app_data {
            paths.push(base.join("Programs").join("Zed").join("bin").join("zed.exe"));
            paths.push(base.join("Programs").join("Zed").join("Zed.exe"));
        }
    } else if cfg!(target_os = "macos") {
        paths.push(PathBuf::from("/Applications/Zed.app/Contents/MacOS/cli"));
        if let Some(home) = home {
            paths.push(home.join("Applications/Zed.app/Contents/MacOS/cli"));
        }
    } else {
        if let Some(home) = home {
            paths.push(home.join(".local/bin/zed"));
            paths.push(home.join(".local/share/flatpak/exports/bin/dev.zed.Zed"));
        }
        paths.push(PathBuf::from("/usr/bin/zed"));
        paths.push(PathBuf::from("/usr/bin/zeditor"));
        paths.push(PathBuf::from("/usr/local/bin/zed"));
        paths.push(PathBuf::from("/var/lib/flatpak/exports/bin/dev.zed.Zed"));
    }
    paths
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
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

impl ExternalEditor {
    /// Abre `target` (pasta ou arquivo) no editor em grupo próprio e colhendo o filho em thread separada.
    pub(crate) fn open(&self, target: &Path) -> Result<(), String> {
        let plain = crate::app::disk::plain_path(&target.to_string_lossy());
        let mut command = Command::new(&self.program);
        command.arg(plain);
        crate::app::disk::launch(&mut command)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::collections::HashSet;

    #[test]
    fn detects_vscode_and_zed_from_path_or_fallbacks() {
        let path = std::env::join_paths(["/opt/bin", "/usr/bin"]).unwrap();
        let home = Path::new("/home/tester");

        // Nenhum instalado -> lista vazia.
        let none = detect_with(Some(&path), Some(home), None, None, |_| false);
        assert!(none.available().is_empty());

        // Só VS Code no PATH.
        let mut present: HashSet<PathBuf> = [PathBuf::from("/usr/bin").join(vscode_names()[0])].into();
        let only_code = detect_with(Some(&path), Some(home), None, None, |p| present.contains(p));
        assert_eq!(only_code.vscode.as_ref().map(|e| e.kind), Some(EditorKind::VsCode));
        assert!(only_code.zed.is_none());

        // No Linux, `zeditor` no PATH também detecta Zed; nas demais plataformas, o primeiro nome do PATH.
        let zed_bin = *zed_names().last().unwrap();
        present.insert(PathBuf::from("/opt/bin").join(zed_bin));
        let both = detect_with(Some(&path), Some(home), None, None, |p| present.contains(p));
        assert_eq!(both.available().len(), 2);
        assert_eq!(both.zed.as_ref().map(|e| e.program.as_path()), Some(PathBuf::from("/opt/bin").join(zed_bin).as_path()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_falls_back_to_local_bin_and_flatpak_when_missing_from_path() {
        let home = Path::new("/home/tester");
        let present: HashSet<PathBuf> = [
            home.join(".local/bin/zed"),
            PathBuf::from("/var/lib/flatpak/exports/bin/com.visualstudio.code"),
        ].into();
        let found = detect_with(None, Some(home), None, None, |p| present.contains(p));
        assert_eq!(found.vscode.as_ref().map(|e| e.program.as_path()), Some(Path::new("/var/lib/flatpak/exports/bin/com.visualstudio.code")));
        assert_eq!(found.zed.as_ref().map(|e| e.program.as_path()), Some(home.join(".local/bin/zed").as_path()));
    }
}
