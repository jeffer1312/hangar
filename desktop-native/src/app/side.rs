//! Painel direito da sessão: estado, contexto, limites, projeto e atalhos. Tudo lido de fontes do
//! backend (stream, lista, rotas); nenhuma ação sai sem gesto, e desconhecido aparece como tal.
mod classic;

use super::*;
use crate::status::StatusFields;
use crate::appearance::SideTab;

const RESIZE_WIDTH: f32 = 10.;
const MIN_WIDTH: f32 = 240.;
/// Teto de partida do painel na janela pequena; arrastar a borda passa dele, sem mudar a largura salva.
const SMALL_WIDTH: f32 = 320.;
// Navegador, como no web: abaixo de 400 uma página não serve, e nasce com 42% da janela.
const BROWSER_MIN: f32 = 400.;
const BROWSER_SHARE: f32 = 0.42;
// Caixa solta com o painel aberto: 10 de margem em cada lado da janela e os dois vãos de 10 entre as três caixas.
const FLOATING_GAPS: f32 = 40.;
/// Piso do painel com a conversa de um subagente: o compositor dela cabe inteiro.
const LINKED_MIN: f32 = 470.;
// Largura que a conversa mantém; abaixo disso o painel sai de cena em vez de espremer o texto.
const CHAT_MIN: f32 = 400.;
// A borda do cartão fica DENTRO da largura pedida (o layout mede por border-box), e o meio pixel da
// janela some no arredondamento. Quem divide a linha em colunas exatas tem de descontar os dois: um
// pixel a mais na conta derruba a última coluna para a linha de baixo.
const PANEL_EDGE: f32 = 3.;
const COST_EVERY: u64 = 30;
/// Espera da conversa nova antes de reler a lista de arquivos depois de uma falha: longa o bastante para não martelar o servidor.
const BETA_FILES_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
/// Teto da espera pelas filhas depois da lista da sessão: o prazo da leitura de cada uma, com folga.
const FILES_CHILDREN_WAIT: std::time::Duration = std::time::Duration::from_secs(35);

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shortcut {
    Send { label: String, text: String, direct: bool, confirm: bool, icon: Option<String> },
    /// `key` é a identidade do atalho (`global:<id>` ou `project:<repo>:<id>`): com ela o backend acha o terminal dele;
    /// `hangar` roda uma cópia só do servidor (na home se `home`), e `ask` mostra a pergunta do terminal no app.
    Shell { label: String, command: String, confirm: bool, icon: Option<String>, pasta: Option<String>, key: String, hangar: bool, home: bool, ask: bool },
    Attach,
    Run,
    Terminal,
    Mode,
    Browser,
    External,
}

impl Shortcut {
    fn confirm(&self) -> bool { matches!(self, Shortcut::Send { confirm: true, .. } | Shortcut::Shell { confirm: true, .. }) }
    fn disabled(&self, readable: bool, uploading: bool, idle: bool) -> bool {
        !readable || uploading || (*self == Shortcut::Mode && !idle)
    }

    pub(super) fn label(&self) -> String {
        match self {
            Shortcut::Send { label, .. } | Shortcut::Shell { label, .. } => label.clone(),
            Shortcut::Attach => tr("attach"),
            Shortcut::Run => tr("shortcuts_native_rodar"),
            Shortcut::Terminal => tr("shortcuts_native_terminal"),
            Shortcut::Mode => tr("shortcuts_native_modo"),
            Shortcut::Browser => tr("shortcuts_native_navegador"),
            Shortcut::External => tr("shortcuts_native_externo"),
        }
    }

    /// Credencial que a importação deixou em branco: o atalho não roda até alguém preencher.
    fn missing_secret(&self) -> Option<String> {
        match self {
            Shortcut::Send { text, .. } => super::shortcut_transfer::missing_secret(text),
            Shortcut::Shell { command, .. } => super::shortcut_transfer::missing_secret(command),
            _ => None,
        }
    }

    /// O que o painel roda de um atalho da config. `project` é a chave do repositório quando o atalho é do projeto.
    pub(super) fn from_item(item: &shortcuts::Item, project: Option<&str>) -> Option<Self> {
        let (label, icon, confirm) = (item.label().to_owned(), item.icon().map(str::to_owned), item.confirm());
        match item.kind() {
            "send_text" => Some(Shortcut::Send { label, text: item.content().to_owned(), direct: item.sends_direct(), confirm, icon }),
            "shell" => Some(Shortcut::Shell { label, command: item.content().to_owned(), confirm, icon, pasta: item.pasta().map(str::to_owned),
                key: super::hangar_live::shortcut_key(project, item.id()), hangar: item.runs_in_hangar(), home: item.hangar_home(), ask: item.answer_in_app() }),
            "internal" if item.action() == "rodar" => Some(Shortcut::Run),
            // Os outros internos só viram bloco quando marcados nas configurações.
            "internal" if !item.tile() => None,
            "internal" if item.action() == "anexos" => Some(Shortcut::Attach),
            "internal" if item.action() == "terminal" => Some(Shortcut::Terminal),
            "internal" if item.action() == "modo" => Some(Shortcut::Mode),
            "internal" if item.action() == "navegador" => Some(Shortcut::Browser),
            "internal" if item.action() == "externo" => Some(Shortcut::External),
            _ => None,
        }
    }
}

/// Um repositório que a sessão (ou uma filha ligada) alterou, de `GET git/repos`.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct RepoRow {
    root: String,
    name: String,
    branch: Option<String>,
    added: u64,
    removed: u64,
    files: u64,
    ahead: u64,
    /// A worktree do agente desta sessão: abre a janela de Git dela.
    primary: bool,
    /// Escrito pela sessão e já limpo, sem commit à frente.
    dim: bool,
    /// A filha ligada de onde a linha veio.
    #[serde(skip)]
    child: Option<String>,
    /// Sessão desta máquina e a pasta existe no disco, conferido uma vez na chegada: o desenho não consulta o disco, e
    /// a pasta de outra máquina nunca abre a cópia que por acaso exista aqui no mesmo caminho.
    #[serde(skip)]
    local: bool,
}

/// A leitura do painel: as linhas alteradas e, para quando nenhuma mudou, o repositório da pasta da sessão.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RepoList { rows: Vec<RepoRow>, primary: Option<RepoRow> }

impl RepoList {
    fn visible(&self) -> &[RepoRow] {
        if self.rows.is_empty() { self.primary.as_slice() } else { &self.rows }
    }
}

fn parse_repo(value: &Value, here: bool) -> Option<RepoRow> {
    let row = <RepoRow as serde::Deserialize>::deserialize(value).ok().filter(|row| !row.root.is_empty() && !row.name.is_empty())?;
    Some(RepoRow { local: here && std::path::Path::new(&row.root).is_dir(), ..row })
}

/// O repositório da pasta da sessão pelas contagens da linha da lista, para o servidor que não tem `git/repos`.
fn repo_of_session(session: &SessionInfo) -> Option<RepoRow> {
    let root = session.git_cwd.clone().filter(|d| !d.is_empty()).or_else(|| session.cwd.clone())?;
    let name = std::path::Path::new(&root).file_name()?.to_string_lossy().into_owned();
    let n = |v: Option<i64>| u64::try_from(v.unwrap_or(0)).unwrap_or(0);
    Some(RepoRow { name, branch: session.branch.clone(), added: n(session.git_added), removed: n(session.git_removed),
        files: n(session.git_dirty), ahead: n(session.git_ahead), primary: true, root, ..Default::default() })
}

fn parse_repos(value: &Value, here: bool) -> Vec<RepoRow> {
    value.get("repos").and_then(Value::as_array).map(|list| list.iter().filter_map(|row| parse_repo(row, here)).collect()).unwrap_or_default()
}

/// As linhas da sessão e as das filhas, nessa ordem e sem repetir o repositório: fica a primeira vez que ele aparece
/// (a da sessão antes da filha), e ele só fica apagado se estiver apagado em todas.
pub(super) fn merge_repos(own: Vec<RepoRow>, children: Vec<(String, Vec<RepoRow>)>) -> Vec<RepoRow> {
    let mut out: Vec<RepoRow> = Vec::new();
    let tagged = own.into_iter().chain(children.into_iter().flat_map(|(name, rows)| rows.into_iter()
        .map(move |row| RepoRow { child: Some(name.clone()), primary: false, ..row })));
    for row in tagged {
        match out.iter_mut().find(|seen| seen.root == row.root) {
            Some(seen) => seen.dim &= row.dim,
            None => out.push(row),
        }
    }
    out
}

/// As linhas de cada filha: as lidas agora e, da filha ainda em leitura (`children` ausente) ou que falhou, as da leitura
/// anterior. Devolve também o motivo da primeira filha que falhou.
pub(super) fn child_rows(value: &Value, previous: &[RepoRow], here: bool) -> (Vec<(String, Vec<RepoRow>)>, Option<String>) {
    let kept = |name: &str| previous.iter().filter(|row| row.child.as_deref() == Some(name)).cloned().collect::<Vec<_>>();
    let Some(reads) = value.get("children").and_then(Value::as_array) else {
        let mut names: Vec<&str> = Vec::new();
        for name in previous.iter().filter_map(|row| row.child.as_deref()) { if !names.contains(&name) { names.push(name); } }
        return (names.into_iter().map(|name| (name.to_owned(), kept(name))).collect(), None);
    };
    let mut failure = None;
    let rows = reads.iter().filter_map(|pair| {
        let name = pair.get(0)?.as_str()?;
        let rows = match pair.get(1).filter(|read| !read.is_null()) {
            Some(read) => parse_repos(read, here),
            None => {
                failure.get_or_insert_with(|| format!("{name}: {}", pair.get(2).and_then(Value::as_str).unwrap_or_default()));
                kept(name)
            }
        };
        Some((name.to_owned(), rows))
    }).collect();
    (rows, failure)
}

#[derive(Clone, Debug)]
struct Cost { usd: Option<f64>, has_usage: bool, missing: Vec<String> }

/// `GET/PUT /project-shortcuts`: nome da pasta do projeto e os atalhos dele.
#[derive(Clone, Debug)]
pub(super) struct Project {
    pub(super) name: String,
    /// Repositório git do projeto: identidade dos atalhos dele No Hangar.
    pub(super) key: String,
    pub(super) items: Vec<shortcuts::Item>,
    /// A lista como veio: o PUT regrava a inteira, e o que a tela não mostra não pode sumir dela.
    pub(super) raw: Vec<Value>,
}

impl Project {
    pub(super) fn parse(value: &Value) -> Self {
        Self { name: value.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
            key: value.get("key").and_then(Value::as_str).unwrap_or("").to_owned(), items: shortcuts::project_items(value.get("items")),
            raw: value.get("items").and_then(Value::as_array).cloned().unwrap_or_default() }
    }
}

/// Atalhos do projeto da sessão aberta. Troca de sessão ou de servidor descarta leitura e gravação em voo pelos números.
#[derive(Default)]
pub(super) struct ProjectShortcuts {
    pub(super) owner: Option<SessionKey>,
    pub(super) list: super::device::Remote<Project>,
    /// Tarefa em voo de `GET project-shortcuts`: abortada na troca rápida de sessão ou ao desconectar.
    task: Option<JoinHandle<()>>,
    /// Número da gravação em voo: outra só sai quando ela volta.
    pub(super) saving: Option<u64>,
    pub(super) save_seq: u64,
    pub(super) save_error: Option<String>,
}

impl ProjectShortcuts {
    pub(super) fn abort(&mut self) {
        if let Some(task) = self.task.take() { task.abort(); }
    }

    fn reset(&mut self) {
        self.abort();
        self.list.reset();
        (self.owner, self.saving, self.save_error) = (None, None, None);
    }

    /// A lista lida desta sessão; `None` enquanto carrega, com erro ou de outra sessão.
    pub(super) fn of(&self, key: Option<&SessionKey>) -> Option<&Project> {
        self.list.ok().filter(|_| key.is_some() && self.owner.as_ref() == key)
    }
}

impl Drop for ProjectShortcuts {
    fn drop(&mut self) { self.abort(); }
}

pub(super) struct Side {
    pub open: bool,
    /// O corpo mostra o menu de ferramentas: aberto pelo "+" das abas, fecha ao escolher uma linha, no "+" ou com Esc.
    pub(super) menu: bool,
    width: f32,
    /// A largura arrastada na janela pequena: vale até fechar o app e não vira a preferência das telas maiores.
    small_width: Option<f32>,
    /// A aba Navegador mantém uma largura própria e nasce com uma fração da janela.
    browser_width: Option<f32>,
    /// (x do início, largura do início, espaço que sobra para o painel).
    drag: Option<(f32, f32, f32)>,
    shortcuts: Option<Result<Vec<Shortcut>, String>>,
    pub(super) project: ProjectShortcuts,
    // Custo do Codex: o último valor fica visível quando uma leitura falha; o erro vai junto.
    cost: Option<(SessionKey, Option<Cost>, Option<String>)>,
    cost_task: Option<(SessionKey, JoinHandle<()>)>,
    cost_gen: u64,
    /// A aba Orquestração da sessão `orq` aberta.
    pub(super) orq: super::orq_panel::State,
    files: Option<(SessionKey, Option<Result<RepoList, String>>)>,
    /// Conversa nova: a lista de arquivos do repositório lida sozinha; a assinatura das contagens que a pediu.
    beta_files_sig: Option<(SessionKey, String)>,
    /// Conversa nova: a última falha da leitura automática, quando e por quê; passado o prazo, a mesma assinatura lê de
    /// novo, e o motivo fica à vista enquanto relê.
    beta_files_failed: Option<(SessionKey, std::time::Instant, String)>,
    /// Conversa nova: a última lista lida com sucesso, à vista enquanto a seguinte chega.
    beta_files_last: Option<(SessionKey, RepoList)>,
    /// Geração da leitura da lista de arquivos: resposta de uma leitura anterior não substitui a mais nova.
    files_gen: u64,
    /// A leitura em voo foi a automática da conversa nova: falha dela vai ao log, não à tela, e o diff aberto fica.
    files_auto: bool,
    /// A lista da sessão chegou e as filhas ainda leem: conta como leitura em voo até a resposta delas, com teto.
    files_partial: Option<std::time::Instant>,
    /// Conversa nova: subagentes dispensados no painel, pelo id da chamada.
    beta_dismissed: HashSet<String>,
    reloading: HashSet<SessionKey>,
    run_code_pending: HashSet<SessionKey>,
    /// Terminais de atalho com o fechamento pedido e sem resposta: o segundo clique não repete o pedido.
    stop_pending: HashSet<String>,
    /// A aba Git da sessão aberta (dono = `session_owner`).
    pub(super) git: Option<(SessionOwner, Entity<super::git::GitPanel>)>,
    /// Terminais dos atalhos shell por nome de sessão, e a aba que o painel deve trazer pra frente.
    pub(super) shortcut_terms: HashMap<String, Vec<super::terminal::ShortcutTerm>>,
    pub(super) shortcut_focus: HashMap<String, String>,
    /// Aviso "rodando" do último atalho por sessão: (id do terminal, texto). Sai quando o terminal fecha ou morre.
    pub(super) shortcut_running: HashMap<String, (String, String)>,
    pub(super) shortcut_recheck: HashMap<String, std::time::Instant>,
    /// Há um run vivo no projeto desta sessão (botão Rodar aceso).
    pub(super) run: Option<(SessionKey, bool)>,
    /// Tarefa em voo de `GET runners`: abortada na troca rápida de sessão ou ao desconectar.
    pub(super) run_task: Option<JoinHandle<()>>,
    /// No Windows, um navegador por sessão (chave `servidor::sessão`), como o do Electron, para o hangar-preview
    /// dirigir o da sessão certa. Nos outros sistemas a chave é uma só: no Linux um segundo motor não nasce no processo.
    pub(super) browsers: HashMap<String, Entity<super::browser::BrowserPanel>>,
    /// Tela do navegador de sessões de outra máquina, pela chave `servidor::sessão`.
    pub(super) remote_browsers: HashMap<String, Entity<super::remote_browser::RemoteBrowser>>,
    /// Navegadores destacados em janela própria do sistema, pela chave `(servidor::sessão, remoto)`.
    pub(super) detached_browsers: HashMap<(String, bool), super::browser_window::DetachedWindow>,
    /// Janelas destacadas pedidas que ainda não abriram.
    pub(super) popouts_opening: HashSet<(String, bool)>,
    /// Sessões (chave de `browser_key`) com a aba Navegador na fileira. Fechar só esconde a página.
    pub(super) browser_open: HashSet<String>,
    /// Sessões com a aba Portas na fileira, aberta pelo "+" e fechada no × dela.
    pub(super) ports_open: HashSet<String>,
    /// Aba escolhida por sessão (chave de `browser_key`); sessão sem escolha usa a última preferência gravada.
    pub(super) tabs: HashMap<String, SideTab>,
    /// Chromium subindo desde o clique em Navegador, para a página não esperar o processo depois do endereço digitado.
    #[cfg(target_os = "linux")]
    pub(super) warm: Option<crate::browser::Warm>,
}

impl Default for Side {
    fn default() -> Self {
        let saved = appearance::get();
        Self { open: true, menu: false, small_width: None, width: saved.side_width, browser_width: saved.side_browser_width, drag: None, shortcuts: None, project: ProjectShortcuts::default(), cost: None, cost_task: None, cost_gen: 0, orq: Default::default(),
            files: None, beta_files_sig: None, beta_files_failed: None, beta_files_last: None, files_gen: 0, files_auto: false, files_partial: None, beta_dismissed: HashSet::new(), reloading: HashSet::new(), run_code_pending: HashSet::new(), stop_pending: HashSet::new(), git: None, run: None, run_task: None, browsers: HashMap::new(), remote_browsers: HashMap::new(), detached_browsers: HashMap::new(), popouts_opening: HashSet::new(), browser_open: HashSet::new(), ports_open: HashSet::new(), tabs: HashMap::new(),
            #[cfg(target_os = "linux")] warm: None,
            shortcut_terms: HashMap::new(), shortcut_focus: HashMap::new(), shortcut_running: HashMap::new(), shortcut_recheck: HashMap::new() }
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        self.abort_session_tasks();
        self.stop_cost();
    }
}

impl Side {
    pub fn reset_server(&mut self) {
        self.shortcuts = None;
        self.stop_cost();
        self.cost = None;
        self.orq.reset();
        self.on_select();
        self.reloading.clear();
        self.run_code_pending.clear();
        self.stop_pending.clear();
        self.shortcut_terms.clear();
        self.shortcut_focus.clear();
        self.shortcut_running.clear();
        self.shortcut_recheck.clear();
    }

    pub fn abort_session_tasks(&mut self) {
        if let Some(task) = self.run_task.take() { task.abort(); }
        self.project.abort();
    }

    pub fn on_select(&mut self) {
        self.abort_session_tasks();
        self.project.reset();
        self.files = None;
        self.beta_files_sig = None;
        self.beta_files_failed = None;
        self.beta_files_last = None;
        self.git = None;
    }

    pub(super) fn stop_cost(&mut self) {
        if let Some((_, task)) = self.cost_task.take() { task.abort(); }
        self.cost_gen += 1;
    }

    /// A lista que a página Atalhos leu ou gravou: o painel mostra na hora, sem reler a config.
    pub(super) fn set_shortcuts(&mut self, items: &[shortcuts::Item]) {
        self.shortcuts = Some(Ok(items.iter().filter_map(|item| Shortcut::from_item(item, None)).collect()));
    }

    pub fn shortcuts_failed(&self) -> bool { matches!(self.shortcuts, Some(Err(_))) }

    pub fn receive_config(&mut self, result: Result<Value, String>) {
        self.shortcuts = Some(result.map(|config| parse_shortcuts(
            config.pointer("/campos/shortcuts/valor").and_then(Value::as_str).unwrap_or(""))));
    }

    // Largura efetiva: nunca tira da conversa menos que CHAT_MIN; sem espaço, o painel não aparece.
    // Com abas não há barra lateral ocupando a esquerda.
    pub(super) fn fitted(&self, viewport: f32, floating: bool, sidebar_width: f32, browser: bool) -> Option<f32> {
        let room = Self::room(viewport, floating, sidebar_width);
        (room >= MIN_WIDTH).then(|| if browser {
            self.browser_width.unwrap_or((viewport * BROWSER_SHARE).round()).max(BROWSER_MIN).min(room)
        } else {
            self.preferred(small_window()).max(MIN_WIDTH).min(room)
        })
    }

    fn preferred(&self, small: bool) -> f32 { if small { self.small_width.unwrap_or(self.width.min(SMALL_WIDTH)) } else { self.width } }

    fn room(viewport: f32, floating: bool, sidebar_width: f32) -> f32 {
        viewport - sidebar_width - CHAT_MIN - if floating { FLOATING_GAPS } else { 0. }
    }
}

/// A resolução do web (`shortcuts::resolve`), reduzida ao que o painel nativo roda.
fn parse_shortcuts(raw: &str) -> Vec<Shortcut> { shortcuts::resolve(raw).iter().filter_map(|item| Shortcut::from_item(item, None)).collect() }

/// Blocos do painel: os globais e depois os do projeto (`project_key` = repositório dele), com o id do bloco e se é do
/// projeto. O id do global é a posição e o do projeto leva o id do item: o mesmo id nas duas listas não colide.
fn merged_tiles(globals: &[Shortcut], project: &[shortcuts::Item], project_key: &str) -> Vec<(String, Shortcut, bool)> {
    let globals = globals.iter().enumerate().map(|(n, s)| (format!("shortcut-{n}"), s.clone(), false));
    let own = project.iter().filter_map(|item| Some((format!("shortcut-p-{}", item.id()), Shortcut::from_item(item, Some(project_key))?, true)));
    globals.chain(own).collect()
}

/// Tokens como o painel web: milhar arredondado em "k", milhão com uma casa, menos de mil cru.
pub(super) fn tokens(n: f64) -> String {
    if n >= 1e6 { format!("{}M", trim_zero(format!("{:.1}", (n / 1e5).round() / 10.))) }
    else if n >= 1e3 { format!("{}k", (n / 1e3).round()) }
    else { format!("{}", n.round()) }
}

fn context_available(status: &StatusFields) -> Option<f64> {
    let (used, total) = (status.ctx_used?, status.ctx_total?);
    (used >= 0. && total > 0.).then(|| (total - used).max(0.))
}

/// Onde o Claude compacta sozinho e quanto falta; `None` sem ponto de compactação.
pub(super) fn compact_line(status: Option<&StatusFields>) -> Option<String> {
    let status = status?;
    let at = status.ctx_compact_at?;
    let left = at - status.ctx_used?;
    Some(if left > 0. { tr_shared("ctx_compacts_at", &[("at", &tokens(at)), ("left", &tokens(left))]) }
        else { tr_shared("ctx_compacts_soon", &[("at", &tokens(at))]) })
}

fn trim_zero(s: String) -> String { s.strip_suffix(".0").map(str::to_owned).unwrap_or(s) }

fn duration(ms: f64) -> String {
    let s = ms / 1000.;
    if s < 10. { format!("{s:.1}s") } else if s < 60. { format!("{}s", s.round()) }
    else if s < 3600. { format!("{}m{:02}s", (s / 60.).floor(), (s % 60.).floor()) }
    else { format!("{}h{:02}m", (s / 3600.).floor(), ((s % 3600.) / 60.).floor()) }
}

pub(super) fn ago(seconds: f64) -> String {
    let s = seconds.max(0.);
    if s < 60. { tr("ago_now") }
    else if s < 3600. { tr("ago_min").replace("{n}", &(s / 60.).floor().to_string()) }
    else if s < 86_400. { tr("ago_h").replace("{n}", &(s / 3600.).floor().to_string()) }
    else { tr("ago_d").replace("{n}", &(s / 86_400.).floor().to_string()) }
}

/// Tempo curto da lista ("agora", "2m", "1h", "3d"), a partir do instante da última atividade.
pub(super) fn since(at: f64) -> String {
    let s = (now_seconds() - at).max(0.);
    if s < 60. { tr("since_now") }
    else if s < 3600. { format!("{}m", (s / 60.).floor()) }
    else if s < 86_400. { format!("{}h", (s / 3600.).floor()) }
    else { format!("{}d", (s / 86_400.).floor()) }
}

pub(super) fn now_seconds() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.)
}

// A janela nativa do navegador recebe os cliques antes da GPUI. Deixe a alça fora dela.
fn browser_body() -> Div {
    div().flex_1().min_h_0().flex().flex_col().pl(px(RESIZE_WIDTH))
}

/// Aviso do painel (`.aviso` do web): alerta em âmbar, grave em vermelho.
pub(super) fn notice(text: String, serious: bool) -> Div {
    let color = if serious { theme::danger() } else { theme::warning() };
    div().flex().flex_col().gap_2().px_3().py_2().rounded(px(12.)).border_1().border_color(color.opacity(0.34)).bg(color.opacity(0.10))
        .child(div().flex().items_start().gap_2()
            .child(chrome::small_icon(IconName::Info, 15., color))
            .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::muted()).child(text)))
}

pub(super) fn notice_button(id: &'static str, label: String, serious: bool, cx: &App) -> Button {
    let color = if serious { theme::danger() } else { theme::warning() };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(color).hover(color.opacity(0.14)).active(color.opacity(0.2)))
        .xsmall().rounded_full().border_1().border_color(color.opacity(0.45)).px(px(10.))
        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(label))
}

pub(super) fn agent_label(provider: &str) -> String {
    if provider == "opencode" { return "OpenCode".into(); }
    let mut chars = provider.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// O uso da sessão em pares rótulo e valor, na ordem da grade do cartão de contexto; o que não foi medido fica fora.
pub(super) fn stats_cells(stats: &Stats) -> Vec<(String, String)> {
    let mut cells = vec![
        (tr("ctx_card_turns"), stats.turns.to_string()),
        (tr("ctx_card_calls"), stats.steps.to_string()),
        // Entrada só com o que não veio do cache: o lido do cache aparece na linha Cache.
        (tr("ctx_card_in"), format!("{} tok", tokens(stats.in_tok.saturating_sub(stats.cache_read_tok) as f64))),
        (tr("ctx_card_out"), format!("{} tok", tokens(stats.out_tok as f64))),
    ];
    if let Some(ms) = stats.llm_ms.filter(|v| *v > 0.) {
        cells.push((tr("ctx_card_llm"), duration(ms)));
        if let Some(tool) = stats.tool_ms.filter(|v| *v > 0.) { cells.push((tr("ctx_card_tools"), duration(tool))); }
    }
    if let Some(rate) = stats.tok_s.filter(|v| *v > 0.) { cells.push((tr("ctx_card_rate"), tr("stats_rate").replace("{n}", &rate.round().to_string()))); }
    // Sem "~" quando a medida veio do stream da resposta, não do transcript.
    let rate = |v: f64| tr(if stats.tok_s_exact { "stats_rate_exact" } else { "stats_rate" }).replace("{n}", &v.round().to_string());
    if let Some(v) = stats.tok_s_now.filter(|v| *v > 0.) { cells.push((tr("ctx_card_rate_now"), rate(v))); }
    if let Some(v) = stats.tok_s_recent.filter(|v| *v > 0.) { cells.push((tr("ctx_card_rate_recent"), rate(v))); }
    if let Some(ms) = stats.ttft_ms.filter(|v| *v > 0.) { cells.push((tr("ctx_card_ttft"), format!("~{}", duration(ms)))); }
    if let Some(cache) = stats.cache_pct {
        let value = if stats.cache_read_tok > 0 { format!("{} tok · {}%", tokens(stats.cache_read_tok as f64), cache.round()) } else { format!("{}%", cache.round()) };
        cells.push((tr("ctx_card_cache"), value));
    }
    cells
}

impl Hangar {
    pub(super) fn toggle_side(&mut self, cx: &mut Context<Self>) {
        self.side.open = !self.side.open;
        // Abre nas abas; o menu de ferramentas fica atrás do "+".
        self.side.menu = false;
        if !self.side.open { self.side.stop_cost(); } else { self.flush_deferred_side_loads(); }
        self.sync_activity(cx);
        cx.notify();
    }

    /// Esc com o menu à vista volta à aba de antes.
    pub(super) fn side_menu_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.side.open || !self.side_menu_shown() { return false; }
        self.side.menu = false;
        self.sync_activity(cx);
        cx.notify();
        true
    }

    pub(super) fn drag_side(&mut self, x: f32, pressed: bool, cx: &mut Context<Self>) {
        let Some((start_x, start_width, room)) = self.side.drag else { return; };
        if !pressed { return self.end_drag(cx); }
        let wanted = start_width + start_x - x;
        // Preso ao espaço de agora: arrastar além dele não acumula largura que depois teria de ser desfeita.
        if self.side_browser() { self.side.browser_width = Some(wanted.clamp(BROWSER_MIN.min(room), room.max(MIN_WIDTH))); }
        else {
            let floor = if self.linked_tab_shown().is_some() { LINKED_MIN.min(room) } else { MIN_WIDTH };
            let width = wanted.clamp(floor.max(MIN_WIDTH), room.max(MIN_WIDTH));
            if small_window() { self.side.small_width = Some(width); } else { self.side.width = width; }
        }
        self.notify_areas(panes::AreaSet::SIDE | panes::AreaSet::TOP, cx);
    }

    pub(super) fn side_dragging(&self) -> bool { self.side.drag.is_some() }

    pub(super) fn finish_side_drag(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some((start, _, _)) = self.side.drag else { return };
        if x == start {
            // A janela pode ter limitado a largura visível sem mudar a preferência.
            let saved = appearance::get();
            (self.side.width, self.side.browser_width) = (saved.side_width, saved.side_browser_width);
        } else {
            self.drag_side(x, true, cx);
        }
        self.end_drag(cx);
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.side.drag.take().is_none() { return; }
        // Grava só ao soltar: durante o arrasto a largura vive no `Side`.
        let mut next = appearance::get();
        (next.side_width, next.side_browser_width) = (self.side.width, self.side.browser_width);
        self.apply_appearance(next, true, cx);
    }

    // Custo do Codex: só com o painel visível e a sessão aberta; troca de sessão cancela a leitura em curso.
    fn sync_cost(&mut self, visible: bool) {
        let want = self.selected_key().filter(|_| !self.window_tray.hidden && visible && self.provider().0 == "codex" && self.chat_online && !self.open_read_only());
        if self.side.cost_task.as_ref().map(|(key, _)| key) == want.as_ref() { return; }
        self.side.stop_cost();
        let (Some(key), Some(api)) = (want, self.session_api()) else { return; };
        if self.side.cost.as_ref().is_some_and(|(owner, ..)| owner != &key) { self.side.cost = None; }
        let (connection, tx, generation, name) = (self.connection, self.tx.clone(), self.side.cost_gen, key.name.clone());
        let owner = key.clone();
        let task = self.runtime.spawn(async move {
            loop {
                let result = api.read(&name, &["cost"], &[], 25).await;
                if tx.send(Envelope { connection, selection: None, payload: Payload::Reply(owner.clone(), Reply::Cost(generation), result) }).await.is_err() { return; }
                tokio::time::sleep(Duration::from_secs(COST_EVERY)).await;
            }
        });
        self.side.cost_task = Some((key, task));
    }

    pub(super) fn load_files(&mut self, cx: &mut Context<Self>) { self.read_files(false, cx); }

    /// As filhas ligadas da sessão, na mesma máquina, por nome.
    fn linked_children(&self, key: &SessionKey) -> Vec<&SessionInfo> {
        let (sessions, subagents) = (self.sessions_of(&key.server), self.linked.of(&key.server));
        super::sidebar::close_children_of(&[(key.server.as_str(), sessions), (key.server.as_str(), subagents)], &super::sidebar::Target::new(&key.server, &key.name))
            .into_iter().filter_map(|kid| sessions.iter().chain(subagents).find(|s| s.name == kid.name)).collect()
    }

    /// O clique numa linha de repositório: o da janela de Git da sessão (`panel`) abre ela; outro, a de pasta, quando ele
    /// está neste disco.
    fn open_repo(&mut self, row: &RepoRow, panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        if panel { self.open_git_panel(window, cx); return; }
        if !row.local { return; }
        super::git::open_folder_git(row.root.clone().into(), row.name.clone(), self.runtime.clone(), |_, _| {}, window, cx);
    }

    /// Lê a lista de arquivos alterados; diz se a leitura começou. A automática (conversa nova) só atualiza a lista.
    fn read_files(&mut self, auto: bool, cx: &mut Context<Self>) -> bool {
        if self.open_read_only() { return false; }
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return false; };
        self.side.files = Some((key.clone(), None));
        self.side.files_auto = auto;
        self.side.files_partial = None;
        // A pedida pela pessoa mostra o próprio resultado.
        if !auto { self.side.beta_files_failed = None; }
        self.side.files_gen += 1;
        let generation = self.side.files_gen;
        let (connection, tx) = (self.connection, self.tx.clone());
        let children: Vec<String> = self.linked_children(&key).into_iter().map(|s| s.name.clone()).collect();
        let here = api.is_loopback();
        self.runtime.spawn(async move {
            let reply = |result| Envelope { connection, selection: None, payload: Payload::Reply(key.clone(), Reply::GitFiles(generation), result) };
            let own = match api.read(&key.name, &["git", "repos"], &[], 30).await {
                Ok(own) => own,
                Err(error) => { let _ = tx.send(reply(Err(error))).await; return; }
            };
            // A lista da sessão não espera a filha mais lenta: sai já, com as linhas anteriores das filhas.
            if !children.is_empty() { let _ = tx.send(reply(Ok(json!({"own": own, "here": here})))).await; }
            let reads = children.iter().map(|name| api.read(name, &["git", "repos"], &[], 30));
            let kids: Vec<Value> = children.iter().zip(futures::future::join_all(reads).await).map(|(name, read)| match read {
                Ok(value) => json!([name, value]),
                Err(error) => json!([name, null, format!("{} {}", error.status.map_or_else(|| "sem resposta".to_owned(), |s| s.to_string()), error.detail)]),
            }).collect();
            let _ = tx.send(reply(Ok(json!({"own": own, "children": kids, "here": here})))).await;
        });
        cx.notify();
        true
    }

    /// Atalhos do projeto da sessão aberta: lidos ao escolher a sessão e ao abrir a página Atalhos.
    pub(super) fn load_project_shortcuts(&mut self) {
        if self.open_read_only() { return; }
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        let project = &mut self.side.project;
        if project.owner.as_ref() != Some(&key) { project.reset(); project.owner = Some(key.clone()); }
        else { project.abort(); }
        let seq = project.list.start();
        let (connection, tx) = (self.connection, self.tx.clone());
        project.task = Some(self.runtime.spawn(async move {
            let result = api.read(&key.name, &["project-shortcuts"], &[], 15).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::ProjectShortcuts(seq), result) }).await;
        }));
    }

    pub(super) fn prefill(&mut self, text: &str, protect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.composer.read(cx).value().to_string();
        if protect && !current.trim().is_empty() && current != text {
            self.confirm = Some(Confirm::Prefill(text.to_owned()));
            cx.notify();
            return;
        }
        self.composer.update(cx, |input, cx| { input.set_value(text.to_owned(), window, cx); input.focus(window, cx); });
        cx.notify();
    }

    pub(super) fn run_shortcut(&mut self, shortcut: Shortcut, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        // Credencial e confirmação são de rodar: com terminal vivo o clique abre a pergunta dele ou o encerra. Quem
        // confirmou pediu para rodar, então um terminal que surgiu com o diálogo aberto não é parado.
        if let Shortcut::Shell { key: term_key, hangar, .. } = &shortcut {
            if let Some(asking) = self.asking_term(&key.server, term_key, *hangar, &key.name) {
                self.open_question(&key.server, &asking.owner, &asking.term.id, window, cx);
                return;
            }
        }
        if !confirmed {
            if let Some(term) = hangar_live::running_term(&self.live_for(&key.server), &key.name, &shortcut) {
                self.stop_shortcut(key, shortcut.label(), term);
                cx.notify();
                return;
            }
        }
        if let Some(name) = shortcut.missing_secret() {
            self.action_feedback.insert(key, (tr("shortcut_secret_missing").replace("{name}", &name), true));
            cx.notify();
            return;
        }
        if shortcut.confirm() && !confirmed {
            self.confirm = Some(Confirm::Shortcut(shortcut.label(), shortcut));
            cx.notify();
            return;
        }
        match shortcut {
            Shortcut::Attach => self.pick_files(cx),
            Shortcut::Run => self.open_run(window, cx),
            Shortcut::Terminal => self.show_terminal(window, cx),
            Shortcut::Browser => self.open_browser(window, cx),
            Shortcut::External => self.open_external_terminal(window, cx),
            Shortcut::Mode => if let Some(target) = self.selected_target() { self.confirm_mode(target, window, cx) },
            Shortcut::Send { text, direct: false, .. } => self.prefill(&text, true, window, cx),
            Shortcut::Send { text, .. } => {
                if !self.can_send() || self.delivery.pending(&key) || self.uploading.contains_key(&key) {
                    self.action_feedback.insert(key, (tr("shortcut_busy"), true));
                } else {
                    let known = self.known_event_ids();
                    if self.deliver(key.clone(), text.clone(), String::new(), false, known, None, cx) {
                        self.delivery.mark_history(&key, text);
                    }
                }
            }
            // Sempre pelo backend, também com a sessão nesta máquina: é ele quem cria o terminal escondido que vira
            // aba do painel, onde dá pra ver a saída e fechar o programa.
            Shortcut::Shell { label, command, pasta, key: shortcut_key, hangar, home, ask, .. } => {
                let Some(api) = self.api_for(&key.server) else { return; };
                self.action_feedback.insert(key.clone(), (tr("shortcut_started").replace("{label}", &label), false));
                let (connection, tx) = (self.connection, self.tx.clone());
                let mut body = json!({"command": command, "label": label, "ask": ask, "key": shortcut_key});
                if let Some(pasta) = pasta { body["pasta"] = json!(pasta); }
                if hangar { body["runs_in"] = json!("hangar"); body["home"] = json!(home); }
                self.runtime.spawn(async move {
                    let result = api.act(&key.name, &["shortcut-shell"], Some(body), false, 30).await;
                    let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::Shell(label, hangar), result) }).await;
                });
            }
        }
        cx.notify();
    }

    /// Fecha o terminal do atalho: No Hangar pela cópia do servidor; na sessão, pelo terminal dela.
    fn stop_shortcut(&mut self, key: SessionKey, label: String, term: super::terminal::LiveTerm) {
        let Some(api) = self.api_for(&key.server) else {
            self.action_feedback.insert(key, (tr("term_disconnected"), true));
            return;
        };
        let id = term.term.id.clone();
        if !self.side.stop_pending.insert(id.clone()) { return; }
        self.action_feedback.insert(key.clone(), (tr("shortcut_stopping").replace("{label}", &label), false));
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = if term.owner.is_empty() {
                api.server_send(reqwest::Method::POST, &["hangar-terminals", &id, "close"], None, 20).await
            } else {
                api.act(&key.name, &["shortcut-terminals", &id, "close"], None, false, 15).await
            };
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::ShellStopped(label, id), result) }).await;
        });
    }

    pub(super) fn run_code_command(&mut self, code: String, language: Option<String>, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        let command = code.trim();
        if command.is_empty() || command.len() > 4096 || command.contains('\0') {
            self.action_feedback.insert(key, (tr("code_run_invalid"), true));
            cx.notify();
            return;
        }
        if !self.side.run_code_pending.insert(key.clone()) { return; }
        let Some(api) = self.api_for(&key.server) else {
            self.side.run_code_pending.remove(&key);
            self.action_feedback.insert(key, (tr("term_disconnected"), true));
            cx.notify();
            return;
        };
        self.action_feedback.insert(key.clone(), (tr("code_run_starting"), false));
        let (connection, tx) = (self.connection, self.tx.clone());
        let request_key = format!("run-code:{}", servers::new_id());
        let body = json!({"command": command, "language": language, "key": request_key.clone()});
        self.runtime.spawn(async move {
            let result = api.act(&key.name, &["run-code"], Some(body), false, 30).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::RunCode(request_key), result) }).await;
        });
        cx.notify();
    }

    pub(super) fn reload_allowed(&self) -> bool {
        let reloading = self.selected_key().is_none_or(|key| self.side.reloading.contains(&key));
        reload_ready(self.chat_online, &self.chat.state.state, self.chat.state.problema.as_deref(), reloading)
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.reload_allowed() { cx.notify(); return; }
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        self.side.reloading.insert(key.clone());
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.act(&key.name, &["recarregar"], None, false, crate::api::REOPEN_SECONDS).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::Reload, result) }).await;
        });
        cx.notify();
    }

    pub(super) fn read_failure(error: &Failure) -> String {
        if error.uncertain && error.status.is_none() { tr("network_error") } else { Self::fetch_failure(error) }
    }

    pub(super) fn receive_reply(&mut self, key: SessionKey, reply: Reply, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Cost(generation) => {
                if generation != self.side.cost_gen { return; }
                let previous = self.side.cost.take().filter(|(owner, ..)| owner == &key).and_then(|(_, cost, _)| cost);
                self.side.cost = Some(match result {
                    Ok(value) => (key, Some(Cost {
                        usd: value.get("cost_usd").and_then(Value::as_f64),
                        has_usage: value.get("has_usage").and_then(Value::as_bool).unwrap_or(false),
                        missing: value.get("missing_models").and_then(Value::as_array)
                            .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
                    }), None),
                    Err(error) => (key, previous, Some(Self::failure(&error))),
                });
            }
            Reply::OrqPanel(generation) => self.receive_orq_panel(generation, key, result),
            Reply::GitFiles(generation) => {
                if generation != self.side.files_gen { return; }
                // Servidor sem a rota (versão anterior): fica o repositório da pasta, pelas contagens da linha da sessão.
                let older = matches!(&result, Err(error) if error.status == Some(404));
                let fallback = older.then(|| self.session_named(&key.server, &key.name).and_then(repo_of_session)).flatten();
                let result = if older { Ok(Value::Null) } else { result };
                let partial = !older && matches!(&result, Ok(value) if value.get("children").is_none());
                let previous = self.side.beta_files_last.as_ref().filter(|(owner, _)| *owner == key).map(|(_, list)| list.rows.clone()).unwrap_or_default();
                let mut child_failure = None;
                let Some((owner, slot)) = self.side.files.as_mut() else { return; };
                if owner != &key { return; }
                self.side.files_partial = partial.then(std::time::Instant::now);
                *slot = Some(result.map_err(|error| Self::failure(&error)).map(|value| {
                    if older {
                        let changed = fallback.as_ref().is_some_and(|row| row.files + row.added + row.removed + row.ahead > 0);
                        return RepoList { rows: fallback.clone().filter(|_| changed).into_iter().collect(), primary: fallback };
                    }
                    let here = value["here"].as_bool().unwrap_or(false);
                    let (children, failure) = child_rows(&value, &previous, here);
                    child_failure = failure;
                    RepoList { rows: merge_repos(parse_repos(&value["own"], here), children), primary: value["own"].get("primary").and_then(|row| parse_repo(row, here)) }
                }));
                // A lista boa fica guardada para a conversa nova mostrar enquanto relê; a falha da leitura automática não
                // é ação da pessoa: vai ao log, e a lista anterior continua à vista (sem lista, a falha aparece).
                // A filha que falhou fica com as linhas anteriores e relê no prazo, sem aviso: a lista boa está à vista.
                let failure = match slot.clone() {
                    Some(Ok(files)) => {
                        self.side.beta_files_last = Some((key.clone(), files));
                        child_failure
                    }
                    Some(Err(reason)) if self.side.files_auto => Some(reason),
                    _ => None,
                };
                match failure {
                    // A parcial não diz das filhas: a falha anterior continua valendo até a resposta delas.
                    None if partial => {}
                    None => self.side.beta_files_failed = None,
                    Some(reason) => {
                        // Uma linha por motivo: a nova tentativa a cada prazo não enche o log.
                        if self.side.beta_files_failed.as_ref().is_none_or(|(owner, _, old)| *owner != key || *old != reason) {
                            crate::log_line(&format!("painel: leitura dos repositórios alterados falhou: {reason}"));
                        }
                        self.side.beta_files_failed = Some((key.clone(), std::time::Instant::now(), reason));
                        // Sem nada mudando na sessão não haveria outro desenho para tentar de novo.
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(BETA_FILES_RETRY).await;
                            let _ = this.update(cx, |_, cx| cx.notify());
                        }).detach();
                    }
                }
            }
            Reply::ShellStopped(label, id) => {
                self.side.stop_pending.remove(&id);
                self.refresh_shortcut_terms(&key.name);
                // Só estes códigos dizem que o terminal já saiu; outra falha o deixa vivo e sempre aparece.
                match result {
                    Err(error) if !matches!(error.code.as_deref(), Some("erro_shortcut_terminal_inexistente" | "erro_hangar_terminal_inexistente")) => { self.action_feedback.insert(key, (format!("{label}: {}", Self::failure(&error)), true)); }
                    _ => {
                        let stopping = tr("shortcut_stopping").replace("{label}", &label);
                        if self.action_feedback.get(&key).is_some_and(|(text, _)| *text == stopping) { self.action_feedback.remove(&key); }
                    }
                }
            }
            Reply::Shell(label, hangar) => {
                // A aba do terminal vai pra frente (sem abrir o painel); a que falhou também, com a saída inteira.
                let terminal = result.as_ref().ok().and_then(|value| value.pointer("/terminal/id")).and_then(Value::as_str).map(str::to_owned);
                if hangar {
                    self.receive_hangar_shell(key, label, terminal, result, window, cx);
                    return;
                }
                // Só o 422 deixa terminal para trás; sem ele, a aba "mais nova" seria a de outro atalho.
                let failed_with_terminal = result.as_ref().err().is_some_and(|error| error.status == Some(422));
                if terminal.is_some() || failed_with_terminal {
                    self.side.shortcut_focus.insert(key.name.clone(), terminal.clone().unwrap_or_default());
                }
                self.refresh_shortcut_terms(&key.name);
                let note = match result {
                    Ok(_) => {
                        let text = tr("shortcut_launched").replace("{label}", &label);
                        if let Some(id) = terminal { self.side.shortcut_running.insert(key.name.clone(), (id, text.clone())); }
                        (text, false)
                    }
                    Err(error) if matches!(error.status, Some(404 | 405)) => (tr("shortcut_shell_unsupported"), true),
                    Err(error) => (format!("{label}: {}", Self::failure(&error)), true),
                };
                self.action_feedback.insert(key, note);
            }
            Reply::RunCode(request_key) => {
                self.side.run_code_pending.remove(&key);
                let may_have_terminal = result.is_ok() || result.as_ref().err().is_some_and(|error| error.status == Some(422) || error.status.is_some_and(|status| status >= 500) || error.uncertain);
                if may_have_terminal && self.selected_key().as_ref() == Some(&key) {
                    self.read_run_code_terms(key.clone(), request_key, 0);
                }
                let note = match result {
                    Ok(_) => (tr("code_run_started"), false),
                    Err(error) if error.status == Some(404) => (tr("code_run_update_server"), true),
                    Err(error) => (Self::failure(&error), true),
                };
                self.action_feedback.insert(key, note);
            }
            Reply::RunState => self.receive_run_state(key, result),
            Reply::ProjectShortcuts(seq) => {
                let project = &mut self.side.project;
                if project.owner.as_ref() != Some(&key) { return; }
                project.list.finish(seq, result.map(|value| Project::parse(&value)).map_err(|error| Self::read_failure(&error)));
            }
            Reply::ProjectSaved(seq) => self.receive_project_saved(key, seq, result, window, cx),
            Reply::Reload => {
                self.side.reloading.remove(&key);
                let note = match result {
                    Ok(value) => super::controls::reopen_warnings(&value).map_or_else(|| (tr("reload_sent"), false), |w| (w, true)),
                    Err(error) => (Self::failure(&error), true),
                };
                self.action_feedback.insert(key, note);
            }
            other => self.receive_control(key, other, result, window, cx),
        }
    }

    fn loop_text(&self) -> Option<String> {
        let state = &self.chat.state;
        let session = self.selected.as_ref()?;
        let status = state.loop_status.clone().or_else(|| session.loop_status.clone())?;
        let iter = state.loop_iter.or(session.loop_iter);
        let max = state.loop_max.or(session.loop_max);
        let count = match (iter, max) { (Some(i), Some(m)) => format!(" {i}/{m}"), (Some(i), None) => format!(" {i}"), _ => String::new() };
        let known = ["running", "paused_awaiting", "done_claimed", "done", "stopped", "exhausted", "failed"];
        let label = if known.contains(&status.as_str()) { tr(&format!("loop_{status}")) } else { status };
        Some(format!("{}{count} · {label}", tr("loop")))
    }

    fn render_context(&self, status: Option<&StatusFields>, width: f32) -> AnyElement {
        let classic = theme::classic();
        let beta = appearance::conversation_beta();
        if classic && beta {
            return classic::usage(status).children(self.limited_line().map(|line| line.mt(px(10.)).text_size(px(12.5)))).into_any_element();
        }
        if beta {
            let pct = status.and_then(|s| s.ctx_pct);
            let level = status.and_then(chrome::ContextLevel::of);
            let pct_color = chrome::level_text(level, theme::text());
            let compacts = compact_line(status);
            let used = status.and_then(|s| s.ctx_used).map(tokens);
            let total = status.and_then(|s| s.ctx_total).map(tokens);
            let number = div().flex_shrink_0().whitespace_nowrap().text_size(px(22.)).line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD).text_color(pct_color)
                .child(pct.map(|p| format!("{}%", p.round())).unwrap_or_else(|| "—".into()));
            let caption = used.zip(total).map(|(used, total)| {
                let available = status.and_then(context_available).map(|n| tr("side_context_available").replace("{tokens}", &tokens(n)));
                div().mt(px(6.)).flex().flex_wrap().items_baseline().justify_between().gap(px(6.)).text_color(theme::muted())
                    .child(div().flex().items_baseline().flex_wrap().gap(px(4.)).text_size(px(13.5))
                        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(used))
                        .child(tr("beta_side_ctx_of")).child(total).child(tr("beta_side_ctx_tokens")))
                    .when_some(available, |el, text| el.child(div().text_size(px(12.5)).child(text)))
            });
            let before = theme::before_themes();
            // Só a marca de compactação muda a cor da barra.
            let marked = level.filter(|l| l.compact.is_some());
            let bar = div().relative().mt(px(12.)).h(px(6.)).w_full().rounded(px(3.))
                .map(|el| if before { el.bg(theme::border_strong()) } else { el.bg(theme::inset()).border_1().border_color(theme::border()) })
                .child(div().h_full().rounded(px(if before { 3. } else { 2. })).bg(marked.map_or_else(theme::accent, |l| l.color())).w(relative((pct.unwrap_or(0.).clamp(0., 100.) / 100.) as f32)))
                .children(marked.and_then(|l| l.compact).map(chrome::compact_tick));
            return div().flex().flex_col()
                .child(div().flex().items_center().justify_between().gap(px(8.)).child(beta_title(tr("side_context_usage")).mb_0()).child(number))
                .children(caption).child(bar)
                .children(compacts.map(|text| div().mt(px(8.)).text_size(px(12.5)).text_color(theme::muted()).child(text)))
                .children(self.limited_line().map(|line| line.mt(px(10.)).text_size(px(12.5))))
                .into_any_element();
        }
        let cost = if self.provider().0 == "codex" {
            let owned = self.selected_key().and_then(|key| self.side.cost.as_ref().filter(|(owner, ..)| owner == &key));
            match owned {
                None => Some((tr("side_cost_loading"), None)),
                Some((_, Some(c), error)) => {
                    let value = match c.usd { Some(usd) => self.money(usd), None => "—".into() };
                    let note = if !c.has_usage { Some(tr("side_cost_no_usage")) }
                        else if !c.missing.is_empty() { Some(tr("side_cost_missing").replace("{models}", &c.missing.join(", "))) }
                        else { Some(tr("side_cost_estimate")) };
                    Some((value, error.clone().map(|e| tr("side_cost_stale").replace("{reason}", &e)).or(note)))
                }
                Some((_, None, error)) => Some(("—".into(), error.clone())),
            }
        } else { status.and_then(|s| s.cost_usd).map(|usd| (self.money(usd), Some(tr("side_cost_session")))) };
        let mut line = Vec::new();
        if self.chat.state.state != "working" {
            if let Some(at) = self.selected.as_ref().and_then(|s| s.last_activity) { line.push((tr("side_idle_for").replace("{t}", &ago(now_seconds() - at)), false)); }
        }
        let (tin, tout) = (status.and_then(|s| s.turn_in), status.and_then(|s| s.turn_out));
        if tin.is_some() || tout.is_some() {
            line.push((tr("side_last_turn_line").replace("{in}", &tokens(tin.unwrap_or(0.))).replace("{out}", &tout.map(tokens).unwrap_or_else(|| "—".into())), true));
        }
        let narrow = width <= 380.;
        let cost = cost.map(|(value, note)| div().flex_shrink_0().flex().flex_col().items_end()
            .child(div().whitespace_nowrap().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(value))
            .when_some(note, |el, note| el.child(div().max_w(px(180.)).truncate().text_size(px(11.)).text_color(theme::faint()).child(note))));
        let mut body = if classic {
            classic::usage(status).children(cost.map(|cost| cost.mt_2()))
        } else {
            Self::context_summary(status, narrow, cost)
        };
        if !line.is_empty() {
            let texts = line.into_iter().map(|(text, mono)| div().min_w_0().when(!narrow, |el| el.truncate()).when(mono, |el| el.font_family(crate::theme::MONO)).child(text));
            body = body.child(div().mt_2().flex().text_size(px(11.)).text_color(theme::faint())
                .map(|el| if narrow { el.flex_col().gap(px(2.)) } else { el.items_baseline().justify_between().gap_2() })
                .children(texts));
        }
        body = body.children(self.render_limits(status).map(|limits| div().mt_4().child(limits)));
        body.into_any_element()
    }

    fn context_summary(status: Option<&StatusFields>, narrow: bool, cost: Option<Div>) -> Div {
        let pct = status.and_then(|s| s.ctx_pct);
        let level = status.and_then(chrome::ContextLevel::of);
        let pct_color = chrome::level_text(level, theme::text());
        let compacts = compact_line(status);
        let used = status.and_then(|s| s.ctx_used).map(tokens);
        let total = status.and_then(|s| s.ctx_total).map(tokens);
        let window_text = match (used, total) {
            (Some(u), Some(t)) => tr("side_ctx_of").replace("{used}", &u).replace("{total}", &t),
            (None, Some(t)) => t,
            _ => String::new(),
        };
        let big = 44.;
        let number = div().flex_shrink_0().whitespace_nowrap().text_size(px(big)).line_height(px(big)).font_weight(FontWeight::SEMIBOLD).text_color(pct_color)
            .child(pct.map(|p| format!("{}%", p.round())).unwrap_or_else(|| "—".into()));
        let caption = div().min_w_0().flex().items_baseline().when(narrow, |el| el.flex_wrap()).text_xs().text_color(theme::faint())
            .child(div().flex_shrink_0().whitespace_nowrap().child(tr("side_ctx_label")))
            .when(!window_text.is_empty(), |el| el.child(div().min_w_0().when(!narrow, |el| el.truncate()).font_family(crate::theme::MONO).child(format!("\u{a0}· {window_text}"))));
        let top = if narrow {
            div().mb_2().flex().flex_col().gap(px(2.))
                .child(div().flex().items_start().justify_between().gap_2().child(number).children(cost))
                .child(caption)
        } else {
            div().mb_2().flex().items_end().justify_between().gap_3()
                .child(div().min_w_0().flex().items_baseline().gap_2().child(number).child(caption))
                .children(cost)
        };
        let body = div().flex().flex_col().child(top);
        match level {
            Some(level) => body.child(div().mt_3().child(chrome::context_meter(level)))
                .children(compacts.map(|text| div().mt_2().text_size(px(11.)).text_color(theme::faint()).child(text))),
            None => body.child(div().mt(px(3.)).text_xs().text_color(theme::faint()).child(tr("side_ctx_unknown"))),
        }
    }

    /// Aviso do contexto cheio, no molde de `.aviso` do web: borda e fundo de alerta, texto e botão em pílula.
    fn render_ctx_warning(&self, status: Option<&StatusFields>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.provider().0, "claude" | "codex") { return None; }
        let status = status?;
        let (label, serious) = if theme::classic() {
            classic::usage_notice(status)?
        } else {
            let pct = status.ctx_pct.filter(|p| *p >= 60.)?;
            if pct >= 85. { ("side_ctx_serious", true) } else { ("side_ctx_attention", false) }
        };
        Some(notice(tr(label), serious)
            .child(div().flex().child(notice_button("side-compact", tr("side_compact"), serious, cx)
                .on_click(cx.listener(|this, _, window, cx| this.fill_command("compact", true, window, cx)))))
            .into_any_element())
    }

    /// "Limite até {reset}" quando a sessão bateu o limite de uso.
    fn limited_line(&self) -> Option<Div> {
        // Antes do primeiro `state` da conversa vale o que a lista de sessões diz.
        let limited = if self.chat.state.state.is_empty() { self.selected.as_ref().and_then(|s| s.limited) == Some(true) } else { self.chat.state.limited };
        if !limited { return None; }
        let reset = self.chat.state.limit_reset.clone().or_else(|| self.selected.as_ref().and_then(|s| s.limit_reset.clone()));
        Some(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::limited())
            .child(reset.map(|r| tr("side_limited_until").replace("{reset}", &r)).unwrap_or_else(|| tr("side_limited"))))
    }

    fn render_limits(&self, status: Option<&StatusFields>) -> Option<AnyElement> {
        let limited = self.limited_line();
        let windows: Vec<(String, f64, Option<String>)> = status.map(|s| [
            (tr("limit_5h"), s.five_hour_pct, s.five_hour_reset.clone()),
            (tr("side_limit_7d"), s.weekly_pct, s.weekly_reset.clone()),
            (tr("limit_30d"), s.monthly_pct, s.monthly_reset.clone()),
        ].into_iter().filter_map(|(label, pct, reset)| Some((label, pct?, reset))).collect()).unwrap_or_default();
        if limited.is_none() && windows.is_empty() { return None; }
        // `RateChips variant="bars"` do web: janelas lado a lado (quebram quando a coluna estreita), rótulo mono calmo
        // à esquerda e número forte à direita, trilho de 4 px e "reseta" embaixo; o aviso de limite vem depois.
        Some(div().flex().flex_col().gap_2()
            .child(div().flex().flex_wrap().gap_3()
                .children(windows.into_iter().map(|(label, pct, reset)| {
                    let tone = if pct >= 90. { theme::danger() } else if pct >= 70. { theme::warning() } else { theme::text() };
                    div().flex_grow(1.).flex_basis(px(118.)).min_w_0().flex().flex_col()
                        .child(div().flex().justify_between().gap_2().text_xs().font_family(crate::theme::MONO)
                            .child(div().text_color(theme::faint()).child(label))
                            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(tone).child(format!("{}%", pct.round()))))
                        .child(div().mt(px(6.)).child(chrome::meter(pct)))
                        .when_some(reset, |el, r| el.child(div().mt(px(3.)).text_size(px(11.)).text_color(theme::faint()).truncate().child(tr("side_resets").replace("{reset}", &r))))
                })))
            .children(limited)
            .into_any_element())
    }

    fn render_project(&mut self, status: Option<&StatusFields>, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.selected.clone()?;
        let key = self.selected_key()?;
        let repo = status.and_then(|s| s.repo.clone());
        let no_repo = repo.is_none() && session.git_dirty.is_none() && session.git_added.is_none();
        // Fora de repositório a sessão ainda pode ter escrito num, ou ter filhas que escreveram: a conversa nova lê.
        if appearance::conversation_beta() { return self.render_beta_project(&session, key, no_repo, width, cx); }
        if no_repo { return None; }
        // Desligada a conversa nova, a lista que ela leu sozinha não vira a lista aberta pelo botão.
        if self.side.beta_files_sig.take().is_some() { self.side.files = None; }
        let mut body = div().flex().flex_col().gap_2().child(if theme::classic() {
            let list = self.side.files.as_ref().filter(|(owner, _)| owner == &key).and_then(|(_, slot)| slot.as_ref()?.as_ref().ok());
            match list {
                Some(list) => beta_count_title(tr("side_repositories"), list.visible().len()),
                None => beta_title(tr("side_repository")).mb_0(),
            }
        } else { chrome::section_label(tr("side_repository")) });
        if let Some(repo) = repo {
            let branch = status.and_then(|s| s.branch.clone()).unwrap_or_default();
            let dirty = status.and_then(|s| s.dirty) == Some(true);
            body = body.child(div().flex().items_center().gap_1().min_w_0().text_xs().font_family(crate::theme::MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted())
                .child(div().min_w_0().truncate().child(format!("{repo} · {branch}")))
                .when(dirty, |el| el.child(div().text_color(theme::warning()).child("*"))));
        }
        let changes = match (session.git_added, session.git_removed) {
            (Some(a), Some(r)) if a + r > 0 => div().flex().gap_2().text_xs()
                .child(div().font_family(crate::theme::MONO).text_color(theme::success()).child(format!("+{a}")))
                .child(div().font_family(crate::theme::MONO).text_color(theme::danger()).child(format!("−{r}")))
                .child(div().text_color(theme::faint()).child(tr("side_changes_tree"))).into_any_element(),
            _ if session.git_dirty.is_some_and(|n| n > 0) => div().text_xs().text_color(theme::faint()).child(tr("side_changes_local")).into_any_element(),
            _ => div().text_xs().text_color(theme::faint()).child(if session.git_dirty.is_some() { tr("side_changes_none") } else { String::new() }).into_any_element(),
        };
        body = body.child(changes);
        let open = self.side.files.as_ref().is_some_and(|(owner, _)| owner == &key);
        body = body.child(div().flex().gap_1()
            .child(Button::new("side-files").xsmall().ghost().selected(open).label(tr(if open { "side_files_reload" } else { "side_files" }))
                .on_click(cx.listener(|this, _, _, cx| this.load_files(cx))))
            .when(open, |el| el.child(Button::new("side-files-close").xsmall().ghost().label(tr("close"))
                .on_click(cx.listener(|this, _, _, cx| { this.side.files = None; cx.notify(); })))));
        if open {
            let listing = match self.side.files.as_ref().and_then(|(_, slot)| slot.as_ref()) {
                None => div().text_xs().text_color(theme::muted()).child(tr("side_files_loading")).into_any_element(),
                Some(Err(reason)) => div().text_xs().text_color(theme::warning()).child(reason.clone()).into_any_element(),
                Some(Ok(list)) if list.rows.is_empty() && list.primary.is_none() => div().text_xs().text_color(theme::muted()).child(tr("side_files_empty")).into_any_element(),
                Some(Ok(list)) => self.repo_rows(list, width, cx),
            };
            body = body.child(listing);
        }
        Some(body.into_any_element())
    }

    /// Assinatura que pede releitura dos repositórios: as contagens, a branch e o fim de turno da sessão e das filhas
    /// (um commit só muda o "à frente", e a escrita fora da pasta só aparece no fim do turno).
    fn repos_sig(&self, session: &SessionInfo, key: &SessionKey) -> String {
        let one = |s: &SessionInfo| {
            let turn_end = (s.state != "working").then_some(s.last_activity).flatten();
            format!("{}:{:?}/{:?}/{:?}/{:?}/{:?}/{:?}/{:?}", s.name, s.git_added, s.git_removed, s.git_dirty, s.branch, s.git_ahead, s.git_behind, turn_end)
        };
        let kids = self.linked_children(key).into_iter().map(one);
        std::iter::once(one(session)).chain(kids).collect::<Vec<_>>().join("|")
    }

    /// Conversa nova: os repositórios que a sessão e as filhas ligadas alteraram, relidos sozinhos quando as contagens
    /// mudam; o clique abre a janela de Git do repositório.
    fn render_beta_project(&mut self, session: &SessionInfo, key: SessionKey, no_repo: bool, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sig = self.repos_sig(session, &key);
        let failed = self.side.beta_files_failed.as_ref().filter(|(owner, ..)| *owner == key);
        let stale = self.side.beta_files_sig.as_ref().is_none_or(|(owner, old)| *owner != key || *old != sig)
            || failed.is_some_and(|(_, at, _)| at.elapsed() >= BETA_FILES_RETRY);
        // Uma leitura por vez: a nova trocaria a geração e a resposta da pedida pela pessoa se perderia; a assinatura
        // que mudou no meio lê quando esta chegar.
        let partial = self.side.files_partial.is_some_and(|at| at.elapsed() < FILES_CHILDREN_WAIT);
        let in_flight = self.side.files.as_ref().is_some_and(|(owner, slot)| *owner == key && (slot.is_none() || partial));
        // A assinatura só vale quando a leitura começou: sem conexão agora, a próxima vez tenta de novo.
        if stale && !in_flight && self.read_files(true, cx) { self.side.beta_files_sig = Some((key.clone(), sig)); }
        let list = self.side.beta_files_last.as_ref().filter(|(owner, _)| owner == &key).map(|(_, list)| list.clone());
        // Sem pasta em repositório a seção só existe com repositório alterado; leitura e falha ficam fora da vista.
        if no_repo && list.as_ref().is_none_or(|list| list.rows.is_empty()) { return None; }
        let slot = self.side.files.as_ref().filter(|(owner, _)| owner == &key).map(|(_, slot)| slot);
        // A falha da pedida pela pessoa aparece sempre; a da automática só sem lista boa à vista, e continua à vista
        // enquanto ela relê, para não piscar.
        let failure = match slot {
            Some(Some(Err(reason))) if !self.side.files_auto => Some(reason.clone()),
            _ if list.is_none() => self.side.beta_files_failed.as_ref().filter(|(owner, ..)| *owner == key).map(|(.., reason)| reason.clone()),
            _ => None,
        };
        let loading = (list.is_none() && failure.is_none() && matches!(slot, Some(None)))
            .then(|| div().mt(px(8.)).text_size(px(12.5)).text_color(theme::muted()).child(tr("side_files_loading")));
        let reload = chrome::icon_button("side-files-reload", IconName::RefreshCw, tr("side_files_reload"), cx)
            .on_click(cx.listener(|this, _, _, cx| this.load_files(cx)));
        let failure = failure.map(|reason| div().mt(px(8.)).flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::warning())
            .child(div().flex_1().min_w_0().child(reason))
            .child(Button::new("side-files-retry").xsmall().outline().label(tr("beta_retry")).on_click(cx.listener(|this, _, _, cx| this.load_files(cx)))));
        let title = if theme::classic() {
            match list.as_ref() {
                Some(list) => beta_count_title(tr("side_repositories"), list.visible().len()),
                None => beta_title(tr("side_repositories")).mb_0(),
            }
        } else { beta_title(tr("side_repository")).mb_0() };
        let rows = list.map(|list| self.repo_rows(&list, width, cx));
        Some(div().flex().flex_col()
            .child(div().flex().items_center().justify_between().child(title).child(reload))
            .children(rows)
            .children(loading)
            .children(failure)
            .into_any_element())
    }

    /// Uma linha por repositório: nome e branch em cima, com +N −M à direita; embaixo os arquivos da working tree, os
    /// commits à frente e, na linha de uma filha, o nome dela. Sem nenhum alterado, só o da pasta da sessão.
    fn repo_rows(&self, list: &RepoList, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let rows = list.visible();
        let classic = theme::classic();
        // Pela raiz: a pasta da sessão também abre a janela de Git dela quando a linha veio de uma filha.
        let panel_root = list.primary.as_ref().filter(|own| own.primary).map(|own| own.root.clone());
        div().id("side-repos-list").mt(px(6.)).max_h(px(260.)).overflow_y_scroll().flex().flex_col().gap(px(2.)).children(rows.iter().enumerate().map(|(n, row)| {
            let panel = panel_root.as_deref() == Some(row.root.as_str());
            let opens = panel || row.local;
            let count = |one: &str, many: &str, value: u64| tr(if value == 1 { one } else { many }).replace("{n}", &value.to_string());
            let mut detail = Vec::new();
            if row.files > 0 { detail.push(count("beta_side_repo_files_one", "beta_side_repo_files", row.files)); }
            else if classic && (row.added > 0 || row.removed > 0) { detail.push(tr("side_changes_local")); }
            if row.ahead > 0 { detail.push(count("beta_side_repo_ahead_one", "beta_side_repo_ahead", row.ahead)); }
            if detail.is_empty() { detail.push(tr("side_changes_none")); }
            let mono = |text: String, color: Hsla| div().flex_shrink_0().font_family(crate::theme::MONO).text_size(px(12.)).text_color(color).child(text);
            let target = row.clone();
            let button = Button::new(SharedString::from(format!("side-repo-{n}"))).ghost().w_full().h_auto().p_0().disabled(!opens)
                .tooltip(row.root.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.open_repo(&target, panel, window, cx)));
            if classic {
                return button.child(classic::repo(row, detail.join(" · "), beta_inner_width(width)));
            }
            button
                .child(div().w_full().min_w_0().ml(px(-8.)).px(px(8.)).py(px(6.)).rounded(px(8.)).flex().flex_col().gap(px(2.)).text_left()
                    .when(row.dim, |el| el.opacity(0.5))
                    .child(div().w_full().min_w_0().flex().items_center().gap(px(8.))
                        .child(div().flex_shrink_0().max_w(relative(0.5)).truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text()).child(row.name.clone()))
                        .child(div().flex_1().min_w_0().truncate().font_family(crate::theme::MONO).text_size(px(12.)).text_color(theme::muted())
                            .child(row.branch.clone().unwrap_or_default()))
                        .when(row.added + row.removed > 0, |el| el
                            .child(mono(format!("+{}", row.added), theme::success()))
                            .child(mono(format!("−{}", row.removed), theme::danger_text()))))
                    .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(theme::muted())
                        .child(div().flex_1().min_w_0().truncate().child(detail.join(" · ")))
                        .when_some(row.child.clone(), |el, child| el.child(div().flex_shrink_0().max_w(px(150.)).truncate()
                            .text_size(px(11.)).text_color(theme::faint()).child(child)))))
        })).into_any_element()
    }

    fn render_side_subagent(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A lista de atividade põe os que ainda rodam na frente, fora da ordem das chamadas.
        let agents = &self.conversation.activity.agents;
        let latest = if theme::classic() { agents.iter().max_by_key(|agent| agent.call) } else { agents.last() };
        let agent = latest.filter(|agent| !self.side.beta_dismissed.contains(&agent.id)).cloned()?;
        let call = self.chat.events.get(agent.call)?;
        let request = super::activity::agent_request(call)?;
        let input = |field: &str| call.tool_input.as_ref().and_then(|i| i.get(field)).and_then(Value::as_str)
            .map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let kind = input("subagent_type").or_else(|| input("agent_type")).unwrap_or_else(|| crate::conversation::tool_display_name("Agent"));
        let model = self.agent_card_model(agent.call, input("model"));
        let result = self.conversation.paired.get(&agent.call).and_then(|&i| self.chat.events.get(i));
        let failed = result.is_some_and(|r| r.is_error == Some(true)) || self.agent_failed(agent.call);
        let run = self.effective_agent(agent.call);
        // Esperando o próprio trabalho de fundo ainda é execução: mesmo ícone e mesmo "em execução".
        let running = !failed && run.as_ref().is_some_and(|a| a.running);
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
        let elapsed = run.as_ref().and_then(|a| a.elapsed(now)).map(chrome::format_ago);
        let status = if running { tr("beta_sub_running") }
            else if failed { elapsed.clone().map_or_else(|| tr("beta_sub_failed"), |t| tr("beta_sub_failed_after").replace("{time}", &t)) }
            else { elapsed.clone().map_or_else(|| tr("beta_sub_done"), |t| tr("beta_sub_done_in").replace("{time}", &t)) };
        let meta = [Some(kind), model, Some(status)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let icon = if running { chrome::hangar_mark(16., theme::accent()).into_any_element() }
            else if failed { chrome::small_icon(IconName::CircleX, 16., theme::danger_text()).into_any_element() }
            else { chrome::small_icon(IconName::CircleCheck, 16., theme::success()).into_any_element() };
        let dismiss_id = agent.id.clone();
        let open = request.clone();
        // Um botão do kit, para entrar no Tab e responder a Enter e Espaço; sem cor própria, o cartão fica como era.
        let label = format!("{}: {}", super::activity::web("tool_abrir_agente"), request.1);
        let open_card = Button::new("side-subagent")
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(transparent_black()).active(transparent_black()))
            .flex_1().min_w_0().h_auto().p_0().accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| this.open_agent(open.clone(), cx)))
            .child(div().w_full().min_w_0().flex().items_start().gap(px(6.)).text_left()
                .child(div().w(px(22.)).pt(px(2.)).flex_shrink_0().child(icon))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(request.1.clone()))
                    .child(div().mt(px(2.)).map(|el| if theme::classic() { el.whitespace_normal().line_height(px(18.)) } else { el.truncate() })
                        .text_size(px(12.5)).text_color(theme::muted()).child(meta))));
        let card = div().flex().items_start().gap(px(6.))
            .child(open_card)
            .child(chrome::icon_button("side-subagent-dismiss", IconName::Close, tr("beta_sub_dismiss"), cx).flex_shrink_0()
                .on_click(cx.listener(move |this, _, _, cx| { this.side.beta_dismissed.insert(dismiss_id.clone()); cx.notify(); })));
        Some(div().flex().flex_col().child(beta_title(tr("beta_side_subagent"))).child(card).into_any_element())
    }

    pub(super) fn render_shortcuts(&self, readable: bool, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.selected_key();
        let failure = |text: String| div().text_xs().text_color(theme::warning()).child(text);
        // Carregando ou com erro, os do projeto não escondem os globais: o erro vira uma linha discreta embaixo.
        let project = self.side.project.of(key.as_ref());
        let project_error = match &self.side.project.list.value {
            Some(Err(reason)) if self.side.project.owner == key => Some(failure(tr("side_project_shortcuts_failed").replace("{reason}", reason))),
            _ => None,
        };
        let (globals, global_error) = match self.side.shortcuts.as_ref() {
            Some(Ok(list)) => (list.as_slice(), None),
            Some(Err(reason)) => (&[][..], Some(failure(tr("side_shortcuts_failed").replace("{reason}", reason)))),
            None => (&[][..], None),
        };
        let mut list = merged_tiles(globals, project.map_or(&[][..], |p| p.items.as_slice()), project.map_or("", |p| p.key.as_str()));
        // Os internos seguem as regras do "+" e do menu da sessão: some o bloco que não vale para esta sessão.
        let session = self.selected.as_ref();
        let (terminal, browser) = (self.side_menu_terminal(), self.side_menu_browser());
        let mode = session.is_some_and(|s| super::create::has_surfaces(&s.provider));
        let external = self.external_terminal_available();
        list.retain(|(_, s, _)| match s { Shortcut::Terminal => terminal, Shortcut::Browser => browser, Shortcut::Mode => mode,
            Shortcut::External => external, _ => true });
        // O bloco de modo: o OpenCode troca sem reiniciar nada, então vale também no meio do turno.
        let opencode = session.is_some_and(|s| s.provider == "opencode");
        let idle = opencode || session.is_some_and(|s| s.state == "idle");
        let headless = session.is_some_and(|s| s.headless);
        if list.is_empty() {
            let errors: Vec<Div> = global_error.into_iter().chain(project_error).collect();
            return (!errors.is_empty()).then(|| div().flex().flex_col().gap_1().children(errors).into_any_element());
        }
        let project_tip = project.map(|p| tr("shortcuts_project_tip").replace("{name}", &p.name));
        let busy = key.as_ref().is_some_and(|key| self.uploading.contains_key(key));
        let running = self.side.run.as_ref().is_some_and(|(owner, on)| *on && Some(owner) == key.as_ref());
        let beta = appearance::conversation_beta();
        let classic = theme::classic();
        let count = list.len();
        let small = small_window();
        let tile = if classic || (beta && !small) { beta_tile_width(beta_inner_width(width), count) }
            else if small { small_tile_width(if beta { beta_inner_width(width) } else { width - SIDE_PAD * 2. - PANEL_EDGE }, count) }
            else { shortcut_grid(width - SIDE_PAD * 2. - PANEL_EDGE, count).1 };
        // Uma linha por atalho No Hangar vivo que outra sessão abriu: vale também onde a dica do bloco não aparece.
        let notes = key.as_ref().map(|key| self.hangar_notes(&key.server, &key.name, &list)).unwrap_or_default();
        // O respiro do topo é da GRADE, não do bloco: reservado só onde a marca "No Hangar" aparecia, ele empurrava
        // aquele bloco para baixo e tirava ícone e rótulo do prumo dos vizinhos.
        let lift = if !classic && !beta && key.as_ref().is_some_and(|key| list.iter().any(|(_, s, _)| self.tile_for(&key.server, &key.name, s).mark)) { 22. } else { 8. };
        let buttons: Vec<Button> = list.into_iter().map(|(id, shortcut, own)| {
            let live = key.as_ref().map(|key| self.tile_for(&key.server, &key.name, &shortcut)).unwrap_or_default();
            let action = classic.then(|| classic::Action::new(&shortcut, running, &live, own));
            let (size, ink) = if let Some(action) = &action { (18., action.ink()) }
                else if small { (14., theme::text()) } else if beta { (16., theme::text()) } else { (18., theme::muted()) };
            let icon = match &shortcut {
                Shortcut::Attach => chrome::small_icon(IconName::Paperclip, size, ink).into_any_element(),
                Shortcut::Run if classic && running => chrome::small_icon(IconName::SquareTerminal, size, ink).into_any_element(),
                Shortcut::Run if running => chrome::small_icon(IconName::CircleStop, size, theme::accent()).into_any_element(),
                Shortcut::Run => chrome::small_icon(IconName::Play, size, ink).into_any_element(),
                Shortcut::Terminal | Shortcut::External => chrome::small_icon(IconName::SquareTerminal, size, ink).into_any_element(),
                Shortcut::Mode => chrome::small_icon(IconName::GitBranch, size, ink).into_any_element(),
                Shortcut::Browser => chrome::small_icon(IconName::Globe, size, ink).into_any_element(),
                Shortcut::Send { icon, .. } | Shortcut::Shell { icon, .. } => shortcuts::icon_element(icon.as_deref(), size, ink),
            };
            let (label, tip) = match &shortcut {
                Shortcut::Run if running => (tr("run_running"), tr("run_running_open")),
                Shortcut::Run if classic => (format!("{}…", tr("run_project")), tr("run_project")),
                Shortcut::Run => (shortcut.label(), tr("run_project")),
                // O rótulo é o destino, como no menu da sessão; trocar reinicia o processo, então só parada.
                Shortcut::Mode => {
                    let label = super::activity::web(if headless { "modo_abrir_no_terminal" } else { "modo_continuar_sem_terminal" });
                    let tip = super::activity::web(if !idle { "modo_so_ociosa" } else if headless { "modo_abrir_no_terminal_detalhe" }
                        else if opencode { "opencode_close_terminal_sub" } else { "modo_continuar_sem_terminal_detalhe" });
                    (label, tip)
                }
                _ if own => (shortcut.label(), project_tip.clone().unwrap_or_else(|| shortcut.label())),
                _ => (shortcut.label(), shortcut.label()),
            };
            let missing = shortcut.missing_secret();
            let tip = live.tip.clone().unwrap_or(tip);
            let tip = if classic && live.state == hangar_live::TileState::Running && !live.line.is_empty() {
                format!("{tip} · {}", live.line)
            } else { tip };
            // A credencial em branco vale mais que a dica: o clique não roda nada.
            let tip = missing.as_ref().map_or(tip, |name| tr("shortcut_secret_missing").replace("{name}", name));
            let disabled = shortcut.disabled(readable, busy, idle);
            let output = running && shortcut == Shortcut::Run;
            let button = Button::new(SharedString::from(id)).tooltip(tip).disabled(disabled)
                .when(missing.is_some(), |el| el.opacity(0.55))
                .on_click(cx.listener(move |this, _, window, cx| this.run_shortcut(shortcut.clone(), false, window, cx)));
            if let Some(action) = action {
                return action.button(button, label, icon, tile, cx);
            }
            let tone = match live.state { hangar_live::TileState::Running => Some((theme::success(), 0.45)), hangar_live::TileState::Asking => Some((theme::warning(), 0.55)), _ => None };
            let fill = tone.map_or_else(|| theme::raised().opacity(0.5), |(color, _)| color.opacity(0.08));
            let text_tone = match live.state { hangar_live::TileState::Running => Some(theme::success_text()), hangar_live::TileState::Asking => Some(theme::warning_text()), _ => None };
            let edge = tone.map_or_else(theme::control_border, |(color, alpha)| color.opacity(alpha));
            let accessible = if live.line.is_empty() { label.clone() } else { format!("{label} · {}", live.line) };
            if beta || small {
                // Na janela pequena o bloco é uma linha baixa, em duas colunas: ícone ao lado do rótulo.
                let (height, side, text, lines) = if small { (38., 8., 12.5, 1) } else { (52., 12., 13.5, 2) };
                let fill = tone.map_or_else(theme::raised, |(color, _)| color.opacity(0.08));
                let faint = text_tone.unwrap_or_else(theme::faint);
                let status_color = if live.state == hangar_live::TileState::Exited { theme::danger_text() } else { faint };
                let line = (!live.line.is_empty()).then(|| div().min_w_0().flex().items_center().gap(px(5.)).text_size(px(11.5)).line_height(px(16.)).text_color(status_color)
                    .when(matches!(live.state, hangar_live::TileState::Running | hangar_live::TileState::Exited),
                        |el| el.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(status_color)))
                    .child(div().min_w_0().truncate().child(live.line.clone())));
                return button.accessibility_label(accessible)
                    .custom(ButtonCustomVariant::new(cx).color(fill).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                    .w(px(tile)).flex_shrink_0().h_auto().min_h(px(height)).p_0().rounded(px(10.))
                    .child(div().w_full().h_full().min_h(px(height)).rounded(px(10.)).border_1().border_color(if tone.is_some() { edge } else { theme::border_strong() })
                        .px(px(side)).py(px(if small { 4. } else { 6. })).flex().items_center().gap(px(if small { 7. } else { 8. })).text_left().text_size(px(text))
                        .child(div().flex_shrink_0().child(icon))
                        .child(div().flex_1().min_w_0().flex().flex_col()
                            .child(div().w_full().whitespace_normal().line_clamp(lines).text_ellipsis().line_height(px(17.)).child(label))
                            .children(line))
                        .when(own, |el| el.child(chrome::small_icon(IconName::Folder, 13., theme::faint()).flex_shrink_0()))
                        .when(live.mark, |el| el.child(chrome::small_icon(IconName::Globe, 13., faint).flex_shrink_0())));
            }
            button.accessibility_label(accessible)
                .custom(ButtonCustomVariant::new(cx).color(fill).foreground(if output { theme::accent() } else { theme::text() })
                    .hover(theme::hover()).active(theme::hover()))
                // Piso de altura em vez de caixa fixa para o rótulo: o bloco de uma linha deixava de sobra a segunda,
                // e o ícone flutuava acima de um vão. Os da mesma linha se igualam pelo esticar do flex, como no web.
                .w(px(tile)).flex_shrink_0().h_auto().min_h(px(58.)).px(px(4.)).pt(px(lift)).pb(px(8.)).rounded(px(10.)).border_1().border_color(edge)
                .child(div().relative().w_full().min_w_0().flex().flex_col().items_center().justify_center().gap(px(if tone.is_some() { 6. } else { 4. }))
                    // Marca de "deste projeto", no canto: o bloco segue igual aos outros e o motivo está na dica.
                    .when(own, |el| el.child(div().absolute().top(px(9. - lift)).right(px(4.)).child(chrome::small_icon(IconName::Folder, 10., theme::faint()))))
                    .when(live.mark, |el| el.child(div().absolute().top(px(8. - lift)).right(px(if own { 20. } else { 4. })).flex().items_center().gap(px(4.))
                        .text_size(px(10.)).text_color(text_tone.unwrap_or_else(theme::faint))
                        .child(chrome::small_icon(IconName::Globe, 11., text_tone.unwrap_or_else(theme::faint))).child(tr_shared("term_grupo_hangar", &[]))))
                    .child(icon)
                    // Duas linhas antes de cortar: "Iniciar sessão" e "delphi-vm ide" cabem inteiros num bloco estreito.
                    // Sem `whitespace_normal` o rótulo não quebra: a caixa passa da largura do bloco e, centralizada, perde as
                    // duas pontas ("car Review Au").
                    .child(div().w_full().min_w_0().flex().items_center().justify_center()
                        .child(div().w_full().whitespace_normal().text_center().line_clamp(2).text_ellipsis()
                            .text_size(px(13.)).line_height(px(16.)).child(label)))
                    .when(!live.line.is_empty(), |el| el.child(div().flex().items_center().justify_center().gap(px(5.)).text_size(px(11.))
                        .text_color(text_tone.unwrap_or_else(theme::faint))
                        .when(live.state == hangar_live::TileState::Running, |el| el.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::success())))
                        .child(live.line.clone()))))
        }).collect();
        let grid = div().flex().flex_wrap().gap(px(if classic || (beta && !small) { BETA_TILE_GAP } else { SHORTCUT_GAP })).children(buttons);
        let add = Button::new("side-shortcut-add").ghost().xsmall().icon(IconName::Plus).tooltip(tr("shortcuts_add"))
            .accessibility_label(tr("shortcuts_add"))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(super::settings::Page::Shortcuts, window, cx)));
        Some(div().flex().flex_col().gap(px(if classic { 8. } else { 10. }))
            .child(div().flex().items_center().justify_between()
                .child(if classic || beta { beta_count_title(tr("side_actions"), count) } else { chrome::section_label(tr("side_actions")) })
                .child(div().flex().items_center().gap(px(2.)).child(self.transfer_menu_button(cx)).child(add)))
            .child(grid)
            // Uma nota só para todos os terminais abertos por outra sessão, com o nome do atalho em destaque.
            .when(!notes.is_empty(), |el| el.child(div().flex().flex_col().gap(px(8.)).px(px(14.)).py(px(12.)).rounded(px(10.)).bg(theme::raised().opacity(0.5))
                .text_size(px(12.)).line_height(px(18.)).text_color(theme::muted())
                .children(notes.into_iter().map(|(label, origin, asking)| {
                    let note = if asking { "atalho_tile_nota_hangar_pergunta" } else { "atalho_tile_nota_hangar" };
                    let text = format!("{label} {}", tr_shared(note, &[("sessao", &origin)]));
                    let bold = HighlightStyle { color: Some(theme::success_text()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
                    div().w_full().whitespace_normal().child(StyledText::new(text).with_highlights([(0..label.len(), bold)]))
                }))))
            .children(global_error).children(project_error).children(self.transfer_note_element()).into_any_element())
    }

    // Mesma regra do botão de terminal do cabeçalho.
    fn side_menu_terminal(&self) -> bool { self.selected.as_ref().is_some_and(|s| !s.headless) || self.has_shortcut_terms() }

    // A janela abre nesta máquina: só serve à sessão com terminal do servidor local.
    pub(super) fn external_terminal_available(&self) -> bool {
        cfg!(any(target_os = "linux", windows)) && self.selected.as_ref().is_some_and(|s| !s.headless)
            && self.session_api().is_some_and(|api| api.is_loopback())
    }

    fn open_external_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.external_terminal_available() { return; }
        let Some(name) = self.selected.as_ref().map(|s| s.name.clone()) else { return };
        let started = external_command(&name).ok_or_else(|| tr("external_terminal_missing")).and_then(|mut command| {
            let mut child = command.spawn().map_err(|e| tr("external_terminal_failed").replace("{error}", &e.to_string()))?;
            // Sem quem espere, o terminal fechado vira processo zumbi até o app sair.
            std::thread::spawn(move || { let _ = child.wait(); });
            Ok(())
        });
        if let Err(error) = started { window.push_notification(Notification::warning(error), cx); }
    }

    // Mesma regra da aba Git.
    fn side_menu_git(&self) -> bool { self.selected.as_ref().is_some_and(|s| s.readable() && super::sidebar::has_git(s)) }

    // Nesta máquina o motor roda (no Linux, há um Chrome ou Chromium).
    fn side_menu_browser(&self) -> bool {
        if self.session_is_remote() { return true; }
        let available = crate::browser::Engine::available();
        // A linha some sem dizer por quê: o motivo vai ao log, uma vez só (isto roda a cada desenho).
        static LOGGED: std::sync::Once = std::sync::Once::new();
        if let Err(error) = &available { LOGGED.call_once(|| eprintln!("navegador indisponível: {error}")); }
        available.is_ok()
    }

    /// Alguma linha do menu vale para esta sessão; sem nenhuma, o "+" some.
    /// Sem Chromium a linha Navegador fica (desligada, com o motivo), então ela também segura o "+".
    fn side_tools(&self) -> bool {
        self.side_menu_browser() || crate::browser::Engine::available().is_err() || self.side_menu_terminal() || self.side_menu_git()
            || self.side_menu_ports()
    }

    /// O menu toma o corpo do painel; sem nenhuma ferramenta para esta sessão, fica a aba lembrada.
    pub(super) fn side_menu_shown(&self) -> bool {
        self.side.menu && !self.subagent_tab_open() && self.side_tools()
    }

    /// Menu da superfície vazia do Zeron: uma linha por ferramenta, no meio do painel.
    fn render_side_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let (browser, terminal, git) = (self.side_menu_browser(), self.side_menu_terminal(), self.side_menu_git());
        let ports = self.side_menu_ports().then(|| self.ports_menu_label());
        let row = |id: &'static str, icon: IconName, label: String, cx: &mut Context<Self>| Button::new(id)
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .w_full().h(px(44.)).px(px(14.)).rounded(px(10.)).border_1().border_color(theme::border()).accessibility_label(label.clone())
            // O Button centraliza o conteúdo: a fileira de largura cheia devolve o alinhamento à esquerda.
            .child(div().w_full().flex().items_center().justify_start().gap(px(10.))
                .child(chrome::small_icon(icon, 15., theme::muted()))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(label)));
        div().id("side-menu").flex_1().min_h_0().flex().items_center().justify_center().p(px(16.))
            .child(div().w_full().max_w(px(280.)).flex().flex_col().gap(px(8.))
                .when(browser, |el| el.child(row("side-menu-browser", IconName::Globe, tr("browser"), cx)
                    .on_click(cx.listener(|this, _, window, cx| this.open_browser(window, cx)))))
                // Sem Chrome nem Chromium a linha fica, desligada, e diz o que falta: sumir calada fazia a pessoa procurar.
                .when_some(crate::browser::Engine::available().err().filter(|_| !browser), |el, error| el
                    .child(row("side-menu-browser", IconName::Globe, tr("browser"), cx).disabled(true).opacity(0.5))
                    .child(div().px(px(4.)).text_size(px(11.)).text_color(theme::muted()).whitespace_normal()
                        .child(if error.starts_with("HANGAR_CHROMIUM") { error } else { tr("browser_unavailable") })))
                .when(terminal, |el| el.child(row("side-menu-terminal", IconName::SquareTerminal, tr("shortcuts_native_terminal"), cx)
                    .on_click(cx.listener(|this, _, window, cx| this.show_terminal(window, cx)))))
                .when(git, |el| el
                    .child(row("side-menu-diffs", IconName::List, tr("git_changes"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.choose_side_tab(SideTab::Git, window, cx))))
                    .child(row("side-menu-history", IconName::GitBranch, tr("git_history"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.open_git_history(window, cx)))))
                .when_some(ports, |el, label| el.child(row("side-menu-ports", IconName::Plug, label, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.open_ports(cx))))))
            .into_any_element()
    }

    /// O painel está à vista: aberto, com sessão e com largura para ele.
    pub(super) fn side_shown(&self, window: &Window) -> bool {
        let sidebar = self.nav_width();
        self.side.open && self.selected.is_some()
            && self.side.fitted(f32::from(window.viewport_size().width), theme::is_floating(), sidebar, self.side_browser()).is_some()
    }

    /// A aba Navegador está no corpo do painel (e ele usa a largura própria dela).
    pub(super) fn side_browser(&self) -> bool {
        !self.side_menu_shown() && !self.subagent_tab_open() && self.side_tab() == SideTab::Browser
    }

    /// Largura do painel aberto nesta janela; `None` quando está fechado ou não cabe.
    pub(super) fn side_width(&self, window: &Window) -> Option<f32> {
        let viewport = f32::from(window.viewport_size().width);
        let sidebar = self.nav_width();
        self.side.fitted(viewport, theme::is_floating(), sidebar, self.side_browser()).filter(|_| self.side.open && self.selected.is_some())
            .map(|width| if self.linked_tab_shown().is_some() { width.max(LINKED_MIN.min(Side::room(viewport, theme::is_floating(), sidebar))) } else { width })
    }

    /// O painel cabe nesta janela, aberto ou não.
    pub(super) fn side_fits(&self, window: &Window) -> bool {
        self.side.fitted(f32::from(window.viewport_size().width), theme::is_floating(), self.nav_width(), false).is_some()
    }

    /// A leitura de custo acompanha o painel visível; roda no desenho da janela, que acontece mesmo com o painel fechado.
    pub(super) fn sync_side_cost(&mut self, window: &Window) {
        let shown = self.side_width(window).is_some();
        self.sync_cost(shown && self.selected.as_ref().is_some_and(|s| s.readable()));
        self.sync_orq_panel(shown);
    }

    pub(super) fn render_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let width = self.side_width(window)?;
        let readable = self.selected.as_ref().is_some_and(|s| s.readable());
        let session = self.selected.clone()?;
        let status = self.status();
        // Cabeçalho do mock: título "Contexto" e o botão de recolher. Nome e estado já estão no cabeçalho da conversa;
        // o detalhe do estado e o loop descem para a primeira seção.
        let detail = self.chat.state.label.clone().or(session.label.clone()).filter(|l| !l.trim().is_empty());
        // Só o dono lê a revisão. Lê com o painel à vista em qualquer aba: a achada só pela branch não está no evento da
        // lista, e sem esta leitura a aba Revisão nunca apareceria.
        if readable && !session.read_only() && !session.orq() { self.sync_work_review(window, cx); }
        // Aba de subagente aberta vence a aba escolhida; a árvore só vigia o disco com a aba Arquivos à vista.
        let menu = self.side_menu_shown();
        let tab = (!self.subagent_tab_open() && !menu).then(|| self.side_tab());
        self.show_tree(tab == Some(SideTab::Files), None, cx);
        let tab_in = self.side_tab_in(window, cx);
        let beta = appearance::conversation_beta();
        let classic = theme::classic();
        let mut plugin = (tab == Some(SideTab::Browser)).then(|| self.browser_float_slot(width)).flatten();
        let below = if width < 980. { plugin.take() } else { None };
        // O botão da aba já tem recuo interno. Em painéis estreitos as abas precisam de toda a largura.
        let header = div().flex_shrink_0().min_h(px(44.)).relative().flex().items_center().gap_2()
            .map(|el| if (classic || beta) && width >= 380. { el.px(px(BETA_SIDE_PAD - 8.)) } else { el.px_2() })
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(theme::border()))
            .child(self.render_side_title(cx))
            .children(plugin)
            .when(self.side_tools(), |el| el.child(chrome::icon_button("side-tools", IconName::Plus, tr("side_tools"), cx).flex_shrink_0()
                .selected(menu).toggled(menu)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_side_menu(cx)))))
            .child(chrome::icon_button("side-toggle", IconName::PanelRight, tr("side_hide"), cx).flex_shrink_0()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_side(cx))));
        let orq = session.orq();
        let section = move |body: AnyElement| div().map(|el| if classic { el.mx(px(BETA_SIDE_PAD)).py(px(14.)) }
            else if beta { el.px(px(BETA_SIDE_PAD)).py(px(18.)) } else { el.px_4().py(px(14.)) })
            .border_b_1().border_color(theme::border()).child(body);
        let detail = detail.filter(|_| !beta);
        let mut content = div().flex().flex_col();
        if classic && readable {
            content = content.children(self.render_plugin_context_cards(cx).map(|cards| div().px(px(BETA_SIDE_PAD)).pt(px(15.)).child(cards)));
        }
        if detail.is_some() || self.loop_text().is_some() {
            content = content.child(div().px_4().pt_3().pb_2().flex().flex_col().gap(px(2.))
                .when_some(detail, |el, d| el.child(div().truncate().text_xs().text_color(theme::faint()).child(d)))
                .when_some(self.loop_text(), |el, text| el.child(div().truncate().text_xs().text_color(theme::accent()).child(text))));
        }
        if readable {
            // Na sessão da outra pessoa só se lê: recarregar, arquivos e atalhos são recusados pelo servidor dela.
            let read_only = session.read_only();
            let motive = self.chat.state.recarregar_motivo.clone().filter(|_| !read_only && self.provider().1 && self.provider().0 == "claude");
            let mut notices = Vec::new();
            if let Some(motive) = motive {
                let reloading = self.selected_key().is_some_and(|key| self.side.reloading.contains(&key));
                notices.push(notice(tr("reload_hint").replace("{reason}", &tr(if motive == "config" { "reload_reason_config" } else { "reload_reason_other" })), false)
                    .child(div().text_size(px(11.)).text_color(theme::faint()).child(tr(if reloading { "reload_running" } else if self.reload_allowed() { "reload_ready" } else { "reload_wait" })))
                    .child(div().flex().child(notice_button("side-reload", tr("reload"), false, cx).disabled(!self.reload_allowed())
                        .on_click(cx.listener(|this, _, _, cx| { this.confirm = Some(Confirm::Reload); cx.notify(); }))))
                    .into_any_element());
            }
            notices.extend(self.render_ctx_warning(status.as_ref(), cx));
            let agent = if classic || beta { self.render_side_subagent(cx) } else { None };
            let context = self.render_context(status.as_ref(), width);
            let linked = self.render_linked_section(classic || beta, cx);
            let notices = (!notices.is_empty()).then(|| div().px_4().py_3().border_b_1().border_color(theme::border()).flex().flex_col().gap_2().children(notices));
            // A lista de telas e os cartões da conversa são lidos por fora do painel.
            let screens = if !read_only && tab == Some(SideTab::Context) && !orq {
                self.render_visual_section(beta.then(|| beta_inner_width(width)), window, cx)
            } else { None };
            let project = if read_only { None } else { self.render_project(status.as_ref(), width, cx) };
            if classic {
                content = content.child(div().px(px(SIDE_PAD)).pt(px(15.)).pb(px(4.)).child(context))
                    .children(notices)
                    .children(project.map(section))
                    .children(agent.map(section))
                    .children(linked.map(section))
                    .children(screens.map(|screens| section(screens.into_any_element())));
            } else {
                content = content.children(agent.map(section)).child(section(context))
                    .children(linked.map(section)).children(notices).children(self.render_plugin_context_cards(cx).map(section));
                match project {
                    Some(project) => content = content.child(section(div().flex().flex_col().child(project)
                        .children(screens.map(|screens| screens.mt(px(16.)))).into_any_element())),
                    None => if let Some(screens) = screens { content = content.child(section(screens.into_any_element())); },
                }
            }
            if !read_only && let Some(actions) = self.render_shortcuts(readable, width, cx) {
                content = content.child(div().map(|el| if classic { el.px(px(BETA_SIDE_PAD)).py(px(11.)) }
                    else if beta { el.px(px(BETA_SIDE_PAD)).py(px(18.)) } else { el.px(px(SIDE_PAD)).py(px(14.)) }).child(actions));
            }
        }
        let queued = if readable { self.pending_count() } else { 0 };
        let orq_body = if orq && tab == Some(SideTab::Context) { self.render_orq_panel(cx) } else { div().into_any_element() };
        let review_body = if tab == Some(SideTab::Review) { self.render_work_review(width, window, cx) } else { None };
        let linked_body = if menu { None } else { self.render_linked_panel(window, cx) };
        let linked = linked_body.is_some();
        let handle_width = if tab == Some(SideTab::Browser) { RESIZE_WIDTH } else { 6. };
        let handle = div().id("side-resize").absolute().left_0().top_0().bottom_0().w(px(handle_width)).cursor_col_resize()
            .hover(|el| el.bg(theme::accent_dim()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                let room = Side::room(f32::from(window.viewport_size().width), theme::is_floating(), this.nav_width());
                this.side.drag = Some((f32::from(event.position.x), width, room));
                cx.stop_propagation();
                cx.notify();
            }));
        // A linha fala da sessão: a máquina é a dela, não a do servidor ativo.
        let server = self.session_label(cx);
        let floating = theme::is_floating();
        Some(div().w(px(width)).h_full().flex_shrink_0().relative()
            .child(chrome::glass_panel(div().size_full().flex().flex_col().bg(theme::chrome()).overflow_hidden()
                .map(|el| if floating { el.rounded(px(theme::panel_radius())).border_1().border_color(theme::border()).shadow(theme::panel_shadow()) }
                    else { el.border_l_1().border_color(theme::border()) })
                .child(header)
                .when_some(below, |el, slot| el.child(div().flex_shrink_0().pl(px(16.)).py(px(3.)).child(slot)))
                .children(self.render_subagent_tabs(cx))
                .child(div().flex_1().min_h_0().flex().flex_col().opacity(tab_in).child(match tab {
                    None if menu => self.render_side_menu(cx),
                    None if linked => div().flex_1().min_h_0().flex().flex_col().children(linked_body).into_any_element(),
                    None => div().flex_1().min_h_0().children(self.subagent_tab_view()).into_any_element(),
                    Some(SideTab::Files) => div().flex_1().min_h_0().child(self.render_tree(cx)).into_any_element(),
                    Some(SideTab::Media) => div().flex_1().min_h_0().child(self.render_media_panel(width, cx)).into_any_element(),
                    Some(SideTab::Activity) => div().flex_1().min_h_0().child(self.activity_view()).into_any_element(),
                    Some(SideTab::Git) => div().flex_1().min_h_0().children(self.side_git(window, cx)).into_any_element(),
                    // A revisão ganha a altura inteira do painel, com o recuo das seções do Contexto.
                    Some(SideTab::Review) => div().id("side-review-scroll").track_scroll(&self.work_review.scroll).flex_1().min_h_0().overflow_y_scroll()
                        .child(div().px_4().py(px(14.)).children(review_body)).into_any_element(),
                    Some(SideTab::Questions) => self.render_side_questions(window, cx),
                    Some(SideTab::Ports) => div().id("side-ports-scroll").flex_1().min_h_0().overflow_y_scroll()
                        .child(div().px_4().py(px(14.)).child(self.render_ports_tab(window, cx))).into_any_element(),
                    Some(SideTab::Browser) => browser_body().children(self.browser_use_rows(cx))
                        .child(match self.remote_browser_shown() {
                            Some(remote) => {
                                let detached_key = self.side_key().filter(|k| self.is_remote_browser_detached(k, remote.entity_id()));
                                match detached_key {
                                    Some(key) => div().flex_1().min_h_0().child(self.render_detached_browser_placeholder(key, true, cx)).into_any_element(),
                                    None => div().flex_1().min_h_0().child(remote).into_any_element(),
                                }
                            }
                            None => match self.browser_key().and_then(|k| self.side.browsers.get(&k).cloned().map(|b| (k, b))) {
                                Some((key, browser)) if self.is_local_browser_detached(&key, browser.entity_id()) => {
                                    div().flex_1().min_h_0().child(self.render_detached_browser_placeholder(key, false, cx)).into_any_element()
                                }
                                Some((_, browser)) => div().flex_1().min_h_0().child(browser).into_any_element(),
                                // Sessão de outra máquina sem página neste app: diz onde o agente navega.
                                None => div().flex_1().min_h_0().flex().items_center().justify_center().p_4().text_center()
                                    .when(self.session_is_remote(), |el| el.child(super::costs::empty_state(tr(
                                        if self.pin_place() == Some(super::browser_use_view::Place::Other) { "browser_use_other_empty" } else { "browser_use_here_empty" }))))
                                    .into_any_element(),
                            },
                        }).into_any_element(),
                    Some(SideTab::Context) => {
                        let scroll = div().id("side-scroll").min_h_0().overflow_y_scroll().child(if orq { orq_body } else { content.into_any_element() });
                        // Com chamada de voz, a rolagem encolhe ao conteúdo e a sobra embaixo recebe o cartão da voz.
                        match self.render_voice_dock(cx) {
                            Some(dock) => div().flex_1().min_h_0().flex().flex_col().child(scroll.flex_shrink(1.)).child(dock).into_any_element(),
                            None => scroll.flex_1().into_any_element(),
                        }
                    }
                }))
                .child(div().flex_shrink_0().map(|el| if classic || beta { el.px(px(BETA_SIDE_PAD)).py(px(14.)).text_size(px(12.5)) } else { el.px_4().py_3().text_size(px(11.)) })
                    // O rodapé fala da sessão aberta, não da conversa ao lado.
                    .flex().when(linked, |el| el.hidden()).items_center().justify_between().gap_2().border_t_1().border_color(theme::border())
                    .child(if classic || beta {
                        div().min_w_0().flex().items_center().gap(px(7.)).text_color(theme::muted())
                            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(agent_label(&session.provider)))
                            .child("·").child(chrome::small_icon(IconName::Monitor, 14., theme::muted()).flex_shrink_0())
                            .child(div().min_w_0().truncate().child(tr("side_context_server").replace("{server}", &server)))
                    } else {
                        div().min_w_0().truncate().text_color(theme::faint()).child(format!("{} · {server}", agent_label(&session.provider)))
                    })
                    .when(queued > 0, |el| el.child(div().flex_shrink_0().text_color(theme::muted()).child(tr("side_queued").replace("{n}", &queued.to_string()))))),
                px(if floating { theme::panel_radius() } else { 0. })))
            .child(handle)
            .into_any_element())
    }

    /// Cartões de resumo vivo publicados por plugins na aba `Contexto` do painel direito.
    fn render_plugin_context_cards(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.plugin_context_cards.is_empty() {
            return None;
        }
        // A dica da tela grande aponta o primeiro cartão que a abre agora, com painel dela já publicado.
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        let anchor_at = self.plugin_context_cards.iter().position(|card| card.expand_panes.iter().any(|id| ids.contains(id)));
        let cards: Vec<AnyElement> = self
            .plugin_context_cards
            .iter()
            .enumerate()
            .map(|(idx, card)| {
                let view = cx.entity().downgrade();
                let plugin = card.plugin.clone();
                let on_open: std::rc::Rc<dyn Fn(Option<String>, &mut Window, &mut App)> =
                    std::rc::Rc::new(move |pane_id, window, cx| {
                        let _ = view.update(cx, |this, cx| this.open_context_card(&plugin, pane_id, window, cx));
                    });
                let element = crate::plugin_ui::render_context_card(card, &format!("ctx-card-{idx}"), on_open);
                if anchor_at == Some(idx) {
                    popup::anchor(div().relative().w_full().min_w_0(), crate::tour::anchors::CONTEXT_CARD).child(element).into_any_element()
                } else { element }
            })
            .collect();
        Some(div().w_full().min_w_0().flex().flex_col().gap(px(8.)).children(cards).into_any_element())
    }
}

/// Recuo lateral das seções do painel (`px_4`) e espaço entre blocos de atalho.
const SIDE_PAD: f32 = 16.;
/// Conversa nova: recuo das seções e vão entre as ações, os do mockup.
const BETA_SIDE_PAD: f32 = 22.;
const BETA_TILE_GAP: f32 = 8.;
const BETA_TILE_MIN: f32 = 184.;

fn beta_inner_width(width: f32) -> f32 { width - BETA_SIDE_PAD * 2. - PANEL_EDGE }

/// O ícone e as marcas dividem a largura com o nome. A última coluna só entra se ainda couber o rótulo.
fn beta_tile_width(inner: f32, count: usize) -> f32 {
    let fitting = ((inner + BETA_TILE_GAP) / (BETA_TILE_MIN + BETA_TILE_GAP)).floor() as usize;
    let columns = fitting.min(count).clamp(1, 3) as f32;
    ((inner - BETA_TILE_GAP * (columns - 1.)) / columns).floor()
}

pub(super) fn beta_title(text: String) -> Div {
    let classic = theme::classic();
    div().min_w_0().mb(px(if classic { 7. } else { 12. })).text_size(px(if classic { 14.5 } else { 14. }))
        .font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(text)
}

pub(super) fn beta_count_title(text: String, count: usize) -> Div {
    div().min_w_0().flex().items_center().gap(px(8.)).child(beta_title(text).mb_0())
        .child(div().flex_shrink_0().line_height(px(16.))
            .map(|el| if theme::classic() { el.text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()) }
                else { el.rounded(px(5.)).border_1().border_color(theme::border()).bg(theme::raised())
                    .px(px(6.)).text_size(px(11.)).font_family(theme::MONO).text_color(theme::muted()) })
            .child(count.to_string()))
}
const SHORTCUT_GAP: f32 = 6.;

fn small_tile_width(inner: f32, count: usize) -> f32 { if count < 2 { inner.floor() } else { ((inner - SHORTCUT_GAP) / 2.).floor() } }

const SHORTCUT_MIN: f32 = 76.;

/// Colunas e largura de cada bloco de atalho para a largura útil `inner` e `count` blocos: o máximo de colunas com bloco
/// de pelo menos `SHORTCUT_MIN`, entre 2 e 5 (mais que cinco por linha fica miúdo), e os blocos dividindo a linha
/// inteira. Coluna que ninguém ocupa sai da conta, como o `auto-fit` do web: três atalhos num painel largo dividem a
/// linha em três, em vez de ficarem encostados à esquerda com um vão de bloco no fim.
/// Recarregar pede a sessão parada; a de entrega parada aparece trabalhando e é justamente a que precisa.
fn reload_ready(online: bool, state: &str, problem: Option<&str>, reloading: bool) -> bool {
    online && !reloading && (state == "idle" || problem == Some(STALLED))
}

fn shortcut_grid(inner: f32, count: usize) -> (usize, f32) {
    let inner = inner.max(SHORTCUT_MIN);
    let fitting = (((inner + SHORTCUT_GAP) / (SHORTCUT_MIN + SHORTCUT_GAP)).floor() as usize).clamp(2, 5);
    let columns = fitting.min(count.max(1));
    let tile = ((inner - SHORTCUT_GAP * (columns - 1) as f32) / columns as f32).floor();
    (columns, tile)
}

/// Como cada emulador recebe o comando a rodar; `$TERMINAL` desconhecido segue a convenção do `-e`.
#[cfg(any(target_os = "linux", test))]
const TERMINALS: [(&str, &[&str]); 8] = [("kitty", &[]), ("ghostty", &["-e"]), ("wezterm", &["start", "--"]),
    ("alacritty", &["-e"]), ("foot", &[]), ("konsole", &["-e"]), ("gnome-terminal", &["--"]), ("xterm", &["-e"])];

/// Programa e argumentos que abrem `tmux attach` na sessão: o `$TERMINAL`, senão o primeiro emulador conhecido instalado.
#[cfg(any(target_os = "linux", test))]
fn linux_launch(chosen: Option<&str>, installed: impl Fn(&str) -> bool, name: &str) -> Option<(String, Vec<String>)> {
    let prefix = |bin: &str| -> Vec<String> {
        let base = std::path::Path::new(bin).file_name().and_then(|n| n.to_str()).unwrap_or(bin);
        TERMINALS.iter().find(|(known, _)| *known == base).map_or(vec!["-e".into()], |(_, pre)| pre.iter().map(|p| p.to_string()).collect())
    };
    let bin = chosen.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned)
        .or_else(|| TERMINALS.iter().map(|(bin, _)| *bin).find(|bin| installed(bin)).map(str::to_owned))?;
    let mut args = prefix(&bin);
    args.extend(["tmux".into(), "attach".into(), "-t".into(), format!("={name}:")]);
    Some((bin, args))
}

#[cfg(target_os = "linux")]
fn external_command(name: &str) -> Option<std::process::Command> {
    let installed = |bin: &str| std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(bin).is_file()));
    let (bin, args) = linux_launch(std::env::var("TERMINAL").ok().as_deref(), installed, name)?;
    let mut command = std::process::Command::new(bin);
    // Aberto de dentro de outro tmux, o attach recusaria o aninhamento.
    command.args(args).env_remove("TMUX");
    Some(command)
}

#[cfg(windows)]
fn external_command(name: &str) -> Option<std::process::Command> {
    use std::os::windows::process::CommandExt;
    let wt = std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|dir| dir.join("wt.exe")).find(|p| p.is_file()));
    if let Some(wt) = wt {
        let mut command = std::process::Command::new(wt);
        command.args(["psmux", "attach", "-t", name]);
        return Some(command);
    }
    // Sem o Windows Terminal, `start` abre o psmux no console padrão; o `cmd` que o chama não mostra janela.
    let mut command = std::process::Command::new("cmd");
    command.args(["/C", "start", "", "psmux", "attach", "-t", name]).creation_flags(0x0800_0000);
    Some(command)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn external_command(_name: &str) -> Option<std::process::Command> { None }

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{StatusFields, beta_inner_width, beta_tile_width, context_available};
    use super::{CHAT_MIN, FLOATING_GAPS, MIN_WIDTH, PANEL_EDGE, RepoRow, SHORTCUT_GAP, SIDE_PAD, SMALL_WIDTH, Shortcut, Side, child_rows, duration, merge_repos, merged_tiles, parse_shortcuts, reload_ready, shortcut_grid, small_tile_width, tokens};
    use crate::appearance;

    #[test]
    fn repositories_of_the_session_and_children_merge_once_in_a_stable_order() {
        let repo = |root: &str, dim: bool| RepoRow { root: root.into(), name: root.trim_start_matches('/').into(), dim, ..Default::default() };
        let own = vec![RepoRow { primary: true, ..repo("/hangar", false) }, repo("/plugin", true)];
        let children = vec![
            ("filha-a".to_owned(), vec![repo("/plugin", false), repo("/docs", false), RepoRow { primary: true, ..repo("/hangar", false) }]),
            ("filha-b".to_owned(), vec![repo("/docs", false), repo("/site", true)]),
        ];
        let merged = merge_repos(own, children);
        let shape: Vec<(&str, Option<&str>, bool, bool)> = merged.iter()
            .map(|r| (r.root.as_str(), r.child.as_deref(), r.primary, r.dim)).collect();
        assert_eq!(shape, vec![
            ("/hangar", None, true, false),
            // Apagado na sessão, alterado na filha: fica uma linha só, da sessão, acesa.
            ("/plugin", None, false, false),
            ("/docs", Some("filha-a"), false, false),
            ("/site", Some("filha-b"), false, true),
        ]);
        assert!(merge_repos(Vec::new(), Vec::new()).is_empty());
    }

    #[test]
    fn a_child_still_reading_or_failed_keeps_its_previous_rows() {
        let row = |root: &str, child: &str| RepoRow { root: root.into(), name: root.trim_start_matches('/').into(), child: Some(child.into()), ..Default::default() };
        let previous = vec![row("/a", "filha-a"), row("/b", "filha-b"), row("/b2", "filha-b")];
        let shape = |rows: Vec<(String, Vec<RepoRow>)>| rows.into_iter().map(|(name, rows)| (name, rows.into_iter().map(|r| r.root).collect::<Vec<_>>())).collect::<Vec<_>>();
        let (pending, failure) = child_rows(&serde_json::json!({"own": {}}), &previous, true);
        assert_eq!(shape(pending), vec![("filha-a".to_owned(), vec!["/a".to_owned()]), ("filha-b".to_owned(), vec!["/b".to_owned(), "/b2".to_owned()])]);
        assert_eq!(failure, None, "ainda lendo não é falha");
        let read = serde_json::json!({"children": [["filha-a", {"repos": [{"root": "/novo", "name": "novo"}]}], ["filha-b", null, "Some(503) fora"]]});
        let (rows, failure) = child_rows(&read, &previous, true);
        assert_eq!(shape(rows), vec![("filha-a".to_owned(), vec!["/novo".to_owned()]), ("filha-b".to_owned(), vec!["/b".to_owned(), "/b2".to_owned()])]);
        assert_eq!(failure.as_deref(), Some("filha-b: Some(503) fora"));
    }

    #[test]
    fn reload_allowed_takes_a_working_session_whose_delivery_stalled() {
        assert!(reload_ready(true, "idle", None, false));
        // Mensagem presa com o processo surdo: a sessão aparece trabalhando, e é aí que o Reabrir serve.
        assert!(reload_ready(true, "working", Some("headless_delivery_stalled"), false));
        assert!(!reload_ready(true, "working", None, false));
        assert!(!reload_ready(true, "working", Some("headless_processo_caiu"), false));
        assert!(!reload_ready(false, "working", Some("headless_delivery_stalled"), false));
        assert!(!reload_ready(true, "working", Some("headless_delivery_stalled"), true));
    }

    #[test]
    fn shortcuts_fall_back_and_drop_bad_items() {
        // Sem marcação, dos internos só o Rodar vira bloco.
        assert_eq!(parse_shortcuts(""), vec![Shortcut::Run]);
        assert_eq!(parse_shortcuts("{quebrado"), vec![Shortcut::Run]);
        let raw = r#"[{"id":"a","type":"send_text","label":"Relatório","text":"/relatorio","send_direct":false,"confirm":true},
            {"id":"a","type":"shell","label":"dup","command":"x"},{"id":"b","type":"shell","label":"Build","command":"make"},
            {"id":"c","type":"send_text","label":"","text":"x"},{"id":"t","type":"internal","action":"terminal","tile":true},
            {"id":"n","type":"internal","action":"navegador"}]"#;
        assert_eq!(parse_shortcuts(raw), vec![
            Shortcut::Send { label: "Relatório".into(), text: "/relatorio".into(), direct: false, confirm: true, icon: None },
            Shortcut::Shell { label: "Build".into(), command: "make".into(), confirm: false, icon: None, pasta: None,
                key: "global:b".into(), hangar: false, home: true, ask: true },
            Shortcut::Terminal,
        ]);
    }

    #[test]
    fn shell_shortcut_carries_where_it_runs_and_its_identity() {
        let raw = r#"[{"id":"vm","type":"shell","label":"VM","command":"rdp","runs_in":"hangar","hangar_home":false,"answer_in_app":false}]"#;
        assert_eq!(parse_shortcuts(raw), vec![Shortcut::Shell { label: "VM".into(), command: "rdp".into(), confirm: false, icon: None, pasta: None,
            key: "global:vm".into(), hangar: true, home: false, ask: false }]);
    }

    #[test]
    fn project_tiles_come_after_the_globals_with_their_own_ids() {
        let globals = parse_shortcuts(r#"[{"id":"x","type":"internal","action":"anexos"},{"id":"d","type":"shell","label":"Global","command":"g"},
            {"id":"r","type":"internal","action":"rodar"}]"#);
        let project = crate::app::shortcuts::project_items(Some(&serde_json::json!([
            {"id":"d","type":"shell","label":"Debug","command":"make debug","pasta":"backend"},
            {"id":"t","type":"internal","action":"rodar"}])));
        let tiles = merged_tiles(&globals, &project, "/repo");
        // Anexos sem marcação e o interno do projeto não entram; o mesmo id "d" vira dois blocos com ids diferentes.
        assert_eq!(tiles.iter().map(|(id, _, own)| (id.as_str(), *own)).collect::<Vec<_>>(),
            [("shortcut-0", false), ("shortcut-1", false), ("shortcut-p-d", true)]);
        // A identidade No Hangar separa o "d" global do "d" do repositório.
        assert_eq!(tiles[2].1, Shortcut::Shell { label: "Debug".into(), command: "make debug".into(), confirm: false, icon: None, pasta: Some("backend".into()),
            key: "project:/repo:d".into(), hangar: false, home: true, ask: true });
        assert_eq!(tiles[1].1, Shortcut::Run);
    }

    #[test]
    fn token_and_duration_formats() {
        assert_eq!((tokens(590.), tokens(40_400.), tokens(1_000_000.), tokens(1_250_000.)), ("590".into(), "40k".into(), "1M".into(), "1.3M".into()));
        assert_eq!((duration(1_500.), duration(42_000.), duration(125_000.)), ("1.5s".into(), "42s".into(), "2m05s".into()));
    }

    #[gpui::test]
    fn browser_leaves_the_resize_strip_free(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, Render, Window, canvas, div, prelude::*};
        use std::{cell::Cell, rc::Rc};

        struct Panel(Rc<Cell<f32>>);

        impl Render for Panel {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let left = self.0.clone();
                div().size_full().flex().flex_col().border_l_1().child(super::browser_body()
                    .child(canvas(|_, _, _| {}, move |bounds, _, _, _| left.set(bounds.origin.x.into())).size_full()))
            }
        }

        let left = Rc::new(Cell::new(0.));
        let (_, window) = cx.add_window_view(|_, _| Panel(left.clone()));
        window.update(|window, cx| { let _ = window.draw(cx); });
        assert!(left.get() >= super::RESIZE_WIDTH, "browser starts at {} px", left.get());
    }

    #[test]
    fn panel_never_squeezes_the_chat() {
        let mut side = Side::default();
        let sidebar = appearance::Navigation::Sidebar.sidebar_width();
        assert_eq!(side.fitted(1180., false, sidebar, false), Some(300.));
        assert_eq!(side.fitted(sidebar + CHAT_MIN + MIN_WIDTH - 1., false, sidebar, false), None);
        assert_eq!(side.fitted(sidebar + CHAT_MIN + MIN_WIDTH, false, sidebar, false), Some(MIN_WIDTH));
        // O painel cresce além do limite antigo e encolhe junto com a janela.
        side.width = 1000.;
        assert_eq!(side.fitted(1920., false, sidebar, false), Some(1000.));
        assert_eq!(side.fitted(1180., false, sidebar, false), Some(1180. - sidebar - CHAT_MIN));
        assert_eq!(side.fitted(1180., true, sidebar, false), Some(1180. - sidebar - CHAT_MIN - FLOATING_GAPS));
        let tabs = appearance::Navigation::Tabs.sidebar_width();
        assert_eq!(side.fitted(1920., false, tabs, true), Some(806.));
        assert_eq!(side.fitted(1000., false, tabs, true), Some(420.));
        assert_eq!(side.fitted(1100., false, sidebar, true), Some(1100. - sidebar - CHAT_MIN));
    }

    #[test]
    fn a_small_window_starts_narrower_and_never_touches_the_saved_width() {
        let mut side = Side::default();
        side.width = 378.;
        assert_eq!((side.preferred(false), side.preferred(true)), (378., SMALL_WIDTH));
        side.small_width = Some(400.);
        assert_eq!((side.preferred(false), side.preferred(true)), (378., 400.), "arrastar na janela pequena vale só para ela");
        (side.width, side.small_width) = (280., None);
        assert_eq!(side.preferred(true), 280., "quem já usa mais estreito fica como está");
    }

    #[test]
    fn small_window_shortcuts_go_two_by_two_inside_the_panel() {
        let inner = SMALL_WIDTH - SIDE_PAD * 2. - PANEL_EDGE;
        let tile = small_tile_width(inner, 9);
        assert!(tile * 2. + SHORTCUT_GAP <= inner && tile * 3. > inner);
        assert_eq!(small_tile_width(inner, 1), inner.floor(), "um só ocupa a linha");
    }

    #[test]
    fn beta_shortcuts_keep_room_for_labels_at_each_panel_width() {
        assert_eq!(beta_tile_width(beta_inner_width(MIN_WIDTH), 9), 193.);
        assert_eq!(beta_tile_width(beta_inner_width(447.6), 9), 196.);
        assert_eq!(beta_tile_width(beta_inner_width(664.), 9), 200.);
        assert_eq!(beta_tile_width(616., 2), 304.);
        assert_eq!(beta_tile_width(616., 1), 616.);
    }

    #[test]
    fn free_context_needs_both_counts_and_never_goes_negative() {
        let mut status = StatusFields { ctx_total: Some(828_000.), ..Default::default() };
        assert_eq!(context_available(&status), None);
        status.ctx_used = Some(388_000.);
        assert_eq!(context_available(&status), Some(440_000.));
        status.ctx_used = Some(829_000.);
        assert_eq!(context_available(&status), Some(0.));
        status.ctx_total = None;
        assert_eq!(context_available(&status), None);
    }

    #[test]
    fn shortcut_grid_fills_the_row_and_grows_columns_with_the_panel() {
        for inner in [150., 268., 400., 700., 2000.] {
            let (columns, tile) = shortcut_grid(inner, 9);
            assert!((2..=5).contains(&columns));
            let used = tile * columns as f32 + SHORTCUT_GAP * (columns - 1) as f32;
            assert!(used <= inner && inner - used < columns as f32, "{inner}: {columns}x{tile}");
        }
        assert!(shortcut_grid(268., 9).0 < shortcut_grid(700., 9).0);
    }

    #[test]
    fn shortcut_row_fits_inside_the_card_border() {
        // A conta da grade é a da largura do painel; a borda do cartão come dela. Num painel de 300 as três colunas
        // pediam 267 e só havia 266: a última caía para a linha de baixo e sobrava um vão do tamanho de um bloco.
        for width in [272., 300., 328., 378.74, 480.] {
            for count in [1, 3, 5, 9] {
                let (columns, tile) = shortcut_grid(width - SIDE_PAD * 2. - PANEL_EDGE, count);
                let used = tile * columns as f32 + SHORTCUT_GAP * (columns - 1) as f32;
                let available = width - 2. - SIDE_PAD * 2.;
                assert!(used <= available, "{width}/{count}: {columns}x{tile} passa de {available}");
            }
        }
    }

    #[test]
    fn few_shortcuts_split_the_whole_row() {
        // O `auto-fit` do web derruba a coluna vazia: três atalhos num painel largo viram três blocos que enchem a
        // linha, não três estreitos com um vão de bloco no fim.
        let inner = 378.74 - SIDE_PAD * 2. - PANEL_EDGE;
        for count in [1, 2, 3] {
            let (columns, tile) = shortcut_grid(inner, count);
            assert_eq!(columns, count, "{count} atalhos deveriam ocupar {count} colunas");
            let leftover = inner - (tile * columns as f32 + SHORTCUT_GAP * (columns - 1) as f32);
            assert!(leftover < columns as f32, "{count}: sobra {leftover}");
        }
        assert_eq!(shortcut_grid(inner, 9).0, 4);
    }

    #[test]
    fn external_terminal_picks_the_command_per_emulator() {
        let attach = |pre: &[&str]| pre.iter().map(|s| s.to_string()).chain(["tmux", "attach", "-t", "=pm-1:"].map(String::from)).collect::<Vec<_>>();
        assert_eq!(super::linux_launch(None, |bin| bin == "kitty", "pm-1"), Some(("kitty".into(), attach(&[]))));
        assert_eq!(super::linux_launch(None, |bin| bin == "wezterm", "pm-1"), Some(("wezterm".into(), attach(&["start", "--"]))));
        assert_eq!(super::linux_launch(Some("/usr/bin/foot"), |_| false, "pm-1"), Some(("/usr/bin/foot".into(), attach(&[]))));
        assert_eq!(super::linux_launch(Some("st"), |_| false, "pm-1"), Some(("st".into(), attach(&["-e"]))));
        assert_eq!(super::linux_launch(Some(" "), |_| false, "pm-1"), None);
    }
}
