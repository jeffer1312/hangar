//! O contrato da pasta da aparência: o que a edição à mão, o Desfazer e as imagens garantem.
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use hangar_assistant_look::{Character, ImageName, Look, LookError, LookStore, MAX_IMAGE_SIDE, Patch, PERSONALITY_MAX, View};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Scene {
    home: TempDir,
    store: LookStore,
}

impl Scene {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = LookStore::new(home.path());
        fs::create_dir_all(store.dir()).unwrap();
        Self { home, store }
    }

    /// Como depois de reiniciar o servidor.
    fn reopened(&self) -> LookStore {
        LookStore::new(self.home.path())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.store.dir().join(name)
    }

    fn write_by_hand(&self, text: impl AsRef<[u8]>) {
        fs::write(self.file("look.json"), text).unwrap();
    }

    fn change(&self, fields: Value, group: Option<&str>) -> View {
        let rev = self.store.view().unwrap().rev;
        self.store.patch(patch(&rev, fields), group).unwrap()
    }

    fn bytes(&self, name: &ImageName) -> Vec<u8> {
        fs::read(self.store.image(name).unwrap().1).unwrap()
    }

    fn accent(&self) -> String {
        self.store.view().unwrap().look.accent.as_str().to_owned()
    }
}

fn patch(rev: &str, mut fields: Value) -> Patch {
    fields["rev"] = json!(rev);
    serde_json::from_value(fields).unwrap()
}

fn encoded(image: image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = Vec::new();
    image.write_to(&mut Cursor::new(&mut bytes), format).unwrap();
    bytes
}

fn png(width: u32, height: u32) -> Vec<u8> {
    encoded(image::DynamicImage::new_rgba8(width, height), image::ImageFormat::Png)
}

/// Um personagem já sem fundo.
fn png_with_a_dot() -> Vec<u8> {
    let mut drawing = image::RgbaImage::new(8, 8);
    drawing.put_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
    encoded(drawing.into(), image::ImageFormat::Png)
}

#[test]
fn a_broken_file_keeps_the_last_good_look_after_reopening_and_the_edit_is_not_lost() {
    let scene = Scene::new();
    scene.write_by_hand("{\"accent\": \"#FF0000\"}");
    assert_eq!(scene.accent(), "#ff0000");
    let edited = "{\n  \"surface\": \"dark\",\n  \"accent\": \"vermelho\",\n  \"version\": 1\n}";
    scene.write_by_hand(edited);
    let store = scene.reopened();
    let view = store.view().unwrap();
    assert_eq!((view.look.accent.as_str(), view.error.as_ref().map(|broken| broken.line)), ("#ff0000", Some(3)));
    assert!(matches!(store.patch(patch(&view.rev, json!({"surface": "light"})), None), Err(LookError::Invalid(_))));
    assert_eq!(fs::read_to_string(scene.file("look.json")).unwrap(), edited);

    let fixed = store.use_last_good(&view.rev).unwrap();
    assert_eq!((fixed.look.accent.as_str(), &fixed.error), ("#ff0000", &None));
    store.undo(&fixed.undo.unwrap()).unwrap();
    assert_eq!(fs::read_to_string(scene.file("look.json")).unwrap(), edited, "o Desfazer devolve o que a pessoa escreveu");
}

#[test]
fn a_hand_edit_is_never_covered_and_what_this_version_does_not_know_stays() {
    let scene = Scene::new();
    let seen = scene.store.view().unwrap();
    scene.write_by_hand(r#"{"future": {"x": 1}, "pieces": [{"id": "weather", "on": false, "size": 2}, {"id": "agenda", "on": false}]}"#);
    let stale = scene.store.patch(patch(&seen.rev, json!({"accent": "#00ff00"})), None);
    assert!(matches!(stale, Err(LookError::Changed)));

    let ids = |view: &View| view.look.pieces.iter().map(|piece| piece.id.clone()).collect::<Vec<_>>();
    let view = scene.store.view().unwrap();
    assert_eq!(ids(&view), ["weather", "agenda", "needs_you", "to_open", "reply"], "a peça que falta entra no fim");
    // A tela manda só as que conhece, na ordem nova.
    let pieces = json!([{"id": "reply", "on": true, "side": "left"}, {"id": "agenda", "on": true, "side": "left"}]);
    let view = scene.change(json!({"pieces": pieces}), None);
    assert_eq!(ids(&view), ["reply", "agenda", "weather", "needs_you", "to_open"]);
    let saved: Value = serde_json::from_slice(&fs::read(scene.file("look.json")).unwrap()).unwrap();
    assert_eq!((&saved["future"], &saved["pieces"][2]), (&json!({"x": 1}), &json!({"id": "weather", "on": false, "side": "left", "size": 2})));
}

#[test]
fn undo_brings_back_the_whole_group_and_refuses_when_something_changed_later() {
    let scene = Scene::new();
    scene.change(json!({"accent": "#111111"}), None);
    scene.change(json!({"accent": "#222222"}), Some("round-1"));
    let round = scene.change(json!({"surface": "dark", "personality": "calm"}), Some("round-1"));
    let undone = scene.reopened().undo(round.undo.as_deref().unwrap()).unwrap();
    assert_eq!((undone.look.accent.as_str(), json!(undone.look.surface), json!(undone.look.personality)), ("#111111", json!("auto"), json!("direct")));

    let first = undone.undo.expect("a mudança de antes da rodada ainda se desfaz");
    let later = scene.change(json!({"accent": "#333333"}), None).undo.unwrap();
    assert!(matches!(scene.store.undo(&first), Err(LookError::Changed)));
    scene.write_by_hand("{}");
    assert_eq!(scene.store.view().unwrap().undo, None, "a edição à mão não se desfaz por aqui");
    assert!(matches!(scene.store.undo(&later), Err(LookError::Changed)));
    assert!(matches!(scene.store.undo("../look"), Err(LookError::UndoMissing)));
}

/// Como a queda entre o retrato e o `look.json`: a mudança de antes continua com Desfazer.
#[test]
fn a_change_that_never_reached_the_file_does_not_block_undo() {
    let scene = Scene::new();
    let first = scene.change(json!({"accent": "#111111"}), None).undo;
    let before = fs::read(scene.file("look.json")).unwrap();
    scene.change(json!({"accent": "#222222"}), None);
    scene.write_by_hand(before);
    let view = scene.store.view().unwrap();
    assert!(first.is_some() && view.undo == first);
    assert_eq!(scene.store.undo(&view.undo.unwrap()).unwrap().look.accent, Look::default().accent);
}

/// O `/proc` se lê e não aceita arquivo novo, nem do root.
#[cfg(target_os = "linux")]
#[test]
fn a_write_that_fails_leaves_the_undo_as_it_was() {
    let scene = Scene::new();
    let first = scene.change(json!({"accent": "#111111"}), None).undo;
    let before = fs::read(scene.file("look.json")).unwrap();
    fs::remove_file(scene.file("look.json")).unwrap();
    std::os::unix::fs::symlink("/proc/version", scene.file("look.json")).unwrap();
    // A troca gravaria o mesmo texto que o primeiro retrato deixou: se o novo sobrasse, o Desfazer o escolheria.
    let broken = scene.store.view().unwrap();
    assert!(matches!(scene.store.use_last_good(&broken.rev), Err(LookError::Io(_))));
    fs::remove_file(scene.file("look.json")).unwrap();
    scene.write_by_hand(before);
    assert_eq!(scene.store.view().unwrap().undo, first);
}

#[test]
fn undo_returns_a_file_in_another_encoding_byte_for_byte() {
    let scene = Scene::new();
    let latin1 = b"{\"accent\": \"verm\xe9lho\"}";
    scene.write_by_hand(latin1);
    let broken = scene.store.view().unwrap();
    let fixed = scene.store.use_last_good(&broken.rev).unwrap();
    scene.store.undo(&fixed.undo.unwrap()).unwrap();
    assert_eq!(fs::read(scene.file("look.json")).unwrap(), latin1);
}

#[test]
fn a_look_that_was_undone_is_not_the_last_good_one() {
    let scene = Scene::new();
    let view = scene.change(json!({"accent": "#111111"}), None);
    scene.store.undo(&view.undo.unwrap()).unwrap();
    scene.write_by_hand("{");
    let view = scene.store.view().unwrap();
    assert!(view.error.is_some());
    assert_eq!(view.look, Look::default());
}

#[test]
fn a_last_good_copy_that_cannot_be_written_does_not_stop_the_look() {
    let scene = Scene::new();
    fs::create_dir(scene.file("last-good.json")).unwrap();
    assert_eq!(scene.change(json!({"accent": "#111111"}), None).look.accent.as_str(), "#111111");
    assert_eq!(scene.accent(), "#111111");
}

#[test]
fn the_stamp_follows_the_images_and_the_undo() {
    let scene = Scene::new();
    let empty = scene.store.stamp().unwrap();
    assert_eq!(scene.store.stamp().unwrap(), empty);
    scene.store.add_image(png(8, 8)).unwrap();
    let with_image = scene.store.stamp().unwrap();
    assert_ne!(with_image, empty);
    scene.change(json!({"accent": "#111111"}), None);
    let with_undo = scene.store.stamp().unwrap();
    fs::remove_dir_all(scene.file("undo")).unwrap();
    assert_ne!(scene.store.stamp().unwrap(), with_undo);
}

#[cfg(unix)]
#[test]
fn a_look_file_that_is_a_link_stays_a_link() {
    let scene = Scene::new();
    let target = scene.home.path().join("dotfiles.json");
    fs::write(&target, "{}").unwrap();
    std::os::unix::fs::symlink(&target, scene.file("look.json")).unwrap();
    let view = scene.change(json!({"accent": "#111111"}), None);
    assert!(scene.file("look.json").is_symlink());
    assert!(fs::read_to_string(&target).unwrap().contains("#111111"));
    scene.store.undo(&view.undo.unwrap()).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
}

#[test]
fn only_the_ten_last_changes_are_kept() {
    let scene = Scene::new();
    for n in 1..=12 {
        scene.change(json!({"accent": format!("#0000{n:02x}")}), None);
    }
    let mut undone = 0;
    while let Some(id) = scene.store.view().unwrap().undo {
        scene.store.undo(&id).unwrap();
        undone += 1;
    }
    assert_eq!((undone, scene.accent().as_str()), (10, "#000002"));
}

#[test]
fn an_image_is_known_by_its_content_and_shrunk_to_the_limit() {
    let scene = Scene::new();
    assert!(matches!(scene.store.add_image(b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec()), Err(LookError::ImageUnsupported)));
    assert!(matches!(scene.store.add_image(png(8, 8)[..40].to_vec()), Err(LookError::ImageUnsupported)), "só o começo de um PNG");
    assert!(matches!(scene.store.add_image(png(20_000, 1)), Err(LookError::ImageDimensions)));

    let small = encoded(image::DynamicImage::new_rgb8(8, 8), image::ImageFormat::Jpeg);
    let name = scene.store.add_image(small.clone()).unwrap();
    assert!(name.as_str().ends_with(".jpg"));
    assert_eq!(scene.bytes(&name), small, "a que já cabe fica como veio");

    let name = scene.store.add_image(png(MAX_IMAGE_SIDE * 2, 64)).unwrap();
    let shrunk = image::load_from_memory(&scene.bytes(&name)).unwrap();
    assert_eq!((shrunk.width(), shrunk.height()), (MAX_IMAGE_SIDE, 32));
    assert_eq!(scene.store.view().unwrap().images.len(), 2);
}

#[test]
fn deleting_the_image_in_use_puts_the_orb_back_and_undo_does_not_bring_it_back() {
    let scene = Scene::new();
    let name = scene.store.add_image(png(8, 8)).unwrap();
    scene.change(json!({"character": Character::own(&name), "background": name}), None);
    scene.change(json!({"accent": "#123456"}), None);
    let view = scene.store.delete_image(&name).unwrap();
    assert_eq!((view.look.character.as_str(), &view.look.background, view.look.accent.as_str()), ("orb", &None, "#123456"));
    assert_eq!((view.images, view.undo), (vec![], None));
    let missing = scene.store.patch(patch(&view.rev, json!({"background": name})), None);
    assert!(matches!(missing, Err(LookError::ImageMissing)));
}

#[test]
fn undo_never_brings_back_a_deleted_image_and_keeps_the_others() {
    let scene = Scene::new();
    fs::create_dir_all(scene.file("images")).unwrap();
    for name in ["mar.png", "alto mar.png"] {
        fs::write(scene.file("images").join(name), png(8, 8)).unwrap();
    }
    let name = ImageName::parse("mar.png").unwrap();
    scene.change(json!({"background": "alto mar.png"}), None);
    scene.change(json!({"background": name}), None);
    scene.change(json!({"background": null}), None);
    assert_eq!(scene.store.delete_image(&name).unwrap().undo, None, "o que se desfaria agora é a imagem apagada");

    scene.change(json!({"background": "alto mar.png"}), None);
    scene.change(json!({"accent": "#111111"}), None);
    fs::write(scene.file("images/mar.png"), png(8, 8)).unwrap();
    let undo = scene.store.delete_image(&name).unwrap().undo.expect("outra imagem com o nome dentro do dela não conta");
    assert_eq!(json!(scene.store.undo(&undo).unwrap().look.background), json!("alto mar.png"));
}

#[test]
fn own_characters_are_listed_from_the_oldest_and_only_by_their_full_name() {
    let scene = Scene::new();
    let added = scene.store.add_character(&png_with_a_dot()).unwrap();
    for name in ["character-0000000000020000.png", "character-00000000000100ff.webp", "character-mar.png", "mar.png", "generated-0000000000000001.png"] {
        fs::write(scene.file("images").join(name), png(8, 8)).unwrap();
    }
    let view = scene.store.view().unwrap();
    assert_eq!(json!(view.own_characters), json!(["character-00000000000100ff.webp", "character-0000000000020000.png", added]));
    assert!(view.own_characters.iter().all(|name| view.images.contains(name)));
    assert_eq!(view.look.character.as_str(), "orb", "enviar não põe em uso");
}

#[test]
fn using_a_drawing_has_undo_and_a_late_one_leaves_nothing_behind() {
    let scene = Scene::new();
    let seen = scene.store.view().unwrap();
    let used = scene.store.use_character(png_with_a_dot(), &seen.rev).unwrap();
    assert_eq!(used.look.character.image().as_ref(), used.own_characters.first());
    assert!(matches!(scene.store.use_character(png_with_a_dot(), &seen.rev), Err(LookError::Changed)));
    assert_eq!(scene.store.view().unwrap().images, used.images);
    assert_eq!(scene.store.undo(&used.undo.unwrap()).unwrap().look.character.as_str(), "orb");
}

#[test]
fn an_edit_of_the_person_in_the_middle_of_a_round_stays_and_makes_its_undo_partial() {
    let scene = Scene::new();
    scene.change(json!({"accent": "#111111"}), Some("round-1"));
    let whole = scene.change(json!({"surface": "dark"}), Some("round-1")).undo.unwrap();
    assert!(!scene.store.undo_is_partial("round-1", &whole).unwrap(), "sem edição no meio, volta tudo");

    scene.change(json!({"accent": "#222222"}), None);
    let last = scene.change(json!({"surface": "light"}), Some("round-1")).undo.unwrap();
    assert!(scene.store.undo_is_partial("round-1", &last).unwrap());
    assert!(!scene.store.undo_is_partial("round-2", &last).unwrap(), "a mudança de outra rodada não conta");
    let back = scene.store.undo(&last).unwrap().look;
    assert_eq!((json!(back.accent), json!(back.surface)), (json!("#222222"), json!("dark")));
}

#[test]
fn a_generated_background_goes_away_only_when_nothing_needs_it() {
    let scene = Scene::new();
    let sent = scene.store.add_image(png(8, 8)).unwrap();
    let first = scene.store.add_background(png(8, 8), Some("round-1")).unwrap();
    let night = first.look.background.clone().unwrap();
    assert!(first.images.contains(&night) && first.undo.is_some());

    // Na mesma rodada o Desfazer volta ao começo dela: o primeiro desenho não tem mais quem o traga.
    let second = scene.store.add_background(png(8, 8), Some("round-1")).unwrap();
    let day = second.look.background.clone().unwrap();
    assert!(second.images.contains(&day) && !second.images.contains(&night), "{:?}", second.images);

    // O Desfazer desta mudança ainda o traz.
    let removed = scene.change(json!({"background": null}), None);
    assert!(removed.images.contains(&day));
    let back = scene.store.undo(&removed.undo.unwrap()).unwrap();
    assert_eq!(back.look.background.as_ref(), Some(&day));
    scene.store.image(&day).expect("a imagem do fundo devolvido existe");

    let undone = scene.store.undo(&back.undo.unwrap()).unwrap();
    assert_eq!((undone.look.background, undone.images), (None, vec![sent]), "a imagem que a pessoa enviou fica");
}

#[test]
fn a_generated_background_named_in_a_broken_file_stays() {
    let scene = Scene::new();
    let name = scene.store.add_background(png(8, 8), None).unwrap().look.background.unwrap();
    scene.write_by_hand(format!("{{\"background\": \"{}\",}}", name.as_str()));
    let broken = scene.store.view().unwrap();
    assert!(matches!(scene.store.add_background(png(8, 8), None), Err(LookError::Invalid(_))));
    scene.store.use_last_good(&broken.rev).unwrap();
    scene.store.image(&name).expect("o arquivo quebrado e o último que funcionou ainda a citam");
}

#[test]
fn an_image_name_takes_what_people_write_and_is_never_a_path() {
    for good in ["Férias na praia (2).JPG", "foto.WebP"] {
        assert!(ImageName::parse(good).is_some(), "{good}");
    }
    let long = format!("{}.png", "a".repeat(255));
    for bad in ["../look.json", "a/b.png", "a\\b.png", "c:b.png", "a\nb.png", ".png", ".a.png", "..", "look.json", "a.PNG.exe", "", long.as_str()] {
        assert!(ImageName::parse(bad).is_none(), "{bad}");
        assert!(Character::parse(&format!("own:{bad}")).is_none(), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_in_the_folder_is_not_an_image() {
    let scene = Scene::new();
    let outside = scene.home.path().join("outside.png");
    fs::write(&outside, png(8, 8)).unwrap();
    fs::create_dir_all(scene.file("images")).unwrap();
    std::os::unix::fs::symlink(&outside, scene.file("images/link.png")).unwrap();
    assert!(scene.store.view().unwrap().images.is_empty());
    let link = ImageName::parse("link.png").unwrap();
    assert!(matches!(scene.store.image(&link), Err(LookError::ImageMissing)));
    assert!(matches!(scene.store.delete_image(&link), Err(LookError::ImageMissing)));
    assert!(outside.exists());
}

#[test]
fn the_personality_has_its_own_rev_and_a_limit() {
    let scene = Scene::new();
    let empty = scene.store.personality().unwrap();
    assert_eq!(empty.text, "");
    let first = scene.store.save_personality("Fale pouco.", &empty.rev).unwrap();
    assert!(matches!(scene.store.save_personality("Outro", &empty.rev), Err(LookError::Changed)));
    assert!(matches!(scene.store.save_personality(&"é".repeat(PERSONALITY_MAX + 1), &first.rev), Err(LookError::PersonalityTooLong)));
    let long = "é".repeat(PERSONALITY_MAX);
    assert_eq!(scene.store.save_personality(&long, &first.rev).unwrap().text, long);
}
