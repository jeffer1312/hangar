//! O retrato desta máquina, barato: só relê o item cujo arquivo mudou.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::Permissions,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use hangar_core::path_markers::HEAVY_DIRS;
use hangar_local_server::versions::parse;
use hangar_main_machine::{Entry, is_automatic, load_state};

use crate::{
    config_sync::{
        bundle::ITEMS,
        entries::{self, Snapshot},
        http::full_context,
        source::Context,
    },
    routes::AppState,
};

/// Arquivo gravado há menos que isto pode mudar de novo com a mesma data e o mesmo tamanho: a leitura dele não se guarda.
const SETTLED: Duration = Duration::from_secs(2);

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

#[derive(PartialEq)]
struct Signature {
    files: Vec<Seen>,
    /// As preferências devolvidas ao padrão moram no estado, que muda por outros motivos.
    resets: BTreeSet<Entry>,
}

impl Signature {
    /// `None` quando nem o que decide a leitura se lê.
    fn of(ctx: &Context, item: &str) -> Option<Self> {
        let home = Path::new(&ctx.roots.home);
        let hangar = home.join(".hangar");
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
                let claude = Path::new(&ctx.roots.claude);
                let mut paths = vec![hangar.join("config-sync/link-copies.json")];
                paths.extend(children(claude).into_iter().filter(|path| path.extension().is_some_and(|extension| extension == "md")));
                tree(&claude.join("rules"), &mut paths, &mut HashSet::new());
                paths
            }
            _ => ctx.value_files(item),
        };
        Some(Self { files: paths.into_iter().map(Seen::at).collect(), resets })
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

#[derive(Default)]
pub(super) struct Cache {
    parts: BTreeMap<&'static str, Part>,
    /// Sobe quando qualquer arquivo de um item muda, também no que o retrato não mostra (o transcritor daqui).
    changes: u64,
}

impl Cache {
    fn item(&mut self, ctx: &Context, item: &'static str, now: SystemTime) -> Snapshot {
        // Antes de ler: o que mudar durante a leitura aparece na próxima.
        let signature = Signature::of(ctx, item);
        match self.parts.get(item) {
            Some((seen, part)) if *seen == signature => {
                if let Some(part) = part {
                    return part.clone();
                }
            }
            _ => self.changes += 1,
        }
        let part = entries::snapshot(ctx, &[item]);
        let keep = part.unread.is_empty() && signature.as_ref().is_some_and(|signature| signature.settled(now));
        self.parts.insert(item, (signature, keep.then(|| part.clone())));
        part
    }

    fn read(&mut self, ctx: &Context, items: impl IntoIterator<Item = &'static str>, now: SystemTime) -> Snapshot {
        let mut all = Snapshot { exec_unknown: ctx.exec_unknown, ..Default::default() };
        for item in items {
            let part = self.item(ctx, item, now);
            all.sides.extend(part.sides);
            all.plain.extend(part.plain);
            all.known.extend(part.known);
            all.fields.extend(part.fields);
            all.unread.extend(part.unread);
        }
        all
    }
}

/// O que esta máquina tem agora nos itens que vão sozinhos. Lê disco: fora da thread assíncrona.
pub(super) fn read(st: &Arc<AppState>) -> Snapshot {
    read_counted(st).0
}

/// O retrato e quantas vezes um arquivo dele já mudou desde a subida.
pub(super) fn read_counted(st: &Arc<AppState>) -> (Snapshot, u64) {
    let ctx = full_context(st);
    let items = ITEMS.into_iter().filter(|item| is_automatic(item));
    let mut cache = super::lock(&st.main_machine.cache);
    let snapshot = cache.read(&ctx, items, SystemTime::now());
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

    #[test]
    fn only_package_versions_are_compared() {
        assert!(older("0.5.1.100", "0.5.1.101"));
        assert!(!older("0.5.1.101", "0.5.1.101") && !older("0.5.2", "0.5.1.101") && !older("0.5.1.100", "0.5.2"));
    }
}
