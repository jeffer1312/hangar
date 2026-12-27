//! Seletor de pasta da máquina onde a sessão vai nascer: raízes, busca numa raiz ou em todas, navegação por migalhas,
//! cópias (worktrees) sob o repositório, recentes, caminho digitado e "Pasta do computador". A nova sessão, o aceite de
//! par e as pastas de projetos do Sonho usam o mesmo; quem o mostra decide o que fazer com a pasta pelos eventos.
use super::*;
use super::chrome::Skeleton;
use super::create::{alert, choice, line_button, muted, recents, soft_choice};
use gpui_kit::component::popover::Popover;
use super::device::Remote;
use super::settings::Disclosure;
use super::sidebar::wrap_step;
use serde::Deserialize;
use std::{future::Future, pin::Pin, rc::Rc};

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Root { pub(super) name: String, pub(super) path: String }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) path: String,
    #[serde(default)] is_git: bool,
    #[serde(default)] has_claude_md: bool,
    mtime: Option<f64>,
}

/// Uma pasta lida: as subpastas, ou o motivo de não haver lista (código do backend já em texto).
pub(super) struct Scan { pub(super) entries: Vec<Entry>, pub(super) error: Option<String> }

struct RootScan { root: Root, scan: Remote<Scan> }
/// Linha da lista de pastas. No menu compacto, as cópias de um repositório aberto vêm logo abaixo dele: `parent` é a
/// posição da linha do repositório.
enum FolderIndex { Current(usize), Root(usize, usize), Copy { parent: usize, path: String }, Merged { parent: usize, count: usize } }

#[derive(Debug, PartialEq, Eq)]
pub(super) enum EnterAction { Pick, Submit, Nothing }

/// O que o Enter faz no diálogo. `edited`: só na busca, se o texto mudou desde a escolha da pasta (`None` no Nome). A tela
/// sem sessão e a transferência têm o próprio botão de seguir, e ali o Enter só escolhe a pasta.
pub(super) fn enter_action(locked: bool, picked: bool, edited: Option<bool>) -> EnterAction {
    match edited {
        Some(edited) if locked || !picked || edited => EnterAction::Pick,
        None if locked || !picked => EnterAction::Nothing,
        _ => EnterAction::Submit,
    }
}

/// A busca saiu da pasta escolhida: outro texto, outra pasta listada (entrou numa subpasta) ou o realce noutra linha, pelas
/// setas ou pelo ponteiro. Aí o Enter escolhe a realçada em vez de seguir adiante.
fn search_moved(query: &str, picked_query: &str, dir: &str, picked_dir: &str, active: Option<&str>, picked: Option<&str>) -> bool {
    query != picked_query || dir != picked_dir || active.is_some_and(|active| Some(active) != picked)
}

fn next_root(current: usize, count: usize, reverse: bool) -> Option<usize> {
    if count == 0 { return None; }
    Some(if reverse { (current + count - 1) % count } else { (current + 1) % count })
}

// A pasta pode ser de um servidor Windows: `\` também separa.
fn basename(path: &str) -> &str { crate::composer::basename(path) }

/// O caminho para comparar, sem a barra do fim. Caminho de Windows (letra do disco ou `\\servidor`) passa a barras de
/// Unix e a minúsculas, que lá não distinguem; no Unix a `\` é letra do nome e fica.
pub(super) fn folder_key(path: &str) -> String {
    let b = path.as_bytes();
    let windows = (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || path.starts_with("\\\\");
    if windows { path.replace('\\', "/").trim_end_matches('/').to_lowercase() } else { path.trim_end_matches('/').to_owned() }
}

/// A pasta de `roots` que contém `path` (a mais funda), por `folder_key`.
pub(super) fn root_of<'a>(path: &str, roots: impl IntoIterator<Item = &'a String>) -> Option<&'a String> {
    let path = folder_key(path);
    roots.into_iter().filter(|root| { let root = folder_key(root); path == root || path.starts_with(&format!("{root}/")) })
        .max_by_key(|root| root.len())
}

/// Caminho relativo ao pai da raiz: "pessoal/hangar".
fn rel_path(root: &str, path: &str) -> String {
    let parent = root.rsplit_once('/').map(|(p, _)| p).unwrap_or_default();
    if !parent.is_empty() { path.strip_prefix(&format!("{parent}/")).unwrap_or(path).to_owned() } else { path.to_owned() }
}

/// Migalhas da raiz até a pasta atual: rótulo e caminho de cada nível.
pub(super) fn crumbs(root: &Root, path: &str) -> Vec<(String, String)> {
    // Raiz de servidor Windows separa por `\`; num servidor POSIX a `\` é parte do nome.
    let sep = if root.path.contains('\\') && !root.path.contains('/') { '\\' } else { '/' };
    let mut out = vec![(root.name.clone(), root.path.clone())];
    let mut acc = root.path.trim_end_matches(sep).to_owned();
    for part in path.strip_prefix(&root.path).unwrap_or_default().split(sep).filter(|s| !s.is_empty()) {
        acc = format!("{acc}{sep}{part}");
        out.push((part.to_owned(), acc.clone()));
    }
    out
}

fn shown(query: &str, root: &str, entry: &Entry) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || entry.name.to_lowercase().contains(&q) || rel_path(root, &entry.path).to_lowercase().contains(&q)
}

/// A leitura de uma pasta: a recusa de fronteira do backend vira o motivo dela, como o `scanDir` do web.
pub(super) fn scan_of(result: Result<Value, Failure>) -> Result<Scan, String> {
    let code = match result {
        Ok(value) => {
            let entries = serde_json::from_value(value.get("entries").cloned().unwrap_or_default()).map_err(|_| tr("invalid_response"))?;
            return Ok(Scan { entries, error: value.get("error").and_then(Value::as_str).map(scan_error) });
        }
        Err(error) => match error.status {
            Some(400) => "invalid_path", Some(403) => "root_not_allowed", Some(404) => "not_found",
            Some(401) => return Err(tr("auth_error")),
            None => return Err(Hangar::fetch_failure(&error)),
            Some(_) => "unknown",
        },
    };
    Ok(Scan { entries: Vec::new(), error: Some(scan_error(code)) })
}

fn scan_error(code: &str) -> String {
    tr(match code {
        "permission_denied" => "create_scan_permission", "unreadable" => "create_scan_unreadable", "root_not_allowed" => "create_scan_root",
        "invalid_path" => "create_scan_invalid", "not_found" => "create_scan_missing", _ => "create_scan_failed",
    })
}

/// Data da pasta como o `relativeTime` do web: "há N min", "há N h", e a data a partir de um dia.
fn folder_time(mtime: f64) -> String {
    let now = chrono::Local::now().timestamp() as f64;
    if now - mtime < 86_400. { return super::side::ago(now - mtime); }
    chrono::DateTime::from_timestamp(mtime as i64, 0).map(|t| t.with_timezone(&chrono::Local)
        .format(if crate::i18n::english() { "%m/%d/%Y" } else { "%d/%m/%Y" }).to_string()).unwrap_or_default()
}

/// Nome que o servidor aceita (`/api/fs/mkdir`): não vazio, sem ponto no começo e sem separador.
fn folder_name_ok(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '\0']))
}

/// A recusa do `mkdir` em frase: o servidor responde só o status.
fn mkdir_failure(failure: &Failure) -> String {
    match failure.status {
        Some(409) => tr("create_new_folder_exists"),
        Some(400) => tr("create_new_folder_invalid"),
        Some(403) => tr("create_new_folder_denied"),
        _ => tr("create_new_folder_failed").replace("{erro}", &Hangar::fetch_failure(failure)),
    }
}

/// A recusa do "+" em frase; 405 é o servidor de antes da rota.
pub(super) fn add_root_failure(failure: &Failure) -> String {
    match failure.status {
        Some(409) => tr("create_add_root_exists"),
        Some(404) => tr("create_add_root_missing"),
        Some(400) => tr("create_add_root_comma"),
        Some(405) => tr("create_add_root_old_server"),
        _ => tr("create_add_root_failed").replace("{erro}", &Hangar::fetch_failure(failure)),
    }
}

/// A pasta foi escolhida dentro de `root` e nenhuma raiz da lista a contém mais. Fora de `root` (pasta do computador,
/// "Sem projeto") ela não depende da lista.
fn pick_lost(list: &[Root], picked: &str, root: &str) -> bool {
    super::worktrees::inside(picked, root) && recents::root_containing(list, picked).is_none()
}

/// O seletor de pasta do sistema; `done` recebe a pasta (nenhuma, se cancelou) ou a falha em frase.
pub(super) fn system_folder<T: 'static>(window: &mut Window, cx: &mut Context<T>,
    done: impl FnOnce(&mut T, Result<Option<String>, String>, &mut Window, &mut Context<T>) + 'static) {
    let prompt = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
    cx.spawn_in(window, async move |this, cx| {
        let chosen = match prompt.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.first().map(|p| p.to_string_lossy().into_owned()))),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err(tr("picker_failed")),
        };
        let _ = this.update_in(cx, |this, window, cx| { done(this, chosen, window, cx); cx.notify(); });
    }).detach();
}

/// Acrescenta a raiz no servidor: o caminho com que ele passa a listá-la, ou a recusa em frase.
pub(super) async fn add_root_text(api: &Api, path: &str) -> Result<String, String> {
    send_root(api, path).await.map_err(|failure| add_root_failure(&failure))?.ok_or_else(|| tr("invalid_response"))
}

/// Grava a raiz no servidor; devolve o caminho com que ele passa a listá-la.
pub(super) async fn send_root(api: &Api, path: &str) -> Result<Option<String>, Failure> {
    let root = api.server_send(reqwest::Method::POST, &["fs", "roots"], Some(serde_json::json!({ "path": path })), 20).await?;
    Ok(root["path"].as_str().map(str::to_owned))
}

/// A trilha das raízes: no diálogo, abas numa pílula afundada; no menu compacto, botões soltos.
/// A trilha quebra em mais linhas quando as abas não cabem: raio fixo, que numa linha só dá a pílula.
pub(crate) fn roots_track(compact: bool) -> Div {
    div().flex().flex_wrap().items_center()
        .map(|el| if compact { el.gap(px(8.)) } else { el.self_start().gap(px(2.)).p(px(3.)).rounded(px(18.)).bg(theme::inset()) })
}

/// Uma aba de raiz; a animação da novidade usa a mesma.
pub(crate) fn root_tab(id: impl Into<ElementId>, name: String, on: bool, compact: bool, cx: &App) -> Button {
    if compact { choice(id, on, cx) } else { soft_choice(id, on, theme::muted(), cx).px(px(14.)) }
        .small().rounded_full().label(name.clone()).accessibility_label(name)
}

/// O "+" no fim das abas, que abre o popover da raiz nova.
pub(crate) fn add_root_trigger(id: impl Into<ElementId>) -> Button {
    Button::new(id).ghost().small().rounded_full().icon(IconName::Plus).tooltip(tr("create_add_root")).accessibility_label(tr("create_add_root"))
}

/// "Nova pasta" no rodapé do seletor.
pub(crate) fn new_folder_button(id: impl Into<ElementId>, cx: &App) -> Button {
    line_button(id, cx).small().icon(IconName::Plus).label(tr("create_new_folder"))
}

/// A linha do nome da pasta nova: campo, Criar e Cancelar, e onde ela vai nascer.
pub(crate) fn new_folder_row(id: impl Into<ElementId>, field: AnyElement, create: Button, cancel: Button, place: &str) -> Stateful<Div> {
    div().id(id).flex_shrink_0().flex().flex_col().gap(px(6.))
        .child(div().flex().items_center().gap(px(8.)).p(px(6.)).rounded(px(10.)).border_1().border_color(theme::accent()).bg(theme::accent_dim())
            .child(chrome::small_icon(IconName::Plus, 14., theme::accent_text()))
            .child(div().flex_1().min_w_0().child(field))
            .child(create).child(cancel))
        .child(div().px(px(6.)).text_size(px(12.)).font_family(theme::MONO).text_color(theme::muted())
            .child(tr("create_new_folder_where").replace("{pasta}", &format!("{place}/"))))
}

/// O botão da linha de pasta, sem o miolo. `soft`: o do diálogo.
pub(crate) fn folder_button(id: impl Into<ElementId>, on: bool, soft: bool, cx: &App) -> Button {
    if soft { soft_choice(id, on, theme::text(), cx).py(px(8.)).rounded(px(10.)) } else { choice(id, on, cx).py(px(6.)).rounded(px(8.)) }
}

/// O que a linha de pasta mostra.
pub(crate) struct FolderLine { pub name: String, pub path: String, pub git: bool, pub claude_md: bool, pub time: Option<String> }

/// O miolo da linha de pasta: ícone, nome, caminho, etiquetas e quando mudou. `soft`: o do diálogo, sem borda.
pub(crate) fn folder_content(line: FolderLine, on: bool, soft: bool) -> Div {
    let badge = |text: &str| div().px(px(6.)).rounded(px(if soft { 5. } else { 4. })).text_size(px(10.5)).font_family(theme::MONO)
        .map(|el| if soft { el.py(px(1.)).bg(theme::hover()).text_color(theme::faint()) } else { el.border_1().border_color(theme::border()).text_color(theme::muted()) })
        .child(text.to_owned());
    div().w_full().min_w_0().flex().items_center().gap(px(12.))
        .when(soft, |el| el.child(div().size(px(32.)).flex_shrink_0().rounded(px(8.)).bg(if on { theme::accent_dim() } else { theme::hover() })
            .flex().items_center().justify_center()
            .child(chrome::small_icon(if on { IconName::FolderOpen } else { IconName::Folder }, 16., if on { theme::accent() } else { theme::muted() }))))
        .when(!soft, |el| el.child(chrome::small_icon(if on { IconName::FolderOpen } else { IconName::Folder }, 16., theme::accent())))
        .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(2.))
            .child(div().w_full().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(line.name))
            .child(div().w_full().flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).text_size(px(11.)).text_color(theme::muted()).child(line.path))
                .when(line.git, |el| el.child(badge("git")))
                .when(line.claude_md, |el| el.child(badge("CLAUDE.md")))
                .when_some(line.time, |el, t| el.child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::faint()).child(t)))))
}

/// Formulário de uma linha que abre dentro do seletor ("Nova pasta", raiz nova): aberto, o texto, o pedido em voo e a
/// recusa.
struct InlineForm { open: bool, input: Entity<InputState>, busy: bool, error: Option<String> }

impl InlineForm {
    fn new(placeholder: String, window: &mut Window, cx: &mut App) -> Self {
        Self { open: false, input: cx.new(|cx| InputState::new(window, cx).placeholder(placeholder)), busy: false, error: None }
    }

    /// Abre limpo, com o foco no campo.
    fn show(&mut self, window: &mut Window, cx: &mut App) {
        (self.open, self.error) = (true, None);
        self.input.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
    }

    fn close(&mut self) { (self.open, self.error) = (false, None); }

    fn value(&self, cx: &App) -> String { self.input.read(cx).value().trim().to_owned() }

    /// Digitar limpa a recusa; Enter envia.
    fn events(&self, form: fn(&mut FolderPicker) -> &mut InlineForm, submit: fn(&mut FolderPicker, &mut Context<FolderPicker>),
        cx: &mut Context<FolderPicker>) -> Subscription {
        cx.subscribe(&self.input, move |this: &mut FolderPicker, _, event: &InputEvent, cx| match event {
            InputEvent::Change => { form(this).error = None; cx.notify() }
            InputEvent::PressEnter { .. } => submit(this, cx),
            _ => {}
        })
    }
}

/// A resposta de uma leitura do seletor, entregue pelo canal de quem o mostra (`FolderPicker::receive`).
pub(super) enum PickerReply {
    /// Raízes e a última raiz escolhida neste aparelho.
    Roots(u64, Result<Vec<Root>, String>, Option<String>),
    /// A pasta já convertida na tarefa do tokio: a lista grande não é lida na thread da janela.
    Scan(u64, Result<Scan, String>),
    RootScan(u64, String, u64, Result<Scan, String>),
    Repos(u64, Result<Vec<super::worktrees::WorktreeRepo>, String>),
    /// A pasta criada por "Nova pasta", ou a frase da recusa; o número é a máquina do pedido (`api_epoch`).
    FolderMade(u64, Result<String, String>),
    /// A raiz acrescentada ao `scan_roots`, no caminho que o servidor lista, ou a frase da recusa.
    RootAdded(u64, Result<String, String>),
}

/// Roda a leitura fora da janela e devolve a resposta pelo canal de quem mostra o seletor.
pub(super) type PickerSend = Rc<dyn Fn(Pin<Box<dyn Future<Output = PickerReply> + Send>>)>;

pub(super) enum FolderPickerEvent {
    /// A pessoa escolheu a pasta: linha, "Usar esta pasta", recente, caminho digitado ou pasta do computador.
    Picked(String),
    /// No menu compacto a raiz aberta já vale como pasta, sem fechar o menu.
    RootPicked(String),
    /// A raiz da pasta escolhida saiu da lista do servidor: a escolha caiu.
    PickLost,
    /// As raízes chegaram; `matched`: a pasta já escolhida está numa delas; `first`: antes não havia raiz aberta.
    RootsLoaded { matched: bool, first: bool },
    /// Enter na busca com a escolha intacta: quem mostra o seletor segue adiante.
    Submit,
    /// "Gerenciar pastas", no fim do menu compacto.
    Manage,
}

pub(super) struct FolderPicker {
    api: Api,
    runtime: Arc<Runtime>,
    send: PickerSend,
    /// Menu enxuto (tela sem sessão, aceite de par): a raiz aberta já é a pasta, e as cópias do repositório vêm sob ele.
    compact: bool,
    /// O que está sendo criado com a pasta (sessão, resposta do par) trava a lista: a pasta não muda no meio.
    locked: bool,
    /// O Enter na busca, com a escolha intacta, segue adiante; fora do diálogo cheio ele só escolhe.
    pub(super) submit_on_enter: bool,
    /// O botão do seletor do sistema: ele lista as pastas deste computador.
    pub(super) computer: bool,
    /// No menu compacto da tela sem sessão a raiz aberta já vira a pasta; onde a pasta é opcional, não.
    pub(super) pick_root: bool,
    /// A raiz escolhida vira a lembrada neste aparelho; no aceite de par não, para não mudar a próxima nova sessão.
    pub(super) remember_roots: bool,
    /// "Usar esta pasta" também na raiz: nas pastas de projetos do Sonho a raiz costuma ser a própria escolha.
    pub(super) use_root: bool,
    /// "Adicionar pasta…" e "Gerenciar pastas" no fim do menu compacto.
    pub(super) add_row: bool,
    pub(super) manage_row: bool,
    /// O Enter atual é repetição de tecla segurada: só a primeira pressão escolhe ou segue.
    pub(super) enter_repeat: bool,
    /// Pastas das sessões da máquina, da mais recente, vindas da lista que a janela já recebe.
    pub(super) recent: Vec<recents::RecentCwd>,
    roots: Remote<Vec<Root>>,
    root: Option<Root>,
    /// A pasta listada.
    dir: String,
    scan: Remote<Scan>,
    /// Pastas da leitura que casam com a busca, na ordem da lista: refeito quando a busca ou a leitura mudam, não a cada quadro.
    folders: Vec<FolderIndex>,
    /// A pasta realçada pelas setas, guardada pelo caminho: a lista refeita (leitura que chega, busca) não a troca de linha.
    folder_active: Option<String>,
    folder_scroll: UniformListScrollHandle,
    root_scans: Vec<RootScan>,
    search_all: bool,
    search_error: Option<String>,
    query: Entity<InputState>,
    picked: Option<String>,
    /// A raiz em que a pasta foi escolhida: as operações de git vão por ela, não pela raiz aberta depois.
    picked_root: Option<String>,
    /// A última falha das raízes que foi ao log.
    roots_failure_logged: Option<String>,
    /// O texto da busca quando a pasta foi escolhida: o Enter com a busca igual segue, com outra escolhe a pasta.
    picked_query: String,
    /// A pasta listada quando a pasta foi escolhida: entrar numa subpasta troca a lista sem mudar a busca.
    picked_dir: String,
    choosing: bool,
    choose_error: Option<String>,
    manual_open: bool,
    manual: Entity<InputState>,
    /// Repositórios com worktrees da máquina: as cópias no menu compacto e as recentes dobradas no repositório.
    repos: Remote<Vec<super::worktrees::WorktreeRepo>>,
    /// Repositórios com as cópias abertas, e com as já mescladas à mostra.
    copies_open: HashSet<String>,
    merged_open: HashSet<String>,
    /// "Nova pasta": a linha do nome no topo da lista.
    new_folder: InlineForm,
    /// "+" das raízes: o popover com o caminho.
    new_root: InlineForm,
    /// A raiz recém-acrescentada, no caminho real que o servidor devolveu: abre quando a lista relida a trouxer.
    pending_root: Option<String>,
    /// Sobe a cada troca de máquina: resposta de "Nova pasta" ou do "+" pedida na anterior é descartada.
    api_epoch: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FolderPickerEvent> for FolderPicker {}

impl FolderPicker {
    pub(super) fn new(api: Api, runtime: Arc<Runtime>, send: PickerSend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_search")));
        let manual = cx.new(|cx| InputState::new(window, cx).placeholder(tr("create_path_placeholder")));
        let new_folder = InlineForm::new(tr("create_new_folder_name"), window, cx);
        let new_root = InlineForm::new(tr("create_path_placeholder"), window, cx);
        let subscriptions = vec![
            cx.subscribe_in(&query, window, |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => { this.refilter(cx); cx.notify() }
                InputEvent::PressEnter { .. } => this.enter_in_search(cx),
                _ => {}
            }),
            cx.subscribe(&manual, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.use_typed(cx),
                _ => {}
            }),
            new_folder.events(|this| &mut this.new_folder, Self::make_folder, cx),
            new_root.events(|this| &mut this.new_root, Self::add_root, cx),
        ];
        let (search_all, search_error) = match appearance::search_all_folders() {
            Ok(value) => (value, None),
            Err(error) => (true, Some(format!("{} {error}", tr("create_search_preference_failed")))),
        };
        Self {
            api, runtime, send, compact: false, locked: false, submit_on_enter: true, computer: true, pick_root: true, remember_roots: true, use_root: false, add_row: false, manage_row: false, enter_repeat: false, recent: Vec::new(),
            roots: Remote::default(), root: None, dir: String::new(), scan: Remote::default(), folders: Vec::new(), folder_active: None,
            folder_scroll: UniformListScrollHandle::new(), root_scans: Vec::new(), search_all, search_error, query, picked: None, picked_root: None, roots_failure_logged: None,
            picked_query: String::new(), picked_dir: String::new(), choosing: false, choose_error: None, manual_open: false, manual,
            repos: Remote::default(), copies_open: HashSet::new(), merged_open: HashSet::new(),
            new_folder, new_root, pending_root: None, api_epoch: 0, _subscriptions: subscriptions,
        }
    }

    /// O menu compacto (tela sem sessão) troca o comportamento da raiz e mostra as cópias.
    pub(super) fn set_compact(&mut self, compact: bool) { (self.compact, self.submit_on_enter) = (compact, !compact); }

    /// Outra máquina: o que era da anterior sai, e `load` lê o desta.
    pub(super) fn set_api(&mut self, api: Api, cx: &mut Context<Self>) {
        self.api = api;
        self.api_epoch += 1;
        (self.root, self.picked, self.picked_root, self.folder_active) = (None, None, None, None);
        self.new_folder.close();
        self.new_root.close();
        (self.new_folder.busy, self.new_root.busy) = (false, false);
        self.pending_root = None;
        self.dir.clear();
        self.folders.clear();
        self.repos.reset();
        (self.copies_open, self.merged_open) = (HashSet::new(), HashSet::new());
        self.roots.reset();
        self.root_scans.clear();
        self.scan.reset();
        cx.notify();
    }

    /// Só no menu compacto: o diálogo cheio não convive com a página que tira pastas.
    fn pick_lost(&self) -> bool {
        self.compact && matches!((self.roots.ok(), &self.picked, &self.picked_root), (Some(list), Some(picked), Some(root)) if pick_lost(list, picked, root))
    }

    /// A trava da criação. Solta, a pasta que saiu da lista no meio dela deixa de ser a escolhida.
    pub(super) fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.locked == locked { return; }
        self.locked = locked;
        if !locked && self.pick_lost() { self.load_roots(cx); }
        cx.notify();
    }

    /// Uma raiz que acabou de entrar por outra tela: a lista relida abre nela.
    pub(super) fn open_added(&mut self, path: String, cx: &mut Context<Self>) {
        self.pending_root = Some(path);
        self.load_roots(cx);
    }

    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        self.load_roots(cx);
        if self.compact { self.load_repos(); }
    }

    pub(super) fn load_roots(&mut self, cx: &mut Context<Self>) {
        let seq = self.roots.start();
        let api = self.api.clone();
        (self.send)(Box::pin(async move {
            let last = tokio::task::spawn_blocking(crate::appearance::last_root).await.ok().flatten();
            let roots = api.server_read(&["fs", "roots"], &[], 15).await.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|v| serde_json::from_value::<Vec<Root>>(v).map_err(|_| tr("invalid_response")));
            PickerReply::Roots(seq, roots, last)
        }));
        cx.notify();
    }

    fn roots_arrived(&mut self, seq: u64, roots: Result<Vec<Root>, String>, last: Option<String>, cx: &mut Context<Self>) {
        if !self.roots.finish(seq, roots) { return; }
        // A leitura se repete sozinha: só a falha que muda vai ao log.
        let failure = self.roots.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
        if failure.is_some() && failure != self.roots_failure_logged {
            eprintln!("[pastas] raízes de {} não lidas: {}", self.api.identity(), failure.as_deref().unwrap_or_default());
        }
        self.roots_failure_logged = failure;
        // A tela sem sessão fica aberta por horas: uma falha passageira (backend subindo) não pode ficar presa nela.
        if self.roots.ok().is_none() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| if this.roots.seq == seq { this.load_roots(cx) });
            }).detach();
        }
        let list = self.roots.ok().cloned().unwrap_or_default();
        self.root_scans = list.iter().cloned().map(|root| RootScan { root, scan: Remote::default() }).collect();
        // As raízes podem chegar depois de uma pasta já escolhida (bastão, clique, "Sem projeto"): a escolha fica.
        let matched = self.picked.as_deref().and_then(|p| recents::root_containing(&list, p)).cloned();
        let (found, first) = (matched.is_some(), self.root.is_none());
        if let Some(matched) = &matched {
            // A escolha feita antes da primeira lista ainda não tem raiz.
            if self.picked_root.as_ref().is_none_or(|root| !list.iter().any(|r| r.path == *root)) { self.picked_root = Some(matched.path.clone()); }
        } else if !self.locked && self.pick_lost() {
            self.clear_pick(cx);
            cx.emit(FolderPickerEvent::PickLost);
        }
        // Tirada a última, a que estava aberta não continua servindo de raiz.
        if self.roots.ok().is_some_and(Vec::is_empty) && !self.locked {
            self.root = None;
            self.dir.clear();
            self.scan.reset();
        }
        // Releitura que falhou guarda a raiz pendente para a próxima tentativa.
        let added = self.pending_root.as_ref().and_then(|path| list.iter().find(|r| &r.path == path)).cloned();
        if self.roots.ok().is_some() { self.pending_root = None; }
        let preferred = added.clone().or(matched)
            .or_else(|| list.iter().find(|r| Some(&r.path) == last.as_ref()).cloned())
            .or_else(|| list.first().cloned());
        // Abrir a primeira lista não é escolha: não grava a raiz lembrada e, com o aceite em voo, não vira a pasta.
        // A raiz que a pessoa acabou de acrescentar abre como escolhida por ela.
        if let Some(root) = preferred { self.open_root(root, (self.picked.is_none() || added.is_some()) && !self.locked, added.is_some(), cx); }
        cx.emit(FolderPickerEvent::RootsLoaded { matched: found, first });
        self.refilter(cx);
        cx.notify();
    }

    fn load_repos(&mut self) {
        let seq = self.repos.start();
        let api = self.api.clone();
        (self.send)(Box::pin(async move {
            PickerReply::Repos(seq, api.server_read(&["worktrees"], &[("sizes", "false")], 30).await.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|v| serde_json::from_value::<Vec<super::worktrees::WorktreeRepo>>(v["repos"].clone()).map_err(|_| tr("invalid_response"))))
        }));
    }

    pub(super) fn receive(&mut self, reply: PickerReply, cx: &mut Context<Self>) {
        match reply {
            PickerReply::Roots(seq, roots, last) => self.roots_arrived(seq, roots, last, cx),
            PickerReply::Scan(seq, scan) => if self.scan.finish(seq, scan) { self.refilter(cx); },
            PickerReply::RootScan(epoch, path, seq, result) => {
                if epoch != self.roots.seq { return; }
                if let Some(cached) = self.root_scans.iter_mut().find(|s| s.root.path == path)
                    && cached.scan.finish(seq, result)
                {
                    self.refilter(cx);
                }
            }
            PickerReply::FolderMade(epoch, _) | PickerReply::RootAdded(epoch, _) if epoch != self.api_epoch => {}
            PickerReply::FolderMade(_, made) => {
                self.new_folder.busy = false;
                match made {
                    Ok(path) => {
                        self.new_folder.close();
                        let dir = self.dir.clone();
                        self.scan_dir(dir, cx);
                        self.choose(path, cx);
                    }
                    Err(error) => self.new_folder.error = Some(error),
                }
            }
            PickerReply::RootAdded(_, added) => {
                self.new_root.busy = false;
                match added {
                    Ok(path) => {
                        self.new_root.close();
                        self.pending_root = Some(path);
                        self.load_roots(cx);
                    }
                    // Com o popover fechado, a recusa aparece no seletor, senão ninguém a veria.
                    Err(error) if !self.new_root.open => self.choose_error = Some(error),
                    Err(error) => self.new_root.error = Some(error),
                }
            }
            PickerReply::Repos(seq, repos) => {
                // Falha aqui só tira as cópias e a dobra das recentes: a escolha da pasta segue igual, e o motivo vai ao log.
                if let Err(erro) = &repos { eprintln!("[pastas] worktrees da máquina não lidas: {erro}"); }
                if self.repos.finish(seq, repos) { self.refilter(cx); }
            }
        }
        cx.notify();
    }

    pub(super) fn roots_failed(&self) -> bool { matches!(self.roots.value, Some(Err(_))) }

    /// A falha da leitura das raízes, já assentada.
    pub(super) fn roots_failure(&self) -> Option<&String> { self.roots.value.as_ref().filter(|_| !self.roots.loading)?.as_ref().err() }

    pub(super) fn roots_loaded(&self) -> bool { self.roots.ok().is_some() }

    pub(super) fn roots_empty(&self) -> bool { !self.roots.loading && self.roots.ok().is_some_and(Vec::is_empty) }

    /// Há raízes para escolher: a pílula da pasta só abre com elas.
    pub(super) fn roots_ready(&self) -> bool { !self.roots.loading && self.roots.ok().is_some_and(|roots| !roots.is_empty()) }

    /// A raiz navegada, que é a da pasta escolhida: as leituras de git e de branch vão por ela.
    pub(super) fn root_path(&self) -> Option<String> { self.root.as_ref().map(|r| r.path.clone()) }

    /// A raiz em que a pasta escolhida foi escolhida.
    pub(super) fn picked_root(&self) -> Option<String> { self.picked_root.clone() }

    /// A raiz autorizada mais específica que contém `path`.
    pub(super) fn root_for(&self, path: &str) -> Option<Root> {
        recents::root_containing(self.roots.ok()?, path).cloned()
    }

    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut App) { self.query.update(cx, |input, cx| input.focus(window, cx)); }

    pub(super) fn search_focus(&self, cx: &App) -> FocusHandle { self.query.read(cx).focus_handle(cx) }

    fn select_root(&mut self, root: Root, cx: &mut Context<Self>) {
        // A pasta do que está sendo criado não muda: a lista fica parada até a resposta.
        if self.locked { return; }
        self.open_root(root, true, true, cx);
    }

    /// `remember`: a raiz foi escolhida pela pessoa e vira a lembrada neste aparelho.
    fn open_root(&mut self, root: Root, pick: bool, remember: bool, cx: &mut Context<Self>) {
        let path = root.path.clone();
        self.root = Some(root);
        if self.compact && pick && self.pick_root {
            (self.picked, self.picked_root) = (Some(path.clone()), Some(path.clone()));
            cx.emit(FolderPickerEvent::RootPicked(path.clone()));
        }
        if remember && self.remember_roots {
            let remember = path.clone();
            self.runtime.spawn_blocking(move || crate::appearance::remember_root(&remember));
        }
        self.scan_dir(path, cx);
    }

    /// Abre a raiz da pasta pedida de fora, listando-a do começo; sem raiz que a contenha, `false`.
    pub(super) fn reveal(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.root_for(path) else { return false };
        self.root = Some(root.clone());
        self.scan_dir(root.path, cx);
        true
    }

    /// Ctrl+Tab no diálogo cheio: a próxima raiz, ou a anterior com Shift.
    pub(super) fn cycle_root(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let Some(roots) = self.roots.ok() else { return };
        let current = roots.iter().position(|root| self.root.as_ref().is_some_and(|r| r.path == root.path)).unwrap_or(0);
        if let Some(index) = next_root(current, roots.len(), reverse) {
            let root = roots[index].clone();
            self.select_root(root, cx);
        }
    }

    fn scan_dir(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.as_ref().map(|r| r.path.clone()) else { return };
        self.dir = path.clone();
        let seq = self.scan.start();
        let api = self.api.clone();
        (self.send)(Box::pin(async move {
            let query: Vec<(&str, &str)> = if path == root { vec![("root", root.as_str())] } else { vec![("root", root.as_str()), ("path", path.as_str())] };
            PickerReply::Scan(seq, scan_of(api.server_read(&["fs", "scan"], &query, 15).await))
        }));
        cx.notify();
    }

    /// A raiz inteira, lida para a busca em todas as raízes; `epoch` é a leitura das raízes que a pediu.
    fn scan_root(&mut self, epoch: u64, path: String, seq: u64) {
        let api = self.api.clone();
        (self.send)(Box::pin(async move {
            let result = scan_of(api.server_read(&["fs", "scan"], &[("root", path.as_str())], 15).await);
            PickerReply::RootScan(epoch, path, seq, result)
        }));
    }

    fn drill(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked { return; }
        self.query.update(cx, |input, cx| input.set_value("", window, cx));
        self.scan_dir(path, cx);
    }

    /// A pasta que a tela dona escolheu (recente, bastão, pasta pedida de fora, "Sem projeto"): a lista passa a mostrar a
    /// raiz dela e a realça.
    pub(super) fn select(&mut self, path: String, cx: &mut Context<Self>) {
        // Recentes, bastão ou seletor podem apontar para outra raiz: só troca quando a raiz atual não contém a pasta.
        if self.root.as_ref().is_none_or(|r| !super::worktrees::inside(&path, &r.path))
            && let Some(root) = self.root_for(&path)
        {
            self.open_root(root, false, true, cx);
        }
        self.picked_root = self.root_path();
        // A escolhida vira a realçada: um realce velho de antes da escolha não rouba o Enter seguinte.
        (self.picked_query, self.picked_dir) = (self.query.read(cx).value().to_string(), self.dir.clone());
        (self.folder_active, self.picked) = (Some(path.clone()), Some(path));
        cx.notify();
    }

    /// A pessoa escolheu a pasta aqui dentro: a lista a mostra e quem usa o seletor recebe o aviso.
    fn choose(&mut self, path: String, cx: &mut Context<Self>) {
        if self.locked { return; }
        self.select(path.clone(), cx);
        cx.emit(FolderPickerEvent::Picked(path));
    }

    /// A escolha desfeita por quem usa o seletor (outra máquina, sem pasta).
    pub(super) fn clear_pick(&mut self, cx: &mut Context<Self>) {
        (self.picked, self.picked_root, self.folder_active) = (None, None, None);
        cx.notify();
    }

    fn use_typed(&mut self, cx: &mut Context<Self>) {
        let path = self.manual.read(cx).value().trim().to_owned();
        if !path.is_empty() { self.choose(path, cx); }
    }

    /// "Nova pasta": abre a linha do nome no topo da lista, já com o foco nela.
    fn open_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked || self.root.is_none() { return; }
        // A pasta nova nasce na pasta listada: a busca filtrava outra coisa e esconderia a linha do nome.
        self.query.update(cx, |input, cx| input.set_value("", window, cx));
        self.new_folder.show(window, cx);
        cx.notify();
    }

    /// Cria a pasta dentro da pasta listada e a escolhe: a lista é relida e a nova vem realçada.
    fn make_folder(&mut self, cx: &mut Context<Self>) {
        if self.new_folder.busy || self.locked { return; }
        let Some(root) = self.root_path() else { return };
        let name = self.new_folder.value(cx);
        if name.is_empty() { return; }
        if !folder_name_ok(&name) { self.new_folder.error = Some(tr("create_new_folder_invalid")); cx.notify(); return; }
        (self.new_folder.busy, self.new_folder.error) = (true, None);
        let path = (self.dir != root).then(|| self.dir.clone());
        let (api, epoch) = (self.api.clone(), self.api_epoch);
        (self.send)(Box::pin(async move {
            let body = serde_json::json!({ "root": root, "path": path, "name": name });
            // Prazo largo: estourar depois de o servidor criar mostraria falha de uma pasta que existe.
            let made = api.server_send(reqwest::Method::POST, &["fs", "mkdir"], Some(body), 20).await
                .map_err(|failure| mkdir_failure(&failure))
                .and_then(|entry| entry["path"].as_str().map(str::to_owned).ok_or_else(|| tr("invalid_response")));
            PickerReply::FolderMade(epoch, made)
        }));
        cx.notify();
    }

    /// "+" das raízes: o servidor confere a pasta, a grava no `scan_roots` e devolve o caminho real, que vira uma aba.
    fn add_root(&mut self, cx: &mut Context<Self>) { self.add_root_path(self.new_root.value(cx), cx); }

    fn add_root_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.new_root.busy || self.locked || path.is_empty() { return; }
        (self.new_root.busy, self.new_root.error, self.choose_error) = (true, None, None);
        let (api, epoch) = (self.api.clone(), self.api_epoch);
        (self.send)(Box::pin(async move {
            PickerReply::RootAdded(epoch, add_root_text(&api, &path).await)
        }));
        cx.notify();
    }

    /// O popover da raiz: abrir limpa o que ficou da vez anterior.
    fn open_add_root(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open && !self.locked { self.new_root.show(window, cx); } else { self.new_root.close(); }
        cx.notify();
    }

    /// "Abrir pasta…" do popover da raiz: o seletor do sistema só preenche o caminho; quem acrescenta é "Adicionar".
    fn browse_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        system_folder(window, cx, |this: &mut Self, chosen, window, cx| match chosen {
            Ok(Some(path)) => this.new_root.input.update(cx, |input, cx| input.set_value(path, window, cx)),
            Ok(None) => {}
            Err(error) => this.new_root.error = Some(error),
        });
    }

    /// A pasta do seletor do sistema entra no servidor e já vira a da conversa.
    pub(super) fn add_from_system(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing || self.locked || self.new_root.busy { return; }
        (self.choosing, self.choose_error) = (true, None);
        system_folder(window, cx, |this: &mut Self, chosen, _, cx| {
            this.choosing = false;
            match chosen {
                Ok(Some(path)) => this.add_root_path(path, cx),
                Ok(None) => {}
                Err(error) => this.choose_error = Some(error),
            }
        });
        cx.notify();
    }

    /// "Adicionar pasta…" do menu: o seletor do sistema só enxerga este computador; em outra máquina abre o campo do caminho.
    fn add_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.api.is_loopback() { self.add_from_system(window, cx) } else { self.open_add_root(!self.new_root.open, window, cx) }
    }

    fn render_folder_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let row = |id: &'static str, icon: IconName, label: String| Button::new(id).ghost().w_full().h(px(34.)).px(px(10.)).disabled(self.locked)
            .accessibility_label(label.clone())
            .child(div().w_full().flex().items_center().gap(px(10.)).child(chrome::small_icon(icon, 15., theme::text())).child(div().text_sm().child(label)));
        self.add_row.then(|| div().flex_shrink_0().pt(px(6.)).border_t_1().border_color(theme::border()).flex().flex_col()
            .child(row("new-chat-add-folder", IconName::Plus, tr("project_folders_add_menu"))
                .on_click(cx.listener(|this, _, window, cx| this.add_from_menu(window, cx))))
            .when(self.new_root.open, |el| el.child(div().px(px(10.)).py(px(8.)).child(self.render_add_root(None, cx).w_full())))
            .when(self.manage_row, |el| el.child(row("new-chat-manage-folders", IconName::Settings, tr("project_folders_manage"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(FolderPickerEvent::Manage))))))
    }

    /// Por que a última pasta não entrou.
    pub(super) fn refused(&self) -> Option<String> { self.choose_error.clone() }

    /// "Pasta do computador": o seletor do sistema. A pasta é desta máquina; com o backend em outra, o erro vem na criação.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing || self.locked { return; }
        (self.choosing, self.choose_error) = (true, None);
        system_folder(window, cx, |this: &mut Self, chosen, _, cx| {
            this.choosing = false;
            match chosen {
                Ok(Some(path)) => this.choose(path, cx),
                Ok(None) => {}
                Err(error) => this.choose_error = Some(error),
            }
        });
        cx.notify();
    }

    /// Enter na busca: sem pasta escolhida, ou com a busca fora da escolha, escolhe a pasta; com a realçada sendo a
    /// escolhida, quem mostra o seletor segue adiante.
    fn enter_in_search(&mut self, cx: &mut Context<Self>) {
        if self.enter_repeat { return; }
        let moved = search_moved(&self.query.read(cx).value(), &self.picked_query, &self.dir, &self.picked_dir,
            self.folder_active.as_deref(), self.picked.as_deref());
        match enter_action(!self.submit_on_enter, self.picked.is_some(), Some(moved)) {
            EnterAction::Pick => self.pick_active_folder(cx),
            EnterAction::Submit => cx.emit(FolderPickerEvent::Submit),
            EnterAction::Nothing => {}
        }
    }

    /// As últimas pastas usadas nesta máquina, sem a escolhida.
    pub(super) fn recent_folders(&self, limit: usize) -> Vec<String> {
        let Some(roots) = self.roots.ok() else { return Vec::new() };
        let repos = self.repos.ok().map(Vec::as_slice).unwrap_or_default();
        recents::recent_projects(&self.recent, repos, Some(roots), self.picked.as_deref(), limit)
    }

    /// As recentes em chips baixos: um clique escolhe a pasta. `extra` entra na linha (a medida da tela sem sessão).
    pub(super) fn render_recents(&self, limit: usize, centered: bool, extra: Option<AnyElement>, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let recents = self.recent_folders(limit);
        if recents.is_empty() { return None; }
        let tiles = recents.into_iter().map(|path| {
            let name = basename(&path).to_owned();
            let pick = path.clone();
            // No desktop, chips baixos numa linha: blocos altos empurravam o compositor para fora em janela baixa.
            Button::new(SharedString::from(format!("new-chat-recent-{path}"))).outline().small()
                .h(px(28.)).px(px(10.)).rounded(px(7.)).disabled(self.locked)
                .accessibility_label(tr("new_chat_recent_aria").replace("{path}", &path)).tooltip(path.clone())
                .child(div().flex().items_center().gap(px(6.))
                    .child(chrome::small_icon(IconName::Folder, 14., theme::accent()))
                    .child(div().max_w(px(180.)).truncate().text_size(px(12.5)).child(name)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(pick.clone(), cx)))
                .into_any_element()
        });
        Some(div().id("new-chat-recents").role(Role::Group).aria_label(tr("new_chat_recents")).relative()
            .flex().flex_wrap().items_center().gap(px(8.)).when(centered, |el| el.justify_center())
            .children(extra)
            .child(div().text_size(px(11.5)).text_color(theme::faint()).child(tr("new_chat_recents")))
            .children(tiles))
    }

    /// O seletor do diálogo cheio: raízes, busca, migalhas com "Usar esta pasta", a lista e o rodapé com a pasta do
    /// computador e o caminho digitado.
    /// `machine`: o nome do servidor, dito no popover da raiz nova.
    pub(super) fn render_dialog(&self, machine: &str, cx: &mut Context<Self>) -> Div {
        let drilled = self.root.as_ref().filter(|r| (self.use_root || r.path != self.dir) && !self.global_search(cx));
        let path_row = drilled.map(|root| div().flex().flex_col().gap(px(8.))
            .child(div().id("create-crumbs").aria_label(tr("create_path")).flex().flex_wrap().items_center().gap(px(2.))
                .children(crumbs(root, &self.dir).into_iter().enumerate().map(|(n, (text, path))| div().flex().items_center().gap(px(2.))
                    .when(n > 0, |el| el.child(div().text_color(theme::faint()).text_size(px(12.)).child("/")))
                    .child(Button::new(SharedString::from(format!("create-crumb-{n}"))).ghost().xsmall().label(text).disabled(self.locked)
                        .on_click(cx.listener(move |this, _, window, cx| this.drill(path.clone(), window, cx)))))))
            .child(div().child(line_button("create-use-here", cx).small().icon(IconName::FolderOpen).label(tr("create_use_folder")).disabled(self.locked)
                .on_click(cx.listener(|this, _, _, cx| { let dir = this.dir.clone(); this.choose(dir, cx); })))));
        let manual_ready = !self.manual.read(cx).value().trim().is_empty();
        // O respiro de baixo é do anel de foco do campo do caminho: sem ele, a borda do diálogo o cortava.
        let footer = div().flex_shrink_0().pt(px(12.)).pb(px(4.)).border_t_1().border_color(theme::border()).flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(8.))
                .when(self.computer, |el| el.child(line_button("create-computer-folder", cx).small().icon(IconName::Folder)
                    .label(tr("create_computer_folder")).disabled(self.locked)
                    .loading(self.choosing).on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)))))
                .child(popup::anchor(new_folder_button("create-new-folder", cx), crate::tour::anchors::NEW_FOLDER)
                    .disabled(self.locked || self.root.is_none() || self.global_search(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_folder(window, cx))))
                .child(div().flex_1())
                .child({
                    let this = cx.entity().downgrade();
                    Disclosure::new("create-advanced", self.manual_open, tr("create_advanced"), true)
                        .on_change(move |open, cx| { let _ = this.update(cx, |this, cx| { this.manual_open = open; cx.notify(); }); })
                }))
            .when_some(self.choose_error.clone(), |el, error| el.child(alert("create-choose-error", error)))
            .when(self.manual_open, |el| el.child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().child(Input::new(&self.manual).small().font_family(theme::MONO).aria_label(tr("create_path_aria"))))
                .child(line_button("create-use-typed", cx).small().label(tr("create_use")).disabled(!manual_ready || self.locked)
                    .on_click(cx.listener(|this, _, _, cx| this.use_typed(cx))))));
        div().flex_1().min_h_0().flex().flex_col().gap(px(14.))
            .child(self.render_roots(Some(machine), cx))
            .children(self.folder_search(Input::new(&self.query).rounded(px(10.)).cleanable(true)
                .prefix(chrome::small_icon(IconName::Search, 14., theme::muted())), cx))
            .children(path_row)
            .children(self.new_folder.open.then(|| self.render_new_folder(cx)))
            // A lista de pastas rola sozinha; carregando, vazia ou com erro, a caixa é que rola.
            .child(div().id("create-folders").flex_1().min_h_0().flex().flex_col()
                .when(self.folders.is_empty() || self.scan.loading, |el| el.overflow_y_scroll()).child(self.render_rows(cx)))
            .child(footer)
    }

    /// O menu compacto (pílula da tela sem sessão, aceite de par): raízes, busca, migalhas, a lista e o rodapé com a pasta
    /// do computador e "Usar <pasta>".
    /// `full`: ocupa a largura de quem o mostra, em vez da do menu suspenso.
    pub(super) fn render_compact(&self, full: bool, cx: &mut Context<Self>) -> Div {
        div().map(|el| if full { el.w_full() } else { el.w(rems(28.)).max_w_full() }).flex().flex_col().gap_3()
            .child(self.render_roots(None, cx))
            .children(self.folder_search(Input::new(&self.query).small().cleanable(true)
                .prefix(chrome::small_icon(IconName::Search, 14., theme::faint())), cx))
            // Buscando em todas as raízes, o caminho navegado não diz de onde vêm as linhas.
            .children(self.root.as_ref().filter(|_| !self.global_search(cx)).map(|root| div().flex().flex_wrap().gap_1()
                .children(crumbs(root, &self.dir).into_iter().map(|(text, path)|
                    Button::new(SharedString::from(format!("new-chat-crumb-{path}"))).ghost().small().label(text)
                        .on_click(cx.listener(move |this, _, window, cx| this.drill(path.clone(), window, cx)))))))
            // A lista ocupa a altura livre do menu e encolhe até 6rem; janela menor exige seletor em página própria.
            .child(div().flex_basis(rems(22.)).flex_shrink_1().min_h(rems(6.)).relative().flex().flex_col().child(self.render_rows(cx)))
            .children(self.render_folder_rows(cx))
            .child(div().pt(px(10.)).border_t_1().border_color(theme::border()).flex().items_center().gap_2()
                .when(self.computer, |el| el.child(Button::new("new-chat-computer-folder").ghost().small().icon(IconName::FolderOpen)
                    .label(tr("create_computer_folder")).loading(self.choosing)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)))))
                .child(div().flex_1())
                // O botão diz qual pasta vai usar: a navegada, que nem sempre é a do título.
                .child(Button::new("new-chat-use-folder").primary().small().disabled(self.dir.is_empty() || self.locked)
                    .label(Some(basename(&self.dir)).filter(|n| !n.is_empty())
                        .map_or_else(|| tr("create_use_folder"), |name| tr("create_use_named").replace("{nome}", name)))
                    .on_click(cx.listener(|this, _, _, cx| this.choose(this.dir.clone(), cx)))))
            .when_some(self.choose_error.clone(), |el, error| el.child(alert("new-chat-choose-error", error)))
    }

    /// A linha do nome da pasta nova, no topo da lista: onde ela vai nascer e a recusa, quando houver.
    fn render_new_folder(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let ready = !self.new_folder.value(cx).is_empty();
        let place = self.root.as_ref().map(|root| crumbs(root, &self.dir).into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("/"))
            .unwrap_or_default();
        let field = Input::new(&self.new_folder.input).small().aria_label(tr("create_new_folder_name")).into_any_element();
        let create = Button::new("create-new-folder-create").primary().small().label(tr("create_new_folder_create"))
            .loading(self.new_folder.busy).disabled(!ready || self.locked)
            .on_click(cx.listener(|this, _, _, cx| this.make_folder(cx)));
        // Com o pedido em voo, fechar esconderia a recusa e deixaria a resposta escolher a pasta depois.
        let cancel = line_button("create-new-folder-cancel", cx).small().label(tr("cancel")).disabled(self.new_folder.busy)
            .on_click(cx.listener(|this, _, _, cx| { this.new_folder.close(); cx.notify(); }));
        new_folder_row("create-new-folder-row", field, create, cancel, &place)
            .when_some(self.new_folder.error.clone(), |el, error| el.child(alert("create-new-folder-error", error)))
    }

    /// O "+" no fim das abas das raízes: o popover com o caminho, o seletor do sistema e "Adicionar".
    fn add_root_button(&self, machine: &str, cx: &mut Context<Self>) -> Popover {
        let picker = cx.entity();
        let machine = machine.to_owned();
        let trigger = popup::anchor(add_root_trigger("create-add-root").disabled(self.locked), crate::tour::anchors::ADD_ROOT);
        Popover::new("create-add-root-popover").anchor(Anchor::TopLeft).open(self.new_root.open)
            .on_open_change({ let picker = picker.clone(); move |open, window, cx| picker.update(cx, |this, cx| this.open_add_root(*open, window, cx)) })
            .trigger(trigger)
            .content(move |_, _, cx| picker.update(cx, |this, cx| this.render_add_root(Some(&machine), cx)))
    }

    /// `machine`: só no popover do diálogo, que explica onde a pasta entra e oferece o seletor do sistema.
    fn render_add_root(&self, machine: Option<&str>, cx: &mut Context<Self>) -> Div {
        let ready = !self.new_root.value(cx).is_empty();
        div().w(px(320.)).flex().flex_col().gap(px(10.))
            .when_some(machine, |el, machine| el.child(div().font_weight(FontWeight::SEMIBOLD).child(tr("create_add_root")))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("create_add_root_help").replace("{maquina}", machine))))
            .child(Input::new(&self.new_root.input).small().font_family(theme::MONO).aria_label(tr("create_add_root")))
            .when_some(self.new_root.error.clone(), |el, error| el.child(alert("create-add-root-error", error)))
            .child(div().flex().items_center().gap(px(8.))
                .when(self.computer && machine.is_some(), |el| el.child(line_button("create-add-root-browse", cx).small().icon(IconName::Folder)
                    .label(tr("create_computer_folder")).on_click(cx.listener(|this, _, window, cx| this.browse_root(window, cx)))))
                .child(div().flex_1())
                .child(line_button("create-add-root-cancel", cx).small().label(tr("cancel"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_add_root(false, window, cx))))
                .child(Button::new("create-add-root-add").primary().small().label(tr("create_add_root_add"))
                    .loading(self.new_root.busy).disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| this.add_root(cx)))))
    }

    /// `machine`: só no diálogo cheio, que ganha o "+" para acrescentar raiz.
    fn render_roots(&self, machine: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        if self.roots.loading || self.roots.value.is_none() {
            return div().flex().gap(px(8.)).children((0..2usize).map(|i| Skeleton::new(("create-root-skeleton", i)).w(px(96.)).h(px(32.)).rounded_full())).into_any_element();
        }
        let plus = machine.filter(|_| !self.compact).map(|machine| self.add_root_button(machine, cx));
        match self.roots.value.as_ref() {
            Some(Err(error)) => alert("create-roots-error", format!("{} {error}", tr("create_roots_failed"))).into_any_element(),
            // Sem raiz nenhuma, o "+" é o caminho para a primeira.
            Some(Ok(list)) if list.is_empty() => div().flex().items_center().gap(px(8.)).child(muted(tr("create_no_roots")))
                .children(plus).into_any_element(),
            // No diálogo, as raízes são abas numa trilha em pílula; no menu de pasta da tela sem sessão, ficam como estavam.
            _ => roots_track(self.compact).id("create-roots").role(Role::Group).aria_label(tr("create_roots"))
                .children(self.roots.ok().into_iter().flatten().enumerate().map(|(n, root)| {
                    let on = self.root.as_ref().is_some_and(|r| r.path == root.path);
                    let pick = root.clone();
                    root_tab(SharedString::from(format!("create-root-{n}")), root.name.clone(), on, self.compact, cx).disabled(self.locked)
                        .tooltip(root.path.clone())
                        .on_click(cx.listener(move |this, _, _, cx| this.select_root(pick.clone(), cx)))
                        .into_any_element()
                }))
                .children(plus)
                .into_any_element(),
        }
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.root.is_none() { return div().into_any_element(); }
        let global = self.global_search(cx);
        let loading = if global { self.root_scans.iter().any(|s| s.scan.loading) } else { self.scan.loading || self.scan.value.is_none() };
        if loading && (!global || self.folders.is_empty()) {
            // Esqueletos são marcadores de posição, sem item de domínio: a posição é a identidade deles.
            return div().flex().flex_col().gap(px(6.)).children((0..5usize).map(|i| div().flex().flex_col().gap(px(6.)).px(px(10.)).py(px(8.))
                .child(Skeleton::new(("create-row-skeleton", i)).w(px(160.)).h(px(12.)))
                .child(Skeleton::new(("create-row-skeleton-detail", i)).secondary().w(px(240.)).h(px(10.))))).into_any_element();
        }
        if !global {
            let scan = match self.scan.value.as_ref() {
                Some(Err(error)) => return alert("create-scan-error", error.clone()).into_any_element(),
                Some(Ok(scan)) => scan,
                None => return div().into_any_element(),
            };
            if let Some(error) = scan.error.clone() { return muted(error).into_any_element(); }
        }
        if self.folders.is_empty() {
            let searching = !self.query.read(cx).value().trim().is_empty();
            return muted(tr(if searching { "create_no_results" } else { "create_no_subfolders" })).into_any_element();
        }
        // Só as linhas visíveis são montadas; todas têm a mesma altura, e o espaço entre elas vai dentro de cada uma.
        uniform_list("create-folder-list", self.folders.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
            range.filter_map(|ix| this.folder_row(ix, cx)).collect::<Vec<_>>()
        })).track_scroll(&self.folder_scroll).size_full().into_any_element()
    }

    fn folder_at(&self, ix: usize) -> Option<(&Root, &Entry)> {
        match self.folders.get(ix)? {
            FolderIndex::Current(ei) => Some((self.root.as_ref()?, self.scan.ok()?.entries.get(*ei)?)),
            FolderIndex::Root(ri, ei) => { let s = self.root_scans.get(*ri)?; Some((&s.root, s.scan.ok()?.entries.get(*ei)?)) }
            FolderIndex::Copy { .. } | FolderIndex::Merged { .. } => None,
        }
    }

    /// A pasta que a linha escolhe: a da pasta, ou a da cópia; a linha "já mescladas" não escolhe pasta.
    fn row_path(&self, ix: usize) -> Option<&str> {
        match self.folders.get(ix)? {
            FolderIndex::Copy { path, .. } => Some(path),
            FolderIndex::Merged { .. } => None,
            _ => self.folder_at(ix).map(|(_, e)| e.path.as_str()),
        }
    }

    /// O que o realce guarda de cada linha: a pasta, ou uma chave da linha "já mescladas", que não é pasta, para as setas
    /// passarem por ela e o Enter abri-la.
    fn row_key(&self, ix: usize) -> Option<String> {
        match self.folders.get(ix)? {
            FolderIndex::Merged { parent, .. } => self.row_path(*parent).map(|repo| format!("merged:{repo}")),
            _ => self.row_path(ix).map(str::to_owned),
        }
    }

    fn active_folder_index(&self) -> Option<usize> {
        let key = self.folder_active.as_deref()?;
        (0..self.folders.len()).find(|ix| self.row_key(*ix).as_deref() == Some(key))
    }

    /// Escolher uma cópia entra na raiz do repositório dela, como escolher o repositório.
    fn pick_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        // Com a pasta nova ainda sendo lida, as linhas são da anterior: nenhuma vale como escolha.
        if self.scan.loading && !self.global_search(cx) { return; }
        let (root_ix, path) = match self.folders.get(ix) {
            Some(FolderIndex::Copy { parent, path }) => (*parent, path.clone()),
            Some(FolderIndex::Merged { parent, .. }) => {
                if let Some(repo) = self.row_path(*parent).map(str::to_owned) {
                    self.merged_open.insert(repo);
                    self.refilter(cx);
                    // A linha some e a primeira cópia mesclada ocupa o lugar dela: o realce continua ali, não volta ao topo.
                    self.folder_active = self.row_key(ix);
                    cx.notify();
                }
                return;
            }
            Some(_) => match self.row_path(ix) { Some(path) => (ix, path.to_owned()), None => return },
            None => return,
        };
        let Some(root) = self.folder_at(root_ix).map(|(r, _)| r.clone()) else { return };
        self.pick_folder(root, path, cx);
    }

    /// ↑/↓ no campo de busca andam o realce pela lista, dando a volta nas pontas como a busca de conversas.
    fn move_folder(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.locked { return; }
        let Some(next) = wrap_step(self.active_folder_index(), self.folders.len(), delta) else { return };
        self.folder_active = self.row_key(next);
        self.folder_scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Enter no campo de busca escolhe a realçada; sem realce, com algo digitado, a primeira que casou.
    fn pick_active_folder(&mut self, cx: &mut Context<Self>) {
        let typed = !self.query.read(cx).value().trim().is_empty();
        let Some(ix) = self.active_folder_index().or_else(|| typed.then_some(0)) else { return };
        self.pick_row(ix, cx);
    }

    /// A linha de uma busca em todas as raízes pode ser de outra raiz: ela passa a ser a navegada.
    fn enter_root(&mut self, root: Root, cx: &mut Context<Self>) {
        if self.root.as_ref().is_none_or(|r| r.path != root.path) { self.select_root(root, cx); }
    }

    fn pick_folder(&mut self, root: Root, path: String, cx: &mut Context<Self>) {
        self.enter_root(root, cx);
        self.choose(path, cx);
    }

    /// Busca, "em todas as pastas" e o aviso dela, iguais no diálogo e no menu de pasta da tela sem sessão; as setas do
    /// campo andam pela lista.
    fn folder_search(&self, input: Input, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            div().w_full()
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| { this.move_folder(-1, cx); cx.stop_propagation(); }))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| { this.move_folder(1, cx); cx.stop_propagation(); }))
                .child(input.disabled(self.locked).aria_label(tr("create_search")))
                .into_any_element(),
            Checkbox::new(if self.compact { "new-chat-search-all" } else { "create-search-all" }).label(tr("create_search_all"))
                .checked(self.search_all).disabled(self.locked)
                .on_click(cx.listener(|this, checked: &bool, _, cx| this.set_search_all(*checked, cx)))
                .into_any_element(),
            self.search_feedback(cx),
        ]
    }

    // A busca atravessa as raízes e sobrevive à troca de raiz, no diálogo e no menu da tela sem sessão.
    fn global_search(&self, cx: &App) -> bool { self.search_all && !self.query.read(cx).value().trim().is_empty() }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if self.global_search(cx) {
            let epoch = self.roots.seq;
            let pending: Vec<_> = self.root_scans.iter_mut().filter(|s| s.scan.value.is_none() && !s.scan.loading)
                .map(|s| (s.root.path.clone(), s.scan.start())).collect();
            for (path, seq) in pending { self.scan_root(epoch, path, seq); }
            let mut seen = HashSet::new();
            let mut folders = Vec::new();
            for (root_index, root_scan) in self.root_scans.iter().enumerate() {
                let Some(scan) = root_scan.scan.ok() else { continue; };
                for (entry_index, entry) in scan.entries.iter().enumerate() {
                    if shown(&query, &root_scan.root.path, entry) && seen.insert(entry.path.clone()) {
                        folders.push(FolderIndex::Root(root_index, entry_index));
                    }
                }
            }
            self.folders = folders;
        } else {
            let root = self.root.as_ref().map(|r| r.path.as_str()).unwrap_or("");
            self.folders = self.scan.ok().into_iter().flat_map(|scan| scan.entries.iter().enumerate())
                .filter(|(_, e)| shown(&query, root, e)).map(|(ix, _)| FolderIndex::Current(ix)).collect();
        }
        self.expand_copies();
    }

    /// No menu da tela sem sessão: a worktree listada ao lado do repositório entra nele, e o repositório aberto mostra as
    /// cópias logo abaixo, com as já mescladas atrás de uma linha.
    fn expand_copies(&mut self) {
        if !self.compact { return; }
        let Some(repos) = self.repos.ok() else { return };
        let listed: Vec<String> = (0..self.folders.len()).map(|ix| self.row_path(ix).unwrap_or_default().to_owned()).collect();
        let listed_refs: Vec<&str> = listed.iter().map(String::as_str).collect();
        let base = std::mem::take(&mut self.folders);
        let mut folders = Vec::with_capacity(base.len());
        for (index, path) in base.into_iter().zip(listed.iter()) {
            if recents::nested_in_listed(repos, &listed_refs, path) { continue; }
            let parent = folders.len();
            folders.push(index);
            if !self.copies_open.contains(path) { continue; }
            let (visible, merged) = recents::copies_of(repos, path);
            folders.extend(visible.iter().map(|w| FolderIndex::Copy { parent, path: w.path.clone() }));
            if self.merged_open.contains(path) { folders.extend(merged.iter().map(|w| FolderIndex::Copy { parent, path: w.path.clone() })); }
            else if !merged.is_empty() { folders.push(FolderIndex::Merged { parent, count: merged.len() }); }
        }
        self.folders = folders;
    }

    fn toggle_copies(&mut self, repo: String, cx: &mut Context<Self>) {
        if !self.copies_open.remove(&repo) { self.copies_open.insert(repo); }
        self.refilter(cx);
        cx.notify();
    }

    fn set_search_all(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.locked { return; }
        self.search_all = on;
        self.search_error = appearance::set_search_all_folders(on).err().map(|error| format!("{} {error}", tr("create_search_preference_failed")));
        self.refilter(cx);
        cx.notify();
    }

    fn search_feedback(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut feedback = div().flex().flex_col().gap(px(4.)).children(self.search_error.clone().map(|error| alert("create-search-preference-error", error)));
        if self.global_search(cx) {
            let errors: Vec<_> = self.root_scans.iter().filter_map(|root_scan| {
                let error = match root_scan.scan.value.as_ref()? {
                    Err(error) => error.as_str(),
                    Ok(scan) => scan.error.as_deref()?,
                };
                Some(format!("{}: {error}", root_scan.root.name))
            }).collect();
            if self.root_scans.iter().any(|s| s.scan.loading) { feedback = feedback.child(muted(tr("loading"))); }
            if !errors.is_empty() {
                feedback = feedback.child(alert("create-search-roots-errors", errors.join("\n")))
                    .child(Button::new("create-search-retry").ghost().small().label(tr("create_try_again")).disabled(self.locked)
                        .on_click(cx.listener(|this, _, _, cx| {
                            for s in &mut this.root_scans {
                                if matches!(s.scan.value, Some(Err(_))) || s.scan.ok().is_some_and(|scan| scan.error.is_some()) { s.scan.reset(); }
                            }
                            this.refilter(cx); cx.notify();
                        })));
            }
        }
        feedback.into_any_element()
    }

    fn folder_row(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.folders.get(ix)? {
            FolderIndex::Copy { path, .. } => return Some(self.copy_row(ix, path, cx)),
            FolderIndex::Merged { count, .. } => {
                let count = *count;
                let key = self.row_key(ix);
                let active = key.is_some() && self.folder_active == key;
                return Some(div().w_full().pl(px(26.)).pb(px(2.))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.folder_active != key { this.folder_active = key.clone(); cx.notify(); }
                    }))
                    .child(Button::new(SharedString::from(format!("new-chat-merged-{ix}")))
                    .ghost().small().disabled(self.locked).when(active, |b| b.bg(theme::hover()))
                    .label(tr("create_worktrees_merged").replace("{n}", &count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_row(ix, cx)))).into_any_element());
            }
            _ => {}
        }
        let (root, entry) = self.folder_at(ix)?;
        let pick_root = root.clone();
        let open_root = root.clone();
        let on = self.picked.as_deref() == Some(entry.path.as_str());
        let active = !on && self.folder_active.as_deref() == Some(entry.path.as_str());
        let hover_path = entry.path.clone();
        let (pick, open) = (entry.path.clone(), entry.path.clone());
        let relative_path = rel_path(&root.path, &entry.path);
        let display_path = if self.global_search(cx) { format!("{} · {relative_path}", root.name) } else { relative_path };
        // No diálogo, linha sem borda com o ícone da pasta à frente e etiquetas apagadas; o menu da tela sem sessão fica como estava.
        let soft = !self.compact;
        let id = SharedString::from(format!("create-folder-{}", entry.path));
        let row = folder_button(id, on, soft, cx);
        // A linha da lista virtual não estica sozinha como o filho da coluna esticava.
        // O ponteiro que passa leva o realce: teclado e mouse nunca acendem duas linhas.
        Some(div().w_full().flex().items_center().gap(px(4.)).pb(px(2.))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.folder_active.as_deref() != Some(hover_path.as_str()) { this.folder_active = Some(hover_path.clone()); cx.notify(); }
            }))
            .child(row.when(active, |el| el.bg(theme::hover())).disabled(self.locked).flex_1().min_w_0().h_auto().px(px(10.)).accessibility_label(entry.name.clone()).selected(on)
                .child(folder_content(FolderLine { name: entry.name.clone(), path: display_path, git: entry.is_git,
                    claude_md: entry.has_claude_md, time: entry.mtime.map(folder_time) }, on, soft))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_folder(pick_root.clone(), pick.clone(), cx))))
            .children(self.copies_badge(&entry.path, &entry.name, cx))
            .child(Button::new(SharedString::from(format!("create-open-{}", entry.path))).ghost().small().flex_shrink_0().disabled(self.locked)
                .icon(IconName::ChevronRight).accessibility_label(tr("create_open").replace("{nome}", &entry.name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.enter_root(open_root.clone(), cx);
                    this.drill(open.clone(), window, cx);
                })))
            .into_any_element())
    }

    /// "N cópias" no repositório com worktrees (só no menu da tela sem sessão): abre e fecha as cópias logo abaixo.
    fn copies_badge(&self, path: &str, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.compact { return None; }
        let (visible, merged) = recents::copies_of(self.repos.ok()?, path);
        let n = visible.len() + merged.len();
        if n == 0 { return None; }
        let open = self.copies_open.contains(path);
        let repo = path.to_owned();
        let text = if n == 1 { tr("create_copies_1") } else { tr("create_copies").replace("{n}", &n.to_string()) };
        Some(Button::new(SharedString::from(format!("new-chat-copies-{path}")))
            .custom(ButtonCustomVariant::new(cx).color(theme::accent_dim()).foreground(theme::accent()).hover(theme::accent_focus()).active(theme::accent_focus()))
            .xsmall().rounded_full().flex_shrink_0().selected(open).disabled(self.locked)
            .accessibility_label(format!("{name}: {text}"))
            .child(div().flex().items_center().gap(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
                .child(text).child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 11., theme::accent())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_copies(repo.clone(), cx)))
            .into_any_element())
    }

    /// Uma cópia aberta sob o repositório: o ponto aceso quando tem sessão, a branch e se está em uso.
    fn copy_row(&self, ix: usize, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let status = self.repos.ok().and_then(|repos| repos.iter().flat_map(|r| &r.worktrees).find(|w| recents::same_path(&w.path, path)));
        let used = status.is_some_and(|w| !w.sessions.is_empty());
        let on = self.picked.as_deref() == Some(path);
        let active = !on && self.folder_active.as_deref() == Some(path);
        let detail = [status.and_then(|w| w.branch.clone()), used.then(|| tr("accounts_in_use"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let hover_path = path.to_owned();
        let name = basename(path).to_owned();
        div().w_full().pl(px(26.)).pb(px(2.))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.folder_active.as_deref() != Some(hover_path.as_str()) { this.folder_active = Some(hover_path.clone()); cx.notify(); }
            }))
            .child(choice(SharedString::from(format!("new-chat-copy-{path}")), on, cx).py(px(6.)).rounded(px(8.)).w_full().h_auto().px(px(10.))
                .when(active, |el| el.bg(theme::hover())).disabled(self.locked).selected(on).accessibility_label(name.clone())
                .child(div().w_full().min_w_0().flex().items_center().gap(px(10.))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if used { theme::accent() } else { theme::faint() }))
                    .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(2.))
                        .child(div().w_full().truncate().text_sm().child(name))
                        .child(div().w_full().truncate().font_family(theme::MONO).text_size(px(11.)).text_color(theme::muted()).child(detail))))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_row(ix, cx))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn enter_starts_the_session_once_the_form_is_shown() {
        use super::{EnterAction::*, enter_action};
        // Sem pasta, o Enter da busca escolhe; o do Nome não faz nada.
        assert_eq!(enter_action(false, false, Some(false)), Pick);
        assert_eq!(enter_action(false, false, None), Nothing);
        // Pasta escolhida e busca igual: começa, na busca e no Nome.
        assert_eq!(enter_action(false, true, Some(false)), Submit);
        assert_eq!(enter_action(false, true, None), Submit);
        // Outra busca digitada depois da escolha: escolhe a pasta nova.
        assert_eq!(enter_action(false, true, Some(true)), Pick);
        // Tela sem sessão e transferência: o Enter só escolhe a pasta.
        assert_eq!(enter_action(true, true, Some(false)), Pick);
        assert_eq!(enter_action(true, true, None), Nothing);
    }

    #[test]
    fn enter_picks_the_highlighted_folder_before_starting() {
        // Escolhida A pela busca "a": Enter de novo, com o realce em A, começa.
        assert!(!search_moved("a", "a", "/r", "/r", Some("/r/a"), Some("/r/a")));
        // Sem realce (pasta do computador, caminho digitado): começa.
        assert!(!search_moved("", "", "/r", "/r", None, Some("/x")));
        // ↓ ou o ponteiro realçam B: o Enter escolhe B em vez de criar em A.
        assert!(search_moved("a", "a", "/r", "/r", Some("/r/b"), Some("/r/a")));
        // Entrou numa subpasta com a busca vazia: a lista é outra, e o Enter escolhe.
        assert!(search_moved("", "", "/r/a", "/r", Some("/r/a"), Some("/r/a")));
        // Outra busca digitada: escolhe.
        assert!(search_moved("b", "a", "/r", "/r", Some("/r/a"), Some("/r/a")));
    }

    #[test]
    fn a_pick_falls_only_when_the_root_it_came_from_left_the_list() {
        let list = [Root { name: "api".into(), path: "/h/Projetos/api".into() }];
        assert!(pick_lost(&list, "/h/Projetos/site", "/h/Projetos"));
        assert!(pick_lost(&[], "/h/Projetos", "/h/Projetos"));
        assert!(!pick_lost(&list, "/h/Projetos/api/src", "/h/Projetos"), "outra raiz ainda a contém");
        assert!(!pick_lost(&list, "/mnt/fora", "/h/Projetos"), "pasta do computador, fora da raiz");
        assert!(!pick_lost(&[], "~", "/h/Projetos"), "sem projeto");
    }

    #[test]
    fn root_shortcut_wraps_in_both_directions() {
        assert_eq!(next_root(0, 0, false), None);
        assert_eq!(next_root(0, 1, true), Some(0));
        assert_eq!(next_root(0, 3, false), Some(1));
        assert_eq!(next_root(2, 3, false), Some(0));
        assert_eq!(next_root(0, 3, true), Some(2));
        assert_eq!(next_root(2, 3, true), Some(1));
    }

    #[test]
    fn folder_paths_read_from_the_root() {
        let root = Root { name: "pessoal".into(), path: "/home/x/pessoal".into() };
        assert_eq!(rel_path(&root.path, "/home/x/pessoal/hangar"), "pessoal/hangar");
        assert_eq!(crumbs(&root, "/home/x/pessoal/hangar/app").into_iter().map(|(l, _)| l).collect::<Vec<_>>(), ["pessoal", "hangar", "app"]);
        // Servidor Windows: cada pasta do caminho vira um nível, com o caminho na grafia de lá.
        let windows = Root { name: "Projetos".into(), path: r"C:\Projetos".into() };
        assert_eq!(crumbs(&windows, r"C:\Projetos\app\src"), [("Projetos".into(), r"C:\Projetos".into()),
            ("app".into(), r"C:\Projetos\app".into()), ("src".into(), r"C:\Projetos\app\src".into())]);
    }

    #[test]
    fn new_folder_names_follow_the_server_rule() {
        assert!(folder_name_ok("app"));
        assert!(folder_name_ok("  meu projeto "));
        for bad in ["", "   ", ".git", ".oculta", "a/b", r"a\b", "a\0b"] {
            assert!(!folder_name_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn mkdir_refusals_become_a_sentence() {
        let refused = |status| Failure { status: Some(status), detail: "could not create folder".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(mkdir_failure(&refused(409)), tr("create_new_folder_exists"));
        assert_eq!(mkdir_failure(&refused(400)), tr("create_new_folder_invalid"));
        assert_eq!(mkdir_failure(&refused(403)), tr("create_new_folder_denied"));
        assert!(mkdir_failure(&refused(500)).starts_with(&tr("create_new_folder_failed").replace("{erro}", "")));
    }




    #[test]
    fn add_root_refusals_become_a_sentence() {
        let refused = |status| Failure { status: Some(status), detail: "x".into(), retry_after: None, uncertain: false, code: None };
        for (status, key) in [(409, "create_add_root_exists"), (404, "create_add_root_missing"), (400, "create_add_root_comma"), (405, "create_add_root_old_server")] {
            assert_eq!(add_root_failure(&refused(status)), tr(key));
        }
        assert!(add_root_failure(&refused(500)).starts_with(&tr("create_add_root_failed").replace("{erro}", "")));
    }

    #[test]
    fn scan_refusals_become_the_reason_and_not_a_list() {
        let refused = |status| Err(Failure { status: Some(status), detail: "x".into(), retry_after: None, uncertain: false, code: None });
        for (status, key) in [(400, "create_scan_invalid"), (403, "create_scan_root"), (404, "create_scan_missing"), (500, "create_scan_failed")] {
            let scan = scan_of(refused(status)).ok().unwrap();
            assert!(scan.entries.is_empty());
            assert_eq!(scan.error, Some(tr(key)));
        }
        let ok = scan_of(Ok(json!({"entries": [{"name": "a", "path": "/r/a", "is_git": true, "mtime": 1.0}], "error": null}))).ok().unwrap();
        assert_eq!((ok.entries.len(), ok.error), (1, None));
    }
}
