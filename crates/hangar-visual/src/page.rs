//! A página de comparação em HTML de um par: a casca (`assets/compare.html`) com as duas cópias e a diferença embutidas.
use std::io;

use crate::html_diff::HtmlDiff;
use crate::store::Store;

const SHELL: &str = include_str!("../assets/compare.html");

/// A política da página (cabeçalho e `<meta>`), herdada pelas cópias: só o script da casca roda; imagem, fonte e estilo
/// da página copiada carregam; nada de quadro, formulário, rede por script nem objeto.
pub fn csp(nonce: &str) -> String {
    format!("default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline' http: https:; img-src data: blob: http: https:; \
font-src data: http: https:; media-src data: blob: http: https:; form-action 'none'; object-src 'none'")
}

/// JSON que pode ir dentro de `<script>`: sem `<` cru, nunca fecha a tag nem abre comentário.
fn inert_json(value: &serde_json::Value) -> String {
    value.to_string().replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

fn escape(text: &str) -> String {
    // As chaves também: um endereço com `{{DATA}}` não toma o lugar dos dados.
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('{', "&#123;")
}

/// A página do par, ou `None` quando ele não tem as duas cópias. `nonce`: o único script que roda é o da casca.
pub fn compare_page(store: &Store, name: &str, id: &str, lang: &str, nonce: &str) -> io::Result<Option<String>> {
    let Some(pair) = store.pair(name, id)? else { return Ok(None) };
    if !pair.html { return Ok(None) }
    let read = |kind: &str| std::fs::read_to_string(store.doc(name, id, kind)?);
    let (before, after) = (read("before.html")?, read("after.html")?);
    let diff: HtmlDiff = serde_json::from_str(&read("html-diff.json")?).map_err(io::Error::other)?;
    let data = serde_json::json!({"before": before, "after": after, "diff": diff, "vw": pair.vw, "vh": pair.vh, "url": pair.url});
    let lang = if lang == "en" { "en" } else { "pt" };
    Ok(Some(SHELL.replace("{{CSP}}", &csp(nonce)).replace("{{NONCE}}", nonce).replace("{{LANG}}", lang).replace("{{TITLE}}", &escape(&pair.url))
        .replacen("{{DATA}}", &inert_json(&data), 1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{CompleteMeta, ViewportMasks};

    fn png(color: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba(color)).write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn the_page_embeds_both_copies_without_letting_them_close_the_script() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("s", "1-0", "before", &png([1, 2, 3, 255])).unwrap();
        store.save("s", "1-0", "after", &png([200, 2, 3, 255])).unwrap();
        store.save_doc("s", "1-0", "before.html", b"<p>antes</p></script><script>alert(1)</script>").unwrap();
        store.save_doc("s", "1-0", "after.html", b"<p>depois</p>").unwrap();
        store.save_doc("s", "1-0", "html-diff.json", br#"{"added":[],"changed":[1],"styled":[],"removed":[]}"#).unwrap();
        let none = ViewportMasks::default();
        store.complete_captured("s", CompleteMeta { id: "1-0", url: "http://localhost:5173/?a=<b>", source: "tool", created_at: 1,
            life: store.life("s"), before_masks: &none, after_masks: &none, vw: 1280, vh: 800, html_error: None }, true).unwrap();
        let page = compare_page(&store, "s", "1-0", "en", "n0nce").unwrap().unwrap();
        assert_eq!(page.matches("</script>").count(), 2, "só os dois scripts da própria casca");
        assert!(page.contains("<html lang=\"en\">"));
        assert!(page.contains("'nonce-n0nce'") && page.contains("nonce=\"n0nce\""));
        assert!(page.contains("<title>http://localhost:5173/?a=&lt;b&gt;</title>"));
        assert!(compare_page(&store, "s", "9-9", "pt", "x").unwrap().is_none());
    }
}
