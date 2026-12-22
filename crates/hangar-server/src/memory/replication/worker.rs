use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hangar_core::ids::sha256_hex;
use hangar_memory::{
    Error,
    replica::Cursor,
    seal::{Envelope, Identity},
    settings,
};

use hangar_memory::seal::Card;

use super::{
    AppState, Attempt, COUNTED_EXCHANGE, DEPOSIT, LINK, Link, Pending,
    depot::{self, Operation, Reply, RequestBox},
    approved, locked,
    protocol::{self, ticket},
    warn_due,
};

/// Intervalo mínimo para repetir o aviso de um mesmo peer ou depósito que continua fora do ar.
pub(super) const UNAVAILABLE_REPEAT: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
struct UnavailableGate {
    reported: HashMap<(String, &'static str), Duration>,
}

impl UnavailableGate {
    /// Avisa na primeira queda e só repete após `UNAVAILABLE_REPEAT`, evitando um `warn` por minuto
    /// enquanto uma máquina da frota permanece desligada.
    fn should_report(&mut self, peer: &str, code: &'static str, now: Duration) -> bool {
        let key = (peer.to_owned(), code);
        if self
            .reported
            .get(&key)
            .is_some_and(|last| now.saturating_sub(*last) < UNAVAILABLE_REPEAT)
        {
            return false;
        }
        self.reported.insert(key, now);
        true
    }

    /// Limpa entradas de peers que voltaram a responder na rodada sem voltar a falhar no mesmo código.
    fn clear_recovered(&mut self, ok_peers: &HashSet<String>, failed: &HashSet<(String, &'static str)>) {
        self.reported
            .retain(|(peer, code), _| !ok_peers.contains(peer) || failed.contains(&(peer.clone(), *code)));
    }

    fn clear(&mut self) {
        self.reported.clear();
    }
}

pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let born = Instant::now();
        let mut unavailable = UnavailableGate::default();
        let mut wait = Duration::ZERO;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait)=>(),
                _ = st.memory_sync.wake.notified()=>(),
            }
            wait = Duration::from_secs(45);
            // Também com a memória desligada: desligar é uma escolha que as outras máquinas recebem.
            if let Err(error) = crate::memory::shared::push(&st).await {
                tracing::debug!(?error, "Configurações da memória ainda não entregues");
            }
            if let Err(error) = crate::memory::forget::push(&st).await {
                tracing::debug!(?error, "Projetos esquecidos ainda não entregues");
            }
            let Ok(state) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !state.enabled {
                unavailable.clear();
                continue;
            }
            let generation = state.generation;
            match crate::memory::forget::sweep(&st, generation).await {
                // Lista ilegível ou disco com problema: a memória inteira fica indisponível, então aparece.
                Err(error @ Error::Unavailable) => tracing::warn!(code = "memory_forget_unavailable", ?error, "Limpeza de projeto esquecido falhou"),
                Err(error) => tracing::debug!(?error, "Limpeza de projeto esquecido adiada"),
                Ok(()) => {}
            }
            if let Err(error) = link_fleet(&st, generation).await {
                tracing::debug!(?error, "Vínculo automático da memória adiado");
            }
            let links = locked(&st, generation, move |root, book| {
                if book.hosting
                    && let Err(error) = depot::expire(root, book.generation)
                    && warn_due("depot/expire".to_owned())
                {
                    tracing::warn!(code = "memory_depot_unavailable", ?error, "Limpeza do depósito falhou; a sincronização segue");
                }
                // Sem ler a aprovação não há troca: o vínculo espera sem ocupar a volta.
                Ok(book.links.iter().filter(|link| matches!(approved(root, link), Ok(true))).cloned().collect::<Vec<Link>>())
            })
            .await;
            let links = match links {
                Ok(links) => links,
                Err(error) => {
                    // `Disabled`: a memória foi desligada no meio da volta.
                    if !matches!(error, Error::Disabled) && warn_due("links".to_owned()) {
                        tracing::warn!(code = "memory_sync_links_unreadable", ?error, "Vínculos da memória ilegíveis; nada sincroniza até voltarem a ser lidos");
                    }
                    continue;
                }
            };
            let machine = st.current_server_id();
            let peers = st.peers.enabled_ids();
            let mut key = None;
            // Sem depósito, cada vínculo com uma máquina fora do ar esperaria o prazo inteiro.
            let mut offline = HashSet::new();
            let mut ok_peers = HashSet::new();
            let mut failed_codes: HashSet<(String, &'static str)> = HashSet::new();
            for link in links.iter().filter(|v| v.active(&machine, &peers)) {
                if link.relay.is_none() && offline.contains(link.local.peer()) {
                    // A recusa de antes não vale mais: agora a máquina nem responde.
                    if link.problem.as_deref() == Some("refused") {
                        record_problem(&st, generation, link, None).await;
                    }
                    continue;
                }
                if key.is_none() {
                    key = Some(st.memory_sync.key(false).await)
                }
                let problem = match key.as_ref() {
                    Some(Ok(identity)) if identity.verify_local(&link.local).is_ok() => {
                        match run(&st, generation, identity, link).await {
                            Ok((more, problem)) => {
                                if problem.is_none() {
                                    ok_peers.insert(link.local.peer().to_owned());
                                }
                                if more {
                                    wait = Duration::from_secs(1)
                                }
                                problem
                            }
                            Err(reason) => Some(reason),
                        }
                    }
                    _ => Some("key"),
                };
                if problem == Some("unreachable") {
                    offline.insert(link.local.peer().to_owned());
                }
                let problem = match problem {
                    Some(reason @ ("offline" | "unreachable" | "relay" | "gap")) => {
                        let code = if matches!(reason, "offline" | "unreachable") {
                            "memory_sync_unavailable"
                        } else {
                            "memory_depot_unavailable"
                        };
                        failed_codes.insert((link.local.peer().to_owned(), code));
                        if unavailable.should_report(link.local.peer(), code, born.elapsed()) {
                            crate::problem_gate::report_hidden(
                                &st.diag,
                                "",
                                code,
                                Some(reason),
                                None,
                            );
                        }
                        None
                    }
                    Some("refused") => {
                        let (scope, peer) = (link.local.scope(), link.local.peer());
                        if warn_due(format!("refused/{scope}/{peer}")) {
                            tracing::warn!(code = "memory_sync_refused", scope, "A outra máquina respondeu e recusou as notas; a tentativa se repete");
                        }
                        Some("refused")
                    }
                    other => other,
                };
                record_problem(&st, generation, link, problem).await;
            }
            unavailable.clear_recovered(&ok_peers, &failed_codes);
        }
    })
}

async fn record_problem(st: &AppState, generation: u64, link: &Link, problem: Option<&'static str>) {
    // Regravar o mesmo estado relia o livro inteiro uma vez por vínculo a cada volta.
    if link.problem.as_deref() == problem {
        return;
    }
    let outcome = link
        .access(st, generation, move |_, live| {
            live.problem = problem.map(str::to_owned);
            Ok(())
        })
        .await;
    if matches!(outcome, Err(Error::Unavailable)) {
        tracing::warn!(
            code = "memory_sync_unavailable",
            "Falha ao registrar o estado da sincronização"
        );
    }
}

/// Liga cada escopo local (projetos e camadas) a cada máquina ativa da frota que ainda não o
/// tem aprovado. Máquina fora do ar fica para a próxima volta sem travar as outras.
pub(super) async fn link_fleet(st: &Arc<AppState>, generation: u64) -> Result<(), Error> {
    let (machine, peers) = super::fleet(st);
    if machine.is_empty() || peers.is_empty() {
        return Ok(());
    }
    let (wanted, me) = (peers.clone(), machine.clone());
    let missing = locked(st, generation, move |root, book| {
        // Um vínculo feito com outro nome desta máquina não vale mais e se refaz.
        let linked: HashSet<(&str, &str)> = book
            .links
            .iter()
            .filter(|link| link.remote.is_some() && link.local.machine() == me)
            .map(|link| (link.local.scope(), link.local.peer()))
            .collect();
        let mut missing = Vec::new();
        let forgotten = hangar_memory::forget::read(root)?.ids;
        for project in hangar_memory::project::list_projects(root)? {
            if settings::paused(root, &project.id) || forgotten.contains(&project.id) {
                continue;
            }
            for peer in &wanted {
                if !linked.contains(&(project.id.as_str(), peer.as_str())) {
                    missing.push((project.id.clone(), project.label.clone(), peer.clone()));
                }
            }
        }
        Ok(missing)
    })
    .await?;
    if missing.is_empty() {
        return Ok(());
    }
    let key = protocol::link_key(st, generation).await?;
    let mut offline = HashSet::new();
    for (scope, label, peer) in missing {
        if offline.contains(&peer) {
            continue;
        }
        match link_scope(st, generation, &key, &machine, &peer, &scope, &label).await {
            Ok(true) => (),
            Ok(false) => {
                offline.insert(peer);
            }
            // A memória foi desligada no meio: nada mais desta volta vale.
            Err(error @ Error::Disabled) => return Err(error),
            Err(error) => {
                if warn_due(format!("link/{scope}/{peer}")) {
                    tracing::warn!(code = "memory_sync_link_failed", scope = scope.as_str(), ?error, "Vínculo de um projeto adiado; os outros seguem");
                }
            }
        }
    }
    Ok(())
}

/// Oferece um escopo a uma máquina e aprova a resposta dela; `false` quando ela está fora do ar.
async fn link_scope(
    st: &Arc<AppState>,
    generation: u64,
    key: &Arc<Identity>,
    machine: &str,
    peer: &str,
    scope: &str,
    label: &str,
) -> Result<bool, Error> {
    let (offer_key, me, to, id) = (key.clone(), machine.to_owned(), peer.to_owned(), scope.to_owned());
    let (local, retired) = locked(st, generation, move |root, book| {
        let (card, created) = book.offer(&offer_key, &me, &to, &id)?;
        if created {
            book.save(root)?;
        }
        Ok((card, book.take_retired()))
    })
    .await?;
    for old in retired {
        purge(st.clone(), old);
    }
    let offer = protocol::Offer {
        card: local.encode()?,
        label: offer_label(label),
    };
    let answer = match protocol::call::<protocol::Answer>(st, peer, LINK, &offer).await {
        Ok(answer) => answer,
        Err(Error::Unavailable) => return Ok(false),
        Err(_) => return Ok(true),
    };
    let Ok(remote) = Card::decode(answer.card.trim()) else {
        return Ok(true);
    };
    if remote.machine() != peer || remote.peer() != machine || remote.scope() != scope {
        return Ok(true);
    }
    let (approve_key, me) = (key.clone(), machine.to_owned());
    let retired = locked(st, generation, move |root, book| {
        book.approve(root, &approve_key, &me, remote)?;
        book.save(root)?;
        Ok(book.take_retired())
    })
    .await?;
    for old in retired {
        purge(st.clone(), old);
    }
    Ok(true)
}

/// O rótulo como a outra máquina aceita: sem caracteres de controle e com até 256 bytes. O
/// rótulo guardado aqui e o escopo não mudam.
fn offer_label(label: &str) -> String {
    let mut clean = String::new();
    for c in label.chars().map(|c| if c.is_control() { ' ' } else { c }) {
        if clean.len() + c.len_utf8() > 256 {
            break;
        }
        clean.push(c);
    }
    clean
}

/// Se há mais a trocar logo e o problema que ficou apesar do que foi entregue.
async fn run(
    st: &AppState,
    generation: u64,
    key: &Identity,
    link: &Link,
) -> Result<(bool, Option<&'static str>), &'static str> {
    let (data, end, more) = link
        .prepare(st, generation, key, false)
        .await
        .map_err(|_| "storage")?;
    let id = ticket(&data).map_err(|_| "storage")?;
    let direct = protocol::call::<Envelope>(st, link.local.peer(), COUNTED_EXCHANGE, &data).await;
    let failure = match &direct {
        Err(Error::Unavailable) => "unreachable",
        // Está no ar e respondeu que não: diferente de estar desligada.
        Err(Error::Disabled | Error::Invalid) => "refused",
        _ => "offline",
    };
    if let Ok(ack) = direct {
        let (cursor, refused) = link.receipt(key, &id, ack).map_err(|_| "key")?;
        let gap = cursor != end;
        link.access(st, generation, move |store, live| {
            if hangar_memory::replica::is_current(store, &cursor)? {
                while let Some(first) = live.pending.first() {
                    if first.end.seq > cursor.seq
                        || !hangar_memory::replica::is_current(store, &first.end)?
                    {
                        break;
                    }
                    live.cleanup.push(live.pending.remove(0).ticket);
                }
            }
            // Gravar a hora em toda volta regravaria o livro sem nada ter mudado.
            if live.confirmed != cursor {
                live.probed = chrono::Utc::now().timestamp();
                live.confirmed = cursor;
            }
            live.refused = refused;
            Ok(())
        })
        .await
        .map_err(|_| "storage")?;
        let more = more || gap;
        if link.relay.is_none() {
            return Ok((more, None));
        }
        // O caminho de volta pode estar indisponível mesmo quando o envio direto funcionou.
        return Ok(match pull(st, generation, link, key).await {
            Ok(incoming) => {
                let flushed = flush(st, generation, link, key).await;
                (more || incoming, flushed.is_err().then_some("relay"))
            }
            Err(problem) => (more, Some(problem)),
        });
    }
    if link.relay.is_none() {
        return Err(failure);
    }
    // Mesmo sem mudanças locais a caixa pode ter uma remessa do outro lado.
    let received = pull(st, generation, link, key).await;
    let sent = push(st, generation, link, key).await;
    let more = matches!(received, Ok(true)) || matches!(sent, Ok(true));
    let problem = match (received, sent) {
        (Err("apply"), _) => Some("apply"),
        // O depósito segue entregando, mas quem respondeu que não continua dizendo não.
        _ if failure == "refused" => Some(failure),
        (Ok(_), Ok(_)) => None,
        (_, Err(Error::Conflict)) => Some("gap"),
        _ => Some("relay"),
    };
    Ok((more, problem))
}

async fn confirm(
    st: &AppState,
    generation: u64,
    link: &Link,
    cursor: Cursor,
    expected: String,
) -> Result<(), Error> {
    link.access(st, generation, move |_, live| {
        let first = live.pending.first().ok_or(Error::Conflict)?;
        if first.ticket != expected {
            return Err(Error::Conflict);
        }
        if first.end == cursor {
            live.cleanup.push(live.pending.remove(0).ticket);
        } else {
            live.retire_pending();
        }
        live.confirmed = cursor;
        live.probed = chrono::Utc::now().timestamp();
        Ok(())
    })
    .await
}

async fn mailbox(
    st: &AppState,
    generation: u64,
    link: &Link,
    key: &Identity,
    outgoing: bool,
    operation: Operation,
) -> Result<Reply, Error> {
    let relay = link.relay.as_ref().ok_or(Error::Disabled)?;
    let mailbox = address(key, link, outgoing)?;
    link.access(st, generation, |_, _| Ok(())).await?;
    protocol::call(st, relay, DEPOSIT, &RequestBox { mailbox, operation }).await
}

fn address(key: &Identity, link: &Link, outgoing: bool) -> Result<String, Error> {
    let capability = key.mailbox(&link.local, link.other()?)?;
    let sender = if outgoing {
        link.local.machine()
    } else {
        link.local.peer()
    };
    Ok(sha256_hex(format!("{capability}/{sender}").as_bytes()))
}

// A autorização local já foi retirada. Um depósito fora do ar expurga o restante pelo prazo.
pub(super) fn purge(st: Arc<AppState>, old: Link) {
    tokio::spawn(async move {
        let Some(relay) = old.relay.as_ref() else {
            return;
        };
        let Ok(key) = st.memory_sync.key(false).await else {
            return;
        };
        for outgoing in [true, false] {
            let Ok(mailbox) = address(&key, &old, outgoing) else {
                return;
            };
            if protocol::call::<Reply>(
                &st,
                relay,
                DEPOSIT,
                &RequestBox {
                    mailbox,
                    operation: Operation::Clear,
                },
            )
            .await
            .is_err()
            {
                tracing::warn!(
                    code = "memory_depot_unavailable",
                    "A limpeza de lotes antigos ficou para a expiração"
                );
            }
        }
    });
}

/// `relay` quando o depósito falhou e `apply` quando o lote chegou e não pôde ser aplicado.
async fn pull(st: &AppState, generation: u64, link: &Link, key: &Identity) -> Result<bool, &'static str> {
    let reply = mailbox(st, generation, link, key, false, Operation::Next).await.map_err(|_| "relay")?;
    let Some(data) = reply.envelope else {
        return Ok(false);
    };
    let id = ticket(&data).map_err(|_| "relay")?;
    if reply.ticket.as_ref() != Some(&id) {
        return Err("relay");
    }
    let channel = link.channel().map_err(|_| "storage")?;
    let ack = match protocol::receive(st, data, Some(&channel), false).await {
        Ok(ack) => ack,
        Err(error) => {
            let (scope, peer) = (link.local.scope(), link.local.peer());
            // `Disabled`: a memória ou o projeto foi desligado no meio da volta.
            if !matches!(error, Error::Disabled) && warn_due(format!("apply/{scope}/{peer}")) {
                tracing::warn!(code = "memory_sync_apply_failed", scope, ?error, "Lote do depósito não pôde ser aplicado; ele fica lá e a tentativa se repete");
            }
            return Err("apply");
        }
    };
    mailbox(
        st,
        generation,
        link,
        key,
        false,
        Operation::Ack {
            ticket: id,
            envelope: ack,
        },
    )
    .await
    .map_err(|_| "relay")?;
    Ok(true)
}

// Um contato direto pode confirmar páginas enquanto o depósito está indisponível.
// Só esqueça os tickets depois que o intermediário aceitar a remoção.
async fn flush(st: &AppState, generation: u64, link: &Link, key: &Identity) -> Result<(), Error> {
    let ids = link
        .access(st, generation, |_, live| Ok(live.cleanup.clone()))
        .await?;
    if ids.is_empty() {
        return Ok(());
    }
    for ticket in &ids {
        mailbox(
            st,
            generation,
            link,
            key,
            true,
            Operation::Drop {
                ticket: ticket.clone(),
            },
        )
        .await?;
    }
    link.access(st, generation, move |_, live| {
        live.cleanup.retain(|ticket| !ids.contains(ticket));
        Ok(())
    })
    .await
}

async fn push(st: &AppState, generation: u64, link: &Link, key: &Identity) -> Result<bool, Error> {
    flush(st, generation, link, key).await?;
    if let Some(first) = link.pending.first().filter(|item| item.attempt.is_none()) {
        let reply = mailbox(
            st,
            generation,
            link,
            key,
            true,
            Operation::Check {
                ticket: first.ticket.clone(),
            },
        )
        .await?;
        if reply.ticket.as_ref() != Some(&first.ticket) {
            link.access(st, generation, |_, live| {
                live.retire_pending();
                Ok(())
            })
            .await?;
            return Err(Error::Conflict);
        }
        if let Some(ack) = reply.envelope {
            let (cursor, _) = link.receipt(key, &first.ticket, ack)?;
            // A posição menor é um pedido de repetição: a próxima volta já remonta a fila a partir dela.
            confirm(st, generation, link, cursor, first.ticket.clone()).await?;
            flush(st, generation, link, key).await?;
            return Ok(true);
        }
    }
    let mut queue = link.pending.as_slice();
    if let Some((last, previous)) = queue.split_last()
        && let Some(attempt) = &last.attempt
    {
        let id = ticket(&attempt.envelope)?;
        if id != last.ticket {
            return Err(Error::Invalid);
        }
        let reply = mailbox(
            st,
            generation,
            link,
            key,
            true,
            Operation::Check { ticket: id.clone() },
        )
        .await?;
        let found = reply.ticket.as_ref() == Some(&id);
        // Uma resposta perdida pode esconder um depósito ou um recibo já persistido.
        link.access(st, generation, move |_, live| {
            let item = live
                .pending
                .last_mut()
                .filter(|item| item.ticket == id)
                .ok_or(Error::Conflict)?;
            if found {
                item.attempt = None;
            } else {
                live.pending.pop();
            }
            Ok(())
        })
        .await?;
        if found {
            return Ok(true);
        }
        // Se nunca chegou, refaça a página sem o que foi esquecido durante a queda.
        queue = previous;
    }
    if queue.len() >= 32 {
        return Ok(false);
    }
    let (envelope, end, more) = link.prepare(st, generation, key, true).await?;
    let start = queue.last().map_or(&link.confirmed, |v| &v.end);
    if &end == start && !(queue.is_empty() && link.probe_due()) {
        return Ok(false);
    }
    let attempt = Attempt { envelope, more };
    let pending = Pending {
        ticket: ticket(&attempt.envelope)?,
        end,
        attempt: Some(attempt.clone()),
    };
    // A consulta de recuperação precisa do ticket mesmo se a resposta nunca voltar.
    link.access(st, generation, move |_, live| {
        live.pending.push(pending);
        live.probed = chrono::Utc::now().timestamp();
        Ok(())
    })
    .await?;
    send_pending(st, generation, link, key, attempt).await
}

async fn send_pending(
    st: &AppState,
    generation: u64,
    link: &Link,
    key: &Identity,
    attempt: Attempt,
) -> Result<bool, Error> {
    let id = ticket(&attempt.envelope)?;
    let reply = mailbox(
        st,
        generation,
        link,
        key,
        true,
        Operation::Put {
            envelope: attempt.envelope,
        },
    )
    .await?;
    if reply.ticket.as_ref() != Some(&id) {
        return Err(Error::Invalid);
    }
    let expected = id.clone();
    let saved = link
        .access(st, generation, move |_, live| {
            let last = live
                .pending
                .last_mut()
                .filter(|item| item.ticket == expected)
                .ok_or(Error::Conflict)?;
            last.attempt = None;
            Ok(())
        })
        .await;
    if let Err(error) = saved {
        // O depósito pode ter gravado depois de o dono revogar o vínculo.
        let request = RequestBox {
            mailbox: address(key, link, true)?,
            operation: Operation::Drop { ticket: id },
        };
        if let Some(relay) = link.relay.as_ref()
            && protocol::call::<Reply>(st, relay, DEPOSIT, &request)
                .await
                .is_err()
        {
            tracing::warn!(
                code = "memory_depot_unavailable",
                "O lote em trânsito será removido na expiração"
            );
        }
        return Err(error);
    }
    Ok(attempt.more)
}

#[cfg(test)]
mod tests;
