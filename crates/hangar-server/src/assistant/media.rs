//! `assistant_media`: a foto ou o áudio que uma mensagem do WhatsApp trouxe. O caminho vem do modelo, que já leu
//! texto de terceiros: só abre arquivo da pasta de mídia do pacote WhatsApp desta máquina, na lista fechada de extensões
//! e até `MEDIA_MAX`.
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};

use hangar_assistant::media::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, MediaKind, media_kind};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use crate::mcp::tools::dict;
use crate::runtime::local_policy::{ImageSkip, image_block};
use crate::transcription::model::{Transcription, TranscriptionError};

/// O áudio do WhatsApp passa folgado; mais que isso não é mensagem de voz.
pub(crate) const MEDIA_MAX: u64 = 25 * 1024 * 1024;

/// Por que o arquivo não abriu: o código vai para a telemetria e, com a frase, para o modelo.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub code: String,
    pub message: String,
}

impl Refused {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_owned(), message: message.into() }
    }
}

/// A pasta `media` do pacote WhatsApp (`hangar_whatsapp::install::Paths::data`).
pub(crate) fn media_dir(home: &Path) -> PathBuf {
    hangar_whatsapp::install::Paths::new(home).data.join("media")
}

/// O arquivo conferido e aberto.
#[derive(Debug)]
pub(crate) struct Media {
    file: std::fs::File,
    kind: MediaKind,
    name: String,
}

/// Confere o caminho e abre: extensão da lista, dentro de `dir` depois de resolver symlink e `..`, arquivo comum até
/// `MEDIA_MAX`.
pub(crate) fn open(dir: &Path, path: &str) -> Result<Media, Refused> {
    let kinds = || format!("Só abre foto ({}) ou áudio ({}).", IMAGE_EXTENSIONS.join(", "), AUDIO_EXTENSIONS.join(", "));
    let path = path.trim();
    if media_kind(path).is_none() {
        return Err(Refused::new("assistant_media_kind", kinds()));
    }
    let root = dir.canonicalize().map_err(|_| Refused::new("assistant_media_missing", "Esta máquina não tem a pasta de mídia do WhatsApp."))?;
    let asked = Path::new(path);
    let real = if asked.is_absolute() { asked.to_path_buf() } else { root.join(asked) }
        .canonicalize()
        .map_err(|_| Refused::new("assistant_media_missing", "O arquivo não existe na pasta de mídia do WhatsApp."))?;
    if !real.starts_with(&root) {
        return Err(Refused::new("assistant_media_outside", "Só abre arquivo da pasta de mídia do WhatsApp desta máquina."));
    }
    // O symlink de dentro pode apontar para outro tipo: vale a extensão do arquivo de verdade.
    let kind = real.to_str().and_then(media_kind).ok_or_else(|| Refused::new("assistant_media_kind", kinds()))?;
    let unreadable = |e: std::io::Error| Refused::new("assistant_media_unreadable", format!("O arquivo não abre: {}.", e.kind()));
    let file = std::fs::File::open(&real).map_err(unreadable)?;
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.is_file() {
        return Err(Refused::new("assistant_media_missing", "O caminho não é um arquivo."));
    }
    if meta.len() > MEDIA_MAX {
        return Err(too_large(meta.len(), MEDIA_MAX));
    }
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Media { file, kind, name })
}

fn too_large(size: u64, cap: u64) -> Refused {
    let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
    Refused::new("assistant_media_too_large", format!("O arquivo tem {} MB; o teto é {} MB.", mb(size), mb(cap)))
}

/// A foto vira bloco de imagem, reduzida como os anexos do dono; o áudio vira texto por `transcribe`
/// (`transcription::routes::transcribe_here` no servidor).
pub(crate) async fn reply<T, F>(media: Media, transcribe: T) -> Result<CallToolResult, Refused>
where
    T: FnOnce(bytes::Bytes, String) -> F,
    F: Future<Output = Result<Transcription, TranscriptionError>>,
{
    let Media { mut file, kind, name } = media;
    match kind {
        MediaKind::Image => {
            let mime = match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
                Some("png") => "image/png",
                Some("gif") => "image/gif",
                Some("webp") => "image/webp",
                _ => "image/jpeg",
            };
            let block = image_block(file, mime, true).map_err(|skip| match skip {
                ImageSkip::TooLarge(size) => too_large(size, crate::runtime::local_policy::IMAGE_CAP),
                ImageSkip::Unreadable(e) => Refused::new("assistant_media_unreadable", format!("A foto não abre: {}.", e.kind())),
            })?;
            let source = &block["source"];
            let (data, mime) = (source["data"].as_str().unwrap_or_default(), source["media_type"].as_str().unwrap_or(mime));
            Ok(CallToolResult::success(vec![ContentBlock::image(data, mime)]))
        }
        MediaKind::Audio => {
            let mut data = Vec::new();
            // O arquivo pode ter crescido depois da conferência do tamanho.
            file.by_ref().take(MEDIA_MAX + 1).read_to_end(&mut data)
                .map_err(|e| Refused::new("assistant_media_unreadable", format!("O áudio não abre: {}.", e.kind())))?;
            if data.len() as u64 > MEDIA_MAX {
                return Err(too_large(data.len() as u64, MEDIA_MAX));
            }
            let heard = transcribe(bytes::Bytes::from(data), name).await.map_err(|e| Refused {
                message: format!("O áudio não foi transcrito ({}). Diga ao dono que não deu para ouvir este áudio.", e.detail),
                code: e.code,
            })?;
            Ok(dict(json!({"transcript": heard.text, "provider": heard.provider})))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let dir = media_dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        (home, dir)
    }

    fn refused(dir: &Path, path: &str) -> String {
        open(dir, path).unwrap_err().code
    }

    fn png() -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbImage::new(4, 4).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn the_media_folder_is_the_whatsapp_package_one() {
        assert_eq!(media_dir(Path::new("/h")), Path::new("/h/.hangar/whatsapp/media"));
    }

    #[test]
    fn a_path_outside_the_folder_is_refused_even_through_dot_dot() {
        let (home, dir) = folder();
        let outside = home.path().join("segredo.jpg");
        std::fs::write(&outside, png()).unwrap();
        assert_eq!(refused(&dir, outside.to_str().unwrap()), "assistant_media_outside");
        assert_eq!(refused(&dir, "../../../segredo.jpg"), "assistant_media_outside");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_pointing_outside_is_refused() {
        let (home, dir) = folder();
        let outside = home.path().join("segredo.jpg");
        std::fs::write(&outside, png()).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("foto.jpg")).unwrap();
        assert_eq!(refused(&dir, dir.join("foto.jpg").to_str().unwrap()), "assistant_media_outside");
        // Dentro da pasta, mas o arquivo de verdade não é mídia.
        std::fs::write(dir.join("nota.txt"), "x").unwrap();
        std::os::unix::fs::symlink(dir.join("nota.txt"), dir.join("nota.jpg")).unwrap();
        assert_eq!(refused(&dir, dir.join("nota.jpg").to_str().unwrap()), "assistant_media_kind");
    }

    #[test]
    fn an_extension_off_the_list_is_refused() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("doc.pdf"), "x").unwrap();
        assert_eq!(refused(&dir, dir.join("doc.pdf").to_str().unwrap()), "assistant_media_kind");
        assert_eq!(refused(&dir, "/etc/passwd"), "assistant_media_kind");
    }

    #[test]
    fn a_file_above_the_cap_is_refused() {
        let (_home, dir) = folder();
        let big = std::fs::File::create(dir.join("longo.ogg")).unwrap();
        big.set_len(MEDIA_MAX + 1).unwrap();
        let error = open(&dir, dir.join("longo.ogg").to_str().unwrap()).unwrap_err();
        assert_eq!((error.code.as_str(), error.message.as_str()), ("assistant_media_too_large", "O arquivo tem 26 MB; o teto é 25 MB."));
    }

    #[tokio::test]
    async fn a_photo_becomes_an_image_block_and_never_calls_the_transcription() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("foto.png"), png()).unwrap();
        let called = AtomicBool::new(false);
        let media = open(&dir, "foto.png").unwrap();
        let result = reply(media, |_, _| {
            called.store(true, Ordering::SeqCst);
            async { Err(TranscriptionError { status: 500, code: "x".into(), detail: "x".into() }) }
        })
        .await
        .unwrap();
        assert!(!called.load(Ordering::SeqCst));
        let ContentBlock::Image(image) = &result.content[0] else { panic!("esperava imagem: {:?}", result.content) };
        assert_eq!(image.mime_type, "image/png");
        assert!(!image.data.is_empty());
    }

    #[tokio::test]
    async fn an_audio_goes_to_the_transcription_and_comes_back_as_text() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.ogg"), b"OggS-audio").unwrap();
        let media = open(&dir, dir.join("voz.ogg").to_str().unwrap()).unwrap();
        let result = reply(media, |bytes, name| async move {
            assert_eq!((&bytes[..], name.as_str()), (&b"OggS-audio"[..], "voz.ogg"));
            Ok(Transcription { text: "baixa o preço para 90".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(result.structured_content, Some(json!({"transcript": "baixa o preço para 90", "provider": "Whisper"})));
    }

    #[tokio::test]
    async fn a_failed_transcription_keeps_its_code() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.m4a"), b"audio").unwrap();
        let media = open(&dir, "voz.m4a").unwrap();
        let error = reply(media, |_, _| async {
            Err(TranscriptionError { status: 503, code: "transcription_not_configured".into(), detail: "Nenhum serviço configurado".into() })
        })
        .await
        .unwrap_err();
        assert_eq!(error.code, "transcription_not_configured");
        assert!(error.message.contains("Nenhum serviço configurado"), "{}", error.message);
    }
}
