//! A página de antes e depois montada pelo Hangar a partir de duas imagens por tela: a cortina de arrastar e o lado a lado.
use crate::images;
use std::path::{Path, PathBuf};

const SHELL: &str = include_str!("before_after.html");
const KINDS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "gif", "avif", "svg"];
pub const SCREENS_MAX: usize = 12;

pub struct Screen { pub title: String, pub before: PathBuf, pub after: PathBuf }

/// Aspas e `(` também: um caminho no título seria trocado pela imagem, ou recusaria a página.
fn escape(text: &str) -> String { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;").replace('(', "&#40;") }

/// O caminho como o `images::inline` o encontra. O que ele não acharia (com espaço, aspas ou `&`) vai por uma cópia em `spare`.
fn cited(path: &Path, spare: &Path, seq: usize) -> Result<String, String> {
    let kind = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).filter(|e| KINDS.contains(&e.as_str()));
    let (true, Some(kind)) = (path.is_absolute(), kind) else {
        return Err(format!("{} precisa ser o caminho absoluto de uma imagem ({})", path.display(), KINDS.join(", ")));
    };
    let text = path.to_string_lossy();
    let safe = |text: &str| !text.contains('&') && images::citable(text);
    if safe(&text) { return Ok(text.into_owned()); }
    // Conferida antes da cópia: tipo, tamanho e arquivo comum, com o caminho que o agente passou no erro.
    images::load(&text).map_err(|e| format!("{}: {text}", e.code()))?;
    let copy = spare.join(format!("{seq}.{kind}")).to_string_lossy().into_owned();
    if !safe(&copy) { return Err(format!("{text}: mude o arquivo para um caminho sem espaço, aspas ou &")); }
    std::fs::copy(path, &copy).map_err(|e| format!("{text}: {e}"))?;
    Ok(copy)
}

/// O HTML das telas, com as imagens citadas por caminho; `spare` precisa existir até a página ser publicada.
pub fn page(screens: &[Screen], spare: &Path) -> Result<String, String> {
    if screens.is_empty() || screens.len() > SCREENS_MAX { return Err(format!("before_after leva de 1 a {SCREENS_MAX} telas")); }
    let mut body = String::new();
    for (i, screen) in screens.iter().enumerate() {
        let (before, after) = (cited(&screen.before, spare, i * 2)?, cited(&screen.after, spare, i * 2 + 1)?);
        body.push_str(&format!(r#"<section class="ba"><div class="ba-top"><h3>{}</h3><div class="ba-modes"><button type="button" aria-pressed="true" data-word="2"></button><button type="button" aria-pressed="false" data-word="3"></button></div></div>
<div class="ba-stage"><figure class="ba-before"><img src="{before}"><figcaption data-word="0"></figcaption></figure><figure class="ba-after"><img src="{after}"><figcaption data-word="1"></figcaption></figure><div class="ba-line"></div><input type="range" min="0" max="100" step="0.1" value="50"></div></section>
"#, escape(&screen.title)));
    }
    Ok(SHELL.replacen("{{SCREENS}}", &body, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    #[test]
    fn every_screen_embeds_its_two_images_whatever_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let spare = tempfile::tempdir().unwrap();
        let file = |name: &str| { let path = dir.path().join(name); std::fs::write(&path, PNG).unwrap(); path };
        let screens = [
            Screen { title: "Opções <do> PSS '/tmp/x.png' url(/tmp/x.png)".into(), before: file("antes.png"), after: file("depois.png") },
            Screen { title: String::new(), before: file("tela & antes.png"), after: file("tela depois.PNG") },
        ];
        let html = page(&screens, spare.path()).unwrap();
        assert!(html.contains("Opções &lt;do&gt; PSS"));
        let ready = crate::images::inline(&html).unwrap();
        assert_eq!(ready.matches("data:image/png;base64,").count(), 4);
        assert!(html.find("ba-before\"").unwrap() < html.find("ba-after\"").unwrap(), "lado a lado: o antes vem primeiro");
    }

    #[test]
    fn a_file_that_is_not_an_image_is_refused_by_its_own_path() {
        let dir = tempfile::tempdir().unwrap();
        let spare = tempfile::tempdir().unwrap();
        let path = dir.path().join("tela antes.png");
        std::fs::write(&path, b"texto").unwrap();
        let refused = page(&[Screen { title: String::new(), before: path.clone(), after: path.clone() }], spare.path()).unwrap_err();
        assert!(refused.contains(&*path.to_string_lossy()), "{refused}");
        assert_eq!(std::fs::read_dir(spare.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_path_that_is_not_an_absolute_image_is_refused() {
        let spare = tempfile::tempdir().unwrap();
        let screen = |before: &str| [Screen { title: String::new(), before: before.into(), after: "/x/b.png".into() }];
        for path in ["a.png", "/etc/passwd", "/nao existe/a.png"] { assert!(page(&screen(path), spare.path()).is_err(), "{path}"); }
        assert!(page(&[], spare.path()).is_err());
    }
}
