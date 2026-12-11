//! Temas do Hangar: o formato do arquivo (`theme.json`, formato 1), a validação com contraste mínimo, o pacote
//! `.hangar-theme` (zip com o tema e as fontes), a pasta dos temas do usuário e os temas embutidos. Folha
//! compartilhada entre o app nativo, que desenha, e o servidor, que instala pelo MCP.
pub mod builtin;
pub mod color;
pub mod model;
pub mod package;
pub mod settings;
pub mod store;
pub mod validate;

pub use color::Color;
pub use model::{AccentSource, FORMAT, Fonts, Palette, Radii, Semantic, Syntax, ThemeFile};
pub use package::Package;
pub use validate::{Report, validate};

/// O que um agente precisa para escrever um tema sem adivinhar: o esquema, um exemplo completo e as regras.
pub fn schema_doc() -> serde_json::Value {
    let example = builtin::get("tokyo-night").map(|t| {
        let mut t = t.clone();
        t.id = "meu-tema".into();
        t.name = "Meu tema".into();
        serde_json::to_value(t).unwrap_or_default()
    });
    serde_json::json!({
        "format": FORMAT,
        "schema": serde_json::from_str::<serde_json::Value>(builtin::SCHEMA).unwrap_or_default(),
        "example": example,
        "rules": [
            "dark e/ou light: uma paleta por modo; tema com uma só força esse modo ao ser aplicado.",
            "Obrigatórias por paleta: background (opaco), sidebar, surface, inset, hover, user_bubble, selected, popover, raised, text, text_muted, text_faint, accent.",
            "Contraste mínimo 4,5:1: text sobre background/sidebar/surface/popover/composer_background/tab_active_background; text_muted sobre background/sidebar/surface/composer_background; accent_text sobre background e accent_soft; link sobre background; code_text sobre code_background (sem ele, accent_soft); tab_text sobre background/sidebar/tab_background; o texto de success/warning/danger/info sobre o background da pílula. text_faint e syntax.*: mínimo 3:1 (aviso abaixo de 4,5:1). on_accent abaixo de 4,5:1 só avisa.",
            "Cores: #rrggbb, #rrggbbaa (alfa), transparent, accent ou mix(accent 20%, #ffffff). accent_source \"system\" usa a cor de destaque do sistema operacional e o accent da paleta como reserva; os tokens com accent acompanham.",
            "fonts.ui (interface), fonts.reading (texto das respostas; ausente = a da interface), fonts.mono (código). Embutidas: Geist, Geist Mono, Inter, JetBrains Mono, Instrument Sans, Source Serif 4, Plus Jakarta Sans, IBM Plex Mono, Manrope. Outra fonte vai em fonts.files como fonts/<arquivo>.ttf dentro do pacote .hangar-theme.",
            "radii.panel (0 a 40 px, painéis soltos), radii.control (0 a 24 px), radii.pill (abas e chips em pílula).",
            "settings liga ajustes de Aparência com os nomes do appearance.json; os aceitos estão no esquema.",
            "id: a-z, 0-9 e hífen; ids dos temas embutidos (classic, neutral, tokyo-night, dark, dark-contraste, claro, claude, fiorde, vidro) são reservados."
        ]
    })
}

#[cfg(test)]
mod tests;
