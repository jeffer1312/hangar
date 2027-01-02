//! As imagens que a pessoa envia e os personagens: tipo pelo conteúdo, limites ao decodificar, redução e recorte.
use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, ImageResult, Limits, RgbaImage};

use crate::store::LookError;

/// Teto do arquivo enviado.
pub const MAX_IMAGE_BYTES: usize = 10 << 20;
/// O lado maior da imagem guardada.
pub const MAX_IMAGE_SIDE: u32 = 2048;

// Arquivo pequeno no disco e enorme na memória.
const MAX_DECODE_SIDE: u32 = 16384;
const MAX_DECODE_BYTES: u64 = 256 << 20;
const JPEG_QUALITY: u8 = 88;
/// O lado maior da foto que vai para a IA.
const MAX_PHOTO_SIDE: u32 = 1536;
/// Opacidade abaixo da qual um ponto diz que a imagem já tem transparência. A folga é para o opaco que perdeu algo na conversão.
const CUT_OUT: u8 = 250;
/// Opacidade até a qual um ponto não se vê, e a margem dele sai.
const UNSEEN: u8 = 8;
/// A borda suave do recorte redondo, em parte do raio.
const SOFT_EDGE: f32 = 0.01;

/// Uma imagem pronta para gravar, com a extensão do formato dela.
pub struct Picture {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

/// Confere a imagem inteira e a reduz a `MAX_IMAGE_SIDE`. A que já cabe fica com os bytes que vieram.
pub(crate) fn prepare(bytes: Vec<u8>) -> Result<Picture, LookError> {
    let (image, orientation, format) = open(&bytes)?;
    if orientation == Orientation::NoTransforms && image.width().max(image.height()) <= MAX_IMAGE_SIDE {
        return Ok(Picture { bytes, extension: extension(format) });
    }
    shrink(image, orientation, MAX_IMAGE_SIDE, MAX_IMAGE_BYTES).map_err(refused)
}

/// A foto que vai para a IA, sempre recodificada: o EXIF pode dizer onde e quando ela foi tirada.
///
/// # Errors
///
/// `ImageUnsupported`, `ImageTooLarge` e `ImageDimensions`.
pub fn clean_photo(bytes: &[u8]) -> Result<Picture, LookError> {
    let (image, orientation, _) = open(bytes)?;
    shrink(image, orientation, MAX_PHOTO_SIDE, MAX_IMAGE_BYTES).map_err(refused)
}

/// A imagem como personagem, em PNG: a que já vem sem fundo perde as margens vazias, e a outra vira um recorte redondo.
///
/// # Errors
///
/// Os de `clean_photo`; a imagem toda transparente é `ImageUnsupported`.
pub fn cut_character(bytes: &[u8]) -> Result<Picture, LookError> {
    let (mut image, orientation, _) = open(bytes)?;
    // Antes de girar e converter, que copiam a imagem inteira.
    if image.width().max(image.height()) > MAX_IMAGE_SIDE {
        image = image.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, FilterType::Triangle);
    }
    image.apply_orientation(orientation);
    let image = image.into_rgba8();
    let cut = if image.pixels().any(|pixel| pixel[3] < CUT_OUT) { trimmed(&image).ok_or(LookError::ImageUnsupported)? } else { rounded(&image) };
    shrink(DynamicImage::ImageRgba8(cut), Orientation::NoTransforms, MAX_IMAGE_SIDE, MAX_IMAGE_BYTES).map_err(refused)
}

/// `None` quando nada se vê.
fn trimmed(image: &RgbaImage) -> Option<RgbaImage> {
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, _) in image.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] > UNSEEN) {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    (left <= right).then(|| imageops::crop_imm(image, left, top, right - left + 1, bottom - top + 1).to_image())
}

/// O círculo do quadrado do centro.
fn rounded(image: &RgbaImage) -> RgbaImage {
    let side = image.width().min(image.height());
    let mut square = imageops::crop_imm(image, (image.width() - side) / 2, (image.height() - side) / 2, side, side).to_image();
    let radius = square.width() as f32 / 2.0;
    let edge = (radius * SOFT_EDGE).max(1.0);
    for (x, y, pixel) in square.enumerate_pixels_mut() {
        let distance = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
        pixel[3] = (f32::from(pixel[3]) * ((radius - distance) / edge).clamp(0.0, 1.0)) as u8;
    }
    square
}

fn open(bytes: &[u8]) -> Result<(DynamicImage, Orientation, ImageFormat), LookError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(LookError::ImageTooLarge);
    }
    let format = accepted(bytes).ok_or(LookError::ImageUnsupported)?;
    let (image, orientation) = decode(bytes, format).map_err(refused)?;
    Ok((image, orientation, format))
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
pub(crate) fn shrink(mut image: DynamicImage, orientation: Orientation, max_side: u32, max_bytes: usize) -> ImageResult<Picture> {
    image.apply_orientation(orientation);
    let alpha = image.color().has_alpha();
    let mut image = if alpha { DynamicImage::ImageRgba8(image.into_rgba8()) } else { DynamicImage::ImageRgb8(image.into_rgb8()) };
    let mut side = image.width().max(image.height()).min(max_side);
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
        let picture = shrink(image, Orientation::NoTransforms, MAX_IMAGE_SIDE, 8_000).unwrap();
        let kept = image::load_from_memory(&picture.bytes).unwrap();
        assert!(picture.bytes.len() <= 8_000 && kept.width() < 64, "{} bytes, {} px", picture.bytes.len(), kept.width());
        assert_eq!((picture.extension, kept.color()), ("png", image::ColorType::Rgba8));
    }

    fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        image.into().write_to(&mut Cursor::new(&mut bytes), format).unwrap();
        bytes
    }

    fn cut(bytes: &[u8]) -> RgbaImage {
        let picture = cut_character(bytes).unwrap();
        assert_eq!(picture.extension, "png");
        image::load_from_memory(&picture.bytes).unwrap().into_rgba8()
    }

    #[test]
    fn a_character_without_transparency_is_cut_round_from_the_middle() {
        let mut photo = image::RgbImage::from_pixel(300, 200, image::Rgb([0, 0, 255]));
        for y in 0..200 {
            for x in 50..250 {
                photo.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        let round = cut(&encoded(photo, ImageFormat::Png));
        assert_eq!(round.dimensions(), (200, 200));
        assert_eq!(round.get_pixel(100, 100).0, [255, 0, 0, 255]);
        assert!([(0, 0), (199, 0), (0, 199), (199, 199)].iter().all(|(x, y)| round.get_pixel(*x, *y)[3] == 0), "os cantos somem");
        assert!(round.pixels().any(|pixel| (1..255).contains(&pixel[3])), "a borda é suave");
        assert!(round.pixels().filter(|pixel| pixel[3] > 0).all(|pixel| pixel[2] == 0), "só o quadrado do centro fica");
    }

    #[test]
    fn a_character_bigger_than_the_limit_is_reduced_before_the_cut() {
        let round = cut(&encoded(image::RgbImage::new(3000, 1500), ImageFormat::Png));
        assert_eq!(round.dimensions(), (MAX_IMAGE_SIDE / 2, MAX_IMAGE_SIDE / 2));
        assert_eq!((round.get_pixel(0, 0)[3], round.get_pixel(512, 512)[3]), (0, 255), "a imagem opaca continua opaca depois de reduzida");
    }

    #[test]
    fn a_translucent_background_is_not_cut_round() {
        let glass = image::Rgba([10, 20, 30, 200]);
        let kept = cut(&encoded(RgbaImage::from_pixel(40, 20, glass), ImageFormat::Png));
        assert_eq!(kept.dimensions(), (40, 20));
        assert!(kept.pixels().all(|pixel| *pixel == glass));
    }

    #[test]
    fn a_character_already_cut_out_only_loses_the_empty_margins() {
        let mut drawing = RgbaImage::new(100, 80);
        // Um resto que não se vê não segura a margem.
        drawing.put_pixel(0, 0, image::Rgba([9, 9, 9, UNSEEN]));
        for y in 20..50 {
            for x in 30..40 {
                drawing.put_pixel(x, y, image::Rgba([1, 2, 3, 255]));
            }
        }
        let trimmed = cut(&encoded(drawing, ImageFormat::Png));
        assert_eq!(trimmed.dimensions(), (10, 30));
        assert!(trimmed.pixels().all(|pixel| pixel.0 == [1, 2, 3, 255]));
        assert!(matches!(cut_character(&encoded(RgbaImage::new(8, 8), ImageFormat::Png)), Err(LookError::ImageUnsupported)), "nada à vista");
    }

    #[test]
    fn the_photo_for_the_ai_leaves_without_exif_turned_and_reduced() {
        let plain = encoded(image::RgbImage::new(3000, 1000), ImageFormat::Jpeg);
        // APP1 logo depois do SOI: um TIFF com a orientação 6, de quem segurou o celular em pé.
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        let mut photo = plain[..2].to_vec();
        photo.extend([0xff, 0xe1]);
        photo.extend(u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
        photo.append(&mut exif);
        photo.extend(&plain[2..]);

        let clean = clean_photo(&photo).unwrap();
        assert!(!clean.bytes.windows(4).any(|part| part == b"Exif"));
        let seen = image::load_from_memory(&clean.bytes).unwrap();
        assert_eq!((clean.extension, seen.width(), seen.height()), ("jpg", 512, MAX_PHOTO_SIDE));
        assert!(matches!(clean_photo(b"GIF89a"), Err(LookError::ImageUnsupported)));
    }
}
