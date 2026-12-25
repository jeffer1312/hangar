//! `assistant_media`: a foto ou o áudio que uma mensagem do WhatsApp ou do Slack trouxe. O caminho vem do modelo, que já
//! leu texto de terceiros: do WhatsApp só abre arquivo da pasta de mídia do pacote desta máquina; do Slack, o anexo pelo id
//! que as leituras devolveram. Nos dois, a lista fechada de extensões e o teto por tipo.
use std::fs::File;
use std::future::Future;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use base64::Engine;
use hangar_assistant::media::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, MediaKind, media_kind};
use hangar_integrations::{IntegrationConfig, McpClientManager, SlackFileError, SlackFileMeta};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use crate::mcp::tools::dict;
use crate::runtime::local_policy::{IMAGE_CAP, ImageSkip, image_bytes, image_mime, shrunk};
use crate::transcription::model::{ERROR_CODES, Transcription, TranscriptionError};

/// A fonte que a mídia que não abriu deixa sem ler, como o fim da rodada a nomeia.
const MEDIA_SOURCE: &str = "whatsapp";
/// O áudio do WhatsApp passa folgado; mais que isso não é mensagem de voz.
pub(crate) const MEDIA_MAX: u64 = 25 * 1024 * 1024;

/// Por que a mídia não chegou ao modelo: o código vai para a telemetria e, com a frase, para o modelo.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MediaError {
    /// O arquivo não abre por aqui: fora da pasta, de outro tipo, grande demais ou ilegível. `io` é o erro do disco,
    /// quando foi ele que recusou.
    Refused { code: &'static str, message: String, io: Option<std::io::ErrorKind> },
    /// O áudio abriu, mas a transcrição falhou; o código e o detalhe são os dela (`transcription_not_configured`, ...),
    /// ou `assistant_media_empty_transcript` quando ela veio sem texto.
    NotTranscribed { code: String, detail: String, message: String },
}

impl MediaError {
    fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self::Refused { code, message: message.into(), io: None }
    }

    fn refused_io(code: &'static str, message: impl Into<String>, error: &std::io::Error) -> Self {
        Self::Refused { code, message: message.into(), io: Some(error.kind()) }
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
            Self::Refused { message, .. } => {
                let mut chars = message.chars();
                chars.next().map_or_else(String::new, |first| first.to_lowercase().chain(chars).collect())
            }
            Self::NotTranscribed { detail, .. } => format!("o áudio não foi transcrito ({detail})"),
        }
    }
}

/// O que o fim da rodada guarda da mídia: o arquivo que não foi lido (`unread`) deixa o WhatsApp sem ler até esse mesmo
/// arquivo (`file_key`) abrir depois; a recusa por extensão ou pasta é pedido errado do modelo, que a resposta já corrige.
pub(crate) fn note_read(assistant: &super::Assistant, round_id: &str, file: &str, outcome: Result<(), &MediaError>) {
    match outcome {
        Err(error) if unread(error.code()) => assistant.media_failed(round_id, MEDIA_SOURCE, file, &error.owner_reason()),
        Err(_) => {}
        Ok(()) => assistant.media_read(round_id, MEDIA_SOURCE, file),
    }
}

/// O arquivo que o pedido alcança: o de verdade quando existe (o apelido da pasta e o caminho relativo dão no mesmo).
/// O que ainda não existe (o arquivo, ou a pasta sem o WhatsApp) é o caminho que terá ao aparecer: a parte que existe
/// resolvida e o resto como pedido, para a falha de antes e a leitura de depois serem o mesmo arquivo.
pub(crate) fn file_key(dir: &Path, path: &str) -> String {
    let path = path.trim();
    let asked = Path::new(path);
    let full = if asked.is_absolute() { asked.to_path_buf() } else { dir.join(asked) };
    let parts: Vec<Component<'_>> = full.components().collect();
    for cut in (1..=parts.len()).rev() {
        let Ok(mut real) = parts[..cut].iter().collect::<PathBuf>().canonicalize() else { continue };
        for part in &parts[cut..] {
            match part {
                Component::ParentDir => {
                    real.pop();
                }
                Component::Normal(name) => real.push(name),
                _ => {}
            }
        }
        return real.to_string_lossy().into_owned();
    }
    path.to_owned()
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

fn kinds() -> MediaError {
    MediaError::refused("assistant_media_kind", format!("Só abre foto ({}) ou áudio ({}).", IMAGE_EXTENSIONS.join(", "), AUDIO_EXTENSIONS.join(", ")))
}

/// Confere o caminho e abre: extensão da lista, dentro de `dir` depois de resolver symlink e `..`, arquivo comum até
/// `IMAGE_CAP` (foto) ou `MEDIA_MAX` (áudio).
pub(crate) fn open(dir: &Path, path: &str) -> Result<Media, MediaError> {
    let path = path.trim();
    if media_kind(path).is_none() {
        return Err(kinds());
    }
    let root = dir.canonicalize().map_err(|e| MediaError::refused_io("assistant_media_missing", "Esta máquina não tem a pasta de mídia do WhatsApp.", &e))?;
    let asked = Path::new(path);
    let real = if asked.is_absolute() { asked.to_path_buf() } else { root.join(asked) }
        .canonicalize()
        .map_err(|e| MediaError::refused_io("assistant_media_missing", "O arquivo não existe na pasta de mídia do WhatsApp.", &e))?;
    if !real.starts_with(&root) {
        return Err(MediaError::refused("assistant_media_outside", "Só abre arquivo da pasta de mídia do WhatsApp desta máquina."));
    }
    // O symlink de dentro pode apontar para outro tipo: vale a extensão do arquivo de verdade.
    let kind = real.to_str().and_then(media_kind).ok_or_else(kinds)?;
    let unreadable = |e: std::io::Error| MediaError::refused_io("assistant_media_unreadable", format!("O arquivo não abre: {}.", e.kind()), &e);
    // Antes de abrir: abrir um FIFO ou dispositivo prende a thread.
    let meta = std::fs::metadata(&real).map_err(unreadable)?;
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
    let file = File::open(&real).map_err(unreadable)?;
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

pub(crate) fn not_installed() -> MediaError {
    MediaError::refused("assistant_media_not_installed", "O WhatsApp não está instalado nesta máquina: a mídia dele não abre.")
}

/// A transcrição veio sem texto.
const EMPTY_TRANSCRIPT: &str = "assistant_media_empty_transcript";

/// O arquivo certo que não abriu: grande demais, ilegível, sem o WhatsApp instalado, ou o anexo que o Slack não entregou.
const UNREAD_REFUSALS: [&str; 5] = ["assistant_media_too_large", "assistant_media_unreadable", "assistant_media_not_installed",
    "assistant_media_slack_login", "assistant_media_slack_failed"];

/// O código do erro de `assistant_media` diz que a mídia ficou sem ler: a transcrição falhou (`ERROR_CODES`) ou o
/// arquivo pedido não abriu (`UNREAD_REFUSALS`). A extensão fora da lista, o caminho fora da pasta, o argumento inválido
/// e qualquer outra falha são pedido errado do modelo.
pub(crate) fn unread(code: &str) -> bool {
    code == EMPTY_TRANSCRIPT || ERROR_CODES.contains(&code) || UNREAD_REFUSALS.contains(&code)
}

fn not_transcribed(code: String, detail: String) -> MediaError {
    MediaError::NotTranscribed {
        message: format!("O áudio não foi transcrito ({detail}). Diga ao dono que não deu para ouvir este áudio."),
        code,
        detail,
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
                ImageSkip::Unreadable(e) => MediaError::refused_io("assistant_media_unreadable", format!("A foto não abre: {}.", e.kind()), &e),
            })?;
            Ok(Loaded::Image { data, mime })
        }
        Media::Audio { mut file, name } => {
            let mut data = Vec::new();
            // O arquivo pode ter crescido depois da conferência do tamanho.
            file.by_ref().take(MEDIA_MAX + 1).read_to_end(&mut data)
                .map_err(|e| MediaError::refused_io("assistant_media_unreadable", format!("O áudio não abre: {}.", e.kind()), &e))?;
            if data.len() as u64 > MEDIA_MAX {
                return Err(too_large(data.len() as u64, MEDIA_MAX));
            }
            Ok(Loaded::Audio { data, name })
        }
    }
}

/// Confere, abre e lê `path` fora do runtime async; só a transcrição (`transcription::routes::transcribe_here` no
/// servidor) espera aqui. A foto vira bloco de imagem; o áudio, texto; com o tipo do arquivo que abriu.
pub(crate) async fn reply<T, F>(dir: PathBuf, path: String, transcribe: T) -> Result<(MediaKind, CallToolResult), MediaError>
where
    T: FnOnce(bytes::Bytes, String) -> F,
    F: Future<Output = Result<Transcription, TranscriptionError>>,
{
    let loaded = tokio::task::spawn_blocking(move || open(&dir, &path).and_then(load))
        .await
        .map_err(|e| MediaError::refused("assistant_media_unreadable", format!("A leitura do arquivo caiu: {e}.")))??;
    answer(loaded, transcribe).await
}

/// O nome que decide o tipo do anexo do Slack: o dele, ou com a extensão do `filetype` quando o nome não tem uma da lista
/// (a gravação de voz do Slack pode vir sem extensão).
fn slack_name(meta: &SlackFileMeta) -> String {
    if media_kind(&meta.name).is_some() {
        return meta.name.clone();
    }
    let stem = meta.name.rsplit_once('.').map_or(meta.name.as_str(), |(stem, _)| stem);
    format!("{}.{}", if stem.is_empty() { "arquivo" } else { stem }, meta.filetype.to_ascii_lowercase())
}

/// O teto do download pelo tipo; `None`: não é foto nem áudio da lista, e nada é baixado. A foto baixa até o teto do
/// áudio porque a do celular passa dos 5 MB: ela é reduzida antes de chegar ao modelo, e o `IMAGE_CAP` vale depois.
fn slack_cap(meta: &SlackFileMeta) -> Option<u64> {
    media_kind(&slack_name(meta)).map(|_| MEDIA_MAX)
}

/// Texto de terceiro (nome, tipo) na mensagem: uma linha só e curta.
fn shown(text: &str) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let cut: String = line.chars().take(60).collect();
    if cut.len() < line.len() { format!("{cut}…") } else { cut }
}

/// O formato que os bytes da foto mostram; `None` fora dos que o modelo vê.
fn image_format_mime(data: &[u8]) -> Option<&'static str> {
    match image::guess_format(data).ok()? {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Gif => Some("image/gif"),
        image::ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

fn slack_error(error: SlackFileError) -> MediaError {
    match error {
        SlackFileError::NotAccepted(meta) => MediaError::refused("assistant_media_kind", format!("O anexo {} ({}) não é foto ({}) nem áudio ({}).",
            shown(&meta.name), shown(&meta.mimetype), IMAGE_EXTENSIONS.join(", "), AUDIO_EXTENSIONS.join(", "))),
        SlackFileError::NotFound => MediaError::refused("assistant_media_missing", "O Slack não tem este anexo: o file_id está errado ou o arquivo foi apagado."),
        SlackFileError::Hidden => MediaError::refused("assistant_media_slack_hidden",
            "O plano gratuito do Slack esconde este anexo (arquivo antigo): ele não abre. Não tente de novo."),
        SlackFileError::TooLarge { size, max } => too_large(size, max),
        SlackFileError::Login(error) => MediaError::refused("assistant_media_slack_login",
            format!("O login do Slack caiu ({error}). Diga ao dono para entrar de novo no Slack em Integrações.")),
        SlackFileError::Failed(reason) => MediaError::refused("assistant_media_slack_failed", format!("O Slack não entregou o arquivo: {reason}.")),
    }
}

/// O anexo `file_id` do Slack `config`, conferido e baixado como o arquivo do disco: a foto reduzida vira imagem, o áudio
/// vai à transcrição.
pub(crate) async fn slack_reply<T, F>(clients: &McpClientManager, config: &IntegrationConfig, file_id: &str, transcribe: T)
    -> Result<(MediaKind, CallToolResult), MediaError>
where
    T: FnOnce(bytes::Bytes, String) -> F,
    F: Future<Output = Result<Transcription, TranscriptionError>>,
{
    let file = clients.slack_file(config, file_id, slack_cap).await.map_err(slack_error)?;
    let name = slack_name(&file.meta);
    let loaded = match media_kind(&name).ok_or_else(kinds)? {
        MediaKind::Image => {
            let mime = image_mime(Path::new(&name)).ok_or_else(kinds)?;
            // O nome vem de terceiro: vale o que os bytes mostram.
            if image_format_mime(&file.data) != Some(mime) {
                return Err(MediaError::refused("assistant_media_kind", format!("O anexo {} não é a imagem {mime} que o nome diz.", shown(&file.meta.name))));
            }
            let size = file.data.len() as u64;
            let (data, mime) = tokio::task::spawn_blocking(move || shrunk(file.data, mime)).await
                .map_err(|e| MediaError::refused("assistant_media_unreadable", format!("A foto não abre: {e}.")))?;
            if data.len() as u64 > IMAGE_CAP {
                return Err(too_large(size, IMAGE_CAP));
            }
            Loaded::Image { data, mime }
        }
        MediaKind::Audio => Loaded::Audio { data: file.data, name: transcription_name(Path::new(&name)) },
    };
    answer(loaded, transcribe).await
}

/// A mídia lida vira resposta: a foto, bloco de imagem; o áudio, o texto da transcrição.
async fn answer<T, F>(loaded: Loaded, transcribe: T) -> Result<(MediaKind, CallToolResult), MediaError>
where
    T: FnOnce(bytes::Bytes, String) -> F,
    F: Future<Output = Result<Transcription, TranscriptionError>>,
{
    match loaded {
        Loaded::Image { data, mime } => {
            let data = base64::engine::general_purpose::STANDARD.encode(data);
            Ok((MediaKind::Image, CallToolResult::success(vec![ContentBlock::image(data, mime)])))
        }
        Loaded::Audio { data, name } => {
            let heard = transcribe(bytes::Bytes::from(data), name).await.map_err(|e| not_transcribed(e.code, e.detail))?;
            // Texto vazio não é o que a pessoa disse: o modelo concluiria "o áudio não pede nada".
            if heard.text.trim().is_empty() {
                return Err(not_transcribed(EMPTY_TRANSCRIPT.into(), "a transcrição veio vazia".into()));
            }
            Ok((MediaKind::Audio, dict(json!({"transcript": heard.text, "provider": heard.provider}))))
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

    fn meta(name: &str, filetype: &str) -> SlackFileMeta {
        SlackFileMeta { name: name.into(), mimetype: String::new(), filetype: filetype.into(), size: 1 }
    }

    #[test]
    fn a_slack_attachment_takes_its_kind_from_the_name_or_the_slack_filetype() {
        assert_eq!(slack_name(&meta("Foto.PNG", "png")), "Foto.PNG");
        assert_eq!(slack_name(&meta("audio_message", "m4a")), "audio_message.m4a", "a gravação de voz sem extensão");
        assert_eq!(slack_name(&meta("Recording.mp4", "webm")), "Recording.webm");
        assert_eq!((slack_cap(&meta("a.jpg", "jpg")), slack_cap(&meta("voz", "m4a"))), (Some(MEDIA_MAX), Some(MEDIA_MAX)), "a foto grande baixa e é reduzida");
        assert_eq!(slack_cap(&meta("contrato.pdf", "pdf")), None, "fora da lista não baixa");
        let error = slack_error(SlackFileError::TooLarge { size: 6 * 1024 * 1024, max: IMAGE_CAP });
        assert_eq!((error.code(), error.message()), ("assistant_media_too_large", "O arquivo tem 6 MB; o teto é 5 MB."));
        assert!(unread(slack_error(SlackFileError::Failed("missing_scope".into())).code()), "o anexo que o Slack não entregou fica sem ler");
        assert!(!unread(slack_error(SlackFileError::NotAccepted(meta("a.pdf", "pdf"))).code()), "tipo errado é pedido errado do modelo");
        for wrong in [SlackFileError::NotFound, SlackFileError::Hidden] {
            assert!(!unread(slack_error(wrong).code()), "id errado ou arquivo escondido não deixa o Slack sem ler");
        }
        let long = slack_error(SlackFileError::NotAccepted(SlackFileMeta { name: format!("a\nb{}", "x".repeat(100)), ..meta("", "") }));
        assert!(!long.message().contains('\n') && long.message().contains('…'), "{}", long.message());
    }

    #[test]
    fn a_slack_photo_must_be_what_its_bytes_say_and_the_audio_name_has_no_folder() {
        assert_eq!(image_format_mime(&png()), Some("image/png"));
        assert_eq!(image_format_mime(b"<html>entrar</html>"), None);
        assert_eq!(transcription_name(Path::new(&slack_name(&meta("../../etc/voz.m4a", "m4a")))), "voz.m4a");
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
        let (kind, result) = reply(dir, "foto.png".into(), |_, _| {
            called.store(true, Ordering::SeqCst);
            async { Err(TranscriptionError { status: 500, code: "x".into(), detail: "x".into() }) }
        })
        .await
        .unwrap();
        assert_eq!(kind, MediaKind::Image);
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
        let (kind, result) = reply(dir, path, |bytes, name| async move {
            assert_eq!((&bytes[..], name.as_str()), (&b"OggS-audio"[..], "voz.ogg"));
            Ok(Transcription { text: "baixa o preço para 90".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(kind, MediaKind::Audio);
        assert_eq!(result.structured_content, Some(json!({"transcript": "baixa o preço para 90", "provider": "Whisper"})));
    }

    #[tokio::test]
    async fn an_opus_voice_note_goes_to_the_transcription_named_ogg() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.OPUS"), b"OggS-audio").unwrap();
        let (_, result) = reply(dir, "voz.OPUS".into(), |_, name| async move {
            assert_eq!(name, "voz.ogg");
            Ok(Transcription { text: "oi".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(result.structured_content, Some(json!({"transcript": "oi", "provider": "Whisper"})));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_kind_is_the_one_of_the_file_that_opened_not_of_the_name_asked() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.ogg"), b"OggS-audio").unwrap();
        std::os::unix::fs::symlink(dir.join("voz.ogg"), dir.join("foto.jpg")).unwrap();
        let (kind, _) = reply(dir, "foto.jpg".into(), |_, _| async {
            Ok(Transcription { text: "oi".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap();
        assert_eq!(kind, MediaKind::Audio, "o áudio ouvido pelo apelido .jpg é o que apaga a falha");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_opening_it() {
        let (_home, dir) = folder();
        let fifo = std::ffi::CString::new(dir.join("voz.ogg").to_str().unwrap()).unwrap();
        // SAFETY: caminho terminado em zero, vivo durante a chamada.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        // Abrir o FIFO para leitura esperaria quem escreve: a recusa vem antes.
        assert_eq!(refused(&dir, "voz.ogg"), "assistant_media_missing");
    }

    #[test]
    fn a_disk_refusal_carries_its_error_kind() {
        let (_home, dir) = folder();
        let MediaError::Refused { code, io, .. } = open(&dir, "nao-existe.ogg").unwrap_err() else { panic!("esperava recusa") };
        assert_eq!((code, io), ("assistant_media_missing", Some(std::io::ErrorKind::NotFound)));
        let MediaError::Refused { io, .. } = open(&dir, "doc.pdf").unwrap_err() else { panic!("esperava recusa") };
        assert_eq!(io, None, "recusa pela regra não é erro do disco");
    }

    #[tokio::test]
    async fn an_empty_transcription_is_not_heard() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.ogg"), b"OggS-audio").unwrap();
        let error = reply(dir, "voz.ogg".into(), |_, _| async {
            Ok(Transcription { text: " \n ".into(), provider: "Whisper".into(), kind: "whisper", aviso: None })
        })
        .await
        .unwrap_err();
        assert_eq!(error.code(), "assistant_media_empty_transcript");
        assert_eq!(error.owner_reason(), "o áudio não foi transcrito (a transcrição veio vazia)");
    }

    #[test]
    fn only_the_same_file_opening_later_clears_its_failure() {
        let assistant = crate::assistant::Assistant::default();
        assistant.begin_round("r", hangar_api::assistant::RoundTrigger::Schedule);
        let failures = || assistant.writes("r").unwrap().read_failures;
        let wrong_path = MediaError::refused("assistant_media_kind", "x");
        note_read(&assistant, "r", "/m/doc.pdf", Err(&wrong_path));
        assert!(failures().is_empty(), "pedido errado do modelo não é fonte sem ler");
        let unheard = not_transcribed("transcription_not_configured".into(), "sem serviço".into());
        note_read(&assistant, "r", "/m/a.ogg", Err(&unheard));
        assert_eq!(failures(), [("whatsapp".to_owned(), "o áudio não foi transcrito (sem serviço)".to_owned())]);
        note_read(&assistant, "r", "/m/c.jpg", Ok(()));
        note_read(&assistant, "r", "/m/b.ogg", Ok(()));
        assert_eq!(failures().len(), 1, "outro arquivo aberto não lê o que faltou");
        note_read(&assistant, "r", "/m/a.ogg", Ok(()));
        assert!(failures().is_empty());
    }

    #[test]
    fn a_file_too_large_unreadable_or_without_whatsapp_is_unread_and_a_wrong_request_is_not() {
        let (home, dir) = folder();
        std::fs::write(home.path().join("segredo.jpg"), png()).unwrap();
        let assistant = crate::assistant::Assistant::default();
        assistant.begin_round("r", hangar_api::assistant::RoundTrigger::Schedule);
        let failures = || assistant.writes("r").unwrap().read_failures;
        for wrong in [open(&dir, "doc.pdf").unwrap_err(), open(&dir, "../../../segredo.jpg").unwrap_err()] {
            assert!(!unread(wrong.code()), "{}", wrong.code());
            note_read(&assistant, "r", "x", Err(&wrong));
        }
        assert!(failures().is_empty());
        let unreadable = MediaError::refused("assistant_media_unreadable", "A foto não abre: PermissionDenied.");
        for (file, error) in [("/m/longo.ogg", too_large(MEDIA_MAX + 1, MEDIA_MAX)), ("/m/foto.jpg", unreadable), ("/m/voz.ogg", not_installed())] {
            assert!(unread(error.code()), "{}", error.code());
            note_read(&assistant, "r", file, Err(&error));
        }
        assert_eq!(failures(), [("whatsapp".to_owned(), "o WhatsApp não está instalado nesta máquina: a mídia dele não abre.".to_owned())]);
        // Cada arquivo segura a linha até abrir; o motivo que fica é o do último que falta.
        note_read(&assistant, "r", "/m/voz.ogg", Ok(()));
        assert_eq!(failures(), [("whatsapp".to_owned(), "a foto não abre: PermissionDenied.".to_owned())]);
        note_read(&assistant, "r", "/m/foto.jpg", Ok(()));
        note_read(&assistant, "r", "/m/longo.ogg", Ok(()));
        assert!(failures().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_key_is_the_real_file_whatever_the_name_asked() {
        let (_home, dir) = folder();
        std::fs::write(dir.join("voz.ogg"), b"OggS-audio").unwrap();
        std::os::unix::fs::symlink(dir.join("voz.ogg"), dir.join("apelido.ogg")).unwrap();
        let real = file_key(&dir, dir.join("voz.ogg").to_str().unwrap());
        assert_eq!(file_key(&dir, " voz.ogg "), real);
        assert_eq!(file_key(&dir, "apelido.ogg"), real);
        assert_ne!(file_key(&dir, "outro.ogg"), real);
        assert_eq!(file_key(&dir, "/sumiu/x.ogg"), "/sumiu/x.ogg", "sem arquivo, vale o caminho pedido");
    }

    #[test]
    fn a_file_asked_before_it_exists_has_the_key_it_gets_when_it_arrives() {
        let home = tempfile::tempdir().unwrap();
        let dir = media_dir(home.path());
        // Sem o WhatsApp, nem a pasta existe.
        let before = [file_key(&dir, "a.ogg"), file_key(&dir, "./a.ogg"), file_key(&dir, dir.join("a.ogg").to_str().unwrap())];
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.ogg"), b"OggS-audio").unwrap();
        let real = dir.join("a.ogg").canonicalize().unwrap().to_string_lossy().into_owned();
        assert_eq!(before, [real.clone(), real.clone(), real.clone()]);
        assert_eq!(file_key(&dir, "a.ogg"), real);
        assert_eq!(file_key(&dir, "./x/../a.ogg"), real);
    }

    #[test]
    fn only_a_transcription_code_or_a_file_that_did_not_open_is_unread() {
        let (_home, dir) = folder();
        let refusals = [refused(&dir, "doc.pdf"), refused(&dir, "nao-existe.ogg")];
        for code in refusals.iter().map(String::as_str).chain(["assistant_media_outside", "assistant_invalid_arguments", "internal_error", "mcp_tool_failed", ""]) {
            assert!(!unread(code), "{code}");
        }
        for code in [EMPTY_TRANSCRIPT].into_iter().chain(ERROR_CODES).chain(UNREAD_REFUSALS) {
            assert!(unread(code), "{code}");
        }
        assert!(!unread("transcription_fallback"), "a reserva transcreveu");
    }

    #[test]
    fn a_slack_attachment_that_opens_later_clears_only_its_own_failure() {
        let assistant = crate::assistant::Assistant::default();
        assistant.begin_round("r", hangar_api::assistant::RoundTrigger::Schedule);
        let failures = || assistant.writes("r").unwrap().read_failures;
        assistant.media_failed("r", "slack-app", "F1", "o login do Slack caiu");
        assistant.media_read("r", "slack-app", "F2");
        assert_eq!(failures(), [("slack-app".to_owned(), "o login do Slack caiu".to_owned())], "outro anexo não apaga");
        assistant.media_read("r", "slack-app", "F1");
        assert!(failures().is_empty(), "o mesmo anexo abriu depois");
        assistant.media_failed("r", "slack-app", "F1", "o login do Slack caiu");
        assistant.read_failed("r", "slack-app", "a busca caiu");
        assistant.media_read("r", "slack-app", "F1");
        assert_eq!(failures(), [("slack-app".to_owned(), "a busca caiu".to_owned())], "a busca que caiu depois fica");
    }

    #[test]
    fn a_local_whisper_failure_leaves_the_audio_unread() {
        let assistant = crate::assistant::Assistant::default();
        assistant.begin_round("r", hangar_api::assistant::RoundTrigger::Schedule);
        let missing = not_transcribed("whisper_executable_missing".into(), "sem o whisper-server".into());
        assert_eq!(missing.code(), "whisper_executable_missing", "o modelo recebe o código da transcrição");
        note_read(&assistant, "r", "/m/a.ogg", Err(&missing));
        assert_eq!(assistant.writes("r").unwrap().read_failures,
            [("whatsapp".to_owned(), "o áudio não foi transcrito (sem o whisper-server)".to_owned())]);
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
