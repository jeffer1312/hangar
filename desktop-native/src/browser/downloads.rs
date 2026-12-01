//! Pasta Downloads e o nome com que um arquivo baixado pelo navegador da sessão entra nela. Os dois motores usam:
//! `downloads_dir` diz onde, `staging_dirs` dá a pasta de preparo, `clean_name` limpa o nome vindo da página e
//! `settle` leva o arquivo pronto a um nome livre (`reserve` + `move_into`).
use std::{
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

/// Teto do nome em bytes: sobra espaço para o ` (n)` e fica abaixo dos 255 de quase todo sistema de arquivos.
const MAX_NAME: usize = 200;
const MAX_TRIES: u32 = 10_000;

/// Onde o arquivo baixado e o diálogo de salvar vão: a pasta de downloads do sistema (`user-dirs.dirs` no Linux, a pasta
/// conhecida no Windows), ou a casa do usuário.
pub fn downloads_dir() -> PathBuf {
    // `home_dir` e não `HOME`: o Windows não define `HOME`, e o diálogo abria no %TEMP%.
    std::env::var_os("XDG_DOWNLOAD_DIR").map(PathBuf::from).filter(|p| p.is_dir())
        .or_else(|| dirs::download_dir().filter(|p| p.is_dir()))
        .or_else(|| std::env::home_dir().map(|home| home.join("Downloads")).filter(|p| p.is_dir()))
        .or_else(std::env::home_dir).unwrap_or_else(std::env::temp_dir)
}

/// Pasta oculta dentro da Downloads onde o arquivo fica enquanto baixa: mesma partição, concluir é um `rename`.
pub const STAGING: &str = ".hangar-baixando";

/// A pasta Downloads e a de preparo dentro dela. Na primeira chamada do processo a de preparo é esvaziada: o que sobrou
/// de uma execução anterior é download que não terminou (o app caiu no meio). Depois disso nunca, porque pode haver
/// download desta execução nela.
pub fn staging_dirs() -> io::Result<(PathBuf, PathBuf)> {
    static CLEANED: std::sync::Once = std::sync::Once::new();
    let dest = downloads_dir();
    let mut clean = false;
    CLEANED.call_once(|| clean = true);
    staging_in(dest, clean)
}

fn staging_in(dest: PathBuf, clean: bool) -> io::Result<(PathBuf, PathBuf)> {
    let staging = dest.join(STAGING);
    if clean { let _ = std::fs::remove_dir_all(&staging); }
    std::fs::create_dir_all(&staging)?;
    Ok((dest, staging))
}

/// Nome vindo da página pronto para ser gravado em qualquer sistema: só o último pedaço do caminho, sem caractere que o
/// Windows recusa, sem ponto ou espaço nas pontas (oculto, `..`, o Windows corta), sem nome reservado do Windows, até
/// 200 bytes mantendo a extensão; vazio vira `download`.
pub fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let replaced: String = last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let mut name = trim(&replaced).to_owned();
    if reserved(&name) { name.insert(0, '_'); }
    let name = fit(name);
    if name.is_empty() { "download".into() } else { name }
}

fn trim(name: &str) -> &str { name.trim_matches(|c: char| c == '.' || c.is_whitespace()) }

/// CON, PRN, AUX, NUL, COM1–9 e LPT1–9, com ou sem extensão: o Windows não grava arquivo com esses nomes.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn fit(name: String) -> String {
    if name.len() <= MAX_NAME { return name; }
    let (stem, ext) = split_ext(&name);
    let ext = if ext.len() <= MAX_NAME / 4 { ext } else { "" };
    let mut cut = MAX_NAME - ext.len();
    while !stem.is_char_boundary(cut.min(stem.len())) { cut -= 1; }
    format!("{}{ext}", trim(&stem[..cut.min(stem.len())]))
}

/// `nota.pdf` → (`nota`, `.pdf`); sem ponto, extensão vazia.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') { Some(i) if i > 0 => name.split_at(i), _ => (name, "") }
}

/// Cria em `dir` um arquivo vazio com `name` (já limpo por `clean_name`), ou `nome (1).ext`, `nome (2).ext`… se já
/// existir: a criação exclusiva garante que dois downloads nunca fiquem com o mesmo nome, nem um arquivo que já estava
/// seja sobrescrito. Solte o `File` antes de `move_into`: o Windows não troca um arquivo aberto.
pub fn reserve(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let (stem, ext) = split_ext(name);
    for n in 0..MAX_TRIES {
        let path = if n == 0 { dir.join(name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("sem nome livre para {name}")))
}

/// Leva o arquivo pronto para o nome reservado. A pasta de preparo fica na mesma partição e isto é um `rename`; se
/// ainda assim ele falhar (outra partição, antivírus segurando o arquivo), copia e apaga. Copiado sem conseguir apagar
/// o de preparo, a cópia vale: devolve o erro de apagar, para o diário, e não uma falha.
pub fn move_into(from: &Path, to: &Path) -> io::Result<Option<io::Error>> {
    move_with(from, to, |a, b| std::fs::rename(a, b), |p| std::fs::remove_file(p))
}

fn move_with(from: &Path, to: &Path, rename: impl Fn(&Path, &Path) -> io::Result<()>, remove: impl Fn(&Path) -> io::Result<()>)
    -> io::Result<Option<io::Error>> {
    if rename(from, to).is_ok() { return Ok(None); }
    std::fs::copy(from, to)?;
    Ok(remove(from).err())
}

/// Arquivo concluído em `from` (a pasta de preparo) levado a `dest` com o nome `name` (já limpo), ou `nome (1).ext`
/// se ele já existe. O nome só é reservado agora: o app que cai no meio do download não deixa um arquivo vazio com o
/// nome real, só o de preparo, que a próxima execução apaga. Devolve o caminho final e, se houver, o erro de apagar o
/// de preparo (ver `move_into`). Na falha nada fica: nem a reserva (vazia ou com cópia pela metade), nem o de preparo.
pub fn settle(dest: &Path, name: &str, from: &Path) -> io::Result<(PathBuf, Option<io::Error>)> {
    let (path, file) = reserve(dest, name)?;
    drop(file);
    match move_into(from, &path) {
        Ok(left) => Ok((path, left)),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(from);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_keeps_only_the_last_component_without_separators_or_dots() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(clean_name(".."), "download");
        assert_eq!(clean_name(".bashrc"), "bashrc", "nome oculto vira visível");
        assert_eq!(clean_name("nota fiscal.pdf"), "nota fiscal.pdf");
    }

    #[test]
    fn clean_name_drops_characters_windows_refuses_and_reserved_names() {
        assert_eq!(clean_name("a<b>c:d\"e|f?g*h.txt"), "a_b_c_d_e_f_g_h.txt");
        assert_eq!(clean_name("linha\nnova\u{7}.txt"), "linha_nova_.txt");
        assert_eq!(clean_name("relatorio.pdf. . "), "relatorio.pdf", "ponto e espaço no fim somem no Windows");
        assert_eq!(clean_name("CON"), "_CON");
        assert_eq!(clean_name("com1.txt"), "_com1.txt");
        assert_eq!(clean_name("lpt9 .log"), "_lpt9 .log");
        assert_eq!(clean_name("console.txt"), "console.txt");
    }

    #[test]
    fn clean_name_empty_becomes_download() {
        assert_eq!(clean_name(""), "download");
        assert_eq!(clean_name("   "), "download");
        assert_eq!(clean_name("/"), "download");
    }

    #[test]
    fn clean_name_fits_in_200_bytes_keeping_the_extension() {
        let long = format!("{}.pdf", "ã".repeat(150));
        let name = clean_name(&long);
        assert!(name.len() <= 200, "{} bytes", name.len());
        assert!(name.ends_with(".pdf"));
        assert!(name.starts_with("ããã"));
    }

    #[test]
    fn reserve_numbers_the_name_already_taken() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _f) = reserve(dir.path(), "nota.pdf").unwrap();
        let (second, _g) = reserve(dir.path(), "nota.pdf").unwrap();
        let (third, _h) = reserve(dir.path(), "nota.pdf").unwrap();
        assert_eq!(first, dir.path().join("nota.pdf"));
        assert_eq!(second, dir.path().join("nota (1).pdf"));
        assert_eq!(third, dir.path().join("nota (2).pdf"));
        let (bare, _i) = reserve(dir.path(), "LEIAME").unwrap();
        let (bare2, _j) = reserve(dir.path(), "LEIAME").unwrap();
        assert_eq!((bare, bare2), (dir.path().join("LEIAME"), dir.path().join("LEIAME (1)")));
    }

    #[test]
    fn reserve_never_overwrites_a_file_that_was_there() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "antigo").unwrap();
        let (path, _f) = reserve(dir.path(), "a.txt").unwrap();
        assert_eq!(path, dir.path().join("a (1).txt"));
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "antigo");
    }

    #[test]
    fn move_into_replaces_the_reserved_file() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("guid");
        std::fs::write(&from, "conteudo").unwrap();
        let (to, file) = reserve(dir.path(), "x.bin").unwrap();
        drop(file);
        assert!(move_into(&from, &to).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "conteudo");
        assert!(!from.exists());
    }

    #[test]
    fn a_rename_across_partitions_copies_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("guid");
        std::fs::write(&from, "conteudo").unwrap();
        let to = dir.path().join("final.bin");
        std::fs::write(&to, "").unwrap();
        let left = move_with(&from, &to, |_, _| Err(io::Error::from(io::ErrorKind::CrossesDevices)), |p| std::fs::remove_file(p)).unwrap();
        assert!(left.is_none());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "conteudo");
        assert!(!from.exists(), "a cópia não deixa o original na pasta de preparo");
    }

    #[test]
    fn a_copy_whose_staging_file_cannot_be_removed_still_counts() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("guid");
        std::fs::write(&from, "conteudo").unwrap();
        let to = dir.path().join("final.bin");
        std::fs::write(&to, "").unwrap();
        // Antivírus segurando o recém-baixado: o rename e a remoção falham, a cópia não.
        let left = move_with(&from, &to, |_, _| Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            |_| Err(io::Error::from(io::ErrorKind::PermissionDenied))).unwrap();
        assert_eq!(left.map(|e| e.kind()), Some(io::ErrorKind::PermissionDenied), "o erro vai ao diário");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "conteudo", "a cópia completa fica");
    }

    #[test]
    fn settle_reserves_the_name_only_at_the_end_and_cleans_up_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let (dest, staging) = staging_in(dir.path().to_path_buf(), false).unwrap();
        std::fs::write(dest.join("nota.pdf"), "antigo").unwrap();
        let from = staging.join("g1");
        std::fs::write(&from, "novo").unwrap();
        let (path, left) = settle(&dest, "nota.pdf", &from).unwrap();
        assert!(left.is_none());
        assert_eq!(path, dest.join("nota (1).pdf"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "novo");
        assert!(!from.exists());
        // Sem o arquivo de preparo (o download sumiu): falha, e a reserva não fica para trás.
        assert!(settle(&dest, "nota.pdf", &staging.join("sumiu")).is_err());
        assert!(!dest.join("nota (2).pdf").exists(), "nenhum arquivo vazio com o nome real");
    }

    #[test]
    fn staging_is_emptied_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let (_, staging) = staging_in(dir.path().to_path_buf(), false).unwrap();
        std::fs::write(staging.join("sobra"), "meio").unwrap();
        staging_in(dir.path().to_path_buf(), false).unwrap();
        assert!(staging.join("sobra").exists(), "download desta execução fica");
        staging_in(dir.path().to_path_buf(), true).unwrap();
        assert!(staging.is_dir() && !staging.join("sobra").exists(), "a subida apaga o que sobrou da anterior");
    }
}
