//! Sair, morrer, renomear e mudar de máquina em grupo entre máquinas (sidecar com `fed`). A máquina do membro grava
//! na hora e põe o `Leave`/`Rename` na fila no mesmo passo, sob o lock, sem esperar a dona; a dona
//! aplica (`remove_members`) e, quando sobra uma máquina só com membros, dissolve: o registro sai e
//! a máquina que ficou fica com grupo local comum, mesmo gid, com os pares de fora que já tinha.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::exit::segment;
use super::federation::{JoinAsk, Refusal, need_server_id, no, of, owner_join, read, remove_members, restore_tags, store_refusal};
use super::local::{self, Snapshot, is_remote};
use super::model::{Fed, GroupRecord, Member, PROTOCOL, Sidecar};
use super::outbox::{Fan, MOVE_PENDING, Outbox, OutboxItem, fan_out, remote_servers};
use super::peers::PeerError;
use super::routes::{PREFIX, outside_addresses};
use super::service::{GroupError, GroupService, apply, restore_logged};
use super::store::{PairDir, StoreError};
use crate::routes::AppState;
use crate::session_write::input::deliver_text;

/// Máquinas com membro no registro (a dona só conta se tiver membro).
fn machines(record: &GroupRecord) -> usize { record.members.iter().map(|m| m.server.as_str()).collect::<BTreeSet<_>>().len() }

fn io_error(e: impl std::fmt::Display) -> GroupError { GroupError::Store(StoreError::Io(std::io::Error::other(e.to_string()))) }

fn refused(Refusal(status, body): Refusal) -> GroupError { io_error(format!("{status} {}", body["detail"]["code"])) }

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, GroupError> {
    tokio::task::spawn_blocking(f).await.map_err(io_error)
}

/// Plano local (`clears`, `writes`, `before`) gravado e o item da fila no mesmo passo; fila que
/// recusa desfaz o disco.
fn apply_and_enqueue(dir: &PairDir, outbox: &Outbox, clears: &[String], writes: &[(String, Sidecar)], before: &Snapshot, item: Option<OutboxItem>, why: &str) -> Result<(), GroupError> {
    let done = apply(dir, clears, writes, why).map_err(GroupError::from)
        .and_then(|()| item.map_or(Ok(()), |i| outbox.enqueue(vec![i]).map_err(io_error)));
    if done.is_err() { restore_logged(dir, before); }
    done
}

/// O aviso a quem ficou sem ninguém de outra máquina. Falha só ao diário.
pub(super) async fn tell_dropped(st: &AppState, names: &[String]) {
    for n in names {
        let text = format!("{PREFIX} Você saiu do grupo de trabalho entre máquinas. Volte a operar independente; use hangar-send só quando o usuário pedir.");
        if let Err(error) = deliver_text(st, n, &text).await {
            tracing::warn!(code = "groups_exit_notice_failed", session = %n, error = %error["code"], "groups: o aviso de saída não chegou");
        }
    }
}

/// `remove_and_dissolve` de um membro, com o aviso de saída já entregue.
async fn remove_and_tell(st: &AppState, groups: &GroupService, gid: &str, who: Member, why: &'static str) -> Result<Option<GroupRecord>, Refusal> {
    let Some((record, dropped)) = remove_and_dissolve(st, groups, gid, &[who], why).await? else { return Ok(None) };
    tell_dropped(st, &dropped).await;
    Ok(Some(record))
}

/// Saída de `name` se o grupo dela é entre máquinas; `None` = grupo comum (segue o caminho local).
/// Devolve os ex-companheiros.
pub async fn leave(st: &AppState, groups: &GroupService, name: &str, why: &'static str) -> Option<Result<Vec<String>, GroupError>> {
    let link = groups.link(name).await.ok().flatten()?;
    let fed = link.fed.clone()?;
    let me = groups.server_id().to_owned();
    // Sem id este processo não é membro de grupo entre máquinas nenhum (servidor de teste sobre a
    // pasta real): sair como participante apagaria o membro da dona sem tirá-lo do registro dela.
    if let Err(r) = need_server_id(&me) { return Some(Err(refused(r))); }
    if fed.owner == me {
        return Some(match remove_and_tell(st, groups, &link.gid, Member::new(&me, name, ""), why).await {
            Ok(Some(_)) => Ok(link.peers),
            // Sem registro aqui o grupo não é mais desta dona: sai como grupo comum.
            Ok(None) => groups.leave(name, why).await,
            Err(r) => Err(refused(r)),
        });
    }
    let outbox = match of(st, groups).await { Ok(f) => f.outbox().for_notices(), Err(r) => return Some(Err(refused(r))) };
    let (dir, name) = (groups.dir(), name.to_owned());
    let left = groups.locked(blocking(move || -> Result<Option<Vec<String>>, GroupError> {
        let read = |n: &str| read(&dir, n);
        let Some(link) = read(&name) else { return Ok(None) };
        let Some(plan) = local::plan_leave(&read, &name, false) else { return Ok(None) };
        // O `Leave` entra junto da saída: um envio da dona no meio do caminho já o vê pendente.
        let item = link.fed.filter(|f| f.owner != me).map(|f| OutboxItem::Leave { owner: f.owner, gid: link.gid.clone(), member: name.clone(), origin: me });
        apply_and_enqueue(&dir, &outbox, &plan.clears, &plan.writes, &plan.before, item, why)?;
        Ok(Some(plan.ex_peers))
    })).await.and_then(|r| r);
    if matches!(left, Ok(Some(_))) { groups.changed(); }
    Some(left.map(Option::unwrap_or_default))
}

/// Dos ex-companheiros, quem o `notify_exit` ainda avisa: sem as máquinas do dono, que a dona avisa
/// pela fila.
pub fn notified(st: &AppState, ex: &[String]) -> Vec<String> {
    let outside = outside_addresses(st);
    ex.iter().filter(|p| !is_remote(p) || outside.contains(*p)).cloned().collect()
}

/// Renomear sessão de grupo entre máquinas; `None` = grupo comum.
pub async fn rename(st: &AppState, groups: &GroupService, old: &str, new: &str) -> Option<Result<(), GroupError>> {
    let fed = groups.link(old).await.ok().flatten()?.fed?;
    let me = groups.server_id().to_owned();
    if let Err(r) = need_server_id(&me) { return Some(Err(refused(r))); }
    let outbox = match of(st, groups).await { Ok(f) => f.outbox().clone(), Err(r) => return Some(Err(refused(r))) };
    let (dir, old, new) = (groups.dir(), old.to_owned(), new.to_owned());
    let done = groups.locked(blocking(move || -> Result<(), GroupError> {
        let read = |n: &str| read(&dir, n);
        let Some(link) = read(&old) else { return Ok(()) };
        let (clears, writes) = local::plan_rename(&read, &old, &new);
        let before: Snapshot = clears.iter().chain(writes.iter().map(|(n, _)| n)).map(|n| (n.clone(), read(n))).collect();
        // Na participante o `Rename` entra com o disco: o `Push` com o nome velho já o vê pendente.
        let item = (fed.owner != me).then(|| OutboxItem::Rename { owner: fed.owner.clone(), gid: link.gid.clone(), from: old.clone(), to: new.clone(), origin: me.clone() });
        apply_and_enqueue(&dir, &outbox, &clears, &writes, &before, item, "rename")?;
        if fed.owner == me
            && let Err(r) = owner_rename(&dir, &outbox, &me, &link.gid, &Member::new(&me, &old, ""), &new) {
            restore_logged(&dir, &before);
            return Err(refused(r));
        }
        Ok(())
    })).await.and_then(|r| r);
    if done.is_ok() { groups.changed(); }
    Some(done)
}

/// Na dona: `from` passa a se chamar `to` no registro e nos sidecars daqui; versão nova a todos.
/// Membro que não está no registro (rename repetido) não muda nada.
fn owner_rename(dir: &PairDir, outbox: &Outbox, me: &str, gid: &str, from: &Member, to: &str) -> Result<u64, Refusal> {
    let Some(mut record) = dir.record(gid).map_err(store_refusal)?.filter(|r| r.owner == me) else { return Ok(0) };
    let Some(m) = record.members.iter_mut().find(|m| m.same(from)) else { return Ok(record.version) };
    m.name = to.to_owned();
    let renamed = m.clone();
    let (old_key, new_key) = (from.key(), renamed.key());
    let moved = |k: String| if k == old_key { new_key.clone() } else { k };
    record.links = std::mem::take(&mut record.links).into_iter().map(|(c, p)| (moved(c), moved(p))).collect();
    record.version += 1;
    dir.write_record(&record).map_err(store_refusal)?;
    let (old_view, new_view) = (from.view(me), renamed.view(me));
    for m in record.members.iter().filter(|m| m.server == me) {
        let Some(mut s) = read(dir, &m.name).filter(|s| s.gid == gid) else { continue };
        for p in s.peers.iter_mut().chain(s.linked_children.iter_mut()).chain(s.linked_by.iter_mut()).filter(|p| **p == old_view) { p.clone_from(&new_view); }
        if let Some(provider) = s.harness.remove(&old_view) { s.harness.insert(new_view.clone(), provider); }
        s.fed = Some(Fed { owner: me.into(), local: true, version: record.version });
        dir.write_sidecar(&m.name, &s).map_err(store_refusal)?;
    }
    outbox.enqueue(fan_out(remote_servers(&record, me), gid, record.version, me, Fan::Push)).map_err(store_refusal)?;
    Ok(record.version)
}

// --- mudança de máquina ----------------------------------------------------------------------

/// A sessão `name` daqui continua em `to`, já aberta lá: no grupo, `me::name` vira `to::name`, com os
/// vínculos. `None` = sem grupo. Grupo só desta máquina entra antes no grupo entre máquinas pela entrada
/// de sempre (`owner_join`), com a dona aqui.
pub async fn move_member(st: &Arc<AppState>, groups: &Arc<GroupService>, name: &str, to: &str) -> Option<Result<(), GroupError>> {
    let link = match groups.link(name).await { Ok(link) => link?, Err(error) => return Some(Err(error)) };
    let me = groups.server_id().to_owned();
    if let Err(r) = need_server_id(&me) { return Some(Err(refused(r))); }
    if link.orq {
        return Some(Err(refused(no(StatusCode::CONFLICT, "erro_grupo_orq_entre_maquinas", "grupo de orquestração não se estende a outra máquina", json!({})))));
    }
    let from = Member::new(&me, name, "");
    Some(match link.fed.clone() {
        Some(fed) if fed.owner != me => enqueue_move(st, groups, name, to, fed.owner).await,
        Some(_) => apply_move(st, groups, &link.gid, from, to).await.map(drop).map_err(refused),
        None => match local_join_ask(groups, &me, name, to, &link).await {
            Ok(ask) => match owner_join(st, groups, ask, None).await {
                Ok(_) => apply_move(st, groups, &link.gid, from, to).await.map(drop).map_err(refused),
                Err(r) => Err(refused(r)),
            },
            Err(error) => Err(error),
        },
    })
}

/// A entrada de `to::name` no grupo local de `link`, com os vínculos de filha daqui já apontando para lá:
/// sem eles no registro, a máquina nova não saberia das filhas que ficam.
async fn local_join_ask(groups: &GroupService, me: &str, name: &str, to: &str, link: &Sidecar) -> Result<JoinAsk, GroupError> {
    let key = |n: &str| if n == name { Member::new(to, n, "").key() } else { Member::new(me, n, "").key() };
    let mut links = BTreeMap::new();
    for peer in std::iter::once(name).chain(link.peers.iter().map(String::as_str).filter(|p| !is_remote(p))) {
        let s = if peer == name { Some(link.clone()) } else { groups.link(peer).await? };
        if let Some(parent) = s.as_ref().and_then(Sidecar::linked_parent).filter(|p| !is_remote(p)) { links.insert(key(peer), key(parent)); }
    }
    let provider = link.harness.get(name).cloned().unwrap_or_default();
    Ok(JoinAsk { gid: link.gid.clone(), members: vec![Member::new(to, name, &provider)], task: String::new(), replace_task: false,
        expected: BTreeMap::new(), links })
}

/// Na participante: a sessão sai daqui e os companheiros daqui já a veem em `to`; o `Move` vai à dona no
/// mesmo passo. Fila que recusa desfaz o disco.
async fn enqueue_move(st: &AppState, groups: &GroupService, name: &str, to: &str, owner: String) -> Result<(), GroupError> {
    let me = groups.server_id().to_owned();
    let outbox = of(st, groups).await.map_err(refused)?.outbox().clone();
    let (dir, name, to) = (groups.dir(), name.to_owned(), to.to_owned());
    let done = groups.locked(blocking(move || -> Result<(), GroupError> {
        let Some(link) = read(&dir, &name) else { return Ok(()) };
        let new_view = Member::new(&to, &name, "").view(&me);
        let writes: Vec<(String, Sidecar)> = link.peers.iter().filter(|p| !is_remote(p))
            .filter_map(|p| read(&dir, p).filter(|s| s.gid == link.gid).map(|mut s| { retarget(&mut s, &name, &new_view); (p.clone(), s) }))
            .collect();
        let before: Snapshot = std::iter::once(name.clone()).chain(writes.iter().map(|(n, _)| n.clone())).map(|n| { let s = read(&dir, &n); (n, s) }).collect();
        let since = link.fed.as_ref().map_or(0, |f| f.version);
        let item = OutboxItem::Move { owner, gid: link.gid.clone(), member: name.clone(), from: me, to, since };
        apply_and_enqueue(&dir, &outbox, std::slice::from_ref(&name), &writes, &before, Some(item), "machine_move")
    })).await.and_then(|r| r);
    if done.is_ok() { groups.changed(); }
    done
}

/// `old` passa a ser `new` em tudo que o sidecar aponta, sem repetir quem já estava lá.
fn retarget(s: &mut Sidecar, old: &str, new: &str) {
    for p in s.peers.iter_mut().chain(s.linked_children.iter_mut()).chain(s.linked_by.iter_mut()).chain(s.lead.iter_mut()).filter(|p| p.as_str() == old) {
        *p = new.to_owned();
    }
    let mut seen = HashSet::new();
    s.peers.retain(|p| seen.insert(p.clone()));
    seen.clear();
    s.linked_children.retain(|p| seen.insert(p.clone()));
    if let Some(provider) = s.harness.remove(old) { s.harness.insert(new.to_owned(), provider); }
}

/// `owner_move` sob o lock e, com todos os membros numa máquina só, a dissolução, como na saída.
async fn apply_move(st: &AppState, groups: &GroupService, gid: &str, from: Member, to: &str) -> Result<u64, Refusal> {
    let me = groups.server_id().to_owned();
    need_server_id(&me)?;
    let outbox = of(st, groups).await?.outbox().clone();
    let gone = from.server.clone();
    let (dir, g, t) = (groups.dir(), gid.to_owned(), to.to_owned());
    let record = groups.locked(blocking(move || owner_move(&dir, &outbox, &me, &g, &from, &t))).await.map_err(store_refusal)??;
    groups.changed();
    let Some(record) = record else { return Ok(0) };
    if machines(&record) <= 1 {
        let dropped = dissolve(st, groups, gid, BTreeSet::from([gone]), "machine_move").await?;
        tell_dropped(st, &dropped).await;
    }
    Ok(record.version)
}

/// `op: move` na dona.
pub async fn move_op(st: &AppState, groups: &GroupService, gid: &str, origin: &str, name: &str, to: &str) -> Result<Value, Refusal> {
    let version = apply_move(st, groups, gid, Member::new(origin, name, ""), to).await?;
    Ok(json!({"protocol": PROTOCOL, "version": version}))
}

/// Na dona: `from` passou a viver em `to` com o mesmo nome. Troca o membro e os vínculos do registro,
/// reescreve os sidecars daqui, cria o de quem chega quando `to` é esta máquina e apaga o de quem saiu
/// daqui; `to` recebe o membro em `joining` e a máquina velha o envio que tira o sidecar dela. Só vale
/// com `from` ainda membro: já em `to` (repetido), ou fora do grupo, nada muda; o mesmo nome noutra
/// máquina é a mudança anterior que ainda não chegou, e a recusa `MOVE_PENDING` deixa o item na fila.
/// Devolve o registro depois da troca; `None` sem registro desta dona. Falha desfaz o disco.
fn owner_move(dir: &PairDir, outbox: &Outbox, me: &str, gid: &str, from: &Member, to: &str) -> Result<Option<GroupRecord>, Refusal> {
    let Some(mut record) = dir.record(gid).map_err(store_refusal)?.filter(|r| r.owner == me) else { return Ok(None) };
    if from.server == to { return Ok(Some(record)) }
    let Some(at) = record.members.iter().position(|m| m.same(from)) else {
        // ponytail: sessões homônimas em máquinas diferentes do mesmo grupo passam por mudança pendente.
        let elsewhere = record.members.iter().find(|m| m.name == from.name && m.server != to).map(|m| m.server.clone());
        return match elsewhere {
            Some(server) => Err(no(StatusCode::CONFLICT, MOVE_PENDING, "a mudança anterior desta sessão ainda não chegou à dona",
                json!({"membro": from.key(), "em": server}))),
            None => Ok(Some(record)),
        };
    };
    let before_record = record.clone();
    let moved = Member { server: to.to_owned(), ..record.members[at].clone() };
    // Já membro em `to`: o grupo local acabou de entrar pela entrada federada, e só o de cá sai.
    if record.members.iter().any(|m| m.same(&moved)) { record.members.remove(at); } else { record.members[at] = moved.clone(); }
    let (old_key, new_key) = (from.key(), moved.key());
    let rekey = |k: String| if k == old_key { new_key.clone() } else { k };
    record.links = std::mem::take(&mut record.links).into_iter().map(|(c, p)| (rekey(c), rekey(p))).collect();
    record.version += 1;
    let (old_view, new_view) = (from.view(me), moved.view(me));
    let mut clears = Vec::new();
    let mut writes = Vec::new();
    let mut before = Snapshot::new();
    if from.server == me && let Some(s) = read(dir, &from.name).filter(|s| s.gid == gid) {
        before.insert(from.name.clone(), Some(s));
        clears.push(from.name.clone());
    }
    for m in record.members.iter().filter(|m| m.server == me) {
        let old = read(dir, &m.name);
        let mut s = match &old {
            Some(s) if s.gid == gid => s.clone(),
            None if m.same(&moved) => arriving(dir, me, &record, &moved),
            Some(_) if m.same(&moved) => return Err(no(StatusCode::CONFLICT, "erro_grupo_mudou", &format!("'{}' já está em outro grupo", m.name), json!({"membro": m.name}))),
            _ => continue,
        };
        retarget(&mut s, &old_view, &new_view);
        s.fed = Some(Fed { owner: me.into(), local: true, version: record.version });
        before.insert(m.name.clone(), old);
        writes.push((m.name.clone(), s));
    }
    let mut servers = remote_servers(&record, me);
    if from.server != me { servers.insert(from.server.clone()); }
    let mut items = fan_out(servers, gid, record.version, me, Fan::Push);
    for item in &mut items {
        if let OutboxItem::Push { server, joining, .. } = item && *server == moved.server { joining.push(moved.name.clone()); }
    }
    // Sidecars antes do registro: a fila reenvia o `Move` que falhou, e o registro velho o aplica de novo.
    let done = apply(dir, &clears, &writes, "machine_move").map_err(store_refusal)
        .and_then(|()| dir.write_record(&record).map_err(store_refusal))
        .and_then(|()| outbox.enqueue(items).map_err(store_refusal));
    if let Err(refusal) = done {
        restore_logged(dir, &before);
        if let Err(error) = dir.write_record(&before_record) {
            tracing::error!(code = "groups_restore_failed", %gid, error = &error as &dyn std::error::Error, "groups: o registro do grupo não voltou depois da mudança de máquina que falhou");
        }
        return Err(refusal);
    }
    Ok(Some(record))
}

/// O sidecar de quem chega à dona: o grupo, a etiqueta e os vínculos do registro.
fn arriving(dir: &PairDir, me: &str, record: &GroupRecord, member: &Member) -> Sidecar {
    let key = member.key();
    let view = |k: &str| Member::parse(me, k).view(me);
    let mut s = Sidecar {
        peers: record.members.iter().filter(|m| !m.same(member)).map(|m| m.view(me)).collect(),
        task: Some(record.task.clone()), gid: record.gid.clone(),
        harness: record.members.iter().filter(|m| !m.provider.is_empty()).map(|m| (m.view(me), m.provider.clone())).collect(),
        linked_by: record.links.get(&key).map(|p| view(p)),
        linked_children: record.links.iter().filter(|(_, p)| **p == key).map(|(c, _)| view(c)).collect(),
        tag: dir.group_tag(&record.gid).ok().flatten(),
        ..Sidecar::default()
    };
    s.drop_stale_links();
    s
}

/// A dona do grupo de `name` aplica o `Move`: a antiga recusaria o item, e o grupo ficaria com o membro
/// na máquina velha. Sem grupo, grupo só daqui ou dona aqui: sim. `Err` = não deu para perguntar.
pub async fn owner_supports_move(st: &AppState, groups: &GroupService, name: &str) -> Result<bool, GroupError> {
    let Some(link) = groups.link(name).await? else { return Ok(true) };
    let Some(owner) = link.fed.map(|f| f.owner).filter(|o| *o != groups.server_id()) else { return Ok(true) };
    match st.peers.call_group(&owner, reqwest::Method::GET, &format!("/api/groups/{}?with=move", segment(&link.gid)), None).await {
        Ok(answer) => Ok(answer["move"] == true),
        Err(PeerError::OldVersion) => Ok(false),
        Err(error) => Err(io_error(error.text(&owner))),
    }
}

/// `op: leave` na dona: `member` de `origin` saiu. Repetido ou de grupo que não existe mais: nada muda.
pub async fn leave_op(st: &AppState, groups: &GroupService, gid: &str, origin: &str, name: &str) -> Result<Value, Refusal> {
    let version = remove_and_tell(st, groups, gid, Member::new(origin, name, ""), "owner_op_leave").await?.map_or(0, |r| r.version);
    Ok(json!({"protocol": PROTOCOL, "version": version}))
}

/// `op: rename` na dona.
pub async fn rename_op(st: &AppState, groups: &GroupService, gid: &str, origin: &str, from: &str, to: &str) -> Result<Value, Refusal> {
    let me = groups.server_id().to_owned();
    let outbox = of(st, groups).await?.outbox().clone();
    let (dir, gid, from, to) = (groups.dir(), gid.to_owned(), Member::new(origin, from, ""), to.to_owned());
    let version = groups.locked(blocking(move || owner_rename(&dir, &outbox, &me, &gid, &from, &to))).await.map_err(store_refusal)??;
    groups.changed();
    Ok(json!({"protocol": PROTOCOL, "version": version}))
}

/// Par 1:1 antigo que a outra máquina ainda desfaz por `/unpair-remote`, num sidecar já `fed`:
/// `peer` (`srv::x`) sai pela dona.
pub async fn peer_left(st: &AppState, groups: &GroupService, link: &Sidecar, peer: &str) -> Result<(), Refusal> {
    let (Some(fed), Some((srv, name))) = (&link.fed, peer.split_once("::")) else { return Ok(()) };
    let who = Member::new(srv, name, "");
    if fed.owner == groups.server_id() { return remove_and_tell(st, groups, &link.gid, who, "unpair_remote").await.map(drop); }
    let outbox = of(st, groups).await?.outbox().clone();
    let item = OutboxItem::Leave { owner: fed.owner.clone(), gid: link.gid.clone(), member: who.name, origin: who.server };
    blocking(move || outbox.enqueue(vec![item])).await.map_err(store_refusal)?.map_err(store_refusal)
}

/// `remove_members` e, com uma máquina só com membros, a dissolução. Devolve o registro depois da
/// saída e quem daqui ficou sozinho, para quem chamou avisar (`tell_dropped`); `None` sem registro
/// desta dona. Ninguém dos `whos` no registro: nada muda, nem a dissolução.
pub async fn remove_and_dissolve(st: &AppState, groups: &GroupService, gid: &str, whos: &[Member], why: &'static str) -> Result<Option<(GroupRecord, Vec<String>)>, Refusal> {
    let Some((record, mut dropped, changed)) = remove_members(st, groups, gid, whos, why).await? else { return Ok(None) };
    if changed && machines(&record) <= 1 {
        dropped.extend(dissolve(st, groups, gid, whos.iter().map(|w| w.server.clone()).collect(), why).await?);
    }
    Ok(Some((record, dropped)))
}

/// O registro sai, cada outra máquina recebe `Dissolved` e os sidecars daqui viram grupo local
/// comum (sem `fed`, sem membros de outra máquina, com os pares de fora). Devolve quem ficou sozinho.
/// Dona sem membro próprio continua dona enquanto houver membros em duas máquinas.
async fn dissolve(st: &AppState, groups: &GroupService, gid: &str, gone_servers: BTreeSet<String>, why: &'static str) -> Result<Vec<String>, Refusal> {
    let me = groups.server_id().to_owned();
    let outbox = of(st, groups).await?.outbox().for_notices();
    let outside: HashSet<String> = outside_addresses(st);
    let (dir, gid) = (groups.dir(), gid.to_owned());
    let (dropped, orphan) = groups.locked(blocking(move || dissolve_here(&dir, &outbox, &me, &gid, &outside, gone_servers, why)))
        .await.map_err(store_refusal)??;
    groups.changed();
    if let Some(gid) = orphan { groups.archive_contracts(&gid).await.map_err(store_refusal)?; }
    Ok(dropped)
}

/// O disco e a fila da dissolução, sob o lock: devolve quem ficou sozinho e o gid cujo contrato vai
/// ao arquivo.
fn dissolve_here(dir: &PairDir, outbox: &Outbox, me: &str, gid: &str, outside: &HashSet<String>, gone_servers: BTreeSet<String>, why: &str)
    -> Result<(Vec<String>, Option<String>), Refusal> {
    // Alguém pode ter entrado entre a saída e aqui.
    let Some(record) = dir.record(gid).map_err(store_refusal)?.filter(|r| r.owner == me && machines(r) <= 1) else { return Ok((Vec::new(), None)) };
    // Sem membro daqui o grupo segue (ou acaba) noutra máquina: o contrato da dona vai ao arquivo.
    let orphan = (!record.members.iter().any(|m| m.server == me)).then(|| gid.to_owned());
    let mut servers: BTreeSet<String> = record.members.iter().map(|m| m.server.clone()).collect();
    servers.extend(gone_servers);
    servers.remove(me);
    let before: Snapshot = record.members.iter().filter(|m| m.server == me).map(|m| (m.name.clone(), read(dir, &m.name))).collect();
    // O `remove_record` apaga o `.tag`; ilegível não volta (nem saberia como era).
    let tag_before = dir.group_tag(gid).ok();
    let done = (|| {
        let mut dropped = Vec::new();
        for m in record.members.iter().filter(|m| m.server == me) {
            let Some(mut s) = read(dir, &m.name).filter(|s| s.gid == gid) else { continue };
            s.fed = None;
            s.peers.retain(|p| !is_remote(p) || outside.contains(p));
            s.drop_stale_links();
            if s.peers.is_empty() && !s.orq {
                dir.clear_sidecar(&m.name, why).map_err(store_refusal)?;
                dropped.push(m.name.clone());
            } else {
                dir.write_sidecar(&m.name, &s).map_err(store_refusal)?;
            }
        }
        dir.remove_record(gid, why).map_err(store_refusal)?;
        outbox.enqueue(fan_out(servers, gid, record.version + 1, me, Fan::Dissolved)).map_err(store_refusal)?;
        Ok(dropped)
    })();
    // Sem o `Dissolved` na fila as outras máquinas seguiriam no grupo: daqui ele volta como era.
    if done.is_err() {
        restore_logged(dir, &before);
        if let Err(error) = dir.write_record(&record) {
            tracing::error!(code = "groups_restore_failed", %gid, error = &error as &dyn std::error::Error, "groups: o registro do grupo não voltou depois da dissolução que falhou");
        }
        if let Some(tag) = tag_before { restore_tags(dir, &[(gid.to_owned(), tag)]); }
    }
    Ok((done?, orphan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::outbox::{LADDER, OutboxSend};
    use crate::groups::peers::PeerError;
    use crate::groups::service::BoxFuture;

    struct Down;
    impl OutboxSend for Down {
        fn send<'a>(&'a self, _item: &'a OutboxItem) -> BoxFuture<'a, Result<(), PeerError>> { Box::pin(async { Err(PeerError::Transport("fora".into())) }) }
        fn failed(&self, _item: &OutboxItem, _code: &str, _error: &PeerError, _retry: bool) {}
    }

    /// A fila que não grava o `Dissolved` não deixa o grupo meio dissolvido: registro e sidecars
    /// daqui ficam como estavam, e as outras máquinas nunca souberam.
    #[tokio::test]
    async fn dissolve_that_cannot_enqueue_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = PairDir::new(tmp.path().to_path_buf(), tmp.path().join("archive"));
        let record = GroupRecord { protocol: PROTOCOL, gid: "g".into(), owner: "casa".into(), version: 3, task: String::new(),
            members: vec![Member::new("casa", "s0", "claude"), Member::new("casa", "s3", "claude")], outside: Vec::new(), links: Default::default() };
        dir.write_record(&record).unwrap();
        let fed = Some(Fed { owner: "casa".into(), local: true, version: 3 });
        for (name, peer) in [("s0", "s3"), ("s3", "s0")] {
            dir.write_sidecar(name, &Sidecar { peers: vec![peer.into()], gid: "g".into(), fed: fed.clone(), ..Sidecar::default() }).unwrap();
        }
        let tag = super::super::model::GroupTag { label: Some("front".into()), color: Some("blue".into()) };
        dir.write_group_tag("g", Some(&tag)).unwrap();
        let outbox = Outbox::open_with_ladder(tmp.path().join("groups"), std::sync::Arc::new(Down), LADDER.to_vec()).unwrap();
        // O temporário da fila como pasta: a gravação dela falha.
        std::fs::create_dir_all(tmp.path().join("groups/outbox.json.tmp/x")).unwrap();
        let gone = BTreeSet::from(["lab".to_owned()]);
        assert!(dissolve_here(&dir, &outbox, "casa", "g", &HashSet::new(), gone, "test").is_err());
        assert_eq!(dir.record("g").unwrap(), Some(record));
        assert_eq!(dir.group_tag("g").unwrap(), Some(tag), "a etiqueta volta com o registro");
        assert_eq!(read(&dir, "s0").and_then(|s| s.fed), fed);
        assert!(outbox.pending().is_empty());
    }

    fn fed_sidecar(peers: &[&str], version: u64, owner: &str) -> Sidecar {
        Sidecar { peers: peers.iter().map(|p| (*p).to_owned()).collect(), gid: "g".into(),
            fed: Some(Fed { owner: owner.into(), local: true, version }), ..Sidecar::default() }
    }

    fn move_ok(dir: &PairDir, outbox: &Outbox, me: &str) -> Option<GroupRecord> {
        owner_move(dir, outbox, me, "g", &Member::new("casa", "s0", ""), "lab").unwrap_or_else(|Refusal(status, body)| panic!("{status} {body}"))
    }

    fn joining_of(outbox: &Outbox, to: &str) -> Option<Vec<String>> {
        outbox.pending().into_iter().find_map(|i| match i { OutboxItem::Push { server, joining, .. } if server == to => Some(joining), _ => None })
    }

    /// Na dona que fica: o pai muda para `lab`; o registro, o vínculo e a filha daqui apontam para
    /// `lab::s0`, o sidecar dele sai daqui e `lab` o recebe como membro novo.
    #[tokio::test]
    async fn move_at_the_owner_retargets_members_and_links() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = PairDir::new(tmp.path().to_path_buf(), tmp.path().join("archive"));
        let record = GroupRecord { protocol: PROTOCOL, gid: "g".into(), owner: "casa".into(), version: 3, task: "t".into(),
            members: vec![Member::new("casa", "s0", "claude"), Member::new("casa", "s1", "codex"), Member::new("vm", "s2", "claude")],
            outside: Vec::new(), links: [("casa::s1".to_owned(), "casa::s0".to_owned())].into() };
        dir.write_record(&record).unwrap();
        dir.write_sidecar("s0", &Sidecar { linked_children: vec!["s1".into()], ..fed_sidecar(&["s1", "vm::s2"], 3, "casa") }).unwrap();
        dir.write_sidecar("s1", &Sidecar { linked_by: Some("s0".into()), ..fed_sidecar(&["s0", "vm::s2"], 3, "casa") }).unwrap();
        let outbox = Outbox::open_with_ladder(tmp.path().join("groups"), std::sync::Arc::new(Down), LADDER.to_vec()).unwrap();
        let after = move_ok(&dir, &outbox, "casa").expect("registro desta dona");
        let mut keys: Vec<String> = after.members.iter().map(Member::key).collect();
        keys.sort();
        assert_eq!(keys, ["casa::s1", "lab::s0", "vm::s2"]);
        assert_eq!(after.members.iter().find(|m| m.name == "s0").unwrap().provider, "claude", "o provedor vai junto");
        assert_eq!(after.links, [("casa::s1".to_owned(), "lab::s0".to_owned())].into());
        assert_eq!((after.version, dir.record("g").unwrap()), (4, Some(after.clone())));
        assert_eq!(read(&dir, "s0"), None, "a sessão não vive mais aqui");
        let s1 = read(&dir, "s1").unwrap();
        assert_eq!((s1.peers.clone(), s1.linked_by.clone()), (vec!["lab::s0".to_owned(), "vm::s2".to_owned()], Some("lab::s0".to_owned())));
        assert_eq!(s1.fed.unwrap().version, 4);
        assert_eq!(joining_of(&outbox, "lab"), Some(vec!["s0".to_owned()]), "lab cria o sidecar dela");
        assert_eq!(joining_of(&outbox, "vm"), Some(Vec::new()));
        // Repetido (a fila reenvia): nada muda.
        let again = move_ok(&dir, &outbox, "casa").unwrap();
        assert_eq!(again.version, 4);
    }

    /// Duas mudanças da mesma sessão (casa → lab → vm) com a segunda chegando primeiro: a dona recusa
    /// com a recusa que fica na fila, aplica a primeira e depois a segunda, e a sessão termina em vm.
    #[tokio::test]
    async fn a_move_ahead_of_the_previous_one_waits_in_the_queue() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = PairDir::new(tmp.path().to_path_buf(), tmp.path().join("archive"));
        let record = GroupRecord { protocol: PROTOCOL, gid: "g".into(), owner: "vm".into(), version: 2, task: String::new(),
            members: vec![Member::new("vm", "s1", "claude"), Member::new("casa", "s0", "claude")], outside: Vec::new(), links: Default::default() };
        dir.write_record(&record).unwrap();
        dir.write_sidecar("s1", &fed_sidecar(&["casa::s0"], 2, "vm")).unwrap();
        let outbox = Outbox::open_with_ladder(tmp.path().join("groups"), std::sync::Arc::new(Down), LADDER.to_vec()).unwrap();
        let second = owner_move(&dir, &outbox, "vm", "g", &Member::new("lab", "s0", ""), "vm");
        let Err(Refusal(status, body)) = second else { panic!("a segunda mudança não pode valer antes da primeira") };
        assert_eq!((status.as_u16(), body["detail"]["code"].clone()), (409, json!(MOVE_PENDING)));
        let refusal = PeerError::Refused { status: 409, detail: body["detail"].clone() };
        assert_eq!(crate::groups::outbox::verdict(&refusal), crate::groups::outbox::Verdict::Retry, "fica na fila");
        assert_eq!(dir.record("g").unwrap(), Some(record));
        owner_move(&dir, &outbox, "vm", "g", &Member::new("casa", "s0", ""), "lab").ok().flatten().expect("a primeira vale");
        let after = owner_move(&dir, &outbox, "vm", "g", &Member::new("lab", "s0", ""), "vm").ok().flatten().expect("a segunda vale depois");
        let mut keys: Vec<String> = after.members.iter().map(Member::key).collect();
        keys.sort();
        assert_eq!(keys, ["vm::s0", "vm::s1"]);
        assert_eq!(read(&dir, "s0").map(|s| s.peers), Some(vec!["s1".to_owned()]));
    }

    /// A dona é a máquina nova: o sidecar de quem chega nasce aqui com os vínculos do registro, e a
    /// máquina velha recebe o envio que tira o dela.
    #[tokio::test]
    async fn move_into_the_owner_creates_the_arriving_sidecar() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = PairDir::new(tmp.path().to_path_buf(), tmp.path().join("archive"));
        let record = GroupRecord { protocol: PROTOCOL, gid: "g".into(), owner: "lab".into(), version: 5, task: "t".into(),
            members: vec![Member::new("casa", "s0", "claude"), Member::new("casa", "s1", "codex"), Member::new("lab", "s2", "claude")],
            outside: Vec::new(), links: [("casa::s1".to_owned(), "casa::s0".to_owned())].into() };
        dir.write_record(&record).unwrap();
        dir.write_sidecar("s2", &fed_sidecar(&["casa::s0", "casa::s1"], 5, "lab")).unwrap();
        let outbox = Outbox::open_with_ladder(tmp.path().join("groups"), std::sync::Arc::new(Down), LADDER.to_vec()).unwrap();
        move_ok(&dir, &outbox, "lab").unwrap();
        let s0 = read(&dir, "s0").expect("quem chega ganha sidecar");
        assert_eq!((s0.peers.clone(), s0.linked_children.clone(), s0.task.clone()),
            (vec!["casa::s1".to_owned(), "s2".to_owned()], vec!["casa::s1".to_owned()], Some("t".to_owned())));
        assert_eq!(s0.fed, Some(Fed { owner: "lab".into(), local: true, version: 6 }));
        assert_eq!(s0.harness.get("casa::s1").map(String::as_str), Some("codex"));
        assert_eq!(read(&dir, "s2").unwrap().peers, ["s0", "casa::s1"]);
        assert_eq!(joining_of(&outbox, "casa"), Some(Vec::new()), "casa refaz os sidecars dela sem s0");
    }
}
