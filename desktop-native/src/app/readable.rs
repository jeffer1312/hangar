//! Resultado que é só dado (JSON) como campos com nome, para quem não lê código: "Deu certo", "Motivo", uma lista de
//! cartões. O texto original continua a um clique, em quem chama.
use super::*;
use serde_json::{Map, Value};
use std::{cell::RefCell, rc::Rc};

const FIELDS_MAX: usize = 24;
const CARDS_MAX: usize = 8;
const TEXT_MAX: usize = 1_200;
const DEPTH_MAX: usize = 3;
const LABEL_W: f32 = 132.;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shown {
    Flag(bool),
    Text(String),
    Fields(Vec<(String, Shown)>),
    /// Uma lista de objetos: o nome de cada um e o resto dos campos; o número é o que ficou de fora.
    Cards(Vec<(Option<String>, Vec<(String, Shown)>)>, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Readable {
    pub outcome: Option<bool>,
    /// O que veio escrito antes dos dados.
    pub lead: String,
    pub body: Shown,
    /// O que veio escrito depois deles.
    pub tail: String,
}

/// Chaves comuns nas respostas, em português e inglês, e o rótulo delas (`native_data_<rótulo>`).
const LABELS: [(&str, &str); 47] = [
    ("name", "name"), ("nome", "name"), ("title", "title"), ("titulo", "title"), ("status", "state"), ("state", "state"), ("estado", "state"),
    ("reason", "reason"), ("razao", "reason"), ("motivo", "reason"), ("message", "message"), ("mensagem", "message"),
    ("error", "error"), ("erro", "error"), ("session", "session"), ("sessao", "session"), ("sessions", "sessions"),
    ("description", "description"), ("descricao", "description"), ("url", "address"), ("link", "address"), ("path", "place"), ("cwd", "place"),
    ("file", "file"), ("files", "files"), ("count", "total"), ("total", "total"), ("created_at", "created"), ("updated_at", "updated"),
    ("date", "date"), ("ts", "date"), ("timestamp", "date"), ("provider", "agent"), ("model", "model"), ("account", "account"),
    ("machine", "machine"), ("project", "project"), ("type", "kind"), ("kind", "kind"), ("result", "result"), ("resultado", "result"),
    ("text", "text"), ("texto", "text"), ("summary", "summary"), ("duration", "duration"),
    ("ok", "worked"), ("success", "worked"),
];

/// "next_step" e "nextStep" viram "Next step"; as chaves comuns têm rótulo traduzido.
pub(super) fn label(key: &str) -> String {
    if let Some((_, known)) = LABELS.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)) { return tr(&format!("data_{known}")); }
    super::controls::capitalized(&words(key))
}

/// O nome de uma ferramenta ou de um campo em palavras soltas.
pub(super) fn words(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut lower = false;
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.' | ' ') { if !out.ends_with(' ') { out.push(' '); } lower = false; continue; }
        if c.is_uppercase() && lower { out.push(' '); }
        lower = c.is_lowercase() || c.is_ascii_digit();
        out.extend(c.to_lowercase());
    }
    out.trim().to_owned()
}

fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(list) => list.iter().all(blank),
        Value::Object(map) => map.values().all(blank),
        _ => false,
    }
}

fn clipped(text: &str) -> String {
    let (shown, cut) = conversation::clip(text.trim(), TEXT_MAX);
    if cut { format!("{}…", shown.trim_end()) } else { shown.to_owned() }
}

/// Data em segundos ou milissegundos só quando a chave diz que é data: um total grande não vira dia.
fn moment(key: &str, value: &Value) -> Option<String> {
    use chrono::{Local, TimeZone};
    let shown = |at: chrono::DateTime<Local>| at.format("%d/%m/%Y %H:%M").to_string();
    match value {
        Value::Number(n) if key.ends_with("_at") || matches!(key, "ts" | "timestamp" | "date") => {
            let n = n.as_f64()?;
            let secs = if n >= 1e11 { n / 1000. } else { n };
            (secs >= 1e9).then(|| Local.timestamp_opt(secs as i64, 0).single()).flatten().map(shown)
        }
        Value::String(s) if s.len() >= 19 && s.as_bytes().get(10) == Some(&b'T') =>
            chrono::DateTime::parse_from_rfc3339(s).ok().map(|at| shown(at.with_timezone(&Local))),
        _ => None,
    }
}

fn shown(key: &str, value: &Value, depth: usize) -> Shown {
    if let Some(at) = moment(key, value) { return Shown::Text(at); }
    match value {
        Value::Bool(on) => Shown::Flag(*on),
        Value::String(text) => match data_in(text).filter(|_| depth < DEPTH_MAX) {
            Some(value) => shown(key, &value, depth + 1),
            None => Shown::Text(clipped(text)),
        },
        Value::Object(map) if depth < DEPTH_MAX => Shown::Fields(fields(map, depth + 1)),
        Value::Array(list) if depth < DEPTH_MAX && list.iter().any(Value::is_object) => {
            let kept: Vec<&Value> = list.iter().filter(|v| !blank(v)).collect();
            let cards = kept.iter().take(CARDS_MAX).map(|item| match item {
                Value::Object(map) => card(map, depth + 1),
                other => (Some(leaves(other)), Vec::new()),
            }).collect();
            Shown::Cards(cards, kept.len().saturating_sub(CARDS_MAX))
        }
        other => Shown::Text(clipped(&leaves(other))),
    }
}

/// Os valores soltos de um pedaço fundo demais para virar campo.
fn leaves(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(on) => tr(if *on { "data_yes" } else { "data_no" }),
        Value::Array(list) => list.iter().filter(|v| !blank(v)).map(leaves).collect::<Vec<_>>().join(", "),
        Value::Object(map) => map.values().filter(|v| !blank(v)).map(leaves).collect::<Vec<_>>().join(" · "),
        other => other.to_string(),
    }
}

fn fields(map: &Map<String, Value>, depth: usize) -> Vec<(String, Shown)> {
    map.iter().filter(|(_, value)| !blank(value)).take(FIELDS_MAX).map(|(key, value)| (key.clone(), shown(key, value, depth))).collect()
}

fn card(map: &Map<String, Value>, depth: usize) -> (Option<String>, Vec<(String, Shown)>) {
    let named = ["title", "titulo", "name", "nome", "subject", "path", "id"].into_iter()
        .find_map(|key| map.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(|text| (key, text)));
    let rest = fields(map, depth).into_iter().filter(|(key, _)| named.is_none_or(|(name, _)| name != key)).collect();
    (named.map(|(_, text)| conversation::one_line(text, 140)), rest)
}

/// O JSON de um texto que é só JSON.
fn data_in(text: &str) -> Option<Value> {
    let text = text.trim();
    if !text.starts_with(['{', '[']) { return None; }
    serde_json::from_str::<Value>(text).ok().filter(|value| (value.is_object() || value.is_array()) && !blank(value))
}

/// Os dados do começo de um texto e o que vem escrito nas linhas depois deles. Com texto depois, só objeto ou lista de
/// objetos: "[1]" numa linha costuma ser nota de rodapé.
fn data_then_text(text: &str) -> Option<(Value, &str)> {
    if let Some(value) = data_in(text) { return Some((value, "")); }
    if !text.starts_with(['{', '[']) { return None; }
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    let value = stream.next()?.ok()?;
    let rest = &text[stream.byte_offset()..];
    let listed = value.is_object() || value.as_array().is_some_and(|list| list.iter().any(Value::is_object));
    (listed && !blank(&value) && rest.trim_start_matches([' ', '\r']).starts_with('\n') && !rest.trim_start().starts_with(['{', '[']))
        .then(|| (value, rest.trim()))
}

/// A resposta de um servidor MCP vem embrulhada em `[{"type":"text","text":…}]`.
fn unwrapped(value: &Value) -> Option<String> {
    let list = value.as_array()?;
    let texts: Option<Vec<&str>> = list.iter().map(|part| (part.get("type")?.as_str()? == "text").then(|| part.get("text")?.as_str()).flatten()).collect();
    texts.filter(|texts| !texts.is_empty()).map(|texts| texts.join("\n"))
}

pub(super) fn read(text: &str) -> Option<Readable> {
    let text = text.trim();
    let (lead, (value, tail)) = match data_then_text(text) {
        Some(found) => (String::new(), found),
        // Texto e, numa linha própria, os dados.
        None => {
            let at = text.match_indices('\n').map(|(at, _)| at + 1).find(|&at| text[at..].starts_with(['{', '[']))?;
            (clipped(&text[..at]), data_then_text(&text[at..])?)
        }
    };
    if let Some(inner) = unwrapped(&value) { return read(&inner); }
    let code = desktop_look::exit_code(&lead);
    let lead = if code.is_some() { lead.split_once('\n').map_or("", |(_, rest)| rest).trim().to_owned() } else { lead };
    let data = of_value(lead, value);
    Some(Readable { outcome: data.outcome.or(code.map(|code| code == 0)), tail: clipped(tail), ..data })
}

fn of_value(lead: String, mut value: Value) -> Readable {
    let outcome = value.as_object_mut().and_then(|map| {
        let key = ["ok", "success", "sucesso"].into_iter().find(|key| map.get(*key).is_some_and(Value::is_boolean))?;
        let ok = map.get(key)?.as_bool();
        map.retain(|name, _| name != key);
        ok
    });
    Readable { outcome, lead, body: if blank(&value) { Shown::Fields(Vec::new()) } else { shown("", &value, 0) }, tail: String::new() }
}

/// Os campos do pedido de uma chamada.
pub(super) fn of_input(input: &Map<String, Value>) -> Shown { Shown::Fields(fields(input, 1)) }

/// Título e endereço de cada resultado de uma pesquisa na web, que vêm numa lista no meio do texto.
pub(super) fn web_results(text: &str) -> Option<Readable> {
    let at = text.find("[{")?;
    let list = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>().next()?.ok()?;
    list.as_array()?.iter().any(|item| item.get("url").is_some()).then(|| Readable { outcome: None, lead: String::new(), body: shown("", &list, 0), tail: String::new() })
}

/// `read` e `web_results` guardados por chamada: o desenho não relê o texto a cada quadro.
pub(super) fn cached(call: &str, text: &str, web: bool) -> Option<Rc<Readable>> {
    type Kept = HashMap<(String, usize), Option<Rc<Readable>>>;
    thread_local! { static READ: RefCell<Kept> = RefCell::new(HashMap::new()); }
    let key = (call.to_owned(), text.len());
    if let Some(found) = READ.with(|kept| kept.borrow().get(&key).cloned()) { return found; }
    let made = if web { web_results(text) } else { read(text) }.map(Rc::new);
    READ.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= 128 { kept.clear(); }
        kept.insert(key, made.clone());
    });
    made
}

fn text_value(id: String, text: &str) -> AnyElement {
    let base = div().min_w_0().text_size(px(13.)).line_height(px(20.)).text_color(theme::text());
    if text.starts_with("https://") || text.starts_with("http://") {
        let url = SharedString::from(text.to_owned());
        return base.id(SharedString::from(id)).truncate().text_color(theme::accent_text()).cursor_pointer().hover(|el| el.underline())
            .on_click(move |event, window, cx| open_web_link(&url, event, window, cx)).child(text.to_owned()).into_any_element();
    }
    base.whitespace_normal().child(text.to_owned()).into_any_element()
}

fn flag(on: bool) -> Div {
    let (icon, color) = if on { (IconName::Check, theme::success()) } else { (IconName::Minus, theme::faint()) };
    div().h(px(20.)).flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(theme::text())
        .child(chrome::small_icon(icon, 13., color)).child(tr(if on { "data_yes" } else { "data_no" }))
}

fn fields_view(id: &str, fields: &[(String, Shown)]) -> Div {
    div().w_full().flex().flex_col().gap(px(5.)).children(fields.iter().enumerate().map(|(n, (key, value))| {
        let (id, name) = (format!("{id}-{n}"), label(key));
        let name = div().w(px(LABEL_W)).flex_none().text_size(px(12.5)).line_height(px(20.)).text_color(theme::faint()).child(name);
        match value {
            Shown::Flag(_) | Shown::Text(_) => div().w_full().flex().items_start().gap(px(12.)).child(name)
                .child(div().flex_1().min_w_0().child(value_view(&id, value))),
            nested => div().w_full().flex().flex_col().gap(px(4.)).child(name.w_full())
                .child(div().pl(px(12.)).border_l_1().border_color(theme::border()).child(value_view(&id, nested))),
        }
    }))
}

pub(super) fn value_view(id: &str, value: &Shown) -> AnyElement {
    match value {
        Shown::Flag(on) => flag(*on).into_any_element(),
        Shown::Text(text) => text_value(id.to_owned(), text),
        Shown::Fields(list) => fields_view(id, list).into_any_element(),
        Shown::Cards(cards, more) => div().w_full().flex().flex_col()
            .children(cards.iter().enumerate().map(|(n, (title, rest))| div().w_full().py(px(7.)).flex().flex_col().gap(px(4.))
                .when(n > 0, |el| el.border_t_1().border_color(theme::border()))
                .when_some(title.clone(), |el, title| el.child(div().min_w_0().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text()).child(title)))
                .when(!rest.is_empty(), |el| el.child(fields_view(&format!("{id}-{n}"), rest)))))
            .when(*more > 0, |el| el.child(div().pt(px(6.)).text_size(px(12.)).text_color(theme::faint()).child(rows::counted("data_more", *more))))
            .into_any_element(),
    }
}

pub(super) fn view(id: &str, data: &Readable) -> Div {
    let empty = matches!(&data.body, Shown::Fields(list) if list.is_empty());
    div().w_full().flex().flex_col().gap(px(8.))
        .when_some(data.outcome, |el, ok| {
            let (icon, color, text) = if ok { (IconName::CircleCheck, theme::success(), "data_worked") } else { (IconName::CircleX, theme::danger(), "data_failed") };
            el.child(div().flex().items_center().gap(px(7.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
                .child(chrome::small_icon(icon, 15., color)).child(tr(text)))
        })
        .when(!data.lead.is_empty(), |el| el.child(div().text_size(px(13.)).line_height(px(20.)).text_color(theme::muted()).child(data.lead.clone())))
        .when(!empty, |el| el.child(value_view(id, &data.body)))
        .when(!data.tail.is_empty(), |el| el.child(div().text_size(px(13.)).line_height(px(20.)).text_color(theme::muted()).child(data.tail.clone())))
}

#[cfg(test)]
mod tests {
    use super::{LABELS, Shown, label, read, web_results, words};

    fn body(text: &str) -> Vec<(String, Shown)> {
        match read(text).expect("dado legível").body { Shown::Fields(list) => list, other => panic!("esperava campos: {other:?}") }
    }

    #[test]
    fn a_result_says_whether_it_worked_and_drops_what_is_empty() {
        let shown = read(r#"{"list":[],"live":false,"ok":true,"reason":null,"session":"hangar-2"}"#).unwrap();
        assert_eq!(shown.outcome, Some(true));
        assert_eq!(shown.body, Shown::Fields(vec![("live".into(), Shown::Flag(false)), ("session".into(), Shown::Text("hangar-2".into()))]));
    }

    #[test]
    fn data_inside_a_text_or_an_mcp_wrapper_is_read_too() {
        let wrapped = r#"[{"type":"text","text":"{\"name\":\"painel\"}"}]"#;
        assert_eq!(body(wrapped), vec![("name".into(), Shown::Text("painel".into()))]);
        assert_eq!(body(r#"{"detail":"{\"name\":\"painel\"}"}"#),
            vec![("detail".into(), Shown::Fields(vec![("name".into(), Shown::Text("painel".into()))]))]);
        let lead = read("Pronto.\n{\"name\":\"painel\"}").unwrap();
        assert_eq!(lead.lead, "Pronto.");
        let failed = read("Exit code 1\n{\"total\":4}").unwrap();
        assert_eq!((failed.outcome, failed.lead.as_str()), (Some(false), ""));
        let followed = read("{\"ok\":false,\"total\":4}\nexit=1").unwrap();
        assert_eq!((followed.outcome, followed.tail.as_str()), (Some(false), "exit=1"));
    }

    #[test]
    fn plain_text_and_code_are_not_data() {
        for text in ["", "Tudo certo", "{ let a = 1; }", "42", "[]", "Linha\n[aviso] nada", "[1]\nNota de rodapé", "{\"a\":1} solto"] { assert!(read(text).is_none(), "{text}"); }
    }

    #[test]
    fn a_long_list_becomes_named_cards_and_says_how_many_are_left() {
        let list: Vec<_> = (0..11).map(|n| serde_json::json!({"name": format!("s{n}"), "state": "idle"})).collect();
        let Shown::Cards(cards, more) = read(&serde_json::to_string(&list).unwrap()).unwrap().body else { panic!("esperava cartões") };
        assert_eq!((cards.len(), more), (8, 3));
        assert_eq!(cards[0], (Some("s0".into()), vec![("state".into(), Shown::Text("idle".into()))]));
    }

    #[test]
    fn a_web_search_lists_the_pages_found() {
        let found = web_results("Web search results\n\nLinks: [{\"title\":\"Guia\",\"url\":\"https://example.org\"}]\n\nResumo").unwrap();
        assert_eq!(found.body, Shown::Cards(vec![(Some("Guia".into()), vec![("url".into(), Shown::Text("https://example.org".into()))])], 0));
    }

    #[test]
    fn names_become_words_and_every_known_label_is_translated() {
        assert_eq!((words("browser_open"), words("nextStep"), words("child-status")), ("browser open".into(), "next step".into(), "child status".into()));
        for english in [false, true] {
            crate::i18n::english_in_this_thread(english);
            for (key, _) in LABELS { assert!(!label(key).starts_with("data_"), "{key}"); }
        }
        crate::i18n::english_in_this_thread(false);
    }
}
