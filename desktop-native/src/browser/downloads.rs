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

/// Pasta oculta dentro da Downloads onde o arquivo fica enquanto baixa: mesma partição, concluir é um `rename`. Cada
/// processo do app tem a sua, `<pid>`, dentro dela: uma execução de prova ao lado da principal não apaga o que a outra
/// ainda baixa.
pub const STAGING: &str = ".hangar-baixando";

/// A pasta Downloads e a de preparo deste processo. Na primeira chamada do processo as sobras saem: a pasta de um pid
/// que não existe mais é de download que não terminou (o app caiu no meio), e a deste pid é de um processo antigo que
/// teve o mesmo número. A de um processo vivo nunca.
pub fn staging_dirs() -> io::Result<(PathBuf, PathBuf)> {
    sweep_staging();
    staging_in(downloads_dir(), std::process::id(), None)
}

/// As sobras saem uma vez por processo, sem criar a pasta deste: quem nunca baixa não ganha pasta, e as de quem caiu
/// não ficam esperando o primeiro download.
pub fn sweep_staging() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| sweep_leftovers(&downloads_dir().join(STAGING), std::process::id(), process_exists));
}

fn staging_in(dest: PathBuf, pid: u32, sweep: Option<fn(u32) -> bool>) -> io::Result<(PathBuf, PathBuf)> {
    let root = dest.join(STAGING);
    if let Some(alive) = sweep { sweep_leftovers(&root, pid, alive); }
    let own = root.join(pid.to_string());
    std::fs::create_dir_all(&own)?;
    Ok((dest, own))
}

/// Ao fechar o app: a pasta de preparo deste processo sai se estiver vazia, e a `.hangar-baixando` também, se ficar vazia.
/// Com arquivo dentro (download no meio) ela fica para a varredura da próxima subida.
pub fn remove_own_staging() { remove_empty_staging(&downloads_dir(), std::process::id()) }

fn remove_empty_staging(dest: &Path, pid: u32) {
    let root = dest.join(STAGING);
    for dir in [root.join(pid.to_string()), root] {
        // `remove_dir` só apaga pasta vazia: pasta ocupada ou que nunca nasceu não é falha.
        match std::fs::remove_dir(&dir) {
            Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty) =>
                crate::log_line(&format!("[nav] pasta de preparo {} nao apagada: {e}", dir.display())),
            _ => {}
        }
    }
}

/// Apaga em `root` a pasta de cada pid sem processo, a deste pid e o que não é pasta de pid (arquivo solto do formato
/// anterior, sem pasta por processo).
fn sweep_leftovers(root: &Path, pid: u32, alive: fn(u32) -> bool) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let owner = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok());
        if owner.is_some_and(|other| other != pid && alive(other)) { continue; }
        let dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let removed = if dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if let Err(e) = removed { crate::log_line(&format!("[nav] sobra da pasta de preparo {} nao apagada: {e}", path.display())); }
    }
}

/// O processo `pid` existe. Sem `/proc` para ler (Linux), conta como existente: a pasta dele fica.
fn process_exists(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    { !Path::new("/proc/self").exists() || Path::new(&format!("/proc/{pid}")).exists() }
    #[cfg(not(target_os = "linux"))]
    {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let pid = Pid::from_u32(pid);
        let mut system = System::new();
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
        system.process(pid).is_some()
    }
}

/// Nome vindo da página pronto para ser gravado em qualquer sistema: só o último pedaço do caminho, sem caractere que o
/// Windows recusa, sem ponto ou espaço nas pontas (oculto, `..`, o Windows corta), sem nome reservado do Windows, até
/// 200 bytes mantendo a extensão; vazio vira `download`.
pub fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let replaced: String = last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    // O corte do `fit` pode deixar um nome reservado ("CON" seguido de espaços e mais nada): a conferência vem depois
    // dele, e o `_` na frente passa de novo pelo teto.
    let name = fit(trim(&replaced).to_owned());
    let name = if reserved(&name) { fit(format!("_{name}")) } else { name };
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
/// de preparo (ver `move_into`). Na falha a reserva sai e o de preparo fica, que é a única cópia do que se baixou: o
/// erro diz onde ele está.
pub fn settle(dest: &Path, name: &str, from: &Path) -> io::Result<(PathBuf, Option<io::Error>)> {
    settle_with(dest, name, from, move_into)
}

fn settle_with(dest: &Path, name: &str, from: &Path, mover: impl Fn(&Path, &Path) -> io::Result<Option<io::Error>>)
    -> io::Result<(PathBuf, Option<io::Error>)> {
    let kept = |e: io::Error| if from.exists() {
        io::Error::new(e.kind(), format!("{e}; o arquivo baixado ficou em {} (sai quando o app abrir de novo)", from.display()))
    } else { e };
    let (path, file) = reserve(dest, name).map_err(&kept)?;
    drop(file);
    mover(from, &path).map(|left| (path.clone(), left)).map_err(|e| {
        let _ = std::fs::remove_file(&path);
        kept(e)
    })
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
        // Reservado só depois do corte nos 200 bytes: o `x` sai, os espaços também, e sobrava `CON`.
        assert_eq!(clean_name(&format!("CON{}x", " ".repeat(197))), "_CON");
        let long = clean_name(&format!("NUL{}.txt", " ".repeat(300)));
        assert_eq!(long, "_NUL.txt");
        assert!(long.len() <= MAX_NAME);
        // Com 200 bytes exatos, o `_` passaria do teto: o nome passa de novo pelo corte.
        let edge = format!("AUX{}.a.pdf", " ".repeat(191));
        assert_eq!(edge.len(), MAX_NAME);
        assert_eq!(clean_name(&edge), "_AUX.pdf");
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
        let (dest, staging) = staging_in(dir.path().to_path_buf(), 7, None).unwrap();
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
    fn a_failed_copy_keeps_the_downloaded_file_and_says_where() {
        let dir = tempfile::tempdir().unwrap();
        let (dest, staging) = staging_in(dir.path().to_path_buf(), 7, None).unwrap();
        let from = staging.join("g1");
        std::fs::write(&from, "inteiro").unwrap();
        // Disco cheio na pasta Downloads: o rename e a cópia falham.
        let e = settle_with(&dest, "nota.pdf", &from, |_, _| Err(io::Error::from(io::ErrorKind::StorageFull))).unwrap_err();
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "inteiro", "a única cópia fica");
        assert!(e.to_string().contains(&from.display().to_string()), "{e}");
        assert!(!dest.join("nota.pdf").exists(), "a reserva sai");
    }

    fn odd(pid: u32) -> bool { pid % 2 == 1 }

    #[test]
    fn each_process_has_its_own_staging_folder_and_only_dead_ones_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(STAGING);
        // 11 vivo, 12 morto, 8 é este pid (sobra de um processo antigo com o mesmo número), e um solto do formato anterior.
        for pid in ["11", "12", "8"] {
            std::fs::create_dir_all(root.join(pid)).unwrap();
            std::fs::write(root.join(pid).join("guid"), "meio").unwrap();
        }
        std::fs::write(root.join("guid-antigo"), "meio").unwrap();
        let (_, own) = staging_in(dir.path().to_path_buf(), 8, Some(odd)).unwrap();
        assert_eq!(own, root.join("8"));
        assert!(root.join("11").join("guid").exists(), "a de um processo vivo nunca sai");
        assert!(!root.join("12").exists() && !root.join("guid-antigo").exists());
        assert!(own.is_dir() && !own.join("guid").exists());
        // Depois da subida, nada é varrido: o download desta execução fica.
        std::fs::write(own.join("agora"), "meio").unwrap();
        staging_in(dir.path().to_path_buf(), 8, None).unwrap();
        assert!(own.join("agora").exists());
    }

    #[test]
    fn closing_the_app_removes_its_staging_folder_only_when_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(STAGING);
        let (_, own) = staging_in(dir.path().to_path_buf(), 8, None).unwrap();
        std::fs::write(own.join("guid"), "meio").unwrap();
        remove_empty_staging(dir.path(), 8);
        assert!(own.join("guid").exists(), "download no meio fica para a varredura da próxima subida");
        std::fs::remove_file(own.join("guid")).unwrap();
        std::fs::create_dir_all(root.join("11")).unwrap();
        remove_empty_staging(dir.path(), 8);
        assert!(!own.exists(), "a deste processo, vazia, sai");
        assert!(root.join("11").is_dir(), "a de outro processo fica, e a raiz com ela");
        std::fs::remove_dir(root.join("11")).unwrap();
        remove_empty_staging(dir.path(), 8);
        assert!(!root.exists(), "vazia, a raiz sai");
        // Sem pasta nenhuma (nenhum download nesta execução): nada a fazer.
        remove_empty_staging(dir.path(), 8);
    }

    #[test]
    fn this_process_exists() {
        assert!(process_exists(std::process::id()));
    }
}
