//! Temas do usuário na pasta do app nativo (`<config>/hangar-native/themes/<id>/theme.json` e `fonts/`) e o pedido
//! de aplicar que o servidor deixa para o app aberto (`themes/apply-request.json`), lido no laço que já relê a Aparência.
use crate::model::ThemeFile;
use crate::package::Package;
use crate::validate::{self, Report};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const REQUEST: &str = "apply-request.json";

/// Sufixo único por operação no processo: evita colisões de staging/tmp entre requisições concorrentes.
fn unique_tag() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed))
}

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
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return (found, problems),
        Err(e) => {
            problems.push(format!("{}: {e}", root.display()));
            return (found, problems);
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                problems.push(format!("{}: {e}", root.display()));
                continue;
            }
        };
        let dir = entry.path();
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { continue };
        // Pasta com id de embutido é uma cópia antiga de um tema que virou oficial: o embutido vale no lugar dela.
        if !dir.is_dir() || !validate::valid_id(name) || crate::builtin::get(name).is_some() { continue; }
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
    let theme = crate::package::parse_theme(&bytes)?;
    let present: Vec<&str> = theme.fonts.files.iter()
        .filter(|path| validate::valid_font_path(path) && dir.join(path).is_file())
        .map(String::as_str)
        .collect();
    let report = validate::validate(&theme, &present);
    if !report.ok() { return Err(report.errors.join("; ")); }
    Ok(theme)
}

/// Instala ou troca o tema do usuário. Recusa id de tema embutido e tema com erro; devolve os avisos.
pub fn install(root: &Path, package: &Package) -> Result<Report, Report> {
    let theme = &package.theme;
    let mut report = validate::validate(theme, &package.font_paths());
    if crate::builtin::get(&theme.id).is_some() {
        report.errors.push(format!("id \"{}\" é de um tema embutido: escolha outro", theme.id));
    }
    for (path, _) in &package.fonts {
        if !validate::valid_font_path(path) {
            report.errors.push(format!("fonts: \"{path}\" precisa ser fonts/<nome>.ttf ou .otf"));
        }
    }
    if !report.ok() { return Err(report); }
    let fail = |e: std::io::Error| Report { errors: vec![format!("não gravou o tema: {e}")], warnings: Vec::new() };
    std::fs::create_dir_all(root).map_err(fail)?;
    // Pasta nova ao lado e troca no fim: falha no meio não deixa tema pela metade.
    let tag = unique_tag();
    let staging = root.join(format!(".{}-{tag}", theme.id));
    let write_staging = || -> std::io::Result<()> {
        std::fs::create_dir_all(staging.join("fonts"))?;
        let json = serde_json::to_vec_pretty(theme).map_err(std::io::Error::other)?;
        std::fs::write(staging.join("theme.json"), json)?;
        for (path, data) in &package.fonts { std::fs::write(staging.join(path), data)?; }
        Ok(())
    };
    if let Err(e) = write_staging() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(fail(e));
    }
    let target = root.join(&theme.id);
    let old = root.join(format!(".{}-old-{tag}", theme.id));
    let moved_old = if target.exists() {
        if let Err(e) = std::fs::rename(&target, &old) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(fail(e));
        }
        true
    } else { false };
    if let Err(e) = std::fs::rename(&staging, &target) {
        let _ = std::fs::remove_dir_all(&staging);
        let mut errors = vec![format!("não gravou o tema: {e}")];
        if moved_old && let Err(rb) = std::fs::rename(&old, &target) {
            errors.push(format!("não restaurou a versão anterior em {}: {rb}", old.display()));
        }
        return Err(Report { errors, warnings: Vec::new() });
    }
    if moved_old && let Err(e) = std::fs::remove_dir_all(&old) {
        report.warnings.push(format!("não removeu a versão anterior em {}: {e}", old.display()));
    }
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
    let tmp = root.join(format!("{REQUEST}.{}.tmp", unique_tag()));
    if let Err(e) = std::fs::write(&tmp, serde_json::json!({ "id": id }).to_string()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// O pedido de aplicar pendente, apagado na leitura. Pedido ilegível também sai, para não repetir o erro.
pub fn take_apply_request(root: &Path) -> Option<String> {
    let path = root.join(REQUEST);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("tema: não leu {}: {e}", path.display());
            return None;
        }
    };
    if let Err(e) = std::fs::remove_file(&path) && e.kind() != ErrorKind::NotFound {
        eprintln!("tema: não removeu {}: {e}", path.display());
        return None;
    }
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(e) => {
            eprintln!("tema: {} inválido: {e}", path.display());
            return None;
        }
    };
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
