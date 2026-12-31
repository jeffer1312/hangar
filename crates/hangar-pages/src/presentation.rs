//! Apresentação interativa que o agente monta e a pessoa abre em tela cheia: cenas prontas (mapa, fluxo, conferência,
//! decisões, etapas) ou HTML, CSS e JS dele. O Hangar põe a moldura, guarda as escolhas e devolve a resposta à sessão.
use crate::images::{self, Images, InlineError};
use crate::store::PageMeta;
use crate::theme;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const CSS: &str = include_str!("presentation/shell.css");
const JS: &str = include_str!("presentation/shell.js");
pub const KINDS: [&str; 5] = ["map", "flow", "checklist", "decisions", "steps"];
/// Teto do que a página guarda de escolhas, comentários e valores do agente.
pub const STATE_MAX: usize = 1024 * 1024;

/// `key`: só a moldura e o app a conhecem. Um iframe de terceiro dentro da cena também alcança a ponte, e sem ela
/// poderia mandar mensagem à sessão no lugar da pessoa.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Presentation { pub key: String, pub scenes: usize, #[serde(default, skip_serializing_if = "Option::is_none")] pub summary: Option<String> }

#[derive(Debug)]
pub struct Built { pub html: String, pub info: Presentation, pub missing: Vec<String> }

#[derive(Debug)]
pub enum BuildError { Invalid(String), Image(InlineError) }
impl From<InlineError> for BuildError { fn from(e: InlineError) -> Self { BuildError::Image(e) } }

fn invalid<T>(message: impl Into<String>) -> Result<T, BuildError> { Err(BuildError::Invalid(message.into())) }

/// JSON dentro de `<script>`: sem `<` cru, o conteúdo nunca fecha a tag.
pub fn embedded(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

/// Imagem local vira `data:` onde ela é imagem: no campo `image` e no que é HTML, CSS ou JS. O resto é texto a mostrar.
fn inline(name: &str, value: &mut Value, found: &mut Images) -> Result<(), InlineError> {
    match value {
        Value::String(text) if name == "image" => if let Some(data) = found.address(text)? { *text = data; },
        Value::String(text) if matches!(name, "html" | "css" | "js") => *text = found.markup(text)?,
        Value::Array(items) => for item in items { inline("", item, found)?; },
        Value::Object(fields) => for (name, field) in fields { inline(name, field, found)?; },
        _ => {}
    }
    Ok(())
}

/// `path` vira `html`: o agente que já gravou o arquivo não o reescreve na chamada.
fn read_path(fields: &mut Map<String, Value>, read: &dyn Fn(&str) -> Result<String, String>) -> Result<(), BuildError> {
    let Some(path) = fields.remove("path") else { return Ok(()) };
    let Some(path) = path.as_str() else { return invalid("path precisa ser o caminho absoluto de um .html") };
    if fields.contains_key("html") { return invalid("passe html ou path, não os dois"); }
    fields.insert("html".into(), Value::String(read(path).map_err(BuildError::Invalid)?));
    Ok(())
}

pub fn build(title: &str, spec: Value, draft: bool, key: String, read: &dyn Fn(&str) -> Result<String, String>) -> Result<Built, BuildError> {
    let Value::Object(mut spec) = spec else { return invalid("presentation precisa ser um objeto") };
    read_path(&mut spec, read)?;
    let custom = spec.remove("html");
    let scenes = match spec.get_mut("scenes") {
        None | Some(Value::Null) if custom.is_some() => 0,
        Some(Value::Array(scenes)) if !scenes.is_empty() && custom.is_none() => {
            for (at, scene) in scenes.iter_mut().enumerate() {
                let Value::Object(fields) = scene else { return invalid(format!("a cena {} precisa ser um objeto", at + 1)) };
                read_path(fields, read)?;
                let kind = fields.get("kind").and_then(Value::as_str).filter(|k| *k != "html");
                if let Some(kind) = kind && !KINDS.contains(&kind) {
                    return invalid(format!("a cena {} tem kind \"{kind}\"; use {} ou escreva html/js", at + 1, KINDS.join(", ")));
                }
                if kind.is_none() && !["html", "js", "text"].iter().any(|k| fields.contains_key(*k)) {
                    return invalid(format!("a cena {} está vazia: passe kind, html, path ou js", at + 1));
                }
            }
            scenes.len()
        }
        _ => return invalid("presentation leva scenes (uma ou mais) ou html/path com a página inteira"),
    };
    let summary = spec.get("summary").and_then(Value::as_str).map(str::to_owned);
    let mut found = Images::new(draft);
    let mut spec = Value::Object(spec);
    inline("", &mut spec, &mut found)?;
    spec["title"] = json!(title);
    spec["key"] = json!(key);
    spec["draft"] = json!(draft);
    if scenes == 0 { spec.as_object_mut().expect("objeto").remove("scenes"); }
    let data = format!("<script type=\"application/json\" id=\"hangar-presentation\">{}</script>", embedded(&spec));
    let html = match custom {
        Some(Value::String(own)) => {
            let own = found.markup(&own)?;
            // A API antes do documento do agente, para os scripts dele já a acharem.
            theme::insert_in_head(&own, &format!("<meta charset=\"utf-8\"><style>{CSS}</style>{data}<script>{JS}</script>"))
        }
        Some(_) => return invalid("html precisa ser texto"),
        None => format!("<!doctype html><html><head><meta charset=\"utf-8\"><style>{CSS}</style></head><body>{data}<script>{JS}</script></body></html>"),
    };
    if html.len() > images::PAGE_MAX { return Err(InlineError::PageTooLarge.into()); }
    Ok(Built { html, info: Presentation { key, scenes, summary }, missing: found.missing })
}

/// O documento com o que a pessoa já escolheu, para reabrir de onde parou.
pub fn served(stored: String, meta: &PageMeta, state: Option<String>) -> String {
    let stored = match state.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(state) => theme::insert_in_head(&stored, &format!("<script type=\"application/json\" id=\"hangar-state\">{}</script>", embedded(&state))),
        None => stored,
    };
    theme::served(stored, meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Result<String, String> { Err("sem arquivo".into()) }
    fn made(spec: Value) -> Result<Built, BuildError> { build("Plano", spec, false, "chave".into(), &none) }

    #[test]
    fn scene_text_cannot_leave_the_data_script() {
        let built = made(json!({"summary": "resumo", "scenes": [{"title": "</script><b>", "kind": "map", "nodes": []}, {"html": "<script>1</script>"}]})).unwrap();
        assert!(!built.html.contains("</script><b>"));
        assert_eq!((built.info.scenes, built.info.summary.as_deref()), (2, Some("resumo")));
    }

    #[test]
    fn a_scene_may_come_from_a_file_and_carry_local_images() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("a.png");
        let spaced = dir.path().join("Captura de tela.png");
        std::fs::write(&shot, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        std::fs::copy(&shot, &spaced).unwrap();
        let shot = shot.to_string_lossy().into_owned();
        let read = |path: &str| { assert_eq!(path, "/x/cena.html"); Ok(format!("<img src=\"{shot}\">")) };
        let spec = json!({"scenes": [{"path": "/x/cena.html"}, {"kind": "decisions", "items": [{"question": "?", "text": "<img src=\"/assets/logo.png\">", "options": [{"label": "a", "image": spaced}]}]}]});
        let built = build("t", spec, false, "k".into(), &read).unwrap();
        assert_eq!(built.html.matches("data:image/png;base64,").count(), 2);
        assert!(!built.html.contains(&shot));
        assert!(built.html.contains("/assets/logo.png"), "texto a mostrar fica como veio");
        let absent = json!({"scenes": [{"kind": "decisions", "items": [{"question": "?", "options": [{"label": "a", "image": "/nao/existe aqui.png"}]}]}]});
        assert!(matches!(made(absent.clone()), Err(BuildError::Image(InlineError::Missing(_)))));
        assert_eq!(build("t", absent, true, "k".into(), &none).unwrap().missing, ["/nao/existe aqui.png"]);
    }

    #[test]
    fn a_whole_page_of_the_agent_gets_the_api_first() {
        let built = made(json!({"html": "<html><head><script>hangar.answer('a','b')</script></head><body>x</body></html>"})).unwrap();
        assert_eq!(built.info.scenes, 0);
        assert!(built.html.find("hangar-presentation").unwrap() < built.html.find("hangar.answer('a'").unwrap());
    }

    #[test]
    fn unusable_specs_say_what_to_pass() {
        for spec in [json!([]), json!({}), json!({"scenes": []}), json!({"scenes": [{"title": "só título"}]}), json!({"scenes": [{"kind": "mapa"}]}),
            json!({"scenes": [{"html": "x"}], "html": "y"}), json!({"scenes": [{"path": "/nao.html"}]})] {
            assert!(matches!(made(spec.clone()), Err(BuildError::Invalid(_))), "{spec}");
        }
    }
}
