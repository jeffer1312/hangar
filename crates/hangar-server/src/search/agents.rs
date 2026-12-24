// crates/hangar-server/src/search/agents.rs
//! Conversas de Codex, Pi, omp, Kimi, Antigravity e OpenCode no índice. A descoberta é a do Arquivo (`archive_list`) e as
//! linhas passam pelo parser do histórico dele, então o trecho abre no ponto. A conversa entra na
//! pasta do Claude do cwd dela, como no Arquivo; sem cwd, fica fora (o Arquivo também não a lista).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::ingest::{Found, Stat};
use crate::accounts::environment::AccountEnvironment;
use crate::archive_list::Unread;
use crate::speech::history::transfer_history as transfer;

/// Os transcripts dos outros agentes e o que não pôde ser varrido agora (o índice mantém o que já
/// tem lá).
/// `known`: o cwd que o índice guardou do transcript que não mudou; ele não é reaberto.
pub(super) fn discover(env: &AccountEnvironment, known: crate::archive_list::KnownCwd) -> (BTreeMap<String, Found>, Vec<Unread>) {
    let (mut others, mut unread) = crate::archive_list::agent_conversations(env, known);
    let mut transfers = HashMap::new();
    match crate::archive_list::codex_conversations(env, known) {
        Ok((codex, bad)) => {
            unread.extend(bad);
            for c in codex {
                let Some(owner) = c.codex.as_ref() else { continue };
                // Parado desde a leitura: a passada não o relê, então a fronteira da transferência não serve.
                if known(&c.path).is_some() {
                    others.push(c);
                    continue;
                }
                match crate::list::local_transfers::thread_phase(&env.home, &owner.home.to_string_lossy(), &c.sid) {
                    Ok(None) => others.push(c),
                    // O transferido do Claude entra só depois da fronteira, com os ids do histórico composto;
                    // a parte Claude já está no índice pelo transcript dela.
                    Ok(Some(_)) => match transfer::archive_record(&env.home, &owner.home, &crate::locate::session_key(&c.path.to_string_lossy())) {
                        Ok(Some(record)) => {
                            transfers.insert(c.path.clone(), (record, owner.home.clone()));
                            others.push(c);
                        }
                        // Sem o registro não há fronteira: lido cru, entrariam as linhas importadas.
                        Ok(None) => unread.push(Unread::new("codex", Some(&c.path), "transferência sem registro legível")),
                        Err(e) => unread.push(Unread::new("codex", Some(&c.path), e)),
                    },
                    Err(e) => unread.push(Unread::new("codex", Some(&c.path), e)),
                }
            }
        }
        Err(e) => unread.push(Unread::new("codex", None, e)),
    }
    let kimi = crate::provider_accounts::kimi_account(env).unwrap_or_default();
    let mut out = BTreeMap::new();
    for c in others {
        let Some(project) = crate::archive_list::project_of(c.cwd.as_deref()) else { continue };
        let Some(md) = metadata(c.provider, &c.path, &mut unread) else { continue };
        if !md.is_file() { continue; }
        // Pi e omp: a conta sai do modelo lido nas linhas (`ingest`).
        let account = match (c.provider, &c.codex) {
            ("codex", Some(owner)) => format!("codex:{}", crate::accounts::catalog::resolved(&owner.home).to_string_lossy()),
            ("kimi", _) => kimi.clone(),
            ("antigravity", _) => antigravity_account(&c.path),
            _ => String::new(),
        };
        let transfer = transfers.remove(&c.path);
        out.entry(c.path.to_string_lossy().into_owned()).or_insert(Found {
            project, sid: c.sid, stat: Stat::of(&md), provider: c.provider, config_dir: None, account,
            codex_account: c.codex.map(|owner| owner.id), cwd: c.cwd, transfer,
        });
    }
    (out, unread)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || crate::list::links::resolve_lenient(a) == crate::list::links::resolve_lenient(b)
}

fn under_dir(path: &Path, root: &Path) -> bool {
    path.starts_with(root) || crate::list::links::resolve_lenient(path).starts_with(crate::list::links::resolve_lenient(root))
}

/// Resolve um único caminho modificado de Codex, Pi, omp, Kimi, Antigravity ou OpenCode sem varrer o disco inteiro.
/// `Ok(None)` = arquivo fora do padrão ou sem cwd; `Err` = erro de I/O (inclui `NotFound`).
pub(super) fn discover_one(env: &AccountEnvironment, path: &Path, known: crate::archive_list::KnownCwd) -> std::io::Result<Option<(String, Found)>> {
    use crate::session_open::{AgentProvider, archive};
    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
        return Ok(None);
    }
    let md = std::fs::metadata(path)?;
    if !md.is_file() {
        return Ok(None);
    }
    let w = archive::Where { home: &env.home, env: &env.base, server_projects: Path::new(""), config_dirs: &[], live: &[] };
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");

    // Pi e omp: `<root>/<slug>/<stem_com_uuid>.jsonl`
    if let Some(grandparent) = path.parent().and_then(Path::parent) {
        for (provider, kind) in [("pi", AgentProvider::Pi), ("omp", AgentProvider::Omp)] {
            let root = archive::agent_root(&w, kind);
            if same_dir(grandparent, &root) {
                let sid = stem.split_once('_').map_or(stem, |(_, s)| s).to_owned();
                if !archive::UUID.is_match(&sid) { return Ok(None); }
                let cwd = known(path).unwrap_or_else(|| archive::header(path, 5,
                    |o| (o["type"] == "session").then(|| o["cwd"].as_str().filter(|c| !c.is_empty()).map(str::to_owned)).flatten()));
                let Some(project) = crate::archive_list::project_of(cwd.as_deref()) else { return Ok(None) };
                return Ok(Some((path.to_string_lossy().into_owned(), Found {
                    project, sid, stat: Stat::of(&md), provider, config_dir: None,
                    account: String::new(), codex_account: None, cwd, transfer: None,
                })));
            }
        }
    }

    // OpenCode: `~/.hangar/opencode-transcripts/<ses_…>.jsonl`
    if hangar_opencode::client::valid_id("ses_", stem) && path.parent().is_some_and(|dir| same_dir(dir, &hangar_opencode::mirror::dir(&env.home))) {
        let cwd = known(path).unwrap_or_else(|| crate::archive_list::opencode_cwd(path));
        let Some(project) = crate::archive_list::project_of(cwd.as_deref()) else { return Ok(None) };
        return Ok(Some((path.to_string_lossy().into_owned(), Found {
            project, sid: stem.to_owned(), stat: Stat::of(&md), provider: "opencode", config_dir: None,
            account: String::new(), codex_account: None, cwd, transfer: None,
        })));
    }

    // Codex: `rollout-*.jsonl` sob `sessions/` ou `archived_sessions/` de uma conta Codex.
    if file_name.starts_with("rollout-") {
        let sid: String = stem.chars().skip(stem.chars().count().saturating_sub(36)).collect();
        if !archive::UUID.is_match(&sid) { return Ok(None); }
        let service = crate::accounts::AccountService::new(env.clone());
        let accounts = service.snapshot(crate::accounts::Provider::Codex)
            .map_err(|e| std::io::Error::other(e.code))?;
        let owner = archive::codex_owner(&accounts, path)
            .map_err(|_| std::io::Error::other("codex_account_ambiguous_rollout"))?;
        let Some(owner) = owner else { return Ok(None) };
        let in_root = [owner.home.join("sessions"), owner.home.join("archived_sessions")]
            .iter().any(|r| under_dir(path, r));
        if !in_root { return Ok(None); }
        let phase = crate::list::local_transfers::thread_phase(&env.home, &owner.home.to_string_lossy(), &sid)
            .map_err(std::io::Error::other)?;
        if phase.as_deref().is_some_and(|p| p != "complete") { return Ok(None); }
        let transfer = if phase.is_some() {
            match transfer::archive_record(&env.home, &owner.home, &crate::locate::session_key(&path.to_string_lossy())) {
                Ok(Some(record)) => Some((record, owner.home.clone())),
                Ok(None) => return Err(std::io::Error::other("transferência sem registro legível")),
                Err(e) => return Err(std::io::Error::other(e)),
            }
        } else {
            None
        };
        let cwd = known(path).unwrap_or_else(|| archive::header(path, 5,
            |o| (o["type"] == "session_meta").then(|| o["payload"]["cwd"].as_str().filter(|c| !c.is_empty()).map(str::to_owned)).flatten()));
        let Some(project) = crate::archive_list::project_of(cwd.as_deref()) else { return Ok(None) };
        let account = format!("codex:{}", crate::accounts::catalog::resolved(&owner.home).to_string_lossy());
        return Ok(Some((path.to_string_lossy().into_owned(), Found {
            project, sid, stat: Stat::of(&md), provider: "codex", config_dir: None,
            account, codex_account: Some(owner.id.clone()), cwd, transfer,
        })));
    }

    // Kimi: `<sessionDir>/agents/main/wire.jsonl` listado em `<kimi_home>/session_index.jsonl`.
    if file_name == "wire.jsonl" {
        let kimi_home = crate::session_open::agents::kimi_home(&env.home, &env.base);
        let index_path = kimi_home.join("session_index.jsonl");
        let raw = match std::fs::read(&index_path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let target = crate::list::links::resolve_lenient(path);
        for value in raw.split(|b| *b == b'\n').rev().filter_map(|line| serde_json::from_slice::<Value>(line).ok()) {
            let (Some(sid), Some(dir)) = (
                value["sessionId"].as_str().filter(|s| !s.is_empty()),
                value["sessionDir"].as_str().filter(|s| !s.is_empty()),
            ) else { continue };
            let wire = Path::new(dir).join("agents").join("main").join("wire.jsonl");
            if wire == path || crate::list::links::resolve_lenient(&wire) == target {
                let cwd = value["workDir"].as_str().map(str::to_owned);
                let Some(project) = crate::archive_list::project_of(cwd.as_deref()) else { return Ok(None) };
                let account = crate::provider_accounts::kimi_account(env).unwrap_or_default();
                return Ok(Some((wire.to_string_lossy().into_owned(), Found {
                    project, sid: sid.to_owned(), stat: Stat::of(&md), provider: "kimi",
                    config_dir: None, account, codex_account: None, cwd, transfer: None,
                })));
            }
        }
        return Ok(None);
    }

    // Antigravity: `<brain>/<id>/.system_generated/logs/transcript.jsonl`.
    if file_name == "transcript.jsonl" {
        for account in hangar_antigravity::paths::known_accounts(&env.home) {
            let brain = account.brain_dir(&env.home);
            if !under_dir(path, &brain) { continue; }
            let Some(sid) = path.ancestors().nth(3).and_then(|d| d.file_name()).and_then(|n| n.to_str())
                .filter(|id| hangar_antigravity::paths::valid_conversation_id(id)).map(str::to_owned) else { continue };
            let Some(expected) = account.transcript_path(&env.home, &sid) else { continue };
            if !(expected == path || crate::list::links::resolve_lenient(&expected) == crate::list::links::resolve_lenient(path)) {
                continue;
            }
            let cwd = match known(&expected) {
                Some(cwd) => cwd,
                None => {
                    let history = account.data_dir(&env.home).join("history.jsonl");
                    crate::archive_list::antigravity_workspaces(&history)?.remove(&sid)
                }
            };
            let Some(project) = crate::archive_list::project_of(cwd.as_deref()) else { return Ok(None) };
            return Ok(Some((expected.to_string_lossy().into_owned(), Found {
                project, sid, stat: Stat::of(&md), provider: "antigravity", config_dir: None,
                account: antigravity_account(&expected), codex_account: None, cwd, transfer: None,
            })));
        }
    }

    Ok(None)
}

/// A conta Google dona do transcript, no id de `/api/credenciais` (`antigravity:<pasta>`): o transcript mora em
/// `<pasta>/antigravity-cli/brain/<id>/.system_generated/logs/`.
fn antigravity_account(path: &Path) -> String {
    path.ancestors().nth(6).map_or_else(String::new, |dir| format!("antigravity:{}", crate::accounts::catalog::resolved(dir).to_string_lossy()))
}

/// O stat do transcript; erro que não é ausência vai a `unread`, e o índice mantém o que tem dele.
fn metadata(provider: &'static str, path: &Path, unread: &mut Vec<Unread>) -> Option<std::fs::Metadata> {
    match std::fs::metadata(path) {
        Ok(md) => Some(md),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound { unread.push(Unread::new(provider, Some(path), e)); }
            None
        }
    }
}

/// As pastas a vigiar: a raiz do Pi, a do omp, a casa do Kimi, `sessions`/`archived_sessions` de
/// cada conta Codex, o `brain` de cada conta do Antigravity e os espelhos do OpenCode.
pub(super) fn roots(env: &AccountEnvironment) -> Vec<PathBuf> {
    use crate::session_open::{AgentProvider, archive};
    let w = archive::Where { home: &env.home, env: &env.base, server_projects: std::path::Path::new(""), config_dirs: &[], live: &[] };
    let mut out = vec![archive::agent_root(&w, AgentProvider::Pi), archive::agent_root(&w, AgentProvider::Omp),
        crate::session_open::agents::kimi_home(&env.home, &env.base)];
    let service = crate::accounts::AccountService::new(env.clone());
    if let Ok(accounts) = service.snapshot(crate::accounts::Provider::Codex) {
        out.extend(accounts.iter().flat_map(|a| [a.home.join("sessions"), a.home.join("archived_sessions")]));
    }
    out.extend(hangar_antigravity::paths::known_accounts(&env.home).iter().map(|a| a.brain_dir(&env.home)));
    // Só existe depois da primeira conversa; vigiar a pasta do Hangar no lugar dela acordaria o índice à toa.
    out.extend(Some(hangar_opencode::mirror::dir(&env.home)).filter(|dir| dir.is_dir()));
    out
}

/// O provedor de uma troca de modelo do Pi (`provider`) ou do omp (`model: "<provedor>/<modelo>"`).
pub(super) fn model_provider(line: &[u8]) -> Option<String> {
    let obj: Value = serde_json::from_slice(line).ok()?;
    if obj["type"] != "model_change" { return None; }
    let provider = match obj["model"].as_str().and_then(|m| m.split_once('/')) {
        Some((provider, _)) => provider,
        None => obj["provider"].as_str()?,
    };
    (!provider.is_empty()).then(|| provider.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn stat_that_fails_for_another_reason_keeps_the_file() {
        // Erro que não é ausência vai a `unread`: a passada mantém o que o índice tem do arquivo.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("arquivo");
        std::fs::write(&file, "x").unwrap();
        let mut unread = Vec::new();
        assert!(metadata("pi", &file.join("dentro.jsonl"), &mut unread).is_none());
        assert_eq!(unread.len(), 1);
        assert!(unread[0].covers("pi", &file.join("dentro.jsonl").to_string_lossy()));
        assert!(metadata("pi", &dir.path().join("sumiu.jsonl"), &mut unread).is_none());
        assert_eq!(unread.len(), 1, "ausência não é falha");
        assert!(metadata("pi", &file, &mut unread).is_some());
    }

    #[test]
    fn an_antigravity_transcript_belongs_to_the_account_folder_that_holds_it() {
        let account = hangar_antigravity::Account::extra(PathBuf::from("/nao/existe/.antigravity-trabalho"));
        let path = account.transcript_path(Path::new("/nao/existe"), "904fd70e-847b-49ed-9999-a13d7a4d9a98").unwrap();
        assert_eq!(antigravity_account(&path), "antigravity:/nao/existe/.antigravity-trabalho");
    }
}
