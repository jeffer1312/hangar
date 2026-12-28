//! Sonho da memória: uma máquina escolhida relê toda noite as conversas novas de cada projeto e corrige a memória do
//! Claude. A escolha da máquina vale para todas as máquinas da pessoa, por isso vai a cada uma delas.
use super::*;
use super::super::git::{Kind as LineKind, line_row};
use super::super::vault::{alert, muted};
use crate::editdiff::{self, Op};
use gpui_kit::component::switch::Switch;
use serde::{Deserialize, de::DeserializeOwned};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Linhas do diff desenhadas por arquivo: uma memória enorme travaria a folha.
const LINES_MAX: usize = 400;

/// Recusas mostradas por projeto; o resto vira "e mais N".
const DROPPED_MAX: usize = 8;

/// A marca de ocupado do "Projetos novos", separada da dos outros campos da configuração.
pub(in crate::app::settings) const NEW_PROJECTS: &str = "new_projects";

/// O campo que veio, mesmo nulo.
fn sent<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<u32>>, D::Error> {
    Option::deserialize(value).map(Some)
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Config {
    pub(in crate::app::settings) enabled: bool,
    #[serde(default)]
    pub(in crate::app::settings) api_key: String,
    pub(in crate::app::settings) hour: String,
    pub(in crate::app::settings) project_cap_usd: f64,
    pub(in crate::app::settings) month_cap_usd: Option<f64>,
    /// Quantas vezes por noite cada projeto é revisto; `Some(None)` = sem limite, `None` = servidor que não o guarda.
    #[serde(default, deserialize_with = "sent")]
    pub(in crate::app::settings) rounds_per_night: Option<Option<u32>>,
    #[serde(default)]
    pub(in crate::app::settings) machine: String,
    #[serde(default)]
    pub(in crate::app::settings) user_memory: bool,
    #[serde(default)]
    pub(in crate::app::settings) this_machine: String,
    /// Como entra o projeto que ainda não tem escolha gravada (o que aparece depois da troca). Servidor anterior a
    /// esses campos não os manda, nem guarda.
    #[serde(default)]
    new_projects_enabled: Option<bool>,
    #[serde(default)]
    new_projects_mode: Option<String>,
    /// Modelo e esforço do Claude que sonha; servidor antigo não manda nenhum dos quatro.
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    models: Value,
    /// Quem revê as notas antes do Claude; com ele, o modelo do Sonho só entra se esse falhar.
    #[serde(default)]
    pub(in crate::app::settings) first_writer: Option<String>,
    /// As pastas de projetos escolhidas, com o caminho da máquina que sonha; `None` = servidor que não as guarda.
    #[serde(default)]
    pub(in crate::app::settings) project_folders: Option<Vec<String>>,
}

impl Config {
    /// "Projetos novos" como a máquina gravou; `None` = servidor que não sabe guardar.
    pub(in crate::app::settings) fn new_projects(&self) -> Option<(bool, &str)> {
        Some((self.new_projects_enabled?, self.new_projects_mode.as_deref()?))
    }

    /// É a única condição, além de ligado, para o servidor dela sonhar.
    fn points_to_itself(&self) -> bool {
        !self.machine.is_empty() && self.machine == self.this_machine
    }

    pub(in crate::app::settings) fn claude_pick(&self) -> Option<super::private_memory::ClaudePick> {
        super::private_memory::ClaudePick::new(&self.models, self.model.as_deref()?, self.effort.as_deref(), "sonnet")
    }
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Project {
    pub(in crate::app::settings) id: String,
    pub(in crate::app::settings) name: String,
    #[serde(default)]
    pub(in crate::app::settings) machines: Vec<String>,
    /// `None` = o servidor não conseguiu contar; o fato fica de fora.
    #[serde(default)]
    pub(in crate::app::settings) new_sessions: Option<u64>,
    pub(in crate::app::settings) enabled: bool,
    pub(in crate::app::settings) mode: String,
    pub(in crate::app::settings) last_dream_at: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) last_cost_usd: f64,
    pub(in crate::app::settings) last_run_id: Option<String>,
    pub(in crate::app::settings) last_error: Option<String>,
    /// Por que as notas novas dele não foram contadas.
    #[serde(default)]
    pub(in crate::app::settings) count_error: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) needs_confirm: bool,
    /// A pasta que o registro da memória lembra; só aparece quando dois projetos têm o mesmo nome.
    #[serde(default)]
    pub(in crate::app::settings) path: Option<String>,
    /// A pasta escolhida em que ele mora; `outside` = há pasta escolhida e ele não está em nenhuma.
    #[serde(default)]
    pub(in crate::app::settings) folder: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) outside: bool,
}

#[derive(Clone, Default, Deserialize)]
pub(in crate::app::settings) struct Month {
    #[serde(default)]
    pub(in crate::app::settings) key_usd: f64,
    #[serde(default)]
    pub(in crate::app::settings) account_usd: f64,
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Suggestion {
    pub(in crate::app::settings) text: String,
    #[serde(default)]
    pub(in crate::app::settings) conflicts_with: Value,
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Status {
    #[serde(default)]
    pub(in crate::app::settings) private_memory: bool,
    pub(in crate::app::settings) projects: Vec<Project>,
    #[serde(default)]
    pub(in crate::app::settings) month: Month,
    pub(in crate::app::settings) running: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) suggestions: Vec<Suggestion>,
}

impl Status {
    /// O servidor manda só quantos projetos a rodada teve; os nomes saem de quem sonhou por último nela.
    pub(in crate::app::settings) fn names_of_run(&self, run: &str) -> Vec<String> {
        self.projects.iter().filter(|p| p.last_run_id.as_deref() == Some(run)).map(|p| p.name.clone()).collect()
    }
}

/// O andamento da rodada, como o `GET /api/dream/events` manda.
#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Progress {
    pub(in crate::app::settings) run_id: String,
    pub(in crate::app::settings) started_at: String,
    pub(in crate::app::settings) last_activity_at: String,
    #[serde(default)]
    pub(in crate::app::settings) spent_usd: f64,
    #[serde(default)]
    pub(in crate::app::settings) stopping: bool,
    pub(in crate::app::settings) current: Option<usize>,
    pub(in crate::app::settings) projects: Vec<ProjectProgress>,
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct ProjectProgress {
    pub(in crate::app::settings) id: String,
    pub(in crate::app::settings) name: String,
    pub(in crate::app::settings) status: String,
    #[serde(default)]
    pub(in crate::app::settings) calls_total: usize,
    #[serde(default)]
    pub(in crate::app::settings) calls_done: usize,
    #[serde(default)]
    pub(in crate::app::settings) cost_usd: f64,
    pub(in crate::app::settings) error: Option<String>,
    pub(in crate::app::settings) notes: Option<NoteCounts>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub(in crate::app::settings) struct NoteCounts {
    pub(in crate::app::settings) new: usize,
    pub(in crate::app::settings) changed: usize,
    pub(in crate::app::settings) removed: usize,
}

/// O que a faixa da aba Sonho diz da rodada: `detail` é a linha miúda (a conversa em que está, o tempo e o custo).
pub(in crate::app::settings) struct Round {
    pub(in crate::app::settings) state: RoundState,
    pub(in crate::app::settings) title: String,
    pub(in crate::app::settings) text: String,
    pub(in crate::app::settings) detail: String,
}

/// `Ended` guarda a rodada, para "O que mudou".
pub(in crate::app::settings) enum RoundState {
    Running { fraction: f32, stopping: bool },
    Failed { busy: bool },
    Ended(String),
}

/// O que a tarefa do `events` manda à página.
enum StreamEvent {
    Progress(Option<Progress>),
    /// A conexão caiu: o andamento mostrado já não é confiável.
    Lost,
    /// Voltou depois de cair.
    Reconnected,
}

#[derive(Clone, Deserialize)]
struct CallMeta {
    n: usize,
    kind: String,
    label: String,
    model: String,
    status: String,
    started_at: String,
    ended_at: Option<String>,
    cost_usd: Option<f64>,
    error: Option<String>,
    #[serde(default)]
    steps: usize,
}

#[derive(Clone, Deserialize)]
struct CallList {
    calls: Vec<CallMeta>,
    /// Quantas não deu para ler; servidor de antes não manda.
    #[serde(default)]
    unread: usize,
}

#[derive(Clone, Deserialize)]
struct CallDetail {
    meta: CallMeta,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    steps: Vec<Step>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Step {
    Text { text: String },
    Tool { tool: String, target: Option<String>, detail: Option<String> },
}

/// `GET /api/dream/runs/{id}`: as notas de antes e de depois, projeto a projeto.
#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct RunDetail {
    pub(in crate::app::settings) projects: Vec<RunProject>,
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct RunProject {
    pub(in crate::app::settings) project: String,
    #[serde(default)]
    pub(in crate::app::settings) places: Vec<Place>,
    /// O que a conferência recusou, com o motivo; servidor de antes não manda.
    #[serde(default)]
    pub(in crate::app::settings) dropped: Vec<String>,
}

/// `written: false` = a rodada não gravou nessa pasta; `error` diz por quê.
#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct Place {
    machine: String,
    root: String,
    #[serde(default)]
    pub(in crate::app::settings) before: BTreeMap<String, String>,
    #[serde(default)]
    pub(in crate::app::settings) after: BTreeMap<String, String>,
    /// As notas de `after` que a rodada apagou (arquivou, nas de antes); servidor de antes não manda.
    #[serde(default)]
    pub(in crate::app::settings) retired: BTreeSet<String>,
    #[serde(default)]
    pub(in crate::app::settings) written: bool,
    pub(in crate::app::settings) error: Option<String>,
}

#[derive(Deserialize)]
struct UndoReply {
    results: Vec<UndoResult>,
}

#[derive(Deserialize)]
struct UndoResult {
    #[serde(default)]
    machine: String,
    ok: bool,
    /// Código do servidor quando o lugar não voltou.
    #[serde(default)]
    error: Option<String>,
}

/// Uma máquina da pessoa.
pub(in crate::app::settings) struct Target {
    pub(in crate::app::settings) label: String,
    pub(in crate::app::settings) active: bool,
    pub(in crate::app::settings) api: Option<Api>,
    pub(in crate::app::settings) config: Option<Config>,
    /// Por que a última leitura da configuração dela falhou; a lida antes fica em `config`.
    pub(in crate::app::settings) error: Option<String>,
    /// O id que o app já conhecia dela, para dizer o nome da que ainda não respondeu.
    known_id: Option<String>,
    /// Leitura da configuração em curso.
    pending: bool,
    /// Projetos ligados nela, contados só para desempatar, se a contagem está em curso e por que a última falhou.
    projects_on: Option<usize>,
    counting: bool,
    count_error: Option<String>,
}

impl Target {
    fn new(label: String, active: bool, api: Option<Api>, known_id: Option<String>) -> Self {
        Self { label, active, api, config: None, error: None, known_id, pending: false, projects_on: None, counting: false, count_error: None }
    }

    fn id(&self) -> Option<&str> {
        self.config.as_ref().map(|c| c.this_machine.as_str()).or(self.known_id.as_deref()).filter(|id| !id.is_empty())
    }

    /// A última leitura falhou, ou não há como falar com ela. Segue assim durante a releitura, até responder.
    fn down(&self) -> bool {
        self.error.is_some() || self.api.is_none()
    }

    /// O que ela respondeu agora: a configuração guardada de quem caiu, ou está sendo relida, não prova nada.
    fn fresh(&self) -> Option<&Config> {
        self.config.as_ref().filter(|_| !self.down() && !self.pending)
    }

    fn waiting(&self) -> bool {
        !self.down() && self.fresh().is_none()
    }

    fn answered(&mut self, config: Config) {
        (self.config, self.error, self.pending) = (Some(config), None, false);
    }

    fn reason(&self) -> String {
        format!("{}: {}", self.label, self.why())
    }

    fn why(&self) -> String {
        self.error.clone().unwrap_or_else(|| tr("memory_page_dream_machine_off"))
    }
}

/// Máquina desligada neste app: fica fora da escolha, mas a que sonha pode ser ela.
pub(super) struct Off {
    label: String,
    id: Option<String>,
}

/// Qual máquina sonha, pelo que todas disseram.
#[derive(Clone, Debug, PartialEq)]
enum Dreamer {
    /// Falta resposta que ainda pode mudar a escolha.
    Waiting,
    /// Empatadas: falta contar os projetos ligados delas.
    Tied(Vec<usize>),
    At(usize),
    /// Todas responderam e nenhuma sonha.
    Unset,
    /// A que sonha não respondeu; `None` = nem se sabe qual é.
    Missing(Option<String>),
}

impl Dreamer {
    /// Enquanto falta resposta, vale a escolha anterior: reler não tira da tela o que já estava certo.
    fn or_held(self, held: &Dreamer) -> Dreamer {
        if self == Dreamer::Waiting { held.clone() } else { self }
    }
}

/// Olha a configuração de todas as máquinas, nunca só a da ativa: a que estava desligada quando a escolha foi gravada volta
/// com um valor velho. Sonha a que respondeu agora e aponta para si; entre várias, a mais apontada, depois a ligada, depois
/// a que tem mais projetos ligados e, por fim, a ordem do id. Se quem respondeu aponta mais para uma que não respondeu, é ela
/// que falta. `held` é a que valia antes desta leitura. O app do celular segue a mesma regra (`pickDreamer`).
fn pick_dreamer(targets: &[Target], held: Option<&str>) -> Dreamer {
    let configs = || targets.iter().filter_map(Target::fresh);
    let votes = |id: &str| configs().filter(|c| c.machine == id).count();
    let rank = |n: usize| targets[n].fresh().filter(|c| c.points_to_itself()).map(|c| (votes(&c.machine), c.enabled));
    let top = (0..targets.len()).filter_map(rank).max();
    // Com mais da metade das que podem responder apontando para ela, nenhuma resposta que falta muda a escolha.
    // Com respostas ainda por chegar, outra só toma o lugar da que valia com a maioria.
    let able = targets.iter().filter(|t| !t.down() || t.pending).count();
    let early = |id: Option<&str>, votes: usize| targets.iter().any(|t| t.pending) && id != held && votes * 2 <= able;
    let reachable = targets.iter().filter(|t| !t.down()).count();
    if targets.iter().any(Target::waiting) && top.is_none_or(|(votes, _)| votes * 2 <= reachable) {
        return Dreamer::Waiting;
    }
    // Apontada e sem resposta: caiu, está desligada no app ou não está nele.
    let absent = configs()
        .map(|c| c.machine.as_str())
        .filter(|id| !id.is_empty() && !configs().any(|c| c.this_machine == *id))
        .max_by_key(|id| (votes(*id), Reverse(*id)));
    let Some(top) = top else {
        // Ninguém aponta para ela, mas da última vez era ela que sonhava.
        let said = |id: &str| targets.iter().filter_map(|t| t.config.as_ref()).filter(|c| c.machine == id).count();
        let last = targets
            .iter()
            .filter(|t| t.down() && t.config.as_ref().is_some_and(Config::points_to_itself))
            .filter_map(Target::id)
            .max_by_key(|id| (held == Some(*id), said(*id), Reverse(*id)));
        let kept = held.filter(|_| targets.iter().all(Target::down));
        return match absent.or(kept).or(last) {
            id if held.is_some() && early(id, id.map_or(0, votes)) => Dreamer::Waiting,
            None if !targets.iter().any(Target::down) => Dreamer::Unset,
            id => Dreamer::Missing(id.map(str::to_owned)),
        };
    };
    if let Some(id) = absent.filter(|id| votes(*id) > top.0) {
        return if held.is_some() && early(Some(id), votes(id)) { Dreamer::Waiting } else { Dreamer::Missing(Some(id.to_owned())) };
    }
    let tied: Vec<usize> = (0..targets.len()).filter(|n| rank(*n) == Some(top)).collect();
    if tied.len() > 1 && tied.iter().any(|n| targets[*n].projects_on.is_none()) {
        return Dreamer::Tied(tied);
    }
    let Some(n) = tied.into_iter().max_by_key(|n| (targets[*n].projects_on, Reverse(targets[*n].id()))) else { return Dreamer::Unset };
    if early(targets[n].id(), top.0) {
        return Dreamer::Waiting;
    }
    Dreamer::At(n)
}

/// A máquina de que a tela fala: a que sonha ou, sem nenhuma escolhida, a ativa, onde a escolha começa. A que caiu depois de
/// lida continua na tela (`showing`, pelo endereço), com os dados marcados como antigos. `None` = não há de quem falar.
fn shown_slot(choice: &Dreamer, targets: &[Target], showing: Option<&str>) -> Option<usize> {
    match choice {
        Dreamer::At(n) => Some(*n),
        Dreamer::Unset => targets.iter().position(|t| t.active),
        Dreamer::Missing(Some(id)) => {
            targets.iter().position(|t| t.id() == Some(id.as_str()) && t.api.as_ref().is_some_and(|api| Some(api.identity_str()) == showing))
        }
        _ => None,
    }
}

/// Qual é a máquina que sonha e por que não há nada dela para mostrar.
fn missing_text(id: &str, targets: &[Target], off: &[Off]) -> String {
    let missing = |machine: &str, error: &str| tr_shared("dream_machine_missing", &[("machine", machine), ("error", error)]);
    if let Some(target) = targets.iter().find(|t| t.id() == Some(id)) {
        return missing(&target.label, &target.why());
    }
    if let Some(off) = off.iter().find(|o| o.id.as_deref() == Some(id)) {
        return tr_shared("dream_machine_disabled", &[("machine", &off.label)]);
    }
    // Sem o id de alguma, ela pode ser a que sonha: não dá para dizer que não está neste app.
    let mut maybe: Vec<String> = targets.iter().filter(|t| t.down() && t.id().is_none()).map(Target::reason).collect();
    maybe.extend(off.iter().filter(|o| o.id.is_none()).map(|o| format!("{}: {}", o.label, tr_shared("dream_machine_off_here", &[]))));
    if maybe.is_empty() { tr_shared("dream_machine_not_here", &[("machine", id)]) } else { missing(id, &maybe.join("; ")) }
}

/// A mesma máquina entre duas listas: pelo endereço; sem como falar com ela, pelo nome.
fn same_machine(a: &Target, b: &Target) -> bool {
    match (&a.api, &b.api) {
        (Some(x), Some(y)) => x.identity_str() == y.identity_str(),
        (None, None) => a.label == b.label,
        _ => false,
    }
}

/// As máquinas de agora: a que entrou aparece, a que saiu some, e a que ficou guarda o que já foi lido dela.
fn reconcile_targets(mut old: Vec<Target>, now: Vec<Target>) -> Vec<Target> {
    now.into_iter()
        .map(|mut target| {
            if let Some(kept) = old.iter().position(|o| same_machine(o, &target)).map(|at| old.swap_remove(at)) {
                (target.config, target.error) = (kept.config, kept.error);
                (target.projects_on, target.counting, target.count_error) = (kept.projects_on, kept.counting, kept.count_error);
                target.known_id = target.known_id.take().or(kept.known_id);
            }
            target
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app::settings) enum Field {
    Key,
    Hour,
    ProjectCap,
    MonthCap,
    Rounds,
}

pub(super) struct DreamPage {
    /// A conexão ativa: só diz se a credencial dela mudou. Ler e gravar vão para a máquina que sonha.
    api: Api,
    runtime: Arc<Runtime>,
    owner: WeakEntity<Hangar>,
    pub(in crate::app::settings) targets: Vec<Target>,
    off: Vec<Off>,
    /// A última escolha que não dependia de resposta que falta.
    held: Dreamer,
    /// O estado da máquina que sonha.
    pub(in crate::app::settings) status: Option<Status>,
    load_seq: u64,
    /// Por que o estado (projetos, gasto, sugestões) não veio; a configuração segue valendo sem ele.
    pub(in crate::app::settings) status_error: Option<String>,
    /// A máquina que sonha de que a tela fala: mudou, o que era da anterior sai.
    showing: Option<String>,
    /// A leitura e a máquina do último pedido de estado: resposta de outro não vale, e o mesmo não se repete.
    asked: Option<(u64, String)>,
    /// Página à vista: fora dela, o que falhou não se relê sozinho.
    open: bool,
    /// Releituras automáticas desde a última pedida.
    tries: usize,
    retry: Option<Task<()>>,
    pub(in crate::app::settings) busy: HashSet<String>,
    pub(in crate::app::settings) field_error: Option<(Field, String)>,
    pub(in crate::app::settings) unconfirmed: Vec<String>,
    /// A marca de ocupado da última gravação que o servidor recusou: o aviso do pé diz "não salvou" em vez do feito.
    pub(in crate::app::settings) failed: Option<String>,
    inputs: Vec<(Field, Entity<InputState>)>,
    /// "Filtrar projetos" da lista do Sonho.
    pub(in crate::app::settings) search: Entity<InputState>,
    /// A dica posta no campo por último: a troca do texto redesenha a página.
    pub(in crate::app::settings) search_hint: String,
    _subscriptions: Vec<Subscription>,
    /// A rodada no ar (pelo `events` da máquina que sonha) e a última que acabou com a página aberta.
    pub(in crate::app::settings) progress: Option<Progress>,
    pub(in crate::app::settings) finished: Option<Progress>,
    /// A máquina (endereço e credencial) que o `events` acompanha, a tarefa que o lê e a geração dela: evento de
    /// uma conexão anterior que ainda estava no canal não vale.
    watching: Option<Api>,
    stream: Option<tokio::task::JoinHandle<()>>,
    stream_gen: u64,
    calls: Option<WeakEntity<Calls>>,
}

impl Drop for DreamPage {
    fn drop(&mut self) {
        if let Some(task) = self.stream.take() {
            task.abort();
        }
    }
}

/// "Como sonhou": as chamadas de um projeto numa rodada e o detalhe da escolhida.
struct Calls {
    api: Api,
    runtime: Arc<Runtime>,
    run_id: String,
    project: String,
    /// Rodada ainda no ar: a lista se refaz a cada andamento.
    live: bool,
    list: Option<Result<Vec<CallMeta>, String>>,
    unread: usize,
    pick: Option<usize>,
    detail: Option<Result<CallDetail, String>>,
    show_prompt: bool,
    /// Resposta de um pedido anterior que chega depois da de um novo é descartada.
    list_seq: u64,
    detail_seq: u64,
    /// Fase e chamadas feitas do projeto na última releitura da lista: só relê quando mudam.
    seen: Option<(String, usize)>,
    detail_at: Option<std::time::Instant>,
    /// Detalhe pedido e ainda sem resposta; `detail_dirty` = andou de novo nesse meio tempo, relê quando ela chegar.
    /// Sem isso, um detalhe mais lento que a cadência seria sempre descartado.
    detail_pending: bool,
    detail_dirty: bool,
}

struct Changes {
    /// Nome de cada máquina pelo id, como a pessoa a conhece.
    labels: HashMap<String, String>,
    /// Nome de cada projeto pelo id: o que só teve recusas não tem lugar gravado para dar o título.
    names: HashMap<String, String>,
    detail: Option<Result<Vec<RunProject>, String>>,
    /// Projeto, lugar e arquivo escolhidos para ver o antes e o depois.
    pick: Option<(usize, usize, String)>,
}

impl Hangar {
    /// O Sonho da página Memória, vivo entre aberturas pela conexão, pela credencial e pelo acervo: os campos digitados
    /// voltam. Sem conexão, nada.
    pub(super) fn memory_dream_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<DreamPage>> {
        let api = self.api.clone()?;
        let (label, runtime, owner) = (self.server_label(cx), self.runtime.clone(), cx.entity().downgrade());
        let this = &*self;
        // A conexão entra na chave: voltar ao mesmo servidor depois de outro não traz os campos da visita anterior.
        let key = format!("{}-{}-{}", self.connection, api.identity(), self.settings_ui.memory_epoch);
        let kept = Self::kept_page(&self.settings_ui.memory_page.dream_page, &key);
        let page = kept.unwrap_or_else(|| cx.new(|cx| DreamPage::new(api.clone(), runtime, owner, (this.dream_targets(label), this.dream_off()), window, cx)));
        self.settings_ui.memory_page.dream_page = Some((key, page.clone()));
        page.update(cx, |page, cx| {
            // Outro token no mesmo endereço: o que foi lido com o anterior não vale.
            if !page.api.same_credential(&api) {
                if let Some(target) = page.targets.iter_mut().find(|t| t.active) {
                    target.api = Some(api.clone());
                }
                page.api = api;
                page.load(window, cx);
            }
        });
        Some(page)
    }

    /// Volta à página Memória: o Sonho guardado ganha a lista de máquinas de agora e relê tudo.
    pub(super) fn memory_dream_reopened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, page)) = self.settings_ui.memory_page.dream_page.clone() else { return };
        let targets = (self.dream_targets(self.server_label(cx)), self.dream_off());
        page.update(cx, |page, cx| page.reopened(targets, window, cx));
    }

    /// Quantas máquinas da pessoa a memória alcança: as dela, ligadas e sem convite; num servidor só, uma.
    pub(super) fn memory_machine_count(&self) -> usize {
        self.servers.iter().filter(|s| !s.invite && !s.disabled && !s.ephemeral).count().max(1)
    }

    fn dream_off(&self) -> Vec<Off> {
        self.servers.iter().filter(|s| !s.invite && s.disabled && !s.ephemeral)
            .map(|s| Off { label: s.label.clone(), id: s.lan.as_ref().map(|lan| lan.id.clone()).filter(|id| !id.is_empty()) }).collect()
    }

    /// As máquinas da pessoa (sem convite, desligada nem par externo); num servidor só sem lista, a ativa.
    fn dream_targets(&self, active_label: String) -> Vec<Target> {
        let own: Vec<&ServerEntry> = self.servers.iter().filter(|s| !s.invite && !s.disabled && !s.ephemeral).collect();
        if own.is_empty() {
            return vec![Target::new(active_label, true, self.api.clone(), None)];
        }
        own.into_iter()
            .map(|s| {
                let key = servers::norm(&s.address);
                let api = self.machine_api(&key).or_else(|| Api::new(&s.address, &s.token).ok());
                Target::new(s.label.clone(), self.is_active_key(&key), api, s.lan.as_ref().map(|lan| lan.id.clone()))
            })
            .collect()
    }
}

impl DreamPage {
    fn new(api: Api, runtime: Arc<Runtime>, owner: WeakEntity<Hangar>, (targets, off): (Vec<Target>, Vec<Off>), window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut inputs = Vec::new();
        let mut subscriptions = Vec::new();
        for field in [Field::Key, Field::Hour, Field::ProjectCap, Field::MonthCap, Field::Rounds] {
            let input = cx.new(|cx| {
                let state = InputState::new(window, cx);
                match field {
                    // Vira pontos, para a chave colada não sair em captura de tela.
                    Field::Key => state.masked(true),
                    Field::Hour => state.mask_pattern("99:99"),
                    _ => state.validate(|text, _| text.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')),
                }
            });
            subscriptions.push(cx.subscribe_in(&input, window, move |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit(field, window, cx);
                }
            }));
            inputs.push((field, input));
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("memory_page_dream_filter")));
        subscriptions.push(cx.subscribe(&search, |_: &mut Self, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }));
        let mut page = Self {
            api,
            runtime,
            owner,
            targets,
            off,
            held: Dreamer::Waiting,
            status: None,
            load_seq: 0,
            status_error: None,
            showing: None,
            asked: None,
            open: true,
            tries: 0,
            retry: None,
            busy: HashSet::new(),
            field_error: None,
            unconfirmed: Vec::new(),
            failed: None,
            inputs,
            search,
            search_hint: String::new(),
            _subscriptions: subscriptions,
            progress: None,
            finished: None,
            watching: None,
            stream: None,
            stream_gen: 0,
            calls: None,
        };
        page.load(window, cx);
        page
    }

    pub(in crate::app::settings) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_error = None;
        (self.tries, self.retry) = (0, None);
        self.read(window, cx);
    }

    /// Lê a configuração de todas as máquinas, cada uma entrando quando responde: uma lenta não segura as outras.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        let mut reads = Vec::new();
        for target in &mut self.targets {
            target.pending = target.api.is_some();
            reads.extend(target.api.clone());
        }
        for api in reads {
            let machine = api.identity();
            run(
                &self.runtime,
                async move { parse::<Config>(api.server_read(&["dream", "config"], &[], 15).await) },
                window,
                cx,
                move |this, result, window, cx| {
                    if seq == this.load_seq {
                        this.config_read(&machine, result, window, cx);
                    }
                },
            );
        }
        self.settle(window, cx);
        cx.notify();
    }

    fn config_read(&mut self, machine: &str, result: Result<Config, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.slot_now(machine) else { return };
        // Com uma gravação no ar, esta leitura pode trazer o valor de antes dela.
        let writing = self.slot() == Some(n) && (self.busy.contains("config") || self.busy.contains(NEW_PROJECTS));
        let failed = result.is_err();
        let target = &mut self.targets[n];
        // Uma gravação respondeu depois de esta leitura sair: ela é mais velha.
        if !target.pending {
            return;
        }
        target.pending = false;
        match result {
            Ok(_) if writing => target.error = None,
            Ok(config) => {
                target.answered(config);
                let label = target.label.clone();
                self.unconfirmed.retain(|l| *l != label);
            }
            Err(error) => target.error = Some(Hangar::fetch_failure(&error)),
        }
        self.settle(window, cx);
        if self.slot() == Some(n) {
            if failed {
                self.retry_later(window, cx);
            } else if !writing {
                self.show_config(window, cx);
            }
        }
    }

    /// A máquina que valia até a última leitura.
    fn held_id(&self) -> Option<&str> {
        match &self.held {
            Dreamer::At(n) => self.targets.get(*n).and_then(Target::id),
            Dreamer::Missing(id) => id.as_deref(),
            _ => None,
        }
    }

    /// Com a máquina que sonha conhecida, lê o estado e acompanha o andamento dela; sem ela, nada de outra fica na tela.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = pick_dreamer(&self.targets, self.held_id());
        if pick != Dreamer::Waiting {
            self.held = pick.clone();
        }
        let machine = self.dreamer().map(|api| api.identity());
        if self.showing != machine {
            self.showing = machine;
            (self.status, self.status_error, self.asked, self.field_error) = (None, None, None, None);
            self.unwatch();
            self.fill(true, window, cx);
        }
        match pick {
            Dreamer::Tied(tied) => self.count_projects(tied, window, cx),
            _ if self.showing.is_some() => {
                self.load_status(window, cx);
                self.watch(window, cx);
            }
            Dreamer::Missing(_) if !self.loading() => self.retry_later(window, cx),
            _ => {}
        }
    }

    /// Os projetos ligados de cada empatada, pelo estado dela. A que falhar não perde por isso: a escolha espera a releitura.
    fn count_projects(&mut self, tied: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        for n in tied {
            let target = &mut self.targets[n];
            let Some(api) = target.api.clone().filter(|_| !target.counting && target.projects_on.is_none()) else { continue };
            target.counting = true;
            let machine = api.identity();
            run(
                &self.runtime,
                async move { parse::<Status>(api.server_read(&["dream", "status"], &[], 20).await) },
                window,
                cx,
                move |this, result, window, cx| {
                    let Some(n) = this.slot_now(&machine) else { return };
                    let target = &mut this.targets[n];
                    target.counting = false;
                    match result {
                        Ok(status) => {
                            target.count_error = None;
                            target.projects_on = Some(status.projects.iter().filter(|p| p.enabled).count());
                            this.settle(window, cx);
                        }
                        Err(error) => {
                            target.count_error = Some(Hangar::fetch_failure(&error));
                            this.retry_later(window, cx);
                        }
                    }
                },
            );
        }
    }

    /// Relê sozinho o que falhou, enquanto a página está à vista.
    fn retry_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let wait = retry_wait(self.tries);
        self.retry = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Com uma gravação no ar, a releitura poderia trazer o valor de antes dela.
                if this.busy.is_empty() {
                    this.tries += 1;
                    this.read(window, cx);
                } else {
                    this.retry_later(window, cx);
                }
            });
        }));
    }

    /// Volta à página: relê todas as máquinas, inclusive a ativa (outro cliente pode ter mudado o Sonho), com a lista de
    /// agora; os campos digitados ficam.
    pub(in crate::app::settings) fn reopened(&mut self, (targets, off): (Vec<Target>, Vec<Off>), window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        let kept = match &self.held {
            Dreamer::At(n) => self.targets[*n].api.as_ref().map(Api::identity),
            _ => None,
        };
        self.targets = reconcile_targets(std::mem::take(&mut self.targets), targets);
        self.off = off;
        // A lista mudou de ordem ou de tamanho: a posição guardada não vale mais.
        if matches!(self.held, Dreamer::At(_) | Dreamer::Tied(_)) {
            let held = kept.and_then(|id| self.slot_now(&id)).map_or(Dreamer::Waiting, Dreamer::At);
            self.held = held;
        }
        self.load(window, cx);
    }

    /// Onde está agora a máquina de um pedido em voo (pelo endereço: a posição muda quando a lista muda); `None` = saiu dela.
    fn slot_now(&self, machine: &str) -> Option<usize> {
        self.targets.iter().position(|t| t.api.as_ref().is_some_and(|api| api.identity_str() == machine))
    }

    /// Saiu da página: a chave colada e não gravada sai do campo; os outros campos, a gravação em curso e o erro ficam.
    pub(in crate::app::settings) fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.open, self.retry) = (false, None);
        self.input(Field::Key).clone().update(cx, |state, cx| state.set_value("", window, cx));
    }

    fn unwatch(&mut self) {
        if let Some(task) = self.stream.take() {
            task.abort();
        }
        self.stream_gen += 1;
        (self.watching, self.progress, self.finished) = (None, None, None);
    }

    /// Acompanha o andamento na máquina que sonha; trocar de máquina troca a conexão.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.dreamer() else { return };
        // Mesmo endereço com outro token também troca: a conexão velha seguiria com a credencial antiga.
        if self.watching.as_ref().is_some_and(|w| w.same_credential(&api)) {
            return;
        }
        self.unwatch();
        let generation = self.stream_gen;
        self.watching = Some(api.clone());
        let (tx, rx) = async_channel::unbounded::<StreamEvent>();
        self.stream = Some(self.runtime.spawn(progress_stream(api, tx)));
        // A tarefa abortada solta o `tx`: o `recv` falha e este laço acaba junto.
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let applied = this.update_in(cx, |this, window, cx| {
                    if generation == this.stream_gen {
                        this.on_stream(event, window, cx);
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_stream(&mut self, event: StreamEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StreamEvent::Progress(progress) => self.on_progress(progress, window, cx),
            // Sem conexão não se sabe se ainda sonha: "Sonhando" com Parar ficaria mentindo até voltar.
            StreamEvent::Lost => {
                self.progress = None;
                cx.notify();
            }
            // Voltou: o que mudou enquanto estava fora (a rodada pode ter acabado) vem do status.
            StreamEvent::Reconnected => self.load(window, cx),
        }
    }

    fn on_progress(&mut self, progress: Option<Progress>, window: &mut Window, cx: &mut Context<Self>) {
        let ended = progress.is_none() && self.progress.is_some();
        if ended {
            self.finished = self.progress.take();
        } else if progress.is_some() {
            self.finished = None;
        }
        self.progress = progress;
        if let Some(calls) = self.calls.as_ref().and_then(WeakEntity::upgrade) {
            let live = self.progress.as_ref().map(|p| p.run_id.clone());
            let id = calls.read(cx).project.clone();
            let seen = self.progress.as_ref().and_then(|p| p.projects.iter().find(|x| x.id == id)).map(|x| (x.status.clone(), x.calls_done));
            calls.update(cx, |calls, cx| calls.refresh(live.as_deref(), seen, window, cx));
        }
        // Acabou: os projetos ganham a data, o custo e o erro novos.
        if ended {
            self.load(window, cx);
        }
        cx.notify();
    }

    /// O andamento do projeto na rodada no ar ou na que acabou de terminar.
    pub(in crate::app::settings) fn row_state(&self, id: &str) -> Option<&ProjectProgress> {
        self.progress.as_ref().or(self.finished.as_ref())?.projects.iter().find(|p| p.id == id)
    }

    pub(in crate::app::settings) fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act("stop".into(), reqwest::Method::POST, path(&["dream", "stop"]), Vec::new(), None, None, |_, _, _, _| {}, window, cx);
    }

    pub(in crate::app::settings) fn open_calls(&mut self, run_id: String, project: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.dreamer() else { return };
        let live = self.progress.as_ref().is_some_and(|p| p.run_id == run_id);
        // O id da rodada começa pela hora em UTC (`20261115-085314-5081`).
        let when = chrono::NaiveDateTime::parse_from_str(run_id_prefix(&run_id), "%Y%m%d-%H%M%S")
            .ok()
            .map(|t| t.and_utc().with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string());
        let runtime = self.runtime.clone();
        let calls = cx.new(|cx| Calls::new(api, runtime, run_id, project, live, window, cx));
        self.calls = Some(calls.downgrade());
        let mut title = format!("{} · {name}", t("dream_calls_title"));
        if let Some(when) = when {
            title = format!("{title} · {}", tr_shared("dream_calls_run", &[("when", &when)]));
        }
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(title.clone()).w(px(820.)).max_w_full().child(calls.clone()));
    }

    fn choice(&self) -> Dreamer {
        pick_dreamer(&self.targets, self.held_id()).or_held(&self.held)
    }

    fn slot(&self) -> Option<usize> {
        shown_slot(&self.choice(), &self.targets, self.showing.as_deref())
    }

    /// A conexão dessa máquina, com a credencial dela: configuração, projetos, rodadas, Sonhar agora e Desfazer vão para ela.
    pub(super) fn dreamer(&self) -> Option<Api> {
        self.targets.get(self.slot()?)?.api.clone()
    }

    /// Para uma gravação: sem máquina, ela conta como não feita.
    fn dreamer_for(&mut self, busy: &str) -> Option<Api> {
        let api = self.dreamer();
        if api.is_none() {
            self.failed = Some(busy.to_owned());
        }
        api
    }

    /// A configuração dessa máquina.
    pub(in crate::app::settings) fn config(&self) -> Option<&Config> {
        self.targets.get(self.slot()?)?.config.as_ref()
    }

    /// A tela fala da máquina ativa.
    pub(in crate::app::settings) fn is_active(&self) -> bool {
        self.slot().is_some_and(|n| self.targets[n].active)
    }

    /// O id da máquina que sonha, mesmo a que não respondeu; `None` = nenhuma escolhida, ou não se sabe.
    pub(in crate::app::settings) fn chosen(&self) -> Option<String> {
        match self.choice() {
            Dreamer::At(n) => self.targets[n].id().map(str::to_owned),
            Dreamer::Missing(id) => id,
            _ => None,
        }
    }

    pub(in crate::app::settings) fn loading(&self) -> bool {
        self.targets.iter().any(|t| t.pending || t.counting)
    }

    /// Por que não há nada da máquina que sonha para mostrar; `None` = ainda lendo.
    pub(in crate::app::settings) fn failure(&self) -> Option<String> {
        let unknown = |reasons: Vec<String>| tr_shared("dream_machine_unknown", &[("error", &reasons.join("; "))]);
        match self.choice() {
            // Ela já respondeu e falta outra: a escolha guardada vai mudar.
            Dreamer::Missing(Some(id)) if self.targets.iter().any(|t| !t.down() && t.id() == Some(id.as_str())) => None,
            Dreamer::Missing(Some(id)) => Some(missing_text(&id, &self.targets, &self.off)),
            Dreamer::Missing(None) => {
                let down: Vec<&Target> = self.targets.iter().filter(|t| t.down()).collect();
                match down.as_slice() {
                    [] => None,
                    [only] if self.targets.len() == 1 => Some(tr("memory_page_dream_failed").replace("{erro}", &only.why())),
                    _ => Some(unknown(down.iter().map(|t| t.reason()).collect())),
                }
            }
            Dreamer::Tied(tied) => {
                let failed: Vec<String> =
                    tied.iter().map(|n| &self.targets[*n]).filter_map(|t| t.count_error.as_ref().map(|e| format!("{}: {e}", t.label))).collect();
                (!failed.is_empty()).then(|| unknown(failed))
            }
            // Nenhuma sonha e a conexão aberta não está entre as máquinas: não há de quem partir.
            Dreamer::Unset if self.slot().is_none() => Some(tr_shared("dream_machine_none", &[])),
            _ => None,
        }
    }

    /// O que está na tela é da última leitura boa: de qual máquina e por que ela não veio de novo.
    pub(in crate::app::settings) fn outdated(&self) -> Option<String> {
        let target = self.targets.get(self.slot()?)?;
        let error = target.error.as_ref().or(self.status_error.as_ref().filter(|_| self.status.is_some()))?;
        Some(tr_shared("dream_machine_outdated", &[("machine", &target.label), ("error", error)]))
    }

    fn config_mut(&mut self, machine: &str) -> Option<&mut Config> {
        let n = self.slot_now(machine)?;
        self.targets[n].config.as_mut()
    }

    /// Guarda a configuração que a máquina respondeu; a que saiu da lista não tem onde guardar.
    fn store_config(&mut self, machine: &str, config: Config) {
        if let Some(n) = self.slot_now(machine) {
            self.targets[n].answered(config);
        }
    }

    /// O estado da máquina que sonha, uma vez por leitura.
    fn load_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.dreamer() else { return };
        let ask = (self.load_seq, api.identity());
        if self.asked.as_ref() == Some(&ask) {
            return;
        }
        self.asked = Some(ask.clone());
        run(
            &self.runtime,
            async move { parse::<Status>(api.server_read(&["dream", "status"], &[], 20).await) },
            window,
            cx,
            move |this, result, window, cx| {
                if this.asked.as_ref() != Some(&ask) {
                    return;
                }
                match result {
                    Ok(status) => {
                        let uncounted = uncounted(&status);
                        (this.status, this.status_error) = (Some(status), None);
                        // O servidor responde antes de a contagem acabar: o número só chega numa releitura.
                        if uncounted {
                            this.retry_later(window, cx);
                        } else if this.slot().is_some_and(|n| this.targets[n].error.is_none()) {
                            this.tries = 0;
                        }
                    }
                    Err(error) => {
                        this.status_error = Some(Hangar::fetch_failure(&error));
                        this.retry_later(window, cx);
                    }
                }
            },
        );
    }

    pub(in crate::app::settings) fn input(&self, field: Field) -> &Entity<InputState> {
        &self.inputs.iter().find(|(f, _)| *f == field).expect("campo criado no new").1
    }

    /// Campos com o valor gravado, menos o que a pessoa está digitando agora.
    pub(in crate::app::settings) fn show_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(false, window, cx);
    }

    /// `all`: a máquina mudou, e nem o que está sendo digitado vale para a nova.
    fn fill(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if all {
            self.input(Field::Key).clone().update(cx, |state, cx| state.set_value("", window, cx));
        }
        let Some(config) = self.config().cloned() else { return };
        for (field, input) in self.inputs.clone() {
            // O texto recusado fica com o erro dele: a releitura não o troca pelo valor gravado.
            let kept = input.read(cx).focus_handle(cx).is_focused(window) || self.field_error.as_ref().is_some_and(|(f, _)| *f == field);
            if kept && !all {
                continue;
            }
            let value = match field {
                Field::Key => String::new(),
                Field::Hour => config.hour.clone(),
                Field::ProjectCap => number(config.project_cap_usd),
                Field::MonthCap => config.month_cap_usd.map(number).unwrap_or_default(),
                Field::Rounds => config.rounds_per_night.flatten().map(|n| n.to_string()).unwrap_or_default(),
            };
            input.update(cx, |state, cx| {
                if field == Field::Key {
                    let hint = if config.api_key.is_empty() { tr("server_secret_paste") } else { config.api_key.clone() };
                    state.set_placeholder(hint, window, cx);
                }
                if state.value() != value.as_str() {
                    state.set_value(value, window, cx);
                }
            });
        }
    }

    pub(in crate::app::settings) fn commit(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        // O texto dos campos é da máquina que estava na tela: nunca vai para outra.
        if self.dreamer().map(|api| api.identity()) != self.showing {
            return;
        }
        let Some(config) = self.config().cloned() else { return };
        let text = self.input(field).read(cx).value().trim().to_owned();
        let invalid = |this: &mut Self, key: &str, cx: &mut Context<Self>| {
            this.field_error = Some((field, t(key)));
            cx.notify();
        };
        let body = match field {
            // Vazio mantém a chave gravada: o servidor só mostra a versão mascarada dela.
            Field::Key if text.is_empty() => return,
            Field::Key => json!({ "api_key": text }),
            Field::Hour if text == config.hour => return,
            Field::Hour if !valid_hour(&text) => return invalid(self, "dream_invalid_hour", cx),
            Field::Hour => json!({ "hour": text }),
            Field::MonthCap if text.is_empty() => {
                if config.month_cap_usd.is_none() {
                    return;
                }
                json!({ "month_cap_usd": null })
            }
            Field::Rounds => {
                let value = match text.parse::<u32>() {
                    _ if text.is_empty() => None,
                    Ok(n) if n > 0 => Some(n),
                    _ => return invalid(self, "dream_invalid_rounds", cx),
                };
                if config.rounds_per_night == Some(value) {
                    return;
                }
                json!({ "rounds_per_night": value })
            }
            Field::ProjectCap | Field::MonthCap => {
                let Some(value) = cap(&text) else { return invalid(self, "dream_invalid_cap", cx) };
                let (key, current) = if field == Field::ProjectCap {
                    ("project_cap_usd", Some(config.project_cap_usd))
                } else {
                    ("month_cap_usd", config.month_cap_usd)
                };
                if current == Some(value) {
                    return;
                }
                json!({ key: value })
            }
        };
        self.save(body, Some(field), window, cx);
    }

    /// Grava na máquina que sonha. Erro de campo fica ao lado dele; o do interruptor, num aviso.
    pub(in crate::app::settings) fn save(&mut self, body: Value, field: Option<Field>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.dreamer_for("config") else { return };
        if !self.busy.insert("config".into()) {
            return;
        }
        self.failed.take_if(|f| *f == "config");
        if field.is_some() {
            self.field_error = None;
        }
        let machine = api.identity();
        run(
            &self.runtime,
            async move { parse::<Config>(api.server_send(reqwest::Method::PUT, &["dream", "config"], Some(body), 20).await) },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove("config");
                // A tela passou a outra máquina: o campo de agora é o dela.
                let field_here = field.filter(|_| this.showing.as_deref() == Some(machine.as_str()));
                match result {
                    Ok(config) => {
                        this.store_config(&machine, config);
                        this.settle(window, cx);
                        // A chave gravada sai do campo: Enter seguido do foco saindo a mandaria duas vezes.
                        if field == Some(Field::Key) {
                            if field_here.is_some() {
                                this.input(Field::Key).clone().update(cx, |state, cx| state.set_value("", window, cx));
                            }
                            let _ = this.owner.update(cx, |h, cx| h.load_api_keys(window, cx));
                        }
                        this.show_config(window, cx);
                    }
                    Err(error) => {
                        if field.is_none() {
                            this.failed = Some("config".into());
                        }
                        let text = match field {
                            Some(Field::Hour) if error.code.as_deref() == Some("dream_invalid_config") => t("dream_invalid_hour"),
                            Some(_) if error.code.as_deref() == Some("dream_invalid_config") => t("dream_invalid_cap"),
                            _ => failure_text(&error),
                        };
                        match field_here {
                            Some(field) => this.field_error = Some((field, text)),
                            None => window.push_notification(Notification::error(text), cx),
                        }
                    }
                }
            },
        );
        cx.notify();
    }

    /// A máquina que sonha vai a todas as máquinas: cada uma decide sozinha se é ela.
    pub(in crate::app::settings) fn choose_machine(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert("machine".into()) {
            return;
        }
        let sends: Vec<(String, Api)> = self.targets.iter().filter_map(|t| t.api.clone().map(|api| (api.identity(), api))).collect();
        self.unconfirmed = self.targets.iter().filter(|t| t.api.is_none()).map(|t| t.label.clone()).collect();
        run(
            &self.runtime,
            async move {
                Ok(futures::future::join_all(sends.into_iter().map(|(machine, api)| {
                    let body = json!({ "machine": id });
                    async move { (machine, parse::<Config>(api.server_send(reqwest::Method::PUT, &["dream", "config"], Some(body), 20).await)) }
                }))
                .await)
            },
            window,
            cx,
            |this, result: Result<Vec<(String, Result<Config, Failure>)>, Failure>, window, cx| {
                this.busy.remove("machine");
                for (machine, reply) in result.unwrap_or_default() {
                    let Some(n) = this.slot_now(&machine) else { continue };
                    match reply {
                        Ok(config) => this.targets[n].answered(config),
                        Err(error) => {
                            this.unconfirmed.push(this.targets[n].label.clone());
                            // Não confirmou: o que ela disse antes não disputa com a escolha nova.
                            this.targets[n].error = Some(Hangar::fetch_failure(&error));
                        }
                    }
                }
                this.settle(window, cx);
                this.load(window, cx);
            },
        );
        cx.notify();
    }

    /// Ação da pessoa no servidor: falha vira aviso; sucesso relê o estado. `invalid`: a frase de quando o servidor recusa o
    /// valor da configuração.
    #[allow(clippy::too_many_arguments)]
    fn act(
        &mut self,
        busy: String,
        method: reqwest::Method,
        path: Vec<String>,
        query: Vec<(String, String)>,
        body: Option<Value>,
        invalid: Option<&'static str>,
        done: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.dreamer_for(&busy) else { return };
        if !self.busy.insert(busy.clone()) {
            return;
        }
        self.failed.take_if(|f| *f == busy);
        run(
            &self.runtime,
            async move {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                api.server_send_query(method, &path, &query, body, 30).await
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove(&busy);
                match result {
                    Ok(value) => {
                        done(this, value, window, cx);
                        this.load(window, cx);
                    }
                    Err(error) => {
                        this.failed = Some(busy.clone());
                        let text = match invalid {
                            Some(key) if error.code.as_deref() == Some("dream_invalid_config") => t(key),
                            _ => failure_text(&error),
                        };
                        window.push_notification(Notification::error(text), cx);
                    }
                }
            },
        );
        cx.notify();
    }

    /// Liga, desliga ou troca quem paga de vários projetos numa ida. A tela muda antes da resposta e, se o servidor
    /// recusar, volta como estava e relê; o aviso de erro diz o motivo.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::settings) fn update_projects(
        &mut self,
        busy: String,
        ids: Vec<String>,
        enabled: Option<bool>,
        mode: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.dreamer_for(&busy) else { return };
        if ids.is_empty() || !self.busy.insert(busy.clone()) {
            return;
        }
        self.failed.take_if(|f| *f == busy);
        let machine = api.identity();
        let before = self.status.as_mut().map(|s| patch_projects(&mut s.projects, &ids, enabled, mode)).unwrap_or_default();
        let mut patch = serde_json::Map::new();
        if let Some(on) = enabled {
            patch.insert("enabled".into(), json!(on));
        }
        if let Some(mode) = mode {
            patch.insert("mode".into(), json!(mode));
        }
        run(&self.runtime, send_projects(api, ids, patch), window, cx, move |this, result: Result<(), Failure>, window, cx| {
            this.busy.remove(&busy);
            match result {
                Ok(()) => this.load(window, cx),
                Err(error) => {
                    // Os ids se repetem entre máquinas: só volta atrás na lista de onde saiu.
                    if let Some(status) = this.status.as_mut().filter(|_| this.showing.as_deref() == Some(machine.as_str())) {
                        restore_projects(&mut status.projects, before);
                    }
                    this.failed = Some(busy);
                    window.push_notification(Notification::error(failure_text(&error)), cx);
                    // Um lote pode ter sido gravado antes da falha: relê para mostrar o que o servidor guardou.
                    this.load(window, cx);
                }
            }
        });
        cx.notify();
    }

    /// "Projetos novos" grava na máquina que sonha: muda na tela antes da resposta e volta se o servidor recusar. A
    /// resposta sem os dois campos é de servidor que não os guarda: não salvou.
    pub(in crate::app::settings) fn save_new_projects(&mut self, enabled: Option<bool>, mode: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.contains("config") || self.busy.contains(NEW_PROJECTS) {
            return;
        }
        let Some(api) = self.dreamer_for(NEW_PROJECTS) else { return };
        let machine = api.identity();
        let Some(config) = self.config_mut(&machine).filter(|c| c.new_projects().is_some()) else { return };
        let before = (config.new_projects_enabled, config.new_projects_mode.clone());
        let mut body = serde_json::Map::new();
        if let Some(on) = enabled {
            config.new_projects_enabled = Some(on);
            body.insert("new_projects_enabled".into(), json!(on));
        }
        if let Some(mode) = mode {
            config.new_projects_mode = Some(mode.into());
            body.insert("new_projects_mode".into(), json!(mode));
        }
        self.busy.insert(NEW_PROJECTS.into());
        self.failed.take_if(|f| *f == NEW_PROJECTS);
        run(
            &self.runtime,
            async move { parse::<Config>(api.server_send(reqwest::Method::PUT, &["dream", "config"], Some(Value::Object(body)), 20).await) },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove(NEW_PROJECTS);
                match result {
                    Ok(config) => {
                        if config.new_projects().is_none() {
                            this.failed = Some(NEW_PROJECTS.into());
                        }
                        this.store_config(&machine, config);
                        this.settle(window, cx);
                    }
                    Err(error) => {
                        // Só os dois campos: a máquina escolhida pode ter mudado durante a gravação.
                        if let Some(config) = this.config_mut(&machine) {
                            (config.new_projects_enabled, config.new_projects_mode) = before;
                        }
                        this.failed = Some(NEW_PROJECTS.into());
                        window.push_notification(Notification::error(failure_text(&error)), cx);
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// Grava a configuração na máquina que sonha e guarda a resposta dela. Reusa a chave "config" do andamento; `invalid` é a
    /// frase da recusa `dream_invalid_config`.
    fn put_dreamer_config(&mut self, body: Value, invalid: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.contains(NEW_PROJECTS) {
            // Nada foi enviado: sem a marca, o aviso da página diria que salvou.
            self.failed = Some("config".into());
            cx.notify();
            return;
        }
        let Some(machine) = self.dreamer_for("config").map(|api| api.identity()) else { return };
        let shown = move |this: &mut Self, reply: Value, window: &mut Window, cx: &mut Context<Self>| {
            let scan = scan_notice(&reply);
            let Ok(config) = serde_json::from_value::<Config>(reply) else {
                this.failed = Some("config".into());
                window.push_notification(Notification::error(tr("invalid_response")), cx);
                return;
            };
            this.store_config(&machine, config);
            if let Some((key, incomplete)) = scan {
                let notice = if incomplete { Notification::warning(t(key)) } else { Notification::info(t(key)) };
                window.push_notification(notice, cx);
            }
        };
        self.act("config".into(), reqwest::Method::PUT, path(&["dream", "config"]), Vec::new(), Some(body), invalid, shown, window, cx);
    }

    /// As pastas de projetos: os caminhos são da máquina que sonha.
    pub(in crate::app::settings) fn save_folders(&mut self, folders: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.put_dreamer_config(json!({ "project_folders": folders }), Some("dream_folders_invalid"), window, cx);
    }

    /// Modelo e esforço: é a máquina que sonha que os usa.
    pub(in crate::app::settings) fn save_claude(&mut self, change: super::private_memory::ClaudeChange, window: &mut Window, cx: &mut Context<Self>) {
        let mut body = serde_json::Map::new();
        if let Some(model) = change.model {
            body.insert("model".into(), json!(model));
        }
        if let Some(effort) = change.effort {
            body.insert("effort".into(), json!(effort));
        }
        self.put_dreamer_config(Value::Object(body), None, window, cx);
    }

    pub(in crate::app::settings) fn run_now(&mut self, project: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let body = project.as_ref().map_or_else(|| json!({}), |id| json!({ "project": id }));
        let busy = format!("run:{}", project.unwrap_or_default());
        self.act(busy, reqwest::Method::POST, path(&["dream", "run"]), Vec::new(), Some(body), None, |_, _, _, _| {}, window, cx);
    }

    pub(in crate::app::settings) fn update_project(&mut self, id: &str, body: Value, window: &mut Window, cx: &mut Context<Self>) {
        let query = vec![("id".to_owned(), id.to_owned())];
        self.act(format!("project:{id}"), reqwest::Method::PUT, path(&["dream", "project"]), query, Some(body), None, |_, _, _, _| {}, window, cx);
    }

    /// Desfaz só o projeto da linha: a rodada da noite cobre vários.
    pub(in crate::app::settings) fn undo(&mut self, run_id: String, project: String, window: &mut Window, cx: &mut Context<Self>) {
        let path = path(&["dream", "runs", &run_id, "undo"]);
        let query = vec![("project".to_owned(), project.clone())];
        self.act(undo_key(&run_id, &project), reqwest::Method::POST, path, query, None, None, |this, value, window, cx| {
            let Ok(reply) = serde_json::from_value::<UndoReply>(value) else {
                window.push_notification(Notification::error(tr("invalid_response")), cx);
                return;
            };
            let failed: Vec<&UndoResult> = reply.results.iter().filter(|r| !r.ok).collect();
            if failed.is_empty() {
                window.push_notification(Notification::success(t("dream_undo_done")), cx);
            }
            for result in failed {
                let machine = this.machine_label(&result.machine);
                let text = match &result.error {
                    Some(code) => format!("{machine}: {}", error_text(code)),
                    None => tr_shared("dream_undo_failed", &[("machine", &machine)]),
                };
                window.push_notification(Notification::warning(text), cx);
            }
        }, window, cx);
    }

    /// Este projeto está sendo desfeito nesta rodada.
    pub(in crate::app::settings) fn undoing(&self, run: &str, project: &str) -> bool {
        self.busy.contains(&undo_key(run, project))
    }

    pub(in crate::app::settings) fn dismiss(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let body = json!({ "index": index });
        self.act(format!("dismiss:{index}"), reqwest::Method::POST, path(&["dream", "suggestions", "dismiss"]), Vec::new(), Some(body), None,
            |_, _, _, _| {}, window, cx);
    }

    /// `project` `None` = a rodada inteira (o bloco "Sonhou").
    pub(in crate::app::settings) fn open_changes(&mut self, run_id: String, project: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(api) = self.dreamer() {
            self.show_changes(api, run_id, project, window, cx);
        }
    }

    /// Como [Self::open_changes], para uma rodada da "Atividade recente".
    pub(in crate::app::settings) fn open_activity_changes(&mut self, run_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(api) = self.activity_source() {
            self.show_changes(api, run_id, None, window, cx);
        }
    }

    /// A atividade vem da ativa, que lê as rodadas na máquina que ela mesma aponta ou, sem nenhuma, nela própria. `None` = ainda
    /// não se sabe qual, ou ela não está neste app.
    pub(in crate::app::settings) fn activity_source(&self) -> Option<Api> {
        let active = self.targets.iter().find(|t| t.active)?;
        let config = active.config.as_ref()?;
        if config.machine.is_empty() {
            return active.api.clone();
        }
        self.targets.iter().find(|t| t.id() == Some(config.machine.as_str()))?.api.clone()
    }

    fn show_changes(&mut self, api: Api, run_id: String, project: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let labels = self
            .targets
            .iter()
            .filter_map(|t| t.config.as_ref().map(|c| (c.this_machine.clone(), t.label.clone())))
            .collect();
        let names = self.status.iter().flat_map(|s| &s.projects).map(|p| (p.id.clone(), p.name.clone())).collect();
        let changes = cx.new(|cx| Changes::new(api, runtime, run_id, project, (labels, names), window, cx));
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(t("dream_changes")).w(px(760.)).max_w_full().child(changes.clone()));
    }

    pub(in crate::app::settings) fn machine_label(&self, id: &str) -> String {
        self.targets
            .iter()
            .find(|t| t.id() == Some(id))
            .map(|t| t.label.clone())
            .or_else(|| self.off.iter().find(|o| o.id.as_deref() == Some(id)).map(|o| o.label.clone()))
            .unwrap_or_else(|| id.to_owned())
    }

    /// O que o topo da página Memória mostra do Sonho: ligado e o horário, quando a configuração já veio.
    pub(super) fn schedule(&self) -> Option<(bool, String)> {
        self.config().map(|c| (c.enabled, c.hour.clone()))
    }

    /// Sonhando agora: rodada no ar ou o pedido do "Sonhar agora" ainda sem resposta.
    pub(super) fn dreaming(&self) -> bool {
        self.progress.is_some() || self.status.as_ref().is_some_and(|s| s.running.is_some()) || self.busy.iter().any(|b| b.starts_with("run:"))
    }

    /// Há projeto para sonhar: sem nenhum, o "Sonhar agora" não tem o que fazer.
    pub(super) fn has_projects(&self) -> bool {
        self.status.as_ref().is_some_and(|s| !s.projects.is_empty())
    }

    /// "Sonhar agora" acabaria na hora: todos os projetos desligados e nenhum arquivo global de preferências a gravar.
    pub(super) fn nothing_to_dream(&self) -> bool {
        let user_memory = self.config().is_some_and(|c| c.user_memory);
        self.status.as_ref().is_some_and(|s| !s.projects.is_empty() && s.projects.iter().all(|p| !p.enabled) && (s.private_memory || !user_memory))
    }

    /// Já leu o estado da máquina que sonha.
    pub(super) fn ready(&self) -> bool { self.config().is_some() && self.status.is_some() }

    /// O projeto que a rodada no ar está organizando, e quantas conversas novas ele tinha.
    pub(super) fn organizing(&self) -> Option<(String, Option<u64>)> {
        let p = self.progress.as_ref()?;
        let current = p.current.and_then(|i| p.projects.get(i))?;
        let sessions = self.status.as_ref().and_then(|s| s.projects.iter().find(|x| x.id == current.id)).and_then(|x| x.new_sessions);
        Some((display_name(current), sessions))
    }

    /// Sonhar agora em todos os projetos ligados.
    pub(super) fn run_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_now(None, window, cx);
    }

    /// O nome da máquina que sonha, para o seletor de pasta.
    pub(super) fn dreamer_label(&self) -> String {
        self.slot().map(|n| self.targets[n].label.clone()).unwrap_or_default()
    }

    /// Notas novas da rodada que acabou com a página aberta.
    pub(super) fn finished_new_notes(&self) -> Option<usize> {
        let f = self.finished.as_ref()?;
        Some(f.projects.iter().filter_map(|p| p.notes).map(|n| n.new).sum())
    }

    /// A rodada no ar ou como a última terminou, para a faixa da aba Sonho.
    pub(in crate::app::settings) fn round(&self) -> Option<Round> {
        if let Some(p) = &self.progress {
            let active: Vec<&ProjectProgress> = p.projects.iter().filter(|x| x.status != "skipped").collect();
            let current = p.current.and_then(|i| p.projects.get(i));
            let n = current.and_then(|c| active.iter().position(|x| x.id == c.id)).map_or(0, |i| i + 1);
            let clock = tr("memory_page_round_since").replace("{inicio}", &span(since(&p.started_at))).replace("{ativo}", &span(since(&p.last_activity_at)));
            return Some(Round {
                state: RoundState::Running { fraction: fraction(p), stopping: p.stopping || self.busy.contains("stop") },
                title: current.map_or_else(|| tr("memory_page_dreaming_button"), |c| tr("memory_page_round_running").replace("{projeto}", &display_name(c))),
                text: tr("memory_page_round_place").replace("{n}", &n.to_string()).replace("{total}", &active.len().to_string()).replace("{valor}", &number(p.spent_usd)),
                detail: current.map(progress_line).into_iter().chain([clock]).collect::<Vec<_>>().join(" · "),
            });
        }
        let f = self.finished.as_ref()?;
        let active: Vec<&ProjectProgress> = f.projects.iter().filter(|x| x.status != "skipped").collect();
        let done = active.iter().filter(|x| x.status == "done").count();
        let mut detail = vec![
            tr_shared("dream_progress_done", &[("ago", &span(since(&f.last_activity_at)))]),
            tr_shared("dream_progress_done_sub", &[
                ("done", &done.to_string()),
                ("total", &active.len().to_string()),
                ("cost", &number(f.spent_usd)),
                ("duration", &span(between(&f.started_at, &f.last_activity_at))),
            ]),
        ];
        if let Some(c) = self.config().filter(|c| c.enabled) { detail.push(tr_shared("dream_progress_next", &[("hour", &c.hour)])); }
        let detail = detail.join(" · ");
        if active.iter().any(|x| x.status == "stopped") {
            return Some(Round { state: RoundState::Ended(f.run_id.clone()), title: tr("memory_page_round_stopped"), text: tr("memory_page_round_stopped_sub"), detail });
        }
        if done == 0 && let Some(error) = active.iter().find_map(|x| x.error.clone()) {
            let busy = self.busy.iter().any(|b| b.starts_with("run:"));
            return Some(Round { state: RoundState::Failed { busy }, title: t("dream_progress_failed"), text: error_text(&error), detail: String::new() });
        }
        let text = match done {
            0 => tr("memory_page_round_done_none"),
            1 => tr("memory_page_round_done_one"),
            n => tr("memory_page_round_done_many").replace("{n}", &n.to_string()),
        };
        Some(Round { state: RoundState::Ended(f.run_id.clone()), title: tr("memory_page_round_done"), text, detail })
    }
}

// Peças da linha de projeto do Sonho: quem as desenha é a animação da novidade (`news/memory_dream.rs`); só o
// `file_button` serve também ao diálogo de mudanças.

/// O que se sabe do projeto numa linha: máquinas, conversas novas e o último sonho (quando e quanto custou).
pub(crate) fn facts(machines: String, new_sessions: u64, last: Option<(String, f64)>) -> String {
    let last = last
        .map(|(when, cost)| tr_shared("dream_last", &[("when", &when), ("cost", &usd(cost))]))
        .unwrap_or_else(|| t("dream_never"));
    let sessions = tr_shared("dream_new_sessions", &[("n", &new_sessions.to_string())]);
    [machines, sessions, last]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn project_switch(project_id: &str, name: &str, enabled: bool) -> Switch {
    Switch::new(SharedString::from(format!("dream-project-{project_id}")))
        .checked(enabled)
        .accessibility_label(format!("{}, {}", t("dream_project_enabled"), name))
}

/// "Quem paga": uma silhueta só, o escolhido com o fundo de destaque, como os segmentados das Configurações.
/// Só desenhado, fora da ordem do Tab.
pub(crate) fn mode_picker(project_id: &str, mode: &str, cx: &App) -> Div {
    let modes = [("key", "dream_mode_key"), ("account", "dream_mode_account")];
    div().flex().rounded(px(6.)).border_1().border_color(theme::border_strong()).overflow_hidden().children(modes.iter().enumerate().map(
        |(n, &(choice, key))| {
            let on = mode == choice;
            Button::new(SharedString::from(format!("dream-mode-{project_id}-{choice}")))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(if on { theme::accent_dim() } else { transparent_black() })
                        .foreground(if on { theme::accent_text() } else { theme::muted() })
                        .hover(theme::hover())
                        .active(theme::hover()),
                )
                .small()
                .h(px(28.))
                .px(px(11.))
                .rounded(px(0.))
                .text_color(if on { theme::accent_text() } else { theme::muted() })
                .when(on, |el| el.bg(theme::accent_dim()))
                .when(n == 0, |el| el.border_r_1().border_color(theme::border_strong()))
                .selected(on)
                .label(t(key))
                .tab_stop(false)
        },
    ))
}

/// Sonhar agora; `running` troca o rótulo por Sonhando…. Quem chama escolhe a variante (a da seção é a principal).
pub(crate) fn run_button(id: impl Into<ElementId>, running: bool) -> Button {
    Button::new(id).small().icon(IconName::Play).label(t(if running { "dream_running" } else { "dream_run_now" }))
}

pub(crate) fn changes_button(project_id: &str) -> Button {
    Button::new(SharedString::from(format!("dream-changes-{project_id}"))).ghost().small().icon(IconName::FileText).label(t("dream_changes"))
}

pub(crate) fn undo_button(project_id: &str) -> Button {
    Button::new(SharedString::from(format!("dream-undo-{project_id}"))).ghost().small().icon(IconName::Undo2).label(t("dream_undo"))
}

pub(crate) fn refresh_button() -> Button {
    Button::new("dream-refresh").ghost().small().icon(IconName::RefreshCw).accessibility_label(tr("reload")).tooltip(tr("reload"))
}

/// Cabeçalho "Projetos" com as ações da seção (recarregar e sonhar todos). Sonhando, o bloco de andamento
/// acima toma o lugar do "Sonhar agora".
pub(crate) fn projects_head(refresh: Button, run_all: Option<Button>) -> Div {
    let actions = div().flex().items_center().gap_2().child(refresh).children(run_all).into_any_element();
    section_head(IconName::Folder, t("dream_projects"), None, Some(actions), px(0.))
}

pub(crate) fn row_frame(project_id: &str) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("dream-row-{project_id}")))
        .mt(px(-1.))
        .border_t_1()
        .border_color(theme::border())
        .px_4()
        .py(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
}

/// Nome do projeto e os fatos dele, com o interruptor à direita.
pub(crate) fn row_head(name: String, facts: impl IntoElement, switch: Switch) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(14.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::text()).truncate().child(name))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(facts)),
        )
        .child(switch)
}

/// Barra de baixo da linha: quem paga à esquerda, as ações à direita.
pub(crate) fn row_bar(picker: Div, run: Button, changes: Option<Button>, undo: Option<Button>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(div().text_xs().text_color(theme::muted()).child(t("dream_mode")))
        .child(picker)
        .child(div().flex_1())
        .child(run)
        .children(changes)
        .children(undo)
}

/// Um arquivo da lista "O que mudou", com a etiqueta (nova, alterada, removida) na cor dela.
pub(crate) fn file_button(id: impl Into<ElementId>, file: String, key: &str, picked: bool) -> Button {
    Button::new(id).ghost().small().justify_start().selected(picked).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).child(file))
            .child(
                div()
                    .text_xs()
                    .text_color(match key {
                        "dream_file_added" => theme::success(),
                        "dream_file_removed" => theme::removed(),
                        _ => theme::muted(),
                    })
                    .child(t(key)),
            ),
    )
}

impl Changes {
    fn new(api: Api, runtime: Arc<Runtime>, run_id: String, project: Option<String>,
        (labels, names): (HashMap<String, String>, HashMap<String, String>), window: &mut Window, cx: &mut Context<Self>) -> Self {
        run(
            &runtime,
            async move { parse::<RunDetail>(api.server_read(&["dream", "runs", &run_id], &[], 20).await) },
            window,
            cx,
            move |this, result, _, _| {
                // A rodada da noite traz todos os projetos; a linha mostra só o dela.
                this.detail = Some(result.map_err(|e| failure_text(&e)).map(|detail| {
                    detail.projects.into_iter().filter(|p| project.as_ref().is_none_or(|id| &p.project == id)).collect()
                }));
            },
        );
        Self { labels, names, detail: None, pick: None }
    }
}

impl Render for Changes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().id("dream-changes").max_h(px(560.)).overflow_y_scroll().flex().flex_col().gap(px(14.));
        let projects = match &self.detail {
            None => return body.child(div().id("dream-changes-loading").role(Role::Status).child(muted(tr("loading")))),
            Some(Err(error)) => return body.child(alert("dream-changes-error", error.clone())),
            Some(Ok(projects)) => projects.clone(),
        };
        let place_block = |pi: usize, li: usize, place: &Place| {
            let files = file_changes(place);
            let picked = self.pick.as_ref().filter(|(p, l, _)| *p == pi && *l == li).map(|(_, _, f)| f.clone());
            let machine = self.labels.get(&place.machine).unwrap_or(&place.machine);
            let head = format!("{machine} · {}", place.root);
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(head))
                .children(place.error.clone().map(|e| alert(SharedString::from(format!("dream-place-error-{pi}-{li}")), error_text(&e))))
                .children(files.into_iter().map(|(file, key)| {
                    let on = picked.as_deref() == Some(file.as_str());
                    let chosen = file.clone();
                    file_button(SharedString::from(format!("dream-file-{pi}-{li}-{file}")), file, key, on)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick = if on { None } else { Some((pi, li, chosen.clone())) };
                            cx.notify();
                        }))
                }))
                .children(picked.map(|file| {
                    let old = place.before.get(&file).map(String::as_str).unwrap_or_default();
                    let new = place.after.get(&file).map(String::as_str).unwrap_or_default();
                    div()
                        .id(SharedString::from(format!("dream-diff-{pi}-{li}")))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme::border())
                        .children(editdiff::diff(old, new).into_iter().take(LINES_MAX).map(|line| {
                            let kind = match line.op {
                                Op::Add => LineKind::Add,
                                Op::Del => LineKind::Del,
                                Op::Same => LineKind::Context,
                            };
                            line_row(kind, line.old, line.new, SharedString::from(line.text), true)
                        }))
                }))
        };
        body.children(projects.iter().enumerate().filter(|(_, p)| !p.places.is_empty() || !p.dropped.is_empty()).map(|(pi, project)| {
            let dropped = dropped_lines(&project.dropped);
            let head = project.places.is_empty().then(|| {
                let name = self.names.get(&project.project).unwrap_or(&project.project).clone();
                div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(name)
            });
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(project.places.iter().enumerate().map(|(li, place)| place_block(pi, li, place)))
                .children((!dropped.is_empty()).then(|| {
                    div().flex().flex_col().gap(px(6.)).children(head).children(dropped.into_iter().map(muted))
                }))
        }))
    }
}

impl Calls {
    fn new(api: Api, runtime: Arc<Runtime>, run_id: String, project: String, live: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut calls = Self {
            api,
            runtime,
            run_id,
            project,
            live,
            list: None,
            unread: 0,
            pick: None,
            detail: None,
            show_prompt: false,
            list_seq: 0,
            detail_seq: 0,
            seen: None,
            detail_at: None,
            detail_pending: false,
            detail_dirty: false,
        };
        calls.load_list(window, cx);
        calls
    }

    fn load_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list_seq += 1;
        let seq = self.list_seq;
        let (api, run_id, project) = (self.api.clone(), self.run_id.clone(), self.project.clone());
        run(
            &self.runtime,
            async move { parse::<CallList>(api.server_read(&["dream", "runs", &run_id, "calls"], &[("project", &project)], 20).await) },
            window,
            cx,
            move |this, result, window, cx| match result {
                _ if seq != this.list_seq => {}
                Ok(list) => {
                    // Sem escolha, abre a chamada que está trabalhando; senão a primeira.
                    if this.pick.is_none() {
                        this.pick = list.calls.iter().find(|c| c.status == "running").or(list.calls.first()).map(|c| c.n);
                        this.load_detail(window, cx);
                    }
                    this.unread = list.unread;
                    this.list = Some(Ok(list.calls));
                }
                Err(error) => this.list = Some(Err(failure_text(&error))),
            },
        );
    }

    fn load_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.pick else { return };
        self.detail_seq += 1;
        self.detail_at = Some(std::time::Instant::now());
        (self.detail_pending, self.detail_dirty) = (true, false);
        let seq = self.detail_seq;
        let (api, run_id, project) = (self.api.clone(), self.run_id.clone(), self.project.clone());
        run(
            &self.runtime,
            async move {
                let n = n.to_string();
                parse::<CallDetail>(api.server_read(&["dream", "runs", &run_id, "calls", &n], &[("project", &project)], 20).await)
            },
            window,
            cx,
            move |this, result, window, cx| {
                // Resposta de um pedido já trocado (outra chamada escolhida) não vale nem solta o pendente.
                if seq != this.detail_seq || this.pick != Some(n) {
                    return;
                }
                this.detail = Some(result.map_err(|e| failure_text(&e)));
                this.detail_pending = false;
                if this.detail_dirty {
                    this.load_detail(window, cx);
                }
            },
        );
    }

    /// Andamento novo. A lista só se relê quando o projeto mudou de fase ou terminou uma chamada; o detalhe da
    /// escolhida que ainda trabalha, no máximo a cada 2 s. O fim da rodada relê os dois uma última vez.
    fn refresh(&mut self, live_run: Option<&str>, seen: Option<(String, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        self.live = live_run == Some(self.run_id.as_str());
        let ended = !self.live;
        if ended || seen != self.seen {
            self.seen = seen;
            self.load_list(window, cx);
        }
        let picked_running = self.detail.as_ref().and_then(|d| d.as_ref().ok()).is_none_or(|d| d.meta.status == "running");
        let due = self.detail_at.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(2));
        if picked_running && (ended || due) {
            if self.detail_pending {
                self.detail_dirty = true;
            } else {
                self.load_detail(window, cx);
            }
        }
    }

    fn choose(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.pick = Some(n);
        self.detail = None;
        self.show_prompt = false;
        self.load_detail(window, cx);
        cx.notify();
    }
}

impl Render for Calls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().id("dream-calls").h(px(520.)).flex().gap(px(14.));
        let calls = match &self.list {
            None => return body.child(div().id("dream-calls-loading").role(Role::Status).child(muted(tr("loading")))),
            Some(Err(error)) => return body.child(alert("dream-calls-error", error.clone())),
            Some(Ok(calls)) => calls.clone(),
        };
        let unread = (self.unread > 0).then(|| tr_shared("dream_calls_unread", &[("n", &self.unread.to_string())]));
        if calls.is_empty() && !self.live {
            return body.child(muted(unread.unwrap_or_else(|| t("dream_calls_empty"))));
        }
        let labels: Vec<&str> = calls.iter().map(|c| c.label.as_str()).collect();
        // O organizador só começa depois dos analisadores: enquanto isso aparece esperando.
        let waiting = self.live && self.project != "user" && calls.iter().all(|c| c.kind == "analyzer");
        let rows: Vec<AnyElement> = calls
            .iter()
            .map(|c| {
                let on = self.pick == Some(c.n);
                let n = c.n;
                let sub = match c.status.as_str() {
                    "running" => tr_shared("dream_call_running", &[("elapsed", &span(since(&c.started_at)))]),
                    "failed" => c.error.as_deref().map(error_text).unwrap_or_default(),
                    _ => call_meta(c),
                };
                Button::new(SharedString::from(format!("dream-call-{n}")))
                    .ghost()
                    .w_full()
                    .h_auto()
                    .justify_start()
                    .selected(on)
                    .accessibility_label(call_title(&c.label, &labels))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(n, window, cx)))
                    .child(
                        div()
                            .w_full()
                            .py(px(4.))
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .text_sm()
                                    .text_color(theme::text())
                                    .child(status_mark(&c.status, &format!("call-{n}")))
                                    .child(call_title(&c.label, &labels)),
                            )
                            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().text_left().child(sub)),
                    )
                    .into_any_element()
            })
            .collect();
        let organizer = waiting.then(|| {
            div()
                .px_3()
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().flex().items_center().gap(px(7.)).text_sm().child(status_mark("waiting", "organizer")).child(t("dream_call_organizer")))
                .child(div().text_xs().text_color(theme::muted()).child(t("dream_call_waiting")))
        });
        let list = div()
            .id("dream-calls-list")
            .w(relative(0.38))
            .flex_shrink_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
            .children(organizer)
            .children(unread.map(|text| div().px_3().py(px(8.)).text_xs().text_color(theme::muted()).whitespace_normal().child(text)));
        let detail = match &self.detail {
            None if self.pick.is_some() => div().id("dream-call-loading").role(Role::Status).child(muted(tr("loading"))).into_any_element(),
            None => div().into_any_element(),
            Some(Err(error)) => alert("dream-call-error", error.clone()).into_any_element(),
            Some(Ok(detail)) => {
                let meta = &detail.meta;
                let head = match meta.status.as_str() {
                    "running" => div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .text_xs()
                        .text_color(theme::muted())
                        .child(pulse_dot("detail", 7.))
                        .child(format!("{} · {}", model_name(&meta.model), tr_shared("dream_call_running", &[("elapsed", &span(since(&meta.started_at)))]))),
                    _ => div().text_xs().text_color(theme::muted()).child(format!("{} · {}", model_name(&meta.model), call_meta(meta))),
                };
                let prompt_open = self.show_prompt;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(head)
                    .children(meta.error.as_deref().map(|e| alert("dream-call-failed", error_text(e))))
                    .children(detail.steps.iter().map(step_view))
                    .child(
                        Button::new("dream-call-prompt")
                            .ghost()
                            .small()
                            .justify_start()
                            .label(t("dream_call_prompt"))
                            .selected(prompt_open)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_prompt = !prompt_open;
                                cx.notify();
                            })),
                    )
                    .when(prompt_open, |el| el.child(code_box(detail.prompt.clone())))
                    .into_any_element()
            }
        };
        body.child(list)
            .child(div().w(px(1.)).h_full().bg(theme::border()))
            .child(div().id("dream-call-detail").flex_1().min_w_0().overflow_y_scroll().child(detail))
    }
}

/// Bolinha que pulsa: algo está trabalhando agora. Fora de foco fica parada.
pub(in crate::app::settings) fn pulse_dot(id: &str, size: f32) -> AnyElement {
    let dot = div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(theme::accent());
    if !super::super::chrome::window_active() {
        return dot.into_any_element();
    }
    dot
        .with_animation(SharedString::from(format!("dream-pulse-{id}")), Animation::new(Duration::from_millis(1200)).repeat(), |el, t| {
            el.opacity(0.3 + 0.7 * (0.5 + 0.5 * (t * std::f32::consts::TAU).cos()))
        })
        .into_any_element()
}

/// Marca da chamada na lista: pulsando, feita, falhou ou esperando.
fn status_mark(status: &str, id: &str) -> AnyElement {
    match status {
        "running" => pulse_dot(id, 7.),
        "done" => chrome::small_icon(IconName::Check, 13., theme::success()).into_any_element(),
        "failed" => chrome::small_icon(IconName::CircleX, 13., theme::danger()).into_any_element(),
        _ => chrome::small_icon(IconName::Circle, 11., theme::muted()).into_any_element(),
    }
}

fn step_view(step: &Step) -> AnyElement {
    match step {
        Step::Text { text } => div().text_sm().text_color(theme::text()).whitespace_normal().child(text.clone()).into_any_element(),
        Step::Tool { tool, target, detail } => {
            let (icon, verb) = match tool.as_str() {
                "Read" => (IconName::FileText, t("dream_call_read")),
                "Write" => (IconName::Pencil, t("dream_call_wrote")),
                "Edit" | "MultiEdit" => (IconName::Pencil, t("dream_call_edited")),
                "Glob" | "Grep" => (IconName::Search, t("dream_call_searched")),
                other => (IconName::Activity, other.to_owned()),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .text_color(theme::muted())
                        .child(chrome::small_icon(icon, 12., theme::muted()))
                        .child(verb)
                        .children(target.clone().map(|target| {
                            div().px(px(5.)).rounded(px(4.)).bg(theme::inset()).font_family(theme::MONO).text_color(theme::text()).child(target)
                        })),
                )
                .children(detail.clone().map(code_box))
                .into_any_element()
        }
    }
}

fn code_box(text: String) -> Div {
    div()
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::inset())
        .p(px(10.))
        .text_xs()
        .font_family(theme::MONO)
        .whitespace_normal()
        .child(text)
}

pub(in crate::app::settings) fn is_active(status: &str) -> bool {
    matches!(status, "reading" | "analyzing" | "organizing" | "writing")
}

/// Nome do projeto no andamento; o `user` é a passada da memória do usuário.
fn display_name(p: &ProjectProgress) -> String {
    if p.id == "user" { t("dream_progress_user") } else { p.name.clone() }
}

/// O que o projeto em andamento está fazendo, com o nome dele ("hangar · conversa 34 de 85").
fn progress_line(p: &ProjectProgress) -> String {
    let project = display_name(p);
    let analyzers = p.calls_total.saturating_sub(1);
    match p.status.as_str() {
        "reading" => tr_shared("dream_progress_reading", &[("project", &project)]),
        "analyzing" => tr_shared(
            "dream_progress_analyzing",
            &[("project", &project), ("done", &p.calls_done.min(analyzers).to_string()), ("total", &analyzers.to_string())],
        ),
        "organizing" => tr_shared("dream_progress_organizing", &[("project", &project)]),
        "writing" => tr_shared("dream_progress_writing", &[("project", &project)]),
        _ => project,
    }
}

/// A linha do projeto enquanto ele sonha: a contagem das conversas; nas outras fases, a fase.
pub(in crate::app::settings) fn row_activity(p: &ProjectProgress) -> String {
    let analyzers = p.calls_total.saturating_sub(1);
    match p.status.as_str() {
        "analyzing" => tr_shared("dream_row_running", &[("done", &p.calls_done.min(analyzers).to_string()), ("total", &analyzers.to_string())]),
        _ => progress_line(p),
    }
}

pub(in crate::app::settings) fn notes_summary(notes: Option<NoteCounts>) -> String {
    let Some(n) = notes else { return t("dream_notes_none") };
    let parts: Vec<String> = [("dream_notes_new", n.new), ("dream_notes_changed", n.changed), ("dream_notes_removed", n.removed)]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| tr_shared(key, &[("n", &count.to_string())]))
        .collect();
    if parts.is_empty() { t("dream_notes_none") } else { parts.join(", ") }
}

/// Quanto da rodada andou: projetos acabados contam inteiros, o atual pela parte das chamadas.
fn fraction(p: &Progress) -> f32 {
    let active: Vec<&ProjectProgress> = p.projects.iter().filter(|x| x.status != "skipped").collect();
    if active.is_empty() {
        return 0.;
    }
    let sum: f32 = active
        .iter()
        .map(|x| match x.status.as_str() {
            "done" | "failed" | "stopped" => 1.,
            "queued" => 0.,
            _ if x.calls_total > 0 => x.calls_done as f32 / x.calls_total as f32,
            _ => 0.,
        })
        .sum();
    (sum / active.len() as f32).clamp(0., 1.)
}

fn since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds().max(0)).unwrap_or(0)
}

fn run_id_prefix(run_id: &str) -> &str {
    run_id.get(..15).unwrap_or(run_id)
}

fn between(from: &str, to: &str) -> i64 {
    match (chrono::DateTime::parse_from_rfc3339(from), chrono::DateTime::parse_from_rfc3339(to)) {
        (Ok(a), Ok(b)) => (b - a).num_seconds().max(0),
        _ => 0,
    }
}

fn span(seconds: i64) -> String {
    match seconds {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// "6 passos · 42 s · US$ 0.04" de uma chamada que acabou; sem custo (morta sem a linha final), "custo desconhecido".
fn call_meta(c: &CallMeta) -> String {
    let duration = c.ended_at.as_deref().map(|end| span(between(&c.started_at, end))).unwrap_or_default();
    let full = tr_shared("dream_call_meta", &[("steps", &c.steps.to_string()), ("duration", &duration), ("cost", "")]);
    // A frase termina em "· US$ {cost}" nos dois idiomas: o custo entra pela chave própria.
    let base = full.rsplit_once(" · ").map_or(full.as_str(), |(head, _)| head);
    let cost = match c.cost_usd {
        Some(cost) => tr_shared("dream_call_cost", &[("cost", &usd(cost))]),
        None => t("dream_call_cost_unknown"),
    };
    format!("{base} · {cost}")
}

/// Nome da chamada pelo arquivo que ela leu: `s3-p0.txt` é a conversa 4 (com a parte, quando ela tem mais de uma),
/// `memory-vps-1.txt` as notas daquela máquina.
fn call_title(label: &str, labels: &[&str]) -> String {
    match label {
        "organizer" => return t("dream_call_organizer"),
        "user" => return t("dream_progress_user"),
        _ => {}
    }
    if let Some(machine) = label.strip_prefix("memory-").and_then(|r| r.strip_suffix(".txt")).and_then(|r| r.rsplit_once('-')).map(|(m, _)| m) {
        return tr_shared("dream_call_notes_from", &[("machine", machine)]);
    }
    let parsed = label.strip_prefix('s').and_then(|r| r.strip_suffix(".txt")).and_then(|r| r.split_once("-p"));
    let Some((Ok(session), Ok(part))) = parsed.map(|(s, p)| (s.parse::<usize>(), p.parse::<usize>())) else { return label.to_owned() };
    let prefix = format!("s{session}-p");
    if labels.iter().filter(|l| l.starts_with(&prefix)).count() > 1 {
        tr_shared("dream_call_conversation_part", &[("n", &(session + 1).to_string()), ("part", &(part + 1).to_string())])
    } else {
        tr_shared("dream_call_conversation", &[("n", &(session + 1).to_string())])
    }
}

/// `claude-haiku-5-5` → `Haiku`.
fn model_name(model: &str) -> String {
    let family = model.split('-').nth(1).unwrap_or(model);
    let mut chars = family.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// Lê o `events` do sonho e manda cada andamento; caiu, avisa e volta com espera crescente.
async fn progress_stream(api: Api, tx: async_channel::Sender<StreamEvent>) {
    use eventsource_stream::Eventsource;
    use futures::StreamExt;
    let mut delay = 1u64;
    let mut lost = false;
    loop {
        crate::api::route::ensure(&api).await;
        if let Ok(response) = api.server_events(&["dream", "events"]).await {
            delay = 1;
            if std::mem::take(&mut lost) && tx.send(StreamEvent::Reconnected).await.is_err() {
                return;
            }
            // O servidor manda um comentário a cada 10 s, que o leitor de eventos não repassa: o prazo fica nos bytes.
            let bytes = futures::stream::unfold(Box::pin(response.bytes_stream()), |mut stream| async move {
                match tokio::time::timeout(Duration::from_secs(25), stream.next()).await {
                    Ok(Some(chunk)) => Some((chunk, stream)),
                    _ => None,
                }
            });
            let mut events = Box::pin(bytes.eventsource());
            while let Some(Ok(item)) = events.next().await {
                if item.event != "progress" {
                    continue;
                }
                let Ok(progress) = serde_json::from_str::<Option<Progress>>(&item.data) else { continue };
                if tx.send(StreamEvent::Progress(progress)).await.is_err() {
                    return;
                }
            }
            crate::api::route::forget(&api);
        }
        if !lost {
            lost = true;
            if tx.send(StreamEvent::Lost).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(30);
    }
}

fn t(key: &str) -> String {
    tr_shared(key, &[])
}

fn undo_key(run: &str, project: &str) -> String {
    format!("undo:{run}:{project}")
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

/// Quanto esperar para reler sozinho o que falhou; da terceira vez em diante, sempre o maior.
fn retry_wait(tries: usize) -> Duration {
    Duration::from_secs(match tries {
        0 => 3,
        1 => 10,
        _ => 30,
    })
}

/// Falta a contagem de algum projeto ligado.
fn uncounted(status: &Status) -> bool {
    status.projects.iter().any(|p| p.enabled && (p.new_sessions.is_none() || p.count_error.is_some()))
}

fn parse<T: DeserializeOwned>(value: Result<Value, Failure>) -> Result<T, Failure> {
    value.and_then(|v| serde_json::from_value(v).map_err(|_| Failure::local(tr("invalid_response"))))
}

/// Marca do servidor antes do motivo da IA da Memória, que falhou antes do pagador do Sonho.
const MEMORY_AI_MARK: &str = "memory_ai:";

/// Código do servidor ("dream_memory_changed: vps, notebook") na frase dele, com o resto como detalhe.
pub(in crate::app::settings) fn error_text(raw: &str) -> String {
    let (code, memory_ai) = raw
        .split_once(MEMORY_AI_MARK)
        .map_or((raw, ""), |(own, why)| (own.trim_end_matches([' ', ':', ';']), why.trim()));
    let (head, rest) = code.split_once(':').map_or((code.trim(), ""), |(h, r)| (h.trim(), r.trim()));
    let key = format!("dream_error_{head}");
    let mut text = tr_shared(&key, &[("detail", rest)]);
    if text == key {
        text = tr_shared("dream_error_generic", &[("detail", code)]);
    }
    // A frase da recusa não diz o que recusou, e nenhuma fala da IA da Memória.
    let refused = if head == "dream_rejected" { rest } else { "" };
    let key = format!("dream_memory_ai_{memory_ai}");
    let translated = tr_shared(&key, &[]);
    // Servidor anterior manda a frase pronta em vez do código.
    let memory_ai = if translated == key { memory_ai } else { translated.as_str() };
    let reasons: Vec<&str> = [refused, memory_ai].into_iter().filter(|r| !r.is_empty()).collect();
    if reasons.is_empty() { text } else { format!("{text} ({})", reasons.join("; ")) }
}

/// A frase da busca de projetos nas pastas recém-salvas, e se ela deixou algo sem ler; terminada, nada a dizer.
fn scan_notice(reply: &Value) -> Option<(&'static str, bool)> {
    match reply["project_folders_scan"].as_str()? {
        "running" => Some(("dream_folders_scan_running", false)),
        "partial" => Some(("dream_folders_scan_partial", true)),
        _ => None,
    }
}

fn failure_text(error: &Failure) -> String {
    match error.code.as_deref() {
        // A mensagem traz o detalhe (`dream_memory_changed: vps, notebook`); o código sozinho o perde.
        Some(code) if code.starts_with("dream_") => error_text(Some(error.detail.as_str()).filter(|d| d.starts_with(code)).unwrap_or(code)),
        _ => Hangar::fetch_failure(error),
    }
}

/// O lote que o servidor aceita numa ida.
const PROJECTS_BATCH: usize = 1000;

/// Os projetos numa ida (de mil em mil); um só vai pela rota de um projeto. Servidor de antes da rota de lote (404) recebe
/// um por vez, em fila: cada gravação dele lê e grava o estado inteiro, e duas juntas perderiam uma.
async fn send_projects(api: Api, ids: Vec<String>, patch: serde_json::Map<String, Value>) -> Result<(), Failure> {
    if ids.len() > 1 {
        for chunk in ids.chunks(PROJECTS_BATCH) {
            let mut body = patch.clone();
            body.insert("ids".into(), json!(chunk));
            match api.server_send(reqwest::Method::PUT, &["dream", "projects"], Some(Value::Object(body)), 30).await {
                Err(error) if error.status == Some(404) => return send_one_by_one(&api, &ids, &patch).await,
                Err(error) => return Err(error),
                Ok(_) => {}
            }
        }
        return Ok(());
    }
    send_one_by_one(&api, &ids, &patch).await
}

async fn send_one_by_one(api: &Api, ids: &[String], patch: &serde_json::Map<String, Value>) -> Result<(), Failure> {
    for id in ids {
        api.server_send_query(reqwest::Method::PUT, &["dream", "project"], &[("id", id.as_str())], Some(Value::Object(patch.clone())), 30).await?;
    }
    Ok(())
}

/// Aplica a troca nos projetos da tela e devolve como cada um estava.
pub(in crate::app::settings) fn patch_projects(projects: &mut [Project], ids: &[String], enabled: Option<bool>, mode: Option<&str>) -> Vec<(String, bool, String)> {
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    projects
        .iter_mut()
        .filter(|p| ids.contains(p.id.as_str()))
        .map(|p| {
            let before = (p.id.clone(), p.enabled, p.mode.clone());
            if let Some(on) = enabled {
                p.enabled = on;
            }
            if let Some(mode) = mode {
                p.mode = mode.to_owned();
            }
            before
        })
        .collect()
}

/// Devolve os projetos ao que eram antes da troca recusada.
pub(in crate::app::settings) fn restore_projects(projects: &mut [Project], before: Vec<(String, bool, String)>) {
    let mut before: HashMap<String, (bool, String)> = before.into_iter().map(|(id, enabled, mode)| (id, (enabled, mode))).collect();
    for p in projects {
        if let Some(was) = before.remove(&p.id) {
            (p.enabled, p.mode) = was;
        }
    }
}

fn valid_hour(text: &str) -> bool {
    text.split_once(':').is_some_and(|(h, m)| {
        h.len() == 2 && m.len() == 2 && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
    })
}

pub(in crate::app) fn cap(text: &str) -> Option<f64> {
    text.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.)
}

/// O teto no campo como o desenho mostra ("15,00").
fn number(value: f64) -> String {
    super::page_kit::money(value)
}

fn usd(value: f64) -> String {
    format!("{value:.2}")
}

/// Arquivos que o sonho mexeu num lugar, com a etiqueta de cada um; os iguais ficam de fora.
fn file_changes(place: &Place) -> Vec<(String, &'static str)> {
    let names: BTreeSet<&String> = place.before.keys().chain(place.after.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| match (place.before.get(name), place.after.get(name)) {
            (None, Some(_)) => Some((name.clone(), "dream_file_added")),
            (Some(_), None) => Some((name.clone(), "dream_file_removed")),
            // A apagada não tem texto de depois; com texto, é registro de quando o Sonho só arquivava.
            (Some(a), Some(b)) if a != b && b.is_empty() && place.retired.contains(name) => Some((name.clone(), "dream_file_removed")),
            (Some(a), Some(b)) if a != b && place.retired.contains(name) => Some((name.clone(), "native_search_badge_archived")),
            (Some(a), Some(b)) if a != b => Some((name.clone(), "dream_file_changed")),
            _ => None,
        })
        .collect()
}

/// O título e as recusas da rodada num projeto, com o que passou do limite contado; sem recusa, nada.
fn dropped_lines(dropped: &[String]) -> Vec<String> {
    if dropped.is_empty() { return Vec::new(); }
    let mut lines = vec![t("dream_dropped_title")];
    lines.extend(dropped.iter().take(DROPPED_MAX).cloned());
    if dropped.len() > DROPPED_MAX {
        lines.push(tr_shared("atualizar_e_mais", &[("n", &(dropped.len() - DROPPED_MAX).to_string())]));
    }
    lines
}

#[cfg(test)]
mod tests {
    // Nomes explícitos: o `super::*` traz um `test` do gpui que encobre o `#[test]` padrão.
    use super::{
        call_title, cap, dropped_lines, error_text, file_changes, fraction, missing_text, model_name, notes_summary, pick_dreamer, reconcile_targets, retry_wait, scan_notice, shown_slot, span, t, tr_shared,
        uncounted, valid_hour, Api, Config, Dreamer, NoteCounts, Off, Place, Progress, ProjectProgress, Status, Target,
    };

    /// A máquina `id` que respondeu apontando para `machine`; a primeira da lista faz de ativa.
    fn says(id: &str, machine: &str, enabled: bool) -> Target {
        let config: Config = serde_json::from_value(serde_json::json!({
            "enabled": enabled, "hour": "01:00", "project_cap_usd": 1.0, "month_cap_usd": null, "this_machine": id, "machine": machine
        }))
        .unwrap();
        Target { config: Some(config), ..silent(id, None) }
    }

    /// A máquina `id` sem configuração lida: com `error`, fora do ar; sem ele, ainda por responder.
    fn silent(id: &str, error: Option<&str>) -> Target {
        let api = Api::new(&format!("http://{id}.test:8765"), "synthetic-token").ok();
        Target { error: error.map(str::to_owned), ..Target::new(id.into(), false, api, Some(id.into())) }
    }

    fn pick(targets: &[Target]) -> Dreamer {
        pick_dreamer(targets, None)
    }

    fn counted(target: Target, on: usize) -> Target {
        Target { projects_on: Some(on), ..target }
    }

    #[test]
    fn the_dreamer_is_found_even_when_the_active_machine_does_not_know_it() {
        assert_eq!(pick(&[says("win", "", false), says("note", "note", true), says("vps", "note", true)]), Dreamer::At(1));
        // Valor velho: aponta para uma que respondeu e não sonha mais.
        assert_eq!(pick(&[says("win", "vps", true), says("note", "note", true), says("vps", "note", true)]), Dreamer::At(1));
    }

    #[test]
    fn an_active_machine_still_pointing_to_itself_loses_to_the_one_the_others_point_to() {
        assert_eq!(pick(&[says("win", "win", true), says("note", "note", true), says("vps", "note", false)]), Dreamer::At(1));
    }

    #[test]
    fn nothing_is_shown_while_an_answer_could_still_change_the_choice() {
        assert_eq!(pick(&[says("win", "win", true), silent("note", None), silent("vps", None)]), Dreamer::Waiting);
        assert_eq!(pick(&[says("win", "", true), silent("note", None)]), Dreamer::Waiting);
        // Mais da metade já aponta para ela: a lenta não segura a tela.
        assert_eq!(pick(&[says("win", "note", true), says("note", "note", true), silent("vps", None)]), Dreamer::At(1));
    }

    #[test]
    fn a_dreamer_that_did_not_answer_is_named_instead_of_replaced_by_the_active_one() {
        let missing = |id: &str| Dreamer::Missing(Some(id.into()));
        assert_eq!(pick(&[says("win", "note", false), silent("note", Some("fora"))]), missing("note"));
        assert_eq!(pick(&[says("win", "win", true), says("vps", "note", true), says("pc", "note", true), silent("note", Some("fora"))]), missing("note"));
        // Ninguém diz qual é, e a que faltou pode ser ela.
        assert_eq!(pick(&[says("win", "", false), silent("note", Some("fora"))]), Dreamer::Missing(None));
        // Fora deste app: as que respondem apontam para uma que não está na lista.
        assert_eq!(pick(&[says("win", "old", false), says("vps", "old", false)]), missing("old"));
        assert_eq!(pick(&[says("win", "", false), says("vps", "win", false)]), Dreamer::Unset);
    }

    #[test]
    fn two_machines_pointing_to_themselves_are_settled_without_looking_at_the_active_one() {
        assert_eq!(pick(&[says("win", "win", false), says("note", "note", true)]), Dreamer::At(1));
        let tie = || [says("win", "win", true), says("note", "note", true)];
        assert_eq!(pick(&tie()), Dreamer::Tied(vec![0, 1]));
        let [win, note] = tie();
        assert_eq!(pick(&[counted(win, 0), counted(note, 31)]), Dreamer::At(1));
        // Tudo igual: a ordem do id, que não muda com a ordem da lista.
        let [win, note] = tie();
        assert_eq!(pick(&[counted(win, 2), counted(note, 2)]), Dreamer::At(1));
        let [win, note] = tie();
        assert_eq!(pick(&[counted(note, 2), counted(win, 2)]), Dreamer::At(0));
    }

    /// Caiu na última leitura; a configuração é a de antes.
    fn fell(target: Target) -> Target {
        Target { error: Some("fora".into()), ..target }
    }

    fn rereading(target: Target) -> Target {
        Target { pending: true, ..target }
    }

    #[test]
    fn what_a_fallen_machine_said_before_does_not_count_as_an_answer() {
        let missing = |id: &str| Dreamer::Missing(Some(id.into()));
        // As outras apontam para ela, e a configuração velha dela aponta para outra.
        assert_eq!(pick(&[says("a", "b", true), says("w", "b", true), fell(says("b", "a", true))]), missing("b"));
        // Caiu apontando para si, e o dono escolheu a que responde.
        assert_eq!(pick(&[says("w", "w", true), fell(says("n", "n", true))]), Dreamer::At(0));
        assert_eq!(pick(&[fell(says("n", "n", true)), says("w", "w", false), fell(says("v", "n", true))]), Dreamer::At(1));
        // Ninguém aponta para ela, mas era ela que sonhava.
        assert_eq!(pick(&[says("w", "", false), fell(says("n", "n", true))]), missing("n"));
        assert_eq!(pick(&[says("w", "", false), fell(says("n", "", true))]), Dreamer::Missing(None));
    }

    #[test]
    fn rereading_keeps_the_previous_choice_until_the_answers_come() {
        let again = [says("w", "", false), rereading(says("n", "", true))];
        assert_eq!(pick(&again), Dreamer::Waiting);
        assert_eq!(pick(&again).or_held(&Dreamer::At(1)), Dreamer::At(1));
        assert_eq!(pick(&[says("w", "w", true), rereading(says("n", "n", true))]), Dreamer::Waiting);
        // A que caiu segue fora do ar durante a releitura: ninguém espera por ela.
        assert_eq!(pick(&[says("w", "n", true), rereading(fell(says("n", "n", true)))]), Dreamer::Missing(Some("n".into())));
        assert_eq!(Dreamer::Unset.or_held(&Dreamer::At(1)), Dreamer::Unset);
    }

    #[test]
    fn the_first_answer_after_a_fall_does_not_replace_the_held_choice() {
        let back = [says("w", "w", true), rereading(fell(says("n", "n", true))), rereading(fell(says("b", "n", true)))];
        assert_eq!(pick_dreamer(&back, Some("n")), Dreamer::Waiting);
        // Já era a escolha, ou tem a maioria: não espera pelas que caíram.
        assert_eq!(pick_dreamer(&back, Some("w")), Dreamer::At(0));
        let most = [says("w", "w", true), says("b", "w", true), rereading(fell(says("n", "n", true)))];
        assert_eq!(pick_dreamer(&most, Some("n")), Dreamer::At(0));
    }

    #[test]
    fn the_first_answer_after_a_fall_pointing_to_another_absent_machine_waits_too() {
        let missing = |id: &str| Dreamer::Missing(Some(id.into()));
        let fallen = || (rereading(fell(says("n", "n", true))), rereading(fell(says("b", "n", true))));
        let (n, b) = fallen();
        assert_eq!(pick_dreamer(&[says("w", "v", true), n, b], Some("n")), Dreamer::Waiting);
        let (n, b) = fallen();
        assert_eq!(pick_dreamer(&[says("w", "", true), n, b], Some("b")), Dreamer::Waiting);
        let (n, _) = fallen();
        assert_eq!(pick_dreamer(&[says("w", "v", true), says("b", "v", true), n], Some("n")), missing("v"));
        assert_eq!(pick_dreamer(&[says("w", "v", true), fell(says("n", "n", true)), fell(says("b", "n", true))], Some("n")), missing("v"));
    }

    #[test]
    fn with_all_down_the_held_one_stays_known_even_if_it_never_answered() {
        let all = [fell(says("w", "n", true)), silent("n", Some("fora"))];
        assert_eq!(pick_dreamer(&all, Some("n")), Dreamer::Missing(Some("n".into())));
        assert_eq!(pick_dreamer(&all, None), Dreamer::Missing(None));
        // Uma escolha velha que aponta para si não toma o lugar dela.
        let [w, n] = all;
        assert_eq!(pick_dreamer(&[w, n, fell(says("b", "b", true))], Some("n")), Dreamer::Missing(Some("n".into())));
    }

    #[test]
    fn with_all_down_the_last_dreamer_is_the_held_one_or_the_most_pointed_to() {
        let all = [fell(says("a", "a", true)), fell(says("n", "n", true)), fell(says("b", "n", true))];
        assert_eq!(pick_dreamer(&all, None), Dreamer::Missing(Some("n".into())));
        assert_eq!(pick_dreamer(&all, Some("a")), Dreamer::Missing(Some("a".into())));
    }

    #[test]
    fn a_machine_outside_the_list_with_more_votes_is_missing_and_never_replaced() {
        let missing = Dreamer::Missing(Some("gone".into()));
        assert_eq!(pick(&[says("old", "old", true), says("a", "gone", true), says("b", "gone", true)]), missing);
        assert_eq!(pick(&[says("old", "old", true), says("a", "gone", true)]), Dreamer::At(0));
    }

    #[test]
    fn the_missing_machine_is_only_called_absent_when_no_listed_one_could_be_it() {
        let off = |label: &str, id: Option<&str>| Off { label: label.into(), id: id.map(str::to_owned) };
        let named = Target { label: "Notebook".into(), ..fell(says("n", "a", true)) };
        assert_eq!(missing_text("n", &[named], &[]), tr_shared("dream_machine_missing", &[("machine", "Notebook"), ("error", "fora")]));
        assert_eq!(missing_text("v", &[says("w", "v", true)], &[off("VPS", Some("v"))]), tr_shared("dream_machine_disabled", &[("machine", "VPS")]));
        let reason = format!("VPS: {}", tr_shared("dream_machine_off_here", &[]));
        assert_eq!(missing_text("v", &[says("w", "v", true)], &[off("VPS", None)]), tr_shared("dream_machine_missing", &[("machine", "v"), ("error", &reason)]));
        assert_eq!(missing_text("v", &[says("w", "v", true)], &[]), tr_shared("dream_machine_not_here", &[("machine", "v")]));
    }

    #[test]
    fn the_page_never_speaks_of_a_machine_nobody_asked_for() {
        let active = |target: Target| Target { active: true, ..target };
        let address = |target: &Target| target.api.as_ref().unwrap().identity();
        assert_eq!(shown_slot(&Dreamer::Unset, &[says("w", "", true), active(says("n", "", true))], None), Some(1));
        // A conexão ativa fora da lista não vira a primeira dela.
        assert_eq!(shown_slot(&Dreamer::Unset, &[says("w", "", true)], None), None);
        // A que caiu segue na tela só se já era dela o que está lá.
        let targets = [active(says("w", "n", true)), fell(says("n", "n", true))];
        let missing = Dreamer::Missing(Some("n".into()));
        assert_eq!(shown_slot(&missing, &targets, Some(&address(&targets[1]))), Some(1));
        assert_eq!(shown_slot(&missing, &targets, Some(&address(&targets[0]))), None);
        assert_eq!(shown_slot(&missing, &targets, None), None);
    }

    #[test]
    fn calls_are_named_by_what_they_read() {
        let labels = ["s0-p0.txt", "s1-p0.txt", "s1-p1.txt", "memory-vps-2.txt", "organizer"];
        assert_eq!(call_title("s0-p0.txt", &labels), tr_shared("dream_call_conversation", &[("n", "1")]));
        assert_eq!(call_title("s1-p1.txt", &labels), tr_shared("dream_call_conversation_part", &[("n", "2"), ("part", "2")]));
        assert_eq!(call_title("memory-vps-2.txt", &labels), tr_shared("dream_call_notes_from", &[("machine", "vps")]));
        assert_eq!(call_title("organizer", &labels), t("dream_call_organizer"));
        assert_eq!(call_title("estranho", &labels), "estranho");
        assert_eq!(model_name("claude-haiku-5-5"), "Haiku");
    }

    #[test]
    fn spans_notes_and_bar() {
        assert_eq!((span(8), span(660), span(3900)), ("8 s".into(), "11 min".into(), "1 h 5 min".into()));
        assert_eq!(notes_summary(Some(NoteCounts { new: 0, changed: 0, removed: 0 })), t("dream_notes_none"));
        let both = notes_summary(Some(NoteCounts { new: 2, changed: 1, removed: 0 }));
        assert!(both.contains('2') && both.contains('1'), "{both}");
        let project = |status: &str, done: usize| ProjectProgress {
            id: status.into(),
            name: status.into(),
            status: status.into(),
            calls_total: 4,
            calls_done: done,
            cost_usd: 0.,
            error: None,
            notes: None,
        };
        let progress = Progress {
            run_id: "r".into(),
            started_at: String::new(),
            last_activity_at: String::new(),
            spent_usd: 0.,
            stopping: false,
            current: Some(1),
            projects: vec![project("done", 4), project("analyzing", 2), project("queued", 0), project("skipped", 0)],
        };
        assert!((fraction(&progress) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn new_projects_need_both_fields_from_the_server() {
        let parse = |extra: serde_json::Value| {
            let mut body = serde_json::json!({ "enabled": true, "hour": "01:00", "project_cap_usd": 1.0, "month_cap_usd": null });
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<Config>(body).unwrap()
        };
        assert_eq!(parse(serde_json::json!({})).new_projects(), None);
        assert_eq!(parse(serde_json::json!({ "new_projects_enabled": true })).new_projects(), None);
        assert_eq!(parse(serde_json::json!({ "new_projects_enabled": true, "new_projects_mode": "account" })).new_projects(), Some((true, "account")));
    }

    #[test]
    fn the_folders_of_an_older_server_are_absent_and_not_empty() {
        let folders = |extra: serde_json::Value| {
            let mut body = serde_json::json!({ "enabled": true, "hour": "01:00", "project_cap_usd": 1.0, "month_cap_usd": null });
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<Config>(body).unwrap().project_folders
        };
        assert_eq!(folders(serde_json::json!({})), None);
        assert_eq!(folders(serde_json::json!({ "project_folders": [] })), Some(Vec::new()));
        assert_eq!(folders(serde_json::json!({ "project_folders": ["/srv/a"] })), Some(vec!["/srv/a".to_owned()]));
    }

    #[test]
    fn only_an_unfinished_folder_scan_says_something() {
        let notice = |state: &str| scan_notice(&serde_json::json!({ "project_folders_scan": state }));
        assert_eq!(notice("running"), Some(("dream_folders_scan_running", false)));
        assert_eq!(notice("partial"), Some(("dream_folders_scan_partial", true)));
        assert_eq!(notice("done"), None);
        assert_eq!(scan_notice(&serde_json::json!({ "project_folders": [] })), None);
    }

    #[test]
    fn reopening_keeps_what_was_read_and_follows_the_new_machine_list() {
        let config: Config = serde_json::from_value(serde_json::json!({
            "enabled": true, "hour": "01:00", "project_cap_usd": 1.0, "month_cap_usd": null, "this_machine": "vps-id"
        }))
        .unwrap();
        let target = |label: &str, address: &str| Target::new(label.into(), false, Api::new(address, "synthetic-token").ok(), None);
        let old = vec![
            Target { config: Some(config), ..target("vps", "http://10.0.0.2:8765") },
            Target { error: Some("fora".into()), ..target("pc", "http://10.0.0.3:8765") },
        ];
        let merged = reconcile_targets(old, vec![target("novo", "http://10.0.0.4:8765"), target("vps", "http://10.0.0.2:8765")]);
        assert_eq!(merged.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["novo", "vps"], "a máquina adicionada entra no seletor");
        assert!(merged[0].config.is_none() && merged[0].error.is_none());
        assert_eq!(merged[1].config.as_ref().map(|c| c.this_machine.as_str()), Some("vps-id"), "a que ficou guarda o que já foi lido");
    }

    #[test]
    fn what_failed_is_read_again_by_itself_and_never_gives_up() {
        assert_eq!([0, 1, 2, 3, 50].map(|tries| retry_wait(tries).as_secs()), [3, 10, 30, 30, 30]);
    }

    #[test]
    fn a_project_that_could_not_be_counted_arrives_with_its_own_reason() {
        let status: Status = serde_json::from_value(serde_json::json!({ "running": null, "projects": [
            { "id": "a", "name": "a", "enabled": true, "mode": "key", "new_sessions": 2 },
            { "id": "b", "name": "b", "enabled": true, "mode": "key", "new_sessions": null, "count_error": "dream_io" }
        ] }))
        .unwrap();
        let read: Vec<_> = status.projects.iter().map(|p| (p.new_sessions, p.count_error.as_deref())).collect();
        assert_eq!(read, [(Some(2), None), (None, Some("dream_io"))]);
    }

    #[test]
    fn only_an_enabled_project_without_its_count_asks_for_another_read() {
        let missing = |enabled: bool, sessions: Option<u64>, error: Option<&str>| {
            let status: Status = serde_json::from_value(serde_json::json!({ "running": null, "projects": [
                { "id": "a", "name": "a", "enabled": true, "mode": "key", "new_sessions": 0 },
                { "id": "b", "name": "b", "enabled": enabled, "mode": "key", "new_sessions": sessions, "count_error": error }
            ] }))
            .unwrap();
            uncounted(&status)
        };
        assert!(missing(true, None, None) && missing(true, None, Some("dream_io")));
        assert!(!missing(true, Some(3), None) && !missing(false, None, None));
    }

    #[test]
    fn hour_and_cap_validation() {
        assert!(valid_hour("03:30") && valid_hour("23:59"));
        assert!(!valid_hour("24:00") && !valid_hour("3:30") && !valid_hour("03:6") && !valid_hour(""));
        assert_eq!(cap("2,5"), Some(2.5));
        assert_eq!(cap("0"), None);
        assert_eq!(cap("abc"), None);
    }

    #[test]
    fn error_codes_become_their_sentence_or_the_generic_one() {
        let known = error_text("dream_memory_changed: vps, notebook");
        assert!(known.contains("vps, notebook") && !known.starts_with("dream_"), "{known}");
        let unknown = error_text("dream_whatever: x");
        assert_eq!(unknown, tr_shared("dream_error_generic", &[("detail", "dream_whatever: x")]));
        // O motivo da recusa e o da IA da Memória aparecem junto da frase.
        let cut = tr_shared("dream_memory_ai_cut", &[]);
        assert_ne!(cut, "dream_memory_ai_cut");
        let both = error_text("dream_rejected: sem JSON; memory_ai: cut");
        assert_eq!(both, format!("{} (sem JSON; {cut})", error_text("dream_rejected")));
        let first = error_text("dream_no_budget: memory_ai: cut");
        assert_eq!(first, format!("{} ({cut})", error_text("dream_no_budget")));
        // O que um servidor anterior gravou, já em frase, aparece como veio.
        let old = error_text("dream_no_budget: memory_ai: resposta cortada");
        assert_eq!(old, format!("{} (resposta cortada)", error_text("dream_no_budget")));
    }

    #[test]
    fn dropped_items_show_eight_and_count_the_rest() {
        assert!(dropped_lines(&[]).is_empty());
        let items: Vec<String> = (0..10).map(|n| format!("Descartada (merge) — motivo {n}")).collect();
        let few = dropped_lines(&items[..8]);
        assert_eq!((few[0].clone(), &few[1..]), (t("dream_dropped_title"), &items[..8]));
        let many = dropped_lines(&items);
        assert_eq!((&many[1..9], many[9..].to_vec()), (&items[..8], vec![tr_shared("atualizar_e_mais", &[("n", "2")])]));
    }

    #[test]
    fn file_changes_skip_unchanged_files() {
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        let place = Place {
            machine: "vps".into(),
            root: "/r".into(),
            before: map(&[("a.md", "1"), ("b.md", "2"), ("c.md", "3"), ("e.md", "5"), ("f.md", "6")]),
            after: map(&[("a.md", "1"), ("b.md", "x"), ("d.md", "4"), ("e.md", "y"), ("f.md", "")]),
            retired: ["d.md".to_owned(), "e.md".to_owned(), "f.md".to_owned()].into(),
            written: true,
            error: None,
        };
        assert_eq!(
            file_changes(&place),
            vec![
                ("b.md".into(), "dream_file_changed"),
                ("c.md".into(), "dream_file_removed"),
                ("d.md".into(), "dream_file_added"),
                ("e.md".into(), "native_search_badge_archived"),
                ("f.md".into(), "dream_file_removed"),
            ]
        );
    }
}
