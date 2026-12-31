//! Prévia e conferências da mudança de máquina em A: o que recusa antes de qualquer efeito, os números do
//! pacote, a oferta de B sem reserva (`dry_run`), o modo da conversa, o caminho do envio e os avisos.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_machine_move::git;
use hangar_machine_move::intake::{self, Intake};
use hangar_machine_move::mode::{self, ConversationMode};
use hangar_workspace::irreplaceable;
use serde_json::{Value, json};

use super::outgoing::{Origin, Remote, Target, PeerTarget};
use crate::routes::{AppState, owner_gate};
use crate::runtime::gateway::RuntimeRegistry;
use crate::session_open::{AgentProvider, OpenError, SessionSpec, Surface};
use crate::session_write::json_response;

/// O que o `checking` aprovou.
pub(crate) struct Checked {
    pub origin: Origin,
    pub url: String,
    pub branch: Option<String>,
    pub spec: SessionSpec,
    pub row: hangar_api::session::SessionRow,
}

impl Checked {
    /// O corpo da oferta a B (`incoming.rs`, `OfferBody`).
    pub fn offer(&self, id: &str, name: &str, source: &str, dry_run: bool, bytes: u64) -> Value {
        let engine = match &self.spec.account { crate::session_open::Account::Engine { name, .. } => Some(name.clone()), _ => None };
        json!({"id": id, "session": name, "source": source, "provider": self.origin.provider, "surface": self.origin.surface,
            "engine": engine, "origin": self.url, "branch": self.branch, "bytes": bytes, "dry_run": dry_run})
    }
}

fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    hangar_workspace::process::run(dir, args, Duration::from_secs(30)).ok().map(|out| out.stdout)
}

/// A worktree só sai depois do `commit` quando é do Hangar: `~/.hangar/worktrees`, ligada a um repositório.
fn managed(home: &Path, git_cwd: &str) -> Option<String> {
    let root = hangar_workspace::real(&home.join(".hangar").join("worktrees"));
    let here = hangar_workspace::real(Path::new(git_cwd));
    (here.starts_with(&root) && here != root && Path::new(git_cwd).join(".git").is_file())
        .then(|| hangar_workspace::worktrees::main_repo_of(git_cwd))
}

/// Tudo que recusa antes de qualquer efeito.
pub(crate) async fn check(st: &Arc<AppState>, runtime: &Arc<RuntimeRegistry>, name: &str, machine: &str) -> Result<Checked, OpenError> {
    if machine == st.current_server_id() { return Err(OpenError::new(422, "machine_move_same_machine", "a sessão já está nesta máquina")); }
    if st.peers.base_url(machine).is_none() { return Err(OpenError::new(404, "machine_move_unknown_machine", format!("a máquina {machine} não é conhecida"))); }
    let home = st.accounts.env.home.clone();
    if super::guard::active(&home, name) { return Err(super::guard::refusal(name)); }
    let rows = st.list.discover(None).await.map_err(|_| OpenError::new(503, "machine_move_list_unavailable", "a lista de sessões não respondeu"))?;
    let row = rows.iter().find(|r| r.name == name).cloned().ok_or_else(|| OpenError::new(404, "erro_sessao_inexistente", "sessão não encontrada"))?;
    if row.owner.is_some() { return Err(OpenError::new(409, "machine_move_guest", "sessão de convidado não muda de máquina")); }
    let orq = match &st.groups { Some(groups) => groups.link(name).await.ok().flatten().is_some_and(|link| link.orq), None => false };
    if orq || row.orq_arbiter.is_some() { return Err(OpenError::new(409, "machine_move_orq", "sessão de orquestração não muda de máquina")); }
    if row.question.is_some() || row.pending_questions > 0 {
        return Err(OpenError::new(409, "machine_move_question_open", "responda a pergunta aberta antes de mudar de máquina"));
    }
    let mut spec = match runtime.session_spec_for_transfer(name).await {
        Some(Ok(spec)) => spec,
        _ => return Err(OpenError::new(409, "machine_move_session_unreadable", "o registro da sessão não foi lido")),
    };
    if spec.provider == AgentProvider::OpenCode {
        // Abrir e fechar o terminal dele não mexe no registro.
        let open = runtime.opencode_pane_open(name).await.map_err(|error| OpenError::new(503, "erro_mux_indisponivel", error.message))?;
        spec.surface = if open { Surface::Terminal } else { Surface::Headless };
    }
    let git_cwd = row.git_cwd.clone().or_else(|| row.cwd.clone()).ok_or_else(|| OpenError::new(409, "machine_move_no_git", "a sessão não está num repositório git"))?;
    let (dir, h) = (git_cwd, home.clone());
    let (url, branch, repo, git_cwd) = tokio::task::spawn_blocking(move || -> Result<_, OpenError> {
        let refused = |e: git::GitError| OpenError::new(409, e.code, e.detail);
        git::check(Path::new(&dir)).map_err(refused)?;
        // Aberta numa subpasta, a mudança leva o repositório inteiro: os caminhos contam da raiz dele nas duas máquinas.
        let root = git::root_of(Path::new(&dir)).map_err(refused)?;
        let git_cwd = if hangar_workspace::real(&root) == hangar_workspace::real(Path::new(&dir)) { dir } else { root.to_string_lossy().into_owned() };
        let (path, repo) = (Path::new(&git_cwd), managed(&h, &git_cwd));
        Ok((git::origin_url(path).map_err(refused)?, git::branch_of(path).map_err(refused)?, repo, git_cwd))
    }).await.unwrap_or_else(|_| Err(OpenError::new(500, "machine_move_task_failed", "a conferência do git não terminou")))?;
    if let Some(groups) = &st.groups {
        match crate::groups::fed_exit::owner_supports_move(st, groups, name).await {
            Ok(true) => {}
            Ok(false) => return Err(OpenError::new(409, "machine_move_group_outdated", "a máquina dona do grupo não tem a mudança de máquina; atualize-a")),
            Err(error) => return Err(OpenError::new(503, "machine_move_group_unreachable", format!("a dona do grupo não respondeu: {error}"))),
        }
    }
    let origin = Origin { provider: spec.provider, surface: spec.surface, key: spec.key.clone(), cwd: spec.cwd.clone(), git_cwd, managed_worktree: repo.is_some(), repo };
    Ok(Checked { origin, url, branch, spec, row })
}

/// Pastas que se refazem por comando: o `.pem` ou o `.env` de dentro veio do pacote.
const REBUILT: [&str; 11] = ["node_modules", "target", "dist", ".venv", "venv", ".next", ".turbo", ".gradle", ".dart_tool", "__pycache__", ".pytest_cache"];

/// Nome que costuma guardar senha: não vai sem a pessoa marcar.
fn secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    crate::remote_fs::is_sensitive_filename(&name)
        || ["secret", "credential", "credencia", "password", "passwd", "senha", "token"].iter().any(|word| name.contains(word))
}

/// Um item que o git ignora, como a tela o mostra.
#[derive(Clone, Debug, PartialEq)]
struct Ignored {
    path: String,
    bytes: u64,
    /// Não se refaz lá.
    keep: bool,
    /// Por que não vem marcado: `secret` (pode ter senha), `rebuilt` (dá para refazer lá).
    hint: Option<&'static str>,
    /// Há algo que não se lê aqui ou com nome que o pacote não aceita: não dá para mandar.
    blocked: bool,
}

/// O tamanho, com teto de entradas (`node_modules` não segura a prévia), e se há algo que não se refaz lá ou que
/// pode ter senha, ele ou o de dentro.
fn measure(dir: &Path, item: String) -> Ignored {
    let path = &dir.join(&item);
    // ponytail: até 20 mil entradas por item ignorado; acima disso o número sai menor que o real.
    let mut left = 20_000u32;
    let mut stack = vec![(path.to_path_buf(), false)];
    let (mut total, mut keep, mut hidden, mut blocked) = (0, false, false, false);
    while let Some((next, mut rebuilt)) = stack.pop() {
        // Pasta que não coube na conta: sem prova de que se refaz, ela aparece.
        if left == 0 {
            let unseen = !rebuilt || stack.iter().any(|(_, rebuilt)| !rebuilt);
            (keep, hidden) = (keep || unseen, hidden || unseen);
            break;
        }
        left -= 1;
        let name = next.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
        blocked |= next.file_name().and_then(|name| name.to_str()).is_none_or(|name| hangar_machine_move::archive::relative(name).is_none());
        rebuilt |= REBUILT.contains(&name.as_ref());
        keep |= !rebuilt && irreplaceable(&name);
        hidden |= !rebuilt && secret(&name);
        let Ok(meta) = std::fs::symlink_metadata(&next) else { continue };
        if meta.is_dir() {
            match std::fs::read_dir(&next) {
                Ok(entries) => stack.extend(entries.flatten().map(|e| (e.path(), rebuilt))),
                Err(_) => blocked = true,
            }
        } else {
            total += meta.len();
            blocked |= meta.is_file() && std::fs::File::open(&next).is_err();
        }
    }
    // `build` também guarda o que não se refaz (chave de assinatura, banco): só sem nada disso dentro.
    let rebuilt = item.trim_end_matches('/').split('/').any(|part| REBUILT.contains(&part) || part == "build" && !keep && !hidden);
    Ignored { bytes: total, keep, hint: if rebuilt { Some("rebuilt") } else { hidden.then_some("secret") }, blocked, path: item }
}

/// Um item novo, sem commit: o tamanho e o que ele pesa no pacote, já comprimido.
#[derive(Clone, Debug, PartialEq)]
struct New { path: String, bytes: u64, packed: u64 }

struct Numbers { local_commits: u64, changed: usize, staged: usize, untracked: usize, ignored: Vec<Ignored>, fresh: Vec<New>, bytes: Result<u64, OpenError>, state: Option<String> }

/// Depois do `check` que já passou.
fn numbers(home: &Path, git_cwd: &str) -> Numbers {
    let dir = Path::new(git_cwd);
    let count = |args: &[&str]| git_out(dir, args).map_or(0, |out| out.split('\0').filter(|s| !s.is_empty()).count());
    let local_commits = git_out(dir, &["rev-list", "--count", "HEAD", "--not", "--remotes=origin"]).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let mut ignored: Vec<Ignored> = hangar_machine_move::extra::ignored(dir).into_iter().map(|item| measure(dir, item)).collect();
    ignored.sort_by(|a, b| (!a.keep, a.hint == Some("rebuilt"), &a.path).cmp(&(!b.keep, b.hint == Some("rebuilt"), &b.path)));
    // O tamanho de verdade é o do bundle (a estimativa pelos objetos soltos não conta a compressão do pacote, e o
    // teto recusa por ele): montado numa pasta à parte e apagado. Sem teto aqui: a tela diz quanto passa.
    // Id próprio: a ref do pacote é do repositório, e outra worktree dele pode montar a dela ao mesmo tempo.
    let id = format!("preview-{}", hangar_core::ids::random_hex(8));
    let scratch = super::cache_dir(home).join(&id);
    let (fresh, untracked) = hangar_machine_move::extra::fresh(dir);
    let _ = hangar_machine_move::private_cache(home);
    let export = git::export_weighed(dir, &id, &scratch, &fresh.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>());
    let state = export.as_ref().ok().and_then(|(export, _)| export.manifest.state.clone());
    let packed = export.as_ref().map(|(_, packed)| packed.clone()).unwrap_or_default();
    let fresh = fresh.into_iter().map(|(path, bytes)| New { packed: packed.get(&path).copied().unwrap_or(bytes), path, bytes }).collect();
    let bytes = export.map(|(export, _)| export.manifest.bytes).map_err(|e| OpenError::new(409, e.code, e.detail).with_params(json!({"largest": e.largest})));
    let _ = std::fs::remove_dir_all(&scratch);
    Numbers { local_commits, changed: count(&["diff", "--name-only", "-z"]), staged: count(&["diff", "--cached", "--name-only", "-z"]),
        untracked, ignored, fresh, bytes, state }
}

fn refusal(machine: &str, error: &OpenError) -> Value {
    json!({"machine": machine, "ok": false, "refusal": {"code": error.code.unwrap_or("machine_move_failed"), "detail": error.msg, "params": error.params}})
}

/// Uma pasta, um pacote montado por vez: a tela pede a prévia a todas as máquinas juntas.
type Slot = Arc<tokio::sync::Mutex<Option<(Instant, String, Arc<Numbers>)>>>;

// ponytail: uma vaga por pasta que já pediu prévia, sem limpeza; são poucas por servidor.
static NUMBERS: Mutex<BTreeMap<String, Slot>> = Mutex::new(BTreeMap::new());

/// Os números de agora pedidos juntos saem de uma conta só: a mesma pasta no mesmo commit por alguns segundos.
const NUMBERS_FRESH: Duration = Duration::from_secs(15);

/// Em tarefa própria: quem desiste de esperar não joga fora a conta de uma pasta pesada, e a próxima tentativa a encontra pronta.
async fn numbers_once(home: &Path, git_cwd: &str) -> Result<Arc<Numbers>, OpenError> {
    let (dir, h) = (git_cwd.to_owned(), home.to_owned());
    tokio::spawn(numbers_now(h, dir)).await.unwrap_or_else(|_| Err(OpenError::new(500, "machine_move_task_failed", "a prévia do git não terminou")))
}

async fn numbers_now(h: std::path::PathBuf, dir: String) -> Result<Arc<Numbers>, OpenError> {
    let slot = NUMBERS.lock().unwrap_or_else(PoisonError::into_inner).entry(dir.clone()).or_default().clone();
    let mut held = slot.lock().await;
    let failed = || OpenError::new(500, "machine_move_task_failed", "a prévia do git não terminou");
    let tip = { let dir = dir.clone(); tokio::task::spawn_blocking(move || git_out(Path::new(&dir), &["rev-parse", "HEAD"]).unwrap_or_default()) }
        .await.map_err(|_| failed())?;
    if let Some((at, seen, numbers)) = held.as_ref() && at.elapsed() < NUMBERS_FRESH && *seen == tip {
        return Ok(numbers.clone());
    }
    let numbers = Arc::new(tokio::task::spawn_blocking(move || numbers(&h, &dir)).await.map_err(|_| failed())?);
    *held = Some((Instant::now(), tip, numbers.clone()));
    Ok(numbers)
}

/// Como a conversa vai e quanto ela ocupa: a mesma conta do pacote, feita antes de parar a sessão.
async fn conversation(checked: &Checked, cwd_there: &str, there: Option<&Intake>, git_bytes: u64) -> Result<Value, OpenError> {
    let mut mode = mode::mode(checked.origin.provider, Path::new(&checked.spec.cwd), Path::new(cwd_there));
    let (mut bytes, mut over) = (None, None);
    if mode == ConversationMode::Native && let Some(transcript) = checked.row.jsonl.clone() {
        let provider = checked.origin.provider;
        let weighed = tokio::task::spawn_blocking(move || hangar_archive_resume::portable::sizes(provider, Path::new(&transcript))
            .map(intake::pieces_bytes)).await.map_err(|_| OpenError::new(500, "machine_move_task_failed", "a conversa não foi medida"))??;
        mode = intake::fitted(mode, there, git_bytes, weighed, 0);
        bytes = Some(weighed);
        if mode != ConversationMode::Native { over = intake::git_excess(there, git_bytes, weighed); }
    }
    let mut out = json!(mode);
    out["bytes"] = json!(bytes);
    // Quanto o git precisa encolher para ela ir inteira.
    out["over"] = json!(over);
    Ok(out)
}

/// `agent`: quem pede é uma sessão; a compartilhada recusa.
async fn preview(st: &Arc<AppState>, name: &str, machine: &str, agent: bool) -> Value {
    if agent && let Err(error) = crate::mcp::shared_guard::ensure_movable(st, name).await { return refusal(machine, &error); }
    let runtime = match super::outgoing::runtime_of(st) { Ok(runtime) => runtime, Err(error) => return refusal(machine, &error) };
    let checked = match check(st, &runtime, name, machine).await { Ok(checked) => checked, Err(error) => return refusal(machine, &error) };
    let home = st.accounts.env.home.clone();
    let (numbers, ssh) = tokio::join!(numbers_once(&home, &checked.origin.git_cwd), super::ssh::likely(st, machine));
    let numbers = match numbers {
        Ok(numbers) => numbers,
        Err(error) => return refusal(machine, &error),
    };
    let bytes = match &numbers.bytes { Ok(bytes) => *bytes, Err(error) => return refusal(machine, error) };
    let offer = checked.offer(&format!("preview{}", hangar_core::ids::random_hex(8)), name, &st.current_server_id(), true, 0);
    let (h, to, dir) = (home.clone(), machine.to_owned(), checked.origin.git_cwd.clone());
    let stayed = tokio::task::spawn_blocking(move || super::outgoing::left_before(&h, &to, &dir)).await.unwrap_or_default();
    // A cópia de lá é sem o que ficou aqui: o estado desta conta, com tudo, não a acharia. A renovação confere com o que a pessoa escolher.
    let state = numbers.state.as_deref().filter(|_| stayed.is_empty());
    let there = match PeerTarget(st.clone()).call(machine, "POST", super::outgoing::offer_path(state), Some(offer)).await {
        Ok(there) => there,
        Err(error) => {
            let mut out = refusal(machine, &super::outgoing::peer_refusal(&error));
            if let Remote::Refused { code: Some(code), detail, .. } = &error { out["refusal"] = json!({"code": code, "detail": detail}); }
            return out;
        }
    };
    // Só enquanto a pasta de lá existe: sem ela, a próxima cópia é nova e leva o que a pessoa quiser.
    let stayed = if there["joined"] == true { stayed } else { Default::default() };
    let cwd_there = there["cwd"].as_str().unwrap_or_default().to_owned();
    let takes = Intake::of(&there);
    // Recusa só pelo tamanho que os arquivos novos resolvem: a tela diz quanto falta desmarcar.
    let mut over = None;
    let mut refused = Value::Null;
    if let Some((code, msg)) = intake::git_refusal(takes.as_ref(), bytes, 0) {
        let error = refusal(machine, &OpenError::new(409, code, msg));
        let new: u64 = numbers.fresh.iter().map(|item| item.packed).sum();
        over = intake::git_excess(takes.as_ref(), bytes, 0).filter(|over| (1..=new).contains(over));
        if over.is_none() { return error; }
        refused = error["refusal"].clone();
    }
    let conversation = match conversation(&checked, &cwd_there, takes.as_ref(), bytes).await { Ok(conversation) => conversation, Err(error) => return refusal(machine, &error) };
    let deleted = checked.origin.managed_worktree;
    let ignored = &numbers.ignored;
    // A conversa que vai em resumo não pesa.
    let whole = if conversation["mode"] == "native" { conversation["bytes"].as_u64().unwrap_or(0) } else { 0 };
    let mut warnings = Vec::new();
    let lost: Vec<&str> = ignored.iter().filter(|item| item.keep).map(|item| item.path.as_str()).collect();
    if deleted && !lost.is_empty() {
        warnings.push(json!({"code": "machine_move_ignored_lost", "detail": format!("apagados aqui e sem cópia lá: {}", lost.join(", "))}));
    }
    if st.share.as_ref().is_some_and(|share| share.store.session_has_active(name)) {
        warnings.push(json!({"code": "machine_move_share_closes", "detail": "o convite de compartilhamento desta sessão é encerrado"}));
    }
    if !checked.row.ports.is_empty() {
        warnings.push(json!({"code": "machine_move_ports_close", "detail": "os servidores e terminais abertos por esta sessão ficam aqui e fecham"}));
    }
    let linked = match &st.groups {
        Some(groups) => groups.link(name).await.ok().flatten().is_some_and(|link| !link.linked_children.is_empty() || link.linked_parent().is_some()),
        None => false,
    };
    if linked {
        warnings.push(json!({"code": "machine_move_child_status_local", "detail": "estado e resposta de filha ligada só alcançam a mesma máquina"}));
    }
    json!({
        "machine": machine, "ok": over.is_none(), "refusal": refused, "over": over, "branch": checked.branch, "local_commits": numbers.local_commits, "changed": numbers.changed,
        "staged": numbers.staged, "untracked": numbers.untracked, "bytes": bytes, "conversation": conversation,
        "route": if ssh && takes.is_some() { Some("ssh") } else { st.peers.upload_route(machine).await }, "cwd_there": cwd_there, "clone": there["repo"]["clone_dir"].is_string(),
        // Os dois seguintes são o que o cliente anterior lê; o novo usa `ignored`, `deletes` e `files_room`.
        "ignored_deleted": if deleted { ignored.iter().map(|item| item.path.clone()).collect::<Vec<_>>() } else { Vec::new() },
        "ignored_left": if deleted { Vec::new() } else { ignored.iter().map(|item| json!({"path": item.path, "bytes": item.bytes, "keep": item.keep})).collect::<Vec<_>>() },
        "ignored": ignored.iter().map(|item| json!({"path": item.path, "bytes": item.bytes, "keep": item.keep, "hint": item.hint, "blocked": item.blocked})).collect::<Vec<_>>(),
        // O que é novo e vai com o git; o que a pessoa desmarca volta em `leave`. `stays`: já ficou aqui quando outra sessão da pasta foi, e a cópia de lá segue sem ele.
        "fresh": numbers.fresh.iter().map(|item| json!({"path": item.path, "bytes": item.bytes, "packed": item.packed,
            "hint": stayed.contains(&item.path).then_some("stays")})).collect::<Vec<_>>(),
        "deletes": deleted, "files_room": intake::files_room(takes.as_ref(), bytes, whole), "folder": checked.origin.git_cwd,
        "warnings": warnings,
    })
}

/// `GET /api/sessions/{name}/move/preview?machine=`: recusa também volta 200, com `ok: false` e o motivo.
pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(name): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let Some(machine) = crate::auth::query_param(request.uri().query(), "machine").filter(|m| !m.is_empty()) else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, crate::session_write::detail_body("erro_corpo_invalido", "falta a máquina", json!({})));
    };
    let agent = super::from_agent(request.headers());
    json_response(StatusCode::OK, preview(&st, &name, &machine, agent).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um repositório com `origin` buscado e uma mudança local: o que a prévia mede.
    fn repo() -> (tempfile::TempDir, std::path::PathBuf) {
        let base = tempfile::Builder::new().prefix("t7-").tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
                .args(args).env("GIT_CONFIG_NOSYSTEM", "1").env("HOME", base.path()).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(base.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(base.path(), &["clone", "-q", "origin.git", "a"]);
        let a = base.path().join("a");
        std::fs::write(a.join("x.txt"), "x\n").unwrap();
        git(&a, &["add", "x.txt"]);
        git(&a, &["commit", "-q", "-m", "x"]);
        git(&a, &["push", "-q", "-u", "origin", "main"]);
        std::fs::write(a.join("novo.txt"), "novo\n").unwrap();
        (base, a)
    }

    /// A conversa entra na conta, e o que não cabe lá é dito antes de parar a sessão.
    #[tokio::test]
    async fn the_preview_weighs_the_conversation_against_what_the_other_machine_takes() {
        let base = tempfile::Builder::new().prefix("t7-").tempdir().unwrap();
        let transcript = base.path().join("11111111-1111-4111-8111-111111111111.jsonl");
        std::fs::write(&transcript, vec![b'x'; 5000]).unwrap();
        let spec: SessionSpec = serde_json::from_value(json!({"version": 1, "key": "k1", "name": "s", "cwd": "/a", "provider": "claude", "surface": "headless",
            "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false, "created_at": 1.0})).unwrap();
        let checked = Checked {
            origin: Origin { provider: spec.provider, surface: spec.surface, key: "k1".into(), cwd: "/a".into(), git_cwd: "/a".into(), repo: None, managed_worktree: false },
            url: "o".into(), branch: None, spec,
            row: serde_json::from_value(json!({"name": "s", "state": "idle", "provider": "claude", "jsonl": transcript})).unwrap(),
        };
        let roomy = conversation(&checked, "/b", Some(&Intake::here(None)), 0).await.unwrap();
        assert_eq!(roomy["mode"], "native", "{roomy}");
        assert!(roomy["bytes"].as_u64().is_some_and(|bytes| bytes >= 5000), "{roomy}");
        let tight = conversation(&checked, "/b", Some(&Intake::here(Some(5000))), 0).await.unwrap();
        assert_eq!((tight["mode"].as_str(), tight["reason"].as_str()), (Some("summary"), Some("no_space")), "{tight}");
        let old = conversation(&checked, "/b", None, git::MAX_PACKAGE_BYTES).await.unwrap();
        assert_eq!((old["mode"].as_str(), old["reason"].as_str()), (Some("summary"), Some("peer_outdated")), "{old}");
    }

    #[test]
    fn the_preview_measures_the_package_in_a_folder_it_creates() {
        let (base, a) = repo();
        let numbers = numbers(&base.path().join("home"), &a.to_string_lossy());
        assert!(numbers.bytes.as_ref().is_ok_and(|bytes| *bytes > 0), "{:?}", numbers.bytes);
    }

    /// Worktrees do mesmo repositório dividem as refs: a prévia de uma não apaga o pacote que outra monta.
    #[test]
    fn the_preview_never_touches_the_ref_of_another_package() {
        let (base, a) = repo();
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&a).args(args).output().unwrap().status.success();
        assert!(git(&["update-ref", "refs/hangar/machine-move/preview", "HEAD"]));
        numbers(&base.path().join("home"), &a.to_string_lossy());
        assert!(git(&["rev-parse", "-q", "--verify", "refs/hangar/machine-move/preview"]), "a ref de outro pacote ficou");
    }

    #[test]
    fn secrets_and_local_databases_are_the_ignored_files_that_do_not_come_back() {
        for lost in [".env", ".env.local", "data/app.db", "dev.sqlite3", "certs/server.key"] { assert!(irreplaceable(lost), "{lost}"); }
        for back in ["node_modules/", "target/", "dist/", ".venv/"] { assert!(!irreplaceable(back), "{back}"); }
    }

    #[test]
    fn an_ignored_folder_with_a_local_database_does_not_come_back_either() {
        let (base, a) = repo();
        std::fs::write(a.join(".gitignore"), "data/\nnode_modules/\ncache/\n").unwrap();
        for file in ["data/app.db", "node_modules/pkg/test.pem", "cache/x.bin"] {
            std::fs::create_dir_all(a.join(file).parent().unwrap()).unwrap();
            std::fs::write(a.join(file), "x").unwrap();
        }
        let ignored = numbers(&base.path().join("home"), &a.to_string_lossy()).ignored;
        let keep = |path: &str| ignored.iter().find(|item| item.path == path).map(|item| item.keep);
        assert_eq!((keep("data/"), keep("node_modules/"), keep("cache/")), (Some(true), Some(false), Some(false)), "{ignored:?}");
    }

    /// O arquivo novo aparece com o tamanho, à parte do que o git ignora.
    #[test]
    fn new_files_are_listed_with_their_size() {
        let (base, a) = repo();
        std::fs::write(a.join(".gitignore"), ".env\n").unwrap();
        std::fs::write(a.join(".env"), "x").unwrap();
        let fresh = numbers(&base.path().join("home"), &a.to_string_lossy()).fresh;
        assert_eq!(fresh.iter().map(|item| (item.path.as_str(), item.bytes)).collect::<Vec<_>>(), [(".gitignore", 5), ("novo.txt", 5)]);
    }

    /// O texto que comprime muito não abre no pacote o espaço do tamanho dele no disco.
    #[test]
    fn a_new_file_weighs_what_it_takes_in_the_package() {
        let (base, a) = repo();
        std::fs::create_dir_all(a.join("dados")).unwrap();
        std::fs::write(a.join("dados/tabela.csv"), "0,0,0,0\n".repeat(50_000)).unwrap();
        let numbers = numbers(&base.path().join("home"), &a.to_string_lossy());
        let table = numbers.fresh.iter().find(|item| item.path == "dados/").unwrap();
        assert_eq!(table.bytes, 400_000);
        assert!(table.packed > 0 && table.packed < 40_000 && table.packed <= *numbers.bytes.as_ref().unwrap(), "{table:?}");
    }

    /// O que não se lê ou não cabe no pacote é dito antes, em vez de derrubar a mudança depois.
    #[cfg(unix)]
    #[test]
    fn an_item_that_cannot_be_packed_is_blocked_in_the_preview() {
        let (base, a) = repo();
        std::fs::write(a.join(".gitignore"), "logs/\nplanos/\n").unwrap();
        for file in ["logs/12:00:00.log", "planos/a.md"] {
            std::fs::create_dir_all(a.join(file).parent().unwrap()).unwrap();
            std::fs::write(a.join(file), "x").unwrap();
        }
        let ignored = numbers(&base.path().join("home"), &a.to_string_lossy()).ignored;
        assert_eq!(ignored.iter().map(|item| (item.path.as_str(), item.blocked)).collect::<Vec<_>>(), [("logs/", true), ("planos/", false)]);
    }

    /// O que pode ter senha e o que se refaz lá não vêm marcados; o tamanho vem para todos.
    #[test]
    fn each_ignored_item_says_why_it_would_not_go() {
        let (base, a) = repo();
        std::fs::write(a.join(".gitignore"), ".env\nplanos/\nnode_modules/\nconf/\nbuild/\n").unwrap();
        for file in [".env", "planos/a.md", "node_modules/pkg/.env", "conf/server.key", "build/release.key", "sub/build/a.o"] {
            std::fs::create_dir_all(a.join(file).parent().unwrap()).unwrap();
            std::fs::write(a.join(file), "xx").unwrap();
        }
        let ignored = numbers(&base.path().join("home"), &a.to_string_lossy()).ignored;
        let hint = |path: &str| ignored.iter().find(|item| item.path == path).map(|item| item.hint);
        assert_eq!((hint(".env"), hint("conf/")), (Some(Some("secret")), Some(Some("secret"))), "{ignored:?}");
        assert_eq!((hint("node_modules/"), hint("planos/")), (Some(Some("rebuilt")), Some(None)), "{ignored:?}");
        assert_eq!((hint("build/"), hint("sub/build/")), (Some(Some("secret")), Some(Some("rebuilt"))), "{ignored:?}");
        assert!(ignored.iter().all(|item| item.bytes == 2), "{ignored:?}");
    }

    #[test]
    fn only_a_linked_worktree_under_the_hangar_folder_is_deleted_after_the_move() {
        let home = tempfile::Builder::new().prefix("t7-").tempdir().unwrap();
        let tree = home.path().join(".hangar/worktrees/repo/feat");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), "gitdir: /x/repo/.git/worktrees/feat\n").unwrap();
        assert!(managed(home.path(), &tree.to_string_lossy()).is_some());
        let main = home.path().join("code/repo");
        std::fs::create_dir_all(main.join(".git")).unwrap();
        assert!(managed(home.path(), &main.to_string_lossy()).is_none(), "a pasta principal nunca");
        let inside = home.path().join(".hangar/worktrees/clone");
        std::fs::create_dir_all(inside.join(".git")).unwrap();
        assert!(managed(home.path(), &inside.to_string_lossy()).is_none(), "repositório que não é worktree ligada");
    }
}
