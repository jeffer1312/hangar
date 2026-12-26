//! O carregamento de fontes do GPUI abre uma por uma por mmap, e com o cache de disco frio o kernel lê antecipadamente
//! muito mais do que se usa. Ler antes, em paralelo, só o que o fontdb consulta deixa esses trechos no cache.
//! Erro de leitura é ignorado aqui: o carregamento de verdade vem logo depois e trata cada arquivo.
use fontconfig_parser::FontConfig;
use std::{
    env, fs, io,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

const THREADS: usize = 8;
/// As tabelas que o fontdb lê e quanto de cada uma. O teto limita a leitura quando o tamanho declarado é mentira.
const TABLES: [(&[u8; 4], usize); 3] = [(b"name", 1 << 16), (b"OS/2", 100), (b"post", 100)];

pub fn warm_system_fonts() {
    let mut files = Vec::new();
    for dir in font_dirs() { walk(&dir, &mut files); }
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..THREADS {
            // Sem thread disponível, o app abre como antes, só mais devagar.
            let _ = thread::Builder::new().spawn_scoped(scope, || {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) { let _ = warm(path); }
            });
        }
    });
}

/// As mesmas pastas, na mesma ordem de configuração, do `load_system_fonts` do fontdb.
fn font_dirs() -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut config = FontConfig::default();
    if let Ok(file) = env::var("FONTCONFIG_FILE") {
        let _ = config.merge_config(&file);
    } else {
        let user = env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        if config.merge_config(&user.join("fontconfig/fonts.conf")).is_err() { let _ = config.merge_config("/etc/fonts/local.conf"); }
        let _ = config.merge_config("/etc/fonts/fonts.conf");
    }
    if config.dirs.is_empty() {
        return vec!["/usr/share/fonts".into(), "/usr/local/share/fonts".into(), home.join(".fonts"), home.join(".local/share/fonts")];
    }
    config.dirs.into_iter().map(|dir| dir.path).collect()
}

/// Atalho de pasta não é seguido, para não entrar em laço; FIFO fica de fora porque abri-lo travaria a abertura do app.
fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, files);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("ttf" | "ttc" | "TTF" | "TTC" | "otf" | "otc" | "OTF" | "OTC"))
            && (kind.is_file() || fs::metadata(&path).is_ok_and(|target| target.is_file()))
        {
            files.push(path);
        }
    }
}

fn warm(path: &Path) -> io::Result<()> {
    let file = fs::File::open(path)?;
    let mut page = [0; 4096];
    let mut table = vec![0; 1 << 16];
    let read = file.read_at(&mut page, 0)?;
    for face in face_offsets(&page[..read]) {
        let read = file.read_at(&mut page, face)?;
        for (at, size) in table_spans(&page[..read]) { let _ = file.read_at(&mut table[..size], at); }
    }
    Ok(())
}

/// Posição e tamanho, já com o teto, de cada tabela de `TABLES` que a fonte declara.
fn table_spans(head: &[u8]) -> Vec<(u64, usize)> {
    let Some((header, rows)) = head.split_at_checked(12) else { return Vec::new() };
    let count = usize::from(u16::from_be_bytes([header[4], header[5]]));
    let row_of = |tag: &[u8; 4]| rows.chunks_exact(16).take(count).find(|row| row.starts_with(tag));
    TABLES.iter().filter_map(|(tag, limit)| row_of(tag).map(|row| (be32(&row[8..]).into(), (be32(&row[12..]) as usize).min(*limit)))).collect()
}

/// Uma coleção (TTC) lista onde começa cada fonte; o arquivo comum tem uma só, no início.
fn face_offsets(head: &[u8]) -> Vec<u64> {
    if !head.starts_with(b"ttcf") { return vec![0]; }
    let Some((header, offsets)) = head.split_at_checked(12) else { return Vec::new() };
    offsets.chunks_exact(4).take(be32(&header[8..]) as usize).map(|at| be32(at).into()).collect()
}

/// Quem chama garante os quatro bytes.
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_the_loader_reads_are_found_in_the_font_directory() {
        let row = |tag: &[u8; 4], at: u32, size: u32| [tag.as_slice(), &[0; 4], &at.to_be_bytes(), &size.to_be_bytes()].concat();
        let head = [vec![0, 1, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0], row(b"OS/2", 300, 96), row(b"glyf", 400, 9_000_000), row(b"name", 500, 9_000_000),
            row(b"post", 700, 32), row(b"name", 900, 1)].concat();
        assert_eq!(table_spans(&head), [(500, 1 << 16), (300, 96), (700, 32)]);
    }

    #[test]
    fn corrupt_fonts_and_folder_loops_do_not_break_the_warmup() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("loop.ttf")).unwrap();
        // Tabela com posição e tamanho além do arquivo; coleção que diz ter 4 bilhões de fontes, a primeira nela mesma.
        let font = [b"\0\x01\0\0\xff\xff\0\0\0\0\0\0name".as_slice(), &[0xff; 12]].concat();
        let collection = [b"ttcf\0\x01\0\0\xff\xff\xff\xff\0\0\0\0".as_slice(), &[0xff; 12]].concat();
        for (name, bytes) in [("font.ttf", &font), ("collection.ttc", &collection)] {
            for cut in 0..=bytes.len() { fs::write(dir.path().join(format!("{cut}-{name}")), &bytes[..cut]).unwrap(); }
        }
        let mut files = Vec::new();
        walk(dir.path(), &mut files);
        assert_eq!(files.len(), font.len() + collection.len() + 2, "o atalho para a própria pasta fica de fora");
        for file in &files { warm(file).unwrap(); }
        assert_eq!(face_offsets(&collection), [0, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff]);
    }
}
