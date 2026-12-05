//! Temas que vêm no app: o Clássico e o Neutro de sempre e os cinco temas prontos aprovados (Noite, Claro, Claude,
//! Fiorde e Vidro). As fontes deles são embutidas no app nativo, não no pacote.
use crate::model::ThemeFile;
use std::sync::LazyLock;

const SOURCES: [(&str, &str); 7] = [
    ("classic", include_str!("../builtin/classic.json")),
    ("neutral", include_str!("../builtin/neutral.json")),
    ("noite", include_str!("../builtin/noite.json")),
    ("claro", include_str!("../builtin/claro.json")),
    ("claude", include_str!("../builtin/claude.json")),
    ("fiorde", include_str!("../builtin/fiorde.json")),
    ("vidro", include_str!("../builtin/vidro.json")),
];

pub const CLASSIC: &str = "classic";
pub const NEUTRAL: &str = "neutral";

static ALL: LazyLock<Vec<ThemeFile>> = LazyLock::new(|| {
    SOURCES.iter().map(|(id, json)| {
        let theme: ThemeFile = serde_json::from_str(json).unwrap_or_else(|e| panic!("tema embutido {id}: {e}"));
        assert_eq!(theme.id, *id, "id do tema embutido");
        theme
    }).collect()
});

/// Na ordem da galeria.
pub fn all() -> &'static [ThemeFile] { &ALL }

pub fn get(id: &str) -> Option<&'static ThemeFile> { ALL.iter().find(|t| t.id == id) }

/// O JSON Schema do formato 1, para quem escreve temas (o agente pela tool `theme`).
pub const SCHEMA: &str = include_str!("../builtin/schema.json");
