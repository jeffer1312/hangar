//! Temas do app: os embutidos (`hangar-themes`) e os do usuário, na pasta `themes/` ao lado da Aparência. A pasta
//! é relida quando muda (o agente instala por ela, pelo servidor) e as fontes dos pacotes entram no sistema de texto.
use crate::appearance::{self, Appearance, CodeFont, Font, Palette, Swatch, ThemeId, ThemeMode, ToolLook};
use gpui_kit::App;
use hangar_themes::{Package, ThemeFile, builtin, package, store};
use std::{borrow::Cow, collections::HashMap, io::ErrorKind, path::{Path, PathBuf}, sync::{Arc, Mutex, RwLock, atomic::{AtomicU64, Ordering}}, time::SystemTime};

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
static STAMP: Mutex<Option<SystemTime>> = Mutex::new(None);
/// Uma releitura por vez: a periódica que leu a pasta antes de uma instalação não publica a lista velha por último.
static SCAN: Mutex<()> = Mutex::new(());
type FontStamp = Option<(Option<SystemTime>, u64)>;
static LOADED_FONTS: Mutex<Option<HashMap<PathBuf, FontStamp>>> = Mutex::new(None);

pub fn generation() -> u64 { GENERATION.load(Ordering::Acquire) }

pub fn dir() -> Option<PathBuf> { Some(appearance::dir()?.join("themes")) }

/// Temas da pasta que não abriram, para a galeria dizer por quê.
pub fn problems() -> Vec<String> { PROBLEMS.read().unwrap_or_else(|e| e.into_inner()).clone() }

/// Bloqueante. Relê a pasta quando ela mudou (ou `force`); `true` quando a lista trocou.
pub fn rescan(force: bool) -> bool {
    let Some(root) = dir() else { return false };
    let _scan = SCAN.lock().unwrap_or_else(|e| e.into_inner());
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
    if !same { GENERATION.fetch_add(1, Ordering::Release); }
    !same || force
}

/// Fontes dos temas do usuário ainda não carregadas (ou alteradas no disco). Só marca como carregada após sucesso.
pub fn load_fonts(cx: &mut App) {
    let user = USER.read().unwrap_or_else(|e| e.into_inner()).clone();
    let mut loaded = LOADED_FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let loaded = loaded.get_or_insert_with(HashMap::new);
    let mut pending: Vec<(PathBuf, FontStamp, Vec<u8>)> = Vec::new();
    for installed in &user {
        for file in &installed.theme.fonts.files {
            if !hangar_themes::validate::valid_font_path(file) {
                crate::log_line(&format!("tema {}: caminho de fonte inválido ({file})", installed.theme.id));
                continue;
            }
            let path = installed.font_path(file);
            let stamp: FontStamp = std::fs::metadata(&path).ok().map(|m| (m.modified().ok(), m.len()));
            if loaded.get(&path) == Some(&stamp) { continue; }
            match std::fs::read(&path) {
                Ok(bytes) if package::is_font(&bytes) => pending.push((path, stamp, bytes)),
                Ok(_) => crate::log_line(&format!("tema {}: {} não é fonte", installed.theme.id, path.display())),
                Err(e) => crate::log_line(&format!("tema {}: {}: {e}", installed.theme.id, path.display())),
            }
        }
    }
    if pending.is_empty() { return; }
    let batch: Vec<Cow<'static, [u8]>> = pending.iter().map(|(_, _, b)| Cow::Owned(b.clone())).collect();
    match cx.text_system().add_fonts(batch) {
        Ok(()) => {
            for (path, stamp, _) in pending { loaded.insert(path, stamp); }
        }
        Err(error) => {
            crate::log_line(&format!("fontes dos temas: lote falhou ({error}), carregando uma a uma"));
            for (path, stamp, bytes) in pending {
                match cx.text_system().add_fonts(vec![Cow::Owned(bytes)]) {
                    Ok(()) => { loaded.insert(path, stamp); }
                    Err(e) => crate::log_line(&format!("fonte {} não carregou: {e}", path.display())),
                }
            }
        }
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

/// O tema que a tela desenha: o Clássico de quem já o tinha recolorido segue com as cores anteriores.
pub fn drawn_id(a: &Appearance) -> &'static str {
    match active_id(a) { builtin::CLASSIC if a.classic_before => builtin::CLASSIC_BEFORE, id => id }
}

/// Tema pelo id; apagado ou ilegível volta ao Clássico, sem perder a escolha gravada.
pub fn entry_for(id: &str) -> Entry {
    find(id).unwrap_or_else(|| Entry::Builtin(builtin::get(builtin::CLASSIC).expect("Clássico embutido")))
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
    a.classic_before = false;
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
    // Tema do usuário sem o ajuste continua com o estilo que já ligava; só os padrão passam ao novo.
    a.tool_look = if matches!(theme.id.as_str(), builtin::CLASSIC | builtin::NEUTRAL) { defaults.tool_look } else { appearance::tool_look_before_steps() };
    a.ask_highlight = defaults.ask_highlight;
    a.answer_buttons = defaults.answer_buttons;
    a.composer_pills = defaults.composer_pills;
    a.composer_button = defaults.composer_button;
    a.column = defaults.column;
    a.text_contrast = defaults.text_contrast;
    if theme.settings.is_empty() { return a; }
    let Ok(mut value) = serde_json::to_value(a) else { return a };
    for (key, setting) in &theme.settings { value[key] = setting.clone(); }
    match serde_json::from_value(value) {
        Ok(next) => next,
        Err(error) => {
            crate::log_line(&format!("tema {}: settings falhou ({error}); aplicando chave por chave", theme.id));
            let mut merged = a;
            for (key, setting) in &theme.settings {
                let Ok(mut one) = serde_json::to_value(merged) else { break };
                one[key] = setting.clone();
                match serde_json::from_value(one) {
                    Ok(next) => merged = next,
                    Err(e) => crate::log_line(&format!("tema {}: settings.{key} ignorado ({e})", theme.id)),
                }
            }
            merged
        }
    }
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
        None => find(active_id(a)).is_some_and(|theme| {
            let mut next = applied(&theme, *a);
            // O que o tema ligava antes do Etapas: quem o escolheu naquela época não personalizou nada.
            let before = match theme.id.as_str() {
                "claro" | "dark" => Some(ToolLook::Terminal),
                builtin::CLASSIC | builtin::NEUTRAL => Some(ToolLook::Classic),
                _ => None,
            };
            if before == Some(a.tool_look) { next.tool_look = a.tool_look; }
            next != *a
        }),
    }
}

/// A Aparência logo depois do último tema aplicado.
static APPLIED: Mutex<Option<Appearance>> = Mutex::new(None);

fn applied_path() -> Option<PathBuf> { Some(dir()?.join("applied.json")) }

/// Bloqueante. Lê o retrato gravado na última aplicação de tema.
pub fn load_applied() {
    let Some(path) = applied_path() else { return };
    let base = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(parsed) => Some(parsed),
            Err(e) => { crate::log_line(&format!("themes load_applied ({}): {e}", path.display())); None }
        },
        // Primeira abertura com temas: o que a pessoa já usa é o tema como aplicado, nunca "Personalizado".
        Err(e) if e.kind() == ErrorKind::NotFound => {
            remember_applied(appearance::get());
            if let Err(e) = save_applied() { crate::log_line(&format!("themes save_applied ({}): {e}", path.display())); }
            return;
        }
        Err(e) => { crate::log_line(&format!("themes load_applied ({}): {e}", path.display())); None }
    };
    *APPLIED.lock().unwrap_or_else(|e| e.into_inner()) = base;
}

/// Guarda o retrato da Aparência recém-aplicada; `save_applied` grava em disco.
pub fn remember_applied(a: Appearance) { *APPLIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(a); }

/// Bloqueante. Grava dentro de uma trava lendo o retrato atual, evitando corridas entre cliques rápidos.
pub fn save_applied() -> std::io::Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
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
    let bytes = package::read_file(path).map_err(|e| e.to_string())?;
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
    if name.is_empty() { return Err(crate::i18n::tr("themes_save_name_required")); }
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
    match a.font {
        Font::Named(family) => { fonts.ui = Some(family.0.to_owned()); fonts.reading = None; }
        // Monoespaçada vale só nas respostas: vira a fonte de leitura, que o tema aplicado de novo usa com "Sistema".
        Font::Mono => fonts.reading = Some(crate::theme::MONO.to_owned()),
        Font::System => {}
    }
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
        description: crate::i18n::tr("themes_saved_description").replace("{name}", &base.name),
        author: crate::i18n::tr("themes_saved_author"),
        dark: dark.then_some(palette.clone()),
        light: (!dark).then_some(palette),
        fonts,
        radii: base.radii.clone(),
        accent_source,
        settings,
    })
}

/// O que trocar de tema faz com o visual em uso.
#[derive(Debug, PartialEq)]
pub(crate) enum KeepLook {
    /// O visual é um tema da galeria, sem mudança: nada a guardar.
    Nothing,
    /// O visual de antes dos temas (em uso ou deixado pela experiência), que tema nenhum reproduz: guardado sem perguntar.
    Backup(Appearance),
    /// Tema mexido depois de aplicado: a pessoa decide se guarda e com que nome.
    Ask,
}

pub(crate) fn keep_look(now: Appearance, trial: Option<Appearance>, customized: bool) -> KeepLook {
    match trial {
        Some(before) => KeepLook::Backup(before),
        None if now.before_themes => KeepLook::Backup(now),
        None if customized => KeepLook::Ask,
        None => KeepLook::Nothing,
    }
}

/// Os dois temas desenham igual, qualquer que seja o nome.
pub(crate) fn same_look(saved: &ThemeFile, look: &ThemeFile) -> bool {
    ThemeFile { id: look.id.clone(), name: look.name.clone(), description: look.description.clone(), author: look.author.clone(), ..saved.clone() } == *look
}

/// Bloqueante. Guarda o visual que uma troca de tema perderia; `None` quando um tema do usuário já desenha igual.
pub fn save_backup(name: &str, a: &Appearance) -> Result<Option<(String, Vec<String>)>, String> {
    // Experimentar e um clique logo depois guardam o mesmo visual: sem a trava, os dois passam pela conferência.
    static SAVING: Mutex<()> = Mutex::new(());
    let _saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let look = build_user_theme(name, a, &entry_for(drawn_id(a)), &[])?;
    let entries = all();
    if entries.iter().any(|entry| entry.is_user() && same_look(entry, &look)) { return Ok(None); }
    let mut unique = name.to_owned();
    let mut n = 2;
    while entries.iter().any(|entry| entry.name == unique) { unique = format!("{name} {n}"); n += 1; }
    save_current_as(&unique, a).map(Some)
}

/// Bloqueante. Salva a Aparência personalizada atual como um novo tema do usuário na galeria.
pub fn save_current_as(name: &str, a: &Appearance) -> Result<(String, Vec<String>), String> {
    let root = dir().ok_or("sem pasta de configuração")?;
    // O tema base é o do retrato, não o ativo na hora da gravação: a pessoa pode ter trocado de tema no meio.
    let base = entry_for(drawn_id(a));
    let taken: Vec<String> = all().into_iter().map(|e| e.id.clone()).collect();
    let theme = build_user_theme(name, a, &base, &taken)?;
    let fonts = match &base {
        Entry::Builtin(_) => Vec::new(),
        Entry::User(installed) => installed.theme.fonts.files.iter()
            .map(|file| {
                if !hangar_themes::validate::valid_font_path(file) {
                    return Err(format!("{file}: nome de fonte inválido"));
                }
                std::fs::read(installed.font_path(file))
                    .map(|bytes| (file.clone(), bytes))
                    .map_err(|e| format!("{file}: {e}"))
            })
            .collect::<Result<Vec<_>, String>>()?,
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
    fn choosing_a_theme_leaves_the_previous_classic_colors() {
        let kept = Appearance { classic_before: true, ..Default::default() };
        assert_eq!((active_id(&kept), drawn_id(&kept)), (builtin::CLASSIC, builtin::CLASSIC_BEFORE));
        assert_eq!(drawn_id(&Appearance { palette: Palette::Neutral, ..kept }), builtin::NEUTRAL);
        for id in [builtin::CLASSIC, "claude"] {
            assert_eq!(drawn_id(&applied(builtin::get(id).unwrap(), kept)), id);
        }
        assert!(all().iter().all(|theme| theme.id != builtin::CLASSIC_BEFORE), "não aparece na galeria");
    }

    #[test]
    fn switching_from_claude_to_claro_restores_the_session_sidebar() {
        use crate::appearance::Navigation;
        let base = Appearance { sidebar_width: Some(320.), ..Default::default() };
        let claude = applied(builtin::get("claude").unwrap(), base);
        assert_eq!(claude.navigation, Navigation::BottomTabs);
        let claro = applied(builtin::get("claro").unwrap(), claude);
        assert_eq!(claro.navigation, Navigation::Sidebar);
        assert_eq!(claro.full_sidebar_width(), 320.);
        let back = applied(builtin::get("claude").unwrap(), claro);
        assert_eq!(back.navigation, Navigation::BottomTabs);
        assert_eq!(back.full_sidebar_width(), 0.);
    }

    #[test]
    fn standard_themes_start_on_steps_without_marking_who_kept_the_former_look() {
        for (id, before) in [("claro", ToolLook::Terminal), ("dark", ToolLook::Terminal), (builtin::CLASSIC, ToolLook::Classic), (builtin::NEUTRAL, ToolLook::Classic)] {
            let now = applied(builtin::get(id).unwrap(), Appearance { tool_look: ToolLook::Tree, ..Appearance::default() });
            assert_eq!(now.tool_look, ToolLook::Steps, "{id}");
            assert!(!customized_since(&Appearance { tool_look: before, ..now }, None), "{id}: estilo que o tema ligava antes");
            assert!(customized_since(&Appearance { tool_look: ToolLook::Chips, ..now }, None), "{id}");
        }
        for id in ["tokyo-night", "fiorde", "vidro", "dark-contraste"] {
            assert_eq!(applied(builtin::get(id).unwrap(), Appearance::default()).tool_look, ToolLook::Terminal, "{id}");
        }
        let mut own = builtin::get("dark").unwrap().clone();
        own.id = "meu-tema".into();
        own.settings.remove("tool_look");
        assert_eq!(applied(&own, Appearance::default()).tool_look, ToolLook::Classic, "tema do usuário sem o ajuste não muda");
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
    fn leaving_the_dark_contrast_theme_brings_the_text_contrast_back_to_the_default() {
        let dark = applied(builtin::get("dark-contraste").unwrap(), Appearance::default());
        assert_eq!(dark.text_contrast, 100);
        let classic = applied(builtin::get(builtin::CLASSIC).unwrap(), dark);
        assert_eq!(classic.text_contrast, Appearance::default().text_contrast, "contraste do Dark contraste não vaza para o Clássico");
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

    #[test]
    fn switching_themes_keeps_a_look_that_only_lives_in_the_appearance() {
        let tokyo = applied(builtin::get("tokyo-night").unwrap(), Appearance::default());
        assert_eq!(keep_look(tokyo, None, false), KeepLook::Nothing);
        assert_eq!(keep_look(tokyo, None, true), KeepLook::Ask);
        let before = Appearance { before_themes: true, text_size: 114, ..Appearance::default() };
        assert_eq!(keep_look(before, None, false), KeepLook::Backup(before), "visual de antes dos temas é guardado sem perguntar");
        let trying = Appearance { before_themes: false, ..before };
        assert_eq!(keep_look(trying, Some(before), true), KeepLook::Backup(before), "na experiência, guarda o de antes dela");
    }

    #[test]
    fn the_same_look_under_another_name_counts_as_already_saved() {
        let neutral = builtin::get(builtin::NEUTRAL).unwrap();
        let a = Appearance { text_size: 120, ..applied(neutral, Appearance::default()) };
        let first = build_user_theme("Meu visual anterior", &a, neutral, &[]).unwrap();
        let again = build_user_theme("Outro nome", &a, neutral, &[first.id.clone()]).unwrap();
        assert!(same_look(&first, &again));
        let other = build_user_theme("Outro nome", &Appearance { text_size: 90, ..a }, neutral, &[]).unwrap();
        assert!(!same_look(&first, &other));
    }

    #[test]
    fn saving_with_custom_accent_clears_fixed_accent_tokens_and_invalid_setting_keeps_valid_ones() {
        let fiorde = builtin::get("fiorde").unwrap();
        let mut a = applied(fiorde, Appearance::default());
        a.dark.accent = Swatch::Preset(2);
        let built = build_user_theme("Fiorde Laranja", &a, fiorde, &[]).unwrap();
        let p = built.dark.as_ref().unwrap();
        assert!(p.glow.is_none(), "glow fixo do Fiorde é limpo ao trocar o destaque");
        assert!(p.code_text.is_none(), "code_text fixo do Fiorde é limpo ao trocar o destaque");

        let mut mixed = fiorde.clone();
        mixed.settings.insert("composer_pills".into(), serde_json::json!("ghost"));
        mixed.settings.insert("panels".into(), serde_json::json!("valor_invalido_futuro"));
        let result = applied(&mixed, Appearance::default());
        assert_eq!(result.composer_pills, appearance::ComposerPills::Ghost, "ajuste válido sobrevive a outro inválido");
    }
}
