//! Estado da interface dos mods por sessão atendida pelo Rust, sem terminal (superfície) ou com terminal
//! (fase 3): quem leva os pedidos dos apps (o ator ou o elo do terminal), o último `plugin_ui`, os avisos
//! vivos e o clique do app em aberto. Liga o ator do runtime, as rotas dos apps e o hub de eventos dos
//! aparelhos, que vivem em lugares diferentes.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hangar_ext_channel::UiPolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::model::{ModsCall, ModsError, BAND_SITE, TOAST_DEFAULT_MS};
use crate::side::{WeakHubs, TOASTS_KEPT};

pub type CallFuture = Pin<Box<dyn Future<Output = Result<Value, ModsError>> + Send>>;

/// O caminho de um pedido de app à sessão: quem o leva à superfície e a vez da sessão, que faz os
/// pedidos de aparelhos diferentes correrem um por vez.
pub struct Turn {
    pub link: Arc<dyn SurfaceLink>,
    pub lock: Arc<tokio::sync::Mutex<()>>,
}

/// Quem leva o pedido do app à superfície da sessão: o ator do runtime (`RuntimeHandle`). `deadline` é o
/// prazo de quem pediu: depois dele a resposta não serve, e a ação não pode rodar no mod.
pub trait SurfaceLink: Send + Sync {
    fn call(&self, call: ModsCall, deadline: Instant) -> CallFuture;
}

pub type ShownFuture = Pin<Box<dyn Future<Output = Option<String>> + Send>>;

/// O elo da sessão com terminal (`mods::terminal::TerminalLink`): os pedidos dos apps, a leitura do
/// painel na frente pela tela e o fim do vigia de tamanho.
pub trait TerminalProbe: SurfaceLink {
    fn read_shown(&self) -> ShownFuture;
    fn stop(&self);
    /// A âncora da faixa do último `/ui` (`tree::anchor`), para o executor reconhecer a faixa inteira focada.
    fn anchor(&self, anchor: Option<String>);
}

/// Janela que junta as leituras do painel na frente (risco "shown_id na troca de aba sem redesenho").
pub const SHOWN_READ_WINDOW: Duration = Duration::from_millis(300);
/// Com terminal o press vem depois da leitura, da roda ou da reserva por teclado: a janela cobre o
/// orçamento do pedido inteiro, nada além dele, porque a rota fecha o clique no fim (`finish_click`).
const TERMINAL_CLICK_WINDOW: Duration = super::routes::REQUEST_BUDGET;
const PRESSED_KEPT: usize = 20;
const FOCUS_KEPT: usize = 20;

/// Um painel no espelho da sessão com terminal, como o plugin do Hangar o mandou.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalPane {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "inline")]
    pub placement: String,
    #[serde(default)]
    pub columns: Option<u64>,
    #[serde(default)]
    pub tree: Value,
    /// Estado estruturado do painel, quando o plugin manda um para o app desenhar com o tema dele (o `/btw`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

fn inline() -> String {
    "inline".into()
}

/// A faixa e os painéis que o plugin do Hangar viu no terminal (`/api/plugin/ui`). `columns` é o
/// `bodyColumns` da faixa.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalView {
    pub above: Value,
    pub columns: Option<u64>,
    pub panes: Vec<TerminalPane>,
    pub shown: Option<String>,
    pub caps: Vec<String>,
    /// A largura que corta a prévia com painel ancorado: o `columns` do plugin (`bodyColumns` mais o `[-]`).
    pub crop_columns: Option<u64>,
}

impl TerminalView {
    pub fn ids(&self) -> Vec<String> {
        self.panes.iter().map(|pane| pane.id.clone()).collect()
    }

    pub fn titles(&self) -> Vec<String> {
        self.panes.iter().map(|pane| if pane.title.is_empty() { pane.id.clone() } else { pane.title.clone() }).collect()
    }

    /// A tela é a fonte; sem a linha de abas na tela vale o `shown` do plugin (T1); sem nenhum, o último.
    fn shown_id(&self, screen: Option<&str>) -> Option<String> {
        let has = |id: &str| self.panes.iter().any(|pane| pane.id == id);
        screen.filter(|id| has(id)).or(self.shown.as_deref().filter(|id| has(id))).map(str::to_owned)
            .or_else(|| self.panes.last().map(|pane| pane.id.clone()))
    }

    fn app_json(&self, screen: Option<&str>) -> Value {
        json!({"above": if super::tree::is_engine_only(&self.above) { Value::Null } else { self.above.clone() },
               "panes": self.panes, "shown_id": self.shown_id(screen), "columns": self.columns, "source": "terminal", "caps": self.caps})
    }
}

/// A resposta ao hook de `ui.focus` do plugin: se há alvo armado e, quando cabe, o elemento que entra
/// no lugar do pedido.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FocusTarget {
    pub armed: bool,
    pub attempt: Option<String>,
    pub rewrite: Option<String>,
}

/// Um foco que o plugin viu (`/api/plugin/focused`), na ordem de `seq`.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusSeen {
    pub seq: u64,
    pub attempt: String,
    pub request_id: String,
    pub element: Option<String>,
    /// O mod do elemento focado. `None`: parada do motor, ou plugin do Hangar de antes de o foco levá-lo.
    pub plugin: Option<String>,
    pub denied: bool,
}

struct Focus {
    attempt: String,
    site: String,
    plugin: Option<String>,
    key: String,
    rewritten: bool,
}

/// Um botão de mod pressionado no terminal, como o plugin contou.
struct Pressed {
    at: Instant,
    site: String,
    /// `None`: plugin do Hangar carregado antes de o press levar o mod.
    plugin: Option<String>,
    key: String,
}

/// O press é do mod `expected`. Sem o mod no press, vale só o lugar e a `key`, como antes: o plugin do
/// Hangar já carregado numa sessão viva não o manda.
fn same_mod(seen: Option<&str>, expected: &str) -> bool {
    seen.is_none_or(|seen| seen == expected)
}

/// O que só a sessão com terminal tem.
struct Terminal {
    probe: Arc<dyn TerminalProbe>,
    /// Por `Arc`, como o `Ui`: quem lê copia o ponteiro sob a trava global e monta o JSON fora dela.
    view: Option<Arc<TerminalView>>,
    /// Muda a cada vista nova e a cada leitura da tela: uma publicação montada fora da trava com versão
    /// velha não passa na frente da mais nova.
    version: u64,
    screen_shown: Option<String>,
    reading: bool,
    pressed: Vec<Pressed>,
    scrolls: HashMap<String, (u64, i64)>,
    focus: Option<Focus>,
    seen: Vec<FocusSeen>,
}

impl Terminal {
    fn new(probe: Arc<dyn TerminalProbe>) -> Self {
        Self { probe, view: None, version: 0, screen_shown: None, reading: false, pressed: Vec::new(), scrolls: HashMap::new(),
            focus: None, seen: Vec::new() }
    }
}

/// Mesmos tetos do Python (`plugin_bridge`): o app trata o aviso igual nas duas fontes. O máximo e a
/// quantidade guardada são os do `side.rs`, que já os aplica aos avisos que vêm do Python.
const TOAST_MIN_MS: u64 = 1000;
const TOAST_MAX_MS: u64 = crate::side::TOAST_MAX_MS as u64;
const TOAST_MAX_CHARS: usize = 2000;
const TOAST_PLUGIN_CHARS: usize = 64;
/// Por quanto tempo o efeito (cópia, URL) ainda é do clique: a mesma janela do plugin (`APP_PRESS_MS`).
const CLICK_WINDOW: Duration = Duration::from_millis(1500);

struct Click {
    site: String,
    key: String,
    /// O mod do botão, que veio no pedido do app: só a cópia dele é do clique (A11).
    plugin: String,
    attempt: String,
    until: Instant,
    matched: bool,
    copied: Option<String>,
    opened: Option<String>,
    /// Acorda quem espera o efeito do clique (`finish_click`) quando a cópia ou a URL chega.
    effect: Arc<tokio::sync::Notify>,
}

struct Session {
    /// A vida do ator que atende a sessão, única no servidor (`Mods::new_life`): a publicação de um ator
    /// velho, de outra sessão que teve o mesmo nome, não casa com ela.
    life: u64,
    /// O processo do `claude -p` (chave durável e cano): o renomear fecha e reabre a sessão no mesmo. Começa
    /// pela chave durável (`key:...`), que vai no token da ponte do processo.
    process: String,
    /// Com terminal: a chave do token que o processo recebeu no lançamento, quando não é a chave durável.
    plugin_key: Option<String>,
    link: Arc<dyn SurfaceLink>,
    lock: Arc<tokio::sync::Mutex<()>>,
    /// O último `plugin_ui`, no texto que sai aos aparelhos e que se compara. Por `Arc`: quem lê copia o
    /// ponteiro sob a trava global e trabalha fora dela.
    ui: Option<Arc<str>>,
    toasts: Vec<(Instant, Value)>,
    click: Option<Click>,
    /// Só na sessão com terminal (fase 3): o espelho que o plugin manda, o elo e as esperas do clique.
    terminal: Option<Terminal>,
    /// Sem terminal: o que o plugin do Hangar manda pela ponte, juntado à vista da superfície. Por `Arc`: sob
    /// a trava global só se copia o ponteiro, e a identidade diz se uma publicação ainda é a da vez.
    extra: Arc<SurfaceExtra>,
    /// Sem terminal: a última vista da superfície antes da junção, republicada quando o `extra` muda.
    surface_view: Option<Arc<Value>>,
}

/// O que o plugin do Hangar manda pela ponte numa sessão sem terminal: o que ele atende (`caps`) e o estado
/// estruturado de painéis por id (`data`). A árvore dos painéis vem da superfície; isto só se junta a ela.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceExtra {
    pub caps: Vec<String>,
    pub data: BTreeMap<String, Value>,
}

/// A vista da superfície com o que o plugin mandou pela ponte; montada fora da trava global.
fn with_extra(view: &Value, extra: &SurfaceExtra) -> Value {
    let mut view = view.clone();
    // Sem nada do plugin, a vista sai como sempre saiu.
    if extra.caps.is_empty() && extra.data.is_empty() { return view; }
    view["caps"] = json!(extra.caps);
    if let Some(panes) = view["panes"].as_array_mut() {
        for pane in panes {
            if let Some(data) = pane["id"].as_str().and_then(|id| extra.data.get(id)) { pane["data"] = data.clone(); }
        }
    }
    view
}

/// UI publicada por um assinante externo via canal IPC (3.ª fonte, ao lado de `Surface` e `Terminal`).
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalUi {
    pub policy: UiPolicy,
    pub above: Option<Value>,
    pub context_card: Option<Value>,
    pub panes: Vec<TerminalPane>,
    pub shown_id: Option<String>,
    pub caps: Vec<String>,
}

/// Coleta todos os `plugin_id` encontrados em uma subárvore (formato real do engine `press.plugin`,
/// `group.plugin`, além de `part.plugin` e `plugin` direto).
fn collect_tree_plugins(node: &Value, out: &mut BTreeSet<String>) {
    for path in [&["press", "plugin"][..], &["group", "plugin"][..], &["part", "plugin"][..]] {
        let mut cur = node;
        for key in path {
            let Some(next) = cur.get(*key) else {
                cur = &Value::Null;
                break;
            };
            cur = next;
        }
        if let Some(plugin) = cur.as_str().filter(|s| !s.is_empty()) {
            out.insert(plugin.to_owned());
        }
    }
    if let Some(plugin) = node.get("plugin").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        out.insert(plugin.to_owned());
    }
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            collect_tree_plugins(child, out);
        }
    }
}

/// Coleta os `plugin_id` nativos presentes na árvore de faixa ou de painéis de um `plugin_ui`.
fn extract_native_plugins(ui: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(above) = ui.get("above") {
        collect_tree_plugins(above, &mut out);
    }
    if let Some(panes) = ui.get("panes").and_then(Value::as_array) {
        for pane in panes {
            if let Some(plugin) = pane.get("plugin").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                out.insert(plugin.to_owned());
            }
            if let Some(tree) = pane.get("tree") {
                collect_tree_plugins(tree, &mut out);
            }
        }
    }
    out
}

fn subtree_has_engine(node: &Value) -> bool {
    if node.get("type").and_then(Value::as_str) == Some("engine") {
        return true;
    }
    node.get("children")
        .and_then(Value::as_array)
        .is_some_and(|children| children.iter().any(subtree_has_engine))
}

/// Remove recursivamente subárvores pertencentes exclusivamente a plugins em `plugins`, preservando
/// nós do motor (`type == "engine"`) e ramos de outros mods.
fn strip_plugin_nodes(node: &Value, plugins: &BTreeSet<&str>) -> Option<Value> {
    if !subtree_has_engine(node) {
        let mut found = BTreeSet::new();
        collect_tree_plugins(node, &mut found);
        if !found.is_empty() && found.iter().all(|p| plugins.contains(p.as_str())) {
            return None;
        }
    }
    let Some(obj) = node.as_object() else { return Some(node.clone()) };
    let Some(children) = obj.get("children").and_then(Value::as_array) else {
        return Some(node.clone());
    };
    let had_children = !children.is_empty();
    let kept: Vec<Value> = children.iter().filter_map(|child| strip_plugin_nodes(child, plugins)).collect();
    if had_children && kept.is_empty() && obj.get("type").and_then(Value::as_str) != Some("engine") {
        return None;
    }
    let mut cloned = obj.clone();
    cloned.insert("children".into(), Value::Array(kept));
    Some(Value::Object(cloned))
}

fn pane_belongs_to_any(pane: &Value, plugins: &BTreeSet<&str>) -> bool {
    if pane.get("plugin").and_then(Value::as_str).is_some_and(|p| plugins.contains(p)) {
        return true;
    }
    let Some(tree) = pane.get("tree") else { return false };
    let mut found = BTreeSet::new();
    collect_tree_plugins(tree, &mut found);
    found.iter().any(|p| plugins.contains(p.as_str()))
}

/// Compõe a UI nativa (`Surface`/`Terminal`/`Loose`) com a 3.ª fonte `External`, respeitando a
/// regra anti-duplicação por `(sessão, plugin_id)` e a precedência de `PreferExternal`.
fn compose_with_external(native_raw: Option<&str>, external: &BTreeMap<String, ExternalUi>) -> Option<Value> {
    let native = native_raw.and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let native_plugins = native.as_ref().map(extract_native_plugins).unwrap_or_default();
    let active: Vec<(&String, &ExternalUi)> = external
        .iter()
        .filter(|(plugin_id, ext)| {
            !(ext.policy == UiPolicy::FallbackWhenNoNative && native_plugins.contains(plugin_id.as_str()))
        })
        .collect();
    if active.is_empty() {
        return native;
    }

    let preferred: BTreeSet<&str> = active
        .iter()
        .filter(|(_, ext)| ext.policy == UiPolicy::PreferExternal)
        .map(|(id, _)| id.as_str())
        .collect();
    let preferred_pane_ids: BTreeSet<&str> = active
        .iter()
        .filter(|(_, ext)| ext.policy == UiPolicy::PreferExternal)
        .flat_map(|(_, ext)| ext.panes.iter().map(|p| p.id.as_str()))
        .collect();

    let mut out = native.unwrap_or_else(|| empty_ui("external"));
    let mut above_parts: Vec<Value> = Vec::new();
    if let Some(existing) = out.get("above").filter(|v| !v.is_null()) {
        if preferred.is_empty() {
            above_parts.push(existing.clone());
        } else if let Some(stripped) = strip_plugin_nodes(existing, &preferred) {
            above_parts.push(stripped);
        }
    }
    let mut panes: Vec<Value> = out
        .get("panes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|pane| {
            if preferred.is_empty() {
                return true;
            }
            let id_clashed = pane.get("id").and_then(Value::as_str).is_some_and(|id| preferred_pane_ids.contains(id));
            let plugin_clashed = pane_belongs_to_any(pane, &preferred);
            !id_clashed && !plugin_clashed
        })
        .collect();
    let mut seen_panes: BTreeSet<String> = panes
        .iter()
        .filter_map(|p| p.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut caps: Vec<String> = out
        .get("caps")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut context_cards: Vec<Value> = Vec::new();
    let mut shown_id = out
        .get("shown_id")
        .and_then(Value::as_str)
        .filter(|id| seen_panes.contains(*id))
        .map(str::to_owned);

    for (plugin_id, ext) in active {
        if let Some(above) = ext.above.as_ref().filter(|v| !v.is_null()) {
            above_parts.push(above.clone());
        }
        if let Some(card) = ext.context_card.as_ref().filter(|v| !v.is_null()) {
            context_cards.push(json!({"plugin": plugin_id, "card": card}));
        }
        for pane in &ext.panes {
            if seen_panes.insert(pane.id.clone())
                && let Ok(mut val) = serde_json::to_value(pane)
            {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("external".into(), Value::Bool(true));
                }
                panes.push(val);
            }
        }
        // Só ocupa a frente vazia: o painel nativo que a pessoa escolheu continua na frente.
        if let Some(candidate) = ext.shown_id.as_deref().filter(|id| seen_panes.contains(*id))
            && shown_id.is_none()
        {
            shown_id = Some(candidate.to_owned());
        }
        for cap in &ext.caps {
            if !caps.contains(cap) {
                caps.push(cap.clone());
            }
        }
    }

    out["above"] = match above_parts.len() {
        0 => Value::Null,
        1 => above_parts.remove(0),
        _ => json!({"type": "Box", "props": {"flexDirection": "column"}, "children": above_parts}),
    };
    out["panes"] = Value::Array(panes);
    out["shown_id"] = shown_id.map_or(Value::Null, Value::String);
    if !caps.is_empty() {
        out["caps"] = json!(caps);
    }
    if !context_cards.is_empty() {
        out["context_cards"] = Value::Array(context_cards);
    }
    Some(out)
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    toast_seq: u64,
    /// Ordem dos avisos de foco e rolagem da sessão com terminal.
    seq: u64,
    /// Por nome, a trava que segura a gravação da vista e a entrega aos aparelhos juntas: entre duas
    /// publicações que se cruzam, a que grava por último também entrega por último. Pelo nome, não pela vida,
    /// porque a limpeza de uma sessão substituída também precisa da vez. Ordem: ela antes de `inner` e dos hubs.
    /// ponytail: uma entrada por nome visto, nunca removida; nomes de sessão são poucos.
    publishing: HashMap<String, Arc<Mutex<()>>>,
    /// Faixa e avisos da sessão Claude sem entrada aqui (aberta à mão no terminal), pelo nome com que o
    /// plugin assina: os aparelhos os veem como antes, quando era o Python que os guardava. Saem quando a
    /// sessão entra no Rust.
    loose: HashMap<String, Loose>,
    /// 3.ª fonte: UI publicada via canal IPC externo, por `sessão -> plugin_id`.
    external: HashMap<String, BTreeMap<String, ExternalUi>>,
    /// Último quadro composto (nativo + externo) entregue aos aparelhos quando há camada externa na sessão.
    composed_ui: HashMap<String, Arc<str>>,
    /// Avisos de plugins externos para sessões sem entrada em `sessions`/`loose` (ex.: Antigravity, Codex, Kimi, Pi).
    external_toasts: HashMap<String, Vec<(Instant, Value)>>,
}

#[derive(Default)]
struct Loose {
    /// A chave do token do processo que publicou (`chave.hmac`); `None` no token só do nome.
    owner: Option<String>,
    ui: Option<Arc<str>>,
    toasts: Vec<(Instant, Value)>,
}

/// A entrada solta do processo `owner`: outro processo com o mesmo nome não herda faixa nem avisos, como no `attach`.
/// `true` quando a entrada era de outro processo e tinha faixa ou aviso, que o hub ainda guarda no retrato.
fn loose_of<'a>(loose: &'a mut HashMap<String, Loose>, name: &str, owner: Option<&str>) -> (&'a mut Loose, bool) {
    let entry = loose.entry(name.to_owned()).or_default();
    let mut replaced = false;
    if entry.owner.as_deref() != owner {
        replaced = entry.ui.is_some() || !entry.toasts.is_empty();
        *entry = Loose { owner: owner.map(str::to_owned), ..Loose::default() };
    }
    (entry, replaced)
}

/// O aviso com o número `seq`, guardado em `toasts` com o vencimento, até `TOASTS_KEPT` vivos.
fn push_toast(toasts: &mut Vec<(Instant, Value)>, now: Instant, seq: u64, plugin: &str, text: &str, timeout_ms: u64) -> Value {
    let ms = if timeout_ms == 0 { TOAST_DEFAULT_MS } else { timeout_ms }.clamp(TOAST_MIN_MS, TOAST_MAX_MS);
    let toast = json!({"id": format!("rs-{}-{seq}", boot()),
        "text": text.chars().take(TOAST_MAX_CHARS).collect::<String>(),
        "plugin": plugin.chars().take(TOAST_PLUGIN_CHARS).collect::<String>(), "timeoutMs": ms});
    toasts.retain(|(until, _)| *until > now);
    toasts.push((now + Duration::from_millis(ms), toast.clone()));
    if toasts.len() > TOASTS_KEPT {
        let extra = toasts.len() - TOASTS_KEPT;
        toasts.drain(..extra);
    }
    toast
}

#[derive(Clone, Default)]
pub struct Mods {
    inner: Arc<Mutex<Inner>>,
    hubs: Arc<OnceLock<WeakHubs>>,
    lives: Arc<std::sync::atomic::AtomicU64>,
    /// Acorda quem espera press, fechar, foco e rolagem da sessão com terminal.
    notify: Arc<Notify>,
    /// O relógio da janela do clique e do prazo dos avisos (`set_clock`).
    clock: Arc<OnceLock<Clock>>,
}

/// Troca o relógio de parede: os testes param o tempo para a janela do clique e o prazo dos avisos não
/// dependerem da carga da máquina.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

pub(crate) use hangar_core::ids::random_hex;

/// O número dos avisos recomeça a cada subida: o prefixo impede o app de tomar um aviso novo por um
/// já mostrado, como o `_TOAST_BOOT` do Python.
fn boot() -> &'static str {
    static BOOT: OnceLock<String> = OnceLock::new();
    BOOT.get_or_init(|| random_hex(4))
}

/// `plugin_ui` sem faixa e sem painel: a sessão saiu do Rust ou foi substituída.
fn empty_ui(source: &str) -> Value {
    json!({"above": null, "panes": [], "shown_id": null, "columns": null, "source": source})
}

impl Mods {
    pub fn bind_hubs(&self, hubs: WeakHubs) {
        let _ = self.hubs.set(hubs);
    }

    /// Vale para todas as cópias deste `Mods`; só o primeiro relógio fica.
    pub fn set_clock(&self, clock: Clock) {
        let _ = self.clock.set(clock);
    }

    fn now(&self) -> Instant {
        self.clock.get().map_or_else(Instant::now, |clock| clock())
    }

    /// Identificador de uma vida de ator, único no servidor. A geração da sessão não serve: ela conta por
    /// chave durável, e duas sessões que tiveram o mesmo nome podem ter a mesma.
    pub fn new_life(&self) -> u64 {
        self.lives.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }

    /// O ator abriu a sessão no Rust: daqui em diante os pedidos dos apps são dele (dono único). Os
    /// avisos vivos ficam; a faixa espera o primeiro desenho do processo novo.
    pub fn attach(&self, name: &str, life: u64, link: Arc<dyn SurfaceLink>) {
        self.attach_process(name, name, life, link);
    }

    /// `attach` com o processo do `claude -p`. Reaberta no mesmo processo (renomear), a sessão herda os avisos
    /// vivos. Outro processo com o mesmo nome não herda nada: nem avisos, nem faixa, nem clique em aberto.
    pub fn attach_process(&self, name: &str, process: &str, life: u64, link: Arc<dyn SurfaceLink>) {
        self.attach_with(name, process, None, life, link, None);
    }

    /// A sessão com terminal abriu no Rust (fase 3): os pedidos dos apps vão ao elo dela (dono único). O
    /// processo é a chave durável mais o pane e a criação dele (`key:pane:created`, Task 16): o renomear
    /// reabre no mesmo e herda como a sessão sem terminal.
    pub fn attach_terminal(&self, name: &str, process: &str, life: u64, probe: Arc<dyn TerminalProbe>) {
        self.attach_terminal_keyed(name, process, None, life, probe);
    }

    /// `attach_terminal` com a chave do token que o processo recebeu no lançamento (`plugin_key` do vínculo).
    pub fn attach_terminal_keyed(&self, name: &str, process: &str, plugin_key: Option<&str>, life: u64, probe: Arc<dyn TerminalProbe>) {
        let link: Arc<dyn SurfaceLink> = probe.clone();
        self.attach_with(name, process, plugin_key, life, link, Some(Terminal::new(probe)));
    }

    fn attach_with(&self, name: &str, process: &str, plugin_key: Option<&str>, life: u64, link: Arc<dyn SurfaceLink>, terminal: Option<Terminal>) {
        let source = if terminal.is_some() { "terminal" } else { "surface" };
        let lock = self.publishing(name);
        let publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (replaced, old_probe, recomposed) = {
            let mut inner = self.inner.lock().unwrap();
            inner.loose.remove(name);
            let old = inner.sessions.remove(name);
            let replaced = old.as_ref().is_some_and(|old| old.process != process);
            let old_probe = old.as_ref().and_then(|old| old.terminal.as_ref().map(|terminal| terminal.probe.clone()));
            let (toasts, extra) = old.filter(|old| old.process == process).map(|old| (old.toasts, old.extra)).unwrap_or_default();
            inner.sessions.insert(name.to_owned(), Session { life, process: process.to_owned(), plugin_key: plugin_key.map(str::to_owned), link,
                lock: Arc::default(), ui: None, toasts, click: None, terminal, extra, surface_view: None });
            let recomposed = Self::compose_locked(&mut inner, name, None);
            (replaced, old_probe, recomposed)
        };
        // O vigia da sessão anterior para: o elo novo tem o dele.
        if let Some(probe) = old_probe {
            probe.stop();
        }
        // A faixa que os aparelhos guardam é da sessão substituída; preserva eventual camada externa ativa.
        if replaced {
            let out = recomposed.unwrap_or_else(|| Arc::from(empty_ui(source).to_string()));
            self.deliver(name, "plugin_ui", &out);
        }
        drop(publishing);
        self.notify.notify_waiters();
    }

    /// A sessão saiu do Rust (S9): esquece o estado, para o elo da sessão com terminal e limpa a faixa dos
    /// aparelhos. Só a vida `life`: outra sessão com o mesmo nome fica.
    pub fn forget(&self, name: &str, life: u64) {
        let lock = self.publishing(name);
        let publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed = {
            let mut inner = self.inner.lock().unwrap();
            inner.sessions.get(name).is_some_and(|session| session.life == life).then(|| inner.sessions.remove(name)).flatten()
        };
        if let Some(session) = removed {
            let source = match &session.terminal {
                Some(terminal) => {
                    terminal.probe.stop();
                    "terminal"
                }
                None => "surface",
            };
            let delivered = self.recompose_for_delivery(name, None)
                .unwrap_or_else(|| Arc::from(empty_ui(source).to_string()));
            self.deliver(name, "plugin_ui", &delivered);
            drop(publishing);
            self.notify.notify_waiters();
        }
    }

    pub fn owns(&self, name: &str) -> bool {
        self.inner.lock().unwrap().sessions.contains_key(name)
    }

    /// A sessão do processo que chama a ponte do plugin, pelo nome atual. O token com chave
    /// (`chave.hmac`) diz o processo, também depois de um renomear e de o servidor reiniciar; a conferência
    /// do HMAC com o `sessao` fica na rota. O token só do nome, de processo lançado antes da chave, vale
    /// para a sessão que tem esse nome agora. Sem sessão, o pedido segue ao Python.
    pub fn bridge_session(&self, sessao: &str, token: &str) -> Option<String> {
        let inner = self.inner.lock().unwrap();
        let Some((key, _)) = token.split_once('.') else { return inner.sessions.contains_key(sessao).then(|| sessao.to_owned()) };
        let mut found = inner.sessions.iter().filter(|(_, session)| {
            session.process.split(':').next() == Some(key) || session.plugin_key.as_deref() == Some(key)
        }).map(|(name, _)| name.clone());
        match (found.next(), found.next()) {
            (Some(name), None) => Some(name),
            // Chave que nenhum processo tem (servidor anterior): o nome, como no `admit` do `/pull`.
            (None, _) => inner.sessions.contains_key(sessao).then(|| sessao.to_owned()),
            _ => None,
        }
    }

    pub fn link(&self, name: &str) -> Option<Turn> {
        self.inner.lock().unwrap().sessions.get(name).map(|session| Turn { link: session.link.clone(), lock: session.lock.clone() })
    }

    /// Guarda e entrega o `plugin_ui`; devolve se mudou. É o único ponto que compara a vista nova com a
    /// anterior: a superfície publica a cada desenho guardado, sem guardar cópia para comparar.
    pub fn publish_ui(&self, name: &str, life: u64, data: Value) -> bool {
        if data["source"] != "surface" { return self.publish_if(name, life, data, |_| true); }
        let view = Arc::new(data);
        let extra = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name).filter(|session| session.life == life) else { return false };
            session.surface_view = Some(view.clone());
            session.extra.clone()
        };
        self.publish_surface(name, life, view, extra)
    }

    /// O `/ui` do plugin numa sessão sem terminal: guarda o `extra` e republica a última vista com ele.
    pub fn surface_extra(&self, name: &str, extra: SurfaceExtra) {
        let extra = Arc::new(extra);
        let (life, view) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name) else { return };
            session.extra = extra.clone();
            (session.life, session.surface_view.clone())
        };
        if let Some(view) = view { self.publish_surface(name, life, view, extra); }
    }

    /// Junta fora da trava e publica só se vista e `extra` ainda forem os da sessão: um desenho e um `/ui` que se
    /// cruzam não deixam o mais velho por último.
    fn publish_surface(&self, name: &str, life: u64, view: Arc<Value>, extra: Arc<SurfaceExtra>) -> bool {
        let data = with_extra(&view, &extra);
        self.publish_if(name, life, data, |session| {
            session.surface_view.as_ref().is_some_and(|now| Arc::ptr_eq(now, &view)) && Arc::ptr_eq(&session.extra, &extra)
        })
    }

    /// `current`: conferido sob a trava, diz se a publicação ainda é a da vez (a da sessão com terminal é
    /// montada fora da trava e não pode passar na frente de uma mais nova). Gravar e entregar ficam sob a
    /// trava de publicação: a que passou na conferência por último é também a última a chegar aos aparelhos.
    fn publish_if(&self, name: &str, life: u64, data: Value, current: impl Fn(&Session) -> bool) -> bool {
        let raw: Arc<str> = data.to_string().into();
        let lock = self.publishing(name);
        let _publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let out: Arc<str> = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name).filter(|session| session.life == life && current(session)) else { return false };
            if session.ui.as_ref() == Some(&raw) {
                return false;
            }
            session.ui = Some(raw.clone());
            Self::compose_locked(&mut inner, name, Some(&raw)).unwrap_or(raw)
        };
        self.deliver(name, "plugin_ui", &out);
        true
    }

    /// O ator morreu sem passar pelo `close`: a faixa e os painéis somem dos apps, e a sessão segue com o
    /// mesmo dono até o `close` a esquecer.
    pub fn clear_ui(&self, name: &str, life: u64) {
        // O que o plugin anunciou morreu com o processo: sem isso o app seguiria mandando `/btw` a ninguém.
        if let Some(session) = self.inner.lock().unwrap().sessions.get_mut(name).filter(|session| session.life == life) {
            session.extra = Arc::default();
            session.surface_view = None;
        }
        self.publish_ui(name, life, empty_ui("surface"));
    }

    /// Aviso de mod (`ui_toast`, S6): o Claude Code já descarta o que vem a menos de 2 s do anterior do
    /// mesmo mod, e o Hangar não limita de novo.
    pub fn toast(&self, name: &str, life: u64, plugin: &str, text: &str, timeout_ms: u64) {
        if text.trim().is_empty() {
            return;
        }
        let toast = {
            let mut inner = self.inner.lock().unwrap();
            inner.toast_seq += 1;
            let seq = inner.toast_seq;
            let Some(session) = inner.sessions.get_mut(name).filter(|session| session.life == life) else { return };
            push_toast(&mut session.toasts, self.now(), seq, plugin, text, timeout_ms)
        };
        self.deliver(name, "plugin_toast", &toast.to_string());
    }

    /// Aviso de mod da sessão sem entrada aqui (`Loose`). `owner`: a chave do token do processo.
    pub fn loose_toast(&self, name: &str, owner: Option<&str>, plugin: &str, text: &str, timeout_ms: u64) {
        if text.trim().is_empty() {
            return;
        }
        let (toast, replaced, cleared_ui) = {
            let mut inner = self.inner.lock().unwrap();
            // Entrou no Rust no meio: o aviso dela é do processo, pela ponte com a sessão.
            if inner.sessions.contains_key(name) { return; }
            inner.toast_seq += 1;
            let seq = inner.toast_seq;
            let now = self.now();
            let (loose, replaced) = loose_of(&mut inner.loose, name, owner);
            let toast = push_toast(&mut loose.toasts, now, seq, plugin, text, timeout_ms);
            let cleared_ui = replaced.then(|| Self::compose_locked(&mut inner, name, None)).flatten();
            (toast, replaced, cleared_ui)
        };
        if replaced { self.forget_loose(name, cleared_ui.as_deref()); }
        self.deliver(name, "plugin_toast", &toast.to_string());
    }

    /// Faixa e painéis da sessão sem entrada aqui, no formato que o Python publicava (`{above, panes}`,
    /// sem a largura nem o estado estruturado dos painéis). Reenvio igual não vira evento. `owner`: a chave do
    /// token do processo.
    pub fn loose_ui(&self, name: &str, owner: Option<&str>, above: Value, panes: Vec<TerminalPane>) {
        // Painel sem árvore é o estado do `/btw` de um `claude -p`, que só se junta à vista da superfície: solto, não
        // há vista, e o app esperaria um desenho que não vem.
        let panes: Vec<TerminalPane> = panes.into_iter().filter(|pane| !pane.tree.is_null()).map(|pane| TerminalPane { data: None, ..pane }).collect();
        let raw: Arc<str> = json!({"above": above, "panes": panes}).to_string().into();
        let lock = self.publishing(name);
        let _publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (replaced, out) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.sessions.contains_key(name) { return; }
            let (loose, replaced) = loose_of(&mut inner.loose, name, owner);
            if loose.ui.as_ref() == Some(&raw) { return; }
            loose.ui = Some(raw.clone());
            let out = Self::compose_locked(&mut inner, name, Some(&raw)).unwrap_or(raw);
            (replaced, out)
        };
        if replaced { self.forget_loose(name, None); }
        self.deliver(name, "plugin_ui", &out);
    }

    /// O mod copiou um texto. Com clique do app em aberto, o texto volta na resposta do clique, para o
    /// aparelho de quem clicou; sem clique, vira aviso (spec, "Fonte superfície", passo 6).
    pub fn copied(&self, name: &str, life: u64, plugin: &str, text: &str) {
        let now = self.now();
        let taken = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name).filter(|session| session.life == life) else { return };
            match session.click.as_mut().filter(|click| click.until > now && click.plugin == plugin) {
                Some(click) => {
                    click.copied = Some(text.to_owned());
                    click.effect.notify_one();
                    true
                }
                None => false,
            }
        };
        if !taken {
            self.toast(name, life, plugin, text, TOAST_DEFAULT_MS);
        }
    }

    /// O mod do controle `key` (de um dos `kinds`) no lugar `site` do último `plugin_ui`, para o app de antes
    /// de o pedido levar o mod. A `key` em mais de um mod no lugar não diz de qual é: nenhum.
    pub fn plugin_of(&self, name: &str, site: &str, key: &str, kinds: &[&str]) -> Option<String> {
        let raw = self.inner.lock().unwrap().sessions.get(name)?.ui.clone()?;
        // O parse da árvore (até ~400 KB) fica fora da trava de todas as sessões.
        let ui: Value = serde_json::from_str(&raw).ok()?;
        let tree = if site == BAND_SITE { &ui["above"] }
            else { &ui["panes"].as_array()?.iter().find(|pane| pane["id"] == site)?["tree"] };
        if super::tree::ambiguous(tree, None, key, kinds) { return None; }
        super::tree::find(tree, None, key, kinds).map(|control| control.plugin)
    }

    /// Abre o clique do app: o plugin do Hangar casa o press com ele (`press-start`) e o efeito volta
    /// para quem clicou.
    pub fn begin_click(&self, name: &str, site: &str, plugin: &str, key: &str) -> String {
        let attempt = random_hex(8);
        let now = self.now();
        if let Some(session) = self.inner.lock().unwrap().sessions.get_mut(name) {
            let window = if session.terminal.is_some() { TERMINAL_CLICK_WINDOW } else { CLICK_WINDOW };
            session.click = Some(Click { site: site.to_owned(), key: key.to_owned(), plugin: plugin.to_owned(), attempt: attempt.clone(),
                until: now + window, matched: false, copied: None, opened: None, effect: Arc::default() });
        }
        attempt
    }

    /// O press é o clique que o app pediu? Sim uma vez só, como o `_do_app` do Python. `plugin`: o mod do
    /// press, que o plugin do Hangar carregado antes desta versão não manda.
    pub fn match_click(&self, name: &str, site: &str, plugin: Option<&str>, key: &str) -> Option<String> {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let click = inner.sessions.get_mut(name)?.click.as_mut()?;
        if click.matched || click.site != site || click.key != key || !same_mod(plugin, &click.plugin) || click.until <= now {
            return None;
        }
        click.matched = true;
        Some(click.attempt.clone())
    }

    /// A URL que o mod abriria, para o aparelho de quem clicou. Fora do clique, `false`: o plugin deixa
    /// o mod abrir na máquina do servidor.
    pub fn opened(&self, name: &str, attempt: &str, url: &str) -> bool {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let Some(click) = inner.sessions.get_mut(name).and_then(|session| session.click.as_mut()) else { return false };
        if click.attempt != attempt || click.until <= now {
            return false;
        }
        click.opened = Some(url.to_owned());
        click.effect.notify_one();
        true
    }

    /// Fecha o clique e devolve a cópia e a URL dele. O `onPress` do mod costuma copiar ou abrir sem
    /// `await`: com o press casado pelo plugin e nada ainda, espera o efeito até `wait`.
    pub async fn finish_click(&self, name: &str, attempt: &str, wait: Duration) -> (Option<String>, Option<String>) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            // O `notify_one` guarda a vez quando ninguém espera ainda: o efeito que chega entre a leitura e
            // a espera não se perde.
            let effect = {
                let inner = self.inner.lock().unwrap();
                match inner.sessions.get(name).and_then(|session| session.click.as_ref()).filter(|click| click.attempt == attempt) {
                    Some(click) if click.matched && click.copied.is_none() && click.opened.is_none() => click.effect.clone(),
                    _ => break,
                }
            };
            if tokio::time::timeout_at(deadline, effect.notified()).await.is_err() {
                break;
            }
        }
        let mut inner = self.inner.lock().unwrap();
        let Some(session) = inner.sessions.get_mut(name) else { return (None, None) };
        match session.click.take() {
            Some(click) if click.attempt == attempt => (click.copied, click.opened),
            other => { session.click = other; (None, None) }
        }
    }

    /// O que um hub novo precisa para nascer em dia: a última faixa e os avisos vivos, com o tempo
    /// que resta a cada um (incluindo mods nativos e 3.ª fonte externa).
    pub fn replay(&self, name: &str) -> Vec<(&'static str, String)> {
        self.replay_for(name, true)
    }

    /// Semeadura para um hub novo ou religado. Com `include_native = false` (harnesses sem mod nativo
    /// do Claude), devolve apenas a 3.ª fonte (`External`), sem vazar UI nativa ou solta de outra vida.
    pub fn replay_for(&self, name: &str, include_native: bool) -> Vec<(&'static str, String)> {
        let (ui, toasts) = {
            let inner = self.inner.lock().unwrap();
            let ui = if include_native {
                let native_ui = inner.sessions.get(name).and_then(|s| s.ui.clone())
                    .or_else(|| inner.loose.get(name).and_then(|l| l.ui.clone()));
                inner.composed_ui.get(name).cloned().or(native_ui)
            } else {
                inner.external.get(name)
                    .filter(|m| !m.is_empty())
                    .and_then(|ext| compose_with_external(None, ext))
                    .map(|v| Arc::<str>::from(v.to_string()))
            };
            let mut toasts = if include_native {
                match (inner.sessions.get(name), inner.loose.get(name)) {
                    (Some(session), _) => session.toasts.clone(),
                    (None, Some(loose)) => loose.toasts.clone(),
                    (None, None) => Vec::new(),
                }
            } else {
                Vec::new()
            };
            if let Some(ext_toasts) = inner.external_toasts.get(name) {
                toasts.extend(ext_toasts.iter().cloned());
            }
            if ui.is_none() && toasts.is_empty() {
                return Vec::new();
            }
            (ui, toasts)
        };
        let now = self.now();
        let mut frames: Vec<(&'static str, String)> = ui.iter().map(|ui| ("plugin_ui", ui.to_string())).collect();
        for (until, toast) in toasts.iter().filter(|(until, _)| *until > now) {
            let mut toast = toast.clone();
            toast["timeoutMs"] = json!(crate::side::remaining_ms(*until, now));
            frames.push(("plugin_toast", toast.to_string()));
        }
        frames
    }

    /// Lista os `plugin_id` nativos (`Surface`/`Terminal`/`Loose`) atualmente presentes em `name`.
    pub fn native_plugins(&self, name: &str) -> Vec<String> {
        let raw = {
            let inner = self.inner.lock().unwrap();
            inner.sessions.get(name).and_then(|s| s.ui.clone())
                .or_else(|| inner.loose.get(name).and_then(|l| l.ui.clone()))
        };
        let Some(raw) = raw else { return Vec::new() };
        serde_json::from_str::<Value>(&raw)
            .map(|ui| extract_native_plugins(&ui).into_iter().collect())
            .unwrap_or_default()
    }

    /// Publica UI da 3.ª fonte (`External`) para `(session, plugin_id)`, aplicando precedência sobre
    /// mods nativos e entregando a vista adequada a cada harness sem vazar UI nativa.
    pub fn external_ui(&self, session: &str, plugin_id: &str, ui: ExternalUi) {
        let lock = self.publishing(session);
        let _publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let deliver = {
            let mut inner = self.inner.lock().unwrap();
            let entry = inner.external.entry(session.to_owned()).or_default();
            if entry.get(plugin_id) == Some(&ui) {
                return;
            }
            entry.insert(plugin_id.to_owned(), ui);
            let native = inner.sessions.get(session).and_then(|s| s.ui.clone())
                .or_else(|| inner.loose.get(session).and_then(|l| l.ui.clone()));
            let with_native = Self::compose_locked(&mut inner, session, native.as_deref())
                .unwrap_or_else(|| Arc::from(empty_ui("external").to_string()));
            let ext_only = inner.external.get(session)
                .filter(|m| !m.is_empty())
                .and_then(|ext| compose_with_external(None, ext))
                .map(|v| Arc::<str>::from(v.to_string()))
                .unwrap_or_else(|| Arc::from(empty_ui("external").to_string()));
            (with_native, ext_only)
        };
        self.deliver_external_ui(session, &deliver.0, &deliver.1);
    }

    /// Remove a UI da 3.ª fonte (`External`) de `(session, plugin_id)` e republica/limpa a sessão.
    pub fn external_clear(&self, session: &str, plugin_id: &str) {
        let lock = self.publishing(session);
        let _publishing = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let deliver = {
            let mut inner = self.inner.lock().unwrap();
            let (removed, empty) = match inner.external.get_mut(session) {
                Some(map) => (map.remove(plugin_id).is_some(), map.is_empty()),
                None => (false, false),
            };
            if empty {
                inner.external.remove(session);
            }
            if !removed {
                return;
            }
            let native = inner.sessions.get(session).and_then(|s| s.ui.clone())
                .or_else(|| inner.loose.get(session).and_then(|l| l.ui.clone()));
            let with_native = Self::compose_locked(&mut inner, session, native.as_deref())
                .unwrap_or_else(|| Arc::from(empty_ui("external").to_string()));
            let ext_only = inner.external.get(session)
                .filter(|m| !m.is_empty())
                .and_then(|ext| compose_with_external(None, ext))
                .map(|v| Arc::<str>::from(v.to_string()))
                .unwrap_or_else(|| Arc::from(empty_ui("external").to_string()));
            (with_native, ext_only)
        };
        self.deliver_external_ui(session, &deliver.0, &deliver.1);
    }

    /// Remove toda a UI publicada por `plugin_id` em todas as sessões (chamado automaticamente no EOF do canal IPC).
    pub fn external_clear_plugin(&self, plugin_id: &str) {
        let affected: Vec<String> = {
            let inner = self.inner.lock().unwrap();
            inner.external.iter()
                .filter(|(_, map)| map.contains_key(plugin_id))
                .map(|(session, _)| session.clone())
                .collect()
        };
        for session in affected {
            self.external_clear(&session, plugin_id);
        }
    }

    /// A sessão saiu da lista: a UI e os avisos externos dela não passam a outra sessão com o mesmo nome.
    pub fn external_forget_session(&self, session: &str) {
        let plugins: Vec<String> = {
            let mut inner = self.inner.lock().unwrap();
            inner.external_toasts.remove(session);
            inner.external.get(session).map(|map| map.keys().cloned().collect()).unwrap_or_default()
        };
        for plugin_id in plugins {
            self.external_clear(session, &plugin_id);
        }
    }

    /// Publica um aviso (`toast`) da 3.ª fonte para qualquer sessão (inclusive harnesses sem entrada nativa).
    pub fn external_toast(&self, session: &str, plugin_id: &str, text: &str, timeout_ms: u64) {
        if text.trim().is_empty() {
            return;
        }
        let toast = {
            let mut inner = self.inner.lock().unwrap();
            inner.toast_seq += 1;
            let seq = inner.toast_seq;
            let now = self.now();
            let toasts = inner.external_toasts.entry(session.to_owned()).or_default();
            push_toast(toasts, now, seq, plugin_id, text, timeout_ms)
        };
        self.deliver_external(session, "plugin_toast", &toast.to_string());
    }

    fn recompose_for_delivery(&self, name: &str, native: Option<&str>) -> Option<Arc<str>> {
        let mut inner = self.inner.lock().unwrap();
        Self::compose_locked(&mut inner, name, native)
    }

    fn compose_locked(inner: &mut Inner, name: &str, native: Option<&str>) -> Option<Arc<str>> {
        let Some(ext) = inner.external.get(name).filter(|m| !m.is_empty()) else {
            inner.composed_ui.remove(name);
            return native.map(Arc::from);
        };
        let composed = compose_with_external(native, ext).map(|v| Arc::<str>::from(v.to_string()));
        match &composed {
            Some(raw) => { inner.composed_ui.insert(name.to_owned(), raw.clone()); }
            None => { inner.composed_ui.remove(name); }
        }
        composed
    }

    /// O nome passou a outra sessão (outra vida ou um agente sem o plugin do Claude): a faixa e os avisos
    /// soltos eram da anterior e não voltam a nenhum hub. Recompõe eventual camada externa ativa.
    pub fn release_loose(&self, name: &str) {
        // Sem a trava de publicação: o hub chama com a ligação presa, e a entrega dos mods pega as duas na ordem
        // inversa. Uma publicação que cruze cai no portão do hub.
        let mut inner = self.inner.lock().unwrap();
        inner.loose.remove(name);
        let session_ui = inner.sessions.get(name).and_then(|s| s.ui.clone());
        Self::compose_locked(&mut inner, name, session_ui.as_deref());
    }

    pub fn life(&self, name: &str) -> Option<u64> {
        self.inner.lock().unwrap().sessions.get(name).map(|session| session.life)
    }

    pub fn is_terminal(&self, name: &str) -> bool {
        self.inner.lock().unwrap().sessions.get(name).is_some_and(|session| session.terminal.is_some())
    }

    /// Sessão com terminal: se o espelho do plugin já chegou nesta vida. None fora do terminal.
    /// O campo `faixa` do `/pull`: `false` faz o plugin reenviar o `/ui` sem esperar redesenho. Falta só o
    /// espelho da sessão com terminal já ligada (sem faixa ele ainda traz os `caps`) e a faixa da sessão sem
    /// entrada aqui, que se perde quando o servidor reinicia.
    pub fn band_present(&self, name: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        match inner.sessions.get(name) {
            Some(session) => session.terminal.as_ref().is_none_or(|terminal| terminal.view.is_some()),
            None => inner.loose.get(name).is_some_and(|loose| loose.ui.is_some()),
        }
    }

    /// O espelho da sessão com terminal só na vida `life`: o clique de uma sessão substituída não lê o da nova.
    pub fn terminal_view_in(&self, name: &str, life: u64) -> Option<Arc<TerminalView>> {
        Self::terminal_in(&self.inner.lock().unwrap(), name, life)?.view.clone()
    }

    /// O `/ui` do plugin numa sessão com terminal do Rust: guarda o espelho e publica o `plugin_ui`. A
    /// árvore (até ~400 KB) vira JSON fora da trava de todas as sessões.
    pub fn terminal_ui(&self, name: &str, view: TerminalView) -> bool {
        let view = Arc::new(view);
        let (life, version, screen, probe) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name) else { return false };
            let life = session.life;
            let Some(terminal) = session.terminal.as_mut() else { return false };
            terminal.version += 1;
            terminal.view = Some(view.clone());
            (life, terminal.version, terminal.screen_shown.clone(), terminal.probe.clone())
        };
        self.notify.notify_waiters();
        probe.anchor(super::tree::anchor(&view.above));
        let data = view.app_json(screen.as_deref());
        self.publish_if(name, life, data, |session| session.terminal.as_ref().is_some_and(|terminal| terminal.version == version))
    }

    /// O painel que a linha de abas mostra na frente; None quando ela não está na tela. Só na vida `life`: o
    /// clique de uma sessão substituída não escreve na que reabriu com o mesmo nome.
    pub fn set_screen_shown(&self, name: &str, life: u64, shown: Option<String>) {
        self.screen_shown(name, Some(life), shown);
    }

    /// `set_screen_shown` só na vida `life` quando dada: a leitura agendada por uma sessão não cai na que
    /// reabriu com o mesmo nome enquanto ela lia.
    fn screen_shown(&self, name: &str, only: Option<u64>, shown: Option<String>) {
        let (life, version, view, screen) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name).filter(|session| only.is_none_or(|life| session.life == life)) else { return };
            let life = session.life;
            let Some(terminal) = session.terminal.as_mut() else { return };
            terminal.reading = false;
            terminal.screen_shown = shown;
            terminal.version += 1;
            let Some(view) = terminal.view.clone() else { return };
            (life, terminal.version, view, terminal.screen_shown.clone())
        };
        let data = view.app_json(screen.as_deref());
        self.publish_if(name, life, data, |session| session.terminal.as_ref().is_some_and(|terminal| terminal.version == version));
    }

    /// Lê o painel na frente pela tela, uma vez por janela: a cada `/ui` e depois de cada operação do app.
    pub fn schedule_shown(&self, name: &str) {
        self.schedule(name, None);
    }

    /// `schedule_shown` pedido pelo clique da vida `life`: o de uma sessão substituída não agenda leitura na
    /// que reabriu com o mesmo nome.
    pub fn schedule_shown_in(&self, name: &str, life: u64) {
        self.schedule(name, Some(life));
    }

    fn schedule(&self, name: &str, only: Option<u64>) {
        let (life, probe) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(name).filter(|session| only.is_none_or(|life| session.life == life)) else { return };
            let life = session.life;
            let Some(terminal) = session.terminal.as_mut() else { return };
            if terminal.reading {
                return;
            }
            terminal.reading = true;
            (life, terminal.probe.clone())
        };
        let (mods, name) = (self.clone(), name.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(SHOWN_READ_WINDOW).await;
            let shown = probe.read_shown().await;
            mods.screen_shown(&name, Some(life), shown);
        });
    }

    /// O terminal da vida `life`; nenhum quando a sessão saiu ou reabriu com outra vida.
    fn terminal_in<'a>(inner: &'a Inner, name: &str, life: u64) -> Option<&'a Terminal> {
        inner.sessions.get(name).filter(|session| session.life == life)?.terminal.as_ref()
    }

    /// Espera `check` dar algo no terminal da vida `life`, acordando a cada aviso do plugin, até `wait`. A
    /// sessão que sai (`forget`) ou reabre com outra vida encerra a espera na hora: o press, o fechar, o foco
    /// e a rolagem da sessão nova não são do clique da antiga.
    async fn wait_for<T>(&self, name: &str, life: u64, wait: Duration, mut check: impl FnMut(&Terminal) -> Option<T>) -> Option<T> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            // Inscrito antes de olhar: o aviso que chega entre a conferência e a espera não se perde.
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let found = {
                let inner = self.inner.lock().unwrap();
                check(Self::terminal_in(&inner, name, life)?)
            };
            if found.is_some() {
                return found;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                let inner = self.inner.lock().unwrap();
                return Self::terminal_in(&inner, name, life).and_then(check);
            }
        }
    }

    /// Muda o terminal da sessão; com `only`, só na vida dada (o que o clique escreve). Os avisos da ponte
    /// valem para quem tem o nome agora: a ponte acha a sessão pelo token do processo (`bridge_session`).
    fn with_terminal(&self, name: &str, only: Option<u64>, change: impl FnOnce(&mut Terminal, u64)) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.seq += 1;
            let seq = inner.seq;
            if let Some(terminal) = inner.sessions.get_mut(name).filter(|session| only.is_none_or(|life| session.life == life))
                .and_then(|session| session.terminal.as_mut()) {
                change(terminal, seq);
            }
        }
        self.notify.notify_waiters();
    }

    /// Um botão de mod foi pressionado no terminal (`/api/plugin/pressed`).
    pub fn pressed(&self, name: &str, site: &str, plugin: Option<&str>, element: &str) {
        self.with_terminal(name, None, |terminal, _| {
            terminal.pressed.push(Pressed { at: Instant::now(), site: site.to_owned(), plugin: plugin.map(str::to_owned), key: element.to_owned() });
            let extra = terminal.pressed.len().saturating_sub(PRESSED_KEPT);
            terminal.pressed.drain(..extra);
        });
    }

    pub async fn wait_pressed(&self, name: &str, life: u64, site: &str, plugin: &str, key: &str, since: Instant, wait: Duration) -> bool {
        self.wait_for(name, life, wait, |terminal| terminal.pressed.iter().any(|seen| seen.at >= since && seen.site == site && seen.key == key
            && same_mod(seen.plugin.as_deref(), plugin))
            .then_some(())).await.is_some()
    }

    /// O painel saiu do espelho: o plugin viu o `ui.close`. Outros que o mod fecha junto não importam ((e)).
    pub async fn wait_pane_gone(&self, name: &str, life: u64, site: &str, wait: Duration) -> bool {
        self.wait_for(name, life, wait, |terminal| (!terminal.view.as_ref().is_some_and(|view| view.panes.iter().any(|pane| pane.id == site)))
            .then_some(())).await.is_some()
    }

    /// Arma o alvo da reserva por teclado (T5): o hook de `ui.focus` do plugin pergunta por ele.
    pub fn arm_focus(&self, name: &str, life: u64, site: &str, plugin: Option<&str>, key: &str) -> String {
        let attempt = random_hex(8);
        let focus = Focus { attempt: attempt.clone(), site: site.to_owned(), plugin: plugin.map(str::to_owned), key: key.to_owned(),
            rewritten: false };
        self.with_terminal(name, Some(life), move |terminal, _| terminal.focus = Some(focus));
        attempt
    }

    pub fn disarm_focus(&self, name: &str, life: u64, attempt: &str) {
        self.with_terminal(name, Some(life), |terminal, _| {
            if terminal.focus.as_ref().is_some_and(|focus| focus.attempt == attempt) {
                terminal.focus = None;
            }
        });
    }

    /// O alvo armado agora; só os testes perguntam.
    #[doc(hidden)]
    pub fn armed_focus(&self, name: &str) -> Option<String> {
        Some(self.inner.lock().unwrap().sessions.get(name)?.terminal.as_ref()?.focus.as_ref()?.attempt.clone())
    }

    /// A reescrita só troca por outro elemento do mesmo mod e nunca numa parada do motor (sem `plugin`);
    /// uma por alvo armado ((r), (t)).
    pub fn focus_target(&self, name: &str, request_id: &str, plugin: Option<&str>, element: Option<&str>) -> FocusTarget {
        let inner = self.inner.lock().unwrap();
        let Some(focus) = inner.sessions.get(name).and_then(|session| session.terminal.as_ref()).and_then(|terminal| terminal.focus.as_ref()) else {
            return FocusTarget { armed: false, attempt: None, rewrite: None };
        };
        let fits = !focus.rewritten && request_id == focus.site && plugin.is_some() && element.is_some()
            && focus.plugin.as_deref().is_none_or(|armed| Some(armed) == plugin);
        FocusTarget { armed: true, attempt: Some(focus.attempt.clone()), rewrite: fits.then(|| focus.key.clone()) }
    }

    /// O plugin viu um foco com o alvo `attempt` armado. Recusado quando o alvo já não é esse.
    pub fn focused(&self, name: &str, attempt: &str, request_id: &str, plugin: Option<&str>, element: Option<&str>, denied: bool) -> bool {
        let mut accepted = false;
        self.with_terminal(name, None, |terminal, seq| {
            let Some(focus) = terminal.focus.as_mut().filter(|focus| focus.attempt == attempt) else { return };
            if request_id == focus.site && element == Some(focus.key.as_str()) && !denied {
                focus.rewritten = true;
            }
            terminal.seen.push(FocusSeen { seq, attempt: attempt.to_owned(), request_id: request_id.to_owned(),
                element: element.map(str::to_owned), plugin: plugin.map(str::to_owned), denied });
            let extra = terminal.seen.len().saturating_sub(FOCUS_KEPT);
            terminal.seen.drain(..extra);
            accepted = true;
        });
        accepted
    }

    pub fn focus_seq(&self, name: &str, life: u64) -> u64 {
        let inner = self.inner.lock().unwrap();
        Self::terminal_in(&inner, name, life).and_then(|terminal| terminal.seen.last()).map_or(0, |seen| seen.seq)
    }

    pub async fn wait_focus(&self, name: &str, life: u64, attempt: &str, after: u64, wait: Duration,
        accept: impl Fn(&FocusSeen) -> bool) -> Option<FocusSeen> {
        self.wait_for(name, life, wait, |terminal| terminal.seen.iter()
            .find(|seen| seen.seq > after && seen.attempt == attempt && accept(seen)).cloned()).await
    }

    /// Um painel rolou (`/api/plugin/scroll`): o clique acompanha o `offset`, nunca conta eventos ((u)).
    pub fn scrolled(&self, name: &str, site: &str, offset: i64) {
        self.with_terminal(name, None, |terminal, seq| {
            terminal.scrolls.insert(site.to_owned(), (seq, offset));
        });
    }

    pub fn last_scroll(&self, name: &str, life: u64, site: &str) -> (u64, Option<i64>) {
        let inner = self.inner.lock().unwrap();
        Self::terminal_in(&inner, name, life).and_then(|terminal| terminal.scrolls.get(site))
            .map_or((0, None), |&(seq, offset)| (seq, Some(offset)))
    }

    pub async fn wait_scroll(&self, name: &str, life: u64, site: &str, after: u64, wait: Duration) -> Option<(u64, i64)> {
        self.wait_for(name, life, wait, |terminal| terminal.scrolls.get(site).copied().filter(|(seq, _)| *seq > after)).await
    }

    /// O mod copiou um texto num clique do app com terminal (`/api/plugin/copied`); fora do clique, `false`
    /// e o plugin deixa a cópia acontecer no terminal. Acorda o `finish_click`, como o `copied` e o `opened`.
    pub fn click_copied(&self, name: &str, attempt: &str, text: &str) -> bool {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let Some(click) = inner.sessions.get_mut(name).and_then(|session| session.click.as_mut()) else { return false };
        if click.attempt != attempt || click.until <= now {
            return false;
        }
        click.copied = Some(text.to_owned());
        click.effect.notify_one();
        true
    }

    fn publishing(&self, name: &str) -> Arc<Mutex<()>> {
        self.inner.lock().unwrap().publishing.entry(name.to_owned()).or_default().clone()
    }

    fn deliver(&self, name: &str, event: &str, data: &str) {
        if let Some(hubs) = self.hubs.get().and_then(WeakHubs::upgrade) {
            hubs.deliver_mods(name, event, data);
        }
    }

    fn deliver_external(&self, name: &str, event: &str, data: &str) {
        if let Some(hubs) = self.hubs.get().and_then(WeakHubs::upgrade) {
            hubs.deliver_external_mods(name, event, data);
        }
    }

    fn deliver_external_ui(&self, name: &str, with_native: &str, ext_only: &str) {
        if let Some(hubs) = self.hubs.get().and_then(WeakHubs::upgrade) {
            hubs.deliver_external_ui(name, with_native, ext_only);
        }
    }

    /// O nome solto passou a outro processo: a faixa e os avisos do anterior saem do retrato do hub e dos aparelhos.
    fn forget_loose(&self, name: &str, replacement_ui: Option<&str>) {
        if let Some(hubs) = self.hubs.get().and_then(WeakHubs::upgrade) {
            let empty = json!({"above": null, "panes": []}).to_string();
            hubs.forget_mods(name, replacement_ui.unwrap_or(&empty));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;
    impl SurfaceLink for Quiet {
        fn call(&self, _: ModsCall, _: Instant) -> CallFuture { Box::pin(async { Ok(Value::Null) }) }
    }
    impl TerminalProbe for Quiet {
        fn read_shown(&self) -> ShownFuture { Box::pin(async { None }) }
        fn stop(&self) {}
        fn anchor(&self, _: Option<String>) {}
    }

    /// Reiniciado, o servidor começa sem o espelho: só o `/ui` que chega nesta vida o devolve, mesmo sem faixa
    /// (`above` nulo), porque é ele que traz o que o plugin atende (`caps`).
    #[test]
    fn terminal_mirror_counts_from_the_first_ui_even_without_a_band() {
        let mods = Mods::default();
        assert!(!mods.band_present("s"), "sessão sem entrada e sem `/ui`: o plugin reenvia");
        mods.attach_terminal("s", "key:%1:1", 1, Arc::new(Quiet));
        assert!(!mods.band_present("s"), "aberta, sem o /ui do plugin");
        mods.terminal_ui("s", TerminalView { above: Value::Null, caps: vec!["btw".into()], ..Default::default() });
        assert!(mods.band_present("s"), "o /ui sem faixa já é o espelho");
        mods.attach("u", 2, Arc::new(Quiet));
        assert!(mods.band_present("u"), "sem terminal, o `/ui` não teria onde cair");
    }

    /// Com uma publicação entregando, outra da mesma sessão nem grava: a que grava por último é também a última a
    /// chegar aos aparelhos. A de outra sessão não espera.
    #[test]
    fn a_publication_waits_for_the_one_being_delivered() {
        let mods = Mods::default();
        mods.attach("s", 1, Arc::new(Quiet));
        let lock = mods.publishing("s");
        let delivering = lock.lock().unwrap();
        let other = std::thread::spawn({
            let mods = mods.clone();
            move || mods.publish_ui("s", 1, json!({"above": null, "panes": [], "source": "surface"}))
        });
        mods.attach("t", 2, Arc::new(Quiet));
        assert!(mods.publish_ui("t", 2, json!({"above": null, "panes": [], "source": "surface"})), "outra sessão não espera");
        std::thread::sleep(Duration::from_millis(50));
        assert!(mods.replay("s").is_empty(), "gravou com a entrega da outra em curso");
        drop(delivering);
        assert!(other.join().unwrap());
        assert_eq!(mods.replay("s").len(), 1);
    }

    /// Sessão sem entrada aqui: outro processo com o mesmo nome não herda a faixa nem os avisos do anterior, e o
    /// nome que passa a outra sessão leva a entrada solta embora.
    #[test]
    fn a_loose_band_belongs_to_the_process_and_leaves_with_the_name() {
        let mods = Mods::default();
        let pane = |tree: Value| TerminalPane { id: "hangar-btw".into(), title: String::new(), placement: "inline".into(), columns: None, tree, data: None };
        mods.loose_ui("s", Some("velha"), Value::Null, vec![pane(json!({"type": "Box"}))]);
        mods.loose_toast("s", Some("velha"), "m", "aviso da velha", 60_000);
        assert_eq!(mods.replay("s").len(), 2);
        mods.loose_toast("s", Some("nova"), "m", "aviso da nova", 60_000);
        let frames = mods.replay("s");
        assert!(frames.iter().all(|(event, _)| *event != "plugin_ui"), "a faixa da velha não passa à nova: {frames:?}");
        assert_eq!(frames.iter().filter(|(event, data)| *event == "plugin_toast" && data.contains("da nova")).count(), 1);
        assert!(!frames.iter().any(|(_, data)| data.contains("da velha")), "aviso de outro processo: {frames:?}");
        mods.release_loose("s");
        assert!(mods.replay("s").is_empty());
        assert!(!mods.band_present("s"), "sem a entrada, o plugin da sessão nova reenvia a faixa");
        // O estado do `/btw` de um `claude -p` que o Rust não atende chega sem árvore: não vira painel solto.
        mods.loose_ui("s", None, Value::Null, vec![pane(Value::Null)]);
        let ui = mods.replay("s").into_iter().find(|(event, _)| *event == "plugin_ui").unwrap().1;
        assert_eq!(serde_json::from_str::<Value>(&ui).unwrap(), json!({"above": null, "panes": []}));
    }

    #[test]
    fn external_source_respects_native_precedence_and_clears_on_eof() {
        let mods = Mods::default();
        // Sessão sem mod nativo (ex.: Antigravity/Codex): External assume e publica context_cards + replay.
        mods.external_ui("agy-1", "demo", ExternalUi {
            policy: UiPolicy::FallbackWhenNoNative,
            above: None,
            context_card: Some(json!({"title": "Tarefa 1"})),
            panes: vec![TerminalPane {
                id: "demo-main".into(),
                title: "Principal".into(),
                placement: "inline".into(),
                columns: None,
                tree: json!({"type": "Box", "part": {"plugin": "demo"}}),
                data: None,
            }],
            shown_id: Some("demo-main".into()),
            caps: vec!["ui.context_card.v1".into()],
        });
        let replay = mods.replay("agy-1");
        let ui: Value = serde_json::from_str(&replay[0].1).unwrap();
        assert_eq!(ui["source"], "external");
        assert_eq!(ui["context_cards"][0]["plugin"], "demo");
        assert_eq!(ui["panes"].as_array().unwrap().len(), 1);

        // Sessão Claude com mod nativo "demo" no formato real do engine (`press.plugin`): External("demo") em FallbackWhenNoNative não duplica!
        mods.attach("claude-1", 10, Arc::new(Quiet));
        mods.publish_ui("claude-1", 10, json!({
            "above": {
                "type": "Box",
                "children": [
                    {"type": "Button", "props": {"key": "open"}, "press": {"plugin": "demo", "handle": 1}}
                ]
            },
            "panes": [],
            "shown_id": null,
            "columns": 80,
            "source": "surface"
        }));
        assert_eq!(mods.native_plugins("claude-1"), vec!["demo"]);
        mods.external_ui("claude-1", "demo", ExternalUi {
            policy: UiPolicy::FallbackWhenNoNative,
            above: Some(json!({"type": "Box", "press": {"plugin": "demo", "handle": 1}})),
            context_card: Some(json!({"title": "Duplicado"})),
            panes: vec![],
            shown_id: None,
            caps: vec![],
        });
        let claude_ui: Value = serde_json::from_str(&mods.replay("claude-1")[0].1).unwrap();
        assert!(claude_ui.get("context_cards").is_none(), "não duplica quando o mesmo plugin_id já tem mod nativo");

        // Outro plugin_id ("outro") na mesma sessão Claude continua sendo composto normalmente.
        mods.external_ui("claude-1", "outro", ExternalUi {
            policy: UiPolicy::FallbackWhenNoNative,
            above: None,
            context_card: Some(json!({"title": "Outro plugin"})),
            panes: vec![],
            shown_id: None,
            caps: vec![],
        });
        let claude_ui2: Value = serde_json::from_str(&mods.replay("claude-1")[0].1).unwrap();
        assert_eq!(claude_ui2["context_cards"][0]["plugin"], "outro");

        // EOF do plugin "demo": limpa de todas as sessões imediatamente.
        mods.external_clear_plugin("demo");
        assert!(mods.replay("agy-1").is_empty(), "sem nativo e após clear_plugin, replay fica vazio");
    }

    #[test]
    fn prefer_external_replaces_native_plugin_and_replay_for_isolates_non_claude() {
        let mods = Mods::default();
        mods.attach("claude-2", 1, Arc::new(Quiet));
        mods.publish_ui("claude-2", 1, json!({
            "above": {
                "type": "Box",
                "children": [
                    {
                        "type": "Box",
                        "children": [
                            {"type": "Text", "text": "rotulo-nativo"},
                            {"type": "Button", "props": {"key": "b1"}, "press": {"plugin": "demo", "handle": 1}}
                        ]
                    },
                    {
                        "type": "Box",
                        "group": {"plugin": "keep", "id": "g1"},
                        "children": [{"type": "Text", "text": "outro"}]
                    }
                ]
            },
            "panes": [
                {"id": "demo-pane", "title": "Nativo", "placement": "inline", "tree": {"type": "Button", "press": {"plugin": "demo", "handle": 2}}},
                {"id": "keep-pane", "title": "Keep", "placement": "inline", "tree": {"type": "Box", "group": {"plugin": "keep", "id": "g2"}}}
            ],
            "shown_id": "demo-pane",
            "columns": 80,
            "source": "surface"
        }));
        mods.external_ui("claude-2", "demo", ExternalUi {
            policy: UiPolicy::PreferExternal,
            above: Some(json!({"type": "Text", "text": "externo"})),
            context_card: Some(json!({"title": "Externo"})),
            panes: vec![TerminalPane {
                id: "demo-ext".into(),
                title: "Externo".into(),
                placement: "inline".into(),
                columns: None,
                tree: json!({"type": "Box"}),
                data: None,
            }],
            shown_id: Some("demo-ext".into()),
            caps: vec!["ui.context_card.v1".into()],
        });
        let composed: Value = serde_json::from_str(&mods.replay("claude-2")[0].1).unwrap();
        let panes = composed["panes"].as_array().unwrap();
        let pane_ids: Vec<&str> = panes.iter().filter_map(|p| p["id"].as_str()).collect();
        assert_eq!(pane_ids, vec!["keep-pane", "demo-ext"]);
        assert_eq!(panes[1]["external"], json!(true));
        assert_eq!(composed["shown_id"], "demo-ext");
        assert!(composed["above"].to_string().contains("externo"));
        assert!(!composed["above"].to_string().contains("rotulo-nativo"));
        assert!(composed["above"].to_string().contains("outro"));

        // `replay_for(name, false)` (ex.: Antigravity/Codex) nunca vaza a camada nativa.
        let ext_only = mods.replay_for("claude-2", false);
        assert_eq!(ext_only.len(), 1);
        let ext_ui: Value = serde_json::from_str(&ext_only[0].1).unwrap();
        assert_eq!(ext_ui["source"], "external");
        assert!(!ext_ui.to_string().contains("keep-pane"));

        // Substituir o processo nativo preserva a camada externa em `composed_ui`.
        mods.attach_process("claude-2", "novo-processo", 2, Arc::new(Quiet));
        let after_replace: Value = serde_json::from_str(&mods.replay("claude-2")[0].1).unwrap();
        assert_eq!(after_replace["context_cards"][0]["plugin"], "demo");
    }

    #[test]
    fn prefer_external_keeps_the_native_pane_in_front_and_closed_session_forgets_external_ui() {
        let mods = Mods::default();
        mods.attach("claude-3", 1, Arc::new(Quiet));
        mods.publish_ui("claude-3", 1, json!({
            "above": null,
            "panes": [{"id": "keep-pane", "title": "Keep", "placement": "inline", "tree": {"type": "Box", "group": {"plugin": "keep", "id": "g"}}}],
            "shown_id": "keep-pane",
            "columns": 80,
            "source": "surface"
        }));
        let ext = |title: &str| ExternalUi {
            policy: UiPolicy::PreferExternal,
            above: None,
            context_card: Some(json!({"title": title})),
            panes: vec![TerminalPane {
                id: "demo-ext".into(),
                title: "Externo".into(),
                placement: "inline".into(),
                columns: None,
                tree: json!({"type": "Box"}),
                data: None,
            }],
            shown_id: Some("demo-ext".into()),
            caps: vec![],
        };
        mods.external_ui("claude-3", "demo", ext("Externo"));
        let composed: Value = serde_json::from_str(&mods.replay("claude-3")[0].1).unwrap();
        assert_eq!(composed["shown_id"], "keep-pane", "o painel nativo escolhido segue na frente");

        mods.external_ui("agy-9", "demo", ext("Antiga"));
        mods.external_toast("agy-9", "demo", "falhou", 3000);
        mods.external_forget_session("agy-9");
        assert!(mods.replay_for("agy-9", false).is_empty(), "sessão nova com o mesmo nome nasce sem a UI da anterior");
    }
}
