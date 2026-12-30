//! As pendências: o que espera o dono entre as rodadas, uma por assunto (`Pending::key`).
use std::collections::HashMap;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{Card, CardBody, CardState, DismissReason, Filtered, Owed, PENDING_ANSWER_MAX, PENDING_ANSWERS_MAX, Pending, PendingAsk, PendingBefore, PendingKind,
    PendingState, Settings};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::{Store, TEXT_MAX, card_message, mark_superseded, notify_card_changed, read_bodies, read_settings, short, write_message};
use crate::{Error, parse_stamp, stamp};

/// Pendências e itens de fora citados por mensagem.
pub(super) const CITED_MAX: usize = 100;
/// O contador de gravações de pendência na tabela `marks` (`ListEvent::pendings_rev`).
const REV_MARK: &str = "pendings_rev";
/// A última mensagem gravada: a pendência só conta no selo quando uma depois dela a cita (`TOLD`).
const LAST_SEQ: &str = "(SELECT COALESCE(MAX(seq), 0) FROM messages)";

/// Dias sem entrega até a promessa sem dia combinado abrir, e até a já cobrada voltar.
const OWED_DAYS: i64 = 2;
/// O motivo da entrega guardada cujo acompanhamento o dono desligou antes de ela abrir.
const OWED_OFF: &str = "Você desligou este acompanhamento";

/// O que a rodada diz de uma pendência (`assistant_pending_track`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub key: String,
    pub kind: PendingKind,
    /// O id de uma integração que o Assistente usa, ou `hangar`: quem chama confere.
    pub source: String,
    #[serde(default)]
    pub who: Option<String>,
    pub title: String,
    pub why: String,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    /// A última mensagem da outra pessoa (RFC 3339, qualquer fuso).
    pub at: String,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub reply_card: Option<String>,
    #[serde(default)]
    pub task_card: Option<String>,
    /// A pergunta da sessão parada; o `reply` é de quem chama, conferido na lista.
    #[serde(default)]
    pub ask: Option<PendingAsk>,
    /// Vale o que a rodada diz agora, também para tirar.
    #[serde(default)]
    pub stale: Option<String>,
    /// Não pode esperar o dono abrir o app: com `Settings::call_owner_urgent`, o `zap_call_owner` liga para ele. O que a
    /// rodada diz agora vale, também para tirar a marca.
    #[serde(default)]
    pub urgent: bool,
    /// O que outra pessoa ficou de entregar, conferido por quem chama (`Promise::new`).
    #[serde(skip)]
    pub owed: Option<Promise>,
}

/// A entrega prometida ao dono e quando ela passa a pedir cobrança.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Promise {
    due: Option<NaiveDate>,
    opens: DateTime<Utc>,
}

impl Promise {
    /// `due`: o dia combinado (`AAAA-MM-DD`); `at`: a mensagem da promessa. Abre na virada do dia seguinte ao combinado ou,
    /// sem ele, `OWED_DAYS` dias depois da promessa, no fuso da máquina: a primeira rodada do dia já a encontra aberta.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para dia ou data ilegível.
    pub fn new(due: Option<&str>, at: &str, zone: &Tz) -> Result<Self, Error> {
        let at = parse_stamp(at).ok_or_else(|| Error::invalid("`at` precisa ser uma data RFC 3339."))?;
        let due = due
            .map(|due| NaiveDate::parse_from_str(due.trim(), "%Y-%m-%d").map_err(|_| Error::invalid("`due` precisa ser um dia AAAA-MM-DD.")))
            .transpose()?;
        let (day, wait) = due.map_or_else(|| (at.with_timezone(zone).date_naive(), OWED_DAYS), |due| (due, 1));
        let opens = day
            .checked_add_signed(Duration::days(wait))
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .ok_or_else(|| Error::invalid("`due` está fora do calendário."))?;
        // A meia-noite pode não existir no fuso (mudança de horário): vale o primeiro instante que existe depois dela.
        let opens = (0..=96)
            .find_map(|quarter| (opens + Duration::minutes(15 * quarter)).and_local_timezone(*zone).earliest())
            .map_or_else(|| opens.and_utc(), |at| at.with_timezone(&Utc));
        Ok(Self { due, opens })
    }

    fn owed(self, held: bool) -> Owed {
        Owed { due: self.due.map(|due| due.format("%Y-%m-%d").to_string()), held }
    }
}

/// Se o `zap_call_owner` pode ligar pela pendência, e por que não.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerCallGate {
    /// A vaga da pendência ficou com esta ligação.
    Reserved,
    /// O dono não ligou "Ligar quando urgente" (`Settings::call_owner_urgent`).
    Off,
    /// A pendência não existe.
    Unknown,
    /// Não está marcada como urgente.
    NotUrgent,
    /// Fechada, dispensada ou adiada: não pede o dono agora.
    NotOpen,
    /// Já houve uma ligação por ela.
    AlreadyCalled,
}

/// O que o `track` fez com a pendência.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    New,
    /// Voltou: a pessoa escreveu de novo depois de fechada ou adiada.
    Reopened,
    /// A entrega ainda no prazo: guardada, sem aviso ao dono.
    Held,
    Updated,
    Unchanged,
}

impl Store {
    /// Grava o que a rodada viu de um assunto. Dispensada nunca volta; resolvida ou adiada só volta com `at` mais novo
    /// que o gravado; `session` deixa a pendência `working`. A entrega (`owed`) ainda no prazo fica guardada
    /// (`snoozed`) e abre sozinha quando ele passa.
    ///
    /// # Errors
    ///
    /// - `assistant_invalid` para campo vazio, grande demais, data ilegível ou cartão de outro tipo.
    /// - `assistant_pending_unwatched` (409) para tipo que o dono desligou (`Settings::watch_*`).
    /// - `assistant_not_found` para cartão que não existe.
    pub fn track_pending(&self, track: Track, now: DateTime<Utc>) -> Result<(Pending, Change), Error> {
        self.track(track, now, true)
    }

    /// O recado de uma ligação do número de agente: vira pendência mesmo com o acompanhamento do tipo desligado, porque
    /// é tudo o que a ligação de outra pessoa deixa ao dono (D5).
    ///
    /// # Errors
    ///
    /// Os de `track_pending`, menos o `assistant_pending_unwatched`.
    pub fn track_call_message(&self, track: Track, now: DateTime<Utc>) -> Result<(Pending, Change), Error> {
        self.track(track, now, false)
    }

    fn track(&self, track: Track, now: DateTime<Utc>, watch_gate: bool) -> Result<(Pending, Change), Error> {
        check_track(&track)?;
        let at = parse_stamp(&track.at).ok_or_else(|| Error::invalid("`at` precisa ser uma data RFC 3339."))?;
        let urgent = track.urgent;
        let promise = track.owed;
        let held = track.owed.map(|promise| promise.opens).filter(|opens| *opens > now).map(stamp);
        self.transaction(|tx| {
            let tracked = (|| -> Result<(Pending, Change), Error> {
                if watch_gate && !watched(&read_settings(tx)?, track.kind, promise.is_some()) {
                    return Err(Error::new(409, "assistant_pending_unwatched", "O dono desligou o acompanhamento deste tipo de pendência."));
                }
                check_card(tx, track.reply_card.as_deref(), false)?;
                check_card(tx, track.task_card.as_deref(), true)?;
                let Some(old) = by_key(tx, &track.key)? else {
                    let state = if held.is_some() {
                        PendingState::Snoozed
                    } else if works(track.kind, track.session.as_deref()) {
                        PendingState::Working
                    } else {
                        PendingState::Open
                    };
                    let change = if held.is_some() { Change::Held } else { Change::New };
                    let pending = Pending {
                        id: hangar_core::ids::random_hex(16),
                        key: track.key.clone(),
                        kind: track.kind,
                        source: track.source,
                        who: track.who,
                        title: track.title,
                        why: track.why,
                        quote: track.quote,
                        link: track.link,
                        at: stamp(at),
                        state,
                        session: track.session,
                        reply_card: track.reply_card,
                        task_card: track.task_card,
                        snooze_until: held,
                        resolved_reason: None,
                        ask: track.ask,
                        stale: track.stale,
                        owed: promise.map(|promise| promise.owed(change == Change::Held)),
                        resolved_by_card: None,
                        resolved_from: None,
                        created_at: stamp(now),
                        updated_at: stamp(now),
                    };
                    tx.execute("INSERT INTO pendings(id, key, body) VALUES(?1, ?2, ?3)", params![pending.id, pending.key, serde_json::to_string(&pending)?])?;
                    bump(tx)?;
                    return Ok((pending, change));
                };
                let newer = parse_stamp(&old.at).is_none_or(|before| at > before);
                let reopen = match old.state {
                    PendingState::Dismissed => return Ok((old, Change::Unchanged)),
                    PendingState::Resolved | PendingState::Snoozed if !newer => return Ok((old, Change::Unchanged)),
                    PendingState::Resolved | PendingState::Snoozed => true,
                    PendingState::Open | PendingState::Working => false,
                };
                // Prazo novo só com mensagem nova: volta a esperar.
                let held = held.filter(|_| newer);
                let mut next = old.clone();
                next.kind = track.kind;
                next.source = track.source;
                next.who = track.who.or(next.who);
                next.title = track.title;
                next.why = track.why;
                next.quote = track.quote.or(next.quote);
                // Assunto que andou ou pergunta nova: o PR e a resposta pronta eram do momento anterior.
                next.link = track.link.or(if newer || track.ask.is_some() { None } else { next.link.take() });
                next.ask = track.ask.or(if newer { None } else { next.ask.take() });
                next.stale = track.stale;
                next.owed = promise.map(|promise| promise.owed(held.is_some()));
                if newer {
                    next.at = stamp(at);
                }
                if reopen {
                    // A reaberta pede ação de novo: sessão e cartões antigos (já enviados ou iniciados) não valem mais.
                    next.session = track.session;
                    next.reply_card = track.reply_card;
                    next.task_card = track.task_card;
                    next.snooze_until = None;
                    next.resolved_reason = None;
                    next.resolved_by_card = None;
                    next.resolved_from = None;
                    next.state = PendingState::Open;
                } else {
                    next.session = track.session.or(next.session);
                    // A cobrança escrita para o prazo anterior não vale mais.
                    next.reply_card = track.reply_card.or(next.reply_card.filter(|_| held.is_none()));
                    next.task_card = track.task_card.or(next.task_card);
                }
                if next.state == PendingState::Open && works(next.kind, next.session.as_deref()) {
                    next.state = PendingState::Working;
                }
                let change = if let Some(until) = held {
                    next.state = PendingState::Snoozed;
                    next.snooze_until = Some(until);
                    Change::Held
                } else if reopen {
                    Change::Reopened
                } else if next == old {
                    return Ok((old, Change::Unchanged));
                } else {
                    Change::Updated
                };
                if next.owed.is_some() && next.reply_card != old.reply_card
                    && let Some(card) = &old.reply_card
                {
                    drop_charge(tx, card, &old.id, now)?;
                }
                next.updated_at = stamp(now);
                write(tx, &next)?;
                Ok((next, change))
            })()?;
            mark_urgent(tx, &tracked.0, urgent)?;
            if matches!(tracked.1, Change::New | Change::Reopened) {
                // O recado de ligação (sem `watch_gate`) já sai com aviso próprio na conversa.
                tx.execute(
                    &format!("INSERT OR REPLACE INTO unseen_pendings(id, since) VALUES(?1, CASE WHEN ?2 THEN {LAST_SEQ} END)"),
                    params![tracked.0.id, watch_gate],
                )?;
            }
            Ok(tracked)
        })
    }

    /// Fecha pela chave, com o motivo escrito pela rodada (a prova). Já fechada fica como está: `false` no par.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` para chave sem pendência; `assistant_invalid` para motivo vazio ou longo demais.
    pub fn resolve_pending_key(&self, key: &str, reason: &str, now: DateTime<Utc>) -> Result<(Pending, bool), Error> {
        if !short(reason, 400) {
            return Err(Error::invalid("O motivo precisa de uma linha com até 400 caracteres."));
        }
        self.transaction(|tx| {
            let mut pending = by_key(tx, key)?.ok_or_else(|| Error::missing("A pendência"))?;
            if matches!(pending.state, PendingState::Resolved | PendingState::Dismissed) {
                return Ok((pending, false));
            }
            close(&mut pending, PendingState::Resolved, Some(reason.to_owned()), now);
            write(tx, &pending)?;
            Ok((pending, true))
        })
    }

    /// "Já resolvi" do dono.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_pending_closed` (409) para pendência dispensada.
    pub fn resolve_pending(&self, id: &str, now: DateTime<Utc>) -> Result<Pending, Error> {
        self.change_pending(id, |pending| {
            if pending.state == PendingState::Dismissed {
                return Err(closed());
            }
            close(pending, PendingState::Resolved, None, now);
            Ok(())
        })
    }

    /// A resposta do dono à pergunta `asked` da sessão foi entregue: fecha, com o que ele respondeu.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_pending_closed` (409) para pendência fechada, ou que já está em outra pergunta.
    pub fn answered_pending(&self, id: &str, asked: &PendingAsk, answer: &str, now: DateTime<Utc>) -> Result<Pending, Error> {
        let answer: String = answer.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        self.change_pending(id, |pending| {
            let same = pending.ask.as_ref().is_some_and(|ask| ask.session == asked.session && ask.reply == asked.reply);
            if !same || matches!(pending.state, PendingState::Resolved | PendingState::Dismissed) {
                return Err(closed());
            }
            close(pending, PendingState::Resolved, Some(format!("Você respondeu: {answer}")), now);
            Ok(())
        })
    }

    /// "Lembrar amanhã": guardada até `until`, depois volta a contar como aberta.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_pending_closed` (409) para pendência fechada; `assistant_invalid` para
    /// `until` que já passou.
    pub fn snooze_pending(&self, id: &str, until: DateTime<Utc>, now: DateTime<Utc>) -> Result<Pending, Error> {
        if until <= now {
            return Err(Error::invalid("O adiamento precisa terminar no futuro."));
        }
        self.change_pending(id, |pending| {
            if matches!(pending.state, PendingState::Resolved | PendingState::Dismissed) {
                return Err(closed());
            }
            pending.state = PendingState::Snoozed;
            pending.snooze_until = Some(stamp(until));
            if let Some(owed) = &mut pending.owed {
                owed.held = false;
            }
            // O adiamento de agora vence o Ignorar da cobrança: o Desfazer dele não o apaga.
            pending.resolved_by_card = None;
            pending.resolved_from = None;
            pending.updated_at = stamp(now);
            Ok(())
        })
    }

    /// "Não me avise disso": dispensada para sempre. A rodada vê as dispensadas no pedido e o `track` não as reabre.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`.
    pub fn mute_pending(&self, id: &str, now: DateTime<Utc>) -> Result<Pending, Error> {
        self.change_pending(id, |pending| {
            if pending.state != PendingState::Dismissed {
                close(pending, PendingState::Dismissed, None, now);
            }
            Ok(())
        })
    }

    /// As pendências destes ids, na ordem pedida e sem repetir; id que não existe fica de fora.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn pendings(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<Pending>, Error> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.expire_due(now)?;
        let found: Vec<Pending> = read_bodies(
            &*self.lock()?,
            "SELECT body FROM pendings WHERE id IN (SELECT value FROM json_each(?1))",
            [serde_json::to_string(ids)?],
        )?;
        let mut by_id: HashMap<String, Pending> = found.into_iter().map(|p| (p.id.clone(), p)).collect();
        Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
    }

    /// Todas as abertas, da mais nova para a mais velha.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_pendings(&self, now: DateTime<Utc>) -> Result<Vec<Pending>, Error> {
        self.expire_due(now)?;
        read_bodies(&*self.lock()?, "SELECT body FROM pendings WHERE json_extract(body, '$.state') = 'open' ORDER BY seq DESC", [])
    }

    /// Os cartões abertos que nenhuma pendência cita: com as pendências abertas, o que espera o dono (`ListEvent::inbox`).
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn loose_card_count(&self) -> Result<usize, Error> {
        let loose: i64 = self.lock()?.query_row(&format!("SELECT COUNT(*) {OPEN_CARDS} AND card_id NOT IN ({})", cited("1")), [], |row| row.get(0))?;
        Ok(usize::try_from(loose).unwrap_or_default())
    }

    /// Os cartões ainda abertos de pendência adiada, em andamento ou fechada: a tela não os mostra como soltos, porque o
    /// assunto deles já teve resposta do dono.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn held_cards(&self) -> Result<Vec<String>, Error> {
        let connection = self.lock()?;
        let state = "json_extract(body, '$.state')";
        let (all, open) = (cited("1"), cited(&format!("{state} = 'open'")));
        let mut found = connection.prepare(&format!("SELECT card_id {OPEN_CARDS} AND card_id IN ({all}) AND card_id NOT IN ({open})"))?;
        let cards = found.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(cards)
    }

    /// As que a rodada acompanha: abertas, em andamento e adiadas, da mais velha para a mais nova.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn tracked_pendings(&self, now: DateTime<Utc>) -> Result<Vec<Pending>, Error> {
        self.expire_due(now)?;
        read_bodies(
            &*self.lock()?,
            "SELECT body FROM pendings WHERE json_extract(body, '$.state') IN ('open', 'working', 'snoozed') ORDER BY seq",
            [],
        )
    }

    /// As últimas `limit` dispensadas pelo dono, da mais recente para a mais velha.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn dismissed_pendings(&self, limit: usize) -> Result<Vec<Pending>, Error> {
        let connection = self.lock()?;
        read_bodies(
            &connection,
            "SELECT body FROM pendings WHERE json_extract(body, '$.state') = 'dismissed' ORDER BY json_extract(body, '$.updated_at') DESC LIMIT ?1",
            [i64::try_from(limit).unwrap_or(i64::MAX)],
        )
    }

    /// As `open`, com as adiadas vencidas (`ListEvent::open_pendings`).
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_pending_count(&self, now: DateTime<Utc>) -> Result<usize, Error> {
        self.expire_due(now)?;
        open_count(&*self.lock()?)
    }

    /// Volta a `open` o adiamento vencido: a única conta de datas das pendências, antes de cada leitura. Sem nada vencido
    /// não abre transação de escrita. Mudou alguma, chama o aviso de `on_pendings_expired`. O `snooze_until` fica: o
    /// pedido da rodada marca a que voltou desde a anterior para ser avisada de novo.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn expire_due(&self, now: DateTime<Utc>) -> Result<(), Error> {
        let at = now;
        let now = stamp(now);
        let due: bool = self.lock()?.query_row(&format!("SELECT EXISTS(SELECT 1 {DUE})"), [&now], |row| row.get(0))?;
        if !due {
            return Ok(());
        }
        let changed = self.transaction(|tx| {
            if !read_settings(tx)?.watch_owed {
                close_held(tx, at)?;
            }
            tx.execute(&format!("INSERT OR REPLACE INTO unseen_pendings(id, since) SELECT id, {LAST_SEQ} {DUE}"), [&now])?;
            let changed = tx.execute(&format!("UPDATE pendings SET body = json_remove(json_set(body, '$.state', 'open', '$.updated_at', ?1), '$.owed.held') WHERE id IN (SELECT id {DUE})"), [&now])?;
            if changed > 0 {
                bump(tx)?;
            }
            Ok(changed)
        })?;
        if changed > 0
            && let Some(notify) = self.expired.get()
        {
            notify();
        }
        Ok(())
    }

    /// O aviso que o vencimento de um adiamento dá a quem mostra as pendências.
    pub fn on_pendings_expired(&self, notify: impl Fn() + Send + Sync + 'static) {
        if self.expired.set(Box::new(notify)).is_err() {
            tracing::warn!(code = "assistant_pending_notify_twice", "aviso de vencimento das pendências já registrado; o novo fica de fora");
        }
    }

    /// O próximo fim de adiamento, para acordar nele mesmo sem leitura.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn next_snooze_end(&self) -> Result<Option<DateTime<Utc>>, Error> {
        let next: Option<String> = self.lock()?.query_row(
            "SELECT MIN(json_extract(body, '$.snooze_until')) FROM pendings WHERE json_extract(body, '$.state') = 'snoozed'",
            [],
            |row| row.get(0),
        )?;
        let Some(next) = next else { return Ok(None) };
        let at = parse_stamp(&next);
        if at.is_none() {
            tracing::warn!(code = "assistant_snooze_unreadable", snooze_until = %next, "fim de adiamento ilegível; ele não acorda sozinho");
        }
        Ok(at)
    }

    /// Sobe a cada gravação de pendência (`ListEvent::pendings_rev`).
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn pendings_rev(&self) -> Result<u64, Error> {
        let connection = self.lock()?;
        let rev: Option<String> =
            connection.query_row("SELECT value FROM marks WHERE name = ?1", [REV_MARK], |row| row.get(0)).optional()?;
        match rev {
            None => Ok(0),
            Some(rev) => rev
                .parse()
                .map_err(|_| Error { detail: Some(format!("marca {REV_MARK} ilegível: '{rev}'")), ..Error::unavailable() }),
        }
    }

    /// Reserva a única ligação ao dono pela pendência `id`: só com "Ligar quando urgente" ligado e a pendência urgente e
    /// aberta ou em andamento. A vaga fica gravada: a mesma pendência não liga duas vezes, nem em outra rodada.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn reserve_owner_call(&self, id: &str, now: DateTime<Utc>) -> Result<OwnerCallGate, Error> {
        self.expire_due(now)?;
        self.transaction(|tx| {
            if !read_settings(tx)?.call_owner_urgent {
                return Ok(OwnerCallGate::Off);
            }
            let Some(pending) = by_id(tx, id)? else { return Ok(OwnerCallGate::Unknown) };
            let urgent = tx.query_row("SELECT 1 FROM urgent_pendings WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some();
            if !urgent {
                return Ok(OwnerCallGate::NotUrgent);
            }
            if !matches!(pending.state, PendingState::Open | PendingState::Working) {
                return Ok(OwnerCallGate::NotOpen);
            }
            let reserved = tx.execute("INSERT OR IGNORE INTO zap_owner_calls(pending, at) VALUES(?1, ?2)", params![id, now.timestamp()])?;
            Ok(if reserved == 0 { OwnerCallGate::AlreadyCalled } else { OwnerCallGate::Reserved })
        })
    }

    /// Devolve a vaga da ligação que não chegou a tocar (o zap sem a ponte de áudio): a próxima rodada pode ligar.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn release_owner_call(&self, id: &str) -> Result<(), Error> {
        self.lock()?.execute("DELETE FROM zap_owner_calls WHERE pending = ?1", [id])?;
        Ok(())
    }

    fn change_pending(&self, id: &str, change: impl FnOnce(&mut Pending) -> Result<(), Error>) -> Result<Pending, Error> {
        self.transaction(|tx| {
            let mut pending = by_id(tx, id)?.ok_or_else(|| Error::missing("A pendência"))?;
            change(&mut pending)?;
            write(tx, &pending)?;
            Ok(pending)
        })
    }
}

/// As `open`; quem chama vence os adiamentos antes (`Store::expire_due`).
pub(super) fn open_count(connection: &Connection) -> Result<usize, Error> {
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM pendings WHERE json_extract(body, '$.state') = 'open'", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or_default())
}

/// Os ids citados por uma mensagem (já sem repetição) existem todos.
pub(super) fn check_cited(tx: &Transaction<'_>, ids: &[String], filtered: &[Filtered]) -> Result<(), Error> {
    if ids.len() > CITED_MAX || filtered.len() > CITED_MAX || filtered.iter().any(|item| !short(&item.title, 200)) {
        return Err(Error::invalid("A mensagem cita pendências ou itens de fora demais, ou com título inválido."));
    }
    if ids.is_empty() {
        return Ok(());
    }
    let found: i64 = tx.query_row(
        "SELECT COUNT(*) FROM pendings WHERE id IN (SELECT value FROM json_each(?1))",
        [serde_json::to_string(ids)?],
        |row| row.get(0),
    )?;
    if usize::try_from(found).ok() != Some(ids.len()) {
        return Err(Error::new(404, "assistant_pending_not_found", "Uma pendência citada não existe."));
    }
    Ok(())
}

/// Os ganchos dos cartões: o Iniciar e o Mandar da tarefa põem a pendência em andamento na sessão; a resposta enviada
/// a fecha, ou guarda por `OWED_DAYS` dias a entrega que ela cobrou, como o Ignorar da cobrança; o "Já resolvi" a resolve.
/// O Desfazer destes dois (o cartão de volta a `open`) a devolve como estava.
pub(super) fn card_changed(tx: &Transaction<'_>, card: &Card, now: DateTime<Utc>) -> Result<(), Error> {
    match card.state {
        CardState::Hidden if card.dismissed == Some(DismissReason::Done) => return resolve_by_card(tx, &card.id, now),
        // Só o Ignorar do dono: o cartão vencido ou substituído ganha outro na rodada seguinte.
        CardState::Hidden if !card.is_expired() && !card.is_superseded() => return ignore_charge(tx, &card.id, now),
        CardState::Open => return reopen_by_card(tx, &card.id, now),
        _ => {}
    }
    // O caminho literal: o índice de expressão só vale com ele.
    let (sql, closes) = match (card.state, &card.body) {
        // O Mandar entrega à sessão viva: ela passa a cuidar da pendência, como no Iniciar.
        (CardState::Started | CardState::Sent, CardBody::Task { .. }) => ("SELECT body FROM pendings WHERE json_extract(body, '$.task_card') = ?1", false),
        (CardState::Sent, CardBody::Action { .. }) => ("SELECT body FROM pendings WHERE json_extract(body, '$.reply_card') = ?1", true),
        _ => return Ok(()),
    };
    let linked: Vec<Pending> = read_bodies(tx, sql, [&card.id])?;
    for mut pending in linked {
        match pending.state {
            // A entrega depois do "Já resolvi" de outro cartão confirma a resolução: o Desfazer dele não a reabre mais.
            PendingState::Resolved if pending.resolved_by_card.is_some() => {
                pending.resolved_by_card = None;
                pending.resolved_from = None;
                pending.updated_at = stamp(now);
            }
            PendingState::Dismissed | PendingState::Resolved => continue,
            // A cobrança enviada não traz a entrega: se nada chegar, volta.
            _ if closes && pending.owed.is_some() => wait_delivery(&mut pending, now),
            _ if closes => close(&mut pending, PendingState::Resolved, None, now),
            _ => {
                pending.state = PendingState::Working;
                pending.snooze_until = None;
                pending.session = card.session.clone().or(pending.session);
                pending.updated_at = stamp(now);
            }
        }
        write(tx, &pending)?;
    }
    Ok(())
}

/// O motivo que o "Já resolvi" do cartão deixa na pendência.
const RESOLVED_BY_OWNER: &str = "Você marcou como resolvida";

/// O "Já resolvi" do cartão: fecha a pendência ligada a ele (tarefa ou resposta) que ainda pedia o dono.
fn resolve_by_card(tx: &Transaction<'_>, card: &str, now: DateTime<Utc>) -> Result<(), Error> {
    for mut pending in by_card(tx, card)? {
        if matches!(pending.state, PendingState::Dismissed | PendingState::Resolved) {
            continue;
        }
        let before = PendingBefore { state: pending.state, snooze_until: pending.snooze_until.clone() };
        close(&mut pending, PendingState::Resolved, Some(RESOLVED_BY_OWNER.to_owned()), now);
        pending.resolved_by_card = Some(card.to_owned());
        pending.resolved_from = Some(before);
        write(tx, &pending)?;
    }
    Ok(())
}

/// O Ignorar da cobrança: o dono trata com a pessoa por fora, e a entrega volta em `OWED_DAYS` dias se nada chegar. Aberta,
/// ela ganharia outra cobrança igual na rodada seguinte.
fn ignore_charge(tx: &Transaction<'_>, card: &str, now: DateTime<Utc>) -> Result<(), Error> {
    for mut pending in by_card(tx, card)? {
        if pending.owed.is_none() || pending.state != PendingState::Open || pending.reply_card.as_deref() != Some(card) {
            continue;
        }
        pending.resolved_from = Some(PendingBefore { state: pending.state, snooze_until: pending.snooze_until.take() });
        pending.resolved_by_card = Some(card.to_owned());
        wait_delivery(&mut pending, now);
        write(tx, &pending)?;
    }
    Ok(())
}

/// Já cobrada, ou deixada com o dono: some por `OWED_DAYS` dias.
fn wait_delivery(pending: &mut Pending, now: DateTime<Utc>) {
    pending.state = PendingState::Snoozed;
    pending.snooze_until = Some(stamp(now + Duration::days(OWED_DAYS)));
    pending.updated_at = stamp(now);
}

/// A cobrança que a pendência `from` deixou de citar: aberta, ou ignorada ainda com Desfazer, apareceria solta, pronta para
/// sair fora de hora. A que cobra também outra entrega em aberto fica.
fn drop_charge(tx: &Transaction<'_>, card: &str, from: &str, now: DateTime<Utc>) -> Result<(), Error> {
    if by_card(tx, card)?.iter().any(|p| p.id != from && !matches!(p.state, PendingState::Resolved | PendingState::Dismissed)) {
        return Ok(());
    }
    let mut message = card_message(tx, card)?;
    let usable = |card: &&mut Card| card.state == CardState::Open || (card.state == CardState::Hidden && card.dismissal.is_some());
    let Some(card) = message.card.as_mut().filter(usable) else { return Ok(()) };
    let was_open = card.state == CardState::Open;
    mark_superseded(card, "direct");
    let saved = card.clone();
    write_message(tx, &message)?;
    if was_open { notify_card_changed(tx, &saved, now) } else { Ok(()) }
}

/// O Desfazer do "Já resolvi" e do Ignorar da cobrança: a pendência que este cartão tirou volta como estava (adiada volta
/// adiada, até a mesma hora); a tirada por outro cartão, ou já confirmada por um envio depois, fica.
fn reopen_by_card(tx: &Transaction<'_>, card: &str, now: DateTime<Utc>) -> Result<(), Error> {
    for mut pending in by_card(tx, card)? {
        if !matches!(pending.state, PendingState::Resolved | PendingState::Snoozed) || pending.resolved_by_card.as_deref() != Some(card) {
            continue;
        }
        match pending.resolved_from.take() {
            Some(before) => (pending.state, pending.snooze_until) = (before.state, before.snooze_until),
            // Fechada antes de o estado anterior ser guardado.
            None => pending.state = if works(pending.kind, pending.session.as_deref()) { PendingState::Working } else { PendingState::Open },
        }
        pending.resolved_reason = None;
        pending.resolved_by_card = None;
        pending.updated_at = stamp(now);
        write(tx, &pending)?;
    }
    Ok(())
}

/// As pendências que citam o cartão, como tarefa ou como resposta.
fn by_card(tx: &Transaction<'_>, card: &str) -> Result<Vec<Pending>, Error> {
    read_bodies(
        tx,
        "SELECT body FROM pendings WHERE json_extract(body, '$.task_card') = ?1 UNION ALL
        SELECT body FROM pendings WHERE json_extract(body, '$.reply_card') = ?1 AND json_extract(body, '$.task_card') IS NOT ?1",
        [card],
    )
}

const OPEN_CARDS: &str = "FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open'";

/// Os cartões que as pendências de `filter` citam. Sem nulos: um só zeraria o `NOT IN`.
fn cited(filter: &str) -> String {
    ["reply_card", "task_card"].map(|field| format!("SELECT json_extract(body, '$.{field}') FROM pendings WHERE {filter} AND json_extract(body, '$.{field}') IS NOT NULL")).join(" UNION ")
}

/// O adiamento vencido; o `stamp` grava em UTC até o segundo, e a comparação de texto vale como a de datas.
const DUE: &str = "FROM pendings WHERE json_extract(body, '$.state') = 'snoozed' AND json_extract(body, '$.snooze_until') <= ?1";

/// As entregas guardadas que venceriam agora: com o acompanhamento desligado, fecham sem chegar ao dono. A que ele já viu
/// e adiou volta.
fn close_held(tx: &Transaction<'_>, now: DateTime<Utc>) -> Result<(), Error> {
    let due: Vec<Pending> = read_bodies(tx, &format!("SELECT body {DUE} AND json_extract(body, '$.owed.held')"), [stamp(now)])?;
    for mut pending in due {
        close(&mut pending, PendingState::Resolved, Some(OWED_OFF.to_owned()), now);
        write(tx, &pending)?;
    }
    Ok(())
}

fn bump(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO marks(name, value) VALUES(?1, '1') ON CONFLICT(name) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
        [REV_MARK],
    )?;
    Ok(())
}

/// Em andamento só quando uma sessão trabalha no assunto. Na pendência do Hangar a sessão é a que espera o dono: segue
/// aberta, e a tela oferece abri-la.
fn works(kind: PendingKind, session: Option<&str>) -> bool {
    session.is_some() && kind != PendingKind::Hangar
}

fn watched(settings: &Settings, kind: PendingKind, owed: bool) -> bool {
    if owed {
        return settings.watch_owed;
    }
    match kind {
        PendingKind::Waiting => settings.watch_waiting,
        PendingKind::Promised => settings.watch_promised,
        PendingKind::Hangar => settings.watch_hangar,
    }
}

fn check_track(track: &Track) -> Result<(), Error> {
    let optional = |value: &Option<String>, max: usize| value.as_deref().is_none_or(|value| short(value, max));
    let quote_ok = track.quote.as_deref().is_none_or(|quote| !quote.trim().is_empty() && quote.len() <= TEXT_MAX && !quote.contains('\0'));
    if track.owed.is_some() && track.who.is_none() {
        return Err(Error::invalid("A entrega que ficaram de fazer precisa de who: quem prometeu."));
    }
    if track.ask.as_ref().is_some_and(|ask| ask.answers.iter().any(|answer| answer.trim_start().starts_with('/'))) {
        return Err(Error::invalid("Resposta pronta não pode ser comando de barra: escreva o texto que o dono mandaria."));
    }
    let ok = short(&track.key, 512)
        && short(&track.source, 128)
        && short(&track.title, 200)
        && short(&track.why, 1000)
        && short(&track.at, 64)
        && optional(&track.who, 200)
        && optional(&track.link, 2048)
        && optional(&track.session, 256)
        && optional(&track.reply_card, 64)
        && optional(&track.task_card, 64)
        && optional(&track.stale, 200)
        && track.ask.as_ref().is_none_or(ask_ok)
        && quote_ok;
    if ok { Ok(()) } else { Err(Error::invalid("A pendência tem campos vazios ou grandes demais.")) }
}

fn ask_ok(ask: &PendingAsk) -> bool {
    short(&ask.session, 256)
        && short(&ask.question, 200)
        && short(&ask.reply, 64)
        && ask.answers.len() <= PENDING_ANSWERS_MAX
        && ask.answers.iter().all(|answer| !answer.trim().is_empty() && answer.chars().count() <= PENDING_ANSWER_MAX && !answer.contains('\0'))
}

/// O cartão citado existe e é do tipo certo: resposta é cartão de ação, tarefa é cartão de tarefa.
fn check_card(tx: &Transaction<'_>, id: Option<&str>, task: bool) -> Result<(), Error> {
    let Some(id) = id else { return Ok(()) };
    let card = card_message(tx, id)?.card.ok_or_else(|| Error::missing("O cartão"))?;
    if matches!(card.body, CardBody::Task { .. }) == task {
        Ok(())
    } else if task {
        Err(Error::invalid("task_card precisa ser um cartão de tarefa (assistant_suggest_task)."))
    } else {
        Err(Error::invalid("reply_card precisa ser um cartão de ação (assistant_propose_action)."))
    }
}

fn close(pending: &mut Pending, state: PendingState, reason: Option<String>, now: DateTime<Utc>) {
    pending.state = state;
    pending.snooze_until = None;
    pending.resolved_reason = reason;
    pending.resolved_by_card = None;
    pending.resolved_from = None;
    pending.updated_at = stamp(now);
}

fn closed() -> Error {
    Error::new(409, "assistant_pending_closed", "Esta pendência já foi fechada.")
}

fn by_key(connection: &Connection, key: &str) -> Result<Option<Pending>, Error> {
    read_bodies(connection, "SELECT body FROM pendings WHERE key=?1", [key]).map(|mut found: Vec<Pending>| found.pop())
}

fn by_id(connection: &Connection, id: &str) -> Result<Option<Pending>, Error> {
    read_bodies(connection, "SELECT body FROM pendings WHERE id=?1", [id]).map(|mut found: Vec<Pending>| found.pop())
}

/// A marca de urgente da pendência, que só a aberta ou em andamento guarda.
fn mark_urgent(tx: &Transaction<'_>, pending: &Pending, urgent: bool) -> Result<(), Error> {
    if urgent && matches!(pending.state, PendingState::Open | PendingState::Working) {
        tx.execute("INSERT OR IGNORE INTO urgent_pendings(id) VALUES(?1)", [&pending.id])?;
    } else {
        tx.execute("DELETE FROM urgent_pendings WHERE id = ?1", [&pending.id])?;
    }
    Ok(())
}

/// Toda gravação de pendência sobe o contador.
fn write(tx: &Transaction<'_>, pending: &Pending) -> Result<(), Error> {
    tx.execute("UPDATE pendings SET body=?2 WHERE id=?1", params![pending.id, serde_json::to_string(pending)?])?;
    bump(tx)
}
