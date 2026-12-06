//! Pacote do tema: um arquivo só (`.hangar-theme`), zip com `theme.json` na raiz e as fontes em `fonts/`. A
//! importação aceita também o `theme.json` puro, sem fontes.
use crate::model::ThemeFile;
use std::io::{Read, Write};

pub const EXTENSION: &str = "hangar-theme";
pub const MAX_THEME_JSON: u64 = 1024 * 1024;
pub const MAX_FONT: u64 = 8 * 1024 * 1024;
pub const MAX_PACKAGE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub theme: ThemeFile,
    /// Caminho no pacote (`fonts/x.ttf`) e bytes.
    pub fonts: Vec<(String, Vec<u8>)>,
}

impl Package {
    pub fn font_paths(&self) -> Vec<&str> { self.fonts.iter().map(|(path, _)| path.as_str()).collect() }
}

/// O `theme.json` lido, com a mensagem do serde dizendo a linha e o campo errado.
pub fn parse_theme(bytes: &[u8]) -> Result<ThemeFile, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("theme.json inválido: {e}"))
}

pub fn is_zip(bytes: &[u8]) -> bool { bytes.starts_with(b"PK\x03\x04") }

/// Começo de arquivo TrueType, OpenType, Apple TrueType ou coleção.
pub fn is_font(bytes: &[u8]) -> bool {
    bytes.len() > 12 && matches!(&bytes[..4], [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf")
}

/// Confere uma fonte do pacote já lida: caminho, tamanho, teto do pacote e formato.
fn check_font(name: &str, data: &[u8], total: &mut u64) -> Result<(), String> {
    if !crate::validate::valid_font_path(name) { return Err(format!("{name}: nome de fonte inválido (fonts/<nome>.ttf ou .otf)")); }
    if data.len() as u64 > MAX_FONT { return Err(format!("{name}: arquivo grande demais")); }
    *total = total.saturating_add(data.len() as u64);
    if *total > MAX_PACKAGE { return Err("pacote maior que 64 MB".into()); }
    if !is_font(data) { return Err(format!("{name}: não é uma fonte TrueType ou OpenType")); }
    Ok(())
}

/// Pacote montado do `theme.json` e das fontes que chegaram à parte (a tool `theme` do MCP), com as mesmas
/// conferências do zip.
pub fn from_parts(theme: ThemeFile, mut fonts: Vec<(String, Vec<u8>)>) -> Result<Package, String> {
    let mut total = 0u64;
    for (name, data) in &fonts { check_font(name, data, &mut total)?; }
    fonts.retain(|(path, _)| theme.fonts.files.contains(path));
    Ok(Package { theme, fonts })
}

/// Lê o arquivo do pacote sem passar do teto mais um byte: o maior que o teto é recusado pelo `read` sem ser
/// carregado por inteiro.
pub fn read_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path)?.take(MAX_PACKAGE + 1).read_to_end(&mut data)?;
    Ok(data)
}

/// Lê o pacote zip ou o JSON puro. Só confere a forma; o conteúdo é do `validate`.
pub fn read(bytes: &[u8]) -> Result<Package, String> {
    if bytes.len() as u64 > MAX_PACKAGE { return Err("pacote maior que 64 MB".into()); }
    if !is_zip(bytes) {
        if bytes.len() as u64 > MAX_THEME_JSON { return Err("theme.json maior que 1 MB".into()); }
        let theme = parse_theme(bytes)?;
        if !theme.fonts.files.is_empty() {
            return Err("o tema lista arquivos de fonte: importe o pacote .hangar-theme, que os leva junto".into());
        }
        return Ok(Package { theme, fonts: Vec::new() });
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("pacote ilegível: {e}"))?;
    if zip.len() > 64 { return Err("pacote com arquivos demais".into()); }
    let mut theme = None;
    let mut fonts = Vec::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| format!("pacote ilegível: {e}"))?;
        if entry.is_dir() { continue; }
        let name = entry.name().replace('\\', "/");
        let limit = if name == "theme.json" { MAX_THEME_JSON } else { MAX_FONT };
        if entry.size() > limit { return Err(format!("{name}: arquivo grande demais")); }
        if name == "theme.json" {
            let mut data = Vec::new();
            entry.by_ref().take(limit + 1).read_to_end(&mut data).map_err(|e| format!("theme.json: {e}"))?;
            if data.len() as u64 > limit { return Err("theme.json: arquivo grande demais".into()); }
            total = total.saturating_add(data.len() as u64);
            if total > MAX_PACKAGE { return Err("pacote maior que 64 MB descompactado".into()); }
            theme = Some(parse_theme(&data)?);
        } else if name.starts_with("fonts/") {
            if !crate::validate::valid_font_path(&name) { return Err(format!("{name}: nome de fonte inválido (fonts/<nome>.ttf ou .otf)")); }
            let mut data = Vec::new();
            entry.by_ref().take(limit + 1).read_to_end(&mut data).map_err(|e| format!("{name}: {e}"))?;
            check_font(&name, &data, &mut total)?;
            fonts.push((name, data));
        }
        // Outros arquivos (README, metadados do sistema) não entram nem bloqueiam.
    }
    let theme = theme.ok_or("pacote sem theme.json na raiz")?;
    // Só ficam as fontes que o tema usa.
    fonts.retain(|(path, _)| theme.fonts.files.contains(path));
    Ok(Package { theme, fonts })
}

/// Pacote zip pronto para gravar como `<id>.hangar-theme`.
pub fn write(package: &Package) -> Result<Vec<u8>, String> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let json = serde_json::to_vec_pretty(&package.theme).map_err(|e| e.to_string())?;
    out.start_file("theme.json", options).map_err(|e| e.to_string())?;
    out.write_all(&json).map_err(|e| e.to_string())?;
    for (path, data) in &package.fonts {
        out.start_file(path.as_str(), options).map_err(|e| e.to_string())?;
        out.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(out.finish().map_err(|e| e.to_string())?.into_inner())
}
