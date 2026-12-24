//! Guarda fail-closed de sessão compartilhada para WhatsApp, integrações MCP, webhooks, orgs e frota.
//! Impede que uma sessão visível por convidado, par externo ou membro remoto compartilhado acesse recursos
//! exclusivos do dono (ou vaze resultados para o grupo).
//! Grupos entre máquinas próprias do dono (`peers.json`) passam quando o registro da dona não tem par externo
//! e cada peer próprio confirma localmente que seus membros no grupo não têm convidado nem par externo.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request};
use serde_json::{Value, json};
use tower_service::Service;

use crate::groups::exit::segment;
use crate::groups::local::is_remote;
use crate::groups::model::Sidecar;
use crate::groups::peers::PeerError;
use crate::login_guests::{gate::session_life, store::Result as GuestResult};
use crate::routes::AppState;
use crate::session_open::OpenError;
use crate::share::pairs::PairStore;
use crate::share::store::ShareStore;

const ROUTE_BODY_LIMIT: usize = 16 << 20;
const PEER_CHECK_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_UNSHARED_CHECK_BATCH: usize = 64;

/// Mensagens de recusa parametrizadas por consumidor (WhatsApp, Integrações MCP, Orgs, Webhooks, Frota, Mudança).
#[derive(Clone, Copy)]
pub(crate) struct GuardMessages {
    pub shared_refusal: &'static str,
    pub check_failed_prefix: &'static str,
    pub check_failed_suffix: &'static str,
}

impl GuardMessages {
    pub(super) fn failed(&self, why: &str) -> String {
        format!("{}: {why}{}", self.check_failed_prefix, self.check_failed_suffix)
    }
}

pub(super) const WHATSAPP: GuardMessages = GuardMessages {
    shared_refusal: "whatsapp_shared_session: esta sessão tem convidado ou par de fora (convite, convidado \
com login que a vê, par externo, ou membro remoto compartilhado/externo no grupo) e não lê o WhatsApp; use uma sessão só sua",
    check_failed_prefix: "whatsapp_shared_check_failed",
    check_failed_suffix: "; a sessão não lê o WhatsApp sem saber se é compartilhada",
};

pub(crate) const INTEGRATIONS: GuardMessages = GuardMessages {
    shared_refusal: "integration_shared_session: esta sessão tem convidado ou par de fora (convite, convidado \
com login que a vê, par externo, ou membro remoto compartilhado/externo no grupo) e não acessa integrações externas; use uma sessão só sua",
    check_failed_prefix: "integration_shared_session",
    check_failed_suffix: "; a sessão não acessa integrações externas sem saber se é compartilhada",
};

pub(crate) const ORGS: GuardMessages = GuardMessages {
    shared_refusal: "org_shared_session: esta sessão tem convidado ou par de fora e não acessa a empresa nem envia pedidos de par da empresa; use uma sessão só sua",
    check_failed_prefix: "org_shared_session",
    check_failed_suffix: "; a sessão não acessa a empresa sem saber se é compartilhada",
};

pub(crate) const WEBHOOKS: GuardMessages = GuardMessages {
    shared_refusal: "webhook_shared_session: esta sessão tem convidado ou par de fora e não acessa nem manipula webhooks; use uma sessão só sua",
    check_failed_prefix: "webhook_shared_session",
    check_failed_suffix: "; a sessão não acessa webhooks sem saber se é compartilhada",
};

pub(super) const MACHINE_MOVE: GuardMessages = GuardMessages {
    shared_refusal: "machine_move_shared_session: esta sessão tem convidado ou par de fora (convite, convidado \
com login que a vê, ou par externo no grupo) e não pede a mudança de máquina pelo agente (tool ou hangar-send); o dono a pede pelo menu da sessão no app",
    check_failed_prefix: "machine_move_shared_session",
    check_failed_suffix: "; a sessão não muda de máquina pelo agente sem saber se é compartilhada",
};

pub(super) const ACCOUNTS: GuardMessages = GuardMessages {
    shared_refusal: "accounts_shared_session: esta sessão tem convidado ou par de fora (convite, convidado \
com login que a vê, par externo, ou membro remoto compartilhado/externo no grupo) e não muda a ordem das contas do dono; use uma sessão só sua",
    check_failed_prefix: "accounts_shared_check_failed",
    check_failed_suffix: "; a sessão não muda a ordem das contas do dono sem saber se é compartilhada",
};

pub(super) const FLEET: GuardMessages = GuardMessages {
    shared_refusal: "fleet_shared_session: esta sessão tem convidado ou par de fora (convite, convidado \
com login que a vê, par externo, ou membro remoto compartilhado/externo no grupo) e não lê a frota de máquinas do dono; use uma sessão só sua",
    check_failed_prefix: "fleet_shared_check_failed",
    check_failed_suffix: "; a sessão não lê a frota de máquinas do dono sem saber se é compartilhada",
};

/// Resultado da verificação local de compartilhamento respondida a outra máquina própria (`POST /api/groups/{gid}/unshared-check`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LocalSessionsCheck {
    /// Nenhum convite, convidado com login nem par externo ativo nos membros pedidos (nem nos pares locais deles).
    Unshared { remote_members: Vec<String> },
    /// Ao menos um membro (ou par local dele) tem convite, convidado ou par externo ativo.
    Shared,
}

/// Erro de leitura/consistência na verificação local (deve falhar fechado como indisponível).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalCheckError(pub(crate) String);

/// A própria sessão e os membros do grupo dela nesta máquina; `srv::nome` é de outra máquina ou de fora.
pub(super) fn local_members<'a>(me: &'a str, link: Option<&'a Sidecar>) -> Vec<&'a str> {
    let peers = link.into_iter().flat_map(|l| l.peers.iter().map(String::as_str)).filter(|p| !p.contains("::"));
    std::iter::once(me).chain(peers).collect()
}

/// Convite ou par vivo na própria sessão ou num membro do grupo nesta máquina (o grupo repassa o que ela lê).
/// Registro de convite de outra vida com o mesmo nome também conta: na dúvida, recusa.
pub(super) fn shared_here(store: &ShareStore, pairs: &PairStore, me: &str, link: Option<&Sidecar>) -> bool {
    local_members(me, link).iter().any(|m| store.session_has_active(m) || !pairs.by_local(m).is_empty())
}

/// Membro de outra máquina (do dono ou de fora) no grupo.
#[allow(dead_code)]
pub(super) fn has_remote_member(link: Option<&Sidecar>) -> bool {
    link.is_some_and(|l| l.peers.iter().any(|p| is_remote(p)))
}

/// Se o registro da dona de um grupo entre máquinas tem par de fora ou membro de outra máquina.
#[allow(dead_code)]
pub(super) fn record_is_shared(record: &Value, here: &str) -> Option<bool> {
    let outside = record.get("outside")?.as_array()?;
    let members = record.get("members")?.as_array()?;
    let elsewhere = members.iter().any(|m| m.get("server").and_then(Value::as_str) != Some(here));
    Some(!outside.is_empty() || elsewhere)
}

/// Membro de máquina fora do `peers.json` é de outra pessoa: apelido de par externo nunca repete um id de lá.
pub(super) fn outside_member(link: Option<&Sidecar>, own: &HashSet<String>) -> bool {
    link.is_some_and(|l| l.peers.iter().filter_map(|p| p.split_once("::")).any(|(server, _)| !own.contains(server)))
}

/// Como `record_is_shared`, mas só par de fora conta: membro de outra máquina do dono vai junto na mudança.
pub(super) fn record_has_outside(record: &Value) -> Option<bool> {
    record.get("members")?.as_array()?;
    Some(!record.get("outside")?.as_array()?.is_empty())
}

/// Classificação do registro da dona para grupos entre máquinas próprias:
/// - `Ok(remote_members)`: `outside` vazio e todos os membros remotos pertencem a `own`.
/// - `Err(RecordError::Shared)`: há `outside` ou membro de servidor desconhecido fora de `own`.
/// - `Err(RecordError::Malformed)`: registro sem `members`/`outside` válidos.
#[derive(Debug, PartialEq, Eq)]
enum RecordError {
    Shared,
    Malformed,
}

fn record_own_peer_members(
    record: &Value,
    here: &str,
    own: &HashSet<String>,
) -> Result<BTreeMap<String, BTreeSet<String>>, RecordError> {
    let outside = record.get("outside").and_then(Value::as_array).ok_or(RecordError::Malformed)?;
    let members = record.get("members").and_then(Value::as_array).ok_or(RecordError::Malformed)?;
    if !outside.is_empty() {
        return Err(RecordError::Shared);
    }
    let mut remote: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for member in members {
        let server = member
            .get("server")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(RecordError::Malformed)?;
        let name = member
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(RecordError::Malformed)?;
        if server != here {
            if !own.contains(server) {
                return Err(RecordError::Shared);
            }
            remote.entry(server.to_owned()).or_default().insert(name.to_owned());
        }
    }
    Ok(remote)
}

/// Modo de verificação remota:
/// - `VerifyOwnPeers`: diferencia máquinas próprias (`peers.json`) de pares externos e confirma em cada peer próprio
///   (e no registro da dona) que não há convidado nem par externo ativo.
/// - `OutsideOnly`: política do `MACHINE_MOVE` — só bloqueia par de fora no sidecar/registro da dona.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RemotePolicy {
    VerifyOwnPeers,
    OutsideOnly,
}

/// A guarda da mudança de máquina pedida por agente (tool `continue_on_machine` e a rota `POST /move` que o
/// `hangar-send --continuar-em` chama): convite, par de fora aqui ou no registro da dona, convidado com login.
pub(crate) async fn ensure_movable(st: &Arc<AppState>, me: &str) -> Result<(), OpenError> {
    // ponytail: um roteador só de grupos por chamada, para ler o registro da dona quando ela é esta máquina.
    let api = crate::groups::routes::router().with_state(st.clone());
    ensure(st, Some(&api), me, MACHINE_MOVE, RemotePolicy::OutsideOnly)
        .await
        .map_err(move_refusal)
}

/// Alguém de fora (convite, convidado com login, par externo) vê `me` ou o grupo dela: a filha que entrasse no grupo
/// ficaria visível a essa pessoa. Só o que esta máquina sabe, sem rede, porque toda abertura padrão passa por aqui; o
/// que não se confere (o que não se lê, o grupo cuja dona é outra máquina) conta como visto.
pub(crate) async fn seen_from_outside(st: &AppState, me: &str) -> bool {
    seen_here(st, me).await.is_err()
}

async fn seen_here(st: &AppState, me: &str) -> Result<(), String> {
    let messages = MACHINE_MOVE;
    let link = match &st.groups {
        Some(groups) => groups.link_strict(me).await.map_err(|_| messages.failed("grupo da sessão ilegível"))?,
        None => None,
    };
    if outside_member(link.as_ref(), &own_peer_ids(st).await) {
        return Err(messages.shared_refusal.into());
    }
    share_unshared(st, me, link.as_ref(), messages)?;
    let members: Vec<String> = local_members(me, link.as_ref()).into_iter().map(str::to_owned).collect();
    let lives = futures_util::future::join_all(members.iter().map(|m| session_life(st, m))).await;
    guest_unseen(st, members.into_iter().zip(lives).collect(), messages).await?;
    let (Some(link), Some(groups)) = (link, &st.groups) else { return Ok(()) };
    let here = groups.server_id();
    if owner_elsewhere(Some(&link), &here) {
        return Err(messages.failed("a dona do grupo é outra máquina"));
    }
    let Some(fed) = &link.fed else { return Ok(()) };
    let record = fetch_owner_record(st, None, &link.gid, &fed.owner, &here, messages).await?;
    match record_has_outside(&record) {
        Some(false) => Ok(()),
        _ => Err(messages.shared_refusal.into()),
    }
}

/// O grupo entre máquinas cuja dona não é esta: quem está nele só se confere lá.
fn owner_elsewhere(link: Option<&Sidecar>, here: &str) -> bool {
    link.and_then(|l| l.fed.as_ref()).is_some_and(|fed| fed.owner != here)
}

/// O texto da guarda como recusa da rota: compartilhada é 409, não conferida é 503; o código é o mesmo.
fn move_refusal(text: String) -> OpenError {
    let code = MACHINE_MOVE.check_failed_prefix;
    let status = if text == MACHINE_MOVE.shared_refusal { 409 } else { 503 };
    let msg = text.strip_prefix(code).and_then(|rest| rest.strip_prefix(": ")).unwrap_or(&text).to_owned();
    OpenError::new(status, code, msg)
}

/// Recusa se alguma das sessões locais tem convite, par externo ou registro de convites ilegível nesta máquina.
fn share_unshared_list(
    st: &AppState,
    members: &[String],
    messages: GuardMessages,
) -> Result<(), String> {
    match &st.share {
        // Configuração de convidados que não se carregou não prova que não há convite nem par: recusa.
        None if st.share_unavailable => Err(messages.failed("estado de compartilhamento indisponível")),
        // Sem configuração de convites não há convite nem par a conferir.
        None => Ok(()),
        Some(share) if share.store.unreadable() => Err(messages.failed("arquivo de convites ilegível")),
        Some(share) if share.pairs.unreadable() => Err(messages.failed("arquivo de pares externos ilegível")),
        Some(share)
            if members
                .iter()
                .any(|m| share.store.session_has_active(m) || !share.pairs.by_local(m).is_empty()) =>
        {
            Err(messages.shared_refusal.into())
        }
        Some(_) => Ok(()),
    }
}

/// Recusa se a sessão tem convite, par externo ou registro de convites ilegível nesta máquina.
fn share_unshared(
    st: &AppState,
    me: &str,
    link: Option<&Sidecar>,
    messages: GuardMessages,
) -> Result<(), String> {
    let members: Vec<String> = local_members(me, link).into_iter().map(str::to_owned).collect();
    share_unshared_list(st, &members, messages)
}

/// Falha fechada: grupo (ou o `fed` dele), convites, pares externos, convidados, registro da dona ou peers próprios
/// que não se lêem também recusam. Sessões em grupo apenas entre máquinas próprias do dono (`peers.json`) passam
/// quando a dona não tem `outside` e cada peer próprio confirma ausência de convidado/convite/par externo.
pub(crate) async fn ensure_unshared(
    st: &AppState,
    api: &Router,
    me: &str,
    messages: GuardMessages,
) -> Result<(), String> {
    ensure(st, Some(api), me, messages, RemotePolicy::VerifyOwnPeers).await
}

async fn ensure(
    st: &AppState,
    api: Option<&Router>,
    me: &str,
    messages: GuardMessages,
    policy: RemotePolicy,
) -> Result<(), String> {
    let link_fut = async {
        match &st.groups {
            Some(groups) => groups.link_strict(me).await.map_err(|_| messages.failed("grupo da sessão ilegível")),
            None => Ok(None),
        }
    };
    let own_fut = own_peer_ids(st);
    // A vida pela mesma fonte que o porteiro do convidado usa: sessão de outra vida com o mesmo nome não é dele.
    let (link, life, own_peers) = tokio::join!(link_fut, session_life(st, me), own_fut);
    let link = link?;
    // Vale com ou sem configuração de convites: par externo fora de `peers.json` recusa imediatamente.
    if outside_member(link.as_ref(), &own_peers) {
        return Err(messages.shared_refusal.into());
    }
    // Os membros do grupo nesta máquina passam pelas mesmas conferências: o grupo repassa o que a sessão lê.
    let others: Vec<String> = local_members(me, link.as_ref()).into_iter().skip(1).map(str::to_owned).collect();
    let other_lives = futures_util::future::join_all(others.iter().map(|m| session_life(st, m))).await;
    let members: Vec<(String, Option<String>)> = std::iter::once((me.to_owned(), life.clone()))
        .chain(others.iter().cloned().zip(other_lives.iter().cloned()))
        .collect();
    let local_set: HashSet<String> = std::iter::once(me.to_owned()).chain(others.iter().cloned()).collect();
    share_unshared(st, me, link.as_ref(), messages)?;
    let (guests, remote) = tokio::join!(
        guest_unseen(st, members.clone(), messages),
        remote_group_unshared(st, api, link.clone(), &own_peers, &local_set, messages, policy),
    );
    guests.and(remote)?;
    // Revalida convidados, vidas, convites e sidecar após as esperas remotas (ex.: `sees_owner` ativado ou sessão recriada em voo).
    guest_unseen(st, members, messages).await?;
    share_unshared(st, me, link.as_ref(), messages)?;
    let (current_life, current_other_lives) = tokio::join!(
        session_life(st, me),
        futures_util::future::join_all(others.iter().map(|m| session_life(st, m))),
    );
    if current_life != life || current_other_lives != other_lives {
        return Err(messages.failed("vida da sessão alterada durante verificação"));
    }
    if let Some(groups) = &st.groups {
        let current_link = groups
            .link_strict(me)
            .await
            .map_err(|_| messages.failed("grupo da sessão ilegível"))?;
        if current_link != link {
            return Err(messages.failed("estado do grupo alterado durante verificação"));
        }
    }
    Ok(())
}

/// Variante para rotas HTTP fora do MCP (ex.: `/api/sessions/{name}/org-pair-request` e webhooks):
/// executa as mesmas checagens fail-closed de grupo (incluindo verificação nos peers próprios do `peers.json`),
/// convites 8766, pares externos e convidados com login, revalidando a vida de `me` e dos membros locais e
/// devolvendo `(vida, membros_locais)`.
pub(crate) async fn ensure_unshared_http(
    st: &AppState,
    me: &str,
    messages: GuardMessages,
) -> Result<(Option<String>, Vec<String>), String> {
    let link_fut = async {
        match &st.groups {
            Some(groups) => groups.link_strict(me).await.map_err(|_| messages.failed("grupo da sessão ilegível")),
            None => Ok(None),
        }
    };
    let own_fut = own_peer_ids(st);
    let (link, life, own_peers) = tokio::join!(link_fut, session_life(st, me), own_fut);
    let link = link?;
    if outside_member(link.as_ref(), &own_peers) {
        return Err(messages.shared_refusal.into());
    }
    let others: Vec<String> = local_members(me, link.as_ref()).into_iter().skip(1).map(str::to_owned).collect();
    let other_lives = futures_util::future::join_all(others.iter().map(|m| session_life(st, m))).await;
    let members: Vec<(String, Option<String>)> = std::iter::once((me.to_owned(), life.clone()))
        .chain(others.iter().cloned().zip(other_lives.iter().cloned()))
        .collect();
    let local_set: HashSet<String> = std::iter::once(me.to_owned()).chain(others.iter().cloned()).collect();
    share_unshared(st, me, link.as_ref(), messages)?;
    let (guests, remote) = tokio::join!(
        guest_unseen(st, members.clone(), messages),
        remote_group_unshared(st, None, link.clone(), &own_peers, &local_set, messages, RemotePolicy::VerifyOwnPeers),
    );
    guests.and(remote)?;
    // Revalida convidados após as esperas remotas para detectar mudança de `sees_owner` em voo.
    guest_unseen(st, members, messages).await?;
    share_unshared(st, me, link.as_ref(), messages)?;
    let (current_life, current_other_lives) = tokio::join!(
        session_life(st, me),
        futures_util::future::join_all(others.iter().map(|m| session_life(st, m))),
    );
    if current_life != life || current_other_lives != other_lives {
        return Err(messages.failed("vida da sessão alterada durante verificação"));
    }
    if let Some(groups) = &st.groups {
        let current_link = groups
            .link_strict(me)
            .await
            .map_err(|_| messages.failed("grupo da sessão ilegível"))?;
        if current_link != link {
            return Err(messages.failed("estado do grupo alterado durante verificação"));
        }
    }
    let mut all_local = Vec::with_capacity(1 + others.len());
    all_local.push(me.to_owned());
    all_local.extend(others);
    Ok((life, all_local))
}

/// Verificação exclusivamente local chamada pela rota `POST /api/groups/{gid}/unshared-check` de um peer próprio.
/// Nunca faz chamadas remotas recursivas (evita ciclos); vincula cada sessão solicitada ao `expected_gid` do grupo
/// e devolve `remote_members` vistos nos sidecars locais para detectar membros transitivos não verificados.
pub(crate) async fn verify_local_sessions_unshared(
    st: &AppState,
    expected_gid: &str,
    sessions: &[String],
) -> Result<LocalSessionsCheck, LocalCheckError> {
    let own_peers = own_peer_ids(st).await;
    let mut initial_links: Vec<(String, Option<Sidecar>)> = Vec::with_capacity(sessions.len());
    let mut all_local: BTreeSet<String> = BTreeSet::new();
    let mut remote_members: BTreeSet<String> = BTreeSet::new();

    for name in sessions {
        all_local.insert(name.clone());
        let link = match &st.groups {
            Some(groups) => groups
                .link_strict(name)
                .await
                .map_err(|_| LocalCheckError("grupo da sessão ilegível".into()))?,
            None => return Err(LocalCheckError("serviço de grupos indisponível".into())),
        };
        let Some(ref sc) = link else {
            return Err(LocalCheckError(format!(
                "sessão '{name}' não tem sidecar do grupo '{expected_gid}'"
            )));
        };
        if sc.gid != expected_gid {
            return Err(LocalCheckError(format!(
                "sessão '{name}' pertence a outro grupo nesta máquina"
            )));
        }
        if outside_member(link.as_ref(), &own_peers) {
            return Ok(LocalSessionsCheck::Shared);
        }
        for peer in &sc.peers {
            if is_remote(peer) {
                remote_members.insert(peer.clone());
            } else {
                all_local.insert(peer.clone());
            }
        }
        initial_links.push((name.clone(), link));
    }

    let local_list: Vec<String> = all_local.into_iter().collect();
    let lives = futures_util::future::join_all(local_list.iter().map(|m| session_life(st, m))).await;
    let members_with_lives: Vec<(String, Option<String>)> =
        local_list.iter().cloned().zip(lives.iter().cloned()).collect();

    if let Err(err) = check_local_stores(st, &local_list) {
        return err;
    }
    if let Err(err) = check_local_guests(st, members_with_lives).await {
        return err;
    }
    if let Err(err) = check_local_stores(st, &local_list) {
        return err;
    }
    let current_lives = futures_util::future::join_all(local_list.iter().map(|m| session_life(st, m))).await;
    if current_lives != lives {
        return Err(LocalCheckError("vida da sessão alterada durante verificação".into()));
    }
    if let Some(groups) = &st.groups {
        for (name, previous) in &initial_links {
            let current = groups
                .link_strict(name)
                .await
                .map_err(|_| LocalCheckError("grupo da sessão ilegível".into()))?;
            if current != *previous {
                return Err(LocalCheckError("estado do grupo alterado durante verificação".into()));
            }
        }
    }
    Ok(LocalSessionsCheck::Unshared {
        remote_members: remote_members.into_iter().collect(),
    })
}

fn check_local_stores(
    st: &AppState,
    members: &[String],
) -> Result<(), Result<LocalSessionsCheck, LocalCheckError>> {
    match &st.share {
        None if st.share_unavailable => Err(Err(LocalCheckError("estado de compartilhamento indisponível".into()))),
        None => Ok(()),
        Some(share) if share.store.unreadable() => Err(Err(LocalCheckError("arquivo de convites ilegível".into()))),
        Some(share) if share.pairs.unreadable() => Err(Err(LocalCheckError("arquivo de pares externos ilegível".into()))),
        Some(share)
            if members
                .iter()
                .any(|m| share.store.session_has_active(m) || !share.pairs.by_local(m).is_empty()) =>
        {
            Err(Ok(LocalSessionsCheck::Shared))
        }
        Some(_) => Ok(()),
    }
}

async fn check_local_guests(
    st: &AppState,
    members: Vec<(String, Option<String>)>,
) -> Result<(), Result<LocalSessionsCheck, LocalCheckError>> {
    let guests = st.login_guests.store.clone();
    let seen = tokio::task::spawn_blocking(move || -> GuestResult<bool> {
        for (name, life) in &members {
            if guests.seen_by_any_guest(name, life.as_deref())? {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .await
    .map_err(|_| Err(LocalCheckError("leitura dos convidados interrompida".into())))?
    .map_err(|_| Err(LocalCheckError("arquivo de convidados ilegível".into())))?;
    if seen {
        Err(Ok(LocalSessionsCheck::Shared))
    } else {
        Ok(())
    }
}

async fn own_peer_ids(st: &AppState) -> HashSet<String> {
    let peers = st.peers.clone();
    let mut own = tokio::task::spawn_blocking(move || peers.ids()).await.unwrap_or_default();
    let here = st
        .groups
        .as_ref()
        .map(|g| g.server_id().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| st.current_server_id());
    if !here.is_empty() {
        own.insert(here);
    }
    own
}

/// Nenhum convidado com login vê a sessão nem um membro do grupo dela nesta máquina (nome e vida de cada um).
async fn guest_unseen(
    st: &AppState,
    members: Vec<(String, Option<String>)>,
    messages: GuardMessages,
) -> Result<(), String> {
    let guests = st.login_guests.store.clone();
    let seen = tokio::task::spawn_blocking(move || -> GuestResult<bool> {
        for (name, life) in &members {
            if guests.seen_by_any_guest(name, life.as_deref())? {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .await
    .map_err(|_| messages.failed("leitura dos convidados interrompida"))?
    .map_err(|_| messages.failed("arquivo de convidados ilegível"))?;
    if seen {
        Err(messages.shared_refusal.into())
    } else {
        Ok(())
    }
}

/// Verifica registro da dona e (em `RemotePolicy::VerifyOwnPeers`) confirma em cada peer próprio envolvido no grupo
/// que não há convite, convidado com login nem par externo ativo lá.
async fn remote_group_unshared(
    st: &AppState,
    api: Option<&Router>,
    link: Option<Sidecar>,
    own_peers: &HashSet<String>,
    local_members_set: &HashSet<String>,
    messages: GuardMessages,
    policy: RemotePolicy,
) -> Result<(), String> {
    let (Some(link), Some(groups)) = (link, &st.groups) else {
        return Ok(());
    };
    let here = groups.server_id();
    let mut remote_by_server: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for peer in &link.peers {
        if let Some((server, name)) = peer.split_once("::")
            && server != here
        {
            if !own_peers.contains(server) {
                return Err(messages.shared_refusal.into());
            }
            remote_by_server
                .entry(server.to_owned())
                .or_default()
                .insert(name.to_owned());
        }
    }

    if let Some(fed) = &link.fed {
        let record = fetch_owner_record(st, api, &link.gid, &fed.owner, &here, messages).await?;
        match policy {
            RemotePolicy::OutsideOnly => match record_has_outside(&record) {
                Some(false) => {}
                Some(true) => return Err(messages.shared_refusal.into()),
                None => {
                    return Err(messages.failed(&format!(
                        "a dona '{}' não disse quem está no grupo",
                        fed.owner
                    )));
                }
            },
            RemotePolicy::VerifyOwnPeers => match record_own_peer_members(&record, &here, own_peers) {
                Ok(from_record) => {
                    for (srv, names) in from_record {
                        remote_by_server.entry(srv).or_default().extend(names);
                    }
                }
                Err(RecordError::Shared) => return Err(messages.shared_refusal.into()),
                Err(RecordError::Malformed) => {
                    return Err(messages.failed(&format!(
                        "a dona '{}' não disse quem está no grupo",
                        fed.owner
                    )));
                }
            },
        }
    }

    if policy == RemotePolicy::OutsideOnly || remote_by_server.is_empty() {
        return Ok(());
    }

    verify_remote_peers_unshared(
        st,
        &link.gid,
        &here,
        own_peers,
        local_members_set,
        &remote_by_server,
        messages,
    )
    .await
}

async fn fetch_owner_record(
    st: &AppState,
    api: Option<&Router>,
    gid: &str,
    owner: &str,
    here: &str,
    messages: GuardMessages,
) -> Result<Value, String> {
    let path = format!("/api/groups/{}", segment(gid));
    if owner == here {
        if let Some(router) = api {
            local_group_get(st, router, &path)
                .await
                .map_err(|e| messages.failed(&format!("registro do grupo: {e}")))
        } else {
            let Some(groups) = st.groups.clone() else {
                return Err(messages.failed("serviço de grupos indisponível"));
            };
            let gid = gid.to_owned();
            let here_owned = here.to_owned();
            tokio::task::spawn_blocking(move || {
                let dir = groups.dir();
                match dir.record(&gid) {
                    Ok(Some(record)) if record.owner == here_owned => {
                        serde_json::to_value(record).map_err(|e| e.to_string())
                    }
                    Ok(_) => Err("grupo inexistente na dona".into()),
                    Err(e) => Err(e.to_string()),
                }
            })
            .await
            .map_err(|_| messages.failed("leitura do registro do grupo interrompida"))?
            .map_err(|e| messages.failed(&format!("registro do grupo: {e}")))
        }
    } else {
        tokio::time::timeout(
            PEER_CHECK_TIMEOUT,
            st.peers.call_group(owner, reqwest::Method::GET, &path, None),
        )
        .await
        .map_err(|_| messages.failed(&format!("{owner}: tempo esgotado ao ler o registro do grupo")))?
        .map_err(|e| messages.failed(&e.text(owner)))
    }
}

async fn verify_remote_peers_unshared(
    st: &AppState,
    gid: &str,
    here: &str,
    own_peers: &HashSet<String>,
    local_members_set: &HashSet<String>,
    remote_by_server: &BTreeMap<String, BTreeSet<String>>,
    messages: GuardMessages,
) -> Result<(), String> {
    let path = format!("/api/groups/{}/unshared-check", segment(gid));
    let mut batches: Vec<(String, Vec<String>)> = Vec::new();
    for (server, sessions) in remote_by_server {
        let all: Vec<String> = sessions.iter().cloned().collect();
        for chunk in all.chunks(MAX_UNSHARED_CHECK_BATCH) {
            batches.push((server.clone(), chunk.to_vec()));
        }
    }
    let checks = batches.into_iter().map(|(server, chunk)| {
        let peers = st.peers.clone();
        let path = path.clone();
        let body = json!({"sessions": chunk});
        async move {
            let res = tokio::time::timeout(
                PEER_CHECK_TIMEOUT,
                peers.call_group(&server, reqwest::Method::POST, &path, Some(&body)),
            )
            .await;
            (server, res)
        }
    });

    for (server, res) in futures_util::future::join_all(checks).await {
        let val = match res {
            Ok(Ok(val)) => val,
            Ok(Err(PeerError::OldVersion)) => {
                return Err(messages.failed(&format!(
                    "{server}: versão do Hangar sem verificação remota de compartilhamento"
                )));
            }
            Ok(Err(e)) => return Err(messages.failed(&e.text(&server))),
            Err(_) => {
                return Err(messages.failed(&format!(
                    "{server}: tempo esgotado ao verificar compartilhamento"
                )));
            }
        };
        match val.get("unshared").and_then(Value::as_bool) {
            Some(true) => {
                if let Some(remotes) = val.get("remote_members").and_then(Value::as_array) {
                    for entry in remotes {
                        let Some(addr) = entry.as_str() else {
                            return Err(messages.failed(&format!(
                                "{server}: resposta inválida na verificação de compartilhamento"
                            )));
                        };
                        let Some((srv, sess)) = addr.split_once("::") else {
                            continue;
                        };
                        if srv == here {
                            if !local_members_set.contains(sess) {
                                return Err(messages.failed(&format!(
                                    "{server}: membro local '{sess}' do grupo não conferido nesta máquina"
                                )));
                            }
                        } else if !own_peers.contains(srv) {
                            return Err(messages.shared_refusal.into());
                        } else if !remote_by_server.get(srv).is_some_and(|set| set.contains(sess)) {
                            return Err(messages.failed(&format!(
                                "{server}: membro remoto '{addr}' não conferido neste grupo"
                            )));
                        }
                    }
                }
            }
            Some(false) => return Err(messages.shared_refusal.into()),
            None => {
                return Err(messages.failed(&format!(
                    "{server}: resposta inválida na verificação de compartilhamento"
                )));
            }
        }
    }
    Ok(())
}

async fn local_group_get(st: &AppState, api: &Router, path: &str) -> Result<Value, String> {
    let Ok(mut request) = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("user-agent", "hangar-mcp")
        .header("authorization", format!("Bearer {}", st.cfg.auth_token))
        .body(Body::empty())
    else {
        return Err("caminho inválido".into());
    };
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))));
    let Ok(response) = api.clone().call(request).await;
    let status = response.status().as_u16();
    let raw = axum::body::to_bytes(response.into_body(), ROUTE_BODY_LIMIT)
        .await
        .unwrap_or_default();
    let value: Value = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({"detail": String::from_utf8_lossy(&raw)}));
    if (200..300).contains(&status) {
        Ok(value)
    } else {
        let d = &value["detail"];
        let msg = d["msg"]
            .as_str()
            .or_else(|| d.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| if d.is_null() { format!("HTTP {status}") } else { d.to_string() });
        Err(match d["code"].as_str() {
            Some(code) => format!("{code}: {msg}"),
            None => msg,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::login_guests::store::Store as GuestStore;
    use crate::share::pairs::ExternalPair;
    use crate::share::store::Kind;

    fn stores(dir: &std::path::Path) -> (ShareStore, PairStore) {
        (
            ShareStore::open(dir.join("shares.json"), Arc::new(|| 1_000.0)),
            PairStore::open(dir.join("external_pairs.json")),
        )
    }

    fn external(local: &str) -> ExternalPair {
        ExternalPair {
            share_id: "sh1".into(),
            local_session: local.into(),
            alias: "ana".into(),
            peer_owner: "Ana".into(),
            peer_session: "dela".into(),
            peer_address: "https://ana.tail.ts.net:8443".into(),
            peer_token: "t".repeat(24),
            created_at: 1.0,
        }
    }

    fn group(peers: &[&str]) -> Sidecar {
        Sidecar {
            peers: peers.iter().map(|p| (*p).to_owned()).collect(),
            gid: "g1".into(),
            ..Sidecar::default()
        }
    }

    #[test]
    fn shared_here_detects_invites_external_pairs_and_local_group_peers() {
        let dir = tempfile::tempdir().unwrap();
        let (store, pairs) = stores(dir.path());
        assert!(!shared_here(&store, &pairs, "s0", None));
        assert!(!shared_here(&store, &pairs, "s0", Some(&group(&["s1", "s2"]))));

        store.create("s1", None, Kind::Share, false).unwrap();
        assert!(shared_here(&store, &pairs, "s1", None));
        assert!(!shared_here(&store, &pairs, "s0", None));
        assert!(shared_here(&store, &pairs, "s0", Some(&group(&["s1"]))));

        pairs.add(external("s2")).unwrap();
        assert!(shared_here(&store, &pairs, "s2", None));
        assert!(shared_here(&store, &pairs, "s0", Some(&group(&["s2", "ana::dela"]))));
    }

    #[test]
    fn has_remote_member_and_record_is_shared_fail_closed() {
        assert!(!has_remote_member(None));
        assert!(!has_remote_member(Some(&group(&["s1", "s2"]))));
        assert!(has_remote_member(Some(&group(&["s1", "lab::s1"]))));
        assert!(has_remote_member(Some(&group(&["ana::dela"]))));

        let local = json!([{"server": "casa", "name": "s0"}, {"server": "casa", "name": "s1"}]);
        assert_eq!(record_is_shared(&json!({"members": local, "outside": []}), "casa"), Some(false));
        assert_eq!(
            record_is_shared(&json!({"members": local, "outside": [{"server": "lab", "address": "ana::dela"}]}), "casa"),
            Some(true)
        );
        let remote = json!([{"server": "casa", "name": "s0"}, {"server": "lab", "name": "s1"}]);
        assert_eq!(record_is_shared(&json!({"members": remote, "outside": []}), "casa"), Some(true));
        assert_eq!(record_is_shared(&json!({"members": local}), "casa"), None);
    }

    #[test]
    fn record_own_peer_members_distinguishes_own_peers_from_outside_and_unknown_servers() {
        let own: HashSet<String> = ["casa".to_owned(), "lab".to_owned()].into();
        let remote = json!([{"server": "casa", "name": "s0"}, {"server": "lab", "name": "s1"}]);
        let found = record_own_peer_members(&json!({"members": remote, "outside": []}), "casa", &own).unwrap();
        assert_eq!(found.get("lab").unwrap(), &BTreeSet::from(["s1".to_owned()]));
        assert!(!found.contains_key("casa"));

        assert_eq!(
            record_own_peer_members(
                &json!({"members": remote, "outside": [{"server": "lab", "address": "ana::dela"}]}),
                "casa",
                &own,
            ),
            Err(RecordError::Shared),
        );
        let unknown = json!([{"server": "casa", "name": "s0"}, {"server": "estranho", "name": "s1"}]);
        assert_eq!(
            record_own_peer_members(&json!({"members": unknown, "outside": []}), "casa", &own),
            Err(RecordError::Shared),
        );
        assert_eq!(
            record_own_peer_members(&json!({"members": remote}), "casa", &own),
            Err(RecordError::Malformed),
        );
    }

    #[test]
    fn only_someone_else_counts_for_the_machine_move() {
        let own: HashSet<String> = ["lab".to_owned()].into();
        assert!(!outside_member(None, &own));
        assert!(!outside_member(Some(&group(&["s1", "lab::s1"])), &own), "outra máquina do dono vai junto");
        assert!(outside_member(Some(&group(&["s1", "ana::dela"])), &own), "par de fora");
        assert!(outside_member(Some(&group(&["lab::s1"])), &Default::default()), "fora do peers.json não é do dono");

        let remote = json!([{"server": "casa", "name": "s0"}, {"server": "lab", "name": "s1"}]);
        assert_eq!(record_has_outside(&json!({"members": remote, "outside": []})), Some(false));
        assert_eq!(record_has_outside(&json!({"members": remote, "outside": [{"server": "lab", "address": "ana::dela"}]})), Some(true));
        assert_eq!(record_has_outside(&json!({"members": remote})), None, "sem a lista, não dá para saber");
        assert!(MACHINE_MOVE.shared_refusal.starts_with("machine_move_shared_session:"));
    }

    #[tokio::test]
    async fn ensure_movable_fails_closed_and_maps_to_the_route_refusal() {
        let home = tempfile::tempdir().unwrap();
        let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(home.path(), false)).ok().unwrap();
        (st.groups, st.share, st.share_unavailable) = (None, None, true);
        let st = Arc::new(st);
        let error = ensure_movable(&st, "eu").await.unwrap_err();
        assert_eq!((error.status, error.code), (503, Some("machine_move_shared_session")));
        assert!(error.msg.starts_with("estado de compartilhamento indisponível"), "{}", error.msg);

        // A filha pelo padrão não entra em grupo que não se sabe se é visto de fora.
        assert!(seen_from_outside(&st, "eu").await);
        let mut st = Arc::try_unwrap(st).ok().unwrap();
        st.share_unavailable = false;
        assert!(!seen_from_outside(&st, "eu").await, "sem grupo, convite nem convidado: ninguém de fora vê");

        let shared = move_refusal(MACHINE_MOVE.shared_refusal.to_owned());
        assert_eq!((shared.status, shared.code), (409, Some("machine_move_shared_session")));
        assert!(shared.msg.starts_with("esta sessão tem convidado"), "{}", shared.msg);
    }

    /// A abertura padrão não pergunta à dona de outra máquina: o grupo dela conta como visto de fora.
    #[test]
    fn a_group_owned_by_another_machine_is_not_checked_from_here() {
        use crate::groups::model::Fed;
        let fed = |owner: &str| Sidecar { fed: Some(Fed { owner: owner.into(), local: false, version: 1 }), ..group(&["lab::s1"]) };
        assert!(owner_elsewhere(Some(&fed("lab")), "casa"));
        assert!(!owner_elsewhere(Some(&fed("casa")), "casa"), "a dona é esta: o registro se lê aqui");
        assert!(!owner_elsewhere(Some(&group(&["s1"])), "casa"), "grupo só desta máquina");
        assert!(!owner_elsewhere(None, "casa"));
    }

    #[test]
    fn messages_preserve_prefixes_for_whatsapp_and_integrations() {
        assert!(WHATSAPP.shared_refusal.starts_with("whatsapp_shared_session:"));
        assert!(WHATSAPP.failed("x").starts_with("whatsapp_shared_check_failed: x"));
        assert!(INTEGRATIONS.shared_refusal.starts_with("integration_shared_session:"));
        assert!(INTEGRATIONS.failed("x").starts_with("integration_shared_session: x"));
    }

    #[test]
    fn login_guest_and_corrupted_guests_store_are_caught() {
        let dir = tempfile::tempdir().unwrap();
        let store = GuestStore::new(dir.path().join("guests.json"));
        store.create("ana", &dir.path().to_string_lossy(), false, true, "ana".into(), "tok-a".into()).unwrap();
        assert!(!store.seen_by_any_guest("s0", None).unwrap());
        store.claim("s1", "ana", Some("v1")).unwrap();
        assert!(store.seen_by_any_guest("s1", Some("v1")).unwrap());
        std::fs::write(dir.path().join("guests.json"), "{torto").unwrap();
        assert!(store.seen_by_any_guest("s0", None).is_err());
    }
}
