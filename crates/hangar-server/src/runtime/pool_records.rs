//! Registros em disco do pool compartilhado do Codex: a marca no sidecar, a chave e o arquivo de cada processo. O pool
//! que os usa é o `codex_pool`.
use super::process::Cano;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Campo gravado em `sidecar["cano"]` indicando que o cano pertence a um pool compartilhado.
pub const SHARED_POOL_FIELD: &str = "shared_pool";

/// Chave do pool gravada no `cano` do sidecar, se esta sessão usa um processo compartilhado.
pub fn shared_pool_key(cano: &Value) -> Option<&str> {
    cano.get(SHARED_POOL_FIELD).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Verdadeiro quando o `cano` do sidecar pertence ao pool compartilhado e não pode ser morto por
/// uma única sessão.
pub fn is_shared_cano(cano: &Value) -> bool {
    shared_pool_key(cano).is_some()
}

/// Chave usada para provar identidade (`process::liveness`): a do pool se compartilhado, senão a da sessão.
pub fn cano_liveness_key<'a>(cano: &'a Value, session_key: &'a str) -> &'a str {
    shared_pool_key(cano).unwrap_or(session_key)
}

/// Pasta onde os registros persistidos de pools ativos sobrevivem a reinícios do `hangar-server`.
pub fn pools_dir(codex_dir: &Path) -> PathBuf {
    codex_dir.join("pools")
}

/// Caminho do registro de um pool específico (`<codex_dir>/pools/pool-<hex16>.json`).
pub fn record_path(codex_dir: &Path, cano_key: &str) -> PathBuf {
    pools_dir(codex_dir).join(format!("{cano_key}.json"))
}

/// Impressão determinística do ambiente da conta (inclui auth e Jev) para isolar sessões incompatíveis.
pub fn env_fingerprint(env: &BTreeMap<String, String>) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for (k, v) in env {
        if k == "HANGAR_CANO_KEY" {
            continue;
        }
        ctx.update(&(k.len() as u64).to_le_bytes());
        ctx.update(k.as_bytes());
        ctx.update(&(v.len() as u64).to_le_bytes());
        ctx.update(v.as_bytes());
    }
    hex_encode(ctx.finish().as_ref())
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Chave de agrupamento de um servidor `codex app-server` compartilhado.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PoolKey {
    pub account_home: PathBuf,
    pub codex_bin: PathBuf,
    pub extra_args: Vec<String>,
    pub env_fingerprint: String,
}

impl PoolKey {
    /// Identificador determinístico seguro para arquivo e `HANGAR_CANO_KEY` (`pool-<hex16>`).
    pub fn cano_key(&self) -> String {
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        let push = |ctx: &mut ring::digest::Context, s: &str| {
            ctx.update(&(s.len() as u64).to_le_bytes());
            ctx.update(s.as_bytes());
        };
        push(&mut ctx, &self.account_home.to_string_lossy());
        push(&mut ctx, &self.codex_bin.to_string_lossy());
        ctx.update(&(self.extra_args.len() as u64).to_le_bytes());
        for arg in &self.extra_args {
            push(&mut ctx, arg);
        }
        push(&mut ctx, &self.env_fingerprint);
        let digest = ctx.finish();
        format!("pool-{}", hex_encode(&digest.as_ref()[..8]))
    }
}

/// Registro persistido em `<codex_dir>/pools/pool-<hex16>.json` para adoção após reinício do servidor.
#[derive(Clone, Serialize, Deserialize)]
pub struct PoolRecord {
    pub pool_key: String,
    pub key: PoolKey,
    pub cano: Cano,
}

/// PIDs dos canos registrados em `<codex_dir>/pools/pool-*.json` (protege pools aquecidos no Status).
pub fn pool_record_pids(codex_dir: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(pools_dir(codex_dir)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| hangar_core::fs::read_replaced(&path).ok())
        .filter_map(|raw| serde_json::from_slice::<PoolRecord>(&raw).ok())
        .filter_map(|rec| (rec.cano.pid != 0).then_some(rec.cano.pid))
        .collect()
}

/// Remove registros em `<codex_dir>/pools/pool-*.json` cuja chave não está em `live`.
pub fn prune_orphaned_records(codex_dir: &Path, live: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(pools_dir(codex_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let keep = hangar_core::fs::read_replaced(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<PoolRecord>(&raw).ok())
            .is_some_and(|rec| live.contains(&rec.pool_key));
        if !keep && let Err(e) = std::fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), kind = ?e.kind(), "registro órfão do pool não removido");
        }
    }
}
