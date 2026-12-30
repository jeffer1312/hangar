//! Temas que vêm no app: o Clássico e o Neutro de sempre e os temas prontos (Tokyo Night, Dark, Dark contraste,
//! Claro, Claude, Fiorde e Vidro). As fontes deles são embutidas no app nativo, não no pacote.
use crate::model::ThemeFile;
use std::sync::LazyLock;

const SOURCES: [(&str, &str); 9] = [
    ("classic", include_str!("../builtin/classic.json")),
    ("neutral", include_str!("../builtin/neutral.json")),
    ("tokyo-night", include_str!("../builtin/tokyo-night.json")),
    ("dark", include_str!("../builtin/dark.json")),
    ("dark-contraste", include_str!("../builtin/dark-contraste.json")),
    ("claro", include_str!("../builtin/claro.json")),
    ("claude", include_str!("../builtin/claude.json")),
    ("fiorde", include_str!("../builtin/fiorde.json")),
    ("vidro", include_str!("../builtin/vidro.json")),
];

pub const CLASSIC: &str = "classic";
pub const NEUTRAL: &str = "neutral";
/// As cores do Clássico anteriores à paleta grafite, para quem já tinha trocado alguma cor nele. Fora da galeria.
pub const CLASSIC_BEFORE: &str = "classic-before";

static BEFORE: LazyLock<ThemeFile> = LazyLock::new(||
    serde_json::from_str(include_str!("../builtin/classic-before.json")).unwrap_or_else(|e| panic!("tema embutido {CLASSIC_BEFORE}: {e}")));

static ALL: LazyLock<Vec<ThemeFile>> = LazyLock::new(|| {
    SOURCES.iter().map(|(id, json)| {
        let theme: ThemeFile = serde_json::from_str(json).unwrap_or_else(|e| panic!("tema embutido {id}: {e}"));
        assert_eq!(theme.id, *id, "id do tema embutido");
        theme
    }).collect()
});

/// Na ordem da galeria.
pub fn all() -> &'static [ThemeFile] { &ALL }

pub fn get(id: &str) -> Option<&'static ThemeFile> {
    if id == CLASSIC_BEFORE { return Some(&BEFORE); }
    // Aliases silenciosos para quem salvou ids anteriores antes da renomeação para Tokyo Night.
    let resolved = match id {
        "noite" | "toki" => "tokyo-night",
        _ => id,
    };
    ALL.iter().find(|t| t.id == resolved)
}

/// O JSON Schema do formato 1, para quem escreve temas (o agente pela tool `theme`).
pub const SCHEMA: &str = include_str!("../builtin/schema.json");
