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
    /// Endereços, um por linha: juntos numa linha só, o clique abriria um link quebrado. O número é o que ficou de fora.
    Links(Vec<String>, usize),
    /// Quantos campos ficaram de fora, no fim deles.
    More(usize),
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
    // Endereço cortado abriria outra página; quem o desenha já o encurta na linha.
    if is_link(text.trim()) { return text.trim().to_owned(); }
    let (shown, cut) = conversation::clip(text.trim(), TEXT_MAX);
    if cut { format!("{}…", shown.trim_end()) } else { shown.to_owned() }
}

/// Data em segundos ou milissegundos só quando a chave diz que é data: um total grande não vira dia.
fn moment(key: &str, value: &Value) -> Option<String> {
    match value {
        Value::Number(n) if key.ends_with("_at") || matches!(key, "ts" | "timestamp" | "date") => {
            let n = n.as_f64()?;
            let secs = if n >= 1e11 { n / 1000. } else { n };
            (secs >= 1e9).then(|| super::git::date(secs as i64)).filter(|date| !date.is_empty())
        }
        Value::String(s) if s.len() >= 19 && s.as_bytes().get(10) == Some(&b'T') =>
            chrono::DateTime::parse_from_rfc3339(s).ok().map(|at| super::git::date(at.timestamp())),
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
        Value::Array(list) if list.iter().filter_map(Value::as_str).any(is_link) => {
            let kept: Vec<&Value> = list.iter().filter(|v| !blank(v)).collect();
            Shown::Links(kept.iter().take(FIELDS_MAX).map(|link| clipped(&leaves(link))).collect(), kept.len().saturating_sub(FIELDS_MAX))
        }
        other => Shown::Text(clipped(&leaves(other))),
    }
}

/// Um endereço e nada mais: uma frase que começa por um não é link.
fn is_link(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://")) && !text.contains(char::is_whitespace)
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
    let filled: Vec<(&String, &Value)> = map.iter().filter(|(_, value)| !blank(value)).collect();
    let left = filled.len().saturating_sub(FIELDS_MAX);
    filled.into_iter().take(FIELDS_MAX).map(|(key, value)| (key.clone(), shown(key, value, depth)))
        .chain((left > 0).then(|| (String::new(), Shown::More(left)))).collect()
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
    let code = desktop_look::exit_code(&lead);
    let lead = if code.is_some() { lead.split_once('\n').map_or("", |(_, rest)| rest).trim().to_owned() } else { lead };
    let data = match unwrapped(&value) { Some(inner) => read(&inner)?, None => of_value(String::new(), value) };
    let joined = |parts: [&str; 2]| parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
    let (lead, tail) = (joined([&lead, &data.lead]), joined([&data.tail, &clipped(tail)]));
    // O comando que saiu com erro falhou, diga o que disser o `ok` que ele escreveu.
    let outcome = if code.is_some_and(|code| code != 0) { Some(false) } else { data.outcome.or(code.map(|_| true)) };
    Some(Readable { outcome, lead, tail, ..data })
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

/// Título e endereço de cada resultado de uma pesquisa na web, que vêm numa lista no meio do texto, e o resumo depois dela.
pub(super) fn web_results(text: &str) -> Option<Readable> {
    let at = text.find("[{")?;
    let mut stream = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
    let list = stream.next()?.ok()?;
    // Outra lista de páginas e o lembrete ao agente não são o resumo.
    let rest = &text[at + stream.byte_offset()..];
    let rest = ["\nLinks: [", "\nREMINDER"].iter().filter_map(|mark| rest.find(mark)).min().map_or(rest, |end| &rest[..end]);
    list.as_array()?.iter().any(|item| item.get("url").is_some())
        .then(|| Readable { outcome: None, lead: String::new(), body: shown("", &list, 0), tail: clipped(rest) })
}

/// O id da chamada se repete entre conversas do Antigravity. Só as pontas do texto entram: isto roda a cada quadro.
fn fingerprint(text: &str, web: bool, failed: bool) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    const ENDS: usize = 4_096;
    let bytes = text.as_bytes();
    let mut hasher = DefaultHasher::new();
    (bytes.len(), &bytes[..bytes.len().min(ENDS)], &bytes[bytes.len().saturating_sub(ENDS)..], web, failed).hash(&mut hasher);
    hasher.finish()
}

/// `read` e `web_results` guardados por chamada: o desenho não relê o texto a cada quadro. A chamada que falhou nunca
/// aparece como certa.
pub(super) fn cached(call: &str, text: &str, web: bool, failed: bool) -> Option<Rc<Readable>> {
    type Kept = HashMap<(String, u64), Option<Rc<Readable>>>;
    thread_local! { static READ: RefCell<Kept> = RefCell::new(HashMap::new()); }
    let key = (call.to_owned(), fingerprint(text, web, failed));
    if let Some(found) = READ.with(|kept| kept.borrow().get(&key).cloned()) { return found; }
    let made = if web { web_results(text) } else { read(text) }
        .map(|data| Rc::new(if failed { Readable { outcome: Some(false), ..data } } else { data }));
    READ.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= 128 { kept.clear(); }
        kept.insert(key, made.clone());
    });
    made
}

fn text_value(id: String, text: &str) -> AnyElement {
    let base = div().min_w_0().text_size(px(13.)).line_height(px(20.)).text_color(theme::text());
    if is_link(text) {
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

fn left_out(count: usize) -> Div { div().text_size(px(12.)).text_color(theme::faint()).child(rows::counted("data_more", count)) }

fn fields_view(id: &str, fields: &[(String, Shown)]) -> Div {
    div().w_full().flex().flex_col().gap(px(5.)).children(fields.iter().enumerate().map(|(n, (key, value))| {
        let (id, name) = (format!("{id}-{n}"), label(key));
        let name = div().w(px(LABEL_W)).flex_none().text_size(px(12.5)).line_height(px(20.)).text_color(theme::faint()).child(name);
        match value {
            Shown::More(count) => left_out(*count),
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
        Shown::More(count) => left_out(*count).into_any_element(),
        Shown::Links(links, more) => div().w_full().flex().flex_col()
            .children(links.iter().enumerate().map(|(n, link)| text_value(format!("{id}-{n}"), link)))
            .when(*more > 0, |el| el.child(left_out(*more))).into_any_element(),
        Shown::Cards(cards, more) => div().w_full().flex().flex_col()
            .children(cards.iter().enumerate().map(|(n, (title, rest))| div().w_full().py(px(7.)).flex().flex_col().gap(px(4.))
                .when(n > 0, |el| el.border_t_1().border_color(theme::border()))
                .when_some(title.clone(), |el, title| el.child(div().min_w_0().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text()).child(title)))
                .when(!rest.is_empty(), |el| el.child(fields_view(&format!("{id}-{n}"), rest)))))
            .when(*more > 0, |el| el.child(left_out(*more).pt(px(6.))))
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
    use super::{LABELS, Shown, cached, is_link, label, read, web_results, words};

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
    fn a_command_that_failed_never_shows_as_worked() {
        assert_eq!(read("Exit code 1\n{\"ok\":true,\"total\":4}").unwrap().outcome, Some(false));
        assert_eq!(read("Exit code 0\n{\"ok\":false,\"total\":4}").unwrap().outcome, Some(false));
        assert_eq!(cached("falhou", r#"{"ok":true,"total":4}"#, false, true).unwrap().outcome, Some(false));
    }

    #[test]
    fn each_address_of_a_list_is_its_own_link_and_a_sentence_is_not_one() {
        assert_eq!(body(r#"{"urls":["https://a.test","https://b.test"]}"#),
            vec![("urls".into(), Shown::Links(vec!["https://a.test".into(), "https://b.test".into()], 0))]);
        assert!(is_link("https://a.test/x") && !is_link("https://a.test fica fora do ar"));
    }

    #[test]
    fn a_long_address_keeps_all_of_it() {
        let url = format!("https://a.test/?q={}", "x".repeat(2_000));
        assert_eq!(body(&serde_json::json!({"url": url}).to_string()), vec![("url".into(), Shown::Text(url))]);
    }

    #[test]
    fn text_around_an_mcp_wrapper_stays() {
        let shown = read("Exit code 1\nAviso\n[{\"type\":\"text\",\"text\":\"{\\\"total\\\":1}\"}]\nNota").unwrap();
        assert_eq!((shown.outcome, shown.lead.as_str(), shown.tail.as_str()), (Some(false), "Aviso", "Nota"));
    }

    #[test]
    fn the_same_call_id_with_another_result_is_read_again() {
        let total = |n: u8| cached("agy:1:0", &format!("{{\"total\":{n}}}"), false, false).unwrap().body.clone();
        assert_ne!(total(1), total(2));
    }

    #[test]
    fn fields_past_the_limit_are_counted() {
        let map: serde_json::Map<_, _> = (0..30).map(|n| (format!("campo{n}"), serde_json::json!(n))).collect();
        let list = body(&serde_json::Value::Object(map).to_string());
        assert_eq!((list.len(), list.last()), (25, Some(&(String::new(), Shown::More(6)))));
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
        assert_eq!(found.tail, "Resumo");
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
