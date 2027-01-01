//! As cores da tela do Assistente, a partir da cor de destaque. A conta é repetida em TypeScript, com os exemplos de
//! `packages/core/src/assistantLook.fixtures.json` nos dois testes: por isso a mistura é em inteiros e o contraste em
//! `f64`, o número do JavaScript.
use serde::{Deserialize, Serialize};

use crate::model::Accent;

/// O claro ou escuro já resolvido: quem desenha troca `Surface::Auto` pelo do app antes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Dark,
    Light,
}

/// Cores opacas `0xrrggbb`. `text`, `muted` e `warning` sobre `background`, e `button_text` sobre `button`, ficam em
/// 4,5:1 ou mais com qualquer destaque, e o botão nunca some no fundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub background: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub button: u32,
    pub button_text: u32,
    pub warning: u32,
}

impl Colors {
    #[must_use]
    pub fn of(accent: &Accent, tone: Tone) -> Self {
        let accent = accent.rgb();
        let (base, tint, text, warning) = match tone {
            Tone::Dark => (0x0f1117, 8, 0xf4f5f9, 0xff9f0a),
            Tone::Light => (0xffffff, 6, 0x15171d, 0xb25e00),
        };
        let background = mix(accent, tint, base);
        let away = if tone == Tone::Dark { 0xffffff } else { 0x000000 };
        let mut button = toward(accent, away, |color| contrast(color, background) >= 1.5);
        // Destaque médio: escurece um pouco para o texto branco se ler, em vez de trocar por preto.
        if contrast(0xffffff, button) >= 3. {
            button = toward(button, 0x000000, |color| contrast(0xffffff, color) >= 4.5);
        }
        Self {
            background,
            border: mix(text, 12, mix(accent, 30, base)),
            text,
            muted: mix(text, 62, background),
            button,
            // Preto puro: com um quase preto, há destaque em que nenhum dos dois chega a 4,5:1.
            button_text: if contrast(0xffffff, button) >= 4.5 { 0xffffff } else { 0x000000 },
            warning: toward(warning, away, |color| contrast(color, background) >= 4.5),
        }
    }
}

/// O primeiro passo de `color` para `goal`, de 5 em 5%, que serve.
fn toward(color: u32, goal: u32, fits: impl Fn(u32) -> bool) -> u32 {
    (0..=100).step_by(5).map(|share| mix(goal, share, color)).find(|&step| fits(step)).unwrap_or(goal)
}

/// `share`% de `a` sobre `b`.
fn mix(a: u32, share: u32, b: u32) -> u32 {
    let channel = |shift: u32| ((((a >> shift) & 0xff) * share + ((b >> shift) & 0xff) * (100 - share) + 50) / 100) << shift;
    channel(16) | channel(8) | channel(0)
}

/// Contraste WCAG entre duas cores opacas.
fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(rgb: u32) -> f64 {
    let linear = |shift: u32| {
        let value = f64::from((rgb >> shift) & 0xff) / 255.;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn the_shared_examples_give_the_same_colors() {
        let fixtures: Value = serde_json::from_str(include_str!("../../../packages/core/src/assistantLook.fixtures.json")).unwrap();
        let cases = fixtures["colors"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let colors = Colors::of(&serde_json::from_value(case["accent"].clone()).unwrap(), serde_json::from_value(case["tone"].clone()).unwrap());
            let named = [("background", colors.background), ("border", colors.border), ("text", colors.text), ("muted", colors.muted),
                ("button", colors.button), ("button_text", colors.button_text), ("warning", colors.warning)];
            for (name, color) in named {
                assert_eq!(case[name], format!("#{color:06x}"), "{name} de {case}");
            }
        }
    }

    #[test]
    fn text_stays_readable_with_any_accent() {
        fn steps() -> impl Iterator<Item = u32> {
            (0..=255).step_by(17)
        }
        for accent in steps().flat_map(|r| steps().flat_map(move |g| steps().map(move |b| (r << 16) | (g << 8) | b))) {
            let parsed = Accent::parse(&format!("#{accent:06x}")).unwrap();
            for tone in [Tone::Dark, Tone::Light] {
                let c = Colors::of(&parsed, tone);
                assert!(contrast(c.button, c.background) >= 1.5, "botão de #{accent:06x} em {tone:?}");
                for (name, text, under) in [("text", c.text, c.background), ("muted", c.muted, c.background), ("warning", c.warning, c.background), ("button", c.button_text, c.button)] {
                    assert!(contrast(text, under) >= 4.5, "{name} de #{accent:06x} em {tone:?}");
                }
            }
        }
    }
}
