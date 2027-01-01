//! Assistente: a conversa com o assistente proativo da máquina dona (a que tem ele ligado). O botão da barra de cima
//! abre esta página, achada perguntando `GET /api/assistant` a cada máquina própria. Ela é a tela de conversa de uma
//! sessão, com as mesmas peças: cabeçalho, texto do agente, bolha do dono, faixa recolhível do grupo (aqui, as rodadas
//! sem novidade), cartão de pedido (tarefas e ações), compositor e rodapé. A contagem do botão vem do evento
//! `assistant` da lista de cada máquina.
use super::*;
use super::costs::page_frame;
#[path = "assistant_cards.rs"]
mod cards;
#[path = "assistant_board/mod.rs"]
mod board;
#[path = "assistant_done.rs"]
mod done;
#[path = "assistant_feed.rs"]
mod feed;
#[path = "assistant_help.rs"]
mod help;
#[path = "assistant_inbox.rs"]
mod inbox;
#[path = "assistant_mark.rs"]
mod mark;
#[path = "assistant_onboarding.rs"]
mod onboarding;
#[path = "assistant_pending.rs"]
mod pending;
#[path = "assistant_suggestion.rs"]
mod suggestion;
#[path = "assistant_round.rs"]
mod round_steps;
// A página Configurações › Assistente: mora com as Configurações, mas é deste módulo, dono do estado.
#[path = "settings/assistant_page.rs"]
mod page;
pub(crate) use page::{engine_chip, engine_row};
pub(crate) use page::{radio_dot, tag};
pub(crate) use board::{CharacterFace, Weight as BoardWeight, board_item, mix_colors, page_button, piece_card, speech};
use feed::{Block, cited_ids, split_cited, summary_frame};
use mark::{AssistantMark, MarkMode};
use std::time::Instant;
use super::device::Remote;
use chrono::{Local, NaiveTime};
use gpui_kit::base::AccordionTrigger;
use hangar_api::assistant::{CARDS_INBOX_API, Card, CardBody, CardState, DismissReason, ListEvent, MAX_ATTACHMENTS, MENTIONS_API, Message, MessageKind, Pending, Round, SessionMention, Settings, Status, owner_key};
use serde::Deserialize;
use std::rc::Rc;

const TIMEOUT: u64 = 15;
/// O Aprovar da resposta pelo WhatsApp só volta com o desfecho do envio, em até 90 s no servidor.
const APPROVE_TIMEOUT: u64 = 100;
const PAGE: &str = "200";
/// Abaixo desta largura o cabeçalho não cabe com o nome dos botões.
const HEADER_LABELS: f32 = 900.;
/// As esperas (em segundos) até perguntar de novo à máquina que não respondeu; depois delas, `RETRY_STEADY`.
const RETRY_WAITS: [u64; 3] = [3, 10, 30];
const RETRY_STEADY: u64 = 60;
/// Falhas seguidas até o último estado bom deixar de valer (uns 5 minutos com as esperas acima): com a máquina desligada
/// de vez, o Assistente precisa poder ligar em outra.
const SILENT_LIMIT: usize = 8;
/// Os modelos que a rodada aceita, com o nome mostrado.
const MODELS: [(&str, &str); 3] = [("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku")];

/// A resposta de `GET /api/assistant` de uma máquina.
enum Probe {
    Loading,
    /// Servidor sem o recurso (404): conta como desligado.
    Absent,
    /// Sem resposta útil, com o motivo que a tela mostra.
    Failed(String),
    Ready(Status),
}

impl Probe {
    fn ready(&self) -> Option<&Status> { match self { Self::Ready(status) => Some(status), _ => None } }
}

/// O que uma pergunta a uma máquina deu.
enum Answer {
    Ready(Status, SettingsCapabilities),
    /// Servidor sem o recurso (404).
    Absent,
    /// Acesso recusado: só outro login resolve, e repetir a pergunta não muda a resposta.
    Refused(String),
    /// Caiu, demorou ou veio ilegível: pode passar sozinho. `reason` vai à tela; `detail`, ao diário.
    Silent { reason: String, detail: String },
}

impl Answer {
    fn read(result: Result<Value, Failure>) -> Self {
        let value = match result {
            Ok(value) => value,
            Err(error) => return match error.status {
                Some(404) => Self::Absent,
                Some(401 | 403 | 410) => Self::Refused(Hangar::assistant_failure(&error)),
                status => Self::Silent { reason: Hangar::assistant_failure(&error), detail: format!("status={status:?} {}", error.detail) },
            },
        };
        let capabilities = SettingsCapabilities::from_status_json(&value);
        match serde_json::from_value::<Status>(value) {
            Ok(status) => Self::Ready(status, capabilities),
            Err(error) => Self::Silent { reason: tr("assistant_err_version"), detail: format!("unreadable: {error}") },
        }
    }
}

/// A espera antes da próxima pergunta, depois de `attempt` repetições sem resposta.
fn retry_wait(attempt: usize) -> Duration { Duration::from_secs(RETRY_WAITS.get(attempt).copied().unwrap_or(RETRY_STEADY)) }

/// Recursos que `GET /api/assistant` já anunciou no JSON de `settings`, usados quando `GET /api/client-api`
/// ainda não respondeu ou falhou (como o app mobile faz).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SettingsCapabilities {
    engines: bool,
    effort: bool,
    quota_ceiling: bool,
    watched_channels: bool,
    watch_owed: bool,
}

impl SettingsCapabilities {
    fn from_status_json(value: &Value) -> Self {
        let Some(settings) = value.get("settings").and_then(Value::as_object) else {
            return Self::default();
        };
        Self {
            engines: settings.contains_key("engines"),
            effort: settings.contains_key("effort"),
            quota_ceiling: settings.contains_key("quota_ceiling_pct"),
            watched_channels: settings.contains_key("watched_channels"),
            watch_owed: settings.contains_key("watch_owed"),
        }
    }
}

struct Machine {
    key: String,
    label: String,
    api: Api,
    status: Probe,
    /// Por que a última pergunta ficou sem resposta, com `status` ainda no último estado bom.
    failure: Option<String>,
    /// Perguntas seguidas sem resposta.
    misses: usize,
    /// A próxima pergunta marcada para ela; largar a tarefa cancela a espera.
    retry: Option<Task<()>>,
    /// A API do servidor dela (`GET /api/client-api`); `None` enquanto não se sabe.
    api_level: Option<u32>,
    /// Campos presentes no último `GET /api/assistant`, para não esconder cartões se `client-api` falhar.
    capabilities: SettingsCapabilities,
}

impl Machine {
    /// Guarda a resposta e diz se vale perguntar de novo. Falha passageira não apaga o último estado bom; quem o troca é
    /// uma resposta explícita (desligado, sem o recurso, acesso recusado) ou `SILENT_LIMIT` falhas seguidas.
    fn take_answer(&mut self, answer: Answer) -> bool {
        (self.failure, self.retry) = (None, None);
        self.misses = if matches!(answer, Answer::Silent { .. }) { self.misses + 1 } else { 0 };
        match answer {
            Answer::Ready(status, capabilities) => (self.status, self.capabilities) = (Probe::Ready(status), capabilities),
            Answer::Absent => self.status = Probe::Absent,
            Answer::Refused(reason) => self.status = Probe::Failed(reason),
            Answer::Silent { reason, .. } => {
                if self.status.ready().is_some() && self.misses < SILENT_LIMIT { self.failure = Some(reason) } else { self.status = Probe::Failed(reason) }
                return true;
            }
        }
        false
    }

    /// O aviso de que o que aparece dela é o último estado, com o motivo; `None` se a última pergunta teve resposta.
    fn silence(&self) -> Option<String> {
        self.failure.as_ref().map(|reason| tr("assistant_err_status_stale").replace("{maquina}", &with_reason(&self.label, reason)))
    }

    fn supports_engines(&self) -> Option<bool> {
        if let Some(level) = self.api_level {
            return Some(level >= hangar_api::assistant::ENGINES_API);
        }
        self.capabilities.engines.then_some(true)
    }

    fn supports_effort(&self) -> bool {
        self.api_level.map_or(self.capabilities.effort, |level| level >= hangar_api::assistant::EFFORT_API)
    }

    fn supports_quota(&self) -> bool {
        self.api_level.map_or(self.capabilities.quota_ceiling, |level| level >= hangar_api::assistant::QUOTA_API)
    }

    fn supports_watched_channels(&self) -> bool {
        self.api_level.map_or(self.capabilities.watched_channels, |level| level >= hangar_api::assistant::WATCHED_API)
    }

    fn supports_owed(&self) -> bool {
        self.api_level.map_or(self.capabilities.watch_owed, |level| level >= hangar_api::assistant::OWED_API)
    }

    /// Piso mínimo de API comprovado pelos campos presentes no JSON de `GET /api/assistant` quando
    /// `GET /api/client-api` ainda não respondeu. Todos os campos checados nasceram após `PATCH_API` (48),
    /// evitando reenvio do corpo inteiro em cache que poderia sobrescrever edições de outro aparelho.
    fn effective_api_level(&self) -> Option<u32> {
        if let Some(level) = self.api_level {
            return Some(level);
        }
        let c = self.capabilities;
        [
            c.effort.then_some(hangar_api::assistant::EFFORT_API),
            c.engines.then_some(hangar_api::assistant::ENGINES_API),
            c.watched_channels.then_some(hangar_api::assistant::WATCHED_API),
            c.quota_ceiling.then_some(hangar_api::assistant::QUOTA_API),
        ].into_iter().flatten().max()
    }
}

/// Escolhe a dona entre as máquinas prontas. Enquanto outras máquinas ainda respondem:
/// - se a dona atual ainda está pendente ou segue ativa, mantém a escolha para não trocar e apagar a conversa;
/// - se ainda não há dona (ou a antiga acabou de desligar), adota já uma máquina pronta com Assistente ativo,
///   evitando esperar peers offline darem timeout com a tela travada em "Desligado".
/// A calada segue dona pelo último estado, mas perde para outra ligada que respondeu: ele pode ter mudado de máquina.
fn resolve_owner(machines: &[Machine], current: Option<&str>, pending: &HashSet<String>) -> Option<String> {
    let has_pending = !pending.is_empty();
    let keep_current = has_pending && current.is_some_and(|key| {
        pending.contains(key)
            || machines.iter().find(|m| m.key == key).and_then(|m| m.status.ready()).is_some_and(|s| s.settings.active())
    });
    if keep_current {
        return current.map(str::to_owned);
    }
    machines.iter()
        .filter_map(|m| m.status.ready().filter(|s| s.settings.active()).map(|s| (m.failure.is_some(), owner_key(&s.settings, &s.machine), &m.key)))
        .min()
        .map(|(_, _, key)| key.clone())
}

#[derive(Default)]
pub(super) struct Assistant {
    pub(super) open: bool,
    /// A conversa aberta (máquina e nome) quando a página abriu: abrir outra fecha a página.
    selected: Option<(String, String)>,
    seq: u64,
    machines: Vec<Machine>,
    /// Máquinas sem a resposta da última pergunta: até ela chegar, vale a anterior (reabrir não volta ao "Carregando").
    pub(super) pending: HashSet<String>,
    /// A máquina dona (`key`).
    pub(super) owner: Option<String>,
    messages: Remote<Rc<Vec<Message>>>,
    /// A última mensagem lida do servidor: o evento pede só o que veio depois dela. A enviada daqui não conta.
    cursor: Option<String>,
    feed: Option<Rc<FeedCache>>,
    /// Chamadas das rodadas sem novidade já pedidas: `Ok(None)` é rodada apagada (404).
    rounds: HashMap<String, Remote<Option<Round>>>,
    /// Faixas de rodadas sem novidade abertas, pela primeira mensagem de cada uma.
    quiet_open: HashSet<String>,
    /// Rodadas com os "Detalhes técnicos" abertos, pelo id da rodada.
    round_tech_open: HashSet<String>,
    /// O markdown de cada mensagem, refeito só quando o texto muda.
    texts: HashMap<String, (String, Entity<TextViewState>)>,
    /// Ações em voo: id do cartão, `send`, `run`, `enable` ou `note:<id>`.
    busy: HashSet<String>,
    card_errors: HashMap<String, String>,
    /// A falha da última ação da página (mandar, rodar, ligar).
    pub(super) notice: Option<Notice>,
    pub(super) input: Option<Entity<TextareaState>>,
    _input_events: Option<Subscription>,
    _input_observe: Option<Subscription>,
    pub(super) mention: super::mention::AssistantMention,
    scroll: ScrollHandle,
    /// Cartões abertos por máquina, do evento `assistant`.
    open_cards: HashMap<String, usize>,
    /// Cartões e pendências ainda não vistos por máquina (`None` em servidor antigo → cai em `open_cards`).
    unseen_cards: HashMap<String, Option<usize>>,
    /// Revisão monotônica dos eventos `assistant`: resposta atrasada de `/seen` não sobrescreve evento mais novo.
    cards_event_gen: u64,
    /// Evita empilhar várias tentativas silenciosas paralelas de `/seen` após erro recuperável.
    seen_retry_armed: bool,
    /// Painel lateral de cartões abertos (lista, seleção, ignorar em lote e Desfazer).
    pub(super) cards_inbox: cards::CardsInbox,
    /// "Esperando você": as pendências abertas da dona e os envios que ainda dá para desfazer.
    pub(super) inbox: inbox::Inbox,
    /// O quadro: a aparência que a pessoa escolheu e as peças.
    pub(super) board: board::Board,
    /// O que espera o dono por máquina, do evento (`None` em servidor antigo → vale `open_cards`).
    inbox_counts: HashMap<String, Option<usize>>,
    /// O estado da página Configurações › Assistente.
    page: page::PageUi,
    /// Cartão novo chegou: o número dele (a animação do botão recomeça a cada um) e quando.
    pub(super) ping: Option<(u64, Instant)>,
    /// Cartões citados abertos por inteiro embaixo do link, pela mensagem e posição.
    cited_open: HashSet<String>,
    /// Atraso da entrada de cada mensagem (ms): as que chegam juntas entram uma de cada vez.
    arrival: HashMap<String, u64>,
    /// Mensagens que chegaram com a conversa rolada para cima.
    unseen: usize,
    /// A conversa estava no fim no último desenho.
    at_bottom: bool,
    /// A abertura já apareceu nesta execução.
    onboarding_shown: bool,
    /// O Beta da máquina do Assistente (ou da ativa, sem nenhuma) na última descoberta: desligado, nada dele aparece.
    pub(super) beta: bool,
    /// A conexão e o número de máquinas da última descoberta: mudou, pergunta de novo.
    checked: Option<(u64, usize)>,
    /// A dona mudou com um lote de anexos em voo: o que ele subiu está no cofre da anterior.
    uploads_elsewhere: bool,
    /// As pendências que as mensagens lidas mostram, pelo id, no estado da última leitura.
    pendings: HashMap<String, Pending>,
    /// A releitura das pendências mais nova: a resposta de uma anterior não desfaz o que veio depois.
    pendings_seq: u64,
    /// A versão das pendências da dona no último evento e a das mostradas: diferentes, as mostradas são relidas.
    pendings_rev: Option<u64>,
    pendings_read_rev: Option<u64>,
    /// O que a rodada da dona lê agora (`ListEvent::reading`): o "lendo …" da conversa e da página.
    pub(super) reading: Option<String>,
    /// O "Dispensar" aberto, pela linha (`<mensagem>#p:<pendência>`).
    pending_menu: Option<String>,
    /// O rascunho de resposta em edição: o cartão e o campo.
    reply_edit: Option<(String, Entity<TextareaState>)>,
    /// O título em edição junto do rascunho, no cartão que tem um (a PM do Help).
    reply_title: Option<Entity<gpui_kit::component::input::InputState>>,
    /// Mensagens com a lista do "Deixei de fora" aberta.
    filtered_open: HashSet<String>,
    /// Os cartões de sugestão: a frase trocada, o menu aberto, as listas por máquina e o descarte com Desfazer.
    pub(super) suggest: suggestion::Suggest,
}

/// O aviso da página. `restore`: o cartão cujo Desfazer falhou e o mostrou; o aviso de outra origem com o mesmo texto não
/// é dele, e a restauração que termina não o apaga.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Notice { text: String, restore: Option<String> }

impl From<String> for Notice {
    fn from(text: String) -> Self { Self { text, restore: None } }
}

/// O que o desenho da conversa tira da lista, refeito só quando ela muda.
struct FeedCache {
    /// A lista de onde saiu: outra (`Rc::ptr_eq`), refaz.
    list: Rc<Vec<Message>>,
    /// A posição na lista da mensagem de cada cartão.
    cards: HashMap<String, usize>,
    /// Cartão citado por alguma mensagem não aparece de novo solto.
    cited: HashSet<String>,
    /// O texto das mensagens que não são do dono, cortado nos cartões citados.
    blocks: HashMap<String, Vec<Block>>,
    /// A pendência ligada a cada cartão de tarefa (`Pending::task_card`): a fonte do cartão de sugestão. As pendências
    /// que chegam derrubam o cache.
    tasks: HashMap<String, String>,
}

impl FeedCache {
    fn new(list: Rc<Vec<Message>>, pendings: &HashMap<String, Pending>) -> Self {
        let cards = list.iter().enumerate().filter_map(|(n, m)| m.card.as_ref().map(|c| (c.id.clone(), n))).collect();
        let others = || list.iter().filter(|m| m.kind != MessageKind::Owner);
        let cited = others().flat_map(|m| cited_ids(&m.text)).collect();
        let blocks = others().filter(|m| !m.text.trim().is_empty()).map(|m| (m.id.clone(), split_cited(&m.text))).collect();
        let tasks = pendings.values().filter_map(|p| p.task_card.clone().map(|card| (card, p.id.clone()))).collect();
        Self { list, cards, cited, blocks, tasks }
    }

    fn card(&self, id: &str) -> Option<&Card> { self.cards.get(id).and_then(|n| self.list[*n].card.as_ref()) }

    fn task_pending<'a>(&self, card: &str, pendings: &'a HashMap<String, Pending>) -> Option<&'a Pending> { pendings.get(self.tasks.get(card)?) }
}

/// O que a volta do `after` acrescenta lê até este tanto; cheio, pode ter mais e a conversa é relida inteira.
const NEWS_PAGE: usize = 50;

/// Onde os anexos do compositor do Assistente ficam: fora de qualquer sessão, que sempre tem máquina.
pub(super) fn assistant_key() -> SessionKey { SessionKey { server: String::new(), name: "assistant".into(), jsonl: String::new() } }

/// O que a página mostra.
enum View<'a> { Loading, NoMachine, Unreachable(Vec<String>), Off, Ready(&'a Machine, &'a Status) }

/// "8:00, 14:00 17:00" → ["08:00", "14:00", "17:00"], ordenados e sem repetir; algum inválido ou nenhum é `None`.
fn parse_times(text: &str) -> Option<Vec<String>> {
    let mut times = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        times.push(NaiveTime::parse_from_str(part, "%H:%M").ok()?.format("%H:%M").to_string());
    }
    times.sort();
    times.dedup();
    (!times.is_empty()).then_some(times)
}

/// O teto de uso digitado ("90" ou "90%"), de `QUOTA_CEILING_MIN` a 100.
fn parse_quota(text: &str) -> Option<u32> {
    text.trim().trim_end_matches('%').trim().parse::<u32>().ok().filter(|v| (hangar_api::assistant::QUOTA_CEILING_MIN..=100).contains(v))
}

/// Põe `fresh`, o que o servidor tem depois de `after`, logo depois dela: a mensagem posta daqui pelo envio volta no
/// lugar que o servidor deu. Sem `after` na lista, nada muda.
fn append_after(list: &mut Vec<Message>, after: &str, fresh: Vec<Message>) -> bool {
    let Some(at) = list.iter().position(|m| m.id == after) else { return false };
    list.truncate(at + 1);
    list.extend(fresh);
    true
}

/// O corpo de `GET /api/assistant/messages`.
/// A mensagem de um envio sem resposta: `ids` são os anexos do compositor que ela levou; `known`, as mensagens já
/// lidas antes do envio, para uma igual mais antiga não passar por esta.
/// `owner`: a máquina dona quando o envio saiu; trocada no meio, a confirmação não mexe na conversa da nova.
struct Sent {
    wire_text: String,
    draft_text: String,
    files: Vec<String>,
    mentions: Vec<(SessionMention, Option<String>)>,
    wire_mentions: Vec<(String, String)>,
    ids: Vec<u64>,
    known: HashSet<String>,
    owner: Option<String>,
}

impl Sent {
    fn matches(&self, message: &Message) -> bool {
        let same_mentions = message.mentions.len() == self.wire_mentions.len()
            && message.mentions.iter().zip(&self.wire_mentions).all(|(m, (tok, tgt))| m.token == *tok && m.target == *tgt);
        message.kind == MessageKind::Owner && message.text == self.wire_text && message.attachments == self.files
            && same_mentions && !self.known.contains(&message.id)
    }
}

/// Mensagem a mensagem: a que esta versão não lê fica no lugar dela, com o texto que der e o aviso, e as outras seguem.
fn parse_messages(value: &Value) -> Result<Vec<Message>, String> {
    let list = value["messages"].as_array().ok_or_else(|| tr("invalid_response"))?;
    list.iter().enumerate().map(|(n, raw)| Message::deserialize(raw).or_else(|_| {
        let id = raw["id"].as_str().map_or_else(|| format!("unreadable-{n}"), str::to_owned);
        let text: Vec<String> = raw["text"].as_str().filter(|t| !t.trim().is_empty()).map(str::to_owned).into_iter().chain([tr("assistant_message_unreadable")]).collect();
        serde_json::from_value(json!({"id": id, "at": raw["at"].as_str().unwrap_or_default(), "kind": "system", "text": text.join("\n\n")}))
            .map_err(|_| tr("invalid_response"))
    })).collect()
}

/// A hora da mensagem como a das sessões (`stamp`): "14:03" hoje, com o dia antes em outro dia.
fn when(at: &str) -> String {
    stamp(chrono::DateTime::parse_from_rfc3339(at).ok().map(|time| time.timestamp() as f64)).unwrap_or_default()
}

/// O que a conversa mostra: mensagens soltas e as rodadas sem novidade seguidas, juntas numa faixa só.
enum Entry<'a> { Message(&'a Message), Quiet(Vec<&'a Message>) }

fn entries(list: &[Message]) -> Vec<Entry<'_>> {
    let mut out: Vec<Entry> = Vec::new();
    for m in list {
        match (m.kind == MessageKind::Quiet, out.last_mut()) {
            (true, Some(Entry::Quiet(run))) => run.push(m),
            (true, _) => out.push(Entry::Quiet(vec![m])),
            (false, _) => out.push(Entry::Message(m)),
        }
    }
    out
}

/// "11:00 e 14:00 · 2 checagens sem novidade"; uma só leva o texto da rodada.
fn quiet_title(times: &[String], single: Option<&str>) -> String {
    match times {
        [] => String::new(),
        [time] => format!("{time} · {}", single.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).unwrap_or_else(|| tr("assistant_quiet"))),
        _ => {
            let list = if times.len() > 3 { tr("assistant_until").replace("{a}", &times[0]).replace("{b}", &times[times.len() - 1]) }
                else { and_list(times) };
            tr("assistant_quiet_group").replace("{horas}", &list).replace("{n}", &times.len().to_string())
        }
    }
}

/// Dias da semana em ordem de segunda a domingo; trechos seguidos de três ou mais viram "seg a sex".
fn days_label(weekdays: &[u32]) -> String {
    let name = |day: u32| super::scheduled::weekday(day as usize).to_lowercase();
    let order: Vec<u32> = [1, 2, 3, 4, 5, 6, 0].into_iter().filter(|d| weekdays.contains(d)).collect();
    let mut runs: Vec<Vec<u32>> = Vec::new();
    for day in order {
        let pos = |d: u32| (d + 6) % 7;
        match runs.last_mut() {
            Some(run) if pos(*run.last().unwrap_or(&day)) + 1 == pos(day) => run.push(day),
            _ => runs.push(vec![day]),
        }
    }
    runs.iter().flat_map(|run| if run.len() >= 3 {
        vec![tr("assistant_until").replace("{a}", &name(run[0])).replace("{b}", &name(run[run.len() - 1]))]
    } else { run.iter().map(|d| name(*d)).collect() }).collect::<Vec<_>>().join(", ")
}

/// Os cartões abertos da dona: uma máquina que deixou de ser pode ainda ter cartões abertos, e eles não contam.
fn owner_open_cards(open_cards: &HashMap<String, usize>, owner: Option<&str>) -> usize {
    owner.and_then(|key| open_cards.get(key)).copied().unwrap_or(0)
}

/// Os cartões e as pendências ainda não vistos da dona para o badge do topo; servidor antigo sem `unseen_cards` cai em `open_cards`.
fn owner_unseen_cards(
    unseen_cards: &HashMap<String, Option<usize>>,
    open_cards: &HashMap<String, usize>,
    owner: Option<&str>,
) -> usize {
    let Some(key) = owner else { return 0 };
    match unseen_cards.get(key).copied().flatten() {
        Some(unseen) => unseen,
        None => open_cards.get(key).copied().unwrap_or(0),
    }
}

/// A máquina que a página mostra sem dona nem escolha: só entre as que já responderam, sem esperar as outras; a ligada,
/// pela ordem da dona, depois a ativa, depois a primeira.
fn page_fallback<'a>(machines: &'a [Machine], active: &str) -> Option<&'a Machine> {
    let ready = || machines.iter().filter(|m| m.status.ready().is_some());
    ready().filter_map(|m| m.status.ready().filter(|s| s.settings.enabled).map(|s| (owner_key(&s.settings, &s.machine), m)))
        .min_by_key(|(key, _)| *key).map(|(_, m)| m)
        .or_else(|| ready().find(|m| m.key == active))
        .or_else(|| ready().next())
}

/// A máquina que decide o Beta e recebe o interruptor: a dona; sem ela, a que tem o Assistente ligado mesmo fora do Beta
/// (é ela que rodaria), pela mesma ordem da dona; sem nenhuma, a ativa (ou a primeira).
fn beta_machine<'a>(machines: &'a [Machine], owner: Option<&str>, active: &str) -> Option<&'a Machine> {
    let by_key = |key: &str| machines.iter().find(|m| m.key == key);
    owner.and_then(by_key)
        .or_else(|| machines.iter()
            .filter_map(|m| m.status.ready().filter(|s| s.settings.enabled).map(|s| (owner_key(&s.settings, &s.machine), m)))
            .min_by_key(|(key, _)| *key).map(|(_, m)| m))
        .or_else(|| by_key(active))
        .or_else(|| machines.first())
}

/// "A", "A e B", "A, B e C"; sem nenhum, vazio.
pub(crate) fn and_list(items: &[impl AsRef<str>]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match items.split_last() {
        None => String::new(),
        Some((one, [])) => (*one).to_owned(),
        Some((last, head)) => tr("assistant_and").replace("{a}", &head.join(", ")).replace("{b}", last),
    }
}

/// "Notebook (sem resposta)": a máquina com o motivo, nas listas de falha.
fn with_reason(label: &str, reason: &str) -> String { format!("{label} ({reason})") }

/// As máquinas cuja pergunta falhou, cada uma com o motivo. A calada com o Assistente ligado no último estado fica fora:
/// quem desliga tenta nela e diz o erro da própria gravação.
fn unreachable_machines(machines: &[Machine]) -> Vec<String> {
    machines.iter().filter_map(|m| {
        let reason = match &m.status {
            Probe::Failed(reason) => reason,
            Probe::Ready(status) if !status.settings.enabled => m.failure.as_ref()?,
            _ => return None,
        };
        Some(with_reason(&m.label, reason))
    }).collect()
}

/// O corpo de `PUT /api/assistant/beta`: só o Beta, nunca o resto da configuração.
fn beta_body(on: bool) -> Value { json!({ "beta": on }) }

/// Só o cartão aberto tem botões; `uncertain` nunca ganha um reenviar.
fn card_open(card: &Card) -> bool { card.state == CardState::Open }

/// `Some(true)`: o dono decidiu a pergunta da sessão pelo cartão ligado a ela; `Some(false)`: desfez. Só "Já resolvi" responde por ela:
/// os outros descartes deixam a sessão esperando.
fn card_decides(card: &Card) -> Option<bool> {
    match card.state {
        CardState::Hidden => (card.dismissed == Some(DismissReason::Done)).then_some(true),
        CardState::Approved | CardState::Sent | CardState::Started => Some(true),
        CardState::Open => Some(false),
        CardState::Failed | CardState::Uncertain => None,
    }
}

fn state_text(card: &Card) -> Option<String> {
    if card.is_expired() {
        return Some(tr("assistant_card_expired"));
    }
    if card.is_superseded() {
        let key = if card.superseded_by.as_deref() == Some("direct") {
            "assistant_card_superseded_direct"
        } else {
            "assistant_card_superseded"
        };
        return Some(tr(key));
    }
    let failed = card.error.as_deref().filter(|e| !e.is_empty());
    let key = match card.state {
        // Aprovada e devolvida sem sair: o motivo fica ao lado do Aprovar.
        CardState::Open if failed.is_some() && matches!(card.body, CardBody::Action { .. }) => "assistant_card_failed",
        CardState::Open | CardState::Hidden => return None,
        CardState::Started => "assistant_card_started",
        CardState::Approved => "assistant_card_approved",
        CardState::Sent => "assistant_card_sent",
        CardState::Uncertain => "assistant_card_uncertain",
        CardState::Failed => "assistant_card_failed",
    };
    let text = tr(key);
    Some(match failed { Some(e) if matches!(card.state, CardState::Failed | CardState::Open) => format!("{text} {e}"), _ => text })
}

/// O agente do cartão entre os que o diálogo conhece.
pub(super) fn known_provider(provider: &str) -> Option<&'static str> {
    super::create::PROVIDERS.into_iter().find(|p| *p == provider)
}

impl Hangar {
    pub(super) fn assistant_open_cards(&self) -> usize { owner_open_cards(&self.assistant.open_cards, self.assistant.owner.as_deref()) }

    pub(super) fn assistant_unseen_cards(&self) -> usize {
        owner_unseen_cards(&self.assistant.unseen_cards, &self.assistant.open_cards, self.assistant.owner.as_deref())
    }

    pub(super) fn assistant_supports_cards_inbox(&self) -> bool {
        if std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some() {
            return true;
        }
        self.assistant_owner()
            .and_then(|m| m.api_level)
            .is_some_and(|level| level >= CARDS_INBOX_API)
    }

    /// O que ele achou está na tela, com a janela em uso: na página dele ou na do próprio, com os dois ligados.
    fn assistant_in_sight(&self, cx: &App) -> bool { chrome::window_active() && (self.assistant.open || self.own_assistant_shows_hangar(cx)) }

    /// A janela voltou ao uso: o que chegou enquanto isso passa a estar à vista, se a página ainda é a da tela.
    pub(super) fn assistant_back_in_sight(&mut self, cx: &mut Context<Self>) {
        self.assistant_yield(cx);
        self.own_assistant_yield(cx);
        if self.assistant_unseen_cards() > 0 { self.mark_assistant_seen(cx); }
    }

    /// Marca os cartões e as pendências do Assistente como vistos no servidor (sincroniza o badge entre desktop e celular),
    /// só com eles à vista.
    pub(super) fn mark_assistant_seen(&mut self, cx: &mut Context<Self>) {
        if !self.assistant_in_sight(cx) { return; }
        let Some(owner) = self.assistant.owner.clone() else { return };
        let Some(machine) = self.assistant_owner() else { return };
        if std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some() { return; }
        if !self.assistant_supports_cards_inbox() { return; }
        let api = machine.api.clone();
        let event_gen = self.assistant.cards_event_gen;
        let prev_unseen = self.assistant.unseen_cards.get(&owner).copied().flatten();
        // Nada a marcar, ou uma marcação ainda no caminho: outra guardaria o zero dela como o valor de antes.
        if prev_unseen == Some(0) { return; }
        self.assistant.unseen_cards.insert(owner.clone(), Some(0));
        // O evento do servidor pode chegar antes da resposta e não ver diferença: o número sai do botão já aqui.
        self.redraw(panes::Area::Top, cx);
        cx.notify();
        run_no_window(
            &self.runtime,
            async move { api.server_send(reqwest::Method::POST, &["assistant", "seen"], None, TIMEOUT).await },
            cx,
            move |this: &mut Self, result, cx| {
                if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
                match result {
                    Ok(value) => {
                        this.assistant.seen_retry_armed = false;
                        // Resposta atrasada não sobrescreve evento SSE mais novo.
                        if this.assistant.cards_event_gen != event_gen { return; }
                        if let Some(open) = value.get("open_cards").and_then(Value::as_u64) {
                            this.assistant.open_cards.insert(owner.clone(), open as usize);
                        }
                        if let Some(unseen) = value.get("unseen_cards").and_then(Value::as_u64) {
                            this.assistant.unseen_cards.insert(owner.clone(), Some(unseen as usize));
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        if this.assistant.cards_event_gen == event_gen {
                            this.assistant.unseen_cards.insert(owner.clone(), prev_unseen);
                            cx.notify();
                        }
                        let recoverable = error.status.is_none_or(|status| status >= 500 || status == 408 || status == 429);
                        if recoverable && this.assistant_in_sight(cx) && !this.assistant.seen_retry_armed {
                            this.assistant.seen_retry_armed = true;
                            run_no_window(
                                &this.runtime,
                                async move {
                                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                                    Ok(())
                                },
                                cx,
                                move |this: &mut Self, _result, cx| {
                                    this.assistant.seen_retry_armed = false;
                                    if this.assistant.owner.as_deref() == Some(owner.as_str())
                                        && this.assistant_unseen_cards() > 0
                                    {
                                        this.mark_assistant_seen(cx);
                                    }
                                },
                            );
                        }
                    }
                }
            },
        );
    }

    /// Evento `assistant` da lista da máquina `server`; `None` é corpo inválido.
    pub(super) fn assistant_event(&mut self, server: &str, data: &Value, cx: &mut Context<Self>) -> Option<bool> {
        let event = ListEvent::deserialize(data).ok()?;
        let unseen_before = self.assistant_unseen_cards();
        let before_open = self.assistant.open_cards.insert(server.to_owned(), event.open_cards);
        let before_unseen = self.assistant.unseen_cards.insert(server.to_owned(), event.unseen_cards);
        let before_waiting = self.assistant.inbox_counts.insert(server.to_owned(), event.inbox);
        let changed = before_open != Some(event.open_cards) || before_unseen != Some(event.unseen_cards) || before_waiting != Some(event.inbox);
        if self.assistant.owner.as_deref() == Some(server) {
            self.assistant.cards_event_gen = self.assistant.cards_event_gen.wrapping_add(1);
        }
        if self.assistant_unseen_cards() > unseen_before && !self.assistant_in_sight(cx) {
            let seq = self.assistant.ping.map_or(1, |(n, _)| n + 1);
            self.assistant.ping = Some((seq, Instant::now()));
        }
        // A dona diz se há rodada em curso: o "Rodando" da página e o "lendo…" acompanham sem esperar a releitura.
        let mut running_changed = false;
        if self.assistant.owner.as_deref() == Some(server)
            && let Some(Machine { status: Probe::Ready(status), .. }) = self.assistant.machines.iter_mut().find(|m| m.key == server)
            && status.running != event.running {
            status.running = event.running;
            running_changed = true;
        }
        let watching = self.assistant.open || self.assistant_page_open();
        let is_owner = self.assistant.owner.as_deref() == Some(server);
        // A pendência muda de estado sem mensagem nova (resolvida, iniciada): as mostradas são relidas. A mensagem nova já
        // traz as dela no GET de mensagens.
        let list_moved = is_owner && (self.assistant.pendings_rev != Some(event.pendings_rev) || before_open != Some(event.open_cards));
        if is_owner { self.assistant.pendings_rev = Some(event.pendings_rev); }
        if is_owner && self.assistant.reading != event.reading {
            self.assistant.reading = event.reading.clone();
            running_changed = true;
        }
        self.sync_assistant_pendings(cx);
        if is_owner && event.unseen_cards.is_some_and(|n| n > 0) {
            self.mark_assistant_seen(cx);
        }
        if is_owner { self.look_moved(event.look_rev.as_ref(), cx); }
        if self.inbox_in_sight() && is_owner && (list_moved || event.messages_changed) && !self.inbox_sending() { self.reload_inbox(true, cx); }
        if event.messages_changed && watching && is_owner {
            if self.assistant.open { self.load_assistant_news(cx); }
            // O evento não diz se a rodada começou ou acabou (o "lendo…"): o estado é relido a cada um.
            self.reload_assistant_owner(cx);
        }
        let changed = changed || running_changed;
        if changed { cx.notify(); }
        Some(changed)
    }

    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant.open { self.close_assistant(window, cx) } else { self.open_assistant(window, cx) }
    }

    pub(super) fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog { return; }
        self.close_pages(window, cx);
        self.close_popups();
        self.command_panel = false;
        (self.assistant.open, self.assistant.selected, self.assistant.notice) = (true, self.assistant_selected(), None);
        let board = &mut self.assistant.board;
        (board.conversation, board.talk) = (false, None);
        self.close_look_sheet(cx);
        if self.assistant.input.is_none() {
            // O mesmo campo do compositor das sessões: cresce até 10 linhas, Enter envia e Shift+Enter quebra a linha.
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true).placeholder(tr("assistant_placeholder")));
            self.assistant._input_events = Some(cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary: false, shift: false } => {
                    if this.accept_assistant_mention(window, cx) { return; }
                    this.send_assistant_message(window, cx);
                }
                InputEvent::Change => {
                    this.refresh_assistant_mention(cx);
                    cx.notify();
                }
                _ => {}
            }));
            self.assistant._input_observe = Some(cx.observe(&input, |this, _, cx| this.refresh_assistant_mention(cx)));
            self.assistant.input = Some(input);
        }
        self.discover_assistant(cx);
        // A conversa já lida aparece na hora; o que chegou com a página fechada vem por trás.
        if self.assistant.owner.is_some() {
            self.load_assistant_news(cx);
            self.mark_assistant_seen(cx);
            if self.assistant.cards_inbox.open && !self.assistant_supports_look() { self.reload_inbox(true, cx); }
        }
        self.load_board(cx);
        self.sync_assistant_pendings(cx);
        cx.notify();
    }

    /// "Abrir conversa" e "Ver tudo" das Configurações: a conversa, não o quadro.
    fn open_assistant_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_assistant(window, cx);
        self.assistant.board.conversation = self.assistant.open;
        self.assistant.scroll.scroll_to_bottom();
    }

    pub(super) fn close_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.assistant.open) {
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn assistant_selected(&self) -> Option<(String, String)> { self.selected.as_ref().map(|s| (self.open_server(), s.name.clone())) }

    /// Outra página ou outra conversa tomou o lugar: a página sai sem voltar quando a outra fechar.
    pub(super) fn assistant_yield(&mut self, cx: &mut Context<Self>) {
        let other = self.settings.is_some() && !self.settings_live() || self.work_page_open() || self.mission.open;
        if self.assistant.open && (other || self.assistant_selected() != self.assistant.selected) { self.assistant.open = false; }
        // Aqui, e não em cada lugar que fecha a página: todo desenho da raiz passa por esta conferência.
        if !self.assistant.open {
            self.close_creator(cx);
            self.close_look_sheet(cx);
        }
    }

    /// Pergunta a cada máquina própria; a dona é a ligada primeiro. A resposta anterior de cada uma segue valendo até a nova.
    pub(super) fn discover_assistant(&mut self, cx: &mut Context<Self>) {
        self.recall_look(cx);
        self.assistant.seq += 1;
        let mut before: HashMap<String, Machine> = self.assistant.machines.drain(..).map(|m| (m.key.clone(), m)).collect();
        self.assistant.machines = self.worktree_sources().into_iter()
            .map(|(key, label, api)| match before.remove(&key) {
                Some(old) => Machine { key, label, api, retry: None, ..old },
                None => Machine { key, label, api, status: Probe::Loading, failure: None, misses: 0, retry: None, api_level: None, capabilities: SettingsCapabilities::default() },
            }).collect();
        let keys: Vec<String> = self.assistant.machines.iter().map(|m| m.key.clone()).collect();
        self.assistant.pending = keys.iter().cloned().collect();
        for key in keys { self.ask_assistant_machine(key, 0, cx); }
    }

    /// Pergunta a uma máquina só; sem resposta, marca a próxima pergunta. `attempt`: quantas repetições já foram.
    fn ask_assistant_machine(&mut self, key: String, attempt: usize, cx: &mut Context<Self>) {
        let seq = self.assistant.seq;
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        // A versão diz como gravar a configuração nela (a página manda o corpo inteiro ao servidor antigo).
        let read = async move { Ok::<_, Failure>(futures::join!(api.server_read(&["assistant"], &[], 8), api.server_read(&["client-api"], &[], 8))) };
        run_no_window(&self.runtime, read, cx, move |this: &mut Self, both, cx| {
            if this.assistant.seq != seq { return; }
            let (result, level) = both.unwrap_or_else(|error| (Err(error), Ok(Value::Null)));
            let level = crate::update::client_api(level);
            this.assistant.pending.remove(&key);
            let (mut again, mut back, mut dropped) = (false, false, false);
            if let Some(machine) = this.assistant.machines.iter_mut().find(|m| m.key == key) {
                let answer = Answer::read(result);
                // Fora do ar por horas, só as primeiras vão ao diário.
                if let Answer::Silent { detail, .. } = &answer && attempt <= RETRY_WAITS.len() {
                    crate::log_line(&format!("assistant: {} did not answer: {detail} retry_in={}s", machine.label, retry_wait(attempt).as_secs()));
                }
                let (silent, ready) = (machine.misses > 0, machine.status.ready().is_some());
                machine.api_level = level.or(machine.api_level);
                again = machine.take_answer(answer);
                back = silent && !again;
                dropped = again && ready && machine.status.ready().is_none();
                if dropped { crate::log_line(&format!("assistant: {} silent for {} questions, last state dropped", machine.label, machine.misses)); }
            }
            if again {
                this.retry_assistant_machine(key.clone(), attempt, cx);
                // Numa repetição, a escolha da dona só muda se o último estado deixou de valer.
                if attempt > 0 && !dropped { return; }
            }
            if back { this.reread_failed_page_lists(); }
            this.reapply_pending_writes(&key);
            this.assistant_settle_owner(cx);
        });
    }

    /// Marca a próxima pergunta à máquina que não respondeu: uma espera por máquina, guardada nela. Uma descoberta nova a
    /// cancela.
    fn retry_assistant_machine(&mut self, key: String, attempt: usize, cx: &mut Context<Self>) {
        let Some(machine) = self.assistant.machines.iter_mut().find(|m| m.key == key) else { return };
        machine.retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(retry_wait(attempt)).await;
            let _ = this.update(cx, |this, cx| {
                if this.worktree_sources().iter().any(|(source, _, _)| *source == key) { this.ask_assistant_machine(key, attempt + 1, cx) }
                // Saiu da lista de máquinas: a descoberta refaz a lista sem ela.
                else { this.discover_assistant(cx) }
            });
        }));
    }

    /// Alguma máquina ainda não tem resposta nenhuma.
    fn assistant_probing(&self) -> bool { self.assistant.machines.iter().any(|m| matches!(m.status, Probe::Loading)) }

    /// Escolhe a dona entre as máquinas prontas e lê a conversa dela. Enquanto peers offline ainda respondem,
    /// mantém a dona atual (para não apagar a conversa à toa), mas já adota uma máquina ativa se não havia dona
    /// (ou se a anterior desligou) sem travar a tela em "Desligado" pelo timeout dos demais.
    fn assistant_settle_owner(&mut self, cx: &mut Context<Self>) {
        self.forget_moved_look();
        let has_pending = !self.assistant.pending.is_empty();
        let old_owner = self.assistant.owner.clone();
        let owner = resolve_owner(&self.assistant.machines, old_owner.as_deref(), &self.assistant.pending);
        if has_pending && owner == old_owner {
            return cx.notify();
        }
        let changed = owner != old_owner;
        self.assistant.owner = owner;
        if changed {
            let ids = self.identities();
            let new_owner = self.assistant.owner.clone();
            let a = &mut self.assistant;
            a.messages.reset();
            a.cursor = None;
            a.rounds.clear();
            a.cards_inbox.reset();
            a.inbox.reset();
            a.board.reset(cx);
            a.mention.retarget_for_owner(old_owner.as_deref(), new_owner.as_deref(), &ids);
            (a.pendings, a.pendings_rev, a.pendings_read_rev, a.pending_menu, a.reply_edit) = (HashMap::new(), None, None, None, None);
        }
        // A mesma dona com a conversa lida não relê: o abrir da página já pediu o que chegou depois.
        let read = changed || self.assistant.messages.ok().is_none();
        // O anexo já subiu ao cofre da dona anterior, que a nova não tem: sobe de novo no próximo envio. Com um envio em
        // curso, ele termina na dona para quem saiu, e o fim do lote faz o mesmo com o que ficar no compositor.
        if changed {
            if self.uploading.contains_key(&assistant_key()) { self.assistant.uploads_elsewhere = true; }
            else { self.forget_assistant_uploads(&self.assistant_attachment_ids()); }
        }
        if !has_pending {
            let beta = self.assistant_beta_machine().and_then(|m| m.status.ready()).is_some_and(|s| s.settings.beta)
                // A dona conhecida fora do ar: a página diz qual é, no lugar de sumir.
                || self.board_away().is_some();
            self.assistant.beta = beta;
            // Fora do Beta a página não fica aberta; servidor antigo, sem o campo, conta como fora.
            if !beta { self.assistant.open = false; }
        } else if self.assistant.owner.is_some() {
            // A dona adotada já tem `settings.active()` (`enabled && beta`): mostra o Assistente sem esperar peers offline.
            self.assistant.beta = true;
        }
        if self.assistant.owner.is_some() {
            if read && self.assistant.open { self.load_assistant_messages(false, cx); }
            // Sem troca, a versão dela pode ter chegado só agora.
            if (changed || self.assistant.board.unread()) && self.assistant.open { self.load_board(cx); }
            self.mark_assistant_seen(cx);
        } else if self.assistant.open && self.board_away().is_some() {
            // A troca soltou os desenhos da dona que caiu: os dela voltam pela cópia em disco.
            self.load_look_pictures(cx);
        }
        cx.notify();
    }

    fn assistant_beta_machine(&self) -> Option<&Machine> {
        if self.assistant_probing() { return None; }
        beta_machine(&self.assistant.machines, self.assistant.owner.as_deref(), &self.active_key())
    }

    /// O Assistente está no Beta: o botão da barra só aparece assim. Descobre de novo quando a conexão ou as máquinas
    /// mudam; até a resposta vale o último valor lido.
    pub(super) fn assistant_beta(&mut self, cx: &mut Context<Self>) -> bool {
        let signature = (self.connection, self.servers.len());
        if self.assistant.checked != Some(signature) {
            self.assistant.checked = Some(signature);
            self.discover_assistant(cx);
        }
        self.assistant.beta
    }

    fn assistant_owner(&self) -> Option<&Machine> {
        let key = self.assistant.owner.as_ref()?;
        self.assistant.machines.iter().find(|m| &m.key == key)
    }

    /// A máquina dona (chave, nome e API), para a tela do WhatsApp, que grava a configuração do Assistente fora desta página.
    pub(super) fn assistant_owner_api(&self) -> Option<(String, String, Api)> {
        self.assistant_owner().map(|m| (m.key.clone(), m.label.clone(), m.api.clone()))
    }

    fn assistant_view(&self) -> View<'_> {
        let a = &self.assistant;
        if a.machines.is_empty() { return View::NoMachine; }
        if let Some(owner) = self.assistant_owner() && let Some(status) = owner.status.ready() { return View::Ready(owner, status); }
        // Máquina ainda sem resposta, ou com a falha sendo perguntada de novo (o "tentar de novo"): o carregando, não o
        // erro velho.
        if a.machines.iter().any(|m| matches!(m.status, Probe::Loading | Probe::Failed(_)) && a.pending.contains(&m.key)) { return View::Loading; }
        // Com outra máquina respondendo, a que não respondeu não trava a tela: se ela tiver o Assistente ligado, a
        // conferência entre máquinas desliga um dos dois.
        if a.machines.iter().any(|m| m.status.ready().is_some()) { return View::Off; }
        let failed = unreachable_machines(&a.machines);
        if failed.is_empty() { View::Off } else { View::Unreachable(failed) }
    }

    fn reload_assistant_owner(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant_owner() else { return };
        let (key, api) = (owner.key.clone(), owner.api.clone());
        run_no_window(&self.runtime, async move { api.server_read(&["assistant"], &[], 8).await }, cx, move |this: &mut Self, result, cx| {
            let is_current_owner = this.assistant.owner.as_deref() == Some(key.as_str());
            let answer = Answer::read(result);
            // Falhou: a pergunta de sempre decide, avisa na página e repete até ela voltar.
            let Answer::Ready(status, _) = &answer else { return this.ask_assistant_machine(key, 0, cx) };
            let off = !status.settings.active();
            let mut back = false;
            if let Some(m) = this.assistant.machines.iter_mut().find(|m| m.key == key) {
                back = m.misses > 0;
                m.take_answer(answer);
            }
            if back { this.reread_failed_page_lists(); }
            this.reapply_pending_writes(&key);
            if !is_current_owner { return; }
            // Desligada por fora (outra tela, outra máquina): a escolha da dona recomeça.
            if off { this.assistant.owner = None; this.assistant_settle_owner(cx); }
        });
    }

    /// `auto_refresh`: ninguém pediu, e a falha deixa a conversa na tela.
    fn load_assistant_messages(&mut self, auto_refresh: bool, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        let seq = self.assistant.messages.start();
        let rev = self.assistant.pendings_rev;
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "messages"], &[("limit", PAGE)], TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| this.finish_assistant_messages(seq, rev, auto_refresh, result, cx));
    }

    /// `rev`: a versão das pendências no pedido; as que vieram valem até ela, e uma mais nova chegada no caminho relê.
    fn finish_assistant_messages(&mut self, seq: u64, rev: Option<u64>, auto_refresh: bool, result: Result<Value, Failure>, cx: &mut Context<Self>) {
        let pendings = result.as_ref().ok().map(pending::parse_pendings);
        let value = result.map_err(|e| Self::failure(&e)).and_then(|v| parse_messages(&v)).map(Rc::new);
        let before = self.assistant_ids();
        let messages = &mut self.assistant.messages;
        match if auto_refresh { messages.refresh(seq, value) } else { Ok(messages.finish(seq, value)) } {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                // O próximo evento relê tudo: o que mudou no lugar não vem com as novidades.
                self.assistant.cursor = None;
                return crate::log_line(&format!("assistant: messages not refreshed: {error}"));
            }
        }
        let read = pendings.as_ref().is_some_and(Result::is_ok);
        self.take_message_pendings(pendings);
        if read {
            self.assistant.pendings_read_rev = rev;
            self.sync_assistant_pendings(cx);
        }
        self.assistant.cursor = self.assistant.messages.ok().and_then(|list| list.last()).map(|m| m.id.clone());
        self.assistant_arrived(before);
    }

    /// Quem espera no balão a resposta ao que mandou precisa saber que ela não foi lida.
    fn reread_assistant_messages(&mut self, cx: &mut Context<Self>) {
        let waited = self.assistant.board.talk.as_ref().is_some_and(board::Talk::unanswered);
        self.load_assistant_messages(!waited, cx);
    }

    /// O evento da dona: pede só o que veio depois da última mensagem lida. Volta sem nada é mudança no lugar (estado
    /// de cartão), e aí a conversa é relida inteira.
    fn load_assistant_news(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(after)) = (self.assistant_owner().map(|m| m.api.clone()), self.assistant.cursor.clone()) else {
            return self.reread_assistant_messages(cx);
        };
        let query = after.clone();
        let limit = NEWS_PAGE.to_string();
        run_no_window(&self.runtime, async move {
            api.server_read(&["assistant", "messages"], &[("after", &query), ("limit", &limit)], TIMEOUT).await
        }, cx, move |this: &mut Self, result, cx| {
            // Outra leitura já passou do cursor: ela traz o que esta trouxe.
            if this.assistant.cursor.as_deref() != Some(after.as_str()) { return; }
            let pendings = result.as_ref().ok().map(pending::parse_pendings);
            let fresh = result.ok().and_then(|v| parse_messages(&v).ok()).filter(|fresh| !fresh.is_empty() && fresh.len() < NEWS_PAGE);
            let before = this.assistant_ids();
            let merged = fresh.is_some_and(|fresh| match this.assistant.messages.value.as_mut() {
                Some(Ok(list)) if list.iter().any(|m| m.id == after) => append_after(Rc::make_mut(list), &after, fresh),
                _ => false,
            });
            if !merged { return this.reread_assistant_messages(cx); }
            this.take_message_pendings(pendings);
            this.assistant.cursor = this.assistant.messages.ok().and_then(|list| list.last()).map(|m| m.id.clone());
            this.assistant_arrived(before);
        });
    }

    /// As pendências que vieram com as mensagens; o corpo errado delas aparece no aviso da página.
    fn take_message_pendings(&mut self, pendings: Option<Result<Vec<Pending>, String>>) {
        match pendings {
            Some(Ok(list)) => self.absorb_pendings(list),
            // Não apaga um aviso que já estava na tela.
            Some(Err(error)) => { self.assistant.notice.get_or_insert(error.into()); }
            None => {}
        }
    }

    fn assistant_ids(&self) -> Option<HashSet<String>> {
        self.assistant.messages.ok().map(|list| list.iter().map(|m| m.id.clone()).collect())
    }

    /// As mensagens fora de `before` entram animadas; a conversa desce junto, ou conta as novidades se estava rolada
    /// para cima. Sem `before` (primeira leitura) entram só as últimas, uma de cada vez.
    fn assistant_arrived(&mut self, before: Option<HashSet<String>>) {
        let Some(list) = self.assistant.messages.ok() else { return };
        let fresh: Vec<&Message> = list.iter().filter(|m| before.as_ref().is_none_or(|seen| !seen.contains(&m.id))).collect();
        let staggered = if before.is_none() { &fresh[fresh.len().saturating_sub(6)..] } else { &fresh[..] };
        let step = motion::ASSISTANT_STAGGER.as_millis() as u64;
        let arrivals: Vec<(String, u64)> = staggered.iter().enumerate().map(|(n, m)| (m.id.clone(), n.min(6) as u64 * step)).collect();
        let news = fresh.iter().filter(|m| m.kind != MessageKind::Quiet && m.kind != MessageKind::Owner).count();
        let own = fresh.iter().any(|m| m.kind == MessageKind::Owner);
        self.assistant.arrival.extend(arrivals);
        if let Some(before) = &before { self.assistant.board.hear_change(list, before); }
        if before.is_none() || own || self.assistant.at_bottom { self.assistant.scroll.scroll_to_bottom(); self.assistant.unseen = 0; }
        else { self.assistant.unseen += news; }
    }

    fn send_assistant_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.input.clone() else { return };
        let text = input.read(cx).value().trim().to_owned();
        let Some(api) = self.assistant_api() else { return };
        let key = assistant_key();
        let attached = self.attachments.get(&key).map_or(0, Vec::len);
        // Com o ditado deste campo em curso, a fala entraria depois no campo já limpo e não sairia.
        let mic = self.field_mic(&AnyInputState::Textarea(input.clone()), cx);
        if text.is_empty() && attached == 0 || self.assistant.busy.contains("send") || self.uploading.contains_key(&key) { return; }
        if mic.recording || mic.transcribing {
            self.assistant.notice = Some(tr("assistant_wait_dictation").into());
            return cx.notify();
        }
        if attached > MAX_ATTACHMENTS {
            self.assistant.notice = Some(tr("assistant_attach_limit").replace("{n}", &MAX_ATTACHMENTS.to_string()).into());
            return cx.notify();
        }
        if !self.assistant.mention.unresolved.is_empty() {
            let ids = self.identities();
            let owner = self.assistant.owner.clone();
            self.assistant.mention.retarget_for_owner(None, owner.as_deref(), &ids);
            let still_unresolved = super::mention::reconcile_mentions(&text, self.assistant.mention.chosen.clone())
                .iter().any(|m| self.assistant.mention.unresolved.contains(&m.token));
            if still_unresolved {
                self.assistant.notice = Some(tr_shared("mention_machine_unresolved", &[]).into());
                return cx.notify();
            }
        }
        self.assistant.busy.insert("send".into());
        self.assistant.board.talk = self.assistant_board_shown().then_some(board::Talk::Sending);
        self.assistant.notice = None;
        self.action_feedback.remove(&key);
        let chosen = super::mention::reconcile_mentions(&text, std::mem::take(&mut self.assistant.mention.chosen));
        let mentions: Vec<(SessionMention, Option<String>)> = chosen.into_iter().map(|m| {
            let source_key = self.assistant.mention.source_keys.get(&m.token).cloned();
            (m, source_key)
        }).collect();
        let origin_owner = self.assistant.owner.clone();
        let supports_mentions = self.assistant_owner().and_then(|m| m.api_level).is_some_and(|level| level >= MENTIONS_API);
        self.assistant.mention.close();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        // Com anexo, a mensagem sai quando o lote fecha, pelo mesmo caminho dos anexos da sessão.
        if attached > 0 { self.upload_batch(key, api.clone(), Payload::AssistantUploadsDone(api, text, mentions, supports_mentions, origin_owner), cx); }
        else { self.post_assistant_message(api, text, Vec::new(), mentions, supports_mentions, origin_owner, window, cx); }
    }

    /// O lote do compositor fechou: com todos os anexos no cofre, a mensagem sai com os nomes deles; com algum de fora,
    /// nada sai pela metade e o texto volta ao campo.
    pub(super) fn finish_assistant_uploads(&mut self, api: Api, text: String, mentions: Vec<(SessionMention, Option<String>)>, supports_mentions: bool, origin_owner: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let key = assistant_key();
        let Some(batch) = self.uploading.get(&key) else {
            self.assistant.busy.remove("send");
            self.assistant.board.talk = None;
            return;
        };
        let files: Option<Vec<String>> = self.attachments.get(&key).and_then(|list| list.iter().filter(|a| batch.contains(&a.id))
            .map(|a| match &a.state { AttachState::Uploaded(up) => Some(up.path.clone()), _ => None }).collect());
        match files {
            Some(files) => self.post_assistant_message(api, text, files, mentions, supports_mentions, origin_owner, window, cx),
            None => {
                self.end_assistant_batch();
                self.assistant.busy.remove("send");
                self.assistant.notice = Some(tr("attach_not_sent").into());
                self.restore_assistant_text(text, mentions, origin_owner, window, cx);
            }
        }
    }

    /// Manda a mensagem com os anexos já no cofre e as menções de sessão; contra servidor antigo (`api_level < MENTIONS_API`),
    /// omite `mentions` (evitando `deny_unknown_fields`) e expande `@nome` remoto para `@target` no texto.
    fn post_assistant_message(&mut self, api: Api, text: String, files: Vec<String>, mentions: Vec<(SessionMention, Option<String>)>, supports_mentions: bool, origin_owner: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let bare_mentions: Vec<SessionMention> = mentions.iter().map(|(m, _)| m.clone()).collect();
        let wire_text = if supports_mentions || bare_mentions.is_empty() {
            text.clone()
        } else {
            super::mention::expand_mentions_for_legacy(&text, &bare_mentions)
        };
        let mut body = json!({"text": wire_text});
        if !files.is_empty() { body["attachments"] = json!(files); }
        if supports_mentions && !bare_mentions.is_empty() { body["mentions"] = json!(bare_mentions); }
        let known = self.assistant_ids().unwrap_or_default();
        let owner = origin_owner;
        let confirm = api.clone();
        run(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["assistant", "messages"], Some(body), TIMEOUT).await }, window, cx,
            move |this: &mut Self, result, window, cx| {
                this.assistant.busy.remove("send");
                let ids = this.end_assistant_batch();
                match result {
                    Ok(value) => {
                        this.drop_assistant_attachments(&ids, window, cx);
                        let message = serde_json::from_value::<Message>(value).ok();
                        this.assistant.board.follow(message.as_ref().map(|m| m.id.clone()));
                        if this.assistant.owner == owner
                            && let Some(message) = message
                            && let Some(Ok(list)) = this.assistant.messages.value.as_mut()
                            && !list.iter().any(|m| m.id == message.id)
                        {
                            Rc::make_mut(list).push(message);
                            this.assistant.scroll.scroll_to_bottom();
                        }
                    }
                    Err(error) => {
                        // Recusa certa (anexo podado do cofre, por exemplo): o nome que subiu não serve mais, e o próximo
                        // envio sobe os arquivos de novo, como o app faz.
                        if !error.uncertain && error.status.is_some_and(|s| (400..500).contains(&s)) {
                            this.forget_assistant_uploads(&ids);
                        }
                        if error.uncertain {
                            let wire_mentions = if supports_mentions {
                                mentions.iter().map(|(m, _)| (m.token.clone(), m.target.clone())).collect()
                            } else { Vec::new() };
                            this.confirm_assistant_message(confirm, Sent { wire_text, draft_text: text, files, mentions, wire_mentions, ids, known, owner }, window, cx);
                        }
                        else { this.restore_assistant_text(text, mentions, owner, window, cx); }
                        this.assistant.notice = Some(Self::assistant_failure(&error).into());
                        if error.code.as_deref() == Some("assistant_disabled") { this.discover_assistant(cx); }
                    }
                }
            });
    }

    /// Envio sem resposta pode ter chegado: a conversa relida diz. Com a mensagem lá, texto e anexos saem do compositor;
    /// sem ela (ou sem releitura), o texto volta ao campo e os anexos ficam para mandar de novo.
    fn confirm_assistant_message(&mut self, api: Api, sent: Sent, window: &mut Window, cx: &mut Context<Self>) {
        // Até a releitura dizer, o mesmo texto e anexos não saem de novo.
        self.assistant.busy.insert("send".into());
        let seq = (self.assistant.owner == sent.owner).then(|| self.assistant.messages.start());
        let rev = self.assistant.pendings_rev;
        run(&self.runtime, async move { api.server_read(&["assistant", "messages"], &[("limit", PAGE)], TIMEOUT).await }, window, cx,
            move |this: &mut Self, result, window, cx| {
                this.assistant.busy.remove("send");
                let arrived = result.as_ref().ok().and_then(|v| parse_messages(v).ok()).and_then(|list| list.into_iter().rev().find(|m| sent.matches(m))).map(|m| m.id);
                if let Some(seq) = seq { this.finish_assistant_messages(seq, rev, false, result, cx); }
                if arrived.is_some() {
                    this.assistant.board.follow(arrived);
                    this.assistant.notice = None;
                    this.drop_assistant_attachments(&sent.ids, window, cx);
                } else { this.restore_assistant_text(sent.draft_text, sent.mentions, sent.owner, window, cx); }
            });
    }

    /// Fecha o lote do compositor e devolve os anexos dele. Com a dona trocada durante o lote, os que ficarem no
    /// compositor perdem o nome do cofre da anterior e sobem de novo no próximo envio.
    fn end_assistant_batch(&mut self) -> Vec<u64> {
        let ids = self.uploading.remove(&assistant_key()).unwrap_or_default();
        if std::mem::take(&mut self.assistant.uploads_elsewhere) { self.forget_assistant_uploads(&self.assistant_attachment_ids()); }
        ids
    }

    fn assistant_attachment_ids(&self) -> Vec<u64> {
        self.attachments.get(&assistant_key()).map(|list| list.iter().map(|a| a.id).collect()).unwrap_or_default()
    }

    /// Os anexos do lote voltam a esperar o envio, sem o nome que já tinham no cofre.
    fn forget_assistant_uploads(&mut self, ids: &[u64]) {
        let Some(list) = self.attachments.get_mut(&assistant_key()) else { return };
        for attachment in list.iter_mut().filter(|a| ids.contains(&a.id)) {
            if let Some(upload) = attachment.upload.take() { upload.task.abort(); }
            attachment.state = AttachState::Waiting;
            attachment.sent = None;
        }
    }

    /// O texto (e as menções) que não saíram voltam ao campo, se nada foi escrito nele desde o Enter.
    /// Se a máquina dona mudou enquanto o envio estava em curso, recalcula os alvos (ou marca `unresolved`).
    fn restore_assistant_text(&mut self, text: String, mentions: Vec<(SessionMention, Option<String>)>, origin_owner: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.board.talk = None;
        let Some(input) = self.assistant.input.clone() else { return };
        if input.read(cx).value().is_empty() {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            let mut restored = Vec::with_capacity(mentions.len());
            for (m, source_key) in mentions {
                if let Some(key) = source_key {
                    self.assistant.mention.source_keys.insert(m.token.clone(), key);
                }
                restored.push(m);
            }
            self.assistant.mention.chosen = restored;
            if origin_owner != self.assistant.owner {
                let ids = self.identities();
                let new_owner = self.assistant.owner.clone();
                self.assistant.mention.retarget_for_owner(origin_owner.as_deref(), new_owner.as_deref(), &ids);
            }
        } else {
            let field = input.read(cx).value().to_string();
            self.dictation.return_assistant_speech(&field);
        }
    }

    /// Os anexos que a mensagem levou saem do compositor, com as imagens soltas da memória da janela.
    fn drop_assistant_attachments(&mut self, ids: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        let key = assistant_key();
        let Some(list) = self.attachments.get_mut(&key) else { return };
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(|a| ids.contains(&a.id));
        *list = kept;
        if list.is_empty() { self.attachments.remove(&key); }
        for attachment in gone {
            if let Some(upload) = attachment.upload { upload.task.abort(); }
            if let Some(image) = attachment.image { release_image(image, window, cx); }
        }
    }

    pub(super) fn assistant_sending(&self) -> bool { self.assistant.busy.contains("send") }

    /// A conexão da máquina dona, onde o Assistente guarda a conversa e os anexos.
    pub(super) fn assistant_api(&self) -> Option<Api> { self.assistant_owner().map(|m| m.api.clone()) }

    /// A conversa do Assistente está à vista com o compositor dele: anexos e o atalho do ditado vão para ele, não para a
    /// sessão por trás da página.
    pub(super) fn assistant_composing(&self) -> bool { self.assistant.open && matches!(self.assistant_view(), View::Ready(..)) }

    /// O atalho do ditado escreve no campo do Assistente enquanto a conversa dele está à vista.
    pub(super) fn assistant_dictation_field(&self) -> Option<AnyInputState> {
        if !self.assistant_composing() { return None; }
        self.assistant.input.clone().map(AnyInputState::Textarea)
    }

    pub(super) fn assistant_failure(error: &Failure) -> String {
        match error.code.as_deref() {
            Some("assistant_disabled") => tr("assistant_err_disabled"),
            Some("assistant_card_stale") => tr("assistant_err_stale"),
            Some("assistant_card_expired") => crate::i18n::tr_shared("assistant_error_card_expired", &[]),
            Some("assistant_card_superseded") => crate::i18n::tr_shared("assistant_error_card_superseded", &[]),
            Some("assistant_unavailable") => tr("assistant_err_unavailable"),
            Some("assistant_ask_moved") => crate::i18n::tr_shared("assistant_inbox_err_moved", &[]),
            Some("assistant_ask_gone") => crate::i18n::tr_shared("assistant_inbox_err_gone", &[]),
            Some("assistant_ask_refused") => crate::i18n::tr_shared("assistant_inbox_err_refused", &[]),
            Some("assistant_ask_unreadable") => crate::i18n::tr_shared("assistant_inbox_err_unreadable", &[]),
            Some("assistant_ask_unsaved") => crate::i18n::tr_shared("assistant_inbox_err_unsaved", &[]),
            Some("assistant_ask_uncertain") => crate::i18n::tr_shared("assistant_inbox_err_uncertain", &[]),
            Some("look_changed") => crate::i18n::tr_shared("assistant_look_err_changed", &[]),
            Some("look_invalid") => crate::i18n::tr_shared("assistant_look_err_invalid", &[]),
            Some("look_undo_missing") => crate::i18n::tr_shared("assistant_look_err_undo_missing", &[]),
            Some("look_unavailable") => crate::i18n::tr_shared("assistant_look_err_unavailable", &[]),
            Some("look_image_unsupported") => crate::i18n::tr_shared("assistant_look_image_unsupported", &[]),
            Some("look_image_too_large") => crate::i18n::tr_shared("assistant_look_image_too_large", &[]),
            Some("look_image_dimensions") => crate::i18n::tr_shared("assistant_look_image_dimensions", &[]),
            // A falha é de um serviço de fora: só o motivo que ele deu diz o que houve.
            Some("assistant_agenda_unreadable") => format!("{} — {}", crate::i18n::tr_shared("assistant_agenda_err_unreadable", &[]), error.detail),
            Some("look_drawing_busy") => crate::i18n::tr_shared("assistant_create_err_busy", &[]),
            Some("look_drawing_no_codex") => crate::i18n::tr_shared("assistant_create_err_no_codex", &[]),
            Some("look_drawing_limit") => crate::i18n::tr_shared("assistant_create_err_limit", &[]),
            Some("look_drawing_refused") => crate::i18n::tr_shared("assistant_create_err_refused", &[]),
            Some("look_drawing_timeout") => crate::i18n::tr_shared("assistant_create_err_timeout", &[]),
            Some("look_drawing_gone") => crate::i18n::tr_shared("assistant_create_err_gone", &[]),
            Some("look_drawing_failed") => format!("{} — {}", crate::i18n::tr_shared("assistant_create_err_failed", &[]), error.detail),
            Some("assistant_pending_closed") => crate::i18n::tr_shared("assistant_inbox_err_closed", &[]),
            _ if error.uncertain => tr("assistant_err_uncertain"),
            _ => Self::failure(error),
        }
    }

    fn run_assistant(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        if !self.assistant.busy.insert("run".into()) { return; }
        self.assistant.notice = None;
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["assistant", "run"], None, TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                this.assistant.busy.remove("run");
                match result {
                    Ok(_) => this.reload_assistant_owner(cx),
                    Err(error) => {
                        this.assistant.notice = Some(Self::assistant_failure(&error).into());
                        this.assistant_page_run_failed(&error);
                        if error.code.as_deref() == Some("assistant_disabled") { this.discover_assistant(cx); }
                    }
                }
            });
    }

    /// Ocultar ou Aprovar: a resposta é o cartão novo; 409 de cartão que não está aberto é "já feito", e a conversa relida
    /// mostra como ficou.
    fn assistant_card_action(&mut self, card: String, action: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        self.assistant_card_action_on(api, card, action, None, cx);
    }

    fn assistant_card_action_on(&mut self, api: Api, card: String, action: &'static str, body: Option<Value>, cx: &mut Context<Self>) {
        if !self.assistant.busy.insert(card.clone()) { return; }
        self.assistant.card_errors.remove(&card);
        let id = card.clone();
        let timeout = if action == "approve" { APPROVE_TIMEOUT } else { TIMEOUT };
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["assistant", "cards", &id, action], body, timeout).await }, cx,
            move |this: &mut Self, result, cx| {
                this.assistant.busy.remove(&card);
                match result {
                    Ok(value) => match serde_json::from_value::<Card>(value) {
                        Ok(updated) => this.assistant_replace_card(updated),
                        Err(_) => this.load_assistant_messages(false, cx),
                    },
                    Err(error) if matches!(
                        error.code.as_deref(),
                        Some("assistant_card_not_open" | "assistant_card_expired" | "assistant_card_superseded")
                    ) => this.load_assistant_messages(false, cx),
                    Err(error) => {
                        this.assistant.card_errors.insert(card, Self::assistant_failure(&error));
                        // O Aprovar sem resposta pode ter saído, e o recusado por configuração mudou o cartão: o servidor diz.
                        this.load_assistant_messages(false, cx);
                    }
                }
            });
    }

    fn assistant_replace_card(&mut self, updated: Card) {
        if let Some(pending) = self.known_pending(|p| p.ask.is_some() && [&p.reply_card, &p.task_card].into_iter().flatten().any(|card| *card == updated.id)) {
            let (id, decided) = (pending.id.clone(), self.decision(pending));
            match card_decides(&updated) {
                Some(true) => if let Some(decided) = decided { self.assistant.inbox.decisions.add(decided); },
                Some(false) => self.assistant.inbox.decisions.cancel(&id),
                None => {}
            }
        }
        // O cartão da gaveta pode ser de uma mensagem que a conversa ainda não carregou.
        if let Some(Ok(items)) = self.assistant.cards_inbox.items.value.as_mut() {
            for item in items.iter_mut().filter(|item| item.card.id == updated.id) { item.card = updated.clone(); }
            items.retain(|item| card_open(&item.card));
        }
        let Some(Ok(list)) = self.assistant.messages.value.as_mut() else { return };
        if !list.iter().any(|m| m.card.as_ref().is_some_and(|c| c.id == updated.id)) { return; }
        for card in Rc::make_mut(list).iter_mut().filter_map(|m| m.card.as_mut()).filter(|c| c.id == updated.id) { *card = updated.clone(); }
    }

    /// O cartão `id` na conversa ou na gaveta, achado na hora do clique.
    fn assistant_card(&self, id: &str) -> Option<&Card> {
        self.assistant.messages.ok().and_then(|list| list.iter().rev().find_map(|m| m.card.as_ref().filter(|c| c.id == id)))
            .or_else(|| self.assistant.cards_inbox.items.ok()?.iter().map(|item| &item.card).find(|c| c.id == id))
    }

    /// A sessão do Iniciar nasceu: só agora o cartão vira `started` (cancelar o diálogo não marca nada), e guarda o nome
    /// dela para o "Abrir sessão" do cartão.
    pub(super) fn assistant_task_started(&mut self, server: &str, card: String, session: Option<String>, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == server).map(|m| m.api.clone()).or_else(|| self.machine_api(server)) else { return };
        self.assistant_card_action_on(api, card, "start", session.map(|session| json!({ "session": session })), cx);
    }

    /// "Abrir sessão": a sessão na máquina `server`, como o clique na lista; a página sai com a troca.
    pub(super) fn open_assistant_session_on(&mut self, server: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = super::sidebar::Target::new(&server, &name);
        // A página fecha antes: com a sessão já aberta por trás não há troca que a tire, e o foco iria para um campo coberto.
        if self.target_session(&target).is_some() {
            self.assistant.open = false;
            self.open_target(&target, window, cx);
            cx.notify();
        } else if self.is_active_key(&server) { window.push_notification(Notification::warning(tr("search_session_gone").replace("{name}", &name)), cx); }
        // Lista de outra máquina ainda não lida: abre quando ela chegar.
        else {
            self.assistant.open = false;
            self.open_remote(&server, name, window, cx);
        }
    }

    /// Abre ou fecha a faixa de rodadas sem novidade; aberta, pede as chamadas das rodadas que ainda não vieram.
    fn toggle_assistant_quiet(&mut self, key: String, rounds: Vec<String>, open: bool, cx: &mut Context<Self>) {
        if !open { self.assistant.quiet_open.remove(&key); return; }
        self.assistant.quiet_open.insert(key);
        for round in rounds {
            if !self.assistant.rounds.get(&round).is_some_and(|r| r.loading || r.ok().is_some()) { self.load_assistant_round(round, cx); }
        }
    }

    fn load_assistant_round(&mut self, round: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        let mut remote = Remote::default();
        let seq = remote.start();
        self.assistant.rounds.insert(round.clone(), remote);
        let id = round.clone();
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "rounds", &id], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            let value = match result {
                Ok(value) => serde_json::from_value::<Round>(value).map(Some).map_err(|_| tr("invalid_response")),
                Err(error) if error.status == Some(404) => Ok(None),
                Err(error) => Err(Self::failure(&error)),
            };
            if let Some(remote) = this.assistant.rounds.get_mut(&round) { remote.finish(seq, value); }
        });
    }

    /// "Ligar o Assistente" da tela desligada: da primeira vez, pela abertura, que liga na terceira tela.
    fn enable_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant_onboarding_seen() { return self.open_assistant_onboarding(true, window, cx); }
        self.enable_assistant_then(window, cx, |this, result, _, _| if let Err(error) = result { this.assistant.notice = Some(error.into()) });
    }

    /// Liga como o interruptor das Configurações: na dona, na escolhida ou na que o Beta apontaria, com o Beta ligado
    /// antes se preciso; `then` recebe o erro já em texto.
    fn enable_assistant_then(&mut self, window: &mut Window, cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Window, &mut Context<Self>) + 'static) {
        self.assistant.notice = None;
        self.set_assistant_everywhere(true, window, cx, then);
    }
}

/// Erro na coluna da conversa com o "tentar de novo", como a faixa de erro da sessão.
fn assistant_error(error: String, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    in_column(div().py_2().flex().flex_wrap().items_center().gap_2().text_sm().text_color(theme::warning()).whitespace_normal().child(error)
        .child(Button::new("assistant-retry").small().ghost().label(tr("retry")).on_click(retry)))
}

fn faint_line(text: String) -> Div { div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(text) }

impl Hangar {
    /// O botão da barra de cima: ✦ Assistente e o que o dono ainda não viu (cartões e pendências).
    pub(super) fn render_assistant_button(&self, online: bool, cx: &mut Context<Self>) -> AnyElement {
        let running = self.assistant_owner().and_then(|m| m.status.ready()).is_some_and(|s| s.running) || self.assistant.busy.contains("run");
        topbar_button(self.assistant.open, self.assistant_unseen_cards(), running, self.assistant.ping, online, cx)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_assistant(window, cx)))
            .into_any_element()
    }
}

/// O botão ✦ Assistente da barra de cima com o que ainda não foi visto, sem o clique; a novidade desenha o mesmo. `ping` é o
/// item novo (sequência, quando): a marca solta o pulso e o número pulsa.
pub(crate) fn topbar_button(on: bool, count: usize, running: bool, ping: Option<(u64, Instant)>, online: bool, cx: &App) -> Button {
    let label = unseen_label(tr("assistant_title"), count);
    let ink = if on { theme::accent_text() } else { theme::muted() };
    Button::new("topbar-assistant")
        .custom(ButtonCustomVariant::new(cx)
            .color(if on { theme::accent_dim() } else { transparent_black() })
            .foreground(if on { theme::accent_text() } else { theme::muted() })
            .hover(theme::hover()).active(theme::hover()))
        .h(px(26.)).px(px(8.)).rounded(px(6.)).disabled(!online).selected(on)
        .when(on, |el| el.bg(theme::accent_dim()).border_1().border_color(theme::accent().opacity(0.35)))
        .accessibility_label(label.clone()).tooltip(label)
        .child(div().flex().items_center().gap(px(5.)).text_size(px(12.))
            .child(AssistantMark::new("topbar-assistant-mark", 14., if running { MarkMode::Running } else { MarkMode::Still })
                .colors(ink, ink).ping(ping.map(|(_, at)| at)))
            .child(tr("assistant_title"))
            .children(unseen_badge(count, ping, cx)))
}

/// O nome do botão com o que ainda não foi visto, para o leitor de tela e a dica.
pub(super) fn unseen_label(name: String, count: usize) -> String {
    match count {
        0 => name,
        1 => format!("{name}, {}", tr_shared("assistant_unseen_one", &[])),
        n => format!("{name}, {}", tr_shared("assistant_unseen", &[("count", &n.to_string())])),
    }
}

/// O número do que ainda não foi visto; sem nada, nenhum.
pub(super) fn unseen_badge(count: usize, ping: Option<(u64, Instant)>, cx: &App) -> Option<AnyElement> {
    if count == 0 { return None; }
    let badge = div().min_w(px(16.)).h(px(16.)).px(px(4.)).rounded_full().bg(theme::accent())
        .text_color(theme::on_accent()).text_size(px(10.5)).flex().items_center().justify_center().child(count.to_string());
    // Item novo: o número pulsa duas vezes. A GPUI não escala `div`: cresce a pílula e a letra.
    Some(match ping.filter(|_| !cx.reduce_motion()) {
        Some((seq, _)) => badge.with_animation(SharedString::from(format!("assistant-badge-{seq}")), Animation::new(motion::ASSISTANT_BADGE.duration()),
            |el, t| { let bump = (t * std::f32::consts::TAU).sin().abs(); el.min_w(px(16. + 4. * bump)).h(px(16. + 4. * bump)).text_size(px(10.5 + 2. * bump)) })
            .into_any_element(),
        None => badge.into_any_element(),
    })
}

impl Hangar {
    pub(super) fn render_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Ligado sozinho e nunca apresentado: a abertura aparece por cima uma vez.
        if matches!(self.assistant_view(), View::Ready(..)) && !self.assistant.onboarding_shown && !self.assistant_onboarding_seen() {
            self.assistant.onboarding_shown = true;
            cx.defer_in(window, |this, window, cx| this.open_assistant_onboarding(false, window, cx));
        }
        let view = self.assistant_view();
        let drawer = if self.assistant.cards_inbox.open { board::DRAWER } else { 0. };
        let header = self.render_assistant_header(&view, f32::from(window.viewport_size().width) - drawer < HEADER_LABELS, cx);
        let retry = cx.listener(|this, _, _, cx| this.discover_assistant(cx));
        let away = self.board_away();
        let (body, ready) = match &view {
            _ if away.is_some() => (None, None),
            // Texto parado, como o "Carregando" da conversa: sem peça animada que siga girando depois.
            View::Loading => (Some(in_column(div().py_2().text_sm().text_color(theme::muted()).child(tr("loading"))).into_any_element()), None),
            View::NoMachine => (Some(assistant_error(tr("assistant_err_no_machine"), retry).into_any_element()), None),
            View::Unreachable(labels) => (Some(assistant_error(tr("assistant_err_unreachable").replace("{maquinas}", &labels.join(", ")), retry).into_any_element()), None),
            View::Off => (Some(self.render_assistant_off(cx)), None),
            // O que depende do estado sai aqui, emprestado: a conversa, que mexe na página, vem depois.
            View::Ready(_, status) => {
                let typing = (status.running || self.assistant.busy.contains("run")).then(|| self.render_assistant_typing());
                (None, Some((self.render_assistant_apps(status, cx), typing, self.render_assistant_composer(status, window, cx))))
            }
        };
        let view_ready = matches!(view, View::Ready(..));
        let (body, bottom) = match (body, ready) {
            (Some(body), _) => (body, None),
            (None, Some((_, _, composer))) if self.assistant_board_shown() => (self.render_board(Some(composer), None, window, cx), None),
            (None, Some((apps, typing, composer))) => (self.render_assistant_feed(apps, typing, window, cx), Some(composer)),
            (None, None) => (self.render_board(None, away, window, cx), None),
        };
        let drawer = if view_ready { self.render_assistant_cards_drawer(window, cx) } else { None };
        let main = div().flex_1().min_w_0().h_full().flex().flex_col().child(header)
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .children(bottom);
        let sheet = if view_ready { self.render_look_sheet(window, cx) } else { None };
        page_frame(div().relative().size_full().overflow_hidden().flex().flex_row().child(main).children(drawer).children(sheet))
    }

    /// O cabeçalho da sessão: avatar ✦, nome, máquina, a descrição embaixo e, à direita, o selo de estado, Rodar agora
    /// e as configurações. `narrow`: os botões ficam só com o ícone, e o nome deles na dica.
    fn render_assistant_header(&self, view: &View, narrow: bool, cx: &mut Context<Self>) -> Div {
        let named = |button: Button, label: String| if narrow { button.accessibility_label(label.clone()).tooltip(label).w(px(28.)).h(px(28.)).px_0() } else { button.label(label) };
        let beta = appearance::conversation_beta();
        let ready = match view { View::Ready(machine, status) => Some((*machine, *status)), _ => None };
        let running = ready.is_some_and(|(_, s)| s.running) || self.assistant.busy.contains("run");
        let state = match ready { Some(_) if running => "working", Some(_) => "idle", None => "" };
        // Parada sem respirar; o radar quando ele trabalha ou há item não visto esperando o dono.
        let busy = running || self.assistant_unseen_cards() > 0;
        let avatar = AssistantMark::new("assistant-avatar", 40., if busy { MarkMode::Running } else { MarkMode::Still }).plate()
            .ping(self.assistant.ping.map(|(_, at)| at));
        let machine = ready.map(|(m, s)| if s.machine.is_empty() { m.label.clone() } else { s.machine.clone() });
        let place = machine.map(|machine| if beta {
            div().min_w_0().flex().items_center().gap(px(6.)).text_size(px(14.)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::Server, 14., theme::muted())).child(div().min_w_0().truncate().child(machine))
        } else {
            div().min_w_0().flex().items_center().gap(px(4.)).text_color(theme::faint())
                .child(chrome::small_icon(IconName::Monitor, 12., theme::faint())).child(div().min_w_0().truncate().child(machine))
        });
        let silence = ready.and_then(|(machine, _)| machine.silence());
        let stale = silence.is_some();
        let description = silence.unwrap_or_else(|| tr("assistant_description"));
        let description = div().id("assistant-description").h(px(super::session_description::LINE_HEIGHT)).min_w_0().flex().items_center()
            .text_xs().text_color(if stale { theme::warning() } else { theme::muted() }).child(div().min_w_0().truncate().child(description));
        let chip = ready.map(|_| if beta { chrome::beta_state_chip(state, tr(&format!("beta_chip_{state}")), None) }
            else { chrome::state_chip(state, tr(&format!("chip_{state}")), true) });
        let waiting = self.assistant_waiting_text();
        let inbox_open = self.assistant.cards_inbox.open;
        let inbox_btn = (ready.is_some() && self.assistant_supports_cards_inbox() && (waiting.is_some() || inbox_open)).then(|| {
            let label = waiting.unwrap_or_else(|| crate::i18n::tr_shared(if self.assistant_supports_inbox() { "assistant_inbox_title" } else { "assistant_cards_inbox_title" }, &[]));
            named(Button::new("assistant-open-cards-btn").ghost().small().selected(inbox_open).icon(IconName::Lightbulb), label)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_assistant_cards_inbox(cx)))
                .into_any_element()
        });
        let actions = ready.map(|_| [
            named(Button::new("assistant-run").ghost().small().icon(IconName::RefreshCw), tr("assistant_run_now")).loading(running).disabled(running)
                .on_click(cx.listener(|this, _, _, cx| this.run_assistant(cx))).into_any_element(),
            chrome::icon_button("assistant-settings", IconName::Settings, tr("assistant_settings_title"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(super::settings::Page::Assistant, window, cx))).into_any_element(),
        ]);
        let look = (ready.is_some() && self.assistant_supports_look()).then(|| {
            let (conversation, sheet) = (self.assistant.board.conversation, self.assistant.board.sheet);
            let open = Button::new("assistant-look").outline().h(px(34.)).px(px(13.)).rounded(px(10.)).selected(sheet).icon(Icon::new(IconName::Palette).size(px(18.)));
            let open = named(open, tr_shared("assistant_look_open", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_look_sheet(window, cx)));
            [named(Button::new("assistant-conversation").ghost().small().icon(IconName::MessageSquare), tr_shared("assistant_board_conversation", &[])).selected(conversation)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_board_conversation(cx))).into_any_element(),
                popup::anchor(div().flex_shrink_0(), crate::tour::anchors::ASSISTANT_LOOK).child(open).into_any_element()]
        });
        div().h(px(SESSION_HEADER_HEIGHT)).pl(px(20.)).pr(px(12.)).flex_shrink_0().flex().items_center().gap(px(12.))
            .when(theme::is_floating(), |el| el.mx(px(4.)))
            .child(avatar)
            .child(div().flex_1().min_w_0().flex().flex_col().justify_center()
                .child(div().min_w_0().flex().items_center().gap(px(10.))
                    .child(div().map(|el| if narrow { el.min_w_0().truncate() } else { el.flex_shrink_0() }).font_weight(FontWeight::SEMIBOLD).when(beta, |el| el.text_size(px(17.))).child(tr("assistant_title")))
                    .children(place))
                .child(description))
            .children(chip)
            .children(inbox_btn)
            .children(actions.into_iter().flatten())
            .children(look.into_iter().flatten())
    }

    fn render_assistant_notice(&self) -> Option<Stateful<Div>> {
        self.assistant.notice.clone().map(|notice| div().id("assistant-notice").role(Role::Alert).py_1().text_xs()
            .text_color(theme::warning()).whitespace_normal().child(notice.text))
    }

    fn render_assistant_off(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.assistant.busy.contains("enable");
        div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.)).px(px(24.))
            .child(AssistantMark::new("assistant-off-mark", 60., MarkMode::Idle).plate())
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("assistant_off_title")))
            .child(div().max_w(px(420.)).text_center().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("assistant_off_body")))
            .child(Button::new("assistant-enable").primary().label(tr("assistant_enable")).loading(busy).disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.enable_assistant(window, cx))))
            .children(self.render_assistant_notice())
            .into_any_element()
    }

    /// A lista que o desenho usa: a guardada, ou refeita (e o que era de mensagem que saiu, podado) quando a lista mudou.
    fn assistant_feed(&mut self, list: &Rc<Vec<Message>>) -> Rc<FeedCache> {
        if let Some(feed) = &self.assistant.feed && Rc::ptr_eq(&feed.list, list) { return feed.clone(); }
        let feed = Rc::new(FeedCache::new(list.clone(), &self.assistant.pendings));
        let ids: HashSet<&str> = list.iter().map(|m| m.id.as_str()).collect();
        // `texts` e `cited_open` guardam `<id>` e `<id>#<n>`.
        let live = |key: &String| ids.contains(key.rsplit_once('#').map_or(key.as_str(), |(id, _)| id)) || ids.contains(key.as_str());
        let a = &mut self.assistant;
        a.texts.retain(|key, _| live(key));
        a.cited_open.retain(|key| live(key));
        a.arrival.retain(|key, _| ids.contains(key.as_str()));
        a.filtered_open.retain(|key| ids.contains(key.as_str()));
        a.feed = Some(feed.clone());
        feed
    }

    fn render_assistant_feed(&mut self, apps: Option<AnyElement>, typing: Option<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // No fim (ou sem rolagem): o que chegar desce junto e as novidades contadas somem.
        let (offset, max) = (self.assistant.scroll.offset().y, self.assistant.scroll.max_offset().y);
        self.assistant.at_bottom = max <= px(1.) || -offset >= max - px(32.);
        if self.assistant.at_bottom { self.assistant.unseen = 0; }
        let mut rows: Vec<AnyElement> = apps.into_iter().collect();
        let list = match &self.assistant.messages.value {
            None => { rows.push(in_column(div().py_2().text_sm().text_color(theme::muted()).child(tr("loading"))).into_any_element()); None }
            Some(Err(error)) => {
                rows.push(assistant_error(error.clone(), cx.listener(|this, _, _, cx| this.load_assistant_messages(false, cx))).into_any_element());
                None
            }
            Some(Ok(list)) if list.is_empty() => {
                rows.push(in_column(div().py_2().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("assistant_empty"))).into_any_element());
                None
            }
            Some(Ok(list)) => Some(list.clone()),
        };
        if let Some(list) = list {
            let feed = self.assistant_feed(&list);
            for entry in entries(&feed.list) {
                let (key, items) = match entry {
                    Entry::Quiet(run) => (&run[0].id, vec![self.render_assistant_quiet(&run, window, cx)]),
                    Entry::Message(m) => (&m.id, self.render_assistant_message(m, &feed, window, cx)),
                };
                if items.is_empty() { continue; }
                let delay = self.assistant.arrival.get(key).copied().unwrap_or(0);
                let shown = motion::enter(SharedString::from(format!("assistant-in-{key}")), motion::ASSISTANT_ENTER.after(delay), window, cx);
                rows.push(motion::rise_in(div().w_full().flex().flex_col().children(items), shown).into_any_element());
            }
        }
        rows.extend(typing);
        let news = self.render_assistant_news(cx);
        let undo = self.render_suggestion_undo(cx);
        let drawer_closed = !self.assistant.cards_inbox.open;
        let batch_undo = drawer_closed.then(|| self.render_cards_inbox_undo(cx)).flatten();
        let toasts = if drawer_closed { self.render_inbox_toasts(cx) } else { Vec::new() };
        div().relative().flex_1().min_h_0().flex().flex_col()
            .child(div().id("assistant-feed").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.assistant.scroll)
                .child(div().w_full().pt(px(8.)).pb(px(16.)).flex().flex_col().children(rows)))
            .children(news)
            .children(undo)
            .children(batch_undo)
            .children(toasts)
            .into_any_element()
    }

    /// O markdown da mensagem, guardado entre quadros como o da conversa.
    pub(super) fn assistant_text_view(&mut self, id: &str, source: &str, cx: &mut Context<Self>) -> Entity<TextViewState> {
        match self.assistant.texts.get_mut(id) {
            Some((text, view)) => {
                if text != source { view.update(cx, |view, cx| view.set_text(source, cx)); *text = source.to_owned(); }
                view.clone()
            }
            None => {
                let view = cx.new(|cx| TextViewState::markdown(source, cx));
                self.assistant.texts.insert(id.to_owned(), (source.to_owned(), view.clone()));
                view
            }
        }
    }

    /// A mensagem como na conversa da sessão: a do dono na bolha do usuário, a do Assistente (e a de boas-vindas) como
    /// o texto do agente, com hora e copiar ao passar o mouse; o cartão vem embaixo, no material das perguntas.
    fn render_assistant_message(&mut self, m: &Message, feed: &FeedCache, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(done) = &m.done {
            out.push(row_frame(self.render_done_action(m, done, cx), true, None).into_any_element());
            return out;
        }
        let user = m.kind == MessageKind::Owner;
        let attached = user && !m.attachments.is_empty();
        let pendings = if user { None } else { self.render_assistant_pendings(m, feed, cx) };
        if !m.text.trim().is_empty() || attached || pendings.is_some() {
            let dotted = !user && appearance::get().tool_look == appearance::ToolLook::Terminal;
            let blocks = feed.blocks.get(&m.id).map(Vec::as_slice).unwrap_or_default();
            let framed = pendings.is_some();
            let plain = !m.summary && !framed && blocks.iter().all(|b| matches!(b, Block::Text(_)));
            let content = if user || plain {
                // Os anexos do dono como na bolha da sessão: miniaturas acima do texto e os outros arquivos embaixo.
                let (thumbs, files) = if attached { self.render_assistant_attachments(m, cx) } else { (None, Vec::new()) };
                let text = (!m.text.trim().is_empty()).then(|| {
                    if user && !m.mentions.is_empty() {
                        self.render_owner_mention_text(&m.id, &m.text, &m.mentions, cx)
                    } else {
                        let view = self.assistant_text_view(&m.id, &m.text, cx);
                        chat_text(&view, cx).into_any_element()
                    }
                });
                conversation_text(div().flex().flex_col().gap_2(), user).children(thumbs).children(text).children(files)
            } else {
                // No resumo só o texto abre espaço para o desenho do canto; as linhas das pendências vão de lado a lado.
                let body = div().flex().flex_col().child(self.render_assistant_blocks(&m.id, blocks, feed, window, cx).when(m.summary, |el| el.pr(px(52.))))
                    .children(pendings);
                // O resumo da manhã vai no cartão dele, com o desenho no canto; a mensagem com pendências, no mesmo cartão sem ele.
                let body = if m.summary { summary_frame(body) } else if framed { pending::pending_frame(body) } else { body };
                conversation_text(div().flex().flex_col().gap_2(), false).child(body)
            };
            let copy = m.text.clone();
            let actions = div().h(px(24.)).flex().items_center().gap_1().when(dotted, |el| el.pl(px(15.))).opacity(0.).group_hover(ROW_GROUP, |s| s.opacity(1.))
                .child(div().text_xs().text_color(theme::faint()).child(when(&m.at)))
                .child(CopyButton { id: SharedString::from(format!("assistant-copy-{}", m.id)).into(), value: std::rc::Rc::new(move |_: &App| copy.clone()), labeled: false });
            let row = div().id(SharedString::from(format!("assistant-message-{}", m.id))).group(ROW_GROUP).w_full().flex().flex_col().gap_2()
                .map(|el| if user { el.items_end().child(user_bubble(content)) }
                    else if dotted { el.child(terminal_look::assistant_text_row(content, conversation_line(false))) }
                    else { el.child(content) })
                .child(actions);
            out.push(row_frame(row.into_any_element(), true, None).into_any_element());
        }
        if let Some(card) = m.card.as_ref().filter(|c| (c.state != CardState::Hidden || c.is_expired() || c.is_superseded()) && !feed.cited.contains(&c.id)) {
            let view = self.render_assistant_card(card, feed, window, cx);
            // O cartão de ação já vem na coluna da conversa; o de sugestão solto (o da rodada que ainda escreve, antes do
            // resumo citá-lo) entra nela também, com a largura que terá depois.
            out.push(if matches!(card.body, CardBody::Task { .. }) { in_column(view).py(px(6.)).into_any_element() } else { view });
        }
        if let Some(undo) = self.assistant.board.undo_of(&feed.list, m) { out.push(in_column(self.render_look_change(undo, cx)).py(px(4.)).into_any_element()); }
        out
    }

    /// Os anexos de uma mensagem do dono, lidos do cofre do Assistente: imagens em miniatura, que abrem no visor, e os
    /// outros arquivos no cartão de arquivo, com Abrir e Baixar.
    fn render_assistant_attachments(&mut self, m: &Message, cx: &mut Context<Self>) -> (Option<AnyElement>, Vec<AnyElement>) {
        let (row, key) = (format!("assistant-{}", m.id), assistant_key());
        let (images, files): (Vec<&String>, Vec<&String>) = m.attachments.iter().partition(|name| composer::previewable(name));
        let images = images.into_iter().map(|name| Source::Assistant(name.clone())).collect();
        let thumbs = self.render_thumbs(&row, Some(key.clone()), images, cx);
        let files = files.into_iter().enumerate()
            .map(|(n, name)| self.session_file_card(&row, n, Some(&key), Source::Assistant(name.clone()), name.clone(), cx)).collect();
        (thumbs, files)
    }

    /// Rodadas sem novidade seguidas: uma faixa só, no cartão da faixa do grupo, que abre e mostra o que cada uma conferiu.
    fn render_assistant_quiet(&mut self, run: &[&Message], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = run[0].id.clone();
        let times: Vec<String> = run.iter().map(|m| when(&m.at)).collect();
        let title = quiet_title(&times, (run.len() == 1).then(|| run[0].text.as_str()));
        let title = match pending::quiet_open(run.last().and_then(|m| m.open_pendings)) { Some(open) => format!("{title} · {open}"), None => title };
        let expanded = self.assistant.quiet_open.contains(&key);
        let rounds: Vec<String> = run.iter().filter_map(|m| m.round.clone()).collect();
        let focus = window.use_keyed_state(SharedString::from(format!("assistant-quiet-focus-{key}")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let weak = cx.entity().downgrade();
        let toggle_key = key.clone();
        let header = AccordionTrigger::new(SharedString::from(format!("assistant-quiet-{key}"))).open(expanded).track_focus(&focus)
            .flex().items_center().gap(px(10.)).min_w_0().px(px(10.)).py(px(7.)).cursor_pointer().hover(|el| el.bg(theme::hover()))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .aria_label(title.clone())
            .on_change(move |open, _, _, cx| {
                let (key, rounds) = (toggle_key.clone(), rounds.clone());
                let _ = weak.update(cx, |this, cx| { this.toggle_assistant_quiet(key, rounds, open, cx); cx.notify(); });
            })
            .child(chrome::small_icon(if expanded { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted()))
            .child(chrome::small_icon(IconName::Clock, 14., theme::muted()))
            .child(div().min_w_0().truncate().text_color(theme::muted()).child(title));
        let list = expanded.then(|| div().id(SharedString::from(format!("assistant-quiet-list-{key}"))).max_h(px(320.)).overflow_y_scroll()
            .flex().flex_col().py(px(4.)).border_t_1().border_color(theme::border())
            .children(run.iter().map(|m| {
                let text = if m.text.trim().is_empty() { tr("assistant_quiet") } else { m.text.trim().to_owned() };
                let remote = m.round.as_ref().and_then(|r| self.assistant.rounds.get(r));
                let body = match round_steps::round_body(m.round.as_deref(), remote) {
                    round_steps::RoundBody::Lines(lines) => div().flex().flex_col().gap(px(3.)).children(round_steps::raw_lines(lines)),
                    round_steps::RoundBody::Steps(round) => self.render_round_steps(round, round_steps::quiet_result_shown(m.open_pendings), window, cx),
                };
                div().flex().flex_col().gap(px(3.)).mx(px(4.)).px(px(8.)).py(px(7.))
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
                        .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(when(&m.at))).child("·")
                        .child(div().min_w_0().truncate().child(text)))
                    .child(body)
            })));
        in_column(super::linked_children::linked_frame().child(header).children(list)).py_1().into_any_element()
    }

    /// O cartão da conversa: a tarefa vira o cartão de sugestão; a ação, o cartão de pedido com Ocultar e Aprovar ligados.
    fn render_assistant_card(&self, card: &Card, feed: &FeedCache, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if matches!(card.body, CardBody::Task { .. }) { return self.render_suggestion_card(&format!("card-{}", card.id), card, &[], feed, window, cx); }
        if help::is_help_create(card) { return self.render_help_card(card, cx); }
        let busy = self.assistant.busy.contains(&card.id);
        let error = self.assistant.card_errors.get(&card.id).cloned();
        let (hide, go_id) = (card.id.clone(), card.id.clone());
        card_view(card, busy, error, |hide_button, go| [
            hide_button.on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(hide.clone(), "hide", cx))),
            go.on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(go_id.clone(), "approve", cx))),
        ])
    }
}

/// O `integration` do cartão de ação que o Assistente propõe pelo Hangar (`mcp::HANGAR` no servidor).
const HANGAR_INTEGRATION: &str = "Hangar";

/// A prévia em frase da ação do Hangar ("Recado para x:\n\ntexto"): o título sem os dois-pontos e o resto. `None` para a
/// prévia crua (argumentos `chave: valor`, de ferramenta sem frase), que segue como código. A frase começa com maiúscula; a
/// prévia crua, com o nome do argumento.
fn hangar_preview_parts(preview: &str) -> Option<(String, Option<String>)> {
    if !preview.chars().next().is_some_and(char::is_uppercase) { return None; }
    Some(match preview.split_once("\n\n") {
        Some((head, text)) if !head.contains('\n') => (head.strip_suffix(':').unwrap_or(head).to_owned(), Some(text.to_owned()).filter(|t| !t.trim().is_empty())),
        _ if preview.contains('\n') => return None,
        _ => (preview.to_owned(), None),
    })
}

/// O cartão de pedido da conversa (o de plano e opções) para tarefa e ação: título na faixa, conteúdo e as ações
/// embaixo. `wire` liga Ocultar e a ação principal; a novidade os deixa sem clique.
pub(crate) fn card_view(card: &Card, busy: bool, error: Option<String>, wire: impl FnOnce(Button, Button) -> [Button; 2]) -> AnyElement {
    let (title, body, primary) = match &card.body {
        CardBody::Task { title, context, cwd, provider, links, .. } => {
            let place: Vec<String> = cwd.iter().cloned().chain(provider.as_deref().map(|p| super::create::provider_name(p).to_owned())).collect();
            (tr("assistant_card_task"), div().flex().flex_col().gap(px(6.))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title.clone()))
                .child(div().text_sm().text_color(theme::body_text()).whitespace_normal().child(context.clone()))
                .when(!place.is_empty(), |el| el.child(faint_line(place.join(" · "))))
                .children(links.iter().map(|link| faint_line(link.clone()))),
             tr("assistant_start"))
        }
        // A ação do Hangar se lê como frase: o título dela em cima e o texto que vai junto em citação, como no cartão de ação
        // feita. Só a integração mostra os argumentos como código.
        CardBody::Action { integration, preview, .. } if integration == HANGAR_INTEGRATION && hangar_preview_parts(preview).is_some() => {
            let (head, text) = hangar_preview_parts(preview).unwrap_or_default();
            (tr("assistant_card_action"), div().flex().flex_col().gap(px(6.))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(head))
                .children(text.map(|text| div().pl(px(10.)).border_l_2().border_color(theme::border_strong()).text_sm()
                    .text_color(theme::body_text()).whitespace_normal().child(text))),
             tr("assistant_approve"))
        }
        CardBody::Action { integration, tool, preview, .. } => (tr("assistant_card_action"), div().flex().flex_col().gap(px(6.))
                .child(faint_line(format!("{integration} · {tool}")))
                .child(div().p(px(10.)).rounded(px(8.)).bg(theme::inset()).font_family(theme::MONO).text_size(px(12.))
                    .text_color(theme::text()).whitespace_normal().child(preview.clone())),
            tr("assistant_approve")),
    };
    let id = card.id.clone();
    let state = state_text(card).map(|text| {
        let color = match card.state { CardState::Failed | CardState::Open => theme::danger_text(), CardState::Uncertain => theme::warning(), _ => theme::muted() };
        div().text_xs().text_color(color).whitespace_normal().child(text)
    });
    let error = error
        .map(|e| div().id(SharedString::from(format!("assistant-card-error-{id}"))).role(Role::Alert).text_xs()
            .text_color(theme::danger_text()).whitespace_normal().child(e));
    let buttons = card_open(card).then(|| wire(
        Button::new(SharedString::from(format!("assistant-hide-{id}"))).small().ghost().label(tr("assistant_hide")).disabled(busy),
        Button::new(SharedString::from(format!("assistant-go-{id}"))).small().primary().label(primary).loading(busy).disabled(busy),
    ));
    let footer = div().flex().flex_wrap().items_center().gap_2()
        .child(div().flex_1().min_w(px(120.)).flex().flex_col().gap_1().children(state).children(error))
        .children(buttons.into_iter().flatten());
    interaction_card_view(title, body.into_any_element(), footer.into_any_element())
}

impl Hangar {
    /// O compositor da sessão (cartão, anexos, campo, anexar, ditado e Enviar) sem o que é só de sessão: comandos,
    /// recentes, modelo, permissão e fila. O rodapé troca pasta, branch e contexto pela agenda do Assistente.
    fn render_assistant_composer(&self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(input) = self.assistant.input.clone() else { return div().into_any_element() };
        let key = assistant_key();
        let beta = appearance::conversation_beta();
        let board = self.assistant_board_shown();
        let sending = self.assistant.busy.contains("send");
        let uploading = self.uploading.contains_key(&key);
        let attached = self.attachments.get(&key).is_some_and(|list| !list.is_empty());
        let empty = input.read(cx).value().trim().is_empty() && !attached;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let paste_target = cx.entity().downgrade();
        let textarea = Textarea::new(&input).appearance(false).disabled(sending)
            .on_paste(move |item, _, cx| paste_target.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false));
        let field = div().id("assistant-composer-field").text_base()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| { if this.move_assistant_mention(-1, cx) { cx.stop_propagation(); } }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| { if this.move_assistant_mention(1, cx) { cx.stop_propagation(); } }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| { if this.accept_assistant_mention(window, cx) { cx.stop_propagation(); } }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| { if this.close_assistant_mention(cx) { cx.stop_propagation(); } }))
            .child(textarea);
        let dictated = AnyInputState::Textarea(input.clone());
        let mic = self.field_mic(&dictated, cx);
        let mic_label = tr(if mic.recording { "dictation_stop" } else if mic.transcribing { "dictation_working" } else { "dictation_start" });
        let microphone = if mic.recording { super::dictation::stop_button() } else { composer_mic(mic_label.clone(), cx) }
            .accessibility_label(mic_label.clone()).tooltip(format!("{mic_label} · {}", tr("dictation_shortcut")))
            .loading(mic.transcribing).disabled(!mic.ready)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_field_dictation(dictated.clone(), window, cx)));
        let [_, attach, _] = composer_icons(cx);
        let attach = attach.disabled(sending || uploading).on_click(cx.listener(|this, _, _, cx| this.pick_files(cx)));
        let use_pill_button = match appearance::get().composer_button {
            appearance::ComposerButton::Auto => beta && !board,
            appearance::ComposerButton::Pill => true,
            appearance::ComposerButton::Circle => false,
        };
        let ready = !empty && !sending && !uploading && !mic.recording && !mic.transcribing;
        let label = tr(if sending { "sending" } else { "send" });
        let send = || if use_pill_button { beta_send_button(ready, label, cx) } else { send_button("assistant-send", ready, label, cx).when(board, |el| el.size(px(38.))) };
        // No quadro, o Enviar tem a cor que a pessoa escolheu.
        let action = match self.board_paint().filter(|_| ready) { Some(colors) => theme::with_page(&colors, send), None => send() }
            .on_click(cx.listener(|this, _, window, cx| this.send_assistant_message(window, cx)));
        let mention_popup = self.render_assistant_mention_popup(window, cx);
        let (above, inline) = if board { (None, Some(field)) } else { (Some(field), None) };
        let card = composer_card(focused)
            .when(beta, |el| el.rounded(px(16.)).pl(px(19.)).pr(px(10.)))
            .when(board, |el| el.rounded(px(18.)).pl(px(19.)).pr(px(10.)).py(px(10.)))
            .children(self.render_attachments(&key, cx))
            .children(self.render_assistant_mention_tray(sending, window, cx))
            .children(above)
            .children(self.render_voices(&key, cx))
            .child(if board {
                // Baixo, para sobrar quadro: os botões ficam na linha do texto e no pé dele quando ele cresce.
                div().flex().items_end().gap(px(6.)).child(div().flex_1().min_w_0().min_h(px(38.)).flex().flex_col().justify_center().children(inline))
                    .child(div().h(px(38.)).flex_shrink_0().flex().items_center().gap(px(6.)).child(attach).child(microphone).child(action))
            } else { composer_control_row([attach.into_any_element(), microphone.into_any_element()], Vec::<AnyElement>::new(), action) });
        let panel = chrome::glass_panel(card, px(if beta { 16. } else { 18. }));
        // O aviso dos anexos (o que não entrou, onde o Baixar salvou) e a falha do ditado deste campo, junto do aviso da página.
        let problems: Vec<Div> = [self.action_feedback.get(&key).cloned(), mic.error.map(|error| (error, true))].into_iter().flatten()
            .map(|(text, error)| div().py_1().text_xs().text_color(if error { theme::warning() } else { theme::muted() }).whitespace_normal().child(text)).collect();
        let notice = self.render_assistant_notice();
        // Sobre o quadro o aviso precisa de fundo próprio: a cor e a imagem de trás são da pessoa.
        let notices = (notice.is_some() || !problems.is_empty()).then(|| div().when(board, |el| el.mb(px(8.)).px(px(12.)).rounded(px(10.)).bg(theme::surface()))
            .children(notice).children(problems));
        let column = if board { div().w_full() } else { column_box() };
        div().id("assistant-composer").relative().flex_shrink_0().w_full().map(|el| if board { el.px(px(40.)).pb(px(24.)) } else { el.px(px(12.)).pb(px(10.)) }).flex().justify_center()
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent_dim()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.read_paths(paths.paths().to_vec(), cx)))
            // A pílula da gravação se põe acima desta âncora, como sobre o compositor da sessão.
            .child(popup::anchor(column.relative().flex().flex_col(), crate::tour::anchors::COMPOSER)
                .when_some(mention_popup, |el, popup| {
                    el.child(div().absolute().left_0().bottom(relative(1.)).pb_2().occlude().child(self.mark_cover(panes::Area::Assistant)).child(popup))
                })
                .children(notices)
                .child(panel)
                .when(!board, |el| el.child(self.render_assistant_footer(status, cx))))
            .into_any_element()
    }

    /// O rodapé do compositor com a agenda: próxima rodada, dias, teto por rodada e cartões abertos.
    fn render_assistant_footer(&self, status: &Status, cx: &mut Context<Self>) -> Div {
        let beta = appearance::conversation_beta();
        let ink = if beta { theme::muted() } else { theme::faint() };
        let item = |icon: IconName, text: String| div().min_w_0().flex().items_center().gap(px(6.))
            .map(|el| if beta { el.text_size(px(13.)) } else { el.text_xs() }).text_color(ink)
            .child(chrome::small_icon(icon, 14., ink)).child(div().max_w(px(240.)).truncate().child(text));
        let settings = &status.settings;
        // A próxima rodada vem da máquina dona, contada no fuso dela.
        let next = status.next_run_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.with_timezone(&Local).naive_local());
        let next = next.map(|next| {
            let at = if next.date() == Local::now().date_naive() { next.format("%H:%M").to_string() } else { next.format("%d/%m %H:%M").to_string() };
            tr("assistant_next_round").replace("{hora}", &at)
        }).unwrap_or_else(|| tr("assistant_no_round"));
        // A máquina antiga não tem o teto de uso: o rodapé não promete uma pausa que ela não faz.
        let quota = self.assistant_owner().is_some_and(Machine::supports_quota)
            .then(|| tr("assistant_quota_round").replace("{n}", &settings.quota_ceiling_pct.to_string()));
        let event = self.assistant.owner.as_ref().and_then(|key| self.assistant.open_cards.get(key).copied());
        let cards = match self.assistant_waiting_text() {
            Some(text) => Some(text),
            None => suggestion::footer_count_text(self.suggestion_open_count(), event),
        };
        composer_footer()
            .child(item(IconName::Clock, next))
            .child(item(IconName::RotateCw, days_label(&settings.weekdays)))
            .children(quota.map(|quota| item(IconName::Gauge, quota)))
            .child(div().flex_1())
            .children(cards.map(|cards| {
                if self.assistant_supports_cards_inbox() {
                    div().id("assistant-footer-cards").cursor_pointer().rounded(px(6.)).px(px(6.)).py(px(2.))
                        .hover(|el| el.bg(theme::hover()))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_assistant_cards_inbox(cx)))
                        .child(item(IconName::Lightbulb, cards))
                        .into_any_element()
                } else {
                    item(IconName::Lightbulb, cards).into_any_element()
                }
            }))
    }
}

/// `HANGAR_NATIVE_PREVIEW=assistant-suggestion` (build de debug): a conversa com um cartão de sugestão aberto, um iniciado e
/// uma pendência com a tarefa dentro, sem servidor; o endereço da dona não responde.
#[cfg(debug_assertions)]
impl Hangar {
    pub(super) fn assistant_suggestion_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_assistant(window, cx);
        let status = Status { machine: "Notebook".into(), settings: Settings { enabled: true, beta: true, ..Settings::default() }, ..Status::default() };
        let api = Api::new("http://127.0.0.1:1", "preview").expect("endereço válido");
        let a = &mut self.assistant;
        a.machines = vec![Machine { key: "Notebook".into(), label: "Notebook".into(), api, status: Probe::Ready(status), failure: None, misses: 0, retry: None, api_level: None,
            capabilities: SettingsCapabilities::default() }];
        (a.owner, a.beta, a.pending) = (Some("Notebook".into()), true, HashSet::new());
        a.checked = Some((self.connection, self.servers.len()));
        let at = chrono::Utc::now().to_rfc3339();
        let task = |id: &str, title: &str, state: &str| serde_json::json!({ "id": id, "type": "task", "state": state, "title": title,
            "context": "Spam, promoções e newsletters lotaram a caixa de entrada. Arquivar as promoções, apagar o spam e sair das listas que você não abre há 3 meses.",
            "cwd": "/home/jefferson", "provider": "claude", "model": "opus", "effort": "high", "links": [],
            "reasons": { "machine": "É onde o Gmail já está ligado." } });
        let mut started = task("k2", "Revisar o PR #1055 do cartão de sugestão", "started");
        started["session"] = "revisar-pr-1055".into();
        started["opened"] = serde_json::json!({ "cwd": "/home/jefferson/pessoal/hangar", "provider": "claude", "model": "opus",
            "effort": "high", "account": "/home/jefferson/.claude-pessoal", "account_auto": true });
        let value = serde_json::json!({
            "messages": [
                { "id": "m1", "at": at, "round": "r1", "kind": "assistant", "text": "", "card": task("k1", "Limpar o Gmail: spam, promoções e inscrições", "open") },
                { "id": "m2", "at": at, "round": "r1", "kind": "assistant", "text": "", "card": started },
                { "id": "m3", "at": at, "round": "r2", "kind": "assistant", "text": "", "card": task("k3", "Gravar o vídeo do Assistente", "open") },
                { "id": "m4", "at": at, "round": "r2", "kind": "assistant", "summary": true, "text": "**Bom dia**\n1 coisa espera você.", "pendings": ["p1"] },
                { "id": "m5", "at": at, "round": "r2", "kind": "assistant", "text": "", "card": { "id": "k5", "type": "action", "state": "open",
                    "integration": "Hangar", "tool": "send", "arguments": { "alvo": "redesign-configuracoes-hangar", "texto": "Acompanhe o CI do PR #1066 até ficar verde e me avise." },
                    "preview": "Recado para redesign-configuracoes-hangar:\n\nAcompanhe o CI do PR #1066 até ficar verde e me avise.", "config_fingerprint": "Hangar" } },
                { "id": "m6", "at": at, "round": "r2", "kind": "assistant", "text": "", "card": { "id": "k6", "type": "action", "state": "open",
                    "integration": "Hangar", "tool": "ferramenta_nova", "arguments": { "alvo": "x" }, "preview": "alvo: x\nmodo: rápido", "config_fingerprint": "Hangar" } },
            ],
            "pendings": [{ "id": "p1", "key": "slack:D1", "kind": "waiting", "source": "slack", "who": "Ana", "title": "Ana pediu o vídeo",
                "why": "DM no Slack", "quote": "consegue fazer o vídeo?", "link": null, "at": at, "state": "open", "session": null, "reply_card": null,
                "task_card": "k3", "snooze_until": null, "resolved_reason": null, "created_at": at, "updated_at": at }],
        });
        self.take_message_pendings(Some(pending::parse_pendings(&value)));
        self.assistant.messages.set(parse_messages(&value).map(Rc::new));
        self.preview_suggestion_lists("Notebook");
        cx.notify();
    }
}

/// `HANGAR_NATIVE_PREVIEW=assistant-done` (build de debug): a conversa com um cartão de cada ação direta do Assistente e
/// dois que falharam, sem servidor.
#[cfg(debug_assertions)]
impl Hangar {
    pub(super) fn assistant_done_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant_suggestion_preview(window, cx);
        let at = chrono::Utc::now().to_rfc3339();
        let next = (chrono::Utc::now() + chrono::Duration::hours(16)).to_rfc3339();
        let done = |id: &str, done: Value| serde_json::json!({ "id": id, "at": at, "round": "r1", "kind": "system", "text": "texto antigo", "done": done });
        let value = serde_json::json!({ "messages": [
            done("d1", serde_json::json!({ "kind": "send", "target": "revisar-pr-1055", "session": "revisar-pr-1055",
                "text": "Pode revisar o cartão de sugestão? O CI passou e falta só a sua leitura antes de mesclar." })),
            done("d2", serde_json::json!({ "kind": "new_session", "target": "limpar-gmail", "session": "limpar-gmail", "cwd": "/home/jefferson",
                "provider": "claude", "effort": "high" })),
            done("d3", serde_json::json!({ "kind": "close_session", "target": "teste-antigo" })),
            done("d4", serde_json::json!({ "kind": "rename_session", "target": "cartao-de-acao", "from": "x-tmp", "session": "cartao-de-acao" })),
            done("d5", serde_json::json!({ "kind": "describe_session", "target": "cartao-de-acao", "session": "cartao-de-acao",
                "text": "Registro de ação do Assistente como cartão" })),
            done("d6", serde_json::json!({ "kind": "task_create", "target": "Resumo do Slack", "when": next })),
            done("d7", serde_json::json!({ "kind": "memory", "target": "Prefiro respostas curtas" })),
            done("d8", serde_json::json!({ "kind": "message", "app": "Slack", "integration": "slack", "logo": "slack", "tool": "send_message",
                "target": "Rafael", "text": "Mando o vídeo na quinta, antes do almoço." })),
            done("d9", serde_json::json!({ "kind": "integration", "app": "Linear", "integration": "linear", "tool": "create_issue", "target": "Create issue" })),
            done("d10", serde_json::json!({ "kind": "new_session", "target": "deploy-prod", "failed": "a máquina Notebook não respondeu" })),
            done("d11", serde_json::json!({ "kind": "message", "app": "Slack", "integration": "slack", "logo": "slack", "target": "#geral",
                "failed": "o Slack recusou: not_in_channel" })),
            done("d12", serde_json::json!({ "kind": "help_create", "target": "ABC-123", "text": "Som de entrada no iOS",
                "url": "https://help.example.com/pm/ABC-123" })),
            done("d13", serde_json::json!({ "kind": "help_comment", "target": "ABC-120", "text": "Conferi no iOS 18: o som toca depois do primeiro toque na tela.",
                "url": "https://help.example.com/pm/ABC-120" })),
            { "id": "d14", "at": at, "round": "r1", "kind": "assistant", "text": "", "card": { "id": "k14", "type": "action", "state": "open",
                "integration": "Hangar", "tool": "help_create", "arguments": { "titulo": "Som de entrada não toca no app iOS",
                    "body": "Na sala de espera do app, o som de paciente entrando não toca no iOS; no web e no Android toca. Esperado: tocar igual nas três.",
                    "tipo": "Bug", "responsavel": "triagem", "versoes": "2.4" },
                "preview": "Criar PM no Help: Som de entrada não toca no app iOS:\n\ntipo: Bug\nresponsavel: triagem\n\nNa sala de espera do app, o som de paciente entrando não toca no iOS; no web e no Android toca. Esperado: tocar igual nas três.",
                "config_fingerprint": "Hangar" } },
        ] });
        self.take_message_pendings(Some(Ok(Vec::new())));
        self.assistant.messages.set(parse_messages(&value).map(Rc::new));
        cx.notify();
    }

    /// `HANGAR_NATIVE_PREVIEW=assistant-mention-popup` e `=assistant-mention-chips` (build de debug):
    /// a tela real do Assistente mostrando o popup `@` com nomes repetidos em máquinas diferentes ou os chips
    /// selecionados no compositor e clicáveis na bolha enviada.
    pub(super) fn assistant_mention_preview(&mut self, with_chips: bool, window: &mut Window, cx: &mut Context<Self>) {
        use super::mention::SessionCandidate;
        self.assistant.onboarding_shown = true;
        self.dictation.clear_config_error();
        self.assistant_suggestion_preview(window, cx);
        let at = chrono::Utc::now().to_rfc3339();
        let m1 = SessionMention {
            token: "@hangar (Notebook)".into(), target: "hangar".into(), name: "hangar".into(),
            machine: Some("notebook-jefferson".into()), machine_label: Some("Notebook".into()),
        };
        let m2 = SessionMention {
            token: "@hangar (PC Casa)".into(), target: "jefferson-felizardo::hangar".into(), name: "hangar".into(),
            machine: Some("jefferson-felizardo".into()), machine_label: Some("PC Casa".into()),
        };
        let value = serde_json::json!({
            "messages": [
                { "id": "am1", "at": at, "round": "r1", "kind": "assistant", "text": "Pronto para despachar recados ou consultar qualquer sessão das suas máquinas." },
                { "id": "am2", "at": at, "round": null, "kind": "owner",
                  "text": "pega o resumo de @hangar (Notebook) e manda pra @hangar (PC Casa) rodar os testes",
                  "mentions": [m1.clone(), m2.clone()] },
                { "id": "am3", "at": at, "round": "r2", "kind": "system", "text": "Recado enviado",
                  "done": { "kind": "send", "target": "jefferson-felizardo::hangar", "session": "jefferson-felizardo::hangar",
                    "text": "Rodar os testes com o resumo que veio do Notebook." } },
                { "id": "am4", "at": at, "round": "r2", "kind": "assistant",
                  "text": "Passei o recado para **hangar** (PC Casa) usando exatamente o alvo da sua menção." },
            ],
            "pendings": [],
        });
        self.take_message_pendings(Some(Ok(Vec::new())));
        self.assistant.messages.set(parse_messages(&value).map(Rc::new));
        let mut candidates = vec![
            SessionCandidate { target: "hangar".into(), name: "hangar".into(), machine: Some("notebook-jefferson".into()),
                source_key: None, machine_label: "Notebook".into(), state: "working".into(), awaiting_reply: false,
                description: "Menção @ unificada no Assistente e sessões".into(), last_activity: 300.0, ambiguous: true },
            SessionCandidate { target: "jefferson-felizardo::hangar".into(), name: "hangar".into(), machine: Some("jefferson-felizardo".into()),
                source_key: None, machine_label: "PC Casa".into(), state: "idle".into(), awaiting_reply: false,
                description: "Revisão do PR #1082 — fila do Codex".into(), last_activity: 240.0, ambiguous: true },
            SessionCandidate { target: "tardis::hangar-site".into(), name: "hangar-site".into(), machine: Some("tardis".into()),
                source_key: None, machine_label: "Tardis".into(), state: "awaiting_input".into(), awaiting_reply: false,
                description: "Build da landing page PT/EN".into(), last_activity: 180.0, ambiguous: false },
            SessionCandidate { target: "jefferson-felizardo::pos-react".into(), name: "pos-react".into(), machine: Some("jefferson-felizardo".into()),
                source_key: None, machine_label: "PC Casa".into(), state: "asleep".into(), awaiting_reply: false,
                description: "Ajuste tela de caixa".into(), last_activity: 90.0, ambiguous: false },
        ];
        super::mention::mark_ambiguous(&mut candidates);
        self.assistant.mention.preview_candidates = Some(candidates);
        if let Some(input) = self.assistant.input.clone() {
            if with_chips {
                let text = "manda pra @hangar (PC Casa) revisar o diff de @hangar (Notebook) ";
                let len = text.len();
                self.assistant.mention.chosen = vec![m2, m1];
                input.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                    state.set_selected_range(len..len, cx);
                });
                self.assistant.mention.close();
            } else {
                let text = "manda pra @han";
                let len = text.len();
                input.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                    state.set_selected_range(len..len, cx);
                    state.focus(window, cx);
                });
                self.refresh_assistant_mention(cx);
            }
        }
        cx.notify();
    }

    /// `HANGAR_NATIVE_PREVIEW=assistant-mention-peek` (build de debug): mostra o mini-cartão Peek aberto sobre
    /// uma pílula de menção na conversa do Assistente.
    pub(super) fn assistant_mention_peek_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant_mention_preview(true, window, cx);
        let peek_mention = SessionMention {
            token: "@hangar (Notebook)".into(), target: "hangar".into(), name: "hangar".into(),
            machine: Some("notebook-jefferson".into()), machine_label: Some("Notebook".into()),
        };
        // A âncora da pílula só grava os limites depois do primeiro desenho; abre o Peek no quadro seguinte.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| {
                this.toggle_mention_peek("owner-mention-am2-1".into(), peek_mention, Some("Notebook".into()), cx);
            });
        }).detach();
    }

    /// `HANGAR_NATIVE_PREVIEW=assistant-mention-demo` (build de debug): roteiro curto e real de microinterações
    /// (abre popup `@`, desliza o realce entre linhas com `↑`/`↓`, seleciona chip com entrada óptica, abre de novo e
    /// pega o segundo chip) para gravação em vídeo na galeria.
    pub(super) fn assistant_mention_demo_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant_mention_preview(false, window, cx);
        // Começa com o campo limpo para gravar a entrada animada do popup ao digitar `@han`.
        if let Some(input) = self.assistant.input.clone() {
            let text = "manda pra ";
            let len = text.len();
            input.update(cx, |state, cx| {
                state.set_value(text, window, cx);
                state.set_selected_range(len..len, cx);
                state.focus(window, cx);
            });
            self.assistant.mention.close();
            self.refresh_assistant_mention(cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let steps: &[(u64, &str)] = &[
                (550, "type:@han"),
                (700, "down"),
                (650, "down"),
                (650, "up"),
                (600, "pick"),
                (700, "append: comparar com @han"),
                (650, "pick"),
            ];
            for &(wait_ms, action) in steps {
                cx.background_executor().timer(Duration::from_millis(wait_ms)).await;
                let ok = this.update_in(cx, |this, window, cx| {
                    match action {
                        "down" => { this.move_assistant_mention(1, cx); }
                        "up" => { this.move_assistant_mention(-1, cx); }
                        "pick" => { this.accept_assistant_mention(window, cx); }
                        cmd if let Some(add) = cmd.strip_prefix("type:") => {
                            if let Some(input) = this.assistant.input.clone() {
                                let next = format!("{}{add}", input.read(cx).value());
                                let len = next.len();
                                input.update(cx, |state, cx| {
                                    state.set_value(next, window, cx);
                                    state.set_selected_range(len..len, cx);
                                });
                                this.refresh_assistant_mention(cx);
                            }
                        }
                        cmd if let Some(add) = cmd.strip_prefix("append:") => {
                            if let Some(input) = this.assistant.input.clone() {
                                let next = format!("{}{add}", input.read(cx).value().trim_end());
                                let len = next.len();
                                input.update(cx, |state, cx| {
                                    state.set_value(next, window, cx);
                                    state.set_selected_range(len..len, cx);
                                });
                                this.refresh_assistant_mention(cx);
                            }
                        }
                        _ => {}
                    }
                    cx.notify();
                }).is_ok();
                if !ok { break; }
            }
        }).detach();
    }

    /// `HANGAR_NATIVE_PREVIEW=session-mention-popup` (build de debug): sessão normal com o popup `@` unificado
    /// mostrando Sessões vivas e Arquivos do projeto juntos.
    pub(super) fn session_mention_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use super::mention::SessionCandidate;
        self.assistant.open = false;
        let sample: SessionInfo = serde_json::from_value(serde_json::json!({
            "name": "hangar", "cwd": "/home/jefferson/Projetos/hangar", "provider": "claude",
            "state": "idle", "description": "Menção @ unificada"
        })).expect("sessão de amostra");
        self.sessions = vec![sample.clone()];
        self.selected = Some(sample);
        self.api = Api::new("http://127.0.0.1:1", "preview").ok();
        let mut candidates = vec![
            SessionCandidate { target: "jefferson-felizardo::hangar".into(), name: "hangar".into(), machine: Some("jefferson-felizardo".into()),
                source_key: None, machine_label: "PC Casa".into(), state: "working".into(), awaiting_reply: false,
                description: "Revisão do PR #1082 — fila do Codex".into(), last_activity: 240.0, ambiguous: false },
            SessionCandidate { target: "tardis::hangar-site".into(), name: "hangar-site".into(), machine: Some("tardis".into()),
                source_key: None, machine_label: "Tardis".into(), state: "awaiting_input".into(), awaiting_reply: false,
                description: "Build da landing page PT/EN".into(), last_activity: 180.0, ambiguous: false },
        ];
        super::mention::mark_ambiguous(&mut candidates);
        self.mention.preview_candidates = Some(candidates);
        let text = "compara com @han";
        let len = text.len();
        self.composer.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_selected_range(len..len, cx);
            state.focus(window, cx);
        });
        self.refresh_mention(cx);
        if let Some(task) = self.mention.task.take() { task.abort(); }
        let seq = self.mention.serial;
        self.receive_mentions(seq, Ok(vec![
            "desktop-native/src/app/mention.rs".into(),
            "crates/hangar-assistant/src/prompt.rs".into(),
            "packages/core/src/sessionMentions.ts".into(),
        ]), cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Api, Card, CardBody, CardState, DismissReason, Entry, Failure, HashMap, HashSet, Machine, Message, MessageKind, Probe, SILENT_LIMIT, Settings, SettingsCapabilities, Status, Value, and_list,
        append_after, beta_body, beta_machine, card_decides, card_open, entries, hangar_preview_parts, known_provider, owner_open_cards, page_fallback, parse_quota, parse_times,
        resolve_owner, retry_wait, state_text, tr, unreachable_machines};
    use serde_json::json;

    fn machine(key: &str, enabled: bool, beta: bool) -> Machine {
        let status = Status { machine: key.into(), settings: Settings { enabled, beta, ..Settings::default() }, ..Status::default() };
        Machine { key: key.into(), label: key.into(), api: Api::new("http://127.0.0.1:1", "t").expect("endereço válido"), status: Probe::Ready(status),
            failure: None, misses: 0, retry: None, api_level: None, capabilities: SettingsCapabilities::default() }
    }

    #[test]
    fn capabilities_fallback_when_client_api_is_unknown() {
        let mut m = machine("notebook", true, true);
        m.capabilities = SettingsCapabilities::from_status_json(&json!({
            "settings": { "engines": [], "effort": null, "quota_ceiling_pct": 90, "watched_channels": [] }
        }));
        assert_eq!(m.supports_engines(), Some(true));
        assert!(m.supports_effort());
        assert!(m.supports_quota());
        assert!(m.supports_watched_channels());
        assert_eq!(m.effective_api_level(), Some(hangar_api::assistant::EFFORT_API));

        // Sem `effort`, mas com `engines`: piso inferido continua >= PATCH_API (48).
        m.capabilities = SettingsCapabilities::from_status_json(&json!({ "settings": { "engines": [] } }));
        assert_eq!(m.effective_api_level(), Some(hangar_api::assistant::ENGINES_API));

        // Com `api_level` conhecido abaixo do limite, a versão explícita prevalece.
        m.api_level = Some(56);
        assert_eq!(m.supports_engines(), Some(false));
        assert!(!m.supports_effort());
        assert_eq!(m.effective_api_level(), Some(56));

        // Servidor antigo sem os campos no JSON e sem `client-api`: não libera recursos inexistentes.
        let mut old = machine("velho", true, true);
        old.capabilities = SettingsCapabilities::from_status_json(&json!({ "settings": { "model": "sonnet" } }));
        assert_eq!(old.supports_engines(), None);
        assert!(!old.supports_effort());
        assert!(!old.supports_quota());
        assert!(!old.supports_watched_channels());
        assert_eq!(old.effective_api_level(), None);
    }

    #[test]
    fn resolve_owner_adopts_ready_active_machine_without_waiting_for_offline_peers() {
        let mut offline = machine("delphi-02", false, false);
        offline.status = Probe::Loading;
        let machines = [machine("notebook", true, true), offline];
        let pending = HashSet::from(["delphi-02".to_owned()]);

        // Sem dona ainda: adota imediatamente a máquina pronta ativa sem esperar o peer pendente.
        assert_eq!(resolve_owner(&machines, None, &pending).as_deref(), Some("notebook"));

        // Já tendo dona ainda pendente, não troca prematuramente no meio da sondagem.
        let pending_owner = HashSet::from(["notebook".to_owned()]);
        let both_ready_other_active = [machine("notebook", true, true), machine("pc-casa", true, true)];
        assert_eq!(resolve_owner(&both_ready_other_active, Some("notebook"), &pending_owner).as_deref(), Some("notebook"));

        // Dona antiga acabou de responder desligada: limpa logo mesmo com outro peer pendente.
        let mut off_notebook = machine("notebook", false, true);
        off_notebook.status = Probe::Ready(Status { machine: "notebook".into(), settings: Settings { enabled: false, beta: true, ..Settings::default() }, ..Status::default() });
        let mut still_offline = machine("delphi-02", false, false);
        still_offline.status = Probe::Loading;
        assert_eq!(resolve_owner(&[off_notebook, still_offline], Some("notebook"), &pending), None);
    }

    #[test]
    fn without_owner_the_page_picks_a_machine_that_answered() {
        let mut down = machine("ativa", false, true);
        down.status = Probe::Failed("sem resposta".into());
        let mut waiting = machine("lenta", true, true);
        waiting.status = Probe::Loading;
        let machines = [down, waiting, machine("b", false, true)];
        assert_eq!(page_fallback(&machines, "ativa").map(|m| m.key.as_str()), Some("b"), "a ativa calada não prende a página");
        let machines = [machine("a", false, true), machine("ligada", true, true), machine("ativa", false, true)];
        assert_eq!(page_fallback(&machines, "ativa").map(|m| m.key.as_str()), Some("ligada"), "a ligada vem antes da ativa");
        let machines = [machine("a", false, true), machine("ativa", false, true)];
        assert_eq!(page_fallback(&machines, "ativa").map(|m| m.key.as_str()), Some("ativa"));
        let mut none = machine("a", false, true);
        none.status = Probe::Absent;
        assert!(page_fallback(&[none], "a").is_none(), "sem resposta pronta, nada");
    }

    #[test]
    fn beta_switch_targets_the_enabled_machine_even_off_the_beta() {
        let machines = [machine("ativa", false, true), machine("ligada", true, false)];
        assert_eq!(beta_machine(&machines, None, "ativa").map(|m| m.key.as_str()), Some("ligada"));
        assert_eq!(beta_machine(&machines, Some("ativa"), "ativa").map(|m| m.key.as_str()), Some("ativa"), "a dona vem primeiro");
        let off = [machine("a", false, false), machine("b", false, true)];
        assert_eq!(beta_machine(&off, None, "b").map(|m| m.key.as_str()), Some("b"));
        assert_eq!(beta_machine(&off, None, "sumiu").map(|m| m.key.as_str()), Some("a"));
    }

    #[test]
    fn lists_read_like_a_sentence() {
        let none: [&str; 0] = [];
        assert_eq!(and_list(&none), "");
        assert_eq!(and_list(&["Slack"]), "Slack");
        assert_eq!(and_list(&["Slack", "Gmail", "GitHub"]), tr("assistant_and").replace("{a}", "Slack, Gmail").replace("{b}", "GitHub"));
    }

    #[test]
    fn unreachable_machines_carry_their_reason() {
        let mut failed = machine("Notebook", false, false);
        failed.status = Probe::Failed("sem resposta".into());
        assert_eq!(unreachable_machines(&[machine("Desktop", true, true), failed]), vec!["Notebook (sem resposta)".to_owned()]);
    }

    #[test]
    fn a_silent_machine_is_unchecked_only_when_the_last_state_was_off() {
        let (mut on, mut off) = (machine("Desktop", true, true), machine("Notebook", false, true));
        assert!(on.take_answer(silent()) && off.take_answer(silent()));
        assert_eq!(unreachable_machines(&[on, off]), vec!["Notebook (sem resposta)".to_owned()], "a ligada é tentada e diz o próprio erro");
    }

    fn silent() -> Answer { Answer::Silent { reason: "sem resposta".into(), detail: String::new() } }

    fn answered(enabled: bool, beta: bool) -> Answer {
        Answer::read(Ok(json!({ "machine": "notebook", "settings": { "enabled": enabled, "beta": beta, "effort": null } })))
    }

    fn refused(status: Option<u16>) -> Answer { Answer::read(Err(Failure { status, ..Failure::local("network_error") })) }

    #[test]
    fn answers_tell_a_refusal_from_a_passing_failure() {
        assert!(matches!(answered(true, true), Answer::Ready(status, caps) if status.settings.active() && caps.effort));
        assert!(matches!(refused(Some(404)), Answer::Absent));
        for code in [401, 403, 410] { assert!(matches!(refused(Some(code)), Answer::Refused(_)), "{code}"); }
        for code in [None, Some(408), Some(429), Some(500), Some(502), Some(503)] {
            assert!(matches!(refused(code), Answer::Silent { .. }), "{code:?}");
        }
        let unreadable = Answer::read(Ok(json!({ "running": "talvez" })));
        assert!(matches!(unreadable, Answer::Silent { reason, .. } if reason == tr("assistant_err_version")));
    }

    #[test]
    fn a_passing_failure_keeps_the_last_state_and_the_owner_until_an_answer() {
        let none = HashSet::new();
        let mut m = machine("notebook", true, true);
        assert!(m.take_answer(silent()), "pergunta de novo");
        assert!(m.silence().is_some_and(|text| text.contains("notebook (sem resposta)")));
        assert!(m.status.ready().is_some_and(|s| s.settings.active()));
        assert_eq!(resolve_owner(std::slice::from_ref(&m), Some("notebook"), &none).as_deref(), Some("notebook"));

        assert!(!m.take_answer(answered(true, true)));
        assert!(m.silence().is_none(), "voltou: o aviso sai");

        // Desligada numa resposta de verdade, mesmo depois de calada: sai na hora.
        m.take_answer(silent());
        assert!(!m.take_answer(answered(false, false)));
        assert_eq!(resolve_owner(std::slice::from_ref(&m), Some("notebook"), &none), None);
    }

    #[test]
    fn a_refusal_or_a_missing_feature_drops_the_last_state_and_stops_asking() {
        let mut m = machine("notebook", true, true);
        assert!(!m.take_answer(refused(Some(401))));
        assert!(matches!(m.status, Probe::Failed(_)) && m.failure.is_none());
        let mut m = machine("notebook", true, true);
        assert!(!m.take_answer(refused(Some(404))));
        assert!(matches!(m.status, Probe::Absent));
    }

    #[test]
    fn without_a_previous_answer_the_assistant_shows_up_when_a_retry_succeeds() {
        let none = HashSet::new();
        let mut m = machine("notebook", true, true);
        m.status = Probe::Loading;
        assert!(m.take_answer(silent()));
        assert!(matches!(m.status, Probe::Failed(_)));
        assert_eq!(resolve_owner(std::slice::from_ref(&m), None, &none), None);
        assert!(m.take_answer(silent()), "segue perguntando");
        assert!(!m.take_answer(answered(true, true)));
        assert_eq!(resolve_owner(std::slice::from_ref(&m), None, &none).as_deref(), Some("notebook"));
    }

    #[test]
    fn a_silent_owner_gives_way_to_another_active_machine_that_answered() {
        // As duas ligadas: "a" venceria pelo nome.
        let mut a = machine("a", true, true);
        a.take_answer(silent());
        assert_eq!(resolve_owner(&[a, machine("b", true, true)], Some("a"), &HashSet::new()).as_deref(), Some("b"));
    }

    #[test]
    fn a_machine_silent_for_long_stops_being_the_owner_until_it_answers() {
        let none = HashSet::new();
        let owner = |m: &Machine| resolve_owner(std::slice::from_ref(m), Some("notebook"), &none);
        let mut m = machine("notebook", true, true);
        for _ in 1..SILENT_LIMIT { assert!(m.take_answer(silent())); }
        assert_eq!(owner(&m).as_deref(), Some("notebook"), "uma antes do limite ainda vale o último estado");

        assert!(m.take_answer(silent()), "segue perguntando depois do limite");
        assert!(matches!(&m.status, Probe::Failed(reason) if reason == "sem resposta") && m.silence().is_none());
        assert_eq!(owner(&m), None);

        assert!(!m.take_answer(answered(true, true)));
        assert_eq!(owner(&m).as_deref(), Some("notebook"), "respondeu: volta");
        assert!(m.take_answer(silent()));
        assert_eq!(owner(&m).as_deref(), Some("notebook"), "a conta recomeça depois de uma resposta");
    }

    #[test]
    fn retries_slow_down_to_one_a_minute() {
        assert_eq!([0, 1, 2, 3, 40].map(|attempt| retry_wait(attempt).as_secs()), [3, 10, 30, 60, 60]);
    }

    #[test]
    fn beta_switch_sends_only_the_beta() {
        assert_eq!(beta_body(true), json!({ "beta": true }));
    }

    #[test]
    fn open_cards_count_only_the_owner() {
        let cards = HashMap::from([("casa".to_owned(), 1), ("antiga".to_owned(), 3)]);
        assert_eq!(owner_open_cards(&cards, Some("casa")), 1);
        assert_eq!(owner_open_cards(&cards, Some("vps")), 0);
        assert_eq!(owner_open_cards(&cards, None), 0);
    }

    fn msg(id: &str, kind: MessageKind) -> Message {
        Message { id: id.into(), at: "2026-12-15T14:00:00Z".into(), round: None, kind, text: String::new(), card: None, summary: false, attachments: Vec::new(),
            mentions: Vec::new(), pendings: Vec::new(), filtered: Vec::new(), open_pendings: None, done: None, look_undo: None }
    }

    fn ids(list: &[Message]) -> Vec<&str> { list.iter().map(|m| m.id.as_str()).collect() }

    #[test]
    fn news_after_the_cursor_take_the_place_of_the_message_sent_from_here() {
        // "x" foi enviada daqui depois do cursor "b"; o servidor gravou "y" antes dela.
        let mut list = vec![msg("a", MessageKind::Assistant), msg("b", MessageKind::Assistant), msg("x", MessageKind::Owner)];
        assert!(append_after(&mut list, "b", vec![msg("y", MessageKind::Assistant), msg("x", MessageKind::Owner)]));
        assert_eq!(ids(&list), ["a", "b", "y", "x"]);
        assert!(!append_after(&mut list, "gone", vec![msg("z", MessageKind::Quiet)]), "cursor fora da lista: relê inteira");
        assert_eq!(ids(&list), ["a", "b", "y", "x"]);
    }

    #[test]
    fn a_message_of_another_version_stays_in_its_place_with_a_notice() {
        let list = super::parse_messages(&json!({"messages": [
            {"id": "a", "at": "2026-12-15T14:00:00Z", "kind": "owner", "text": "oi"},
            {"id": "b", "at": "2026-12-15T14:01:00Z", "kind": "poll", "text": "Qual dia?"},
            {"id": "c", "at": "2026-12-15T14:02:00Z", "kind": "assistant", "text": "x", "card": {"id": "k", "kind": "futuro", "state": "open"}},
            {"id": "d", "at": "2026-12-15T14:03:00Z", "kind": "assistant", "text": "pronto"},
        ]})).unwrap();
        assert_eq!(ids(&list), ["a", "b", "c", "d"], "o cursor e a ordem não mudam");
        assert!(list[1].kind == MessageKind::System && list[1].text.starts_with("Qual dia?") && list[1].text.contains(&tr("assistant_message_unreadable")));
        assert!(list[2].card.is_none() && list[2].kind == MessageKind::System);
        assert_eq!(list[3].text, "pronto");
        assert!(super::parse_messages(&json!({"detail": "x"})).is_err());
    }

    #[test]
    fn times_are_normalized_sorted_and_checked() {
        assert_eq!(parse_times("14:00, 8:00 14:00;20:00"), Some(vec!["08:00".into(), "14:00".into(), "20:00".into()]));
        assert_eq!(parse_times("8h"), None);
        assert_eq!(parse_times("25:00"), None);
        assert_eq!(parse_times("  "), None);
    }

    #[test]
    fn quota_takes_a_percent_from_50_to_100() {
        assert_eq!(parse_quota("90"), Some(90));
        assert_eq!(parse_quota(" 80% "), Some(80));
        assert_eq!(parse_quota("49"), None);
        assert_eq!(parse_quota("101"), None);
        assert_eq!(parse_quota("abc"), None);
    }

    #[test]
    fn only_open_cards_have_buttons_and_uncertain_says_so() {
        let card = |state, expired: bool, superseded: bool| Card { id: "c".into(), state, error: Some("timeout".into()),
            body: CardBody::Action { integration: "slack".into(), tool: "send_message".into(), arguments: Value::Null, preview: String::new(),
                config_fingerprint: String::new() }, session: None, opened: None, dismissed: None, dismissal: None,
            topic_key: None, expires_at: None,
            expired_at: expired.then(|| "2026-12-19T10:00:00Z".into()),
            superseded_by: superseded.then(|| "c2".into()) };
        assert!(card_open(&card(CardState::Open, false, false)));
        assert!(!card_open(&card(CardState::Uncertain, false, false)));
        assert!(!card_open(&card(CardState::Hidden, true, false)));
        assert!(!card_open(&card(CardState::Hidden, false, true)));
        assert!(state_text(&Card { error: None, ..card(CardState::Open, false, false) }).is_none());
        assert!(state_text(&card(CardState::Open, false, false)).unwrap().ends_with("timeout"), "devolvido sem sair, diz por quê");
        assert_eq!(state_text(&card(CardState::Uncertain, false, false)), Some(tr("assistant_card_uncertain")));
        assert_eq!(state_text(&card(CardState::Hidden, true, false)), Some(tr("assistant_card_expired")));
        assert_eq!(state_text(&card(CardState::Hidden, false, true)), Some(tr("assistant_card_superseded")));
        assert!(state_text(&card(CardState::Failed, false, false)).unwrap().ends_with("timeout"));
    }

    #[test]
    fn only_a_card_marked_as_done_answers_for_the_session() {
        let card = |state: CardState, dismissed: Option<DismissReason>| card_decides(&serde_json::from_value(json!({ "id": "c", "type": "task", "state": state,
            "title": "t", "context": "c", "dismissed": dismissed })).expect("cartão válido"));
        assert_eq!(card(CardState::Hidden, Some(DismissReason::Done)), Some(true));
        for left in [None, Some(DismissReason::Later), Some(DismissReason::Never)] { assert_eq!(card(CardState::Hidden, left), None, "{left:?}"); }
        assert_eq!(card(CardState::Started, None), Some(true));
        assert_eq!(card(CardState::Open, None), Some(false), "Desfazer");
    }

    #[test]
    fn quiet_rounds_in_a_row_become_one_entry() {
        let list = [msg("a", MessageKind::Quiet), msg("b", MessageKind::Quiet), msg("c", MessageKind::Assistant), msg("d", MessageKind::Quiet)];
        let shape: Vec<String> = entries(&list).iter().map(|e| match e {
            Entry::Message(m) => m.id.clone(),
            Entry::Quiet(run) => run.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join("+"),
        }).collect();
        assert_eq!(shape, ["a+b", "c", "d"]);
    }

    #[test]
    fn card_provider_maps_only_known_agents() {
        assert_eq!(known_provider("codex"), Some("codex"));
        assert_eq!(known_provider("gpt"), None);
    }

    #[test]
    fn a_hangar_proposal_splits_into_title_and_quote() {
        assert_eq!(hangar_preview_parts("Recado para x:\n\nAcompanhe o CI"), Some(("Recado para x".to_owned(), Some("Acompanhe o CI".to_owned()))));
        assert_eq!(hangar_preview_parts("Fechar a sessão x"), Some(("Fechar a sessão x".to_owned(), None)));
        assert_eq!(hangar_preview_parts("alvo: x\ntexto: oi"), None, "a prévia crua segue como código");
        assert_eq!(hangar_preview_parts("Recado para x::\n\noi").map(|p| p.0), Some("Recado para x:".to_owned()), "só um dois-pontos sai");
    }
}
