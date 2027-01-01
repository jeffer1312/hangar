//! A rodada do Assistente: o motor da vez (`engine`) enxuto, sem perfil nem ferramenta própria, que só fala com o
//! `/mcp/assistant/` pelo token da rodada; no Claude ele vai num arquivo de `--mcp-config` 0600 apagado ao fim.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use futures_util::future::BoxFuture;
use hangar_api::assistant::{AgentMessage, EngineProvider, FollowUpEvent, MessageKind, Round, RoundCall, RoundOrigin, RoundStatus, RoundTrigger, WatchedChat};
use hangar_assistant::personal::{SOURCE as WHATSAPP, headline, is_about};
use hangar_assistant::prompt::{Context, FollowUpContext, PersonalContext, Whatsapp, followup_prompt, is_morning, personal_prompt, prompt};
use hangar_assistant::zap::from_third_party;
use hangar_assistant::{Dispatcher, Error, Host, HostFuture, RoundOutcome, Store, parse_stamp};
use hangar_claude_p::Output;
use hangar_core::clock::wall_now;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::engine::{self, Classified, Engine, Failure, Skip, Skipped};
use super::followup::Followed;
use super::host::{Attachments, PersonalWhatsapp};
use super::steps::{logo_of, with_steps};
use super::{SharedHost, blocking, with_store};

pub const ROUND_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Freio de segurança por rodada (o gasto que o `claude -p` informa), longe do que uma rodada normal usa.
pub const ROUND_SAFETY_USD: f64 = 5.0;
/// A linha da aparência que mudou sem o modelo dizer.
pub const LOOK_CHANGED: &str = "Mudei a aparência da tela.";
const MESSAGES_IN_PROMPT: usize = 30;
/// Dispensadas que o pedido lembra ao modelo.
const DISMISSED_IN_PROMPT: usize = 30;

/// Uma tentativa num motor.
pub struct Attempt<'a> {
    pub engine: &'a Engine,
    pub effort: Option<&'a str>,
    pub prompt: Prompt<'a>,
    pub mcp: &'a RoundMcp<'a>,
    /// Cada linha que o motor escreve, na ordem.
    pub on_line: &'a (dyn Fn(&str) + Sync),
    /// Muda quando o Assistente pede a parada (`Assistant::stop_round`): a tentativa morre como `Failure::Stopped`.
    pub stop: watch::Receiver<u64>,
}

/// O pedido da rodada: o texto e as imagens do dono, como blocos `image` em base64.
#[derive(Clone, Copy)]
pub struct Prompt<'a> {
    pub text: &'a str,
    pub images: &'a [Value],
}

/// Por onde o motor fala com o `/mcp/assistant/`: a pasta da rodada, o `--mcp-config` do Claude, o endereço e o token.
pub struct RoundMcp<'a> {
    pub dir: &'a Path,
    pub config: &'a Path,
    pub url: &'a str,
    pub token: &'a str,
}

/// O que a rodada sabe da máquina para o cartão sugerir `cwd` e `provider`.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    /// `None` = a leitura falhou: o pedido diz ao modelo que não há a lista.
    pub folders: Option<Vec<String>>,
    pub agents: Option<Vec<String>>,
    /// O nome do dono, para a saudação do resumo da manhã.
    pub owner: Option<String>,
}

/// O CLI, as cotas e a máquina, que são do servidor; o teste troca os três.
pub trait Executor: Send + Sync {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>>;
    /// As linhas de cota de todas as contas; `fresh` relê em vez de usar o cache.
    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    fn machine(&self) -> BoxFuture<'_, Machine>;
}

enum Outcome {
    Done,
    Limited,
    /// Nenhuma conta com login, com as que foram tentadas.
    NotLoggedIn(Vec<String>),
    /// Nenhuma conta abaixo de `Settings::quota_ceiling_pct`, com ele.
    OverCeiling(u32),
    /// Nenhum motor da lista pôde rodar, cada um com o motivo.
    NoEngine(Vec<String>),
    /// O motor nem subiu (conta que sumiu, em login, sem o programa): a rodada segue para o próximo.
    Unavailable(String),
    Failed(String),
    Stopped,
}

/// Fecha o MCP da rodada em qualquer saída de `run_round_from`, até por pânico: o token não sobrevive à rodada.
struct EndRound<'a> {
    assistant: &'a super::Assistant,
    round_id: &'a str,
}

impl Drop for EndRound<'_> {
    fn drop(&mut self) {
        self.assistant.end_round(self.round_id);
    }
}

/// Abre, roda e fecha a rodada no store. `Err` só quando nem a abertura ou o fim dela se gravam; o
/// resto (falha, limite) volta `Ok` com esse estado e uma mensagem à vista no Assistente. O lote de `origin` vai
/// gravado na rodada e entra no pedido.
///
/// # Errors
///
/// O erro do store ao abrir ou fechar a rodada.
pub async fn run_round_from(
    st: &SharedHost,
    executor: &dyn Executor,
    trigger: RoundTrigger,
    since: Option<DateTime<Utc>>,
    origin: Option<RoundOrigin>,
    now: DateTime<Utc>,
) -> Result<Round, Error> {
    let clock = Instant::now();
    // O relógio pode ter voltado depois da última rodada.
    let since = since.map(|since| since.min(now));
    // Antes de abrir: um `stop_round` daqui em diante já para esta rodada.
    let stop = st.assistant().stop_signal();
    let (store, round) = with_store(st, move |store| Ok((store.clone(), store.start_round_from(trigger, since, origin, now)?))).await?;
    let token = st.assistant().begin_round(&round.id, trigger);
    // O lote vai no pedido: a rodada já começa tendo lido texto de terceiros.
    if let Some(RoundOrigin::Whatsapp { messages }) = &round.origin
        && !messages.is_empty()
    {
        st.assistant().mark_third_party_read(&round.id);
        st.assistant().attach_whatsapp(&round.id, messages.clone());
    }
    let followed = match &round.origin {
        Some(RoundOrigin::SessionFollowUp { followup, .. }) => load_followed(st, followup).await,
        _ => None,
    };
    if let Some(followed) = &followed {
        st.assistant().attach_followup(&round.id, followed.clone());
    }
    let watched = match &round.origin {
        Some(RoundOrigin::PersonalWhatsapp { chats }) if !chats.is_empty() => {
            st.assistant().attach_personal(&round.id, chats.iter().map(|chat| chat.jid.clone()).collect());
            Some(chats.as_slice())
        }
        _ => None,
    };
    // A lista avisa que a rodada começou (`ListEvent::running`).
    st.assistant().mark_changed();
    let _grant = EndRound { assistant: st.assistant(), round_id: &round.id };
    let calls = Mutex::new(Vec::new());
    let cost = Mutex::new(None);
    let mut account = None;
    let run = Run { store: &store, round: &round, token: &token, calls: &calls, cost: &cost, stop: &stop, followed: followed.as_ref(), watched, now };
    let outcome = if followed.is_none() && matches!(round.origin, Some(RoundOrigin::SessionFollowUp { .. })) {
        Outcome::Failed("o acompanhamento da sessão não se leu".to_owned())
    } else {
        attempt(st, executor, &run, &mut account).await
    };
    let stopped = matches!(outcome, Outcome::Stopped);
    let mut writes = st.assistant().end_round(&round.id).unwrap_or_default();
    let end = now + chrono::Duration::from_std(clock.elapsed()).unwrap_or_default();
    // Decidido pelo que a rodada deixou na conversa, já no banco: sem nada dela, "nada novo" ou o que não leu.
    let quiet = match (&followed, watched) {
        // O dono sempre fica sabendo que a sessão parou, ou que o contato vigiado escreveu.
        (Some(followed), _) => matches!(outcome, Outcome::Done).then(|| (MessageKind::System, followed.headline())),
        (None, Some(chats)) => matches!(outcome, Outcome::Done).then(|| (MessageKind::System, headline(chats))),
        (None, None) => (matches!(outcome, Outcome::Done) && !writes.acted).then(|| unwritten(&writes)),
    };
    let (status, note) = match outcome {
        Outcome::Done => (RoundStatus::Done, None),
        Outcome::Limited => (RoundStatus::Limited, Some((MessageKind::System,
            "As contas que o Assistente usa estão no limite de uso. Ele tenta de novo no próximo horário.".to_owned()))),
        Outcome::OverCeiling(pct) => (RoundStatus::Limited, Some((MessageKind::System, format!(
            "As contas que o Assistente usa estão acima de {pct}% de uso, o teto dele. Ele tenta de novo no próximo horário.")))),
        Outcome::NotLoggedIn(accounts) => (RoundStatus::Failed, Some((MessageKind::System, format!(
            "Nenhuma conta com login ({}). Entre numa delas em Configurações › Contas.", accounts.join(", "))))),
        Outcome::Unavailable(reason) => (RoundStatus::Failed, Some((MessageKind::System, format!("A rodada falhou: {reason}")))),
        Outcome::NoEngine(skipped) => (RoundStatus::Failed, Some((MessageKind::System, format!(
            "Nenhum motor do Assistente pode rodar aqui: {}.", skipped.join(", "))))),
        Outcome::Stopped => (RoundStatus::Failed, Some((MessageKind::System, "Rodada interrompida.".to_owned()))),
        Outcome::Failed(reason) => {
            let reason = reason.replace(&token, "[token]");
            tracing::warn!(code = "assistant_round_failed", round = %round.id, %reason, "rodada do Assistente falhou");
            (RoundStatus::Failed, Some((MessageKind::System, format!("A rodada falhou: {reason}"))))
        }
    };
    let (note, alert) = match (&followed, watched) {
        (None, Some(chats)) if !stopped => {
            let round_id = round.id.clone();
            // Não `writes.messages`: a pendência registrada sem recado também conta lá.
            let wrote = with_store(st, move |store| store.round_wrote(&round_id)).await.unwrap_or_else(|error| {
                tracing::warn!(code = error.code, detail = ?error.detail, "conversa da rodada dos contatos vigiados ilegível");
                false
            });
            personal_end(&headline(chats), status, wrote, writes.cards, note)
        }
        (Some(followed), _) if !stopped => {
            let round_id = round.id.clone();
            // Como o despachante decide se repete a rodada.
            let told = status == RoundStatus::Done
                || with_store(st, move |store| store.round_told_owner(&round_id)).await.unwrap_or_else(|error| {
                    tracing::warn!(code = error.code, detail = ?error.detail, "conversa da rodada de acompanhamento ilegível");
                    false
                });
            followup_end(followed, status, told, writes.cards, note)
        }
        _ => (note, None),
    };
    // O erro do motor pode trazer o cabeçalho com o token da rodada.
    let note = note.map(|(kind, text)| (kind, text.replace(&token, "[token]")));
    let calls: Vec<RoundCall> = calls.into_inner().unwrap_or_else(PoisonError::into_inner).into_iter()
        .map(|(_, mut call)| {
            if call.tool == "assistant_media" {
                call.file = writes.media_file(&call.arguments);
            }
            call
        })
        .collect();
    let recorded = RoundOutcome {
        actions: std::mem::take(&mut writes.actions),
        cost_usd: cost.into_inner().unwrap_or_else(PoisonError::into_inner),
        stopped,
    };
    // Na conversa com o dono a leitura responde a ele: o vigia e a próxima rodada seguem como estavam.
    let read = (status == RoundStatus::Done && trigger != RoundTrigger::Owner).then(|| {
        let mut chats = std::mem::take(&mut writes.chats_read);
        // A conversa lida de que o dono não ficou sabendo segue com o vigia: o prazo da agendada não vale para ela.
        chats.retain(|read| match watched {
            Some(mine) => mine.iter().any(|chat| is_about(&chat.jid, &read.chat)),
            None => writes.told.iter().any(|told| is_about(told, &read.chat)),
        });
        // Com origem, a rodada atende um pedido, e a janela inteira fica para a próxima.
        (chats, round.origin.is_none() && writes.whatsapp_read == Some(true))
    });
    let round_id = round.id.clone();
    let look_undo = writes.look_undo.take();
    let finished = blocking(move || {
        // Antes do fim da rodada: o despachante lê a fila logo depois dele.
        if let Some((chats, whole)) = read {
            let kept = store.personal_read(&chats).and_then(|()| if whole { store.set_whatsapp_read_at(now) } else { Ok(()) });
            if let Err(error) = kept {
                tracing::warn!(code = error.code, detail = ?error.detail, "o que a rodada leu do WhatsApp pessoal não foi gravado; a próxima relê");
            }
        }
        let note = match quiet.map(|quiet| (store.round_wrote(&round_id), quiet)) {
            None => note,
            Some((Ok(wrote), quiet)) => (!wrote).then_some(quiet),
            Some((Err(error), _)) => {
                tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "rodada do Assistente sem saber se escreveu; sem linha de fim");
                None
            }
        };
        let line = match (note, look_undo) {
            (note, Some(undo)) => Some(store.add_look_line(note.as_ref().map_or(LOOK_CHANGED, |(_, text)| text.as_str()), &round_id, undo, end)),
            (Some((kind, text)), None) => Some(store.add_message(kind, &text, Some(&round_id), None, end)),
            (None, None) => None,
        };
        if let Some(Err(error)) = line {
            tracing::warn!(code = error.code, detail = ?error.detail, "mensagem do fim da rodada do Assistente não gravada");
        }
        let finished = store.finish_round_with(&round_id, status, account.as_deref(), calls, recorded, end);
        if let Err(error) = &finished {
            tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "fim da rodada do Assistente não gravado");
            // Sem isso ela ficaria `running` até a próxima subida.
            if let Err(error) = store.fail_running(end) {
                tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "rodada do Assistente ficou running");
            }
        }
        finished
    })
    .await;
    st.assistant().mark_changed();
    let finished = finished.map(|round| with_steps(&**st, round));
    // O push sai mesmo com o fim não gravado: a mensagem dele já está no banco.
    let notify = match (writes.notify, alert) {
        (None, Some(headline)) => {
            let round_id = round.id.clone();
            let last = with_store(st, move |store| store.round_last_message(&round_id)).await.unwrap_or_else(|error| {
                tracing::warn!(code = error.code, detail = ?error.detail, "mensagem da rodada de acompanhamento ilegível; sem push");
                None
            });
            last.map(|(id, text)| (id, if watched.is_some() || text.trim().is_empty() { headline } else { text }))
        }
        // O aviso passa pela tela bloqueada: da conversa vigiada vai só o nome.
        (Some((id, _)), alert) if let Some(chats) = watched => Some((id, alert.unwrap_or_else(|| headline(chats)))),
        (notify, _) => notify,
    };
    if !stopped && let Some((id, text)) = &notify {
        if let Err(code) = st.clone().push(id, text) {
            tracing::warn!(code, "push do Assistente sem configuração");
        }
        drop(super::zap::forward_post(st, id, text));
    }
    finished
}

/// A linha do fim da rodada de acompanhamento e o aviso ao dono: pergunta, permissão, queda, limite e cartão chamam mesmo
/// sem o modelo pedir; a conclusão normal, não. A rodada que ainda vai tentar de novo não deixa nenhum dos dois.
/// `told`: ela terminou ou já falou com o dono.
fn followup_end(followed: &Followed, status: RoundStatus, told: bool, cards: bool, note: Option<(MessageKind, String)>)
    -> (Option<(MessageKind, String)>, Option<String>) {
    if !told && !followed.follow.last_try() {
        return (None, None);
    }
    let headline = followed.headline();
    let note = note.filter(|_| !told).map(|(kind, text)| {
        let why = if status == RoundStatus::Limited { "As contas que o Assistente usa estão no limite de uso." } else { &text };
        (kind, format!("{headline} Não consegui ler o resultado. {why}"))
    });
    let alert = if cards {
        Some(format!("{headline} Há um cartão para você aprovar."))
    } else {
        (followed.event() != FollowUpEvent::Finished).then_some(headline)
    };
    (note, alert)
}

/// O mesmo na rodada dos contatos vigiados do WhatsApp pessoal: cartão, falha e rodada que não escreveu nada avisam o dono.
/// Quando ela escreveu sem pedir aviso, vale a escolha dela.
fn personal_end(headline: &str, status: RoundStatus, wrote: bool, cards: bool, note: Option<(MessageKind, String)>)
    -> (Option<(MessageKind, String)>, Option<String>) {
    let failed = status != RoundStatus::Done;
    let note = note.map(|(kind, text)| (kind, format!("{headline} {text}")));
    let alert = if cards {
        Some(format!("{headline} Há um rascunho para você aprovar."))
    } else {
        (failed || !wrote).then(|| headline.to_owned())
    };
    (note, alert)
}

/// O acompanhamento e o item do diário dele, para a rodada que o atende.
async fn load_followed(st: &SharedHost, id: &str) -> Option<Followed> {
    let id = id.to_owned();
    let read = with_store(st, move |store| {
        let Some(follow) = store.followup(&id)? else { return Ok(None) };
        // O item apagado do diário não impede a rodada: ela só perde a ordem do dono.
        let journal = follow.journal_id.as_deref().and_then(|journal| store.journal_entry(journal).ok());
        Ok(Some(Followed { follow, journal }))
    })
    .await;
    read.unwrap_or_else(|error| {
        tracing::warn!(code = error.code, detail = ?error.detail, "acompanhamento da sessão ilegível");
        None
    })
}

/// A rodada que terminou sem gravar: "Nada novo.", ou o que ela não conseguiu ler.
fn unwritten(writes: &super::RoundWrites) -> (MessageKind, String) {
    let Some((_, reason)) = writes.read_failures.last() else {
        return (MessageKind::Quiet, "Nada novo.".to_owned());
    };
    let names: Vec<&str> = writes.read_failures.iter().map(|(id, _)| id.as_str()).collect();
    (MessageKind::System, format!("Não consegui ler {}: {reason}", names.join(", ")))
}

/// O que as tentativas de uma rodada dividem.
struct Run<'a> {
    store: &'a Arc<Store>,
    round: &'a Round,
    token: &'a str,
    /// Cada chamada com o `id` do `tool_use` dela.
    calls: &'a Mutex<Vec<(String, RoundCall)>>,
    /// O gasto somado das tentativas que o informam (só o `claude -p`).
    cost: &'a Mutex<Option<f64>>,
    stop: &'a watch::Receiver<u64>,
    /// A rodada só acompanha esta sessão.
    followed: Option<&'a Followed>,
    /// A rodada só atende estas conversas do WhatsApp pessoal.
    watched: Option<&'a [WatchedChat]>,
    now: DateTime<Utc>,
}

/// Roda no motor da vez e, no limite ou sem login, segue para o próximo da lista. `account` fica com o último usado.
async fn attempt(st: &SharedHost, executor: &dyn Executor, run: &Run<'_>, account: &mut Option<String>) -> Outcome {
    let Run { store, round, token, calls, cost, stop, followed, watched, now } = *run;
    let store = store.clone();
    let by_owner = round.trigger == RoundTrigger::Owner;
    // `last_summary`, não as mensagens do pedido: um dia movimentado as empurra para fora da janela.
    let round_id = round.id.clone();
    let read = blocking(move || {
        let messages = store.messages(None, MESSAGES_IN_PROMPT)?;
        let (pending, left_out) = if by_owner {
            // A última do dono que este pedido leva: com a rodada `done`, o que veio até ela fica respondido.
            let last = messages.iter().rev().find(|m| m.kind == MessageKind::Owner);
            if let Some(last) = last {
                store.set_last_owner_message(&round_id, &last.id)?;
            }
            let answered = store.answered_owner_message(&round_id)?;
            // Até a última mensagem lida: a imagem que chegou depois vai com o texto dela, na rodada seguinte.
            let until = messages.last().map(|m| m.id.as_str());
            let (pending, left_out) = store.owner_attachments_after(answered.as_deref(), until, MESSAGES_IN_PROMPT)?;
            // Da mensagem mais nova para a mais velha: passando do teto de imagens, quem fica de fora é a mais antiga.
            (pending.into_iter().rev().flat_map(|m| m.attachments).collect::<Vec<String>>(), left_out)
        } else {
            (Vec::new(), 0)
        };
        Ok((store.settings()?, messages, pending, left_out, store.open_cards()?, store.last_summary()?, store.tracked_pendings(now)?,
            store.dismissed_pendings(DISMISSED_IN_PROMPT)?, store.never_suggest_titles(DISMISSED_IN_PROMPT)?,
            store.later_suggest_titles(DISMISSED_IN_PROMPT)?, store.journal_index(hangar_assistant::JOURNAL_INDEX_MAX)?, store.whatsapp_read_at()?))
    });
    let personality = async { if by_owner { st.personality().await } else { None } };
    let (read, machine, rows, personality) = tokio::join!(read, executor.machine(), executor.quotas(false), personality);
    let (settings, messages, names, left_out, cards, last_summary, pendings, dismissed, never_suggest, later_suggest, journal, whatsapp_read_at) = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(code = error.code, detail = ?error.detail, round = %round.id, "contexto da rodada do Assistente ilegível");
            return Outcome::Failed(error.message);
        }
    };
    let rows = rows.unwrap_or_else(|e| {
        tracing::warn!(code = "assistant_quotas_failed", "cotas ilegíveis ({e}); a rodada vai na conta padrão");
        Vec::new()
    });
    let mut attached = if by_owner {
        let (reader, loading) = (st.clone(), names.clone());
        match tokio::task::spawn_blocking(move || reader.attachments(&loading)).await {
            Ok(attached) => attached,
            // A leitura caiu: o modelo precisa saber que não viu os anexos, não achar que não havia nenhum.
            Err(error) => {
                tracing::warn!(code = "assistant_attachments_failed", round = %round.id, %error, "leitura dos anexos do dono caiu");
                Attachments::unopened(&names)
            }
        }
    } else {
        Attachments::default()
    };
    // A marca passa das cortadas e elas não voltam: o modelo diz ao dono que não as viu.
    if left_out > 0 {
        attached.unopened.push(format!("os anexos de {left_out} mensagens mais antigas: só os das {MESSAGES_IN_PROMPT} mais novas seguem por rodada"));
    }
    let since = round.since.as_deref().and_then(parse_stamp);
    let local_now = now.with_timezone(&local_zone());
    // Os canais marcados só valem com o Slack deles ligado e dentro do Assistente, como a lista da página.
    let slack_ids: Vec<String> = st.integrations().map(|configs| configs.into_iter().filter(|config| config.enabled
        && logo_of(config) == Some(hangar_api::assistant::IntegrationLogo::Slack) && !settings.excluded_integrations.contains(&config.id))
        .map(|config| config.id).collect()).unwrap_or_default();
    let slack: Vec<&str> = slack_ids.iter().map(String::as_str).collect();
    let text = if let Some(followed) = followed {
        followup_prompt(&FollowUpContext {
            now: local_now,
            session: &followed.follow.target(),
            event: followed.event(),
            answered_by_message: followed.answered_by_message(),
            journal: followed.journal.as_ref(),
            resumes_left: followed.follow.resumes_left(),
            instructions: &settings.instructions,
        })
    } else if let Some(chats) = watched {
        personal_prompt(&PersonalContext { now: local_now, chats, pendings: &pendings, dismissed: &dismissed, instructions: &settings.instructions })
    } else {
        // A rodada que só atende terceiros nem cita o WhatsApp do dono.
        let others = matches!(&round.origin, Some(RoundOrigin::Whatsapp { messages }) if messages.iter().any(from_third_party));
        let whatsapp = match st.clone().personal_whatsapp().await {
            _ if others => Whatsapp::Absent,
            PersonalWhatsapp::Absent => Whatsapp::Absent,
            PersonalWhatsapp::Down(reason) => {
                st.assistant().read_failed(&round.id, WHATSAPP, &reason);
                Whatsapp::Down
            }
            PersonalWhatsapp::On => Whatsapp::On { last: whatsapp_read_at },
        };
        // O serviço que volta no meio não faz desta uma leitura: o pedido não a mandou conferir tudo.
        if !matches!(whatsapp, Whatsapp::On { .. }) {
            st.assistant().whatsapp_read(&round.id, false);
        }
        prompt(&Context {
            trigger: round.trigger,
            since,
            now: local_now,
            settings: &settings,
            messages: &messages,
            cards: &cards,
            folders: machine.folders.as_deref(),
            agents: machine.agents.as_deref(),
            owner: machine.owner.as_deref(),
            morning: is_morning(round.trigger, last_summary.as_slice(), local_now),
            images: &attached.images,
            unopened: &attached.unopened,
            pendings: &pendings,
            dismissed: &dismissed,
            never_suggest: &never_suggest,
            later_suggest: &later_suggest,
            slack: &slack,
            whatsapp,
            journal: &journal,
            origin: round.origin.as_ref(),
            personality: personality.as_deref(),
        })
    };
    let dir = match tempfile::Builder::new().prefix("hangar-assistant-").tempdir() {
        Ok(dir) => dir,
        Err(e) => return Outcome::Failed(format!("pasta temporária da rodada: {}", e.kind())),
    };
    let url = format!("http://127.0.0.1:{}/mcp/assistant/", st.port());
    let config = match mcp_config(dir.path(), &url, token) {
        Ok(path) => path,
        Err(e) => return Outcome::Failed(format!("arquivo do MCP da rodada: {}", e.kind())),
    };
    let mcp = RoundMcp { dir: dir.path(), config: &config, url: &url, token };
    // Sem o registro, o "lendo …" mostra o id da integração no lugar do nome.
    let names: HashMap<String, String> = st.integrations()
        .map(|configs| configs.iter().map(|config| (config.id.clone(), config.name.clone())).collect())
        .unwrap_or_default();
    let prompt = Prompt { text: &text, images: &attached.blocks };
    let installed = machine.agents.as_deref();
    let (mut candidates, skipped) = engine::candidates(&settings, &rows, installed, wall_now());
    let Some(mut current) = candidates.first().cloned() else {
        return nothing_runs(&skipped, settings.quota_ceiling_pct);
    };
    let mut tried: Vec<Engine> = Vec::new();
    let mut logged_out = Vec::new();
    let mut unavailable = Vec::new();
    let mut limited = false;
    loop {
        tried.push(current.clone());
        *account = Some(current.label());
        let provider = current.provider;
        let on_line = |line: &str| {
            // O turno do `agy` começou (ferramenta, texto ou pedido de permissão, que vem antes de qualquer chamada ao
            // MCP): a pesquisa na web dele roda sem pedir permissão e traz texto de terceiros sem o servidor saber, então
            // toda ação dele vira cartão, até a que cita a ordem do dono.
            if provider == EngineProvider::Antigravity && engine::antigravity::turn_started(line) {
                st.assistant().mark_third_party_read(&round.id);
                st.assistant().set_cards_only(&round.id, true);
            }
            let found = engine::tool_calls(provider, line);
            if let Some(source) = found.iter().rev().find_map(|(_, call)| hangar_assistant::reading_source(call, &names)) {
                st.assistant().set_reading(Some(source));
            }
            let answered = engine::tool_results(provider, line);
            if !found.is_empty() || !answered.is_empty() {
                let mut calls = calls.lock().unwrap_or_else(PoisonError::into_inner);
                calls.extend(found);
                for (id, error) in answered {
                    // A última com o id: o `codex exec` recomeça a contagem (`item_0`, `item_1`) a cada tentativa.
                    if let Some((_, call)) = calls.iter_mut().rfind(|(call_id, _)| *call_id == id) {
                        call.failed = error.is_some();
                        call.unread = call.tool == "assistant_media" && error.as_deref().is_some_and(|code| st.media_unread(code));
                    }
                }
            }
            if let Some(spent) = engine::cost(provider, line) {
                let mut total = cost.lock().unwrap_or_else(PoisonError::into_inner);
                *total = Some(total.unwrap_or_default() + spent);
            }
        };
        // Desde antes da primeira chamada ao MCP: o motor que carrega dado do dono sem o servidor ver já o leu, e a
        // resposta a outra pessoa vira cartão.
        if engine::carries_owner_data(provider) {
            st.assistant().mark_owner_data_read(&round.id);
        }
        let result = executor.run(Attempt { engine: &current, effort: settings.effort.as_deref(), prompt, mcp: &mcp, on_line: &on_line, stop: stop.clone() }).await;
        st.assistant().set_cards_only(&round.id, false);
        let hit_limit = match classify(st, provider, result) {
            Outcome::Limited => true,
            Outcome::NotLoggedIn(_) => {
                logged_out.push(current.label());
                false
            }
            Outcome::Unavailable(reason) => {
                unavailable.push(format!("{} ({reason})", current.label()));
                false
            }
            outcome => return outcome,
        };
        limited |= hit_limit;
        // Conta no limite pesa mais que as outras: a rodada volta no próximo horário. Só "sem login" tem o aviso próprio.
        let exhausted = |logged_out: Vec<String>, unavailable: Vec<String>| match (limited, unavailable.is_empty()) {
            (true, _) => Outcome::Limited,
            (false, true) => Outcome::NotLoggedIn(logged_out),
            (false, false) => Outcome::NoEngine(logged_out.into_iter().map(|label| format!("{label} (sem login)")).chain(unavailable).collect()),
        };
        if stop.has_changed().unwrap_or(false) {
            return Outcome::Stopped;
        }
        // O que já foi gravado pelo MCP sairia repetido na outra conta.
        if st.assistant().writes(&round.id).is_some_and(|w| w.messages > 0) {
            return exhausted(logged_out, unavailable);
        }
        // Só o limite pede reler: a leitura em cache pode ser velha. Conta sem login não muda a cota das outras, e a lista
        // do dono já toda tentada não ganha motor novo com a releitura.
        let listed_tried = !settings.engines.is_empty()
            && settings.engines.iter().all(|slot| tried.iter().any(|e| e.provider == slot.provider && e.account == slot.account));
        if hit_limit && !listed_tried {
            candidates = match executor.quotas(true).await {
                Ok(rows) => engine::candidates(&settings, &rows, installed, wall_now()).0,
                Err(e) => {
                    tracing::warn!(code = "assistant_quotas_failed", round = %round.id, "cotas ilegíveis ({e}) ao trocar de conta");
                    return Outcome::Failed(format!("cotas ilegíveis: {e}"));
                }
            };
        }
        let Some(next) = candidates.iter().find(|engine| !tried.contains(engine)).cloned() else { return exhausted(logged_out, unavailable) };
        current = next;
    }
}

/// Nenhum motor da lista pôde rodar: acima do teto de uso quando foi esse o motivo de todos, senão a lista do porquê.
fn nothing_runs(skipped: &[Skipped], ceiling: u32) -> Outcome {
    if !skipped.is_empty() && skipped.iter().all(|s| s.why == Skip::OverCeiling) {
        return Outcome::OverCeiling(ceiling);
    }
    let why = |skip: Skip| match skip {
        Skip::NotInstalled => "programa não instalado nesta máquina",
        Skip::NoLogin => "sem login",
        Skip::OverCeiling => "acima do teto de uso",
    };
    let list: Vec<String> = skipped.iter().map(|s| format!("{} ({})", s.label, why(s.why))).collect();
    Outcome::NoEngine(list)
}

fn classify(st: &SharedHost, provider: EngineProvider, result: Result<Output, Failure>) -> Outcome {
    match result {
        Err(Failure::Start(reason)) => Outcome::Unavailable(reason),
        Err(Failure::Timeout) => Outcome::Failed(format!("passou de {} min e foi interrompida.", ROUND_TIMEOUT.as_secs() / 60)),
        Err(Failure::Stopped) => Outcome::Stopped,
        Ok(out) => match engine::classify(&**st, provider, &out) {
            Classified::Done => Outcome::Done,
            Classified::Limited => Outcome::Limited,
            Classified::NotLoggedIn => Outcome::NotLoggedIn(Vec::new()),
            Classified::Budget => Outcome::Failed(format!("passou do freio de segurança de US$ {ROUND_SAFETY_USD:.0} numa rodada.")),
            Classified::Unavailable(reason) => Outcome::Unavailable(reason),
            Classified::Failed(reason) => Outcome::Failed(reason),
        },
    }
}

/// Grava 0600 um arquivo da pasta da rodada, que ainda não existe.
///
/// # Errors
///
/// O erro do disco, inclusive o arquivo já existir.
pub fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// O `--mcp-config` com o token no cabeçalho: nunca na linha de comando, que outro usuário lê.
fn mcp_config(dir: &Path, url: &str, token: &str) -> std::io::Result<std::path::PathBuf> {
    let path = dir.join("mcp.json");
    let body = json!({"mcpServers": {"assistant": {
        "type": "http",
        "url": url,
        "headers": {"Authorization": format!("Bearer {token}")},
    }}});
    private_write(&path, body.to_string().as_bytes())?;
    Ok(path)
}

pub fn local_zone() -> Tz {
    hangar_scheduled_tasks::zone_or_utc(iana_time_zone::get_timezone().ok().as_deref())
}

/// O servidor e os motores dele no papel de `Host` do despachante.
struct Dispatched {
    st: SharedHost,
    executor: Box<dyn Executor>,
}

impl Host for Dispatched {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn timezone(&self) -> Tz {
        local_zone()
    }

    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move { run_round_from(&self.st, &*self.executor, trigger, since, origin, self.now()).await })
    }

    fn followup_waiting<'a>(&'a self, follow: &'a hangar_assistant::FollowUp) -> HostFuture<'a, bool> {
        Box::pin(super::followup::still_waiting(&self.st, follow))
    }

    fn personal_ready(&self) -> HostFuture<'_, bool> {
        Box::pin(super::personal::ready(&self.st))
    }

    fn refuse_messages(&self, messages: Vec<AgentMessage>) {
        let seqs: Vec<i64> = messages.iter().map(|message| message.seq).collect();
        tracing::warn!(code = "assistant_messages_refused", ?seqs, "Assistente desligado: mensagens do WhatsApp do agente sem rodada");
    }
}

/// Teto da espera pelo próximo fim de adiamento: o relógio da máquina pode mudar no meio.
const SNOOZE_WAIT_MAX: Duration = Duration::from_secs(60 * 60);
const SNOOZE_RETRY: Duration = Duration::from_secs(60);

/// O adiamento vence mesmo sem ninguém ler as pendências: acorda no próximo `snooze_until` e roda o vencimento, que
/// avisa as telas. Uma pendência que muda (outro adiamento) refaz a conta.
async fn wake_snoozed(st: SharedHost, store: Arc<Store>) {
    let mut changed = st.assistant().pendings_changed();
    loop {
        let read = store.clone();
        let wait = match blocking(move || read.next_snooze_end()).await {
            Ok(next) => next.map_or(SNOOZE_WAIT_MAX, |at| (at - Utc::now()).to_std().unwrap_or_default().min(SNOOZE_WAIT_MAX)),
            Err(error) => {
                tracing::warn!(code = "assistant_snooze_wake_failed", detail = ?error.detail, "próximo fim de adiamento ilegível; tenta de novo depois");
                SNOOZE_RETRY
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = changed.changed() => continue,
        }
        let expire = store.clone();
        if let Err(error) = blocking(move || expire.expire_due(Utc::now())).await {
            tracing::warn!(code = "assistant_snooze_wake_failed", detail = ?error.detail, "adiamento vencido não voltou a aberto");
            // O vencido segue no passado: sem a pausa, a volta seguinte tentaria na hora, sem fim.
            tokio::time::sleep(SNOOZE_RETRY).await;
        }
    }
}

/// Cartões de ação vencem no prazo mesmo sem nova interação ou rodada: acorda no próximo `expires_at` e avisa as telas.
async fn wake_due_cards(st: SharedHost, store: Arc<Store>) {
    let mut changed = st.assistant().changed();
    loop {
        let read = store.clone();
        let wait = match blocking(move || read.next_card_expiry()).await {
            Ok(next) => next.map_or(SNOOZE_WAIT_MAX, |at| (at - Utc::now()).to_std().unwrap_or_default().min(SNOOZE_WAIT_MAX)),
            Err(error) => {
                tracing::warn!(code = "assistant_card_expiry_wake_failed", detail = ?error.detail, "próximo vencimento de cartão ilegível; tenta de novo depois");
                SNOOZE_RETRY
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = changed.changed() => continue,
        }
        let expire = store.clone();
        match blocking(move || expire.expire_due_cards(Utc::now())).await {
            Ok(expired) if expired > 0 => st.assistant().mark_changed(),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(code = "assistant_card_expiry_wake_failed", detail = ?error.detail, "cartões vencidos não foram encerrados");
                tokio::time::sleep(SNOOZE_RETRY).await;
            }
        }
    }
}

/// Espera entre as tentativas de abrir o banco na subida: começa em 5 s e dobra até 5 min.
const OPEN_RETRY_FIRST: Duration = Duration::from_secs(5);
const OPEN_RETRY_MAX: Duration = Duration::from_secs(5 * 60);

/// Sobe o despachante, com `executor` rodando os motores desta máquina. Com o banco que não abre (disco cheio, pasta sem permissão), tenta de novo até abrir.
pub fn spawn(st: SharedHost, executor: Box<dyn Executor>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // A recuperação da parada anterior é da primeira abertura do banco (`Store::open`), seja daqui ou de uma
        // rota: as rotas já servem quando esta subida roda.
        let mut wait = OPEN_RETRY_FIRST;
        let store = loop {
            match with_store(&st, |store| Ok(store.clone())).await {
                Ok(store) => break store,
                Err(error) => {
                    tracing::warn!(code = error.code, detail = ?error.detail, retry_secs = wait.as_secs(), "banco do Assistente não abriu; o despachante tenta de novo");
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(OPEN_RETRY_MAX);
                }
            }
        };
        tokio::spawn(wake_snoozed(st.clone(), store.clone()));
        tokio::spawn(wake_due_cards(st.clone(), store.clone()));
        let bridge = super::zap::ZapBridge::new(Arc::new(super::zap::ServerNotice { st: Arc::downgrade(&st) }), hangar_zap::real_pause());
        bridge.set_desk(Arc::new(super::zap::ServerDesk { st: Arc::downgrade(&st) }));
        bridge.set_asks(Arc::new(super::zap::ServerAsks { st: Arc::downgrade(&st) }));
        bridge.set_ledger(Arc::new(super::zap::ServerLedger { st: Arc::downgrade(&st) }));
        st.assistant().set_zap(&bridge);
        let host = Arc::new(super::zap::WithZap { inner: Dispatched { st: st.clone(), executor }, bridge: bridge.clone() });
        // Pedido entregue esperando desfecho segura a atualização automática do zap; fraco, para o zap guardado no
        // estado não prender a ponte.
        let weak = Arc::downgrade(&bridge);
        st.clone().zap_manager().add_in_use(Arc::new(move || weak.upgrade().is_some_and(|bridge| bridge.in_use())));
        let (handle, dispatcher) = Dispatcher::new(store, host);
        let _ = st.assistant().dispatch.set(handle.clone());
        tokio::spawn(super::followup::watch(st.clone()));
        tokio::spawn(super::personal::watch(st.clone()));
        tokio::spawn(super::zap::supervise(st.clone(), bridge, handle));
        dispatcher.run().await;
    })
}
