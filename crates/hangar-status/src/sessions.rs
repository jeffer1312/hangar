//! Bloco Sessões: quantas por provedor, quanto os processos delas consomem, caídas, adormecidas e fila.
//! Recebe tudo já coletado (linhas da lista, pids de cada sessão, mapa de filhos, leitura de processo):
//! nenhuma leitura de multiplexador ou de registro mora aqui.
use std::collections::{BTreeMap, HashMap, HashSet};

use hangar_api::session::SessionRow;
use hangar_api::status::{DeadSession, SessionUse, SessionsBlock, Usage};

/// ppid → filhos, no formato do `ChildrenMap` do servidor (`list/procs.rs`).
pub type Children = HashMap<i64, Vec<i64>>;

const PROVIDERS: [&str; 7] = ["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"];

/// A variável com a chave da sessão que o Codex põe no ambiente de cada comando da conversa.
const SESSION_KEY_VAR: &str = "CP_SESSION_KEY";

/// Só o Codex divide um app-server entre sessões: o que sobra do pool conta nele.
const POOL_PROVIDER: &str = "codex";

/// Grupo de processo de `SessionsBlock.by_process`, na ordem em que sai.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProcessGroup {
    Claude,
    CodexAppServer,
    PiOmpKimi,
    Cano,
    Tmux,
}

impl ProcessGroup {
    pub fn key(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::CodexAppServer => "codex_app_server",
            Self::PiOmpKimi => "pi_omp_kimi",
            Self::Cano => "cano",
            Self::Tmux => "tmux",
        }
    }

    /// Pelo nome do executável. O Claude instalado pelo instalador nativo roda com o nome da versão
    /// (`2.1.40`), e o Pi/omp como `node`: por isso a raiz da sessão traz o grupo dela (`Root::group`).
    /// A TUI do Codex também se chama `codex` e entra junto com o app-server.
    pub fn from_executable(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let base = lower.strip_suffix(".exe").unwrap_or(&lower);
        match base {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::CodexAppServer),
            "pi" | "omp" | "kimi" | "agy" | "opencode" => Some(Self::PiOmpKimi),
            "hangar-cano" => Some(Self::Cano),
            "tmux" | "psmux" => Some(Self::Tmux),
            // O servidor do tmux troca o título para `tmux: server`.
            _ if base.starts_with("tmux:") => Some(Self::Tmux),
            _ => None,
        }
    }

    /// O grupo do agente de cada provedor, para a raiz cujo nome não diz quem é.
    pub fn of_provider(provider: &str) -> Option<Self> {
        match provider {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::CodexAppServer),
            "pi" | "omp" | "kimi" | "antigravity" | "opencode" => Some(Self::PiOmpKimi),
            _ => None,
        }
    }
}

/// Uma leitura de processo. `cpu_pct` em porcentagem de um núcleo; ausente antes da segunda amostra.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcStat {
    pub name: String,
    pub rss_bytes: u64,
    pub cpu_pct: Option<f64>,
}

/// Quem lê memória e CPU por pid. `None` = processo que sumiu ou não pôde ser lido.
pub trait ProcessReading {
    fn read(&self, pid: u32) -> Option<ProcStat>;

    /// A chave da sessão que o processo herdou no ambiente (`SESSION_KEY_VAR`). Sem leitura do ambiente,
    /// o processo de um pool fica com o pool, não com uma sessão.
    fn session_key(&self, _pid: u32) -> Option<String> { None }
}

/// A CPU do `sysinfo` só vale depois de duas atualizações do mesmo `System`: quem chama garante isso.
impl ProcessReading for sysinfo::System {
    fn read(&self, pid: u32) -> Option<ProcStat> {
        let process = self.process(sysinfo::Pid::from_u32(pid))?;
        Some(ProcStat {
            name: process.name().to_string_lossy().into_owned(),
            rss_bytes: process.memory(),
            cpu_pct: Some(f64::from(process.cpu_usage())),
        })
    }

    /// Só o ambiente já lido (`ProcessRefreshKind::with_environ`) responde: quem chama lê o dos processos que importam.
    fn session_key(&self, pid: u32) -> Option<String> {
        let process = self.process(sysinfo::Pid::from_u32(pid))?;
        process.environ().iter().find_map(|var| var.to_str()?.strip_prefix(SESSION_KEY_VAR)?.strip_prefix('=').map(str::to_owned))
            .filter(|key| !key.is_empty())
    }
}

/// Um processo de onde a árvore da sessão parte (pane, agente, app-server do Codex, cano). `group` é o
/// que a fonte do pid já sabe; vale quando o nome do executável não diz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Root {
    pub pid: u32,
    pub group: Option<ProcessGroup>,
}

/// Um `codex app-server` dividido pelas sessões sem terminal da mesma conta: `cano` é o pai dele e
/// `sessions` dá o nome de cada sessão pela chave dela.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedPool {
    pub cano: u32,
    pub sessions: HashMap<String, String>,
}

/// A fila de uma sessão: quantas esperam e o relógio da mais antiga (`queue::oldest_waiting`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QueueWait {
    pub waiting: u32,
    pub oldest_ts: Option<f64>,
}

/// O que o bloco precisa, já coletado. `pids` por nome de sessão; `tmux_server` é o pid do servidor do
/// multiplexador, contado uma vez; `now` em segundos desde a época; `created` é a criação de cada
/// sessão em RFC 3339, pelo nome.
pub struct Facts<'a> {
    pub rows: &'a [SessionRow],
    pub created: &'a HashMap<String, String>,
    pub pids: &'a HashMap<String, Vec<Root>>,
    pub tmux_server: Option<u32>,
    pub children: &'a Children,
    pub pools: &'a [SharedPool],
    pub queues: &'a [QueueWait],
    pub now: f64,
}

#[derive(Default)]
struct Acc {
    count: u32,
    rss: Option<u64>,
    cpu: Option<f64>,
}

impl Acc {
    fn add(&mut self, stat: &ProcStat) {
        self.rss = Some(self.rss.unwrap_or(0) + stat.rss_bytes);
        if let Some(cpu) = stat.cpu_pct { self.cpu = Some(self.cpu.unwrap_or(0.0) + cpu); }
    }

    fn usage(self, key: &str) -> Usage {
        Usage { key: key.to_owned(), count: self.count, rss_bytes: self.rss, cpu_pct: self.cpu }
    }
}

fn is_dead(row: &SessionRow) -> bool { row.state == "dead" }

/// O que a soma devolve: os dois agrupamentos, cada sessão viva na ordem das linhas (sem
/// `created_at` nem série) e os pids visitados, para quem procura o que é de fora.
pub struct Counted {
    pub by_provider: Vec<Usage>,
    pub by_process: Vec<Usage>,
    pub items: Vec<SessionUse>,
    pub seen: HashSet<u32>,
}

/// Consumo por provedor e por grupo de processo. Cada sessão soma a árvore inteira das raízes dela, menos o cano
/// (da faixa Hangar; o provedor o soma e a faixa Agentes o desconta); um
/// processo entra uma vez só, mesmo alcançável por duas sessões. No grupo, o filho herda o grupo do
/// ancestral mais próximo (o MCP do Claude conta no Claude); processo sem grupo nenhum na linha (o shell
/// do pane) conta no provedor e fica fora de `by_process`. `count` é sessões no provedor e processos
/// no grupo; linha `dead` fica de fora. Por sessão vale a mesma regra: o pid alcançado por duas conta
/// na primeira. A adormecida não percorre a árvore e sai sem consumo: o pid do sidecar velho pode ser de
/// outro processo. Num pool compartilhado (`pools`), cada sessão leva só os comandos com a chave dela; o
/// resto do pool soma no provedor e nos grupos, sem entrar em sessão nenhuma.
pub fn usage(rows: &[SessionRow], pids: &HashMap<String, Vec<Root>>, tmux_server: Option<u32>, children: &Children,
    pools: &[SharedPool], procs: &dyn ProcessReading) -> Counted {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut providers: BTreeMap<&str, Acc> = BTreeMap::new();
    let mut groups: BTreeMap<ProcessGroup, Acc> = BTreeMap::new();
    if let Some(pid) = tmux_server && seen.insert(pid) && let Some(stat) = procs.read(pid) {
        let acc = groups.entry(ProcessGroup::Tmux).or_default();
        acc.count += 1;
        acc.add(&stat);
    }
    // Pid de cano que agora é de outro programa (o pool morreu): não é do Hangar.
    let pools: Vec<&SharedPool> = pools.iter()
        .filter(|pool| procs.read(pool.cano).is_some_and(|stat| ProcessGroup::from_executable(&stat.name) == Some(ProcessGroup::Cano)))
        .collect();
    let pooled = pooled_roots(&pools, children, procs);
    for row in rows.iter().filter(|row| !is_dead(row)) {
        let provider = providers.entry(row.provider.as_str()).or_default();
        provider.count += 1;
        let mut own = Acc::default();
        let stack = if row.asleep { Vec::new() } else {
            pids.get(&row.name).into_iter().chain(pooled.get(&row.name)).flatten().map(|root| (root.pid, root.group)).collect()
        };
        walk(stack, &mut seen, children, procs, provider, &mut groups, &mut own);
        items.push(SessionUse { name: row.name.clone(), provider: row.provider.clone(), headless: row.headless, asleep: row.asleep,
            state: row.state.clone(), rss_bytes: own.rss, cpu_pct: own.cpu, created_at: None, cpu_series: Vec::new() });
    }
    // Depois das sessões: o que sobra do pool (app-server, MCPs) é do provedor e de sessão nenhuma.
    for pool in pools {
        let provider = providers.entry(POOL_PROVIDER).or_default();
        // Os filhos saem da pilha antes do cano, já como Codex: o lançador no meio (o node do npm, o shim
        // do Windows) é agente, não Hangar.
        let mut stack = vec![(pool.cano, Some(ProcessGroup::Cano))];
        stack.extend(kids(children, pool.cano).map(|child| (child, Some(ProcessGroup::CodexAppServer))));
        walk(stack, &mut seen, children, procs, provider, &mut groups, &mut Acc::default());
    }
    let rank = |key: &str| PROVIDERS.iter().position(|p| *p == key).unwrap_or(PROVIDERS.len());
    let mut by_provider: Vec<(&str, Acc)> = providers.into_iter().collect();
    by_provider.sort_by_key(|entry| rank(entry.0));
    Counted {
        by_provider: by_provider.into_iter().map(|(key, acc)| acc.usage(key)).collect(),
        by_process: groups.into_iter().map(|(group, acc)| acc.usage(group.key())).collect(),
        items,
        seen,
    }
}

/// O bloco inteiro. `open` não conta as caídas; as adormecidas contam como abertas e também em `asleep`.
/// Caída sem código na linha sai com a causa `unknown`. Devolve também os pids visitados.
pub fn sessions_block(facts: &Facts, procs: &dyn ProcessReading) -> (SessionsBlock, HashSet<u32>) {
    let Counted { by_provider, by_process, mut items, seen } = usage(facts.rows, facts.pids, facts.tmux_server, facts.children, facts.pools, procs);
    for item in &mut items { item.created_at = facts.created.get(&item.name).cloned(); }
    let dead: Vec<DeadSession> = facts.rows.iter().filter(|row| is_dead(row))
        .map(|row| DeadSession { name: row.name.clone(), cause: row.problema.clone().unwrap_or_else(|| "unknown".into()) })
        .collect();
    let live = facts.rows.iter().filter(|row| !is_dead(row));
    let open = u32::try_from(live.clone().count()).unwrap_or(u32::MAX);
    let asleep = u32::try_from(live.filter(|row| row.asleep).count()).unwrap_or(u32::MAX);
    let queued = facts.queues.iter().map(|q| q.waiting).fold(0u32, u32::saturating_add);
    let oldest = facts.queues.iter().filter(|q| q.waiting > 0).filter_map(|q| q.oldest_ts).reduce(f64::min);
    // Relógio da fila à frente do nosso (outra máquina gravou) vale zero, nunca negativo.
    let oldest_queued_secs = oldest.map(|ts| (facts.now - ts).max(0.0) as u64);
    (SessionsBlock { open, by_provider, by_process, dead, asleep, queued, oldest_queued_secs, items: Some(items) }, seen)
}

pub fn kids(children: &Children, pid: u32) -> impl Iterator<Item = u32> + '_ {
    children.get(&i64::from(pid)).into_iter().flatten().filter_map(|child| u32::try_from(*child).ok())
}

/// As raízes de cada sessão dentro dos pools: abaixo do cano, o primeiro processo com a chave de uma
/// sessão do pool é dela, com os descendentes. O app-server e os MCPs dele não levam chave e ficam com o pool.
fn pooled_roots(pools: &[&SharedPool], children: &Children, procs: &dyn ProcessReading) -> HashMap<String, Vec<Root>> {
    let mut roots: HashMap<String, Vec<Root>> = HashMap::new();
    for pool in pools {
        let mut visited = HashSet::new();
        let mut stack: Vec<u32> = kids(children, pool.cano).collect();
        while let Some(pid) = stack.pop() {
            if !visited.insert(pid) { continue; }
            if let Some(name) = procs.session_key(pid).and_then(|key| pool.sessions.get(&key)) {
                roots.entry(name.clone()).or_default().push(Root { pid, group: Some(ProcessGroup::CodexAppServer) });
                continue;
            }
            stack.extend(kids(children, pid));
        }
    }
    roots
}

/// Soma a árvore das raízes no provedor e nos grupos; `own` (a sessão) fica sem o cano.
fn walk(mut stack: Vec<(u32, Option<ProcessGroup>)>, seen: &mut HashSet<u32>, children: &Children, procs: &dyn ProcessReading,
    provider: &mut Acc, groups: &mut BTreeMap<ProcessGroup, Acc>, own: &mut Acc) {
    while let Some((pid, inherited)) = stack.pop() {
        if !seen.insert(pid) { continue; }
        // Sumiu entre o mapa e a leitura: os filhos dele foram herdados por outro processo.
        let Some(stat) = procs.read(pid) else { continue };
        provider.add(&stat);
        let group = ProcessGroup::from_executable(&stat.name).or(inherited);
        // O cano é da faixa Hangar: a sessão, como a faixa Agentes, fica sem ele.
        if group != Some(ProcessGroup::Cano) { own.add(&stat); }
        if let Some(group) = group {
            let acc = groups.entry(group).or_default();
            acc.count += 1;
            acc.add(&stat);
        }
        stack.extend(kids(children, pid).map(|child| (child, group)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(HashMap<u32, ProcStat>, HashMap<u32, String>);

    impl Fake {
        fn new(items: &[(u32, &str, u64, f64)]) -> Self {
            Self(items.iter().map(|(pid, name, rss, cpu)| (*pid, ProcStat { name: (*name).into(), rss_bytes: *rss, cpu_pct: Some(*cpu) })).collect(),
                HashMap::new())
        }

        fn keyed(mut self, keys: &[(u32, &str)]) -> Self {
            self.1 = keys.iter().map(|(pid, key)| (*pid, (*key).to_owned())).collect();
            self
        }
    }

    impl ProcessReading for Fake {
        fn read(&self, pid: u32) -> Option<ProcStat> { self.0.get(&pid).cloned() }
        fn session_key(&self, pid: u32) -> Option<String> { self.1.get(&pid).cloned() }
    }

    fn row(name: &str, provider: &str) -> SessionRow {
        serde_json::from_value(serde_json::json!({"name": name, "provider": provider})).unwrap()
    }

    fn find<'a>(list: &'a [Usage], key: &str) -> &'a Usage { list.iter().find(|u| u.key == key).unwrap_or_else(|| panic!("{key} ausente: {list:?}")) }

    fn roots(items: Vec<(&str, Vec<Root>)>) -> HashMap<String, Vec<Root>> {
        items.into_iter().map(|(name, list)| (name.to_owned(), list)).collect()
    }

    #[test]
    fn sums_by_provider_counts_tmux_once_and_adds_the_claude_child_to_claude() {
        // tmux(1) → bash(10) → claude "2.1.40"(11) → node MCP(12); tmux(1) → bash(20) → codex TUI(21);
        // app-server do Codex(30) fora do pane; segunda sessão Claude: bash(40) → claude(41).
        let procs = Fake::new(&[
            (1, "tmux: server", 8, 0.5),
            (10, "bash", 4, 0.0), (11, "2.1.40", 300, 10.0), (12, "node", 100, 2.0),
            (20, "bash", 4, 0.0), (21, "codex", 50, 1.0), (30, "codex", 70, 3.0),
            (40, "bash", 4, 0.0), (41, "claude", 200, 5.0),
        ]);
        let children: Children = HashMap::from([(1, vec![10, 20, 40]), (10, vec![11]), (11, vec![12]), (20, vec![21]), (40, vec![41])]);
        let rows = vec![row("a", "claude"), row("b", "codex"), row("c", "claude")];
        let claude = Some(ProcessGroup::Claude);
        let pids = roots(vec![
            ("a", vec![Root { pid: 10, group: None }, Root { pid: 11, group: claude }]),
            ("b", vec![Root { pid: 20, group: None }, Root { pid: 30, group: Some(ProcessGroup::CodexAppServer) }]),
            ("c", vec![Root { pid: 40, group: None }, Root { pid: 41, group: claude }]),
        ]);
        let Counted { by_provider, by_process, items, seen } = usage(&rows, &pids, Some(1), &children, &[], &procs);

        let per: Vec<(&str, Option<u64>, Option<f64>)> = items.iter().map(|i| (i.name.as_str(), i.rss_bytes, i.cpu_pct)).collect();
        assert_eq!(per, [("a", Some(4 + 300 + 100), Some(12.0)), ("b", Some(4 + 50 + 70), Some(4.0)), ("c", Some(4 + 200), Some(5.0))]);
        assert_eq!(seen, HashSet::from([1, 10, 11, 12, 20, 21, 30, 40, 41]), "o servidor do tmux também é do Hangar");
        assert_eq!(by_provider.iter().map(|u| u.key.as_str()).collect::<Vec<_>>(), ["claude", "codex"]);
        let c = find(&by_provider, "claude");
        assert_eq!((c.count, c.rss_bytes, c.cpu_pct), (2, Some(4 + 300 + 100 + 4 + 200), Some(17.0)), "o pid 11 alcançado duas vezes conta uma");
        let x = find(&by_provider, "codex");
        assert_eq!((x.count, x.rss_bytes), (1, Some(4 + 50 + 70)));

        let claude = find(&by_process, "claude");
        assert_eq!((claude.count, claude.rss_bytes), (3, Some(300 + 100 + 200)), "o node filho do Claude soma no Claude");
        let tmux = find(&by_process, "tmux");
        assert_eq!((tmux.count, tmux.rss_bytes), (1, Some(8)), "o servidor do tmux conta uma vez, sem os panes");
        assert_eq!(find(&by_process, "codex_app_server").count, 2);
        assert!(by_process.iter().all(|u| u.key != "cano" && u.key != "pi_omp_kimi"), "grupo sem processo não sai");
    }

    #[test]
    fn a_vanished_process_and_its_subtree_are_skipped() {
        let procs = Fake::new(&[(11, "claude", 300, 1.0)]);
        let children: Children = HashMap::from([(10, vec![11])]);
        let pids = roots(vec![("a", vec![Root { pid: 10, group: None }])]);
        let Counted { by_provider, by_process, items, .. } = usage(&[row("a", "claude")], &pids, None, &children, &[], &procs);
        assert_eq!((items[0].rss_bytes, items[0].cpu_pct), (None, None));
        let a = find(&by_provider, "claude");
        assert_eq!((a.count, a.rss_bytes), (1, None), "a sessão conta, a memória fica sem fonte");
        assert!(by_process.is_empty());
    }

    #[test]
    fn the_block_counts_dead_asleep_and_the_oldest_queue() {
        let mut dead = row("morta", "claude");
        dead.state = "dead".into();
        dead.problema = Some("terminal_out_of_memory".into());
        let mut gone = row("sem-codigo", "codex");
        gone.state = "dead".into();
        let mut sleeping = row("dorme", "claude");
        sleeping.asleep = true;
        let rows = vec![dead, gone, sleeping, row("viva", "pi")];
        let pids = HashMap::new();
        let children = Children::new();
        let queues = [QueueWait { waiting: 2, oldest_ts: Some(900.0) }, QueueWait { waiting: 1, oldest_ts: Some(700.0) },
            QueueWait { waiting: 0, oldest_ts: Some(100.0) }];
        let created = HashMap::from([("viva".to_owned(), "2026-12-04T10:00:00Z".to_owned())]);
        let facts = Facts { rows: &rows, created: &created, pids: &pids, tmux_server: None, children: &children, pools: &[], queues: &queues, now: 1000.0 };
        let (block, _) = sessions_block(&facts, &Fake::new(&[]));
        let items = block.items.as_deref().expect("lista de sessões");
        assert_eq!(items.iter().map(|i| (i.name.as_str(), i.asleep, i.created_at.as_deref())).collect::<Vec<_>>(),
            [("dorme", true, None), ("viva", false, Some("2026-12-04T10:00:00Z"))], "caídas fora; sem spec, sem criação");
        assert_eq!((block.open, block.asleep, block.queued, block.oldest_queued_secs), (2, 1, 3, Some(300)));
        assert_eq!(block.dead, vec![
            DeadSession { name: "morta".into(), cause: "terminal_out_of_memory".into() },
            DeadSession { name: "sem-codigo".into(), cause: "unknown".into() },
        ]);
        assert_eq!(block.by_provider.iter().map(|u| (u.key.as_str(), u.count)).collect::<Vec<_>>(), [("claude", 1), ("pi", 1)]);
    }

    #[test]
    fn a_pid_shared_by_two_sessions_counts_in_the_first_and_a_sleeping_one_has_no_use() {
        let procs = Fake::new(&[(10, "bash", 4, 1.0), (11, "node", 100, 2.0), (20, "bash", 6, 0.5)]);
        let children: Children = HashMap::from([(10, vec![11]), (20, vec![11])]);
        let mut sleeping = row("dorme", "claude");
        (sleeping.asleep, sleeping.headless) = (true, true);
        let rows = vec![row("a", "pi"), row("b", "pi"), sleeping];
        let pids = roots(vec![("a", vec![Root { pid: 10, group: None }]), ("b", vec![Root { pid: 20, group: None }]),
            ("dorme", vec![Root { pid: 20, group: None }])]);
        let Counted { items, .. } = usage(&rows, &pids, None, &children, &[], &procs);
        let per: Vec<(&str, Option<u64>, Option<f64>, bool, bool)> =
            items.iter().map(|i| (i.name.as_str(), i.rss_bytes, i.cpu_pct, i.headless, i.asleep)).collect();
        assert_eq!(per, [("a", Some(104), Some(3.0), false, false), ("b", Some(6), Some(0.5), false, false), ("dorme", None, None, true, true)]);
    }

    #[test]
    fn a_sleeping_session_does_not_walk_its_tree() {
        let procs = Fake::new(&[(30, "bash", 4, 1.0), (31, "claude", 300, 2.0)]);
        let children: Children = HashMap::from([(30, vec![31])]);
        let mut sleeping = row("dorme", "claude");
        sleeping.asleep = true;
        let pids = roots(vec![("dorme", vec![Root { pid: 30, group: Some(ProcessGroup::Claude) }])]);
        let Counted { by_provider, by_process, items, seen } = usage(&[sleeping], &pids, None, &children, &[], &procs);
        assert!(seen.is_empty(), "o pid velho fica livre para o resto do PC");
        let claude = find(&by_provider, "claude");
        assert_eq!((claude.count, claude.rss_bytes, claude.cpu_pct), (1, None, None), "conta como sessão, sem consumo");
        assert!(by_process.is_empty());
        assert_eq!((items[0].rss_bytes, items[0].cpu_pct), (None, None));
    }

    #[test]
    fn the_session_leaves_its_cano_out_like_the_agents_band() {
        // pane bash(10); cano(100) → claude(101), na ordem dos sidecars: o cano antes do agente.
        let procs = Fake::new(&[(10, "bash", 4, 0.5), (100, "hangar-cano", 100, 1.0), (101, "claude", 300, 6.0)]);
        let children: Children = HashMap::from([(100, vec![101])]);
        let pids = roots(vec![("a", vec![Root { pid: 10, group: None }, Root { pid: 100, group: Some(ProcessGroup::Cano) },
            Root { pid: 101, group: Some(ProcessGroup::Claude) }])]);
        let Counted { by_provider, by_process, items, .. } = usage(&[row("a", "claude")], &pids, None, &children, &[], &procs);
        assert_eq!((items[0].rss_bytes, items[0].cpu_pct), (Some(304), Some(6.5)), "shell e agente; o cano fica na faixa Hangar");
        assert_eq!(find(&by_provider, "claude").rss_bytes, Some(404), "o provedor ainda soma o cano, que a faixa Agentes desconta");
        assert_eq!(find(&by_process, "cano").rss_bytes, Some(100));
    }

    fn pool(cano: u32, sessions: &[(&str, &str)]) -> SharedPool {
        SharedPool { cano, sessions: sessions.iter().map(|(key, name)| ((*key).to_owned(), (*name).to_owned())).collect() }
    }

    fn headless_codex(name: &str) -> SessionRow {
        let mut row = row(name, "codex");
        row.headless = true;
        row
    }

    #[test]
    fn each_session_of_a_shared_codex_pool_counts_only_its_own_commands() {
        // cano(100) → app-server(101) → qemu(110, chave ka) → filho(111); cargo(120, chave kb); MCP node(130, sem chave).
        // A sessão c, parada, está no mesmo pool e não tem comando nenhum.
        let procs = Fake::new(&[(100, "hangar-cano", 10, 0.5), (101, "codex", 200, 30.0), (110, "qemu-system-x86", 2000, 400.0),
            (111, "qemu-helper", 50, 10.0), (120, "cargo", 500, 300.0), (130, "node", 80, 1.0)])
            .keyed(&[(110, "ka"), (111, "ka"), (120, "kb")]);
        let children: Children = HashMap::from([(100, vec![101]), (101, vec![110, 120, 130]), (110, vec![111])]);
        let pools = [pool(100, &[("ka", "a"), ("kb", "b"), ("kc", "c")])];
        let rows = vec![headless_codex("c"), headless_codex("a"), headless_codex("b")];
        let Counted { by_provider, by_process, items, seen } = usage(&rows, &HashMap::new(), None, &children, &pools, &procs);

        let per: Vec<(&str, Option<u64>, Option<f64>)> = items.iter().map(|i| (i.name.as_str(), i.rss_bytes, i.cpu_pct)).collect();
        assert_eq!(per, [("c", None, None), ("a", Some(2050), Some(410.0)), ("b", Some(500), Some(300.0))],
            "cada uma só com os comandos dela; a parada fica sem consumo");
        let codex = find(&by_provider, "codex");
        assert_eq!((codex.count, codex.rss_bytes, codex.cpu_pct), (3, Some(2840), Some(741.5)), "o provedor soma o pool inteiro");
        assert_eq!(find(&by_process, "cano").rss_bytes, Some(10), "o cano do pool fica na faixa Hangar");
        let app = find(&by_process, "codex_app_server");
        assert_eq!((app.count, app.rss_bytes), (5, Some(2830)), "app-server, MCP e comandos no grupo do Codex");
        assert_eq!(seen, HashSet::from([100, 101, 110, 111, 120, 130]), "nada do pool vira programa de fora");
    }

    #[test]
    fn a_shared_pool_without_commands_counts_in_the_provider_and_in_no_session() {
        let procs = Fake::new(&[(100, "hangar-cano", 10, 0.5), (101, "codex", 200, 30.0)]);
        let children: Children = HashMap::from([(100, vec![101])]);
        let pools = [pool(100, &[("ka", "a"), ("kb", "b")])];
        let rows = vec![headless_codex("a"), headless_codex("b")];
        let Counted { by_provider, items, .. } = usage(&rows, &HashMap::new(), None, &children, &pools, &procs);
        assert!(items.iter().all(|i| (i.rss_bytes, i.cpu_pct) == (None, None)), "o app-server não é de sessão nenhuma: {items:?}");
        let codex = find(&by_provider, "codex");
        assert_eq!((codex.count, codex.rss_bytes, codex.cpu_pct), (2, Some(210), Some(30.5)), "mas a CPU dele aparece no provedor");
    }

    #[test]
    fn a_wrapper_between_the_pool_cano_and_codex_counts_as_agent_not_cano() {
        // cano(100) → node do npm(101) → codex(102): o node é do Codex, não do Hangar.
        let procs = Fake::new(&[(100, "hangar-cano", 10, 0.5), (101, "node", 50, 1.0), (102, "codex", 200, 30.0)]);
        let children: Children = HashMap::from([(100, vec![101]), (101, vec![102])]);
        let pools = [pool(100, &[("ka", "a")])];
        let Counted { by_process, .. } = usage(&[headless_codex("a")], &HashMap::new(), None, &children, &pools, &procs);
        assert_eq!(find(&by_process, "cano").rss_bytes, Some(10), "só o cano na faixa Hangar");
        assert_eq!(find(&by_process, "codex_app_server").rss_bytes, Some(250));
    }

    #[test]
    fn a_pool_whose_cano_pid_is_now_another_program_is_not_counted() {
        // O pool morreu e o pid 500 do sidecar agora é de um navegador, com um filho.
        let procs = Fake::new(&[(500, "firefox", 900, 20.0), (501, "firefox", 300, 5.0)]);
        let children: Children = HashMap::from([(500, vec![501])]);
        let pools = [pool(500, &[("ka", "a")])];
        let Counted { by_provider, by_process, seen, .. } = usage(&[headless_codex("a")], &HashMap::new(), None, &children, &pools, &procs);
        assert!(seen.is_empty(), "o navegador fica no resto do PC: {seen:?}");
        let codex = find(&by_provider, "codex");
        assert_eq!((codex.count, codex.rss_bytes), (1, None));
        assert!(by_process.is_empty());
    }

    #[test]
    fn executable_names_map_to_groups() {
        assert_eq!(ProcessGroup::from_executable("hangar-cano.exe"), Some(ProcessGroup::Cano));
        assert_eq!(ProcessGroup::from_executable("Claude.exe"), Some(ProcessGroup::Claude));
        assert_eq!(ProcessGroup::from_executable("psmux.exe"), Some(ProcessGroup::Tmux));
        assert_eq!(ProcessGroup::from_executable("kimi"), Some(ProcessGroup::PiOmpKimi));
        assert_eq!(ProcessGroup::from_executable("bash"), None);
    }
}
