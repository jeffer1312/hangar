//! O `look.json`: tipos, padrão e validação.
use std::collections::HashSet;
use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Os personagens prontos, na ordem da tela. `orb` é desenhado pelo app; os outros saem de `ready_character`.
pub const READY_CHARACTERS: [&str; 7] = ["orb", "robot", "owl", "capybara", "pilot", "domo", "mechanic"];
/// Teto de `personality.md`, em caracteres.
pub const PERSONALITY_MAX: usize = 2000;

const FORMAT: u32 = 1;
const PIECES: [(&str, Side); 4] = [("needs_you", Side::Left), ("to_open", Side::Right), ("reply", Side::Right), ("agenda", Side::Left)];
const OWN: &str = "own:";
/// Teto dos sistemas de arquivos, em bytes.
const IMAGE_NAME_MAX: usize = 255;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    #[serde(deserialize_with = "known_version")]
    pub version: u32,
    pub character: Character,
    pub accent: Accent,
    pub surface: Surface,
    pub background: Option<ImageName>,
    pub personality: Personality,
    /// Na ordem da tela, sem id repetido e com todas as que este Hangar conhece (`Look::parse`).
    pub pieces: Vec<Piece>,
    /// Campos de uma versão mais nova: voltam ao arquivo como vieram.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Uma peça da tela. O `id` desconhecido fica no arquivo e não aparece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub id: String,
    #[serde(default = "shown")]
    pub on: bool,
    /// Só no computador: no celular as peças são uma lista só.
    #[serde(default)]
    pub side: Side,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    /// O claro ou escuro do app.
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Personality {
    #[default]
    Direct,
    Cheerful,
    Calm,
    /// O texto é o `personality.md`.
    Own,
}

/// Um id de `READY_CHARACTERS` ou `own:<arquivo>` de `images/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Character(String);

/// A cor de destaque, `#rrggbb` em minúsculas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Accent(String);

/// O nome de um arquivo de `images/`: nunca um caminho.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ImageName(String);

/// O que mudar no `look.json`; campo ausente fica como está.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    /// O `View::rev` que a tela mostrava.
    pub rev: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character: Option<Character>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Accent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<Surface>,
    /// `Some(None)` tira o fundo, e vai como `null`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub background: Option<Option<ImageName>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personality: Option<Personality>,
    /// A lista na ordem nova; a peça que não veio fica no fim, como estava.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pieces: Option<Vec<Piece>>,
}

/// Por que o `look.json` não se lê.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Broken {
    pub line: usize,
    /// O motivo como o leitor de JSON o escreve.
    pub message: String,
}

/// A aparência em vigor, como `GET /api/assistant/look` a devolve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub look: Look,
    pub rev: String,
    /// Com ele, `look` é a última aparência que funcionou e mudanças são recusadas.
    pub error: Option<Broken>,
    /// Os ids de `READY_CHARACTERS`.
    pub characters: Vec<String>,
    /// As imagens da pessoa em `images/`.
    pub images: Vec<ImageName>,
    /// As de `images` que são personagens da pessoa, do mais antigo ao mais novo.
    #[serde(default)]
    pub own_characters: Vec<ImageName>,
    /// A mudança que o Desfazer volta agora; `None` quando não há ou algo mudou depois dela.
    pub undo: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalityText {
    pub text: String,
    pub rev: String,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            version: FORMAT,
            character: Character::default(),
            accent: Accent("#7c87e8".into()),
            surface: Surface::default(),
            background: None,
            personality: Personality::default(),
            pieces: PIECES.map(|(id, side)| Piece::new(id, side)).into(),
            extra: Map::new(),
        }
    }
}

impl Look {
    /// Lê o arquivo, com as peças que faltam no fim.
    ///
    /// # Errors
    ///
    /// JSON quebrado ou valor que não serve, com a linha dele.
    pub fn parse(bytes: &[u8]) -> Result<Self, Broken> {
        // O Bloco de Notas pode gravar com BOM, que o leitor de JSON recusa.
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let mut look: Self = serde_json::from_slice(bytes).map_err(|error| Broken::from(&error))?;
        look.complete();
        Ok(look)
    }

    /// Aplica a mudança, sem conferir `Patch::rev`.
    pub fn apply(&mut self, patch: Patch) {
        if let Some(character) = patch.character {
            self.character = character;
        }
        if let Some(accent) = patch.accent {
            self.accent = accent;
        }
        if let Some(surface) = patch.surface {
            self.surface = surface;
        }
        if let Some(background) = patch.background {
            self.background = background;
        }
        if let Some(personality) = patch.personality {
            self.personality = personality;
        }
        if let Some(pieces) = patch.pieces {
            // A tela que não conhece uma peça pode não a mandar de volta; a repetida sai em `complete`.
            let before = std::mem::replace(&mut self.pieces, pieces);
            self.pieces.extend(before);
            self.complete();
        }
    }

    fn complete(&mut self) {
        let mut seen = HashSet::new();
        self.pieces.retain(|piece| seen.insert(piece.id.clone()));
        let missing = PIECES.into_iter().filter(|(id, _)| !seen.contains(*id)).map(|(id, side)| Piece::new(id, side));
        self.pieces.extend(missing);
    }
}

impl Piece {
    fn new(id: &str, side: Side) -> Self {
        Self { id: id.to_owned(), on: true, side, extra: Map::new() }
    }
}

impl Character {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let own = || text.strip_prefix(OWN).is_some_and(|name| ImageName::parse(name).is_some());
        (READY_CHARACTERS.contains(&text) || own()).then(|| Self(text.to_owned()))
    }

    #[must_use]
    pub fn own(image: &ImageName) -> Self {
        Self(format!("{OWN}{}", image.0))
    }

    /// A imagem da pessoa; `None` nos prontos.
    #[must_use]
    pub fn image(&self) -> Option<ImageName> {
        self.0.strip_prefix(OWN).and_then(ImageName::parse)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for Character {
    fn default() -> Self {
        Self(READY_CHARACTERS[0].to_owned())
    }
}

impl Accent {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        (digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| Self(text.to_ascii_lowercase()))
    }

    /// `0xrrggbb`.
    #[must_use]
    pub fn rgb(&self) -> u32 {
        u32::from_str_radix(&self.0[1..], 16).unwrap_or_default()
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ImageName {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let plain = text.len() <= IMAGE_NAME_MAX && !text.starts_with('.') && !text.contains(|c: char| c.is_control() || "/\\:".contains(c));
        let image = text.rsplit_once('.').is_some_and(|(_, extension)| ["png", "jpg", "jpeg", "webp"].iter().any(|known| extension.eq_ignore_ascii_case(known)));
        (plain && image).then(|| Self(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Character {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        checked(deserializer, "um personagem pronto ou own:<arquivo>", Self::parse)
    }
}

impl<'de> Deserialize<'de> for Accent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        checked(deserializer, "uma cor #rrggbb", Self::parse)
    }
}

impl<'de> Deserialize<'de> for ImageName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        checked(deserializer, "o nome de uma imagem png, jpg ou webp da pasta images", Self::parse)
    }
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "linha {}: {}", self.line, self.message)
    }
}

impl From<&serde_json::Error> for Broken {
    fn from(error: &serde_json::Error) -> Self {
        let text = error.to_string();
        let message = text.rsplit_once(" at line ").map_or(text.as_str(), |(message, _)| message).to_owned();
        Self { line: error.line(), message }
    }
}

struct Checked<T> {
    expected: &'static str,
    parse: fn(&str) -> Option<T>,
}

impl<T> Visitor<'_> for Checked<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.expected)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        (self.parse)(text).ok_or_else(|| E::custom(format_args!("\"{text}\" não serve, use {}", self.expected)))
    }
}

/// A conferência fica dentro do `visit_str`: fora dele o `serde_json` pode dar a linha seguinte à do valor.
fn checked<'de, D: Deserializer<'de>, T>(deserializer: D, expected: &'static str, parse: fn(&str) -> Option<T>) -> Result<T, D::Error> {
    deserializer.deserialize_str(Checked { expected, parse })
}

fn known_version<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    match u32::deserialize(deserializer)? {
        FORMAT => Ok(FORMAT),
        other => Err(de::Error::custom(format_args!("version {other} é de um Hangar mais novo que este"))),
    }
}

/// O campo que veio, também como `null`: o `Option` sozinho não o separa do ausente.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

const fn shown() -> bool {
    true
}
