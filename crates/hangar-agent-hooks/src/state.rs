//! `state-hook`: três marcadores, nenhuma saída, sempre 0.
//!  - `.hangar-state/<session_id>.json` `{state, ts}`: o estado da lista sem ler o pane.
//!  - `.hangar-prompt/<session_id>.json` `{sha1, ts}`: o prompt passou da recusa e os hooks começaram;
//!    pasta própria porque o servidor regrava o `.hangar-state` sem campos extras.
//!  - `.hangar-active/<boot_id>.json` `{jsonl, ts, cwd, pid}`: o transcript ATIVO. Sessão aberta com
//!    `--session-id X` que retomou Y escreve em Y.jsonl e X.jsonl nunca nasce; só o hook conhece o par.
//!  - `.hangar-writes/<session_id>.json` `{roots}`: os repositórios em que a sessão escreveu, para o painel
//!    achar o que fica fora da pasta dela sem reler o transcript.
use crate::input::{self, file_key};
use crate::tree::{Processes, boot_claude};
use crate::{Context, Outcome};
use hangar_core::pycompat::{pyjson, truthy};
use serde_json::{Map, Value, json};
use std::path::Path;

pub const LOG: &str = "state_hook-falhas.log";
const WRITES: &str = ".hangar-writes";
/// Ferramentas de escrita do Claude Code e o campo do caminho escrito.
const WRITE_TOOLS: &[(&str, &str)] = &[("Edit", "file_path"), ("Write", "file_path"), ("MultiEdit", "file_path"), ("NotebookEdit", "notebook_path")];
/// Uma sessão longa não faz o marcador crescer sem fim: sai a raiz gravada primeiro.
const WRITES_KEPT: usize = 32;

fn state_of(event: &str) -> Option<&'static str> {
    Some(match event {
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => "working",
        "Notification" => "awaiting_input",
        "Stop" => "idle",
        _ => return None,
    })
}

/// Falha calada em qualquer ponto: o primeiro erro encerra o resto, como a exceção do Python.
/// No `Stop` com o Beta "Nova coordenação" ligado, pode bloquear a parada sem marcar `idle`.
pub fn handle(stdin: &[u8], context: &Context, processes: &impl Processes, parent: Option<u32>) -> Outcome {
    match write_markers(stdin, context, processes, parent) {
        Some(Some(reason)) => crate::coord_stop::block_outcome(&reason),
        _ => Outcome::default(),
    }
}

fn write_markers(stdin: &[u8], context: &Context, processes: &impl Processes, parent: Option<u32>) -> Option<Option<String>> {
    let event = input::parse(&input::decode(stdin))?;
    let event = event.as_object()?;
    let name = event.get("hook_event_name").unwrap_or(&Value::Null);
    // Evento lista ou objeto não servia de chave no dicionário do Python: nada era gravado.
    if name.is_array() || name.is_object() {
        return None;
    }
    let sid = event.get("session_id").unwrap_or(&Value::Null);
    let base = context.config_base()?;
    let name = name.as_str().unwrap_or_default();
    if name == "Stop" && let Some(reason) = crate::coord_stop::check_claude(event, context) {
        return Some(Some(reason));
    }
    // A retomada traz a conversa com a lista dentro; as outras origens começam sem ela.
    if name == "SessionStart" && event.get("source").and_then(Value::as_str) != Some("resume") {
        crate::sessions::forget(context, sid);
    }
    if let Some(state) = state_of(name)
        && truthy(sid)
    {
        marker(context, &base, ".hangar-state", sid, &json!({"state": state, "ts": input::now()}))?;
    }
    if name == "PostToolUse"
        && truthy(sid)
        && let Some(root) = written_root(event)
    {
        // Falha aqui não tira os marcadores de estado e ativo, que a lista precisa.
        let _ = remember_write(context, &base, sid, &root);
    }
    if name == "UserPromptSubmit"
        && truthy(sid)
        && let Some(prompt) = event.get("prompt").and_then(Value::as_str)
    {
        // Surrogate solto não vira UTF-8: o Python parava aqui, sem o marcador ativo.
        if input::has_surrogate(prompt) {
            return None;
        }
        let digest = sha1_smol::Sha1::from(hangar_core::pycompat::py::strip(prompt).as_bytes()).digest().to_string();
        marker(context, &base, ".hangar-prompt", sid, &json!({"sha1": digest, "ts": input::now()}))?;
    }
    let transcript = event.get("transcript_path").unwrap_or(&Value::Null);
    if truthy(transcript) {
        let (boot, pid) = parent.map_or((None, None), |parent| boot_claude(parent, processes));
        let boot = boot.map(Value::String).unwrap_or_else(|| sid.clone());
        // Sem ancestral claude provado (o Codex roda o mesmo hook com o mesmo payload) o marcador não
        // sai: o rollout dele seria adotado como transcript de uma sessão Claude.
        if truthy(&boot) && let Some(pid) = pid {
            let mut active = Map::new();
            active.insert("jsonl".into(), transcript.clone());
            active.insert("ts".into(), json!(input::now()));
            active.insert("cwd".into(), event.get("cwd").cloned().unwrap_or(Value::Null));
            active.insert("pid".into(), json!(pid));
            marker(context, &base, ".hangar-active", &boot, &Value::Object(active))?;
        }
    }
    Some(None)
}

/// A raiz git do arquivo que uma ferramenta de escrita gravou, pelo `.git` em disco: sem processo, a cada escrita.
fn written_root(event: &Map<String, Value>) -> Option<String> {
    let tool = event.get("tool_name")?.as_str()?;
    let field = WRITE_TOOLS.iter().find(|(name, _)| *name == tool)?.1;
    let path = Path::new(event.get("tool_input")?.get(field)?.as_str()?);
    if !path.is_absolute() {
        return None;
    }
    // A parte que existe sai resolvida antes de subir: a escrita por um link mora no repositório do destino dele.
    let dir = path.ancestors().find_map(|dir| std::fs::canonicalize(dir).ok())?;
    dir.ancestors().find(|dir| dir.join(".git").exists()).map(|root| root.to_string_lossy().into_owned())
}

/// `roots` com `root` no fim; `None` quando já estava (nada a regravar).
fn with_root(mut roots: Vec<Value>, root: &str) -> Option<Vec<Value>> {
    if roots.iter().any(|r| r.as_str() == Some(root)) {
        return None;
    }
    roots.push(json!(root));
    let extra = roots.len().saturating_sub(WRITES_KEPT);
    roots.drain(..extra);
    Some(roots)
}

fn remember_write(context: &Context, base: &Path, sid: &Value, root: &str) -> Option<()> {
    let file = base.join(WRITES).join(format!("{}.json", file_key(sid)?));
    let read = || std::fs::read(&file).ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|v| v.get("roots")?.as_array().cloned())
        .unwrap_or_default();
    // Escritas em paralelo da mesma sessão regravam o arquivo inteiro: a que perdeu a corrida confere e grava de novo.
    // ponytail: sem trava, três tentativas; arquivo por raiz se a disputa crescer.
    for _ in 0..3 {
        let Some(roots) = with_root(read(), root) else { return Some(()) };
        marker(context, base, WRITES, sid, &json!({"roots": roots}))?;
    }
    Some(())
}

/// A pasta nasce antes de conferir a chave, como no Python (chave que não é texto deixava a pasta).
/// Falha de disco segue sem saída e com 0, mas deixa a linha no log privado: sem ela, a lista ficava
/// sem estado e sem pista.
pub(crate) fn marker(context: &Context, base: &Path, folder: &str, key: &Value, payload: &Value) -> Option<()> {
    let dir = base.join(folder);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::log::record(context, LOG, &format!("{folder} não criada ({error})"));
        return None;
    }
    let key = file_key(key)?;
    crate::marker::write(&dir, key, pyjson::dumps(payload, false).as_bytes())
        .inspect_err(|error| crate::log::record(context, LOG, &format!("{folder} não gravado ({error})")))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::{WRITES_KEPT, with_root, written_root};
    use serde_json::{Value, json};

    #[test]
    fn a_write_records_the_git_root_of_the_file_once() {
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let event = |tool: &str, field: &str, path: &str| json!({"tool_name": tool, "tool_input": {field: path}});
        let file = repo.join("src/novo.rs").to_string_lossy().into_owned();
        let root = Some(std::fs::canonicalize(&repo).unwrap().to_string_lossy().into_owned());
        assert_eq!(written_root(event("Write", "file_path", &file).as_object().unwrap()), root, "arquivo novo também");
        assert_eq!(written_root(event("NotebookEdit", "notebook_path", &file).as_object().unwrap()), root);
        assert_eq!(written_root(event("Read", "file_path", &file).as_object().unwrap()), None, "leitura não altera");
        assert_eq!(written_root(event("Edit", "file_path", "src/novo.rs").as_object().unwrap()), None, "caminho relativo não tem raiz certa");
        let outside = base.path().join("solto.txt").to_string_lossy().into_owned();
        assert_eq!(written_root(event("Edit", "file_path", &outside).as_object().unwrap()), None, "fora de repositório");

        assert_eq!(with_root(vec![json!("/a")], "/a"), None, "já gravada não regrava");
        assert_eq!(with_root(vec![json!("/a")], "/b"), Some(vec![json!("/a"), json!("/b")]));
        let full: Vec<Value> = (0..WRITES_KEPT).map(|n| json!(format!("/r{n}"))).collect();
        let kept = with_root(full, "/novo").unwrap();
        assert_eq!((kept.len(), kept[0].clone(), kept.last().cloned()), (WRITES_KEPT, json!("/r1"), Some(json!("/novo"))));
    }
    #[cfg(unix)]
    #[test]
    fn a_write_through_a_link_records_the_repo_the_file_lands_in() {
        let base = tempfile::tempdir().unwrap();
        let (outer, inner) = (base.path().join("outer"), base.path().join("inner"));
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        std::fs::create_dir_all(inner.join(".git")).unwrap();
        std::fs::create_dir_all(inner.join("src")).unwrap();
        std::os::unix::fs::symlink(inner.join("src"), outer.join("link")).unwrap();
        let file = outer.join("link/novo.rs").to_string_lossy().into_owned();
        let event = json!({"tool_name": "Write", "tool_input": {"file_path": file}});
        assert_eq!(written_root(event.as_object().unwrap()), Some(std::fs::canonicalize(&inner).unwrap().to_string_lossy().into_owned()));
    }
}
