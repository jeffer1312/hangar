//! Ordem das pastas da nova conversa: as mais usadas primeiro, pelas conversas que o índice da busca já conhece.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hangar_workspace::{real, worktrees};
use serde_json::{Value, json};

use crate::Index;

/// Uma conversa parada há este tempo vale metade de uma de agora: o projeto largado desce sozinho.
const HALF_LIFE_SECS: f64 = 14.0 * 86_400.0;

/// Dá `usage` a cada pasta da varredura e põe as mais usadas primeiro. Empate, inclusive o de quem não tem conversa,
/// mantém a ordem que veio (a data da pasta). Lê o disco: fora do executor.
pub fn sort_by_usage(index: &Index, entries: &mut [Value]) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    rank(entries, &index.cwd_activity(), &worktrees::removed(), now);
}

fn rank(entries: &mut [Value], activity: &[(String, f64)], removed: &HashMap<String, String>, now: f64) {
    let mut weights: HashMap<&str, f64> = HashMap::new();
    for (cwd, at) in activity {
        *weights.entry(cwd).or_default() += 0.5_f64.powf((now - at).max(0.0) / HALF_LIFE_SECS);
    }
    let used: Vec<([PathBuf; 2], f64)> = weights.into_iter().map(|(cwd, weight)| (places(cwd, removed), weight)).collect();
    for entry in entries.iter_mut() {
        let Some(folder) = entry["path"].as_str().map(|path| real(Path::new(path))) else { continue };
        let usage: f64 = used.iter().filter(|(places, _)| places.iter().any(|place| place.starts_with(&folder)))
            .map(|(_, weight)| weight).sum();
        entry["usage"] = json!(usage);
    }
    let usage = |entry: &Value| entry["usage"].as_f64().unwrap_or(0.0);
    entries.sort_by(|a, b| usage(b).total_cmp(&usage(a)));
}

/// Onde a conversa conta: na pasta dela e no repositório principal, quando ela rodou numa worktree (viva ou apagada).
fn places(cwd: &str, removed: &HashMap<String, String>) -> [PathBuf; 2] {
    [real(Path::new(cwd)), real(Path::new(&worktrees::main_of(cwd, removed)))]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_800_000_000.0;
    const DAY: f64 = 86_400.0;

    fn order(root: &Path, listed: &[&str], activity: &[(PathBuf, f64)], removed: &HashMap<String, String>) -> Vec<String> {
        let mut entries: Vec<Value> = listed.iter().map(|name| json!({"name": name, "path": root.join(name)})).collect();
        let activity: Vec<(String, f64)> = activity.iter().map(|(path, days)| (path.to_string_lossy().into_owned(), NOW - days * DAY)).collect();
        rank(&mut entries, &activity, removed, NOW);
        entries.iter().map(|entry| entry["name"].as_str().unwrap().to_owned()).collect()
    }

    fn folders(names: &[&str]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        for name in names { std::fs::create_dir_all(root.join(name)).unwrap(); }
        (dir, root)
    }

    #[test]
    fn most_used_come_first_and_unused_keep_the_order_they_had() {
        let (_dir, root) = folders(&["new", "old", "api/sub", "api-docs", "web"]);
        let activity = [(root.join("web"), 1.0), (root.join("api"), 1.0), (root.join("api/sub"), 2.0)];
        assert_eq!(order(&root, &["new", "old", "api-docs", "web", "api"], &activity, &HashMap::new()),
            ["api", "web", "new", "old", "api-docs"]);
    }

    #[test]
    fn a_project_left_behind_gives_way_to_the_current_one() {
        let (_dir, root) = folders(&["left", "current"]);
        let mut activity = vec![(root.join("left"), 90.0); 10];
        activity.push((root.join("current"), 0.0));
        assert_eq!(order(&root, &["left", "current"], &activity, &HashMap::new()), ["current", "left"]);
    }

    #[test]
    fn work_in_a_worktree_counts_for_its_repository_even_after_it_is_gone() {
        let (_dir, root) = folders(&["other", "live/.git/worktrees/x", "gone", "away/live-x"]);
        std::fs::write(root.join("away/live-x/.git"), format!("gitdir: {}\n", root.join("live/.git/worktrees/x").display())).unwrap();
        let removed = HashMap::from([(root.join("away/gone-y").to_string_lossy().into_owned(), root.join("gone").to_string_lossy().into_owned())]);
        let activity = [(root.join("away/live-x"), 0.0), (root.join("away/gone-y/src"), 1.0)];
        assert_eq!(order(&root, &["other", "gone", "live"], &activity, &removed), ["live", "gone", "other"]);
    }
}
