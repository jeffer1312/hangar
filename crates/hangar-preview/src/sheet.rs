//! Junta vários prints numa grade só (`folha` e `hangar-preview folha`). O modelo reduz toda imagem a um teto fixo de
//! pixels: N prints separados custam N imagens de contexto, a folha custa uma, em troca de resolução. A grade sai do
//! `magick` com os mesmos argumentos do script Node, para sair igual.
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::text::absolute;

/// Acima disso cada tela fica pequena demais pra ler texto depois da redução do modelo.
pub const MAX_PER_SHEET: usize = 6;
/// Lado maior que o modelo recebe; gravar maior só gasta disco e deixa o rótulo desproporcional.
const CEILING: f64 = 2000.0;
const CELL_MAX: f64 = 1280.0;
const USAGE: &str = "uso: folha <img>... [-o <pasta>]";

pub fn columns(n: usize) -> usize {
    match n {
        0..=2 => n,
        3 | 4 => 2,
        _ => 3,
    }
}

/// Célula = tamanho do primeiro print, reduzido pra caber em `CELL_MAX`; os outros se ajustam a ela.
pub fn cell(width: f64, height: f64) -> (u64, u64) {
    let k = (CELL_MAX / width).min(CELL_MAX / height).min(1.0);
    ((width * k).round() as u64, (height * k).round() as u64)
}

/// Os argumentos do `magick` para uma folha; `first` é o número do primeiro print dela.
pub fn magick_args(files: &[PathBuf], first: usize, cell: (u64, u64), font: Option<&str>, out: &Path) -> Vec<String> {
    let (w, h) = cell;
    let cols = columns(files.len()).max(1);
    let rows = files.len().div_ceil(cols);
    // Rótulo com ~18px DEPOIS da redução final, qualquer que seja o número de colunas.
    let scale = (CEILING / ((cols as f64) * (w as f64 + 12.0)).max((rows as f64) * (h as f64 + 12.0))).min(1.0);
    let points = (18.0 / scale).round().to_string();
    let size = format!("{w}x{h}");
    let mut args: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| args.extend(items.iter().map(|item| (*item).to_owned()));
    for (r, row) in files.chunks(cols).enumerate() {
        push(&["("]);
        for (i, file) in row.iter().enumerate() {
            let file = file.to_string_lossy();
            push(&["(", file.as_ref(), "-resize", size.as_str(), "-background", "#1b1b1f", "-gravity", "center", "-extent", size.as_str()]);
            if let Some(font) = font { push(&["-font", font]); }
            let base = Path::new(file.as_ref()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let label = format!(" {}  {base} ", first + r * cols + i);
            push(&["-gravity", "NorthWest", "-pointsize", points.as_str(), "-fill", "#ffffff", "-undercolor", "#000000cc",
                "-annotate", "+10+10", label.as_str(), "-bordercolor", "#0b0b0d", "-border", "6", ")"]);
        }
        push(&["-background", "#0b0b0d", "+append", ")"]);
    }
    let resize = format!("{}x{}>", CEILING as u64, CEILING as u64);
    let out = out.to_string_lossy();
    push(&["-background", "#0b0b0d", "-gravity", "NorthWest", "-append", "-resize", resize.as_str(), out.as_ref()]);
    args
}

/// Monta as folhas (uma a cada `MAX_PER_SHEET` prints) em `dir` e devolve o caminho de cada uma.
///
/// # Errors
/// A frase do que faltou: imagem inexistente, `magick` ausente ou com erro, pasta sem escrita.
pub fn build(files: &[PathBuf], dir: &Path, cwd: &Path) -> Result<Vec<PathBuf>, String> {
    if files.is_empty() { return Err("nenhuma imagem pra juntar".into()); }
    // Absoluto: um nome começando com `-` viraria opção do magick.
    let files: Vec<PathBuf> = files.iter().map(|f| absolute(cwd, &f.to_string_lossy())).collect();
    if let Some(missing) = files.iter().find(|f| !f.exists()) { return Err(format!("não existe: {}", missing.display())); }
    let dir = absolute(cwd, &dir.to_string_lossy());
    std::fs::create_dir_all(&dir).map_err(|e| format!("não deu para criar {}: {e}", dir.display()))?;
    let measured = magick(&["identify".into(), "-format".into(), "%w %h".into(), format!("{}[0]", files[0].display())])?;
    let mut sizes = measured.split_whitespace().map(str::parse::<f64>);
    let (Some(Ok(width)), Some(Ok(height))) = (sizes.next(), sizes.next()) else {
        return Err(format!("magick não leu o tamanho de {}", files[0].display()));
    };
    let cell = cell(width, height);
    let font = font();
    let base = format!("folha-{}", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"));
    let batches: Vec<&[PathBuf]> = files.chunks(MAX_PER_SHEET).collect();
    batches.iter().enumerate().map(|(k, batch)| {
        let name = if batches.len() > 1 { format!("{base}-{}.png", k + 1) } else { format!("{base}.png") };
        let out = dir.join(name);
        magick(&magick_args(batch, k * MAX_PER_SHEET + 1, cell, font.as_deref(), &out))?;
        Ok(out)
    }).collect()
}

/// `folha <img>... [-o <pasta>]`: imprime o caminho de cada folha.
pub fn cli(args: &[String]) -> ExitCode {
    let mut dir = std::env::temp_dir().join("folha");
    let mut files = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" => {
                let Some(value) = args.get(i + 1) else {
                    eprintln!("folha: -o precisa da pasta");
                    return ExitCode::from(1);
                };
                dir = PathBuf::from(value);
                i += 1;
            }
            "-h" | "--help" => {
                println!("{USAGE}   (padrão: <tmp>/folha; imprime o caminho de cada folha)");
                return ExitCode::SUCCESS;
            }
            file => files.push(PathBuf::from(file)),
        }
        i += 1;
    }
    if files.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    match build(&files, &dir, &std::env::current_dir().unwrap_or_default()) {
        Ok(outs) => {
            for out in outs { println!("{}", out.display()); }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("folha: {error}");
            ExitCode::from(1)
        }
    }
}

/// Sem fontconfig configurado o magick do Linux falha no `-annotate` ("unable to read font (null)").
fn font() -> Option<String> {
    let output = Command::new("fc-match").args(["-f", "%{file}", "sans:bold"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let file = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !file.is_empty()).then_some(file)
}

fn magick(args: &[String]) -> Result<String, String> {
    let output = Command::new("magick").args(args).stdin(Stdio::null()).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "magick não encontrado — instale o ImageMagick 7".to_owned(),
        _ => format!("magick falhou: {e}"),
    })?;
    if output.status.success() { return Ok(String::from_utf8_lossy(&output.stdout).into_owned()); }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(format!("magick falhou: {}", if stderr.is_empty() { format!("saiu com {}", output.status) } else { stderr }))
}

#[cfg(test)]
mod tests {
    use super::{build, cell, columns, magick_args};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    #[test]
    fn columns_and_batches() {
        assert_eq!([1, 2, 3, 4, 5, 6].map(columns), [1, 2, 2, 2, 3, 3]);
        let files: Vec<u8> = (0..7).collect();
        assert_eq!(files.chunks(super::MAX_PER_SHEET).map(<[u8]>::len).collect::<Vec<_>>(), [6, 1]);
    }

    #[test]
    fn the_cell_never_grows_and_fits_the_ceiling() {
        assert_eq!(cell(390.0, 844.0), (390, 844));
        assert_eq!(cell(2560.0, 1600.0), (1280, 800));
    }

    #[test]
    fn labels_count_from_the_start_of_the_batch() {
        let files = [PathBuf::from("/x/a.png"), PathBuf::from("/x/b.png")];
        let args = magick_args(&files, 7, (100, 50), None, Path::new("/x/o.png"));
        let labels: Vec<&str> = args.iter().enumerate().filter(|(_, a)| *a == "-annotate").map(|(i, _)| args[i + 2].as_str()).collect();
        assert_eq!(labels, [" 7  a.png ", " 8  b.png "]);
        assert_eq!(args.last().map(String::as_str), Some("/x/o.png"));
        // Seis prints grandes: o rótulo cresce para sair com ~18px depois da redução (o `folha.cjs` dá 35).
        let six: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("/x/p{i}.png"))).collect();
        let args = magick_args(&six, 7, (1280, 800), None, Path::new("/o.png"));
        assert!(args.windows(2).filter(|w| w[0] == "-pointsize").all(|w| w[1] == "35"));
    }

    /// Os mesmos argumentos do `folha.cjs` para as mesmas imagens: a grade sai igual.
    #[test]
    fn the_arguments_match_the_node_sheet() {
        let files = [PathBuf::from("/x/a.png"), PathBuf::from("/x/b.png"), PathBuf::from("/x/c.png")];
        let args = magick_args(&files, 1, (320, 200), Some("/f.ttf"), Path::new("/x/o.png"));
        let expected = "( ( /x/a.png -resize 320x200 -background #1b1b1f -gravity center -extent 320x200 -font /f.ttf -gravity NorthWest \
            -pointsize 18 -fill #ffffff -undercolor #000000cc -annotate +10+10  1  a.png  -bordercolor #0b0b0d -border 6 ) ( /x/b.png \
            -resize 320x200 -background #1b1b1f -gravity center -extent 320x200 -font /f.ttf -gravity NorthWest -pointsize 18 -fill \
            #ffffff -undercolor #000000cc -annotate +10+10  2  b.png  -bordercolor #0b0b0d -border 6 ) -background #0b0b0d +append ) \
            ( ( /x/c.png -resize 320x200 -background #1b1b1f -gravity center -extent 320x200 -font /f.ttf -gravity NorthWest \
            -pointsize 18 -fill #ffffff -undercolor #000000cc -annotate +10+10  3  c.png  -bordercolor #0b0b0d -border 6 ) \
            -background #0b0b0d +append ) -background #0b0b0d -gravity NorthWest -append -resize 2000x2000> /x/o.png";
        assert_eq!(args.join(" "), expected);
    }

    #[test]
    fn build_makes_one_sheet_per_six() {
        if Command::new("magick").arg("-version").output().is_err() { return; }
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = (0..7).map(|i| {
            let file = dir.path().join(format!("p{i}.png"));
            assert!(Command::new("magick").args(["-size", "320x200", "xc:#336699"]).arg(&file).status().unwrap().success());
            file
        }).collect();
        let outs = build(&files, dir.path(), dir.path()).unwrap();
        assert_eq!(outs.len(), 2);
        let size = Command::new("magick").args(["identify", "-format", "%w %h"]).arg(&outs[0]).output().unwrap();
        let size: Vec<u64> = String::from_utf8_lossy(&size.stdout).split(' ').map(|n| n.parse().unwrap()).collect();
        assert!(size[0] > 320 * 3 && size[1] > 200 * 2, "folha 3x2 esperada, veio {size:?}");
        assert!(build(&[dir.path().join("nada.png")], dir.path(), dir.path()).unwrap_err().starts_with("não existe"));
    }
}
