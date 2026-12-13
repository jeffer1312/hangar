//! Fila de saída entre máquinas (`.hangar-pair/groups/outbox.json`), só do Rust. O item vai ao
//! disco antes da rede; um trabalhador por máquina de destino entrega em ordem e só existe com
//! item. Quem monta o pedido HTTP de cada item é o `OutboxSend` de quem usa a fila.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Notify;

use super::model::{GroupRecord, OutsideRef};
use super::peers::PeerError;
use super::service::BoxFuture;
use super::store::{OUTBOX_STEM, replace_durable};

/// `origin` = server_id de quem enfileirou: o token de dono não diz quem chamou.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutboxItem {
    Push { server: String, gid: String, version: u64, joining: Vec<String>, origin: String },
    Dissolved { server: String, gid: String, version: u64, origin: String },
    Leave { owner: String, gid: String, member: String, origin: String },
    Rename { owner: String, gid: String, from: String, to: String, origin: String },
    /// Par de fora ligado ou desfeito num grupo entre máquinas, avisado à dona.
    Outside { owner: String, gid: String, op: OutsideOp, origin: String },
    /// `member` continua em `to` com o mesmo nome (mudança de máquina), avisado à dona por `from`;
    /// `since` = a versão do grupo que `from` via ao pedir. A dona antiga recusa o item: quem pede
    /// confere antes (`fed_exit::owner_supports_move`).
    Move { owner: String, gid: String, member: String, from: String, to: String, since: u64 },
}

impl OutboxItem {
    /// A máquina que recebe o item.
    pub fn destination(&self) -> &str {
        match self {
            OutboxItem::Push { server, .. } | OutboxItem::Dissolved { server, .. } => server,
            OutboxItem::Leave { owner, .. } | OutboxItem::Rename { owner, .. } | OutboxItem::Outside { owner, .. }
                | OutboxItem::Move { owner, .. } => owner,
        }
    }

    pub fn gid(&self) -> &str {
        match self {
            OutboxItem::Push { gid, .. } | OutboxItem::Dissolved { gid, .. } | OutboxItem::Leave { gid, .. }
                | OutboxItem::Rename { gid, .. } | OutboxItem::Outside { gid, .. } | OutboxItem::Move { gid, .. } => gid,
        }
    }

    /// O `kind` gravado no disco.
    pub fn kind(&self) -> &'static str {
        match self {
            OutboxItem::Push { .. } => "push",
            OutboxItem::Dissolved { .. } => "dissolved",
            OutboxItem::Leave { .. } => "leave",
            OutboxItem::Rename { .. } => "rename",
            OutboxItem::Outside { .. } => "outside",
            OutboxItem::Move { .. } => "move",
        }
    }

    fn is_push_to(&self, to: &str, of: &str) -> bool {
        matches!(self, OutboxItem::Push { server, gid, .. } if server == to && gid == of)
    }
}

/// O que a dona manda a cada outra máquina do grupo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fan { Push, Dissolved }

/// Um item `kind` de `gid` na `version` a cada máquina de `servers`, com `origin` = `me`.
pub fn fan_out(servers: impl IntoIterator<Item = String>, gid: &str, version: u64, me: &str, kind: Fan) -> Vec<OutboxItem> {
    servers.into_iter().map(|server| match kind {
        Fan::Push => OutboxItem::Push { server, gid: gid.into(), version, joining: Vec::new(), origin: me.into() },
        Fan::Dissolved => OutboxItem::Dissolved { server, gid: gid.into(), version, origin: me.into() },
    }).collect()
}

/// As outras máquinas com membro no registro.
pub fn remote_servers(record: &GroupRecord, me: &str) -> BTreeSet<String> {
    record.members.iter().map(|m| m.server.clone()).filter(|s| s != me).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutsideOp { Link(OutsideRef), Unlink(OutsideRef) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    Confirmed,
    Refused { code: String },
    Pending,
    /// O grupo foi dissolvido antes de o `Push` esperado sair: não há mais o que confirmar.
    Dissolved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict { Retry, Refused(String) }

/// Entrega um item à máquina dele; o erro decide, por `verdict`, se a fila tenta de novo.
pub trait OutboxSend: Send + Sync {
    fn send<'a>(&'a self, item: &'a OutboxItem) -> BoxFuture<'a, Result<(), PeerError>>;
    fn send_with_notice<'a>(&'a self, item: &'a OutboxItem, _eligible: bool) -> BoxFuture<'a, Result<(), PeerError>> {
        self.send(item)
    }
    /// O envio falhou com `code`: `retry` = o item fica na fila (chamado no máximo uma vez por
    /// minuto por destino e código); senão a recusa definitiva já o tirou dela.
    fn failed(&self, item: &OutboxItem, code: &str, error: &PeerError, retry: bool);
}

pub const MAX_PER_DESTINATION: usize = 1000;
pub const QUEUE_FULL: &str = "erro_grupo_fila_cheia";

/// Escada da regra "servidor que não responde": depois da última, fica nela.
pub const LADDER: [Duration; 9] = [
    Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(60),
    Duration::from_secs(120), Duration::from_secs(240), Duration::from_secs(300), Duration::from_secs(600),
    Duration::from_secs(1800),
];

/// Código da dona para o `Move` que chegou antes do anterior da mesma sessão: fica na fila.
pub const MOVE_PENDING: &str = "group_move_pending";

/// Só tenta de novo o que passa sozinho (rede, qualquer 5xx, sessão ocupada, mudança anterior ainda a caminho, limite, token
/// recusado por enquanto, prazo, máquina que ainda não está no `peers.json` ou ainda sem grupo
/// entre máquinas); o resto é recusa
/// definitiva com o código de quem recusou.
pub fn verdict(err: &PeerError) -> Verdict {
    match err {
        // Versão antiga pode estar atualizando, ou com o Python atendendo enquanto o Rust volta.
        PeerError::Transport(_) | PeerError::Unknown | PeerError::OldVersion => Verdict::Retry,
        PeerError::IdentityMismatch { .. } => Verdict::Refused("erro_grupo_identificador_divergente".into()),
        PeerError::Refused { status, detail } => {
            let code = detail.get("code").and_then(Value::as_str);
            let busy = code.is_some_and(|c| c == "session_transfer_busy" || c == MOVE_PENDING || crate::runtime::claude_reopen::busy_message(c).is_some());
            match status {
                401 | 408 | 429 => Verdict::Retry,
                409 if busy => Verdict::Retry,
                // Modo `python` (503 `groups_need_rust_server`) e backend reiniciando passam sozinhos.
                500.. => Verdict::Retry,
                _ => Verdict::Refused(code.map_or_else(|| format!("http_{status}"), str::to_owned)),
            }
        }
    }
}

/// Subida da dona: reenvia cada registro dela a cada outra máquina com membro.
pub fn restart_pushes(records: &[GroupRecord], me: &str) -> Vec<OutboxItem> {
    records.iter().filter(|r| r.owner == me).flat_map(|r| fan_out(remote_servers(r, me), &r.gid, r.version, me, Fan::Push)).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: u64,
    item: OutboxItem,
    // A prova da sessão vale só neste processo. Uma fila restaurada entrega sem contar.
    #[serde(skip)]
    notice_eligible: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutboxFile { next: u64, items: Vec<Entry> }

/// Resultado do último `Push` entregue ou recusado por (máquina, gid), para o `wait`.
#[derive(Default)]
struct Outcome { confirmed: Option<u64>, refused: Option<(u64, String)>, dissolved: Option<u64> }

/// O trabalhador de um destino: `wake` interrompe a espera, `reset` zera a escada.
#[derive(Default)]
struct Slot { wake: Notify, reset: AtomicBool }

#[derive(Default)]
struct State { next: u64, items: Vec<Entry>, workers: HashMap<String, Arc<Slot>>, outcomes: HashMap<(String, String), Outcome> }

struct Inner {
    path: PathBuf,
    sender: Arc<dyn OutboxSend>,
    ladder: Vec<Duration>,
    runtime: tokio::runtime::Handle,
    /// Só leitura rápida e troca em memória: o disco nunca é escrito com ele preso.
    state: Mutex<State>,
    /// Um escritor de cada vez: calcula sobre o estado atual, grava e só então troca a memória.
    writer: Mutex<()>,
    /// Acorda quem espera no `wait` a cada entrega ou recusa.
    settled: Notify,
}

#[derive(Clone)]
pub struct Outbox { inner: Arc<Inner>, notice_eligible: bool }

impl Outbox {
    /// Abre a fila em `dir` (a pasta `groups/`) e já põe para andar o que ficou no disco.
    /// Precisa de um runtime tokio. Arquivo torto ou ilegível vai para `outbox.json.bad` com
    /// erro no diário e a fila começa vazia: a subida nunca trava nem esconde a perda.
    pub fn open(dir: PathBuf, sender: Arc<dyn OutboxSend>) -> io::Result<Outbox> {
        Self::open_with_ladder(dir, sender, LADDER.to_vec())
    }

    pub fn open_with_ladder(dir: PathBuf, sender: Arc<dyn OutboxSend>, ladder: Vec<Duration>) -> io::Result<Outbox> {
        let path = dir.join(format!("{OUTBOX_STEM}.json"));
        let file: OutboxFile = match std::fs::read(&path).map(|raw| serde_json::from_slice(&raw)) {
            Ok(Ok(file)) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => OutboxFile::default(),
            Ok(Err(error)) => { set_aside(&path, &error); OutboxFile::default() }
            Err(error) => { set_aside(&path, &error); OutboxFile::default() }
        };
        // `next` torto não pode repetir id de item vivo.
        let next = file.items.iter().map(|e| e.id + 1).max().unwrap_or(0).max(file.next);
        let ladder = if ladder.is_empty() { LADDER.to_vec() } else { ladder };
        let outbox = Outbox { notice_eligible: false, inner: Arc::new(Inner {
            path, sender, ladder, runtime: tokio::runtime::Handle::current(),
            state: Mutex::new(State { next, items: file.items, ..State::default() }), writer: Mutex::new(()), settled: Notify::new(),
        }) };
        let mut state = outbox.inner.lock();
        let destinations: BTreeSet<String> = state.items.iter().map(|e| e.item.destination().to_owned()).collect();
        for dest in destinations { outbox.inner.start(&mut state, &dest); }
        drop(state);
        Ok(outbox)
    }

    /// Captura a prova antes de passar a escrita para outra thread.
    pub(super) fn for_notices(&self) -> Self {
        let notice_eligible = crate::session_write::message_source::MessageContext::current().wire_source() == "hangar";
        Self { notice_eligible, ..self.clone() }
    }

    /// Grava os itens com as regras de coalescência e acorda o trabalhador de cada destino, com a
    /// escada zerada. Escreve em disco: chamar de contexto que pode bloquear (sob o lock de grupo).
    /// Destino com `MAX_PER_DESTINATION` itens recusa com `QUEUE_FULL` e nada é gravado.
    pub fn enqueue(&self, items: Vec<OutboxItem>) -> io::Result<()> {
        let mut touched = BTreeSet::new();
        let mut dissolved = Vec::new();
        self.inner.mutate(|queue, next| {
            Self::apply(queue, next, items, &mut touched, &mut dissolved, self.notice_eligible);
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for e in queue.iter() { *counts.entry(e.item.destination()).or_default() += 1; }
            if let Some(full) = touched.iter().find(|d| counts.get(d.as_str()).is_some_and(|n| *n > MAX_PER_DESTINATION)) {
                tracing::warn!(code = QUEUE_FULL, server = %full, "groups: fila de saída cheia para a máquina, nada enfileirado");
                return Err(io::Error::other(QUEUE_FULL));
            }
            Ok(true)
        })?;
        let mut state = self.inner.lock();
        for (key, version) in &dissolved {
            let outcome = state.outcomes.entry(key.clone()).or_default();
            outcome.dissolved = Some(outcome.dissolved.unwrap_or(0).max(*version));
        }
        for dest in touched { self.inner.start(&mut state, &dest); }
        drop(state);
        // Quem espera um `Push` que o `Dissolved` tirou da fila sai já, sem esperar o prazo.
        if !dissolved.is_empty() { self.inner.settled.notify_waiters(); }
        Ok(())
    }

    fn apply(queue: &mut Vec<Entry>, next: &mut u64, items: Vec<OutboxItem>, touched: &mut BTreeSet<String>,
             dissolved: &mut Vec<((String, String), u64)>, notice_eligible: bool) {
        for item in items {
            touched.insert(item.destination().to_owned());
            match item {
                OutboxItem::Push { ref server, ref gid, version, ref joining, ref origin } if joining.is_empty() => {
                    let pending = queue.iter_mut().rev().find(|e| e.item.is_push_to(server, gid));
                    if let Some(Entry { item: OutboxItem::Push { version: v, origin: o, .. }, notice_eligible: eligible, .. }) = pending {
                        *v = (*v).max(version);
                        o.clone_from(origin);
                        *eligible &= notice_eligible;
                        continue;
                    }
                }
                OutboxItem::Dissolved { ref server, ref gid, version, .. } => {
                    queue.retain(|e| !e.item.is_push_to(server, gid));
                    dissolved.push(((server.clone(), gid.clone()), version));
                }
                _ => {}
            }
            queue.push(Entry { id: *next, item, notice_eligible });
            *next += 1;
        }
    }

    /// Tira `member` do `joining` de todo `Push` pendente para (`server`, `gid`).
    pub fn cancel_joining(&self, server: &str, gid: &str, member: &str) -> io::Result<()> {
        self.inner.mutate(|queue, _| {
            let mut changed = false;
            for entry in queue.iter_mut() {
                if let OutboxItem::Push { server: s, gid: g, joining, .. } = &mut entry.item && s == server && g == gid {
                    let before = joining.len();
                    joining.retain(|m| m != member);
                    changed |= joining.len() != before;
                }
            }
            Ok(changed)
        })
    }

    /// Espera o `Push` de (`server`, `gid`) com versão `version` ou maior ser entregue, recusado
    /// ou trocado por `Dissolved`; no prazo, `Pending` (continua na fila).
    pub async fn wait(&self, server: &str, gid: &str, version: u64, deadline: Duration) -> Delivery {
        let key = (server.to_owned(), gid.to_owned());
        let check = || {
            let state = self.inner.lock();
            let outcome = state.outcomes.get(&key)?;
            // Antes do `Confirmed`: o `Push` em voo pode confirmar depois de o grupo acabar.
            if outcome.dissolved.is_some_and(|v| v >= version) { return Some(Delivery::Dissolved); }
            if outcome.confirmed.is_some_and(|v| v >= version) { return Some(Delivery::Confirmed); }
            outcome.refused.as_ref().filter(|(v, _)| *v >= version).map(|(_, code)| Delivery::Refused { code: code.clone() })
        };
        let wait = async {
            loop {
                let settled = self.inner.settled.notified();
                tokio::pin!(settled);
                settled.as_mut().enable();
                if let Some(delivery) = check() { return delivery; }
                settled.await;
            }
        };
        tokio::time::timeout(deadline, wait).await.unwrap_or(Delivery::Pending)
    }

    /// Itens ainda na fila, em ordem.
    pub fn pending(&self) -> Vec<OutboxItem> { self.inner.lock().items.iter().map(|e| e.item.clone()).collect() }

    /// Algum item do grupo `gid` ainda na fila.
    pub fn touches(&self, gid: &str) -> bool { self.inner.lock().items.iter().any(|e| e.item.gid() == gid) }

    /// (renomeados `de → para`, quem está saindo) na fila para o grupo (`owner`, `gid`).
    pub fn moves_for(&self, owner: &str, gid: &str) -> (HashMap<String, String>, HashSet<String>) {
        let mut renamed = HashMap::new();
        let mut leaving = HashSet::new();
        for e in &self.inner.lock().items {
            match &e.item {
                OutboxItem::Rename { owner: o, gid: g, from, to, .. } if o == owner && g == gid => { renamed.insert(from.clone(), to.clone()); }
                OutboxItem::Leave { owner: o, gid: g, member, .. } if o == owner && g == gid => { leaving.insert(member.clone()); }
                _ => {}
            }
        }
        (renamed, leaving)
    }

    /// Quem mudou daqui para outra máquina com o `Move` ainda na fila do grupo (`owner`, `gid`), com o
    /// `since` de cada um.
    pub fn moved_away(&self, owner: &str, gid: &str) -> HashMap<String, u64> {
        self.inner.lock().items.iter().filter_map(|e| match &e.item {
            OutboxItem::Move { owner: o, gid: g, member, since, .. } if o == owner && g == gid => Some((member.clone(), *since)),
            _ => None,
        }).collect()
    }

    /// Tira da fila os `Move` de `members` no grupo (`owner`, `gid`): a sessão já voltou para cá, e o
    /// item reenviado a levaria embora de novo.
    pub fn drop_moves(&self, owner: &str, gid: &str, members: &[String]) -> io::Result<()> {
        self.inner.mutate(|queue, _| {
            let before = queue.len();
            queue.retain(|e| !matches!(&e.item, OutboxItem::Move { owner: o, gid: g, member, .. } if o == owner && g == gid && members.contains(member)));
            Ok(queue.len() != before)
        })
    }

    /// Destinos com trabalhador vivo.
    pub fn workers(&self) -> Vec<String> {
        let mut found: Vec<String> = self.inner.lock().workers.keys().cloned().collect();
        found.sort();
        found
    }
}

/// Guarda o arquivo torto ao lado, para quem for conferir, e deixa a fila começar vazia.
fn set_aside(path: &std::path::Path, error: &dyn std::fmt::Display) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let moved = std::fs::rename(path, &bad);
    tracing::error!(code = "groups_outbox_corrupt", %error, set_aside = moved.is_ok(), "groups: fila de saída ilegível, guardada em outbox.json.bad; a fila começa vazia");
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }

    fn persist(&self, items: &[Entry], next: u64) -> io::Result<()> {
        #[derive(Serialize)]
        struct View<'a> { next: u64, items: &'a [Entry] }
        if let Some(dir) = self.path.parent() { std::fs::create_dir_all(dir)?; }
        let body = serde_json::to_vec(&View { next, items }).map_err(io::Error::other)?;
        replace_durable(&self.path, &body)
    }

    /// Muda a fila sob o escritor único: `f` trabalha numa cópia (devolve se mudou), o disco é
    /// gravado fora do lock de estado e só depois a memória troca. Falha = nada muda.
    fn mutate(&self, f: impl FnOnce(&mut Vec<Entry>, &mut u64) -> io::Result<bool>) -> io::Result<()> {
        let _writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let (mut queue, mut next) = { let state = self.lock(); (state.items.clone(), state.next) };
        if !f(&mut queue, &mut next)? { return Ok(()); }
        self.persist(&queue, next)?;
        let mut state = self.lock();
        (state.items, state.next) = (queue, next);
        Ok(())
    }

    /// Acorda o trabalhador de `dest` zerando a escada, ou cria um.
    fn start(self: &Arc<Self>, state: &mut State, dest: &str) {
        if let Some(slot) = state.workers.get(dest) {
            slot.reset.store(true, Ordering::SeqCst);
            slot.wake.notify_one();
            return;
        }
        let slot = Arc::new(Slot::default());
        state.workers.insert(dest.to_owned(), slot.clone());
        self.runtime.spawn(self.clone().work(dest.to_owned(), slot));
    }

    /// Primeiro item de `dest`; sem item, o trabalhador sai do mapa no mesmo passo.
    fn head(&self, dest: &str, slot: &Arc<Slot>) -> Option<Entry> {
        let mut state = self.lock();
        let found = state.items.iter().find(|e| e.item.destination() == dest).cloned();
        if found.is_none() && state.workers.get(dest).is_some_and(|s| Arc::ptr_eq(s, slot)) {
            state.workers.remove(dest);
        }
        found
    }

    async fn work(self: Arc<Self>, dest: String, slot: Arc<Slot>) {
        let mut step = 0usize;
        while let Some(entry) = self.head(&dest, &slot) {
            let delivery = match self.sender.send_with_notice(&entry.item, entry.notice_eligible).await {
                Ok(()) => Some(Delivery::Confirmed),
                Err(error) => match verdict(&error) {
                    Verdict::Refused(code) => {
                        self.sender.failed(&entry.item, &code, &error, false);
                        Some(Delivery::Refused { code })
                    }
                    Verdict::Retry => {
                        let code = match error {
                            PeerError::Unknown => "grupos.peer_desconhecido",
                            PeerError::OldVersion => "grupos.peer_versao_antiga",
                            PeerError::Refused { status: 401, .. } => "grupos.peer_token_recusado",
                            PeerError::Transport(_) => "grupos.peer_inacessivel",
                            _ => "grupos.peer_indisponivel",
                        };
                        if crate::warn_limit::allow(Some(&dest), code) { self.sender.failed(&entry.item, code, &error, true); }
                        None
                    }
                },
            };
            let settled = match delivery {
                Some(delivery) => {
                    let inner = self.clone();
                    match tokio::task::spawn_blocking(move || inner.settle(entry, delivery)).await {
                        Ok(Ok(())) => true,
                        Ok(Err(error)) => {
                            tracing::warn!(code = "groups_outbox_write_failed", server = %dest, error = &error as &dyn std::error::Error, "groups: a baixa da fila não foi ao disco, o item volta a sair");
                            false
                        }
                        Err(error) => {
                            tracing::error!(code = "groups_outbox_settle_failed", server = %dest, error = &error as &dyn std::error::Error, "groups: a baixa do item da fila não rodou");
                            false
                        }
                    }
                }
                None => false,
            };
            if settled {
                step = 0;
                continue;
            }
            // Falha de rede ou de disco: espera na escada, sem laço quente.
            let delay = self.ladder[step.min(self.ladder.len() - 1)];
            step += 1;
            tokio::select! { _ = tokio::time::sleep(delay) => {}, _ = slot.wake.notified() => {} }
            if slot.reset.swap(false, Ordering::SeqCst) { step = 0; }
        }
    }

    /// Dá baixa no item entregue ou recusado. Item que mudou durante o envio (coalescido ou com
    /// `joining` cortado) fica para a próxima volta. O resultado vale mesmo se o disco falhar:
    /// a entrega aconteceu, e reenviar a mesma versão é ignorado do outro lado.
    fn settle(&self, sent: Entry, delivery: Delivery) -> io::Result<()> {
        let written = self.mutate(|queue, _| {
            let Some(at) = queue.iter().position(|e| *e == sent) else { return Ok(false) };
            queue.remove(at);
            Ok(true)
        });
        let mut state = self.lock();
        match sent.item {
            OutboxItem::Push { server, gid, version, .. } => {
                let outcome = state.outcomes.entry((server, gid)).or_default();
                match delivery {
                    Delivery::Confirmed => outcome.confirmed = Some(outcome.confirmed.unwrap_or(0).max(version)),
                    Delivery::Refused { code } => outcome.refused = Some((version, code)),
                    Delivery::Pending | Delivery::Dissolved => {}
                }
            }
            // O grupo acabou para essa máquina: o resultado dela não serve mais a ninguém.
            OutboxItem::Dissolved { server, gid, .. } => { state.outcomes.remove(&(server, gid)); }
            _ => {}
        }
        drop(state);
        self.settled.notify_waiters();
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_agent_outbox_keeps_proof_only_for_unmixed_in_memory_notices() {
        let mut queue = Vec::new();
        let mut next = 0;
        let mut push = |queue: &mut Vec<Entry>, version, eligible| {
            let items = fan_out(["b".to_owned()], "g", version, "a", Fan::Push);
            Outbox::apply(queue, &mut next, items, &mut BTreeSet::new(), &mut Vec::new(), eligible);
        };
        push(&mut queue, 1, true);
        assert!(queue[0].notice_eligible);
        let raw = serde_json::to_value(&queue[0]).unwrap();
        assert!(raw.get("notice_eligible").is_none());
        assert!(!serde_json::from_value::<Entry>(raw).unwrap().notice_eligible);
        push(&mut queue, 2, true);
        assert!(queue[0].notice_eligible);
        push(&mut queue, 3, false);
        push(&mut queue, 4, true);
        assert_eq!(queue.len(), 1);
        assert!(!queue[0].notice_eligible);
    }
}
