//! Temas do usuário na pasta do app nativo (`<config>/hangar-native/themes/<id>/theme.json` e `fonts/`) e o pedido
//! de aplicar que o servidor deixa para o app aberto (`themes/apply-request.json`), lido no laço que já relê a Aparência.
use crate::model::ThemeFile;
use crate::package::Package;
use crate::validate::{self, Report};
use std::path::{Path, PathBuf};

const REQUEST: &str = "apply-request.json";

/// Pasta das configurações do app nativo. No Windows não há `HOME`: o `APPDATA`.
pub fn native_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }?;
    Some(base.join("hangar-native"))
}

pub fn themes_dir() -> Option<PathBuf> { Some(native_dir()?.join("themes")) }

#[derive(Clone, Debug)]
pub struct Installed { pub theme: ThemeFile, pub dir: PathBuf }

impl Installed {
    pub fn font_path(&self, file: &str) -> PathBuf { self.dir.join(file) }
}

/// Temas da pasta; pasta torta não esconde as outras e volta como motivo.
pub fn list(root: &Path) -> (Vec<Installed>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(root) else { return (found, problems) };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { continue };
        if !dir.is_dir() || !validate::valid_id(name) { continue; }
        match load(&dir) {
            Ok(theme) if theme.id == name => found.push(Installed { theme, dir }),
            Ok(theme) => problems.push(format!("{name}: o id do arquivo é \"{}\"", theme.id)),
            Err(reason) => problems.push(format!("{name}: {reason}")),
        }
    }
    found.sort_by_key(|installed| installed.theme.name.to_lowercase());
    (found, problems)
}

fn load(dir: &Path) -> Result<ThemeFile, String> {
    let bytes = std::fs::read(dir.join("theme.json")).map_err(|e| e.to_string())?;
    crate::package::parse_theme(&bytes)
}

/// Instala ou troca o tema do usuário. Recusa id de tema embutido e tema com erro; devolve os avisos.
pub fn install(root: &Path, package: &Package) -> Result<Report, Report> {
    let theme = &package.theme;
    let mut report = validate::validate(theme, &package.font_paths());
    if crate::builtin::get(&theme.id).is_some() {
        report.errors.push(format!("id \"{}\" é de um tema embutido: escolha outro", theme.id));
    }
    if !report.ok() { return Err(report); }
    let fail = |e: std::io::Error| Report { errors: vec![format!("não gravou o tema: {e}")], warnings: Vec::new() };
    std::fs::create_dir_all(root).map_err(fail)?;
    // Pasta nova ao lado e troca no fim: falha no meio não deixa tema pela metade.
    let staging = root.join(format!(".{}-{}", theme.id, std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(staging.join("fonts")).map_err(fail)?;
    let json = serde_json::to_vec_pretty(theme).map_err(|e| fail(std::io::Error::other(e)))?;
    std::fs::write(staging.join("theme.json"), json).map_err(fail)?;
    for (path, data) in &package.fonts { std::fs::write(staging.join(path), data).map_err(fail)?; }
    let target = root.join(&theme.id);
    let old = root.join(format!(".{}-old-{}", theme.id, std::process::id()));
    if target.exists() { std::fs::rename(&target, &old).map_err(fail)?; }
    if let Err(e) = std::fs::rename(&staging, &target) {
        let _ = std::fs::rename(&old, &target);
        return Err(fail(e));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(report)
}

/// Pacote de um tema instalado, com as fontes dele.
pub fn package(root: &Path, id: &str) -> Result<Package, String> {
    if !validate::valid_id(id) { return Err(format!("id inválido: {id}")); }
    let dir = root.join(id);
    let theme = load(&dir)?;
    let mut fonts = Vec::new();
    for path in &theme.fonts.files {
        if !validate::valid_font_path(path) { return Err(format!("{path}: nome de fonte inválido")); }
        fonts.push((path.clone(), std::fs::read(dir.join(path)).map_err(|e| format!("{path}: {e}"))?));
    }
    Ok(Package { theme, fonts })
}

pub fn remove(root: &Path, id: &str) -> Result<(), String> {
    if !validate::valid_id(id) || crate::builtin::get(id).is_some() { return Err(format!("tema {id} não é do usuário")); }
    let dir = root.join(id);
    if !dir.join("theme.json").is_file() { return Err(format!("tema {id} não está instalado")); }
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}

/// Pede ao app aberto que aplique o tema; o app confere o id e lê o pedido uma vez.
pub fn request_apply(root: &Path, id: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let path = root.join(REQUEST);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::json!({ "id": id }).to_string())?;
    std::fs::rename(tmp, path)
}

/// O pedido de aplicar pendente, apagado na leitura. Pedido ilegível também sai, para não repetir o erro.
pub fn take_apply_request(root: &Path) -> Option<String> {
    let path = root.join(REQUEST);
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("id")?.as_str().filter(|id| validate::valid_id(id)).map(str::to_owned)
}

/// O tema em uso gravado na Aparência do app: `theme_id`, ou a paleta de antes dos temas (Clássico ou Neutro).
/// `None` quando o arquivo não existe ou não lê.
pub fn active_id() -> Option<String> {
    let bytes = std::fs::read(native_dir()?.join("appearance.json")).ok()?;
    active_in(&serde_json::from_slice(&bytes).ok()?)
}

pub(crate) fn active_in(appearance: &serde_json::Value) -> Option<String> {
    let id = appearance.get("theme_id").or_else(|| appearance.get("palette")).and_then(|v| v.as_str()).unwrap_or(crate::builtin::CLASSIC);
    Some(id.to_owned())
}
