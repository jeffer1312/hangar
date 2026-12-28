//! Ordem das pastas da nova conversa: as mais usadas primeiro, pelas conversas que o índice da busca já conhece.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hangar_workspace::{real, worktrees};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::Index;

/// Uma conversa parada há este tempo vale metade de uma de agora: o projeto largado desce sozinho.
const HALF_LIFE_SECS: f64 = 14.0 * 86_400.0;

/// O quanto a lista espera pela ordem por uso antes de sair na ordem que já tem.
const DEADLINE: Duration = Duration::from_secs(2);
/// Uma ordenação por vez: a presa num disco de rede parado não junta outra thread a cada lista aberta.
static RANKING: Semaphore = Semaphore::const_new(1);

/// Dá `usage` a cada pasta da varredura e põe as mais usadas primeiro. Empate, inclusive o de quem não tem conversa,
/// mantém a ordem que veio (a data da pasta). O histórico cita pastas de qualquer disco: passou do prazo, a lista volta
/// como veio.
pub async fn sort_by_usage(index: &Index, entries: Vec<Value>) -> Vec<Value> {
    let index = index.clone();
    within(&RANKING, DEADLINE, entries, move |entries| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        rank(entries, &index.cwd_activity(), &worktrees::removed(), now);
    }).await
}

async fn within(turn: &'static Semaphore, deadline: Duration, entries: Vec<Value>, sort: impl FnOnce(&mut [Value]) + Send + 'static) -> Vec<Value> {
    let mut sorted = entries.clone();
    let work = async {
        let permit = turn.acquire().await.ok()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            sort(&mut sorted);
            sorted
        }).await.ok()
    };
    match tokio::time::timeout(deadline, work).await {
        Ok(Some(sorted)) => sorted,
        _ => {
            tracing::warn!("pastas: a ordem por uso não ficou pronta, lista na ordem da data");
            entries
        }
    }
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

    #[test]
    fn a_missing_subfolder_and_a_leftover_folder_still_count_for_the_repository() {
        // `packages` sumiu da worktree viva; `left` foi removida pelo Hangar e a pasta ficou, dentro de outro repositório.
        let (_dir, root) = folders(&["other", "live/.git/worktrees/x", "main", "away/.git", "away/live-x", "away/left"]);
        std::fs::write(root.join("away/live-x/.git"), format!("gitdir: {}\n", root.join("live/.git/worktrees/x").display())).unwrap();
        let removed = HashMap::from([(root.join("away/left").to_string_lossy().into_owned(), root.join("main").to_string_lossy().into_owned())]);
        let activity = [(root.join("away/live-x/packages/foo"), 0.0), (root.join("away/left"), 1.0)];
        assert_eq!(order(&root, &["other", "main", "live"], &activity, &removed), ["live", "main", "other"]);
    }

    #[tokio::test]
    async fn a_stalled_disk_returns_the_list_as_it_came_and_does_not_pile_up() {
        static TURN: Semaphore = Semaphore::const_new(1);
        let entries = vec![json!({"name": "a"}), json!({"name": "b"})];
        let (release, stalled) = std::sync::mpsc::channel::<()>();
        // O prazo é o caminho testado: a primeira fica presa até o teste soltar, e a segunda nem começa.
        let first = within(&TURN, Duration::from_millis(50), entries.clone(), move |list| { let _ = stalled.recv(); list.reverse(); }).await;
        assert_eq!(first, entries);
        let second = within(&TURN, Duration::from_millis(50), entries.clone(), |_| panic!("começou com outra presa")).await;
        assert_eq!(second, entries);
        drop(release);
        let third = within(&TURN, Duration::from_secs(30), entries.clone(), |list| list.reverse()).await;
        assert_eq!(third, [entries[1].clone(), entries[0].clone()]);
    }
}
