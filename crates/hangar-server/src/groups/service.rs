//! Aplica os planos de `local.rs` sob um lock por processo, restaurando o estado anterior quando
//! a escrita falha no meio. Só disco: nada aqui fala com outra máquina nem entrega recado.
use super::local::{self, JoinInput, JoinRefusal, Snapshot};
use super::model::{GroupTag, Sidecar};
use super::store::{PairDir, StoreError};
use std::collections::{BTreeMap, HashSet, hash_map::RandomState};
use std::future::Future;
use std::hash::{BuildHasher, Hasher};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::Mutex;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrqPhase { Live, Ended, NotStarted, Unknown }

/// Fatos da orquestração lidos no cofre da máquina.
pub trait OrqFacts: Send + Sync {
    /// Falha em descobrir = `Unknown`.
    fn phase<'a>(&'a self, gid: &'a str) -> BoxFuture<'a, OrqPhase>;
    fn promote<'a>(&'a self, name: &'a str, gid: &'a str) -> BoxFuture<'a, Result<(), PromoteError>>;
}

/// A falta de identidade conserva o grupo; conflito desfaz a associação recém-criada.
#[derive(Debug, PartialEq, Eq)]
pub enum PromoteError {
    IdentityUnavailable(String),
    Conflict(String),
    ConflictWithRemaining { message: String, names: Vec<String> },
    /// Código do motivo (prazo, 5xx, rota ausente).
    Unavailable(String),
}

#[derive(Debug)]
pub enum GroupError { Refused(JoinRefusal), Orq(PromoteError), Store(StoreError) }
impl From<StoreError> for GroupError { fn from(e: StoreError) -> Self { GroupError::Store(e) } }
impl std::fmt::Display for GroupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GroupError::Refused(r) => write!(f, "refused: {r:?}"),
            GroupError::Orq(e) => write!(f, "orq: {e:?}"),
            GroupError::Store(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for GroupError {}

pub struct JoinOwned {
    pub name: String,
    pub others: Vec<String>,
    pub task: String,
    pub replace_task: bool,
    pub harness: BTreeMap<String, String>,
    pub orq: bool,
    /// Endereços (`alias::sessao`) dos pares externos: os remotos que não são máquina própria.
    pub outside: HashSet<String>,
    /// `others` são filhas de `name` (`JoinInput::linked`).
    pub linked: bool,
}

pub struct JoinOutcome {
    pub members: Vec<String>,
    pub gid: String,
    pub task: String,
    pub orq: bool,
    /// Membros locais que estavam soltos: só eles recebem o protocolo.
    pub newcomers: Vec<String>,
    pub before: Snapshot,
    pub promotion_warning: Option<String>,
}

pub struct GroupService {
    dir: Arc<PairDir>,
    lock: Arc<Mutex<()>>,
    orq: Arc<dyn OrqFacts>,
    server_id: std::sync::RwLock<String>,
    /// Avisa a lista de que o disco do grupo mudou: sem isso ela só relê no prazo da descoberta.
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Falha que só vira faxina (contrato não herdado, `orq` sozinho que não saiu) vai ao diário exportável.
    diary: Option<crate::diag::DiagClient>,
}

impl GroupService {
    pub fn new(dir: PairDir, orq: Arc<dyn OrqFacts>, server_id: String) -> Self {
        Self { dir: Arc::new(dir), lock: Arc::new(Mutex::new(())), orq, server_id: std::sync::RwLock::new(server_id), on_change: None, diary: None }
    }

    pub fn with_diary(mut self, diary: crate::diag::DiagClient) -> Self {
        self.diary = Some(diary);
        self
    }

    fn report(&self, event: &'static str, name: &str, code: &str, reason: &'static str) {
        if let Some(diary) = &self.diary { diary.report(event, name, code, reason); }
    }

    pub fn with_change_hook(mut self, hook: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.on_change = Some(hook);
        self
    }

    /// Toda escrita de sidecar chama isto depois de gravar, inclusive as de grupo entre máquinas
    /// (`PUT` da dona, fila): a lista só reemite a dona nova (`pair_owner`) se for avisada.
    pub(crate) fn changed(&self) {
        if let Some(hook) = &self.on_change { hook() }
    }

    /// O nome ainda tem grupo no disco (ilegível conta como tem): a criação recusa em vez de nascer nele.
    pub fn has_sidecar(&self, name: &str) -> bool { self.dir.sidecar(name).map_or(true, |s| s.is_some()) }

    pub fn server_id(&self) -> String { self.server_id.read().unwrap_or_else(|e| e.into_inner()).clone() }
    pub fn set_server_id(&self, id: String) { *self.server_id.write().unwrap_or_else(|e| e.into_inner()) = id; }

    /// Sidecar de `name` sem o lock, como o `PairLink.get`: leitura de quem só consulta.
    pub async fn link(&self, name: &str) -> Result<Option<Sidecar>, GroupError> {
        let (dir, name) = (self.dir.clone(), name.to_owned());
        blocking(move || reader(&dir)(&name)).await
    }

    /// [`GroupService::link`] sem tratar sidecar ilegível ou `fed` torto como ausente: quem recusa na dúvida
    /// recebe o erro ([`PairDir::sidecar_strict`]).
    pub async fn link_strict(&self, name: &str) -> Result<Option<Sidecar>, GroupError> {
        let (dir, name) = (self.dir.clone(), name.to_owned());
        Ok(blocking(move || dir.sidecar_strict(&name)).await??)
    }

    /// Todos os sidecars válidos (stem, sidecar), sem o lock: leitura de quem só consulta.
    pub async fn sidecars(&self) -> Result<Vec<(String, Sidecar)>, GroupError> {
        let dir = self.dir.clone();
        Ok(blocking(move || dir.sidecars()).await??)
    }

    pub fn contract_path(&self, gid: &str) -> std::path::PathBuf { self.dir.contract_path(gid) }

    /// Contratos de `gid` para o arquivo (a pasta que só este `PairDir` conhece). Faxina: fora do lock.
    pub async fn archive_contracts(&self, gid: &str) -> Result<(), GroupError> {
        let (dir, gid) = (self.dir.clone(), gid.to_owned());
        blocking(move || dir.archive_contracts(&gid)).await
    }

    /// O `PairDir` deste serviço, para quem grava sob o `locked` dele (grupo entre máquinas).
    pub(crate) fn dir(&self) -> Arc<PairDir> { self.dir.clone() }

    /// A pasta `.hangar-pair`, onde o Python também guarda `external_pairs.json`.
    pub fn pair_root(&self) -> &std::path::Path { self.dir.root() }

    pub async fn join(&self, input: JoinOwned) -> Result<JoinOutcome, GroupError> { self.join_as(input, false).await }

    /// `join` de `others` já abertas como filhas ligadas de `name`, recusando, sob o mesmo lock, filha de outro
    /// pai e ancestral de `name` (`local::adoption_refusal`).
    pub async fn adopt(&self, input: JoinOwned) -> Result<JoinOutcome, GroupError> { self.join_as(input, true).await }

    async fn join_as(&self, input: JoinOwned, adopt: bool) -> Result<JoinOutcome, GroupError> {
        let _guard = self.lock.lock().await;
        let dir = self.dir.clone();
        let name = input.name.clone();
        let (plan, unmerged) = blocking(move || -> Result<(local::JoinPlan, Vec<String>), GroupError> {
            let read = reader(&dir);
            if adopt && let Some(refused) = local::adoption_refusal(&|n: &str| dir.sidecar(n), &input.name, &input.others)? {
                return Err(GroupError::Refused(refused));
            }
            let outside = |p: &str| input.outside.contains(p);
            let join = JoinInput { name: &input.name, others: &input.others, task: &input.task, replace_task: input.replace_task,
                harness: &input.harness, orq: input.orq, outside: &outside, linked: input.linked };
            let plan = local::plan_join(&read, &join, &fresh_gid).map_err(GroupError::Refused)?;
            let unmerged = plan.merged.iter().filter(|loser| !dir.merge_contract(loser, &plan.gid)).cloned().collect();
            if let Err(e) = apply(&dir, &[], &plan.writes, "join") {
                restore_logged(&dir, &plan.before);
                return Err(e.into());
            }
            Ok((plan, unmerged))
        }).await??;
        for loser in &unmerged {
            self.report("rust.groups_contract_merge_failed", loser, "groups_contract_merge_failed", "a fusão não herdou o contrato do grupo absorvido");
        }
        // Promover sob o mesmo lock: um join concorrente não enxerga o grupo meio configurado.
        let mut promotion_warning = None;
        if plan.orq && plan.new_gid && let Err(failed) = self.orq.promote(&name, &plan.gid).await {
            match failed {
                PromoteError::IdentityUnavailable(message) => {
                    self.report("rust.groups_promotion_without_identity", &name, "erro_orq_promocao_sem_identidade", "o grupo ficou, mas o time não foi promovido");
                    promotion_warning = Some(message);
                }
                PromoteError::Conflict(message) => {
                    let (dir, before) = (self.dir.clone(), plan.before.clone());
                    let failures = blocking(move || restore_members(&dir, &before)).await?;
                    self.changed();
                    if failures.is_empty() { return Err(GroupError::Orq(PromoteError::Conflict(message))); }
                    let names = failures.into_iter().map(|(name, _)| {
                        self.report("rust.groups_promotion_undo_failed", &name, "groups_store_failed", "o membro não voltou ao estado anterior depois da promoção recusada");
                        name
                    }).collect();
                    return Err(GroupError::Orq(PromoteError::ConflictWithRemaining { message, names }));
                }
                failed => {
                    let restored = self.restore_blocking(plan.before.clone()).await;
                    self.changed();
                    restored?;
                    return Err(GroupError::Orq(failed));
                }
            }
        }
        self.changed();
        let newcomers = plan.members.iter().filter(|m| matches!(plan.before.get(*m), Some(None))).cloned().collect();
        Ok(JoinOutcome { members: plan.members, gid: plan.gid, task: plan.task, orq: plan.orq, newcomers, before: plan.before, promotion_warning })
    }

    /// Devolve os ex-companheiros. O contrato é arquivado depois de soltar o lock: faxina não
    /// desfaz uma saída que já valeu.
    /// `why`: a rotina que pediu a saída (varredura, rota, fechamento), para o log de exclusão.
    pub async fn leave(&self, name: &str, why: &'static str) -> Result<Vec<String>, GroupError> {
        self.leave_with(name, &*self.orq, why).await
    }

    /// `leave` com a fase do `orq` de outra fonte: a que o Python mandou no pedido, sem pergunta de volta.
    pub async fn leave_with(&self, name: &str, orq: &dyn OrqFacts, why: &'static str) -> Result<Vec<String>, GroupError> {
        let (peers, archive, wrote) = {
            let _guard = self.lock.lock().await;
            let dir = self.dir.clone();
            let owner = name.to_owned();
            // A fase só interessa a sidecar `orq`; `Live` e `Unknown` contam como viva.
            let read = blocking({ let (dir, owner) = (dir.clone(), owner.clone()); move || dir.sidecar(&owner) }).await?;
            let link = read.unwrap_or_else(|error| {
                tracing::warn!(code = "groups_sidecar_unreadable", name, error = &error as &dyn std::error::Error, "groups: sidecar ilegível ao sair, tratado como sem grupo");
                // Existe e não se lê não é "sem grupo" para quem investiga: vai ao diário, como no Python.
                self.report("rust.grupos_sidecar_ilegivel", name, "groups_sidecar_unreadable", "sidecar de grupo ilegível ao sair; tratado como sem grupo");
                None
            });
            let alive = match link {
                Some(s) if s.orq => matches!(orq.phase(&s.gid).await, OrqPhase::Live | OrqPhase::Unknown),
                _ => false,
            };
            blocking(move || -> Result<(Vec<String>, Option<String>, bool), GroupError> {
                let Some(plan) = local::plan_leave(&reader(&dir), &owner, alive) else { return Ok((Vec::new(), None, false)) };
                if let Err(e) = apply(&dir, &plan.clears, &plan.writes, why) {
                    restore_logged(&dir, &plan.before);
                    return Err(GroupError::from(e));
                }
                Ok((plan.ex_peers, plan.archive, true))
            }).await??
        };
        if wrote { self.changed(); }
        if let Some(gid) = archive {
            let dir = self.dir.clone();
            blocking(move || dir.archive_contracts(&gid)).await?;
        }
        Ok(peers)
    }

    /// Grupo `orq` de um membro só vive enquanto a execução dele vive (`pair.dissolve_lone_orq`):
    /// acabada, ou nunca iniciada depois de `grace` sem escrita, o sidecar sai e o contrato vai para
    /// o arquivo. Devolve os stems dissolvidos. Falha numa sidecar vai ao diário e não para as outras.
    pub async fn dissolve_lone_orq(&self, grace: std::time::Duration) -> Result<Vec<String>, GroupError> {
        let mut dissolved = Vec::new();
        {
            let _guard = self.lock.lock().await;
            let dir = self.dir.clone();
            let lone = blocking(move || dir.sidecars()).await??;
            for (stem, sidecar) in lone.into_iter().filter(|(_, s)| s.peers.is_empty() && s.orq) {
                let phase = self.orq.phase(&sidecar.gid).await;
                let (d, s) = (self.dir.clone(), stem.clone());
                let Ok(Ok(modified)) = blocking(move || d.sidecar_modified(&s)).await else { continue };
                // Relógio atrás do arquivo conta como recém-escrito.
                let young = std::time::SystemTime::now().duration_since(modified).unwrap_or_default() < grace;
                if matches!(phase, OrqPhase::Live | OrqPhase::Unknown) || (phase == OrqPhase::NotStarted && young) { continue; }
                let (d, s) = (self.dir.clone(), stem.clone());
                match blocking(move || d.clear_sidecar(&s, "lone_orq_dissolved")).await? {
                    Ok(()) => dissolved.push((stem, sidecar.gid)),
                    Err(error) => {
                        tracing::warn!(code = "groups_lone_orq_clear_failed", name = %stem, error = &error as &dyn std::error::Error, "groups: o grupo orq sozinho não foi dissolvido");
                        self.report("rust.groups_lone_orq_clear_failed", &stem, "groups_lone_orq_clear_failed", "o grupo orq sozinho não foi dissolvido");
                    }
                }
            }
        }
        if !dissolved.is_empty() { self.changed(); }
        // Arquivar é faxina depois do lock, como na saída.
        let mut names = Vec::new();
        for (stem, gid) in dissolved {
            let dir = self.dir.clone();
            blocking(move || dir.archive_contracts(&gid)).await?;
            names.push(stem);
        }
        Ok(names)
    }

    pub async fn rename(&self, old: &str, new: &str) -> Result<(), GroupError> {
        let _guard = self.lock.lock().await;
        let (dir, old, new) = (self.dir.clone(), old.to_owned(), new.to_owned());
        let done = blocking(move || {
            let read = reader(&dir);
            let (clears, writes) = local::plan_rename(&read, &old, &new);
            let before: Snapshot = clears.iter().chain(writes.iter().map(|(n, _)| n)).map(|n| (n.clone(), read(n))).collect();
            apply(&dir, &clears, &writes, "rename").map_err(|e| { restore_logged(&dir, &before); GroupError::from(e) })
        }).await?;
        self.changed();
        done
    }

    /// Etiqueta do grupo de `name` em todos os membros daqui, sem acordar ninguém. Grupo de uma máquina:
    /// o entre máquinas passa pela dona (`federation::owner_tag`). `false` = o grupo virou entre máquinas
    /// depois de o chamador olhar: nada gravado, ele vai pela dona.
    pub async fn set_tag(&self, name: &str, tag: Option<GroupTag>) -> Result<bool, GroupError> {
        let _guard = self.lock.lock().await;
        let (dir, name) = (self.dir.clone(), name.to_owned());
        let wrote = blocking(move || -> Result<Option<bool>, GroupError> {
            let read = reader(&dir);
            let Some(writes) = local::plan_tag(&read, &name, tag.as_ref()) else { return Ok(None) };
            let before: Snapshot = writes.iter().map(|(n, _)| (n.clone(), read(n))).collect();
            apply(&dir, &[], &writes, "tag").map_err(|e| { restore_logged(&dir, &before); GroupError::from(e) })?;
            Ok(Some(!writes.is_empty()))
        }).await??;
        if wrote == Some(true) { self.changed(); }
        Ok(wrote.is_some())
    }

    /// Volta cada sidecar ao estado do snapshot (um join que não pôde ser concluído).
    pub async fn restore(&self, before: Snapshot) -> Result<(), GroupError> {
        let _guard = self.lock.lock().await;
        let dir = self.dir.clone();
        let done = blocking(move || restore_all(&dir, &before)).await?.map_err(GroupError::from);
        self.changed();
        done
    }

    pub async fn external_link(&self, local: &str, address: &str, harness: BTreeMap<String, String>, outside: HashSet<String>) -> Result<String, GroupError> {
        let _guard = self.lock.lock().await;
        let (dir, local, address) = (self.dir.clone(), local.to_owned(), address.to_owned());
        let gid = blocking(move || -> Result<String, GroupError> {
            let outside = |p: &str| outside.contains(p);
            let read = reader(&dir);
            let writes = local::plan_external_link(&read, &local, &address, &harness, &outside, &fresh_gid).map_err(GroupError::Refused)?;
            let before: Snapshot = writes.iter().map(|(n, _)| (n.clone(), read(n))).collect();
            if let Err(e) = apply(&dir, &[], &writes, "external_link") {
                restore_logged(&dir, &before);
                return Err(e.into());
            }
            Ok(writes.into_iter().next().map(|(_, s)| s.gid).unwrap_or_default())
        }).await??;
        self.changed();
        Ok(gid)
    }

    /// Tira `address` de cada membro local do grupo de `local`; sem mais ninguém (e sem orq), o
    /// grupo some e o contrato vai para o arquivo.
    pub async fn external_unlink(&self, local: &str, address: &str) -> Result<(), GroupError> {
        let archive = {
            let _guard = self.lock.lock().await;
            let (dir, local, address) = (self.dir.clone(), local.to_owned(), address.to_owned());
            blocking(move || {
                let read = reader(&dir);
                let (clears, writes, archive) = local::plan_external_unlink(&read, &local, &address);
                let before: Snapshot = clears.iter().chain(writes.iter().map(|(n, _)| n)).map(|n| (n.clone(), read(n))).collect();
                if let Err(e) = apply(&dir, &clears, &writes, "external_unlink") {
                    restore_logged(&dir, &before);
                    return Err(GroupError::from(e));
                }
                Ok(archive)
            }).await??
        };
        self.changed();
        if let Some(gid) = archive {
            let dir = self.dir.clone();
            blocking(move || dir.archive_contracts(&gid)).await?;
        }
        Ok(())
    }

    /// `work` sob o lock de grupo: a associação do time do `orq`, que mexe no grupo pelo Python.
    pub async fn locked<T>(&self, work: impl Future<Output = T>) -> T {
        let _guard = self.lock.lock().await;
        work.await
    }

    /// O mesmo lock, para a fila entre máquinas, que roda fora do serviço.
    pub(super) fn lock_handle(&self) -> Arc<Mutex<()>> { self.lock.clone() }

    /// `restore` de quem já segura o lock.
    async fn restore_blocking(&self, before: Snapshot) -> Result<(), GroupError> {
        let dir = self.dir.clone();
        blocking(move || restore_all(&dir, &before)).await?.map_err(GroupError::from)
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, GroupError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| GroupError::Store(StoreError::Io(std::io::Error::other(e))))
}

/// Sidecar ilegível ou torto vale como sem grupo e vai ao diário.
fn reader(dir: &PairDir) -> impl Fn(&str) -> Option<Sidecar> + '_ {
    move |name| match dir.sidecar(name) {
        Ok(s) => s,
        Err(error) => {
            if crate::warn_limit::allow(Some(name), "groups_sidecar_unreadable") {
                tracing::warn!(code = "groups_sidecar_unreadable", name, error = &error as &dyn std::error::Error, "groups: sidecar de grupo ilegível ou torto, tratado como sem grupo");
            }
            None
        }
    }
}

pub(super) fn apply(dir: &PairDir, clears: &[String], writes: &[(String, Sidecar)], why: &str) -> Result<(), StoreError> {
    for name in clears { dir.clear_sidecar(name, why)?; }
    for (name, sidecar) in writes { dir.write_sidecar(name, sidecar)?; }
    Ok(())
}

/// Tenta todos mesmo que um falhe: parar no primeiro deixaria o resto assimétrico. Devolve o primeiro erro.
pub(super) fn restore_all(dir: &PairDir, before: &Snapshot) -> Result<(), StoreError> {
    restore_members(dir, before).into_iter().next().map_or(Ok(()), |(_, error)| Err(error))
}

fn restore_members(dir: &PairDir, before: &Snapshot) -> Vec<(String, StoreError)> {
    let mut failures = Vec::new();
    for (name, state) in before {
        let done = match state {
            None => dir.clear_sidecar(name, "restore"),
            Some(s) => dir.write_sidecar(name, s),
        };
        if let Err(error) = done {
            tracing::warn!(code = "groups_restore_failed", name, error = &error as &dyn std::error::Error, "groups: o sidecar não voltou ao estado anterior");
            failures.push((name.clone(), error));
        }
    }
    failures
}

/// Restauração de quem já está devolvendo outro erro: o erro original é o que importa ao chamador.
pub(super) fn restore_logged(dir: &PairDir, before: &Snapshot) { let _ = restore_all(dir, before); }

/// 8 hex como o `uuid4().hex[:8]` do Python; `RandomState` é semeado pelo sistema, sem dependência nova.
pub(super) fn fresh_gid() -> String { format!("{:08x}", RandomState::new().build_hasher().finish() as u32) }
