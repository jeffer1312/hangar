//! Faixa acima do prompt e painéis que os mods do Claude Code desenham (SSE `plugin_ui`). A árvore
//! chega como o engine a monta (`Box`, `Text`, `Raster`, `Svg`...) e é traduzida aqui sem saber de
//! que mod veio: mod novo aparece sem código novo.
use std::{borrow::Cow, collections::{HashMap, HashSet}, rc::Rc};
use std::sync::Arc;
use std::time::Duration;
use gpui_kit::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::{button::Button, input::{Input, InputEvent, InputState}, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use serde_json::{json, Value};
use crate::{conversation::{Task, TaskStatus}, theme};

mod btw;
mod context_card;
mod panel;
mod strip;
mod style;
mod task_card;
mod top_action;

pub use top_action::{top_bar, TopButton, TopItem, TopOpen};
pub use context_card::{CardOpen, expanded_tab, ContextCardSpec, cards_cover_panes, parse_card as parse_context_card, render_card as render_context_card, replaced_strips};

pub mod presentation;

/// Medidas dos mods são em células de terminal; estas são as da fonte mono de 12 px.
pub const CELL_W: f32 = 7.2;
const CELL_H: f32 = 17.;
const TEXT_PX: f32 = 12.;

/// Prefixo da `key` de um nó oculto (`display="none"`) que carrega o contrato genérico de tarefas
/// de qualquer mod para o cartão nativo de passos do Hangar.
pub const TASKS_META_PREFIX: &str = "hangar:tasks:v1:";

/// Lista de tarefas publicada por um mod via contrato genérico `hangar:tasks:v1:`.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginTaskList {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub note: Option<String>,
    pub tasks: Vec<Task>,
}

impl PluginTaskList {
    pub fn is_error(&self) -> bool { status_is_error(self.status.as_deref()) }

    pub fn is_alert(&self) -> bool { status_is_alert(self.status.as_deref()) }
}

fn status_is_error(status: Option<&str>) -> bool { matches!(status, Some("error" | "failed")) }

fn status_is_alert(status: Option<&str>) -> bool { matches!(status, Some("error" | "failed" | "waiting")) }

fn parse_task_status(raw: Option<&str>) -> TaskStatus {
    match raw {
        Some("in_progress" | "active" | "running") => TaskStatus::InProgress,
        Some("completed" | "done") => TaskStatus::Completed,
        Some("skipped") => TaskStatus::Skipped,
        Some("failed" | "error") => TaskStatus::Failed,
        _ => TaskStatus::Pending,
    }
}

fn unique_key(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) { return base; }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if used.insert(candidate.clone()) { return candidate; }
        suffix += 1;
    }
}

fn parse_task_list(value: &Value, fallback_idx: &mut usize) -> Option<PluginTaskList> {
    let steps = value.get("steps")?.as_array()?;
    let mut tasks = Vec::with_capacity(steps.len());
    let mut used_keys = HashSet::with_capacity(steps.len());
    for (idx, step) in steps.iter().enumerate() {
        let Some(title) = step.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let raw_key = step.get("id").and_then(Value::as_str).filter(|s| !s.is_empty())
            .map(str::to_owned).unwrap_or_else(|| idx.to_string());
        let key = unique_key(raw_key, &mut used_keys);
        let active_form = step.get("active_form").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        let description = step.get("description").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| step.get("group").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("").to_owned();
        tasks.push(Task {
            key,
            subject: title.to_owned(),
            description,
            active_form,
            status: parse_task_status(step.get("status").and_then(Value::as_str)),
        });
    }
    if tasks.is_empty() { return None; }
    let id = value.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(|s| s.chars().map(|c| if matches!(c, ':' | '#') { '-' } else { c }).collect::<String>())
        .unwrap_or_else(|| {
            let n = *fallback_idx;
            *fallback_idx += 1;
            format!("list-{n}")
        });
    let title = value.get("title").and_then(Value::as_str).unwrap_or("").trim().to_owned();
    let status = value.get("status").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let note = value.get("note").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    Some(PluginTaskList { id, title, status, note, tasks })
}

enum MarkerParse {
    None,
    Empty,
    Lists(Vec<PluginTaskList>),
}

fn parse_tasks_marker(node: &Value, fallback_idx: &mut usize) -> MarkerParse {
    if node["type"] != "Box" || node["props"]["display"] != "none" { return MarkerParse::None; }
    let Some(raw) = node["props"]["key"].as_str().and_then(|k| k.strip_prefix(TASKS_META_PREFIX)) else {
        return MarkerParse::None;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else { return MarkerParse::None; };
    if let Some(arr) = parsed.get("lists").and_then(Value::as_array) {
        let lists: Vec<PluginTaskList> = arr.iter().filter_map(|item| parse_task_list(item, fallback_idx)).collect();
        return if lists.is_empty() { MarkerParse::Empty } else { MarkerParse::Lists(lists) };
    }
    if parsed.get("steps").and_then(Value::as_array).is_some() {
        return match parse_task_list(&parsed, fallback_idx) {
            Some(list) => MarkerParse::Lists(vec![list]),
            None => MarkerParse::Empty,
        };
    }
    MarkerParse::None
}

fn has_direct_task_lists(node: &Value) -> bool {
    if node["type"] != "Box" { return false; }
    let mut dummy = 0usize;
    children(node).iter().any(|child| matches!(parse_tasks_marker(child, &mut dummy), MarkerParse::Lists(_)))
}

/// Extrai listas de tarefas declaradas por qualquer mod via `<Box key="hangar:tasks:v1:<json>" display="none" />`.
pub fn extract_task_lists(tree: &Value) -> Vec<PluginTaskList> {
    fn walk(node: &Value, out: &mut Vec<PluginTaskList>, used: &mut HashSet<String>, fallback_idx: &mut usize) {
        if !node.is_object() { return; }
        if let MarkerParse::Lists(lists) = parse_tasks_marker(node, fallback_idx) {
            for mut list in lists {
                list.id = unique_key(list.id, used);
                out.push(list);
            }
            return;
        }
        for child in children(node) { walk(child, out, used, fallback_idx); }
    }
    let mut out = Vec::new();
    let mut used = HashSet::new();
    let mut fallback_idx = 0usize;
    walk(tree, &mut out, &mut used, &mut fallback_idx);
    out
}

/// Remove da faixa os blocos cujo conteúdo foi promovido ao cartão nativo de passos.
/// Se o bloco tiver apenas o marcador válido (ou se toda a faixa só tiver blocos promovidos), devolve `None`.
pub fn strip_task_hosts(tree: &Value) -> Option<Value> {
    fn strip_node(node: &Value) -> Option<Value> {
        match node {
            Value::String(_) | Value::Number(_) => Some(node.clone()),
            Value::Object(obj) => {
                if obj.get("type").and_then(Value::as_str) == Some("engine") { return None; }
                let mut dummy = 0usize;
                if !matches!(parse_tasks_marker(node, &mut dummy), MarkerParse::None) || has_direct_task_lists(node) {
                    return None;
                }
                if obj.get("type").and_then(Value::as_str) == Some("Box") {
                    let kids = children(node);
                    if !kids.is_empty() {
                        let kept: Vec<Value> = kids.iter().filter_map(strip_node).collect();
                        if kept.is_empty() { return None; }
                        let mut next = obj.clone();
                        next.insert("children".into(), Value::Array(kept));
                        return Some(Value::Object(next));
                    }
                }
                Some(node.clone())
            }
            _ => None,
        }
    }
    if is_empty(tree) { return None; }
    strip_node(tree)
}

fn contains_tasks_marker(node: &Value) -> bool {
    if !node.is_object() { return false; }
    let mut dummy = 0usize;
    if !matches!(parse_tasks_marker(node, &mut dummy), MarkerParse::None) { return true; }
    children(node).iter().any(contains_tasks_marker)
}

/// A árvore da faixa efetivamente desenhada (com ou sem supressão dos blocos promovidos a cartão de passos).
/// Evita clonar quando não há marcador de tarefas na árvore.
pub fn visible_band(tree: &Value, promote_tasks: bool) -> Option<Cow<'_, Value>> {
    if is_empty(tree) { return None; }
    if !promote_tasks || !contains_tasks_marker(tree) { return Some(Cow::Borrowed(tree)); }
    strip_task_hosts(tree).map(Cow::Owned)
}

/// A faixa desenhada com os cartões de contexto da sessão: `visible_band` sem as linhas de `hangar:strip:v1` que um
/// cartão substitui por inteiro (`replaced`, os `replaces_strip`). Sobrando nada, a faixa não aparece.
pub fn shown_band<'a>(tree: &'a Value, promote_tasks: bool, replaced: &[String]) -> Option<Cow<'a, Value>> {
    fn gone(node: &Value, replaced: &[String]) -> bool {
        strip::parse_direct(node).is_some_and(|spec| strip::yield_to_cards(spec, replaced).is_none())
    }
    fn touches(node: &Value, replaced: &[String]) -> bool {
        node.is_object() && (gone(node, replaced) || children(node).iter().any(|kid| touches(kid, replaced)))
    }
    fn prune(node: &Value, replaced: &[String]) -> Option<Value> {
        if !node.is_object() { return Some(node.clone()); }
        if gone(node, replaced) { return None; }
        let kids = children(node);
        if node["type"] != "Box" || kids.is_empty() { return Some(node.clone()); }
        let kept: Vec<Value> = kids.iter().filter_map(|kid| prune(kid, replaced)).collect();
        // O marcador do engine e o nó oculto sem hover que o revele não desenham nada: só eles não seguram a faixa.
        let visible = kept.iter().any(|kid| !static_hidden(kid));
        if !visible { return None; }
        let mut next = node.clone();
        next["children"] = Value::Array(kept);
        Some(next)
    }
    let band = visible_band(tree, promote_tasks)?;
    let band = if replaced.is_empty() || !touches(&band, replaced) { band } else { Cow::Owned(prune(&band, replaced)?) };
    (!draws_nothing(&band, promote_tasks)).then_some(band)
}

/// A faixa já tem o fundo dela: caixa dentro de caixa some. Fica a borda com cor pedida e a do que flutua por cima.
fn borderless_in_band(props: &Value) -> bool {
    !theme::before_themes() && props["borderColor"].is_null() && props["position"] != "absolute"
}

/// Nó que não deixa marca na tela: a faixa só com eles ficava como uma caixa vazia entre a conversa e o campo.
fn draws_nothing(node: &Value, cards: bool) -> bool {
    match node {
        Value::Null | Value::Bool(_) => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Object(_) => {
            if static_hidden(node) { return true; }
            // O marcador é oculto, mas o app desenha o cartão no lugar da caixa que o leva.
            if cards && task_card::in_host(node).is_some() { return false; }
            if own_hover(node).is_some() || strip::parse_direct(node).is_some() { return false; }
            let props = &node["props"];
            matches!(node["type"].as_str(), Some("Box" | "Text"))
                && (props["borderStyle"].is_null() || borderless_in_band(props)) && props["backgroundColor"].is_null()
                && ["inverse", "underline", "strikethrough"].iter().all(|mark| props[*mark] != true)
                && children(node).iter().all(|kid| draws_nothing(kid, cards))
        }
        _ => false,
    }
}

/// Faixa sem nada para mostrar: ninguém desenhou, ou só o marcador do próprio engine.
pub fn is_empty(tree: &Value) -> bool { !tree.is_object() || tree["type"] == "engine" }

/// Guarda a última árvore desenhada dos painéis `ids`: o motor só desenha o painel que está na frente, e um painel que
/// ainda não veio à frente chega só com o marcador do engine.
pub fn keep_drawn_trees(kept: &mut HashMap<String, Value>, panes: &[Value], ids: &[String]) {
    kept.retain(|id, _| ids.contains(id) && panes.iter().any(|pane| pane["id"].as_str() == Some(id.as_str())));
    for pane in panes {
        let Some(id) = pane["id"].as_str() else { continue };
        if !ids.iter().any(|wanted| wanted == id) { continue; }
        let tree = &pane["tree"];
        // Sem árvore é o mod que apagou o conteúdo; só o marcador do engine (painel fora da frente) usa a guardada.
        if !tree.is_object() { kept.remove(id); continue; }
        if is_empty(tree) { continue; }
        if kept.get(id) != Some(tree) { kept.insert(id.to_owned(), tree.clone()); }
    }
}

/// O painel como a tela grande o desenha: sem árvore publicada, a última guardada.
pub fn with_kept_tree<'a>(pane: &'a Value, kept: &HashMap<String, Value>) -> Cow<'a, Value> {
    match pane["id"].as_str().and_then(|id| kept.get(id)) {
        Some(tree) if is_empty(&pane["tree"]) => {
            let mut pane = pane.clone();
            pane["tree"] = tree.clone();
            Cow::Owned(pane)
        }
        _ => Cow::Borrowed(pane),
    }
}


/// Clique num botão de mod: (site, botão). O site é `above-prompt` ou o id do painel.
pub type Press = Rc<dyn Fn(&str, &Control, &mut Window, &mut App)>;

/// Uma ação sobre o painel de id dado: trocar de aba ou minimizar no app.
pub type PaneAction = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type Minimize = PaneAction;

/// O que o app manda ao backend para achar um botão ou um campo de mod: o mod que o desenhou e a `key`, que só é
/// única dentro do mod.
#[derive(Clone, Debug, PartialEq)]
pub struct Control { pub plugin: String, pub key: String }
pub const BAND_SITE: &str = "above-prompt";

/// Troca de aba pedida no app: o id do painel.
pub type Show = PaneAction;

/// O ponteiro entrou (`true`) ou saiu de um escopo de hover ou de um cartão absoluto; o id é o lugar e o caminho.
pub type Hover = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;

/// Envio de um `Input` pelo rótulo de envio: (lugar, campo).
pub type Submit = Rc<dyn Fn(&str, &Control, &mut Window, &mut App)>;

/// Um `Input` de mod como a árvore o traz.
#[derive(Debug, PartialEq)]
pub struct FieldSpec { pub control: Control, pub placeholder: String, pub value: String }

/// O campo de texto que o app mantém para um `Input`, pela `key`. `seen` é o desenho do mod (contador de eventos
/// `plugin_ui`) que o campo já conferiu; `sync` decide quando o valor desenhado entra; `outbox` põe em ordem o que o
/// campo manda à rota; `placeholder` é o texto de ajuda posto no campo, para repô-lo só quando o mod o muda.
pub struct Field {
    pub state: Entity<InputState>, pub sync: FieldSync, pub outbox: Outbox, pub placeholder: String, pub seen: u64,
    pub _changes: Subscription,
}

/// Quando o valor que o mod desenha entra no campo. Só conta como posto quando é posto: com a pessoa no campo ele fica
/// pendente (se mudou em relação ao desenho anterior) e entra quando o campo perde o foco, salvo se a pessoa digitou
/// depois que ele chegou. Logo depois do envio do próprio campo, o desenho seguinte entra mesmo com foco: é como o mod
/// limpa o campo depois do envio, e o valor pode ser igual ao de antes (vazio). Os ecos atrasados dos `change` de antes
/// do envio não tomam a vez da resposta: `sent` guarda o que o campo mandou como `change` desde o último valor
/// aplicado, e um desenho com um desses valores é eco velho. A mesma regra está no web, em
/// `packages/core/src/pluginField.ts`, com os mesmos casos de teste.
#[derive(Default)]
pub struct FieldSync { pending: Option<String>, submitted: bool, sent: Vec<String>, last: Option<String> }

impl FieldSync {
    /// Campo criado com o valor `first` já desenhado: o próximo desenho com o mesmo valor não é mudança.
    pub fn new(first: &str) -> FieldSync { FieldSync { last: Some(first.to_owned()), ..FieldSync::default() } }

    /// Um desenho do app. `drawn` é o valor de um desenho novo do mod (`None` num redesenho do app sem evento novo),
    /// `shown` o que o campo mostra e `focused` se a pessoa está nele. Devolve o valor a pôr no campo agora.
    pub fn draw(&mut self, drawn: Option<&str>, shown: &str, focused: bool) -> Option<String> {
        let Some(drawn) = drawn else {
            if focused { return None; }
            let pending = self.pending.take()?;
            return self.apply(pending, shown);
        };
        // Depois do envio, um desenho igual ao que se vê ou a um `change` mandado (eco atrasado de antes do envio) não é
        // a resposta: a vez fica, e ele espera como pendente. Limite: uma resposta igual a um valor digitado antes (o
        // vazio depois de a pessoa apagar tudo) só entra quando o campo perde o foco.
        let answer = self.submitted && drawn != shown && !self.sent.iter().any(|v| v == drawn);
        let changed = self.last.as_deref() != Some(drawn);
        if changed { self.last = Some(drawn.to_owned()); }
        if !focused || answer {
            self.pending = None;
            self.submitted = false;
            return self.apply(drawn.to_owned(), shown);
        }
        // Só vira pendente o valor que mudou em relação ao desenho anterior: um redesenho sem mudança (outro mod que
        // redesenha o lugar) não traz nada do mod para este campo, e no blur apagaria o que se digitou num mod que não
        // ecoa o `value`. O pendente que já havia fica. Na vez da resposta ao envio vale qualquer desenho: a pessoa não
        // digitou depois do envio, e a resposta pode repetir o valor de antes (o vazio que limpa o campo).
        if changed || self.submitted { self.pending = Some(drawn.to_owned()); }
        None
    }

    /// O valor do mod entra: o que se mandou antes dele deixa de contar como eco.
    fn apply(&mut self, value: String, shown: &str) -> Option<String> {
        self.sent.clear();
        (value != shown).then_some(value)
    }

    /// O campo mandou `submit` (Enter ou o rótulo de envio): o próximo desenho do mod entra mesmo com foco. O pendente
    /// sai: o que foi enviado é o que está no campo, e um eco de antes do envio não volta ao perder o foco.
    pub fn submitted(&mut self) {
        self.pending = None;
        self.submitted = true;
    }

    /// A pessoa digitou, e o campo mandou `sent` como `change`: o pendente é descartado (perder o foco nunca apaga texto
    /// digitado e não enviado), acaba a vez do desenho que responde ao envio, e um desenho com `sent` passa a ser eco.
    pub fn typed(&mut self, sent: &str) {
        if !self.sent.iter().any(|v| v == sent) { self.sent.push(sent.to_owned()); }
        self.pending = None;
        self.submitted = false;
    }
}

/// Um pedido à rota `plugin/input`: o tipo (`change` ou `submit`) e o valor.
pub type InputRequest = (&'static str, String);

/// Ordem do que um campo manda ao mod: um pedido em voo por vez. Enquanto um voa, só o `change` mais recente fica
/// guardado (os de antes já não dizem nada ao mod), e um `submit` sai sempre depois dos `change` que o antecederam. Sem
/// isso, cada tecla seria um pedido solto, e o `change "ab"` poderia chegar depois do `change "abc"`. Espelha a
/// `InputOutbox` do web, em `packages/core/src/pluginField.ts`.
#[derive(Default)]
pub struct Outbox { busy: bool, queue: std::collections::VecDeque<InputRequest> }

impl Outbox {
    /// O campo quer mandar `kind`/`value`. Devolve o pedido a mandar agora, ou `None` quando ele ficou na fila.
    pub fn push(&mut self, kind: &'static str, value: String) -> Option<InputRequest> {
        if !self.busy {
            self.busy = true;
            return Some((kind, value));
        }
        match self.queue.back_mut() {
            Some(last) if kind == "change" && last.0 == "change" => last.1 = value,
            _ => self.queue.push_back((kind, value)),
        }
        None
    }

    /// O pedido em voo voltou (com ou sem erro). Devolve o próximo a mandar, ou `None` quando a fila acabou.
    pub fn done(&mut self) -> Option<InputRequest> {
        let next = self.queue.pop_front();
        self.busy = next.is_some();
        next
    }
}

/// Os `Input` com `key` e mod de uma árvore, na ordem dela.
pub fn fields(tree: &Value) -> Vec<FieldSpec> {
    fn walk(v: &Value, out: &mut Vec<FieldSpec>) {
        if let Some(control) = control_of(v, "Input") {
            out.push(FieldSpec { control, placeholder: text_of(&v["props"]["placeholder"]), value: text_of(&v["props"]["value"]) });
        }
        for k in children(v) { walk(k, out); }
    }
    let mut out = Vec::new();
    walk(tree, &mut out);
    out
}

/// Chave do campo no app: o lugar, o mod e a `key`, que só é única dentro do mod.
pub fn field_id(site: &str, field: &Control) -> String { id_of(site, &field.plugin, &field.key) }

fn id_of(site: &str, plugin: &str, key: &str) -> String { format!("{site}\u{1f}{plugin}\u{1f}{key}") }

/// A sessão aceita digitação pelo app: interface vinda da superfície (sessão sem terminal) e fora do só leitura. Com
/// terminal, ou com servidor que não diz a fonte, o campo do mod só aceita digitação no terminal.
pub fn accepts_typing(source: Option<UiSource>, read_only: bool) -> bool { source == Some(UiSource::Surface) && !read_only }

/// O que o campo manda à rota `plugin/input`: só `change` (cada mudança) e `submit` (Enter).
pub fn input_kind(event: &InputEvent) -> Option<&'static str> {
    match event { InputEvent::Change => Some("change"), InputEvent::PressEnter { .. } => Some("submit"), _ => None }
}

/// O corpo do `plugin/input`, ou `None` quando a sessão não aceita digitação pelo app. Não se compara com o valor
/// desenhado: o `set_value` que repõe o campo não emite `Change`, então todo `change` que chega é da pessoa.
pub fn input_request(source: Option<UiSource>, read_only: bool, site: &str, field: &Control, kind: &str, value: &str) -> Option<Value> {
    accepts_typing(source, read_only).then(|| json!({"site": site, "plugin": field.plugin, "key": field.key, "kind": kind, "value": value}))
}

/// A nova tentativa com um servidor de antes do mod no corpo: o corpo estrito que o recusa (422) faz `press` e `input`
/// irem uma vez sem ele, e o servidor acha o mod pela `key`, como antes. `None`: a falha é do pedido, não da versão.
pub fn older_server_retry(action: &'static str, body: &Value, status: Option<u16>) -> Option<(&'static str, Value)> {
    match (action, status) {
        ("press" | "input", Some(422)) if body.get("plugin").is_some() => {
            let mut older = body.clone();
            older.as_object_mut()?.remove("plugin");
            Some((action, older))
        }
        _ => None,
    }
}

/// O que o app passa para desenhar a faixa e os painéis: quem atende o clique e a troca de aba, a largura da faixa
/// (`columns`) e o hover: quem avisa o app do ponteiro e os trechos com o ponteiro em cima. Sem `press`, botão é só
/// rótulo. `columns` é a largura, em colunas, para a qual a faixa foi desenhada.
pub struct View<'a> {
    pub press: Option<Press>,
    pub panes: &'a [Value],
    pub minimize: Option<Minimize>,
    pub show: Show,
    pub toggle: Show,
    pub active: Option<String>,
    pub expanded: bool,
    /// Rolagem da fileira de abas: o app manda rolar até a aba ativa quando ela muda.
    pub tabs_scroll: &'a ScrollHandle,
    /// O app conserva o deslocamento mesmo quando outra aba ou a pergunta ocupa o lugar.
    pub body_scrolls: Option<&'a HashMap<String, ScrollHandle>>,
    pub columns: Option<f64>,
    pub hover: Option<Hover>,
    pub hovered: &'a HashSet<String>,
    /// Campos dos `Input`, por `field_id`.
    pub fields: &'a HashMap<String, Field>,
    /// Presente só quando a sessão aceita digitação pelo app (fonte superfície e fora do só leitura).
    pub submit: Option<Submit>,
    /// `lead.pane_prefix` das linhas da faixa que um cartão de contexto da sessão substitui (`replaces_strip`).
    pub replaced_strips: Vec<String>,
    /// Movimento reduzido ou janela sem foco: nada pulsa.
    pub still: bool,
    /// Listas de etapas abertas pelo link "etapas" da trilha, pelo id do bloco; estado só do app, sem ida ao mod.
    pub open_steps: &'a HashSet<String>,
    pub toggle_steps: Option<Hover>,
}

/// Onde a árvore está desenhada e o que o app oferece. `links` numera os links na ordem da árvore: o mesmo endereço
/// duas vezes não repete o id do elemento.
struct Ctx<'a> { site: &'a str, view: &'a View<'a>, place: Option<f64>, band_width: Option<f32>, links: std::cell::Cell<usize> }

impl Ctx<'_> {
    /// Id de um trecho: o lugar e o caminho dele na árvore.
    fn spot(&self, at: &Spot) -> String { format!("{}{}", self.site, at.path) }
}

/// Onde o nó está: o caminho na árvore, que vira o id do escopo de hover, e se o escopo mais próximo está aceso.
struct Spot { path: String, lit: bool }

impl Spot {
    fn root() -> Spot { Spot { path: String::new(), lit: false } }
    fn child(&self, i: usize, lit: bool) -> Spot { Spot { path: format!("{}/{i}", self.path), lit } }
}

/// Box com `key` é escopo de hover.
fn is_scope(v: &Value) -> bool { v["type"] == "Box" && v["props"]["key"].as_str().is_some_and(|k| !k.is_empty()) }

/// A subárvore tem algum `hover`: só então o escopo precisa avisar o app do ponteiro.
pub fn wants_hover(v: &Value) -> bool { v["hover"].is_object() || children(v).iter().any(wants_hover) }

/// Um escopo está aceso com o ponteiro nele ou num trecho dentro dele (o cartão absoluto, que pode sair da área do
/// escopo). A comparação é por segmento do caminho.
pub fn scope_active(hovered: &HashSet<String>, scope: &str) -> bool {
    hovered.iter().any(|h| h == scope || h.strip_prefix(scope).is_some_and(|rest| rest.starts_with('/')))
}

/// O `hover` que vale para o nó: `hover` com `scope` (grupo entre lugares) fica para depois, e o nó segue sem hover.
fn own_hover(v: &Value) -> Option<&serde_json::Map<String, Value>> {
    v["hover"].as_object().filter(|h| !h.contains_key("scope"))
}

/// Nó que nunca aparece: o marcador do engine, ou oculto sem um hover próprio que o mostre.
fn static_hidden(k: &Value) -> bool { k["type"] == "engine" || (k["props"]["display"] == "none" && own_hover(k).is_none()) }

/// As props do nó com o `hover` aplicado quando o escopo está aceso. Sem hover aplicado, as props são as do nó, sem
/// cópia: um Raster carrega as células inteiras nelas.
pub fn hover_props(v: &Value, lit: bool) -> Cow<'_, Value> {
    let Some(hover) = own_hover(v).filter(|_| lit) else { return Cow::Borrowed(&v["props"]) };
    let mut p = if v["props"].is_object() { v["props"].clone() } else { Value::Object(Default::default()) };
    for (k, value) in hover { p[k] = value.clone(); }
    Cow::Owned(p)
}

/// O Box avisa o app do ponteiro: escopo com algum `hover` dentro, ou cartão absoluto (com ou sem o hover aplicado).
fn tracks_hover(v: &Value) -> bool {
    v["type"] == "Box" && ((is_scope(v) && wants_hover(v)) || hover_props(v, false)["position"] == "absolute"
        || hover_props(v, true)["position"] == "absolute")
}

/// Ids de trecho que a árvore desenhada no lugar pode ter no conjunto de hover.
fn tracked(site: &str, path: &mut String, v: &Value, out: &mut HashSet<String>) {
    if site == BAND_SITE && strip::parse_direct(v).is_some() { return; }
    if site != BAND_SITE && path.is_empty() && panel::parse(v).is_some() { return; }
    if tracks_hover(v) { out.insert(format!("{site}{path}")); }
    for (i, k) in children(v).iter().enumerate() {
        let len = path.len();
        path.push_str(&format!("/{i}"));
        tracked(site, path, k, out);
        path.truncate(len);
    }
}

/// Depois de um evento novo, de uma troca de aba ou de fechar um painel, fica no conjunto só o trecho que ainda está
/// desenhado num dos lugares à vista (`(lugar, árvore)`): o gpui não avisa a saída do ponteiro de um trecho que sumiu
/// debaixo dele, e o hover ficaria preso.
pub fn keep_hovered(hovered: &mut HashSet<String>, places: &[(&str, &Value)]) {
    if hovered.is_empty() { return; }
    let mut drawn = HashSet::new();
    for (site, tree) in places { tracked(site, &mut String::new(), tree, &mut drawn); }
    hovered.retain(|h| drawn.contains(h));
}

/// Pinta o filho depois do resto da árvore, recortado onde ele está: é o `position: absolute` dos mods, que no terminal
/// fica por cima dos vizinhos sem sair do lugar. O gpui não tem z-index, e o `deferred` dele pinta sem recorte.
///
/// O recorte vai pelo `Clip`, que embrulha o filho: o `defer_draw` só aplica a máscara na pintura, e o prepaint adiado
/// roda sem máscara, então o hitbox do trecho cortado pegaria hover e clique fora do lugar (sobre o compositor ou o
/// cabeçalho do painel). A máscara é a do lugar, lida no prepaint do `OnTop` e passada ao `Clip` pela célula.
struct OnTop { clip: Option<AnyElement>, mask: Rc<std::cell::Cell<Option<ContentMask<Pixels>>>> }

impl OnTop {
    fn new(child: AnyElement) -> OnTop {
        let mask = Rc::new(std::cell::Cell::new(None));
        OnTop { clip: Some(Clip { child, mask: mask.clone() }.into_any_element()), mask }
    }
}

impl Element for OnTop {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App)
        -> (LayoutId, ()) {
        (self.clip.as_mut().expect("filho antes do prepaint").request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (),
        window: &mut Window, _: &mut App) {
        let clip = self.clip.take().expect("prepaint uma vez só");
        let (offset, mask) = (window.element_offset(), window.content_mask());
        self.mask.set(Some(mask));
        window.defer_draw(clip, offset, 1, Some(mask));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (),
        _: &mut Window, _: &mut App) {}
}

/// Roda o prepaint e a pintura do filho dentro da máscara do lugar: o hitbox nasce recortado, como o desenho.
struct Clip { child: AnyElement, mask: Rc<std::cell::Cell<Option<ContentMask<Pixels>>>> }

impl Element for Clip {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App)
        -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (),
        window: &mut Window, cx: &mut App) {
        let child = &mut self.child;
        window.with_content_mask(self.mask.get(), |window| { child.prepaint(window, cx); });
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (),
        window: &mut Window, cx: &mut App) {
        let child = &mut self.child;
        window.with_content_mask(self.mask.get(), |window| child.paint(window, cx));
    }
}

/// O controle (`Button` ou `Input`) que o app aciona: sem `key` ou sem o mod do `press`, não há a quem mandar.
fn control_of(v: &Value, kind: &str) -> Option<Control> {
    control_ref(v, kind).map(|(plugin, key)| Control { plugin: plugin.to_owned(), key: key.to_owned() })
}

/// O `(mod, key)` do controle, emprestado da árvore: o desenho por quadro só aloca o `Control` quando precisa guardá-lo.
fn control_ref<'a>(v: &'a Value, kind: &str) -> Option<(&'a str, &'a str)> {
    if v["type"] != kind { return None; }
    let key = v["props"]["key"].as_str().filter(|k| !k.is_empty())?;
    let plugin = v["press"]["plugin"].as_str().filter(|p| !p.is_empty())?;
    Some((plugin, key))
}

pub fn button_control(v: &Value) -> Option<Control> { control_of(v, "Button") }

/// Só http(s) vira link, como no web: `javascript:` ou `file:` abririam o que o mod não deveria.
pub fn safe_href(v: &Value) -> Option<String> {
    // O esquema não diferencia maiúsculas (RFC 3986): `HTTPS://` vale, e o endereço segue como veio.
    v.as_str().filter(|h| {
        let scheme = h.get(..8).unwrap_or(h).to_ascii_lowercase();
        scheme.starts_with("https://") || scheme.starts_with("http://")
    }).map(str::to_owned)
}

/// Aviso (`$.ui.toast`) que um mod mostrou no terminal; `plugin` é o mod que o emitiu.
#[derive(Debug, PartialEq)]
pub struct Toast { pub id: String, pub text: String, pub plugin: String, pub timeout: Duration }

/// O dado do SSE `plugin_toast`; sem id, sem texto ou sem prazo não é aviso.
pub fn toast(data: &Value) -> Option<Toast> {
    let id = data["id"].as_str().filter(|id| !id.is_empty())?;
    let text = data["text"].as_str().filter(|text| !text.trim().is_empty())?;
    let ms = data["timeoutMs"].as_u64().filter(|ms| *ms > 0)?;
    Some(Toast { id: id.to_owned(), text: short(text), plugin: data["plugin"].as_str().unwrap_or("").to_owned(), timeout: Duration::from_millis(ms) })
}

/// A notificação cresce com o texto: aviso longo vira no máximo 4 linhas e 300 caracteres.
fn short(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: String = lines.iter().take(4).copied().collect::<Vec<_>>().join("\n");
    let mut cut = lines.len() > 4;
    if out.chars().count() > 300 { out = out.chars().take(300).collect(); cut = true; }
    if cut { out.push('…'); }
    out
}

/// De onde vem a interface dos mods: superfície remota (sessão sem terminal), o plugin no terminal ou
/// um serviço local conectado pelo canal IPC externo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiSource { Surface, Terminal, External }

/// O evento `plugin_ui` lido. `shown_id`: `None` quando o servidor não manda (antigo), `Some(None)` sem painel.
/// `columns` e `source` ausentes ou estranhos valem como "o servidor não mandou".
#[derive(Debug, Default, PartialEq)]
pub struct Surfaces {
    pub above: Value,
    pub panes: Vec<Value>,
    pub context_cards: Vec<ContextCardSpec>,
    pub shown_id: Option<Option<String>>,
    pub columns: Option<f64>,
    pub source: Option<UiSource>,
    pub caps: Vec<String>,
}

/// O dado do SSE `plugin_ui`, por valor: a árvore é movida, não copiada. Painel sem id fica de fora, como no web.
pub fn surfaces(mut data: Value) -> Surfaces {
    if !data.is_object() { return Surfaces::default(); }
    let shown_id = match data.get("shown_id") {
        Some(Value::String(id)) if !id.is_empty() => Some(Some(id.clone())),
        Some(Value::Null) => Some(None),
        _ => None,
    };
    let panes = match data["panes"].take() {
        Value::Array(panes) => panes.into_iter().filter(|p| p["id"].as_str().is_some_and(|id| !id.is_empty())).collect(),
        _ => Vec::new(),
    };
    let context_cards = context_card::extract(&data);
    Surfaces {
        above: data["above"].take(),
        panes,
        context_cards,
        shown_id,
        columns: data["columns"].as_f64().filter(|c| c.is_finite() && *c > 0.),
        source: match data["source"].as_str() {
            Some("surface") => Some(UiSource::Surface),
            Some("terminal") => Some(UiSource::Terminal),
            Some("external") => Some(UiSource::External),
            _ => None,
        },
        caps: data["caps"].as_array().map(|caps| caps.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
    }
}

/// A vista inteira a partir da anterior e do `plugin_ui_delta`: a faixa ausente fica a de antes, e o painel
/// `{id, same: true}` volta ao de mesmo id na anterior, movido. O servidor só manda a diferença a quem já tem a
/// vista de que ela parte; painel igual que a anterior não tem (ou repetido) é erro, conferido antes de mexer
/// na vista, que fica como estava.
pub fn apply_delta(above: &mut Value, panes: &mut Vec<Value>, mut delta: Value) -> Result<Value, &'static str> {
    if !delta.is_object() { return Err("delta_shape"); }
    let known: std::collections::HashSet<&str> = panes.iter().filter_map(|pane| pane["id"].as_str()).collect();
    let mut same = std::collections::HashSet::new();
    for pane in delta["panes"].as_array().into_iter().flatten().filter(|pane| pane["same"] == true) {
        match pane["id"].as_str() {
            Some(id) if known.contains(id) && same.insert(id.to_owned()) => {}
            _ => return Err("delta_unknown_pane"),
        }
    }
    let mut before: std::collections::HashMap<String, Value> =
        std::mem::take(panes).into_iter().filter_map(|pane| Some((pane["id"].as_str()?.to_owned(), pane))).collect();
    if delta.get("above").is_none() { delta["above"] = std::mem::take(above); }
    for pane in delta["panes"].as_array_mut().into_iter().flatten() {
        if pane["same"] == true && let Some(old) = pane["id"].as_str().and_then(|id| before.remove(id)) { *pane = old; }
    }
    Ok(delta)
}

pub fn pane_ids(panes: &[Value]) -> Vec<String> { panes.iter().filter_map(|p| p["id"].as_str().map(str::to_owned)).collect() }

/// O servidor diz qual painel está na frente, e ele está na lista: a aba segue o servidor.
pub fn follows_server(ids: &[String], shown: &Option<Option<String>>) -> bool {
    matches!(shown, Some(Some(id)) if ids.contains(id))
}

/// O painel desenhado: o do servidor quando ele diz um da lista; senão a escolha local; senão o último aberto.
pub fn active_pane(ids: &[String], shown: &Option<Option<String>>, local: Option<&str>) -> Option<String> {
    if let Some(Some(id)) = shown.as_ref().filter(|_| follows_server(ids, shown)) { return Some(id.clone()); }
    local.filter(|l| ids.iter().any(|id| id == l)).map(str::to_owned).or_else(|| ids.last().cloned())
}

/// A escolha local depois de um evento novo. Painel que acabou de abrir vai para a frente, como no terminal; fechado o
/// escolhido, fica o vizinho anterior (o seguinte, se não houver anterior); senão ela sobrevive ao redesenho.
pub fn follow_local(prev: &[String], next: &[String], local: Option<&str>) -> Option<String> {
    if next.is_empty() { return None; }
    if let Some(opened) = next.iter().rev().find(|id| !prev.contains(id)) { return Some(opened.clone()); }
    if let Some(local) = local.filter(|l| next.iter().any(|id| id == l)) { return Some(local.to_owned()); }
    let Some(at) = local.and_then(|l| prev.iter().position(|id| id == l)) else { return next.last().cloned() };
    prev[..at].iter().rev().find(|id| next.contains(id)).or_else(|| next.first()).cloned()
}

/// O que fazer com a rolagem da fileira de abas num desenho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabScroll {
    /// Nada a rolar: sem fileira (menos de dois painéis), aba ativa já vista ou fora da lista.
    Idle,
    /// Há aba ativa nova, mas a fileira ainda não tem geometria (primeiro quadro): tentar no quadro seguinte.
    Wait,
    /// Rolar até o índice e marcar a aba como vista.
    To(usize),
}

/// Decide a rolagem da fileira: a aba ativa mudou desde a última vista (abrir, troca pelo servidor, clique, aba ativa
/// fechada) e a fileira já tem geometria. Sem troca não rola, para respeitar a roda do mouse.
pub fn tab_scroll_target(seen: Option<&str>, ids: &[String], active: Option<&str>, laid_out: bool) -> TabScroll {
    let Some(active) = active.filter(|a| ids.len() > 1 && seen != Some(*a)) else { return TabScroll::Idle };
    match ids.iter().position(|id| id == active) {
        Some(_) if !laid_out => TabScroll::Wait,
        Some(ix) => TabScroll::To(ix),
        None => TabScroll::Idle,
    }
}

/// Só uma ação curta pode dividir a linha com o grupo. O cartão de contexto pode ter absorvido o resto.
fn single_action(tree: &Value, replaced: &[String]) -> Option<style::ActionSpec> {
    if tree["type"] != "Box" || own_hover(tree).is_some() || task_card::in_host(tree).is_some() { return None; }
    if let Some(spec) = strip::parse_direct(tree) {
        let mut spec = strip::yield_to_cards(spec, replaced)?;
        if !spec.only_actions() || spec.alert.is_some() || spec.actions.len() != 1 { return None; }
        return spec.actions.pop().filter(|action| !action.label.contains(['\n', '\r']));
    }
    let mut visible = children(tree).iter().filter(|child| !static_hidden(child));
    let only = visible.next()?;
    if visible.next().is_some() { return None; }
    single_action(only, replaced)
}

pub(crate) struct Band {
    pub(crate) body: AnyElement,
    pub(crate) action_width: Option<f32>,
}

/// A largura acompanha idioma e tamanho da fonte. A ação conserva o botão e o clique do mod.
pub(crate) fn band_content(tree: &Value, view: &View, promote_tasks: bool, width: f32, inline: Option<&Window>) -> Option<Band> {
    let cleaned = shown_band(tree, promote_tasks, &view.replaced_strips)?;
    let c = Ctx { site: BAND_SITE, view, place: view.columns, band_width: Some(width), links: Default::default() };
    let action_width = inline.and_then(|window| {
        let action = single_action(&cleaned, &view.replaced_strips)?;
        if action.icon_only { return Some(24.); }
        let mut style = window.text_style();
        style.font_family = theme::ui_font().into();
        style.font_weight = FontWeight::SEMIBOLD;
        let run = style.to_run(action.label.len());
        let size = 12.5 + crate::appearance::get().ui_text_offset as f32;
        let line = window.text_system().shape_line(action.label.into(), px(size), &[run], None);
        // Espaço do ícone, borda e recuos do botão.
        Some(f32::from(line.width).ceil() + 40.)
    });
    Some(Band { body: node(&cleaned, &c, &Spot::root()), action_width })
}

/// Minimizar é uma preferência visual do app; o painel continua aberto no mod.
fn minimize_control(site: &str, view: &View) -> Option<AnyElement> {
    let minimize = view.minimize.clone()?;
    let site = site.to_owned();
    Some(Button::new(SharedString::from(format!("plg-minimize-{site}"))).outline().xsmall()
        .label(crate::i18n::tr("plugin_minimize"))
        .on_click(move |_, window, cx| minimize(&site, window, cx)).into_any_element())
}

/// Largura máxima de uma aba, em células: título maior que isso sai cortado com reticências.
const TAB_MAX_CELLS: f32 = 24.;

/// Abas com rolagem horizontal; a ação de minimizar permanece fora da área rolável.
fn tabs(panes: &[Value], active: &str, view: &View) -> AnyElement {
    let row = div().id("plg-tabs").flex().flex_row().items_center().gap_1().flex_1().min_w_0().overflow_x_scroll().track_scroll(view.tabs_scroll)
        .children(panes.iter().map(|p| {
            let id = p["id"].as_str().unwrap_or("").to_owned();
            let meta = panel::tab_meta(&p["tree"]);
            let title = pane_label(p, meta.as_ref());
            let badge = meta.and_then(|m| m.badge).map(|b| panel::render_tab_badge(&b));
            let on = id == active;
            let tab = div().id(SharedString::from(format!("plg-tab-{id}"))).flex_shrink_0().max_w(px(TAB_MAX_CELLS * CELL_W))
                .flex().flex_row().items_center().gap(px(6.))
                .font_family(theme::ui_font()).text_sm().px_3().py_2().border_b_2()
                .border_color(if on { theme::accent() } else { transparent_black() })
                .when(on, |el| el.text_color(theme::text()).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |el| el.text_color(theme::muted()).cursor_pointer().hover(|el| el.text_color(theme::text()).bg(theme::raised())))
                .child(div().min_w_0().truncate().child(title))
                .children(badge);
            match (!on).then(|| view.show.clone()) {
                Some(show) => tab.on_click(move |_, window, cx| show(&id, window, cx)).into_any_element(),
                None => tab.into_any_element(),
            }
        }));
    div().h(px(44.)).flex_shrink_0().flex().items_center().justify_between().gap_2().px_3().border_b_1().border_color(theme::border())
        .child(row).children(minimize_control(active, view)).into_any_element()
}

/// A altura pertence ao espaço da interface, não ao conteúdo da aba. O corpo rola por dentro.
pub fn panes(panes: &[Value], active: Option<&str>, view: &View, max_h: f32) -> Option<AnyElement> {
    let pane = panes.iter().find(|p| p["id"].as_str() == active)?;
    let id = pane["id"].as_str().unwrap_or("").to_owned();
    // O `/btw` manda o próprio estado: o app o desenha com o tema dele, e a árvore fica para o terminal.
    if id == btw::SITE && pane["data"].is_object() {
        return btw::panel(pane, view, max_h, (panes.len() > 1).then(|| tabs(panes, &id, view)));
    }
    let parsed_panel = panel::parse(&pane["tree"]);
    let header = if panes.len() > 1 { tabs(panes, &id, view) } else {
        div().h(px(44.)).flex_shrink_0().px_3().border_b_1().border_color(theme::border()).flex().items_center().justify_between().gap_2()
            .child(pane_heading(pane, parsed_panel.as_ref()))
            .children(minimize_control(&id, view)).into_any_element()
    };
    let body = pane_body(pane, parsed_panel.as_ref(), &id, view);
    // Recorta o que passa da largura: no gpui, filho maior que a coluna desenha por cima do vizinho.
    Some(div().font_family(theme::ui_font()).text_size(px(13.)).line_height(px(20.)).text_color(theme::text())
        .rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::inset())
        .flex().flex_col().min_h_0().h(px(max_h)).flex_shrink_0().w_full().overflow_hidden()
        .child(header)
        .child(div().id(SharedString::from(format!("plg-body-{id}"))).relative().flex_1().min_h_0().p_4().overflow_y_scroll()
            .when_some(view.body_scrolls.and_then(|scrolls| scrolls.get(&id)), |el, scroll| el.track_scroll(scroll))
            .child(body))
        .into_any_element())
}

/// Título e selo de um painel: os do contrato `hangar:panel:v1` ou da aba, senão o `title` publicado, senão o id.
fn pane_heading(pane: &Value, parsed: Option<&panel::PanelSpec>) -> AnyElement {
    let fallback_meta = parsed.is_none().then(|| panel::tab_meta(&pane["tree"])).flatten();
    let meta = parsed.map(|spec| &spec.tab).or(fallback_meta.as_ref());
    let title = pane_label(pane, meta);
    let badge = meta.and_then(|m| m.badge.as_ref()).map(panel::render_tab_badge);
    div().min_w_0().flex().flex_row().items_center().gap(px(6.))
        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
        .children(badge).into_any_element()
}

/// O conteúdo do painel: o desenho nativo do contrato `hangar:panel:v1` ou a árvore do mod.
fn pane_body(pane: &Value, parsed: Option<&panel::PanelSpec>, id: &str, view: &View) -> AnyElement {
    match parsed {
        Some(spec) => panel::render(spec, id, &pane["tree"], pane["plugin"].as_str(), view),
        None => {
            let c = Ctx { site: id, view, place: pane["columns"].as_f64(), band_width: None, links: Default::default() };
            node(&pane["tree"], &c, &Spot::root())
        }
    }
}

/// Nome do painel: o rótulo da aba do contrato, o `title` publicado ou o id.
pub fn pane_title(pane: &Value) -> String {
    let parsed = panel::parse(&pane["tree"]);
    let fallback = parsed.is_none().then(|| panel::tab_meta(&pane["tree"])).flatten();
    pane_label(pane, parsed.as_ref().map(|spec| &spec.tab).or(fallback.as_ref()))
}

fn pane_label(pane: &Value, meta: Option<&panel::TabMeta>) -> String {
    meta.and_then(|m| m.label.clone())
        .or_else(|| pane["title"].as_str().filter(|t| !t.is_empty()).map(str::to_owned))
        .unwrap_or_else(|| pane["id"].as_str().unwrap_or("").to_owned())
}

/// Um painel inteiro na tela grande do cartão: o mesmo corpo do painel acima do prompt (os botões apertam o mesmo
/// `site`), em escala maior, numa coluna de leitura centrada.
pub fn pane_page(pane: &Value, view: &View, width: f32) -> AnyElement {
    let id = pane["id"].as_str().unwrap_or("").to_owned();
    let parsed = panel::parse(&pane["tree"]);
    // Painel ainda sem conteúdo (só o marcador do engine): diz isso, em vez de uma página em branco.
    let body = if parsed.is_none() && is_empty(&pane["tree"]) {
        div().text_color(theme::muted()).child(crate::i18n::tr("plugin_pane_empty")).into_any_element()
    } else {
        // Largura útil, na escala do painel: a página tira o recuo dos lados e o zoom aumenta cada medida.
        let usable = (width.min(PAGE_WIDE) - 48.) / PAGE_ZOOM;
        panel::with_zoom(PAGE_ZOOM, || match parsed.as_ref() {
            Some(spec) => panel::render_wide(spec, &id, &pane["tree"], pane["plugin"].as_str(), view, usable),
            None => pane_body(pane, None, &id, view),
        })
    };
    // Uma coluna fica na largura de leitura; arrumado em colunas, usa a tela (até o teto de `PAGE_WIDE`).
    let single = parsed.as_ref().is_none_or(|spec| panel::arrange(&spec.blocks, (width.min(PAGE_WIDE) - 48.) / PAGE_ZOOM) == panel::Arrangement::Single);
    let page_width = if single { PAGE_WIDTH } else { PAGE_WIDE };
    div().id(SharedString::from(format!("plg-page-{id}"))).flex_1().min_h_0().overflow_y_scroll()
        .child(div().w_full().max_w(px(page_width)).mx_auto().px_6().pt_5().pb_8()
            .font_family(theme::SANS).text_size(px(13. * PAGE_ZOOM)).line_height(px(20. * PAGE_ZOOM)).text_color(theme::text())
            .flex().flex_col().gap_4()
            .child(body))
        .into_any_element()
}

/// Escala e largura da página da tela grande: texto um pouco maior e linha que ainda se lê sem virar a cabeça.
const PAGE_ZOOM: f32 = 1.15;
const PAGE_WIDTH: f32 = 960.;
/// Teto da página arrumada em colunas: mais largo que isso, as linhas dos registros ficam longas demais.
const PAGE_WIDE: f32 = 2000.;

fn node(v: &Value, c: &Ctx, at: &Spot) -> AnyElement {
    match v {
        Value::String(s) => div().flex_shrink_0().child(s.clone()).into_any_element(),
        Value::Number(n) => div().flex_shrink_0().child(n.to_string()).into_any_element(),
        Value::Object(_) => element(v, c, at),
        _ => div().into_any_element(),
    }
}

fn text_of(v: &Value) -> String { v.as_str().unwrap_or("").to_owned() }

fn children(v: &Value) -> &[Value] { v["children"].as_array().map(Vec::as_slice).unwrap_or(&[]) }

/// Texto direto dos filhos, para rótulos de botão e link.
fn plain(v: &Value) -> String {
    children(v).iter().map(|c| match c { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() }).collect()
}

fn chrome_chevron(open: bool, tint: Hsla) -> AnyElement {
    Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(12.)).text_color(tint).into_any_element()
}

fn is_settings_button(v: &Value) -> bool {
    if v["type"] != "Button" { return false; }
    let label = v["props"]["label"].as_str().map(str::to_owned).unwrap_or_else(|| plain(v));
    label.to_lowercase().split(|c: char| !c.is_alphabetic())
        .any(|word| matches!(word, "config" | "configuração" | "configurações" | "configuracao" | "configuracoes" | "cofinguração"))
}

fn contains_settings_button(v: &Value) -> bool {
    is_settings_button(v) || children(v).iter().any(contains_settings_button)
}

/// O lançador usa o namespace compartilhado pela key e pelos ids, com o título como reserva.
fn captured_pane<'a>(v: &Value, label: &str, panes: &'a [Value], active: Option<&str>) -> Option<&'a Value> {
    if v["props"]["plain"] != true { return None; }
    let title = label.strip_prefix('▸').or_else(|| label.strip_prefix('▾'))?.trim();
    // O conjunto pode ter várias abas: recolher ou restaurar conserva a que está na frente.
    if let Some((_, key)) = control_ref(v, "Button")
        && let Some((namespace, _)) = key.rsplit_once('-')
        && !namespace.is_empty() {
        let prefix = format!("{namespace}-");
        let mut members = panes.iter().filter(|pane| pane["id"].as_str().is_some_and(|id| id.starts_with(&prefix) && id.len() > prefix.len()));
        let mut matching = members.clone().filter(|pane| pane["title"].as_str() == Some(title));
        let named = matching.next().filter(|_| matching.next().is_none());
        if let Some(pane) = members.clone().find(|pane| pane["id"].as_str() == active).or(named).or_else(|| members.next()) {
            return Some(pane);
        }
    }
    let mut matching = panes.iter().filter(|pane| pane["title"].as_str() == Some(title));
    let pane = matching.next()?;
    (matching.next().is_none() && pane["id"].as_str().is_some_and(|id| !id.is_empty())).then_some(pane)
}

fn element(v: &Value, c: &Ctx, at: &Spot) -> AnyElement {
    // Box com `key` é escopo: o hover dele e o dos filhos valem com o ponteiro nele; os outros seguem o de cima.
    let lit = if is_scope(v) { scope_active(c.view.hovered, &c.spot(at)) } else { at.lit };
    let props = hover_props(v, lit);
    let p: &Value = &props;
    match v["type"].as_str().unwrap_or("") {
        "Box" => boxed(v, p, c, at, lit),
        "Text" => text(p, children(v), c, at),
        "Raster" => raster(p),
        "Svg" => svg(p),
        "Markdown" => {
            let source = text_of(&p["text"]);
            // Painel é leitura (a resposta do `/btw`): markdown de verdade. A faixa segue sem as marcações.
            let body = if c.site == BAND_SITE { div().whitespace_normal().child(unmark(&source)).into_any_element() } else {
                gpui_kit::component::text::TextView::markdown(SharedString::from(format!("plg-md-{}", c.spot(at))), source)
                    .selectable(true).scrollable(false).into_any_element()
            };
            div().w_full().min_w_0().when(p["dimColor"] == true, |el| el.opacity(0.6)).child(body).into_any_element()
        }
        "Code" => div().font_family(theme::MONO).text_size(px(TEXT_PX)).line_height(px(CELL_H))
            .whitespace_normal().text_color(theme::muted()).child(text_of(&p["source"])).into_any_element(),
        "Link" => {
            let label = Some(text_of(&p["label"])).filter(|s| !s.is_empty()).unwrap_or_else(|| plain(v));
            let shown = if label.is_empty() { text_of(&p["href"]) } else { label };
            let base = div().text_color(theme::accent_text()).underline();
            match safe_href(&p["href"]) {
                Some(href) => {
                    let n = c.links.get();
                    c.links.set(n + 1);
                    base.id(SharedString::from(format!("lnk-{}-{n}", c.site))).cursor_pointer()
                        .on_click(move |_, _, cx| cx.open_url(&href)).child(shown).into_any_element()
                }
                None => base.child(shown).into_any_element(),
            }
        }
        "Button" => {
            let label = Some(text_of(&p["label"])).filter(|s| !s.is_empty()).unwrap_or_else(|| plain(v));
            if c.site == BAND_SITE && let Some(pane) = captured_pane(v, &label, c.view.panes, c.view.active.as_deref()) {
                let site = pane["id"].as_str().unwrap().to_owned();
                let expanded = c.view.expanded && c.view.active.as_deref() == Some(site.as_str());
                let title = label['▸'.len_utf8()..].trim().to_owned();
                let tip = label.clone();
                let toggle = c.view.toggle.clone();
                let chevron = chrome_chevron(expanded, if expanded { theme::accent_text() } else { theme::muted() });
                return div().id(SharedString::from(format!("plg-open-{site}"))).flex_shrink_0().cursor_pointer()
                    .focusable().tab_stop(true).role(Role::Button)
                    .flex().items_center().gap(px(4.)).h(px(24.)).px(px(8.)).rounded(px(6.)).border_1()
                    .font_family(theme::ui_font()).text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM)
                    .when(expanded, |el| el.bg(theme::accent_dim()).border_color(theme::accent().alpha(0.45)).text_color(theme::accent_text()))
                    .when(!expanded, |el| el.bg(theme::raised()).border_color(theme::border()).text_color(theme::text()))
                    .hover(|el| el.bg(theme::hover()).border_color(theme::accent()))
                    .focus_visible(|el| el.border_color(theme::accent()))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(move |_, window, cx| toggle(&site, window, cx))
                    .child(chevron).child(title).into_any_element();
            }
            let settings = is_settings_button(v);
            let is_plain = p["plain"] == true && !settings;
            let in_band = c.site == BAND_SITE;
            let chevron_label = label.strip_prefix('▸').map(|s| (false, s.trim().to_owned()))
                .or_else(|| label.strip_prefix('▾').map(|s| (true, s.trim().to_owned())));
            let has_explicit_color = color(&p["color"]).is_some() || color(&p["backgroundColor"]).is_some();
            let ghost_plain = is_plain && (!in_band || p["dimColor"] == true);
            let pill_plain = is_plain && !ghost_plain;
            let content = if settings {
                Icon::new(IconName::Settings).size(px(14.)).text_color(theme::muted()).into_any_element()
            } else if let Some((open, text_part)) = chevron_label.filter(|(_, s)| !s.is_empty()) {
                div().flex().items_center().gap(px(4.))
                    .child(chrome_chevron(open, color(&p["color"]).unwrap_or_else(theme::muted)))
                    .child(text_part).into_any_element()
            } else {
                div().child(label.clone()).into_any_element()
            };
            let base = div().flex_shrink_0().font_family(theme::ui_font()).text_size(px(12.)).line_height(px(16.))
                .flex().items_center().justify_center()
                .when(settings, |el| el.h(px(24.)).px(px(6.)).rounded(px(6.)).border_1().border_color(theme::border()).bg(theme::raised()))
                .when(!is_plain && !settings, |el| el.h(px(26.)).px(px(10.)).rounded(px(7.)).font_weight(FontWeight::MEDIUM)
                    .border_1().border_color(theme::border()).bg(theme::raised()))
                .when(pill_plain && !has_explicit_color, |el| el.h(px(24.)).px(px(8.)).rounded(px(6.)).font_weight(FontWeight::MEDIUM)
                    .border_1().border_color(theme::border()).bg(theme::raised()))
                .when(pill_plain && has_explicit_color, |el| el.h(px(24.)).px(px(8.)).rounded(px(6.)).font_weight(FontWeight::MEDIUM)
                    .border_1().border_color(theme::border().alpha(0.6)).bg(theme::raised().alpha(0.6)))
                .when(ghost_plain, |el| el.h(px(24.)).px(px(6.)).rounded(px(6.)))
                .when(p["dimColor"] == true, |el| el.opacity(0.65))
                .when(p["variant"] == "primary", |el| el.bg(theme::accent()).text_color(theme::on_accent()).border_color(theme::accent()))
                // Estilo do rótulo como no web, das props ou do `hover` do escopo; o fundo vence o da pílula.
                .when_some(color(&p["color"]), |el, fg| el.text_color(fg))
                .when_some(color(&p["backgroundColor"]), |el, bg| el.bg(bg))
                .when(p["bold"] == true, |el| el.font_weight(FontWeight::BOLD))
                .when(p["italic"] == true, |el| el.italic())
                .when(p["underline"] == true, |el| el.underline())
                .when(p["strikethrough"] == true, |el| el.line_through());
            let is_primary = p["variant"] == "primary";
            let has_explicit_bg = color(&p["backgroundColor"]).is_some();
            match (button_control(v), c.view.press.clone()) {
                (Some(button), Some(press)) => {
                    let site = c.site.to_owned();
                    base.id(SharedString::from(format!("plg-{site}-{}-{}", button.plugin, button.key))).cursor_pointer()
                        .hover(move |el| if ghost_plain {
                            el.bg(theme::hover()).text_color(theme::text())
                        } else if is_primary {
                            el.opacity(0.9).border_color(theme::accent_text())
                        } else if has_explicit_bg {
                            el.opacity(0.9).border_color(theme::accent())
                        } else {
                            el.bg(theme::hover()).border_color(theme::accent())
                        })
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx))
                        .on_click(move |_, window, cx| press(&site, &button, window, cx))
                        .child(content).into_any_element()
                }
                _ => base.child(content).into_any_element(),
            }
        }
        "Input" => field(v, p, c),
        "Image" => div().text_color(theme::muted()).child(text_of(&p["alt"])).into_any_element(),
        _ => div().flex().children(children(v).iter().enumerate().map(|(i, k)| node(k, c, &at.child(i, lit)))).into_any_element(),
    }
}

/// Largura mínima e base do campo, em pixels: as do web (`min-width: 12ch`, `flex: 1 1 16ch`) em células.
fn field_width() -> (f32, f32) { (12. * CELL_W, 16. * CELL_W) }

/// O que o campo desabilitado de um `Input` sem `key` mostra: o valor desenhado, ou o texto de ajuda (`true`, em cor
/// apagada) quando o valor é vazio.
fn keyless_text(p: &Value) -> (String, bool) {
    let value = text_of(&p["value"]);
    if value.is_empty() { (text_of(&p["placeholder"]), true) } else { (value, false) }
}

/// `Input` de mod: rótulo, campo e rótulo de envio. Sem `submit` (sessão com terminal, servidor que não diz a fonte ou só
/// leitura) o campo fica desabilitado, com a dica de digitar no terminal; sem `key`, desabilitado e sem a dica.
fn field(v: &Value, p: &Value, c: &Ctx) -> AnyElement {
    let label = text_of(&p["label"]);
    let control = control_ref(v, "Input");
    // Sem `min_w_0`: a linha não fica menor que rótulo, campo mínimo e envio. Encolhida, os filhos dela saíam por cima
    // dos vizinhos; assim, numa faixa estreita a linha passa da borda e o lugar a recorta.
    let row = div().flex().flex_row().items_center().gap_2()
        .when(!label.is_empty(), |el| el.child(div().flex_shrink_0().child(label)));
    let (min, basis) = field_width();
    let Some(state) = control.and_then(|(plugin, key)| c.view.fields.get(&id_of(c.site, plugin, key))) else {
        // `Input` sem `key` ou sem mod: não há o que mandar ao mod em nenhuma sessão, e o campo fica desabilitado, sem a
        // dica do terminal, como no web. (Com os dois o campo já existe aqui: o app o cria antes de desenhar a faixa e os
        // painéis.)
        let (text, hint) = keyless_text(p);
        return row.child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(basis)).min_w(px(min)).px(px(CELL_W / 2.))
            .rounded(px(4.)).border_1().border_color(theme::border()).bg(theme::raised()).opacity(0.6)
            .overflow_hidden().whitespace_nowrap().when(hint, |el| el.text_color(theme::muted())).child(text))
            .into_any_element();
    };
    let typing = c.view.submit.clone().zip(control.map(|(plugin, key)| Control { plugin: plugin.to_owned(), key: key.to_owned() }));
    // Sem largura mínima o campo ficava com 18 px (só o enfeite) numa linha com textos ao lado, e o clique caía no
    // enfeite, que tem foco próprio: o anel acendia, mas o texto não recebia a digitação.
    let row = row.child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(basis)).min_w(px(min))
        .child(Input::new(&state.state).small().disabled(typing.is_none())));
    match typing {
        Some((submit, field)) => {
            let site = c.site.to_owned();
            let send = Some(text_of(&p["submitLabel"])).filter(|s| !s.is_empty())
                .unwrap_or_else(|| crate::i18n::tr_shared("plugin_input_enviar", &[]));
            row.child(div().id(SharedString::from(format!("plg-enviar-{site}-{}-{}", field.plugin, field.key))).flex_shrink_0().cursor_pointer()
                .px(px(CELL_W)).rounded(px(4.)).bg(theme::raised()).child(send)
                // Sem isto, o `mousedown` passa o foco à raiz da janela, o campo perde o foco antes do clique, e o
                // redesenho do blur poria o valor pendente do mod no campo: o envio mandaria esse valor, não o digitado.
                // Com o foco no campo, o envio pelo rótulo segue o mesmo caminho do Enter.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, window, cx| submit(&site, &field, window, cx))).into_any_element()
        }
        None => div().flex().flex_col().child(row)
            .child(div().text_color(theme::muted()).whitespace_normal().child(crate::i18n::tr_shared("plugin_input_no_terminal", &[])))
            .into_any_element(),
    }
}

/// `width` em colunas que alcança a largura do lugar ocupa o lugar inteiro: o mod desenhou para a coluna do terminal, e
/// o app pode ser mais largo. Menor continua teto. Sem a largura do lugar (servidor antigo), sempre teto.
pub fn fills_place(width: Option<f64>, place: Option<f64>) -> bool {
    matches!((width, place), (Some(w), Some(p)) if p > 0. && w >= p)
}

fn cols(v: &Value) -> Option<f32> { v.as_f64().map(|n| n as f32 * CELL_W) }
fn lines(v: &Value) -> Option<f32> { v.as_f64().map(|n| n as f32 * CELL_H) }

/// O primeiro número entre as chaves, na ordem: a mais específica vence (`paddingLeft` > `paddingX` > `padding`).
fn first(p: &Value, keys: &[&str]) -> Value { keys.iter().map(|k| p[*k].clone()).find(Value::is_number).unwrap_or(Value::Null) }

/// Fundo do `Box`: a cor do mod, ou, no cartão `absolute` sem cor, o fundo opaco do lugar (`place`). No terminal as
/// células do cartão substituem as de baixo; sem fundo, o texto dele e o da linha se embaralham.
fn box_background(p: &Value, place: Hsla) -> Option<Hsla> {
    color(&p["backgroundColor"]).or_else(|| (p["position"] == "absolute").then_some(place))
}

/// Na faixa do GitHub, só o título entre o número e os indicadores pode ganhar a linha de baixo.
/// Se o mod mudar de forma ou usar controles no título, vale a árvore original.
fn pull_request_title(header: &Value) -> Option<String> {
    if header["props"]["key"] != "cab" { return None; }
    let [left, right] = children(header) else { return None; };
    let [toggle, number, title, ..] = children(left) else { return None; };
    let (plugin, "alternar") = control_ref(toggle, "Button")? else { return None; };
    if number["type"] != "Text" || title["type"] != "Box"
        || !children(right).iter().any(|k| control_ref(k, "Button") == Some((plugin, "abrir-pr"))) { return None; }
    let [text] = children(title) else { return None; };
    if text["type"] != "Text" || text["props"]["wrap"] != "truncate-end" { return None; }
    plain_deep(children(text)).filter(|t| !t.is_empty())
}

fn compact_pull_request(header: &Value, title: String, c: &Ctx, at: &Spot, lit: bool) -> AnyElement {
    let left = at.child(0, lit);
    let mut row = div().w_full().flex().flex_wrap().items_center().gap(px(6.)).gap_y(px(2.));
    for (index, item) in children(&children(header)[0]).iter().enumerate() {
        if index == 2 { continue; }
        if index == 1 { row = row.child(node(item, c, &left.child(index, lit))).child(div().flex_1()); }
        else { row = row.child(node(item, c, &left.child(index, lit))); }
    }
    row = row.child(node(&children(header)[1], c, &at.child(1, lit)));
    div().w_full().min_w_0().flex().flex_col().gap(px(2.)).child(row)
        .child(div().pl(px(24.)).min_w_0().whitespace_normal().text_color(theme::muted()).child(title))
        .into_any_element()
}

/// `Box` do Ink em flexbox do gpui. O padrão do Ink é linha, não coluna.
fn boxed(v: &Value, p: &Value, c: &Ctx, at: &Spot, lit: bool) -> AnyElement {
    if p["display"] == "none" { return div().into_any_element(); }
    // Com a lista de tarefas oculta na Aparência, o mod fica com as linhas dele, como no `hangar:tasks:v1`.
    if c.site == BAND_SITE && crate::appearance::get().task_list && let Some(card) = task_card::in_host(v) {
        return task_card::render(&card, c.view, c.band_width);
    }
    if c.band_width.is_some_and(|width| width < 540.) && let Some(title) = pull_request_title(v) {
        return compact_pull_request(v, title, c, at, lit);
    }
    if c.site == BAND_SITE && let Some(spec) = strip::parse_direct(v) {
        return match strip::yield_to_cards(spec, &c.view.replaced_strips) {
            Some(spec) => strip::render(&spec, v, c.view, &c.spot(at)),
            None => div().into_any_element(),
        };
    }
    let kids = children(v);
    let has_raster = raster_row(v).is_some();
    let mut el = div().flex().min_w_0()
        .when(has_raster, |el| el.font_family(theme::MONO).text_size(px(TEXT_PX)).line_height(px(CELL_H)));
    el = match p["flexDirection"].as_str() {
        Some("column") => el.flex_col(),
        Some("column-reverse") => el.flex_col_reverse(),
        Some("row-reverse") => el.flex_row_reverse(),
        _ => el.flex_row(),
    };
    el = match p["justifyContent"].as_str() {
        Some("space-between") => el.justify_between(),
        Some("space-around") => el.justify_around(),
        Some("space-evenly") => el.justify_evenly(),
        Some("center") => el.justify_center(),
        Some("flex-end") => el.justify_end(),
        _ => el,
    };
    let row_dir = matches!(p["flexDirection"].as_str(), None | Some("row" | "row-reverse"));
    el = match p["alignItems"].as_str() {
        Some("center") => el.items_center(),
        Some("flex-end") => el.items_end(),
        Some("flex-start") => el.items_start(),
        _ if c.site == BAND_SITE && row_dir && !has_raster => el.items_center(),
        _ => el,
    };
    if let Some(g) = p["flexGrow"].as_f64() { el = el.flex_grow(g as f32); }
    if p["flexWrap"] == "wrap" { el = el.flex_wrap(); }
    // Largura fixa do terminal vira teto (a coluna da conversa pode ser mais estreita que o pane), salvo quando ela
    // alcança a largura do lugar: aí o mod quis a linha inteira.
    if let Some(w) = cols(&p["width"]) {
        el = if fills_place(p["width"].as_f64(), c.place) { el.w_full() } else { el.w_full().max_w(px(w)) };
    }
    if let Some(w) = cols(&p["minWidth"]) { el = el.min_w(px(w)); }
    let strip_column = c.site == BAND_SITE
        && matches!(p["flexDirection"].as_str(), Some("column" | "column-reverse"))
        && kids.iter().any(|k| strip::parse_direct(k).is_some());
    let visible_kids = kids.iter().filter(|k| !static_hidden(k)).count();
    if let Some(g) = cols(&first(p, &["columnGap", "gap"])) { el = el.gap_x(px(g)); }
    if let Some(g) = lines(&first(p, &["rowGap", "gap"])) {
        el = el.gap_y(px(g));
    } else if strip_column && visible_kids > 1 {
        el = el.gap_y(px(8.));
    }
    if let Some(v) = lines(&first(p, &["paddingTop", "paddingY", "padding"])) { el = el.pt(px(v)); }
    if let Some(v) = lines(&first(p, &["paddingBottom", "paddingY", "padding"])) { el = el.pb(px(v)); }
    if let Some(v) = cols(&first(p, &["paddingLeft", "paddingX", "padding"])) { el = el.pl(px(v)); }
    if let Some(v) = cols(&first(p, &["paddingRight", "paddingX", "padding"])) { el = el.pr(px(v)); }
    if let Some(v) = lines(&first(p, &["marginTop", "marginY", "margin"])) { el = el.mt(px(v)); }
    if let Some(v) = lines(&first(p, &["marginBottom", "marginY", "margin"])) { el = el.mb(px(v)); }
    if let Some(v) = cols(&first(p, &["marginLeft", "marginX", "margin"])) { el = el.ml(px(v)); }
    if let Some(v) = cols(&first(p, &["marginRight", "marginX", "margin"])) { el = el.mr(px(v)); }
    // O fundo do lugar, opaco: com o vidro o `inset` fica translúcido, e a linha de baixo atravessaria o cartão.
    if let Some(c) = box_background(p, theme::inset().alpha(1.)) { el = el.bg(c); }
    if p["borderStyle"].is_string() && !(c.site == BAND_SITE && borderless_in_band(p)) {
        el = el.border_1().rounded(px(4.)).border_color(color(&p["borderColor"]).unwrap_or_else(theme::border));
    }
    if p["overflow"] == "hidden" { el = el.overflow_hidden(); }
    // `absolute` sai do fluxo; deslocamento em células, negativo permitido.
    let absolute = p["position"] == "absolute";
    if absolute {
        // Por cima, o cartão fica com o ponteiro, como o `z-index` do web: hover e clique não chegam ao que está embaixo
        // (o escopo dono segue aceso pelo id do cartão). A rolagem passa.
        el = el.absolute().block_mouse_except_scroll();
        if let Some(n) = lines(&p["top"]) { el = el.top(px(n)); }
        if let Some(n) = lines(&p["bottom"]) { el = el.bottom(px(n)); }
        if let Some(n) = cols(&p["left"]) { el = el.left(px(n)); }
        if let Some(n) = cols(&p["right"]) { el = el.right(px(n)); }
    }
    // Linha de texto logo abaixo de um Raster (os rótulos sob os traços da barra de progresso)
    // segue a escala dele; sem isso o Raster cabe na coluna estreita e os rótulos saem do lugar.
    // Linha com hover fica no desenho comum, o único que aplica o hover.
    let el = el.children(kids.iter().enumerate().filter_map(|(i, k)| {
        if strip_column && static_hidden(k) {
            return None;
        }
        let at = at.child(i, lit);
        let child = match i.checked_sub(1).filter(|_| text_row(k) && !wants_hover(k)).and_then(|j| raster_row(&kids[j])) {
            Some(frame) => aligned_row(k, frame, c, &at),
            None => node(k, c, &at),
        };
        let row = matches!(p["flexDirection"].as_str(), None | Some("row"));
        Some(if c.site == BAND_SITE && row && i > 0 && contains_settings_button(k) {
            div().ml_auto().flex().flex_shrink_0().child(child).into_any_element()
        } else { child })
    }));
    // Escopo e cartão absoluto avisam o app do ponteiro: o cartão conta como parte do escopo que o contém.
    let id = c.spot(at);
    let el = match c.view.hover.clone().filter(|_| absolute || (is_scope(v) && wants_hover(v))) {
        Some(hover) => el.id(SharedString::from(format!("plg-hv-{id}")))
            .on_hover(move |on, window, cx| hover(&id, *on, window, cx)).into_any_element(),
        None => el.into_any_element(),
    };
    if absolute { OnTop::new(el).into_any_element() } else { el }
}

/// Props do `Box` que o `boxed` desenha e o molde do Raster não reproduz: com qualquer uma, a
/// linha segue o desenho comum em vez de perder o recuo, o espaçamento ou o fundo.
const BOX_LAYOUT: &[&str] = &[
    "justifyContent", "alignItems", "flexGrow", "flexWrap", "width", "minWidth", "gap", "columnGap", "rowGap",
    "padding", "paddingX", "paddingY", "paddingTop", "paddingBottom", "paddingLeft", "paddingRight",
    "margin", "marginX", "marginY", "marginTop", "marginBottom", "marginLeft", "marginRight",
    "backgroundColor", "borderStyle", "overflow", "position",
];

/// `Box` em linha sem nada além dos filhos: cada filho ocupa as suas células, como no terminal.
fn plain_row(v: &Value) -> bool {
    let p = &v["props"];
    v["type"] == "Box" && matches!(p["flexDirection"].as_str(), None | Some("row"))
        && BOX_LAYOUT.iter().all(|k| p[*k].is_null()) && p["display"] != "none"
        && !children(v).is_empty()
}

/// Texto de um `Text` sem corte e sem texto aninhado, o único que se mede em células.
fn flat_text(v: &Value) -> Option<String> {
    let flat = v["type"] == "Text" && !v["props"]["wrap"].is_string()
        && children(v).iter().all(|k| k.is_string() || k.is_number());
    flat.then(|| plain(v))
}

fn text_cells(v: &Value) -> Option<usize> { flat_text(v).map(|t| t.chars().count()) }

fn text_row(v: &Value) -> bool { plain_row(v) && children(v).iter().all(|k| flat_text(k).is_some()) }

/// Molde de uma linha com Raster: células de texto antes, colunas do Raster e o texto depois.
struct RasterFrame<'a> { before: usize, columns: usize, after: &'a [Value] }

fn raster_row(v: &Value) -> Option<RasterFrame<'_>> {
    if !plain_row(v) { return None; }
    let kids = children(v);
    let at = kids.iter().position(|k| k["type"] == "Raster")?;
    let (before, after) = (&kids[..at], &kids[at + 1..]);
    if after.iter().any(|k| flat_text(k).is_none()) { return None; }
    let columns = kids[at]["props"]["columns"].as_u64().filter(|&n| n > 0)? as usize;
    Some(RasterFrame { before: before.iter().map(text_cells).sum::<Option<usize>>()?, columns, after })
}

/// Trilho do Raster: ocupa o que sobra da linha até a largura natural das colunas. O Raster e a
/// linha alinhada a ele usam o mesmo, para encolherem juntos.
fn raster_track(columns: usize) -> Div {
    div().flex().flex_basis(px(0.)).flex_grow(1.).min_w_0().max_w(px(columns as f32 * CELL_W))
}

/// Monta a linha de texto no molde do Raster de cima: o começo com a largura natural, o trecho
/// sob o Raster na mesma escala dele e, no fim, o texto de depois invisível, só para ocupar o
/// mesmo espaço. No trecho escalado cada palavra corta onde começa a próxima, não antes.
fn aligned_row(row: &Value, frame: RasterFrame, c: &Ctx, at: &Spot) -> AnyElement {
    let piece = |k: &Value, t: &[char]| text(&k["props"], &[Value::from(t.iter().collect::<String>())], c, at);
    let (mut head, mut words): (Vec<AnyElement>, Vec<(Vec<AnyElement>, usize)>) = (Vec::new(), Vec::new());
    let mut seen = 0;
    for k in children(row) {
        let chars: Vec<char> = plain(k).chars().collect();
        let cut = frame.before.saturating_sub(seen).min(chars.len());
        seen += chars.len();
        if cut > 0 { head.push(piece(k, &chars[..cut])); }
        let rest = &chars[cut..];
        if rest.is_empty() { continue; }
        match words.last_mut() {
            Some((els, cells)) if rest.iter().all(|ch| ch.is_whitespace()) => { els.push(piece(k, rest)); *cells += rest.len(); }
            _ => words.push((vec![piece(k, rest)], rest.len())),
        }
    }
    let last = words.len().saturating_sub(1);
    let scaled = raster_track(frame.columns).flex_row()
        .children(words.into_iter().enumerate().map(|(i, (els, cells))| {
            div().flex().flex_row().flex_shrink_0().whitespace_nowrap().w(relative(cells as f32 / frame.columns as f32))
                .when(i < last, |el| el.overflow_hidden())
                .children(els)
        }));
    div().font_family(theme::MONO).text_size(px(TEXT_PX)).line_height(px(CELL_H)).flex().flex_row().min_w_0()
        .children(head)
        .child(scaled)
        .child(div().flex().flex_row().flex_shrink_0().opacity(0.).children(frame.after.iter().enumerate().map(|(i, n)| node(n, c, &at.child(i, at.lit)))))
        .into_any_element()
}

/// `Text` do Ink: cor, ênfase e corte. `dimColor` é opacidade, como no terminal.
fn text(p: &Value, kids: &[Value], c: &Ctx, at: &Spot) -> AnyElement {
    let fg = color(&p["color"]);
    let bg = color(&p["backgroundColor"]);
    let (fg, bg) = if p["inverse"] == true { (bg.or(Some(theme::background())), fg.or(Some(theme::text()))) } else { (fg, bg) };
    let truncate = p["wrap"].as_str().is_some_and(|w| w.starts_with("truncate") || w == "end" || w == "middle");
    // Texto dentro de texto vira trechos lado a lado: o gpui não tem span em linha.
    let el = div().flex().flex_row().min_w_0()
        .when(!truncate, |el| el.flex_shrink_0())
        .when_some(fg, |el, c| el.text_color(c))
        .when_some(bg, |el, c| el.bg(c))
        .when(p["bold"] == true, |el| el.font_weight(FontWeight::BOLD))
        .when(p["italic"] == true, |el| el.italic())
        .when(p["underline"] == true, |el| el.underline())
        .when(p["strikethrough"] == true, |el| el.line_through())
        .when(p["dimColor"] == true, |el| el.opacity(0.6))
        .when(truncate, |el| el.overflow_hidden().whitespace_nowrap());
    // Juntar em texto puro tiraria o clique de link e botão: com eles, a linha cortada só recorta, sem reticências.
    if let Some(text) = truncate.then(|| plain_deep(kids)).flatten() {
        return el.child(div().truncate().child(text)).into_any_element();
    }
    if !truncate && kids.iter().all(|kid| kid.is_string() || kid.is_number()) {
        return el.child(div().min_w_0().child(plain_deep(kids).unwrap_or_default())).into_any_element();
    }
    el.children(kids.iter().enumerate().map(|(i, k)| node(k, c, &at.child(i, at.lit)))).into_any_element()
}

/// Texto de uma subárvore inteira, para o corte com reticências que o gpui só faz num texto só; `None` quando ela tem
/// algo que se clica.
fn plain_deep(kids: &[Value]) -> Option<String> {
    kids.iter().map(|c| match c {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(_) if matches!(c["type"].as_str(), Some("Link" | "Button")) => None,
        Value::Object(_) => plain_deep(children(c)),
        _ => Some(String::new()),
    }).collect()
}

/// Células do `Raster`: base64 de triplas u32 little-endian `[código, frente, fundo]`, por linha.
/// Vizinhas da mesma cor viram um trecho só. O Raster vem com a largura do pane do terminal: em
/// coluna mais estreita cada trecho encolhe na proporção das suas células, sem rolar de lado.
fn raster(p: &Value) -> AnyElement {
    let columns = p["columns"].as_u64().unwrap_or(0) as usize;
    let mut grid = raster_track(columns).font_family(theme::MONO).text_size(px(TEXT_PX)).line_height(px(CELL_H)).flex_col();
    for runs in raster_runs(p) {
        grid = grid.child(div().flex().flex_row().w_full().min_w_0().whitespace_nowrap().children(runs.into_iter().map(|(t, fg, bg)| {
            div().flex_basis(px(0.)).flex_grow(t.chars().count() as f32).flex_shrink(1.).min_w_0().overflow_hidden()
                .when_some(fg, |el, c| el.text_color(c)).when_some(bg, |el, c| el.bg(c)).child(t)
        })));
    }
    grid.into_any_element()
}

type Run = (String, Option<Hsla>, Option<Hsla>);

/// Trechos de cada linha do Raster. `rows` vem do mod: sem o teto pelos bytes que chegaram, um
/// número enorme prende a thread de desenho criando linha vazia.
fn raster_runs(p: &Value) -> Vec<Vec<Run>> {
    use base64::Engine as _;
    let columns = p["columns"].as_u64().unwrap_or(0) as usize;
    let bytes = base64::engine::general_purpose::STANDARD.decode(p["cells"].as_str().unwrap_or("")).unwrap_or_default();
    let cells = bytes.len() / 12;
    let rows = if columns == 0 { 0 } else { (p["rows"].as_u64().unwrap_or(0) as usize).min(cells.div_ceil(columns)) };
    let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    (0..rows).map(|r| {
        let mut runs: Vec<Run> = Vec::new();
        for i in (r * columns..).take(columns).take_while(|&i| i < cells) {
            let at = i * 12;
            let ch = char::from_u32(word(at)).filter(|c| !c.is_control()).unwrap_or(' ');
            let (fg, bg) = (cell_color(word(at + 4)), cell_color(word(at + 8)));
            match runs.last_mut() {
                Some(run) if run.1 == fg && run.2 == bg => run.0.push(ch),
                _ => runs.push((ch.to_string(), fg, bg)),
            }
        }
        runs
    }).collect()
}

/// Bit 24 sozinho é a cor padrão do terminal; o resto é 0x00RRGGBB.
fn cell_color(v: u32) -> Option<Hsla> { (v & 0x0100_0000 == 0).then(|| rgb(v & 0x00ff_ffff).into()) }

/// O SVG vira imagem; as animações de CSS dele ficam paradas no primeiro quadro.
fn svg(p: &Value) -> AnyElement {
    let source = text_of(&p["source"]);
    if source.is_empty() { return div().into_any_element(); }
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, source.into_bytes()));
    let mut el = img(image).max_w_full();
    if let Some(w) = p["width"].as_f64() { el = el.w(px(w as f32)); }
    if let Some(h) = p["height"].as_f64() { el = el.h(px(h as f32)); }
    el.into_any_element()
}

/// Cor de um `Text`/`Box`: `#rrggbb` ou nome do Ink, no tom do terminal.
fn color(v: &Value) -> Option<Hsla> {
    let name = v.as_str()?;
    if let Some(hex) = name.strip_prefix('#') {
        let hex = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_owned() };
        return u32::from_str_radix(&hex, 16).ok().map(|n| rgb(n).into());
    }
    let value = match name {
        "black" => 0x000000, "red" => 0xcd3131, "green" => 0x0dbc79, "yellow" => 0xe5e510,
        "blue" => 0x2472c8, "magenta" => 0xbc3fbc, "cyan" => 0x11a8cd, "white" => 0xe5e5e5,
        "gray" | "grey" => 0x808080, "blackBright" => 0x666666, "redBright" => 0xf14c4c,
        "greenBright" => 0x23d18b, "yellowBright" => 0xf5f543, "blueBright" => 0x3b8eea,
        "magentaBright" => 0xd670d6, "cyanBright" => 0x29b8db, "whiteBright" => 0xffffff,
        _ => return None,
    };
    Some(rgb(value).into())
}

/// Markdown de mod na faixa, sem as marcações: o nativo não abre um leitor de markdown para uma faixa.
fn unmark(text: &str) -> String {
    text.lines().map(|l| l.trim_start_matches('#').trim_start().replace("**", "").replace("__", "").replace('`', ""))
        .collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn extract_task_lists_and_strip_hosts_preserve_sibling_mods_and_invalid_fallbacks() {
        let payload = json!({
            "lists": [{
                "id": "work",
                "title": "Revisão",
                "status": "in_progress",
                "note": "aguardando build",
                "steps": [
                    { "id": "s1", "title": "Ler diff", "status": "completed", "group": "Preparo" },
                    { "id": "s2", "title": "Rodar testes", "status": "in_progress" },
                    { "id": "s3", "title": "Abrir PR", "status": "pending" }
                ]
            }]
        });
        let tasks_host = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, payload), "display": "none" } },
                { "type": "Text", "children": ["fallback terminal"] }
            ]
        });
        let sibling = json!({
            "type": "Box",
            "props": { "flexDirection": "row" },
            "children": [{ "type": "Button", "props": { "plain": true, "label": "Configuração" } }]
        });
        let combined = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [tasks_host.clone(), sibling.clone()]
        });

        let extracted = super::extract_task_lists(&combined);
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].id, "work");
        assert_eq!(extracted[0].title, "Revisão");
        assert_eq!(extracted[0].note.as_deref(), Some("aguardando build"));
        assert_eq!(extracted[0].tasks.len(), 3);
        assert_eq!(extracted[0].tasks[0].description, "Preparo");
        assert_eq!(extracted[0].tasks[0].status, crate::conversation::TaskStatus::Completed);
        assert_eq!(extracted[0].tasks[1].status, crate::conversation::TaskStatus::InProgress);
        assert_eq!(extracted[0].tasks[2].status, crate::conversation::TaskStatus::Pending);

        // Quando há outro mod na faixa, só o bloco de tarefas sai; o irmão permanece intacto.
        let stripped = super::strip_task_hosts(&combined).expect("irmão deve permanecer na faixa");
        assert_eq!(stripped["children"], json!([sibling]));

        // Quando só há o bloco de tarefas, a faixa inteira fica vazia (sem caixa vazia acima do prompt).
        assert!(super::strip_task_hosts(&tasks_host).is_none());

        // Marcador com JSON inválido não extrai nem suprime o fallback visual do mod.
        let invalid = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}not-json", super::TASKS_META_PREFIX), "display": "none" } },
                { "type": "Text", "children": ["fallback intacto"] }
            ]
        });
        assert!(super::extract_task_lists(&invalid).is_empty());
        assert_eq!(super::strip_task_hosts(&invalid), Some(invalid));

        // Filhos String e Number diretos dentro de Box continuam preservados na faixa.
        let direct_text_box = json!({
            "type": "Box",
            "props": { "flexDirection": "row" },
            "children": ["Build ", 42]
        });
        assert_eq!(super::strip_task_hosts(&direct_text_box), Some(direct_text_box));

        // Marcador válido com lista vazia (multi-lista ou lista única) não deixa moldura vazia na faixa.
        let empty_lists = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, json!({"lists": []})), "display": "none" } }
            ]
        });
        assert!(super::extract_task_lists(&empty_lists).is_empty());
        assert!(super::strip_task_hosts(&empty_lists).is_none());

        let empty_single = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, json!({"id": "work", "steps": []})), "display": "none" } }
            ]
        });
        assert!(super::extract_task_lists(&empty_single).is_empty());
        assert!(super::strip_task_hosts(&empty_single).is_none());

        // IDs com `:` ou `#` são sanitizados e IDs ausentes ou repetidos entre mods e entre passos são desambiguados.
        let dup_mods = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                {
                    "type": "Box",
                    "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, json!({
                        "lists": [
                            { "title": "A", "steps": [{ "id": "x", "title": "Um", "status": "pending" }, { "id": "x", "title": "Dois", "status": "in_progress" }] },
                            { "id": "pm:shared#1", "title": "B", "steps": [{ "title": "Três", "status": "completed" }] }
                        ]
                    })), "display": "none" }
                },
                {
                    "type": "Box",
                    "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, json!({
                        "lists": [
                            { "title": "C", "steps": [{ "title": "Quatro", "status": "pending" }] },
                            { "id": "pm:shared#1", "title": "D", "steps": [{ "title": "Cinco", "status": "pending" }] }
                        ]
                    })), "display": "none" }
                }
            ]
        });
        let lists = super::extract_task_lists(&dup_mods);
        let ids: Vec<&str> = lists.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, vec!["list-0", "pm-shared-1", "list-1", "pm-shared-1-2"]);
        let step_keys: Vec<&str> = lists[0].tasks.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(step_keys, vec!["x", "x-2"]);
    }

    #[test]
    fn project_launcher_uses_its_pane_namespace_and_keeps_the_active_tab() {
        let launcher = serde_json::json!({"type": "Button", "props": {"plain": true, "key": "project-open"},
            "press": {"plugin": "example"}});
        let panes = vec![serde_json::json!({"id": "project-review", "title": "Revisão"}),
            serde_json::json!({"id": "project-build", "title": "Compilação"}),
            serde_json::json!({"id": "other-panel", "title": "Outro"})];
        assert_eq!(super::captured_pane(&launcher, "▸ projeto", &panes, Some("project-build")), Some(&panes[1]));
        assert_eq!(super::captured_pane(&launcher, "▾ projeto", &panes, Some("other-panel")), Some(&panes[0]));
        assert!(super::captured_pane(&launcher, "projeto", &panes, None).is_none());
        assert!(super::captured_pane(&launcher, "▸ projeto", &panes[2..], None).is_none());
        let progress = serde_json::json!({"type": "Button", "props": {"plain": true, "key": "progress-toggle"},
            "press": {"plugin": "example"}});
        assert!(super::captured_pane(&progress, "▸ projeto", &panes, None).is_none());
    }

    #[test]
    fn named_launcher_keeps_its_active_sibling_and_resolves_duplicate_titles() {
        let launcher = serde_json::json!({"type": "Button", "props": {"plain": true, "key": "project-open"},
            "press": {"plugin": "example"}});
        let panes = vec![serde_json::json!({"id": "project-review", "title": "Revisão"}),
            serde_json::json!({"id": "project-build", "title": "Compilação"}),
            serde_json::json!({"id": "other-review", "title": "Revisão"})];
        assert_eq!(super::captured_pane(&launcher, "▸ Revisão", &panes[..2], Some("project-build")), Some(&panes[1]));
        assert_eq!(super::captured_pane(&launcher, "▸ Revisão", &panes, Some("other-review")), Some(&panes[0]));
        assert_eq!(super::captured_pane(&launcher, "▸ Revisão", &panes[1..], None), Some(&panes[1]));
    }

    #[test]
    fn captured_launcher_matches_only_one_named_pane() {
        let launcher = serde_json::json!({"props": {"plain": true}});
        let pane = serde_json::json!({"id": "pm", "title": "DEMO-10001"});
        let panes = vec![pane.clone()];
        for label in ["▸ DEMO-10001", "▾ DEMO-10001"] {
            assert_eq!(super::captured_pane(&launcher, label, &panes, None), Some(&panes[0]));
        }
        assert!(super::captured_pane(&launcher, "▸ DEMO-10001 · Plano", &panes, None).is_none());
        assert!(super::captured_pane(&launcher, "DEMO-10001", &panes, None).is_none());
        assert!(super::captured_pane(&serde_json::json!({}), "▸ DEMO-10001", &panes, None).is_none());
        assert!(super::captured_pane(&launcher, "▸ DEMO-10001", &[], None).is_none());
        assert!(super::captured_pane(&launcher, "▸ DEMO-10001", &[pane.clone(), pane], None).is_none());
        assert!(super::captured_pane(&launcher, "▸ DEMO-10001", &[serde_json::json!({"title": "DEMO-10001"})], None).is_none());
    }

    // Importação explícita: `super::*` traz o `test` do gpui_kit, e o `#[test]` passaria a ser o dele.
    use super::{accepts_typing, active_pane, apply_delta, box_background, button_control, cell_color, color, field_id, fields, FieldSync, fills_place, follow_local, follows_server,
        hover_props, input_kind, input_request, is_empty, older_server_retry, keep_hovered, keyless_text, Outbox, pane_ids, tab_scroll_target, TabScroll, plain_deep, raster_row, raster_runs, safe_href,
        scope_active, surfaces, text_row, toast, wants_hover, Control, FieldSpec, Surfaces, Toast, UiSource};
    use gpui_kit::component::input::InputEvent;
    use gpui_kit::{rgb, Hsla};
    use serde_json::{json, Value};
    use std::borrow::Cow;
    use std::collections::HashSet;
    use std::time::Duration;

    #[test]
    fn toast_keeps_the_mod_and_its_timeout_and_refuses_what_is_not_a_toast() {
        assert_eq!(toast(&json!({"id": "ab-1", "text": "Jenkins configurado.", "plugin": "demo", "timeoutMs": 9000})),
            Some(Toast { id: "ab-1".into(), text: "Jenkins configurado.".into(), plugin: "demo".into(), timeout: Duration::from_millis(9000) }));
        assert_eq!(toast(&json!({"id": "ab-2", "text": "oi", "timeoutMs": 1})).map(|t| t.plugin), Some(String::new()));
        assert_eq!(toast(&json!({"text": "oi", "timeoutMs": 4000})), None);
        assert_eq!(toast(&json!({"id": "ab-3", "text": "  ", "timeoutMs": 4000})), None);
        assert_eq!(toast(&json!({"id": "ab-4", "text": "oi"})), None);
        let long = toast(&json!({"id": "ab-5", "text": "x".repeat(2000), "timeoutMs": 1})).unwrap().text;
        assert_eq!((long.chars().count(), long.ends_with('…')), (301, true));
        assert_eq!(toast(&json!({"id": "ab-6", "text": "1\n2\n3\n4\n5", "timeoutMs": 1})).unwrap().text, "1\n2\n3\n4…");
    }

    fn cells(words: &[u32]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>())
    }

    #[test]
    fn raster_never_builds_rows_beyond_the_cells_that_arrived() {
        let three = cells(&[0x41, 0x0100_0000, 0x0100_0000, 0x42, 0x0100_0000, 0x0100_0000, 0x43, 0x0100_0000, 0x0100_0000]);
        let runs = raster_runs(&json!({"columns": 2, "rows": 4_000_000_000_000u64, "cells": three}));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0][0].0, "AB");
        assert_eq!(runs[1][0].0, "C");
        assert!(raster_runs(&json!({"columns": 0, "rows": 1_000_000, "cells": three})).is_empty());
        assert!(raster_runs(&json!({"columns": u64::MAX, "rows": u64::MAX, "cells": three}))[0].len() == 1);
    }

    #[test]
    fn label_row_follows_the_raster_frame_and_only_plain_text_counts() {
        let text = |s: &str| json!({"type": "Text", "children": [s]});
        let bar = json!({"type": "Box", "props": {"flexDirection": "row"}, "children": [
            text("  "), {"type": "Raster", "props": {"columns": 20, "rows": 1, "cells": ""}}, text("  29%")]});
        let frame = raster_row(&bar).unwrap();
        assert_eq!((frame.before, frame.columns, frame.after.len()), (2, 20, 1));
        let labels = json!({"type": "Box", "children": [text("  "), {"type": "Text", "props": {"bold": true}, "children": ["Correção"]}, text("   Entrega")]});
        assert!(text_row(&labels) && raster_row(&labels).is_none());
        // Largura, distribuição, corte e texto aninhado não são células: seguem o desenho comum.
        assert!(!text_row(&json!({"type": "Box", "props": {"width": 30}, "children": [text("a")]})));
        assert!(!text_row(&json!({"type": "Box", "props": {"justifyContent": "space-between"}, "children": [text("a")]})));
        assert!(!text_row(&json!({"type": "Box", "children": [{"type": "Text", "props": {"wrap": "truncate-end"}, "children": ["a"]}]})));
        assert!(!text_row(&json!({"type": "Box", "children": [{"type": "Text", "children": [text("a")]}]})));
        assert!(!text_row(&json!({"type": "Box", "children": []})));
        // Recuo, espaçamento e fundo o molde não reproduz: a linha fica no desenho comum.
        for prop in ["paddingLeft", "marginLeft", "gap", "columnGap", "backgroundColor", "borderStyle"] {
            let row = json!({"type": "Box", "props": {prop: 1}, "children": [text("a")]});
            assert!(!text_row(&row), "{prop}");
            let bar = json!({"type": "Box", "props": {prop: 1}, "children": [text("  "), {"type": "Raster", "props": {"columns": 20}}]});
            assert!(raster_row(&bar).is_none(), "{prop}");
        }
        assert!(raster_row(&json!({"type": "Box", "children": [{"type": "Raster", "props": {"columns": 0}}]})).is_none());
    }

    #[test]
    fn only_a_plain_pr_title_can_leave_the_action_row() {
        let mut header = json!({"type":"Box", "props":{"key":"cab"}, "children":[
            {"type":"Box", "children":[
                {"type":"Button", "press":{"plugin":"github-actions"}, "props":{"key":"alternar"}},
                {"type":"Text", "children":["PR #12"]},
                {"type":"Box", "children":[{"type":"Text", "props":{"wrap":"truncate-end"}, "children":["feature"]}]},
                {"type":"Text", "children":["merged"]}
            ]},
            {"type":"Box", "children":[{"type":"Button", "press":{"plugin":"github-actions"}, "props":{"key":"abrir-pr"}}]}
        ]});
        assert_eq!(super::pull_request_title(&header).as_deref(), Some("feature"));
        header["children"][0]["children"][2]["children"][0]["children"] = json!([{"type":"Link"}]);
        assert!(super::pull_request_title(&header).is_none());
        header["children"][0]["children"][2]["children"][0]["children"] = json!(["feature"]);
        header["children"][1]["children"][0]["press"]["plugin"] = json!("another");
        assert!(super::pull_request_title(&header).is_none());
    }

    #[test]
    fn single_action_requires_a_short_strip_without_other_visible_content() {
        let payload = json!({
            "lead": { "label": "LOG-482", "pane_prefix": "log-" },
            "actions": [{ "label": "Novidade", "icon": "sparkle", "button_key": "news" }]
        });
        let band = |payload: Value| json!({ "type": "Box", "children": [
            { "type": "engine" }, { "type": "Box", "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, payload), "display": "none" } },
                { "type": "Button", "props": { "key": "news" } }
            ] }
        ] });
        let cards = ["log-".to_owned()];
        let simple = band(payload.clone());
        assert_eq!(super::single_action(&simple, &cards).unwrap().button_key.as_deref(), Some("news"));
        assert!(super::single_action(&simple, &[]).is_none());
        let mut alert = payload.clone();
        alert["alert"] = json!({ "tone": "warn", "title": "Conflito" });
        assert!(super::single_action(&band(alert), &cards).is_none());
        let mut long = payload.clone();
        long["actions"][0]["label"] = json!("Abrir as novidades\nda semana");
        assert!(super::single_action(&band(long), &cards).is_none());
        let mut mixed = simple;
        mixed["children"][0] = json!({ "type": "Text", "children": ["Outro mod"] });
        assert!(super::single_action(&mixed, &cards).is_none());
    }

    #[test]
    fn empty_band_is_the_engine_marker_or_nothing() {
        assert!(is_empty(&Value::Null));
        assert!(is_empty(&json!({ "type": "engine", "ref": 1 })));
        assert!(!is_empty(&json!({ "type": "Box", "children": [] })));
    }

    #[test]
    fn default_terminal_color_is_none() {
        assert_eq!(cell_color(0x0100_0000), None);
        assert!(cell_color(0x5aa6ff).is_some());
    }

    #[test]
    fn button_control_reads_only_buttons_with_key_and_mod() {
        let press = json!({"plugin": "pm-mock", "handle": 1});
        assert_eq!(button_control(&json!({"type": "Button", "props": {"key": "cp-1"}, "press": press})), Some(ctl("pm-mock", "cp-1")));
        assert_eq!(button_control(&json!({"type": "Button", "props": {"key": "cp-1"}})), None);
        assert_eq!(button_control(&json!({"type": "Button", "props": {}, "press": press})), None);
        assert_eq!(button_control(&json!({"type": "Text", "props": {"key": "x"}, "press": press})), None);
    }

    #[test]
    fn only_http_links_open() {
        assert_eq!(safe_href(&json!("https://gitlab.exemplo/mr/1")), Some("https://gitlab.exemplo/mr/1".to_owned()));
        assert_eq!(safe_href(&json!("javascript:alert(1)")), None);
        assert_eq!(safe_href(&json!("file:///etc/passwd")), None);
        assert_eq!(safe_href(&json!("HTTPS://Jenkins.exemplo/job/240")), Some("HTTPS://Jenkins.exemplo/job/240".to_owned()));
    }

    #[test]
    fn cut_text_keeps_links_and_buttons_clickable() {
        let link = json!({"type": "Link", "props": {"href": "https://gitlab.exemplo/pm/PM-1"}, "children": ["PM-1"]});
        assert_eq!(plain_deep(&[json!({"type": "Text", "children": ["PM ", link]})]), None);
        assert_eq!(plain_deep(&[json!({"type": "Button", "props": {"key": "k"}})]), None);
        assert_eq!(plain_deep(&[json!("texto "), json!({"type": "Text", "children": ["só texto"]})]).as_deref(), Some("texto só texto"));
    }

    #[test]
    fn colors_accept_hex_and_ink_names() {
        assert!(color(&json!("#5aa6ff")).is_some());
        assert!(color(&json!("redBright")).is_some());
        assert_eq!(color(&json!("nope")), None);
    }

    #[test]
    fn delta_keeps_the_band_and_brings_back_unchanged_panes() {
        let a = json!({"id": "a", "tree": {"type": "Text", "children": ["grande"]}});
        let full = apply_delta(&mut json!({"type": "Text"}), &mut vec![a.clone(), json!({"id": "b"})],
            json!({"panes": [{"id": "c", "tree": null}, {"id": "a", "same": true}], "shown_id": "c"}));
        assert_eq!(full, Ok(json!({"above": {"type": "Text"}, "panes": [{"id": "c", "tree": null}, a.clone()], "shown_id": "c"})));
        assert_eq!(apply_delta(&mut json!({"type": "Text"}), &mut vec![a.clone()], json!({"above": null, "panes": []})),
            Ok(json!({"above": null, "panes": []})));
        // Painel igual que a vista não tem, ou repetido: erro, e a vista fica como estava.
        let (mut above, mut panes) = (json!({"type": "Text"}), vec![a.clone()]);
        for delta in [json!({"panes": [{"id": "z", "same": true}]}), json!({"panes": [{"id": "a", "same": true}, {"id": "a", "same": true}]})] {
            assert!(apply_delta(&mut above, &mut panes, delta).is_err());
            assert_eq!((&above, &panes), (&json!({"type": "Text"}), &vec![a.clone()]));
        }
    }

    fn amostras() -> Value { serde_json::from_str(include_str!("../../packages/core/src/__fixtures__/plugin-ui-arvores.json")).unwrap() }

    #[test]
    fn plugin_ui_event_reads_the_new_fields_and_tolerates_their_absence() {
        let rol = amostras()["rolPm"]["panes"].clone();
        let old = surfaces(json!({"above": amostras()["faixaPm"], "panes": rol}));
        assert_eq!(pane_ids(&old.panes), ["pm-mock-pm", "pm-mock-mr", "pm-mock-jenkins"]);
        assert_eq!((old.shown_id, old.columns, old.source), (None, None, None));
        let new = surfaces(json!({"above": null, "panes": [{"title": "sem id"}], "shown_id": null, "columns": 110, "source": "surface"}));
        assert!(new.panes.is_empty());
        assert_eq!((new.shown_id, new.columns, new.source), (Some(None), Some(110.), Some(UiSource::Surface)));
        let odd = surfaces(json!({"shown_id": 7, "columns": -1, "source": "mobile"}));
        assert_eq!((odd.shown_id, odd.columns, odd.source), (None, None, None));
        assert_eq!(surfaces(json!("texto")), Surfaces::default());
        assert!(old.caps.is_empty(), "servidor antigo não anuncia nada");
        assert_eq!(surfaces(json!({"caps": ["btw", 3, "x"], "source": "terminal"})).caps, ["btw", "x"]);
    }

    #[test]
    fn active_pane_follows_the_server_only_when_it_names_a_pane_in_the_list() {
        let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(active_pane(&ids, &Some(Some("a".into())), Some("b")).as_deref(), Some("a"));
        // shown_id de painel que ainda não chegou: vale a escolha local, nunca o corpo vazio.
        assert_eq!(active_pane(&ids, &Some(Some("z".into())), Some("b")).as_deref(), Some("b"));
        assert_eq!(active_pane(&ids, &None, None).as_deref(), Some("c"));
        assert_eq!(active_pane(&[], &Some(None), Some("a")), None);
        assert!(follows_server(&ids, &Some(Some("c".into()))));
        assert!(!follows_server(&ids, &None) && !follows_server(&ids, &Some(None)));
    }

    #[test]
    fn width_that_reaches_the_place_fills_it_and_a_missing_place_keeps_the_cap() {
        assert!(fills_place(Some(110.), Some(110.)) && fills_place(Some(120.), Some(110.)));
        assert!(!fills_place(Some(24.), Some(58.)));
        // Servidor de hoje, sem `columns`: continua teto, nada vira 100% por engano.
        assert!(!fills_place(Some(110.), None) && !fills_place(None, Some(110.)) && !fills_place(Some(5.), Some(0.)));
    }

    #[test]
    fn local_tab_starts_on_the_newest_survives_redraws_and_falls_back_to_the_previous_neighbour() {
        let v = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(follow_local(&[], &v(&["a", "b", "c"]), None).as_deref(), Some("c"));
        assert_eq!(follow_local(&v(&["a", "b", "c"]), &v(&["a", "b", "c"]), Some("a")).as_deref(), Some("a"));
        assert_eq!(follow_local(&v(&["a", "b"]), &v(&["a", "b", "d"]), Some("a")).as_deref(), Some("d"));
        assert_eq!(follow_local(&v(&["a", "b", "c"]), &v(&["a", "c"]), Some("b")).as_deref(), Some("a"));
        assert_eq!(follow_local(&v(&["a", "b"]), &v(&["b"]), Some("a")).as_deref(), Some("b"));
        assert_eq!(follow_local(&v(&["a"]), &[], Some("a")), None);
    }

    #[test]
    fn tab_row_scrolls_to_the_active_tab_only_when_it_changes_and_the_row_has_geometry() {
        let v = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ids = v(&["a", "b", "c"]);
        // Abrir: nada visto ainda, a ativa é a última.
        assert_eq!(tab_scroll_target(None, &ids, Some("c"), true), TabScroll::To(2));
        // Troca pelo servidor e por clique: a ativa mudou.
        assert_eq!(tab_scroll_target(Some("c"), &ids, Some("a"), true), TabScroll::To(0));
        assert_eq!(tab_scroll_target(Some("a"), &ids, Some("b"), true), TabScroll::To(1));
        // Redesenho sem troca: a rolagem da pessoa é respeitada.
        assert_eq!(tab_scroll_target(Some("b"), &ids, Some("b"), true), TabScroll::Idle);
        // Ativa removida: a vizinha assume e entra na vista.
        assert_eq!(tab_scroll_target(Some("b"), &v(&["a", "c"]), Some("a"), true), TabScroll::To(0));
        // Primeiro quadro, sem geometria: espera, sem rolar nem marcar.
        assert_eq!(tab_scroll_target(None, &ids, Some("c"), false), TabScroll::Wait);
        // Sem aba ativa, ativa fora da lista ou uma aba só: nada.
        assert_eq!(tab_scroll_target(None, &ids, None, true), TabScroll::Idle);
        assert_eq!(tab_scroll_target(Some("a"), &[], None, true), TabScroll::Idle);
        assert_eq!(tab_scroll_target(None, &ids, Some("z"), true), TabScroll::Idle);
        assert_eq!(tab_scroll_target(None, &v(&["a"]), Some("a"), true), TabScroll::Idle);
        assert_eq!(tab_scroll_target(None, &v(&["a"]), Some("a"), false), TabScroll::Idle);
    }

    #[test]
    fn absolute_card_without_a_color_takes_the_opaque_background_of_the_place() {
        let place: Hsla = rgb(0x101010).into();
        // No terminal as células do cartão substituem as de baixo: sem fundo, o texto dele e o da linha se misturam.
        assert_eq!(box_background(&json!({"position": "absolute", "top": 1}), place), Some(place));
        assert_eq!(box_background(&json!({"position": "absolute", "backgroundColor": "#30363d"}), place), color(&json!("#30363d")));
        assert_eq!(box_background(&json!({"flexDirection": "row"}), place), None);
        assert_eq!(box_background(&json!({"backgroundColor": "red"}), place), color(&json!("red")));
    }

    #[test]
    fn hover_scope_is_lit_by_itself_or_by_an_absolute_box_inside_it() {
        let card: HashSet<String> = ["above-prompt/1/2".to_owned()].into();
        assert!(scope_active(&card, "above-prompt/1"));
        assert!(scope_active(&card, "above-prompt/1/2"));
        assert!(!scope_active(&card, "above-prompt/1/2/0"));
        // O caminho é por segmento: "/12" não acende "/1".
        let other: HashSet<String> = ["above-prompt/12".to_owned()].into();
        assert!(!scope_active(&other, "above-prompt/1"));
    }

    #[test]
    fn hover_props_apply_only_when_lit_and_skip_cross_place_scopes() {
        let card = amostras()["hoverV29"]["children"][1].clone();
        assert_eq!(hover_props(&card, false)["display"], "none");
        assert_eq!(hover_props(&card, true)["display"], "flex");
        assert_eq!(hover_props(&card, true)["position"], "absolute");
        let v30 = json!({"type": "Text", "hover": {"scope": "vitrine-V30", "color": "#e8a33d"}});
        assert!(hover_props(&v30, true)["color"].is_null());
        assert!(wants_hover(&amostras()["hoverV29"]) && wants_hover(&amostras()["hoverV28"]));
        assert!(!wants_hover(&json!({"type": "Box", "props": {"key": "k"}, "children": [{"type": "Text", "children": ["a"]}]})));
    }

    #[test]
    fn hover_props_copy_the_props_only_when_a_hover_applies() {
        let card = amostras()["hoverV29"]["children"][1].clone();
        assert!(matches!(hover_props(&card, false), Cow::Borrowed(_)));
        assert!(matches!(hover_props(&card, true), Cow::Owned(_)));
        let v30 = json!({"type": "Text", "props": {"bold": true}, "hover": {"scope": "vitrine-V30", "color": "#e8a33d"}});
        assert!(matches!(hover_props(&v30, true), Cow::Borrowed(_)));
        // Hover aplicado sobre nó sem props: as props nascem só com o hover.
        assert_eq!(*hover_props(&json!({"type": "Text", "hover": {"bold": true}}), true), json!({"bold": true}));
    }

    #[test]
    fn hovered_pieces_survive_a_redraw_only_while_they_are_still_drawn_in_a_shown_place() {
        let v29 = amostras()["hoverV29"].clone();
        let (scope, card) = ("above-prompt".to_owned(), "above-prompt/1".to_owned());
        let lit = || -> HashSet<String> { [scope.clone(), card.clone(), "painel/0".to_owned()].into() };
        // Mesma árvore na faixa, painel fora da tela (outra aba): fica só o que a faixa desenha.
        let mut hovered = lit();
        keep_hovered(&mut hovered, &[("above-prompt", &v29)]);
        assert_eq!(hovered, [scope.clone(), card.clone()].into());
        // O cartão saiu da árvore debaixo do ponteiro: o id dele sai junto e o escopo segue aceso.
        let without_card = json!({"type": "Box", "props": {"key": "V29-escopo"}, "hover": {"borderColor": "#5aa6ff"}, "children": []});
        let mut hovered = lit();
        keep_hovered(&mut hovered, &[("above-prompt", &without_card)]);
        assert_eq!(hovered, [scope.clone()].into());
        // Escopo sem nenhum hover não avisa o app do ponteiro: não pode ficar no conjunto.
        let mut hovered = lit();
        keep_hovered(&mut hovered, &[("above-prompt", &json!({"type": "Box", "props": {"key": "k"}, "children": []}))]);
        assert!(hovered.is_empty());
    }

    fn ctl(plugin: &str, key: &str) -> Control { Control { plugin: plugin.into(), key: key.into() } }

    #[test]
    fn fields_are_the_inputs_with_a_key_and_a_mod_in_tree_order() {
        let tree = json!({"type": "Box", "children": [amostras()["campoV18"], {"type": "Input", "props": {"label": "sem key"}},
            {"type": "Input", "props": {"key": "sem-mod"}}]});
        assert_eq!(fields(&tree), vec![FieldSpec { control: ctl("vitrine", "V18-campo"), placeholder: "digite e tecle Enter".into(), value: String::new() }]);
        assert!(fields(&json!({"type": "Text", "children": ["a"]})).is_empty());
        // Ordem da árvore, inclusive dentro de filhos aninhados.
        let press = json!({"plugin": "m", "handle": 1});
        let two = json!({"type": "Box", "children": [
            {"type": "Box", "children": [{"type": "Input", "props": {"key": "b", "value": "x"}, "press": press}]},
            {"type": "Input", "props": {"key": "a", "placeholder": "p"}, "press": press}]});
        assert_eq!(fields(&two).iter().map(|f| f.control.key.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        // A `key` só é única dentro do mod, e o mod só dentro do lugar.
        assert_ne!(field_id("vitrine-campos", &ctl("vitrine", "V18-campo")), field_id("above-prompt", &ctl("vitrine", "V18-campo")));
        assert_ne!(field_id("above-prompt", &ctl("um", "k")), field_id("above-prompt", &ctl("outro", "k")));
    }

    #[test]
    fn typing_reaches_the_route_only_from_a_surface_session_that_is_not_read_only() {
        assert!(accepts_typing(Some(UiSource::Surface), false));
        // Com terminal, servidor que não diz a fonte, ou só leitura: campo desabilitado, nada vai para a rota.
        assert!(!accepts_typing(Some(UiSource::Terminal), false));
        assert!(!accepts_typing(None, false));
        assert!(!accepts_typing(Some(UiSource::Surface), true));
        assert_eq!(input_request(Some(UiSource::Terminal), false, "s", &ctl("m", "k"), "change", "a"), None);
        assert_eq!(input_request(None, false, "s", &ctl("m", "k"), "submit", "a"), None);
        assert_eq!(input_request(Some(UiSource::Surface), true, "s", &ctl("m", "k"), "submit", "a"), None);
    }

    #[test]
    fn keyless_input_shows_the_drawn_value_or_the_muted_placeholder() {
        assert_eq!(keyless_text(&json!({"placeholder": "p", "value": "v"})), ("v".to_owned(), false));
        assert_eq!(keyless_text(&json!({"placeholder": "p", "value": ""})), ("p".to_owned(), true));
        assert_eq!(keyless_text(&json!({})), (String::new(), true));
    }

    #[test]
    fn an_older_server_gets_one_retry_in_its_own_contract() {
        let press = json!({"site": "faixa", "plugin": "m", "key": "k"});
        assert_eq!(older_server_retry("press", &press, Some(422)), Some(("press", json!({"site": "faixa", "key": "k"}))));
        let input = json!({"site": "p", "plugin": "m", "key": "k", "kind": "change", "value": "a"});
        assert_eq!(older_server_retry("input", &input, Some(422)), Some(("input", json!({"site": "p", "key": "k", "kind": "change", "value": "a"}))));
        // A segunda tentativa já vai sem o mod, e uma recusa de verdade (409, sem resposta) não é versão.
        assert_eq!(older_server_retry("press", &json!({"site": "faixa", "key": "k"}), Some(422)), None);
        assert_eq!(older_server_retry("press", &press, Some(409)), None);
        assert_eq!(older_server_retry("show", &json!({"site": "p"}), Some(404)), None);
        assert_eq!(older_server_retry("press", &press, None), None);
    }

    #[test]
    fn input_request_carries_site_mod_key_kind_and_value() {
        assert_eq!(input_request(Some(UiSource::Surface), false, "vitrine-campos", &ctl("vitrine", "V18-campo"), "change", ""),
            Some(json!({"site": "vitrine-campos", "plugin": "vitrine", "key": "V18-campo", "kind": "change", "value": ""})));
    }

    #[test]
    fn focused_redraw_keeps_the_typed_text_and_blur_applies_the_pending_value() {
        let mut sync = FieldSync::default();
        // Desenho novo do mod com a pessoa digitando: o texto fica, o valor fica pendente.
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        // Redesenho do app ainda em foco: nada muda.
        assert_eq!(sync.draw(None, "abc", true), None);
        // Fora de foco, o pendente entra uma vez só.
        assert_eq!(sync.draw(None, "abc", false).as_deref(), Some("ab"));
        assert_eq!(sync.draw(None, "ab", false), None);
        // O desenho que chega com o campo fora de foco entra na hora; igual ao que se vê, nada a fazer.
        assert_eq!(sync.draw(Some("x"), "ab", false).as_deref(), Some("x"));
        assert_eq!(sync.draw(Some("x"), "x", false), None);
    }

    #[test]
    fn typing_after_the_pending_value_arrived_discards_it_so_blur_keeps_the_typed_text() {
        let mut sync = FieldSync::default();
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        sync.typed("abcd");
        // Fora de foco, o texto digitado e não enviado fica.
        assert_eq!(sync.draw(None, "abcd", false), None);
        // Um desenho novo depois disso volta a ficar pendente e entra ao perder o foco.
        assert_eq!(sync.draw(Some("x"), "abcd", true), None);
        assert_eq!(sync.draw(None, "abcd", false).as_deref(), Some("x"));
    }

    #[test]
    fn the_redraw_right_after_the_own_submit_applies_even_with_focus() {
        // É assim que o mod limpa o campo depois do envio: o valor desenhado é o mesmo de antes (vazio), mas entra.
        let mut sync = FieldSync::default();
        sync.submitted();
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
        // Só o primeiro: o seguinte, em foco, volta a esperar.
        assert_eq!(sync.draw(Some("zz"), "d", true), None);
        // O eco da digitação que chega depois do Enter (igual ao que se vê) não gasta a vez da resposta ao envio.
        let mut sync = FieldSync::default();
        sync.submitted();
        assert_eq!(sync.draw(Some("abc"), "abc", true), None);
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
        // Um eco atrasado que chega antes do Enter fica pendente e não atrapalha a resposta ao envio.
        let mut sync = FieldSync::default();
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        sync.submitted();
        // Esse eco não volta ao perder o foco antes da resposta: o texto enviado fica.
        assert_eq!(sync.draw(None, "abc", false), None);
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
        // Digitar de novo fecha a vez: o desenho seguinte não apaga o que se digita.
        let mut sync = FieldSync::default();
        sync.submitted();
        sync.typed("abcd");
        assert_eq!(sync.draw(Some(""), "abcd", true), None);
    }

    #[test]
    fn after_the_submit_late_echoes_of_the_changes_sent_do_not_take_the_turn_of_the_answer() {
        // `a`, `ab` e `abc` vão como `change` com o eco atrasado, e o Enter sai antes de qualquer eco.
        let typed = |sync: &mut FieldSync| for v in ["a", "ab", "abc"] { sync.typed(v); };
        let mut sync = FieldSync::default();
        typed(&mut sync);
        sync.submitted();
        // Os ecos de antes do envio chegam um a um: o campo segue com o texto enviado.
        assert_eq!(sync.draw(Some("a"), "abc", true), None);
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        // A resposta, fora do que foi mandado, entra mesmo com foco.
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
        // Ecos e resposta no mesmo desenho: vale o último valor, que é a resposta.
        let mut sync = FieldSync::default();
        typed(&mut sync);
        sync.submitted();
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
        // O histórico zera quando um valor entra: depois da resposta, `a` volta a ser um valor como outro qualquer.
        sync.submitted();
        assert_eq!(sync.draw(Some("a"), "", true).as_deref(), Some("a"));
    }

    #[test]
    fn an_answer_equal_to_a_value_typed_before_waits_for_the_blur() {
        // Limite conhecido: a pessoa apagou tudo (`change ""`) antes de digitar `x`. A resposta `""` ao envio é igual a
        // um valor mandado, então passa por eco velho, fica pendente em foco e só entra quando o campo perde o foco.
        // O mod não ecoou: o desenho anterior também era `""`, e mesmo assim a resposta espera o blur.
        let mut sync = FieldSync::new("");
        for v in ["a", "", "x"] { sync.typed(v); }
        sync.submitted();
        assert_eq!(sync.draw(Some(""), "x", true), None);
        assert_eq!(sync.draw(None, "x", true), None);
        assert_eq!(sync.draw(None, "x", false).as_deref(), Some(""));
    }

    #[test]
    fn a_redraw_without_a_change_of_the_drawn_value_does_not_create_a_pending_value() {
        // O mod desenha `""` e não devolve o que se digita; outro mod redesenha a faixa no meio da digitação.
        let mut sync = FieldSync::new("");
        sync.typed("abc");
        assert_eq!(sync.draw(Some(""), "abc", true), None);
        // A pessoa clica fora: o texto digitado fica.
        assert_eq!(sync.draw(None, "abc", false), None);
        // Valor que mudou em relação ao desenho anterior continua pendente e entra no blur.
        assert_eq!(sync.draw(Some("x"), "abc", true), None);
        assert_eq!(sync.draw(None, "abc", false).as_deref(), Some("x"));
    }

    #[test]
    fn a_redraw_without_a_change_keeps_the_pending_value_already_there() {
        let mut sync = FieldSync::new("");
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        assert_eq!(sync.draw(Some("ab"), "abc", true), None);
        assert_eq!(sync.draw(None, "abc", false).as_deref(), Some("ab"));
    }

    #[test]
    fn without_a_previous_draw_the_first_value_counts_as_a_change() {
        let mut sync = FieldSync::default();
        assert_eq!(sync.draw(Some(""), "abc", true), None);
        assert_eq!(sync.draw(None, "abc", false).as_deref(), Some(""));
    }

    #[test]
    fn the_answer_to_the_submit_equal_to_the_previous_draw_still_applies() {
        // O mod limpa o campo com o mesmo vazio que já desenhava: a vez da resposta não depende de o valor mudar.
        let mut sync = FieldSync::new("");
        sync.typed("abc");
        sync.submitted();
        assert_eq!(sync.draw(Some(""), "abc", true).as_deref(), Some(""));
    }

    // Os mesmos casos da `InputOutbox` em `packages/core/src/pluginField.test.ts`.
    #[test]
    fn one_request_in_flight_and_only_the_latest_change_waits() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.push("change", "a".into()), Some(("change", "a".to_owned())));
        assert_eq!(outbox.push("change", "ab".into()), None);
        assert_eq!(outbox.push("change", "abc".into()), None);
        assert_eq!(outbox.done(), Some(("change", "abc".to_owned())));
        assert_eq!(outbox.done(), None);
        // Livre de novo: o próximo sai na hora.
        assert_eq!(outbox.push("change", "abcd".into()), Some(("change", "abcd".to_owned())));
    }

    #[test]
    fn the_submit_goes_after_the_pending_changes_and_what_is_typed_after_it_goes_after() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.push("change", "a".into()), Some(("change", "a".to_owned())));
        for (kind, value) in [("change", "ab"), ("submit", "ab"), ("change", "abc"), ("change", "abcd")] {
            assert_eq!(outbox.push(kind, value.into()), None);
        }
        assert_eq!(outbox.done(), Some(("change", "ab".to_owned())));
        assert_eq!(outbox.done(), Some(("submit", "ab".to_owned())));
        assert_eq!(outbox.done(), Some(("change", "abcd".to_owned())));
        assert_eq!(outbox.done(), None);
    }

    #[test]
    fn two_submits_in_a_row_both_go_in_order() {
        let mut outbox = Outbox::default();
        for value in ["a", "b", "c"] { outbox.push("submit", value.into()); }
        assert_eq!(outbox.done(), Some(("submit", "b".to_owned())));
        assert_eq!(outbox.done(), Some(("submit", "c".to_owned())));
        assert_eq!(outbox.done(), None);
    }

    #[test]
    fn change_and_enter_are_the_only_input_events_sent() {
        assert_eq!(input_kind(&InputEvent::Change), Some("change"));
        assert_eq!(input_kind(&InputEvent::PressEnter { secondary: false, shift: false }), Some("submit"));
        assert_eq!(input_kind(&InputEvent::Focus), None);
        assert_eq!(input_kind(&InputEvent::Blur), None);
    }

    #[test]
    fn wide_page_arranges_blocks_by_kind_and_falls_back_to_one_column() {
        use super::panel::{arrange, parse, Arrangement, Run, PANEL_META_PREFIX};
        let spec = |blocks: serde_json::Value| {
            let payload = json!({ "tab": { "label": "x" }, "blocks": blocks });
            let tree = json!({ "type": "Box", "children": [
                { "type": "Box", "props": { "key": format!("{PANEL_META_PREFIX}{payload}"), "display": "none" } }] });
            parse(&tree).expect("painel válido").blocks
        };
        let long = "Descrição longa. ".repeat(30);
        // Aba de item: topo, leitura longa numa seção e o resto ao lado, com as ações soltas primeiro.
        let pm = spec(json!([
            { "type": "header", "title": "PM-1" }, { "type": "kv", "items": [{ "label": "Versão", "value": "4" }] },
            { "type": "section", "title": "Merges", "blocks": [{ "type": "text", "text": "curto" }] },
            { "type": "section", "title": "Descrição", "open": true, "blocks": [{ "type": "text", "text": long }] },
            { "type": "actions", "items": [{ "label": "Abrir", "button_key": "a" }] }
        ]));
        assert_eq!(arrange(&pm, 2000.), Arrangement::Split { lead: vec![0], reading: vec![2], side: vec![3, 1] });
        assert_eq!(arrange(&pm, 900.), Arrangement::Single);
        // Registros (cabeçalho e o que vem depois, separados por divisor) em colunas, conforme a largura.
        let mrs = spec(json!([
            { "type": "header", "title": "MR 1" }, { "type": "kv", "items": [{ "label": "Review", "value": "ok" }] }, { "type": "divider" },
            { "type": "header", "title": "MR 2" }, { "type": "kv", "items": [{ "label": "Review", "value": "ok" }] }, { "type": "divider" },
            { "type": "header", "title": "MR 3" }, { "type": "kv", "items": [{ "label": "Review", "value": "ok" }] }
        ]));
        // Como `auto-fill`: coluna sem cartão guarda o lugar, e o cartão não estica na largura toda.
        assert_eq!(arrange(&mrs, 2000.), Arrangement::Flow(vec![Run::Cards(vec![vec![0], vec![1], vec![2], vec![]])]));
        assert_eq!(arrange(&mrs, 1100.), Arrangement::Flow(vec![Run::Cards(vec![vec![0], vec![1], vec![2]])]));
        assert_eq!(arrange(&mrs, 700.), Arrangement::Flow(vec![Run::Cards(vec![vec![0, 2], vec![1]])]));
        assert_eq!(arrange(&mrs, 600.), Arrangement::Single);
        // Seção fica na largura toda, na ordem do painel; só os registros vão para a grade.
        let builds = spec(json!([
            { "type": "section", "title": "Acompanhamentos", "open": true, "blocks": [{ "type": "text", "text": "x" }] },
            { "type": "header", "id": "pdesk" }, { "type": "steps", "items": [{ "label": "Build", "state": "ok" }] },
            { "type": "header", "id": "ms_pdesk" }, { "type": "steps", "items": [{ "label": "Build", "state": "failed" }] }
        ]));
        assert_eq!(arrange(&builds, 1100.), Arrangement::Flow(vec![Run::Full(0), Run::Cards(vec![vec![1], vec![2], vec![]])]));
    }

    #[test]
    fn expanded_panes_keep_the_last_drawn_tree() {
        use std::collections::HashMap;
        let marker = json!({"type": "engine", "ref": 0});
        let drawn = json!({"type": "Box", "props": {"key": "painel-mr"}, "children": []});
        let ids = vec!["pm-pm".to_owned(), "pm-mr".to_owned(), "pm-jenkins".to_owned()];
        let mut kept = HashMap::new();
        // Só o painel da frente chega desenhado; os outros, só com o marcador do engine.
        let first = vec![json!({"id": "pm-pm", "tree": {"type": "Box"}}), json!({"id": "pm-mr", "tree": marker}),
            json!({"id": "pm-jenkins", "tree": marker}), json!({"id": "fora", "tree": {"type": "Box"}})];
        super::keep_drawn_trees(&mut kept, &first, &ids);
        assert_eq!(kept.keys().count(), 1, "só guarda painéis do cartão");
        // Desenhado uma vez, o painel fica guardado e volta no lugar do marcador.
        let later = vec![json!({"id": "pm-mr", "tree": drawn})];
        super::keep_drawn_trees(&mut kept, &later, &ids);
        let again = json!({"id": "pm-mr", "tree": marker});
        assert_eq!(super::with_kept_tree(&again, &kept)["tree"], drawn);
        // Painel que saiu da publicação esquece a árvore: outro com o mesmo id não herda o conteúdo antigo.
        super::keep_drawn_trees(&mut kept, &[], &ids);
        assert!(kept.is_empty());
        // O mod apagou o conteúdo (árvore nula): a guardada não volta no lugar.
        super::keep_drawn_trees(&mut kept, &later, &ids);
        super::keep_drawn_trees(&mut kept, &[json!({"id": "pm-mr", "tree": null})], &ids);
        assert_eq!(super::with_kept_tree(&again, &kept)["tree"], marker);
    }

    #[test]
    fn strip_row_yields_to_the_context_card_that_replaces_it() {
        let marker = |payload: Value| json!({
            "type": "Box",
            "props": {},
            "children": [{ "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, payload), "display": "none" } }]
        });
        let row = marker(json!({
            "lead": { "label": "PM-20465", "pane_prefix": "pm-" },
            "groups": [{ "label": "repo", "badges": [{ "text": "2 threads", "tone": "warn" }] }],
            "badges": [{ "text": "1 build", "tone": "warn" }],
            "note": "dados salvos",
            "alert": { "tone": "warn", "title": "Conflito" },
            "actions": [
                { "label": "Comp. 2", "button_key": "pm-comp" },
                { "label": "Configuração", "icon": "settings", "icon_only": true, "button_key": "pm-settings" },
                { "label": "Novidade", "icon": "sparkle", "button_key": "pm-news" }
            ]
        }));
        let spec = super::strip::parse_direct(&row).expect("marcador válido");
        let replaced = vec!["pm-".to_owned()];

        let kept = super::strip::yield_to_cards(spec.clone(), &replaced).expect("alerta e ações com rótulo ficam");
        assert!(kept.lead.is_none() && kept.groups.is_empty() && kept.badges.is_empty() && kept.note.is_none());
        assert_eq!(kept.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Comp. 2", "Novidade"]);
        assert!(kept.only_actions() && !spec.only_actions(), "os botões que sobram vão para a esquerda");
        assert!(kept.alert.is_some());
        assert_eq!(kept.alert, spec.alert);

        // Sem cartão que a substitua, ou com outro prefixo, a linha volta inteira.
        assert_eq!(super::strip::yield_to_cards(spec.clone(), &[]), Some(spec.clone()));
        assert_eq!(super::strip::yield_to_cards(spec.clone(), &["outro-".to_owned()]), Some(spec));

        // Só abridor, selos e ações de ícone: nada sobra e a linha some.
        let only_lead = marker(json!({
            "lead": { "label": "PM-1", "pane_prefix": "pm-" },
            "badges": [{ "text": "ok", "tone": "ok" }],
            "actions": [{ "label": "Configuração", "icon": "settings", "icon_only": true, "button_key": "pm-settings" }]
        }));
        let spec = super::strip::parse_direct(&only_lead).expect("marcador válido");
        assert_eq!(super::strip::yield_to_cards(spec, &replaced), None);

        // A faixa só com essa linha some; com outro mod ao lado, fica o outro.
        let band = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [only_lead.clone(), { "type": "engine", "ref": 3 }] });
        assert!(super::shown_band(&band, false, &replaced).is_none());
        assert!(super::shown_band(&band, false, &[]).is_some());
        let other = json!({ "type": "Text", "props": {}, "children": ["outro mod"] });
        let mixed = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [only_lead.clone(), other.clone()] });
        let shown = super::shown_band(&mixed, false, &replaced).expect("o outro mod fica");
        assert_eq!(shown["children"].as_array().map(Vec::as_slice), Some(&[other][..]));
        // Oculto com hover próprio aparece ao passar o cursor e segura a faixa; oculto sem hover, não.
        let revealable = json!({ "type": "Box", "props": { "display": "none" }, "hover": { "display": "flex" }, "children": ["ações"] });
        let with_hover = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [only_lead.clone(), revealable.clone()] });
        let shown = super::shown_band(&with_hover, false, &replaced).expect("o trecho com hover fica");
        assert_eq!(shown["children"].as_array().map(Vec::as_slice), Some(&[revealable][..]));
        let hidden = json!({ "type": "Box", "props": { "display": "none" }, "children": ["nada"] });
        let without_hover = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [only_lead, hidden] });
        assert!(super::shown_band(&without_hover, false, &replaced).is_none());
    }

    #[test]
    fn a_band_with_only_a_card_marker_stays_when_cards_are_on() {
        let marker = json!({ "type": "Box", "props": { "key": "hangar:card:v1:{\"steps\":[{\"title\":\"CI\"}]}", "display": "none" } });
        let host = json!({ "type": "Box", "props": {}, "children": [marker] });
        assert!(super::shown_band(&host, true, &[]).is_some());
        assert!(super::shown_band(&host, false, &[]).is_none());
    }

    #[test]
    fn a_band_that_draws_nothing_does_not_hold_the_bar() {
        let col = |kids: Value| json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": kids });
        for empty in [col(json!([])), col(json!([null, false, "  "])),
            col(json!([{ "type": "Text", "props": {}, "children": [" "] }, { "type": "engine", "ref": 3 }])), col(json!([col(json!([]))])),
            json!({ "type": "Box", "props": { "borderStyle": "round" }, "children": [] })] {
            assert!(super::shown_band(&empty, false, &[]).is_none(), "{empty}");
        }
        for drawn in [col(json!([{ "type": "Text", "props": {}, "children": ["oi"] }])), col(json!([{ "type": "Text", "props": {}, "children": [0] }])),
            col(json!([{ "type": "Raster", "props": { "columns": 2 } }])),
            col(json!([{ "type": "Text", "props": { "inverse": true }, "children": ["   "] }])),
            col(json!([{ "type": "Text", "props": { "underline": true }, "children": ["   "] }])),
            json!({ "type": "Box", "props": { "borderStyle": "round", "borderColor": "red" }, "children": [] })] {
            assert!(super::shown_band(&drawn, false, &[]).is_some(), "{drawn}");
        }
    }

    #[test]
    fn strip_contract_parses_row_and_alert_and_falls_back_on_invalid_or_empty() {
        let strip_payload = json!({
            "lead": { "label": "ITEM-42", "mono": true, "button_key": "mod-open", "pane_prefix": "mod-" },
            "groups": [{
                "label": "repo-a",
                "badges": [
                    { "text": "2 threads", "tone": "warn", "icon": "dot", "pane_id": "mod-review", "button_key": "mod-open" },
                    { "text": "Testes 3/6", "tone": "info", "icon": "spinner", "pane_id": "mod-ci" }
                ]
            }],
            "badges": [{ "text": "1 build", "tone": "warn", "icon": "dot" }],
            "note": "dados salvos",
            "actions": [
                { "label": "Novidade", "tone": "info", "icon": "sparkle", "button_key": "mod-news" },
                { "label": "Configuração", "icon": "settings", "icon_only": true, "button_key": "mod-settings" },
                { "label": "Atualizar", "icon": "desconhecido", "icon_only": true, "button_key": "mod-refresh" }
            ]
        });
        let host = json!({
            "type": "Box",
            "props": { "flexDirection": "row" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, strip_payload), "display": "none" } },
                { "type": "Button", "props": { "key": "mod-open", "plain": true, "label": "▸ ITEM-42" }, "press": { "plugin": "mod-a" } }
            ]
        });

        let parsed = super::strip::parse_direct(&host).expect("marcador válido deve ser lido");
        assert_eq!(parsed.lead.as_ref().map(|l| l.label.as_str()), Some("ITEM-42"));
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].badges.len(), 2);
        assert_eq!(parsed.badges.len(), 1);
        assert_eq!(parsed.note.as_deref(), Some("dados salvos"));
        assert_eq!(parsed.actions.len(), 3);
        assert!(parsed.actions[1].icon_only);
        assert!(!parsed.actions[2].icon_only, "ícone desconhecido degrada para mostrar rótulo");

        // Wrapper que contém nó `engine` (`{next}`) não pode ser engolido pelo strip.
        let wrapper_with_engine = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, strip_payload), "display": "none" } },
                { "type": "engine", "ref": 1 }
            ]
        });
        assert!(super::strip::parse_direct(&wrapper_with_engine).is_none());

        let alert_host = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, json!({
                    "alert": {
                        "tone": "err",
                        "title": "Login expirado",
                        "subtitle": "Renove no navegador",
                        "actions": [{ "label": "Fazer login", "variant": "primary", "button_key": "auth-login" }]
                    }
                })), "display": "none" } }
            ]
        });
        let parsed_alert = super::strip::parse_direct(&alert_host).expect("alerta válido deve ser lido");
        let alert = parsed_alert.alert.expect("alerta presente");
        assert_eq!(alert.title, "Login expirado");
        assert_eq!(alert.actions.len(), 1);

        // Marcador inválido ou vazio volta para o fallback Ink.
        let invalid = json!({
            "type": "Box",
            "children": [{ "type": "Box", "props": { "key": format!("{}not-json", super::strip::STRIP_META_PREFIX), "display": "none" } }]
        });
        assert!(super::strip::parse_direct(&invalid).is_none());

        let empty = json!({
            "type": "Box",
            "children": [{ "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, json!({})), "display": "none" } }]
        });
        assert!(super::strip::parse_direct(&empty).is_none());

        // strip_task_hosts preserva irmãos com hangar:strip:v1:.
        let tasks = json!({
            "type": "Box",
            "children": [{
                "type": "Box",
                "props": { "key": format!("{}{}", super::TASKS_META_PREFIX, json!({
                    "id": "t", "steps": [{ "id": "1", "title": "Passo", "status": "in_progress" }]
                })), "display": "none" }
            }]
        });
        let combined = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [tasks, host.clone()] });
        let stripped = super::strip_task_hosts(&combined).expect("irmão com strip deve permanecer");
        assert_eq!(stripped["children"], json!([host]));
    }

    #[test]
    fn panel_contract_parses_blocks_tab_meta_and_depth_limit() {
        let mut nested = json!({ "type": "text", "text": "profundo demais" });
        for level in (0..=5).rev() {
            nested = json!({ "type": "section", "title": format!("Nível {level}"), "open": true, "blocks": [nested] });
        }
        let payload = json!({
            "tab_label": "Review",
            "tab_badge": { "text": "2", "tone": "warn" },
            "blocks": [
                { "type": "header", "id": "PR #418", "id_mono": true, "kind": "org/repo-a", "title": "Expõe porta", "badge": { "text": "2 threads", "tone": "warn", "icon": "dot" } },
                { "type": "kv", "items": [{ "label": "Pipeline", "badge": { "text": "rodando", "tone": "info", "icon": "spinner" } }] },
                { "type": "section", "title": "Detalhes", "open": true, "button_key": "sec-1", "blocks": [
                    { "type": "list", "items": [{ "prefix": "#1", "prefix_tone": "warn", "title": "Ajustar link", "meta": "tela inicial" }] },
                    { "type": "steps", "items": [{ "label": "Testes", "state": "running", "duration": "1m 04s" }] }
                ] },
                nested,
                { "type": "thread", "title": "src/a.ts:10", "title_mono": true, "open": true, "button_key": "th-1", "body": "Conferir nulo", "replies": [{ "author": "alice", "text": "Feito" }] },
                { "type": "alert", "tone": "err", "title": "Teste falhou", "items": ["TestA"], "items_mono": true },
                { "type": "actions", "items": [{ "label": "Abrir review", "variant": "primary", "icon": "external", "button_key": "open-review-0" }] },
                { "type": "divider" },
                { "type": "text", "text": "Observação", "muted": true }
            ]
        });
        let tree = json!({
            "type": "Box",
            "props": { "flexDirection": "column" },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::panel::PANEL_META_PREFIX, payload), "display": "none" } },
                { "type": "Button", "props": { "key": "open-review-0", "label": "Abrir review" }, "press": { "plugin": "mod-a" } }
            ]
        });

        let meta = super::panel::tab_meta(&tree).expect("metadados de aba presentes");
        assert_eq!(meta.label.as_deref(), Some("Review"));
        assert_eq!(meta.badge.as_ref().map(|b| b.text.as_str()), Some("2"));

        let spec = super::panel::parse(&tree).expect("painel válido deve ser lido");
        assert_eq!(spec.blocks.len(), 9);
        // Profundidade acima do limite é cortada sem recursão infinita.
        let mut cursor = &spec.blocks[3];
        let mut depth = 0usize;
        while let super::panel::PanelBlock::Section(sec) = cursor {
            depth += 1;
            if let Some(first) = sec.blocks.first() { cursor = first; } else { break; }
        }
        assert_eq!(depth, 5, "seção de nível 5 ainda entra sem filhos além do teto");

        // Painel sem blocos cai de volta no fallback Ink.
        let empty = json!({
            "type": "Box",
            "children": [{ "type": "Box", "props": { "key": format!("{}{}", super::panel::PANEL_META_PREFIX, json!({ "blocks": [] })), "display": "none" } }]
        });
        assert!(super::panel::parse(&empty).is_none());

        // Botões ocultos, chaves duplicadas e subárvores misturando mods não resolvem controle.
        let buttons_tree = json!({
            "type": "Box",
            "children": [
                { "type": "Button", "props": { "key": "unico", "label": "Ok" }, "press": { "plugin": "mod-a" } },
                { "type": "Button", "props": { "key": "dup", "label": "A" }, "press": { "plugin": "mod-a" } },
                { "type": "Button", "props": { "key": "dup", "label": "B" }, "press": { "plugin": "mod-a" } },
                { "type": "Button", "props": { "key": "outro", "label": "Z" }, "press": { "plugin": "mod-b" } },
                { "type": "Box", "props": { "display": "none" }, "children": [
                    { "type": "Button", "props": { "key": "oculto", "label": "X" }, "press": { "plugin": "mod-a" } }
                ] }
            ]
        });
        let scoped = super::style::ButtonIndex::collect(&buttons_tree, Some("mod-a"));
        assert_eq!(scoped.control("unico"), Some(&Control { plugin: "mod-a".into(), key: "unico".into() }));
        assert_eq!(scoped.control("dup"), None);
        assert_eq!(scoped.control("outro"), None);
        assert_eq!(scoped.control("oculto"), None);
        let unscoped_mixed = super::style::ButtonIndex::collect(&buttons_tree, None);
        assert_eq!(unscoped_mixed.control("unico"), None, "subárvore sem dono declarado misturando dois mods não aciona botões");

        // Hover não fica retido em subárvore substituída por contrato estruturado.
        let hovered_host = json!({
            "type": "Box",
            "props": { "key": "scope" },
            "hover": { "bold": true },
            "children": [
                { "type": "Box", "props": { "key": format!("{}{}", super::strip::STRIP_META_PREFIX, json!({ "note": "ok" })), "display": "none" } }
            ]
        });
        let mut hovered = HashSet::from([super::BAND_SITE.to_owned()]);
        keep_hovered(&mut hovered, &[(super::BAND_SITE, &hovered_host)]);
        assert!(hovered.is_empty());
    }
}
