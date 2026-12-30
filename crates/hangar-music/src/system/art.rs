//! Ajudantes da capa comuns aos leitores: teto de tamanho, MIME pelo conteúdo e a chave que muda com ela.

use std::path::Path;

use crate::model::Art;

/// Teto da capa: o que passa disso não é capa e não vai à memória nem à resposta.
pub(crate) const MAX_ART_BYTES: usize = 5 * 1024 * 1024;

/// O começo de um PNG, para os testes dos leitores e das rotas.
#[cfg(test)]
pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// FNV-1a de 64 bits em hexadecimal: curto mesmo com entrada grande, e estável entre versões do Rust, ao
/// contrário do `DefaultHasher`.
pub(crate) fn fnv1a_hex(bytes: impl IntoIterator<Item = u8>) -> String {
    let hash = bytes.into_iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// O MIME pela assinatura do conteúdo (PNG, JPEG, WebP); o resto não é capa.
pub(crate) fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Bytes que viram capa: dentro do teto e com assinatura de imagem.
pub(crate) fn art_from_bytes(bytes: Vec<u8>) -> Option<Art> {
    if bytes.len() > MAX_ART_BYTES {
        return None;
    }
    image_mime(&bytes).map(|mime| Art { mime, bytes: bytes.into() })
}

/// A capa num arquivo regular; ausente, diretório, grande demais, ilegível ou que não é imagem, sem capa.
/// O player apaga ou troca a capa temporária a qualquer momento: nada disso é erro.
#[cfg(any(target_os = "linux", test))]
pub(crate) async fn art_from_file(path: &Path) -> Option<Art> {
    use tokio::io::AsyncReadExt;

    // Conferido antes de abrir: abrir um FIFO sem escritor prenderia a thread para sempre.
    if !tokio::fs::metadata(path).await.ok()?.is_file() {
        return None;
    }
    let file = tokio::fs::File::open(path).await.ok()?;
    let meta = file.metadata().await.ok()?;
    if !meta.is_file() || meta.len() > MAX_ART_BYTES as u64 {
        return None;
    }
    // O arquivo pode crescer entre o `metadata` e a leitura: lê no máximo um byte além do teto.
    let mut bytes = Vec::new();
    file.take(MAX_ART_BYTES as u64 + 1).read_to_end(&mut bytes).await.ok()?;
    art_from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF";
    const WEBP: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";

    #[test]
    fn art_fnv1a_hex_matches_the_reference_values() {
        assert_eq!(fnv1a_hex([]), "cbf29ce484222325");
        assert_eq!(fnv1a_hex(*b"a"), "af63dc4c8601ec8c");
        assert_eq!(fnv1a_hex("file:///tmp/capa.png".bytes()), "e0748036e3837682");
    }

    #[test]
    fn art_mime_comes_from_the_content() {
        assert_eq!(image_mime(PNG), Some("image/png"));
        assert_eq!(image_mime(JPEG), Some("image/jpeg"));
        assert_eq!(image_mime(WEBP), Some("image/webp"));
        assert_eq!(image_mime(b"GIF89a"), None);
        assert_eq!(image_mime(b"RIFF\x24\0\0\0WAVEfmt "), None);
        assert_eq!(image_mime(b"<svg"), None);
        assert_eq!(image_mime(b""), None);
    }

    #[test]
    fn art_bytes_over_the_cap_are_not_art() {
        let mut at_cap = PNG.to_vec();
        at_cap.resize(MAX_ART_BYTES, 0);
        assert_eq!(art_from_bytes(at_cap.clone()).map(|art| art.mime), Some("image/png"));
        at_cap.push(0);
        assert_eq!(art_from_bytes(at_cap), None);
    }

    #[tokio::test]
    async fn art_file_must_be_a_small_regular_image() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("capa.png");
        std::fs::write(&png, PNG).unwrap();
        assert_eq!(art_from_file(&png).await, Some(Art { mime: "image/png", bytes: PNG.into() }));

        let big = dir.path().join("grande.png");
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_ART_BYTES + 1, 0);
        std::fs::write(&big, bytes).unwrap();
        assert_eq!(art_from_file(&big).await, None);

        let text = dir.path().join("capa.txt");
        std::fs::write(&text, "não é imagem").unwrap();
        assert_eq!(art_from_file(&text).await, None);

        assert_eq!(art_from_file(dir.path()).await, None);
        assert_eq!(art_from_file(&dir.path().join("sumiu.png")).await, None);
    }
}
