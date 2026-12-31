//! Páginas HTML que o agente publica na conversa: núcleo em `hangar-pages` e rotas HTTP aqui.
pub use hangar_pages::{HEIGHT_MAX, HEIGHT_MIN, HTML_MAX_CHARS, TITLE_MAX_CHARS, Theme, WIDTHS, before_after, chrome, images, presentation, store, theme};
pub mod presentations;
pub mod routes;
