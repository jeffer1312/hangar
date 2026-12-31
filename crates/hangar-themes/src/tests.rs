use super::*;
use crate::color::contrast;

fn tokyo_night() -> ThemeFile { builtin::get("tokyo-night").unwrap().clone() }

#[test]
fn every_builtin_theme_passes_its_own_validation() {
    for theme in builtin::all() {
        let report = validate(theme, &[]);
        assert!(report.ok(), "{}: {:?}", theme.id, report.errors);
    }
    let ids: Vec<&str> = builtin::all().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["classic", "neutral", "tokyo-night", "dark", "dark-contraste", "claro", "claude", "fiorde", "vidro"]);
    assert_eq!(builtin::get("noite").map(|t| t.id.as_str()), Some("tokyo-night"), "alias silencioso de noite");
    assert_eq!(builtin::get("toki").map(|t| t.id.as_str()), Some("tokyo-night"), "alias silencioso de toki");
}

#[test]
fn classic_keeps_readable_text_and_controls_on_all_its_surfaces() {
    let theme = builtin::get(builtin::CLASSIC).unwrap();
    for dark in [false, true] {
        let p = theme.palette(dark).unwrap();
        let accent = p.accent.resolve(0) >> 8;
        let on = p.on_accent.as_ref().unwrap().resolve(accent) >> 8;
        assert!(contrast(on, accent) >= 4.5, "on_accent {dark}");
        let bg = p.background.resolve(accent) >> 8;
        let solid = |c: &Color| color::over(c.resolve(accent), bg);
        for surface in [&p.background, &p.sidebar, &p.surface, &p.user_bubble, &p.hover, &p.selected,
            &p.popover, &p.raised, p.accent_soft.as_ref().unwrap(), p.input_background.as_ref().unwrap()] {
            let back = solid(surface);
            for ink in [&p.text, &p.text_muted, &p.text_faint, p.accent_text.as_ref().unwrap(),
                &p.success.as_ref().unwrap().color, &p.warning.as_ref().unwrap().color, &p.danger.as_ref().unwrap().color] {
                assert!(contrast(solid(ink), back) >= 4.5, "{} sobre {back:06x}", ink.as_str());
            }
            for edge in [&p.accent, p.border_strong.as_ref().unwrap()] {
                assert!(contrast(solid(edge), back) >= 3., "{} sobre {back:06x}", edge.as_str());
            }
        }
    }
}

#[test]
fn the_ready_themes_keep_the_approved_text_contrast() {
    // Os pares medidos na referência aprovada: texto, secundário e apagado sobre o fundo.
    for (id, dark, pairs) in [
        ("tokyo-night", true, [(0xe5e7f0, 0x0e0f13), (0xb3b6c3, 0x0e0f13), (0x8a8ea0, 0x0e0f13)]),
        ("dark", true, [(0xededed, 0x000000), (0xa1a1a1, 0x000000), (0x7d7d7d, 0x000000)]),
        ("dark-contraste", true, [(0xf5f5f5, 0x000000), (0xa1a1a1, 0x000000), (0x8f8f8f, 0x000000)]),
        ("claro", false, [(0x1b1b22, 0xffffff), (0x4f4f5b, 0xffffff), (0x62626e, 0xffffff)]),
        ("claude", false, [(0x1f1d1a, 0xf2efe6), (0x46423b, 0xf2efe6), (0x575249, 0xf2efe6)]),
        ("fiorde", true, [(0xe5edf6, 0x0e1520), (0xb5c7da, 0x0e1520), (0x9babbf, 0x0e1520)]),
        ("vidro", true, [(0xeaeef5, 0x0e1016), (0xaeb5c4, 0x0e1016), (0x8d95a6, 0x0e1016)]),
    ] {
        let theme = builtin::get(id).unwrap();
        assert_eq!(theme.only_mode(), Some(dark), "{id}");
        let p = theme.palette(dark).unwrap();
        for ((fg, bg), token) in pairs.into_iter().zip([&p.text, &p.text_muted, &p.text_faint]) {
            assert_eq!((token.resolve(0) >> 8, p.background.resolve(0) >> 8), (fg, bg), "{id}");
            assert!(contrast(fg, bg) >= 4.5, "{id} {fg:06x}");
        }
    }
    assert_eq!(builtin::get("vidro").unwrap().accent_source, AccentSource::System);
    assert_eq!(builtin::get("claude").unwrap().fonts.reading.as_deref(), Some("Source Serif 4"));
}

#[test]
fn low_contrast_text_is_refused_with_the_measured_ratio() {
    let mut theme = tokyo_night();
    theme.dark.as_mut().unwrap().text_muted = Color::parse("#3a3d48").unwrap();
    let report = validate(&theme, &[]);
    assert!(!report.ok());
    assert!(report.errors.iter().any(|e| e.starts_with("dark.text_muted sobre background: contraste")), "{:?}", report.errors);
    // O apagado entre 3:1 e 4,5:1 passa com aviso.
    let mut theme = tokyo_night();
    theme.dark.as_mut().unwrap().text_faint = Color::parse("#6a6e80").unwrap();
    let report = validate(&theme, &[]);
    assert!(report.ok(), "{:?}", report.errors);
    assert!(report.warnings.iter().any(|w| w.starts_with("dark.text_faint")), "{:?}", report.warnings);
}

#[test]
fn accent_text_and_inline_code_are_measured_on_the_soft_accent_they_sit_on() {
    let mut theme = tokyo_night();
    let p = theme.dark.as_mut().unwrap();
    p.accent_soft = Some(Color::parse("#ffffff").unwrap());
    p.accent_text = Some(Color::parse("#ffffff").unwrap());
    let errors = validate(&theme, &[]).errors;
    assert!(errors.iter().any(|e| e.starts_with("dark.accent_text sobre accent_soft")), "{errors:?}");
    let mut theme = tokyo_night();
    let p = theme.dark.as_mut().unwrap();
    p.code_background = None;
    p.accent_soft = Some(Color::parse("#757575").unwrap());
    p.code_text = Some(Color::parse("#757575").unwrap());
    let errors = validate(&theme, &[]).errors;
    assert!(errors.iter().any(|e| e.starts_with("dark.code_text sobre code_background")), "{errors:?}");
}

#[test]
fn input_background_is_measured_with_its_alpha_over_the_surfaces_it_sits_on() {
    let mut theme = tokyo_night();
    theme.dark.as_mut().unwrap().input_background = Some(Color::parse("#c0caf5f0").unwrap());
    let errors = validate(&theme, &[]).errors;
    assert!(errors.iter().any(|e| e.starts_with("dark.text sobre input_background")), "{errors:?}");
    // Branco quase transparente, como o Dark, clareia pouco o fundo e passa.
    let mut theme = tokyo_night();
    theme.dark.as_mut().unwrap().input_background = Some(Color::parse("#ffffff09").unwrap());
    assert!(validate(&theme, &[]).ok());
}

#[test]
fn input_background_covers_the_sidebar_and_the_placeholder_and_only_the_dark_mode() {
    // O filtro da barra lateral: o campo sobre ela é o único abaixo do mínimo.
    let mut theme = tokyo_night();
    let p = theme.dark.as_mut().unwrap();
    p.sidebar = Color::parse("#303030").unwrap();
    p.input_background = Some(Color::parse("#ffffff28").unwrap());
    let errors = validate(&theme, &[]).errors;
    assert!(errors.iter().any(|e| e.starts_with("dark.text_muted sobre input_background")), "{errors:?}");
    // O placeholder usa o texto apagado: passa sobre o fundo, mas não sobre o campo.
    let mut theme = tokyo_night();
    let p = theme.dark.as_mut().unwrap();
    p.text_faint = Color::parse("#606060").unwrap();
    p.input_background = Some(Color::parse("#ffffff18").unwrap());
    let errors = validate(&theme, &[]).errors;
    assert!(errors.iter().any(|e| e.starts_with("dark.text_faint sobre input_background")), "{errors:?}");
    // No modo claro o kit ignora o token e o campo fica no fundo.
    let mut theme = builtin::get("claro").unwrap().clone();
    theme.light.as_mut().unwrap().input_background = Some(Color::parse("#1d1d1b").unwrap());
    assert!(validate(&theme, &[]).ok());
}

#[test]
fn package_file_read_stops_one_byte_past_the_limit() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("grande.hangar-theme");
    std::fs::File::create(&path).unwrap().set_len(package::MAX_PACKAGE + 4096).unwrap();
    let bytes = package::read_file(&path).unwrap();
    assert_eq!(bytes.len() as u64, package::MAX_PACKAGE + 1);
    assert!(package::read(&bytes).unwrap_err().contains("64 MB"));
}

#[test]
fn tab_text_without_contrast_is_refused_and_fiorde_dims_its_closed_tabs() {
    let mut theme = tokyo_night();
    theme.dark.as_mut().unwrap().tab_text = Some(Color::parse("#2a2d36").unwrap());
    let report = validate(&theme, &[]);
    assert!(report.errors.iter().any(|e| e.starts_with("dark.tab_text sobre")), "{:?}", report.errors);
    let fiorde = builtin::get("fiorde").unwrap().palette(true).unwrap();
    assert_eq!(fiorde.tab_text.as_ref().map(|c| c.resolve(0) >> 8), Some(0xb8c7d8));
}

#[test]
fn schema_errors_are_refused() {
    let mut theme = tokyo_night();
    theme.id = "Tema Novo".into();
    theme.format = 2;
    theme.settings.insert("panels".into(), "loose".into());
    theme.settings.insert("transparency".into(), 300.into());
    theme.settings.insert("font".into(), "x".into());
    theme.dark.as_mut().unwrap().background = Color::parse("#0e0f1380").unwrap();
    let errors = validate(&theme, &[]).errors.join("\n");
    for expected in ["format 2", "id \"Tema Novo\"", "settings.panels", "settings.transparency", "settings.font", "dark.background: precisa ser opaco"] {
        assert!(errors.contains(expected), "{expected} em {errors}");
    }
    assert!(package::parse_theme(br##"{"format":1,"id":"x1","name":"X","dark":{"backgrund":"#000"}}"##).unwrap_err().contains("backgrund"));
    let mut empty = tokyo_night();
    empty.dark = None;
    assert!(!validate(&empty, &[]).ok());
}

#[test]
fn package_round_trips_with_fonts_and_plain_json_imports() {
    let mut theme = tokyo_night();
    theme.id = "com-fonte".into();
    theme.fonts.ui = Some("Fonte Teste".into());
    theme.fonts.files = vec!["fonts/Teste-Regular.ttf".into()];
    let font = [&[0u8, 1, 0, 0][..], &[7u8; 64][..]].concat();
    let bytes = package::write(&Package { theme: theme.clone(), fonts: vec![("fonts/Teste-Regular.ttf".into(), font.clone())] }).unwrap();
    assert!(package::is_zip(&bytes));
    let read = package::read(&bytes).unwrap();
    assert_eq!((read.theme, read.fonts), (theme.clone(), vec![("fonts/Teste-Regular.ttf".to_owned(), font)]));
    let plain = package::read(&serde_json::to_vec(&tokyo_night()).unwrap()).unwrap();
    assert_eq!((plain.theme, plain.fonts.len()), (tokyo_night(), 0));
    // JSON puro que lista fontes não tem de onde tirá-las.
    assert!(package::read(&serde_json::to_vec(&theme).unwrap()).unwrap_err().contains(".hangar-theme"));
    // Fonte listada que não veio no pacote é erro da validação.
    let missing = Package { theme, fonts: Vec::new() };
    assert!(validate(&missing.theme, &missing.font_paths()).errors.iter().any(|e| e.contains("não veio no pacote")));
}

#[test]
fn package_refuses_what_is_not_a_font_or_has_no_theme() {
    let mut theme = tokyo_night();
    theme.id = "falsa".into();
    theme.fonts.files = vec!["fonts/x.ttf".into()];
    let bad = package::write(&Package { theme: theme.clone(), fonts: vec![("fonts/x.ttf".into(), b"<html>nada de fonte aqui</html>".to_vec())] }).unwrap();
    assert!(package::read(&bad).unwrap_err().contains("não é uma fonte"));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("leia.txt", zip::write::SimpleFileOptions::default()).unwrap();
    let no_theme = zip.finish().unwrap().into_inner();
    assert!(package::read(&no_theme).unwrap_err().contains("sem theme.json"));
    for path in ["fonts/../x.ttf", "fonts/a/b.ttf", "fonts/x.woff2", "x.ttf", "fonts/.x.ttf"] {
        assert!(!validate::valid_font_path(path), "{path}");
    }
}

#[test]
fn store_installs_lists_exports_and_removes_user_themes() {
    let root = tempfile::tempdir().unwrap();
    let mut theme = tokyo_night();
    theme.id = "meu-tema".into();
    theme.name = "Meu tema".into();
    theme.fonts.files = vec!["fonts/A.ttf".into()];
    let font = [&[0u8, 1, 0, 0][..], &[1u8; 32][..]].concat();
    let package = Package { theme: theme.clone(), fonts: vec![("fonts/A.ttf".into(), font.clone())] };
    store::install(root.path(), &package).unwrap();
    let (found, problems) = store::list(root.path());
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].theme, theme);
    assert_eq!(std::fs::read(found[0].font_path("fonts/A.ttf")).unwrap(), font);
    assert_eq!(store::package(root.path(), "meu-tema").unwrap(), package);
    // Reinstalar troca o tema inteiro.
    let mut renamed = package.clone();
    renamed.theme.name = "Outro nome".into();
    store::install(root.path(), &renamed).unwrap();
    assert_eq!(store::list(root.path()).0[0].theme.name, "Outro nome");
    store::remove(root.path(), "meu-tema").unwrap();
    assert!(store::list(root.path()).0.is_empty());
    // Embutido não se instala por cima nem se apaga.
    let builtin = Package { theme: tokyo_night(), fonts: Vec::new() };
    assert!(store::install(root.path(), &builtin).unwrap_err().errors.iter().any(|e| e.contains("embutido")));
    assert!(store::remove(root.path(), "tokyo-night").is_err());
    // Cópia do usuário de um tema que virou embutido fica de fora: o embutido vale no lugar dela, sem card em dobro.
    let mut promoted = tokyo_night();
    promoted.id = "dark-contraste".into();
    let old_copy = root.path().join("dark-contraste");
    std::fs::create_dir_all(&old_copy).unwrap();
    std::fs::write(old_copy.join("theme.json"), serde_json::to_vec(&promoted).unwrap()).unwrap();
    let (found, problems) = store::list(root.path());
    assert!(found.is_empty() && problems.is_empty(), "{problems:?}");
    std::fs::remove_dir_all(&old_copy).unwrap();
    // Tema manual no disco sem paleta (nem dark nem light) cai em `problems`, nunca em `found`.
    let broken = root.path().join("sem-paleta");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("theme.json"), r#"{"format":1,"id":"sem-paleta","name":"Quebrado"}"#).unwrap();
    let (found, problems) = store::list(root.path());
    assert!(found.is_empty(), "tema sem paleta não pode entrar em found");
    assert!(problems.iter().any(|p| p.contains("sem-paleta") && p.contains("paleta")), "{problems:?}");
}

#[test]
fn apply_request_is_read_once() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(store::take_apply_request(root.path()), None);
    store::request_apply(root.path(), "claude").unwrap();
    assert_eq!(store::take_apply_request(root.path()).as_deref(), Some("claude"));
    assert_eq!(store::take_apply_request(root.path()), None);
    std::fs::write(root.path().join("apply-request.json"), "{\"id\":\"../x\"}").unwrap();
    assert_eq!(store::take_apply_request(root.path()), None);
}

#[test]
fn schema_doc_lists_every_palette_field_and_its_example_validates() {
    let doc = schema_doc();
    let example: ThemeFile = serde_json::from_value(doc["example"].clone()).unwrap();
    assert!(validate(&example, &[]).ok());
    let props = doc["schema"]["$defs"]["palette"]["properties"].as_object().unwrap();
    let full = serde_json::to_value(builtin::get("vidro").unwrap().dark.as_ref().unwrap()).unwrap();
    for key in full.as_object().unwrap().keys() { assert!(props.contains_key(key), "{key} fora do esquema"); }
    let settings = doc["schema"]["properties"]["settings"]["properties"].as_object().unwrap();
    for (key, _) in settings::CHOICES { assert!(settings.contains_key(*key), "{key}"); }
    for (key, ..) in settings::NUMBERS { assert!(settings.contains_key(*key), "{key}"); }
}

#[test]
fn the_active_theme_falls_back_to_the_palette_of_before() {
    use serde_json::json;
    let active = |v| super::store::active_in(&v);
    assert_eq!(active(json!({"theme_id": "fiorde", "palette": "classic"})).as_deref(), Some("fiorde"));
    assert_eq!(active(json!({"palette": "neutral"})).as_deref(), Some("neutral"));
    assert_eq!(active(json!({})).as_deref(), Some("classic"));
}
