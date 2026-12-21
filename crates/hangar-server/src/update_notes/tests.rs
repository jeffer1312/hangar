use super::*;
use std::process::Command;

fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
        .output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn news(tipo: &str, onde: &str, extra: &str) -> String {
    format!("---\ntitulo: T {tipo}\ntipo: {tipo}\nonde: {onde}\n{extra}---\n\nCorpo {tipo}.\n")
}

/// HEAD antigo com uma novidade já instalada; `origin/main` um commit à frente com as novas.
fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git_in(dir, &["init", "-q", "-b", "main"]);
    write(dir, "docs/novidades/README.md", "formato");
    write(dir, "docs/novidades/2026-01-01-velha.md", &news("novo", "todos", ""));
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-qm", "base"]);
    let base = git_in(dir, &["rev-parse", "HEAD"]);
    write(dir, "docs/novidades/2026-02-01-conserto.md", &news("correcao", "desktop", "animacao: x\n"));
    write(dir, "docs/novidades/2026-02-02-nova.md", &news("novo", "celular", "experimente: aperte ↑\nanimacao: historico-compositor\n"));
    write(dir, "docs/novidades/2026-02-03-ruim.md", &news("outro", "todos", ""));
    write(dir, "docs/atualizacoes/2026-02-01-apaga.md", "---\ntitulo: Apaga algo\ndestrutivo: Sim\n---\n\nVai apagar.\n");
    write(dir, "docs/atualizacoes/2026-02-02-leve.md", "---\ntitulo: Leve\n---\n\nNada.\n");
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-qm", "alvo"]);
    let target = git_in(dir, &["rev-parse", "HEAD"]);
    git_in(dir, &["update-ref", "refs/remotes/origin/main", &target]);
    git_in(dir, &["reset", "-q", "--hard", &base]);
    tmp
}

#[tokio::test]
async fn news_only_from_target_and_destructive_warning_until_applied() {
    let tmp = repo();
    let applied = tmp.path().join("aplicados.json");
    let notes = collect(&tmp.path().join("docs"), "origin/main", tmp.path()).await.unwrap();
    assert_eq!(notes["target"], "origin/main");
    assert_eq!(notes["news"], json!([
        {"id": "2026-02-02-nova", "title": "T novo", "kind": "new", "text": "Corpo novo.", "platforms": "mobile",
         "try_it": "aperte ↑", "animation": "historico-compositor"},
        {"id": "2026-02-01-conserto", "title": "T correcao", "kind": "fix", "text": "Corpo correcao.", "platforms": "desktop",
         "try_it": null, "animation": null},
    ]));
    assert_eq!(notes["warnings"], json!([{"id": "2026-02-01-apaga", "title": "Apaga algo", "text": "Vai apagar."}]));

    std::fs::write(&applied, r#"["2026-02-01-apaga"]"#).unwrap();
    let notes = collect(tmp.path(), "origin/main", tmp.path()).await.unwrap();
    assert_eq!(notes["warnings"], json!([]));
}

/// O vídeo do cartão sai só com os quatro campos e os três arquivos em https no site do Hangar; senão o cartão fica
/// sem ele. Correção não tem cartão, nem vídeo.
#[tokio::test]
async fn video_only_with_every_file_on_the_hangar_site() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git_in(dir, &["init", "-q", "-b", "main"]);
    write(dir, "docs/novidades/README.md", "formato");
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-qm", "base"]);
    let base = git_in(dir, &["rev-parse", "HEAD"]);
    let site = "https://hangar.dev.br/assets/media/tutorials";
    let video = |url: &str, poster: &str, duration: &str| format!("video: {url}\nprevia: {site}/v-preview.mp4\ncapa: {poster}\nduracao: {duration}\n");
    write(dir, "docs/novidades/2026-03-01-ok.md", &news("melhoria", "todos", &video(&format!("{site}/v.mp4"), &format!("{site}/v.jpg"), "1:23")));
    write(dir, "docs/novidades/2026-03-02-http.md", &news("melhoria", "todos", &video("http://hangar.dev.br/v.mp4", &format!("{site}/v.jpg"), "1:23")));
    write(dir, "docs/novidades/2026-03-03-outro-host.md", &news("melhoria", "todos", &video(&format!("{site}/v.mp4"), "https://hangar.dev.br.evil.com/v.jpg", "1:23")));
    write(dir, "docs/novidades/2026-03-04-sem-duracao.md", &news("melhoria", "todos", &video(&format!("{site}/v.mp4"), &format!("{site}/v.jpg"), "")));
    write(dir, "docs/novidades/2026-03-05-duracao-ruim.md", &news("melhoria", "todos", &video(&format!("{site}/v.mp4"), &format!("{site}/v.jpg"), "83s")));
    write(dir, "docs/novidades/2026-03-06-conserto.md", &news("correcao", "todos", &video(&format!("{site}/v.mp4"), &format!("{site}/v.jpg"), "1:23")));
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-qm", "alvo"]);
    let target = git_in(dir, &["rev-parse", "HEAD"]);
    git_in(dir, &["update-ref", "refs/remotes/origin/main", &target]);
    git_in(dir, &["reset", "-q", "--hard", &base]);
    let notes = collect(dir, "origin/main", dir).await.unwrap();
    let videos: Vec<(String, Value)> = notes["news"].as_array().unwrap().iter()
        .map(|n| (n["id"].as_str().unwrap().to_owned(), n.get("video").cloned().unwrap_or(Value::Null))).collect();
    assert_eq!(videos, vec![
        ("2026-03-01-ok".to_owned(), json!({"url": format!("{site}/v.mp4"), "preview": format!("{site}/v-preview.mp4"),
            "poster": format!("{site}/v.jpg"), "duration": "1:23"})),
        ("2026-03-02-http".to_owned(), Value::Null),
        ("2026-03-03-outro-host".to_owned(), Value::Null),
        ("2026-03-04-sem-duracao".to_owned(), Value::Null),
        ("2026-03-05-duracao-ruim".to_owned(), Value::Null),
        ("2026-03-06-conserto".to_owned(), Value::Null),
    ]);
}

/// Registro ilegível: não se sabe o que já rodou; erro (503), nunca todos os avisos de novo.
#[tokio::test]
async fn unreadable_registry_is_an_error() {
    let tmp = repo();
    std::fs::write(tmp.path().join("aplicados.json"), "[").unwrap();
    assert!(collect(tmp.path(), "origin/main", tmp.path()).await.is_err());
}

#[tokio::test]
async fn not_a_repo_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(collect(tmp.path(), "origin/main", tmp.path()).await.is_err());
}

/// Os mesmos casos do `scripts/test_montar_pacote.py`: o índice do pacote, montado em Python, traz as
/// notas que esta leitura daria.
#[test]
fn package_fixtures_match_the_python_builder() {
    let cases: Value = serde_json::from_str(include_str!("fixtures.json")).unwrap();
    let files = |dir: &str| {
        let mut files: Vec<(String, String)> = cases[dir].as_object().unwrap().iter()
            .map(|(name, text)| (name.clone(), text.as_str().unwrap().to_owned())).filter(|(name, _)| is_note_file(name)).collect();
        files.sort();
        files
    };
    for (os, system, windows) in [("linux-x86_64", "linux", false), ("windows-x86_64", "windows", true)] {
        let news = order_news(files("novidades").iter().filter_map(|(name, text)| {
            let id = name.trim_end_matches(".md");
            news_item(id, text, system).map(|(rank, item)| (rank, id.to_owned(), item))
        }).collect());
        let warnings: Vec<Value> = files("atualizacoes").iter().filter_map(|(name, text)| package_warning(name, text, windows)).map(|w| w.1).collect();
        assert_eq!(json!({"warnings": warnings, "news": news}), cases["notes"][os], "{os}");
    }
}

#[test]
fn update_branch_follows_env_then_dotenv_then_main() {
    assert_eq!(update_branch(Some("feat/x".into()), Some("CP_UPDATE_BRANCH=outra")), "feat/x");
    assert_eq!(update_branch(None, Some("CP_X=1\nCP_UPDATE_BRANCH=\"feat/y\"\n")), "feat/y");
    assert_eq!(update_branch(Some(" ".into()), Some("CP_UPDATE_BRANCH=")), "main");
    assert_eq!(update_branch(Some("-x".into()), None), "main");
    assert_eq!(update_branch(Some("a..b".into()), None), "main");
}

/// A novidade com `requires: bench` só fica no servidor que já usa a bancada; a lista sem `news` passa como está.
#[test]
fn news_that_requires_the_bench_leaves_without_it() {
    let notes = json!({"target": "v2", "news": [{"id": "a"}, {"id": "b", "requires": "bench"}]});
    assert_eq!(only_used(notes.clone(), false)["news"], json!([{"id": "a"}]));
    assert_eq!(only_used(notes.clone(), true), notes);
    assert_eq!(only_used(json!({"warnings": []}), false), json!({"warnings": []}));
}
