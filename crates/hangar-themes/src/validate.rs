//! Conferência do tema antes de instalar: formato, nomes, ajustes, fontes do pacote e o contraste mínimo do texto
//! (4,5:1, WCAG AA). Erro recusa a instalação; aviso só acompanha.
use crate::color::{self, Color};
use crate::model::{FORMAT, Palette, ThemeFile};

/// Famílias embutidas no app nativo: valem sem arquivo no pacote.
pub const EMBEDDED_FONTS: &[&str] = &["Geist", "Geist Mono", "Inter", "JetBrains Mono", "Instrument Sans", "Source Serif 4",
    "Plus Jakarta Sans", "IBM Plex Mono", "Manrope"];

pub const MAX_FONT_FILES: usize = 16;
/// Contraste mínimo do texto corrido; o apagado e as cores de código têm piso menor (aviso abaixo de 4,5).
pub const MIN_TEXT: f32 = 4.5;
pub const MIN_FAINT: f32 = 3.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report { pub errors: Vec<String>, pub warnings: Vec<String> }

impl Report {
    pub fn ok(&self) -> bool { self.errors.is_empty() }
}

pub fn valid_id(id: &str) -> bool {
    (2..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-') && !id.ends_with('-')
}

/// Caminho de fonte aceito no pacote: `fonts/<nome>.ttf` ou `.otf`, sem subpasta.
pub fn valid_font_path(path: &str) -> bool {
    let Some(name) = path.strip_prefix("fonts/") else { return false };
    let lower = name.to_ascii_lowercase();
    !name.is_empty() && name.len() <= 80 && !name.contains(['/', '\\']) && !name.starts_with('.')
        && (lower.ends_with(".ttf") || lower.ends_with(".otf"))
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
}

/// `files`: os arquivos de fonte que vêm junto (do pacote ou da pasta instalada).
pub fn validate(theme: &ThemeFile, files: &[&str]) -> Report {
    let mut r = Report::default();
    if theme.format != FORMAT { r.errors.push(format!("format {}: este app lê o formato {FORMAT}", theme.format)); }
    if !valid_id(&theme.id) { r.errors.push(format!("id \"{}\": use 2 a 40 caracteres a-z, 0-9 e hífen", theme.id)); }
    let name = theme.name.trim();
    if name.is_empty() || name.chars().count() > 60 { r.errors.push("name: de 1 a 60 caracteres".into()); }
    if theme.description.chars().count() > 300 { r.errors.push("description: até 300 caracteres".into()); }
    if theme.author.chars().count() > 80 { r.errors.push("author: até 80 caracteres".into()); }
    if theme.dark.is_none() && theme.light.is_none() { r.errors.push("o tema precisa de ao menos uma paleta: dark ou light".into()); }
    for (mode, palette) in [("dark", &theme.dark), ("light", &theme.light)] {
        if let Some(palette) = palette { check_palette(mode, palette, &mut r); }
    }
    for (key, value) in &theme.settings {
        if let Some(reason) = crate::settings::check(key, value) { r.errors.push(reason); }
    }
    check_fonts(theme, files, &mut r);
    if let Some(panel) = theme.radii.panel && !(0. ..=40.).contains(&panel) { r.errors.push("radii.panel: de 0 a 40".into()); }
    if let Some(control) = theme.radii.control && !(0. ..=24.).contains(&control) { r.errors.push("radii.control: de 0 a 24".into()); }
    r
}

fn check_fonts(theme: &ThemeFile, files: &[&str], r: &mut Report) {
    let fonts = &theme.fonts;
    if fonts.files.len() > MAX_FONT_FILES { r.errors.push(format!("fonts.files: no máximo {MAX_FONT_FILES} arquivos")); }
    for path in &fonts.files {
        if !valid_font_path(path) { r.errors.push(format!("fonts.files: \"{path}\" precisa ser fonts/<nome>.ttf ou .otf")); }
        else if !files.contains(&path.as_str()) { r.errors.push(format!("fonts.files: \"{path}\" não veio no pacote")); }
    }
    for (slot, family) in [("ui", &fonts.ui), ("reading", &fonts.reading), ("mono", &fonts.mono)] {
        let Some(family) = family else { continue };
        if family.trim().is_empty() || family.chars().count() > 64 { r.errors.push(format!("fonts.{slot}: nome de família de 1 a 64 caracteres")); continue; }
        if !EMBEDDED_FONTS.contains(&family.as_str()) && fonts.files.is_empty() {
            r.warnings.push(format!("fonts.{slot}: \"{family}\" não é embutida e o pacote não traz arquivo; sem ela instalada, o app usa a padrão"));
        }
    }
}

fn check_palette(mode: &str, p: &Palette, r: &mut Report) {
    if p.accent.uses_accent() { r.errors.push(format!("{mode}.accent: não pode usar \"accent\"")); return; }
    let accent = p.accent.resolve(0) >> 8;
    let resolve = |c: &Color| c.resolve(accent);
    let background = resolve(&p.background);
    if background & 0xff != 0xff || p.background.uses_accent() {
        r.errors.push(format!("{mode}.background: precisa ser opaco e fixo"));
        return;
    }
    let bg = background >> 8;
    let on_bg = |c: &Color| color::over(resolve(c), bg);
    let surfaces = [("background", bg), ("sidebar", on_bg(&p.sidebar)), ("surface", on_bg(&p.surface)), ("popover", on_bg(&p.popover))];
    // Fundo do destaque suave como o app desenha (`theme::accent_dim`): o `accent_soft` ou o destaque com alfa baixo.
    let soft = color::over(p.accent_soft.as_ref().map_or((accent << 8) | if mode == "dark" { 0x29 } else { 0x1f }, resolve), bg);
    let mut need = |name: &str, fg: u32, back: (&str, u32), min: f32, warn_below: Option<f32>| {
        let ratio = color::contrast(fg, back.1);
        if ratio < min {
            r.errors.push(format!("{mode}.{name} sobre {}: contraste {ratio:.2}:1, mínimo {min}:1", back.0));
        } else if let Some(warn) = warn_below && ratio < warn {
            r.warnings.push(format!("{mode}.{name} sobre {}: contraste {ratio:.2}:1, abaixo de {warn}:1", back.0));
        }
    };
    let text = on_bg(&p.text);
    for back in surfaces { need("text", text, back, MIN_TEXT, None); }
    let muted = on_bg(&p.text_muted);
    for back in &surfaces[..3] { need("text_muted", muted, *back, MIN_TEXT, None); }
    need("text_faint", on_bg(&p.text_faint), surfaces[0], MIN_FAINT, Some(MIN_TEXT));
    match &p.on_accent {
        // Rótulo curto e forte em botão: abaixo de 4,5:1 só avisa (o Clássico e o Neutro de sempre ficam abaixo).
        Some(on) => need("on_accent", on_bg(on), ("accent", accent), 0., Some(MIN_TEXT)),
        None => need("on_accent (automático)", color::on_accent(accent), ("accent", accent), 0., Some(MIN_TEXT)),
    }
    for (name, token) in [("accent_text", &p.accent_text), ("link", &p.link)] {
        if let Some(token) = token { need(name, on_bg(token), surfaces[0], MIN_TEXT, None); }
    }
    // O `accent_text` também é o texto das pílulas e seleções sobre o destaque suave.
    if let Some(token) = &p.accent_text { need("accent_text", on_bg(token), ("accent_soft", soft), MIN_TEXT, None); }
    // As abas ficam sobre a barra lateral (abas embaixo) ou o fundo (ou sobre `tab_background`).
    if let Some(tab) = &p.tab_text {
        for back in &surfaces[..2] { need("tab_text", on_bg(tab), *back, MIN_TEXT, None); }
        if let Some(tab_bg) = &p.tab_background {
            need("tab_text", on_bg(tab), ("tab_background", on_bg(tab_bg)), MIN_TEXT, None);
        }
    }
    if let Some(active_bg) = &p.tab_active_background {
        need("text", text, ("tab_active_background", on_bg(active_bg)), MIN_TEXT, None);
    }
    if let Some(comp_bg) = &p.composer_background {
        let comp = on_bg(comp_bg);
        need("text", text, ("composer_background", comp), MIN_TEXT, None);
        need("text_muted", muted, ("composer_background", comp), MIN_TEXT, None);
    }
    // O kit só usa o token no modo escuro. O campo aparece sobre o fundo, a barra lateral (filtro), os cartões e os
    // diálogos; o alfa dele é medido sobre cada um. O texto apagado é o placeholder.
    if mode == "dark" && let Some(input) = &p.input_background {
        let faint = on_bg(&p.text_faint);
        for (_, back) in surfaces {
            let fill = color::over(resolve(input), back);
            need("text", text, ("input_background", fill), MIN_TEXT, None);
            need("text_muted", muted, ("input_background", fill), MIN_TEXT, None);
            need("text_faint", faint, ("input_background", fill), MIN_FAINT, Some(MIN_TEXT));
        }
    }
    if let Some(code) = &p.code_text {
        // Sem fundo próprio, o código na linha fica sobre o destaque suave (`theme::inline_code`).
        let back = p.code_background.as_ref().map_or(soft, on_bg);
        need("code_text", on_bg(code), ("code_background", back), MIN_TEXT, None);
    }
    for (name, semantic) in [("success", &p.success), ("warning", &p.warning), ("danger", &p.danger), ("info", &p.info)] {
        let Some(s) = semantic else { continue };
        let color = resolve(&s.color);
        let fill = s.background.as_ref().map_or((color & 0xffffff00) | 0x1f, resolve);
        let back = color::over(fill, bg);
        let fg = s.text.as_ref().map_or(color::over(color, bg), on_bg);
        need(&format!("{name}.text"), fg, (&format!("{name}.background"), back), MIN_TEXT, None);
    }
    if let Some(syntax) = &p.syntax {
        let code_bg = surfaces[3];
        for (family, token) in syntax.entries() {
            if let Some(token) = token { need(&format!("syntax.{family}"), on_bg(token), code_bg, MIN_FAINT, Some(MIN_TEXT)); }
        }
    }
}
