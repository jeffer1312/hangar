//! A mídia do WhatsApp que a rodada pode abrir (`assistant_media`): a lista fechada de extensões, por tipo.

/// O que o arquivo é, pela extensão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Audio,
}

/// O modelo vê a foto como imagem; fora destas, não abre.
pub const IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];
/// O áudio vira texto pela transcrição; fora destas, não abre.
pub const AUDIO_EXTENSIONS: [&str; 9] = ["ogg", "opus", "oga", "m4a", "mp3", "wav", "aac", "amr", "webm"];

/// O tipo pela extensão do caminho, sem diferenciar maiúsculas; fora da lista é `None`.
#[must_use]
pub fn media_kind(path: &str) -> Option<MediaKind> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    let extension = extension.to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Image)
    } else if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Audio)
    } else {
        None
    }
}
