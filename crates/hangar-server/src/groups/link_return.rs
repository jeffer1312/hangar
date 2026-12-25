//! A resposta final da filha ligada volta sozinha ao pai como `[de: <filha>] …`, e a pergunta que ela espera
//! chega a ele uma vez (só a `Question` o convida a responder). Só roda com filha
//! ligada: enquanto houver alguma, segura uma assinatura interna da lista que não conta como app
//! aberto; sem nenhuma, dorme até o grupo mudar no disco.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::http::StatusCode;
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::SessionRow;
pub(crate) use hangar_interactions::open_interaction;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::notice_hold;
use super::link_state::{self, LinkReturn, LinkReturns, ParentAnswer, blocking};
pub(crate) use crate::assistant::followup::FollowedTurn;
use crate::interactions::InteractionKind;
use super::local::is_remote;
use super::service::{GroupError, GroupService};
use super::store::{StoreError, file_stem};
use crate::routes::AppState;
use crate::session_write::message_source::MessageContext;
use crate::state::monitor::wall_now;
use crate::transcript::history::{self, merged_history_capped};
use crate::transcript::{HistoryRequest, Provider, TAIL_WINDOW};

const TICK: Duration = Duration::from_secs(2);
/// Parada há tanto tempo seguido: entre dois turnos a linha passa por `idle` por um instante.
const SETTLE: Duration = Duration::from_secs(20);
/// Resposta acumulada no modo `python` não chega horas depois.
const MAX_AGE: f64 = 2.0 * 3600.0;
/// Janelas de eventos lidas para trás até achar a última mensagem do usuário; a última só para no teto de bytes.
const WINDOWS: [usize; 2] = [400, usize::MAX];
const MAX_READ: u64 = 32 * 1024 * 1024;
/// Tamanho do recado ao pai e da página do `child_status`, em `char`.
pub(crate) const MAX_CHARS: usize = 8000;
/// Sem filha nas linhas, o arquivo de grupo confirma antes de soltar: a lista pode ser de antes da ligação.
const RESCAN: Duration = Duration::from_secs(30);
/// Pai e filha trocando turnos sozinhos: o limite é por filha e longo, para não virar laço.
const RATE_MAX: usize = 3;
const RATE_WINDOW: Duration = Duration::from_secs(600);
/// Falha passageira (histórico ilegível, pai ocupado ou reabrindo) tenta de novo depois disso.
const BACKOFF: Duration = Duration::from_secs(30);
const EVENT: &str = "rust.link_return_failed";
/// Texto da pergunta da filha no recado ao pai, em `char`.
const ASK_CHARS: usize = 300;
/// Resposta dada na filha, no recado ao pai, em `char`.
const ANSWER_CHARS: usize = 1000;
/// Texto da filha antes da pergunta, no recado ao pai, em `char`.
const CONTEXT_CHARS: usize = 1200;
/// Eventos do fim da conversa da filha onde a resposta da pergunta fechada é procurada.
const ANSWER_WINDOW: usize = 200;
/// Marca, no `metadata.source` do AskUserQuestion do pai, da pergunta que repassa a de uma filha.
const RELAY_SOURCE: &str = "hangar-child:";
/// Comando do `hangar-send` que responde a pergunta da filha, para o pai sem a tool `child_answer` no catálogo.
pub(crate) const ANSWER_COMMAND: &str = "hangar-send --responder";
/// Chave de aviso de menu e permissão; a de pergunta é o `interaction_id`.
const NOTICE_KEY: &str = "notice:";
/// Tipo da interação ainda ilegível (vínculo da conversa por ligar): espera isto além do `SETTLE` antes de
/// avisar como pedido do dono, que não se refaz como pergunta depois.
const KIND_GRACE: Duration = Duration::from_secs(60);

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// O grupo mudou no disco: pode ter nascido uma filha ligada.
pub fn wake() { WAKE.notify_one(); }

pub fn spawn(st: Arc<AppState>) -> Option<JoinHandle<()>> {
    let groups = st.groups.clone()?;
    Some(tokio::spawn(async move {
        // Pânico não pode parar o retorno de vez e calado; pânico em laço não pode girar a cada 2 s.
        let mut pause = PANIC_PAUSE;
        loop {
            // Abortar o laço de fora tem de abortar o `run`: soltar o JoinHandle só desanexa.
            let mut inner = crate::AbortOnDrop(tokio::spawn(run(st.clone(), groups.clone())));
            match (&mut inner.0).await {
                Err(e) if e.is_panic() => {
                    report(&st, "", "link_return_panicked", "retorno da filha ligada caiu; recomeça", "");
                    tokio::time::sleep(pause).await;
                    pause = next_pause(pause);
                }
                _ => return,
            }
        }
    }))
}

const PANIC_PAUSE: Duration = Duration::from_secs(2);
const PANIC_PAUSE_MAX: Duration = Duration::from_secs(60);

fn next_pause(pause: Duration) -> Duration { (pause * 2).min(PANIC_PAUSE_MAX) }

/// Sem filha devolvível, o que esperar antes de varrer de novo.
#[derive(Debug, PartialEq)]
enum Idle {
    /// Há filha devolvível: vigia a lista.
    Watch,
    /// Nenhuma: só a mudança do grupo no disco acorda.
    UntilWake,
    /// Arquivos de grupo ilegíveis: a mudança que os conserta pode não passar pelo `wake`.
    Retry(Duration),
}

fn idle(links: Option<&[(String, String)]>) -> Idle {
    match links {
        None => Idle::Retry(RESCAN),
        Some(l) if any_returnable(l, None) => Idle::Watch,
        Some(_) => Idle::UntilWake,
    }
}

async fn run(st: Arc<AppState>, groups: Arc<GroupService>) {
    loop {
        match idle(scan_links(&st, &groups).await.as_deref()) {
            Idle::Watch => {}
            Idle::UntilWake => { WAKE.notified().await; continue }
            Idle::Retry(after) => { let _ = tokio::time::timeout(after, WAKE.notified()).await; continue }
        }
        let sub = st.hub.subscribe_internal(&st.list, &st.devices, &st.diag);
        let mut watcher = Watcher::default();
        let mut scanned = Instant::now();
        loop {
            tokio::time::sleep(TICK).await;
            // Lista em erro: não dá para provar que a filha ficou parada o tempo todo.
            let Some(rows) = sub.rows() else { watcher.idle.clear(); continue };
            let children: Vec<&SessionRow> = rows.iter().filter(|r| r.linked_by.is_some() && returnable(&r.provider)).collect();
            if !children.is_empty() {
                watcher.round(&st, &groups.server_id(), &children, &|| sub.rows()).await;
            }
            if scanned.elapsed() >= RESCAN {
                scanned = Instant::now();
                if scan_links(&st, &groups).await.is_some_and(|l| !any_returnable(&l, Some(&rows))) { break; }
            }
        }
    }
}

/// Filha renomeada: o registro dela segue o nome novo. Falhar não desfaz a troca de nome, já feita.
pub(crate) async fn renamed(st: &AppState, old: &str, new: &str) {
    let (dir, from, to) = (st.hangar_dir.clone(), old.to_owned(), new.to_owned());
    if let Err(e) = blocking(move || link_state::rename(&dir, &from, &to)).await {
        report(st, new, "link_returns_rename_failed", "registro da filha ligada não seguiu o nome novo", &io_kind(&e));
    }
}

/// Pi, omp, Kimi e OpenCode não têm retorno automático: nem seguram a assinatura da lista.
pub(crate) fn returnable(provider: &str) -> bool {
    hangar_api::session::reply_returns_to_parent(provider)
}

/// Filhas com vínculo válido (o pai entre os `peers`), como (stem, provedor do `harness`), e poda o
/// `link-returns.json` das que não têm mais. `None` = arquivos de grupo ilegíveis, já relatado.
async fn scan_links(st: &AppState, groups: &GroupService) -> Option<Vec<(String, String)>> {
    let all = match groups.sidecars().await {
        Ok(all) => all,
        Err(e) => {
            let detail = match &e { GroupError::Store(StoreError::Io(io)) => io_kind(io), GroupError::Store(StoreError::Json(_)) => "json".into(), _ => "other".into() };
            report(st, "", "link_return_groups_unreadable", "arquivos de grupo ilegíveis; retorno da filha parado", &detail);
            return None
        }
    };
    let linked: Vec<(String, String)> = all.into_iter()
        .filter(|(_, s)| s.linked_parent().is_some())
        .map(|(stem, s)| {
            let provider = s.harness.iter().find(|(n, _)| file_stem(n) == stem).map(|(_, p)| p.clone()).unwrap_or_default();
            (stem, provider)
        }).collect();
    let (dir, stems) = (st.hangar_dir.clone(), linked.iter().map(|(s, _)| s.clone()).collect::<HashSet<_>>());
    if let Err(e) = blocking(move || link_state::retain(&dir, |name| stems.contains(&file_stem(name)))).await { unreadable(st, &e); }
    Some(linked)
}

/// Provedor da linha quando ela existe; senão o do arquivo de grupo; desconhecido conta como devolvível.
fn any_returnable(linked: &[(String, String)], rows: Option<&[SessionRow]>) -> bool {
    // A primeira linha de cada stem vence, como o `find` por filha fazia.
    let mut by_stem: HashMap<String, &str> = HashMap::new();
    for r in rows.unwrap_or_default() { by_stem.entry(file_stem(&r.name)).or_insert(&r.provider); }
    linked.iter().any(|(stem, harness)| {
        let provider = by_stem.get(stem).copied().unwrap_or(harness);
        provider.is_empty() || returnable(provider)
    })
}

/// Retornos por filha numa janela; conta a tentativa quando deixa passar. O segundo mapa guarda o último
/// aviso de limite: um aviso por resposta manteria o laço girando no mesmo ritmo.
#[derive(Default)]
struct RateLimit(HashMap<String, VecDeque<Instant>>, HashMap<String, Instant>);

impl RateLimit {
    fn allow(&mut self, child: &str, now: Instant) -> bool {
        let hits = self.0.entry(child.to_owned()).or_default();
        while hits.front().is_some_and(|t| now.duration_since(*t) >= RATE_WINDOW) { hits.pop_front(); }
        hits.len() < RATE_MAX
    }

    /// Só entrega feita conta: tentativa que falhou passageira e volta não pode gastar vaga.
    fn record(&mut self, child: &str, now: Instant) { self.0.entry(child.to_owned()).or_default().push_back(now); }

    /// Um aviso de limite por filha por janela.
    fn notice_once(&mut self, child: &str, now: Instant) -> bool {
        if self.1.get(child).is_some_and(|t| now.duration_since(*t) < RATE_WINDOW) { return false; }
        self.1.insert(child.to_owned(), now);
        true
    }

    fn forget_old(&mut self, now: Instant) {
        self.0.retain(|_, hits| hits.back().is_some_and(|t| now.duration_since(*t) < RATE_WINDOW));
        self.1.retain(|_, t| now.duration_since(*t) < RATE_WINDOW);
    }
}

/// As linhas publicadas agora, para conferir antes de entregar.
type Rows<'a> = dyn Fn() -> Option<Arc<Vec<SessionRow>>> + Sync + 'a;

/// Como terminou a tentativa de devolver uma resposta.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// Devolvida ou recusada de vez: esta resposta não é relida.
    Done,
    /// Falha passageira: tenta de novo depois de `BACKOFF`.
    Retry,
    /// A linha mudou entre a lista e o histórico: decide de novo pelo relógio dela.
    Moved,
}

#[derive(Default)]
struct Watcher {
    /// Desde quando a filha está parada nesta resposta (`last_reply_at`).
    idle: HashMap<String, (Instant, Option<f64>)>,
    /// Última resposta já decidida: não relê nem reentrega.
    handled: HashMap<String, f64>,
    retry_at: HashMap<String, Instant>,
    rate: RateLimit,
    /// Filhas com registro em `link-returns.json` já conferido nesta vigia.
    known: HashSet<String>,
    /// Desde quando a filha espera nesta interação (`interaction_id`).
    asking: HashMap<String, (Instant, String)>,
    /// Avisos de pergunta ao pai: limite próprio, fora do das respostas.
    question_rate: RateLimit,
    question_retry_at: HashMap<String, Instant>,
    /// Tirar da fila do pai o aviso que perdeu o sentido falhou passageiro: tenta de novo depois disso.
    cancel_retry_at: HashMap<String, Instant>,
    /// Filhas com aviso ainda na fila do pai, pela última leitura: a rodada relê o arquivo por elas.
    open_asks: HashSet<String>,
    /// O arquivo já foi lido uma vez nesta vigia: aviso pendente de antes do reinício entra em `open_asks`.
    asks_seeded: bool,
    /// Última interação avisada (ou já avisada antes do reinício) por filha, nesta vigia: dois menus com o
    /// mesmo texto são avisos distintos, e falha ao gravar o registro não reavisa.
    notified: HashMap<String, String>,
    /// Aviso entregue que o registro não gravou: vale nesta vigia e a gravação se repete, sem reenviar o aviso.
    unrecorded: HashMap<String, Unrecorded>,
    /// Desde quando a filha está sem interação com a chave de um aviso ainda gravada.
    closed: HashMap<String, Instant>,
    /// Pergunta avisada do registro que fechou, até o pai ouvir como acabou.
    closing: HashMap<String, Resolving>,
    /// A avisada que saiu do registro para o aviso da seguinte, ainda à espera de ser contada.
    parked: HashMap<String, Resolving>,
    /// Pais Claude nesta rodada: só eles repassam por `AskUserQuestion` com a marca.
    claude_parents: HashSet<String>,
    /// Texto da filha antes da pergunta, lido uma vez por `interaction_id`; `None` = não havia ou não leu.
    question_context: HashMap<String, (String, Option<String>)>,
    /// Flag Beta "Nova coordenação" lida no começo de cada rodada.
    coordination_beta: bool,
}

impl Watcher {
    fn due(&self, child: &str, reply_at: f64, now: Instant) -> bool {
        self.handled.get(child) != Some(&reply_at) && self.retry_at.get(child).is_none_or(|t| now >= *t)
    }

    fn finish(&mut self, child: &str, outcome: Outcome, now: Instant) {
        match outcome {
            Outcome::Done => { self.retry_at.remove(child); }
            Outcome::Retry => { self.handled.remove(child); self.retry_at.insert(child.to_owned(), now + BACKOFF); }
            Outcome::Moved => { self.handled.remove(child); }
        }
    }

    async fn round(&mut self, st: &Arc<AppState>, server: &str, children: &[&SessionRow], current: &Rows<'_>) {
        self.coordination_beta = crate::coordination_beta::enabled(st);
        let now = Instant::now();
        let present = |n: &String| children.iter().any(|r| &r.name == n);
        self.idle.retain(|n, _| present(n));
        self.handled.retain(|n, _| present(n));
        self.retry_at.retain(|n, _| present(n));
        self.known.retain(|n| present(n));
        self.asking.retain(|n, _| present(n));
        self.question_retry_at.retain(|n, _| present(n));
        self.cancel_retry_at.retain(|n, _| present(n));
        self.open_asks.retain(|n| present(n));
        self.notified.retain(|n, _| present(n));
        self.unrecorded.retain(|n, _| present(n));
        self.closed.retain(|n, _| present(n));
        self.closing.retain(|n, _| present(n));
        self.parked.retain(|n, _| present(n));
        self.question_context.retain(|n, _| present(n));
        self.rate.forget_old(now);
        self.question_rate.forget_old(now);
        // Já na primeira vista: o registro criado aqui só deixa voltar resposta posterior a ele.
        let unseen: Vec<String> = children.iter().map(|r| r.name.clone()).filter(|n| !self.known.contains(n)).collect();
        if !unseen.is_empty() {
            let (dir, names, at) = (st.hangar_dir.clone(), unseen.clone(), wall_now());
            match blocking(move || link_state::ensure_linked(&dir, &names, at)).await {
                Ok(created) => {
                    for child in created {
                        report(st, &child, "link_returns_entry_missing", "filha ligada sem registro de ligação; só as respostas de agora em diante voltam", "");
                    }
                    self.known.extend(unseen);
                }
                Err(e) => return unreadable(st, &e),
            }
        }
        let mut links: Option<LinkReturns> = None;
        // Interação já avisada nesta vigia não relê o arquivo; só a que fechou depois do aviso.
        let asks = !self.asks_seeded || children.iter().any(|r| self.unrecorded.contains_key(&r.name) || match open_interaction(r) {
            Some(id) => self.notified.get(&r.name) != Some(&id),
            None => self.open_asks.contains(&r.name) || self.notified.contains_key(&r.name) || self.closed.contains_key(&r.name),
        });
        if asks {
            let dir = st.hangar_dir.clone();
            let read = match blocking(move || link_state::read(&dir)).await {
                Ok(read) => read,
                Err(e) => return unreadable(st, &e),
            };
            self.asks_seeded = true;
            self.claude_parents = current().map(|rows| rows.iter()
                .filter(|r| matches!(Provider::parse(&r.provider), Some(Provider::Claude | Provider::ClaudeHeadless)))
                .map(|r| r.name.clone()).collect()).unwrap_or_default();
            self.open_asks = children.iter().filter(|r| read.get(&r.name).is_some_and(|l| l.asked_queue_id.is_some())
                || self.unrecorded.get(&r.name).is_some_and(|u| u.queue.is_some())).map(|r| r.name.clone()).collect();
            for row in children {
                let Some(link) = read.get(&row.name) else { continue };
                let mut link = link.clone();
                if let Some(pending) = self.unrecorded.get(&row.name).cloned() {
                    let write = pending.clone();
                    if record_ask(st, &row.name, move |entry| write.apply(entry)).await { self.unrecorded.remove(&row.name); }
                    pending.apply(&mut link);
                }
                self.ask(st, row, &link, now, current).await;
            }
            links = Some(read);
        }
        for row in children {
            if row.state != "idle" {
                self.idle.remove(&row.name);
                continue;
            }
            let since = match self.idle.get(&row.name) {
                Some((since, at)) if *at == row.last_reply_at => *since,
                _ => { self.idle.insert(row.name.clone(), (now, row.last_reply_at)); now }
            };
            let Some(reply_at) = row.last_reply_at else { continue };
            if now - since < SETTLE || !self.due(&row.name, reply_at, now) { continue; }
            if links.is_none() {
                let dir = st.hangar_dir.clone();
                match blocking(move || link_state::read(&dir)).await {
                    Ok(read) => links = Some(read),
                    Err(e) => return unreadable(st, &e),
                }
            }
            let mut check = Check {
                last_reply_at: row.last_reply_at, link: links.as_ref().and_then(|l| l.get(&row.name)).cloned(), now: wall_now(),
                parent: row.linked_by.as_deref().unwrap_or_default(), server, continues: false,
                coordination_beta: self.coordination_beta,
            };
            self.handled.insert(row.name.clone(), reply_at);
            if !settled(&check) { continue; }
            check.continues = continues_alone(st, row).await;
            let outcome = give_back(st, row, &check, reply_at, &mut self.rate, current).await;
            self.finish(&row.name, outcome, now);
        }
    }
}

/// O que fazer nesta rodada com a interação aberta da filha.
#[derive(Debug, PartialEq)]
enum QuestionStep {
    /// Avisar o pai com este texto.
    Send(String),
    /// A interação avisada sumiu: tirar da fila do pai a linha do aviso, se ainda espera.
    Cancel(String),
    /// Aberta há menos de `SETTLE`.
    Wait,
    Skip,
    /// Avisos demais desta filha na janela de `RATE_WINDOW`.
    Limited,
    /// A interação avisada fechou sem linha na fila: a chave gravada sai, ou o próximo pedido de mesmo texto,
    /// depois de um reinício, seria dado como já avisado.
    Forget,
    /// A pergunta avisada (`tool_use_id`) que chegou ao pai sumiu da linha, ou outra abriu no lugar dela: o
    /// transcript da filha diz se acabou e como.
    Closed(String),
}

impl Watcher {
    /// Decisão pura sobre a linha e o registro da filha; só mexe no relógio da espera e consulta o limite.
    fn question_step(&mut self, row: &SessionRow, link: &LinkReturn, kind: Option<&InteractionKind>, now: Instant) -> QuestionStep {
        let child = &row.name;
        let Some(id) = open_interaction(row) else {
            self.asking.remove(child);
            self.question_context.remove(child);
            if let Some(queued) = &link.asked_queue_id { return QuestionStep::Cancel(queued.clone()); }
            if link.asked_key.is_some() {
                // Fechada depois de avisada nesta vigia, ou fechada há `SETTLE`: logo depois do reinício o pedido ainda
                // aberto pode voltar com outro ID, e a chave é o que segura o aviso repetido.
                let since = *self.closed.entry(child.clone()).or_insert(now);
                if !self.notified.contains_key(child) && now - since < SETTLE { return QuestionStep::Wait; }
                return match &link.asked_call { Some(call) => QuestionStep::Closed(call.clone()), None => QuestionStep::Forget };
            }
            // Nada gravado a limpar: a vigia esquece a interação fechada e para de reler o arquivo por ela.
            self.closed.remove(child);
            self.notified.remove(child);
            return QuestionStep::Skip;
        };
        self.closed.remove(child);
        let since = match self.asking.get(child) {
            Some((since, seen)) if *seen == id => *since,
            _ => { self.asking.insert(child.clone(), (now, id.clone())); now }
        };
        let relay = row.linked_by.as_ref().is_some_and(|parent| self.claude_parents.contains(parent));
        let reask = reask(link, row);
        let context = self.question_context.get(child).filter(|(seen, _)| *seen == id).and_then(|(_, text)| text.as_deref());
        let text = question_message_for(child, &id, row, kind, relay, reask, context, self.coordination_beta);
        let asked = match self.notified.get(child) {
            Some(notified) => *notified == id,
            // Vigia nova (reinício): o ID antigo morreu, vale a chave gravada, que o reinício não muda.
            None => link.asked_key.as_deref() == Some(ask_key(&id, kind, &text).as_str()),
        };
        if asked {
            self.notified.insert(child.clone(), id);
            return QuestionStep::Skip;
        }
        if let Some(queued) = &link.asked_queue_id { return QuestionStep::Cancel(queued.clone()); }
        // Outra pergunta no lugar da avisada (Q1 → Q2 sem passar pela linha vazia): a avisada se resolve antes do aviso
        // novo. A mesma chamada com outro ID é a mesma pergunta depois de reabrir, e só ganha o ID novo.
        // Dá à avisada `SETTLE` para ser contada antes; depois o aviso novo sai e ela segue sendo resolvida à parte. Sem a
        // chamada da aberta não há como dizer que é outra pergunta.
        if let Some(call) = &link.asked_call && question_call(row).is_some_and(|open| open != *call) && now - since < SETTLE {
            return QuestionStep::Closed(call.clone());
        }
        if now - since < SETTLE { return QuestionStep::Wait; }
        // A resposta do pai ainda à espera da rota pode fechar a pergunta: o aviso espera o desfecho dela.
        if reask == Reask::Pending { return QuestionStep::Wait; }
        if kind.is_none() && now - since < SETTLE + KIND_GRACE { return QuestionStep::Wait; }
        if !self.question_rate.allow(child, now) { return QuestionStep::Limited; }
        QuestionStep::Send(text)
    }

    /// Avisa o pai da interação aberta da filha, ou tira da fila dele o aviso que perdeu o sentido.
    async fn ask(&mut self, st: &Arc<AppState>, row: &SessionRow, link: &LinkReturn, now: Instant, current: &Rows<'_>) {
        let child = row.name.as_str();
        let parent = row.linked_by.as_deref().unwrap_or_default();
        let id = open_interaction(row);
        // Na espera da nova tentativa só o cancelamento da linha que perdeu o sentido segue.
        // Pai de outra máquina não recebe aviso de pergunta: o `child_answer` só alcança filha desta máquina.
        if parent.is_empty() || is_remote(parent) { return; }
        self.parked_question(st, row, link, now, current).await;
        // A mesma chamada aberta de novo: o fechamento visto era a filha reabrindo.
        if self.closing.get(child).is_some_and(|pending| question_call(row).as_deref() == Some(pending.call.as_str())) { self.closing.remove(child); }
        if id.is_some() && self.question_retry_at.get(child).is_some_and(|t| now < *t) { return; }
        let kind = match id.as_deref() {
            Some(id) if self.notified.get(child).map(String::as_str) != Some(id) => interaction_kind(st, child, id).await,
            _ => None,
        };
        // Lido antes da decisão pura, que não lê disco; só a pergunta leva o texto, e a chave dela é só o ID.
        if kind == Some(InteractionKind::Question) && let Some(id) = id.as_deref()
            && self.question_context.get(child).is_none_or(|(seen, _)| seen != id) {
            let context = read_context(row).await.unwrap_or_else(|e| {
                report(st, child, "link_question_context_unreadable", "texto da filha antes da pergunta ilegível; o aviso sai sem ele", &io_kind(&e));
                // Fora do cache: a próxima volta lê de novo enquanto o aviso não sai.
                None
            });
            if let Some(context) = context { self.question_context.insert(child.to_owned(), (id.to_owned(), context)); }
        }
        match self.question_step(row, link, kind.as_ref(), now) {
            QuestionStep::Wait | QuestionStep::Skip => {}
            QuestionStep::Limited => {
                report(st, child, "link_question_rate_limited", "perguntas demais da filha em 10 min; não avisa o pai", "");
                self.question_retry_at.insert(child.to_owned(), now + BACKOFF);
            }
            QuestionStep::Forget => {
                // Gravação que falha mantém `notified`: o próximo pedido de mesmo texto é outro aviso, e tenta de novo.
                self.unrecorded.remove(child);
                self.closing.remove(child);
                if record_ask(st, child, |entry| if entry.asked_queue_id.is_none() { forget_asked(entry); }).await {
                    self.notified.remove(child);
                    self.closed.remove(child);
                }
            }
            QuestionStep::Closed(call) => self.closed_question(st, row, link, &call, now, current).await,
            QuestionStep::Cancel(queued) => {
                if self.cancel_retry_at.get(child).is_some_and(|t| now < *t) { return; }
                let cancelled = crate::session_write::control::cancel_waiting(st, parent, &queued).await;
                let settled = cancel_settled(&cancelled);
                // Com o pai ocupado só a primeira falha da série vai ao diário; as novas tentativas não.
                if let Err(code) = &cancelled && (settled || !self.cancel_retry_at.contains_key(child)) {
                    report(st, child, "link_question_cancel_failed", "pergunta já resolvida segue na fila do pai", code);
                }
                // Pai ocupado ou acordando: a linha segue registrada e a tentativa volta depois.
                if !settled {
                    self.cancel_retry_at.insert(child.to_owned(), now + BACKOFF);
                    return;
                }
                self.cancel_retry_at.remove(child);
                self.open_asks.remove(child);
                // Tirado antes de entregar, o pai nunca leu o aviso: a chamada sai junto, e não há o que contar a ele. A
                // interação fechada leva a chave; trocada por outra, a chave fica até a nova ser avisada. Já fora da
                // fila, o pai leu: a chamada fica, e a pergunta se resolve pelo `Closed`.
                let unseen = cancelled == Ok(true);
                let forget = id.is_none() && unseen;
                match self.unrecorded.get_mut(child) {
                    Some(_) if forget => { self.unrecorded.remove(child); }
                    Some(pending) => { pending.queue = None; if unseen { pending.call = None; } }
                    None => {}
                }
                let cleared = record_ask(st, child, move |entry| if entry.asked_queue_id.as_deref() == Some(queued.as_str()) {
                    entry.asked_queue_id = None;
                    if unseen { entry.asked_call = None; }
                    if forget { forget_asked(entry); }
                }).await;
                if forget && cleared { self.notified.remove(child); }
                // Entregue e fechada: a filha segue relida até o `Closed` contar o fim, mesmo sem `notified` (reinício).
                if id.is_none() && !unseen { self.closed.entry(child.to_owned()).or_insert(now); }
            }
            QuestionStep::Send(text) => {
                let Some(id) = id else { return };
                let key = ask_key(&id, kind.as_ref(), &text);
                let call = (kind == Some(InteractionKind::Question)).then(|| question_call(row)).flatten();
                // A avisada antes desta, ainda sem fim contado, sai do registro e é resolvida à parte.
                if let Some(old) = link.asked_call.clone().filter(|old| call.as_ref() != Some(old)) {
                    let pending = self.closing.remove(child).filter(|pending| pending.call == old)
                        .unwrap_or_else(|| Resolving::new(&old, link.asked_key.as_deref().unwrap_or(&old), now));
                    self.parked.insert(child.to_owned(), pending);
                }
                let message = MessageContext::automation(st, true);
                let ((status, answer), queued) = message.scope(crate::session_write::input::deliver_reply_entry(st, parent, &text)).await;
                if !status.is_success() {
                    let code = answer["detail"]["code"].as_str().unwrap_or("erro_envio_falhou_desconhecida");
                    report(st, child, code, "pergunta da filha não chegou ao pai", &status.as_u16().to_string());
                    if transient(status) { self.question_retry_at.insert(child.to_owned(), now + BACKOFF); return; }
                    // Recusa de vez (pai sumiu, pedido recusado): esta pergunta não insiste, e o pai, que não a recebeu,
                    // não ouve como ela acabou.
                    self.notified.insert(child.to_owned(), id);
                    let pending = Unrecorded { key, queue: None, call: None };
                    let write = pending.clone();
                    if record_ask(st, child, move |entry| write.apply(entry)).await { self.unrecorded.remove(child); } else { self.unrecorded.insert(child.to_owned(), pending); }
                    return;
                }
                self.question_rate.record(child, now);
                if queued.is_some() { self.open_asks.insert(child.to_owned()); }
                self.notified.insert(child.to_owned(), id);
                // Sem o registro gravado, o aviso fica na memória e a gravação se repete: a pergunta que fechar ainda tira a
                // linha da fila do pai e conta o fim pela chamada.
                let pending = Unrecorded { key, queue: queued, call };
                let write = pending.clone();
                if record_ask(st, child, move |entry| write.apply(entry)).await { self.unrecorded.remove(child); } else { self.unrecorded.insert(child.to_owned(), pending); }
                st.diag.record_line(forwarded_line(child));
            }
        }
    }

    /// A pergunta avisada do registro não está mais aberta como estava: conta ao pai como ela acabou e solta o registro.
    async fn closed_question(&mut self, st: &Arc<AppState>, row: &SessionRow, link: &LinkReturn, call: &str, now: Instant, current: &Rows<'_>) {
        let child = row.name.as_str();
        let mut pending = match self.closing.remove(child) {
            Some(pending) if pending.call == call => pending,
            _ => Resolving::new(call, link.asked_key.as_deref().unwrap_or(call), now),
        };
        if resolve(st, row, &link.parent_answers, &mut pending, now, current).await == Resolved::Wait {
            self.closing.insert(child.to_owned(), pending);
            return;
        }
        // Contado: a gravação que falha deixa a pendência marcada como contada, e a próxima rodada só solta.
        pending.told = true;
        if !self.release(st, child, call).await { self.closing.insert(child.to_owned(), pending); }
    }

    /// A pergunta tirada do registro para o aviso da seguinte segue sendo resolvida sozinha, sem segurar o aviso.
    async fn parked_question(&mut self, st: &Arc<AppState>, row: &SessionRow, link: &LinkReturn, now: Instant, current: &Rows<'_>) {
        let child = row.name.as_str();
        let Some(mut pending) = self.parked.remove(child) else { return };
        if resolve(st, row, &link.parent_answers, &mut pending, now, current).await == Resolved::Wait {
            self.parked.insert(child.to_owned(), pending);
            return;
        }
        let (call, notice) = (pending.call.clone(), pending.notice.clone());
        record_ask(st, child, move |entry| entry.parent_answers.retain(|mark| mark.call.as_deref() != Some(call.as_str()) && mark.id != notice)).await;
    }

    /// Solta a pergunta resolvida do registro. `false` = a gravação falhou.
    async fn release(&mut self, st: &AppState, child: &str, call: &str) -> bool {
        self.unrecorded.remove(child);
        let call = call.to_owned();
        let written = record_ask(st, child, move |entry| if entry.asked_call.as_deref() == Some(call.as_str()) && entry.asked_queue_id.is_none() { forget_asked(entry); }).await;
        if written {
            self.notified.remove(child);
            self.closed.remove(child);
            self.closing.remove(child);
        }
        written
    }
}

/// Pergunta avisada que fechou, até o pai ouvir como acabou. O fim lido fica guardado: a filha que segue
/// trabalhando empurra o resultado para fora da janela lida antes de o pai ocupado receber o recado.
#[derive(Clone, Debug)]
struct Resolving {
    call: String,
    /// `interaction_id` citado no aviso ao pai.
    notice: String,
    since: Instant,
    closure: Option<Closure>,
    retry_at: Option<Instant>,
    unread_reported: bool,
    told: bool,
}

impl Resolving {
    fn new(call: &str, notice: &str, now: Instant) -> Self {
        Self { call: call.to_owned(), notice: notice.to_owned(), since: now, closure: None, retry_at: None, unread_reported: false, told: false }
    }
}

#[derive(Debug, PartialEq)]
enum Resolved { Wait, Done }

/// Decide e conta ao pai o fim de uma pergunta avisada, se ninguém da parte dele a respondeu.
async fn resolve(st: &Arc<AppState>, row: &SessionRow, marks: &[ParentAnswer], pending: &mut Resolving, now: Instant, current: &Rows<'_>) -> Resolved {
    let child = row.name.as_str();
    let parent = row.linked_by.as_deref().unwrap_or_default();
    if pending.told { return Resolved::Done; }
    if pending.retry_at.is_some_and(|t| now < t) { return Resolved::Wait; }
    match parent_mark(marks, &pending.call, Some(&pending.notice), wall_now(), answering) {
        // A rota do pai ainda não respondeu: se recusar, a resposta foi do dono.
        Mark::Pending => return Resolved::Wait,
        Mark::Confirmed => return Resolved::Done,
        Mark::None => {}
    }
    if pending.closure.is_none() {
        match read_closure(row, &pending.call).await {
            Ok(found) => pending.closure = found,
            Err(e) if !pending.unread_reported => {
                report(st, child, "link_question_answer_unreadable", "resposta dada na filha ilegível", &io_kind(&e));
                pending.unread_reported = true;
            }
            Err(_) => {}
        }
    }
    let Some(closure) = pending.closure.clone() else {
        // Sem resultado a pergunta não acabou: é a filha reabrindo, e o pai não ouve um fim que não houve.
        if now - pending.since < CLOSE_GIVE_UP { return Resolved::Wait; }
        report(st, child, "link_question_closed_without_result", "pergunta avisada sumiu sem resultado; o pai não é avisado", "");
        return Resolved::Done;
    };
    if tell_parent(st, parent, child, &pending.call, &pending.notice, Some(&closure), current).await == Told::Retry {
        pending.retry_at = Some(now + BACKOFF);
        return Resolved::Wait;
    }
    Resolved::Done
}

/// Chave, chamada e marcas da resposta saem juntas: deixadas, valeriam para a próxima pergunta. Marca de outra
/// pergunta, ainda à espera da rota, fica.
fn forget_asked(entry: &mut LinkReturn) {
    let (key, call) = (entry.asked_key.take(), entry.asked_call.take());
    entry.parent_answers.retain(|mark| !(call.is_some() && mark.call == call || key.as_deref() == Some(mark.id.as_str())));
}

/// O aviso entregue como o registro o guarda.
#[derive(Clone, Debug)]
struct Unrecorded { key: String, queue: Option<String>, call: Option<String> }

impl Unrecorded {
    fn apply(&self, entry: &mut LinkReturn) {
        entry.asked_key = Some(self.key.clone());
        entry.asked_queue_id = self.queue.clone();
        entry.asked_call = self.call.clone();
    }
}

/// Chave gravada do aviso, que vale depois de reiniciar, quando o `interaction_id` nasce outro. A pergunta
/// fica pelo ID: o antigo morreu e o pai precisa do novo para o `child_answer`, então ela vai de novo uma
/// vez. Menu e permissão ficam pelo texto do aviso, que não cita o ID: não se repetem.
fn ask_key(id: &str, kind: Option<&InteractionKind>, text: &str) -> String {
    if kind == Some(&InteractionKind::Question) { return id.to_owned(); }
    let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    let hex: String = digest.as_ref()[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{NOTICE_KEY}{hex}")
}

/// Grava a pergunta avisada no registro da filha; falha vai ao diário (`notified` segura o reaviso). `true` = gravado.
async fn record_ask(st: &AppState, child: &str, change: impl FnOnce(&mut LinkReturn) + Send + 'static) -> bool {
    let (dir, name) = (st.hangar_dir.clone(), child.to_owned());
    let written = blocking(move || link_state::update(&dir, |all| { if let Some(entry) = all.get_mut(&name) { change(entry); } })).await;
    if let Err(e) = &written { report(st, child, "link_returns_write_failed", "pergunta da filha avisada não gravada", &io_kind(e)); }
    written.is_ok()
}

fn forwarded_line(child: &str) -> serde_json::Value {
    serde_json::json!({"evento": "rust.link_question_forwarded", "nivel": "ok", "sessao": child, "codigo": "link_question_forwarded"})
}

/// O cancelamento do aviso acabou: tirado, já fora da fila, ou recusado de vez. Falha passageira não.
fn cancel_settled(cancelled: &Result<bool, String>) -> bool {
    let Err(code) = cancelled else { return true };
    !(matches!(code.as_str(), "busy" | "asleep_waking" | "runtime_watcher" | "runtime_unhealthy" | "other_terminal_starting" | "session_transfer_busy")
        || code == crate::runtime::gateway::ASLEEP_WAKING || code == crate::runtime::codex_relaunch::STARTING)
}

/// O tipo pela identidade publicada; vínculo ou ID ilegível é `None`: espera `KIND_GRACE`, depois vale como permissão.
async fn interaction_kind(st: &AppState, child: &str, id: &str) -> Option<InteractionKind> {
    let runtime = st.state.runtime.get()?;
    let binding = runtime.interaction_binding_readonly(child).await.ok()?;
    st.interactions.expected(&binding, Some(id)).ok().map(|expected| expected.target.kind)
}

fn cut(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max { return text.to_owned(); }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

/// O fim do texto, onde fica a explicação da pergunta; começa numa linha inteira quando há quebra no trecho.
fn tail(text: &str, max: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= max { return text.to_owned(); }
    let kept: String = text.chars().skip(count - max).collect();
    let kept = kept.split_once('\n').map_or(kept.as_str(), |(_, rest)| rest);
    format!("…{}", kept.trim_start())
}

/// Perguntas abertas como (texto, opções como (rótulo, descrição)): o formulário inteiro quando há, senão a pergunta
/// da linha, sem descrição.
fn asked_items(row: &SessionRow) -> Vec<(String, Vec<(String, String)>)> {
    let form = row.ask_form.clone().and_then(|form| serde_json::from_value::<hangar_api::ask::AskQuestion>(form).ok());
    match form.filter(|form| !form.questions.is_empty()) {
        Some(form) => form.questions.into_iter().map(|q| (q.question, q.options.into_iter().map(|o| (o.label, o.description)).collect())).collect(),
        None => vec![(row.question.clone().unwrap_or_default(),
            row.options.clone().unwrap_or_default().into_iter().map(|label| (label, String::new())).collect())],
    }
}

static CITED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
    r"(?i)(?:^|[\s(`'\x22])(/[^\s`'\x22()<>]+\.(?:png|jpe?g|gif|webp|avif|bmp|svg|html|pdf|mp4|webm|mov))\b").unwrap());

/// Imagem, página e vídeo citados por caminho absoluto no contexto e na pergunta, inteiros: o corte do contexto
/// não os perde, e o app só os mostra quando o pai os cita na resposta dele.
fn cited_files(context: Option<&str>, items: &[(String, Vec<(String, String)>)]) -> Vec<String> {
    let texts = context.into_iter().map(str::to_owned).chain(items.iter().flat_map(|(question, options)|
        std::iter::once(question.clone()).chain(options.iter().flat_map(|(label, description)| [label.clone(), description.clone()]))));
    let mut files: Vec<String> = Vec::new();
    for text in texts {
        for found in CITED.captures_iter(&text) {
            if !files.iter().any(|f| f == &found[1]) { files.push(found[1].to_owned()); }
        }
    }
    files
}

/// Texto da filha logo antes da pergunta `call`, no mesmo turno; pergunta sem a chamada não tem contexto.
/// `None` quando a chamada ainda não está na janela lida: quem chama lê de novo na próxima volta.
fn context_of(events: &[ChatEvent], call: Option<&str>) -> Option<Option<String>> {
    let Some(call) = call else { return Some(None) };
    let end = events.iter().rposition(|e| e.kind == ChatKind::ToolUse && e.tool_use_id.as_deref() == Some(call))?;
    // Só o texto colado à chamada: outra ferramenta no meio é de outra pergunta do mesmo turno.
    Some(events[..end].iter().rev().take_while(|e| !matches!(e.kind, ChatKind::UserMsg | ChatKind::ToolUse | ChatKind::ToolResult))
        .find(|e| e.kind == ChatKind::AssistantMsg)
        .and_then(|e| e.text.as_deref()).map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned))
}

/// Pela mesma leitura da cauda do `read_closure`, sem tocar na varredura guardada do turno.
async fn read_context(row: &SessionRow) -> io::Result<Option<Option<String>>> {
    let (Some(provider), Some(jsonl)) = (Provider::parse(&row.provider), row.jsonl.clone().filter(|j| !j.is_empty())) else { return Ok(Some(None)) };
    let call = question_call(row);
    blocking(move || {
        let events = merged_history_capped(&HistoryRequest {
            provider, jsonl: PathBuf::from(jsonl), queue: None, limit: Some(ANSWER_WINDOW), tail_window: TAIL_WINDOW,
        }, MAX_READ)?;
        Ok(context_of(&events, call.as_deref()))
    }).await
}

/// A pergunta aberta diante do aviso gravado: outra chamada é nova; a mesma chamada com outro ID (reinício, filha
/// reabrindo) segue aberta, e as marcas do pai dizem se a resposta dele ainda pode fechá-la.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reask {
    New,
    /// A rota da resposta do pai ainda não respondeu.
    Pending,
    /// O pai respondeu e a pergunta não fechou.
    NotClosed,
    /// Nada do pai chegou à pergunta (recado não responde pergunta).
    Unanswered,
}

fn reask(link: &LinkReturn, row: &SessionRow) -> Reask {
    let Some(call) = link.asked_call.as_deref().filter(|call| question_call(row).as_deref() == Some(*call)) else { return Reask::New };
    match parent_mark(&link.parent_answers, call, link.asked_key.as_deref(), wall_now(), answering) {
        Mark::Pending => Reask::Pending,
        Mark::Confirmed => Reask::NotClosed,
        Mark::None => Reask::Unanswered,
    }
}

/// Só a pergunta (`Question`) convida o pai a responder; menu, plano e permissão são do dono.
fn question_message(child: &str, id: &str, row: &SessionRow, kind: Option<&InteractionKind>, relay: bool, reask: Reask,
    context: Option<&str>) -> String {
    question_message_for(child, id, row, kind, relay, reask, context, false)
}

fn question_message_for(child: &str, id: &str, row: &SessionRow, kind: Option<&InteractionKind>, relay: bool, reask: Reask,
    context: Option<&str>, beta: bool) -> String {
    let prefix = if beta {
        format!("[de: {child}] [{}]", hangar_delegation::coord_marker::CHILD_CHANNEL)
    } else {
        format!("[de: {child}]")
    };
    if kind != Some(&InteractionKind::Question) {
        let text = row.question.as_deref().or(row.label.as_deref()).filter(|t| !t.trim().is_empty()).unwrap_or("sem texto");
        return format!("{prefix} pedido esperando o dono: {}. O dono decide no app.", cut(text, ASK_CHARS));
    }
    let items = asked_items(row);
    let same = format!("{prefix} a mesma pergunta já avisada, ainda aberta, agora com interaction_id {id} (o anterior não vale mais).");
    let mut text = match reask {
        Reask::New | Reask::Pending => format!("{prefix} pergunta (interaction_id {id}):"),
        Reask::NotClosed => format!("{same} Sua resposta anterior não a fechou: responda de novo com o ID novo:"),
        Reask::Unanswered => format!("{same} Nenhuma resposta a fechou (recado não responde pergunta): responda com o ID novo:"),
    };
    for (n, (question, options)) in items.iter().enumerate() {
        if items.len() > 1 { text.push_str(&format!("\n{}) {}", n + 1, cut(question, ASK_CHARS))); } else { text.push_str(&format!(" {}", cut(question, ASK_CHARS))); }
        for (i, (label, description)) in options.iter().enumerate() {
            text.push_str(&format!("\n{}. {}", i + 1, cut(label, ASK_CHARS)));
            if !description.trim().is_empty() { text.push_str(&format!(" — {}", cut(description, ASK_CHARS))); }
        }
    }
    if let Some(context) = context.filter(|context| !context.trim().is_empty()) {
        text.push_str(&format!("\nContexto da filha:\n{}", tail(context, CONTEXT_CHARS)));
    }
    let files = cited_files(context, &items);
    if !files.is_empty() {
        text.push_str(&format!("\nArquivos que a filha citou (o dono só os vê num texto da sua resposta, um caminho absoluto por linha, \
            antes de perguntar; dentro da pergunta não aparecem):\n{}", files.join("\n")));
    }
    if beta {
        text.push_str("\nConfira primeiro seu próprio contexto, código e contratos para responder diretamente à filha via child_answer. Só abra AskUserQuestion ao dono se for decisão real dele ou senha/token.");
    }
    text.push_str(&format!("\nResponda com child_answer (alvo {child}, interaction_id {id})."));
    text.push_str(&format!("\nSem a tool child_answer: {ANSWER_COMMAND} {child} {id} <n.º da opção | \"{}resposta livre\">.", hangar_delegation::answer::TEXT_PREFIX));
    text.push_str("\nPergunta de senha ou token não se responde por child_answer nem pelo comando: fica com o dono, na filha.");
    if let Some(call) = question_call(row).filter(|_| relay) {
        text.push_str(&format!("\nSe for perguntar ao dono, use AskUserQuestion com metadata {{source: \"{RELAY_SOURCE}{call}\"}} e leve \
            na pergunta o contexto da filha (o texto dela antes da pergunta e a descrição de cada opção), não só um resumo."));
    }
    text
}

/// `tool_use_id` da pergunta aberta na linha: o mesmo depois de reiniciar, quando o `interaction_id` nasce outro.
pub(crate) fn question_call(row: &SessionRow) -> Option<String> {
    row.ask_form.as_ref().and_then(|form| form["tool_use_id"].as_str()).filter(|call| !call.is_empty()).map(str::to_owned)
}

/// Quanto a marca do `child_answer` ainda à espera da rota segura a decisão; passada, vale como não respondida.
const PENDING_ANSWER: f64 = 120.0;
/// Pergunta que sumiu sem resultado no transcript (filha reabrindo): espera isto antes de contar ao pai que acabou.
const CLOSE_GIVE_UP: Duration = Duration::from_secs(600);

/// Marcas guardadas por filha: tentativas antigas saem primeiro.
const ANSWER_MARKS: usize = 8;

/// O pai (ou o servidor, pela pergunta de repasse dele) vai responder com este ID. A chamada vai junto quando o
/// aviso já está gravado; antes disso o ID basta, porque o `asked_key` gravado depois é esse mesmo ID.
fn mark_answering(entry: &mut LinkReturn, id: &str, attempt: &str, now: f64) {
    let call = (entry.asked_key.as_deref() == Some(id)).then(|| entry.asked_call.clone()).flatten();
    entry.parent_answers.push(ParentAnswer { attempt: attempt.to_owned(), id: id.to_owned(), call, at: now, confirmed: false });
    let excess = entry.parent_answers.len().saturating_sub(ANSWER_MARKS);
    entry.parent_answers.drain(..excess);
}

/// A rota respondeu esta tentativa: saiu (ou pode ter saído) confirma a marca dela; recusada, só ela sai.
fn settle_answer(entry: &mut LinkReturn, attempt: &str, sent: bool) {
    if sent {
        if let Some(mark) = entry.parent_answers.iter_mut().find(|mark| mark.attempt == attempt) { mark.confirmed = true; }
    } else {
        entry.parent_answers.retain(|mark| mark.attempt != attempt || mark.confirmed);
    }
}

/// Grava a marca antes da rota, porque a pergunta pode fechar já na resposta. `None` = não gravou: não responda.
pub(crate) async fn parent_answering(st: &AppState, child: &str, id: &str) -> Option<String> {
    let (id, now, attempt) = (id.to_owned(), wall_now(), crate::mods::state::random_hex(16));
    let mark = attempt.clone();
    if !record_ask(st, child, move |entry| mark_answering(entry, &id, &mark, now)).await { return None; }
    if let Ok(mut running) = ANSWERING.lock() { running.insert(attempt.clone()); }
    Some(attempt)
}

pub(crate) async fn parent_answer_settled(st: &AppState, child: &str, attempt: &str, sent: bool) {
    if let Ok(mut running) = ANSWERING.lock() { running.remove(attempt); }
    let attempt = attempt.to_owned();
    record_ask(st, child, move |entry| settle_answer(entry, &attempt, sent)).await;
}

/// Saiu ou pode ter saído: só o que prova que nada chegou à pergunta tira a marca do pai.
pub(crate) fn answer_maybe_sent(status: u16, value: &serde_json::Value) -> bool {
    const NOTHING_SENT: [&str; 11] = ["erro_interacao_desatualizada", "erro_interacao_sem_identidade", "erro_interacao_indisponivel",
        "erro_sem_resposta", "erro_resposta_nao_entregue", "erro_terminal_aberto", "erro_codex_resposta_invalida",
        "erro_corpo_invalido", "erro_permissao_do_dono", "runtime_unhealthy", "session_transfer_busy"];
    if (200..300).contains(&status) { return true; }
    !(matches!(status, 401 | 403 | 404 | 422) || value["detail"]["code"].as_str().is_some_and(|code| NOTHING_SENT.contains(&code)))
}

#[derive(Debug, PartialEq)]
enum Mark { None, Pending, Confirmed }

/// Quem respondeu a pergunta avisada `call`, pelas marcas: pela chamada, ou pelo ID do aviso. A marca da rota
/// ainda rodando neste processo segura sem prazo; a de antes de um reinício, só por `PENDING_ANSWER`.
fn parent_mark(marks: &[ParentAnswer], call: &str, notice: Option<&str>, now: f64, running: impl Fn(&str) -> bool) -> Mark {
    let mine = || marks.iter().filter(|mark| mark.call.as_deref() == Some(call) || notice == Some(mark.id.as_str()));
    if mine().any(|mark| mark.confirmed) { Mark::Confirmed }
    else if mine().any(|mark| running(&mark.attempt) || now - mark.at < PENDING_ANSWER) { Mark::Pending }
    else { Mark::None }
}

/// Tentativas de resposta cuja rota ainda não voltou, neste processo.
static ANSWERING: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn answering(attempt: &str) -> bool { ANSWERING.lock().is_ok_and(|running| running.contains(attempt)) }

/// Como a pergunta avisada acabou na filha, pelo resultado da chamada dela no transcript.
#[derive(Clone, Debug, PartialEq)]
enum Closure {
    Answer(String),
    /// Respondida, mas a pergunta tinha item secreto: o texto não sai da filha.
    Secret,
    /// Recusada, Esc ou interrompida: ninguém respondeu.
    Declined,
}

/// O resultado da chamada `call`; `None` = ainda sem resultado (aberta, ou a filha reabrindo).
fn closure_of(events: &[ChatEvent], call: &str) -> Option<Closure> {
    let result = events.iter().rev().find(|e| e.kind == ChatKind::ToolResult && e.tool_use_id.as_deref() == Some(call))?;
    let text = result.result.as_deref().map(str::trim).unwrap_or_default();
    // Só o envelope que a CLI grava na recusa; a mesma frase dentro de uma resposta é resposta.
    let refused = text.starts_with("[Request interrupted by user") || text.starts_with("The user doesn't want to proceed with this tool use");
    if result.is_error == Some(true) || refused || text.is_empty() { return Some(Closure::Declined); }
    let asked = events.iter().rev().find(|e| e.kind == ChatKind::ToolUse && e.tool_use_id.as_deref() == Some(call));
    // A chamada fora da janela lida não prova que nada era secreto.
    let secret = asked.and_then(|e| e.tool_input.as_ref()).is_none_or(|input| input.get("questions").and_then(|q| q.as_array())
        .is_some_and(|items| items.iter().any(|item| item["isSecret"] == true)));
    Some(if secret { Closure::Secret } else { Closure::Answer(cut(text, ANSWER_CHARS)) })
}

async fn read_closure(row: &SessionRow, call: &str) -> io::Result<Option<Closure>> {
    let (Some(provider), Some(jsonl)) = (Provider::parse(&row.provider), row.jsonl.clone().filter(|j| !j.is_empty())) else { return Ok(None) };
    let call = call.to_owned();
    blocking(move || {
        let events = merged_history_capped(&HistoryRequest {
            provider, jsonl: PathBuf::from(jsonl), queue: None, limit: Some(ANSWER_WINDOW), tail_window: TAIL_WINDOW,
        }, MAX_READ)?;
        Ok(closure_of(&events, &call))
    }).await
}

/// A pergunta aberta do pai que repassa a da filha, pela marca no `metadata.source`: (`interaction_id`, formulário).
fn relay_question(parent: &SessionRow, source: &str) -> Option<(String, serde_json::Value)> {
    let form = parent.ask_form.as_ref().filter(|form| form["source"].as_str() == Some(source))?;
    Some((open_interaction(parent)?, form.clone()))
}

/// Resposta livre que o `/answer` do pai aceita: sem terminal e pelo plugin qualquer pergunta; pelas teclas, a
/// múltipla escolha não tem prova de que "Type something" leva o texto, e vai o recado.
fn relay_typable(form: &serde_json::Value, headless: bool, plugin: bool) -> bool {
    headless || plugin || !form["questions"].as_array().into_iter().flatten().any(|q| q["multiSelect"] == true)
}

/// O mesmo texto livre em cada pergunta do formulário; o campo de texto vem depois das opções.
fn free_text_body(form: &serde_json::Value, interaction_id: &str, text: &str) -> serde_json::Value {
    let answers: Vec<serde_json::Value> = form["questions"].as_array().into_iter().flatten()
        .map(|q| serde_json::json!({"kind": "text", "value": text, "type_index": q["options"].as_array().map_or(0, Vec::len)}))
        .collect();
    serde_json::json!({"answers": answers, "interaction_id": interaction_id})
}

/// Caractere de controle que o `/answer` recusa vira espaço; parágrafo e tabulação ficam.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && !matches!(c, '\n' | '\t') { ' ' } else { c }).collect()
}

/// Vai em texto livre porque o `/answer` do pai o aceita sem escolher uma das opções que ele montou ao repassar.
fn relay_answer_text(child: &str, closure: Option<&Closure>) -> String {
    plain(&match closure {
        Some(Closure::Answer(answer)) => format!("Respondida pelo dono na filha {child}: {}. Não repita nem mande à filha.", answer.trim_end_matches('.')),
        Some(Closure::Secret) => format!("Respondida pelo dono na filha {child} (resposta omitida: pergunta secreta). Não repita nem mande à filha."),
        Some(Closure::Declined) => format!("Encerrada na filha {child} sem resposta. Não repita nem mande à filha."),
        // Sem o resultado lido, não dá para dizer que ninguém respondeu: o dono pode ter respondido por outro cliente.
        None => format!("Fechada na filha {child}; se houve resposta, ela vem no recado final da filha. Não repita nem mande à filha."),
    })
}

/// Recado ao pai sem pergunta de repasse aberta (pai Codex, pai livre, ou sem a marca).
fn answered_message(child: &str, id: &str, closure: Option<&Closure>) -> String {
    answered_message_for(child, id, closure, false)
}

fn answered_message_for(child: &str, id: &str, closure: Option<&Closure>, beta: bool) -> String {
    let what = match closure {
        Some(Closure::Answer(answer)) => format!("foi respondida pelo dono na filha: {}", answer.trim_end_matches('.')),
        Some(Closure::Secret) => "foi respondida pelo dono na filha (resposta omitida: pergunta secreta)".to_owned(),
        Some(Closure::Declined) => "foi encerrada na filha sem resposta".to_owned(),
        None => "foi fechada na filha; se houve resposta, ela vem no recado final da filha".to_owned(),
    };
    let body = format!("a pergunta (interaction_id {id}) {what}. Não responda nem repita.");
    if beta {
        hangar_delegation::coord_marker::with_child_channel(&format!("[de: {child}]"), &body)
    } else {
        format!("[de: {child}] {body}")
    }
}

#[derive(Debug, PartialEq)]
enum Told { Done, Retry }

/// A pergunta aberta do pai é do plugin: a resposta livre vai inteira, sem teclas.
async fn plugin_question(st: &AppState, name: &str, id: &str) -> bool {
    let Some(runtime) = st.state.runtime.get() else { return false };
    let Ok(binding) = runtime.interaction_binding_readonly(name).await else { return false };
    st.interactions.expected(&binding, Some(id)).is_ok_and(|expected| expected.target.request_key.starts_with("plugin:"))
}

/// Fecha a pergunta de repasse do pai pelo `/answer`, ou manda o recado pela fila quando não há uma que aceite o texto.
async fn tell_parent(st: &Arc<AppState>, parent: &str, child: &str, call: &str, notice_id: &str, closure: Option<&Closure>,
    current: &Rows<'_>) -> Told {
    let source = format!("{RELAY_SOURCE}{call}");
    let relay = current().and_then(|rows| rows.iter().find(|r| r.name == parent)
        .and_then(|r| relay_question(r, &source).map(|(id, form)| (id, form, r.headless))));
    if let Some((interaction_id, form, headless)) = relay
        && relay_typable(&form, headless, headless || plugin_question(st, parent, &interaction_id).await) {
        // O pai pode ser filha ligada também: a resposta que o servidor dá na pergunta dele não é do dono.
        if let Some(attempt) = parent_answering(st, parent, &interaction_id).await {
            let body = free_text_body(&form, &interaction_id, &relay_answer_text(child, closure));
            let message = MessageContext::automation(st, true);
            let (status, value) = message.scope(crate::session_write::answer::answer_as_owner(st, parent, &body)).await;
            let sent = answer_maybe_sent(status.as_u16(), &value);
            parent_answer_settled(st, parent, &attempt, sent).await;
            if sent {
                st.diag.record_line(answered_line(child));
                return Told::Done;
            }
            let code = value["detail"]["code"].as_str().unwrap_or("erro_resposta_desconhecida").to_owned();
            report(st, child, &code, "resposta dada na filha não fechou a pergunta do pai", &status.as_u16().to_string());
            // Pergunta do pai trocada ou fechada nesse meio: segue o recado. Pai ocupado tenta de novo.
            if !matches!(code.as_str(), "erro_interacao_desatualizada" | "erro_interacao_sem_identidade") && transient(status) { return Told::Retry; }
        }
    }
    let message = MessageContext::automation(st, true);
    let beta = crate::coordination_beta::enabled(st);
    let (status, value) = message.scope(crate::session_write::input::deliver_reply(st, parent, &answered_message_for(child, notice_id, closure, beta))).await;
    if status.is_success() {
        st.diag.record_line(answered_line(child));
        return Told::Done;
    }
    let code = value["detail"]["code"].as_str().unwrap_or("erro_envio_falhou_desconhecida");
    report(st, child, code, "resposta dada na filha não chegou ao pai", &status.as_u16().to_string());
    if transient(status) { Told::Retry } else { Told::Done }
}

fn answered_line(child: &str) -> serde_json::Value {
    serde_json::json!({"evento": "rust.link_question_answered_in_child", "nivel": "ok", "sessao": child, "codigo": "link_question_answered_in_child"})
}

/// O que a decisão precisa saber da filha, já lido.
pub(crate) struct Check<'a> {
    pub last_reply_at: Option<f64>,
    pub link: Option<LinkReturn>,
    /// Relógio de parede, em segundos (o mesmo de `last_reply_at`).
    pub now: f64,
    pub parent: &'a str,
    /// Id desta máquina; vazio quando não configurado.
    pub server: &'a str,
    /// O continuar sozinho vai seguir o turno parado no erro (`continues_alone`).
    pub continues: bool,
    /// Beta "Nova coordenação" ligado nesta máquina.
    pub coordination_beta: bool,
}

/// Critério 3 pela linha (parada há `SETTLE` e provedor devolvível já filtrados no `round`): resposta
/// nova desde o último retorno, com menos de `MAX_AGE`. Sem retorno ainda, a de antes da ligação também
/// passa, e o `decide` só a aceita se for a do `initial_prompt`: a filha de outra máquina é ligada
/// depois de abrir e pode responder antes. A entrada recuperada não sabe quando a ligação foi feita: só
/// resposta posterior a ela.
fn settled(c: &Check) -> bool {
    let (Some(at), Some(link)) = (c.last_reply_at, &c.link) else { return false };
    let early = link.returned_at.is_none() && !link.recovered && !link.adopted;
    (early || at > link.returned_at.unwrap_or(f64::MIN).max(link.linked_at)) && c.now - at < MAX_AGE
}

/// A resposta lida é de antes da ligação.
fn before_link(c: &Check) -> bool {
    matches!((c.last_reply_at, &c.link), (Some(at), Some(link)) if at <= link.linked_at)
}

/// O turno é o primeiro da conversa (o do `initial_prompt`), lido desde o começo.
fn first_turn(turn: &Turn) -> bool {
    turn.whole && turn.events.iter().filter(|e| user_request(e)).count() == 1
}

/// Eventos do fim da conversa que chegam até a última mensagem do usuário; `whole` = desde o começo.
struct Turn { events: Vec<ChatEvent>, whole: bool }

/// Mensagem do usuário escrita por alguém. O "continue" que o Hangar manda sozinho depois de uma queda não
/// é pedido de ninguém, nem o aviso de um plugin (fim de build, revisão), nem a resposta do modo noite: o turno é o da
/// mensagem antes dele. O `child_status` lê o turno por ela também.
pub(crate) fn user_request(e: &ChatEvent) -> bool {
    if e.kind != ChatKind::UserMsg {
        return false;
    }
    let stripped = hangar_conversation_transfer::strip_inline_dossier(e.text.as_deref().unwrap_or_default());
    !hangar_auto_continue::text::is_auto_continue(&stripped) && !hangar_night::is_answer(&stripped) && !plugin_notice(e)
        && !notice_hold::is_flush(&stripped)
}

fn plugin_notice(e: &ChatEvent) -> bool {
    e.kind == ChatKind::UserMsg && e.text.as_deref().is_some_and(hangar_delegation::coord_marker::is_plugin_notice)
}

/// Aviso de tarefa em segundo plano ou de plugin: não é pedido de ninguém.
fn notice(e: &ChatEvent) -> bool { plugin_notice(e) || e.kind == ChatKind::ToolResult && e.result.as_deref() == Some("task-notification") }

/// O aviso na hora em que entrou na fila, que pode cair no meio de um turno; a entrega vem noutro evento.
fn queued_notice(e: &ChatEvent) -> bool { notice(e) && e.id.starts_with("queued-") }

/// A conversa até a fala em que a sessão parou, quando `events[at]` é o aviso que a acordou. O que chega no meio de um turno
/// vem depois de ferramenta, não de fala.
pub(super) fn rested_before(events: &[ChatEvent], at: usize) -> Option<&[ChatEvent]> {
    if !notice(&events[at]) || queued_notice(&events[at]) { return None; }
    let end = events[..at].iter().rposition(|e| !queued_notice(e))? + 1;
    let last = events[..end].iter().rfind(|e| !matches!(e.kind, ChatKind::Notice | ChatKind::Other(_)) && !blank_answer(e))?;
    (last.kind == ChatKind::AssistantMsg).then(|| &events[..end])
}

/// O último turno foi aberto por aviso de plugin: vários seguidos não são laço com o pai.
fn opened_by_plugin(turn: &Turn) -> bool { turn.events.iter().rfind(|e| e.kind == ChatKind::UserMsg).is_some_and(plugin_notice) }

/// Pedido que inicia o turno da filha (com Beta ligado em coordenadora aninhada, ignora retornos `[filha]`
/// de netas para que a janela de leitura alcance o pedido original do avô).
fn origin_user_request(e: &ChatEvent, beta: bool) -> bool {
    if !user_request(e) {
        return false;
    }
    if beta
        && let Some(text) = e.text.as_deref()
        && hangar_delegation::coord_marker::is_child_peer_message(text)
    {
        return false;
    }
    true
}

/// Lê para trás crescendo a janela até achar a última mensagem do usuário. `Err` = não achada no teto de
/// `max_read` bytes, com a cauda lida.
fn read_turn_with(mut read: impl FnMut(usize) -> io::Result<Vec<ChatEvent>>, file_len: u64, max_read: u64, beta: bool) -> io::Result<Result<Turn, Vec<ChatEvent>>> {
    let mut events = Vec::new();
    for limit in WINDOWS {
        events = read(limit)?;
        let has_user = events.iter().any(|e| origin_user_request(e, beta));
        // Menos eventos que o pedido: a leitura parou no começo do arquivo ou no teto de bytes.
        let exhausted = events.len() < limit;
        if has_user || exhausted {
            let whole = exhausted && file_len <= max_read;
            return Ok(if has_user || whole { Ok(Turn { events, whole }) } else { Err(events) });
        }
    }
    Ok(Err(events))
}

#[cfg(test)]
fn read_turn(read: impl FnMut(usize) -> io::Result<Vec<ChatEvent>>, file_len: u64, max_read: u64) -> io::Result<Result<Turn, Vec<ChatEvent>>> {
    read_turn_with(read, file_len, max_read, false)
}

/// O que a leitura do fim da conversa da filha achou.
enum TurnRead {
    Found(Turn),
    /// Nem a varredura achou o pedido do turno: só a cauda, para o aviso ao pai.
    Unchecked(Vec<ChatEvent>),
    /// Pedido fora do teto sem varredura possível (provedor, transcript sumido, cauda vazia): fica no diário, com o motivo.
    Unknown(&'static str),
}

/// O que a varredura achou antes da cauda; guardado para a mesma resposta, a tentativa seguinte não varre de novo.
type Scanned = Option<ChatEvent>;

/// A varredura vai até esta vezes o teto antes da cauda; depois, o turno é dado como não conferido.
const SCAN_REACH: u64 = 8;

/// Critério 4: a última mensagem do usuário veio do pai, ou é a primeira da conversa (o
/// `initial_prompt`; `first_counts` falso na filha ligada já aberta). Turno dado à mão na filha não volta.
/// Com Beta ligado numa coordenadora aninhada (avô → pai → neta), retornos `[de: ...] [filha]` das netas
/// são pulados ao procurar o pedido que originou o trabalho para o avô.
fn asked_by_parent(turn: &Turn, parent: &str, server: &str, first_counts: bool, beta: bool) -> bool {
    let mut users = turn.events.iter().enumerate().filter(|(_, e)| {
        if !user_request(e) {
            return false;
        }
        if beta
            && let Some(text) = e.text.as_deref()
            && hangar_delegation::coord_marker::is_child_peer_message(text)
        {
            return false;
        }
        true
    });
    let Some((last_idx, last)) = users.next_back() else { return false };
    let text = last.text.as_deref().unwrap_or_default().trim_start();
    let from_parent = text.starts_with(&format!("[de: {parent}]"))
        || (!server.is_empty() && text.starts_with(&format!("[de: {server}::{parent}]")))
        // A primeira mensagem da filha, mesmo quando a conversa é longa demais para ser lida inteira.
        || hangar_delegation::guidance::opens_child_of(text, parent);
    let authorized = from_parent || (first_counts && turn.whole && users.next().is_none());
    if !authorized {
        return false;
    }
    // Na coordenação aninhada, um recado ou retorno de neta que chega depois que o pedido do pai
    // já teve resposta final real (não narração pré-ferramenta, não `api_error`, não `[coord-*]`)
    // não reabre aquele pedido nem pode devolver resposta nova ao pai.
    if beta {
        for (offset, ev) in turn.events[last_idx + 1..].iter().enumerate() {
            if ev.kind == ChatKind::UserMsg
                && ev.text.as_deref().is_some_and(hangar_delegation::coord_marker::is_child_peer_message)
            {
                let child_idx = last_idx + 1 + offset;
                if let Some((prev_answer, _)) = final_answer(&turn.events[last_idx..child_idx])
                    && !api_error(prev_answer)
                    && !hangar_delegation::coord_marker::is_coord_only_reply(
                        prev_answer.text.as_deref().unwrap_or_default(),
                    )
                {
                    return false;
                }
            }
        }
    }
    true
}

/// A conversa até a resposta que vale para quem pediu. Saem do fim os turnos que os avisos guardados abriram e em que a filha só
/// respondeu a eles, porque a resposta do pedido é a de antes. Eles ficam se ela usou ferramenta (retomou o trabalho), se a fala
/// pergunta ou conta falha, ou se a de antes só dizia que ela ainda trabalhava: aí a de agora é o resultado. O erro de API também
/// fica, menos quando a resposta de antes ainda não voltou: ela se perderia atrás dele.
pub(crate) fn answered<'a>(link: Option<&LinkReturn>, all: &'a [ChatEvent]) -> &'a [ChatEvent] {
    let last = final_answer(all);
    let is_returned = |answer: &ChatEvent, asked: Option<&ChatEvent>| link.is_some_and(|link| link.returned_key.as_deref() == Some(answer_key(answer, asked).as_str()));
    // A última fala já voltou (o erro de API, por exemplo): a de antes dela não volta de novo.
    if last.is_some_and(|(answer, asked)| is_returned(answer, asked)) { return all; }
    let mut events = all;
    while let Some(at) = events.iter().rposition(|e| e.kind == ChatKind::UserMsg)
        && events[at].text.as_deref().is_some_and(|text| notice_hold::opens_turn(&hangar_conversation_transfer::strip_inline_dossier(text)))
        && !events[at..].iter().any(|e| matches!(e.kind, ChatKind::ToolUse | ChatKind::ToolResult)
            || e.text.as_deref().is_some_and(|text| e.kind == ChatKind::AssistantMsg && (notice_hold::needs_answer(text) || notice_hold::tells_failure(text))))
        && let Some((before, asked)) = final_answer(&events[..at])
    {
        let text = before.text.as_deref().unwrap_or_default();
        if api_error(before) || hangar_delegation::coord_marker::is_coord_only_reply(text) { break; }
        let returned = link.filter(|_| is_returned(before, asked));
        if returned.map_or_else(|| says_it_continues(text), |link| link.returned_partial || link.returned_notice && says_it_continues(text)) { break; }
        if returned.is_some() { return if last.is_some_and(|(answer, _)| api_error(answer)) { all } else { &events[..at] }; }
        events = &events[..at];
    }
    events
}

fn coord_only(e: &ChatEvent) -> bool { hangar_delegation::coord_marker::is_coord_only_reply(e.text.as_deref().unwrap_or_default()) }

/// A conversa até a resposta que um turno interno encobriu. O aviso que chega antes do `SETTLE` abre outro turno, e quando ele
/// acaba em `[coord-*]` só a fala dele é vista: a resposta final de antes nunca chegaria ao pai. `None`: a última fala não é
/// interna, ou não há resposta encoberta neste pedido. A que já voltou é devolvida, e quem chama a reconhece pela chave.
pub(crate) fn covered<'a>(link: Option<&LinkReturn>, events: &'a [ChatEvent]) -> Option<&'a [ChatEvent]> {
    final_answer(events).filter(|(answer, _)| coord_only(answer))?;
    // Depois de uma fala que conta falha ou pergunta, a de antes, sozinha, diria ao pai o contrário do que a filha já viu.
    // A pergunta seguida de ferramenta é da filha para ela mesma.
    let upsets = |i: usize| events[i].kind == ChatKind::AssistantMsg && !api_error(&events[i])
        && events[i].text.as_deref().is_some_and(|text| notice_hold::tells_failure(text)
            || notice_hold::needs_answer(text) && events[i + 1..].iter().find(|e| !queued_notice(e)).is_none_or(|next| next.kind != ChatKind::ToolUse));
    let start = events.iter().rposition(user_request).map_or(0, |i| i + 1);
    for at in (start..events.len()).rev() {
        let Some(before) = rested_before(events, at).map(|before| answered(link, before)) else { continue };
        let Some((answer, asked)) = final_answer(before) else { continue };
        if coord_only(answer) || api_error(answer) { continue; }
        if link.is_some_and(|link| link.returned_key.as_deref() == Some(answer_key(answer, asked).as_str())) { return Some(before); }
        // Entregue a resposta de depois, as de antes dela já não interessam.
        let newer = link.and_then(|link| link.returned_at).zip(answer.ts).is_some_and(|(returned, at)| at <= returned);
        if newer || (before.len()..events.len()).any(upsets) { return None; }
        if !is_progress(answer.text.as_deref().unwrap_or_default()) { return Some(before); }
    }
    None
}

/// Por que a resposta não volta.
#[derive(Debug, PartialEq)]
enum Refusal {
    NotAsked,
    /// Pedido pelo pai, mas sem resposta final em texto; leva a identidade do turno para o aviso.
    NoAnswer(String),
    AlreadyReturned,
    TooOld,
    /// O começo do turno não foi achado: não dá para dizer se o pai pediu. Leva a identidade do aviso.
    Unchecked(String),
    /// O turno parou numa queda passageira que o continuar sozinho vai seguir: a resposta real volta depois.
    ApiError,
    /// Turno interno (`[coord-*]`) não é resposta final ao pai, e não encobre nenhuma que falte voltar.
    InternalTurn,
}

/// Critérios 4 em diante, sobre o turno lido: devolve o texto e a identidade da resposta.
fn decide<'a>(c: &Check, turn: &'a Turn) -> Result<(&'a str, String), Refusal> {
    let strict = c.link.as_ref().is_some_and(|l| l.adopted);
    if !asked_by_parent(turn, c.parent, c.server, !strict, c.coordination_beta)
        || (before_link(c) && (strict || !first_turn(turn)))
    {
        return Err(Refusal::NotAsked);
    }
    let returned = |key: &str| c.link.as_ref().and_then(|l| l.returned_key.as_deref()) == Some(key);
    let mut events = answered(c.link.as_ref(), &turn.events);
    if c.coordination_beta && final_answer(events).is_some_and(|(answer, _)| coord_only(answer)) {
        events = covered(c.link.as_ref(), events).ok_or(Refusal::InternalTurn)?;
    }
    let Some((answer, asked)) = final_answer(events) else {
        let key = unanswered_key(events);
        return Err(if returned(&key) { Refusal::AlreadyReturned } else { Refusal::NoAnswer(key) });
    };
    if c.continues && api_error(answer) { return Err(Refusal::ApiError); }
    let key = answer_key(answer, asked);
    if returned(&key) { return Err(Refusal::AlreadyReturned); }
    // `last_reply_at` cai no mtime do transcript sem hora no evento; a do evento é a da resposta.
    let at = answer.ts.filter(|&t| t != 0.0).or(c.last_reply_at).unwrap_or(0.0);
    if c.now - at >= MAX_AGE { return Err(Refusal::TooOld); }
    // `before_link` olhou a hora da última fala, que aqui é a dos avisos.
    if events.len() < turn.events.len() && c.link.as_ref().is_some_and(|link| at <= link.linked_at && (strict || link.recovered || !first_turn(turn))) {
        return Err(Refusal::NotAsked);
    }
    Ok((answer.text.as_deref().unwrap_or_default(), key))
}

/// Turno cujo pedido não foi achado: o pai recebe um aviso, uma vez por resposta. Sem ler desde o começo, o
/// turno de antes da ligação nunca é o prompt inicial, como no `decide`.
fn unchecked(c: &Check, tail: &[ChatEvent]) -> Refusal {
    if before_link(c) { return Refusal::NotAsked; }
    let answer = final_answer(tail).map(|(answer, _)| answer);
    if c.continues && answer.is_some_and(api_error) { return Refusal::ApiError; }
    let at = answer.and_then(|a| a.ts).filter(|&t| t != 0.0).or(c.last_reply_at).unwrap_or(0.0);
    if c.now - at >= MAX_AGE { return Refusal::TooOld; }
    let key = unchecked_key(tail);
    if c.link.as_ref().and_then(|l| l.returned_key.as_deref()) == Some(key.as_str()) { return Refusal::AlreadyReturned; }
    Refusal::Unchecked(key)
}

/// A chave do aviso de turno não conferido: a do último evento da cauda, única por turno mesmo sem resposta final
/// (a do turno sem resposta, sem o pedido lido, seria a mesma para todos). O `child_status` a recalcula pela cauda.
pub(crate) fn unchecked_key(tail: &[ChatEvent]) -> String {
    let mark = tail.iter().rev().find(|e| !e.id.is_empty()).map(|e| e.id.clone())
        .or_else(|| tail.iter().rev().find_map(|e| e.ts.filter(|&t| t != 0.0)).map(|t| format!("ts:{t}")))
        .unwrap_or_else(|| reply_key(tail));
    format!("{UNCHECKED_KEY}{mark}")
}

/// A linha `isApiErrorMessage` do Claude chega como resposta do modelo, marcada pelo parser com
/// `notice_meta.level = "error"`; o texto `API Error:` cobre quem não leva a marca.
fn api_error(e: &ChatEvent) -> bool {
    e.kind == ChatKind::AssistantMsg
        && (e.notice_meta.as_ref().is_some_and(|meta| meta.get("level").and_then(|level| level.as_str()) == Some("error"))
            || e.text.as_deref().is_some_and(|text| text.trim_start().starts_with("API Error")))
}

/// Só a queda passageira com o interruptor ligado e o registro esperando a rede (ou já tendo mandado o
/// "continue" dela) segue sozinha. Limite, login recusado, prompt longo, teto ou Cancelar nunca continuam: o
/// erro volta ao pai, senão ele espera para sempre.
pub(crate) async fn continues_alone(st: &AppState, row: &SessionRow) -> bool {
    if row.auto_continue_off || !matches!(Provider::parse(&row.provider), Some(Provider::Claude | Provider::ClaudeHeadless)) { return false; }
    let (Some(auto), Some(jsonl)) = (st.auto_continue.get(), row.jsonl.clone().filter(|j| !j.is_empty())) else { return false };
    let Ok(Some(key)) = blocking(move || Ok(transient_stop(Path::new(&jsonl)))).await else { return false };
    auto.ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).continuing(&row.name, &key, wall_now())
}

/// A chave (a do `StopHit`) da última linha da conversa, quando ela é uma queda passageira.
fn transient_stop(jsonl: &Path) -> Option<String> {
    use hangar_limit_switch::{file_tail, last_main_line};
    let line = last_main_line(&file_tail(jsonl)?)?;
    if !hangar_auto_continue::classify_claude_line(&line).is_transient() { return None; }
    line["uuid"].as_str().map(str::to_owned)
}

fn blank_answer(e: &ChatEvent) -> bool { e.kind == ChatKind::AssistantMsg && e.text.as_deref().is_none_or(|t| t.trim().is_empty()) }

/// A resposta final só existe se o turno terminou nela: interrompido ou parado em ferramenta traz
/// texto pela metade. Volta junto a mensagem do usuário que ela responde (o continue sozinho não é ela).
pub(crate) fn final_answer(events: &[ChatEvent]) -> Option<(&ChatEvent, Option<&ChatEvent>)> {
    let asked = events.iter().rposition(user_request);
    let turn = &events[asked.map_or(0, |i| i + 1)..];
    // A interrupção antes de um continue sozinho ficou para trás: o turno seguiu depois dele.
    let resumed = turn.iter().rposition(|e| e.kind == ChatKind::UserMsg).map_or(0, |i| i + 1);
    if turn[resumed..].iter().any(|e| e.kind == ChatKind::Notice && matches!(e.text.as_deref(), Some("interrupted" | "turn_aborted"))) {
        return None;
    }
    let last = turn.iter().rev().find(|e| !matches!(e.kind, ChatKind::Notice | ChatKind::Other(_)) && !blank_answer(e))?;
    (last.kind == ChatKind::AssistantMsg).then(|| (last, asked.map(|i| &events[i])))
}

/// O id do evento é estável nos dois parsers; sem ele, o texto com a pergunta que ele responde.
fn answer_key(answer: &ChatEvent, asked: Option<&ChatEvent>) -> String {
    if !answer.id.is_empty() { return answer.id.clone(); }
    let asked = asked.and_then(|e| e.text.as_deref()).unwrap_or_default();
    sha1_smol::Sha1::from(format!("{asked}\n{}", answer.text.as_deref().unwrap_or_default())).digest().to_string()
}

/// A identidade que o retorno grava em `returned_key` para o fim desta conversa: a da resposta final, ou a do turno
/// sem resposta. O `child_status` compara com ela para dizer se a resposta já voltou.
pub(crate) fn reply_key(events: &[ChatEvent]) -> String {
    match final_answer(events) {
        Some((answer, asked)) => answer_key(answer, asked),
        None => unanswered_key(events),
    }
}

/// Turno sem resposta: a pergunta que ele responde, com prefixo próprio para não colidir com uma resposta.
fn unanswered_key(events: &[ChatEvent]) -> String {
    let asked = events.iter().rfind(|e| user_request(e));
    match asked {
        Some(e) if !e.id.is_empty() => format!("sem-resposta:{}", e.id),
        _ => format!("sem-resposta:{}", sha1_smol::Sha1::from(asked.and_then(|e| e.text.as_deref()).unwrap_or_default()).digest()),
    }
}

/// O pai pediu e espera: resposta descartada vira um aviso curto, não silêncio.
fn not_returned(child: &str, why: &str) -> String {
    not_returned_for(child, why, false)
}

fn not_returned_for(child: &str, why: &str, beta: bool) -> String {
    let body = format!("(a resposta não voltou sozinha: {why}; abra a conversa de {child})");
    if beta {
        hangar_delegation::coord_marker::with_child_channel(&format!("[de: {child}]"), &body)
    } else {
        format!("[de: {child}] {body}")
    }
}

const CUT: &str = "\n(cortado; o resto pela tool child_status, offset ";

/// Falta o fim da resposta, que pode contar uma falha ou perguntar.
pub(super) fn is_cut(text: &str) -> bool { text.contains(CUT) }

/// `key` vai no corte: a página seguinte pedida com ela não junta o pedaço de outra resposta.
fn message(child: &str, answer: &str, key: &str) -> String {
    message_for(child, answer, key, false)
}

fn message_for(child: &str, answer: &str, key: &str, beta: bool) -> String {
    let body = if answer.chars().count() <= MAX_CHARS {
        answer.to_owned()
    } else {
        let cut: String = answer.chars().take(MAX_CHARS).collect();
        format!("{cut}{CUT}{MAX_CHARS}, answer_key {key})")
    };
    if beta {
        hangar_delegation::coord_marker::with_child_channel(&format!("[de: {child}]"), &body)
    } else {
        format!("[de: {child}] {body}")
    }
}

/// Pai ocupado, reabrindo ou runtime doente passam; o resto (sessão sumida, pedido recusado) não.
pub(super) fn transient(status: StatusCode) -> bool {
    status == StatusCode::CONFLICT || status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// A linha segue parada na mesma resposta que o histórico leu.
fn still_same(rows: Option<&[SessionRow]>, child: &str, reply_at: f64) -> bool {
    rows.is_some_and(|rows| rows.iter().any(|r| r.name == child && r.state == "idle" && r.last_reply_at == Some(reply_at)))
}

fn unreadable(st: &AppState, e: &io::Error) { report(st, "", "link_returns_unreadable", "link-returns.json ilegível; retorno parado", &io_kind(e)); }

fn io_kind(e: &io::Error) -> String { format!("{:?}", e.kind()) }

/// A filha ligada abriu com a linha de retorno e sem a ligação: a resposta dela não volta sozinha.
pub(crate) fn line_unlinked(st: &AppState, child: &str, detail: &str) {
    report(st, child, "link_line_unlinked", "filha recebeu a linha de retorno e abriu sem ligação", detail);
}

/// Falha que se repete a cada tique (arquivo ilegível, pai fora) sai uma vez por minuto. `detail` é o tipo
/// do erro (E/S, status HTTP), nunca texto da conversa; vai ao código como `codigo:detalhe`.
fn report(st: &AppState, child: &str, code: &str, reason: &'static str, detail: &str) {
    let code = if detail.is_empty() { code.to_owned() } else { format!("{code}:{detail}") };
    if !crate::warn_limit::allow(Some(child), &code) { return; }
    tracing::warn!(code, session = %child, reason, "groups: retorno da filha ligada falhou");
    st.diag.report(EVENT, child, &code, reason);
}

/// `known`: a varredura já feita para esta mesma resposta. Volta a feita agora, para ser guardada.
fn read_history_with(provider: Provider, jsonl: &Path, max_read: u64, known: Option<&Scanned>, beta: bool) -> io::Result<(TurnRead, Option<Scanned>)> {
    let meta = std::fs::metadata(jsonl);
    let file_len = meta.as_ref().map_or(u64::MAX, |m| m.len());
    let tail = match read_turn_with(|limit| merged_history_capped(&HistoryRequest {
        provider, jsonl: jsonl.to_path_buf(), queue: None, limit: Some(limit), tail_window: TAIL_WINDOW,
    }, max_read), file_len, max_read, beta)? {
        Ok(turn) => return Ok((TurnRead::Found(turn), None)),
        Err(tail) => tail,
    };
    // Só a conversa que existe e passa do teto é varrida: transcript sumido ou ilegível não é turno longo.
    let len = match meta {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((TurnRead::Unknown("transcript_gone"), None)),
        Err(e) => return Err(e),
    };
    if !history::scans(provider) { return Ok((TurnRead::Unknown("no_scan"), None)); }
    let before = history::tail_offset(jsonl, max_read);
    if len <= max_read || before == 0 || tail.is_empty() { return Ok((TurnRead::Unknown("tail_unread"), None)); }
    // Turno maior que o teto (horas de prints): só o pedido é procurado antes da cauda, sem ler o resto.
    let scanned = match known {
        Some(scanned) => scanned.clone(),
        None => history::last_event_before(provider, jsonl, before.saturating_sub(max_read.saturating_mul(SCAN_REACH)), before, |e| origin_user_request(e, beta))?,
    };
    let read = match scanned.clone() {
        Some(asked) => TurnRead::Found(Turn { events: std::iter::once(asked).chain(tail).collect(), whole: false }),
        None => TurnRead::Unchecked(tail),
    };
    Ok((read, Some(scanned)))
}

#[cfg(test)]
fn read_history(provider: Provider, jsonl: &Path, max_read: u64, known: Option<&Scanned>) -> io::Result<(TurnRead, Option<Scanned>)> {
    read_history_with(provider, jsonl, max_read, known, false)
}

/// Pedido achado pela varredura, por filha, para a resposta (`last_reply_at`) e o transcript em que foi achado. O
/// vigia e o `child_status` dividem: nenhum dos dois varre de novo a mesma resposta.
static SCANS: LazyLock<std::sync::Mutex<HashMap<String, (f64, PathBuf, Scanned)>>> = LazyLock::new(Default::default);

const SCANS_MAX: usize = 256;

fn scans() -> std::sync::MutexGuard<'static, HashMap<String, (f64, PathBuf, Scanned)>> {
    SCANS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn known_scan(child: &str, reply_at: Option<f64>, jsonl: &Path) -> Option<Scanned> {
    let reply_at = reply_at?;
    scans().get(child).filter(|(at, path, _)| *at == reply_at && path == jsonl).map(|(_, _, scanned)| scanned.clone())
}

fn keep_scan(child: &str, reply_at: Option<f64>, jsonl: &Path, scanned: Option<Scanned>) {
    match (reply_at, scanned) {
        (Some(at), Some(scanned)) => {
            let mut scans = scans();
            // Uma entrada por filha; filha que some não é podada, então o teto segura o mapa.
            if scans.len() >= SCANS_MAX && !scans.contains_key(child) { scans.clear(); }
            scans.insert(child.to_owned(), (at, jsonl.to_path_buf(), scanned));
        }
        _ => { scans().remove(child); }
    }
}

/// Lê o turno e guarda a varredura feita para a resposta `reply_at`.
fn read_child(child: &str, provider: Provider, jsonl: &Path, reply_at: Option<f64>, max_read: u64, beta: bool) -> io::Result<TurnRead> {
    let known = known_scan(child, reply_at, jsonl);
    let (read, scanned) = read_history_with(provider, jsonl, max_read, known.as_ref(), beta)?;
    keep_scan(child, reply_at, jsonl, scanned);
    Ok(read)
}

/// O fim da conversa da filha pela mesma leitura do retorno, para o `child_status`: os eventos e se o pedido do
/// turno foi achado. `None` = pedido fora do teto sem varredura possível (provedor, transcript, cauda).
pub(crate) fn child_turn(child: &str, provider: Provider, jsonl: &Path, reply_at: Option<f64>) -> io::Result<Option<(Vec<ChatEvent>, bool)>> {
    Ok(match read_child(child, provider, jsonl, reply_at, MAX_READ, false)? {
        TurnRead::Found(turn) => Some((turn.events, true)),
        TurnRead::Unchecked(tail) => Some((tail, false)),
        TurnRead::Unknown(_) => None,
    })
}

fn followed(turn: &Turn, asker: &str, server: &str, first_counts: bool, beta: bool) -> FollowedTurn {
    let Some(last) = turn.events.iter().rfind(|e| user_request(e)) else { return FollowedTurn::Unknown };
    if !asked_by_parent(turn, asker, server, first_counts, beta) {
        let relay = crate::session_write::input::is_relay(last.text.as_deref().unwrap_or_default());
        // Um pedido só, sem o começo da conversa: pode ser o inicial, que não leva prefixo.
        let maybe_first = first_counts && !turn.whole && turn.events.iter().filter(|e| user_request(e)).count() == 1;
        return if relay || maybe_first { FollowedTurn::Unknown } else { FollowedTurn::NotAsked };
    }
    match final_answer(&turn.events) {
        Some((answer, _)) if api_error(answer) => FollowedTurn::Failed,
        Some((answer, _)) if !(beta && hangar_delegation::coord_marker::is_coord_only_reply(answer.text.as_deref().unwrap_or_default())) =>
            FollowedTurn::Answered,
        _ => FollowedTurn::Unfinished,
    }
}

/// `FollowedTurn` pelo transcript desta máquina. Lê o disco.
pub(crate) fn followed_turn(row: &SessionRow, asker: &str, server: &str, first_counts: bool, beta: bool) -> io::Result<FollowedTurn> {
    let (Some(provider), Some(jsonl)) = (Provider::parse(&row.provider), row.jsonl.as_deref().filter(|path| !path.is_empty())) else {
        return Ok(FollowedTurn::Unknown);
    };
    Ok(match read_child(&row.name, provider, Path::new(jsonl), row.last_reply_at, MAX_READ, beta)? {
        TurnRead::Found(turn) => followed(&turn, asker, server, first_counts, beta),
        TurnRead::Unchecked(_) | TurnRead::Unknown(_) => FollowedTurn::Unknown,
    })
}

/// `FollowedTurn` pelo fim da conversa lido noutra máquina; `whole` = os eventos vêm desde o começo.
pub(crate) fn followed_events(events: Vec<ChatEvent>, whole: bool, asker: &str, server: &str, first_counts: bool, beta: bool) -> FollowedTurn {
    followed(&Turn { events, whole }, asker, server, first_counts, beta)
}

/// Lê o turno, decide e entrega; `returned_at` só depois da entrega: perder um retorno é pior que
/// repetir um após queda no meio.
async fn give_back(st: &Arc<AppState>, row: &SessionRow, check: &Check<'_>, reply_at: f64, rate: &mut RateLimit,
    current: &Rows<'_>) -> Outcome {
    let child = row.name.as_str();
    let (Some(provider), Some(jsonl)) = (Provider::parse(&row.provider), row.jsonl.as_deref().filter(|j| !j.is_empty())) else {
        report(st, child, "link_return_no_transcript", "filha parada sem transcript", "");
        count(child, check, "no_transcript", false);
        return Outcome::Done;
    };
    let jsonl = PathBuf::from(jsonl);
    let name = child.to_owned();
    let beta = check.coordination_beta;
    let read = match blocking(move || read_child(&name, provider, &jsonl, Some(reply_at), MAX_READ, beta)).await {
        Ok(read) => read,
        Err(e) => {
            report(st, child, "link_return_history_failed", "histórico da filha ilegível", &io_kind(&e));
            count(child, check, "history_failed", true);
            return Outcome::Retry
        }
    };
    let found = match &read {
        TurnRead::Found(turn) => decide(check, turn),
        TurnRead::Unchecked(tail) => Err(unchecked(check, tail)),
        TurnRead::Unknown(why) => {
            report(st, child, "link_return_turn_unknown", "começo do turno da filha fora do teto de leitura; resposta não volta", why);
            count(child, check, "turn_unknown", false);
            return Outcome::Done;
        }
    };
    match &found {
        Err(Refusal::TooOld) => {
            report(st, child, "link_return_too_old", "resposta da filha com mais de 2 h; não volta", "");
            count(child, check, "too_old", false);
            return Outcome::Done;
        }
        Err(refusal @ (Refusal::NotAsked | Refusal::AlreadyReturned | Refusal::InternalTurn)) => {
            st.diag.record_line(kept_line(child, refusal));
            return Outcome::Done;
        }
        // Sem aviso ao pai: o continue sozinho dá a resposta real, que volta com outra chave. Relê depois: a espera
        // que desiste (Cancelar, teto, envio recusado) devolve o erro ao pai.
        Err(Refusal::ApiError) => {
            report(st, child, "link_return_api_error", "turno da filha parou numa queda que continua sozinha; o erro não volta", "");
            count(child, check, "api_error", true);
            return Outcome::Retry;
        }
        Ok(_) | Err(Refusal::NoAnswer(_) | Refusal::Unchecked(_)) => {}
    }
    if !still_same(current().as_deref().map(Vec::as_slice), child, reply_at) { return Outcome::Moved; }
    // Descartada pelo limite, a entrega que veio depois de uma série de avisos se perderia: espera a vaga e vai a última.
    if found.is_ok() && matches!(&read, TurnRead::Found(turn) if opened_by_plugin(turn)) && !rate.allow(child, Instant::now())
        && retries_in_time(check.now, reply_at) { return Outcome::Retry; }
    let beta = crate::coordination_beta::enabled(st);
    // Inteira: a falha ou a pergunta pode estar depois do corte.
    let answer = found.as_ref().map_or("", |(answer, _)| *answer);
    let Some(reply) = reply_for(&signed(child, check), found, || rate.allow(child, Instant::now()), beta) else { return Outcome::Done };
    let dropped = reply.dropped;
    if let Some((code, reason)) = dropped { report(st, child, code, reason, ""); }
    if dropped == Some(RATE_LIMITED) && !rate.notice_once(child, Instant::now()) { return Outcome::Done; }
    // Com trabalho ainda rodando na filha e ela dizendo que espera, esta não é a resposta final: a próxima é.
    let working = dropped.is_none() && says_it_continues(answer) && super::idle_parent::running(st, row).await == Some(true);
    let notice = working && !notice_hold::needs_answer(answer) && !notice_hold::tells_failure(answer);
    let sent = deliver(st, check.parent, &reply, notice).await;
    let held = sent == Sent::Held;
    match sent {
        Sent::Yes | Sent::Held => count(child, check, delivered_result(dropped), false),
        Sent::Maybe => {
            report(st, child, "link_return_maybe_delivered", "a resposta saiu para o pai e a confirmação não veio; talvez entregue, não repete", "");
            count(child, check, "maybe_delivered", false);
        }
        Sent::No(status, answer) => {
            let code = answer["detail"]["code"].as_str().unwrap_or("erro_envio_falhou_desconhecida");
            report(st, child, code, "entrega da resposta da filha ao pai falhou", &status.as_u16().to_string());
            let again = transient(status) && retries_in_time(check.now, reply_at);
            count(child, check, if again { "unreachable" } else { "refused" }, again);
            // A filha calou o próprio aviso contando com esta entrega.
            if !again && beta { tell_owner(st, child); }
            return if again { Outcome::Retry } else { Outcome::Done };
        }
    }
    // Guardada, não acorda o pai, então não faz laço: contada, ela barraria a resposta final que vem depois.
    if (dropped.is_none() && !held) || dropped == Some(UNCHECKED) { rate.record(child, Instant::now()); }
    let (dir, name, instead, key) = (st.hangar_dir.clone(), child.to_owned(), dropped.is_some(), reply.key);
    let written = blocking(move || link_state::update(&dir, |all| {
        if let Some(entry) = all.get_mut(&name) {
            entry.returned_at = Some(reply_at);
            entry.returned_key = Some(key);
            entry.returned_notice = instead;
            entry.returned_partial = working;
        }
    })).await;
    if let Err(e) = written {
        report(st, child, "link_returns_write_failed", "returned_at da filha não gravado", &io_kind(&e));
    }
    // O aviso de resposta descartada já tem código próprio no diário.
    if dropped.is_none() { st.diag.record_line(delivered_line(child)); }
    Outcome::Done
}

/// Ainda cabe outra tentativa antes de a resposta passar de `MAX_AGE`.
fn retries_in_time(now: f64, reply_at: f64) -> bool { now + BACKOFF.as_secs_f64() - reply_at < MAX_AGE }

/// A coordenadora não vai receber o resultado: o dono fica sabendo pela própria filha.
fn tell_owner(st: &Arc<AppState>, child: &str) {
    match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => sender.parent_missed(child),
        Err(code) => report(st, child, code, "a resposta não chegou à coordenadora, e o aviso ao dono não saiu", ""),
    }
}

/// `link_return` da telemetria: como terminou a devolução e se o pai é de outra máquina. A falha passageira, que se
/// repete a cada tentativa, conta uma vez por minuto, como o diário.
fn count(child: &str, check: &Check<'_>, result: &'static str, again: bool) {
    use hangar_telemetry::events::{Code, Dims, Event, LINK_RETURNS};
    let Some(telemetry) = crate::telemetry_hooks::installed() else { return };
    if again && !crate::warn_limit::allow(Some(child), &format!("telemetry:link_return:{result}")) { return; }
    telemetry.count(Event::LinkReturn, Dims::new().with("result", Code::known(result, LINK_RETURNS)).with("remote", is_remote(check.parent)), 1);
}

/// O que chegou ao pai: a resposta inteira ou o aviso de que ela não veio.
fn delivered_result(dropped: Option<(&'static str, &'static str)>) -> &'static str {
    match dropped {
        None => "delivered",
        Some(RATE_LIMITED) => "notice_rate_limited",
        Some(NO_ANSWER) => "notice_no_answer",
        Some(_) => "notice_unchecked",
    }
}

/// Como o pai chama a filha: com a máquina daqui quando ele é de outra (`[de: srv::filha]`).
fn signed(child: &str, check: &Check) -> String {
    if is_remote(check.parent) && !check.server.is_empty() { format!("{}::{child}", check.server) } else { child.to_owned() }
}

/// Como terminou a entrega ao pai.
#[derive(Debug, PartialEq)]
pub(super) enum Sent {
    Yes,
    /// Ficou guardado como aviso: o pai não acordou.
    Held,
    /// Saiu daqui e a resposta não veio: pode ter chegado, e repetir daria o recado em dobro.
    Maybe,
    No(StatusCode, serde_json::Value),
}

/// A resposta diz que espera algo que termina sozinho. É só o texto: quem chama confere se há trabalho rodando. Na dúvida, `false`,
/// porque uma resposta final presa custa mais do que um turno à toa.
fn says_it_continues(reply: &str) -> bool {
    static WAITS_PARENT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(concat!(
        r"(?i)\b(?:(?:aguard|esper)\w*|waiting for|awaiting)\s+(?:(?:só|apenas|agora|o|a|os|as|por|pelo|pela|the)\s+){0,3}[`*\x22]*(?:seus?\b|suas?\b|your\b",
        r"|publicar|ok\b|aval|aprova\w*|resposta|decis\w*|orienta\w*|instru\w*|libera\w*|coordenador\w*|você|autoriza\w*|confirma\w*|retorno|próxim\w*",
        r"|sinal|escolha|ordem|pedido|approval|decision|answer|go-ahead)",
        r"|\b(?:aguard|esper)\w*[^.,;\n]{0,30}\b(?:da|do|pela) (?:coordenador\w*|mãe)|\bno aguardo\b")).unwrap());
    let text = hangar_delegation::coord_marker::parse_peer_header(reply).map_or(reply, |(_, body)| body);
    !WAITS_PARENT.is_match(text) && text.split(['.', '!', ';', '\n']).any(still_running)
}

/// A resposta é só notícia de andamento: nenhuma frase traz resultado, pergunta ou falha. Na dúvida, `false`, como em `says_it_continues`.
fn is_progress(text: &str) -> bool {
    // "v4.0.24" e "https://x.dev" não acabam uma frase.
    let mut parts = text.split(['!', ';', '\n']).flat_map(|part| part.split(". ")).flat_map(|part| part.split(", "))
        .filter(|part| part.chars().any(char::is_alphanumeric)).peekable();
    parts.peek().is_some() && parts.all(|part| still_running(part) || tells_next(part))
        && !notice_hold::needs_answer(text) && !notice_hold::tells_failure(text)
}

/// Uma frase que conta um trabalho em andamento, ou o que a filha fará quando ele acabar.
fn still_running(sentence: &str) -> bool {
    const WORK: &str = concat!(r"(?:builds?|compila\w*|testes?|su[ií]tes?|rodadas?|pipelines?|CI|revis(?:ão|ões|or\w*)|reviews?|juiz|juízes|(?:sub)?agentes?",
        r"|provas?|cargas?|cópias?|gravação|instalação|migraç\w*|scripts?|comandos?|frentes?|tarefas?|tests?)");
    fn of_work(pattern: &str) -> regex::Regex { regex::Regex::new(&pattern.replace("WORK", WORK)).unwrap() }
    static NOW: LazyLock<regex::Regex> = LazyLock::new(|| of_work(concat!(
        r"(?i)\b(?:compilando|sigo (?:aguardando|esperando)|(?:está|estão|seguem?|continuam?|ainda|já) em andamento",
        r"|ainda não (?:terminou|terminaram|acabou|acabaram|voltou|voltaram)",
        r"|WORK\b(?P<gap>[^,]{0,25})\b(?:rodando|ainda rodam?|trabalham? agora|revisam? agora|em execução|em segundo plano|na fila|(?:still )?running|in progress)",
        r"|(?:rodando|em execução|running)\b[^,]{0,20}\bWORK",
        r"|(?:aguard|esper)(?:o|ando|amos|a|am)\b[^,]{0,30}\b(?:WORK|terminar\w*|acabar\w*|o fim)",
        r"|faltam? (?:\w+ )?(?:o|a|os|as|\d+|duas|dois)\b[^,]{0,25}\bWORK|faltam?\b[^,]{0,40}\bterminar",
        r"|(?:waiting|awaiting)\b[^,]{0,20}\bWORK)\b|(?:^|\])\W*em andamento\b")));
    static LATER: LazyLock<regex::Regex> = LazyLock::new(|| of_work(concat!(
        r"(?i)\b(?:quando|assim que|depois que) (?:(?:(?:elas?|eles?|isso|tudo) )?(?:terminar|acabar)(?:em)?",
        r"|[^,]{0,20}\bWORK\b[^,]{0,25}\b(?:terminar|acabar|voltar|sair|fechar|passar)\w*)\b")));
    static MINE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(concat!(
        r"(?i)\b(?:vou|sigo|publico|confiro|mando|faço|rodo|commito|escrevo|continuo|retomo|volto|abro|subo|reviso|entrego|respondo|corrijo|fecho|gero",
        r"|gravo|provo|meço|mesclo|te aviso|I'll|I will)\b")).unwrap());
    // Entre o trabalho e o verbo: aí o verbo já é de outra coisa ("os testes passaram e o app ficou rodando").
    static OTHER: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(?:e|passou|passaram|verdes?)\b").unwrap());
    static SETTLED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
        r"(?i)\b(?:não (?:falt\w+|est\w+|há|tem|tenho|fic\w+|rod\w+)|nada|nenhum\w*|servidor\w*|server|ambiente|porta|localhost|watch\w*|dev|espero que)\b").unwrap());
    !SETTLED.is_match(sentence)
        && (NOW.captures_iter(sentence).any(|found| found.name("gap").is_none_or(|gap| !OTHER.is_match(gap.as_str())))
            || LATER.is_match(sentence) && MINE.is_match(sentence))
}

/// Uma frase que já abre no que a filha fará. "Publiquei e sigo para a próxima" abre no que ela fez.
fn tells_next(sentence: &str) -> bool {
    static NEXT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(concat!(
        r"(?i)^\W*(?:(?:agora|então|depois|aí|eu|te)\s+)*(?:vou|sigo|publico|confiro|mando|faço|rodo|commito|escrevo|continuo|retomo|volto|abro|subo|reviso",
        r"|entrego|respondo|corrijo|fecho|gero|gravo|provo|meço|mesclo|leio|aviso|I'll|I will|(?:quando|assim que|depois que) \w+)\b")).unwrap());
    NEXT.is_match(sentence)
}

/// O pai de outra máquina recebe pela API de lá, como o recado `servidor::sessao`. Lá fora do ar (a conexão
/// nem abriu) é falha passageira: tenta de novo até a resposta passar de `MAX_AGE`.
async fn deliver(st: &AppState, parent: &str, reply: &Reply, notice: bool) -> Sent {
    use crate::session_write::input;
    // Só o dono pode ligar uma filha, inclusive entre as máquinas dele.
    let message = MessageContext::automation(st, true);
    let Some((server, name)) = parent.split_once("::") else {
        let (status, answer) = if reply.in_conversation() {
            message.scope(input::deliver_conversation(st, parent, &reply.text, notice)).await
        } else {
            message.scope(input::deliver_reply(st, parent, &reply.text)).await
        };
        return if status.is_success() { entered(&answer) } else { Sent::No(status, answer) };
    };
    deliver_remote(st, &message, server, name, &reply.remote_input(), true, notice).await
}

/// `automatic`: retorno automático, e não recado que a filha mandou.
pub(super) async fn deliver_remote(st: &AppState, message: &MessageContext, server: &str, name: &str, body: &serde_json::Value, automatic: bool, notice: bool) -> Sent {
    let path = format!("/api/sessions/{}/input", super::exit::segment(name));
    let peers = st.peers.with_message_source(message.wire_source());
    remote_sent(peers.with_child_return(automatic).with_notice(notice).call_unsent(server, reqwest::Method::POST, &path, Some(body)).await)
}

/// Só o aviso guardado traz `notice`: o recado que espera o dono traz `held` e abre um turno depois.
fn entered(answer: &serde_json::Value) -> Sent { if answer["notice"] == true { Sent::Held } else { Sent::Yes } }

fn remote_sent(result: Result<Option<serde_json::Value>, (crate::groups::peers::PeerError, bool)>) -> Sent {
    use crate::groups::peers::PeerError;
    use serde_json::json;
    match result {
        Ok(answer) => answer.as_ref().map_or(Sent::Yes, entered),
        Err((PeerError::Refused { status, detail }, _)) => Sent::No(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), json!({"detail": detail})),
        Err((PeerError::Unknown, _)) => Sent::No(StatusCode::NOT_FOUND, json!({"detail": {"code": "link_return_parent_machine_unknown"}})),
        Err((PeerError::Transport(_), false)) => Sent::Maybe,
        Err(_) => Sent::No(StatusCode::SERVICE_UNAVAILABLE, json!({"detail": {"code": "link_return_parent_unreachable"}})),
    }
}

/// Sucesso vai como `ok`: o `report` grava `erro`, e passado o teto do dia só `ok` é descartado.
fn delivered_line(child: &str) -> serde_json::Value {
    serde_json::json!({"evento": "rust.link_return_delivered", "nivel": "ok", "sessao": child, "codigo": "link_return_delivered"})
}

/// A resposta que ficou na filha: sem a linha, ninguém descobre por que o pai não soube.
fn kept_line(child: &str, refusal: &Refusal) -> serde_json::Value {
    let code = match refusal {
        Refusal::NotAsked => "link_return_not_asked",
        Refusal::InternalTurn => "link_return_internal_turn",
        _ => "link_return_already_returned",
    };
    serde_json::json!({"evento": "rust.link_return_kept", "nivel": "ok", "sessao": child, "codigo": code})
}

/// O que segue ao pai; `dropped` = a resposta não foi inteira, com o código e o motivo do diário.
#[derive(Debug, PartialEq)]
struct Reply { text: String, key: String, dropped: Option<(&'static str, &'static str)> }

impl Reply {
    // O pai pode estar esperando o resultado no próprio turno. Avisos continuam na fila comum.
    fn in_conversation(&self) -> bool { self.dropped.is_none() }

    fn remote_input(&self) -> serde_json::Value {
        let mut body = serde_json::json!({"text": self.text});
        if self.in_conversation() { body["delivery"] = "conversation".into(); }
        body
    }
}

const RATE_LIMITED: (&str, &str) = ("link_return_rate_limited", "retornos demais da filha em 10 min; parece laço com o pai");
const NO_ANSWER: (&str, &str) = ("link_return_no_answer", "turno da filha sem resposta final em texto (interrompido ou parado em ferramenta)");
const UNCHECKED: (&str, &str) = ("link_return_turn_unchecked", "começo do turno da filha não achado nem pela varredura; o pai recebeu aviso");
/// Prefixo do `returned_key` do aviso de turno não conferido: não colide com a identidade de uma resposta.
const UNCHECKED_KEY: &str = "sem-conferir:";

/// Resposta pedida pelo pai e descartada vira aviso, com a mesma identidade: avisa uma vez e não relê.
/// `allow` só é consultado com resposta inteira ou aviso de turno não conferido (conta no limite quando deixa passar).
fn reply(child: &str, found: Result<(&str, String), Refusal>, allow: impl FnOnce() -> bool) -> Option<Reply> {
    reply_for(child, found, allow, false)
}

fn reply_for(child: &str, found: Result<(&str, String), Refusal>, allow: impl FnOnce() -> bool, beta: bool) -> Option<Reply> {
    let limited = |key| Reply { text: not_returned_for(child, "respostas demais em 10 minutos, parece um laço entre vocês", beta), key, dropped: Some(RATE_LIMITED) };
    match found {
        Ok((answer, key)) => Some(if allow() { Reply { text: message_for(child, answer, &key, beta), key, dropped: None } } else { limited(key) }),
        Err(Refusal::NoAnswer(key)) => Some(Reply {
            text: not_returned_for(child, "o turno terminou sem resposta em texto (interrompido ou parado em ferramenta)", beta), key, dropped: Some(NO_ANSWER),
        }),
        // Conta no limite como uma resposta: sem saber quem pediu, dois turnos longos em laço também giram.
        Err(Refusal::Unchecked(key)) => Some(if allow() {
            let body = format!("a resposta de {child} não pôde ser conferida: turno longo demais; veja a conversa dela");
            let text = if beta {
                hangar_delegation::coord_marker::with_child_channel(&format!("[de: {child}]"), &body)
            } else {
                format!("[de: {child}] {body}")
            };
            Reply { text, key, dropped: Some(UNCHECKED) }
        } else { limited(key) }),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 10_000.0;

    #[test]
    fn telemetry_link_return_says_whether_the_answer_or_a_notice_reached_the_parent() {
        use hangar_telemetry::events::LINK_RETURNS;
        let results = [None, Some(RATE_LIMITED), Some(NO_ANSWER), Some(UNCHECKED)].map(delivered_result);
        assert_eq!(results, ["delivered", "notice_rate_limited", "notice_no_answer", "notice_unchecked"]);
        assert!(results.iter().all(|result| LINK_RETURNS.contains(result)));
    }

    fn check() -> Check<'static> {
        Check {
            last_reply_at: Some(NOW - 60.0),
            link: Some(LinkReturn { linked_at: NOW - 600.0, ..LinkReturn::default() }), now: NOW, parent: "pai", server: "casa", continues: false,
            coordination_beta: false,
        }
    }

    fn ev(kind: ChatKind, text: &str) -> ChatEvent { ChatEvent { kind, text: Some(text.to_owned()), ..Default::default() } }

    fn asked(text: &str) -> Vec<ChatEvent> {
        vec![ev(ChatKind::UserMsg, "tarefa inicial"), ev(ChatKind::AssistantMsg, "ok"), ev(ChatKind::UserMsg, text), ev(ChatKind::AssistantMsg, "feito")]
    }

    fn turn(events: Vec<ChatEvent>, whole: bool) -> Turn { Turn { events, whole } }

    fn row(provider: &str, state: &str, reply: f64) -> SessionRow {
        serde_json::from_value(serde_json::json!({"name": "f", "provider": provider, "state": state, "last_reply_at": reply})).unwrap()
    }

    fn passes(c: &Check, events: Vec<ChatEvent>) -> bool { settled(c) && decide(c, &turn(events, true)).is_ok() }

    #[test]
    fn all_criteria_pass() {
        assert_eq!(decide(&check(), &turn(asked("[de: pai] faz isso"), false)).map(|(a, _)| a), Ok("feito"));
    }

    #[test]
    fn a_parent_on_another_machine_asks_and_reads_the_child_with_this_machine() {
        let remote = Check { parent: "casa::pai", server: "lab", ..check() };
        assert!(passes(&remote, asked("[de: casa::pai] faz isso")));
        assert!(!passes(&remote, asked("[de: pai] faz isso")), "o homônimo daqui não é o pai");
        assert_eq!(signed("f", &remote), "lab::f");
        assert_eq!(signed("f", &check()), "f", "o pai daqui lê o nome cru");
        let Reply { text, .. } = reply(&signed("f", &remote), Ok(("feito", "k".into())), || true).unwrap();
        assert_eq!(text, "[de: lab::f] feito");
    }

    #[test]
    fn a_followed_session_is_only_taken_over_by_a_person() {
        let follow = |text: &str| followed(&turn(asked(text), true), "assistente", "casa", false, false);
        assert_eq!(follow("[de: assistente] faz isso"), FollowedTurn::Answered);
        assert_eq!(follow("agora é comigo"), FollowedTurn::NotAsked);
        let failed = turn(vec![ev(ChatKind::UserMsg, "[de: assistente] faz isso"), ev(ChatKind::AssistantMsg, "API Error: 400 prompt is too long")], true);
        assert_eq!(followed(&failed, "assistente", "casa", false, false), FollowedTurn::Failed);
        assert_eq!(follow("[de: neta] pronto"), FollowedTurn::Unknown, "o retorno da filha dela não é o dono");
        assert_eq!(follow("[de fora: ana::rev] olha isto"), FollowedTurn::Unknown, "nem o par de outra pessoa");
    }

    #[test]
    fn a_cut_first_turn_of_an_opened_session_is_not_taken_over() {
        let first = || vec![ev(ChatKind::UserMsg, "faz isso"), ev(ChatKind::AssistantMsg, "feito")];
        let follow = |whole, opened| followed(&turn(first(), whole), "assistente", "casa", opened, false);
        assert_eq!(follow(true, true), FollowedTurn::Answered);
        assert_eq!(follow(false, true), FollowedTurn::Unknown);
        assert_eq!(follow(false, false), FollowedTurn::NotAsked);
    }

    #[test]
    fn a_turn_only_for_held_notices_neither_reopens_nor_hides_the_parents_request() {
        let flush = || ev(ChatKind::UserMsg, "[painel: avisos guardados] Nada mais chegou em 15 min.");
        let mut answered = asked("[de: pai] faz isso");
        let (first, key) = (answered.last().unwrap().text.clone().unwrap(), reply_key(&answered));
        answered.extend([flush(), ev(ChatKind::AssistantMsg, "Nada a fazer."), flush(), ev(ChatKind::AssistantMsg, "Nada de novo.")]);
        let returned = |partial| Check { link: Some(LinkReturn { returned_key: Some(key.clone()), returned_partial: partial, ..check().link.unwrap() }), ..check() };
        assert_eq!(decide(&returned(false), &turn(answered.clone(), false)), Err(Refusal::AlreadyReturned), "o pedido já tinha resposta");
        assert_eq!(decide(&check(), &turn(answered.clone(), false)).map(|(a, _)| a), Ok(first.as_str()), "a resposta ainda não tinha voltado");
        let mut carried = answered.clone();
        let after = carried.iter().rposition(|e| e.kind == ChatKind::UserMsg).unwrap();
        carried[after].text = Some(format!("<hangar-handoff-context transfer_id=\"t1\">\nResumo.\n</hangar-handoff-context>\n\n{}", carried[after].text.as_deref().unwrap()));
        assert_eq!(decide(&check(), &turn(carried, false)).map(|(a, _)| a), Ok(first.as_str()), "o dossiê da transferência vem antes do prefixo");
        *answered.last_mut().unwrap() = ev(ChatKind::AssistantMsg, "O deploy falhou.");
        assert_eq!(decide(&returned(false), &turn(answered.clone(), false)).map(|(a, _)| a), Ok("O deploy falhou."));
        *answered.last_mut().unwrap() = ChatEvent { notice_meta: serde_json::json!({"level": "error"}).as_object().cloned(), ..ev(ChatKind::AssistantMsg, "You've hit your 5-hour limit") };
        assert_eq!(decide(&returned(false), &turn(answered.clone(), false)).map(|(a, _)| a), Ok("You've hit your 5-hour limit"), "a filha parou no limite");
        assert_eq!(decide(&check(), &turn(answered.clone(), false)).map(|(a, _)| a), Ok(first.as_str()), "a resposta do pedido vem antes do erro");
        let told = Check { link: Some(LinkReturn { returned_key: Some(reply_key(&answered)), ..check().link.unwrap() }), ..check() };
        assert_eq!(decide(&told, &turn(answered, false)), Err(Refusal::AlreadyReturned), "com o erro devolvido, a resposta de antes não volta de novo");
        let mut waiting = asked("[de: pai] faz isso");
        *waiting.last_mut().unwrap() = ev(ChatKind::AssistantMsg, "[coord-interno] espero a neta");
        waiting.extend([flush(), ev(ChatKind::AssistantMsg, "pronto")]);
        assert_eq!(decide(&check(), &turn(waiting, false)).map(|(a, _)| a), Ok("pronto"), "o pedido seguia em aberto");
        let mut building = asked("[de: pai] faz isso");
        *building.last_mut().unwrap() = ev(ChatKind::AssistantMsg, "Compilando; aguardo terminar.");
        building.extend([flush(), ev(ChatKind::AssistantMsg, "Build pronta")]);
        let key = reply_key(&building[..building.len() - 2]);
        let partial = Check { link: Some(LinkReturn { returned_key: Some(key), returned_partial: true, ..check().link.unwrap() }), ..check() };
        // Barrada pelo limite, a de antes nem chegou ao pai.
        let limited = Check { link: Some(LinkReturn { returned_partial: false, returned_notice: true, ..partial.link.clone().unwrap() }), ..check() };
        for check in [&partial, &limited, &check()] {
            assert_eq!(decide(check, &turn(building.clone(), false)).map(|(a, _)| a), Ok("Build pronta"), "o que o pai teve até ali não era o final");
        }
        let done = LinkReturn { returned_key: Some(reply_key(&building)), ..check().link.unwrap() };
        building.extend([flush(), ev(ChatKind::AssistantMsg, "Nada a fazer.")]);
        assert_eq!(final_answer(super::answered(Some(&done), &building)).unwrap().0.text.as_deref(), Some("Build pronta"), "o que veio depois dela só responde aos avisos");
        let at = |e: ChatEvent, ts| ChatEvent { ts: Some(ts), ..e };
        let first = vec![at(ev(ChatKind::UserMsg, "prompt inicial"), NOW - 70.0), at(ev(ChatKind::AssistantMsg, "feito"), NOW - 60.0), at(flush(), NOW - 20.0),
            at(ev(ChatKind::AssistantMsg, "Nada a fazer."), NOW - 10.0)];
        let linked = |recovered| Check { last_reply_at: Some(NOW - 10.0), link: Some(LinkReturn { linked_at: NOW - 30.0, recovered, ..LinkReturn::default() }), ..check() };
        assert_eq!(decide(&linked(false), &turn(first.clone(), true)).map(|(a, _)| a), Ok("feito"));
        assert_eq!(decide(&linked(true), &turn(first, true)), Err(Refusal::NotAsked), "a resposta de antes da recuperação não volta");
        let mut resumed = asked("[de: pai] faz isso");
        resumed.extend([flush(), ev(ChatKind::ToolUse, ""), ev(ChatKind::ToolResult, ""), ev(ChatKind::AssistantMsg, "o marco liberou, terminei")]);
        assert!(decide(&check(), &turn(resumed, false)).is_ok(), "retomou o trabalho");
        let mut middle = asked("[de: pai] faz isso");
        middle.insert(3, ev(ChatKind::UserMsg, "[painel: avisos guardados] Chegaram durante o trabalho."));
        assert!(decide(&check(), &turn(middle, false)).is_ok(), "no meio do turno, ele segue do pai");
    }

    #[test]
    fn only_a_child_still_at_work_says_it_continues() {
        for (reply, continues) in [
            ("[de: f] [filha] Compilando em segundo plano; aguardo terminar.", true),
            ("[de: f] [filha] Falta só o revisor de testes.", true),
            ("[de: f] [filha] Quando a build terminar, confiro a imagem.", true),
            ("[de: f] [filha] Pronto. Segue o resumo: comportamento esperado confirmado, não falta nada.", false),
            ("[de: f] [filha] Commit local pronto. Aguardo o `PUBLICAR`.", false),
            ("[de: f] [filha] Dois caminhos prontos; espero a sua decisão.", false),
            ("[de: em andamento] [filha] Pronto.", false),
            ("[de: f] [filha] Publico a branch quando ela terminar.", true),
            ("[de: f] [filha] **Em andamento:** a compilação da branch.", true),
            ("[de: f] [filha] Commit pronto. Aguardo confirmação para publicar.", false),
            ("[de: f] [filha] Pronto, fico no aguardo.", false),
            ("[de: f] [filha] Done. Waiting for your approval.", false),
            ("[de: f] [filha] Pronto. Quando o usuário sair da tela, o rascunho é salvo.", false),
            ("[de: f] [filha] Pronto. O servidor está rodando na porta 3000.", false),
            ("[de: f] [filha] Os 90 testes passaram e o servidor ficou rodando em segundo plano.", false),
            ("[de: f] [filha] Feito, nada em andamento.", false),
            ("[de: f] [filha] A build #804 da `master` está rodando.", true),
            ("[de: f] [filha] Dois agentes trabalham agora no Faturamento, em arquivos separados.", true),
            ("[de: f] [filha] Waiting for the build.", true),
            ("[de: f] [filha] Build verde, servidor rodando na porta 3000.", false),
            ("[de: f] [filha] O servidor de testes está rodando na porta 3000.", false),
            ("[de: f] [filha] 90 testes passaram e o app ficou rodando.", false),
            ("[de: f] [filha] Commit pronto. Aguardo sua revisão.", false),
            ("[de: f] [filha] Pronto. Aguardo a revisão da coordenadora.", false),
            ("[de: f] [filha] Done. Waiting for your review.", false),
            ("[de: f] [filha] Pronto. Não falta nenhum teste.", false),
            ("[de: f] [filha] Pronto, nenhum teste rodando.", false),
            ("[de: f] [filha] Pronto. Os testes não estão rodando.", false),
            ("[de: f] [filha] Pronto. Não estou compilando.", false),
            ("[de: f] [filha] Os testes estão rodando.", true),
            ("[de: f] [filha] Implementei o aviso exibido quando tudo terminar.", false),
            ("[de: f] [filha] Pronto. Corrigi o texto que aparece quando a tarefa terminar.", false),
            ("[de: f] [filha] Pronto. Os testes rodam agora em 5 s.", false),
        ] { assert_eq!(says_it_continues(reply), continues, "{reply}"); }
    }

    #[test]
    fn child_answer_joins_the_parent_turn_but_a_notice_stays_queued() {
        let answer = reply("lab::f", Ok(("feito", "k".into())), || true).unwrap().remote_input();
        assert_eq!(answer["text"], "[de: lab::f] feito");
        assert_eq!(answer["delivery"], "conversation");
        assert!(answer.get("steer").is_none());

        let notice = reply("lab::f", Err(Refusal::NoAnswer("k".into())), || true).unwrap().remote_input();
        assert!(notice.get("delivery").is_none());
        assert!(notice.get("steer").is_none());
    }

    #[test]
    fn the_initial_prompt_answered_before_the_link_returns() {
        let early = Check { link: Some(LinkReturn { linked_at: NOW - 30.0, ..LinkReturn::default() }), ..check() };
        assert!(settled(&early));
        let first = vec![ev(ChatKind::UserMsg, "prompt inicial"), ev(ChatKind::AssistantMsg, "pronto")];
        assert_eq!(decide(&early, &turn(first.clone(), true)).map(|(a, _)| a), Ok("pronto"));
        assert_eq!(decide(&early, &turn(first, false)), Err(Refusal::NotAsked), "sem ler desde o começo, não é o prompt inicial");
        assert_eq!(decide(&early, &turn(asked("[de: pai] x"), true)), Err(Refusal::NotAsked), "outro turno de antes da ligação não volta");
        // A entrada recuperada (`ensure_linked`) não é a ligação: a resposta de antes dela não volta, nem a do prompt inicial.
        let recovered = Check { link: Some(LinkReturn { linked_at: NOW - 30.0, recovered: true, ..LinkReturn::default() }), ..check() };
        assert!(!settled(&recovered));
        assert!(settled(&Check { last_reply_at: Some(NOW - 10.0), ..recovered }), "a de depois volta");
    }

    #[test]
    fn only_a_request_that_never_left_is_sent_again() {
        use crate::groups::peers::PeerError;
        let no = |sent| match sent { Sent::No(status, _) => status, other => panic!("{other:?}") };
        assert_eq!(remote_sent(Ok(None)), Sent::Yes);
        assert_eq!(remote_sent(Ok(Some(serde_json::json!({"ok": true, "held": true})))), Sent::Yes, "espera o dono, e abre um turno depois");
        assert_eq!(remote_sent(Ok(Some(serde_json::json!({"ok": true, "held": true, "notice": true})))), Sent::Held);
        assert_eq!(remote_sent(Err((PeerError::Transport("prazo de leitura".into()), false))), Sent::Maybe, "saiu: talvez entregue");
        assert!(transient(no(remote_sent(Err((PeerError::Transport("recusada".into()), true))))), "nem conectou: repete");
        let busy = PeerError::Refused { status: 409, detail: serde_json::json!({"code": "ocupado"}) };
        assert!(transient(no(remote_sent(Err((busy, false))))));
        assert!(!transient(no(remote_sent(Err((PeerError::Unknown, true))))));
    }

    #[test]
    fn the_child_line_keeps_the_first_message_returnable() {
        let first = format!("{} faz a busca", hangar_delegation::guidance::child_prefix("pai"));
        let whole = turn(vec![ev(ChatKind::UserMsg, &first), ev(ChatKind::AssistantMsg, "achei")], true);
        assert!(asked_by_parent(&whole, "pai", "casa", true, false), "a primeira da conversa continua sendo do pai");
        let typed = turn(vec![ev(ChatKind::UserMsg, "faz a busca"), ev(ChatKind::AssistantMsg, "achei")], true);
        assert!(!asked_by_parent(&typed, "pai", "casa", false, false), "na ligada já aberta, a primeira é de quem a abriu");
        let adopted = Check { link: Some(LinkReturn { adopted: true, ..check().link.unwrap() }), ..check() };
        assert_eq!(decide(&adopted, &typed), Err(Refusal::NotAsked));
        assert_eq!(decide(&check(), &whole).map(|(a, _)| a), Ok("achei"));
        // Conversa lida só pelo fim: é a linha que diz que o pedido veio do pai.
        let cut = turn(vec![ev(ChatKind::UserMsg, &first), ev(ChatKind::AssistantMsg, "achei")], false);
        assert!(asked_by_parent(&cut, "pai", "casa", true, false), "a linha marca o pedido do pai");
        assert!(!asked_by_parent(&cut, "outro", "casa", true, false), "a linha de outro pai não serve");
        let plain = turn(vec![ev(ChatKind::UserMsg, "faz a busca"), ev(ChatKind::AssistantMsg, "achei")], false);
        assert!(!asked_by_parent(&plain, "pai", "casa", true, false), "sem a linha e sem ler o começo, o turno não é do pai");
    }

    #[test]
    fn needs_a_reply() {
        assert!(!settled(&Check { last_reply_at: None, ..check() }));
        assert!(settled(&check()));
    }

    #[test]
    fn claude_codex_and_antigravity() {
        for p in ["claude", "claude-headless", "codex", "antigravity"] { assert!(returnable(p), "{p}"); }
        for p in ["pi", "omp", "kimi"] { assert!(!returnable(p), "{p}"); }
    }

    #[test]
    fn non_returnable_linked_children_do_not_hold_the_subscription() {
        let linked = |p: &str| vec![("f".to_owned(), p.to_owned())];
        assert!(!any_returnable(&linked("pi"), None));
        assert!(any_returnable(&linked("codex"), None));
        assert!(any_returnable(&linked(""), None), "provedor desconhecido segura, para não perder retorno");
        let row = row("kimi", "idle", 1.0);
        assert!(!any_returnable(&linked(""), Some(std::slice::from_ref(&row))), "a linha vence o arquivo de grupo");
    }

    #[test]
    fn reply_newer_than_link_and_last_return_and_under_two_hours() {
        let at = NOW - 60.0;
        let link = |linked_at, returned_at| Some(LinkReturn { linked_at, returned_at, ..LinkReturn::default() });
        assert!(!settled(&Check { link: None, ..check() }));
        assert!(settled(&Check { link: link(at + 1.0, None), ..check() }), "antes da ligação, o decide confere");
        assert!(!settled(&Check { link: link(at + 1.0, Some(0.0)), ..check() }), "depois de um retorno, só resposta posterior à ligação");
        assert!(!settled(&Check { link: link(0.0, Some(at)), ..check() }));
        assert!(settled(&Check { link: link(0.0, Some(at - 1.0)), ..check() }));
        assert!(!settled(&Check { last_reply_at: Some(NOW - MAX_AGE - 1.0), ..check() }));
        // A idade vale pela hora da resposta no evento, não pelo mtime da linha.
        let mut old = asked("[de: pai] x");
        old[3].ts = Some(NOW - MAX_AGE - 1.0);
        assert_eq!(decide(&check(), &turn(old, false)), Err(Refusal::TooOld));
    }

    #[test]
    fn the_same_answer_never_returns_twice() {
        let mut events = asked("[de: pai] x");
        events[3].id = "uuid-resposta".into();
        let (_, key) = decide(&check(), &turn(events.clone(), false)).unwrap();
        assert_eq!(key, "uuid-resposta");
        let returned = Check { link: Some(LinkReturn { linked_at: 0.0, returned_at: Some(1.0), returned_key: Some(key), ..LinkReturn::default() }), ..check() };
        // `last_reply_at` andou (mtime) mas a resposta é a mesma.
        assert_eq!(decide(&Check { last_reply_at: Some(NOW - 5.0), ..returned }, &turn(events, false)), Err(Refusal::AlreadyReturned));
        // Sem id: o texto com a pergunta.
        let a = answer_key(&ev(ChatKind::AssistantMsg, "feito"), Some(&ev(ChatKind::UserMsg, "[de: pai] x")));
        assert_eq!(a, answer_key(&ev(ChatKind::AssistantMsg, "feito"), Some(&ev(ChatKind::UserMsg, "[de: pai] x"))));
        assert_ne!(a, answer_key(&ev(ChatKind::AssistantMsg, "feito"), Some(&ev(ChatKind::UserMsg, "[de: pai] y"))));
    }

    #[test]
    fn last_user_message_from_parent_or_first_of_conversation() {
        let c = check();
        assert!(passes(&c, asked("  [de: casa::pai] x")));
        assert!(!passes(&c, asked("feito à mão")));
        assert!(!passes(&c, asked("[de: outra] x")));
        assert!(!passes(&c, asked("[de: paizão] x")));
        let first = vec![ev(ChatKind::UserMsg, "prompt inicial"), ev(ChatKind::AssistantMsg, "pronto")];
        assert!(decide(&c, &turn(first.clone(), true)).is_ok());
        // Sem ler desde o começo, a primeira lida pode não ser a primeira da conversa.
        assert_eq!(decide(&c, &turn(first, false)), Err(Refusal::NotAsked));
        assert_eq!(decide(&c, &turn(vec![ev(ChatKind::AssistantMsg, "só resposta")], true)), Err(Refusal::NotAsked));
    }

    /// O turno parou numa queda que continua sozinha: a linha de erro não volta ao pai, com ou sem a marca do
    /// parser. Sem continuar (limite, login, teto, interruptor desligado), o erro volta como antes.
    #[test]
    fn an_api_error_line_is_not_the_answer() {
        let c = Check { continues: true, ..check() };
        let marked = ChatEvent {
            notice_meta: serde_json::json!({"level": "error"}).as_object().cloned(),
            ..ev(ChatKind::AssistantMsg, "Can't reach the API server (EAI_AGAIN)")
        };
        for error in [marked, ev(ChatKind::AssistantMsg, "API Error: Connection lost mid-response.")] {
            let mut events = asked("[de: pai] x");
            events[3] = error.clone();
            assert_eq!(decide(&c, &turn(events.clone(), false)), Err(Refusal::ApiError));
            assert!(reply("f", Err(Refusal::ApiError), || true).is_none(), "nem aviso de sem resposta");
            let back = decide(&check(), &turn(events, false)).map(|(a, _)| a.to_owned());
            assert_eq!(back, Ok(error.text.unwrap()), "sem o continue, o pai recebe o erro");
        }
        let limit = ChatEvent {
            notice_meta: serde_json::json!({"level": "error"}).as_object().cloned(),
            ..ev(ChatKind::AssistantMsg, "You've hit your 5-hour limit")
        };
        let mut events = asked("[de: pai] x");
        events[3] = limit;
        assert_eq!(decide(&check(), &turn(events, false)).map(|(a, _)| a), Ok("You've hit your 5-hour limit"));
        // O aviso da CLI no formato de resposta (só com `key`) não é a linha de erro.
        let note = ChatEvent { notice_meta: serde_json::json!({"key": "x"}).as_object().cloned(), ..ev(ChatKind::AssistantMsg, "feito") };
        assert!(!api_error(&note));
    }

    /// Só a queda passageira no fim da conversa tem chave de continuar; limite, login e resposta normal, não.
    #[test]
    fn only_a_transient_stop_at_the_end_continues() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("f.jsonl");
        let line = |fields: serde_json::Value| {
            let mut line = serde_json::json!({"type": "assistant", "isSidechain": false, "uuid": "e1", "isApiErrorMessage": true,
                "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "API Error"}]}});
            for (key, value) in fields.as_object().unwrap() { line[key] = value.clone(); }
            format!("{line}\n")
        };
        std::fs::write(&jsonl, line(serde_json::json!({"error": "server_error", "apiError": "connection_failed"}))).unwrap();
        assert_eq!(transient_stop(&jsonl).as_deref(), Some("e1"));
        for refused in [serde_json::json!({"error": "rate_limit", "apiError": "usage_limit_reached", "apiErrorStatus": 429}),
            serde_json::json!({"error": "authentication_failed"}), serde_json::json!({"error": "invalid_request", "apiError": "prompt_too_long"}),
            serde_json::json!({"isApiErrorMessage": false, "message": {"model": "claude-opus-5-5", "content": [{"type": "text", "text": "ok"}]}})] {
            std::fs::write(&jsonl, line(refused.clone())).unwrap();
            assert_eq!(transient_stop(&jsonl), None, "{refused}");
        }
        assert_eq!(transient_stop(&dir.path().join("ausente.jsonl")), None);
    }

    /// O pai pede, a rede cai, o Hangar manda o "continue" sozinho e a filha termina: a resposta volta ao pai.
    #[test]
    fn an_auto_continue_does_not_hide_the_parent_request() {
        let c = check();
        let error = || ev(ChatKind::AssistantMsg, "API Error: Unable to connect to API (EAI_AGAIN)");
        let continued = |request: &str, again: &str| {
            let mut events = asked(request);
            events.truncate(3);
            events.extend([error(), ev(ChatKind::UserMsg, again), ev(ChatKind::AssistantMsg, "feito")]);
            events
        };
        for again in [hangar_auto_continue::text::TRANSIENT, hangar_auto_continue::text::LIMIT, hangar_auto_continue::text::REBOOT] {
            assert_eq!(decide(&c, &turn(continued("[de: pai] x", again), false)).map(|(a, _)| a), Ok("feito"), "{again}");
            // O "é a primeira da conversa" também pula o continue.
            let first = vec![ev(ChatKind::UserMsg, "prompt inicial"), error(), ev(ChatKind::UserMsg, again), ev(ChatKind::AssistantMsg, "pronto")];
            assert_eq!(decide(&c, &turn(first, true)).map(|(a, _)| a), Ok("pronto"), "{again}");
            // O turno cortado antes do continue terminou depois dele.
            let mut cut = continued("[de: pai] x", again);
            cut[3] = ev(ChatKind::Notice, "interrupted");
            assert_eq!(decide(&c, &turn(cut, false)).map(|(a, _)| a), Ok("feito"), "{again}");
        }
        // O "continua" que a pessoa escreve na filha é turno dado à mão.
        assert_eq!(decide(&c, &turn(continued("[de: pai] x", "continua"), true)), Err(Refusal::NotAsked));
        // A janela cresce até a mensagem do pai, mesmo com o continue dentro da primeira.
        let mut long = asked("[de: pai] x");
        long.truncate(3);
        long.extend(std::iter::repeat_n(ev(ChatKind::ToolResult, ""), 500));
        long.extend([error(), ev(ChatKind::UserMsg, hangar_auto_continue::text::TRANSIENT), ev(ChatKind::AssistantMsg, "feito")]);
        let read = |limit: usize| Ok(long[long.len().saturating_sub(limit)..].to_vec());
        let found = read_turn(read, 1024, MAX_READ).unwrap().unwrap();
        assert_eq!(decide(&c, &found).map(|(a, _)| a), Ok("feito"));
    }

    /// O modo noite responde a pergunta da filha no lugar do pai: o que ela faz depois volta a ele.
    #[test]
    fn a_night_answer_does_not_hide_the_parent_request() {
        for reply in ["1A 2B", hangar_night::DECIDE] {
            let answered = |text: &str| turn(vec![ev(ChatKind::UserMsg, "[de: pai] x"), ev(ChatKind::AssistantMsg, "Como sigo?"),
                ev(ChatKind::UserMsg, text), ev(ChatKind::AssistantMsg, "feito")], false);
            assert_eq!(decide(&check(), &answered(&hangar_night::answer(reply))).map(|(a, _)| a), Ok("feito"), "{reply}");
            assert_eq!(decide(&check(), &answered(reply)), Err(Refusal::NotAsked), "sem a marca, o turno é da pessoa");
        }
    }

    /// Os avisos de build abrem turnos na filha depois do pedido do pai: a entrega, escrita no último, volta a ele.
    #[test]
    fn a_plugin_notice_does_not_hide_the_parent_request() {
        let notice = || ev(ChatKind::UserMsg, "The acme plugin sent a message:\nbuild verde");
        for request in ["[de: pai] x".to_owned(), hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)] {
            let events = vec![ev(ChatKind::UserMsg, &request), ev(ChatKind::AssistantMsg, "aguardo as builds"),
                notice(), ev(ChatKind::AssistantMsg, "falta uma"), notice(), ev(ChatKind::AssistantMsg, "tudo entregue")];
            let turn = turn(events, false);
            assert_eq!(decide(&Check { coordination_beta: true, ..check() }, &turn).map(|(a, _)| a), Ok("tudo entregue"), "{request}");
            assert!(opened_by_plugin(&turn));
        }
        let mut by_hand = asked("agora é comigo");
        by_hand.extend([notice(), ev(ChatKind::AssistantMsg, "feito")]);
        assert_eq!(decide(&check(), &turn(by_hand, true)), Err(Refusal::NotAsked), "o pedido é da pessoa");
    }

    #[test]
    fn the_window_grows_until_the_last_user_message() {
        // Turno longo: 3000 eventos de ferramenta depois da pergunta do pai.
        let mut all = asked("[de: pai] x");
        all.truncate(3);
        all.extend(std::iter::repeat_n(ev(ChatKind::ToolResult, ""), 3000));
        all.push(ev(ChatKind::AssistantMsg, "feito"));
        let mut asked_for = Vec::new();
        let read = |limit: usize| { asked_for.push(limit); Ok(all[all.len().saturating_sub(limit)..].to_vec()) };
        let found = read_turn(read, 1024, MAX_READ).unwrap().unwrap();
        assert_eq!(asked_for, WINDOWS);
        assert!(found.whole);
        assert_eq!(decide(&check(), &found).map(|(a, _)| a), Ok("feito"));
        // Arquivo maior que o teto e nenhuma pergunta na janela: turno desconhecido, nunca "não pedido" calado.
        let tools = vec![ev(ChatKind::ToolResult, ""); 5000];
        let capped = |limit: usize| Ok(tools[..limit.min(4000)].to_vec());
        assert!(read_turn(capped, MAX_READ + 1, MAX_READ).unwrap().is_err());
        // Conversa curta lida inteira para na primeira janela.
        let mut calls = 0;
        let short = |_: usize| { calls += 1; Ok(asked("[de: pai] x")) };
        assert!(read_turn(short, 10, MAX_READ).unwrap().unwrap().whole);
        assert_eq!(calls, 1);
    }

    /// Teto pequeno no lugar dos 32 MiB: o pedido fica antes da cauda lida, atrás de `tools` linhas de ~1 KiB.
    const SMALL_CAP: u64 = 4096;

    fn transcript(lines: Vec<serde_json::Value>) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        assert!(body.len() as u64 > SMALL_CAP * 2, "o pedido tem de ficar fora do teto");
        std::fs::write(&path, body).unwrap();
        (dir, path)
    }

    fn claude_turn(request: Option<&str>, tools: usize) -> Vec<serde_json::Value> {
        use serde_json::json;
        let at = |s: usize| format!("2026-11-28T10:{:02}:{:02}Z", s / 60, s % 60);
        let user = |uuid: &str, s, text: &str| json!({"type": "user", "uuid": uuid, "timestamp": at(s), "message": {"role": "user", "content": text}});
        let said = |uuid: &str, s, text: &str| json!({"type": "assistant", "uuid": uuid, "timestamp": at(s),
            "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}});
        let mut lines = vec![user("u0", 0, "tarefa inicial"), said("a0", 1, "ok")];
        lines.extend(request.map(|text| user("u1", 2, text)));
        lines.extend((0..tools).map(|i| json!({"type": "user", "uuid": format!("t{i}"), "timestamp": at(3 + i),
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("x{i}"),
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "A".repeat(1024)}}]}]}})));
        // Depois da última ferramenta: o histórico ordena pela hora, e a resposta antes dela não seria a final.
        lines.push(said("a9", 3 + tools, "pronto"));
        lines
    }

    fn found(read: TurnRead) -> Turn {
        match read { TurnRead::Found(turn) => turn, _ => panic!("pedido não achado") }
    }

    #[test]
    fn a_claude_request_behind_the_cap_is_found_by_the_backward_scan() {
        let (_dir, path) = transcript(claude_turn(Some("[de: pai] tira os prints"), 20));
        let turn = found(read_history(Provider::Claude, &path, SMALL_CAP, None).unwrap().0);
        assert!(!turn.whole);
        assert!(turn.events.len() < 20, "só a cauda e o pedido, nunca o meio do turno");
        assert_eq!(decide(&check(), &turn).map(|(a, _)| a), Ok("pronto"));
        // A varredura para no último pedido: o dado à mão na filha não vira o do pai de antes dele.
        let (_dir, path) = transcript(claude_turn(Some("tira os prints"), 20));
        assert_eq!(decide(&check(), &found(read_history(Provider::Claude, &path, SMALL_CAP, None).unwrap().0)), Err(Refusal::NotAsked));
    }

    #[test]
    fn a_codex_request_behind_the_cap_is_found_by_the_backward_scan() {
        use serde_json::json;
        let at = |s: usize| format!("2026-11-28T10:00:{s:02}.000Z");
        let message = |s, role: &str, kind: &str, text: &str| json!({"timestamp": at(s), "type": "response_item",
            "payload": {"type": "message", "role": role, "content": [{"type": kind, "text": text}]}});
        let mut lines = vec![message(0, "user", "input_text", "[de: casa::pai] roda a suíte")];
        lines.extend((0..20).map(|i| json!({"timestamp": at(1 + i), "type": "response_item",
            "payload": {"type": "function_call_output", "call_id": format!("c{i}"), "output": "x".repeat(1024)}})));
        lines.push(message(30, "assistant", "output_text", "pronto"));
        let (_dir, path) = transcript(lines);
        let turn = found(read_history(Provider::Codex, &path, SMALL_CAP, None).unwrap().0);
        assert_eq!(decide(&check(), &turn).map(|(a, _)| a), Ok("pronto"));
    }

    /// O pedido atrás de uma linha maior que o bloco de leitura (1 MiB) é achado, e a primeira linha do arquivo também.
    #[test]
    fn the_scan_crosses_a_line_larger_than_its_block() {
        use serde_json::json;
        let user = |uuid: &str, text: &str| json!({"type": "user", "uuid": uuid, "timestamp": "2026-11-28T10:00:00Z",
            "message": {"role": "user", "content": text}});
        let image = json!({"type": "user", "uuid": "t1", "timestamp": "2026-11-28T10:00:02Z", "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": "x", "content": [{"type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": "A".repeat(5 * 1024 * 1024 / 2)}}]}]}});
        let (_dir, path) = transcript(vec![user("u1", "primeiro"), user("u2", "[de: pai] tira os prints"), image]);
        let len = std::fs::metadata(&path).unwrap().len();
        let last = history::last_event_before(Provider::Claude, &path, 0, len, user_request).unwrap().expect("pedido");
        assert_eq!(last.text.as_deref(), Some("[de: pai] tira os prints"));
        let first = history::last_event_before(Provider::Claude, &path, 0, last.offset.unwrap(), user_request).unwrap().expect("primeira linha");
        assert_eq!(first.text.as_deref(), Some("primeiro"));
        assert!(history::last_event_before(Provider::Claude, &path, 0, 0, user_request).unwrap().is_none());
        assert!(history::last_event_before(Provider::Claude, &path, first.offset.unwrap() + 1, len, user_request).unwrap()
            .is_some_and(|e| e.text.as_deref() == Some("[de: pai] tira os prints")), "a linha que começa antes do teto não conta");
        assert!(history::last_event_before(Provider::Claude, &path, last.offset.unwrap() + 1, len, user_request).unwrap().is_none());
        assert!(history::last_event_before(Provider::Claude, &path, last.offset.unwrap(), len, user_request).unwrap().is_some(),
            "a linha que começa exatamente no teto conta");
    }

    #[test]
    fn a_turn_whose_request_is_not_found_tells_the_parent_once() {
        let (_dir, path) = transcript(claude_turn(None, 20).split_off(2));
        let (TurnRead::Unchecked(tail), Some(None)) = read_history(Provider::Claude, &path, SMALL_CAP, None).unwrap() else { panic!("sem pedido no arquivo") };
        let Refusal::Unchecked(key) = unchecked(&check(), &tail) else { panic!("aviso ao pai") };
        assert!(key.starts_with(UNCHECKED_KEY), "{key}");
        let notice = reply("f", Err(Refusal::Unchecked(key.clone())), || true).unwrap();
        assert_eq!(notice.text, "[de: f] a resposta de f não pôde ser conferida: turno longo demais; veja a conversa dela");
        assert_eq!((notice.key.as_str(), notice.dropped), (key.as_str(), Some(UNCHECKED)));
        let limited = reply("f", Err(Refusal::Unchecked(key.clone())), || false).unwrap();
        assert_eq!((limited.key.as_str(), limited.dropped), (key.as_str(), Some(RATE_LIMITED)), "o aviso também respeita o limite");
        // Gravado o aviso, a mesma resposta relida não avisa de novo.
        let told = Check { link: Some(LinkReturn { linked_at: NOW - 600.0, returned_key: Some(key), ..LinkReturn::default() }), ..check() };
        assert_eq!(unchecked(&told, &tail), Refusal::AlreadyReturned);
    }

    /// Dois turnos longos seguidos, os dois sem resposta final: cada um tem a própria chave e os dois avisam.
    #[test]
    fn two_unchecked_turns_in_a_row_are_both_told() {
        let tail = |id: &str| vec![ChatEvent { id: format!("r{id}"), ..ev(ChatKind::ToolResult, "") }, ChatEvent { id: id.into(), ..ev(ChatKind::ToolUse, "") }];
        let Refusal::Unchecked(first) = unchecked(&check(), &tail("a")) else { panic!("primeiro aviso") };
        let told = Check { link: Some(LinkReturn { linked_at: NOW - 600.0, returned_key: Some(first.clone()), ..LinkReturn::default() }), ..check() };
        let Refusal::Unchecked(second) = unchecked(&told, &tail("b")) else { panic!("segundo aviso") };
        assert_ne!(first, second);
    }

    /// Sem o pedido, nada avisa o que o turno lido não aceitaria: resposta de antes da ligação, velha ou de provedor sem varredura.
    #[test]
    fn an_unchecked_turn_keeps_the_age_link_and_provider_rules() {
        let tail = vec![ev(ChatKind::AssistantMsg, "pronto")];
        let early = Check { last_reply_at: Some(NOW - 700.0), ..check() };
        assert_eq!(unchecked(&early, &tail), Refusal::NotAsked, "de antes da ligação");
        let old = Check { last_reply_at: Some(NOW - MAX_AGE - 1.0),
            link: Some(LinkReturn { linked_at: NOW - MAX_AGE - 100.0, ..LinkReturn::default() }), ..check() };
        assert_eq!(unchecked(&old, &tail), Refusal::TooOld);
        let (_dir, path) = transcript(claude_turn(Some("[de: pai] x"), 20));
        assert!(matches!(read_history(Provider::Pi, &path, SMALL_CAP, None).unwrap(), (TurnRead::Unknown("no_scan"), None)), "Pi fica no diário");
        // Transcript sumido não é turno longo: fica no diário, sem aviso ao pai.
        let gone = path.with_file_name("sumiu.jsonl");
        assert!(matches!(read_history(Provider::Claude, &gone, SMALL_CAP, None).unwrap(), (TurnRead::Unknown("transcript_gone"), None)));
    }

    /// Pedido além do alcance da varredura (`SCAN_REACH` tetos) não é procurado mais longe; o achado volta guardado.
    #[test]
    fn the_scan_stops_at_its_reach_and_a_known_scan_is_reused() {
        let (_dir, path) = transcript(claude_turn(Some("[de: pai] tira os prints"), 40));
        assert!(matches!(read_history(Provider::Claude, &path, SMALL_CAP, None).unwrap(), (TurnRead::Unchecked(_), Some(None))));
        let asked = ev(ChatKind::UserMsg, "[de: pai] tira os prints");
        let (read, scanned) = read_history(Provider::Claude, &path, SMALL_CAP, Some(&Some(asked.clone()))).unwrap();
        assert_eq!(scanned, Some(Some(asked)), "a varredura guardada não se refaz");
        assert_eq!(decide(&check(), &found(read)).map(|(a, _)| a), Ok("pronto"));
    }

    /// A leitura do vigia e do `child_status` usa a varredura guardada da mesma resposta, sem varrer de novo.
    #[test]
    fn the_child_read_reuses_the_scan_of_the_same_reply() {
        let (_dir, path) = transcript(claude_turn(Some("[de: pai] tira os prints"), 20));
        let first = |read: TurnRead| found(read).events[0].text.clone();
        keep_scan("filha-cache-teste", Some(1.0), &path, Some(Some(ev(ChatKind::UserMsg, "[de: pai] guardado"))));
        let cached = read_child("filha-cache-teste", Provider::Claude, &path, Some(1.0), SMALL_CAP, false).unwrap();
        assert_eq!(first(cached).as_deref(), Some("[de: pai] guardado"), "veio da varredura guardada");
        let fresh = read_child("filha-cache-teste", Provider::Claude, &path, Some(2.0), SMALL_CAP, false).unwrap();
        assert_eq!(first(fresh).as_deref(), Some("[de: pai] tira os prints"), "outra resposta varre de novo");
        assert!(known_scan("filha-cache-teste", Some(2.0), &path).is_some_and(|s| s.is_some()), "e guarda a nova");
        keep_scan("filha-cache-teste", None, &path, None);
    }

    #[test]
    fn interrupted_or_tool_ending_turns_have_no_final_answer() {
        let mut tool = asked("[de: pai] x");
        tool.push(ev(ChatKind::ToolUse, ""));
        let no_answer = |events| matches!(decide(&check(), &turn(events, false)), Err(Refusal::NoAnswer(_)));
        assert!(no_answer(tool));
        for notice in ["interrupted", "turn_aborted"] {
            let mut cut = asked("[de: pai] x");
            cut.push(ev(ChatKind::Notice, notice));
            assert!(no_answer(cut), "{notice}");
        }
        let mut tail = asked("[de: pai] x");
        tail.push(ev(ChatKind::AssistantMsg, "  "));
        tail.push(ev(ChatKind::Notice, "compacted"));
        assert_eq!(final_answer(&tail).map(|(a, _)| a.text.as_deref()), Some(Some("feito")));
        assert!(final_answer(&asked("[de: pai] x")[..3]).is_none());
    }

    #[test]
    fn a_dropped_answer_the_parent_asked_for_becomes_a_notice_once() {
        // Turno pedido pelo pai e parado em ferramenta: aviso com a identidade do turno.
        let mut tool = asked("[de: pai] x");
        tool.push(ev(ChatKind::ToolUse, ""));
        let Err(Refusal::NoAnswer(key)) = decide(&check(), &turn(tool.clone(), false)) else { panic!("esperava NoAnswer") };
        let notice = reply("f", Err(Refusal::NoAnswer(key.clone())), || panic!("sem resposta não conta no limite")).unwrap();
        assert_eq!(notice.key, key);
        assert_eq!(notice.dropped, Some(NO_ANSWER));
        assert!(notice.text.starts_with("[de: f] (a resposta não voltou sozinha: "), "{}", notice.text);
        assert!(notice.text.ends_with("; abra a conversa de f)"), "{}", notice.text);
        // Avisado (a chave gravada como `returned_key`): não avisa de novo.
        let notified = Check { link: Some(LinkReturn { linked_at: 0.0, returned_at: Some(1.0), returned_key: Some(key), ..LinkReturn::default() }), ..check() };
        assert_eq!(decide(&notified, &turn(tool.clone(), false)), Err(Refusal::AlreadyReturned));
        // A identidade do aviso não colide com a de uma resposta: a resposta que vier depois volta.
        let mut answered = tool;
        answered.push(ev(ChatKind::AssistantMsg, "feito agora"));
        assert_eq!(decide(&notified, &turn(answered, false)).map(|(a, _)| a), Ok("feito agora"));

        // Limite estourado: a resposta não vai, o aviso vai com a identidade dela.
        let limited = reply("f", Ok(("texto", "k1".to_owned())), || false).unwrap();
        assert_eq!((limited.key.as_str(), limited.dropped), ("k1", Some(RATE_LIMITED)));
        assert!(!limited.text.contains("texto"));
        let ok = reply("f", Ok(("texto", "k1".to_owned())), || true).unwrap();
        assert_eq!(ok, Reply { text: "[de: f] texto".into(), key: "k1".into(), dropped: None });
        // Velha demais, não pedida ou já devolvida: nada vai ao pai.
        for refusal in [Refusal::TooOld, Refusal::NotAsked, Refusal::AlreadyReturned] {
            assert!(reply("f", Err(refusal), || true).is_none());
        }
    }

    #[test]
    fn unreadable_group_files_retry_on_their_own() {
        assert_eq!(idle(None), Idle::Retry(RESCAN));
        assert_eq!(idle(Some(&[("f".to_owned(), "pi".to_owned())])), Idle::UntilWake);
        assert_eq!(idle(Some(&[])), Idle::UntilWake);
        assert_eq!(idle(Some(&[("f".to_owned(), "codex".to_owned())])), Idle::Watch);
    }

    #[test]
    fn panic_pause_doubles_up_to_a_minute() {
        let mut pause = PANIC_PAUSE;
        let seen: Vec<u64> = (0..7).map(|_| { let s = pause.as_secs(); pause = next_pause(pause); s }).collect();
        assert_eq!(seen, [2, 4, 8, 16, 32, 60, 60]);
    }

    #[test]
    fn at_most_three_returns_per_child_in_ten_minutes() {
        let mut rate = RateLimit::default();
        let t0 = Instant::now();
        assert!(rate.allow("f", t0) && rate.allow("f", t0), "consultar sem entregar não gasta vaga");
        for i in 0..RATE_MAX {
            let at = t0 + Duration::from_secs(30 * i as u64);
            assert!(rate.allow("f", at), "{i}");
            rate.record("f", at);
        }
        assert!(!rate.allow("f", t0 + Duration::from_secs(120)));
        assert!(rate.allow("outra", t0 + Duration::from_secs(120)), "o limite é por filha");
        assert!(rate.allow("f", t0 + RATE_WINDOW + Duration::from_secs(1)));
        rate.forget_old(t0 + RATE_WINDOW * 3);
        assert!(rate.0.is_empty());
    }

    #[test]
    fn the_rate_limit_notice_goes_once_per_window() {
        let mut rate = RateLimit::default();
        let t0 = Instant::now();
        assert!(rate.notice_once("f", t0));
        assert!(!rate.notice_once("f", t0 + Duration::from_secs(60)), "segundo aviso no laço seguraria o pai girando");
        assert!(rate.notice_once("outra", t0), "por filha");
        assert!(rate.notice_once("f", t0 + RATE_WINDOW));
        rate.forget_old(t0 + RATE_WINDOW * 3);
        assert!(rate.1.is_empty());
    }

    #[test]
    fn the_last_try_is_the_one_that_still_fits_the_age_limit() {
        assert!(retries_in_time(NOW, NOW - 60.0));
        assert!(!retries_in_time(NOW, NOW - MAX_AGE + 1.0));
    }

    #[test]
    fn transient_failures_retry_after_backoff_and_permanent_ones_stay() {
        let mut w = Watcher::default();
        let t0 = Instant::now();
        w.handled.insert("f".into(), 1.0);
        assert!(!w.due("f", 1.0, t0));
        w.finish("f", Outcome::Retry, t0);
        assert!(!w.due("f", 1.0, t0 + Duration::from_secs(1)), "espera o recuo");
        assert!(w.due("f", 1.0, t0 + BACKOFF));
        w.handled.insert("f".into(), 1.0);
        w.finish("f", Outcome::Done, t0 + BACKOFF);
        assert!(!w.due("f", 1.0, t0 + BACKOFF * 2));
        assert!(w.due("f", 2.0, t0 + BACKOFF * 2), "resposta nova é decidida de novo");
        w.finish("f", Outcome::Moved, t0);
        assert!(w.due("f", 1.0, t0));
        for (status, retry) in [(StatusCode::CONFLICT, true), (StatusCode::SERVICE_UNAVAILABLE, true), (StatusCode::NOT_FOUND, false), (StatusCode::BAD_REQUEST, false)] {
            assert_eq!(transient(status), retry, "{status}");
        }
    }

    #[test]
    fn delivery_waits_for_the_same_idle_reply() {
        let idle = row("claude", "idle", 5.0);
        assert!(still_same(Some(std::slice::from_ref(&idle)), "f", 5.0));
        assert!(!still_same(Some(std::slice::from_ref(&idle)), "f", 6.0));
        let working = row("claude", "working", 5.0);
        assert!(!still_same(Some(std::slice::from_ref(&working)), "f", 5.0));
        assert!(!still_same(None, "f", 5.0));
    }

    /// O `child_status` diz `returned` pela mesma identidade que o retorno grava, com e sem resposta final.
    #[test]
    fn the_reply_key_is_the_one_the_return_records() {
        let mut events = asked("[de: pai] x");
        events[3].id = "uuid-resposta".into();
        let (_, key) = decide(&check(), &turn(events.clone(), false)).unwrap();
        assert_eq!(reply_key(&events), key);
        let mut tool = asked("[de: pai] x");
        tool.push(ev(ChatKind::ToolUse, ""));
        let Err(Refusal::NoAnswer(unanswered)) = decide(&check(), &turn(tool.clone(), false)) else { panic!("esperava NoAnswer") };
        assert_eq!(reply_key(&tool), unanswered);
    }

    /// O retorno entregue é sucesso no diário, nunca uma linha de erro.
    #[test]
    fn a_delivered_return_is_an_ok_line() {
        let line = delivered_line("filha");
        assert_eq!((&line["evento"], &line["nivel"], &line["sessao"], &line["codigo"]),
            (&serde_json::json!("rust.link_return_delivered"), &serde_json::json!("ok"), &serde_json::json!("filha"), &serde_json::json!("link_return_delivered")));
    }

    fn waiting(id: &str, question: &str, options: &[&str]) -> SessionRow {
        serde_json::from_value(serde_json::json!({"name": "f", "provider": "claude", "state": "awaiting_input", "linked_by": "pai",
            "interaction_id": id, "question": question, "options": options})).unwrap()
    }

    fn linked() -> LinkReturn { LinkReturn { linked_at: 1.0, ..LinkReturn::default() } }

    #[tokio::test(start_paused = true)]
    async fn a_question_goes_once_per_interaction_after_settle() {
        let (mut w, t0) = (Watcher::default(), Instant::now());
        let row = waiting("q1", "Qual pasta?", &["src", "docs"]);
        let question = Some(&InteractionKind::Question);
        assert_eq!(w.question_step(&row, &linked(), question, t0), QuestionStep::Wait);
        assert_eq!(w.question_step(&row, &linked(), question, t0 + SETTLE - Duration::from_secs(1)), QuestionStep::Wait);
        let QuestionStep::Send(text) = w.question_step(&row, &linked(), question, t0 + SETTLE) else { panic!("esperava Send") };
        assert_eq!(text, "[de: f] pergunta (interaction_id q1): Qual pasta?\n1. src\n2. docs\nResponda com child_answer (alvo f, interaction_id q1).\n\
            Sem a tool child_answer: hangar-send --responder f q1 <n.º da opção | \"texto:resposta livre\">.\n\
            Pergunta de senha ou token não se responde por child_answer nem pelo comando: fica com o dono, na filha.");
        // Avisada (o mesmo ID gravado como `asked_key`): não vai de novo.
        let asked = LinkReturn { asked_key: Some("q1".into()), ..linked() };
        assert_eq!(w.question_step(&row, &asked, question, t0 + SETTLE * 2), QuestionStep::Skip);
        assert_eq!(Watcher::default().question_step(&row, &asked, question, t0), QuestionStep::Skip);
        // Outra interação recomeça a espera.
        assert_eq!(w.question_step(&waiting("q2", "E agora?", &[]), &linked(), question, t0 + SETTLE * 2), QuestionStep::Wait);
        // Parada ou sem `interaction_id`: nada a avisar.
        let mut idle = waiting("q1", "x", &[]);
        idle.state = "idle".into();
        assert_eq!(w.question_step(&idle, &linked(), question, t0 + SETTLE * 3), QuestionStep::Skip);
        assert_eq!(w.question_step(&waiting("", "x", &[]), &linked(), question, t0 + SETTLE * 3), QuestionStep::Skip);
        // O formulário da pergunta vence o menu da tela e traz o texto e as opções dele.
        let mut form = waiting("menu1", "Do you want to proceed?", &["Yes", "No"]);
        form.ask_form = Some(serde_json::json!({"interaction_id": "form1", "questions": [{"header": "h", "question": "Qual base?",
            "options": [{"label": "dev"}, {"label": "qa"}]}]}));
        let mut w = Watcher::default();
        w.question_step(&form, &linked(), question, t0);
        let QuestionStep::Send(text) = w.question_step(&form, &linked(), question, t0 + SETTLE) else { panic!("esperava Send") };
        assert!(text.starts_with("[de: f] pergunta (interaction_id form1): Qual base?\n1. dev\n2. qa\n"), "{text}");
    }

    #[test]
    fn a_long_question_is_cut_at_300_chars() {
        let long = "é".repeat(ASK_CHARS + 10);
        let row = waiting("q1", &long, &[]);
        let text = question_message("f", "q1", &row, Some(&InteractionKind::Question), true, Reask::New, None);
        assert!(text.contains(&format!("{}…", "é".repeat(ASK_CHARS))), "{text}");
        assert!(!text.contains(&"é".repeat(ASK_CHARS + 1)));
    }

    /// Imagem citada no contexto (mesmo além do corte) ou numa opção vai inteira, uma vez, para o pai citar fora da pergunta.
    #[test]
    fn the_notice_lists_the_files_the_child_cited() {
        let mut row = asking("q1", "toolu_1");
        row.ask_form = Some(serde_json::json!({"interaction_id": "q1", "tool_use_id": "toolu_1", "questions": [{"header": "h",
            "question": "Qual fica?", "options": [{"label": "A", "description": "como em /tmp/m/02-b.png"}, {"label": "B", "description": ""}]}]}));
        let context = format!("Mock: /tmp/m/01-a.png e (/tmp/m/02-b.png).\n{}", "x".repeat(CONTEXT_CHARS));
        let text = question_message("f", "q1", &row, Some(&InteractionKind::Question), false, Reask::New, Some(&context));
        assert!(text.contains("dentro da pergunta não aparecem):\n/tmp/m/01-a.png\n/tmp/m/02-b.png\nResponda com child_answer"), "{text}");
        let plain = question_message("f", "q1", &asking("q1", "toolu_1"), Some(&InteractionKind::Question), false, Reask::New, Some("sem arquivo /tmp/a.rs"));
        assert!(!plain.contains("Arquivos que a filha citou"), "{plain}");
    }

    /// O pai lê a descrição de cada opção e o texto da filha antes da pergunta, cortado; sem texto, o bloco não sai.
    #[tokio::test(start_paused = true)]
    async fn the_notice_carries_the_option_descriptions_and_the_child_context() {
        let question = Some(&InteractionKind::Question);
        let mut row = asking("q1", "toolu_1");
        row.ask_form = Some(serde_json::json!({"interaction_id": "q1", "tool_use_id": "toolu_1", "questions": [{"header": "h",
            "question": "Qual pasta?", "options": [{"label": "src", "description": "o código"}, {"label": "docs", "description": " "}]}]}));
        let text = question_message("f", "q1", &row, question, false, Reask::New, Some("Achei duas pastas.\nA src tem o código."));
        assert!(text.starts_with("[de: f] pergunta (interaction_id q1): Qual pasta?\n1. src — o código\n2. docs\n\
            Contexto da filha:\nAchei duas pastas.\nA src tem o código.\nResponda com child_answer (alvo f, interaction_id q1)."), "{text}");
        let long = "é".repeat(CONTEXT_CHARS + 5);
        let cut = question_message("f", "q1", &row, question, false, Reask::New, Some(&long));
        assert!(cut.contains(&format!("…{}", "é".repeat(CONTEXT_CHARS))) && !cut.contains(&"é".repeat(CONTEXT_CHARS + 1)), "{cut}");
        assert_eq!(tail("começo\nmeio\nfim da explicação", 20), "…fim da explicação");
        assert!(!question_message("f", "q1", &row, question, false, Reask::New, Some("  ")).contains("Contexto da filha"));
        // A decisão usa o texto lido para esta interação, nunca o de outra.
        let mut w = Watcher::default();
        w.question_context.insert("f".into(), ("q0".into(), Some("de outra pergunta".into())));
        w.question_step(&row, &linked(), question, Instant::now());
        let QuestionStep::Send(text) = w.question_step(&row, &linked(), question, Instant::now() + SETTLE) else { panic!("esperava Send") };
        assert!(!text.contains("Contexto da filha"), "{text}");
        let mut w = Watcher::default();
        w.question_context.insert("f".into(), ("q1".into(), Some("explico as opções".into())));
        w.question_step(&row, &linked(), question, Instant::now());
        let QuestionStep::Send(text) = w.question_step(&row, &linked(), question, Instant::now() + SETTLE) else { panic!("esperava Send") };
        assert!(text.contains("\nContexto da filha:\nexplico as opções\n"), "{text}");
        // O texto vem do turno da pergunta, logo antes da chamada; turno sem texto não pega o do anterior.
        let events = vec![ev(ChatKind::UserMsg, "faz"), ev(ChatKind::AssistantMsg, "antes"), ev(ChatKind::AssistantMsg, "explico as opções"),
            call("AskUserQuestion", "toolu_1")];
        assert_eq!(context_of(&events, Some("toolu_1")), Some(Some("explico as opções".into())));
        assert_eq!(context_of(&events, None), Some(None));
        assert_eq!(context_of(&events, Some("toolu_2")), None);
        let bare = vec![ev(ChatKind::AssistantMsg, "de outro turno"), ev(ChatKind::UserMsg, "faz"), call("AskUserQuestion", "toolu_1")];
        assert_eq!(context_of(&bare, Some("toolu_1")), Some(None));
        // Segunda pergunta do turno sem texto próprio não herda o da primeira.
        let second = vec![ev(ChatKind::UserMsg, "faz"), ev(ChatKind::AssistantMsg, "explico a primeira"), call("AskUserQuestion", "toolu_1"),
            ev(ChatKind::ToolResult, "A"), call("AskUserQuestion", "toolu_2")];
        assert_eq!(context_of(&second, Some("toolu_2")), Some(None));
    }

    fn only_notifies(text: &str, asked: &str) {
        assert_eq!(text, format!("[de: f] pedido esperando o dono: {asked}. O dono decide no app."));
        assert!(!text.contains("child_answer"), "{text}");
    }

    fn settled_step(row: &SessionRow, kind: Option<&InteractionKind>, t0: Instant) -> QuestionStep {
        let mut w = Watcher::default();
        w.question_step(row, &linked(), kind, t0);
        w.question_step(row, &linked(), kind, t0 + SETTLE)
    }

    #[tokio::test(start_paused = true)]
    async fn a_permission_only_notifies() {
        let row = waiting("p1", "Permitir Bash?", &["Sim", "Não"]);
        let QuestionStep::Send(text) = settled_step(&row, Some(&InteractionKind::Approval), Instant::now()) else { panic!("esperava Send") };
        only_notifies(&text, "Permitir Bash?");
    }

    #[tokio::test(start_paused = true)]
    async fn a_terminal_menu_only_notifies() {
        // "Do you want to proceed?" e a aprovação de plano (`plan:<id>`) são `Menu` no Claude com terminal.
        for id in ["m1", "plan:toolu_1"] {
            let row = waiting(id, "Do you want to proceed?", &["Yes", "No"]);
            let QuestionStep::Send(text) = settled_step(&row, Some(&InteractionKind::Menu), Instant::now()) else { panic!("esperava Send") };
            only_notifies(&text, "Do you want to proceed?");
        }
    }

    /// Tipo ilegível (vínculo ainda por ligar) espera: lido depois, a pergunta vai como pergunta; nunca lido,
    /// vira o aviso ao dono passado `KIND_GRACE`.
    #[tokio::test(start_paused = true)]
    async fn an_unread_kind_waits_before_it_counts_as_a_permission() {
        let (row, t0) = (waiting("x1", "Qual pasta?", &["src"]), Instant::now());
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&row, &linked(), None, t0), QuestionStep::Wait);
        assert_eq!(w.question_step(&row, &linked(), None, t0 + SETTLE), QuestionStep::Wait);
        let QuestionStep::Send(text) = w.question_step(&row, &linked(), Some(&InteractionKind::Question), t0 + SETTLE + Duration::from_secs(2))
            else { panic!("esperava Send") };
        assert!(text.contains("child_answer"), "{text}");
        let mut w = Watcher::default();
        w.question_step(&row, &linked(), None, t0);
        assert_eq!(w.question_step(&row, &linked(), None, t0 + SETTLE + KIND_GRACE - Duration::from_secs(1)), QuestionStep::Wait);
        let QuestionStep::Send(text) = w.question_step(&row, &linked(), None, t0 + SETTLE + KIND_GRACE) else { panic!("esperava Send") };
        only_notifies(&text, "Qual pasta?");
    }

    /// Só a falha passageira do cancelamento mantém a linha do aviso registrada para tentar de novo.
    #[test]
    fn a_transient_cancel_failure_keeps_the_line() {
        assert!(cancel_settled(&Ok(true)) && cancel_settled(&Ok(false)));
        for code in ["busy", "asleep_waking", "runtime_unhealthy", crate::runtime::codex_relaunch::STARTING] {
            assert!(!cancel_settled(&Err(code.into())), "{code}");
        }
        for code in ["unowned", "queue_entry_not_found"] { assert!(cancel_settled(&Err(code.into())), "{code}"); }
    }

    #[tokio::test(start_paused = true)]
    async fn three_notices_per_child_in_ten_minutes() {
        let (mut w, t0) = (Watcher::default(), Instant::now());
        let question = Some(&InteractionKind::Question);
        let send = |w: &mut Watcher, id: &str, at: Instant| {
            let row = waiting(id, "x", &[]);
            w.question_step(&row, &linked(), question, at);
            w.question_step(&row, &linked(), question, at + SETTLE)
        };
        for i in 0..RATE_MAX {
            let at = t0 + Duration::from_secs(60 * i as u64);
            assert!(matches!(send(&mut w, format!("q{i}").as_str(), at), QuestionStep::Send(_)), "{i}");
            w.question_rate.record("f", at + SETTLE);
        }
        assert_eq!(send(&mut w, "q9", t0 + Duration::from_secs(300)), QuestionStep::Limited);
        // As respostas têm limite próprio: o das perguntas não o gasta.
        assert!(w.rate.allow("f", t0 + Duration::from_secs(300)));
        let later = t0 + SETTLE + RATE_WINDOW + Duration::from_secs(60 * RATE_MAX as u64);
        assert!(matches!(send(&mut w, "q10", later), QuestionStep::Send(_)));
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_restart_a_notice_is_not_repeated_but_a_question_is() {
        let t0 = Instant::now();
        let approval = Some(&InteractionKind::Approval);
        // Menu e permissão: o reinício troca o ID, o texto gravado segura o reaviso, com a linha na fila.
        let QuestionStep::Send(text) = settled_step(&waiting("p1", "Permitir Bash?", &[]), approval, t0) else { panic!("esperava Send") };
        let asked = LinkReturn { asked_key: Some(ask_key("p1", approval, &text)), asked_queue_id: Some("row1".into()), ..linked() };
        let reborn = waiting("p2", "Permitir Bash?", &[]);
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&reborn, &asked, approval, t0), QuestionStep::Skip);
        assert_eq!(w.question_step(&reborn, &asked, approval, t0 + SETTLE), QuestionStep::Skip);
        assert_eq!(w.question_step(&reborn, &asked, None, t0 + SETTLE), QuestionStep::Skip);
        // Sem reinício, outro pedido de mesmo texto é outro aviso.
        let mut w = Watcher::default();
        w.notified.insert("f".into(), "p1".into());
        let done = LinkReturn { asked_queue_id: None, ..asked.clone() };
        assert_eq!(w.question_step(&reborn, &done, approval, t0), QuestionStep::Wait);
        assert!(matches!(w.question_step(&reborn, &done, approval, t0 + SETTLE), QuestionStep::Send(_)));
        // A pergunta vai de novo com o ID novo: a linha do aviso antigo sai antes.
        let question = Some(&InteractionKind::Question);
        let asked = LinkReturn { asked_key: Some("q1".into()), asked_queue_id: Some("row1".into()), ..linked() };
        let reborn = waiting("q2", "Qual pasta?", &[]);
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&reborn, &asked, question, t0), QuestionStep::Cancel("row1".into()));
        let cleared = LinkReturn { asked_queue_id: None, ..asked };
        let QuestionStep::Send(text) = w.question_step(&reborn, &cleared, question, t0 + SETTLE) else { panic!("esperava Send") };
        assert!(text.contains("interaction_id q2"), "{text}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_resolved_question_cancels_the_waiting_line() {
        let (mut w, t0) = (Watcher::default(), Instant::now());
        let question = Some(&InteractionKind::Question);
        let queued = LinkReturn { asked_key: Some("q1".into()), asked_queue_id: Some("row1".into()), ..linked() };
        // Ainda aberta: a linha fica.
        assert_eq!(w.question_step(&waiting("q1", "x", &[]), &queued, question, t0), QuestionStep::Skip);
        // Respondida (a filha voltou a trabalhar ou parou): tira a linha se ainda espera.
        let mut working = waiting("q1", "x", &[]);
        working.state = "working".into();
        assert_eq!(w.question_step(&working, &queued, question, t0), QuestionStep::Cancel("row1".into()));
        // Trocada por outra: a do aviso antigo sai antes de avisar a nova.
        assert_eq!(w.question_step(&waiting("q2", "y", &[]), &queued, question, t0 + SETTLE), QuestionStep::Cancel("row1".into()));
        // Linha já tirada (ou entregue sem id): a chave gravada sai com a interação fechada.
        let done = LinkReturn { asked_queue_id: None, ..queued };
        assert_eq!(w.question_step(&working, &done, question, t0), QuestionStep::Forget);
        // Sem chave nem linha: nada, e a vigia esquece a interação.
        w.notified.insert("f".into(), "q1".into());
        assert_eq!(w.question_step(&working, &linked(), question, t0), QuestionStep::Skip);
        assert!(!w.notified.contains_key("f"));
    }

    /// Permissão avisada que fechou: depois de um reinício, outra de mesmo texto é outro aviso.
    #[tokio::test(start_paused = true)]
    async fn a_closed_notice_does_not_hide_the_next_one_with_the_same_text() {
        let (t0, approval) = (Instant::now(), Some(&InteractionKind::Approval));
        let QuestionStep::Send(text) = settled_step(&waiting("p1", "Permitir Bash?", &[]), approval, t0) else { panic!("esperava Send") };
        let asked = LinkReturn { asked_key: Some(ask_key("p1", approval, &text)), ..linked() };
        let mut closed = waiting("p1", "Permitir Bash?", &[]);
        closed.state = "working".into();
        let mut w = Watcher::default();
        w.notified.insert("f".into(), "p1".into());
        assert_eq!(w.question_step(&closed, &asked, approval, t0), QuestionStep::Forget);
        // Vigia nova com a chave ainda gravada: espera o pedido voltar com outro ID antes de soltar a chave.
        let mut fresh = Watcher::default();
        assert_eq!(fresh.question_step(&closed, &asked, approval, t0), QuestionStep::Wait);
        assert_eq!(fresh.question_step(&closed, &asked, approval, t0 + SETTLE), QuestionStep::Forget);
        // A chave saiu do registro: a vigia nova avisa o pedido seguinte de mesmo texto.
        let mut reborn = Watcher::default();
        let next = waiting("p2", "Permitir Bash?", &[]);
        reborn.question_step(&next, &linked(), approval, t0);
        assert!(matches!(reborn.question_step(&next, &linked(), approval, t0 + SETTLE), QuestionStep::Send(_)));
    }

    fn asking(id: &str, call: &str) -> SessionRow {
        let mut row = waiting(id, "Qual pasta?", &["src", "docs"]);
        row.ask_form = Some(serde_json::json!({"interaction_id": id, "tool_use_id": call, "questions": [
            {"header": "h", "question": "Qual pasta?", "options": [{"label": "src"}, {"label": "docs"}]}]}));
        row
    }

    fn notified(id: &str, call: Option<&str>) -> LinkReturn {
        LinkReturn { asked_key: Some(id.into()), asked_call: call.map(str::to_owned), ..linked() }
    }

    /// A mesma chamada avisada com outro ID (reinício do servidor) segue aberta: o pai ouve que é a pergunta de antes, com
    /// o ID novo, e que precisa responder, nunca que não responda. Resposta dele ainda à espera da rota segura o aviso.
    /// Chamada diferente ou aviso gravado sem chamada é pergunta nova.
    #[tokio::test(start_paused = true)]
    async fn the_same_call_with_a_new_id_asks_again_by_the_parent_marks() {
        let (question, t0) = (Some(&InteractionKind::Question), Instant::now());
        let step = |link: &LinkReturn, row: &SessionRow| {
            let mut w = Watcher::default();
            w.question_step(row, link, question, t0);
            w.question_step(row, link, question, t0 + SETTLE)
        };
        let sent = |link: &LinkReturn| match step(link, &asking("q2", "toolu_1")) { QuestionStep::Send(text) => text, other => panic!("esperava Send: {other:?}") };
        let mark = |at: f64, confirmed: bool| ParentAnswer { attempt: "a1".into(), id: "q1".into(), call: Some("toolu_1".into()), at, confirmed };
        let unanswered = sent(&notified("q1", Some("toolu_1")));
        assert!(unanswered.starts_with("[de: f] a mesma pergunta já avisada, ainda aberta, agora com interaction_id q2"), "{unanswered}");
        assert!(unanswered.contains("recado não responde pergunta"), "{unanswered}");
        let not_closed = sent(&LinkReturn { parent_answers: vec![mark(0.0, true)], ..notified("q1", Some("toolu_1")) });
        assert!(not_closed.contains("Sua resposta anterior não a fechou: responda de novo"), "{not_closed}");
        for text in [&unanswered, &not_closed] {
            assert!(!text.contains("não responda de novo"), "{text}");
            assert!(text.contains("child_answer (alvo f, interaction_id q2)") && text.contains("hangar-send --responder f q2 "), "{text}");
            assert!(!text.contains("q1"), "o ID velho não aparece: {text}");
        }
        let pending = LinkReturn { parent_answers: vec![mark(wall_now(), false)], ..notified("q1", Some("toolu_1")) };
        assert_eq!(step(&pending, &asking("q2", "toolu_1")), QuestionStep::Wait, "a resposta ainda à espera da rota");
        for link in [notified("q1", Some("toolu_0")), notified("q1", None)] {
            let fresh = sent(&link);
            assert!(fresh.starts_with("[de: f] pergunta (interaction_id q2): Qual pasta?"), "{fresh}");
        }
    }

    #[test]
    fn the_notice_names_the_relay_source_by_the_call() {
        let text = question_message("f", "q1", &asking("q1", "toolu_1"), Some(&InteractionKind::Question), true, Reask::New, None);
        assert!(text.ends_with("\nSe for perguntar ao dono, use AskUserQuestion com metadata {source: \"hangar-child:toolu_1\"} e leve na \
            pergunta o contexto da filha (o texto dela antes da pergunta e a descrição de cada opção), não só um resumo."), "{text}");
        // Sem a chamada não há como casar o repasse: a linha não sai.
        assert!(!question_message("f", "q1", &waiting("q1", "x", &[]), Some(&InteractionKind::Question), true, Reask::New, None).contains("metadata"));
        // Pai sem `AskUserQuestion` (Codex, Pi, omp, Kimi): a linha não sai.
        assert!(!question_message("f", "q1", &asking("q1", "toolu_1"), Some(&InteractionKind::Question), false, Reask::New, None).contains("metadata"));
        let mut w = Watcher::default();
        let QuestionStep::Send(text) = settled_step(&asking("q1", "toolu_1"), Some(&InteractionKind::Question), Instant::now()) else { panic!("esperava Send") };
        assert!(!text.contains("metadata"), "pai fora de `claude_parents`: {text}");
        w.claude_parents.insert("pai".into());
        w.question_step(&asking("q1", "toolu_1"), &linked(), Some(&InteractionKind::Question), Instant::now());
        let QuestionStep::Send(text) = w.question_step(&asking("q1", "toolu_1"), &linked(), Some(&InteractionKind::Question), Instant::now() + SETTLE)
            else { panic!("esperava Send") };
        assert!(text.contains("hangar-child:toolu_1"), "{text}");
    }

    /// Q1 avisada e Q2 aberta no lugar, sem a linha passar por vazia: a Q1 se resolve antes do aviso da Q2.
    #[tokio::test(start_paused = true)]
    async fn a_question_replaced_by_another_is_resolved_before_the_new_notice() {
        let (t0, question) = (Instant::now(), Some(&InteractionKind::Question));
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&asking("q2", "toolu_2"), &notified("q1", Some("toolu_1")), question, t0), QuestionStep::Closed("toolu_1".into()));
        // A Q1 sem fim lido não segura a Q2 além do `SETTLE`: o aviso dela sai, e a Q1 segue à parte.
        assert!(matches!(w.question_step(&asking("q2", "toolu_2"), &notified("q1", Some("toolu_1")), question, t0 + SETTLE), QuestionStep::Send(_)));
        // Aberta sem chamada conhecida (o plugin ainda não a projetou): não é prova de outra pergunta.
        let mut unknown = asking("q2", "toolu_2");
        unknown.ask_form.as_mut().unwrap().as_object_mut().unwrap().remove("tool_use_id");
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&unknown, &notified("q1", Some("toolu_1")), question, t0), QuestionStep::Wait);
        // A linha do aviso da Q1 ainda na fila sai antes: tirada sem entregar, a chamada some e a Q2 é avisada direto.
        let queued = LinkReturn { asked_queue_id: Some("row1".into()), ..notified("q1", Some("toolu_1")) };
        assert_eq!(w.question_step(&asking("q2", "toolu_2"), &queued, question, t0), QuestionStep::Cancel("row1".into()));
        let unseen = notified("q1", None);
        let mut w = Watcher::default();
        assert_eq!(w.question_step(&asking("q2", "toolu_2"), &unseen, question, t0), QuestionStep::Wait);
        assert!(matches!(w.question_step(&asking("q2", "toolu_2"), &unseen, question, t0 + SETTLE), QuestionStep::Send(_)));
    }

    /// Reabrir troca o `interaction_id`, não a chamada: é a mesma pergunta, avisada de novo com o ID novo e a mesma marca.
    #[tokio::test(start_paused = true)]
    async fn the_same_call_with_a_new_id_continues_the_question() {
        let (t0, question) = (Instant::now(), Some(&InteractionKind::Question));
        let link = notified("q1", Some("toolu_1"));
        let reopened = asking("q2", "toolu_1");
        let mut w = Watcher::default();
        w.claude_parents.insert("pai".into());
        assert_eq!(w.question_step(&reopened, &link, question, t0), QuestionStep::Wait);
        let QuestionStep::Send(text) = w.question_step(&reopened, &link, question, t0 + SETTLE) else { panic!("esperava Send") };
        assert!(text.contains("interaction_id q2") && text.contains("hangar-child:toolu_1"), "{text}");
        // Sumida da linha no meio da reabertura: sem resultado no transcript, não houve fim.
        let open = vec![call("AskUserQuestion", "toolu_1")];
        assert_eq!(closure_of(&open, "toolu_1"), None);
        let mut gone = reopened;
        gone.state = "working".into();
        let mut w = Watcher::default();
        w.notified.insert("f".into(), "q1".into());
        assert_eq!(w.question_step(&gone, &link, question, t0), QuestionStep::Closed("toolu_1".into()));
    }

    /// O aviso que o pai nunca recebeu (recusa de vez) e os de menu e permissão não viram fim contado ao pai.
    #[tokio::test(start_paused = true)]
    async fn a_notice_the_parent_never_got_closes_silently() {
        let (t0, question) = (Instant::now(), Some(&InteractionKind::Question));
        let mut gone = asking("q1", "toolu_1");
        gone.state = "working".into();
        let mut w = Watcher::default();
        w.notified.insert("f".into(), "q1".into());
        assert_eq!(w.question_step(&gone, &notified("q1", None), question, t0), QuestionStep::Forget);
        assert_eq!(w.question_step(&gone, &notified(&format!("{NOTICE_KEY}abc"), None), Some(&InteractionKind::Approval), t0), QuestionStep::Forget);
    }

    fn call(name: &str, id: &str) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolUse, tool_name: Some(name.into()), tool_use_id: Some(id.into()), tool_input: Some(Default::default()), ..Default::default() }
    }

    fn result(id: &str, text: &str) -> ChatEvent {
        ChatEvent { kind: ChatKind::ToolResult, tool_use_id: Some(id.into()), result: Some(text.into()), is_error: Some(false), ..Default::default() }
    }

    #[test]
    fn the_answer_is_the_result_of_the_notified_call_not_of_the_last_question() {
        let first = "User has answered your questions: \"Qual pasta?\"=\"src\".";
        let events = vec![call("AskUserQuestion", "t1"), result("t1", first), ev(ChatKind::UserMsg, "x"),
            call("AskUserQuestion", "t2"), result("t2", "outra")];
        assert_eq!(closure_of(&events, "t1"), Some(Closure::Answer(first.into())));
        assert_eq!(closure_of(&events, "t2"), Some(Closure::Answer("outra".into())));
        let long = "é".repeat(ANSWER_CHARS + 5);
        let Some(Closure::Answer(cut)) = closure_of(&[call("AskUserQuestion", "t"), result("t", &long)], "t") else { panic!("resposta") };
        assert_eq!(cut.chars().count(), ANSWER_CHARS + 1);
        // Item secreto, ou a chamada fora da janela lida: o texto não sai da filha.
        let mut secret = call("request_user_input", "s1");
        secret.tool_input = serde_json::json!({"questions": [{"question": "Senha?", "isSecret": true}]}).as_object().cloned();
        assert_eq!(closure_of(&[secret, result("s1", "hunter2")], "s1"), Some(Closure::Secret));
        assert_eq!(closure_of(&[result("s2", "hunter2")], "s2"), Some(Closure::Secret));
    }

    #[test]
    fn a_refused_escaped_or_interrupted_question_was_not_answered() {
        let refused = |result: ChatEvent| closure_of(&[call("AskUserQuestion", "t1"), result], "t1");
        let mut error = result("t1", "qualquer coisa");
        error.is_error = Some(true);
        assert_eq!(refused(error), Some(Closure::Declined));
        assert_eq!(refused(result("t1", "[Request interrupted by user for tool use]")), Some(Closure::Declined));
        assert_eq!(refused(result("t1", "The user doesn't want to proceed with this tool use.")), Some(Closure::Declined));
        assert_eq!(refused(result("t1", "  ")), Some(Closure::Declined));
        // A mesma frase dentro de uma resposta é resposta.
        let typed = "User has answered your questions: \"Seguir?\"=\"The user doesn't want to proceed with this tool use\".";
        assert_eq!(refused(result("t1", typed)), Some(Closure::Answer(typed.into())));
        assert_eq!(relay_answer_text("f", Some(&Closure::Declined)), "Encerrada na filha f sem resposta. Não repita nem mande à filha.");
        assert_eq!(answered_message("f", "q1", Some(&Closure::Declined)),
            "[de: f] a pergunta (interaction_id q1) foi encerrada na filha sem resposta. Não responda nem repita.");
        assert_eq!(answered_message("f", "q1", Some(&Closure::Secret)),
            "[de: f] a pergunta (interaction_id q1) foi respondida pelo dono na filha (resposta omitida: pergunta secreta). Não responda nem repita.");
    }

    /// A marca do `child_answer` segura a decisão até a rota responder: confirmada, a resposta é do pai; recusada
    /// (`erro_interacao_desatualizada`: o dono respondeu antes na filha), o fim volta a ser contado.
    #[test]
    fn the_parent_mark_holds_the_decision_until_the_route_answers() {
        let mut entry = notified("q1", Some("toolu_1"));
        mark_answering(&mut entry, "q1", "a1", 100.0);
        assert_eq!(entry.parent_answers.iter().map(|m| (m.call.as_deref(), m.confirmed)).collect::<Vec<_>>(), [(Some("toolu_1"), false)]);
        assert_eq!(parent_mark(&entry.parent_answers, "toolu_1", entry.asked_key.as_deref(), 110.0, |_| false), Mark::Pending);
        assert_eq!(parent_mark(&entry.parent_answers, "toolu_1", entry.asked_key.as_deref(), 100.0 + PENDING_ANSWER, |_| false), Mark::None, "rota que nunca respondeu não segura para sempre");
        let mut sent = entry.clone();
        settle_answer(&mut sent, "a1", true);
        assert_eq!(parent_mark(&sent.parent_answers, "toolu_1", sent.asked_key.as_deref(), 100.0 + PENDING_ANSWER * 10.0, |_| false), Mark::Confirmed);
        settle_answer(&mut entry, "a1", false);
        assert_eq!((entry.parent_answers.len(), parent_mark(&entry.parent_answers, "toolu_1", entry.asked_key.as_deref(), 110.0, |_| false)), (0, Mark::None));
        // ID velho de antes da reabertura não marca a pergunta de agora.
        let mut stale = notified("q2", Some("toolu_1"));
        mark_answering(&mut stale, "q1", "a2", 100.0);
        assert_eq!(parent_mark(&stale.parent_answers, "toolu_1", stale.asked_key.as_deref(), 110.0, |_| false), Mark::None);
    }

    /// Uma tentativa posterior recusada não apaga a resposta já confirmada, e cada tentativa só conclui a própria marca.
    #[test]
    fn a_later_refused_attempt_keeps_the_confirmed_answer() {
        let mut entry = notified("q1", Some("toolu_1"));
        mark_answering(&mut entry, "q1", "a1", 100.0);
        settle_answer(&mut entry, "a1", true);
        mark_answering(&mut entry, "q1", "a2", 101.0);
        settle_answer(&mut entry, "a2", false);
        assert_eq!(parent_mark(&entry.parent_answers, "toolu_1", entry.asked_key.as_deref(), 102.0, |_| false), Mark::Confirmed);
        // Tentativa para outra pergunta guarda a própria autoria, sem mexer na anterior.
        let mut other = notified("q1", Some("toolu_1"));
        mark_answering(&mut other, "q1", "a1", 100.0);
        mark_answering(&mut other, "q9", "a9", 100.0);
        settle_answer(&mut other, "a9", true);
        assert_eq!(parent_mark(&other.parent_answers, "toolu_1", other.asked_key.as_deref(), 101.0, |_| false), Mark::Pending, "a confirmação da outra não vale para esta");
        forget_asked(&mut other);
        assert_eq!(other.parent_answers.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["q9"], "só as marcas da resolvida saem");
    }

    /// O pai que responde antes de o aviso estar gravado marca pelo ID, e vale quando o aviso grava esse mesmo ID.
    #[test]
    fn a_mark_made_before_the_notice_is_recorded_still_counts() {
        let mut entry = linked();
        mark_answering(&mut entry, "q1", "a1", 100.0);
        settle_answer(&mut entry, "a1", true);
        assert_eq!(entry.parent_answers[0].call, None);
        Unrecorded { key: "q1".into(), queue: None, call: Some("toolu_1".into()) }.apply(&mut entry);
        assert_eq!(parent_mark(&entry.parent_answers, "toolu_1", entry.asked_key.as_deref(), 101.0, |_| false), Mark::Confirmed);
    }

    #[test]
    fn a_maybe_delivered_answer_keeps_the_mark() {
        let coded = |code: &str| serde_json::json!({"detail": {"code": code}});
        assert!(answer_maybe_sent(200, &serde_json::json!({"ok": true})));
        assert!(answer_maybe_sent(409, &coded("erro_sem_confirmacao_resposta")));
        assert!(answer_maybe_sent(502, &coded("erro_envio_falhou")));
        assert!(answer_maybe_sent(409, &coded("erro_drive_fallback_falhou")), "texto da reserva sem confirmação pode ter saído");
        assert!(!answer_maybe_sent(409, &coded("erro_resposta_nao_entregue")));
        assert!(!answer_maybe_sent(409, &coded("erro_interacao_desatualizada")));
        assert!(!answer_maybe_sent(503, &coded("runtime_unhealthy")));
        // Falha depois da escrita (ou sem código) pode ter respondido: a marca fica.
        assert!(answer_maybe_sent(500, &serde_json::Value::Null));
        assert!(answer_maybe_sent(503, &coded("erro_codex_resposta_envio")));
        assert!(!answer_maybe_sent(422, &coded("qualquer")), "corpo recusado antes da escrita");
    }

    /// O pai que é filha ligada de outro: a resposta que o servidor dá na pergunta de repasse dele é marcada como
    /// do pai, e o avô não a ouve como resposta do dono.
    #[tokio::test(start_paused = true)]
    async fn the_server_answer_to_a_relay_question_is_not_an_owner_answer_upstream() {
        // O registro do pai como filha do avô: a pergunta de repasse dele foi avisada ao avô.
        let mut as_child = notified("pq1", Some("toolu_p"));
        mark_answering(&mut as_child, "pq1", "a1", 100.0);
        settle_answer(&mut as_child, "a1", true);
        let mut answered = asking("pq1", "toolu_p");
        answered.state = "working".into();
        let mut w = Watcher::default();
        w.notified.insert("f".into(), "pq1".into());
        assert_eq!(w.question_step(&answered, &as_child, Some(&InteractionKind::Question), Instant::now()), QuestionStep::Closed("toolu_p".into()));
        assert_eq!(parent_mark(&as_child.parent_answers, "toolu_p", as_child.asked_key.as_deref(), 200.0, |_| false), Mark::Confirmed, "o fechamento solta o registro sem contar ao avô");
    }

    fn parent(form: serde_json::Value) -> SessionRow {
        serde_json::from_value(serde_json::json!({"name": "pai", "provider": "claude", "state": "awaiting_input", "ask_form": form})).unwrap()
    }

    /// O pai parado na pergunta que repassa a da filha recebe a resposta nela, pelo ID publicado e em texto livre.
    #[test]
    fn the_relay_question_of_the_parent_is_found_by_its_source_and_answered_in_free_text() {
        let form = serde_json::json!({"interaction_id": "pq1", "source": "hangar-child:toolu_1", "questions": [
            {"header": "h", "question": "Qual pasta?", "options": [{"label": "src"}, {"label": "docs"}]}]});
        let (id, found) = relay_question(&parent(form.clone()), "hangar-child:toolu_1").expect("pergunta de repasse");
        assert_eq!(id, "pq1");
        let text = relay_answer_text("f", Some(&Closure::Answer("\"Qual pasta?\"=\"src\".".into())));
        assert_eq!(text, "Respondida pelo dono na filha f: \"Qual pasta?\"=\"src\". Não repita nem mande à filha.");
        let body = free_text_body(&found, &id, &text);
        assert_eq!(body, serde_json::json!({"interaction_id": "pq1", "answers": [{"kind": "text", "value": text, "type_index": 2}]}));
        let parsed = crate::session_write::answer::parse_body(&axum::body::Bytes::from(body.to_string())).expect("corpo do /answer");
        assert_eq!(parsed.answers_json()[0]["value"], serde_json::json!(text));
        assert!(relay_question(&parent(form.clone()), "hangar-child:toolu_2").is_none());
        let mut unmarked = form.clone();
        unmarked.as_object_mut().unwrap().remove("source");
        assert!(relay_question(&parent(unmarked), "hangar-child:toolu_1").is_none());
        let mut idle = parent(form);
        idle.state = "idle".into();
        assert!(relay_question(&idle, "hangar-child:toolu_1").is_none(), "pergunta já fechada no pai");
        assert_eq!(relay_answer_text("f", Some(&Closure::Secret)),
            "Respondida pelo dono na filha f (resposta omitida: pergunta secreta). Não repita nem mande à filha.");
        assert_eq!(plain("a\u{1b}b\nc\td\re"), "a b\nc\td e");
        assert_eq!(answered_message("f", "q1", Some(&Closure::Answer("src.".into()))),
            "[de: f] a pergunta (interaction_id q1) foi respondida pelo dono na filha: src. Não responda nem repita.");
    }

    /// Múltipla escolha pelas teclas do terminal não tem prova de que o texto livre entra: vai o recado.
    #[test]
    fn free_text_goes_to_the_relay_only_where_the_route_takes_it() {
        let multi = serde_json::json!({"questions": [{"question": "Quais?", "multiSelect": true, "options": [{"label": "a"}]}]});
        let single = serde_json::json!({"questions": [{"question": "Qual?", "multiSelect": false, "options": [{"label": "a"}]}]});
        assert!(relay_typable(&multi, true, false), "sem terminal");
        assert!(relay_typable(&multi, false, true), "pelo plugin");
        assert!(!relay_typable(&multi, false, false), "pelas teclas");
        assert!(relay_typable(&single, false, false));
    }

    #[test]
    fn answer_is_cut() {
        assert_eq!(message("f", "oi", "k1"), "[de: f] oi");
        let long = "é".repeat(MAX_CHARS + 5);
        let cut = message("f", &long, "k1");
        assert!(cut.starts_with(&format!("[de: f] {}", "é".repeat(MAX_CHARS))));
        assert!(cut.ends_with("(cortado; o resto pela tool child_status, offset 8000, answer_key k1)"), "{cut}");
    }

    #[test]
    fn user_request_ignores_auto_continue_after_inline_dossier() {
        let event = ChatEvent {
            kind: ChatKind::UserMsg,
            text: Some(format!(
                "<hangar-handoff-context from=\"claude\" transfer_id=\"t1\">\nResumo.\n</hangar-handoff-context>\n\n{}",
                hangar_auto_continue::text::LIMIT
            )),
            ..ChatEvent::default()
        };
        assert!(!user_request(&event), "dossiê inline + CONTINUE não é pedido humano");
    }

    #[test]
    fn coordination_beta_marks_child_channel_and_blocks_nested_internal_turns() {
        assert_eq!(message_for("f", "ok", "k1", true), "[de: f] [filha] ok");
        assert!(not_returned_for("f", "motivo", true).starts_with("[de: f] [filha] "));
        assert!(answered_message_for("f", "q1", Some(&Closure::Declined), true).starts_with("[de: f] [filha] "));
        let q = question_message_for("f", "q1", &asking("q1", "toolu_1"), Some(&InteractionKind::Question), true, Reask::New, None, true);
        assert!(q.starts_with("[de: f] [filha] pergunta"));
        assert!(q.contains("Confira primeiro seu próprio contexto"));

        // Coordenadora aninhada (avô → pai → neta): turno 1 `[coord-interno]` não volta ao avô,
        // e no turno 2 após `[de: neta] [filha]` a resposta final verificada volta normalmente.
        let beta_check = Check { coordination_beta: true, ..check() };
        let nested = turn(vec![
            ev(ChatKind::UserMsg, &hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)),
            ev(ChatKind::AssistantMsg, "[coord-interno] aguardando neta"),
        ], true);
        assert_eq!(decide(&beta_check, &nested), Err(Refusal::InternalTurn));
        // Com Beta desligado, não suprime `[coord-interno]`.
        assert!(decide(&check(), &nested).is_ok());

        let nested_final = turn(vec![
            ev(ChatKind::UserMsg, &hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)),
            ev(ChatKind::AssistantMsg, "[coord-interno] aguardando neta"),
            ev(ChatKind::UserMsg, "[de: neta] [filha] Alterado em src/a.rs:10"),
            ev(ChatKind::AssistantMsg, "Conferido em src/a.rs:10, tudo pronto."),
        ], true);
        assert_eq!(
            decide(&beta_check, &nested_final).map(|(a, _)| a),
            Ok("Conferido em src/a.rs:10, tudo pronto.")
        );

        // Prompt inicial com CHILD_VERIFIED ainda é reconhecido em asked_by_parent.
        let verified_done = turn(vec![
            ev(ChatKind::UserMsg, &hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)),
            ev(ChatKind::AssistantMsg, "Conferido em src/a.rs:10"),
        ], false);
        assert!(decide(&beta_check, &verified_done).is_ok());

        // Narração pré-ferramenta seguida de ferramenta antes do retorno da neta NÃO bloqueia a entrega ao avô.
        let nested_with_pretool_narration = turn(vec![
            ev(ChatKind::UserMsg, &hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)),
            ev(ChatKind::AssistantMsg, "Vou abrir a neta para conferir."),
            ev(ChatKind::ToolUse, "new_session"),
            ev(ChatKind::ToolResult, "ok"),
            ev(ChatKind::AssistantMsg, "[coord-interno] aguardando neta"),
            ev(ChatKind::UserMsg, "[de: neta] [filha] Alterado em src/a.rs:10"),
            ev(ChatKind::AssistantMsg, "Conferido em src/a.rs:10, tudo pronto."),
        ], true);
        assert_eq!(
            decide(&beta_check, &nested_with_pretool_narration).map(|(a, _)| a),
            Ok("Conferido em src/a.rs:10, tudo pronto.")
        );

        // Depois de o pedido do pai já ter recebido resposta final, um recado posterior de neta não devolve nova resposta ao pai.
        let post_completion_grandchild = turn(vec![
            ev(ChatKind::UserMsg, &hangar_delegation::guidance::with_child_prefix_for("pai", "faz X", true)),
            ev(ChatKind::AssistantMsg, "Conferido em src/a.rs:10, tudo pronto."),
            ev(ChatKind::UserMsg, "[de: neta] [filha-recado] lembrei de um detalhe"),
            ev(ChatKind::AssistantMsg, "Entendido, vou anotar aqui."),
        ], true);
        assert_eq!(decide(&beta_check, &post_completion_grandchild), Err(Refusal::NotAsked));
    }

    fn at(kind: ChatKind, text: &str, ts: f64) -> ChatEvent { ChatEvent { ts: Some(NOW - ts), id: format!("{text}@{ts}"), ..ev(kind, text) } }

    /// O aviso como o histórico o traz: a hora em que entrou na fila e, quando a sessão o recebe, a entrega.
    fn task(id: &str, ts: f64) -> ChatEvent { ChatEvent { id: format!("{id}@{ts}"), result: Some("task-notification".into()), ..at(ChatKind::ToolResult, "", ts) } }

    fn beta(link: LinkReturn) -> Check<'static> { Check { coordination_beta: true, link: Some(link), ..check() } }

    fn fresh() -> LinkReturn { LinkReturn { linked_at: NOW - 600.0, ..LinkReturn::default() } }

    /// Um pedido do pai, a resposta `first`, o aviso que acorda a filha e um turno que acaba em `last`.
    fn overrun(first: &str, last: &str) -> Vec<ChatEvent> {
        vec![
            at(ChatKind::UserMsg, "[de: pai] acompanhe o PR", 500.0), at(ChatKind::AssistantMsg, first, 400.0),
            task("queued-task:m", 392.0), task("u1", 392.0),
            at(ChatKind::AssistantMsg, "Confiro a rodada.", 391.0), at(ChatKind::ToolUse, "", 390.0), at(ChatKind::ToolResult, "", 389.0),
            at(ChatKind::AssistantMsg, last, 60.0),
        ]
    }

    #[test]
    fn a_result_covered_by_an_internal_turn_still_returns_once() {
        let mut events = overrun("O PR entrou na main.", "[coord-interno] Em andamento.");
        events.extend([task("u2", 50.0), at(ChatKind::AssistantMsg, "[coord-interno] Sigo esperando.", 40.0)]);
        let done = turn(events.clone(), true);
        let (answer, key) = decide(&beta(fresh()), &done).unwrap();
        assert_eq!(answer, "O PR entrou na main.");

        let by_key = LinkReturn { returned_key: Some(key.clone()), returned_at: Some(NOW - 40.0), ..fresh() };
        assert_eq!(reply_key(covered(Some(&by_key), &events).unwrap()), key, "o `child_status` pagina a que voltou");
        assert_eq!(decide(&beta(by_key), &done), Err(Refusal::AlreadyReturned));
        let later = LinkReturn { returned_key: Some("outra".into()), returned_at: Some(NOW - 390.0), ..fresh() };
        assert_eq!(decide(&beta(later), &done), Err(Refusal::InternalTurn), "uma de depois já voltou");

        // Um pedido novo do pai fecha a conta do anterior.
        events.insert(8, at(ChatKind::UserMsg, "[de: pai] e a build?", 55.0));
        assert_eq!(decide(&beta(fresh()), &turn(events, true)), Err(Refusal::InternalTurn));
    }

    #[test]
    fn a_line_from_the_middle_of_a_turn_is_not_a_covered_result() {
        // A tarefa acaba entre a fala e a ferramenta da mesma mensagem, e só é entregue depois da ferramenta.
        let mid = vec![
            at(ChatKind::UserMsg, "[de: pai] revise", 500.0), at(ChatKind::AssistantMsg, "Achados reais. Corrijo os dois.", 400.0),
            task("queued-task:m", 399.0), at(ChatKind::ToolUse, "", 398.0), at(ChatKind::ToolResult, "", 397.0), task("a1", 397.0),
            at(ChatKind::AssistantMsg, "[coord-interno] Espero a revisão.", 60.0),
        ];
        assert_eq!(decide(&beta(fresh()), &turn(mid, true)), Err(Refusal::InternalTurn));
    }

    #[test]
    fn only_a_result_that_still_holds_comes_out_from_under_an_internal_turn() {
        let internal = "[coord-interno] Em andamento.";
        for (first, last, why) in [
            ("[coord-interno] Ainda não acabou.", internal, "nenhuma encoberta"),
            ("Os testes estão rodando; aviso quando acabarem.", internal, "era só andamento"),
            ("Rodada disparada pelo CI ainda não terminou. Confiro o log e publico.", internal, "era andamento e o passo seguinte"),
            ("Aguardo a build da v4.0.24. Quando ela passar, mesclo.", internal, "o ponto da versão não acaba a frase"),
            ("Tudo pronto.", "[coord-interno] A build falhou, corrijo.", "a filha viu o contrário"),
        ] {
            assert_eq!(decide(&beta(fresh()), &turn(overrun(first, last), true)), Err(Refusal::InternalTurn), "{why}");
        }
        // Andamento que também pergunta precisa chegar, e a entrega que só cita um andamento no meio também.
        for kept in [
            "A build está em andamento. Posso abrir o PR do teste?", "O plugin está no ar.\nCorreção com o review rodando: um push só.\nFaltou provar no Codex.",
            "PR aberto e testes passaram. O CI está rodando.", "Os testes passaram. Ainda rodando o CI.", "A rota devolve as duas escalas. Falta o juiz para publicar.",
            "PR aberto com os testes verdes, aguardando a revisão.", "Corrigi o parser, publiquei o pacote e sigo para a próxima tarefa.",
        ] {
            assert_eq!(decide(&beta(fresh()), &turn(overrun(kept, internal), true)).map(|(text, _)| text), Ok(kept));
        }
        // A falha contada numa nota do meio vale, mesmo com a última já tranquila; a que já voltou segue paginável.
        let mut events = overrun("Tudo pronto.", "[coord-interno] A build falhou, corrijo.");
        events.extend([task("u2", 50.0), at(ChatKind::AssistantMsg, "[coord-interno] Correção em revisão.", 40.0)]);
        let returned = LinkReturn { returned_key: Some("Tudo pronto.@400".into()), returned_at: Some(NOW - 400.0), ..fresh() };
        assert!(covered(Some(&returned), &events).is_some());
        assert_eq!(decide(&beta(fresh()), &turn(events, true)), Err(Refusal::InternalTurn));

        // Também vale a contada entre ferramentas, com ou sem a marca, e o turno acabando tranquilo.
        for middle in ["[coord-interno] A build falhou, corrijo.", "O teste falhou no CI. Leio o log."] {
            let mut events = overrun("Tudo pronto.", "[coord-interno] Em revisão.");
            events[4] = at(ChatKind::AssistantMsg, middle, 391.0);
            assert_eq!(decide(&beta(fresh()), &turn(events, true)), Err(Refusal::InternalTurn), "{middle}");
        }

        // A pergunta que a filha responde sozinha, com a ferramenta logo depois, não desmente nada.
        let mut events = overrun("O PR entrou na main.", internal);
        events[4] = at(ChatKind::AssistantMsg, "Foi o meu PR? Confiro.", 391.0);
        assert_eq!(decide(&beta(fresh()), &turn(events, true)).map(|(text, _)| text), Ok("O PR entrou na main."));

        // O erro de API não esconde a de antes dele.
        let mut events = overrun("O PR entrou na main.", "API Error: 529");
        events.extend([task("u2", 50.0), at(ChatKind::AssistantMsg, internal, 40.0)]);
        assert_eq!(decide(&beta(fresh()), &turn(events, true)).map(|(text, _)| text), Ok("O PR entrou na main."));
    }

    #[test]
    fn a_reply_to_the_held_notices_is_not_a_covered_result() {
        let returned = LinkReturn { returned_key: Some("O PR entrou na main.@400".into()), returned_at: Some(NOW - 400.0), ..fresh() };
        let events = vec![
            at(ChatKind::UserMsg, "[de: pai] acompanhe o PR", 500.0), at(ChatKind::AssistantMsg, "O PR entrou na main.", 400.0),
            at(ChatKind::UserMsg, "[painel: avisos guardados] A outra filha terminou.", 200.0), at(ChatKind::AssistantMsg, "Nada a fazer, encerro.", 190.0),
            task("u1", 100.0), at(ChatKind::AssistantMsg, "[coord-interno] Vigia encerrada.", 60.0),
        ];
        assert_eq!(decide(&beta(returned), &turn(events, true)), Err(Refusal::AlreadyReturned));
    }
}
