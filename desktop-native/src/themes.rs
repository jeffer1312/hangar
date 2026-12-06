//! Temas do app: os embutidos (`hangar-themes`) e os do usuário, na pasta `themes/` ao lado da Aparência. A pasta
//! é relida quando muda (o agente instala por ela, pelo servidor) e as fontes dos pacotes entram no sistema de texto.
use crate::appearance::{self, Appearance, CodeFont, Font, Palette, Swatch, ThemeId, ThemeMode};
use gpui_kit::App;
use hangar_themes::{Package, ThemeFile, builtin, package, store};
use std::{borrow::Cow, collections::HashSet, path::{Path, PathBuf}, sync::{Arc, Mutex, RwLock, atomic::{AtomicU64, Ordering}}};

#[derive(Clone)]
pub enum Entry { Builtin(&'static ThemeFile), User(Arc<store::Installed>) }

impl std::ops::Deref for Entry {
    type Target = ThemeFile;
    fn deref(&self) -> &ThemeFile { match self { Self::Builtin(theme) => theme, Self::User(installed) => &installed.theme } }
}

impl Entry {
    pub fn is_user(&self) -> bool { matches!(self, Self::User(_)) }
}

static USER: RwLock<Vec<Arc<store::Installed>>> = RwLock::new(Vec::new());
static PROBLEMS: RwLock<Vec<String>> = RwLock::new(Vec::new());
/// Sobe a cada releitura com mudança: a paleta resolvida em cache é refeita.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static STAMP: Mutex<Option<std::time::SystemTime>> = Mutex::new(None);
static LOADED_FONTS: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

pub fn generation() -> u64 { GENERATION.load(Ordering::Relaxed) }

pub fn dir() -> Option<PathBuf> { Some(appearance::dir()?.join("themes")) }

/// Temas da pasta que não abriram, para a galeria dizer por quê.
pub fn problems() -> Vec<String> { PROBLEMS.read().unwrap_or_else(|e| e.into_inner()).clone() }

/// Bloqueante. Relê a pasta quando ela mudou (ou `force`); `true` quando a lista trocou.
pub fn rescan(force: bool) -> bool {
    let Some(root) = dir() else { return false };
    let stamp = std::fs::metadata(&root).and_then(|m| m.modified()).ok();
    {
        let mut seen = STAMP.lock().unwrap_or_else(|e| e.into_inner());
        if !force && *seen == stamp { return false; }
        *seen = stamp;
    }
    let (found, problems) = store::list(&root);
    let found: Vec<Arc<store::Installed>> = found.into_iter().map(Arc::new).collect();
    let mut user = USER.write().unwrap_or_else(|e| e.into_inner());
    let same = user.len() == found.len() && user.iter().zip(&found).all(|(a, b)| a.theme == b.theme && a.dir == b.dir);
    *user = found;
    *PROBLEMS.write().unwrap_or_else(|e| e.into_inner()) = problems;
    if !same { GENERATION.fetch_add(1, Ordering::Relaxed); }
    !same || force
}

/// Fontes dos temas do usuário ainda não carregadas. Cada arquivo entra uma vez por execução.
pub fn load_fonts(cx: &mut App) {
    let user = USER.read().unwrap_or_else(|e| e.into_inner()).clone();
    let mut loaded = LOADED_FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let loaded = loaded.get_or_insert_with(HashSet::new);
    let mut fresh = Vec::new();
    for installed in &user {
        for file in &installed.theme.fonts.files {
            let path = installed.font_path(file);
            if loaded.contains(&path) { continue; }
            match std::fs::read(&path) {
                Ok(bytes) if package::is_font(&bytes) => { fresh.push(Cow::Owned(bytes)); loaded.insert(path); }
                Ok(_) => eprintln!("tema {}: {} não é fonte", installed.theme.id, path.display()),
                Err(e) => eprintln!("tema {}: {}: {e}", installed.theme.id, path.display()),
            }
        }
    }
    if !fresh.is_empty() && let Err(error) = cx.text_system().add_fonts(fresh) {
        eprintln!("fontes dos temas não carregaram: {error}");
    }
}

/// Embutidos na ordem da galeria e, depois, os do usuário.
pub fn all() -> Vec<Entry> {
    let user = USER.read().unwrap_or_else(|e| e.into_inner());
    builtin::all().iter().map(Entry::Builtin).chain(user.iter().cloned().map(Entry::User)).collect()
}

pub fn find(id: &str) -> Option<Entry> {
    if let Some(theme) = builtin::get(id) { return Some(Entry::Builtin(theme)); }
    USER.read().unwrap_or_else(|e| e.into_inner()).iter().find(|t| t.theme.id == id).cloned().map(Entry::User)
}

/// O tema da Aparência: o escolhido ou, sem escolha, a paleta de antes.
pub fn active_id(a: &Appearance) -> &'static str {
    a.theme_id.map(|id| id.0).unwrap_or(match a.palette { Palette::Classic => builtin::CLASSIC, Palette::Neutral => builtin::NEUTRAL })
}

/// Tema apagado ou ilegível volta ao Clássico, sem perder a escolha gravada.
pub fn active() -> Entry {
    let a = appearance::get();
    find(active_id(&a)).unwrap_or_else(|| Entry::Builtin(builtin::get(builtin::CLASSIC).expect("Clássico embutido")))
}

/// A Aparência com o tema aplicado: paleta, modo (tema de um modo só), destaque e tinta da paleta, fontes, reset dos
/// ajustes visuais que outro tema pode ter ligado e os ajustes que este tema liga. O resto da escolha da pessoa fica.
pub fn applied(theme: &ThemeFile, current: Appearance) -> Appearance {
    let mut a = current;
    let defaults = Appearance::default();
    match theme.id.as_str() {
        builtin::CLASSIC => { a.theme_id = None; a.palette = Palette::Classic; }
        builtin::NEUTRAL => { a.theme_id = None; a.palette = Palette::Neutral; }
        id => a.theme_id = Some(ThemeId::intern(id)),
    }
    // Modo único por tema na galeria: temas com modo fixo seguem o dele; Clássico e Neutro aplicam sempre o escuro.
    let dark = theme.only_mode().unwrap_or_else(|| theme.dark.is_some());
    a.theme = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    for mode in [&mut a.dark, &mut a.light] { mode.accent = Swatch::Preset(0); mode.tint = Swatch::Preset(0); }
    a.font = Font::System;
    a.code_font = match theme.fonts.mono.as_deref() {
        None | Some(crate::theme::CODE_MONO) => CodeFont::JetBrainsMono,
        Some(family) => CodeFont::Named(appearance::FontName::intern(family)),
    };
    // Ajustes visuais que outro tema pode ter ligado voltam ao padrão antes de aplicar os deste tema, para Clássico,
    // Neutro ou outro tema que não os redefine não herdarem luz, vidro, fonte maior ou painéis soltos do anterior.
    a.panels = defaults.panels;
    a.background = defaults.background;
    a.background_effect = defaults.background_effect;
    a.background_scope = defaults.background_scope;
    a.wallpaper = defaults.wallpaper;
    a.surface_material = defaults.surface_material;
    a.transparency = defaults.transparency;
    a.solidity = defaults.solidity;
    a.ui_text_offset = defaults.ui_text_offset;
    a.sidebar_height = defaults.sidebar_height;
    a.sidebar_compact = defaults.sidebar_compact;
    a.tabs_full = defaults.tabs_full;
    a.tool_look = defaults.tool_look;
    a.ask_highlight = defaults.ask_highlight;
    a.answer_buttons = defaults.answer_buttons;
    a.composer_pills = defaults.composer_pills;
    a.composer_button = defaults.composer_button;
    a.column = defaults.column;
    if theme.settings.is_empty() { return a; }
    let Ok(mut value) = serde_json::to_value(a) else { return a };
    for (key, setting) in &theme.settings { value[key] = setting.clone(); }
    serde_json::from_value(value).unwrap_or(a)
}

/// Algum ajuste da Aparência foi mexido depois de aplicar o tema.
pub fn customized(a: &Appearance) -> bool {
    customized_since(a, APPLIED.lock().unwrap_or_else(|e| e.into_inner()).as_ref())
}

/// Com o retrato do mesmo tema, qualquer diferença conta; sem ele (aplicado por versão antiga ou trocado por fora),
/// só os ajustes que o tema define.
pub(crate) fn customized_since(a: &Appearance, base: Option<&Appearance>) -> bool {
    match base.filter(|base| active_id(base) == active_id(a)) {
        Some(base) => base != a,
        None => find(active_id(a)).is_some_and(|theme| applied(&theme, *a) != *a),
    }
}

/// A Aparência logo depois do último tema aplicado.
static APPLIED: Mutex<Option<Appearance>> = Mutex::new(None);

fn applied_path() -> Option<PathBuf> { Some(dir()?.join("applied.json")) }

/// Bloqueante. Lê o retrato gravado na última aplicação de tema.
pub fn load_applied() {
    let base = applied_path().and_then(|path| std::fs::read(path).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok());
    *APPLIED.lock().unwrap_or_else(|e| e.into_inner()) = base;
}

/// Guarda o retrato da Aparência recém-aplicada; `save_applied` grava em disco.
pub fn remember_applied(a: Appearance) { *APPLIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(a); }

/// Bloqueante.
pub fn save_applied() -> std::io::Result<()> {
    let Some(base) = *APPLIED.lock().unwrap_or_else(|e| e.into_inner()) else { return Ok(()) };
    let path = applied_path().ok_or_else(|| std::io::Error::other("sem pasta de configuração"))?;
    std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&base).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &path)
}

/// Bloqueante. Pedido de aplicar deixado pelo servidor (tool `theme` do MCP).
pub fn take_request() -> Option<String> { store::take_apply_request(&dir()?) }

/// Bloqueante. Instala o pacote ou o JSON puro; devolve o id e os avisos.
pub fn import(path: &Path) -> Result<(String, Vec<String>), String> {
    let root = dir().ok_or("sem pasta de configuração")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let package = package::read(&bytes)?;
    let id = package.theme.id.clone();
    let report = store::install(&root, &package).map_err(|report| report.errors.join("\n"))?;
    rescan(true);
    Ok((id, report.warnings))
}

/// Bloqueante. Pacote `.hangar-theme` do tema, com as fontes dele (as dos embutidos já vêm no app).
pub fn export(id: &str, target: &Path) -> Result<(), String> {
    let package = match builtin::get(id) {
        Some(theme) => Package { theme: theme.clone(), fonts: Vec::new() },
        None => store::package(&dir().ok_or("sem pasta de configuração")?, id)?,
    };
    std::fs::write(target, package::write(&package)?).map_err(|e| e.to_string())
}

/// Bloqueante.
pub fn remove(id: &str) -> Result<(), String> {
    store::remove(&dir().ok_or("sem pasta de configuração")?, id)?;
    rescan(true);
    Ok(())
}

/// Transforma o nome escolhido pela pessoa num id válido de tema (`a-z`, `0-9`, `-`, 2 a 40 caracteres).
pub(crate) fn slugify_theme_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in name.trim().chars().flat_map(char::to_lowercase) {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' => Some('u'),
            'ç' => Some('c'),
            'ñ' => Some('n'),
            'a'..='z' | '0'..='9' => Some(ch),
            _ => None,
        };
        match mapped {
            Some(c) => { out.push(c); prev_dash = false; }
            None if !prev_dash => { out.push('-'); prev_dash = true; }
            None => {}
        }
    }
    let trimmed = out.trim_matches('-');
    let clipped: String = trimmed.chars().take(36).collect();
    let clipped = clipped.trim_end_matches('-');
    if clipped.len() >= 2 { clipped.to_owned() } else { "meu-tema".to_owned() }
}

/// Monta o `ThemeFile` de um tema personalizado a partir da Aparência atual e do tema base.
pub(crate) fn build_user_theme(name: &str, a: &Appearance, base: &ThemeFile, taken_ids: &[String]) -> Result<ThemeFile, String> {
    let name = name.trim();
    if name.is_empty() { return Err("digite um nome para o tema".into()); }
    let base_slug = slugify_theme_id(name);
    let mut id = base_slug.clone();
    let mut suffix = 2usize;
    while builtin::get(&id).is_some() || taken_ids.iter().any(|t| t == &id) {
        let tail = format!("-{suffix}");
        let head: String = base_slug.chars().take(40usize.saturating_sub(tail.len())).collect();
        id = format!("{}{tail}", head.trim_end_matches('-'));
        suffix += 1;
    }

    let (dark, palette) = crate::theme::snapshot_palette(base, a);
    let mut fonts = base.fonts.clone();
    if let Font::Named(family) = a.font { fonts.ui = Some(family.0.to_owned()); fonts.reading = None; }
    fonts.mono = match a.code_font {
        CodeFont::JetBrainsMono => Some(crate::theme::CODE_MONO.to_owned()),
        CodeFont::Named(family) => Some(family.0.to_owned()),
        CodeFont::System => None,
    };

    let mut settings = serde_json::Map::new();
    if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(a) {
        let keys = hangar_themes::settings::CHOICES.iter().map(|(k, _)| *k)
            .chain(hangar_themes::settings::NUMBERS.iter().map(|(k, ..)| *k))
            .chain(hangar_themes::settings::FLAGS.iter().copied());
        for key in keys {
            if let Some(value) = map.get(key) && hangar_themes::settings::check(key, value).is_none() {
                settings.insert(key.to_owned(), value.clone());
            }
        }
    }

    let chosen_custom_accent = !matches!(a.colors(dark).accent, Swatch::Preset(0));
    let accent_source = if chosen_custom_accent { hangar_themes::AccentSource::Fixed } else { base.accent_source };
    Ok(ThemeFile {
        format: 1,
        id,
        name: name.to_owned(),
        description: format!("Personalizado a partir de {}.", base.name),
        author: "Você".to_owned(),
        dark: dark.then_some(palette.clone()),
        light: (!dark).then_some(palette),
        fonts,
        radii: base.radii.clone(),
        accent_source,
        settings,
    })
}

/// Bloqueante. Salva a Aparência personalizada atual como um novo tema do usuário na galeria.
pub fn save_current_as(name: &str, a: &Appearance) -> Result<(String, Vec<String>), String> {
    let root = dir().ok_or("sem pasta de configuração")?;
    let base = active();
    let taken: Vec<String> = all().into_iter().map(|e| e.id.clone()).collect();
    let theme = build_user_theme(name, a, &base, &taken)?;
    let fonts = match &base {
        Entry::Builtin(_) => Vec::new(),
        Entry::User(installed) => installed.theme.fonts.files.iter()
            .filter_map(|file| std::fs::read(installed.font_path(file)).ok().map(|bytes| (file.clone(), bytes)))
            .collect(),
    };
    let id = theme.id.clone();
    let report = store::install(&root, &Package { theme, fonts }).map_err(|report| report.errors.join("\n"))?;
    rescan(true);
    Ok((id, report.warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_themes::settings;

    #[test]
    fn every_setting_a_theme_may_turn_on_is_read_by_the_appearance() {
        for (key, values) in settings::CHOICES {
            for value in *values {
                let json = serde_json::json!({ *key: value });
                let read: Appearance = serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{json}: {e}"));
                assert_eq!(serde_json::to_value(read).unwrap()[*key], json[*key], "{key}={value}");
            }
        }
        for (key, min, max) in settings::NUMBERS {
            for n in [*min, *max] {
                let read: Appearance = serde_json::from_value(serde_json::json!({ *key: n })).unwrap();
                assert_eq!(serde_json::to_value(read).unwrap()[*key], n, "{key}");
            }
        }
        for key in settings::FLAGS {
            let read: Appearance = serde_json::from_value(serde_json::json!({ *key: true })).unwrap();
            assert_eq!(serde_json::to_value(read).unwrap()[*key], true, "{key}");
        }
    }

    #[test]
    fn applying_a_theme_sets_its_look_and_keeps_the_rest() {
        let mut before = Appearance { text_size: 120, theme: ThemeMode::Light, ..Appearance::default() };
        before.dark.accent = Swatch::Preset(3);
        let fiorde = builtin::get("fiorde").unwrap();
        let after = applied(fiorde, before);
        assert_eq!(after.theme_id, Some(ThemeId::intern("fiorde")));
        assert_eq!(after.theme, ThemeMode::Dark, "Fiorde só tem escuro");
        assert_eq!((after.panels, after.navigation, after.solidity), (appearance::Panels::Floating, appearance::Navigation::BottomTabs, 55));
        assert_eq!(after.code_font, CodeFont::Named(appearance::FontName::intern("IBM Plex Mono")));
        assert_eq!((after.dark.accent, after.text_size), (Swatch::Preset(0), 120));
        // O Clássico volta para a paleta de antes, sem id gravado.
        let back = applied(builtin::get("classic").unwrap(), after);
        assert_eq!((back.theme_id, back.palette, back.theme), (None, Palette::Classic, ThemeMode::Dark));
    }

    #[test]
    fn without_a_snapshot_only_a_theme_setting_marks_the_theme_as_customized() {
        let tokyo = applied(builtin::get("tokyo-night").unwrap(), Appearance::default());
        assert_eq!(active_id(&tokyo), "tokyo-night");
        assert!(!customized_since(&tokyo, None));
        assert!(!customized_since(&Appearance { text_size: 130, ..tokyo }, None));
        assert!(customized_since(&Appearance { panels: appearance::Panels::Floating, ..tokyo }, None));
        let mut accent = tokyo;
        accent.dark.accent = Swatch::Preset(2);
        assert!(customized_since(&accent, None));
    }

    #[test]
    fn any_change_after_applying_marks_the_theme_as_customized() {
        let tokyo = applied(builtin::get("tokyo-night").unwrap(), Appearance::default());
        assert!(!customized_since(&tokyo, Some(&tokyo)));
        assert!(customized_since(&Appearance { text_size: 130, ..tokyo }, Some(&tokyo)), "ajuste fora do tema também conta");
        // Retrato de outro tema (troca vinda de fora) não vale: volta a regra dos ajustes do tema.
        let claro = applied(builtin::get("claro").unwrap(), Appearance::default());
        assert!(!customized_since(&Appearance { text_size: 130, ..tokyo }, Some(&claro)));
    }

    #[test]
    fn switching_from_fiorde_or_vidro_to_classic_and_neutral_clears_theme_settings() {
        let base = Appearance { text_size: 86, ui_text_offset: 2, navigation: appearance::Navigation::BottomTabs, ..Appearance::default() };
        let vidro = applied(builtin::get("vidro").unwrap(), base);
        let fiorde = applied(builtin::get("fiorde").unwrap(), vidro);
        assert_eq!(fiorde.background, appearance::Background::Light);
        assert_eq!(fiorde.panels, appearance::Panels::Floating);
        assert_eq!(fiorde.ui_text_offset, 0);
        assert_eq!(fiorde.ask_highlight, appearance::AskHighlight::Amber);
        assert_eq!(fiorde.wallpaper, appearance::Wallpaper::Window, "Vidro não vaza wallpaper para o Fiorde");

        let dark = applied(builtin::get("dark").unwrap(), fiorde);
        assert_eq!(dark.composer_pills, appearance::ComposerPills::Ghost);
        assert_eq!(dark.composer_button, appearance::ComposerButton::Circle);

        let claude = applied(builtin::get("claude").unwrap(), dark);
        assert_eq!(claude.theme, ThemeMode::Light);

        let classic = applied(builtin::get(builtin::CLASSIC).unwrap(), claude);
        let neutral = applied(builtin::get(builtin::NEUTRAL).unwrap(), claude);
        let defaults = Appearance::default();
        for a in [classic, neutral] {
            assert_eq!(a.theme_id, None);
            assert_eq!(a.theme, ThemeMode::Dark, "Clássico e Neutro na galeria aplicam sempre sua versão escura");
            assert_eq!(a.background, defaults.background, "luz do Fiorde não vaza para Clássico/Neutro");
            assert_eq!(a.panels, defaults.panels);
            assert_eq!(a.solidity, defaults.solidity);
            assert_eq!(a.transparency, defaults.transparency);
            assert_eq!(a.wallpaper, defaults.wallpaper);
            assert_eq!(a.ui_text_offset, 0, "deslocamento de fonte volta a 0");
            assert_eq!(a.ask_highlight, defaults.ask_highlight, "ask_highlight do Fiorde não vaza para Clássico/Neutro");
            assert_eq!(a.composer_pills, defaults.composer_pills, "composer_pills do Dark volta ao padrão");
            assert_eq!(a.composer_button, defaults.composer_button, "composer_button do Dark volta ao padrão");
            assert_eq!(a.code_font, CodeFont::JetBrainsMono);
            assert_eq!(a.text_size, 112, "preferência de tamanho do tema anterior não é zerada por Clássico/Neutro");
            assert_eq!(a.navigation, appearance::Navigation::BottomTabs, "navegação escolhida continua");
        }
        assert_eq!(classic.palette, Palette::Classic);
        assert_eq!(neutral.palette, Palette::Neutral);
    }

    #[test]
    fn saving_customized_neutral_in_light_mode_produces_valid_single_mode_theme() {
        let mut a = applied(builtin::get(builtin::NEUTRAL).unwrap(), Appearance::default());
        assert_eq!(a.theme, ThemeMode::Dark);
        // Trocar o Modo para Claro marca o Neutro como personalizado.
        a.theme = ThemeMode::Light;
        a.composer_pills = appearance::ComposerPills::Ghost;
        a.composer_button = appearance::ComposerButton::Circle;
        assert!(customized_since(&a, None));

        let built = build_user_theme("Neutro Claro!", &a, builtin::get(builtin::NEUTRAL).unwrap(), &[]).unwrap();
        assert_eq!(built.id, "neutro-claro");
        assert_eq!(built.name, "Neutro Claro!");
        assert!(built.light.is_some() && built.dark.is_none(), "tema salvo fixa o modo ativo");
        assert_eq!(built.settings.get("composer_pills"), Some(&serde_json::json!("ghost")));
        assert_eq!(built.settings.get("composer_button"), Some(&serde_json::json!("circle")));
        let report = hangar_themes::validate(&built, &[]);
        assert!(report.ok(), "{:?}", report.errors);

        // Colisão com id existente ou embutido ganha sufixo numérico.
        let dup = build_user_theme("Dark", &a, builtin::get(builtin::NEUTRAL).unwrap(), &[]).unwrap();
        assert_eq!(dup.id, "dark-2");
        assert_eq!(slugify_theme_id("  Café & Código  "), "cafe-codigo");
    }
}
