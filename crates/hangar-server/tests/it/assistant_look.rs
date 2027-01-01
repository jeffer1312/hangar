//! `/api/assistant/look*`: só o dono, a mudança que chega atrasada, as imagens e o aviso da edição à mão.
use std::path::PathBuf;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct Scene {
    home: tempfile::TempDir,
    base: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Scene {
    async fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let hangar_dir = home.path().join(".hangar");
        let (base, task) = crate::common::serve_home(home.path(), move |state| state.hangar_dir = hangar_dir).await;
        Self { home, base, task }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.path().join(".hangar/assistant/look").join(name)
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().request(method, format!("{}/api/assistant/look{path}", self.base)).bearer_auth("fixture-owner")
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        answer(self.request(method, path).json(&body)).await
    }

    async fn look(&self) -> Value {
        answer(self.request(Method::GET, "")).await.1
    }
}

async fn answer(request: reqwest::RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
}

fn code(reply: &(u16, Value)) -> (u16, &str) {
    (reply.0, reply.1["detail"]["code"].as_str().unwrap_or_default())
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbImage::new(4, 4).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

#[tokio::test]
async fn a_guest_neither_reads_nor_changes_the_look() {
    let scene = Scene::new().await;
    for (method, path) in [(Method::GET, ""), (Method::PATCH, ""), (Method::POST, "/images"), (Method::GET, "/characters/robot")] {
        let reply = answer(scene.request(method.clone(), path).header("x-hangar-guest", "1")).await;
        assert_eq!(code(&reply), (403, "assistant_owner_only"), "{method} {path}");
    }
    assert!(!scene.file("").exists());
}

#[tokio::test]
async fn the_late_change_is_refused_and_undo_goes_back() {
    let scene = Scene::new().await;
    let seen = scene.look().await;
    assert_eq!((&seen["look"]["character"], &seen["error"], &seen["undo"]), (&json!("orb"), &Value::Null, &Value::Null));
    let (status, changed) = scene.call(Method::PATCH, "", json!({"rev": seen["rev"], "character": "owl"})).await;
    assert_eq!((status, &changed["look"]["character"]), (200, &json!("owl")));
    let late = scene.call(Method::PATCH, "", json!({"rev": seen["rev"], "accent": "#00ff00"})).await;
    assert_eq!(code(&late), (409, "look_changed"));
    assert_eq!(code(&scene.call(Method::PATCH, "", json!({"rev": changed["rev"], "accent": "verde"})).await), (400, "assistant_invalid"));
    let (status, undone) = scene.call(Method::POST, "/undo", json!({"id": changed["undo"]})).await;
    assert_eq!((status, &undone["look"]["character"]), (200, &json!("orb")));
    assert_eq!(code(&scene.call(Method::POST, "/undo", json!({"id": changed["undo"]})).await), (404, "look_undo_missing"));
}

#[tokio::test]
async fn a_broken_file_refuses_changes_until_the_last_good_one_is_used() {
    let scene = Scene::new().await;
    let seen = scene.look().await;
    scene.call(Method::PATCH, "", json!({"rev": seen["rev"], "character": "pilot"})).await;
    std::fs::write(scene.file("look.json"), "{\n  \"character\": \n}").unwrap();
    let broken = scene.look().await;
    assert_eq!((&broken["look"]["character"], &broken["error"]["line"]), (&json!("pilot"), &json!(3)));
    let refused = scene.call(Method::PATCH, "", json!({"rev": broken["rev"], "surface": "dark"})).await;
    assert_eq!(code(&refused), (409, "look_invalid"));
    let (status, restored) = scene.call(Method::POST, "/restore", json!({"rev": broken["rev"]})).await;
    assert_eq!((status, &restored["look"]["character"], &restored["error"]), (200, &json!("pilot"), &Value::Null));
}

#[tokio::test]
async fn images_take_only_pictures_and_are_served_by_name_inside_the_folder() {
    let scene = Scene::new().await;
    let sent = |bytes: Vec<u8>| answer(scene.request(Method::POST, "/images").body(bytes));
    assert_eq!(code(&sent(b"<html></html>".to_vec()).await), (415, "look_image_unsupported"));
    assert_eq!(code(&sent(vec![0; hangar_assistant_look::MAX_IMAGE_BYTES + 1]).await), (413, "look_image_too_large"));
    // Acima dos 64 KiB das rotas em JSON.
    let mut padded = png();
    padded.resize(100 * 1024, 0);
    let (status, saved) = sent(padded).await;
    assert_eq!(status, 200, "{saved}");
    let path = format!("/images/{}", saved["file"].as_str().unwrap());

    let first = scene.request(Method::GET, &path).send().await.unwrap();
    assert_eq!((first.status(), first.headers()["content-type"].to_str().unwrap()), (StatusCode::OK, "image/png"));
    let again = scene.request(Method::GET, &path).header("if-none-match", first.headers()["etag"].clone()).send().await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    std::fs::write(scene.file("images/Minha Foto é.PNG"), png()).unwrap();
    let by_hand = scene.request(Method::GET, "/images/Minha%20Foto%20%C3%A9.PNG").send().await.unwrap();
    assert_eq!((by_hand.status(), by_hand.headers()["content-type"].to_str().unwrap()), (StatusCode::OK, "image/png"));
    for outside in ["/images/..%2Flook.json", "/images/look.json"] {
        assert_eq!(code(&answer(scene.request(Method::GET, outside)).await), (400, "look_image_name"), "{outside}");
    }
    let (status, left) = answer(scene.request(Method::DELETE, &path)).await;
    assert_eq!((status, &left["images"]), (200, &json!(["Minha Foto é.PNG"])));
    assert_eq!(code(&answer(scene.request(Method::GET, &path)).await), (404, "look_image_missing"));
}

#[tokio::test]
async fn every_ready_character_but_the_orb_has_a_drawing() {
    let scene = Scene::new().await;
    let look = scene.look().await;
    for id in look["characters"].as_array().unwrap().iter().filter_map(Value::as_str) {
        let response = scene.request(Method::GET, &format!("/characters/{id}")).send().await.unwrap();
        let drawn = response.status() == StatusCode::OK && response.headers()["content-type"] == "image/webp" && response.headers().contains_key("etag");
        assert_eq!(drawn, id != "orb", "{id}");
    }
}

#[tokio::test]
async fn the_personality_is_saved_apart_from_the_look() {
    let scene = Scene::new().await;
    let (_, empty) = answer(scene.request(Method::GET, "/personality")).await;
    let (status, saved) = scene.call(Method::PUT, "/personality", json!({"rev": empty["rev"], "text": "Fale pouco."})).await;
    assert_eq!((status, &saved["text"]), (200, &json!("Fale pouco.")));
    assert_eq!(code(&scene.call(Method::PUT, "/personality", json!({"rev": empty["rev"], "text": "Outro"})).await), (409, "look_changed"));
    let long = "x".repeat(hangar_assistant_look::PERSONALITY_MAX + 1);
    assert_eq!(code(&scene.call(Method::PUT, "/personality", json!({"rev": saved["rev"], "text": long})).await), (400, "look_personality_too_long"));
}

/// O editor que grava por troca do arquivo também é visto, e a pasta nasce com a lista.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_by_hand_reaches_the_open_list() {
    async fn moved(events: &mut crate::fake::Events, last: &str) -> String {
        loop {
            let event: Value = serde_json::from_str(&crate::fake::next_named(events, "assistant").await.data).unwrap();
            if let Some(seen) = event["look_rev"].as_str().filter(|seen| *seen != last) {
                return seen.to_owned();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let server = crate::list_support::server(dir.path(), 1).await;
    let mut events = crate::list_support::open(server.addr).await;
    let mut last = moved(&mut events, "").await;
    let look = dir.path().join("home/.hangar/assistant/look");
    for (file, text) in [("look.json", r##"{"accent": "#111111"}"##), ("look.json", r##"{"accent": "#222222"}"##), ("personality.md", "Fale pouco."), ("images/mar.png", "")] {
        std::fs::write(look.join("edit.swp"), text).unwrap();
        std::fs::rename(look.join("edit.swp"), look.join(file)).unwrap();
        last = moved(&mut events, &last).await;
    }
}
