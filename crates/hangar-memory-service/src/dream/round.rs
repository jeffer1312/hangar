//! Uma rodada completa: inventário de todas as máquinas, um sonho por projeto (do mais recente ao
//! teto), gravação conferida em cada pasta de memória e a passada do usuário no fim.

pub(super) mod private;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use chrono::{DateTime, Duration, Utc};
use hangar_dream::budget::{self, Candidate, Limits, Plan};
use hangar_dream::config::Config;
use hangar_dream::memory;
use hangar_dream::project::sanitize;
use hangar_dream::render::{self, Header};
use hangar_dream::run::{self, Auth, Input};
use hangar_dream::state::{Drops, KeyRefusal, Mode, Month, ProjectState, RootEntry, State};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::inventory::{self, SessionRef};
use super::progress::{self, NoteCounts, Recorder, Status};
use super::{load_config, load_state, peers, this_machine, Paths, RUNNING};
use crate::host::MemoryState;

const RUNS_KEPT_DAYS: u64 = 30;
const MEMORY_UNREADABLE: &str = "dream_memory_unreadable";
pub const USER_MEMORY_PATH: &str = "rules/memoria-do-usuario.md";
/// O arquivo global de antes e de depois da rodada: o Desfazer só volta se ninguém mexeu depois.
pub const USER_BEFORE: &str = "memoria-do-usuario.antes.md";
pub const USER_AFTER: &str = "memoria-do-usuario.depois.md";

pub(crate) struct Options {
    pub project: Option<String>,
    /// "Sonhar agora": não exige 3 sessões novas.
    pub forced: bool,
}

impl Options {
    pub fn nightly() -> Self {
        Self { project: None, forced: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlaceChange {
    pub machine: String,
    pub root: String,
    /// Só nesta máquina: a pasta exata (principal ou de uma conta).
    pub dir: Option<String>,
    pub before: BTreeMap<String, String>,
    pub after: BTreeMap<String, String>,
    /// As notas de `after` que a rodada tirou de vigência; o registro de antes não separa.
    #[serde(default)]
    pub retired: BTreeSet<String>,
    /// As notas em que a rodada só trocou o endereço de um link: a evidência delas continua a de quem escreveu.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub relinked: BTreeSet<String>,
    pub written: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub run_id: String,
    pub project: String,
    pub at: DateTime<Utc>,
    pub cost_usd: f64,
    #[serde(default)]
    pub places: Vec<PlaceChange>,
    /// Até onde cada sessão lida tinha sido lida antes (`None` = nunca): o Desfazer devolve, senão o
    /// próximo sonho não relê o que foi desfeito.
    #[serde(default)]
    pub cursors_before: BTreeMap<String, Option<usize>>,
    /// O último sonho do projeto antes desta rodada: o inventário só pega conversa mexida depois dele.
    #[serde(default)]
    pub last_dream_before: Option<DateTime<Utc>>,
    /// As sessões que esperavam antes desta rodada: o Desfazer as devolve com os cursores.
    #[serde(default)]
    pub deferred_before: BTreeMap<String, DateTime<Utc>>,
    /// Marcas de faxina (`State.swept`) que a rodada gravou: o Desfazer as tira.
    #[serde(default)]
    pub swept: Vec<String>,
    /// `State.dropped` de antes, das notas que a rodada contou: o Desfazer devolve com os cursores.
    #[serde(default)]
    pub dropped_before: BTreeMap<String, Option<Drops>>,
    /// O que a resposta propôs e a conferência recusou, com o motivo: a rodada que só teve recusas não
    /// grava síntese.
    #[serde(default)]
    pub dropped: Vec<String>,
    /// Os critérios com que a memória do Hangar foi revista: o Desfazer não devolve recusas contadas com
    /// critérios antigos. A memória nativa não passa por eles e fica em 0, como o registro de antes.
    #[serde(default)]
    pub criteria_version: u32,
}

/// Solta a marca de rodada em andamento mesmo se a tarefa cair no meio.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        // Marca e andamento caem juntos, com a marca presa: entre os dois, uma rodada nova começaria e
        // este `end` apagaria o andamento dela. Quem vê o fim já não leva `dream_running`.
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        *running = None;
        progress::end();
        drop(running);
    }
}

async fn begin() -> Result<(String, Running), String> {
    // A rota que já conferiu "sem rodada" termina de gravar o estado antes desta marcar. A trava fica
    // presa durante a gravação dela: a espera não pode ocupar a thread do runtime.
    tokio::task::spawn_blocking(|| super::with_state_lock(|| {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if running.is_some() {
            return Err("dream_running".into());
        }
        progress::STOP.send_replace(false);
        let suffix: u16 = rand_u16();
        let run_id = format!("{}-{suffix:04x}", Utc::now().format("%Y%m%d-%H%M%S"));
        *running = Some(run_id.clone());
        Ok((run_id, Running))
    }))
    .await
    .map_err(|_| "dream_io".to_string())?
}

fn rand_u16() -> u16 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    (nanos ^ std::process::id()) as u16
}

/// "Sonhar agora": marca a rodada e a roda em segundo plano.
pub(crate) async fn start(st: &Arc<MemoryState>, opts: Options) -> Result<String, String> {
    let (run_id, guard) = begin().await?;
    let st = st.clone();
    let id = run_id.clone();
    tokio::spawn(async move {
        let _guard = guard;
        if let Err(e) = execute(&st, &opts, &id).await {
            st.diag.record_line(json!({"evento": "dream.round_failed", "nivel": "aviso", "run_id": id, "codigo": super::code_of(&e)}));
        }
    });
    Ok(run_id)
}

pub(crate) async fn run(st: &Arc<MemoryState>, opts: Options) -> Result<String, String> {
    let (run_id, _guard) = begin().await?;
    execute(st, &opts, &run_id).await?;
    Ok(run_id)
}

async fn execute(st: &Arc<MemoryState>, opts: &Options, run_id: &str) -> Result<(), String> {
    let me = this_machine(st);
    // Configuração e estado lidos juntos, na ordem da troca do padrão dos projetos novos: o padrão novo
    // só chega com os projetos de antes já congelados.
    let app = st.clone();
    let (config, state) = tokio::task::spawn_blocking(move || {
        super::with_config_lock(|| {
            load_config(&app).map(|config| (config, super::with_state_lock(|| load_state(&app))))
        })
    })
    .await
    .map_err(|_| "dream_io".to_string())??;
    if config.machine != me {
        return Err("dream_not_dreamer".into());
    }
    let paths = Paths::of(st);
    let mut state = state?;
    let now = Utc::now();
    // "Sonhar agora" é quem confere a chave recarregada sem esperar os dias da marca.
    if opts.forced {
        state.key_no_credit = None;
    }
    let pruned_failed = prune_runs(&paths.runs());
    if pruned_failed > 0 {
        st.diag.record_line(json!({"evento": "dream.prune_failed", "nivel": "aviso", "codigo": "dream_io", "pastas": pruned_failed}));
    }
    let scrub = |t: &str| hangar_dream::secrets::scrub(t).into_owned();
    let memory = hangar_memory::settings::read(&st.hangar_dir).map_err(|_| "dream_io")?;
    let generation = memory.generation;
    if memory.enabled {
        let ctx = Ctx { st, config: &config, me: &me, run_id, now, accounts: &[], fallback: &[], account_dirs: &[], scrub: &scrub, paths: &paths, generation };
        return private::execute(&ctx, &mut state, opts, generation).await;
    }

    // Janela fixa: um projeto que nunca sonhou não aparece no estado, e a data de outro projeto
    // esconderia as sessões dele. O que já foi lido sai por projeto, em `dream_one`.
    // Sessão adiada entra mesmo fora da janela, senão a que esperou mais some sem ser lida.
    let window = now - Duration::days(budget::FIRST_DREAM_DAYS);
    let since = state.projects.values().filter(|p| p.enabled).flat_map(|p| p.deferred.values()).min().map_or(window, |t| (*t).min(window));
    let mut sessions = collect_sessions(st, &me, since).await?;
    let waiting: HashSet<String> = state.projects.values().flat_map(|p| p.deferred.keys().cloned()).collect();
    sessions.retain(|(machine, s)| s.mtime >= window || waiting.contains(&format!("{machine}/{}", s.path)));
    resolve_roots(st, &mut state, &mut sessions);
    let groups = group(&state, sessions);
    let week_start = weekly(st).await;
    let account_dirs = claude_account_dirs(st);

    let groups: Vec<(String, Vec<(String, SessionRef)>)> = groups
        .into_iter()
        .filter(|(pid, _)| opts.project.as_ref().is_none_or(|p| p == pid))
        .filter(|(pid, _)| state.projects.get(pid).is_none_or(|p| p.enabled))
        .collect();
    let mut listed: Vec<(String, String)> = groups.iter().map(|(pid, _)| (pid.clone(), project_name(pid).to_string())).collect();
    let user_listed = config.user_memory;
    if user_listed {
        listed.push((progress::USER_PROJECT.into(), progress::USER_PROJECT.into()));
    }
    progress::begin(run_id, listed);

    let mut dreamt = false;
    for (idx, (pid, list)) in groups.into_iter().enumerate() {
        if progress::stopping() {
            progress::project(idx, |p| p.status = Status::Stopped);
            continue;
        }
        let ps = state.projects.entry(pid.clone()).or_default().clone();
        let (accounts, fallback) = night(st, &week_start).await;
        let ctx = Ctx { st, config: &config, me: &me, run_id, now, accounts: &accounts, fallback: &fallback, account_dirs: &account_dirs, scrub: &scrub, paths: &paths, generation };
        progress::project(idx, |p| p.status = Status::Reading);
        match dream_one(&ctx, &mut state, &pid, &ps, list, opts.forced, idx).await {
            Ok(Some(notes)) => {
                dreamt = true;
                let error = state.projects.get(&pid).and_then(|p| p.last_error.clone());
                progress::project(idx, |p| {
                    p.status = if error.is_some() { Status::Failed } else { Status::Done };
                    p.error = error;
                    p.notes = Some(notes);
                });
            }
            Ok(None) => progress::project(idx, |p| p.status = Status::Skipped),
            Err(e) => {
                let code = super::code_of(&e);
                st.diag.record_line(json!({"evento": "dream.project_failed", "nivel": "aviso", "projeto": pid, "codigo": code}));
                state.projects.entry(pid.clone()).or_default().last_error = Some(code.clone());
                progress::project(idx, |p| {
                    p.status = if code == "dream_stopped" { Status::Stopped } else { Status::Failed };
                    p.error = Some(code);
                });
            }
        }
        state.save(&paths.state()).map_err(|e| format!("dream_state_unwritable: {e}"))?;
    }
    let user_idx = user_listed.then(|| progress::PROGRESS.borrow().as_ref().map_or(0, |p| p.projects.len() - 1));
    if let Some(idx) = user_idx {
        let (accounts, fallback) = night(st, &week_start).await;
        let ctx = Ctx { st, config: &config, me: &me, run_id, now, accounts: &accounts, fallback: &fallback, account_dirs: &account_dirs, scrub: &scrub, paths: &paths, generation };
        if progress::stopping() {
            progress::project(idx, |p| p.status = Status::Stopped);
        } else if dreamt || (opts.forced && opts.project.is_none()) {
            match user_pass(&ctx, &mut state, idx).await {
                Ok(()) => progress::project(idx, |p| p.status = Status::Done),
                Err(e) => {
                    let code = super::code_of(&e);
                    st.diag.record_line(json!({"evento": "dream.user_failed", "nivel": "aviso", "codigo": code}));
                    progress::project(idx, |p| {
                        p.status = if code == "dream_stopped" { Status::Stopped } else { Status::Failed };
                        p.error = Some(code);
                    });
                }
            }
        } else {
            progress::project(idx, |p| p.status = Status::Skipped);
        }
    }
    // Rodada da noite parada não conta como sonhada: o que ficou volta no próximo horário.
    if !opts.forced && !progress::stopping() {
        state.last_round_at = Some(now);
    }
    state.save(&paths.state()).map_err(|e| format!("dream_state_unwritable: {e}"))
}

struct Ctx<'a> {
    st: &'a Arc<MemoryState>,
    config: &'a Config,
    me: &'a str,
    run_id: &'a str,
    now: DateTime<Utc>,
    accounts: &'a [(PathBuf, f64)],
    /// `accounts` com a Pro: ela só paga depois que as maiores recusam.
    fallback: &'a [(PathBuf, f64)],
    account_dirs: &'a [PathBuf],
    scrub: &'a (dyn Fn(&str) -> String + Sync),
    paths: &'a Paths,
    generation: u64,
}

impl Ctx<'_> {
    fn model(&self) -> super::cli::ClaudeModel {
        super::cli::ClaudeModel {
            hangar_dir: self.st.hangar_dir.clone(),
            generation: self.generation,
            host: self.st.host.clone(),
            api_key: self.config.api_key.clone(),
        }
    }

    fn effort(&self) -> Option<&str> {
        crate::memory::claude_models::accepted_effort(|| self.st.host.claude_models(), &self.config.model, self.config.effort.as_deref())
    }
}

async fn collect_sessions(st: &MemoryState, me: &str, since: DateTime<Utc>) -> Result<Vec<(String, SessionRef)>, String> {
    let index = st.host.search_index();
    let local = tokio::task::spawn_blocking(move || inventory::local_sessions(&index, Some(since)))
        .await
        .map_err(|e| format!("dream_index_unavailable: {e}"))??;
    let mut all: Vec<(String, SessionRef)> = local.into_iter().map(|s| (me.to_string(), s)).collect();
    for peer in st.peers.enabled_ids() {
        match peers::inventory(st, &peer, Some(since)).await {
            Ok(list) => all.extend(list.into_iter().map(|s| (peer.clone(), s))),
            Err(e) => st.diag.record_line(json!({"evento": "dream.peer_unreachable", "nivel": "aviso", "maquina": peer, "codigo": super::code_of(&e)})),
        }
    }
    Ok(all)
}

/// Raiz conhecida vai para o estado; pasta que sumiu usa o que o estado guardou.
fn resolve_roots(st: &MemoryState, state: &mut State, sessions: &mut Vec<(String, SessionRef)>) {
    let mut orphans = 0;
    for (machine, s) in sessions.iter_mut() {
        let key = format!("{machine}/{}", s.cwd);
        match (&s.root, &s.project) {
            (Some(root), Some(project)) => {
                state.roots.insert(key, RootEntry { root: root.clone(), project: project.clone() });
            }
            _ => match state.roots.get(&key) {
                Some(entry) => {
                    s.root = Some(entry.root.clone());
                    s.project = Some(entry.project.clone());
                }
                None => orphans += 1,
            },
        }
    }
    if orphans > 0 {
        st.diag.record_line(json!({"evento": "dream.session_orphan", "nivel": "info", "sessoes": orphans}));
    }
    sessions.retain(|(_, s)| s.root.is_some() && s.project.is_some());
}

/// Projeto sem git só junta máquinas depois de confirmado na tela (o `alias`).
pub(crate) fn project_key(state: &State, project: &str, machine: &str) -> String {
    let raw = if project.starts_with("dir:") { format!("{project}@{machine}") } else { project.to_string() };
    state.canonical(&raw).to_string()
}

fn group(state: &State, sessions: Vec<(String, SessionRef)>) -> BTreeMap<String, Vec<(String, SessionRef)>> {
    let mut out: BTreeMap<String, Vec<(String, SessionRef)>> = BTreeMap::new();
    for (machine, s) in sessions {
        let key = project_key(state, s.project.as_deref().unwrap_or_default(), &machine);
        out.entry(key).or_default().push((machine, s));
    }
    out
}

/// As contas com folga agora, fora as que já gastaram a parte da noite: as preferidas (a Pro só entra sem
/// nenhuma maior que o sonho possa usar) e todas, para quando as maiores recusarem no meio da rodada.
async fn night(st: &MemoryState, start: &[(PathBuf, f64)]) -> (Vec<(PathBuf, f64)>, Vec<(PathBuf, f64)>) {
    let rows = weekly_rows(st).await;
    let now: Vec<(PathBuf, f64)> = rows.iter().map(|(dir, pct, _)| (dir.clone(), *pct)).collect();
    let room = budget::night_room(start, &now);
    if room.len() < now.len() {
        st.diag.record_line(json!({"evento": "dream.night_cap", "nivel": "info", "accounts": now.len() - room.len()}));
    }
    (without_small_plans(room.clone(), &rows), room)
}

/// Se alguma conta do provedor ainda tem folga na semana. Conta sem leitura não conta como folga.
async fn provider_room(st: &MemoryState, provider: &str) -> bool {
    let Some(rows) = st.host.quotas(false).await else { return false };
    rows.as_array().into_iter().flatten().any(|r| {
        r["provedor"] == provider
            && r["estado"] == "lida"
            && !hangar_claude_p::exhausted(r)
            && r["janelas"].as_array().is_some_and(|windows| {
                let week: Vec<f64> = windows.iter().filter(|j| j["rotulo"] == "7d").filter_map(|j| j["pct"].as_f64()).collect();
                !week.is_empty() && week.iter().all(|pct| *pct < budget::FALLBACK_MAX_WEEK_PCT)
            })
    })
}

/// Tira a Pro quando uma conta maior também paga: `budget::decide` só usa conta abaixo de
/// `FALLBACK_MAX_WEEK_PCT`, e uma maior acima disso não pode empurrar a Pro para fora.
fn without_small_plans(room: Vec<(PathBuf, f64)>, rows: &[(PathBuf, f64, bool)]) -> Vec<(PathBuf, f64)> {
    let small = |dir: &PathBuf| rows.iter().any(|(d, _, s)| d == dir && *s);
    let larger = room.iter().any(|(dir, pct)| !small(dir) && *pct < budget::FALLBACK_MAX_WEEK_PCT);
    room.into_iter().filter(|(dir, _)| !larger || !small(dir)).collect()
}

/// Conta Claude e o `pct` da semana, a Pro inclusive: a foto do começo da rodada guarda todas, senão
/// a Pro que entra depois escaparia do teto da noite.
pub(crate) async fn weekly(st: &MemoryState) -> Vec<(PathBuf, f64)> {
    weekly_rows(st).await.into_iter().map(|(dir, pct, _)| (dir, pct)).collect()
}

/// `weekly` e se a conta é Pro; conta sem leitura boa da janela de 7 dias fica de fora.
async fn weekly_rows(st: &MemoryState) -> Vec<(PathBuf, f64, bool)> {
    let Some(rows) = st.host.quotas(false).await else { return Vec::new() };
    rows.as_array().into_iter().flatten()
        // Conta com alguma janela cheia, a curta inclusive, responderia "limite" na primeira chamada.
        .filter(|r| r["provedor"] == "claude" && r["estado"] == "lida" && !hangar_claude_p::exhausted(r))
        .filter_map(|r| {
            let dir = r["id"].as_str()?.strip_prefix("claude:")?;
            let pct = r["janelas"].as_array()?.iter().filter(|j| j["rotulo"] == "7d").filter_map(|j| j["pct"].as_f64()).reduce(f64::max)?;
            Some((PathBuf::from(dir), pct, hangar_quota_priority::is_small_plan_row(r)))
        })
        .collect()
}

fn claude_account_dirs(st: &MemoryState) -> Vec<PathBuf> {
    hangar_account_catalog::AccountCatalog::new(&st.env)
        .snapshot(hangar_account_catalog::Provider::Claude)
        .map(|list| list.into_iter().map(|a| a.home).collect())
        .unwrap_or_default()
}

struct Piece {
    cursor_key: String,
    mtime: DateTime<Utc>,
    parts: Vec<String>,
    end: usize,
    /// Onde cada parte termina; vazio quando a máquina não diz, e então a sessão só anda inteira.
    part_ends: Vec<usize>,
}

/// Uma sessão que entrou na rodada: os nomes das partes dela em `inputs/` e onde cada uma termina.
pub(super) struct SessionRead {
    pub piece: usize,
    pub names: Vec<String>,
    pub end: usize,
    pub part_ends: Vec<usize>,
}

/// Até onde o cursor de uma sessão anda; `whole` = lida até o fim.
#[derive(Debug, PartialEq)]
pub(super) struct Advance {
    pub piece: usize,
    pub cursor: usize,
    pub whole: bool,
}

/// Sonha um projeto. `Ok(None)` = nada a fazer (menos de 3 sessões novas); senão, as notas que mudaram.
async fn dream_one(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    ps: &ProjectState,
    list: Vec<(String, SessionRef)>,
    forced: bool,
    idx: usize,
) -> Result<Option<NoteCounts>, String> {
    let st = ctx.st;
    let mut pieces = Vec::new();
    // Leitura que falhou nesta noite: com a data do sonho andando, a sessão seria pulada para sempre.
    let mut unread_sessions = Vec::new();
    let mut places: BTreeSet<(String, String)> = BTreeSet::new();
    for (machine, s) in &list {
        let cursor_key = format!("{machine}/{}", s.path);
        places.insert((machine.clone(), s.root.clone().unwrap_or_default()));
        // Já lida e sem mudança desde o último sonho do projeto: nem relê o arquivo. A que ficou
        // para depois volta mesmo parada.
        if ps.last_dream_at.is_some_and(|t| s.mtime <= t) && state.cursors.contains_key(&cursor_key) && !ps.deferred.contains_key(&cursor_key) {
            continue;
        }
        let from = state.cursors.get(&cursor_key).copied().unwrap_or(0);
        let rendered = if machine == ctx.me {
            let Some(provider) = hangar_transcript::Provider::parse(&s.provider) else { continue };
            let session = Path::new(&s.path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // Lê o arquivo inteiro: sai do executor sem copiar o limpador, que é emprestado.
            tokio::task::block_in_place(|| render::render(provider, Path::new(&s.path), from, None, &Header { session: &session, machine: ctx.me }, ctx.scrub))
                .map(|r| (r.parts, r.end_event, r.part_ends))
                .map_err(|e| e.to_string())
        } else {
            peers::transcript(st, machine, &s.path, from).await
        };
        match rendered {
            Ok((parts, end, _)) if parts.is_empty() => {
                if end > from {
                    state.cursors.insert(cursor_key, end);
                }
            }
            Ok((parts, end, part_ends)) => pieces.push(Piece { cursor_key, mtime: s.mtime, parts, end, part_ends }),
            Err(e) => {
                st.diag.record_line(json!({"evento": "dream.transcript_failed", "nivel": "aviso", "maquina": machine, "codigo": super::code_of(&e)}));
                unread_sessions.push((cursor_key, s.mtime));
            }
        }
    }
    // Sessão que ficou para depois não espera juntar três novas.
    let waiting = pieces.iter().any(|p| ps.deferred.contains_key(&p.cursor_key));
    if pieces.is_empty() || (pieces.len() < 3 && !forced && !waiting) {
        return Ok(None);
    }

    let limits = Limits { project_cap_usd: ctx.config.project_cap_usd, month_cap_usd: ctx.config.month_cap_usd };
    let month = state.month_at(ctx.now).clone();
    let (auth, cap) = match budget::decide(ps.mode, key_usable(ctx, state), &month, &limits, ctx.accounts) {
        Plan::Key { cap_usd } => (Auth::Key, cap_usd),
        Plan::Account { dir, cap_usd } => (Auth::Account(dir), cap_usd),
        Plan::Skip(_) => return Err("dream_no_budget".into()),
    };
    let candidates: Vec<Candidate> = pieces.iter().map(|p| Candidate { mtime: p.mtime, chars: p.parts.iter().map(String::len).sum() }).collect();
    let rate = ps.usd_per_char.unwrap_or_else(budget::default_usd_per_char);
    let picked = budget::pick_sessions(&candidates, cap, rate, ps.last_dream_at.is_none(), ctx.now);
    if picked.is_empty() {
        return Err("dream_project_cap".into());
    }

    // Memória de cada lugar onde o projeto existe.
    let mut snapshots: Vec<(PlaceChange, String)> = Vec::new();
    // Lugar sem leitura entra no registro como falha: sem isto os cursores andariam e aquela
    // máquina nunca receberia o que foi lido.
    let mut unread: Vec<PlaceChange> = Vec::new();
    for (machine, root) in &places {
        if machine == ctx.me {
            for dir in inventory::memory_dirs(&st.env.claude_base, ctx.account_dirs, Path::new(root)) {
                match read_local(machine, root, &dir).await? {
                    Ok(read) => snapshots.push(read),
                    Err(skipped) => unread.push(skipped),
                }
            }
        } else {
            match peers::memory_get(st, machine, root).await {
                Ok(snap) => snapshots.push((place(machine, root, None, snap.files), snap.digest)),
                Err(e) => {
                    st.diag.record_line(json!({"evento": "dream.peer_unreachable", "nivel": "aviso", "maquina": machine, "codigo": super::code_of(&e)}));
                    unread.push(unread_place(machine, root));
                }
            }
        }
    }
    let base_at = snapshots
        .iter()
        .position(|(p, _)| p.machine == ctx.me)
        .or_else(|| snapshots.iter().enumerate().max_by_key(|(_, (p, _))| p.before.len()).map(|(i, _)| i))
        .ok_or_else(|| no_place_error(&unread))?;
    let base = snapshots[base_at].0.before.clone();
    let base_digest = snapshots[base_at].1.clone();

    let mut inputs = Vec::new();
    let mut session_inputs: Vec<SessionRead> = Vec::new();
    for (n, i) in picked.iter().enumerate() {
        let names: Vec<String> = (0..pieces[*i].parts.len()).map(|k| format!("s{n}-p{k}.txt")).collect();
        for (name, part) in names.iter().zip(&pieces[*i].parts) {
            inputs.push(Input { name: name.clone(), text: part.clone(), required: false });
        }
        session_inputs.push(SessionRead { piece: *i, names, end: pieces[*i].end, part_ends: pieces[*i].part_ends.clone() });
    }
    for (n, (p, digest)) in snapshots.iter().enumerate() {
        if *digest != base_digest && !p.before.is_empty() {
            let text: String = p.before.iter().map(|(name, content)| format!("=== FILE {name} ===\n{content}\n")).collect();
            let machine: String = p.machine.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            inputs.push(Input { name: format!("memory-{machine}-{n}.txt"), text, required: true });
        }
    }

    std::fs::create_dir_all(ctx.paths.work()).map_err(|e| format!("dream_io: {e}"))?;
    let workdir = tempfile::Builder::new().prefix("run-").tempdir_in(ctx.paths.work()).map_err(|e| format!("dream_io: {e}"))?;
    let model = ctx.model();
    let (accounts, all) = (ctx.accounts.to_vec(), ctx.fallback.to_vec());
    let fallback = move |refused: &[PathBuf]| next_account(&accounts, refused).or_else(|| next_account(&all, refused));
    progress::project(idx, |p| p.calls_total = inputs.len() + 1);
    let recorder = Recorder::new(progress::calls_dir(&ctx.paths.runs(), ctx.run_id, pid), workdir.path(), idx);
    let payer = run::Payer::new(auth, &fallback).observed(&recorder).organizing(&ctx.config.model, ctx.effort());
    let job = run::Job { workdir: workdir.path(), base: &base, inputs: &inputs, cap_usd: cap, scrub: ctx.scrub };
    let outcome = run::dream_project(&job, &payer, &model).await;
    if recorder.unrecorded() {
        st.diag.record_line(json!({"evento": "dream.call_unrecorded", "nivel": "aviso", "projeto": pid, "codigo": "dream_call_unrecorded"}));
    }
    let spent = payer.spent();
    charge(ctx, state, &spent);
    let outcome = outcome.map_err(|e| e.to_string())?;
    // Daqui em diante o Parar não interrompe: gravar pela metade deixaria lugares sem Desfazer.
    // Chamada adiada nunca começou: o total passa a ser o que rodou.
    progress::project(idx, |p| {
        p.status = Status::Writing;
        p.calls_total = p.calls_done;
    });

    let _guard = super::native_guard(&ctx.st.hangar_dir, Some(ctx.generation)).await?;
    let mut changes = Vec::new();
    for (mut change, digest) in snapshots {
        // Só o código fica no registro: o erro do peer e o de IO podem trazer caminho ou texto de lá.
        let result: Result<(), String> = match &change.dir {
            Some(dir) => {
                let (dir, files, digest) = (PathBuf::from(dir), outcome.files.clone(), digest.clone());
                tokio::task::spawn_blocking(move || memory::write(&dir, &files, &digest))
                    .await
                    .map_err(|_| "dream_io".to_string())
                    .and_then(|r| r.map_err(|e| e.code().to_string()))
            }
            None => peers::memory_put(st, &change.machine, &change.root, &outcome.files, &digest, ctx.me).await.map_err(|e| super::code_of(&e)),
        };
        change.after = outcome.files.clone();
        change.written = result.is_ok();
        change.error = result.err();
        changes.push(change);
    }
    changes.extend(unread);
    let cost = spent.key_usd + spent.account_usd;
    let advanced = advancing(&changes, &session_inputs, &outcome.deferred);
    let cursors_before = advanced.iter().map(|a| (pieces[a.piece].cursor_key.clone(), state.cursors.get(&pieces[a.piece].cursor_key).copied())).collect();
    let record = RunRecord {
        run_id: ctx.run_id.into(),
        project: pid.into(),
        at: ctx.now,
        cost_usd: cost,
        places: changes,
        cursors_before,
        last_dream_before: ps.last_dream_at,
        deferred_before: ps.deferred.clone(),
        swept: Vec::new(),
        dropped_before: BTreeMap::new(),
        dropped: Vec::new(),
        criteria_version: 0,
    };
    save_record(ctx.paths, &record)?;

    for a in &advanced {
        state.cursors.insert(pieces[a.piece].cursor_key.clone(), a.cursor);
    }
    let failure = place_failure(&record.places);
    let entry = state.projects.entry(pid.into()).or_default();
    // Sem lugar gravado a data não anda, senão a sessão de cursor antigo e mtime anterior seria pulada.
    if record.places.iter().any(|p| p.written) {
        entry.last_dream_at = Some(ctx.now);
        let whole: BTreeSet<usize> = advanced.iter().filter(|a| a.whole).map(|a| a.piece).collect();
        entry.deferred = pieces.iter().enumerate().filter(|(i, _)| !whole.contains(i)).map(|(_, p)| (p.cursor_key.clone(), p.mtime)).chain(unread_sessions).collect();
    }
    if let Some(rate) = budget::measured_usd_per_char(outcome.analyzer_usd, outcome.analyzed_chars) {
        entry.usd_per_char = Some(rate);
    }
    entry.last_cost_usd = cost;
    entry.last_run_id = Some(ctx.run_id.into());
    entry.last_error = failure;
    st.diag.record_line(json!({"evento": "dream.project_done", "nivel": "info", "projeto": pid, "custo_usd": cost,
        "notas": outcome.files.len(), "aposentadas": outcome.retired, "sessoes": advanced.iter().filter(|a| a.whole).count(), "deferred_sessions": pieces.len() - advanced.iter().filter(|a| a.whole).count()}));
    Ok(Some(NoteCounts::between(&base, &outcome.files)))
}

/// A chave entra se existe e não recusou por crédito há pouco.
fn key_usable(ctx: &Ctx<'_>, state: &State) -> bool {
    !ctx.config.api_key.is_empty() && !state.key_refused(&hangar_core::credentials::mask_token(&ctx.config.api_key), ctx.now)
}

/// A conta de mais folga na semana, fora as que já recusaram nesta rodada.
fn next_account(accounts: &[(PathBuf, f64)], refused: &[PathBuf]) -> Option<Auth> {
    let left: Vec<(PathBuf, f64)> = accounts.iter().filter(|(dir, _)| !refused.contains(dir)).cloned().collect();
    // Só o filtro da semana importa aqui: o teto em dólar fica com quem chama.
    let limits = Limits { project_cap_usd: 0.0, month_cap_usd: None };
    match budget::decide(Mode::Account, false, &Month::default(), &limits, &left) {
        Plan::Account { dir, .. } => Some(Auth::Account(dir)),
        _ => None,
    }
}

/// Lança o gasto no mês e guarda a chave que recusou, para as próximas rodadas irem direto à conta.
fn charge(ctx: &Ctx<'_>, state: &mut State, spent: &run::Spent) {
    let month = state.month_at(ctx.now);
    month.key_usd += spent.key_usd;
    month.account_usd += spent.account_usd;
    if spent.key_refused {
        state.key_no_credit = Some(KeyRefusal { at: ctx.now, key: hangar_core::credentials::mask_token(&ctx.config.api_key) });
    }
}

/// Até onde anda o cursor de cada sessão lida: até o fim com todas as partes analisadas, senão até o
/// fim da última parte analisada em sequência desde a primeira. Nada anda sem um lugar gravado; lugar
/// que falhou não segura os outros, porque na rodada seguinte a memória dele é lida de novo e entra
/// como notas de outra máquina.
pub(super) fn advancing(places: &[PlaceChange], sessions: &[SessionRead], deferred: &BTreeSet<String>) -> Vec<Advance> {
    if !places.iter().any(|p| p.written) {
        return Vec::new();
    }
    sessions
        .iter()
        .filter_map(|s| {
            let done = s.names.iter().take_while(|n| !deferred.contains(*n)).count();
            if done == s.names.len() {
                return Some(Advance { piece: s.piece, cursor: s.end, whole: true });
            }
            let cursor = done.checked_sub(1).and_then(|last| s.part_ends.get(last)).copied()?;
            (s.part_ends.len() == s.names.len()).then_some(Advance { piece: s.piece, cursor, whole: false })
        })
        .collect()
}

/// `None` com todas as pastas gravadas; senão o primeiro código e as máquinas que falharam
/// (`dream_locked: vps`).
pub(super) fn place_failure(places: &[PlaceChange]) -> Option<String> {
    let failed: Vec<&PlaceChange> = places.iter().filter(|p| !p.written).collect();
    let code = failed.first()?.error.clone().unwrap_or_else(|| "dream_failed".into());
    let machines: BTreeSet<&str> = failed.iter().map(|p| p.machine.as_str()).collect();
    Some(format!("{code}: {}", machines.into_iter().collect::<Vec<_>>().join(", ")))
}

fn place(machine: &str, root: &str, dir: Option<&Path>, files: BTreeMap<String, String>) -> PlaceChange {
    PlaceChange {
        machine: machine.into(),
        root: root.into(),
        dir: dir.map(|d| d.to_string_lossy().into_owned()),
        before: files,
        after: BTreeMap::new(),
        retired: BTreeSet::new(),
        relinked: BTreeSet::new(),
        written: false,
        error: None,
    }
}

/// Leituras de uma pasta daqui antes de deixar o projeto para a próxima rodada.
pub(super) const LOCAL_READS: usize = 3;
const LOCAL_READ_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// A memória de uma pasta desta máquina. A que tem nota que não é texto vira lugar sem leitura inteira
/// (`Ok(Err)`): sem a nota no retrato, a gravação a apagaria. Outra falha pode passar: repete e, se
/// ficar, falha o projeto, que tenta de novo com os cursores parados.
pub(super) async fn read_local(machine: &str, root: &str, dir: &Path) -> Result<Result<(PlaceChange, String), PlaceChange>, String> {
    read_local_with(machine, root, dir, memory::read).await
}

pub(super) async fn read_local_with(
    machine: &str,
    root: &str,
    dir: &Path,
    mut read: impl FnMut(&Path) -> std::io::Result<memory::Snapshot>,
) -> Result<Result<(PlaceChange, String), PlaceChange>, String> {
    let mut attempt = 1;
    loop {
        let error = match read(dir) {
            Ok(snap) => return Ok(Ok((place(machine, root, Some(dir), snap.files), snap.digest))),
            Err(error) => error,
        };
        if error.kind() == std::io::ErrorKind::InvalidData {
            tracing::warn!(code = "dream_memory_unreadable", reason = ?error.kind(), "pasta de memória com nota ilegível ficou fora do sonho deste projeto");
            return Ok(Err(PlaceChange { error: Some(MEMORY_UNREADABLE.into()), ..place(machine, root, Some(dir), BTreeMap::new()) }));
        }
        if attempt == LOCAL_READS {
            tracing::warn!(code = "dream_memory_unreadable", reason = ?error.kind(), "pasta de memória que não abre deixou o projeto para a próxima rodada");
            return Err(format!("dream_io: {error}"));
        }
        attempt += 1;
        tokio::time::sleep(LOCAL_READ_WAIT).await;
    }
}

/// Sem lugar para gravar: a pasta ilegível daqui é a causa quando existe uma.
pub(super) fn no_place_error(unread: &[PlaceChange]) -> &'static str {
    if unread.iter().any(|p| p.error.as_deref() == Some(MEMORY_UNREADABLE)) { MEMORY_UNREADABLE } else { "dream_no_memory_place" }
}

pub(super) fn unread_place(machine: &str, root: &str) -> PlaceChange {
    PlaceChange { error: Some("dream_peer_failed".into()), ..place(machine, root, None, BTreeMap::new()) }
}

pub(crate) fn record_dir(paths: &Paths, run_id: &str) -> PathBuf {
    paths.runs().join(run_id)
}

pub(super) fn save_record(paths: &Paths, record: &RunRecord) -> Result<(), String> {
    let dir = record_dir(paths, &record.run_id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("dream_io: {e}"))?;
    let bytes = serde_json::to_vec(record).map_err(|e| format!("dream_io: {e}"))?;
    hangar_core::fs::atomic_write(&dir.join(record_file(&record.project)), &bytes).map_err(|e| format!("dream_io: {e}"))
}

/// `git:a/b-c` e `git:a/b/c` dão o mesmo nome limpo: o hash do id separa os dois registros.
fn record_file(project: &str) -> String {
    format!("{}.json", project_stem(project))
}

pub(crate) fn project_stem(project: &str) -> String {
    let hash = sha1_smol::Sha1::from(project).digest().to_string();
    format!("{}-{}", sanitize(project), &hash[..12])
}

pub(crate) fn project_name(id: &str) -> &str {
    id.rsplit(['/', ':']).next().unwrap_or(id)
}

pub(super) const RECORD_UNREADABLE: &str = "dream_record_unreadable";

/// Registro de um projeto que não pôde ser lido. O arquivo fica como está.
pub(crate) struct BadRecord {
    stem: String,
    at: DateTime<Utc>,
}

impl BadRecord {
    fn new(path: &Path) -> Self {
        let at = std::fs::metadata(path).and_then(|m| m.modified()).map_or(DateTime::UNIX_EPOCH, DateTime::<Utc>::from);
        Self { stem: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), at }
    }

    pub(crate) fn is_private(&self) -> bool {
        self.private_id().is_some()
    }

    fn private_id(&self) -> Option<String> {
        let (name, _) = self.stem.rsplit_once('-')?;
        let id = format!("{}{}", private::PREFIX, name.strip_prefix(&sanitize(private::PREFIX))?);
        private::project_id(&id).is_some().then_some(id)
    }

    /// O nome do arquivo traz o ID inteiro na memória privada; na antiga, só o estado diz de quem ele é.
    pub(crate) fn project(&self, state: &State) -> String {
        self.private_id()
            .or_else(|| state.projects.keys().find(|id| project_stem(id) == self.stem).cloned())
            .unwrap_or_else(|| self.stem.clone())
    }

    /// O que a tela mostra no lugar dele: o projeto sem nada gravado e o motivo.
    pub(crate) fn shown(&self, run_id: &str, me: &str, state: &State) -> RunRecord {
        let project = self.project(state);
        let empty = PlaceChange { error: Some(RECORD_UNREADABLE.into()), ..place(me, &project, None, BTreeMap::new()) };
        RunRecord {
            run_id: run_id.into(),
            project,
            at: self.at,
            cost_usd: 0.0,
            places: vec![empty],
            cursors_before: BTreeMap::new(),
            last_dream_before: None,
            deferred_before: BTreeMap::new(),
            swept: Vec::new(),
            dropped_before: BTreeMap::new(),
            dropped: Vec::new(),
            criteria_version: 0,
        }
    }
}

/// Os registros da rodada e os que não puderam ser lidos; com `project`, só o arquivo dele é aberto.
pub(crate) fn load_records(paths: &Paths, run_id: &str, project: Option<&str>) -> Result<(Vec<RunRecord>, Vec<BadRecord>), String> {
    if !run::valid_input_name(run_id) {
        return Err("dream_run_not_found".into());
    }
    let dir = record_dir(paths, run_id);
    match project {
        None => read_records(&dir).map_err(|_| "dream_run_not_found".to_string()),
        Some(project) => {
            let path = dir.join(record_file(project));
            Ok(open_records(path.try_exists().unwrap_or(true).then_some(path)))
        }
    }
}

fn read_records(dir: &Path) -> std::io::Result<(Vec<RunRecord>, Vec<BadRecord>)> {
    let entries = std::fs::read_dir(dir)?;
    Ok(open_records(entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json"))))
}

fn open_records(paths: impl IntoIterator<Item = PathBuf>) -> (Vec<RunRecord>, Vec<BadRecord>) {
    // A página da memória relê as pastas a cada abertura: um aviso por arquivo basta.
    static WARNED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
    let (mut records, mut bad) = (Vec::new(), Vec::new());
    for path in paths {
        let read = std::fs::read(&path).map_err(|_| "io").and_then(|bytes| serde_json::from_slice::<RunRecord>(&bytes).map_err(|_| "invalid"));
        match read {
            Ok(record) => records.push(record),
            Err(reason) => {
                bad.push(BadRecord::new(&path));
                if WARNED.lock().unwrap_or_else(|e| e.into_inner()).insert(path) {
                    tracing::warn!(code = "dream_record_unreadable", reason, "registro de um projeto da noite não pôde ser lido; os outros seguem");
                }
            }
        }
    }
    (records, bad)
}

/// Notas mexidas numa rodada, somadas nos projetos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunNotes {
    pub new: usize,
    pub changed: usize,
    pub removed: usize,
}

impl RunNotes {
    pub fn total(&self) -> usize {
        self.new + self.changed + self.removed
    }

    fn add(&mut self, counts: NoteCounts) {
        self.new += counts.new;
        self.changed += counts.changed;
        self.removed += counts.removed;
    }
}

/// Uma rodada para a página da memória. `at` em segundos Unix: o último projeto gravado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunSummary {
    pub run_id: String,
    pub at: i64,
    pub projects: usize,
    pub cost_usd: f64,
    pub notes: RunNotes,
}

/// As rodadas guardadas desde `since` (segundos Unix), a mais nova primeiro. Como no detalhe, só
/// entram registros do acervo em uso; o ilegível conta como projeto e o detalhe mostra o erro dele.
pub(crate) fn run_summaries(paths: &Paths, since: i64, private_memory: bool) -> Result<Vec<RunSummary>, String> {
    let entries = match std::fs::read_dir(paths.runs()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("dream_io: {e}")),
    };
    let cutoff = u64::try_from(since).ok().map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(run_id) = entry.file_name().to_str().map(str::to_owned) else { continue };
        if !run::valid_input_name(&run_id) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        // A pasta muda a cada registro gravado nela: mais velha que o corte, nenhum registro entra.
        if cutoff.is_some_and(|cut| entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < cut)) {
            continue;
        }
        let Ok((mut records, mut bad)) = read_records(&entry.path()) else { continue };
        records.retain(|r| private::project_id(&r.project).is_some() == private_memory);
        bad.retain(|b| b.is_private() == private_memory);
        let latest = records.iter().map(|r| r.at).max().or_else(|| bad.iter().map(|b| b.at).max());
        let Some(at) = latest.map(|at| at.timestamp()) else { continue };
        if at < since {
            continue;
        }
        let mut notes = RunNotes::default();
        for record in &records {
            add_record_notes(&mut notes, record);
        }
        let cost_usd = records.iter().map(|r| r.cost_usd).sum();
        out.push(RunSummary { run_id, at, projects: records.len() + bad.len(), cost_usd, notes });
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.run_id.cmp(&a.run_id)));
    Ok(out)
}

/// Só a pasta gravada conta; a mesma memória copiada em várias máquinas conta uma vez.
fn add_record_notes(total: &mut RunNotes, record: &RunRecord) {
    let mut seen: Vec<(&BTreeMap<String, String>, &BTreeMap<String, String>)> = Vec::new();
    for place in record.places.iter().filter(|p| p.written) {
        if seen.contains(&(&place.before, &place.after)) {
            continue;
        }
        seen.push((&place.before, &place.after));
        let mut counts = NoteCounts::between(&place.before, &place.after);
        // A arquivada continua gravada com outro texto, e a comparação a vê como mudada.
        let retired = place.after.iter().filter(|(id, v)| place.retired.contains(*id) && place.before.get(*id).is_some_and(|b| b != *v)).count();
        counts.changed -= retired;
        counts.removed += retired;
        total.add(counts);
    }
}

/// A memória de antes fica 30 dias, para o Desfazer. Devolve quantas pastas velhas não saíram.
fn prune_runs(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let limit = std::time::Duration::from_secs(RUNS_KEPT_DAYS * 86_400);
    let mut failed = 0;
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > limit);
        if old && std::fs::remove_dir_all(entry.path()).is_err() {
            failed += 1;
        }
    }
    failed
}

/// O texto do arquivo; só o que não existe vira vazio.
pub(crate) fn read_or_empty(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err("dream_io".into()),
    }
}

/// Grava o arquivo global; texto vazio apaga. Com `expect`, só grava se o atual ainda for ele.
pub(crate) fn write_user_memory(target: &Path, content: &str, expect: Option<&str>) -> Result<(), String> {
    if let Some(expect) = expect {
        if read_or_empty(target)? != expect {
            return Err("dream_memory_changed".into());
        }
    }
    let written = if content.is_empty() {
        std::fs::remove_file(target).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        target.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| hangar_core::fs::atomic_write(target, content.as_bytes()))
    };
    written.map_err(|_| "dream_io".into())
}

/// Notas `user`/`feedback` de todos os projetos desta máquina viram o arquivo global.
async fn user_pass(ctx: &Ctx<'_>, state: &mut State, idx: usize) -> Result<(), String> {
    let st = ctx.st;
    let base = st.env.claude_base.clone();
    let scan = base.clone();
    // Projeto desligado na tela não manda nota para o arquivo global.
    let read: &State = state;
    let disabled: HashSet<String> = read
        .roots
        .iter()
        .filter_map(|(key, entry)| {
            let machine = key.split_once('/')?.0;
            let off = machine == ctx.me && read.projects.get(&project_key(read, &entry.project, machine)).is_some_and(|p| !p.enabled);
            off.then(|| sanitize(&entry.root))
        })
        .collect();
    let notes = tokio::task::spawn_blocking(move || user_notes(&scan.join("projects"), &disabled)).await.map_err(|e| e.to_string())?;
    if notes.is_empty() {
        return Ok(());
    }
    let claude_md = read_or_empty(&base.join("CLAUDE.md"))?;
    let target = base.join(USER_MEMORY_PATH);
    let current = read_or_empty(&target)?;
    let limits = Limits { project_cap_usd: ctx.config.project_cap_usd, month_cap_usd: ctx.config.month_cap_usd };
    let month = state.month_at(ctx.now).clone();
    // Quem pôs todos os projetos na conta não quer a chave gasta na passada do usuário.
    let enabled: Vec<&ProjectState> = state.projects.iter().filter(|(id,p)| p.enabled && private::project_id(id).is_none()).map(|(_, p)| p).collect();
    let mode = if !enabled.is_empty() && enabled.iter().all(|p| p.mode == Mode::Account) { Mode::Account } else { Mode::Key };
    let (auth, cap) = match budget::decide(mode, key_usable(ctx, state), &month, &limits, ctx.accounts) {
        Plan::Key { cap_usd } => (Auth::Key, cap_usd),
        Plan::Account { dir, cap_usd } => (Auth::Account(dir), cap_usd),
        Plan::Skip(_) => return Err("dream_no_budget".into()),
    };
    std::fs::create_dir_all(ctx.paths.work()).map_err(|e| format!("dream_io: {e}"))?;
    let workdir = tempfile::Builder::new().prefix("user-").tempdir_in(ctx.paths.work()).map_err(|e| format!("dream_io: {e}"))?;
    let model = ctx.model();
    let (accounts, all) = (ctx.accounts.to_vec(), ctx.fallback.to_vec());
    let fallback = move |refused: &[PathBuf]| next_account(&accounts, refused).or_else(|| next_account(&all, refused));
    progress::project(idx, |p| p.calls_total = 1);
    let recorder = Recorder::new(progress::calls_dir(&ctx.paths.runs(), ctx.run_id, progress::USER_PROJECT), workdir.path(), idx);
    let payer = run::Payer::new(auth, &fallback).observed(&recorder).organizing(&ctx.config.model, ctx.effort());
    let job = run::UserJob { workdir: workdir.path(), notes: &notes, claude_md: &claude_md, current: &current, cap_usd: cap, scrub: ctx.scrub };
    let outcome = run::dream_user(&job, &payer, &model).await;
    if recorder.unrecorded() {
        st.diag.record_line(json!({"evento": "dream.call_unrecorded", "nivel": "aviso", "projeto": progress::USER_PROJECT, "codigo": "dream_call_unrecorded"}));
    }
    let spent = payer.spent();
    charge(ctx, state, &spent);
    let outcome = outcome.map_err(|e| e.to_string())?;
    // A versão de antes fica no registro da rodada, como a memória dos projetos.
    let record = record_dir(ctx.paths, ctx.run_id);
    std::fs::create_dir_all(&record).map_err(|e| format!("dream_io: {e}"))?;
    hangar_core::fs::atomic_write(&record.join(USER_BEFORE), current.as_bytes()).map_err(|e| format!("dream_io: {e}"))?;
    hangar_core::fs::atomic_write(&record.join(USER_AFTER), outcome.content.as_bytes()).map_err(|e| format!("dream_io: {e}"))?;
    let _guard = super::native_guard(&ctx.st.hangar_dir, Some(ctx.generation)).await?;
    write_user_memory(&target, &outcome.content, None)?;
    // Sem conferência: esta máquina é a única que escreve o arquivo global.
    for peer in st.peers.enabled_ids() {
        if let Err(e) = peers::user_put(st, &peer, &outcome.content, None, ctx.me).await {
            st.diag.record_line(json!({"evento": "dream.peer_unreachable", "nivel": "aviso", "maquina": peer, "codigo": super::code_of(&e)}));
        }
    }
    state.suggestions = outcome.suggestions;
    Ok(())
}

/// `(pasta do projeto, conteúdo)` das notas cujo cabeçalho diz `type: user` ou `type: feedback`.
fn user_notes(projects: &Path, skip: &HashSet<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(projects) else { return out };
    for project in entries.flatten() {
        if skip.contains(project.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let Ok(notes) = std::fs::read_dir(project.path().join("memory")) else { continue };
        for note in notes.flatten() {
            let name = note.file_name().to_string_lossy().into_owned();
            if name == memory::INDEX || !memory::valid_name(&name) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(note.path()) else { continue };
            let head = content.split("---").nth(1).unwrap_or("");
            if head.contains("type: user") || head.contains("type: feedback") {
                out.push((project.file_name().to_string_lossy().into_owned(), content));
            }
        }
    }
    out
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    #[test]
    fn the_pro_stays_out_only_while_a_larger_account_can_pay() {
        let (max, pro) = (PathBuf::from("/max"), PathBuf::from("/pro"));
        let rows = vec![(max.clone(), 50.0, false), (pro.clone(), 10.0, true)];
        let both = vec![(max.clone(), 50.0), (pro.clone(), 10.0)];
        assert_eq!(without_small_plans(both, &rows), vec![(max.clone(), 50.0)]);
        let busy = vec![(max.clone(), 80.0, false), (pro.clone(), 10.0, true)];
        let room = vec![(max.clone(), 80.0), (pro.clone(), 10.0)];
        assert_eq!(without_small_plans(room.clone(), &busy), room, "a maior acima do teto do sonho não tira a Pro");
    }

    #[test]
    fn the_night_cap_holds_for_a_pro_that_enters_later() {
        let start = vec![(PathBuf::from("/max"), 50.0), (PathBuf::from("/pro"), 10.0)];
        let now = vec![(PathBuf::from("/pro"), 14.0)];
        assert!(budget::night_room(&start, &now).is_empty(), "a Pro na foto do começo segue o teto da noite");
    }

    #[test]
    fn the_pro_pays_after_the_larger_account_refuses() {
        let (max, pro) = (PathBuf::from("/max"), PathBuf::from("/pro"));
        let preferred = vec![(max.clone(), 50.0)];
        let all = vec![(max.clone(), 50.0), (pro.clone(), 55.0)];
        let pick = |refused: &[PathBuf]| next_account(&preferred, refused).or_else(|| next_account(&all, refused));
        assert_eq!(pick(&[]), Some(Auth::Account(max.clone())), "a maior primeiro");
        assert_eq!(pick(&[max.clone()]), Some(Auth::Account(pro)), "recusada a maior, a Pro paga");
    }
}
