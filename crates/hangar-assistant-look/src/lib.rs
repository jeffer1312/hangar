//! A aparência do Assistente do Hangar: o `look.json`, as cores que saem dele e, no servidor, a pasta com as imagens, a
//! personalidade e o Desfazer. Os tipos e as cores são também do desktop, que liga o crate sem a feature `store`.
#![forbid(unsafe_code)]

mod color;
mod model;
#[cfg(feature = "store")]
mod character;
#[cfg(feature = "store")]
mod picture;
#[cfg(feature = "store")]
mod store;
#[cfg(feature = "store")]
mod svg;

pub use color::{Colors, Tone};
pub use model::{
    Accent, Broken, Character, ImageName, Look, PERSONALITY_MAX, Patch, Personality, PersonalityText, Piece, READY_CHARACTERS, Side, Surface, View,
};
#[cfg(feature = "store")]
pub use character::{CHARACTER_MEDIA, ready_character};
#[cfg(feature = "store")]
pub use picture::{MAX_IMAGE_BYTES, MAX_IMAGE_SIDE, Picture, clean_photo, cut_character};
#[cfg(feature = "store")]
pub use store::{LookError, LookStore};
#[cfg(feature = "store")]
pub use svg::{MAX_SVG_BYTES, SvgError, draw_svg};
