//! O retrato desta máquina, barato: só relê o item cujo arquivo mudou.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::Permissions,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use hangar_core::{
    ids::sha256_hex,
    path_markers::{HEAVY_DIRS, resolve},
};
use hangar_local_server::versions::parse;
use hangar_main_machine::{Entry, FROM_MAIN, Side, is_automatic, load_state};
use serde_json::{Map, Value};

use crate::{
    config_sync::{
        bundle::{Bundle, ITEMS},
        entries::{self, Folder, Snapshot},
        export::codex_registry,
        http::full_context,
        rules,
        source::{Context, read_json},
    },
    routes::AppState,
};

/// Arquivo gravado há menos que isto pode mudar de novo com a mesma data e o mesmo tamanho: a leitura dele não se guarda.
const SETTLED: Duration = Duration::from_secs(2);

/// São muitos arquivos: entre uma conferência e outra vale a última.
const HEAVY_EVERY: Duration = Duration::from_secs(5 * 60);
/// Uma pasta por entrada: só a que mudou é lida de novo.
const FOLDERS: [&str; 2] = ["claude_skills", "claude_agents"];

/// A entrada pode andar entre as máquinas, sozinha ou com o toque.
pub(super) fn travels(entry: &str) -> bool {
    entry.split_once('/').is_some_and(|(item, key)| !key.is_empty() && (is_automatic(entry) || FROM_MAIN.contains(&item)))
}

#[derive(PartialEq)]
struct Seen {
    path: PathBuf,
    link: Option<PathBuf>,
    /// `None`: não existe ou não abre.
    file: Option<(u64, SystemTime, Permissions)>,
}

impl Seen {
    fn at(path: PathBuf) -> Self {
        let file = std::fs::metadata(&path).ok().and_then(|meta| Some((meta.len(), meta.modified().ok()?, meta.permissions())));
        Self { link: std::fs::read_link(&path).ok(), file, path }
    }
}

#[derive(Default, PartialEq)]
struct Signature {
    files: Vec<Seen>,
    /// O resumo dos `mcpServers`: o Claude regrava o resto do `.claude.json` durante o uso.
    servers: Option<String>,
    /// As preferências devolvidas ao padrão moram no estado, que muda por outros motivos.
    resets: BTreeSet<Entry>,
}

impl Signature {
    /// `None` quando nem o que decide a leitura se lê.
    fn of(ctx: &Context, item: &str) -> Option<Self> {
        let home = Path::new(&ctx.roots.home);
        let hangar = home.join(".hangar");
        let claude = Path::new(&ctx.roots.claude);
        let settings = claude.join("settings.json");
        let mut resets = BTreeSet::new();
        let paths = match item {
            "hangar_prefs" => {
                resets = load_state(home).ok()?.resets;
                vec![
                    ctx.preferences.clone(),
                    hangar.join("api-keys.json"),
                    hangar_placement::store::path(home),
                    ctx.worktree_home.join(".hangar/worktree-settings.json"),
                ]
            }
            "claude_instructions" => {
                let mut paths = vec![rules::copies_file(home)];
                let loose = children(claude).into_iter().chain(children(&claude.join("docs")));
                paths.extend(loose.filter(|path| path.extension().is_some_and(|extension| extension == "md")));
                tree(&claude.join("rules"), &mut paths, &mut HashSet::new());
                paths
            }
            "claude_hooks" => {
                let mut paths = vec![settings];
                tree(&claude.join("hooks"), &mut paths, &mut HashSet::new());
                paths
            }
            "claude_plugins" => {
                vec![settings, claude.join("plugins/installed_plugins.json"), claude.join("plugins/known_marketplaces.json")]
            }
            "claude_env" | "claude_settings" => vec![settings],
            "codex" => {
                let mut paths = ["AGENTS.md", "config.toml"].map(|name| Path::new(&ctx.roots.codex).join(name)).to_vec();
                paths.push(codex_registry(&ctx.roots).ok()?);
                paths
            }
            _ => ctx.value_files(item),
        };
        Some(Self { files: paths.into_iter().map(Seen::at).collect(), resets, servers: None })
    }

    /// Tudo o que há numa pasta, ou o próprio arquivo.
    fn inside(path: PathBuf) -> Self {
        let mut paths = Vec::new();
        tree(&path, &mut paths, &mut HashSet::new());
        paths.push(path);
        Self { files: paths.into_iter().map(Seen::at).collect(), ..Self::default() }
    }

    fn settled(&self, now: SystemTime) -> bool {
        let old = |at: &SystemTime| now.duration_since(*at).map_or(true, |age| age >= SETTLED);
        self.files.iter().all(|seen| seen.file.as_ref().is_none_or(|(_, at, _)| old(at)))
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

/// `visited` corta a pasta que, por link, leva a ela mesma.
fn tree(dir: &Path, paths: &mut Vec<PathBuf>, visited: &mut HashSet<PathBuf>) {
    if !dir.canonicalize().is_ok_and(|real| visited.insert(real)) {
        return;
    }
    for path in children(dir) {
        let heavy = path.file_name().is_some_and(|name| HEAVY_DIRS.iter().any(|heavy| name == *heavy));
        if !heavy && path.is_dir() {
            tree(&path, paths, visited);
        }
        paths.push(path);
    }
}

/// A assinatura da última leitura e, quando ela se guarda, o que foi lido.
type Part = (Option<Signature>, Option<Snapshot>);

/// Os scripts que os hooks e os MCP usam, onde estiverem, com a pasta deles: um arquivo novo nela também vai junto.
fn scripts(ctx: &Context, item: &str, part: &Snapshot) -> Vec<Seen> {
    let prefix = format!("{item}/ref:");
    let mut seen = Vec::new();
    for marked in part.sides.keys().filter_map(|entry| entry.strip_prefix(&prefix)) {
        let path = PathBuf::from(resolve(marked, &ctx.roots));
        seen.extend(path.parent().map(|dir| Seen::at(dir.to_owned())));
        seen.push(Seen::at(path));
    }
    seen
}

#[derive(Default)]
pub(super) struct Cache {
    /// Por item, ou por entrada nos de pastas.
    parts: BTreeMap<String, Part>,
    /// Sobe quando qualquer arquivo do que vai sozinho muda, também no que o retrato não mostra (o transcritor daqui).
    changes: u64,
    /// A última conferência de `FROM_MAIN`.
    heavy: Option<(SystemTime, Snapshot)>,
    servers: Option<(Seen, String)>,
}

impl Cache {
    /// `signature` é de antes de `read`: o que mudar durante a leitura aparece na próxima.
    fn part(&mut self, key: &str, signature: Option<Signature>, now: SystemTime, read: impl FnOnce() -> Snapshot) -> Snapshot {
        match self.parts.get(key) {
            Some((seen, part)) if *seen == signature => {
                if let Some(part) = part {
                    return part.clone();
                }
            }
            _ => self.changes += u64::from(is_automatic(key)),
        }
        let part = read();
        let keep = part.unread.is_empty() && signature.as_ref().is_some_and(|signature| signature.settled(now));
        self.parts.insert(key.to_owned(), (signature, keep.then(|| part.clone())));
        part
    }

    fn servers(&mut self, path: &Path) -> Option<String> {
        let seen = Seen::at(path.to_owned());
        if let Some((last, servers)) = &self.servers
            && *last == seen
        {
            return Some(servers.clone());
        }
        let servers = sha256_hex(&serde_json::to_vec(&read_json(path).ok()?["mcpServers"]).ok()?);
        self.servers = Some((seen, servers.clone()));
        Some(servers)
    }

    fn signature(&mut self, ctx: &Context, item: &str) -> Option<Signature> {
        let mut signature = Signature::of(ctx, item)?;
        if item == "claude_mcp" {
            signature.servers = Some(self.servers(&ctx.claude_json)?);
        }
        if let Some((_, Some(part))) = self.parts.get(item) {
            signature.files.extend(scripts(ctx, item, part));
        }
        Some(signature)
    }

    fn folder(&mut self, ctx: &Context, item: &str, now: SystemTime) -> Snapshot {
        let Ok(folder) = Folder::open(ctx, item) else { return entries::snapshot(ctx, &[item]) };
        let mut all = Snapshot::default();
        let mut found = BTreeSet::new();
        for name in folder.names() {
            let key = format!("{item}/{name}");
            let signature = Signature::inside(Path::new(&ctx.roots.claude).join(name));
            absorb(&mut all, self.part(&key, Some(signature), now, || folder.read(name)));
            found.insert(key);
        }
        self.parts.retain(|key, _| found.contains(key) || key.split_once('/').is_none_or(|(of, _)| of != item));
        all
    }

    fn read(&mut self, ctx: &Context, items: impl IntoIterator<Item = &'static str>, now: SystemTime) -> Snapshot {
        let mut all = Snapshot { exec_unknown: ctx.exec_unknown, ..Default::default() };
        for item in items {
            let part = if FOLDERS.contains(&item) {
                self.folder(ctx, item, now)
            } else {
                let signature = self.signature(ctx, item);
                self.part(item, signature, now, || entries::snapshot(ctx, &[item]))
            };
            absorb(&mut all, part);
        }
        all
    }

    fn everything(&mut self, ctx: &Context, now: SystemTime) -> Snapshot {
        let mut all = self.read(ctx, ITEMS.into_iter().filter(|item| is_automatic(item)), now);
        let recent = |at: &SystemTime| now.duration_since(*at).is_ok_and(|age| age < HEAVY_EVERY);
        let heavy = match self.heavy.take() {
            Some((at, heavy)) if recent(&at) => (at, heavy),
            _ => (now, self.read(ctx, FROM_MAIN, now)),
        };
        absorb(&mut all, heavy.1.clone());
        self.heavy = Some(heavy);
        all
    }

    /// Algo de `FROM_MAIN` foi gravado: a próxima leitura confere já.
    pub(super) fn measure_again(&mut self) {
        self.heavy = None;
    }

    /// O pacote saiu com outro conteúdo que o anunciado: sem conferir já, quem segue o recusaria até a próxima conferência.
    pub(super) fn sent(&mut self, bundle: &Bundle, keys: &Map<String, Value>) {
        let Some((_, heavy)) = &self.heavy else { return };
        let old = |item: &str, key: &str| match heavy.sides.get(&format!("{item}/{key}")) {
            Some(Side::Present(hash)) => bundle.items.get(item).and_then(|data| data["hashes"][key].as_str()) != Some(hash.as_str()),
            _ => false,
        };
        if keys.iter().any(|(item, keys)| keys.as_array().into_iter().flatten().filter_map(Value::as_str).any(|key| old(item, key))) {
            self.measure_again();
        }
    }
}

fn absorb(all: &mut Snapshot, part: Snapshot) {
    all.sides.extend(part.sides);
    all.plain.extend(part.plain);
    all.known.extend(part.known);
    all.fields.extend(part.fields);
    all.carries.extend(part.carries);
    all.unread.extend(part.unread);
    all.names.extend(part.names);
    all.about.extend(part.about);
    all.local.extend(part.local);
}

/// O que esta máquina tem agora. Lê disco: fora da thread assíncrona.
pub(super) fn read(st: &Arc<AppState>) -> Snapshot {
    read_counted(st).0
}

/// O retrato sem esperar a hora de conferir `FROM_MAIN`.
pub(super) fn fresh(st: &Arc<AppState>) -> Snapshot {
    st.main_machine.remeasure();
    read(st)
}

/// O retrato e quantas vezes um arquivo dele já mudou desde a subida.
pub(super) fn read_counted(st: &Arc<AppState>) -> (Snapshot, u64) {
    let ctx = full_context(st);
    let mut cache = super::lock(&st.main_machine.cache);
    let snapshot = cache.everything(&ctx, SystemTime::now());
    (snapshot, cache.changes)
}

pub(super) fn running_version() -> String {
    crate::update::running_package().map_or(env!("CARGO_PKG_VERSION"), |package| package.version.as_str()).to_owned()
}

/// Só entre versões de pacote: a do checkout não diz se é mais nova ou mais velha.
pub(super) fn older(one: &str, other: &str) -> bool {
    matches!((parse(one), parse(other)), (Some(one), Some(other)) if one < other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_sync::paths::Roots;

    fn context(home: &Path) -> Context {
        let at = |path: &str| home.join(path).display().to_string();
        Context::new(Roots { home: home.display().to_string(), claude: at(".claude"), codex: at(".codex"), hangar: at("checkout") })
    }

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn write(path: &Path, text: &str, modified: SystemTime) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::File::options().write(true).open(path).unwrap().set_modified(modified).unwrap();
    }

    #[test]
    fn only_the_item_whose_file_changed_is_read_again() {
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let rule = home.path().join(".claude/rules/deep/a.md");
        write(&rule, "1", at(1_000));
        write(&ctx.engines, r#"{"x": {"model": "a"}}"#, at(1_000));
        let mut cache = Cache::default();
        let items = ["engines", "claude_instructions"];
        let first = cache.read(&ctx, items, at(2_000));
        assert_eq!(first.sides.len(), 2, "{:?}", first.sides.keys());
        // Com a mesma data e o mesmo tamanho, o valor de antes só pode ter vindo da leitura guardada.
        write(&ctx.engines, r#"{"x": {"model": "b"}}"#, at(1_000));
        write(&rule, "2", at(1_500));
        let changes = cache.changes;
        let second = cache.read(&ctx, items, at(2_000));
        assert_eq!(second.sides["engines/x"], first.sides["engines/x"]);
        assert_ne!(second.sides["claude_instructions/rules/deep"], first.sides["claude_instructions/rules/deep"]);
        assert_eq!(cache.changes, changes + 1);
        cache.read(&ctx, items, at(2_000));
        assert_eq!(cache.changes, changes + 1);
        write(&home.path().join(".claude/docs/guia.md"), "1", at(1_500));
        assert!(cache.read(&ctx, items, at(2_000)).sides.contains_key("claude_instructions/docs/guia.md"));
    }

    #[test]
    fn a_reading_of_a_file_just_written_or_unreadable_is_not_kept() {
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let mut cache = Cache::default();
        write(&ctx.engines, "{}", at(1_999));
        cache.read(&ctx, ["engines"], at(2_000));
        assert!(cache.parts["engines"].1.is_none(), "outra gravação no mesmo instante passaria despercebida");
        write(&ctx.engines, "{quebrado", at(1_000));
        assert!(cache.read(&ctx, ["engines"], at(2_000)).unread.contains_key("engines"));
        assert!(cache.parts["engines"].1.is_none());
        write(&ctx.engines, "{}", at(1_000));
        cache.read(&ctx, ["engines"], at(2_000));
        assert!(cache.parts["engines"].1.is_some());
    }

    /// Uma marca no que está guardado: some se o item for lido de novo.
    fn marked(cache: &mut Cache, key: &str) {
        let part = cache.parts.get_mut(key).unwrap().1.as_mut().unwrap();
        part.sides.insert(format!("marca/{key}"), hangar_main_machine::Side::Retained);
    }

    #[test]
    fn only_the_skill_whose_file_changed_is_read_again_and_only_every_few_minutes() {
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let script = home.path().join(".claude/skills/x/scripts/y");
        write(&script, "1", at(1_000));
        write(&home.path().join(".claude/skills/z/SKILL.md"), "1", at(1_000));
        let mut cache = Cache::default();
        let start = at(2_000);
        let first = cache.everything(&ctx, start);
        for key in ["claude_skills/skills/x", "claude_skills/skills/z"] {
            marked(&mut cache, key);
        }
        let changes = cache.changes;
        write(&script, "2", at(1_500));
        let soon = cache.everything(&ctx, start + HEAVY_EVERY / 2);
        assert_eq!(soon.sides["claude_skills/skills/x"], first.sides["claude_skills/skills/x"], "ainda não era hora");
        let later = cache.everything(&ctx, start + HEAVY_EVERY);
        assert_ne!(later.sides["claude_skills/skills/x"], first.sides["claude_skills/skills/x"]);
        assert!(!later.sides.contains_key("marca/claude_skills/skills/x"));
        assert!(later.sides.contains_key("marca/claude_skills/skills/z"), "a que não mudou não é relida");
        assert_eq!(cache.changes, changes, "o que espera o toque não desfaz recusa");
        std::fs::remove_dir_all(home.path().join(".claude/skills/z")).unwrap();
        cache.measure_again();
        assert!(!cache.everything(&ctx, start + HEAVY_EVERY).sides.contains_key("claude_skills/skills/z"));
    }

    #[test]
    fn the_rest_of_the_claude_file_reads_nothing_again_but_a_server_or_its_script_does() {
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let script = home.path().join("tools/server.sh");
        write(&script, "echo 1", at(1_000));
        let saved = |projects: u32, argument: &str| {
            serde_json::json!({"projects": projects, "mcpServers": {"meu": {"command": "sh", "args": [script, argument]}}}).to_string()
        };
        write(&ctx.claude_json, &saved(1, "a"), at(1_000));
        let mut cache = Cache::default();
        let mut read = || cache.read(&ctx, ["claude_mcp"], at(2_000));
        let first = read();
        assert!(first.sides.keys().any(|entry| entry.starts_with("claude_mcp/ref:")), "{:?}", first.sides.keys());
        // A segunda leitura já conhece o script e passa a vigiá-lo.
        read();
        marked(&mut cache, "claude_mcp");
        write(&ctx.claude_json, &saved(2, "a"), at(1_100));
        assert!(cache.read(&ctx, ["claude_mcp"], at(2_000)).sides.contains_key("marca/claude_mcp"));
        write(&script, "echo 2", at(1_200));
        let edited = cache.read(&ctx, ["claude_mcp"], at(2_000));
        assert!(!edited.sides.contains_key("marca/claude_mcp"));
        assert_ne!(edited.sides, first.sides);
        write(&ctx.claude_json, &saved(2, "b"), at(1_300));
        assert_ne!(cache.read(&ctx, ["claude_mcp"], at(2_000)).sides["claude_mcp/meu"], first.sides["claude_mcp/meu"]);
    }

    #[test]
    fn only_package_versions_are_compared() {
        assert!(older("0.5.1.100", "0.5.1.101"));
        assert!(!older("0.5.1.101", "0.5.1.101") && !older("0.5.2", "0.5.1.101") && !older("0.5.1.100", "0.5.2"));
    }
}
