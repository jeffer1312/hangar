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

/// Confere a imagem inteira e a reduz a `MAX_IMAGE_SIDE`. A que já cabe fica com os bytes que vieram.
pub(crate) fn prepare(bytes: Vec<u8>) -> Result<Picture, LookError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(LookError::ImageTooLarge);
    }
    let format = accepted(&bytes).ok_or(LookError::ImageUnsupported)?;
    let (image, orientation) = decode(&bytes, format).map_err(refused)?;
    if orientation == Orientation::NoTransforms && image.width().max(image.height()) <= MAX_IMAGE_SIDE {
        return Ok(Picture { bytes, extension: extension(format) });
    }
    shrink(image, orientation, MAX_IMAGE_BYTES).map_err(refused)
}

fn accepted(bytes: &[u8]) -> Option<ImageFormat> {
    image::guess_format(bytes).ok().filter(|format| matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP))
}

fn extension(format: ImageFormat) -> &'static str {
    format.extensions_str()[0]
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

/// A recodificação descarta o EXIF, então a rotação dele vai para os pixels. O PNG pode sair maior que o arquivo que veio: o
/// lado cai até caber em `max_bytes`.
pub(crate) fn shrink(mut image: DynamicImage, orientation: Orientation, max_bytes: usize) -> ImageResult<Picture> {
    image.apply_orientation(orientation);
    let alpha = image.color().has_alpha();
    let mut image = if alpha { DynamicImage::ImageRgba8(image.into_rgba8()) } else { DynamicImage::ImageRgb8(image.into_rgb8()) };
    let mut side = image.width().max(image.height()).min(MAX_IMAGE_SIDE);
    loop {
        if image.width().max(image.height()) > side {
            image = image.resize(side, side, FilterType::Triangle);
        }
        let mut bytes = Vec::new();
        let format = if alpha {
            image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
            ImageFormat::Png
        } else {
            image.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY))?;
            ImageFormat::Jpeg
        };
        if bytes.len() <= max_bytes {
            return Ok(Picture { bytes, extension: extension(format) });
        }
        side = side * 3 / 4;
    }
}

fn refused(error: ImageError) -> LookError {
    if matches!(error, ImageError::Limits(_)) { LookError::ImageDimensions } else { LookError::ImageUnsupported }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_grows_when_encoded_again_is_reduced_until_it_fits() {
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as u16
        };
        let image = DynamicImage::ImageRgba16(image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgba([noise(), noise(), noise(), noise()])));
        let picture = shrink(image, Orientation::NoTransforms, 8_000).unwrap();
        let kept = image::load_from_memory(&picture.bytes).unwrap();
        assert!(picture.bytes.len() <= 8_000 && kept.width() < 64, "{} bytes, {} px", picture.bytes.len(), kept.width());
        assert_eq!((picture.extension, kept.color()), ("png", image::ColorType::Rgba8));
    }
}
