//! Os desenhos dos personagens prontos.

pub const CHARACTER_MEDIA: &str = "image/webp";

/// O WebP do personagem pronto; `None` no orbe, que o app desenha, e em id desconhecido.
#[must_use]
pub fn ready_character(id: &str) -> Option<&'static [u8]> {
    let drawing: &'static [u8] = match id {
        "robot" => include_bytes!("../assets/characters/robot.webp"),
        "owl" => include_bytes!("../assets/characters/owl.webp"),
        "capybara" => include_bytes!("../assets/characters/capybara.webp"),
        "pilot" => include_bytes!("../assets/characters/pilot.webp"),
        "domo" => include_bytes!("../assets/characters/domo.webp"),
        "mechanic" => include_bytes!("../assets/characters/mechanic.webp"),
        _ => return None,
    };
    Some(drawing)
}
