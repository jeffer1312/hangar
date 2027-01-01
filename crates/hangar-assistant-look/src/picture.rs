//! As imagens que a pessoa envia: tipo pelo conteúdo, limites ao decodificar e redução.
use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, ImageResult, Limits};

use crate::store::LookError;

/// Teto do arquivo enviado.
pub const MAX_IMAGE_BYTES: usize = 10 << 20;
/// O lado maior da imagem guardada.
pub const MAX_IMAGE_SIDE: u32 = 2048;

// Arquivo pequeno no disco e enorme na memória.
const MAX_DECODE_SIDE: u32 = 16384;
const MAX_DECODE_BYTES: u64 = 256 << 20;
const JPEG_QUALITY: u8 = 88;

/// Uma imagem pronta para gravar, com a extensão do formato dela.
pub(crate) struct Picture {
    pub(crate) bytes: Vec<u8>,
    pub(crate) extension: &'static str,
}

/// O tipo do conteúdo, entre os aceitos.
pub(crate) fn media(bytes: &[u8]) -> Option<&'static str> {
    Some(match accepted(bytes)? {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        _ => "image/webp",
    })
}

/// Confere a imagem inteira e a reduz a `MAX_IMAGE_SIDE`. A que já cabe fica com os bytes que vieram.
pub(crate) fn prepare(bytes: Vec<u8>) -> Result<Picture, LookError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(LookError::ImageTooLarge);
    }
    let format = accepted(&bytes).ok_or(LookError::ImageUnsupported)?;
    let (image, orientation) = decode(&bytes, format).map_err(refused)?;
    if orientation == Orientation::NoTransforms && image.width().max(image.height()) <= MAX_IMAGE_SIDE {
        let extension = match format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            _ => "webp",
        };
        return Ok(Picture { bytes, extension });
    }
    shrink(image, orientation).map_err(refused)
}

fn accepted(bytes: &[u8]) -> Option<ImageFormat> {
    image::guess_format(bytes).ok().filter(|format| matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP))
}

fn decode(bytes: &[u8], format: ImageFormat) -> ImageResult<(DynamicImage, Orientation)> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    // Só o decodificador de PNG respeita `max_alloc`; o JPEG e o WebP precisam da reserva aqui.
    limits.reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    Ok((DynamicImage::from_decoder(decoder)?, orientation))
}

/// A recodificação descarta o EXIF, então a rotação dele vai para os pixels.
fn shrink(mut image: DynamicImage, orientation: Orientation) -> ImageResult<Picture> {
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > MAX_IMAGE_SIDE {
        image = image.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, FilterType::Triangle);
    }
    let mut bytes = Vec::new();
    if image.color().has_alpha() {
        image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
        Ok(Picture { bytes, extension: "png" })
    } else {
        JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY).encode_image(&image.to_rgb8())?;
        Ok(Picture { bytes, extension: "jpg" })
    }
}

fn refused(error: ImageError) -> LookError {
    if matches!(error, ImageError::Limits(_)) { LookError::ImageTooLarge } else { LookError::ImageUnsupported }
}
