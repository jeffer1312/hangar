//! Ajustes de Aparência que um tema pode ligar: os nomes e os valores do `appearance.json` do app nativo. A lista é
//! fechada; o app confere num teste que cada valor daqui é lido pela Aparência dele.
use serde_json::Value;

/// Escolhas com valor fixo.
pub const CHOICES: &[(&str, &[&str])] = &[
    ("panels", &["attached", "floating"]),
    ("navigation", &["sidebar", "tabs", "bottom_tabs", "conversations"]),
    ("background", &["plain", "texture", "light", "desktop"]),
    ("background_scope", &["chat", "everywhere"]),
    ("wallpaper", &["window", "glass"]),
    ("surface_material", &["glass", "opaque"]),
    ("reading", &["auto", "none", "text", "sheet"]),
    ("sidebar_height", &["full", "content"]),
    ("tool_look", &["classic", "chips", "tree", "terminal", "claude_desktop", "steps"]),
    ("ask_highlight", &["accent", "amber"]),
    ("answer_buttons", &["subtle", "prominent"]),
    ("composer_pills", &["bordered", "ghost"]),
    ("composer_button", &["auto", "pill", "circle"]),
];

/// Números com a faixa que a Aparência aceita.
pub const NUMBERS: &[(&str, u16, u16)] = &[
    ("transparency", 0, 100), ("solidity", 0, 100), ("sheet_solidity", 0, 100), ("text_contrast", 0, 100),
    ("text_size", 50, 150), ("line_height", 50, 150), ("column", 50, 150),
    ("ui_text_offset", 0, 4),
];

pub const FLAGS: &[&str] = &["sidebar_compact", "tabs_full"];

/// Motivo da recusa de um ajuste, ou nada.
pub fn check(key: &str, value: &Value) -> Option<String> {
    if let Some((_, allowed)) = CHOICES.iter().find(|(name, _)| *name == key) {
        return match value.as_str() {
            Some(text) if allowed.contains(&text) => None,
            _ => Some(format!("settings.{key}: use um de {}", allowed.join(", "))),
        };
    }
    if let Some((_, min, max)) = NUMBERS.iter().find(|(name, ..)| *name == key) {
        return match value.as_u64() {
            Some(n) if (*min as u64..=*max as u64).contains(&n) => None,
            _ => Some(format!("settings.{key}: número inteiro de {min} a {max}")),
        };
    }
    if FLAGS.contains(&key) {
        return (!value.is_boolean()).then(|| format!("settings.{key}: true ou false"));
    }
    let known: Vec<&str> = CHOICES.iter().map(|(k, _)| *k).chain(NUMBERS.iter().map(|(k, ..)| *k)).chain(FLAGS.iter().copied()).collect();
    Some(format!("settings.{key}: ajuste desconhecido (aceitos: {})", known.join(", ")))
}
