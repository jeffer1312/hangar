//! Liga a localização e o plano do Arquivo ao catálogo, aos registros e ao lançador do servidor.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hangar_archive_resume::{ArchiveRecords, CodexAccounts};
use hangar_core::account_env::AccountEnvironment;
use serde_json::Value;

use super::{AgentProvider, OpenError, OpenFacts, SessionSpec};
use crate::accounts::{AccountService, Provider};

pub use hangar_archive_resume::{ArchiveBody, Found, Plan, Where, move_conversation};
pub(crate) use hangar_archive_resume::{PROJECT, UUID, agent_root, agy_found, codex_owner, kimi_jsonl, redirect};
#[cfg(not(test))]
pub(crate) use hangar_archive_resume::header;

struct ServerRecords;

impl ArchiveRecords for ServerRecords {
    fn codex_accounts(&self, env: &BTreeMap<String, String>, requested: Option<&str>) -> Result<CodexAccounts, OpenError> {
        let service = AccountService::new(AccountEnvironment::from_map(env.clone()));
        let candidates = match requested {
            Some(id) => service.resolve(Provider::Codex, id).map(|account| vec![account]),
            None => service.snapshot(Provider::Codex),
        }.map_err(|error| OpenError::new(error.status, error.code, error.message).with_params(error.params))?;
        let all = service.snapshot(Provider::Codex)
            .map_err(|error| OpenError::new(error.status, error.code, error.message))?;
        Ok(CodexAccounts { candidates, all })
    }

    fn archived_claude(&self, home: &Path, sid: &str) -> Option<SessionSpec> {
        super::record::archived_claude(home, sid)
    }
}

pub(crate) fn locate(w: &Where, project: &str, sid: &str, config_dir: Option<&str>, provider: AgentProvider, codex_account: Option<&str>)
    -> Result<(PathBuf, Option<PathBuf>), OpenError> {
    hangar_archive_resume::locate(w, &ServerRecords, project, sid, config_dir, provider, codex_account)
}

pub fn plan(w: &Where, facts: &dyn OpenFacts, project: &str, sid: &str, body: ArchiveBody) -> Result<Plan, OpenError> {
    hangar_archive_resume::plan(w, &ServerRecords, |name| facts.name_in_use(name), project, sid, body)
}

#[cfg(test)]
thread_local! {
    /// Quantos cabeçalhos esta thread abriu: os testes conferem que transcript parado não é reaberto.
    pub(crate) static HEADER_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn header(path: &Path, lines: usize, field: impl Fn(&Value) -> Option<String>) -> Option<String> {
    HEADER_OPENS.with(|n| n.set(n.get() + 1));
    hangar_archive_resume::header(path, lines, field)
}

/// Abre a retomada resolvida: a conversa muda para a conta em que a sessão vai nascer (a pedida, ou a de
/// mais folga pela regra dos 95%) e para a pasta de projeto dela quando a pasta mudou, senão o Hangar não
/// a acha; volta para onde estava se a abertura falhar.
pub async fn open(host: &dyn super::open::OpenHost, plan: Plan, resolved: super::Resolved, project: &str, sid: &str)
    -> Result<Value, OpenError> {
    open_as(host, plan, resolved, project, sid, &super::OpenCaller::Owner).await.map(|opened| opened.body)
}

/// `open` com quem pede: o convidado abre preso à pasta dele.
pub async fn open_as(host: &dyn super::open::OpenHost, plan: Plan, mut resolved: super::Resolved, project: &str, sid: &str,
    caller: &super::OpenCaller) -> Result<super::open::Opened, OpenError> {
    resolved.resume = Some(sid.to_owned());
    let server_projects = host.server_projects();
    let to = resolved.spec.account.config_dir().map(str::to_owned);
    let from = plan.found.owner.clone();
    let target = if plan.relocated { hangar_workspace::worktrees::sanitize_cwd(&resolved.spec.cwd) } else { project.to_owned() };
    // A conversa é do dono: o convidado retoma onde ela está, sem levá-la a outra conta ou pasta.
    if matches!(caller, super::OpenCaller::Guest { .. }) && plan.provider == AgentProvider::Claude {
        let dir = |d: Option<&str>| hangar_workspace::real(&d.map_or_else(|| server_projects.clone(), |d| Path::new(d).join("projects")));
        if dir(from.as_deref()).join(project) != dir(to.as_deref()).join(&target) {
            return Err(OpenError::new(409, "erro_retomada_convidado_mover", "a conversa teria de mudar de conta ou de pasta; o convidado só retoma onde ela está"));
        }
    }
    let moved = plan.provider == AgentProvider::Claude && move_conversation(&server_projects, project, &target, sid, from.as_deref(), to.as_deref())?;
    match super::open::open_session(host, resolved, caller).await {
        Ok(mut opened) => {
            // A resposta é a `SessionInfo` do Python; o aviso de conta trocada vai em `avisos`.
            if let Some(map) = opened.body.as_object_mut() {
                map.remove("config_dir");
                map.remove("account_source");
                // Pasta e conta Codex são do dono: o convidado não as vê.
                if matches!(caller, super::OpenCaller::Guest { .. }) { map.remove("codex_home"); map.remove("conta"); }
            }
            plan.remember_folder(sid);
            Ok(opened)
        }
        Err(error) => {
            // Incerta, a sessão pode estar de pé na conta nova: devolver partiria o transcript em dois.
            if moved && error.code != Some("session_open_uncertain") && let Err(undo) = move_conversation(&server_projects, &target, project, sid, to.as_deref(), from.as_deref()) {
                tracing::error!(code = undo.code.unwrap_or("-"), "a conversa da retomada que falhou ficou na conta nova");
            }
            Err(error)
        }
    }
}
