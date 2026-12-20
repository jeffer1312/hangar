use super::*;
use serde_json::json;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn news(tipo: &str, extra: &str, body: &str) -> String {
    format!("---\ntitulo: T {tipo}\ntipo: {tipo}\nonde: todos\n{extra}---\n\n{body}\n")
}

fn article(categoria: &str, ordem: &str, body: &str) -> String {
    format!("---\ntitulo: Artigo {ordem}\ncategoria: {categoria}\nresumo: R\nicone: book\nordem: {ordem}\nonde: desktop\n---\n\n{body}\n")
}

/// Raiz com as duas pastas, ainda vazias.
fn root() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("docs").join("novidades")).unwrap();
    std::fs::create_dir_all(tmp.path().join("docs").join("manual")).unwrap();
    tmp
}

#[test]
fn summary_is_the_first_paragraph() {
    assert_eq!(summary("Linha um\nlinha dois\n\nOutro."), "Linha um\nlinha dois");
    assert_eq!(summary("  Só um.  "), "Só um.");
}

#[test]
fn more_means_text_after_the_first_paragraph() {
    assert!(!has_more("Um parágrafo só."));
    assert!(!has_more("Um parágrafo só.\n\n  \n"));
    assert!(has_more("Um.\n\nDois."));
}

#[test]
fn date_comes_from_a_valid_prefix() {
    assert_eq!(date_from_id("2026-10-26-historico"), Some("2026-10-26"));
    assert_eq!(date_from_id("2026-10-26"), Some("2026-10-26"));
    assert_eq!(date_from_id("historico"), None);
    assert_eq!(date_from_id("2026-02-30-x"), None);
    assert_eq!(date_from_id("2026-10-261"), None);
    assert_eq!(date_from_id("+026-10-26-x"), None);
}

#[test]
fn slug_drops_accents_and_punctuation() {
    assert_eq!(slug("Começar: a sessão!"), "comecar-a-sessao");
    assert_eq!(slug("  --Já  está--  "), "ja-esta");
}

/// O cartão do aviso da atualização não ganha os campos do histórico.
#[test]
fn news_item_keeps_the_update_card() {
    let (rank, item) = news_item("2026-01-01-x", &news("melhoria", "animacao: r\nmanual: guia\n", "Um.\n\nDois."), "linux").unwrap();
    assert_eq!(rank, 1);
    assert_eq!(item, json!({"id": "2026-01-01-x", "title": "T melhoria", "kind": "improvement", "text": "Um.\n\nDois.",
        "platforms": "all", "try_it": null, "animation": "r"}));
}

/// `app` de 1 a 99 sai no cartão; outro valor ignora o arquivo; vídeo pede pelo menos o nível 1.
#[test]
fn news_item_carries_the_app_level() {
    let level = |extra: &str| news_item("2026-01-01-x", &news("melhoria", extra, "C."), "linux").map(|(_, item)| item.get("app").cloned());
    let video = "video: https://hangar.dev.br/v.mp4\nprevia: https://hangar.dev.br/p.mp4\ncapa: https://hangar.dev.br/c.jpg\nduracao: 1:23\n";
    assert_eq!(level(""), Some(None));
    assert_eq!(level("app: 2\n"), Some(Some(json!(2))));
    assert_eq!(level(video), Some(Some(json!(1))));
    assert_eq!(level(&format!("app: 3\n{video}")), Some(Some(json!(3))));
    for bad in ["app: 0\n", "app: dois\n", "app: +1\n", "app: 100\n"] { assert_eq!(level(bad), None, "{bad}"); }
}

/// `requer: bancada` sai como `"requires": "bench"`, no cartão e no histórico; sem o campo, sem a chave; outro valor
/// ignora o arquivo.
#[test]
fn news_item_carries_the_required_feature() {
    let requires = |extra: &str| news_item("2026-01-01-x", &news("novo", extra, "C."), "linux").map(|(_, item)| item.get("requires").cloned());
    assert_eq!(requires(""), Some(None));
    assert_eq!(requires("requer: bancada\n"), Some(Some(json!("bench"))));
    for bad in ["requer: bench\n", "requer: memoria\n"] { assert_eq!(requires(bad), None, "{bad}"); }
    let tmp = root();
    write(tmp.path(), "docs/novidades/2026-01-01-bancada.md", &news("novo", "requer: bancada\n", "C."));
    assert_eq!(history(tmp.path(), "linux").unwrap()[0]["requires"], "bench");
}

#[test]
fn history_orders_and_fills_the_new_fields() {
    let tmp = root();
    let root = tmp.path();
    write(root, "docs/novidades/README.md", "formato");
    write(root, "docs/novidades/sem-data.md", &news("novo", "", "Fora."));
    write(root, "docs/novidades/2026-01-01-um.md", &news("novo", "", "Só um."));
    write(root, "docs/novidades/2026-01-02-conserto.md", &news("correcao", "animacao: x\nmanual: guia\n", "Primeiro.\n\nSegundo."));
    write(root, "docs/novidades/2026-01-02-nova.md", &news("novo", "animacao: roteiro\nancora: lista\nmanual: sumido\n", "Corpo."));
    write(root, "docs/novidades/2026-01-03-linux.md", &news("melhoria", "sistema: linux\n", "Só no Linux."));
    write(root, "docs/manual/guia.md", &article("comecar", "1", "Texto."));
    assert_eq!(history(root, "windows").unwrap(), vec![
        json!({"id": "2026-01-02-nova", "date": "2026-01-02", "title": "T novo", "kind": "new", "platforms": "all", "summary": "Corpo.",
               "text": "Corpo.", "more": false, "try_it": null, "animation": "roteiro", "anchor": "lista"}),
        json!({"id": "2026-01-02-conserto", "date": "2026-01-02", "title": "T correcao", "kind": "fix", "platforms": "all", "summary": "Primeiro.",
               "text": "Primeiro.\n\nSegundo.", "more": true, "try_it": null, "animation": null, "manual": "guia"}),
        json!({"id": "2026-01-01-um", "date": "2026-01-01", "title": "T novo", "kind": "new", "platforms": "all", "summary": "Só um.",
               "text": "Só um.", "more": false, "try_it": null, "animation": null}),
    ]);
    assert_eq!(history(root, "linux").unwrap()[0]["id"], "2026-01-03-linux");
}

/// Pasta ausente é raiz errada: erro, nunca lista vazia.
#[test]
fn missing_folders_are_errors() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(history(tmp.path(), "linux").is_err());
    assert!(manual(tmp.path(), "linux").is_err());
    std::fs::create_dir_all(tmp.path().join("docs").join("manual")).unwrap();
    assert!(manual(tmp.path(), "linux").is_err(), "sem docs/novidades");
    std::fs::create_dir_all(tmp.path().join("docs").join("novidades")).unwrap();
    assert_eq!(manual(tmp.path(), "linux").unwrap(), json!({"categories": []}));
    assert_eq!(history(tmp.path(), "linux").unwrap(), Vec::<serde_json::Value>::new());
}

/// O log da rota só tem o erro: ele precisa dizer qual pasta faltou.
#[test]
fn io_errors_name_the_path() {
    let tmp = tempfile::tempdir().unwrap();
    let error = history(tmp.path(), "linux").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains(&tmp.path().join("docs").join("novidades").display().to_string()), "{error}");
    assert!(manual(tmp.path(), "linux").unwrap_err().to_string().contains("manual"));
}

/// Arquivo fora do formato some do resultado sem derrubar a lista; o motivo vai ao log.
#[test]
fn malformed_files_are_left_out() {
    let tmp = root();
    let root = tmp.path();
    write(root, "docs/novidades/2026-01-01-tipo.md", &news("outro", "", "X."));
    write(root, "docs/novidades/2026-01-02-sistema.md", &news("novo", "sistema: beos\n", "X."));
    write(root, "docs/manual/sem-categoria.md", &article("nenhuma", "1", "X."));
    assert_eq!(history(root, "linux").unwrap(), Vec::<serde_json::Value>::new());
    assert_eq!(manual(root, "linux").unwrap(), json!({"categories": []}));
}

/// Um arquivo ilegível (aqui, UTF-8 inválido) some do resultado; o resto continua saindo.
#[test]
fn unreadable_files_are_skipped() {
    let tmp = root();
    let root = tmp.path();
    std::fs::write(root.join("docs/novidades/2026-01-01-ruim.md"), b"---\ntitulo: \xff\xfe\n---\n").unwrap();
    std::fs::write(root.join("docs/manual/ruim.md"), b"\xff\xfe").unwrap();
    write(root, "docs/novidades/2026-01-02-boa.md", &news("novo", "", "X."));
    write(root, "docs/manual/bom.md", &article("comecar", "1", "x"));
    let ids: Vec<serde_json::Value> = history(root, "linux").unwrap().iter().map(|n| n["id"].clone()).collect();
    assert_eq!(ids, vec![json!("2026-01-02-boa")]);
    assert_eq!(manual(root, "linux").unwrap()["categories"][0]["articles"].as_array().unwrap().iter().map(|a| a["id"].clone()).collect::<Vec<_>>(), vec![json!("bom")]);
}

#[test]
fn manual_keeps_fixed_tab_order_and_drops_bad_articles() {
    let tmp = root();
    let root = tmp.path();
    write(root, "docs/manual/README.md", &article("comecar", "0", "x"));
    write(root, "docs/manual/b.md", &article("problemas", "1", "x"));
    write(root, "docs/manual/z.md", &article("comecar", "1", "x"));
    write(root, "docs/manual/a.md", &article("comecar", "1", "x"));
    write(root, "docs/manual/primeiro.md", &article("comecar", "0", "x"));
    write(root, "docs/manual/outra.md", &article("desconhecida", "0", "x"));
    write(root, "docs/manual/sem-titulo.md", "---\ncategoria: sessoes\nonde: todos\n---\n\nx\n");
    write(root, "docs/manual/Maiuscula.md", &article("sessoes", "0", "x"));
    let ids: Vec<(String, Vec<String>)> = manual(root, "linux").unwrap()["categories"].as_array().unwrap().iter()
        .map(|c| (c["id"].as_str().unwrap().to_owned(), c["articles"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_owned()).collect()))
        .collect();
    assert_eq!(ids, vec![
        ("comecar".to_owned(), vec!["primeiro".to_owned(), "a".to_owned(), "z".to_owned()]),
        ("problemas".to_owned(), vec!["b".to_owned()]),
    ]);
}

#[test]
fn article_with_intro_sections_and_linked_news() {
    let tmp = root();
    let root = tmp.path();
    write(root, "docs/manual/guia.md", "---\ntitulo: Guia\ncategoria: sessoes\nresumo: R\nicone: book\nordem: 2\nonde: celular\nancora: lista\n---\n\nIntro.\n\n## Primeiro passo\n\nFaça.\n\n```md\n## Não conta\n```\n\n### Nem esta\n\n## Já está\n\nPronto.\n");
    write(root, "docs/manual/simples.md", &article("sessoes", "9", "Sem seção."));
    write(root, "docs/novidades/2026-01-01-velha.md", &news("novo", "manual: guia\n", "A."));
    write(root, "docs/novidades/2026-01-05-nova.md", &news("melhoria", "manual: guia\n", "B."));
    write(root, "docs/novidades/2026-01-06-outra.md", &news("novo", "", "C."));
    assert_eq!(manual(root, "linux").unwrap(), json!({"categories": [{"id": "sessoes", "articles": [
        {"id": "guia", "title": "Guia", "summary": "R", "icon": "book", "platforms": "mobile", "anchor": "lista", "intro": "Intro.",
         "sections": [
             {"id": "primeiro-passo", "title": "Primeiro passo", "markdown": "Faça.\n\n```md\n## Não conta\n```\n\n### Nem esta"},
             {"id": "ja-esta", "title": "Já está", "markdown": "Pronto."},
         ],
         "news": [{"id": "2026-01-05-nova", "date": "2026-01-05", "title": "T melhoria", "platforms": "all"},
                  {"id": "2026-01-01-velha", "date": "2026-01-01", "title": "T novo", "platforms": "all"}]},
        {"id": "simples", "title": "Artigo 9", "summary": "R", "icon": "book", "platforms": "desktop", "intro": "Sem seção.",
         "sections": [], "news": []},
    ]}]}));
}

#[test]
fn section_ids_are_unique_and_never_empty_even_with_bom_and_crlf() {
    let tmp = root();
    let root = tmp.path();
    let text = "\u{feff}---\r\ntitulo: Guia\r\ncategoria: problemas\r\nonde: todos\r\n---\r\n\r\n## Passo\r\nA.\r\n## Passo\r\nB.\r\n## ???\r\nC.\r\n## 🙂\r\nD.\r\n";
    write(root, "docs/manual/guia.md", text);
    let sections = &manual(root, "linux").unwrap()["categories"][0]["articles"][0]["sections"];
    let ids: Vec<&str> = sections.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["passo", "passo-2", "secao", "secao-2"]);
    assert_eq!(sections[1]["markdown"], "B.");
}
