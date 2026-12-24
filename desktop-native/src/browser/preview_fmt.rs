//! Lógica pura do hangar-preview no app nativo. A árvore do `snapshot` sai mais enxuta que a do Electron
//! (`shell/preview_fmt.cjs`), mas cada linha acionável mantém `- papel "nome" [ref=@eN]` no começo: o Jev lê assim.
use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{Value, json};

use crate::conversation::one_line;

/// Papéis que só estruturam o desenho: não viram linha.
const MUTE: [&str; 5] = ["none", "generic", "presentation", "InlineTextBox", "LineBreak"];
/// Estrutura de tabela que só tem sentido com nome; sem ele, os filhos sobem um nível.
const STRUCTURE: [&str; 5] = ["row", "cell", "gridcell", "rowgroup", "paragraph"];
/// Só o que o agente pode acionar ganha ref, para o número não virar ruído.
const ACTIONABLE: [&str; 15] = ["button", "link", "textbox", "searchbox", "checkbox", "radio", "combobox", "listbox",
    "option", "menuitem", "tab", "switch", "slider", "spinbutton", "treeitem"];
pub const LAYOUT_MAX: u32 = 8192;
/// Árvore maior que isto é cortada com aviso: uma página longa não pode encher o contexto do agente.
pub const SNAPSHOT_MAX: usize = 24_000;

pub struct Compact {
    pub lines: Vec<String>,
    pub refs: HashMap<String, i64>,
}

/// O que a linha não mostra mas o agente precisa saber antes de agir.
fn states(node: &Value, role: &str, name: &str) -> String {
    let mut out = String::new();
    let mut flags: HashMap<&str, &Value> = HashMap::new();
    for p in node["properties"].as_array().into_iter().flatten() {
        if let Some(n) = p["name"].as_str() { flags.insert(n, &p["value"]["value"]); }
    }
    let on = |k: &str| flags.get(k).is_some_and(|v| **v == Value::Bool(true));
    match flags.get("checked").and_then(|v| v.as_str().map(str::to_owned).or_else(|| v.as_bool().map(|b| b.to_string()))).as_deref() {
        Some("true") => out += " [checked]",
        Some("mixed") => out += " [mixed]",
        Some(_) if matches!(role, "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio") => out += " [unchecked]",
        _ => {}
    }
    if on("pressed") { out += " [pressed]"; }
    if on("selected") { out += " [selected]"; }
    if let Some(v) = flags.get("expanded").and_then(|v| v.as_bool()) { out += if v { " [expanded]" } else { " [collapsed]" }; }
    if on("disabled") { out += " [disabled]"; }
    if on("focused") { out += " [focused]"; }
    if on("required") { out += " [required]"; }
    if flags.get("invalid").and_then(|v| v.as_str()).is_some_and(|v| v != "false") { out += " [invalid]"; }
    match &node["value"]["value"] {
        // Campo de senha: o Chromium põe um `•` por caractere, e nem o tamanho da senha sai.
        Value::String(value) if !value.is_empty() && value != name && !value.chars().all(|c| c == '•') => {
            let short: String = value.chars().take(80).collect();
            out += &format!(" value=\"{short}{}\"", if short.len() < value.len() { "…" } else { "" });
        }
        Value::Number(n) => out += &format!(" value={n}"),
        _ => {}
    }
    out
}

fn property<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node["properties"].as_array()?.iter().find(|p| p["name"] == name).map(|p| &p["value"]["value"])
}

/// Papel com que o nó sai no snapshot. Editor rico (`contenteditable` sem papel, como o Tiptap) é um campo para o
/// agente: vira `textbox` com ref.
fn line_role(node: &Value) -> &str {
    let role = node["role"]["value"].as_str().unwrap_or("");
    let editor = !ACTIONABLE.contains(&role) && property(node, "editable").is_some()
        && property(node, "focusable") == Some(&Value::Bool(true));
    if editor { "textbox" } else { role }
}

/// O nó vira linha própria no snapshot, fora o texto repetido do pai, que depende de quem o contém.
fn own_line(node: &Value, role: &str, trimmed: &str) -> bool {
    !node["ignored"].as_bool().unwrap_or(false) && !role.is_empty() && !MUTE.contains(&role)
        // Tabela de layout é desenho; o nome dela repete o texto dos filhos.
        && !role.starts_with("Layout")
        && !(trimmed.is_empty() && STRUCTURE.contains(&role))
}

/// Papel e nome com que o snapshot mostra o nó do elemento `backend`, para o agente reencontrá-lo pela mesma linha.
/// Vazios quando o elemento não vira linha (um `div` sem papel, por exemplo).
pub fn snapshot_identity(nodes: &[Value], backend: i64) -> (String, String) {
    let Some(node) = nodes.iter().find(|n| n["backendDOMNodeId"].as_i64() == Some(backend)) else { return Default::default() };
    let (role, name) = (line_role(node), node["name"]["value"].as_str().unwrap_or(""));
    if !own_line(node, role, name.trim()) || role == "StaticText" { return Default::default(); }
    (role.to_owned(), name.to_owned())
}

/// `refs_only`: só as linhas acionáveis, sem a estrutura em volta.
pub fn compact_ax(nodes: &[Value], refs_only: bool) -> Compact {
    let by_id: HashMap<&str, &Value> = nodes.iter().filter_map(|n| Some((n["nodeId"].as_str()?, n))).collect();
    let mut out = Compact { lines: Vec::new(), refs: HashMap::new() };
    let mut seq = 0;
    // Pilha em vez de recursão: DOM muito fundo não estoura a pilha da thread da interface. Cada entrada leva o nome
    // da linha acima, para o texto que só repete o nome dela não virar outra linha.
    let mut stack: Vec<(&str, usize, &str)> = nodes.first().and_then(|n| n["nodeId"].as_str()).map(|id| vec![(id, 0, "")]).unwrap_or_default();
    while let Some((id, level, parent)) = stack.pop() {
        let Some(node) = by_id.get(id) else { continue };
        let role = line_role(node);
        let name = node["name"]["value"].as_str().unwrap_or("");
        let trimmed = name.trim();
        let shown = own_line(node, role, trimmed)
            // Texto que já está no nome de quem o contém (botão cujo nome junta os textos dele), ou só pontuação
            // (" | "), não diz nada novo.
            && !(role == "StaticText" && (parent.contains(trimmed) || !trimmed.chars().any(char::is_alphanumeric)));
        let (mut child_level, mut child_parent) = (level, parent);
        if shown {
            let actionable = ACTIONABLE.contains(&role) && node["backendDOMNodeId"].as_i64().is_some();
            let mut line = format!("{}- {role}", if refs_only { String::new() } else { "  ".repeat(level) });
            if !name.is_empty() { line += &format!(" \"{name}\""); }
            if actionable && let Some(backend) = node["backendDOMNodeId"].as_i64() {
                seq += 1;
                let r = format!("@e{seq}");
                line += &format!(" [ref={r}]");
                out.refs.insert(r, backend);
            }
            line += &states(node, role, name);
            if actionable || !refs_only { out.lines.push(line); }
            child_level = level + 1;
            child_parent = name;
        }
        for child in node["childIds"].as_array().into_iter().flatten().rev() {
            if let Some(child) = child.as_str() { stack.push((child, child_level, child_parent)); }
        }
    }
    out
}

/// Avisos e títulos que aparecem ou mudam depois de uma ação: entram na diferença sem ref, porque não se aciona.
const NOTICES: [&str; 5] = ["dialog", "alertdialog", "alert", "status", "heading"];
/// Tetos da diferença: por sinal e papel, e no total. O resto vira contagem.
const DIFF_ROLE_MAX: usize = 8;
const DIFF_MAX: usize = 30;

/// Um item da página como a diferença o compara: o que se aciona, mais os avisos e títulos.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: i64,
    pub role: String,
    pub name: String,
    /// Os marcadores e o valor como a linha os mostra, sem `[focused]`: clicar sempre muda o foco.
    pub state: String,
    /// Valor inteiro, só para comparar: a linha mostra um trecho, e a senha nem o tamanho.
    value: String,
    pub focused: bool,
}

impl Item {
    pub fn actionable(&self) -> bool { ACTIONABLE.contains(&self.role.as_str()) }
    /// O que a linha diz do item, com o valor inteiro: iguais nisso são o mesmo item para quem lê.
    fn face(&self) -> [&str; 4] { [&self.role, &self.name, &self.state, &self.value] }
}

/// Os nós a partir de `root`, na ordem da página.
fn walk<'a>(by_id: &'a HashMap<&'a str, &'a Value>, root: &'a str) -> impl Iterator<Item = &'a Value> {
    let mut stack = vec![root];
    std::iter::from_fn(move || loop {
        let Some(node) = by_id.get(stack.pop()?) else { continue };
        stack.extend(node["childIds"].as_array().into_iter().flatten().rev().filter_map(Value::as_str));
        return Some(*node);
    })
}

/// Os itens da árvore, na ordem da página.
pub fn items(nodes: &[Value]) -> Vec<Item> {
    let by_id: HashMap<&str, &Value> = nodes.iter().filter_map(|n| Some((n["nodeId"].as_str()?, n))).collect();
    let inner = |id: &str| {
        let mut out = String::new();
        for node in walk(&by_id, id).filter(|n| n["role"]["value"] == "StaticText") {
            out += node["name"]["value"].as_str().unwrap_or("");
            out.push(' ');
            if out.len() > 400 { break; }
        }
        out
    };
    let mut out = Vec::new();
    for node in nodes.first().and_then(|n| n["nodeId"].as_str()).into_iter().flat_map(|root| walk(&by_id, root)) {
        let role = line_role(node);
        let notice = NOTICES.contains(&role);
        if node["ignored"].as_bool().unwrap_or(false) || !(notice || ACTIONABLE.contains(&role)) { continue; }
        let Some(backend) = node["backendDOMNodeId"].as_i64() else { continue };
        let name = node["name"]["value"].as_str().unwrap_or("");
        // A mensagem fica dentro do aviso, e o nome dele pode ser só o rótulo da região ("Notificações").
        let message = if matches!(role, "alert" | "status") || (notice && name.trim().is_empty()) { one_line(&inner(node["nodeId"].as_str().unwrap_or("")), 400) } else { String::new() };
        let shown = match name.trim() {
            "" => one_line(&message, 200),
            name if message.is_empty() || name.contains(&message) => one_line(name, 200),
            name => one_line(&format!("{name}: {message}"), 200),
        };
        if notice && shown.is_empty() { continue; }
        let value = if notice { message } else { match &node["value"]["value"] { Value::String(v) => v.clone(), Value::Null => String::new(), v => v.to_string() } };
        let mut state = states(node, role, name).replace(" [focused]", "");
        if !value.is_empty() && value.chars().all(|c| c == '•') { state += " [preenchido]"; }
        out.push(Item { id: backend, role: role.to_owned(), name: shown, state, value, focused: property(node, "focused") == Some(&Value::Bool(true)) });
    }
    out
}

/// O que uma ação fez com os itens da página.
#[derive(Debug, Default)]
pub struct Changes {
    pub added: Vec<Item>,
    /// O item agora e como era.
    pub changed: Vec<(Item, Item)>,
    pub removed: Vec<Item>,
    /// Nó novo no lugar de um igual (a página redesenhou): o item agora, o id do antigo e se o par é o único possível.
    /// Com mais de um, dizer "era @eN" poderia trocar uma linha de tabela por outra.
    pub redrawn: Vec<(Item, i64, bool)>,
}

pub fn changes(before: &[Item], after: &[Item]) -> Changes {
    let old: HashMap<i64, &Item> = before.iter().map(|i| (i.id, i)).collect();
    let now: HashSet<i64> = after.iter().map(|i| i.id).collect();
    let mut gone: HashMap<[&str; 4], VecDeque<i64>> = HashMap::new();
    for item in before.iter().filter(|i| !now.contains(&i.id)) { gone.entry(item.face()).or_default().push_back(item.id); }
    let mut fresh: HashMap<[&str; 4], usize> = HashMap::new();
    for item in after.iter().filter(|i| !old.contains_key(&i.id)) { *fresh.entry(item.face()).or_default() += 1; }
    let single: HashSet<[&str; 4]> = gone.iter().filter(|(face, ids)| ids.len() == 1 && fresh.get(*face) == Some(&1)).map(|(face, _)| *face).collect();
    let mut out = Changes::default();
    let mut paired = HashSet::new();
    for item in after {
        match old.get(&item.id) {
            Some(was) if was.face() == item.face() => {}
            Some(was) => out.changed.push((item.clone(), (*was).clone())),
            None => match gone.get_mut(&item.face()).and_then(VecDeque::pop_front) {
                Some(was) => {
                    paired.insert(was);
                    out.redrawn.push((item.clone(), was, single.contains(&item.face())));
                }
                None => out.added.push(item.clone()),
            },
        }
    }
    out.removed = before.iter().filter(|i| !now.contains(&i.id) && !paired.contains(&i.id)).cloned().collect();
    out
}

/// `papel "nome" [ref=@eN] estados`, como no snapshot.
pub fn item_line(item: &Item, r: Option<&str>) -> String {
    let mut line = item.role.clone();
    if !item.name.is_empty() { line += &format!(" \"{}\"", one_line(&item.name, 80)); }
    if let Some(r) = r { line += &format!(" [ref={r}]"); }
    line + &item.state
}

/// Como o item era, só no que mudou.
fn before_text(item: &Item, was: &Item) -> String {
    let mut out = Vec::new();
    if was.name != item.name { out.push(if was.name.is_empty() { "sem nome".to_owned() } else { format!("\"{}\"", one_line(&was.name, 80)) }); }
    if was.state != item.state { out.push(if was.state.is_empty() { "vazio".to_owned() } else { was.state.trim().to_owned() }); }
    if out.is_empty() { "outro valor".into() } else { out.join(" ") }
}

/// As linhas até os tetos, com quantas ficaram de fora por papel.
struct Shown { lines: Vec<String>, taken: HashMap<(char, String), usize>, left_out: Vec<(String, usize)> }

impl Shown {
    fn new() -> Self { Self { lines: Vec::new(), taken: HashMap::new(), left_out: Vec::new() } }
    /// `line` só é chamada para a linha mostrada: é ela que dá ref ao item.
    fn push(&mut self, sign: char, item: &Item, line: impl FnOnce() -> String) {
        let taken = self.taken.entry((sign, item.role.clone())).or_default();
        if *taken < DIFF_ROLE_MAX && self.lines.len() < DIFF_MAX {
            *taken += 1;
            return self.lines.push(format!("{sign} {}", line()));
        }
        let key = format!("{sign}{}", item.role);
        match self.left_out.iter_mut().find(|(k, _)| *k == key) { Some((_, n)) => *n += 1, None => self.left_out.push((key, 1)) }
    }
    fn end(mut self) -> Vec<String> {
        if !self.left_out.is_empty() {
            let rest = self.left_out.iter().map(|(k, n)| format!("{k} ×{n}")).collect::<Vec<_>>().join(", ");
            self.lines.push(format!("… e mais: {rest} (veja com snapshot)"));
        }
        self.lines
    }
}

/// Avisos primeiro: com a diferença cortada, o erro que apareceu não pode ficar de fora.
fn urgent(item: &Item) -> bool { item.role != "heading" && NOTICES.contains(&item.role.as_str()) }

/// As linhas da diferença. `fresh` dá a ref do item (criando, se ele não tem); `known` diz a que o agente já conhece.
pub fn change_lines(c: &Changes, mut fresh: impl FnMut(&Item) -> Option<String>, known: impl Fn(i64) -> Option<String>) -> Vec<String> {
    let mut shown = Shown::new();
    for pass in [true, false] {
        for item in c.added.iter().filter(|i| urgent(i) == pass) { shown.push('+', item, || item_line(item, fresh(item).as_deref())); }
        for (item, old) in c.changed.iter().filter(|(i, _)| urgent(i) == pass) {
            shown.push('~', item, || format!("{} (antes: {})", item_line(item, fresh(item).as_deref()), before_text(item, old)));
        }
    }
    for item in &c.removed {
        shown.push('-', item, || match known(item.id) { Some(r) => format!("{} (era {r})", item_line(item, None)), None => item_line(item, None) });
    }
    let mut lines = shown.end();
    // Só o que o agente conhecia por ref: o resto igual não é mudança para ele.
    let mut lost = 0;
    let mut moved = Vec::new();
    for (item, old, only) in &c.redrawn {
        match known(*old) { Some(r) if *only => moved.push((item, r)), Some(_) => lost += 1, None => {} }
    }
    for (item, r) in moved.iter().take(DIFF_ROLE_MAX) { lines.push(format!("= {} (redesenhado, era {r})", item_line(item, fresh(item).as_deref()))); }
    let rest = lost + moved.len().saturating_sub(DIFF_ROLE_MAX);
    if rest > 0 { lines.push(format!("= mais {rest} itens iguais redesenhados: as refs antigas deles não valem, rode snapshot")); }
    lines
}

/// Papéis dos campos de um formulário. Os quatro últimos são os `<input>` de cor e de data, que o Chromium nomeia assim.
const FIELDS: [&str; 13] = ["textbox", "searchbox", "checkbox", "radio", "combobox", "listbox", "switch", "slider", "spinbutton",
    "ColorWell", "Date", "DateTime", "InputTime"];

/// Os possíveis campos da árvore, na ordem da página: id, papel e nome. `files`: a página tem campo de arquivo, que na
/// árvore é um botão; os outros botões caem na conferência do elemento.
pub fn field_nodes(nodes: &[Value], files: bool) -> Vec<(i64, String, String)> {
    let by_id: HashMap<&str, &Value> = nodes.iter().filter_map(|n| Some((n["nodeId"].as_str()?, n))).collect();
    let mut out = Vec::new();
    for node in nodes.first().and_then(|n| n["nodeId"].as_str()).into_iter().flat_map(|root| walk(&by_id, root)) {
        let role = line_role(node);
        if node["ignored"].as_bool().unwrap_or(false) || !(FIELDS.contains(&role) || (files && role == "button")) { continue; }
        if let Some(backend) = node["backendDOMNodeId"].as_i64() {
            out.push((backend, role.to_owned(), one_line(node["name"]["value"].as_str().unwrap_or(""), 120)));
        }
    }
    out
}

/// Uma linha do `form`. `info` é o que o elemento disse de si; com `secret`, só se tem valor.
pub fn field_line(role: &str, name: &str, r: &str, info: &Value, secret: bool) -> String {
    let text = |k: &str| info[k].as_str().filter(|t| !t.is_empty());
    let secret = secret || info["secret"] == true;
    let mut line = format!("- {role} \"{name}\" [ref={r}]");
    if let Some(t) = text("type") { line += &format!(" type={t}"); }
    for flag in ["required", "disabled", "readonly"] { if info[flag] == true { line += &format!(" [{flag}]"); } }
    match text("invalid") {
        // A mensagem pode repetir o que foi digitado.
        Some(why) if !secret && why != "true" => line += &format!(" [invalid: {why}]"),
        Some(_) => line += " [invalid]",
        None => {}
    }
    match info["checked"].as_bool() { Some(true) => line += " [checked]", Some(false) => line += " [unchecked]", None => {} }
    if secret { line += if info["filled"] == true { " [preenchido]" } else { " [vazio]" }; }
    else if let Some(v) = info["value"].as_str() { line += &format!(" value={}", Value::from(v)); }
    if let Some(g) = text("group") { line += &format!(" grupo={}", Value::from(g)); }
    if let Some(options) = info["options"].as_array().filter(|o| !secret && !o.is_empty()) {
        line += &format!(" opcoes={}", Value::from(options.clone()));
        if let Some(more) = info["more"].as_u64().filter(|n| *n > 0) { line += &format!(" (+{more})"); }
    }
    line
}

/// Um campo do `query --fields`: `nome=seletor@atributo`. Seletor vazio é a própria linha; sem atributo, o texto.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct QueryField { pub name: String, pub selector: String, pub attribute: String }

/// Onde `mark` aparece fora de aspas, colchetes e parênteses: dentro deles é parte do seletor.
fn outside(text: &str, mark: char) -> Vec<usize> {
    let (mut depth, mut quote, mut found) = (0usize, None, Vec::new());
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) => if c == q { quote = None; },
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '[' || c == '(' => depth += 1,
            None if c == ']' || c == ')' => depth = depth.saturating_sub(1),
            None => if c == mark && depth == 0 { found.push(i); },
        }
    }
    found
}

/// `nome=h2,url=a@href`. Só `h2` vale como `h2=h2`.
pub fn query_fields(spec: &str) -> Result<Vec<QueryField>, String> {
    let mut start = 0;
    let parts: Vec<&str> = outside(spec, ',').into_iter().chain([spec.len()]).map(|end| { let part = &spec[start..end]; start = end + 1; part }).collect();
    let fields: Vec<QueryField> = parts.into_iter().map(str::trim).filter(|f| !f.is_empty()).map(|field| {
        // O `=` de `[data-x=1]` é do seletor, não do nome.
        let named = field.split_once('=').filter(|(n, _)| !n.trim().is_empty() && n.trim().chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ')));
        let (name, rest) = named.map_or((field, field), |(n, s)| (n.trim(), s.trim()));
        let (selector, attribute) = outside(rest, '@').last().map_or((rest, ""), |&i| (&rest[..i], &rest[i + 1..]));
        QueryField { name: name.to_owned(), selector: selector.trim().to_owned(), attribute: attribute.trim().to_owned() }
    }).collect();
    if fields.is_empty() { Err("erro: query --fields precisa de campos: --fields nome=h2,url=a@href".into()) } else { Ok(fields) }
}

pub const MASK: &str = "••••";

/// As formas do valor que o `mask` troca: literal, como string JSON (o `eval`), base64 (padrão e de URL, com e sem `=`)
/// e percent-encoded (tudo, `encodeURIComponent` e formulário), como o `mask` do `hangar-server` (`vault/exec.rs`).
/// Calculadas uma vez por senha; a mais longa primeiro, porque o base64 sem `=` é prefixo do com `=`.
pub fn mask_forms(value: &str) -> Vec<String> {
    use base64::{Engine as _, engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD}};
    if value.is_empty() { return Vec::new(); }
    let percent = |keep: &[u8]| value.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || keep.contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let json = serde_json::to_string(value).unwrap_or_default();
    // Só as aspas das pontas: a senha pode terminar em `"`, que no JSON vira `\"`.
    let inner = json.strip_prefix('"').and_then(|j| j.strip_suffix('"')).unwrap_or_default();
    let mut forms = vec![value.to_owned(), inner.to_owned(), percent(b""), percent(b"-_.!~*'()"),
        url::form_urlencoded::byte_serialize(value.as_bytes()).collect()];
    for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] { forms.push(engine.encode(value)); }
    forms.retain(|f| !f.is_empty());
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    forms
}

/// Cada forma de `mask_forms` trocada por `••••` em texto.
pub fn mask(text: &str, forms: &[String]) -> String {
    forms.iter().fold(text.to_owned(), |out, form| out.replace(form.as_str(), MASK))
}

/// Junta as linhas até `max` caracteres; o que passar vira um aviso com o caminho para ver o resto.
pub fn capped(lines: &[String], max: usize) -> String {
    capped_with(lines, max, "Use `snapshot --refs` (só acionáveis), `text` ou `snapshot --max <caracteres>`.")
}

/// `capped` com o caminho `hint` do leitor que cortou.
pub fn capped_with(lines: &[String], max: usize, hint: &str) -> String {
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if out.len() + line.len() + 1 > max {
            out += &format!("… cortado: mostrei {i} de {} linhas. {hint}", lines.len());
            return out;
        }
        out += line;
        out.push('\n');
    }
    out.pop();
    out
}

/// Tecla nomeada precisa de `code` e do código virtual para o Chromium reconhecer; Enter precisa do caractere,
/// senão o formulário não envia.
pub fn key_event(key: &str) -> Value {
    let named = |code: &str, vk: u32, text: Option<&str>| {
        let mut e = json!({"key": key, "code": code, "windowsVirtualKeyCode": vk});
        if let Some(t) = text { e["text"] = t.into(); e["unmodifiedText"] = t.into(); }
        e
    };
    match key {
        "Enter" => named("Enter", 13, Some("\r")),
        "Tab" => named("Tab", 9, None),
        "Escape" => named("Escape", 27, None),
        "Backspace" => named("Backspace", 8, None),
        "Delete" => named("Delete", 46, None),
        "ArrowUp" => named("ArrowUp", 38, None),
        "ArrowDown" => named("ArrowDown", 40, None),
        "ArrowLeft" => named("ArrowLeft", 37, None),
        "ArrowRight" => named("ArrowRight", 39, None),
        "Home" => named("Home", 36, None),
        "End" => named("End", 35, None),
        "PageUp" => named("PageUp", 33, None),
        "PageDown" => named("PageDown", 34, None),
        "Space" => json!({"key": " ", "code": "Space", "windowsVirtualKeyCode": 32, "text": " ", "unmodifiedText": " "}),
        _ if key.chars().count() == 1 => {
            let vk = key.to_uppercase().chars().next().map_or(0, |c| c as u32);
            json!({"key": key, "text": key, "unmodifiedText": key, "windowsVirtualKeyCode": vk})
        }
        // ponytail: tecla fora da tabela vai só com `key`, como no Electron.
        _ => json!({"key": key}),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout { Desktop, Mobile, Custom(u32, u32) }

impl Layout {
    pub fn label(&self) -> String {
        match self { Layout::Desktop => "desktop".into(), Layout::Mobile => "mobile".into(), Layout::Custom(w, h) => format!("{w}x{h}") }
    }
}

pub fn parse_layout(args: &[String]) -> Result<Layout, String> {
    let size = |v: &String| v.parse::<u32>().ok().filter(|n| (1..=LAYOUT_MAX).contains(n));
    match args {
        [m] if m == "mobile" => Ok(Layout::Mobile),
        [m] if m == "desktop" => Ok(Layout::Desktop),
        [w, h] if size(w).is_some() && size(h).is_some() => Ok(Layout::Custom(size(w).unwrap_or(1), size(h).unwrap_or(1))),
        _ => Err(format!("erro: layout precisa ser mobile, desktop ou dois inteiros entre 1 e {LAYOUT_MAX}: {} {}",
            args.first().map_or("", String::as_str), args.get(1).map_or("", String::as_str)).trim_end().to_owned()),
    }
}

pub fn sidecar_name(key: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in key.replace("::", "--").chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { out.push(c); gap = false; }
        else if !gap { out.push('-'); gap = true; }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, role: &str, name: &str, backend: Option<i64>, children: &[&str]) -> Value {
        json!({"nodeId": id, "role": {"value": role}, "name": {"value": name}, "backendDOMNodeId": backend, "childIds": children})
    }

    /// Medido no Chromium 149: o `getFullAXTree` dá `value` cru no campo de texto e um `•` por caractere no de senha.
    #[test]
    fn a_password_field_shows_no_value_not_even_its_length() {
        let mut user = node("2", "textbox", "Usuário", Some(5), &[]);
        user["value"] = json!({"type": "string", "value": "meuusuario"});
        let mut pass = node("3", "textbox", "Senha", Some(6), &[]);
        pass["value"] = json!({"type": "string", "value": "••••••••••••"});
        let out = compact_ax(&[node("1", "RootWebArea", "Login", None, &["2", "3"]), user, pass], false);
        assert_eq!(out.lines, vec!["- RootWebArea \"Login\"", "  - textbox \"Usuário\" [ref=@e1] value=\"meuusuario\"", "  - textbox \"Senha\" [ref=@e2]"]);
    }

    fn page(nodes: Vec<Value>) -> Vec<Item> {
        let ids: Vec<String> = nodes.iter().map(|n| n["nodeId"].as_str().unwrap().to_owned()).collect();
        let mut all = vec![node("1", "RootWebArea", "x", None, &ids.iter().map(String::as_str).collect::<Vec<_>>())];
        all.extend(nodes);
        items(&all)
    }
    fn field(id: &str, name: &str, backend: i64, value: &str) -> Value {
        let mut n = node(id, "textbox", name, Some(backend), &[]);
        if !value.is_empty() { n["value"] = json!({"type": "string", "value": value}); }
        n
    }
    /// As linhas da diferença; o agente conhece os nós de `known` por `@e<id>`, e ref nova sai como `@novo<id>`.
    fn diff(before: &[Item], after: &[Item], known: &[i64]) -> Vec<String> {
        change_lines(&changes(before, after), |i| i.actionable().then(|| format!("@novo{}", i.id)), |id| known.contains(&id).then(|| format!("@e{id}")))
    }

    #[test]
    fn a_change_says_what_appeared_changed_and_left() {
        let before = page(vec![field("2", "Nome", 5, "ana"), node("3", "button", "Salvar", Some(6), &[]), node("4", "paragraph", "texto", Some(7), &[])]);
        let after = page(vec![field("2", "Nome", 5, "bia"), node("5", "button", "Confirmar", Some(8), &[]), node("6", "alert", "Nome repetido", Some(9), &[]), node("4", "paragraph", "outro", Some(7), &[])]);
        assert_eq!(diff(&before, &after, &[5, 6]), [
            "+ alert \"Nome repetido\"", "+ button \"Confirmar\" [ref=@novo8]", "~ textbox \"Nome\" [ref=@novo5] value=\"bia\" (antes: value=\"ana\")", "- button \"Salvar\" (era @e6)"]);
        assert!(diff(&before, &before, &[5, 6]).is_empty());
    }

    /// Aviso sem nome acessível diz o texto que tem dentro; vazio, não aparece.
    #[test]
    fn an_unnamed_notice_shows_its_text() {
        let after = items(&[node("1", "RootWebArea", "x", None, &["2", "4"]), node("2", "alert", "", Some(5), &["3"]),
            node("3", "StaticText", "Senha errada", None, &[]), node("4", "status", "", Some(6), &[])]);
        assert_eq!(diff(&[], &after, &[]), ["+ alert \"Senha errada\""]);
        // Região com rótulo fixo: a mensagem que entra nela é a mudança.
        let region = |text: &[Value]| { let ids: Vec<&str> = text.iter().map(|n| n["nodeId"].as_str().unwrap()).collect();
            let mut nodes = vec![node("1", "RootWebArea", "x", None, &["2"]), node("2", "status", "Notificações", Some(5), &ids)];
            nodes.extend_from_slice(text); items(&nodes) };
        let lines = diff(&region(&[]), &region(&[node("3", "StaticText", "CPF inválido", None, &[])]), &[]);
        assert!(lines.len() == 1 && lines[0].starts_with("~ status \"Notificações: CPF inválido\""), "{lines:?}");
    }

    #[test]
    fn a_password_change_never_shows_value_nor_length() {
        let step = |before: &str, after: &str| diff(&page(vec![field("2", "Senha", 5, before)]), &page(vec![field("2", "Senha", 5, after)]), &[5]);
        assert_eq!(step("", "••••"), ["~ textbox \"Senha\" [ref=@novo5] [preenchido] (antes: vazio)"]);
        assert_eq!(step("••••", "••••••"), ["~ textbox \"Senha\" [ref=@novo5] [preenchido] (antes: outro valor)"]);
    }

    /// A página trocou os nós por iguais: a ref nova só é casada com a antiga quando o par é o único possível.
    #[test]
    fn redrawn_items_pair_only_when_there_is_a_single_match() {
        let button = |id: &str, name: &str, backend: i64| node(id, "button", name, Some(backend), &[]);
        let before = page(vec![button("2", "Salvar", 5), button("3", "Excluir", 6), button("4", "Excluir", 7)]);
        let after = page(vec![button("5", "Salvar", 15), button("6", "Excluir", 16), button("7", "Excluir", 17)]);
        let lines = diff(&before, &after, &[5, 6, 7]);
        assert_eq!(lines[0], "= button \"Salvar\" [ref=@novo15] (redesenhado, era @e5)");
        assert!(lines.len() == 2 && lines[1].contains("2 itens") && lines[1].contains("rode snapshot"), "{lines:?}");
        assert!(diff(&before, &after, &[]).is_empty(), "ref que o agente não conhece não é assunto dele");
    }

    #[test]
    fn a_long_change_is_capped_and_keeps_the_notice() {
        let mut nodes: Vec<Value> = (0..40).map(|i| node(&format!("l{i}"), "link", &format!("Item {i}"), Some(100 + i), &[])).collect();
        nodes.push(node("a", "alert", "Falhou", Some(9), &[]));
        let lines = diff(&[], &page(nodes), &[]);
        assert!(lines[0].starts_with("+ alert \"Falhou\""), "{lines:?}");
        assert_eq!(lines.len(), 1 + DIFF_ROLE_MAX + 1);
        assert!(lines.last().unwrap().contains(&format!("+link ×{}", 40 - DIFF_ROLE_MAX)), "{lines:?}");
    }

    #[test]
    fn a_form_line_says_type_state_and_options() {
        let email = json!({"type": "email", "required": true, "invalid": "Preencha este campo", "value": "a \"b\"", "group": "Contato"});
        assert_eq!(field_line("textbox", "E-mail", "@e1", &email, false),
            r#"- textbox "E-mail" [ref=@e1] type=email [required] [invalid: Preencha este campo] value="a \"b\"" grupo="Contato""#);
        let state = json!({"type": "select", "value": "SP", "options": ["SP", "RJ"], "more": 3});
        assert_eq!(field_line("combobox", "UF", "@e2", &state, false), r#"- combobox "UF" [ref=@e2] type=select value="SP" opcoes=["SP","RJ"] (+3)"#);
        assert_eq!(field_line("checkbox", "Aceito", "@e3", &json!({"type": "checkbox", "checked": false}), false), r#"- checkbox "Aceito" [ref=@e3] type=checkbox [unchecked]"#);
    }

    /// Campo secreto, pela página ou pelo cofre: nem o valor nem a mensagem de erro, que pode repeti-lo.
    #[test]
    fn a_secret_field_only_says_whether_it_is_filled() {
        let info = json!({"type": "password", "secret": true, "filled": true, "invalid": "s3nha é curta"});
        assert_eq!(field_line("textbox", "Senha", "@e1", &info, false), r#"- textbox "Senha" [ref=@e1] type=password [invalid] [preenchido]"#);
        let card = json!({"type": "select", "secret": true, "filled": true, "options": ["4111 1111"], "more": 0});
        assert_eq!(field_line("combobox", "Cartão", "@e3", &card, false), r#"- combobox "Cartão" [ref=@e3] type=select [preenchido]"#);
        let marked = json!({"type": "text", "filled": true, "value": "s3nha"});
        assert_eq!(field_line("textbox", "Token", "@e2", &marked, true), r#"- textbox "Token" [ref=@e2] type=text [preenchido]"#);
    }

    #[test]
    fn query_fields_read_name_selector_and_attribute() {
        let field = |name: &str, selector: &str, attribute: &str| QueryField { name: name.into(), selector: selector.into(), attribute: attribute.into() };
        assert_eq!(query_fields("nome=h2, url=a@href").unwrap(), [field("nome", "h2", ""), field("url", "a", "href")]);
        assert_eq!(query_fields("id=@data-id,[data-x=1]").unwrap(), [field("id", "", "data-id"), field("[data-x=1]", "[data-x=1]", "")]);
        assert_eq!(query_fields(r#"mail=a[href^="mailto:ana@x.com"]@href,t=:is(h2,h3)"#).unwrap(),
            [field("mail", r#"a[href^="mailto:ana@x.com"]"#, "href"), field("t", ":is(h2,h3)", "")]);
        assert!(query_fields(" , ").is_err());
    }

    #[test]
    fn the_secret_is_masked_in_every_encoding() {
        use base64::{Engine as _, engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}};
        let value = "s3nh@ Fo+/x?=é\"";
        let mask = |text: &str, value: &str| mask(text, &mask_forms(value));
        for form in [value.to_owned(), STANDARD.encode(value), URL_SAFE_NO_PAD.encode(value), "s3nh%40%20Fo%2B%2Fx%3F%3D%C3%A9%22".into(),
            url::form_urlencoded::byte_serialize(value.as_bytes()).collect()] {
            assert_eq!(mask(&format!("antes {form} depois"), value), format!("antes {MASK} depois"), "forma {form}");
        }
        assert_eq!(mask(&format!("ok: {}", serde_json::to_string(value).unwrap()), value), format!("ok: \"{MASK}\""), "o eval devolve JSON");
        assert_eq!(mask("nada aqui", value), "nada aqui");
        assert_eq!(mask("x", ""), "x");
    }

    #[test]
    fn compacts_like_the_electron_formatter() {
        let nodes = vec![
            node("1", "RootWebArea", "Login", None, &["2", "5"]),
            node("2", "generic", "", Some(10), &["3", "4"]),
            node("3", "textbox", "Email", Some(11), &[]),
            node("4", "button", "Entrar", Some(12), &[]),
            json!({"nodeId": "5", "ignored": true, "role": {"value": "link"}, "childIds": ["6"]}),
            node("6", "link", "Ajuda", Some(14), &[]),
        ];
        let out = compact_ax(&nodes, false);
        assert_eq!(out.lines, vec![
            "- RootWebArea \"Login\"",
            "  - textbox \"Email\" [ref=@e1]",
            "  - button \"Entrar\" [ref=@e2]",
            "  - link \"Ajuda\" [ref=@e3]",
        ]);
        assert_eq!(out.refs.get("@e2"), Some(&12));
        assert_eq!(out.refs.len(), 3);
    }

    #[test]
    fn lean_tree_drops_repeats_and_shows_state() {
        let mut check = node("4", "checkbox", "Lembrar", Some(20), &[]);
        check["properties"] = json!([{"name": "checked", "value": {"value": "false"}}, {"name": "disabled", "value": {"value": true}}]);
        let mut field = node("5", "textbox", "Email", Some(21), &[]);
        field["value"] = json!({"value": "a@b.c"});
        field["properties"] = json!([{"name": "focused", "value": {"value": true}}, {"name": "required", "value": {"value": true}}]);
        let nodes = vec![
            node("1", "RootWebArea", "Login", None, &["2"]),
            node("2", "LayoutTable", "", None, &["3"]),
            node("3", "button", "Entrar agora", Some(19), &["6", "7", "4", "5"]),
            check, field,
            node("6", "StaticText", "agora", None, &[]),
            node("7", "StaticText", " | ", None, &[]),
        ];
        assert_eq!(compact_ax(&nodes, false).lines, vec![
            "- RootWebArea \"Login\"",
            "  - button \"Entrar agora\" [ref=@e1]",
            "    - checkbox \"Lembrar\" [ref=@e2] [unchecked] [disabled]",
            "    - textbox \"Email\" [ref=@e3] [focused] [required] value=\"a@b.c\"",
        ]);
        assert_eq!(compact_ax(&nodes, true).lines[0], "- button \"Entrar agora\" [ref=@e1]");
        let lines: Vec<String> = (0..10).map(|i| format!("linha {i}")).collect();
        assert!(capped(&lines, 30).starts_with("linha 0\nlinha 1\nlinha 2\n… cortado: mostrei 3 de 10 linhas"));
    }

    #[test]
    fn picked_element_gets_the_snapshot_role_and_name() {
        let mut editor = node("4", "generic", "", Some(40), &[]);
        editor["properties"] = json!([{"name": "editable", "value": {"value": "richtext"}}, {"name": "focusable", "value": {"value": true}}]);
        let nodes = vec![node("1", "button", "Salvar", Some(10), &[]), node("2", "generic", "", Some(11), &[]),
            json!({"nodeId": "3", "ignored": true, "role": {"value": "link"}, "name": {"value": "x"}, "backendDOMNodeId": 12}), editor,
            node("5", "row", "", Some(13), &[]), node("6", "heading", "Prova de escolher elemento", Some(14), &[])];
        let id = |backend| snapshot_identity(&nodes, backend);
        assert_eq!(id(10), ("button".into(), "Salvar".into()));
        assert_eq!(id(14), ("heading".into(), "Prova de escolher elemento".into()));
        assert_eq!(id(40), ("textbox".into(), String::new()), "editor rico é textbox, como no snapshot");
        for mute in [11, 12, 13, 99] { assert_eq!(id(mute), Default::default(), "{mute} não vira linha no snapshot"); }
        // A linha do snapshot do mesmo nó traz o mesmo papel e nome.
        assert_eq!(compact_ax(&nodes[..1], false).lines[0], "- button \"Salvar\" [ref=@e1]");
    }

    #[test]
    fn rich_text_editor_is_a_textbox_with_ref() {
        let mut editor = node("2", "generic", "", Some(30), &["3"]);
        editor["properties"] = json!([{"name": "editable", "value": {"value": "richtext"}}, {"name": "focusable", "value": {"value": true}}]);
        let mut inner = node("3", "paragraph", "", None, &[]);
        inner["properties"] = json!([{"name": "editable", "value": {"value": "richtext"}}]);
        let out = compact_ax(&[node("1", "RootWebArea", "UTI", None, &["2"]), editor, inner], false);
        assert_eq!(out.lines[1], "  - textbox [ref=@e1]");
        assert_eq!(out.refs.get("@e1"), Some(&30));
    }

    #[test]
    fn empty_tree_gives_nothing() {
        let out = compact_ax(&[], false);
        assert!(out.lines.is_empty() && out.refs.is_empty());
    }

    #[test]
    fn keys_carry_code_and_text() {
        assert_eq!(key_event("Enter"), json!({"key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r", "unmodifiedText": "\r"}));
        assert_eq!(key_event("Tab"), json!({"key": "Tab", "code": "Tab", "windowsVirtualKeyCode": 9}));
        assert_eq!(key_event("a"), json!({"key": "a", "text": "a", "unmodifiedText": "a", "windowsVirtualKeyCode": 65}));
        assert_eq!(key_event("F5"), json!({"key": "F5"}));
    }

    #[test]
    fn layout_accepts_modes_and_bounded_sizes() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_layout(&s(&["mobile"])), Ok(Layout::Mobile));
        assert_eq!(parse_layout(&s(&["desktop"])), Ok(Layout::Desktop));
        assert_eq!(parse_layout(&s(&["1280", "800"])), Ok(Layout::Custom(1280, 800)));
        assert_eq!(parse_layout(&s(&["0", "800"])), Err("erro: layout precisa ser mobile, desktop ou dois inteiros entre 1 e 8192: 0 800".into()));
        assert!(parse_layout(&s(&["9000", "800"])).is_err());
        assert!(parse_layout(&s(&["tablet"])).is_err());
        assert_eq!(Layout::Custom(390, 844).label(), "390x844");
    }

    #[test]
    fn sidecar_name_matches_the_shell() {
        assert_eq!(sidecar_name("http://127.0.0.1:8765::minha sessão"), "http-127.0.0.1-8765--minha-sess-o");
        assert_eq!(sidecar_name("srv::a_b-c.d"), "srv--a_b-c.d");
    }
}
