use crate::{accounts::environment::AccountEnvironment, routes::AppState, worktree_routes::{Activity, Context}};
use hangar_workspace::{project_folders::{self, ProjectFolder, ProjectFolders}, worktrees::Session};
use std::{collections::HashSet, path::{Path, PathBuf}, sync::Arc};

pub(crate) fn expanded(raw: &str, env: &AccountEnvironment) -> PathBuf {
    let Some(rest) = raw.strip_prefix('~') else { return raw.into() };
    let end = rest.find(|c| c == '/' || cfg!(windows) && c == '\\').unwrap_or(rest.len());
    let user = &rest[..end];
    let own = user.is_empty() || cfg!(windows) && env.base.get("USERNAME").is_some_and(|name| name == user);
    let home = if own { Some(env.home.clone()) } else {
        #[cfg(unix)]
        { user_home(user) }
        #[cfg(windows)]
        { env.base.get("USERNAME").filter(|name| env.home.file_name().is_some_and(|part| part == name.as_str()))
            .and_then(|_| env.home.parent()).map(|parent| parent.join(user)) }
    };
    home.map_or_else(|| raw.into(), |home| home.join(rest[end..].trim_start_matches(['/', '\\'])))
}

#[cfg(unix)]
use hangar_core::account_env::named_user_home as user_home;

pub(crate) fn roots(st: &AppState) -> Result<Vec<String>, &'static str> {
    let config = crate::config_sync::runtime::RuntimeConfig::from_state(st).map_err(|_| "configuracao")?;
    let value = config.get("scan_roots");
    effective_roots(&config, value.as_str().unwrap_or(""), &st.accounts.env)
}

/// O texto "a,b" que vale para `saved`: vazio cai no `CP_SCAN_ROOTS` e depois no padrão.
fn raw_roots(config: &crate::config_sync::runtime::RuntimeConfig, saved: &str, env: &AccountEnvironment) -> Result<String, &'static str> {
    Ok(Some(saved).filter(|raw| !raw.trim().is_empty()).map(str::to_owned)
        .or(config.settings.value("CP_SCAN_ROOTS").map_err(|_| "configuracao")?)
        .unwrap_or_else(|| project_folders::default_roots(&env.home)))
}

fn entries(raw: &str) -> impl Iterator<Item = &str> { raw.split(',').map(str::trim).filter(|entry| !entry.is_empty()) }

/// As pastas que o servidor lista para `saved`: só pasta que existe, no caminho real e sem repetir.
fn effective_roots(config: &crate::config_sync::runtime::RuntimeConfig, saved: &str, env: &AccountEnvironment) -> Result<Vec<String>, &'static str> {
    let mut roots = Vec::new();
    for entry in entries(&raw_roots(config, saved, env)?) {
        let path = hangar_workspace::real(&expanded(entry, env));
        let text = path.to_string_lossy().into_owned();
        if path.is_dir() && !roots.contains(&text) { roots.push(text); }
    }
    Ok(roots)
}

/// Por que uma pasta não entrou no `scan_roots`.
pub(crate) enum RootRefusal { Comma, Missing, Listed, Config(&'static str) }

/// Acrescenta `typed` ao `scan_roots` no caminho real e devolve esse caminho, que é a aba nova. A conferência e a
/// gravação vão sob a trava da configuração. Com nada gravado, a pasta entra junto das que o servidor já listava, senão
/// tomaria o lugar delas.
pub(crate) fn add_root(st: &AppState, typed: &str) -> Result<String, RootRefusal> {
    let typed = typed.trim();
    // O `scan_roots` é a string "a,b": a vírgula partiria a pasta em duas.
    if typed.contains(',') { return Err(RootRefusal::Comma); }
    let env = &st.accounts.env;
    let path = hangar_workspace::real(&expanded(typed, env));
    if typed.is_empty() || !path.is_dir() { return Err(RootRefusal::Missing); }
    let path = path.to_string_lossy().into_owned();
    // Um atalho sem vírgula pode levar a uma pasta com vírgula.
    if path.contains(',') { return Err(RootRefusal::Comma); }
    let config = crate::config_sync::runtime::RuntimeConfig::from_state(st).map_err(|_| RootRefusal::Config("configuracao"))?;
    config.update_scan_roots(|saved| {
        let listed = effective_roots(&config, saved, env).map_err(RootRefusal::Config)?;
        if listed.contains(&path) { return Err(RootRefusal::Listed); }
        // Pelo texto, e não pelas que existem agora: a de um disco desligado continua na lista.
        let raw = raw_roots(&config, saved, env).map_err(RootRefusal::Config)?;
        let mut kept: Vec<&str> = entries(&raw).collect();
        kept.push(&path);
        Ok((kept.join(","), path.clone()))
    }).map_err(|_| RootRefusal::Config("gravacao"))?
}

/// Tira do `scan_roots` a pasta de `entry`, exista ela ou não; a que já não está na lista não é erro.
/// `shown`: o caminho que a pessoa viu; um atalho que mudou de destino desde então não leva outra pasta junto.
pub(crate) fn remove_root(st: &AppState, entry: &str, shown: Option<&str>) -> Result<(), &'static str> {
    let env = &st.accounts.env;
    let entry = entry.trim();
    let path = shown.map_or_else(|| hangar_workspace::real(&expanded(entry, env)), PathBuf::from);
    let config = crate::config_sync::runtime::RuntimeConfig::from_state(st).map_err(|_| "configuracao")?;
    let removed = config.update_scan_roots(|saved| {
        let raw = raw_roots(&config, saved, env).map_err(Some)?;
        let kept: Vec<&str> = entries(&raw).filter(|known| *known != entry && hangar_workspace::real(&expanded(known, env)) != path).collect();
        // Nada saiu, nada se grava: gravar aqui trocaria o padrão do servidor por uma lista fixa.
        if kept.len() == entries(&raw).count() { return Err(None); }
        // Vazio voltaria ao padrão do servidor; a vírgula guarda a lista sem pasta nenhuma.
        Ok((if kept.is_empty() { ",".to_owned() } else { kept.join(",") }, ()))
    }).map_err(|_| "gravacao")?;
    match removed { Ok(()) | Err(None) => Ok(()), Err(Some(reason)) => Err(reason) }
}

/// As pastas da lista, inclusive as que sumiram do disco, e as da home que parecem guardar projetos e ainda não estão nela.
pub(crate) fn project_folders(st: &AppState) -> Result<ProjectFolders, &'static str> {
    let env = &st.accounts.env;
    let home = hangar_workspace::real(&env.home);
    let config = crate::config_sync::runtime::RuntimeConfig::from_state(st).map_err(|_| "configuracao")?;
    let mut listed: Vec<ProjectFolder> = Vec::new();
    for entry in entries(&raw_roots(&config, config.get("scan_roots").as_str().unwrap_or(""), env)?) {
        let folder = ProjectFolder::new(Some(entry), project_folders::summary(hangar_workspace::real(&expanded(entry, env))), &home);
        if !listed.iter().any(|known| known.path == folder.path) { listed.push(folder); }
    }
    let install = hangar_core::install_root::root(&env.home).map(|root| hangar_workspace::real(&root));
    // No caminho real, como a lista: um atalho para pasta já listada não é sugestão.
    let skip = |path: &Path| {
        let path = hangar_workspace::real(path);
        let text = path.to_string_lossy();
        install.as_ref() == Some(&path) || text.contains(',') || listed.iter().any(|known| known.path == text)
    };
    let mut found: Vec<ProjectFolder> = Vec::new();
    for (folder, _) in project_folders::suggestions(&home, skip).into_iter().filter(|(_, likely)| *likely) {
        let folder = ProjectFolder::new(None, project_folders::Summary { path: hangar_workspace::real(&folder.path), ..folder }, &home);
        if !found.iter().any(|known| known.path == folder.path) { found.push(folder); }
    }
    found.truncate(project_folders::MAX_SUGGESTIONS);
    Ok(ProjectFolders { listed, found })
}

/// A janela de "pasta recente": a lista de worktrees e os fatos do balanceamento.
pub(crate) const RECENT_SECS: f64 = 30.0 * 86400.0;

pub(crate) fn project_bases(st: &AppState) -> Result<Vec<PathBuf>, &'static str> {
    let env = &st.accounts.env;
    let active = crate::list::links::resolve_lenient(&env.claude_base);
    let mut accounts = Vec::new();
    if !env.claude_fixed.trim().is_empty() {
        for item in env.claude_fixed.split(',').map(str::trim).filter(|item| !item.is_empty()) {
            let pair = item.split_once(':').filter(|(label, tail)| !(cfg!(windows) && label.len() == 1
                && label.as_bytes()[0].is_ascii_alphabetic() && tail.starts_with(['/', '\\'])));
            let path = pair.map_or(item, |(_, path)| path);
            accounts.push(crate::list::links::resolve_lenient(&expanded(path, env)));
        }
    } else {
        if let Ok(entries) = std::fs::read_dir(&env.home) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !entry.file_name().to_string_lossy().starts_with(".claude") || !path.is_dir()
                    || path.join(".hangar-account-pending").exists() { continue; }
                let marker = path.join(crate::accounts::storage::CLAUDE_MARKER);
                let accepted = if marker.is_file() { !path.is_symlink() && !marker.is_symlink() }
                    else { path.join(".credentials.json").is_file() && path.join("projects").is_dir() };
                if accepted { accounts.push(crate::list::links::resolve_lenient(&path)); }
            }
        }
        accounts.sort_by_cached_key(|path| std::cmp::Reverse(crate::accounts::catalog::projects_mtime(&path.join("projects"))));
        if !accounts.contains(&active) { accounts.insert(0, active); }
    }
    let mut seen = HashSet::new();
    let mut bases = Vec::new();
    for account in accounts {
        if account.join(".hangar-account-pending").exists() { continue; }
        let projects = account.join("projects");
        if seen.insert(crate::list::links::resolve_lenient(&projects)) { bases.push(projects); }
    }
    let snapshot = st.settings_snapshot().map_err(|_| "configuracao")?;
    let own = snapshot.value("CP_PROJECTS_DIR").map_err(|_| "configuracao")?
        .map(PathBuf::from).unwrap_or_else(|| env.claude_base.join("projects"));
    if seen.insert(crate::list::links::resolve_lenient(&own)) { bases.push(own); }
    Ok(bases)
}

pub(crate) async fn load(st: Arc<AppState>) -> Result<Context, &'static str> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "relogio")?.as_secs_f64();
    let rows = st.list.discover(Some(now)).await.map_err(|_| "sessoes")?;
    tokio::task::spawn_blocking(move || collect(&st, &rows, now)).await.map_err(|_| "leitura")?
}

fn collect(st: &AppState, rows: &[hangar_api::session::SessionRow], now: f64) -> Result<Context, &'static str> {
    let home = &st.list.env().dirs.as_ref().ok_or("sessoes")?.home;
    let (orq, failed) = crate::list::local_facts::orq_rows(home, now);
    if failed.is_some() {
        st.diag.report_with("rust.worktrees_failed", "", "worktree_orq_uncertain", "leitura de orquestrações incompleta", serde_json::json!({}));
        return Err("orquestracoes");
    }
    let sessions = rows.iter().chain(orq.iter()).map(|row| Session {
        name: row.name.clone(), cwd: row.cwd.clone(),
        git_cwd: row.git_cwd.clone().filter(|cwd| !cwd.is_empty()).or_else(|| row.cwd.clone()),
        worktree_path: row.worktree_path.clone(), jsonl: row.jsonl.clone(),
    }).collect::<Vec<_>>();
    let roots = roots(st)?;
    let bases = project_bases(st)?;
    let folders = crate::archive_list::worktree_activities(&st.archive_machine(), &bases, now);
    let cwds = sessions.iter().filter_map(|session| session.cwd.clone())
        .chain(folders.iter().filter(|(_, mtime)| *mtime >= now - RECENT_SECS).map(|(cwd, _)| cwd.clone()))
        .filter(|cwd| !cwd.is_empty() && roots.iter().any(|root| hangar_workspace::real(Path::new(cwd)).starts_with(root)))
        .collect();
    Ok(Context { roots, cwds, sessions, project_bases: bases.into_iter().map(|path| path.to_string_lossy().into_owned()).collect(),
        activities: Some(folders.into_iter().map(|(cwd, mtime)| Activity { cwd, mtime }).collect()) })
}

#[cfg(test)]
#[path = "worktree_context_tests.rs"]
mod tests;
