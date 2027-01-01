//! O contrato da pasta da aparência: o que a edição à mão, o Desfazer e as imagens garantem.
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use hangar_assistant_look::{Character, ImageName, LookError, LookStore, MAX_IMAGE_SIDE, Patch, PERSONALITY_MAX, View};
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

    fn write_by_hand(&self, text: &str) {
        fs::write(self.file("look.json"), text).unwrap();
    }

    fn change(&self, fields: Value, group: Option<&str>) -> View {
        let rev = self.store.view().unwrap().rev;
        self.store.patch(patch(&rev, fields), group).unwrap()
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

    let small = encoded(image::DynamicImage::new_rgb8(8, 8), image::ImageFormat::Jpeg);
    let name = scene.store.add_image(small.clone()).unwrap();
    let kept = scene.store.image(&name).unwrap();
    assert_eq!((kept.media, kept.bytes), ("image/jpeg", small), "a que já cabe fica como veio");

    let name = scene.store.add_image(png(MAX_IMAGE_SIDE * 2, 64)).unwrap();
    let shrunk = image::load_from_memory(&scene.store.image(&name).unwrap().bytes).unwrap();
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
fn an_image_name_is_never_a_path() {
    for bad in ["../look.json", "a/b.png", "a\\b.png", ".png", "..", "look.json", "a.PNG.exe", ""] {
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
fn the_personality_has_its_own_rev_a_limit_and_the_text_of_before() {
    let scene = Scene::new();
    let empty = scene.store.personality().unwrap();
    assert_eq!(empty.text, "");
    let first = scene.store.save_personality("Fale pouco.", &empty.rev).unwrap();
    assert!(matches!(scene.store.save_personality("Outro", &empty.rev), Err(LookError::Changed)));
    assert!(matches!(scene.store.save_personality(&"é".repeat(PERSONALITY_MAX + 1), &first.rev), Err(LookError::PersonalityTooLong)));
    let long = "é".repeat(PERSONALITY_MAX);
    assert_eq!(scene.store.save_personality(&long, &first.rev).unwrap().text, long);
    assert_eq!(fs::read_to_string(scene.file("personality.before.md")).unwrap(), "Fale pouco.");
}
