//! A sessão da bancada com `bench_isolation` no sidecar sobe dentro do envelope de leitura
//! (`hangar-bench-isolation`): o harness e o que ele roda enxergam a cópia e o que precisam para rodar. O
//! histórico das conversas de todos os harnesses some; o do Antigravity fica visível para a sessão do Antigravity,
//! que grava a conversa nele (a bancada marca quem o lê).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hangar_bench_isolation::{Envelope, Mechanism, Request};
use serde_json::Value;

use super::protocol::RuntimeError;

static PROBED: OnceLock<Mechanism> = OnceLock::new();

/// O envelope desta máquina. A falha não fica guardada: o bwrap pode ser instalado com o servidor de pé. Bloqueante.
///
/// # Errors
///
/// O motivo e como resolver, numa frase.
pub fn mechanism() -> Result<Mechanism, String> {
    if let Some(found) = PROBED.get() {
        return Ok(*found);
    }
    let found = hangar_bench_isolation::probe().map_err(|why| format!("{}; {}", why.reason, why.fix))?;
    Ok(*PROBED.get_or_init(|| found))
}

fn refused(code: &str, message: &str) -> RuntimeError { RuntimeError::new(code, message) }

/// O comando do harness dentro do envelope gravado no sidecar; sem `bench_isolation`, o mesmo comando. Nunca
/// sobe sem o envelope pedido. Bloqueante.
pub fn wrap(provider: &str, meta: &Value, home: &Path, claude_projects: &Path, env: &BTreeMap<String, String>, program: Vec<String>)
    -> Result<Vec<String>, RuntimeError> {
    let Some(envelope) = envelope(provider, meta, home, claude_projects, env)? else { return Ok(program) };
    let mechanism = mechanism().map_err(|why| refused("bench_isolation_unavailable", &why))?;
    hangar_bench_isolation::wrap(mechanism, &envelope, &program).map_err(failed)
}

/// O envelope da sessão pelo sidecar e pela conta: o pedido da bancada, o histórico de todos os harnesses e a
/// conversa desta execução (criada aqui). `None` sem `bench_isolation`. Bloqueante.
pub fn envelope(provider: &str, meta: &Value, home: &Path, claude_projects: &Path, env: &BTreeMap<String, String>)
    -> Result<Option<Envelope>, RuntimeError> {
    let request: Request = match meta.get("bench_isolation") {
        None | Some(Value::Null) => return Ok(None),
        Some(raw) => serde_json::from_value(raw.clone())
            .map_err(|_| refused("bench_isolation_invalid", "o envelope gravado da sessão da bancada não se lê"))?,
    };
    let mut envelope = Envelope::new(request);
    let projects = meta["config_dir"].as_str().filter(|dir| !dir.is_empty())
        .map_or_else(|| claude_projects.to_owned(), |dir| Path::new(dir).join("projects"));
    let claude_config = projects.parent().unwrap_or(&projects).to_owned();
    let codex_home = env.get("CODEX_HOME").map_or_else(|| home.join(".codex"), PathBuf::from);
    envelope.hide_history =
        hangar_bench_isolation::history(home, &[claude_config], std::slice::from_ref(&codex_home), provider != "antigravity").map_err(failed)?;
    match provider {
        "claude" => {
            let cwd = meta["cwd"].as_str().ok_or_else(|| refused("bench_isolation_invalid", "sessão da bancada sem cwd"))?;
            let own = hangar_bench_isolation::claude_own_project(&projects.join(hangar_workspace::worktrees::sanitize_cwd(cwd))).map_err(failed)?;
            envelope.keep.push(own);
        }
        "codex" => {
            let own = envelope.request.history.join("codex-home");
            hangar_bench_isolation::codex_own_home(&codex_home, &own).map_err(failed)?;
            envelope.env.push(("CODEX_HOME".to_owned(), own.to_string_lossy().into_owned()));
        }
        _ => {}
    }
    Ok(Some(envelope))
}

fn failed(error: std::io::Error) -> RuntimeError {
    refused("bench_isolation_io", &format!("o envelope da bancada não montou: {error}"))
}
