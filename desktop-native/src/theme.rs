use gpui_kit::{component::{Theme, ThemeMode as KitMode}, *};
use std::sync::{OnceLock, RwLock, atomic::{AtomicBool, Ordering}};
use crate::appearance::{self, Background as Backdrop, BackgroundScope, DesktopText, Panels, Reading, SurfaceMaterial, Swatch, ThemeMode, Wallpaper};
use hangar_themes::{ThemeFile, color::{contrast, luminance}};

// Cores dos mocks aprovados (Task 12): o padrão é "Colados", opaco; "Caixa solta", ou colados sobre imagem ou área de
// trabalho "em tudo", deixa passar o que está atrás nas medidas de Transparência e Solidez. O nome de cada função diz o
// papel, não a cor.
/// `--font-mono` do web; sem a fonte instalada, o GPUI cai na padrão.
pub const MONO: &str = "JetBrainsMono Nerd Font";
/// Sans embutida no binário (`assets/fonts`), a "Sistema" das configurações.
pub const SANS: &str = "Geist";
/// Também embutida (`assets/fonts/inter`): escolha de Aparência que dispensa instalar.
pub const INTER: &str = "Inter";
pub const CODE_MONO: &str = "JetBrains Mono";

/// Guarda a escolha resolvida pelo kit antes de aplicar a preferência de código.
pub fn original_code_typography(cx: &App) -> (SharedString, Pixels) {
    static ORIGINAL: OnceLock<(SharedString, Pixels)> = OnceLock::new();
    ORIGINAL.get_or_init(|| {
        let theme = Theme::global(cx);
        (theme.mono_font_family.clone(), theme.mono_font_size)
    }).clone()
}

/// Raios do kit antes de o tema mexer: voltar ao Clássico devolve os de sempre.
fn original_radii(theme: &Theme) -> (Pixels, Pixels) {
    static ORIGINAL: OnceLock<(Pixels, Pixels)> = OnceLock::new();
    *ORIGINAL.get_or_init(|| (theme.radius, theme.radius_lg))
}

/// Um conjunto completo de cores: as quatro fixas (Clássico/Neutro × escuro/claro) e a do desktop.
/// `float_*` são as superfícies da caixa solta, que ficam sobre o fundo transparente.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub dark: bool,
    bg: u32, chrome: u32, boxed: u32, inset: u32, hover: u32, bubble: u32, selected: u32, elevated: u32, raised: u32,
    float_bg: u32, float_chrome: u32, float_boxed: u32, float_bubble: u32,
    text: u32, muted: u32, faint: u32, line: u32, line_strong: u32, accent: u32, on_accent: u32,
}

#[cfg(test)]
/// Pares aprovados, independentes do arquivo que o app carrega.
const CLASSIC_DARK: Colors = Colors { dark: true,
    bg: 0x111114, chrome: 0x1d1d22, boxed: 0x26262d, inset: 0x111114, hover: 0x29292f, bubble: 0x29292f, selected: 0x303049, elevated: 0x26262d, raised: 0x29292f,
    float_bg: 0x111114, float_chrome: 0x1d1d22, float_boxed: 0x26262d, float_bubble: 0x29292f,
    text: 0xf2f1f5, muted: 0xc5c3cc, faint: 0xaaa8b4, line: 0xf2f1f5, line_strong: 0xf2f1f5, accent: 0xa1a5fb, on_accent: 0x17172b };
#[cfg(test)]
const CLASSIC_LIGHT: Colors = Colors { dark: false,
    bg: 0xfdfcfc, chrome: 0xf0eff1, boxed: 0xfdfcfc, inset: 0xf0eff1, hover: 0xeae9ef, bubble: 0xeae9ef, selected: 0xe2e2f9, elevated: 0xfdfcfc, raised: 0xeae9ef,
    float_bg: 0xfdfcfc, float_chrome: 0xf0eff1, float_boxed: 0xfdfcfc, float_bubble: 0xeae9ef,
    text: 0x1c1b21, muted: 0x46454f, faint: 0x595761, line: 0x1c1b21, line_strong: 0x1c1b21, accent: 0x5256c2, on_accent: 0xfdfdfe };
#[cfg(test)]
const NEUTRAL_DARK: Colors = Colors { dark: true,
    bg: 0x171717, chrome: 0x1c1c1c, boxed: 0x222222, inset: 0x121212, hover: 0x272727, bubble: 0x262626, selected: 0x2a2a2a, elevated: 0x2a2a2a, raised: 0x242424,
    float_bg: 0x171717, float_chrome: 0x1c1c1c, float_boxed: 0x262626, float_bubble: 0x303030,
    text: 0xebebeb, muted: 0xa0a0a0, faint: 0x8a8a8a, line: 0xebebeb, line_strong: 0xebebeb, accent: 0x459bf7, on_accent: 0xffffff };
#[cfg(test)]
const NEUTRAL_LIGHT: Colors = Colors { dark: false,
    bg: 0xffffff, chrome: 0xf7f7f7, boxed: 0xffffff, inset: 0xf2f2f2, hover: 0xececec, bubble: 0xececec, selected: 0xe8e8e8, elevated: 0xffffff, raised: 0xefefef,
    float_bg: 0xf7f7f7, float_chrome: 0xffffff, float_boxed: 0xffffff, float_bubble: 0xe8e8e8,
    text: 0x2b2b2b, muted: 0x5e5e5e, faint: 0x6f6f6f, line: 0x2b2b2b, line_strong: 0x2b2b2b, accent: 0x0863c4, on_accent: 0xffffff };

/// Destaques oferecidos em Aparência › Cor. O primeiro é trocado pelo destaque da paleta; no claro os tons
/// escurecem para o texto em destaque ler sobre fundo claro.
pub const ACCENTS: [u32; 7] = [0x7c87e8, 0x9b7cf0, 0xf08a4b, 0xe9b93f, 0x3fbf6f, 0x3cc4d6, 0xe070b0];
const ACCENTS_LIGHT: [u32; 7] = [0x5b6ad0, 0x7a55d6, 0xc8622a, 0xa87a12, 0x238a4f, 0x1a8a9a, 0xb8457f];
/// Tintas de fundo; a primeira é "sem tinta" e é trocada pela cor base na amostra.
pub const TINTS: [u32; 4] = [0x18151a, 0x1d1a2e, 0x2a1a1a, 0x1a2a20];
const TINTS_LIGHT: [u32; 4] = [0xf6f3ee, 0xdfe2f7, 0xf6dfdc, 0xdcefe2];

static SYSTEM_DARK: AtomicBool = AtomicBool::new(true);
static DESKTOP: RwLock<Option<Colors>> = RwLock::new(None);

static BACKDROP_READY: AtomicBool = AtomicBool::new(false);

/// A imagem do fundo (arquivo escolhido ou papel de parede em Vidro) está carregada e pode ser desenhada.
pub fn set_backdrop_ready(ready: bool) { BACKDROP_READY.store(ready, Ordering::Relaxed); }

/// Preferência clara/escura do sistema, lida da janela (no Wayland vem do portal).
pub fn set_system_dark(dark: bool) { SYSTEM_DARK.store(dark, Ordering::Relaxed); }

/// Paleta do papel de parede já traduzida; `None` volta a desenhar como Automático.
pub fn set_desktop(colors: Option<Colors>) -> bool {
    let mut current = DESKTOP.write().unwrap_or_else(|e| e.into_inner());
    if *current == colors { return false; }
    *current = colors;
    true
}

fn desktop() -> Option<Colors> { *DESKTOP.read().unwrap_or_else(|e| e.into_inner()) }

/// Cor de estado do tema: ícone e ponto, texto sobre a pílula e o fundo da pílula (`0xrrggbbaa`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Semantic { color: u32, text: Option<u32>, fill: Option<u32> }

/// Os campos opcionais vêm do tema. Sem eles, as funções abaixo calculam como antes dos temas.
#[derive(Clone, Debug)]
struct Look {
    colors: Colors,
    legacy: bool,
    classic: bool,
    neutral: bool,
    border: Option<u32>, border_strong: Option<u32>,
    accent_soft: Option<u32>, accent_text: Option<u32>, link: Option<u32>, glow: Option<u32>, tab_text: Option<u32>,
    logo_middle: Option<u32>, logo_inner: Option<u32>,
    tab_active_background: Option<u32>, tab_active_border: Option<u32>, tab_background: Option<u32>, tab_border: Option<u32>,
    composer_background: Option<u32>, composer_border: Option<u32>, input_background: Option<u32>,
    code_background: Option<u32>, code_text: Option<u32>,
    /// Sucesso, aviso, perigo e informação.
    semantic: [Option<Semantic>; 4],
    syntax: Vec<(&'static str, u32)>,
    panel_radius: f32, control_radius: Option<f32>, pill: bool,
    ui_font: &'static str, reading_font: Option<&'static str>,
}

/// Destaque da amostra escolhida em Aparência › Cor; `None` é o do tema.
fn chosen_accent(a: &appearance::Appearance, dark: bool) -> Option<u32> {
    match a.colors(dark).accent {
        Swatch::Preset(0) => None,
        Swatch::Preset(n) => (if dark { &ACCENTS[..] } else { &ACCENTS_LIGHT[..] }).get(n).copied(),
        Swatch::Custom(hex) => Some(hex.0),
    }
}

fn intern(name: &str) -> &'static str { appearance::FontName::intern(name).0 }

/// Monta o `Look`. `plain` (Desktop pintando) deixa só fontes e raios: as cores do tema foram medidas contra o fundo
/// dele, não contra o do papel de parede.
fn build_look(theme: &ThemeFile, dark: bool, swatch: Option<u32>, system: Option<u32>, plain: bool) -> Look {
    use hangar_themes::color::{on_accent as readable_on, over};
    let (palette, palette_dark) = match (theme.palette(dark), theme.palette(!dark)) {
        (Some(p), _) => (p, dark),
        (None, Some(p)) => (p, !dark),
        (None, None) => {
            let classic = hangar_themes::builtin::get(hangar_themes::builtin::CLASSIC).expect("Clássico embutido");
            (classic.palette(dark).or_else(|| classic.palette(!dark)).expect("Clássico tem paleta"), dark)
        }
    };
    let base_accent = palette.accent.resolve(0) >> 8;
    let system = system.filter(|_| theme.accent_source == hangar_themes::AccentSource::System);
    let accent = swatch.or(system).unwrap_or(base_accent);
    let bg = palette.background.resolve(accent) >> 8;
    let solid = |c: &hangar_themes::Color| over(c.resolve(accent), bg);
    let rgb_of = |c: &hangar_themes::Color| c.resolve(accent) >> 8;
    let raw = |c: &hangar_themes::Color| c.resolve(accent);
    // Token fixo foi medido com o destaque da paleta; com outra amostra, só o que acompanha o destaque continua valendo.
    let follows = |c: &&hangar_themes::Color| c.uses_accent() || accent == base_accent;
    use hangar_themes::builtin::{CLASSIC, CLASSIC_BEFORE, NEUTRAL};
    let legacy = matches!(theme.id.as_str(), CLASSIC | CLASSIC_BEFORE | NEUTRAL);
    let classic = theme.id == hangar_themes::builtin::CLASSIC && !plain;
    // Campo, legenda e código do Clássico são neutros mesmo com outra cor de ação.
    let independent = |c: &&hangar_themes::Color| classic || follows(c);
    let (chrome, boxed, bubble) = (solid(&palette.sidebar), solid(&palette.surface), solid(&palette.user_bubble));
    let line = palette.line.as_ref().map_or(rgb_of(&palette.text), rgb_of);
    let on_accent = match &palette.on_accent {
        Some(on) if accent == base_accent => solid(on),
        // No meio da escala até o quase preto pode perder contraste. A amostra da pessoa não muda.
        _ if classic => readable_ink(accent),
        on if legacy => if luminance(accent) > 0.45 { 0x1a1718 } else { on.as_ref().map_or(0xffffff, solid) },
        _ => readable_on(accent),
    };
    let colors = Colors { dark: palette_dark, bg, chrome, boxed, inset: solid(&palette.inset), hover: solid(&palette.hover), bubble,
        selected: solid(&palette.selected), elevated: solid(&palette.popover), raised: solid(&palette.raised),
        float_bg: palette.floating_background.as_ref().map_or(bg, solid),
        float_chrome: palette.floating_sidebar.as_ref().map_or(chrome, solid),
        float_boxed: palette.floating_surface.as_ref().map_or(boxed, solid),
        float_bubble: palette.floating_bubble.as_ref().map_or(bubble, solid),
        text: solid(&palette.text), muted: solid(&palette.text_muted), faint: solid(&palette.text_faint),
        line, line_strong: palette.line_strong.as_ref().map_or(line, rgb_of), accent, on_accent };
    let fonts = &theme.fonts;
    let mut look = Look { colors, legacy, classic, neutral: theme.id == hangar_themes::builtin::NEUTRAL,
        border: None, border_strong: None, accent_soft: None, accent_text: None, link: None, glow: None, tab_text: None,
        logo_middle: None, logo_inner: None,
        tab_active_background: None, tab_active_border: None, tab_background: None, tab_border: None,
        composer_background: None, composer_border: None, input_background: None,
        code_background: None, code_text: None,
        semantic: [None; 4], syntax: Vec::new(),
        panel_radius: theme.radii.panel.unwrap_or(24.), control_radius: theme.radii.control, pill: theme.radii.pill,
        ui_font: fonts.ui.as_deref().map_or(SANS, intern), reading_font: fonts.reading.as_deref().map(intern) };
    if plain { return look; }
    look.border = palette.border.as_ref().map(raw);
    look.border_strong = palette.border_strong.as_ref().map(raw);
    look.accent_soft = palette.accent_soft.as_ref().filter(follows).map(raw);
    // Com outro destaque (o do sistema ou a amostra), o texto que o acompanha só fica se ainda chega a 4,5:1; senão, o
    // cálculo do app, que clareia ou escurece o destaque.
    let readable = |c: &u32| accent == base_accent || contrast(*c, bg) >= 4.5;
    look.accent_text = palette.accent_text.as_ref().filter(follows).map(solid).filter(readable);
    look.link = palette.link.as_ref().filter(follows).map(solid).filter(readable);
    look.glow = palette.glow.as_ref().filter(follows).map(raw);
    look.logo_middle = palette.logo_middle.as_ref().filter(follows).map(solid);
    look.logo_inner = palette.logo_inner.as_ref().filter(follows).map(solid);
    look.tab_text = palette.tab_text.as_ref().filter(independent).map(solid);
    look.tab_active_background = palette.tab_active_background.as_ref().filter(follows).map(raw);
    look.tab_active_border = palette.tab_active_border.as_ref().filter(follows).map(raw);
    look.tab_background = palette.tab_background.as_ref().filter(follows).map(raw);
    look.tab_border = palette.tab_border.as_ref().filter(follows).map(raw);
    look.composer_background = palette.composer_background.as_ref().filter(follows).map(raw);
    look.composer_border = palette.composer_border.as_ref().filter(follows).map(raw);
    look.input_background = palette.input_background.as_ref().filter(independent).map(raw);
    look.code_background = palette.code_background.as_ref().map(raw);
    look.code_text = palette.code_text.as_ref().filter(independent).map(solid);
    if classic && accent != base_accent {
        let selected = mix(chrome, accent, 0.10);
        let soft = mix(bg, accent, if dark { 0.16 } else { 0.12 });
        look.colors.selected = selected;
        look.tab_active_background = Some((selected << 8) | 0xff);
        look.accent_soft = Some((soft << 8) | 0xff);
        let mut ink = accent;
        for step in 1..=10 {
            if [bg, chrome, boxed, bubble, selected, soft].into_iter().all(|back| contrast(ink, back) >= 4.5) { break; }
            ink = mix(accent, colors.text, step as f32 / 10.);
        }
        look.accent_text = Some(ink);
    }
    look.semantic = [&palette.success, &palette.warning, &palette.danger, &palette.info].map(|s| s.as_ref().map(|s| Semantic {
        color: solid(&s.color), text: s.text.as_ref().map(solid), fill: s.background.as_ref().map(raw) }));
    if let Some(syntax) = &palette.syntax {
        look.syntax = syntax.entries().into_iter().filter_map(|(family, c)| Some((family, solid(c?)))).collect();
    }
    look
}

// A página do Assistente tem as cores que a pessoa escolheu nela; fora dela ninguém as vê.
thread_local! { static PAGE: std::cell::RefCell<Option<std::sync::Arc<Look>>> = const { std::cell::RefCell::new(None) }; }

fn page() -> Option<std::sync::Arc<Look>> { PAGE.with(|page| page.borrow().clone()) }

/// O que se monta agora é da página do Assistente (`with_page`).
pub fn in_page() -> bool { PAGE.with(|page| page.borrow().is_some()) }

/// Monta `draw` com as cores da página do Assistente no lugar das do tema. Vale para a cor lida na montagem: o componente
/// do kit, que lê o tema ao desenhar, recebe a cor pronta.
pub fn with_page<R>(colors: &hangar_assistant_look::Colors, draw: impl FnOnce() -> R) -> R {
    struct Restore(Option<std::sync::Arc<Look>>);
    impl Drop for Restore {
        fn drop(&mut self) { let before = self.0.take(); PAGE.with(|page| *page.borrow_mut() = before); }
    }
    let look = std::sync::Arc::new(page_look(colors));
    let _restore = Restore(PAGE.with(|page| page.borrow_mut().replace(look)));
    draw()
}

fn page_look(page: &hangar_assistant_look::Colors) -> Look {
    let (bg, text, muted) = (page.background, page.text, page.muted);
    let step = |t: f32| mix(bg, text, t);
    let opaque = |color: u32| Some((color << 8) | 0xff);
    let colors = Colors { dark: luminance(bg) < luminance(text), bg, chrome: bg, boxed: bg, inset: step(0.05), hover: step(0.08), bubble: step(0.08),
        selected: step(0.12), elevated: step(0.06), raised: step(0.1), float_bg: bg, float_chrome: bg, float_boxed: bg, float_bubble: step(0.08),
        text, muted, faint: muted, line: text, line_strong: text, accent: page.button, on_accent: page.button_text };
    Look { colors, legacy: false, classic: false, neutral: false, border: opaque(page.border), border_strong: opaque(mix(bg, muted, 0.55)),
        accent_soft: None, accent_text: Some(text), link: Some(text), glow: None, tab_text: None, logo_middle: None, logo_inner: None,
        tab_active_background: None, tab_active_border: None, tab_background: None, tab_border: None,
        composer_background: None, composer_border: None, input_background: None, code_background: None, code_text: None,
        semantic: std::array::from_fn(|at| (at == State::Warning as usize).then_some(Semantic { color: page.warning, text: None, fill: None })), ..(*look()).clone() }
}

/// O fundo atrás das peças: um degrau mais escuro que elas.
pub fn page_floor() -> Hsla { let c = colors(); rgb(if c.dark { mix(c.bg, 0x000000, 0.3) } else { mix(c.bg, c.text, 0.06) }).into() }

type LookKey = (u64, &'static str, bool, Option<u32>, Option<u32>, bool);

/// O tema ativo resolvido; refeito só quando muda tema, pasta de temas, modo, destaque ou Desktop.
fn look() -> std::sync::Arc<Look> {
    if let Some(page) = page() { return page; }
    let a = appearance::get();
    let dark = is_dark();
    look_for(&a, dark, chosen_accent(&a, dark), desktop_active().is_some())
}

fn look_for(a: &appearance::Appearance, dark: bool, swatch: Option<u32>, plain: bool) -> std::sync::Arc<Look> {
    static CACHE: RwLock<Vec<(LookKey, std::sync::Arc<Look>)>> = RwLock::new(Vec::new());
    let id = crate::themes::drawn_id(a);
    let key: LookKey = (crate::themes::generation(), id, dark, swatch, crate::system_accent::get(), plain);
    if let Some((_, hit)) = CACHE.read().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) { return hit.clone(); }
    let theme = crate::themes::entry_for(id);
    let built = std::sync::Arc::new(build_look(&theme, dark, swatch, key.4, plain));
    let mut cache = CACHE.write().unwrap_or_else(|e| e.into_inner());
    // Poucas combinações vivas (modo, amostra, Desktop); a lista curta não cresce com o uso.
    if cache.len() >= 8 { cache.remove(0); }
    cache.push((key, built.clone()));
    built
}

/// As cores do tema ativo num modo, com o destaque dele (amostras e miniaturas).
fn theme_colors(dark: bool) -> Colors { look_for(&appearance::get(), dark, None, false).colors }

/// Desktop sem paleta (fora do ar, outro servidor, sem rice) desenha como Automático.
fn desktop_active() -> Option<Colors> {
    let a = appearance::get();
    if a.theme != ThemeMode::Desktop || in_page() { return None; }
    let mut colors = desktop()?;
    if a.desktop_text == DesktopText::App {
        let app = theme_colors(colors.dark);
        (colors.text, colors.muted, colors.faint) = (app.text, app.muted, app.faint);
    }
    Some(colors)
}

pub fn is_dark() -> bool {
    if let Some(page) = page() { return page.colors.dark; }
    match appearance::get().theme {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::Auto => SYSTEM_DARK.load(Ordering::Relaxed),
        ThemeMode::Desktop => desktop().map_or(SYSTEM_DARK.load(Ordering::Relaxed), |c| c.dark),
    }
}

/// Um tema removido volta ao Clássico. Cópias instaladas e a paleta do papel de parede têm desenho próprio.
pub fn classic() -> bool { look().classic }

fn legacy_colors() -> bool { let look = look(); look.legacy && !look.classic }

/// Superfície, seleção, hover e divisória exclusivos da barra de conversas.
pub fn conversation_sidebar() -> (Hsla, Hsla, Hsla, Hsla) {
    if classic() { return (chrome(), selected_row(), boxed(), border()); }
    if !look().legacy { return (chrome(), selected_row(), hover(), border()); }
    let dark = is_dark();
    let colors = if dark { [0x181818, 0x2f2f2f, 0x313131, 0x242424] }
        else { [0xf7f7f7, 0xe3e3e3, 0xeaeaea, 0xd9d9d9] };
    if see_through() {
        // Seleção e realce cheios virariam retângulos chapados sobre o painel translúcido.
        let ink = if dark { 1. } else { 0. };
        return (hex(colors[0], panel_alpha()), hsla(0., 0., ink, 0.10), hsla(0., 0., ink, 0.06), rgb(colors[3]).into());
    }
    (rgb(colors[0]).into(), rgb(colors[1]).into(), rgb(colors[2]).into(), rgb(colors[3]).into())
}

/// Estados da barra de conversas.
pub fn conversation_status(state: &str) -> Hsla {
    let dark = is_dark();
    if state == "idle" { return faint(); }
    if !legacy_colors() {
        return match state {
            "input" => info(),
            "failed" | "problem" | "dead" => danger_text(),
            "queued" | "uncertain" => warning_text(),
            "limited" => limited(),
            _ => muted(),
        };
    }
    rgb(match state {
        "input" => if dark { 0x70b0ff } else { 0x155eae },
        "failed" | "problem" | "dead" => if dark { 0xff8585 } else { 0xb42323 },
        "queued" | "uncertain" => if dark { 0xfbbf24 } else { 0x874b00 },
        "limited" => if dark { 0xc98cff } else { 0x7433ad },
        _ => if dark { 0xa0a0a0 } else { 0x565656 },
    }).into()
}

/// O Desktop está pintando agora com a paleta do papel de parede (não caiu no Automático).
pub fn desktop_painting() -> bool { desktop_active().is_some() }

fn colors() -> Colors { desktop_active().unwrap_or_else(|| look().colors) }

/// Cores das miniaturas da página de Aparência: (barra lateral, conversa, linhas de texto).
pub fn thumbnail(dark: bool) -> (Hsla, Hsla, Hsla) {
    let c = theme_colors(dark);
    (rgb(c.chrome).into(), rgb(c.bg).into(), hex(c.faint, 0.55))
}

/// Miniatura de um tema da galeria: fundo, barra, bolha, texto, apagado, destaque, texto sobre ele e o raio dos controles.
pub struct ThemeSwatch { pub background: Hsla, pub sidebar: Hsla, pub bubble: Hsla, pub text: Hsla, pub faint: Hsla,
    pub accent: Hsla, pub on_accent: Hsla, pub radius: f32 }

pub fn theme_swatch(theme: &ThemeFile) -> ThemeSwatch {
    let dark = theme.only_mode().unwrap_or_else(|| theme.dark.is_some());
    let look = build_look(theme, dark, None, crate::system_accent::get(), false);
    let c = look.colors;
    ThemeSwatch { background: rgb(c.bg).into(), sidebar: rgb(c.chrome).into(), bubble: rgb(c.bubble).into(), text: rgb(c.text).into(),
        faint: hex(c.faint, 0.55), accent: rgb(c.accent).into(), on_accent: rgb(c.on_accent).into(),
        radius: look.control_radius.unwrap_or(8.) }
}

/// Captura a paleta efetiva atual do app (modo, destaque e tinta) pronta para salvar como tema do usuário.
pub fn snapshot_palette(base: &ThemeFile, a: &appearance::Appearance) -> (bool, hangar_themes::Palette) {
    // Desktop pintando: a tela mostra a paleta do papel de parede, sem tinta e sem os tokens do tema, como no desenho.
    let desktop = if a.theme == ThemeMode::Desktop { desktop_active() } else { None };
    let dark = match a.theme {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::Auto => SYSTEM_DARK.load(Ordering::Relaxed),
        ThemeMode::Desktop => desktop.map_or(SYSTEM_DARK.load(Ordering::Relaxed), |c| c.dark),
    };
    let swatch = chosen_accent(a, dark);
    let system = crate::system_accent::get();
    let look = build_look(base, dark, swatch, system, false);
    let mode_colors = a.colors(dark);
    let tint = match mode_colors.tint {
        _ if desktop.is_some() => None,
        Swatch::Preset(0) => None,
        Swatch::Preset(n) => (if dark { &TINTS[..] } else { &TINTS_LIGHT[..] }).get(n).copied(),
        Swatch::Custom(appearance::Hex(h)) => Some(h),
    }.map(|color| (color, mode_colors.tint_strength as f32 / 100.));
    let apply_tint = |c: u32| tint.map_or(c, |(t, strength)| mix(c, t, strength));
    let hex_color = |c: u32| hangar_themes::Color::parse(&format!("#{c:06x}")).expect("hex válido");

    let mut palette = base.palette(dark).or_else(|| base.palette(!dark)).unwrap_or_else(|| {
        let classic = hangar_themes::builtin::get(hangar_themes::builtin::CLASSIC).expect("Clássico embutido");
        classic.palette(dark).or_else(|| classic.palette(!dark)).expect("Clássico tem paleta")
    }).clone();
    let base_accent = palette.accent.resolve(0) >> 8;
    let c = desktop.unwrap_or(look.colors);
    palette.background = hex_color(apply_tint(c.bg));
    palette.sidebar = hex_color(apply_tint(c.chrome));
    palette.surface = hex_color(c.boxed);
    palette.inset = hex_color(c.inset);
    palette.hover = hex_color(c.hover);
    palette.user_bubble = hex_color(c.bubble);
    palette.selected = hex_color(c.selected);
    palette.popover = hex_color(c.elevated);
    palette.raised = hex_color(c.raised);
    palette.text = hex_color(c.text);
    palette.text_muted = hex_color(c.muted);
    palette.text_faint = hex_color(c.faint);
    palette.accent = hex_color(c.accent);
    palette.on_accent = Some(hex_color(c.on_accent));
    if desktop.is_some() {
        palette.line = Some(hex_color(c.line));
        palette.line_strong = Some(hex_color(c.line_strong));
        palette.floating_background = Some(hex_color(c.float_bg));
        palette.floating_sidebar = Some(hex_color(c.float_chrome));
        palette.floating_surface = Some(hex_color(c.float_boxed));
        palette.floating_bubble = Some(hex_color(c.float_bubble));
        for slot in [
            &mut palette.border, &mut palette.border_strong, &mut palette.accent_soft, &mut palette.accent_text, &mut palette.link,
            &mut palette.glow, &mut palette.tab_text, &mut palette.tab_active_background, &mut palette.tab_active_border,
            &mut palette.logo_middle, &mut palette.logo_inner,
            &mut palette.tab_background, &mut palette.tab_border, &mut palette.composer_background, &mut palette.composer_border,
            &mut palette.input_background, &mut palette.code_background, &mut palette.code_text,
        ] { *slot = None; }
        for slot in [&mut palette.success, &mut palette.warning, &mut palette.danger, &mut palette.info] { *slot = None; }
        palette.syntax = None;
    } else if c.accent != base_accent && base.id == hangar_themes::builtin::CLASSIC {
        palette.accent_soft = look.accent_soft.map(|rgba| hex_color(rgba >> 8));
        palette.accent_text = look.accent_text.map(hex_color);
        palette.tab_active_background = Some(hex_color(c.selected));
    } else if c.accent != base_accent {
        for slot in [
            &mut palette.accent_soft, &mut palette.accent_text, &mut palette.link, &mut palette.glow,
            &mut palette.logo_middle, &mut palette.logo_inner,
            &mut palette.tab_text, &mut palette.tab_active_background, &mut palette.tab_active_border,
            &mut palette.tab_background, &mut palette.tab_border,
            &mut palette.composer_background, &mut palette.composer_border, &mut palette.input_background, &mut palette.code_text,
        ] {
            if slot.as_ref().is_some_and(|col| !col.uses_accent()) { *slot = None; }
        }
    }
    (c.dark, palette)
}

/// Miniatura de um tema nas cores dele: barra lateral, bolha, linhas de texto e o botão de destaque. A galeria da
/// Aparência e a novidade dos temas desenham a mesma peça.
pub fn theme_art(s: &ThemeSwatch, height: f32) -> Div {
    let bars = |color: Hsla, widths: &[f32]| div().flex().flex_col().gap(px(5.))
        .children(widths.iter().map(|w| div().h(px(4.)).w(relative(*w)).rounded(px(2.)).bg(color)));
    let corner = px(s.radius.min(6.));
    div().h(px(height)).w_full().rounded(px(8.)).overflow_hidden().bg(s.background).flex()
        .border_1().border_color(border())
        .child(div().w(relative(0.24)).h_full().bg(s.sidebar).p(px(5.)).child(bars(s.faint, &[0.8, 0.6])))
        .child(div().flex_1().min_w_0().p(px(6.)).flex().flex_col().gap(px(5.))
            .child(div().flex().justify_end().child(div().w(relative(0.45)).h(px(9.)).rounded(corner).bg(s.bubble)))
            .child(bars(s.text.alpha(0.75), &[0.85]))
            .child(bars(s.faint, &[0.6]))
            .child(div().flex().justify_end().child(div().px(px(6.)).h(px(13.)).rounded(corner).bg(s.accent).flex().items_center()
                .text_size(px(8.5)).font_weight(FontWeight::SEMIBOLD).text_color(s.on_accent).child("Aa"))))
}

/// Fonte da interface: a do tema, ou a Geist embutida.
pub fn ui_font() -> &'static str { look().ui_font }

/// Fonte do texto das respostas: a escolhida em Aparência › Fonte; com "Sistema", a de leitura do tema (a serifa do
/// Claude), ou a da interface.
pub fn answer_font() -> &'static str {
    match appearance::get().font {
        appearance::Font::System => { let look = look(); look.reading_font.unwrap_or(look.ui_font) }
        other => other.family(),
    }
}

/// Raio dos controles (botão, campo, cartão) que o tema define; sem ele, o de cada peça.
pub fn control_radius() -> Option<f32> { look().control_radius }

/// Canto das abas e das faixas de abas: pílula quando o tema pede (Claude e Fiorde), senão o de cada peça.
pub fn tab_radius(normal: f32, height: f32) -> f32 { if look().pill { height / 2. } else { normal } }

/// Miniatura do Desktop: a paleta real quando já chegou; sem ela, um violeta de papel de parede genérico.
pub fn desktop_thumbnail() -> (Hsla, Hsla, Hsla) {
    match desktop() {
        Some(c) => (rgb(c.chrome).into(), rgb(c.bg).into(), hex(c.faint, 0.55)),
        None => (rgb(0x2a2346).into(), rgba(0x0a080e80).into(), rgba(0xffffff4d).into()),
    }
}

/// Miniatura dos painéis: fundo da janela e das barras, colados ou soltos sobre um fundo.
pub fn panels_thumbnail(floating: bool) -> (Hsla, Hsla, Hsla) {
    let c = colors();
    if floating { (hex(mix(c.accent, c.bg, 0.72), 1.), hex(c.float_chrome, 0.72), hex(c.line, 0.12)) }
    else { (rgb(c.inset).into(), rgb(c.chrome).into(), hex(c.line, 0.08)) }
}

/// Miniatura da moldura: cor das barras, do conteúdo e da linha.
pub fn layout_thumbnail() -> (Hsla, Hsla, Hsla) {
    let c = colors();
    (rgb(c.chrome).into(), rgb(c.bg).into(), hex(c.line, 0.16))
}

fn floating() -> bool { appearance::get().panels == Panels::Floating }
pub fn is_floating() -> bool { floating() }

/// Imagem ou área de trabalho atrás da janela inteira: aí os painéis colados também deixam o fundo aparecer, como no web.
fn backdrop_everywhere() -> bool {
    let a = appearance::get();
    a.busy_background() && a.background_scope == BackgroundScope::Everywhere
}

/// Tema claro da galeria, fora do Clássico, do Neutro e das cores do papel de parede.
fn light_theme() -> bool { !legacy() && !desktop_painting() && !colors().dark }

/// Painel solto de tema claro sobre fundo liso é cheio: translúcido, a própria sombra aparecia por baixo dele como mancha.
pub fn solid_float() -> bool { floating() && sheet_filled() && light_theme() }

/// Os painéis deixam passar o que está atrás: soltos quase sempre, colados só com fundo ocupado "em tudo".
pub fn see_through() -> bool { floating() && !solid_float() || backdrop_everywhere() }

fn hex(value: u32, alpha: f32) -> Hsla { Hsla::from(rgb(value)).alpha(alpha) }

/// Tinta do modo atual já resolvida; o Desktop não tem tinta, a cor vem do papel de parede.
fn tint_color() -> Option<(u32, f32)> {
    if desktop_painting() || in_page() { return None; }
    let a = appearance::get();
    let dark = is_dark();
    let mode = a.colors(dark);
    let color = match mode.tint {
        Swatch::Preset(0) => return None,
        Swatch::Preset(n) => *(if dark { &TINTS[..] } else { &TINTS_LIGHT[..] }).get(n)?,
        Swatch::Custom(hex) => hex.0,
    };
    Some((color, mode.tint_strength as f32 / 100.))
}

fn tinted(base: u32, alpha: f32) -> Hsla {
    hex(tint_color().map_or(base, |(t, strength)| mix(base, t, strength)), alpha)
}

pub(crate) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}


fn solidity() -> f32 { appearance::get().solidity as f32 / 100. }

/// Vidro nos painéis: Vidro escolhido e uma imagem desenhada pela própria janela atrás deles "em tudo". A área de
/// trabalho crua (fundo Janela) fica fora da janela e não tem o que borrar.
pub fn panel_glass() -> bool {
    let a = appearance::get();
    a.surface_material == SurfaceMaterial::Glass && backdrop_everywhere() && BACKDROP_READY.load(Ordering::Relaxed)
        && !(a.background == Backdrop::Desktop && a.wallpaper == Wallpaper::Window)
}

/// Tinta sobre o desfoque: com ele segurando a leitura, desce até a do Zeron (0,15). O quadrado dá passos finos na
/// ponta leve da Solidez, e 100 continua opaco.
fn glass_tint() -> f32 { let s = solidity(); 0.15 + 0.85 * s * s }

/// Quanto os painéis translúcidos tapam o fundo: a tinta do vidro quando há desfoque atrás. Sem ele, no escuro, a do vidro
/// líquido do Electron (`--glass-bg`: 0,22 a 0,92 pela Solidez), para o mesmo número dar a mesma barra nos dois apps; o
/// claro do web usa outro vidro ali (branco fino deixa a tinta escura de trás atravessar) e fica na Solidez crua.
fn panel_alpha() -> f32 {
    if panel_glass() { return glass_tint(); }
    let s = solidity();
    if colors().dark { 0.22 + 0.70 * s } else { s }
}

/// Alfa do fundo da janela: a Transparência só vale com Imagem ou Desktop atrás; Liso, Textura e Luz são
/// opacos, senão o papel de parede do sistema vazaria por um fundo que a pessoa escolheu liso.
fn window_alpha() -> f32 {
    let a = appearance::get();
    if floating() && a.busy_background() { 1. - a.transparency as f32 / 100. } else { 1. }
}

/// Fundo da janela. Colados é opaco; na caixa solta a Transparência diz quanto da imagem ou do desktop aparece.
pub fn background() -> Hsla {
    let c = colors();
    tinted(if floating() { c.float_bg } else { c.bg }, window_alpha())
}

/// Pintura da raiz: a cor do Liso, o gradiente da Textura e da Luz, ou nada quando a camada de fundo desenha
/// imagem ou deixa ver a área de trabalho.
pub fn window_fill() -> Background {
    let a = appearance::get();
    match a.background {
        // Imagem que não abriu (sumiu, estragou, ainda lendo) cai no Liso, que é sempre legível.
        Backdrop::Image if !BACKDROP_READY.load(Ordering::Relaxed) => background().into(),
        Backdrop::Plain => background().into(),
        Backdrop::Image | Backdrop::Desktop => transparent_black().into(),
        Backdrop::Texture | Backdrop::Light => {
            let c = colors();
            let alpha = window_alpha();
            let base = if floating() { c.float_bg } else { c.bg };
            // Um degrau mais fundo em cima e um toque do destaque embaixo, como o gradiente da Textura do web.
            let top = mix(base, if c.dark { 0x000000 } else { 0x6b5f55 }, if c.dark { 0.22 } else { 0.03 });
            let bottom = mix(base, accent_hex(), if c.dark { 0.05 } else { 0.04 });
            linear_gradient(180., linear_color_stop(tinted(top, alpha), 0.), linear_color_stop(tinted(bottom, alpha), 1.))
        }
    }
}

/// Véu sobre a imagem ou a área de trabalho: a Transparência diz quanto dela atravessa, sem nunca chegar a crua.
pub fn veil() -> Hsla {
    let c = colors();
    tinted(if floating() { c.float_bg } else { c.bg }, 1. - appearance::get().transparency as f32 / 100. * 0.9)
}

/// Se a paleta desenhada agora é escura; num tema de paleta única pode divergir de `is_dark`, que é o pedido.
pub fn palette_dark() -> bool { colors().dark }

/// Opacidade do grão: no claro ele aparece muito mais.
pub fn grain_opacity() -> f32 { if colors().dark { 0.05 } else { 0.03 } }

/// Luz fria da Luz, no alto à esquerda.
/// Nome da aba de sessão fechada: o do tema, ou `fallback` (a cor que cada tipo de aba já usava).
pub fn tab_text(fallback: Hsla) -> Hsla { look().tab_text.map_or(fallback, |c| rgb(c).into()) }

pub fn glow() -> Hsla {
    match look().glow { Some(glow) => rgba(glow).into(), None => accent().alpha(if colors().dark { 0.30 } else { 0.20 }) }
}

/// Folha atrás da conversa na Leitura Folha: a Solidez diz quanto ela tapa o fundo.
pub fn sheet() -> Hsla { hex(colors().elevated, appearance::get().sheet_solidity as f32 / 100.) }
pub fn sheet_shadow() -> Vec<BoxShadow> {
    let alpha = if colors().dark { 0.28 } else { 0.10 };
    vec![BoxShadow { color: hsla(0., 0., 0., alpha), offset: point(px(0.), px(10.)), blur_radius: px(30.), spread_radius: px(0.), inset: false }]
}

/// No modo Texto a conversa volta para o branco (escuro) ou o preto (claro) na medida do Contraste;
/// o secundário e o apagado sobem num passo menor, como no web.
fn reading(color: u32, weight: f32) -> Hsla {
    let a = appearance::get();
    if a.effective_reading() != Reading::Text { return rgb(color).into(); }
    let dark = colors().dark;
    rgb(mix(color, if dark { 0xffffff } else { 0x000000 }, a.text_contrast as f32 / 100. * weight)).into()
}
/// Barra lateral, painel de contexto e navegação das configurações.
pub fn chrome() -> Hsla {
    let c = colors();
    tinted(if floating() { c.float_chrome } else { c.chrome }, if see_through() { panel_alpha() } else { 1. })
}
/// Imagem ou área de trabalho atrás do texto.
pub fn busy_backdrop() -> bool { appearance::get().busy_background() }

/// "Folha única" na Aparência; desligada, linhas separam as áreas e a Central volta às caixas.
pub fn sheet_layout() -> bool { appearance::get().window_layout == appearance::WindowLayout::Sheet }

/// A folha do conteúdo tem cor própria. Com Textura e Luz ela deixa ver a pintura da janela.
pub fn sheet_filled() -> bool { sheet_layout() && appearance::get().background == Backdrop::Plain }

/// Folha do conteúdo: o fundo da conversa, sem a cor da janela que aparece em volta dela nos painéis soltos.
pub fn page_sheet() -> Hsla { tinted(colors().bg, 1.) }

/// O que está atrás do conteúdo da conversa: a folha, ou o fundo da janela sem ela.
pub fn page_background() -> Hsla { if sheet_filled() { page_sheet() } else { background() } }

/// Canto da folha: o do painel solto, e nos colados um teto, para não comer o cabeçalho.
pub fn page_radius() -> f32 { if floating() { panel_radius() } else { panel_radius().min(14.) } }

/// No escuro a folha é mais funda que a moldura: sombra em volta dela pareceria mancha.
pub fn page_shadow() -> Vec<BoxShadow> {
    if floating() { return panel_shadow(); }
    if colors().dark { return Vec::new(); }
    vec![BoxShadow { color: hsla(0.66, 0.3, 0.15, 0.07), offset: point(px(0.), px(1.)), blur_radius: px(8.), spread_radius: px(0.), inset: false }]
}

/// Item aberto da moldura (sessão, Central) como um pedaço da folha: fundo claro e sombra curta. Só nos temas claros opacos.
pub fn lifted() -> Option<(Hsla, Vec<BoxShadow>)> {
    if !sheet_layout() || !light_theme() || see_through() { return None; }
    let shadow = |y: f32, blur: f32, alpha: f32| BoxShadow { color: hsla(0.66, 0.3, 0.15, alpha), offset: point(px(0.), px(y)),
        blur_radius: px(blur), spread_radius: px(0.), inset: false };
    Some((tab_active_bg(boxed()), vec![shadow(0., 1., 0.10), shadow(2., 6., 0.07)]))
}

/// Fundo de botão e trilho sem contorno: um véu da tinta do texto, que aparece sobre a folha e sobre a moldura.
pub fn quiet_fill() -> Hsla { let c = colors(); hex(c.text, if c.dark { 0.10 } else { 0.06 }) }

/// Fundo do trabalho do agente na conversa: `raised`, só até ficar um degrau distante do fundo. Inteiro, ele encosta na
/// cor da caixa de mensagem nos temas em que as duas são próximas.
pub fn work_fill() -> Hsla {
    let c = colors();
    if see_through() || appearance::get().background != Backdrop::Plain { return hex(c.text, 0.05); }
    // Chamada a cada linha à vista e a cada quadro: só refaz a conta quando a paleta muda.
    thread_local! { static LAST: std::cell::Cell<Option<([u32; 3], u32)>> = const { std::cell::Cell::new(None) }; }
    let key = [c.bg, c.raised, c.text];
    let tone = LAST.get().filter(|(seen, _)| *seen == key).map_or_else(|| work_tone(c.bg, c.raised, c.text), |(_, tone)| tone);
    LAST.set(Some((key, tone)));
    tinted(tone, 1.)
}

const WORK_STEP: f32 = 1.10;

fn work_tone(back: u32, raised: u32, text: u32) -> u32 {
    let contrast = |c: u32| hangar_themes::color::contrast(c, back);
    let toward = if contrast(raised) >= WORK_STEP - 0.02 { raised } else { text };
    (1..=50).map(|n| mix(back, toward, n as f32 / 50.)).find(|c| contrast(*c) >= WORK_STEP).unwrap_or(toward)
}

/// Sombra da caixa de mensagem na conversa, que fica por cima do resto também com os painéis colados.
pub fn composer_shadow() -> Vec<BoxShadow> {
    if before_themes() || see_through() || floating() { return card_shadow(); }
    let shadow = |y: f32, blur: f32, alpha: f32| BoxShadow { color: hsla(0.66, 0.3, 0.12, alpha), offset: point(px(0.), px(y)),
        blur_radius: px(blur), spread_radius: px(0.), inset: false };
    if colors().dark { vec![shadow(1., 2., 0.4), shadow(10., 28., 0.45)] } else { vec![shadow(1., 3., 0.08), shadow(10., 28., 0.10)] }
}

/// A faixa acima da caixa de mensagem encaixa atrás dela; com transparência, apareceria através da caixa.
pub fn tucks_bar() -> bool { !before_themes() && !see_through() }

/// Os três arcos do logo animado. Aviso e voz pintam todos na cor do estado, que em alguns temas é igual ao
/// destaque: por isso quem chama diz se o logo está nas cores dele.
pub fn logo_arcs(state: Hsla, own_colors: bool) -> [Hsla; 3] {
    if !own_colors { return [state; 3]; }
    let look = look();
    [state, look.logo_middle.map_or(state, |c| rgb(c).into()), look.logo_inner.map_or(state, |c| rgb(c).into())]
}

/// Visor de arquivo e cartões que cobrem a conversa: colados ficam cheios, o texto de baixo não atravessa.
pub fn surface() -> Hsla { let c = colors(); tinted(if floating() { c.float_chrome } else { c.chrome }, 1.) }
/// Caixas de conteúdo: compositor e grupos de configuração.
pub fn boxed() -> Hsla {
    let c = colors();
    hex(if floating() { c.float_boxed } else { c.boxed }, if see_through() { panel_alpha() * 0.9 } else { 1. })
}
pub fn inset() -> Hsla { let c = colors(); hex(c.inset, if see_through() { 0.55 } else { 1. }) }
/// Quanto as Configurações tapam o fundo quando ele aparece: quase opacas, qualquer que seja a Solidez. Conversa e lista
/// seguem com o vidro; formulário e texto miúdo sobre a imagem ficavam ilegíveis.
const SETTINGS_ALPHA: f32 = 0.94;
/// Navegação das Configurações: a cor da barra, quase opaca sobre o fundo.
pub fn settings_nav() -> Hsla {
    let c = colors();
    tinted(if floating() { c.float_chrome } else { c.chrome }, if see_through() { SETTINGS_ALPHA } else { 1. })
}
/// Painel do conteúdo das Configurações, irmão da navegação: quase opaco como ela quando o fundo aparece. Opaco, fica um
/// degrau ao lado da barra (no claro, mais perto do branco), para os cartões brancos se destacarem.
pub fn settings_panel() -> Hsla {
    if see_through() { return settings_nav(); }
    let c = colors();
    tinted(if c.dark { mix(c.bg, c.chrome, 0.35) } else { mix(c.chrome, c.bg, 0.5) }, 1.)
}
/// Faixa do cabeçalho e do rodapé fixos sobre o painel das Configurações.
pub fn settings_header_bg() -> Hsla { if colors().dark { hsla(0., 0., 0., 0.14) } else { hsla(0., 0., 1., 0.65) } }
/// Cartão dentro do painel das Configurações: a caixa da paleta, quase opaca como o painel quando o fundo aparece.
pub fn settings_card() -> Hsla {
    let c = colors();
    if !see_through() { return hex(c.boxed, 1.); }
    hex(if floating() { c.float_boxed } else { c.boxed }, SETTINGS_ALPHA)
}
pub fn settings_card_border() -> Hsla { if see_through() { hex(colors().line, 0.12) } else { border() } }
/// Anel que recorta uma marca da linha de trás dentro do cartão: sobre o vidro o cartão é quase transparente e não
/// cobriria a linha, então o anel usa a superfície cheia do painel.
pub fn settings_card_ring() -> Hsla { settings_card() }
/// Topo do cartão com o cabeçalho de seção, um tom acima das linhas.
pub fn settings_section_head_bg() -> Hsla { hex(colors().line, 0.025) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert { Danger, Warning, Info }

/// Fundo, borda e texto de um aviso no meio da página: a cor do estado em véu, com o texto clareado para ler.
pub fn alert_surface(kind: Alert) -> (Hsla, Hsla, Hsla) {
    let (state, ink) = match kind { Alert::Danger => (State::Danger, danger_text()), Alert::Warning => (State::Warning, warning_text()), Alert::Info => (State::Info, state_text(State::Info, 0.)) };
    let base: Hsla = rgb(state_color(state)).into();
    let (fill, line) = if colors().dark { (0.14, 0.30) } else { (0.08, 0.25) };
    (state_fill(state, fill), base.alpha(line), ink)
}
/// Fundo liso atrás da página HTML da conversa quando imagem ou desktop aparecem atrás: opaco, como a tela cheia.
pub fn page_backdrop() -> Hsla { rgb(colors().inset).into() }
/// Popovers e fundos de realce: sempre opacos, ficam sobre qualquer material.
pub fn elevated() -> Hsla { rgb(colors().elevated).into() }
pub fn raised() -> Hsla { rgb(colors().raised).into() }
/// Realce de passagem do ponteiro sobre linhas e botões quietos.
pub fn hover() -> Hsla { let c = colors(); if see_through() { hex(c.line, 0.06) } else { hex(c.hover, 1.) } }
pub fn user_bubble() -> Hsla { let c = colors(); if floating() { hex(c.float_bubble, 0.78) } else { hex(c.bubble, 1.) } }
/// Véu atrás de diálogos: a cor da janela quase opaca.
pub fn scrim() -> Hsla { hex(colors().bg, 0.87) }
pub fn text() -> Hsla { reading(colors().text, 1.) }
/// Texto corrido de documento: um degrau abaixo do `text`, que ofusca em parágrafo longo; títulos seguem no `text`.
pub fn body_text() -> Hsla { let c = colors(); reading(mix(c.text, c.muted, 0.35), 0.85) }
pub fn muted() -> Hsla { reading(colors().muted, 0.7) }
/// `--text-muted`: um degrau abaixo do secundário.
pub fn faint() -> Hsla { reading(colors().faint, 0.55) }

/// Destaque do modo atual já resolvido, em hexadecimal.
fn accent_hex() -> u32 {
    if let Some(c) = desktop_active() { return c.accent; }
    look().colors.accent
}
pub fn accent() -> Hsla { rgb(accent_hex()).into() }
pub fn accent_dim() -> Hsla {
    match look().accent_soft { Some(soft) => rgba(soft).into(), None => accent().alpha(if colors().dark { 0.16 } else { 0.12 }) }
}
pub fn accent_press() -> Hsla {
    let a = accent();
    // O botão pressionado mantém a cor do texto.
    if classic() && luminance(colors().on_accent) < 0.5 {
        return hsla(a.h, a.s, (a.l + 0.06).min(1.), 1.);
    }
    hsla(a.h, a.s, (a.l - 0.06).max(0.), 1.)
}
/// Sobre uma amostra sem contraste, o anel usa o tom de leitura dela.
pub fn accent_focus() -> Hsla {
    if classic() {
        return if chosen_accent(&appearance::get(), is_dark()).is_some() { accent_text() } else { accent() };
    }
    if before_themes() { accent().alpha(0.45) } else if look().legacy { accent().alpha(0.75) } else { accent() }
}
/// O mostrador do modo noite: a face de dentro, o trilho em volta e o trecho da noite que já passou.
pub fn night_face() -> Hsla { rgb(colors().inset).into() }
pub fn night_track() -> Hsla { let c = colors(); rgb(mix(c.inset, c.text, 0.13)).into() }
pub fn night_past() -> Hsla { rgb(mix(colors().inset, accent_hex(), 0.42)).into() }
/// Fundo da caixa de texto do compositor; sem token próprio, usa `boxed` (`surface`).
pub fn composer_bg() -> Hsla { look().composer_background.map_or_else(boxed, |c| rgba(c).into()) }
/// Fundo e seta do botão Enviar com o campo vazio: um degrau nítido sobre o compositor em qualquer tema
/// (escuro ou claro), mantendo o botão redondo claramente visível mesmo desabilitado.
pub fn send_idle() -> (Hsla, Hsla) {
    if before_themes() { return (raised(), faint()); }
    let base = look()
        .composer_background
        .map(|c| hangar_themes::color::over(c, colors().bg))
        .unwrap_or_else(|| if floating() { colors().float_boxed } else { colors().boxed });
    (rgb(mix(base, colors().text, 0.13)).into(), muted())
}
/// Borda da caixa de texto do compositor (inclusive focada); sem token próprio, segue `accent_focus`/`border_strong`.
pub fn composer_border(focused: bool) -> Hsla {
    look().composer_border.map_or_else(|| if focused { accent_focus() } else { border_strong() }, |c| rgba(c).into())
}
/// Fundo e borda das abas ativas e inativas na barra de sessões; sem token próprio, devolve o fallback.
pub fn tab_active_bg(fallback: Hsla) -> Hsla { look().tab_active_background.map_or(fallback, |c| rgba(c).into()) }
pub fn tab_active_border(fallback: Hsla) -> Hsla { look().tab_active_border.map_or(fallback, |c| rgba(c).into()) }
pub fn tab_inactive_bg(fallback: Hsla) -> Hsla { look().tab_background.map_or(fallback, |c| rgba(c).into()) }
pub fn tab_inactive_border(fallback: Hsla) -> Hsla { look().tab_border.map_or(fallback, |c| rgba(c).into()) }
/// Texto sobre fundo de destaque suave: claro no escuro (`#c5cbf7` com o índigo), escuro no claro.
pub fn accent_text() -> Hsla {
    if let Some(text) = look().accent_text { return rgb(text).into(); }
    let a = accent();
    hsla(a.h, a.s.min(0.8), if colors().dark { 0.87 } else { 0.34 }, 1.)
}
/// Link nas respostas e nos documentos.
pub fn link() -> Hsla { look().link.map_or_else(accent_text, |link| rgb(link).into()) }
/// Código na linha (`assim`): texto e fundo.
pub fn inline_code() -> (Hsla, Hsla) {
    let look = look();
    (look.code_text.map_or_else(accent_text, |c| rgb(c).into()), look.code_background.map_or_else(accent_dim, |c| rgba(c).into()))
}
/// Canto dos painéis soltos (barra, contexto, abas), o `--radius-xl` do web; o tema pode trocar.
pub fn panel_radius() -> f32 { look().panel_radius }
/// `--elev-3` do web: a sombra da caixa solta e o brilho de 1 px na borda de cima, que é o que faz o painel ler como
/// vidro e não como recorte. Colado não tem nenhum dos dois, a borda separa.
pub fn panel_shadow() -> Vec<BoxShadow> {
    let mut shadow = card_shadow();
    if shadow.is_empty() { return shadow; }
    let look = look();
    let rim = match (colors().dark, look.legacy && !look.neutral) { (false, _) => 0.95, (true, true) => 0.30, (true, false) => 0.18 };
    shadow.push(BoxShadow { color: hsla(0., 0., 1., rim), offset: point(px(0.), px(1.)), blur_radius: px(1.), spread_radius: px(0.), inset: true });
    shadow
}
/// `--elev-2`: popovers e menus.
pub fn popover_shadow() -> Vec<BoxShadow> {
    let alpha = if colors().dark { 0.4 } else { 0.16 };
    vec![BoxShadow { color: hsla(0., 0., 0., alpha), offset: point(px(0.), px(8.)), blur_radius: px(28.), spread_radius: px(0.), inset: false }]
}
/// A tinta dos menus segue a dos painéis, com pelo menos metade, como no Zeron: o texto do menu disputa com o que
/// passa desfocado atrás. Opaco conserva o fundo anterior.
pub fn popup_fill(color: Hsla) -> Hsla {
    if appearance::get().surface_material == SurfaceMaterial::Glass {
        color.alpha(glass_tint().max(0.5))
    } else { color }
}
pub fn popup_content_fill() -> Hsla {
    if appearance::get().surface_material == SurfaceMaterial::Glass { transparent_black() }
    else { raised() }
}
/// Só a sombra da caixa solta, sem o brilho de borda: o compositor tem borda de foco própria.
pub fn card_shadow() -> Vec<BoxShadow> {
    if !floating() { return Vec::new(); }
    if solid_float() {
        return vec![BoxShadow { color: hsla(0.66, 0.3, 0.15, 0.09), offset: point(px(0.), px(3.)), blur_radius: px(14.), spread_radius: px(0.), inset: false }];
    }
    let alpha = if colors().dark { 0.35 } else { 0.13 };
    vec![BoxShadow { color: hsla(0., 0., 0., alpha), offset: point(px(0.), px(18.)), blur_radius: px(48.), spread_radius: px(0.), inset: false }]
}

/// Cor fixa de cada máquina na barra, a mesma do web (`serverColor` do core): o hash do id escolhe na mesma lista.
pub fn server_color(id: &str) -> Hsla {
    const COLORS: [u32; 6] = [0x7c6af7, 0x3ba55d, 0xe0a23b, 0xe0563b, 0x3b9fe0, 0xc43be0];
    rgb(COLORS[id_hash(id) % COLORS.len()]).into()
}

/// O hash do web sobre as unidades UTF-16 do id: a cor da máquina e a automática do grupo saem dele.
fn id_hash(id: &str) -> usize { id.encode_utf16().fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as u32)) as usize }

/// As chaves de cor das etiquetas, na ordem dos seletores; `tag_color` dá o tom de cada uma.
pub const TAG_COLORS: [&str; 8] = ["slate", "blue", "green", "lime", "amber", "orange", "pink", "violet"];
/// Cor de uma etiqueta (`/api/tags`) pela chave, os tons do `TAG_COLOR_HEX` do core; chave desconhecida fica sem cor
/// e quem desenha usa a do hash.
pub fn tag_color(key: &str) -> Option<Hsla> {
    let hex = match key {
        "slate" => 0x64748b, "blue" => 0x3b82f6, "green" => 0x22c55e, "lime" => 0x84cc16,
        "amber" => 0xf59e0b, "orange" => 0xf97316, "pink" => 0xec4899, "violet" => 0x8b5cf6,
        _ => return None,
    };
    Some(rgb(hex).into())
}

/// Ordem da cor automática do grupo, a `GROUP_PALETTE` do core: sem âmbar e laranja, que são de quem aguarda resposta.
pub const GROUP_PALETTE: [&str; 6] = ["blue", "green", "violet", "pink", "lime", "slate"];

/// Chave da cor do grupo (`groupColor` do core): a escolhida, se é chave conhecida, senão a automática pelo hash do
/// `gid` (o mesmo de `server_color`). Casos em `packages/core/src/groupLook.fixtures.json`.
pub fn group_color_key(gid: &str, chosen: Option<&str>) -> &'static str {
    if let Some(key) = chosen.and_then(|c| TAG_COLORS.into_iter().find(|k| *k == c)) { return key; }
    GROUP_PALETTE[id_hash(gid) % GROUP_PALETTE.len()]
}

pub fn group_color(gid: &str, chosen: Option<&str>) -> Hsla { tag_color(group_color_key(gid, chosen)).expect("chave da paleta") }

/// Nome dentro do bloco do grupo sem o código do grupo na frente (`trimGroupPrefix` do core): só com código, sem
/// diferenciar maiúscula, seguido de `-`, `_` ou espaço; nome que ficaria vazio fica inteiro.
pub fn trim_group_prefix<'a>(name: &'a str, code: Option<&str>) -> &'a str {
    let Some(code) = code.filter(|c| !c.is_empty()) else { return name };
    let Some(head) = name.get(..code.len()) else { return name };
    if !head.eq_ignore_ascii_case(code) { return name; }
    let sep = |c: char| matches!(c, '-' | '_' | ' ');
    let rest = &name[code.len()..];
    if !rest.starts_with(sep) { return name; }
    match rest.trim_start_matches(sep) { "" => name, trimmed => trimmed }
}
pub fn border() -> Hsla {
    match look().border { Some(line) => rgba(line).into(), None => hex(colors().line, if floating() { 0.09 } else { 0.08 }) }
}
pub fn border_strong() -> Hsla {
    match look().border_strong { Some(line) => rgba(line).into(), None => hex(colors().line_strong, if floating() { 0.16 } else { 0.14 }) }
}
pub fn glass_border() -> Hsla { border_strong() }
/// Clássico ou Neutro, os dois temas de antes da galeria.
pub fn legacy() -> bool { look().legacy }
/// Visual de antes dos temas: instalação existente no Clássico ou Neutro que ainda não escolheu o novo.
pub fn before_themes() -> bool { appearance::get().before_themes && look().legacy }

pub fn control_border() -> Hsla { if legacy_colors() { border() } else { border_strong() } }
// Estados: no claro os tons descem para o texto ler sobre papel.
#[derive(Clone, Copy)]
enum State { Success, Warning, Danger, Info }

/// Cor do estado: a do tema ou a de sempre (no claro os tons descem para o texto ler sobre papel).
fn state_color(state: State) -> u32 {
    if let Some(s) = look().semantic[state as usize] { return s.color; }
    let dark = colors().dark;
    match state {
        State::Success => if dark { 0x34c759 } else { 0x1d8a3e },
        State::Warning => if dark { 0xff9f0a } else { 0xb25e00 },
        State::Danger => if dark { 0xff453a } else { 0xd12c21 },
        State::Info if classic() => hsla_to_rgba(accent_text()) >> 8,
        State::Info => accent_hex(),
    }
}
/// Texto sobre fundo tingido da mesma cor (marca, linha de estado, nome em destaque): o do tema; sem ele, clareado no
/// escuro, o `--success-text` do web.
fn state_text(state: State, lift: f32) -> Hsla {
    match look().semantic[state as usize] {
        Some(s) => rgb(s.text.unwrap_or(s.color)).into(),
        None if colors().dark && !matches!(state, State::Info) => rgb(mix(state_color(state), 0xffffff, lift)).into(),
        None if matches!(state, State::Info) => accent_text(),
        None => rgb(state_color(state)).into(),
    }
}
/// Fundo da pílula do estado: o do tema ou a cor com alfa baixo.
fn state_fill(state: State, alpha: f32) -> Hsla {
    match look().semantic[state as usize].and_then(|s| s.fill) { Some(fill) => rgba(fill).into(), None => hex(state_color(state), alpha) }
}
pub fn success() -> Hsla { rgb(state_color(State::Success)).into() }
pub fn warning() -> Hsla { rgb(state_color(State::Warning)).into() }
pub fn danger() -> Hsla { rgb(state_color(State::Danger)).into() }
/// Informação: o azul do tema; sem ele, o destaque.
pub fn info() -> Hsla { rgb(state_color(State::Info)).into() }
pub fn success_text() -> Hsla { state_text(State::Success, 0.45) }
pub fn danger_text() -> Hsla { state_text(State::Danger, 0.4) }
pub fn warning_text() -> Hsla { state_text(State::Warning, 0.4) }
/// Texto (e ponto de seleção) sobre um botão de cor cheia e escura, como o Enviar âmbar e o Salvar índigo.
pub fn on_press() -> Hsla { hsla(0., 0., 1., 1.) }
/// O âmbar claro do Clássico precisa escurecer mais para receber a legenda branca.
pub fn warning_press() -> Hsla {
    rgb(mix(state_color(State::Warning), 0x000000, if classic() && colors().dark { 0.45 } else { 0.25 })).into()
}
/// Cor de destaque do pedido que espera a pessoa (pergunta do agente, seletor do terminal), em hexadecimal.
fn ask_highlight_hex() -> u32 {
    match appearance::get().ask_highlight {
        appearance::AskHighlight::Accent if classic() => hsla_to_rgba(accent_focus()) >> 8,
        appearance::AskHighlight::Accent => accent_hex(),
        appearance::AskHighlight::Amber => state_color(State::Warning),
    }
}
/// Moldura do pedido que espera a pessoa (pergunta do agente, seletor do terminal).
pub fn ask_highlight() -> Hsla { rgb(ask_highlight_hex()).into() }
/// Texto no cabeçalho do cartão de pergunta, com contraste sobre a faixa tingida.
pub fn ask_highlight_text() -> Hsla {
    match appearance::get().ask_highlight {
        appearance::AskHighlight::Accent => accent_text(),
        appearance::AskHighlight::Amber => warning_text(),
    }
}
/// Borda de campos, rádios e caixas de seleção: contraste >= 3:1 sobre a superfície elevada em qualquer tema.
pub fn input_border() -> Hsla {
    let base = colors().elevated;
    let candidate = if legacy_colors() {
        let a = if colors().dark { 0.45 } else { 0.56 };
        rgb(mix(base, colors().line_strong, a)).into()
    } else {
        let border = control_border();
        let blended = hangar_themes::color::over(hsla_to_rgba(border), base);
        if contrast(blended, base) >= 3.0 {
            border
        } else {
            rgb(mix(base, colors().text, if colors().dark { 0.46 } else { 0.54 })).into()
        }
    };
    candidate
}

fn hsla_to_rgba(color: Hsla) -> u32 {
    let rgba = color.to_rgb();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (ch(rgba.r) << 24) | (ch(rgba.g) << 16) | (ch(rgba.b) << 8) | ch(rgba.a)
}

/// Superfície elevada do cartão de pergunta: preserva o tom próprio do tema (sem tingir o corpo no Neutro),
/// concentrando o destaque na faixa superior, no cabeçalho e na borda.
pub fn ask_card_bg() -> Hsla { rgb(colors().elevated).into() }
/// Faixa do cabeçalho do cartão de pergunta, tingida na cor de destaque para leitura imediata.
pub fn ask_card_header_bg() -> Hsla {
    if classic() && appearance::get().ask_highlight == appearance::AskHighlight::Accent { return accent_dim(); }
    ask_highlight().opacity(if colors().dark { 0.14 } else { 0.10 })
}
/// Borda do cartão de pergunta: contraste >= 3:1 contra o fundo da conversa em todos os temas.
pub fn ask_card_border() -> Hsla { if classic() { ask_highlight() } else { ask_highlight().opacity(0.85) } }
/// Vermelho das remoções no diff, mais claro que o de erro para ler em texto pequeno.
pub fn removed() -> Hsla {
    if look().semantic[State::Danger as usize].is_some() { return danger_text(); }
    rgb(if colors().dark { 0xff6b61 } else { 0xc0392b }).into()
}
/// Texto sobre o destaque cheio; um destaque claro (amarelo, cor livre) pede texto escuro.
pub fn on_accent() -> Hsla {
    // O Desktop segue a regra de antes sobre o `onPrimary` do papel de parede; os temas já resolveram.
    if let Some(c) = desktop_active() { return rgb(if luminance(c.accent) > 0.45 { 0x1a1718 } else { c.on_accent }).into(); }
    rgb(look().colors.on_accent).into()
}

fn readable_ink(fill: u32) -> u32 {
    let ink = hangar_themes::color::on_accent(fill);
    if contrast(ink, fill) >= 4.5 { ink } else { 0 }
}

/// A letra escolhida deve continuar legível sobre o destaque do tema, inclusive durante o clique.
pub fn letter_ink(fill: Hsla) -> Hsla {
    let ink = on_accent();
    let back = hsla_to_rgba(fill) >> 8;
    if contrast(hsla_to_rgba(ink) >> 8, back) >= 4.5 { ink } else { rgb(readable_ink(back)).into() }
}
/// Controles que mantêm o branco original fora do Clássico.
pub fn on_accent_or_white() -> Hsla { if classic() { on_accent() } else { on_press() } }
pub fn limited() -> Hsla { rgb(if colors().dark { 0xc98cff } else { 0x8a45c7 }).into() }
/// O que uma etapa do trabalho do agente fez: cada tipo tem uma cor na conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work { Think, Look, Edit, Command, Web, Tool }
pub fn work(kind: Work) -> Hsla {
    let (light, dark) = match kind {
        Work::Think => (0x7c4fd0, 0xb692ff), Work::Look => (0x2a5fb8, 0x7ab2ff), Work::Edit => (0xb8560b, 0xfb9a4b),
        Work::Command => (0x0b7f86, 0x2dd4cf), Work::Web => (0x0b6f9c, 0x38bdf8), Work::Tool => (0xb83280, 0xf472b6),
    };
    rgb(if colors().dark { dark } else { light }).into()
}
/// A cor do subagente `n` do lote: vizinhos nunca repetem.
pub fn agent_tint(n: usize) -> Hsla {
    const TINTS: [(u32, u32); 6] = [(0x7c4fd0, 0xb692ff), (0xc0387f, 0xf57ab5), (0x8a5a00, 0xe8b84a), (0x0b6f9c, 0x38bdf8), (0xb0432a, 0xff9b80), (0x3f7420, 0x9bd66b)];
    let (light, dark) = TINTS[n % TINTS.len()];
    rgb(if colors().dark { dark } else { light }).into()
}
/// Fundo do ícone pintado de `color`.
pub fn tint_fill(color: Hsla) -> Hsla { color.alpha(if colors().dark { 0.17 } else { 0.12 }) }
/// No Clássico, seleção e destaque suave têm papéis distintos também nos painéis soltos.
pub fn selected_row() -> Hsla { if see_through() && !classic() { accent_dim() } else { rgb(colors().selected).into() } }
pub fn status(state: &str) -> Hsla {
    match state { "working" if classic() => accent_text(), "working" => accent(), "awaiting_input" => warning(), "idle" => success(), "dead" => danger(), _ => muted() }
}
/// Ciano de "esperando você" da conversa nova: longe do lilás de execução sem depender do texto.
pub fn waiting() -> Hsla { rgb(if is_dark() { 0x45c8dc } else { 0x0b7285 }).into() }

/// Pílula de estado (`--pill-*`): fundo e texto.
pub fn pill(state: &str) -> (Hsla, Hsla) {
    match state {
        "working" => (accent_dim(), accent_text()),
        "idle" => (state_fill(State::Success, 0.12), success_pill_text()),
        "awaiting_input" => (state_fill(State::Warning, 0.12), warning_pill_text()),
        "dead" => (state_fill(State::Danger, 0.12), danger_pill_text()),
        "limited" => (limited().alpha(0.14), limited()),
        _ => (raised(), muted()),
    }
}
/// Texto da pílula: o do tema sobre o fundo dele; sem tema, a própria cor, como antes.
fn success_pill_text() -> Hsla { if look().semantic[State::Success as usize].is_some() { success_text() } else { success() } }
fn warning_pill_text() -> Hsla { if look().semantic[State::Warning as usize].is_some() { warning_text() } else { warning() } }
fn danger_pill_text() -> Hsla { if look().semantic[State::Danger as usize].is_some() { danger_text() } else { danger() } }

/// Cor de marca de cada provider, como no `ProviderGlyph` do web.
pub fn provider(name: &str) -> (Hsla, &'static str) {
    match name {
        "claude" => (rgb(0xd97757).into(), "C"),
        "codex" => (rgb(0x10a37f).into(), "X"),
        // O lilás claro do Kimi some sobre papel; no claro desce um tom.
        "kimi" => (rgb(if colors().dark { 0xc7bdf5 } else { 0x7061c2 }).into(), "K"),
        "pi" => (rgb(0x8b5cf6).into(), "π"),
        "omp" => (rgb(0xf59e0b).into(), "Ω"),
        "antigravity" => (rgb(0x6ea8ff).into(), "A"),
        // Marca monocromática: clara no escuro, escura no claro.
        "opencode" => (rgb(if colors().dark { 0xd4d4d8 } else { 0x3f3f46 }).into(), "O"),
        // Sem marca de modelo: o orquestrador é código.
        "orq" => (muted(), "◇"),
        _ => (muted(), "?"),
    }
}

/// Amostras de destaque do modo: a primeira é o destaque da paleta.
pub fn accent_swatches(dark: bool) -> [u32; 7] {
    let mut list = if dark { ACCENTS } else { ACCENTS_LIGHT };
    list[0] = theme_colors(dark).accent;
    list
}

/// Amostras de tinta do modo: a primeira é o fundo sem tinta.
pub fn tint_swatches(dark: bool) -> [u32; 4] {
    let mut list = if dark { TINTS } else { TINTS_LIGHT };
    list[0] = theme_colors(dark).chrome;
    list
}

/// Tokens de `GET /api/desktop/palette` (Material You do rice) no papel de cada cor, como o `desktopTheme.ts` do web.
pub fn from_desktop(dark: bool, token: impl Fn(&str) -> Option<u32>) -> Option<Colors> {
    let [bg, low, container, high, on_surface, on_variant, outline, outline_variant, primary, on_primary] =
        ["background", "surfaceContainerLow", "surfaceContainer", "surfaceContainerHigh", "onSurface", "onSurfaceVariant",
            "outline", "outlineVariant", "primary", "onPrimary"].map(|name| token(name));
    // Meia paleta pintaria o fundo novo com o texto velho: falta um token, recusa inteira.
    let (bg, low, container, high, text, muted, faint, line, line_strong, accent, on_accent) =
        (bg?, low?, container?, high?, on_surface?, on_variant?, outline?, outline_variant?, outline?, primary?, on_primary?);
    let inset = mix(bg, if dark { 0x000000 } else { 0xffffff }, 0.25);
    Some(Colors { dark, bg, chrome: low, boxed: container, inset, hover: high, bubble: high, selected: high, elevated: container, raised: container,
        float_bg: bg, float_chrome: low, float_boxed: container, float_bubble: high,
        text, muted, faint, line, line_strong, accent, on_accent })
}

/// Markdown da conversa: parte das cores que o kit dá a todo texto e muda só a leitura longa. Títulos curtos,
/// 12 px entre blocos, código inline no destaque, tabela só com filetes, marcador de lista em coluna e faixa de
/// linguagem no código. Os dois últimos são campos da cópia do gpui-base que nenhuma outra tela liga.
/// Guardado pelo que ele lê (idioma do rótulo e cores do tema): cada linha da conversa pede o estilo a cada quadro.
pub fn conversation_markdown(cx: &App) -> gpui_kit::base::TextViewStyle {
    type Key = (bool, bool, [Hsla; 9], Pixels, u16, u8, bool);
    thread_local! { static CACHED: std::cell::RefCell<Option<(Key, gpui_kit::base::TextViewStyle)>> = const { std::cell::RefCell::new(None) }; }
    let kit = Theme::global(cx);
    let radius = kit.semantic_tokens().radius.md;
    let a = appearance::get();
    let key: Key = (crate::i18n::english(), kit.is_dark(),
        [kit.foreground, kit.muted_foreground, kit.link, kit.selection, elevated(), border(), inline_code().0, inline_code().1, accent_text()], radius,
        a.text_size, a.ui_text_offset, before_themes());
    CACHED.with_borrow_mut(|cached| match cached {
        Some((hit, style)) if *hit == key => style.clone(),
        _ => {
            let style = build_conversation_markdown(kit, radius);
            *cached = Some((key, style.clone()));
            style
        }
    })
}

fn build_conversation_markdown(kit: &Theme, radius: Pixels) -> gpui_kit::base::TextViewStyle {
    let mut code_block = StyleRefinement::default();
    code_block.corner_radii = CornersRefinement { top_left: Some(radius.into()), top_right: Some(radius.into()),
        bottom_left: Some(radius.into()), bottom_right: Some(radius.into()) };
    // Rolagem liga o layout que mede o texto real: o padrão divide a largura por contagem de letras e parte palavra da coluna curta.
    let mut table = StyleRefinement::default().border_0().bg(transparent_black());
    table.overflow.x = Some(Overflow::Scroll);
    let before = before_themes();
    let base = crate::app::conversation_metrics(false).0;
    let factors = if before { [1.4, 1.25, 1.1, 1.] } else { [1.45, 1.3, 1.18, 1.08] };
    let style = gpui_kit::base::TextViewStyle::default()
        .with_foreground(kit.foreground)
        .with_muted_foreground(kit.muted_foreground)
        .with_link(kit.link)
        .with_selection(kit.selection)
        // Fundo e filete do app, como o `.code-block` do web: o `border` do kit tem o tom do `muted`, e a faixa sumia.
        .with_code_background(elevated())
        .with_border(border())
        .with_dark(kit.is_dark())
        .with_paragraph_gap(rems(0.75))
        // Os títulos acompanham o tamanho escolhido para a resposta.
        .with_heading(move |level| StyleRefinement::default().text_size(px(base * appearance::get().text_size as f32 / 100.
            * factors[match level { 1 => 0, 2 => 1, 3 => 2, _ => 3 }])))
        .with_inline_code({ let (color, back) = inline_code(); HighlightStyle { color: Some(color), background_color: Some(back), ..Default::default() } })
        .with_code_block(code_block)
        .with_table(table)
        .with_table_head(StyleRefinement::default().bg(transparent_black()).font_weight(FontWeight::BOLD))
        .with_table_cell(StyleRefinement::default().border_r_0().px_3().py_1p5())
        .with_list_marker_width(Some(px(26.)))
        .with_list_style(StyleRefinement::default().w(px(26.)).pr(px(6.)).text_color(accent_text()))
        .with_code_language_band(Some(crate::i18n::tr_web("comum_codigo", &Default::default()).unwrap_or_default().into()));
    // Antes dos temas o código na linha herdava o tamanho do parágrafo.
    if before { style } else { style.with_inline_code_style(StyleRefinement::default().text_size(px(12.2 * appearance::get().text_size as f32 / 100.))) }
}

/// Tamanho base do leitor de documentos (o 100% do A−/A+), o do preview de Markdown do VS Code.
pub const READER_BASE_SIZE: u8 = 14;

/// Primeira fonte de `candidates` instalada, ou `fallback`.
pub fn first_installed(installed: &[String], candidates: &[&str], fallback: &str) -> SharedString {
    candidates.iter().copied().find(|name| installed.iter().any(|installed| installed == name)).unwrap_or(fallback).to_owned().into()
}

/// Fonte do leitor de documentos: a lista do preview de Markdown do VS Code, na ordem dele; a Geist é de interface e cansa
/// em parágrafo longo. Sem nenhuma instalada, a sans do sistema.
pub fn reading_font(cx: &App) -> SharedString {
    static FONT: OnceLock<SharedString> = OnceLock::new();
    FONT.get_or_init(|| {
        const SYSTEM: &str = ".SystemUIFont";
        if cfg!(target_os = "macos") { return SYSTEM.into(); }
        first_installed(&cx.text_system().all_font_names(),
            &["Segoe WPC", "Segoe UI", "Ubuntu", "Droid Sans", "Noto Sans", "DejaVu Sans"], SYSTEM)
    }).clone()
}

/// Documento tem escala própria: A−/A+ não alteram a conversa nem o editor.
pub fn document_markdown(cx: &App, font_size: u8) -> gpui_kit::base::TextViewStyle {
    let mut table = StyleRefinement::default().border_1().border_color(border_strong()).rounded_md().bg(transparent_black());
    table.overflow.x = Some(Overflow::Scroll);
    let (size, base) = (font_size as f32, READER_BASE_SIZE as f32);
    let (body, title, rule) = (body_text(), text(), border_strong());
    // Medidas do `markdown.css` do VS Code: H1 e H2 com fio embaixo, 24 px antes e 16 px depois de cada título. As margens
    // de lá se sobrepõem; aqui o espaço do parágrafo anterior soma, e o título só completa até os 24 px.
    conversation_markdown(cx)
        .with_foreground(body).with_muted_foreground(muted()).with_link(link())
        .with_border(rule).with_code_background(inset())
        .with_paragraph_gap(rems(1.))
        .with_heading(move |level| {
            let em = size * match level { 1 => 2., 2 => 1.5, 3 => 1.25, 4 => 1., 5 => 0.875, _ => 0.85 };
            let heading = StyleRefinement::default().text_size(px(em)).font_weight(FontWeight::SEMIBOLD).text_color(title)
                .line_height(relative(1.25)).mt(px(if level == 1 { 0. } else { size * 8. / base })).mb(px(size * 16. / base));
            if level <= 2 { heading.pb(px(em * 0.3)).border_b_1().border_color(rule) } else { heading }
        })
        .with_inline_code(HighlightStyle { color: Some(body), background_color: Some(title.opacity(0.1)), ..Default::default() })
        .with_table(table)
        .with_table_head(StyleRefinement::default().bg(inset()).font_weight(FontWeight::SEMIBOLD))
        .with_table_cell(StyleRefinement::default().border_r_1().border_color(rule).px_3().py_2())
}

/// Leva modo claro/escuro, destaque e fonte para os componentes do gpui-kit (entrada, menus, botão primário).
pub fn sync_kit(window: Option<&mut Window>, cx: &mut App) {
    static KIT_OVERRIDDEN: AtomicBool = AtomicBool::new(false);
    let (original_font, _) = original_code_typography(cx);
    let appearance = appearance::get();
    // O modo da paleta na tela: tema de um modo só mantém o dele mesmo com Escuro ou Claro escolhido.
    let dark = colors().dark;
    let classic = classic();
    let legacy = look().legacy && !classic;
    // O Clássico também substitui a seleção e o fundo do kit. Sair dele no mesmo modo precisa limpá-los.
    static KIT_CLASSIC: AtomicBool = AtomicBool::new(false);
    let was_classic = KIT_CLASSIC.swap(classic, Ordering::Relaxed);
    let was_overridden = KIT_OVERRIDDEN.swap(!legacy, Ordering::Relaxed);
    // Voltar ao visual de antes dos temas (Voltar ao anterior) também limpa o link e o contorno de campo gravados no kit.
    static KIT_NEW_LOOK: AtomicBool = AtomicBool::new(false);
    let old_look = before_themes() && !classic;
    let was_new_look = KIT_NEW_LOOK.swap(!old_look, Ordering::Relaxed);
    if Theme::global(cx).is_dark() != dark || (was_classic && !classic) || (was_overridden && legacy) || (was_new_look && old_look) {
        Theme::change(if dark { KitMode::Dark } else { KitMode::Light }, window, cx);
    }
    let theme = Theme::global_mut(cx);
    theme.primary = accent();
    theme.primary_hover = accent_press();
    theme.primary_active = accent_press();
    theme.primary_foreground = on_accent();
    // Checkbox, Radio e Switch do kit pintam o marcado pelo token, não pelo campo acima.
    theme.tokens.primary = theme.primary.into();
    theme.tokens.primary_hover = theme.primary_hover.into();
    theme.tokens.primary_active = theme.primary_active.into();
    theme.ring = accent_focus();
    // Antes dos temas link e contorno de campo ficavam com os do kit.
    if !old_look {
        theme.link = link();
        // Contorno de Radio, Checkbox e Input com contraste >= 3:1 em todos os temas (inclusive Clássico e Neutro).
        theme.input = input_border();
    }
    // O kit enche o campo escuro com 30% desse contorno forte; o tema que traz `input_background` troca esse bloco.
    theme.input_fill = look().input_background.map(|c| rgba(c).into());
    if classic {
        theme.background = rgb(colors().bg).into();
        // O kit pinta a seleção por cima de blocos inteiros. Uma cor opaca esconderia o conteúdo.
        theme.selection = accent_text().alpha(0.12);
    }
    // Texto e placeholder dos campos do kit vêm do tema.
    if !legacy {
        // O branco neutro do kit (#fafafa) destoa ao lado do texto do tema: todo texto comum do kit passa a ser o do tema.
        let t = text();
        theme.foreground = t; theme.muted_foreground = faint(); theme.border = border_strong();
        theme.accent_foreground = t; theme.button_foreground = t; theme.button_secondary_foreground = t;
        theme.group_box_foreground = t; theme.popover_foreground = t; theme.secondary_foreground = t;
        theme.sidebar_accent_foreground = t; theme.sidebar_foreground = t; theme.tab_active_foreground = t;
        theme.tab_foreground = t; theme.table_head_foreground = t; theme.table_foot_foreground = t;
    }
    theme.font_family = ui_font().into();
    let (radius, radius_lg) = original_radii(theme);
    let control = control_radius();
    theme.radius = control.map_or(radius, px);
    theme.radius_lg = control.map_or(radius_lg, |r| px(r + 2.));
    theme.mono_font_family = match appearance.code_font {
        appearance::CodeFont::JetBrainsMono => CODE_MONO.into(),
        appearance::CodeFont::System => original_font,
        appearance::CodeFont::Named(name) => name.0.into(),
    };
    theme.mono_font_size = px(appearance.code_size as f32 / 2.);
    theme.highlight_theme = crate::code_theme::themed(dark, &look().syntax);
    // Para de piscar após 10 s parado (mantendo o cursor visível) para não acordar a janela a 2 Hz ociosa.
    theme.cursor_blink = gpui_kit::base::input::CursorBlink::default().with_idle_timeout(std::time::Duration::from_secs(10));
    Theme::sync_base(cx);
}

#[cfg(test)]
mod tests {
    #[test]
    fn mix_moves_each_channel() {
        assert_eq!(super::mix(0x000000, 0xff8000, 0.5), 0x804000);
        assert_eq!(super::mix(0x121013, 0x121013, 0.4), 0x121013);
    }

    #[test]
    fn desktop_palette_needs_every_token() {
        let full = |name: &str| Some(if name == "primary" { 0x8ab4f8 } else { 0x202124 });
        let colors = super::from_desktop(true, full).expect("all tokens present");
        assert_eq!((colors.accent, colors.bg), (0x8ab4f8, 0x202124));
        assert!(super::from_desktop(true, |name| (name != "outline").then_some(0x202124)).is_none());
    }

    #[test]
    fn classic_and_neutral_files_keep_their_approved_colors() {
        use crate::appearance::{Appearance, Palette, ThemeMode, with_test_appearance};
        for (palette, id, [dark, light]) in [(Palette::Classic, "classic", [super::CLASSIC_DARK, super::CLASSIC_LIGHT]),
            (Palette::Neutral, "neutral", [super::NEUTRAL_DARK, super::NEUTRAL_LIGHT])] {
            let theme = hangar_themes::builtin::get(id).unwrap();
            for (expected, is_dark) in [(dark, true), (light, false)] {
                assert_eq!(super::build_look(theme, is_dark, None, None, false).colors, expected, "{id} {is_dark}");
            }
            let a = Appearance { palette, theme: ThemeMode::Dark, ..Appearance::default() };
            with_test_appearance(a, || {
                assert_eq!(super::colors(), dark);
                assert_eq!(super::panel_radius(), 24.);
                assert_eq!(super::ui_font(), super::SANS);
                if palette == Palette::Neutral {
                    assert_eq!(super::border(), super::hex(dark.line, 0.08));
                    assert_eq!(super::success(), gpui_kit::rgb(0x34c759).into());
                }
            });
        }
    }

    #[test]
    fn classic_only_follows_the_selected_theme_without_a_desktop_palette() {
        use crate::appearance::{Appearance, Palette, ThemeId, ThemeMode, with_test_appearance};
        let base = Appearance::default();
        with_test_appearance(base, || assert!(super::classic()));
        with_test_appearance(Appearance { palette: Palette::Neutral, ..base }, || assert!(!super::classic()));
        for id in ["neutral", "claude", "claro"] {
            with_test_appearance(Appearance { theme_id: Some(ThemeId::intern(id)), ..base }, || {
                assert!(!super::classic(), "{id}");
                assert_eq!(super::on_accent_or_white(), super::hex(0xffffff, 1.), "{id}");
            });
        }
        let desktop = Appearance { theme: ThemeMode::Desktop, ..base };
        assert!(!super::look_for(&desktop, true, None, true).classic);
        assert!(super::look_for(&desktop, true, None, false).classic);
        with_test_appearance(Appearance { theme_id: Some(ThemeId::intern("missing-for-classic-test")), ..base },
            || assert!(super::classic()));
        with_test_appearance(Appearance { theme_id: Some(ThemeId::intern("classic")), palette: Palette::Neutral, ..base },
            || assert!(super::classic()));
    }

    #[test]
    fn classic_uses_the_approved_roles_in_both_modes_and_in_the_gallery() {
        use crate::appearance::{Appearance, ThemeMode, with_test_appearance};
        let gallery = super::theme_swatch(hangar_themes::builtin::get("classic").unwrap());
        let rgb = |color| super::hex(color, 1.);
        assert_eq!((gallery.background, gallery.sidebar, gallery.accent, gallery.on_accent),
            (rgb(0x111114), rgb(0x1d1d22), rgb(0xa1a5fb), rgb(0x17172b)));
        for (theme, c, [line, outline, soft, ink, success, warning, danger]) in [
            (ThemeMode::Light, super::CLASSIC_LIGHT, [0xd4d2d9, 0x777581, 0xe5e5fc, 0x4a50b9, 0x14683c, 0x8f4d01, 0xaf2b32]),
            (ThemeMode::Dark, super::CLASSIC_DARK, [0x39383f, 0x8b8a99, 0x30304e, 0xb8baff, 0x6cdb9a, 0xffc270, 0xff9394]),
        ] {
            with_test_appearance(Appearance { theme, ..Appearance::default() }, || {
                assert_eq!(super::conversation_sidebar(), (rgb(c.chrome), rgb(c.selected), rgb(c.boxed), rgb(line)));
                assert_eq!((super::text(), super::muted(), super::faint()), (rgb(c.text), rgb(c.muted), rgb(c.faint)));
                assert_eq!((super::accent_dim(), super::accent_text(), super::link()), (rgb(soft), rgb(ink), rgb(ink)));
                assert_eq!((super::accent(), super::on_accent()), (rgb(c.accent), rgb(c.on_accent)));
                assert_eq!(super::inline_code(), (rgb(c.muted), rgb(c.chrome)));
                assert_eq!(super::composer_bg(), rgb(c.boxed));
                assert_eq!((super::composer_border(false), super::composer_border(true)), (rgb(outline), rgb(c.accent)));
                assert_eq!(super::input_border(), rgb(outline));
                assert_eq!((super::success(), super::warning(), super::danger()), (rgb(success), rgb(warning), rgb(danger)));
                assert_eq!(super::conversation_status("queued"), rgb(warning));
                assert_eq!(super::conversation_status("failed"), rgb(danger));
                let amber = super::hsla_to_rgba(super::warning_press()) >> 8;
                assert!(super::contrast(amber, super::hsla_to_rgba(super::on_press()) >> 8) >= 4.5);
            });
        }
    }

    #[test]
    fn divided_layout_turns_the_sheet_off() {
        use crate::appearance::{Appearance, Panels, ThemeId, ThemeMode, WindowLayout, with_test_appearance};
        let light = Appearance { theme: ThemeMode::Light, theme_id: Some(ThemeId::intern("claro")), panels: Panels::Floating, ..Appearance::default() };
        with_test_appearance(light, || {
            assert!(super::sheet_filled() && super::lifted().is_some());
            assert_eq!(super::chrome().a, 1.);
        });
        with_test_appearance(Appearance { window_layout: WindowLayout::Divided, ..light }, || {
            assert!(!super::sheet_filled() && super::lifted().is_none());
            assert!(super::chrome().a < 1.);
        });
    }

    #[test]
    fn classic_manual_accent_keeps_the_chosen_color_and_readable_content() {
        use crate::appearance::{Appearance, Hex, Panels, Swatch, ThemeMode, with_test_appearance};
        use hangar_themes::color::{contrast, over};
        let paint = |ink, back| over(super::hsla_to_rgba(ink), back);
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            for panels in [Panels::Attached, Panels::Floating] {
                for accent in [0x080814, 0x777777, 0xffff00, 0xffffff, 0xa1a5fb, 0x5256c2] {
                    let mut a = Appearance { theme, panels, ..Appearance::default() };
                    a.colors_mut(theme == ThemeMode::Dark).accent = Swatch::Custom(Hex(accent));
                    with_test_appearance(a, || {
                        assert!(super::classic());
                        assert_eq!(super::accent_hex(), accent);
                        assert_eq!(super::on_accent_or_white(), super::on_accent());
                        let bg = super::colors().bg;
                        for fill in [super::accent(), super::accent_press()] {
                            let fill = paint(fill, bg);
                            assert!(contrast(paint(super::on_accent(), fill), fill) >= 4.5, "{accent:06x} sobre ação");
                        }
                        let sidebar = paint(super::conversation_sidebar().0, bg);
                        let input = over(super::look().input_background.unwrap(), sidebar);
                        for back in [bg, sidebar, input, paint(super::composer_bg(), bg), paint(super::user_bubble(), bg),
                            paint(super::selected_row(), sidebar), paint(super::accent_dim(), bg)] {
                            for ink in [super::text(), super::muted(), super::faint(), super::accent_text()] {
                                assert!(contrast(paint(ink, back), back) >= 4.5, "{accent:06x} sobre {back:06x}");
                            }
                            for edge in [super::accent_focus(), super::input_border()] {
                                assert!(contrast(paint(edge, back), back) >= 3., "{accent:06x} sobre {back:06x}");
                            }
                        }
                    });
                }
            }
        }
    }

    #[test]
    fn a_recolored_classic_keeps_the_colors_it_was_chosen_over() {
        use crate::appearance::{Appearance, Hex, Swatch, ThemeMode, with_test_appearance};
        let mut a = Appearance { classic_before: true, ..Appearance::default() };
        for mode in [&mut a.dark, &mut a.light] { mode.accent = Swatch::Custom(Hex(0x2f9e5b)); }
        for (theme, bg, chrome, text) in [(ThemeMode::Dark, 0x121013, 0x18151a, 0xe6e0e2), (ThemeMode::Light, 0xfffdfa, 0xf6f3ee, 0x221d1b)] {
            let a = Appearance { theme, ..a };
            with_test_appearance(a, || {
                let c = super::colors();
                assert_eq!((c.bg, c.chrome, c.text, c.accent), (bg, chrome, text, 0x2f9e5b));
                assert!(super::legacy() && !super::classic());
            });
            let base = crate::themes::entry_for(crate::themes::drawn_id(&a));
            let (_, saved) = super::snapshot_palette(&base, &a);
            assert_eq!(saved.background.resolve(0) >> 8, bg, "salvar como tema guarda o que está na tela");
        }
    }

    #[test]
    fn saved_classic_copy_keeps_its_manual_ink_and_surfaces() {
        use crate::appearance::{Appearance, Hex, Swatch, with_test_appearance};
        let base = hangar_themes::builtin::get("classic").unwrap();
        let mut a = Appearance::default();
        a.dark.accent = Swatch::Custom(Hex(0x111114));
        let saved = crate::themes::build_user_theme("classic-copy", &a, base, &[]).unwrap();
        assert!(hangar_themes::validate(&saved, &[]).ok());
        let copy = super::build_look(&saved, true, None, None, false);
        with_test_appearance(a, || {
            assert_eq!(copy.colors.accent, 0x111114);
            assert_eq!(copy.colors.on_accent, 0xffffff);
            assert_eq!(copy.colors.selected, super::colors().selected);
            assert_eq!(copy.accent_text, Some(super::hsla_to_rgba(super::accent_text()) >> 8));
            assert_eq!(copy.accent_soft, Some(super::hsla_to_rgba(super::accent_dim())));
        });
        assert!(!copy.classic);
    }

    #[test]
    fn ready_themes_reach_the_app_with_their_own_tokens() {
        use crate::appearance::{Appearance, with_test_appearance};
        let claude = crate::themes::applied(hangar_themes::builtin::get("claude").unwrap(), Appearance::default());
        with_test_appearance(claude, || {
            assert_eq!(super::colors().bg, 0xf2efe6);
            assert!(!super::is_dark());
            assert_eq!(super::ui_font(), "Instrument Sans");
            assert_eq!(super::answer_font(), "Source Serif 4");
            assert_eq!((super::panel_radius(), super::control_radius(), super::tab_radius(6., 30.)), (16., Some(10.), 15.));
            assert_eq!(super::success(), gpui_kit::rgb(0x3b6329).into());
            assert_eq!(super::on_accent(), gpui_kit::rgb(0xfdfbf7).into());
            assert_eq!(super::border(), gpui_kit::rgba(0xcfc9b8ff).into());
        });
        // Amostra trocada: o texto em destaque fixo da paleta sai, o calculado entra; o texto sobre ele segue o contraste.
        let mut yellow = claude;
        yellow.light.accent = crate::appearance::Swatch::Custom(crate::appearance::Hex(0xe9b93f));
        with_test_appearance(yellow, || {
            assert_eq!(super::accent_hex(), 0xe9b93f);
            assert_eq!(super::on_accent(), gpui_kit::rgb(hangar_themes::color::DARK_ON_ACCENT).into());
            assert_ne!(super::accent_text(), gpui_kit::rgb(0x8f3d26).into());
        });
    }

    #[test]
    fn system_accent_theme_follows_the_accent_in_its_mixes() {
        let vidro = hangar_themes::builtin::get("vidro").unwrap();
        let blue = super::build_look(vidro, true, None, Some(0x3d8bfd), false);
        let purple = super::build_look(vidro, true, None, Some(0x8b5cf6), false);
        assert_eq!((blue.colors.accent, purple.colors.accent), (0x3d8bfd, 0x8b5cf6));
        assert_eq!(blue.colors.on_accent, hangar_themes::color::on_accent(0x3d8bfd));
        assert_ne!(blue.accent_text, purple.accent_text);
        assert_eq!(blue.accent_soft, Some(0x3d8bfd33));
        // Sem leitura do sistema, o destaque de reserva da paleta.
        assert_eq!(super::build_look(vidro, true, None, None, false).colors.accent, 0x3d8bfd);
        // O Tokyo Night não acompanha o sistema.
        let tokyo = hangar_themes::builtin::get("tokyo-night").unwrap();
        assert_eq!(super::build_look(tokyo, true, None, Some(0xff0000), false).colors.accent, 0x8b8cf8);
    }

    #[test]
    fn ask_card_stands_out_with_contrast_in_every_builtin_theme() {
        use crate::appearance::{Appearance, with_test_appearance};
        use hangar_themes::color::{contrast, over};
        for theme in hangar_themes::builtin::all() {
            let applied = crate::themes::applied(theme, Appearance::default());
            assert_eq!(applied.ui_text_offset, 0, "{}: todos os temas ficam em 13 px base sem offset", theme.id);
            with_test_appearance(applied, || {
                let c = super::colors();
                let bg = if super::floating() { c.float_bg } else { c.bg };
                let border_rgba = (super::ask_highlight_hex() << 8) | 0xd9; // opacity(0.85)
                let border_on_bg = over(border_rgba, bg);
                assert!(contrast(border_on_bg, bg) >= 3.0, "{}: borda {:.2}:1", theme.id, contrast(border_on_bg, bg));
                assert_eq!(super::ask_card_bg(), gpui_kit::rgb(c.elevated).into(), "{}: corpo segue superfície elevada do tema", theme.id);
                let input_on_card = over(super::hsla_to_rgba(super::input_border()), c.elevated);
                assert!(contrast(input_on_card, c.elevated) >= 3.0, "{}: borda de rádio {:.2}:1", theme.id, contrast(input_on_card, c.elevated));
            });
        }
    }

    #[test]
    fn send_idle_stays_visible_in_every_builtin_theme() {
        use crate::appearance::{Appearance, ThemeMode, with_test_appearance};
        use hangar_themes::color::{contrast, over};
        for theme in hangar_themes::builtin::all() {
            let modes: &[ThemeMode] = match (theme.dark.is_some(), theme.light.is_some()) {
                (true, true) => &[ThemeMode::Dark, ThemeMode::Light],
                (true, false) => &[ThemeMode::Dark],
                (false, true) => &[ThemeMode::Light],
                (false, false) => &[],
            };
            for &mode in modes {
                let mut applied = crate::themes::applied(theme, Appearance::default());
                applied.theme = mode;
                with_test_appearance(applied, || {
                    let c = super::colors();
                    let bg = if super::floating() { c.float_bg } else { c.bg };
                    let comp = over(super::hsla_to_rgba(super::composer_bg()), bg);
                    let (fill, ink) = super::send_idle();
                    let fill_rgb = over(super::hsla_to_rgba(fill), comp);
                    let ink_rgb = over(super::hsla_to_rgba(ink), fill_rgb);
                    assert!(contrast(fill_rgb, comp) >= 1.25, "{}/{mode:?}: círculo {:.2}:1 sobre compositor", theme.id, contrast(fill_rgb, comp));
                    assert!(contrast(ink_rgb, fill_rgb) >= 4.0, "{}/{mode:?}: seta {:.2}:1 sobre círculo", theme.id, contrast(ink_rgb, fill_rgb));
                });
            }
        }
    }

    #[test]
    fn before_themes_keeps_the_old_focus_and_idle_send() {
        use crate::appearance::{Appearance, Palette, with_test_appearance};
        let new = Appearance { palette: Palette::Neutral, ..Appearance::default() };
        with_test_appearance(new, || {
            assert!(!super::before_themes());
            assert_eq!(super::accent_focus(), super::accent().alpha(0.75));
        });
        with_test_appearance(Appearance { before_themes: true, ..new }, || {
            assert!(super::before_themes());
            assert_eq!(super::accent_focus(), super::accent().alpha(0.45));
            assert_eq!(super::send_idle(), (super::raised(), super::faint()));
        });
        with_test_appearance(Appearance { palette: Palette::Classic, before_themes: true, ..new }, || {
            assert!(super::before_themes());
            assert_eq!(super::accent_focus(), super::accent());
            assert_eq!(super::send_idle(), (super::raised(), super::faint()));
        });
        // Tema pronto: a marca só vale no Clássico e no Neutro.
        let claude = crate::themes::applied(hangar_themes::builtin::get("claude").unwrap(), Appearance::default());
        with_test_appearance(Appearance { before_themes: true, ..claude }, || assert!(!super::before_themes()));
    }

    #[test]
    fn logo_keeps_the_state_color_even_when_it_equals_the_accent() {
        use crate::appearance::{Appearance, ThemeId, ThemeMode, with_test_appearance};
        let light = Appearance { theme: ThemeMode::Light, theme_id: Some(ThemeId::intern("claro")), ..Appearance::default() };
        with_test_appearance(light, || {
            let accent = super::accent();
            assert_eq!(super::logo_arcs(accent, false), [accent; 3]);
            let own = super::logo_arcs(accent, true);
            assert!(own[0] == accent && own[1] != accent && own[2] != accent);
        });
    }

    #[test]
    fn agent_work_stays_one_step_from_the_page_and_readable_in_every_theme() {
        use hangar_themes::color::contrast;
        let looks = [super::CLASSIC_DARK, super::CLASSIC_LIGHT, super::NEUTRAL_DARK, super::NEUTRAL_LIGHT].into_iter()
            .map(|c| ("fixed".to_owned(), c))
            .chain(hangar_themes::builtin::all().iter().flat_map(|file| {
                use crate::appearance::{Appearance, ThemeId, ThemeMode, with_test_appearance};
                let modes = [(ThemeMode::Dark, file.dark.is_some()), (ThemeMode::Light, file.light.is_some())];
                modes.into_iter().filter(|(_, has)| *has).map(|(theme, _)| {
                    let a = Appearance { theme, theme_id: Some(ThemeId::intern(&file.id)), ..Appearance::default() };
                    (file.id.clone(), with_test_appearance(a, super::colors))
                })
            }));
        for (id, c) in looks {
            let tone = super::work_tone(c.bg, c.raised, c.text);
            assert!((1.07..1.16).contains(&contrast(tone, c.bg)), "{id}: {}", contrast(tone, c.bg));
            assert!(contrast(c.faint, tone) >= 4.4, "{id}: {}", contrast(c.faint, tone));
        }
        let c = super::CLASSIC_DARK;
        assert!(contrast(super::work_tone(c.bg, c.raised, c.text), c.boxed) > 1.1, "a caixa de mensagem não se mistura ao trabalho");
    }

    #[test]
    fn light_accent_gets_dark_text() {
        assert!(super::luminance(0xe9b93f) > 0.45);
        assert!(super::luminance(0x5b6ad0) < 0.45);
    }

    #[test]
    fn server_color_matches_web_hash() {
        use gpui_kit::{Hsla, rgb};
        let color = |hex: u32| -> Hsla { rgb(hex).into() };
        assert_eq!(super::server_color("srv-kbueb3n5"), color(0xe0563b));
        assert_eq!(super::server_color("a"), color(0x3ba55d));
        assert_eq!(super::server_color("notebook"), color(0xc43be0));
    }
}

#[cfg(test)]
mod group_look {
    use serde_json::Value;

    fn fixtures() -> Value { serde_json::from_str(include_str!("../../packages/core/src/groupLook.fixtures.json")).unwrap() }

    #[test]
    fn group_look_palette_matches_core() {
        let palette: Vec<String> = serde_json::from_value(fixtures()["palette"].clone()).unwrap();
        assert_eq!(super::GROUP_PALETTE.to_vec(), palette);
    }

    #[test]
    fn group_look_color_follows_the_shared_fixture() {
        for case in fixtures()["colors"].as_array().unwrap() {
            let gid = case["gid"].as_str().unwrap();
            assert_eq!(super::group_color_key(gid, case["color"].as_str()), case["expected"].as_str().unwrap(), "{case}");
        }
        assert_eq!(super::group_color("a", None), super::tag_color("green").unwrap());
    }

    #[test]
    fn group_look_trim_follows_the_shared_fixture() {
        for case in fixtures()["trim"].as_array().unwrap() {
            let got = super::trim_group_prefix(case["name"].as_str().unwrap(), case["code"].as_str());
            assert_eq!(got, case["expected"].as_str().unwrap(), "{case}");
        }
    }
}
