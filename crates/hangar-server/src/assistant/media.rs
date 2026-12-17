//! `assistant_media`: a foto ou o áudio que uma mensagem do WhatsApp trouxe. O caminho vem do modelo, que já leu
//! texto de terceiros: só abre arquivo da pasta de mídia do pacote WhatsApp desta máquina, na lista fechada de extensões
//! e até `MEDIA_MAX`.
use std::fs::File;
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine;
use hangar_assistant::media::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, MediaKind, media_kind};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use crate::mcp::tools::dict;
use crate::runtime::local_policy::{IMAGE_CAP, ImageSkip, image_bytes, image_mime};
use crate::transcription::model::{Transcription, TranscriptionError};

/// O áudio do WhatsApp passa folgado; mais que isso não é mensagem de voz.
pub(crate) const MEDIA_MAX: u64 = 25 * 1024 * 1024;

/// Por que a mídia não chegou ao modelo: o código vai para a telemetria e, com a frase, para o modelo.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MediaError {
    /// O arquivo não abre por aqui: fora da pasta, de outro tipo, grande demais ou ilegível.
    Refused { code: &'static str, message: String },
    /// O áudio abriu, mas a transcrição falhou; o código e o detalhe são os dela (`transcription_not_configured`, ...).
    NotTranscribed { code: String, detail: String, message: String },
}

impl MediaError {
    fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self::Refused { code, message: message.into() }
    }

    pub(crate) fn code(&self) -> &str {
        match self {
            Self::Refused { code, .. } => *code,
            Self::NotTranscribed { code, .. } => code.as_str(),
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Refused { message, .. } | Self::NotTranscribed { message, .. } => message,
        }
    }

    /// O motivo que o fim da rodada mostra ao dono ("Não consegui ler whatsapp: …"); `message` fala com o modelo.
    pub(crate) fn owner_reason(&self) -> String {
        match self {
            Self::Refused { message, .. } => message.clone(),
            Self::NotTranscribed { detail, .. } => format!("o áudio não foi transcrito ({detail})"),
        }
    }
}

/// A pasta `media` do pacote WhatsApp (`hangar_whatsapp::install::Paths::data`).
pub(crate) fn media_dir(home: &Path) -> PathBuf {
    hangar_whatsapp::install::Paths::new(home).data.join("media")
}

/// O arquivo conferido e aberto.
#[derive(Debug)]
pub(crate) enum Media {
    Image { file: File, mime: &'static str },
    Audio { file: File, name: String },
}

/// Confere o caminho e abre: extensão da lista, dentro de `dir` depois de resolver symlink e `..`, arquivo comum até
/// `IMAGE_CAP` (foto) ou `MEDIA_MAX` (áudio).
pub(crate) fn open(dir: &Path, path: &str) -> Result<Media, MediaError> {
    let kinds = || MediaError::refused("assistant_media_kind",
        format!("Só abre foto ({}) ou áudio ({}).", IMAGE_EXTENSIONS.join(", "), AUDIO_EXTENSIONS.join(", ")));
    let path = path.trim();
    if media_kind(path).is_none() {
        return Err(kinds());
    }
    let root = dir.canonicalize().map_err(|_| MediaError::refused("assistant_media_missing", "Esta máquina não tem a pasta de mídia do WhatsApp."))?;
    let asked = Path::new(path);
    let real = if asked.is_absolute() { asked.to_path_buf() } else { root.join(asked) }
        .canonicalize()
        .map_err(|_| MediaError::refused("assistant_media_missing", "O arquivo não existe na pasta de mídia do WhatsApp."))?;
    if !real.starts_with(&root) {
        return Err(MediaError::refused("assistant_media_outside", "Só abre arquivo da pasta de mídia do WhatsApp desta máquina."));
    }
    // O symlink de dentro pode apontar para outro tipo: vale a extensão do arquivo de verdade.
    let kind = real.to_str().and_then(media_kind).ok_or_else(kinds)?;
    let unreadable = |e: std::io::Error| MediaError::refused("assistant_media_unreadable", format!("O arquivo não abre: {}.", e.kind()));
    let file = File::open(&real).map_err(unreadable)?;
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.is_file() {
        return Err(MediaError::refused("assistant_media_missing", "O caminho não é um arquivo."));
    }
    let cap = match kind {
        MediaKind::Image => IMAGE_CAP,
        MediaKind::Audio => MEDIA_MAX,
    };
    if meta.len() > cap {
        return Err(too_large(meta.len(), cap));
    }
    match kind {
        MediaKind::Image => Ok(Media::Image { file, mime: image_mime(&real).ok_or_else(kinds)? }),
        MediaKind::Audio => Ok(Media::Audio { file, name: transcription_name(&real) }),
    }
}

/// O nome que a transcrição recebe: a nuvem decide o formato pela extensão e só conhece o Ogg como `.ogg`.
fn transcription_name(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.rsplit_once('.') {
        Some((stem, extension)) if ["opus", "oga"].contains(&extension.to_ascii_lowercase().as_str()) => format!("{stem}.ogg"),
        _ => name,
    }
}

fn too_large(size: u64, cap: u64) -> MediaError {
    let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
    MediaError::refused("assistant_media_too_large", format!("O arquivo tem {} MB; o teto é {} MB.", mb(size), mb(cap)))
}

/// O que sai do disco: a foto reduzida como os anexos do dono, ou os bytes do áudio.
enum Loaded {
    Image { data: Vec<u8>, mime: &'static str },
    Audio { data: Vec<u8>, name: String },
}

/// Lê o arquivo aberto; bloqueia, roda em `spawn_blocking`.
fn load(media: Media) -> Result<Loaded, MediaError> {
    match media {
        Media::Image { file, mime } => {
            let (data, mime) = image_bytes(file, mime, true).map_err(|skip| match skip {
                ImageSkip::TooLarge(size) => too_large(size, IMAGE_CAP),
                ImageSkip::Unreadable(e) => MediaError::refused("assistant_media_unreadable", format!("A foto não abre: {}.", e.kind())),
            })?;
            Ok(Loaded::Image { data, mime })
        }
        Media::Audio { mut file, name } => {
            let mut data = Vec::new();
            // O arquivo pode ter crescido depois da conferência do tamanho.
            file.by_ref().take(MEDIA_MAX + 1).read_to_end(&mut data)
                .map_err(|e| MediaError::refused("assistant_media_unreadable", format!("O áudio não abre: {}.", e.kind())))?;
            if data.len() as u64 > MEDIA_MAX {
                return Err(too_large(data.len() as u64, MEDIA_MAX));
            }
            Ok(Loaded::Audio { data, name })
        }
    }
}

/// Confere, abre e lê `path` fora do runtime async; só a transcrição (`transcription::routes::transcribe_here` no
/// servidor) espera aqui. A foto vira bloco de imagem; o áudio, texto.
pub(crate) async fn reply<T, F>(dir: PathBuf, path: String, transcribe: T) -> Result<CallToolResult, MediaError>
where
    T: FnOnce(bytes::Bytes, String) -> F,
    F: Future<Output = Result<Transcription, TranscriptionError>>,
{
    let loaded = tokio::task::spawn_blocking(move || open(&dir, &path).and_then(load))
        .await
        .map_err(|e| MediaError::refused("assistant_media_unreadable", format!("A leitura do arquivo caiu: {e}.")))??;
    match loaded {
        Loaded::Image { data, mime } => {
            let data = base64::engine::general_purpose::STANDARD.encode(data);
            Ok(CallToolResult::success(vec![ContentBlock::image(data, mime)]))
        }
        Loaded::Audio { data, name } => {
            let heard = transcribe(bytes::Bytes::from(data), name).await.map_err(|e| MediaError::NotTranscribed {
                message: format!("O áudio não foi transcrito ({}). Diga ao dono que não deu para ouvir este áudio.", e.detail),
                code: e.code,
                detail: e.detail,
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
        open(dir, path).unwrap_err().code().to_owned()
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
        // A nuvem recusa AAC e AMR soltos, e a transcrição só converte no provedor local.
        for name in ["voz.aac", "voz.amr"] {
            std::fs::write(dir.join(name), "x").unwrap();
            assert_eq!(refused(&dir, name), "assistant_media_kind", "{name}");
        }
    }

    #[test]
    fn a_file_above_the_cap_is_refused() {
        let (_home, dir) = folder();
        let big = std::fs::File::create(dir.join("longo.ogg")).unwrap();
        big.set_len(MEDIA_MAX + 1).unwrap();
        let error = open(&dir, dir.join("longo.ogg").to_str().unwrap()).unwrap_err();
        assert_eq!((error.code(), error.message()), ("assistant_media_too_large", "O arquivo tem 26 MB; o teto é 25 MB."));
    }

    #[test]
    fn a_photo_above_the_image_cap_is_refused_on_open() {
        let (_home, dir) = folder();
        let big = std::fs::File::create(dir.join("grande.jpg")).unwrap();
        big.set_len(crate::runtime::local_policy::IMAGE_CAP + 1).unwrap();
        let error = open(&dir, "grande.jpg").unwrap_err();
        assert_eq!((error.code(), error.message()), ("assistant_media_too_large", "O arquivo tem 6 MB; o teto é 5 MB."));
    }

    #[tokio::test]
    async fn a_photo_becomes_an_image_block_and_never_calls_the_transcription() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("foto.png"), png()).unwrap();
        let called = AtomicBool::new(false);
        let result = reply(dir, "foto.png".into(), |_, _| {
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
        let path = dir.join("voz.ogg").to_str().unwrap().to_owned();
        let result = reply(dir, path, |bytes, name| async move {
            assert_eq!((&bytes[..], name.as_str()), (&b"OggS-audio"[..], "voz.ogg"));
            Ok(Transcription { text: "baixa o preço para 90".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(result.structured_content, Some(json!({"transcript": "baixa o preço para 90", "provider": "Whisper"})));
    }

    #[tokio::test]
    async fn an_opus_voice_note_goes_to_the_transcription_named_ogg() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.OPUS"), b"OggS-audio").unwrap();
        let result = reply(dir, "voz.OPUS".into(), |_, name| async move {
            assert_eq!(name, "voz.ogg");
            Ok(Transcription { text: "oi".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(result.structured_content, Some(json!({"transcript": "oi", "provider": "Whisper"})));
    }

    #[tokio::test]
    async fn a_failed_transcription_keeps_its_code() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.m4a"), b"audio").unwrap();
        let error = reply(dir, "voz.m4a".into(), |_, _| async {
            Err(TranscriptionError { status: 503, code: "transcription_not_configured".into(), detail: "Nenhum serviço configurado".into() })
        })
        .await
        .unwrap_err();
        assert_eq!(error.owner_reason(), "o áudio não foi transcrito (Nenhum serviço configurado)");
        let MediaError::NotTranscribed { code, message, .. } = error else { panic!("esperava falha da transcrição: {error:?}") };
        assert_eq!(code, "transcription_not_configured");
        assert!(message.contains("Nenhum serviço configurado"), "{message}");
    }
}
