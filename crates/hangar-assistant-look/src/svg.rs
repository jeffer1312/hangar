//! O fundo que o Assistente escreve em SVG. Quem chama roda isto num processo à parte: um desenho válido ainda pode
//! pedir memória e tempo sem fim.
use image::metadata::Orientation;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::roxmltree::{Document, ParsingOptions};
use resvg::usvg::{Options, Tree};

use crate::picture::{self, MAX_IMAGE_BYTES, MAX_IMAGE_SIDE};

/// Teto do SVG, em bytes.
pub const MAX_SVG_BYTES: usize = 256 << 10;

const MAX_NODES: u32 = 20_000;
const SVG: &str = "http://www.w3.org/2000/svg";
/// Só o que desenha: texto, imagem, script, HTML embutido e animação ficam de fora, e o elemento novo também.
const ELEMENTS: [&str; 48] = [
    "svg", "g", "defs", "symbol", "use", "title", "desc", "style", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon",
    "linearGradient", "radialGradient", "stop", "pattern", "mask", "clipPath", "marker", "filter", "feBlend", "feColorMatrix",
    "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow",
    "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feMerge", "feMergeNode", "feMorphology", "feOffset",
    "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "switch",
];

#[derive(Debug, thiserror::Error)]
pub enum SvgError {
    #[error("O desenho passa de 256 KB.")]
    TooLarge,
    #[error("O SVG não se lê: {0}")]
    Unreadable(String),
    #[error("<{0}> não entra no fundo: só formas, gradientes, máscaras e filtros do SVG, sem texto.")]
    Element(String),
    #[error("{0} não entra: o desenho só aponta para dentro dele, como #ceu ou url(#ceu).")]
    Outside(String),
    #[error("{0} não entra: o desenho não leva código.")]
    Script(String),
    #[error("O desenho não pôde ser pintado.")]
    Unpainted,
}

/// Pinta o SVG com o lado maior em `MAX_IMAGE_SIDE` e devolve a imagem, com até `MAX_IMAGE_BYTES`.
///
/// # Errors
///
/// O desenho grande demais, ilegível, com algo fora da lista ou que aponta para fora dele.
pub fn draw_svg(svg: &str) -> Result<Vec<u8>, SvgError> {
    if svg.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    // O `Tree::from_str` aceitaria DTD; aqui ela é recusada, e com ela as entidades.
    let options = ParsingOptions { allow_dtd: false, nodes_limit: MAX_NODES, ..ParsingOptions::default() };
    let document = Document::parse_with_options(svg, options).map_err(|error| SvgError::Unreadable(error.to_string()))?;
    check(&document)?;
    let tree = Tree::from_xmltree(&document, &Options::default()).map_err(|error| SvgError::Unreadable(error.to_string()))?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = MAX_IMAGE_SIDE as f32 / width.max(height);
    let pixels = |length: f32| ((length * scale).round() as u32).clamp(1, MAX_IMAGE_SIDE);
    let mut canvas = Pixmap::new(pixels(width), pixels(height)).ok_or(SvgError::Unpainted)?;
    let fit = Transform::from_scale(canvas.width() as f32 / width, canvas.height() as f32 / height);
    resvg::render(&tree, fit, &mut canvas.as_mut());
    let png = canvas.encode_png().map_err(|_| SvgError::Unpainted)?;
    if png.len() <= MAX_IMAGE_BYTES {
        return Ok(png);
    }
    let image = image::load_from_memory(&png).map_err(|_| SvgError::Unpainted)?;
    picture::shrink(image, Orientation::NoTransforms, MAX_IMAGE_SIDE, MAX_IMAGE_BYTES).map(|picture| picture.bytes).map_err(|_| SvgError::Unpainted)
}

fn check(document: &Document<'_>) -> Result<(), SvgError> {
    for node in document.descendants() {
        if let Some(instruction) = node.pi() {
            return Err(SvgError::Outside(format!("<?{}?>", instruction.target)));
        }
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name();
        if tag.namespace() != Some(SVG) || !ELEMENTS.contains(&tag.name()) {
            return Err(SvgError::Element(tag.name().to_owned()));
        }
        // O `@import` traz outra folha.
        if tag.name() == "style" && node.descendants().filter_map(|inner| inner.text()).any(|css| css.contains('@') || !inside(css)) {
            return Err(SvgError::Outside("O endereço do <style>".to_owned()));
        }
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            if name.get(..2).is_some_and(|start| start.eq_ignore_ascii_case("on")) {
                return Err(SvgError::Script(name.to_owned()));
            }
            let link = ["href", "src"].iter().any(|known| name.eq_ignore_ascii_case(known));
            if (link && !value.trim_start().starts_with('#')) || !inside(value) {
                return Err(SvgError::Outside(format!("O endereço de {name}")));
            }
        }
    }
    Ok(())
}

/// Todo `url(` do texto aponta para dentro do desenho. A barra invertida escreveria `url` de um jeito que aqui não se vê.
fn inside(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    !text.contains('\\') && text.split("url(").skip(1).all(|target| target.trim_start_matches(|c: char| c.is_whitespace() || "\"'".contains(c)).starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> String {
        format!(r##"<svg xmlns="{SVG}" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 160 90">{body}</svg>"##)
    }

    #[test]
    fn a_drawing_becomes_a_picture_with_the_longer_side_at_the_limit() {
        let sky = r##"<defs><linearGradient id="sky"><stop offset="0" stop-color="#001"/><stop offset="1" stop-color="#226"/></linearGradient>
            <rect id="tower" width="10" height="40" fill="#111"/></defs><style>.sky { fill: url(#sky) }</style>
            <rect class="sky" width="160" height="90"/><use xlink:href="#tower" x="20" y="50"/><rect width="160" height="9" style="fill: url( '#sky' )"/>"##;
        let picture = image::load_from_memory(&draw_svg(&svg(sky)).unwrap()).unwrap().into_rgba8();
        assert_eq!((picture.width(), picture.height()), (MAX_IMAGE_SIDE, MAX_IMAGE_SIDE * 90 / 160));
        assert_eq!(picture.get_pixel(25 * MAX_IMAGE_SIDE / 160, 70 * MAX_IMAGE_SIDE / 160).0, [0x11, 0x11, 0x11, 0xff], "a torre do <use>");
    }

    #[test]
    fn what_writes_or_runs_or_points_outside_is_refused() {
        let element = [
            "<text x='1' y='9'>Sua conta foi bloqueada</text>", "<g><text>oi</text></g>", "<defs><text id='t'>oi</text></defs><use href='#t'/>",
            "<script>1</script>", "<foreignObject><p xmlns='http://www.w3.org/1999/xhtml'>oi</p></foreignObject>", "<image href='#a'/>",
            "<filter id='f'><feImage href='#a'/></filter>", "<x:text xmlns:x='http://www.w3.org/2000/svg'>oi</x:text>", "<h:rect xmlns:h='urn:x'/>",
        ];
        for body in element {
            assert!(matches!(draw_svg(&svg(body)), Err(SvgError::Element(_))), "{body}");
        }
        let outside = [
            "<use href='http://atacante.example/a.svg#a'/>", "<use xlink:href='file:///etc/passwd'/>", "<use href='data:image/svg+xml,x'/>",
            "<rect fill='url(https://atacante.example/a#b)'/>", "<rect style='fill: URL( &quot;a.svg#b&quot; )'/>", "<rect style='fill: u\\72l(a.svg)'/>",
            "<style>@import 'a.css';</style>", "<style>rect { fill: url(a.svg#b) }</style>", "<?xml-stylesheet href='a.css'?>",
        ];
        for body in outside {
            assert!(matches!(draw_svg(&svg(body)), Err(SvgError::Outside(_))), "{body}");
        }
        assert!(matches!(draw_svg(&svg("<rect onload='x()'/>")), Err(SvgError::Script(_))));
    }

    #[test]
    fn entities_broken_xml_and_oversized_drawings_are_refused() {
        let entity = format!("<!DOCTYPE svg [<!ENTITY a SYSTEM 'file:///etc/passwd'>]>{}", svg("<title>&a;</title>"));
        for text in [entity.as_str(), "<svg", "oi", &svg(&"<g/>".repeat(MAX_NODES as usize))] {
            assert!(matches!(draw_svg(text), Err(SvgError::Unreadable(_))), "{}", &text[..text.len().min(80)]);
        }
        assert!(matches!(draw_svg(&svg(&" ".repeat(MAX_SVG_BYTES))), Err(SvgError::TooLarge)));
    }
}
