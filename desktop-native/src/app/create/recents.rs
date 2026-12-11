//! As pastas recentes da tela sem sessão e as cópias (worktrees) de cada repositório no menu de pasta, como no app do
//! celular (`folderGroups.ts`).
use crate::api::dto::SessionInfo;
use super::super::folder_picker::Root;
use super::super::worktrees::{inside, WorktreeRepo, WorktreeStatus};

/// A raiz autorizada mais específica que contém `path`.
pub(in crate::app) fn root_containing<'a>(roots: &'a [Root], path: &str) -> Option<&'a Root> {
    roots.iter()
        .filter(|r| inside(path, &r.path))
        .max_by_key(|r| r.path.trim_end_matches(['/', '\\']).len())
}

/// A pasta pessoal é o "sem projeto": o servidor às vezes manda o caminho inteiro em vez de `~`.
pub(in crate::app) fn is_home_dir(cwd: &str) -> bool {
    let p = cwd.trim().trim_end_matches(['/', '\\']);
    if p == "~" || p == "/root" { return true; }
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        ["home" | "Users", _] => p.starts_with('/'),
        [drive, users, _] => drive.len() == 2 && drive.ends_with(':') && users.eq_ignore_ascii_case("users"),
        _ => false,
    }
}

/// Mesma pasta com outra grafia (barra final, `\`): uma contém a outra.
pub(in crate::app) fn same_path(a: &str, b: &str) -> bool { inside(a, b) && inside(b, a) }

/// Pasta recente de uma sessão, marcando se a própria pasta é uma worktree (viva ou apagada).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct RecentCwd {
    pub path: String,
    pub worktree: bool,
}

/// As pastas das sessões, da mais recente para a mais antiga, sem repetir e sem a pasta pessoal.
pub(in crate::app) fn recent_cwds(sessions: &[SessionInfo]) -> Vec<RecentCwd> {
    let mut ordered: Vec<&SessionInfo> = sessions.iter().collect();
    ordered.sort_by(|a, b| b.last_activity.unwrap_or(0.).total_cmp(&a.last_activity.unwrap_or(0.)));
    let mut out: Vec<RecentCwd> = Vec::new();
    for session in ordered {
        let Some(cwd) = session.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) else { continue };
        if is_home_dir(cwd) { continue; }
        // Só marca quando o próprio `cwd` está na worktree (e não no repo principal de onde o agente saiu para ela).
        let worktree = (session.worktree == Some(true) || session.worktree_gone)
            && session.worktree_path.as_deref().map(str::trim).filter(|w| !w.is_empty()).is_none_or(|w| inside(cwd, w));
        if let Some(existing) = out.iter_mut().find(|p| same_path(&p.path, cwd)) {
            existing.worktree |= worktree;
            continue;
        }
        out.push(RecentCwd { path: cwd.to_owned(), worktree });
    }
    out
}

/// Worktree conhecida conta como o repositório dela: a worktree some depois do merge, o projeto fica.
/// Worktree sem repositório conhecido (apagada ou fora de `/api/worktrees`) e pasta fora das raízes
/// ficam de fora, para o clique nunca abrir uma pasta inválida ou errada.
pub(in crate::app) fn recent_projects(
    cwds: &[RecentCwd],
    repos: &[WorktreeRepo],
    roots: Option<&[Root]>,
    exclude: Option<&str>,
    limit: usize,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in cwds {
        let mapped = repos
            .iter()
            .flat_map(|r| r.worktrees.iter().map(move |w| (r.repo.as_str(), w.path.as_str())))
            .filter(|(_, wp)| inside(&item.path, wp))
            .max_by_key(|(_, wp)| wp.trim_end_matches(['/', '\\']).len())
            .map(|(repo, _)| repo);
        let Some(project) = mapped.or_else(|| (!item.worktree).then_some(item.path.as_str())) else { continue };
        if let Some(roots) = roots && !roots.iter().any(|root| inside(project, &root.path)) { continue; }
        if exclude.is_some_and(|e| same_path(project, e)) || out.iter().any(|p| same_path(p, project)) { continue; }
        out.push(project.to_owned());
        if out.len() >= limit { break; }
    }
    out
}

/// As cópias de `repo`: as que ainda importam (com sessão ou não mescladas, as com sessão primeiro) e as já mescladas,
/// que ficam atrás de um clique.
pub(in crate::app) fn copies_of<'a>(repos: &'a [WorktreeRepo], repo: &str) -> (Vec<&'a WorktreeStatus>, Vec<&'a WorktreeStatus>) {
    let Some(found) = repos.iter().find(|r| same_path(&r.repo, repo)) else { return (Vec::new(), Vec::new()) };
    let (mut visible, merged): (Vec<_>, Vec<_>) = found.worktrees.iter()
        .filter(|w| w.exists && !same_path(&w.path, &found.repo))
        .partition(|w| !w.sessions.is_empty() || !w.merged);
    visible.sort_by_key(|w| w.sessions.is_empty());
    (visible, merged)
}

/// Pasta listada que é worktree de um repositório também listado: entra dentro dele, não solta na lista.
pub(in crate::app) fn nested_in_listed(repos: &[WorktreeRepo], listed: &[&str], path: &str) -> bool {
    repos.iter().any(|r| !same_path(&r.repo, path) && listed.iter().any(|l| same_path(l, &r.repo))
        && r.worktrees.iter().any(|w| same_path(&w.path, path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(cwd: &str, at: Option<f64>) -> SessionInfo {
        SessionInfo { cwd: Some(cwd.to_owned()), last_activity: at, ..Default::default() }
    }

    fn worktree(path: &str, repo: &str, merged: bool, sessions: &[&str]) -> WorktreeStatus {
        serde_json::from_value(serde_json::json!({
            "path": path, "repo": repo, "exists": true, "merged": merged, "ahead": 0, "dirty": 0, "closed": 0,
            "sessions": sessions,
        })).unwrap()
    }

    fn repo(path: &str, worktrees: Vec<WorktreeStatus>) -> WorktreeRepo { WorktreeRepo { server: String::new(), repo: path.to_owned(), worktrees } }

    fn recent(path: &str, worktree: bool) -> RecentCwd { RecentCwd { path: path.to_owned(), worktree } }

    #[test]
    fn recent_cwds_orders_by_activity_and_skips_home_and_repeats() {
        let list = [session("/p/a", Some(1.)), session("/p/b", Some(5.)), session("~", Some(9.)), session("/p/b/", Some(3.)),
            session("/p/c", None), session("/home/ana", Some(8.)), session("C:\\Users\\ana", Some(7.))];
        assert_eq!(recent_cwds(&list), [recent("/p/b", false), recent("/p/a", false), recent("/p/c", false)]);
    }

    #[test]
    fn recent_cwds_marks_only_sessions_whose_cwd_is_a_worktree_or_gone_worktree() {
        let born_in_wt = SessionInfo {
            cwd: Some("/w/hangar-x".into()), last_activity: Some(5.),
            worktree: Some(true), worktree_path: Some("/w/hangar-x".into()), ..Default::default()
        };
        let gone_wt = SessionInfo {
            cwd: Some("/w/hangar-old".into()), last_activity: Some(4.),
            worktree_gone: true, worktree_path: Some("/w/hangar-old".into()), ..Default::default()
        };
        // Nasceu no repo principal e o agente foi para uma worktree (viva ou apagada): o cwd continua sendo o principal.
        let moved_out = SessionInfo {
            cwd: Some("/p/hangar".into()), last_activity: Some(3.),
            worktree: Some(true), worktree_gone: true, worktree_path: Some("/w/hangar-tmp".into()), ..Default::default()
        };
        assert_eq!(
            recent_cwds(&[born_in_wt, gone_wt, moved_out]),
            [recent("/w/hangar-x", true), recent("/w/hangar-old", true), recent("/p/hangar", false)]
        );
    }

    #[test]
    fn home_dir_is_only_the_personal_folder() {
        assert!(is_home_dir("/home/ana/") && is_home_dir("/Users/ana") && is_home_dir("C:\\Users\\ana") && is_home_dir("/root"));
        assert!(!is_home_dir("/home/ana/proj") && !is_home_dir("/home") && !is_home_dir("/srv/home/x"));
    }

    #[test]
    fn recent_projects_fold_worktrees_and_skip_the_picked_folder() {
        let repos = [repo("/p/hangar", vec![worktree("/w/hangar-menu", "/p/hangar", false, &[])])];
        let cwds = [
            recent("/w/hangar-menu", true), recent("/p/hangar", false),
            recent("/p/forge", false), recent("/p/web", false), recent("/p/api", false),
        ];
        assert_eq!(recent_projects(&cwds, &repos, None, Some("/p/forge"), 3), ["/p/hangar", "/p/web", "/p/api"]);
    }

    #[test]
    fn recent_projects_skip_unmapped_worktrees_and_paths_outside_roots_and_fold_subfolders() {
        let repos = [repo("/p/hangar", vec![worktree("/home/u/.codex/worktrees/ab/hangar", "/p/hangar", false, &[])])];
        let roots = [Root { name: "p".into(), path: "/p".into() }, Root { name: "outro".into(), path: "/outro".into() }];
        let cwds = [
            // Worktree fora das raízes (ex.: Codex), mas conhecida em `repos`: dobra para o repo principal dentro da raiz.
            recent("/home/u/.codex/worktrees/ab/hangar/frontend", true),
            // Worktree já apagada/removida do git (ausente em `repos`): não vaza para os chips.
            recent("/p/hangar-apagada", true),
            // Pasta fora de todas as raízes autorizadas: não entra.
            recent("/tmp/avulsa", false),
            // Projeto normal em outra raiz autorizada: entra.
            recent("/outro/app", false),
        ];
        assert_eq!(recent_projects(&cwds, &repos, Some(&roots), None, 4), ["/p/hangar", "/outro/app"]);
        // Enquanto `/api/worktrees` ainda não chegou, worktree conhecida pela sessão não aparece crua.
        assert_eq!(recent_projects(&cwds, &[], Some(&roots), None, 4), ["/outro/app"]);
    }

    #[test]
    fn root_containing_picks_deepest_matching_root() {
        let roots = [
            Root { name: "promedico".into(), path: "/home/u/promedico".into() },
            Root { name: "projetos".into(), path: "/home/u/Projetos".into() },
            Root { name: "sub".into(), path: "/home/u/Projetos/hangar".into() },
            Root { name: "win".into(), path: "C:\\Projetos".into() },
        ];
        assert_eq!(root_containing(&roots, "/home/u/Projetos/preunioes").map(|r| r.path.as_str()), Some("/home/u/Projetos"));
        assert_eq!(root_containing(&roots, "/home/u/Projetos/hangar/crates").map(|r| r.path.as_str()), Some("/home/u/Projetos/hangar"));
        assert_eq!(root_containing(&roots, "c:/projetos/hangar").map(|r| r.path.as_str()), Some("C:\\Projetos"));
        assert!(root_containing(&roots, "/home/u/.codex/worktrees/ab/hangar").is_none());
        assert!(!inside("/home/u/Projetos", "") && !inside("", "/home/u/Projetos"));
        assert!(same_path("C:\\Projetos\\Hangar\\", "c:/projetos/hangar"));
    }

    #[test]
    fn copies_split_merged_without_session_and_put_busy_first() {
        let repos = [repo("/p/hangar", vec![
            worktree("/p/hangar", "/p/hangar", false, &[]),
            worktree("/w/old", "/p/hangar", true, &[]),
            worktree("/w/idle", "/p/hangar", false, &[]),
            worktree("/w/busy", "/p/hangar", true, &["s1"]),
        ])];
        let (visible, merged) = copies_of(&repos, "/p/hangar/");
        assert_eq!(visible.iter().map(|w| w.path.as_str()).collect::<Vec<_>>(), ["/w/busy", "/w/idle"]);
        assert_eq!(merged.iter().map(|w| w.path.as_str()).collect::<Vec<_>>(), ["/w/old"]);
        assert!(copies_of(&repos, "/p/other").0.is_empty());
    }

    #[test]
    fn worktree_listed_next_to_its_repo_is_nested() {
        let repos = [repo("/p/hangar", vec![worktree("/p/hangar-menu", "/p/hangar", false, &[])])];
        assert!(nested_in_listed(&repos, &["/p/hangar", "/p/hangar-menu"], "/p/hangar-menu"));
        assert!(!nested_in_listed(&repos, &["/p/hangar-menu"], "/p/hangar-menu"));
        assert!(!nested_in_listed(&repos, &["/p/hangar", "/p/hangar-menu"], "/p/hangar"));
    }
}
