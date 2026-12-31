//! O arquivo de tema (`theme.json`, formato 1). Campo desconhecido é recusado: erro de digitação de quem escreveu o
//! tema não pode virar cor padrão em silêncio.
use crate::color::Color;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Versão do formato que este app lê.
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFile {
    pub format: u32,
    /// `[a-z0-9-]`, 2 a 40 caracteres: nome da pasta e chave da escolha.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// Paleta do modo escuro e do claro; o tema com uma só força esse modo ao ser aplicado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<Palette>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<Palette>,
    #[serde(default)]
    pub fonts: Fonts,
    #[serde(default)]
    pub radii: Radii,
    #[serde(default)]
    pub accent_source: AccentSource,
    /// Ajustes de Aparência que o tema liga, com os nomes e valores do `appearance.json` (`settings::ALLOWED`).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Value>,
}

impl ThemeFile {
    pub fn palette(&self, dark: bool) -> Option<&Palette> { if dark { self.dark.as_ref() } else { self.light.as_ref() } }

    /// O modo que o tema impõe: só quando traz uma paleta.
    pub fn only_mode(&self) -> Option<bool> {
        match (&self.dark, &self.light) { (Some(_), None) => Some(true), (None, Some(_)) => Some(false), _ => None }
    }
}

/// Origem do destaque: o da paleta ou a cor de destaque do sistema (a da paleta fica de reserva).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentSource { #[default] Fixed, System }

/// Cores de um modo. As obrigatórias são as superfícies e o texto; as outras, ausentes, saem do cálculo do app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    /// Fundo da janela e da conversa. Opaco.
    pub background: Color,
    /// Barra lateral, painel de contexto, abas e navegação das configurações.
    pub sidebar: Color,
    /// Compositor e cartões das configurações.
    pub surface: Color,
    /// Áreas rebaixadas: miniaturas, fundo da página do documento.
    pub inset: Color,
    pub hover: Color,
    pub user_bubble: Color,
    pub selected: Color,
    /// Menus, popovers e blocos de código.
    pub popover: Color,
    pub raised: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    pub accent: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<Color>,
    /// Tinta das divisórias calculadas pelo app (com alfa baixo); padrão, a cor do texto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_strong: Option<Color>,
    /// Divisórias prontas, já com alfa: vencem o `line`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_strong: Option<Color>,
    /// Os mesmos papéis com os painéis soltos (caixa flutuante), que deixam o fundo aparecer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_sidebar: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_surface: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_bubble: Option<Color>,
    /// Fundo suave do destaque (seleção, pílula "trabalhando") e o texto na cor do destaque sobre ele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_soft: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_text: Option<Color>,
    /// Luz do fundo "Luz"; sem ela, o destaque translúcido.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<Color>,
    /// Arco do meio do logo animado e da bolinha do trabalho; ausente, segue o destaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_middle: Option<Color>,
    /// Arco de dentro dos dois; ausente, segue o destaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_inner: Option<Color>,
    /// Nome das abas de sessão que não estão abertas; sem ele, a cor de sempre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_text: Option<Color>,
    /// Fundo e borda das abas ativas e inativas na barra de sessões; ausentes, seguem o cálculo do app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_active_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_active_border: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_border: Option<Color>,
    /// Fundo e borda da caixa de texto do compositor; ausentes, usam `surface` e `accent_focus`/`border_strong`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer_border: Option<Color>,
    /// Fundo dos campos de texto e dos botões de contorno no tema escuro; ausente, o kit mistura 30% do contorno.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Color>,
    /// Código na linha (`assim`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_text: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success: Option<Semantic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<Semantic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub danger: Option<Semantic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<Semantic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub syntax: Option<Syntax>,
}

/// Cor de estado: `color` em ícones e pontos, `text` em texto sobre `background` (a pílula).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Semantic {
    pub color: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
}

/// Cores do código; a família ausente fica com a paleta de código do app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Syntax {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<Color>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punctuation: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<Color>,
}

impl Syntax {
    /// Família e cor, na ordem do arquivo.
    pub fn entries(&self) -> [(&'static str, Option<&Color>); 12] {
        [("keyword", self.keyword.as_ref()), ("function", self.function.as_ref()), ("type", self.kind.as_ref()),
            ("string", self.string.as_ref()), ("comment", self.comment.as_ref()), ("number", self.number.as_ref()),
            ("constant", self.constant.as_ref()), ("variable", self.variable.as_ref()), ("operator", self.operator.as_ref()),
            ("punctuation", self.punctuation.as_ref()), ("tag", self.tag.as_ref()), ("attribute", self.attribute.as_ref())]
    }
}

/// Famílias de fonte: interface, leitura (o texto das respostas) e código. `files` são os arquivos do pacote
/// (`fonts/<arquivo>.ttf` ou `.otf`), carregados ao aplicar; fonte sem arquivo precisa ser embutida ou instalada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// Raios em px: painel solto, controles (botão, campo, cartão) e se abas e chips viram pílula.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Radii {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pill: bool,
}
