//! Cores do arquivo de tema: `#rgb`, `#rrggbb`, `#rrggbbaa`, `transparent`, `accent` (o destaque em vigor) e
//! `mix(<cor> <p>%, <cor>)`, o `color-mix(in srgb, …)` do CSS, para tons que acompanham o destaque do sistema.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Cor como escrita no arquivo; `resolve` dá o valor com o destaque do momento.
#[derive(Clone, Debug, PartialEq)]
pub struct Color { raw: String, expr: Expr }

#[derive(Clone, Debug, PartialEq)]
enum Expr { Rgba(u32), Accent, Mix(Box<Expr>, f32, Box<Expr>) }

impl Color {
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw = text.trim();
        let expr = parse_expr(raw, true).ok_or_else(|| format!("cor inválida: \"{raw}\" (use #rrggbb, #rrggbbaa, transparent, accent ou mix(accent 20%, #ffffff))"))?;
        Ok(Self { raw: raw.to_owned(), expr })
    }

    pub fn hex(rgb: u32) -> Self { Self { raw: format!("#{rgb:06x}"), expr: Expr::Rgba((rgb << 8) | 0xff) } }

    pub fn as_str(&self) -> &str { &self.raw }

    /// Usa o destaque: só vale num tema que acompanha a cor do sistema ou a amostra escolhida.
    pub fn uses_accent(&self) -> bool { self.expr.uses_accent() }

    /// `0xrrggbbaa` com o destaque `accent` (`0xrrggbb`).
    pub fn resolve(&self, accent: u32) -> u32 { self.expr.resolve(accent) }
}

impl Expr {
    fn uses_accent(&self) -> bool {
        match self { Self::Accent => true, Self::Rgba(_) => false, Self::Mix(a, _, b) => a.uses_accent() || b.uses_accent() }
    }

    fn resolve(&self, accent: u32) -> u32 {
        match self {
            Self::Rgba(value) => *value,
            Self::Accent => (accent << 8) | 0xff,
            Self::Mix(a, share, b) => mix(a.resolve(accent), *share, b.resolve(accent)),
        }
    }
}

/// `allow_mix` só no nível de cima: mix dentro de mix é recusado antes de descer, sem recursão funda nem cópias do resto.
fn parse_expr(text: &str, allow_mix: bool) -> Option<Expr> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if lower == "accent" { return Some(Expr::Accent); }
    if lower == "transparent" { return Some(Expr::Rgba(0)); }
    if let Some(hex) = lower.strip_prefix('#') { return parse_hex(hex).map(Expr::Rgba); }
    if !allow_mix { return None; }
    let inner = lower.strip_prefix("mix(")?.strip_suffix(')')?;
    let (first, second) = inner.split_once(',')?;
    let (color, share) = first.trim().rsplit_once(' ')?;
    let share: f32 = share.trim().strip_suffix('%')?.trim().parse().ok()?;
    if !(0. ..=100.).contains(&share) { return None; }
    // mix dentro de mix fica de fora: o arquivo continua legível e o valor, previsível.
    let (a, b) = (parse_expr(color, false)?, parse_expr(second, false)?);
    Some(Expr::Mix(Box::new(a), share / 100., Box::new(b)))
}

fn parse_hex(hex: &str) -> Option<u32> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => {
            let (r, g, b) = ((value >> 8) & 0xf, (value >> 4) & 0xf, value & 0xf);
            Some(((r * 17) << 24) | ((g * 17) << 16) | ((b * 17) << 8) | 0xff)
        }
        6 => Some((value << 8) | 0xff),
        8 => Some(value),
        _ => None,
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(&self.raw) }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// O `color-mix(in srgb, a p%, b)` do CSS, com alfa pré-multiplicado.
pub fn mix(a: u32, share: f32, b: u32) -> u32 {
    let alpha = |c: u32| (c & 0xff) as f32 / 255.;
    let (aa, ab) = (alpha(a) * share, alpha(b) * (1. - share));
    let out = aa + ab;
    if out <= 0. { return 0; }
    let channel = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        (((x * aa + y * ab) / out).round().clamp(0., 255.) as u32) << shift
    };
    channel(24) | channel(16) | channel(8) | (out * 255.).round().clamp(0., 255.) as u32
}

/// `fg` (`0xrrggbbaa`) pintada sobre `bg` opaca (`0xrrggbb`): o que a tela mostra.
pub fn over(fg: u32, bg: u32) -> u32 {
    let a = (fg & 0xff) as f32 / 255.;
    let channel = |shift_fg: u32, shift_bg: u32| {
        let (x, y) = (((fg >> shift_fg) & 0xff) as f32, ((bg >> shift_bg) & 0xff) as f32);
        ((y + (x - y) * a).round() as u32) << shift_bg
    };
    channel(24, 16) | channel(16, 8) | channel(8, 0)
}

/// Luminância relativa (WCAG) de `0xrrggbb`.
pub fn luminance(rgb: u32) -> f32 {
    let lin = |shift: u32| {
        let v = ((rgb >> shift) & 0xff) as f32 / 255.;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
}

/// Contraste WCAG entre duas cores opacas `0xrrggbb`.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Texto escuro que acompanha um destaque claro, o mesmo do mock aprovado.
pub const DARK_ON_ACCENT: u32 = 0x0b0c10;

/// Texto sobre o destaque: branco quando ele chega a 4,5:1; senão, o que contrastar mais entre branco e o escuro.
pub fn on_accent(accent: u32) -> u32 {
    let white = contrast(accent, 0xffffff);
    if white >= 4.5 { return 0xffffff; }
    if contrast(accent, DARK_ON_ACCENT) >= white { DARK_ON_ACCENT } else { 0xffffff }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_written_form() {
        assert_eq!(Color::parse("#fff").unwrap().resolve(0), 0xffffffff);
        assert_eq!(Color::parse("#0E0F13").unwrap().resolve(0), 0x0e0f13ff);
        assert_eq!(Color::parse("#8b8cf829").unwrap().resolve(0), 0x8b8cf829);
        assert_eq!(Color::parse("transparent").unwrap().resolve(0), 0);
        assert_eq!(Color::parse("accent").unwrap().resolve(0x3d8bfd), 0x3d8bfdff);
        for bad in ["", "#12", "#gggggg", "red", "mix(accent, #fff)", "mix(accent 120%, #fff)", "mix(mix(accent 5%, #fff) 5%, #000)"] {
            assert!(Color::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deeply_nested_mix_is_refused_without_descending() {
        let depth = 50_000;
        let nested = format!("{}#000{}", "mix(#fff 50%, ".repeat(depth), ")".repeat(depth));
        assert!(Color::parse(&nested).is_err());
    }

    #[test]
    fn mix_follows_css_color_mix() {
        // color-mix(in srgb, #3d8bfd 62%, #fff) = rgb(135, 183, 254) no navegador.
        let tint = Color::parse("mix(accent 62%, #ffffff)").unwrap();
        assert_eq!(tint.resolve(0x3d8bfd), 0x87b7feff);
        assert!(tint.uses_accent());
        // Com transparente a cor fica e só o alfa cai, como o --accent-soft do mock.
        assert_eq!(Color::parse("mix(accent 20%, transparent)").unwrap().resolve(0x3d8bfd), 0x3d8bfd33);
        assert_eq!(Color::parse("#ffffff").unwrap().as_str(), "#ffffff");
    }

    #[test]
    fn contrast_matches_wcag_examples() {
        assert!((contrast(0x000000, 0xffffff) - 21.).abs() < 0.01);
        assert!((contrast(0x777777, 0xffffff) - 4.48).abs() < 0.01);
        assert_eq!(over(0xffffff0d, 0x0e0f13), 0x1a1b1f);
    }

    #[test]
    fn text_on_accent_picks_the_readable_side() {
        // Os exemplos do seletor de cor do sistema do mock (aplicarSys): o azul pede texto escuro, o roxo branco.
        assert_eq!(on_accent(0x3d8bfd), DARK_ON_ACCENT);
        assert_eq!(on_accent(0x8b5cf6), DARK_ON_ACCENT);
        assert_eq!(on_accent(0x2f6feb), 0xffffff);
        assert_eq!(on_accent(0xe9b93f), DARK_ON_ACCENT);
        assert_eq!(on_accent(0x1d1d1f), 0xffffff);
        for accent in [0x3d8bfd, 0x8b5cf6, 0xe0507a, 0xe8833a, 0x2fa66a, 0x0ea5b7] {
            assert!(contrast(accent, on_accent(accent)) >= 4.5, "{accent:06x}");
        }
    }
}
