//! Prova manual: os caminhos são informados explicitamente e as fontes não são alteradas.
use std::{fs, path::PathBuf};

use hangar_codex_instructions::{render, toml};

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    let config = PathBuf::from(args.next().ok_or("Informe o caminho do config.toml")?);
    let source = PathBuf::from(args.next().ok_or("Informe o caminho das instruções")?);
    if args.next().is_some() {
        return Err("Uso: read_inputs <config.toml> <instruções.md>");
    }
    let config = toml::read_typed(&config).map_err(|_| "A configuração não pôde ser lida")?;
    if !config.value.is_object() {
        return Err("A configuração deve ser um objeto");
    }
    let raw = fs::read_to_string(&source).map_err(|_| "As instruções não puderam ser lidas")?;
    let composed = render(&source, |_, _| None, |path| Ok(fs::canonicalize(path)?))
        .map_err(|_| "As instruções não puderam ser compostas")?;
    if composed != raw.replace("\r\n", "\n").replace('\r', "\n").as_bytes() {
        return Err("A composição alterou o conteúdo da fonte");
    }
    println!("Configuração tipada e instruções reais lidas sem alterar as fontes.");
    Ok(())
}
