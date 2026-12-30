//! Lado que recebe a sessão (B): o registro, a reserva do nome, a abertura em tarefa própria que desfaz na ordem
//! inversa e a recuperação na subida. O que é do servidor (abrir, fechar, entregar, a conta) vem pelo `Receiver`.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::future::BoxFuture;
use hangar_archive_resume::portable;
use hangar_session_open_policy::{AgentProvider, OpenError, PermissionMode, Resolved, SessionOpenRequest, SessionSpec, Surface};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::git::{self, Imported};
use crate::manifest::{Conversation, Manifest};
use crate::record::{Failure, IncomingPhase, IncomingRecord, Store};
use crate::{KEEP_SECS, archive, now, record_error};

/// O que a abertura em B pede ao servidor. As funções sem futuro são de disco ou de processo e correm fora do
/// runtime; a abertura as chama por `spawn_blocking`.
pub trait Receiver: Send + Sync + 'static {
    fn home(&self) -> PathBuf;
    /// O nome está livre aqui: nenhuma sessão, abertura em curso nem outra mudança que chega (fora `id`).
    fn name_free(&self, name: &str, id: &str) -> Result<(), OpenError>;
    /// Clona `origin` em `dir` e devolve a raiz do repositório.
    fn clone_repo(&self, origin: &str, dir: &Path) -> Result<String, OpenError>;
    /// A sessão que a abertura vai pôr, decidida como na criação (a reserva da mudança `id` não conta).
    fn resolve(&self, request: &SessionOpenRequest, id: &str) -> Result<Resolved, OpenError>;
    /// A raiz das conversas do agente na conta resolvida.
    fn conversation_root(&self, spec: &SessionSpec) -> Result<PathBuf, OpenError>;
    /// Restauração e spec da sessão que a abertura pôs saem.
    fn forget_session(&self, name: &str, key: &str) -> Result<(), OpenError>;
    /// O id de conversa novo do fork do Pi.
    fn new_conversation_id(&self) -> String;
    /// A conversa que chega pode ter recebido memória privada na origem: o convidado daqui não a leva.
    fn keep_from_guests(&self, _name: &str, _key: &str, _conversation: Option<&str>) -> Result<(), OpenError> { Ok(()) }
    /// Abre pelo lançador único: `(chave, vida)`.
    fn open(&self, resolved: Resolved) -> BoxFuture<'_, Result<(String, Option<String>), OpenError>>;
    /// A recusa da abertura não garante que a sessão não nasceu.
    fn uncertain(&self, error: &OpenError) -> bool;
    /// A nota da mudança na conversa, antes da primeira mensagem.
    fn deliver_note<'a>(&'a self, name: &'a str, provider: AgentProvider, key: &'a str, note: String) -> BoxFuture<'a, Result<(), OpenError>>;
    /// Uma linha da fila de A; o erro é o código.
    fn deliver_text<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// A vida que tem o nome agora; `None`: não há quem diga.
    fn life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<Option<String>>>;
    /// Fecha a sessão só se ela ainda é esta vida.
    fn close_life<'a>(&'a self, name: &'a str, life: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// Fecha a sessão pelo nome.
    fn close_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// Diário de uso.
    fn report(&self, event: &'static str, session: &str, code: &str, reason: &'static str);
}

/// Toda leitura e gravação de registro de B passa por aqui: a abertura e as rotas mudam o mesmo arquivo.
static LOCK: Mutex<()> = Mutex::new(());

/// O que a oferta decidiu e a abertura usa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub provider: AgentProvider,
    pub surface: Surface,
    pub engine: Option<String>,
    pub origin: String,
    pub branch: Option<String>,
    /// O repositório que já está aqui; `None` = clonar em `clone_dir`.
    pub repo_root: Option<String>,
    pub clone_dir: Option<String>,
    pub cwd: String,
}

/// A sessão posta pela abertura: o spec (`key`) e, depois do lançador, a vida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub key: String,
    pub launched: bool,
    pub life: Option<String>,
}

/// O desfazer, gravado antes de cada efeito.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub git: Option<Imported>,
    pub conversation: Option<portable::Undo>,
    pub session: Option<Launch>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Received {
    pub sha256: String,
    pub bytes: u64,
    /// Compactado, em tantas partes na `parts_dir`; `None` = o `package.tar` cru.
    #[serde(default)]
    pub parts: Option<u32>,
}

/// O registro de B: o comum do crate e o que só o servidor sabe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Incoming {
    // Aninhado, sem `flatten`: com o `arbitrary_precision` do serde_json o número achatado não volta a f64.
    pub record: IncomingRecord,
    pub plan: Plan,
    #[serde(default)]
    pub package: Option<Received>,
    #[serde(default)]
    pub undo: Undo,
    #[serde(default)]
    pub target: Option<Value>,
    /// A mensagem da falha, junto da etapa e do código.
    #[serde(default)]
    pub detail: Option<String>,
    /// A abertura falhou sem saber se a sessão nasceu: fica em `opening`, nunca vira desfeita sozinha.
    #[serde(default)]
    pub uncertain: bool,
    /// A pasta em que esta mudança pôs a sessão, para a outra sessão da mesma pasta de lá entrar nela.
    #[serde(default)]
    pub folder: Option<Folder>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub cwd: String,
    /// `GitManifest::state` do pacote que a criou.
    pub state: String,
}

/// As pastas que `source` já trouxe para cá e continuam aqui.
pub fn folders_from<'a>(records: &'a [Incoming], source: &'a str) -> impl Iterator<Item = &'a Folder> {
    records.iter().filter(move |record| record.record.source == source && matches!(record.record.phase, IncomingPhase::Opened | IncomingPhase::Committed))
        .filter_map(|record| record.folder.as_ref()).filter(|folder| Path::new(&folder.cwd).exists())
}

/// A pasta que a outra sessão da mesma pasta trouxe, se ainda está na branch desta: a que ficou só com os arquivos
/// desmarcados está de HEAD solto, e a sessão perderia a branch nela.
pub fn joined_folder<'a>(records: &'a [Incoming], source: &'a str, state: &str, branch: Option<&str>) -> Option<&'a Folder> {
    folders_from(records, source).find(|folder| folder.state == state && git::branch_of(Path::new(&folder.cwd)).is_ok_and(|open| open.as_deref() == branch))
}

pub fn unknown(id: &str) -> OpenError { OpenError::new(404, "machine_move_unknown", format!("mudança {id} desconhecida aqui")) }

pub fn store(home: &Path) -> Store { Store::incoming(&crate::records_dir(home)) }

pub fn package_dir(home: &Path, id: &str) -> PathBuf { crate::cache_dir(home).join(id) }

/// As partes conferidas do pacote compactado, uma por arquivo (`archive::part_path`).
pub fn parts_dir(home: &Path, id: &str) -> PathBuf { package_dir(home, id).join("parts") }

pub fn lock() -> MutexGuard<'static, ()> { LOCK.lock().unwrap_or_else(PoisonError::into_inner) }

pub fn load(home: &Path, id: &str) -> Result<Option<Incoming>, OpenError> {
    let _guard = lock();
    store(home).load(id).map_err(record_error)
}

/// Lê, muda e grava sob a trava; a mudança que recusa não grava. `None` = o registro não existe.
pub fn change<T>(home: &Path, id: &str, f: impl FnOnce(&mut Incoming) -> Result<T, OpenError>) -> Result<Option<T>, OpenError> {
    let _guard = lock();
    let store = store(home);
    let Some(mut record) = store.load::<Incoming>(id).map_err(record_error)? else { return Ok(None) };
    let out = f(&mut record)?;
    store.save(id, &record).map_err(record_error)?;
    Ok(Some(out))
}

pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, OpenError> + Send + 'static) -> Result<T, OpenError> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| Err(OpenError::new(500, "machine_move_task_failed", "o trabalho em disco não terminou")))
}

pub fn advance(record: &mut Incoming, next: IncomingPhase) -> Result<(), OpenError> {
    record.record.advance(next, now()).map_err(record_error)
}

/// O que A lê: fase, plano, erro com etapa e o que não voltou, e a sessão aberta.
pub fn view(record: &Incoming) -> Value {
    let expires = matches!(record.record.phase, IncomingPhase::Offered | IncomingPhase::Received)
        .then(|| record.record.phase_at + crate::record::OFFER_TTL_SECS);
    json!({
        "id": record.record.id, "session": record.record.session, "source": record.record.source,
        "phase": record.record.phase, "phase_at": record.record.phase_at, "expires_at": expires,
        "cwd": record.plan.cwd, "repo": repo_view(&record.plan),
        "error": record.record.error, "detail": record.detail, "target": record.target, "uncertain": record.uncertain,
    })
}

fn repo_view(plan: &Plan) -> Value {
    match &plan.repo_root {
        Some(root) => json!({"root": root}),
        None => json!({"clone_dir": plan.clone_dir}),
    }
}

/// O nome está reservado por uma mudança que chega: oferta ou pacote dentro do prazo, ou abertura em curso.
/// `except`: a mudança que abre agora não esbarra na própria reserva.
pub fn reserves(home: &Path, name: &str, except: Option<&str>) -> bool {
    let records = match store(home).list::<Incoming>() {
        Ok(records) => records,
        Err(error) => {
            // A abertura de B confere o nome de novo antes de qualquer efeito: travar toda abertura daqui não ajuda.
            tracing::warn!(kind = error.code(), "registros de mudança que chega ilegíveis");
            return false;
        }
    };
    let records: Vec<Incoming> = records.into_iter()
        .filter_map(|record| record.inspect_err(|error| tracing::warn!(kind = error.code(), "registro de mudança que chega ilegível")).ok()).collect();
    reserving(&records, name, except, now())
}

pub fn reserving(records: &[Incoming], name: &str, except: Option<&str>, at: f64) -> bool {
    records.iter().any(|r| r.record.session == name && Some(r.record.id.as_str()) != except && match r.record.phase {
        IncomingPhase::Offered | IncomingPhase::Received => !r.record.expired(at),
        IncomingPhase::Opening => true,
        _ => false,
    })
}

/// O que a varredura fez sozinha e vai ao diário: `(sessão, id)` da aberta que A nunca confirmou.
pub type Aged = Vec<(String, String)>;

/// Tira as ofertas vencidas e os registros antigos já fechados, com o pacote deles; devolve os que ficam. A aberta
/// sem o `commit` de A há mais de `KEEP_SECS` vale como concluída: o pacote, a cópia velha da conversa e o
/// desfazer saem. Quem chama segura a trava.
pub fn sweep(home: &Path) -> (Vec<Incoming>, Aged) {
    let store = store(home);
    let at = now();
    let (mut kept, mut aged) = (Vec::new(), Vec::new());
    for mut record in store.list::<Incoming>().unwrap_or_default().into_iter().flatten() {
        if record.record.phase == IncomingPhase::Opened && at - record.record.phase_at >= KEEP_SECS && advance(&mut record, IncomingPhase::Committed).is_ok() {
            record.undo = Undo::default();
            let id = record.record.id.clone();
            match store.save(&id, &record) {
                Ok(()) => {
                    let _ = std::fs::remove_dir_all(package_dir(home, &id));
                    aged.push((record.record.session.clone(), id));
                }
                Err(error) => tracing::warn!(kind = error.code(), "mudança aberta sem commit não foi dada por concluída"),
            }
        }
        let old = matches!(record.record.phase, IncomingPhase::Committed | IncomingPhase::Undone) && at - record.record.phase_at >= KEEP_SECS;
        if !record.record.expired(at) && !old { kept.push(record); continue; }
        let id = record.record.id;
        let _ = std::fs::remove_dir_all(package_dir(home, &id));
        if let Err(error) = store.remove(&id) { tracing::warn!(kind = error.code(), "registro de mudança vencido não saiu"); }
    }
    (kept, aged)
}

/// A pasta nova da sessão: `<worktrees>/<repositório>/<branch>`, a primeira livre.
pub fn planned_cwd(home: &Path, repo: &str, stem: &str) -> Result<PathBuf, OpenError> {
    let location = hangar_workspace::worktree_settings::WorktreeSettings::load_at(&home.join(".hangar/worktree-settings.json"))
        .and_then(|settings| settings.location_path(home))
        .map_err(|_| OpenError::new(500, "machine_move_worktree_location", "a pasta das worktrees desta máquina está ilegível"))?;
    let base = location.join(repo);
    (1..100).map(|n| if n == 1 { base.join(stem) } else { base.join(format!("{stem}-{n}")) }).find(|path| !path.exists())
        .ok_or_else(|| OpenError::new(409, "machine_move_worktree_location", "não achei pasta livre para a worktree"))
}

pub fn stem(branch: Option<&str>, session: &str) -> String {
    let stem = hangar_session_open_policy::sanitize_session_name(branch.unwrap_or(session));
    if stem.is_empty() { "worktree".into() } else { stem }
}

struct Failed { stage: &'static str, error: OpenError }

fn at(stage: &'static str) -> impl FnOnce(OpenError) -> Failed { move |error| Failed { stage, error } }

/// Grava no registro, sob a trava; o registro que sumiu é erro da etapa.
pub fn note(home: &Path, id: &str, f: impl FnOnce(&mut Incoming)) -> Result<(), OpenError> {
    change(home, id, |record| { f(record); Ok(()) })?.ok_or_else(|| unknown(id))
}

pub async fn run_open(host: Arc<dyn Receiver>, id: String) {
    let home = host.home();
    let result = open_steps(&host, &home, &id).await;
    let (h, i) = (home.clone(), id.clone());
    let finished = match result {
        Ok(target) => blocking(move || note(&h, &i, |record| {
            if advance(record, IncomingPhase::Opened).is_ok() { record.target = Some(target); }
        })).await,
        Err(Failed { stage, error }) => {
            let uncertain = host.uncertain(&error);
            let (not_undone, alive) = undo_all(&host, &home, &id, uncertain, false).await;
            let uncertain = uncertain || alive;
            let code = error.code.unwrap_or("machine_move_failed");
            let session = load(&home, &id).ok().flatten().map(|r| r.record.session).unwrap_or_default();
            host.report("rust.machine_move_incoming_failed", &session, code, "mudança que chega desfeita");
            blocking(move || note(&h, &i, |record| failed(record, Failure { stage: stage.into(), code: code.into(), not_undone }, error.msg, uncertain))).await
        }
    };
    if let Err(error) = finished { tracing::error!(kind = error.code.unwrap_or("-"), "o fim da mudança que chega não foi gravado"); }
}

/// Extrai o pacote e lê o manifesto, conferindo que é desta mudança e que a conversa veio. O conteúdo já foi
/// conferido pelo sha256 na chegada, do pacote inteiro ou de cada parte; a soma das partes sai da própria extração.
fn unpack(home: &Path, record: &Incoming) -> Result<(PathBuf, Manifest), OpenError> {
    let id = &record.record.id;
    let dir = package_dir(home, id);
    let unpacked = dir.join("unpacked");
    // Sobra de uma tentativa que caiu: a extração exige pasta nova.
    let _ = std::fs::remove_dir_all(&unpacked);
    match record.package.as_ref().and_then(|package| Some((package.parts?, &package.sha256))) {
        Some((count, sha256)) => archive::unpack_parts(&parts_dir(home, id), count, sha256, &unpacked),
        None => archive::unpack(&dir.join("package.tar"), &unpacked),
    }.map_err(|e| OpenError::new(422, e.code(), e.to_string()))?;
    let raw = std::fs::read(unpacked.join(crate::PACKAGE_MANIFEST)).map_err(|_| OpenError::new(422, "machine_move_manifest_invalid", "o pacote não traz o manifesto"))?;
    let manifest = Manifest::parse(&raw).map_err(|e| OpenError::new(422, e.code(), e.to_string()))?;
    if manifest.id != *id || manifest.session.name != record.record.session || manifest.session.provider != record.plan.provider {
        return Err(OpenError::new(422, "machine_move_manifest_mismatch", "o pacote é de outra mudança"));
    }
    crate::extra::arrived(&unpacked, &manifest.files)?;
    if let Conversation::Native { files, .. } = &manifest.conversation {
        for file in files {
            // Só um caminho comum dentro da pasta da conversa: `..`, absoluto, `\\` e `:` sairiam dela no `place`.
            let inside = file.path.strip_prefix(&format!("{}/", crate::PACKAGE_CONVERSATION)).and_then(archive::relative)
                .is_some_and(|rest| !rest.as_os_str().is_empty());
            let ok = inside && unpacked.join(&file.path).is_file();
            if !ok { return Err(OpenError::new(422, "machine_move_conversation_corrupt", format!("{} não confere com o manifesto", file.path))); }
        }
    }
    Ok((unpacked, manifest))
}

async fn open_steps(host: &Arc<dyn Receiver>, home: &Path, id: &str) -> Result<Value, Failed> {
    let (h, i) = (home.to_owned(), id.to_owned());
    let record = blocking(move || load(&h, &i)?.ok_or_else(|| unknown(&i))).await.map_err(at("package"))?;
    let name = record.record.session.clone();

    let (h, r) = (home.to_owned(), record.clone());
    let (unpacked, manifest) = blocking(move || unpack(&h, &r)).await.map_err(at("package"))?;

    let root = match record.plan.repo_root.clone() {
        Some(root) => root,
        None => {
            let (origin, dir, host2) = (record.plan.origin.clone(), record.plan.clone_dir.clone().unwrap_or_default(), host.clone());
            let root = blocking(move || host2.clone_repo(&origin, Path::new(&dir))).await.map_err(at("clone"))?;
            let (h, i, saved) = (home.to_owned(), id.to_owned(), root.clone());
            blocking(move || note(&h, &i, |record| record.plan.repo_root = Some(saved))).await.map_err(at("clone"))?;
            root
        }
    };

    let (host2, n, i) = (host.clone(), name.clone(), id.to_owned());
    blocking(move || host2.name_free(&n, &i)).await.map_err(at("name"))?;

    // A outra sessão desta pasta já a trouxe, no mesmo estado: as duas seguem na mesma, e o git não é importado de novo.
    let (h, source, state, branch) = (home.to_owned(), record.record.source.clone(), manifest.git.state.clone(), manifest.git.branch.clone());
    let joined = blocking(move || {
        let _guard = lock();
        let records: Vec<Incoming> = store(&h).list::<Incoming>().map_err(record_error)?.into_iter().flatten().collect();
        Ok(state.and_then(|state| joined_folder(&records, &source, &state, branch.as_deref())).map(|folder| folder.cwd.clone()))
    }).await.map_err(at("git"))?;
    if joined.is_none() && !manifest.there.is_empty() {
        return Err(at("files")(OpenError::new(409, "machine_move_files_unlisted", "a pasta que já tinha os arquivos escolhidos mudou nesta máquina; mude a sessão de novo")));
    }

    // A pasta planejada pode ter sido ocupada desde a oferta: a primeira livre ao lado.
    let mut cwd = PathBuf::from(joined.as_ref().unwrap_or(&record.plan.cwd));
    if joined.is_none() && cwd.exists() {
        let folder = cwd.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (h, s) = (home.to_owned(), stem(record.plan.branch.as_deref(), &name));
        cwd = blocking(move || planned_cwd(&h, &folder, &s)).await.map_err(at("git"))?;
        // omp e Kimi só retomam a conversa inteira na mesma pasta: ocupada entre a renovação e a abertura, recusa.
        let native = |there: &Path| crate::mode::mode(record.plan.provider, Path::new(&manifest.source.cwd), there) == crate::mode::ConversationMode::Native;
        if matches!(manifest.conversation, Conversation::Native { .. }) && !native(&cwd) {
            return Err(at("git")(OpenError::new(409, "machine_move_folder_taken", format!("a pasta {} desta máquina foi ocupada; a conversa não iria inteira", record.plan.cwd))));
        }
    }
    let native = matches!(manifest.conversation, Conversation::Native { .. });
    let cwd_text = cwd.to_string_lossy().into_owned();
    let (h, i, git_manifest, from, dest, text, repo) = (home.to_owned(), id.to_owned(), manifest.git.clone(), unpacked.clone(), cwd.clone(), cwd_text.clone(), PathBuf::from(&root));
    let already_here = joined.is_some();
    blocking(move || {
        // O desfazer vai ao disco antes de cada efeito do import.
        let mut save = |done: &Imported| note(&h, &i, |record| record.undo.git = Some(done.clone()))
            .map_err(|e| git::GitError::new(git::FAILED, e.msg));
        if !already_here {
            git::import(&repo, &from.join(crate::PACKAGE_BUNDLE), &git_manifest, &dest, &mut save).map(drop)
                .map_err(|e| OpenError::new(409, e.code, e.detail).with_params(json!({"nao_desfeito": e.not_undone})))?;
        }
        note(&h, &i, |record| record.folder = git_manifest.state.map(|state| Folder { cwd: text, state }))
    }).await.map_err(at("git"))?;

    let (from, dest, files, items) = (unpacked.clone(), cwd.clone(), manifest.files.clone(), manifest.items.clone());
    let files_left = blocking(move || {
        let failed = |error: String| OpenError::new(500, "machine_move_files_io", format!("os arquivos fora do git não foram postos: {error}"));
        // Antes de eles chegarem: nenhum aparece como arquivo novo nem por um instante.
        git::ignore_here(&dest, &items, &files).map_err(|error| failed(error.detail))?;
        crate::extra::place(&from, &dest, &files).map_err(|error| failed(error.to_string()))
    }).await.map_err(at("files"))?;
    if !files_left.is_empty() { tracing::warn!(id, count = files_left.len(), "atalhos que este sistema não cria ficaram de fora da mudança"); }

    // Sem modo gravado, a do OpenCode perguntava na origem: aqui ela não pode cair no padrão da máquina.
    let permission = manifest.session.permission.clone()
        .or_else(|| (record.plan.provider == AgentProvider::OpenCode).then(|| PermissionMode::Manual.name().to_owned()));
    let request = SessionOpenRequest {
        name: Some(name.clone()), cwd: cwd_text.clone(), provider: Some(record.plan.provider.name().into()),
        engine: manifest.session.engine.clone(), model: manifest.session.model.clone(), effort: manifest.session.effort.clone(),
        permission_mode: permission, headless: Some(manifest.session.surface == Surface::Headless),
        resume_existing: native, ..Default::default()
    };
    let (host2, i) = (host.clone(), id.to_owned());
    let mut resolved = blocking(move || host2.resolve(&request, &i)).await.map_err(at("resolve"))?;
    let key = resolved.spec.key.clone();
    let (h, i, k) = (home.to_owned(), id.to_owned(), key.clone());
    blocking(move || note(&h, &i, |record| record.undo.session = Some(Launch { key: k, launched: false, life: None }))).await.map_err(at("resolve"))?;

    let placed = match &manifest.conversation {
        Conversation::Native { files, .. } => {
            let (host2, spec, h, i, cw) = (host.clone(), resolved.spec.clone(), home.to_owned(), id.to_owned(), cwd_text.clone());
            let names: Vec<String> = files.iter().filter_map(|f| f.path.strip_prefix(&format!("{}/", crate::PACKAGE_CONVERSATION)).map(str::to_owned)).collect();
            let from = unpacked.join(crate::PACKAGE_CONVERSATION);
            let placed = blocking(move || {
                let root = host2.conversation_root(&spec)?;
                let placed = portable::place(spec.provider, &from, &names, &root, &cw)?;
                note(&h, &i, |record| record.undo.conversation = Some(placed.undo.clone()))?;
                Ok(placed)
            }).await.map_err(at("conversation"))?;
            Some(placed)
        }
        Conversation::Summary { .. } => None,
    };
    let (resume, fork) = placed.as_ref().map(|placed| how_to_resume(placed, || host.new_conversation_id())).unwrap_or_default();
    // A sessão segue o id novo do fork do Pi; nos outros, o da conversa posta.
    let session_id = fork.as_ref().map(|(_, id)| id.clone()).or_else(|| resume.clone());
    (resolved.resume, resolved.fork) = (resume, fork);
    let (host2, n, k, s) = (host.clone(), name.clone(), key.clone(), session_id.clone());
    blocking(move || host2.keep_from_guests(&n, &k, s.as_deref())).await.map_err(at("privacy"))?;

    let (key, life) = host.open(resolved).await.map_err(at("open"))?;
    let (h, i, life) = (home.to_owned(), id.to_owned(), life);
    blocking(move || note(&h, &i, |record| if let Some(session) = record.undo.session.as_mut() { session.launched = true; session.life = life; })).await.map_err(at("open"))?;

    // A conversa cita a pasta de antes: a nota diz qual vale agora; no resumo ela leva as mensagens.
    let summary = match &manifest.conversation { Conversation::Summary { text } => Some(text.as_str()), Conversation::Native { .. } => None };
    if summary.is_some() || manifest.source.cwd != cwd_text {
        let envelope = hangar_conversation_transfer::render_machine_move_note(id, &record.record.source, &manifest.source.cwd, &cwd_text, summary);
        host.deliver_note(&name, record.plan.provider, &key, envelope).await.map_err(at("envelope"))?;
    }

    // A fila que esperava em A entra aqui na mesma ordem.
    for text in manifest.queue.iter().filter_map(|row| row["text"].as_str()) {
        host.deliver_text(&name, text).await
            .map_err(|code| Failed { stage: "queue", error: OpenError::new(500, "machine_move_queue_failed", format!("uma mensagem da fila não entrou: {code}")) })?;
    }

    Ok(json!({"session": name, "key": key, "cwd": cwd_text, "conversation": if native { "native" } else { "summary" },
        "session_id": session_id, "files_left": files_left}))
}

/// Retomada pelo id da conversa posta, ou (Pi noutra pasta) o fork dela num id novo: `(resume, (arquivo, id))`.
fn how_to_resume(placed: &portable::Placed, new_id: impl FnOnce() -> String) -> (Option<String>, Option<(String, String)>) {
    if placed.fork { (None, Some((placed.transcript.to_string_lossy().into_owned(), new_id()))) } else { (Some(placed.session_id.clone()), None) }
}

/// Fecha pelo nome só quem esta mudança comprovadamente subiu: com a vida gravada, ou lançada. Na subida, a
/// abertura que caiu no meio pode ter lançado sem gravar.
fn closes_by_name(session: &Launch, phase: IncomingPhase, recovering: bool) -> bool {
    session.launched || (recovering && phase == IncomingPhase::Opening)
}

/// O fim da abertura que falhou. Incerta (a sessão pode ter nascido), fica em `opening`: A nunca a lê como desfeita.
fn failed(record: &mut Incoming, failure: Failure, detail: String, uncertain: bool) {
    if uncertain {
        record.uncertain = true;
    } else if advance(record, IncomingPhase::Undone).is_err() {
        return;
    }
    record.uncertain = uncertain;
    record.record.error = Some(failure);
    record.detail = Some(detail);
}

/// Desfaz na ordem inversa e devolve o que não voltou, e se a sessão pode ter ficado viva aqui: aí nada saiu
/// debaixo dela, e a abertura fica incerta (A nunca a lê como desfeita e não reabre a dele).
async fn undo_all(host: &Arc<dyn Receiver>, home: &Path, id: &str, uncertain: bool, recovering: bool) -> (Vec<String>, bool) {
    let Ok(Some(record)) = load(home, id) else { return (vec![format!("registro {id} ilegível: nada foi desfeito")], false) };
    let name = record.record.session.clone();
    let mut left = Vec::new();
    if let Some(session) = &record.undo.session {
        if uncertain {
            return (vec![format!("a sessão {name} pode ter nascido: a pasta e a conversa ficaram")], true);
        }
        let launched = closes_by_name(session, record.record.phase, recovering);
        // Na subida a vida gravada pode faltar: vale a de agora, se houver sessão com o nome.
        let closed = match &session.life {
            Some(life) => host.close_life(&name, life).await,
            None if launched => match host.life(&name).await {
                Some(Some(life)) => host.close_life(&name, &life).await,
                Some(None) => Ok(()),
                // Sem quem diga a vida: fecha pelo nome, que a abertura desta mudança segura.
                None => host.close_name(&name).await,
            },
            None => Ok(()),
        };
        if let Err(error) = closed {
            return (vec![format!("a sessão {name} não fechou ({error}): a pasta e a conversa ficaram")], true);
        }
        let (host2, n, k) = (host.clone(), name.clone(), session.key.clone());
        let forgotten = blocking(move || host2.forget_session(&n, &k)).await;
        if let Err(error) = forgotten { left.push(format!("spec {}: {}", session.key, error.msg)); }
    }
    let (undo, home, id) = (record.undo.clone(), home.to_owned(), id.to_owned());
    let rest = blocking(move || {
        let mut left = undo.conversation.as_ref().map(portable::Undo::run).unwrap_or_default();
        if let Some(imported) = &undo.git && let Err(error) = git::undo(imported) { left.extend(error.not_undone); }
        // O que não voltou fica no registro para a próxima tentativa, e a cópia velha da conversa, no pacote.
        if left.is_empty() {
            let _ = std::fs::remove_dir_all(package_dir(&home, &id));
            note(&home, &id, |record| record.undo = Undo::default())?;
        }
        Ok(left)
    }).await;
    left.extend(rest.unwrap_or_else(|error| vec![error.msg]));
    (left, false)
}

/// Subida do servidor, antes do restore: oferta vencida sai, abertura que caiu no meio é desfeita.
/// `opened` nunca se conclui sozinho: espera o `commit` de A.
pub async fn recover(host: Arc<dyn Receiver>) {
    let home = host.home();
    let h = home.clone();
    let (kept, aged) = blocking(move || { let _guard = lock(); Ok(sweep(&h)) }).await.unwrap_or_default();
    for (session, _) in &aged {
        host.report("rust.machine_move_commit_assumed", session, "machine_move_commit_assumed", "mudança aberta sem a confirmação da origem há uma semana: dada por concluída");
    }
    let opening = kept.into_iter().filter(|r| r.record.phase == IncomingPhase::Opening);
    for record in opening {
        let id = record.record.id;
        // Incerta só se desfaz quando a sessão de fato não existe aqui: aí nada sai debaixo dela.
        if record.uncertain {
            let (host2, n, i) = (host.clone(), record.record.session.clone(), id.clone());
            if blocking(move || host2.name_free(&n, &i)).await.is_err() { continue; }
        }
        let (not_undone, alive) = undo_all(&host, &home, &id, false, true).await;
        let (h, i) = (home.clone(), id.clone());
        let failure = Failure { stage: "recovery".into(), code: "machine_move_interrupted".into(), not_undone };
        let written = blocking(move || note(&h, &i, |record| failed(record, failure, "o servidor reiniciou no meio da abertura".into(), alive))).await;
        if let Err(error) = written { tracing::error!(kind = error.code.unwrap_or("-"), "a mudança interrompida não foi gravada como desfeita"); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O caminho da conversa no manifesto que sai da pasta dela não chega ao `place`, mesmo apontando um arquivo
    /// que existe no pacote.
    #[test]
    fn a_conversation_path_that_leaves_its_folder_is_refused() {
        use crate::manifest::{ConversationFile, FORMAT, SessionManifest, SourceManifest};
        let home = tempfile::Builder::new().prefix("t6-").tempdir().unwrap();
        let rec = record("m1", "s", IncomingPhase::Opening, 1.0);
        let dir = package_dir(home.path(), "m1");
        std::fs::create_dir_all(&dir).unwrap();
        for bad in ["conversation/../evil", "conversation//evil", "conversation/a\\..\\..\\evil", "conversation/c:evil"] {
            let manifest = Manifest {
                format: FORMAT, id: "m1".into(),
                session: SessionManifest { name: "s".into(), provider: AgentProvider::Claude, surface: Surface::Terminal, model: None, effort: None,
                    permission: None, engine: None },
                git: crate::git::GitManifest { id: "m1".into(), branch: None, tip: "a".repeat(40), index: "a".repeat(40), worktree: "a".repeat(40),
                    origin: "o".into(), bundle_sha256: String::new(), bytes: 0, state: None },
                conversation: Conversation::Native { session_id: "c".into(), files: vec![ConversationFile { path: bad.into(), sha256: String::new(), bytes: 0 }] },
                queue: Vec::new(), files: Vec::new(), items: Vec::new(), there: Vec::new(),
                source: SourceManifest { machine: "a".into(), os: "linux".into(), cwd: "/x".into() },
            };
            let raw = dir.join("manifest.json");
            std::fs::write(&raw, manifest.to_json()).unwrap();
            let evil = dir.join("evil");
            std::fs::write(&evil, b"x").unwrap();
            // A pasta da conversa existe no pacote: `..` a partir dela acha o arquivo de fora.
            archive::pack(&dir.join("package.tar"), &[(crate::PACKAGE_MANIFEST, raw.as_path()), ("evil", evil.as_path()),
                ("conversation/ok.jsonl", evil.as_path())]).unwrap();
            let error = unpack(home.path(), &rec).expect_err(bad);
            assert_eq!(error.code, Some("machine_move_conversation_corrupt"), "{bad}");
        }
    }

    fn record(id: &str, name: &str, phase: IncomingPhase, at: f64) -> Incoming {
        let mut record = IncomingRecord::new(id, name, "casa", at);
        record.phase = phase;
        Incoming { record, plan: Plan { provider: AgentProvider::Claude, surface: Surface::Terminal, engine: None, origin: "o".into(), branch: None,
            repo_root: None, clone_dir: None, cwd: "/x".into() }, package: None, undo: Undo::default(), target: None, detail: None, uncertain: false, folder: None }
    }

    /// Pi noutra pasta abre pelo fork do arquivo posto, com id novo; os outros retomam o id da conversa.
    #[test]
    fn the_pi_from_another_folder_forks_into_a_new_id() {
        let placed = |fork| portable::Placed { session_id: "old".into(), transcript: PathBuf::from("/s/--a--/t_old.jsonl"), fork,
            undo: portable::Undo::default() };
        assert_eq!(how_to_resume(&placed(true), || "new".into()), (None, Some(("/s/--a--/t_old.jsonl".into(), "new".into()))));
        assert_eq!(how_to_resume(&placed(false), || unreachable!()), (Some("old".into()), None));
    }

    /// Abertura incerta nunca vira desfeita: A leria "undone" e reabriria a sessão que pode ter nascido aqui.
    #[test]
    fn an_uncertain_open_stays_opening_and_says_so() {
        let failure = || Failure { stage: "open".into(), code: "session_open_uncertain".into(), not_undone: Vec::new() };
        let mut uncertain = record("m1", "s", IncomingPhase::Opening, 1.0);
        failed(&mut uncertain, failure(), "talvez".into(), true);
        assert_eq!((uncertain.record.phase, uncertain.uncertain), (IncomingPhase::Opening, true));
        assert_eq!(view(&uncertain)["uncertain"], true);
        let mut sure = record("m1", "s", IncomingPhase::Opening, 1.0);
        failed(&mut sure, failure(), "não".into(), false);
        assert_eq!(sure.record.phase, IncomingPhase::Undone);
    }

    /// Fora da subida, só a sessão que esta mudança lançou é fechada pelo nome.
    #[test]
    fn only_a_launched_session_is_closed_by_name_outside_the_startup() {
        let unlaunched = Launch { key: "k".into(), launched: false, life: None };
        assert!(!closes_by_name(&unlaunched, IncomingPhase::Opening, false), "outra sessão pode ter o nome");
        assert!(closes_by_name(&unlaunched, IncomingPhase::Opening, true));
        assert!(closes_by_name(&Launch { launched: true, ..unlaunched }, IncomingPhase::Opening, false));
    }
}
