//! `/api/assistant/look/characters` e `/look/drawing*`: o personagem da pessoa e o desenho por um `codex` de mentira, que deixa a
//! imagem onde o de verdade deixa.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hangar_server::accounts::{AccountService, environment::AccountEnvironment};
use hangar_server::assistant::drawing::Desk;
use reqwest::Method;
use serde_json::{Value, json};

/// Cada conta diz no arquivo `plan` o que o `codex` dela faz. `hang` espera por um filho, como as ferramentas do de verdade, e `stuck`
/// nem começa. `switch` chega ao limite e troca o provedor da conta `work`. O `app-server` responde o login, que está no arquivo `login`.
const CODEX: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
case " $* " in *" app-server "*)
  while read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([^,}]*\).*/\1/p')
    [ -z "$id" ] && continue
    case "$line" in *account/read*) result="{\"account\":$(cat "$CODEX_HOME/login")}" ;; *) result='{}' ;; esac
    printf '{"id":%s,"result":%s}\n' "$id" "$result"
  done
  exit ;;
esac
plan=$(cat "$CODEX_HOME/plan")
[ "$plan" = stuck ] && sleep 1000
cat > "$CODEX_HOME/prompt"
printf '%s\n' "$@" > "$CODEX_HOME/args"
for arg in "$@"; do case "$arg" in --image=*) cp "${arg#--image=}" "$CODEX_HOME/photo" ;; esac; done
echo '{"type":"thread.started","thread_id":"t-1"}'
mkdir -p "$CODEX_HOME/generated_images/t-1"
done='{"type":"turn.completed","usage":{}}'
case "$plan" in
  draw) cp "$CODEX_HOME/drawing.png" "$CODEX_HOME/generated_images/t-1/ig_1.png"; echo "$done" ;;
  refuse) echo "$done" ;;
  switch) printf 'model_provider = "local"\n[model_providers.local]\nname = "local"\n' > "$CODEX_HOME/../.codex-work/config.toml"
    echo '{"type":"turn.failed","error":{"message":"You have hit your usage limit."}}'; exit 1 ;;
  limit) echo '{"type":"turn.failed","error":{"message":"You have hit your usage limit."}}'; exit 1 ;;
  broken) echo '{"type":"turn.failed","error":{"message":"the pencil broke"}}'; exit 1 ;;
  hang) sleep 1000 & echo $! > "$CODEX_HOME/child"; wait ;;
esac
"#;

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
    /// `plans`: a conta padrão primeiro, e depois a `work`. A de plano `no-login` não tem login.
    async fn new(plans: &[&str]) -> Self {
        Self::with_desk(plans, Desk::default()).await
    }

    async fn with_desk(plans: &[&str], desk: Desk) -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let bin = root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        crate::write_executable(&bin.join("codex"), CODEX);
        for (account, plan) in [".codex", ".codex-work"].iter().zip(plans) {
            let dir = root.join(account);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("plan"), plan).unwrap();
            std::fs::write(dir.join("login"), if *plan == "no-login" { "null" } else { r#"{"type":"chatgpt"}"# }).unwrap();
            std::fs::write(dir.join("drawing.png"), drawing()).unwrap();
        }
        if plans.len() > 1 {
            std::fs::write(root.join(".codex-work/.hangar-codex-conta"), json!({"version": 1, "id": "work"}).to_string()).unwrap();
        }
        // Só a pasta do teste: o `codex` da máquina não entra.
        let path = bin.to_string_lossy().into_owned();
        let accounts = AccountService::new(AccountEnvironment::from_map(
            [("HOME".to_owned(), root.to_string_lossy().into_owned()), ("PATH".to_owned(), path)].into(),
        ));
        let (base, task) = crate::common::serve_home(&root, |state| {
            state.hangar_dir = root.join(".hangar");
            state.accounts = accounts;
            state.assistant_drawing = Arc::new(desk);
        })
        .await;
        Self { home, base, task }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().request(method, format!("{}/api/assistant/look{path}", self.base)).bearer_auth("fixture-owner")
    }

    async fn drawing(&self) -> Value {
        answer(self.request(Method::GET, "/drawing")).await.1
    }

    async fn describe(&self, text: &str) -> (u16, Value) {
        answer(self.request(Method::POST, "/drawing").json(&json!({"description": text}))).await
    }

    async fn discard(&self, id: &str) -> Value {
        let (status, state) = answer(self.request(Method::DELETE, &format!("/drawing?id={id}"))).await;
        assert_eq!(status, 200, "{state}");
        state
    }

    /// O estado depois do `drawing`.
    async fn finished(&self) -> Value {
        wait_for("o fim do desenho", async || Some(self.drawing().await).filter(|drawing| drawing["state"] != "drawing")).await
    }

    /// Nem a foto, nem a pasta do pedido, nem a da imagem no `CODEX_HOME`.
    fn assert_nothing_left(&self, ready: usize) {
        let left: Vec<_> = std::fs::read_dir(self.file(".hangar/assistant/drawing")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left.len(), ready, "{left:?}");
        assert!(!self.file(".codex/generated_images/t-1").exists());
    }
}

/// O teto só estoura se o servidor travar.
async fn wait_for<T>(what: &str, mut seen: impl AsyncFnMut() -> Option<T>) -> T {
    let waiting = async {
        loop {
            if let Some(found) = seen().await {
                return found;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), waiting).await.unwrap_or_else(|_| panic!("não chegou: {what}"))
}

async fn answer(request: reqwest::RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
}

fn code(reply: &(u16, Value)) -> (u16, &str) {
    (reply.0, reply.1["detail"]["code"].as_str().unwrap_or_default())
}

fn png(image: image::DynamicImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

/// Fundo transparente com 10 x 30 pontos à vista.
fn drawing() -> Vec<u8> {
    let mut image = image::RgbaImage::new(64, 64);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if (20..30).contains(&x) && (20..50).contains(&y) {
            *pixel = image::Rgba([200, 100, 0, 255]);
        }
    }
    png(image.into())
}

#[tokio::test]
async fn a_sent_character_is_cut_kept_and_listed_apart() {
    let scene = Scene::new(&[]).await;
    let (status, saved) = answer(scene.request(Method::POST, "/characters").body(png(image::RgbImage::new(40, 20).into()))).await;
    assert_eq!(status, 200, "{saved}");
    let look = answer(scene.request(Method::GET, "")).await.1;
    assert_eq!((&look["own_characters"], &look["look"]["character"]), (&json!([saved["file"]]), &json!("orb")));
    let bytes = scene.request(Method::GET, &format!("/images/{}", saved["file"].as_str().unwrap())).send().await.unwrap().bytes().await.unwrap();
    let round = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!((round.dimensions(), round.get_pixel(0, 0)[3], round.get_pixel(10, 10)[3]), ((20, 20), 0, 255));
    assert_eq!(code(&answer(scene.request(Method::POST, "/characters").body("<html>")).await), (415, "look_image_unsupported"));
}

#[tokio::test]
async fn a_guest_and_a_machine_without_codex_do_not_draw() {
    let scene = Scene::new(&["draw"]).await;
    let guest = answer(scene.request(Method::POST, "/drawing").header("x-hangar-guest", "1").json(&json!({"description": "um gato"}))).await;
    assert_eq!(code(&guest), (403, "assistant_owner_only"));
    assert_eq!(code(&scene.describe("  ").await), (400, "assistant_invalid"));
    assert_eq!(code(&scene.describe(&"x".repeat(501)).await), (400, "assistant_invalid"));
    std::fs::remove_file(scene.file("bin/codex")).unwrap();
    assert_eq!(scene.drawing().await["available"], false);
    assert_eq!(code(&scene.describe("um gato").await), (409, "look_drawing_no_codex"));
    assert!(!scene.file(".codex/prompt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_account_with_login_draws() {
    let scene = Scene::new(&["no-login"]).await;
    assert_eq!(scene.drawing().await["available"], false);
    assert_eq!(code(&scene.describe("um gato").await), (409, "look_drawing_no_codex"));

    let scene = Scene::new(&["draw"]).await;
    std::fs::remove_dir_all(scene.file(".codex")).unwrap();
    assert_eq!(scene.drawing().await["available"], false, "a pasta da conta não existe");

    let scene = Scene::new(&["no-login", "draw"]).await;
    assert_eq!(scene.drawing().await["available"], true);
    assert_eq!(scene.describe("um gato").await.0, 200);
    assert_eq!(scene.finished().await["state"], "ready");
    assert!(!scene.file(".codex/prompt").exists() && scene.file(".codex-work/prompt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_of_another_provider_never_draws() {
    let other = "model_provider = \"local\"\n[model_providers.local]\nname = \"local\"\nbase_url = \"http://127.0.0.1:9\"\n";
    let scene = Scene::new(&["draw"]).await;
    std::fs::write(scene.file(".codex/config.toml"), other).unwrap();
    assert_eq!(scene.drawing().await["available"], false);
    assert_eq!(code(&scene.describe("um gato").await), (409, "look_drawing_no_codex"));

    let scene = Scene::new(&["draw", "draw"]).await;
    std::fs::write(scene.file(".codex/config.toml"), other).unwrap();
    std::fs::write(scene.file(".codex-work/config.toml"), "model_provider = \"openai\"\n").unwrap();
    assert_eq!(scene.describe("um gato").await.0, 200);
    assert_eq!(scene.finished().await["state"], "ready");
    assert!(!scene.file(".codex/prompt").exists() && scene.file(".codex-work/prompt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_changes_provider_after_being_chosen_still_draws_at_openai() {
    let scene = Scene::new(&["switch", "draw"]).await;
    assert_eq!(scene.describe("um gato").await.0, 200);
    assert_eq!(scene.finished().await["state"], "ready");
    let args = std::fs::read_to_string(scene.file(".codex-work/args")).unwrap();
    let providers: Vec<_> = args.lines().filter(|arg| arg.starts_with("model_provider=")).collect();
    assert_eq!(providers, [r#"model_provider="local""#, r#"model_provider="openai""#], "vale o último");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_account_at_the_limit_passes_the_drawing_on_and_using_it_has_undo() {
    let scene = Scene::new(&["limit", "draw"]).await;
    let idle = scene.drawing().await;
    assert_eq!((&idle["state"], &idle["id"], &idle["available"]), (&json!("idle"), &Value::Null, &json!(true)));
    let (status, started) = scene.describe(" um gato de astronauta ").await;
    assert_eq!((status, &started["state"], &started["source"], &started["description"]),
        (200, &json!("drawing"), &json!("description"), &json!("um gato de astronauta")));

    let ready = scene.finished().await;
    assert_eq!((&ready["state"], &ready["error"], &ready["id"]), (&json!("ready"), &Value::Null, &started["id"]));
    scene.assert_nothing_left(1);
    assert!(!scene.file(".codex-work/generated_images/t-1").exists());
    assert!(std::fs::read_to_string(scene.file(".codex-work/prompt")).unwrap().contains("\"um gato de astronauta\""));

    let id = ready["id"].as_str().unwrap();
    let shown = scene.request(Method::GET, &format!("/drawing/image?id={id}")).send().await.unwrap();
    assert_eq!(shown.headers()["cache-control"], "no-store");
    assert_eq!(shown.headers()["content-type"], "image/png");
    let shown = image::load_from_memory(&shown.bytes().await.unwrap()).unwrap();
    assert_eq!((shown.width(), shown.height()), (10, 30), "sem as margens vazias");

    assert_eq!(scene.discard("outro").await["id"], ready["id"], "o `id` de outro desenho não descarta este");
    assert_eq!(answer(scene.request(Method::DELETE, "/drawing")).await.1["state"], "ready", "nem o pedido sem `id`");

    let used = |id: &str, rev: &Value| answer(scene.request(Method::POST, "/drawing/use").json(&json!({"id": id, "rev": rev})));
    let rev = answer(scene.request(Method::GET, "")).await.1["rev"].clone();
    assert_eq!(code(&used(id, &json!("outro")).await), (409, "look_changed"));
    assert_eq!(scene.drawing().await["state"], "ready", "a recusa não perde o desenho");
    let (status, view) = used(id, &rev).await;
    assert_eq!((status, &view["look"]["character"]), (200, &json!(format!("own:{}", view["own_characters"][0].as_str().unwrap()))));
    assert!(view["undo"].is_string());
    assert_eq!(scene.drawing().await["state"], "idle");
    scene.assert_nothing_left(0);
    assert_eq!(code(&answer(scene.request(Method::GET, &format!("/drawing/image?id={id}"))).await), (404, "look_drawing_gone"));

    assert_eq!(used(id, &rev).await, (200, view.clone()), "o pedido repetido devolve a mesma troca");
    let (status, undone) = answer(scene.request(Method::POST, "/undo").json(&json!({"id": view["undo"]}))).await;
    assert_eq!((status, &undone["look"]["character"], &undone["undo"]), (200, &json!("orb"), &Value::Null), "a troca deixou um Desfazer só");
    assert_eq!(code(&used(id, &rev).await), (404, "look_drawing_gone"), "a aparência mudou depois");
    assert_eq!(code(&used("outro", &rev).await), (404, "look_drawing_gone"));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_kills_the_process_and_takes_the_photo_away() {
    let scene = Scene::new(&["hang"]).await;
    let send = || answer(scene.request(Method::POST, "/drawing").header("content-type", "image/png").body(png(image::RgbImage::new(3000, 1500).into())));
    assert_eq!(send().await.0, 200);
    let child = wait_for("o filho do codex", async || std::fs::read_to_string(scene.file(".codex/child")).ok()?.trim().parse::<u32>().ok()).await;
    let photo = image::load_from_memory(&std::fs::read(scene.file(".codex/photo")).unwrap()).unwrap();
    assert_eq!((photo.width(), photo.height()), (1536, 768));
    assert_eq!(code(&send().await), (409, "look_drawing_busy"));
    // O que a próxima subida lê para apagar a imagem, se o servidor cair agora.
    let recorded = wait_for("a anotação da pasta da imagem", async || {
        let mut requests = std::fs::read_dir(scene.file(".hangar/assistant/drawing")).unwrap();
        requests.find_map(|request| std::fs::read_to_string(request.unwrap().path().join("thread-t-1")).ok()).filter(|home| !home.is_empty())
    });
    assert_eq!(PathBuf::from(recorded.await), scene.file(".codex").canonicalize().unwrap());

    assert_eq!(answer(scene.request(Method::DELETE, "/drawing")).await.1["state"], "drawing");
    let current = scene.discard("outro").await;
    assert_eq!(current["state"], "drawing", "o `id` de outro desenho não cancela este");
    assert!(hangar_core::terminal_process::pid_alive(child).unwrap());
    assert_eq!(scene.discard(current["id"].as_str().unwrap()).await["state"], "idle");
    scene.assert_nothing_left(0);
    wait_for("a morte do filho do codex", async || (!hangar_core::terminal_process::pid_alive(child).unwrap()).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drawing_that_does_not_come_says_why_and_leaves_nothing() {
    // O `stuck` nunca termina: só o prazo o tira dali.
    for (plans, desk, expected) in [
        (&["refuse"][..], Desk::default(), "look_drawing_refused"),
        (&["limit", "limit"][..], Desk::default(), "look_drawing_limit"),
        (&["stuck"][..], Desk::with_deadline(Duration::ZERO), "look_drawing_timeout"),
        (&["broken"][..], Desk::default(), "look_drawing_failed"),
    ] {
        let scene = Scene::with_desk(plans, desk).await;
        assert_eq!(scene.describe("um gato").await.0, 200);
        let failed = scene.finished().await;
        assert_eq!((&failed["state"], &failed["error"]["code"], &failed["description"]), (&json!("failed"), &json!(expected), &json!("um gato")));
        let reason = failed["error"]["msg"].as_str().unwrap();
        assert!(if plans == ["broken"] { reason == "the pencil broke" } else { !reason.is_empty() }, "{reason}");
        scene.assert_nothing_left(0);
        assert_eq!(scene.discard(failed["id"].as_str().unwrap()).await["state"], "idle");
    }
}
