//! O número de agente (o zap) na tela Configurações › WhatsApp: instalar com aceite, criar a conta, parear, quem pode
//! falar, avisos, contatos vigiados, a voz da ligação, pausar, desconectar e remover. O zap é o do servidor escolhido em
//! "Em" (`/api/zap*`); avisos, ligação e vigiados são configuração do Assistente e vão à máquina dele.
use super::*;
use super::super::settings::page_kit::{Look, press, seg, seg_option, toggle};
use gpui_kit::base::Button as Press;
use gpui_kit::component::popover::Popover;
use hangar_api::assistant::{CallVoice, Settings as AssistantSettings, Status as AssistantStatus, WATCHED_CONTACTS_MAX, WatchMode, WatchedContact,
    WhatsappNumber, WhatsappOverview};

const DIRECT: &str = "@s.whatsapp.net";
const GROUP: &str = "@g.us";
/// A busca no zap espera a pessoa parar de digitar.
const SEARCH_DELAY: Duration = Duration::from_millis(250);
/// O "Adicionar" de cada linha da escolha de contato aparece só na linha sob o mouse.
const CHOOSER_ROW_GROUP: &str = "zap-chooser-row";
/// As etapas de cada tarefa do zap, na ordem do `step` do servidor.
const INSTALL_STEPS: [(&str, &str); 3] = [("download", "zap_step_download"), ("service", "zap_step_service"), ("start", "zap_step_start")];
const ACCOUNT_STEPS: [(&str, &str); 3] = [("account", "zap_step_account"), ("service", "zap_step_service"), ("start", "zap_step_start")];
const RISKS: [(&str, &str); 4] = [("zap_risk_unofficial_title", "zap_risk_unofficial"), ("zap_risk_reply_title", "zap_risk_reply"),
    ("zap_risk_local_title", "zap_risk_local"), ("zap_risk_machine_title", "zap_risk_machine")];

/// A aba do seletor "Número": o pessoal (o `hangar-whatsapp` de sempre) ou o de agente (o zap).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum NumberTab { #[default] Personal, Agent }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct PairCode { code: String, phone: String, valid_until: i64 }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Pairing { qr_svg: Option<String>, qr_expired: bool, code: Option<PairCode>, error: String }

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ZapUpdate { latest: String }

/// `GET /api/zap`. Serviço fora dos três valores faz a leitura falhar, como no número pessoal.
#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ZapState {
    supported: bool,
    #[serde(default)]
    unsupported_reason: Option<String>,
    installed: bool,
    #[serde(default)]
    accepted_at: Option<String>,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    assistant_elsewhere: bool,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    account: Option<String>,
    service: Service,
    /// `false` com o serviço de pé: o zap aceita a conexão e não responde; servidor sem o campo não manda.
    #[serde(default)]
    reachable: Option<bool>,
    #[serde(default)]
    connected: bool,
    /// Só os algarismos, sem o aparelho; vazio com o zap parado.
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    pairing: Option<Pairing>,
    #[serde(default)]
    job: Option<Job>,
    #[serde(default)]
    update: Option<ZapUpdate>,
    /// A ligação do número de agente no ar; servidor sem o campo não manda.
    #[serde(default)]
    call: Option<ZapCall>,
}

/// A ligação no ar em `GET /api/zap`: `started_at` em RFC 3339, `voice` `gemini` ou `codex`, `mode` `owner` ou `message`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct ZapCall { id: String, contact: String, name: String, started_at: String, voice: String, mode: String }

/// Os segundos de ligação desde `started_at` até `now` (Unix); o relógio daqui atrás do servidor não dá negativo.
fn call_elapsed(started_at: &str, now: i64) -> i64 {
    chrono::DateTime::parse_from_rfc3339(started_at).map_or(0, |start| (now - start.timestamp()).max(0))
}

/// "mm:ss"; de uma hora em diante, "h:mm:ss".
fn call_clock(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// As duas linhas da faixa: com quem (o número, sem o nome da agenda) e o tempo, a voz e se é conversa com o dono ou recado.
fn call_strip_text(call: &ZapCall, now: i64) -> (String, String) {
    let user = call.contact.split('@').next().unwrap_or_default();
    let name = match call.name.trim() {
        "" if !user.is_empty() && user.bytes().all(|b| b.is_ascii_digit()) => phone_text(user),
        "" => user.to_owned(),
        name => name.to_owned(),
    };
    let voice = if call.voice == "codex" { tr("zap_voice_codex") } else { tr_shared("whatsapp_agent_call_gemini", &[]) };
    let mode = tr_shared(if call.mode == "owner" { "whatsapp_agent_call_live_owner" } else { "whatsapp_agent_call_live_message" }, &[]);
    let time = call_clock(call_elapsed(&call.started_at, now));
    (tr_shared("whatsapp_agent_call_live", &[("name", &name)]),
        tr_shared("whatsapp_agent_call_live_detail", &[("time", &time), ("voice", &voice), ("mode", &mode)]))
}

/// Um contato ou grupo do número de agente em `GET /api/zap/chats`: `jid` como a lista de quem pode falar guarda;
/// `participants` só vem no grupo de tamanho conhecido.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct ZapChat { jid: String, name: String, number: String, group: bool, participants: u32 }

/// A linha de baixo de uma conversa na escolha: o telefone, ou quantas pessoas o grupo tem; sem o tamanho, só "grupo",
/// nunca "0 pessoas".
fn chat_sub(chat: &ZapChat) -> String {
    match (chat.group, chat.participants) {
        (true, 0) => tr("zap_kind_group"),
        (true, 1) => tr_shared("whatsapp_contact_people_one", &[]),
        (true, n) => tr_shared("whatsapp_contact_people", &[("n", &n.to_string())]),
        (false, _) if chat.number.is_empty() => String::new(),
        (false, _) => phone_text(&chat.number),
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct ZapChats { chats: Vec<ZapChat> }

/// Guarda o nome de cada conversa achada no zap: a lista de quem pode falar só tem o JID.
fn remember_names(names: &mut HashMap<String, String>, chats: &[ZapChat]) {
    for chat in chats.iter().filter(|c| !c.name.trim().is_empty()) {
        names.insert(chat.jid.clone(), chat.name.trim().to_owned());
    }
}

/// `GET /api/zap/allowed`: JIDs completos; `allowed` já traz o dono.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Allowed { owner: String, allowed: Vec<String>, groups: Vec<String> }

/// O que a tela do número de agente mostra, decidido só pelo `GET /api/zap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgentView { Unsupported, Elsewhere, Working, Off, NoAccount, Paused, Stopped, Unreachable, Pairing, Connected }

/// A tarefa da passada do relógio do servidor: atualiza sem trocar a tela, como no core (`zapJobRunning`).
const AUTO_UPDATE: &str = "auto_update";
/// O ritmo da releitura com o número conectado e sem ligação.
const CALL_WATCH_EVERY: Duration = Duration::from_secs(3);
/// Releituras de fundo seguidas que falham antes de a falha ir para a tela: uma só é soluço, várias são servidor ou zap fora.
const FOLLOW_MISSES: u32 = 3;
/// Uma volta do pulso da bolinha da ligação no ar.
const CALL_PULSE: Duration = Duration::from_millis(1600);

/// Sem pacote vem antes de tudo: nada roda aqui. Pausado vem antes de parado: os dois têm o serviço fora.
fn agent_view(s: &ZapState) -> AgentView {
    if !s.supported { return AgentView::Unsupported; }
    if s.assistant_elsewhere { return AgentView::Elsewhere; }
    if s.job.as_ref().is_some_and(|job| !job.done && job.kind != AUTO_UPDATE) { return AgentView::Working; }
    if !s.installed { return AgentView::Off; }
    if s.account.is_none() { return AgentView::NoAccount; }
    if s.paused { return AgentView::Paused; }
    if s.service != Service::Running { return AgentView::Stopped; }
    if s.reachable == Some(false) { return AgentView::Unreachable; }
    if s.connected { AgentView::Connected } else { AgentView::Pairing }
}

/// A tarefa do dono que terminou com erro: o tipo e o motivo (a frase do servidor, senão o código).
fn failed_zap_job(s: &ZapState) -> Option<(String, String)> {
    let job = s.job.as_ref().filter(|job| job.done && matches!(job.kind.as_str(), "install" | "account" | "update"))?;
    let error = job.error.as_ref()?;
    let reason = error.get("detail").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned)
        .or_else(|| code_of(error))?;
    Some((job.kind.clone(), reason))
}

/// O QR e o código mudam sem aviso: relê enquanto uma tarefa anda ou o pareamento pedido espera o celular.
fn should_poll_agent(view: AgentView, asked: bool) -> bool {
    view == AgentView::Working || (view == AgentView::Pairing && asked)
}

/// O `/status` do zap não respondeu no meio da ligação: o servidor ainda a mostra, então é soluço, não zap parado.
fn call_stalled(state: &ZapState) -> bool { state.reachable == Some(false) && state.call.is_some() }

/// Relê também com o número conectado, para a ligação aparecer e sumir sem recarregar a tela.
fn should_poll_state(state: &ZapState, asked: bool) -> bool {
    let view = agent_view(state);
    should_poll_agent(view, asked) || view == AgentView::Connected
}

/// Conectado sem ligação, a releitura é devagar; com ela no ar, a cada segundo, que é o relógio da faixa.
fn poll_wait(state: &ZapState) -> Duration {
    if agent_view(state) == AgentView::Connected && state.call.is_none() { CALL_WATCH_EVERY } else { POLL_EVERY }
}

/// O WhatsApp não confirmou a saída: a sessão daqui saiu do mesmo jeito, e a tela avisa para conferir no celular.
fn logout_unconfirmed(reply: &Value) -> bool { reply.get("confirmed") == Some(&Value::Bool(false)) }

/// Minutos inteiros que faltam até `valid_until` (segundos Unix), arredondados para cima; vencido é zero.
fn minutes_left(valid_until: i64, now: i64) -> i64 { ((valid_until - now).max(0) + 59) / 60 }

/// "+55 21 99123-4567" para número brasileiro; o resto com o "+" na frente.
fn phone_text(digits: &str) -> String {
    let ascii = digits.bytes().all(|b| b.is_ascii_digit());
    match digits.len() {
        13 if ascii && digits.starts_with("55") => format!("+55 {} {}-{}", &digits[2..4], &digits[4..9], &digits[9..]),
        12 if ascii && digits.starts_with("55") => format!("+55 {} {}-{}", &digits[2..4], &digits[4..8], &digits[8..]),
        _ => format!("+{digits}"),
    }
}

/// O número de agente na aba e no cartão, com o meio escondido: "+55 21 9876••4321".
fn masked_phone(digits: &str) -> String {
    if digits.len() < 10 || !digits.bytes().all(|b| b.is_ascii_digit()) { return format!("+{digits}"); }
    let (country, area, rest) = (&digits[..2], &digits[2..4], &digits[4..]);
    let head = if rest.len() > 8 { &rest[..4] } else { &rest[..2] };
    format!("+{country} {area} {head}••{}", &rest[rest.len() - 4..])
}

/// A conversa direta de um número digitado (com ou sem o sufixo).
fn direct_jid(text: &str) -> Option<String> {
    let text = text.trim();
    // O JID inteiro já traz o código do país.
    let typed = text.strip_suffix(DIRECT).map_or_else(|| text.to_owned(), |number| format!("+{number}"));
    phone_digits(&typed).map(|digits| format!("{digits}{DIRECT}"))
}

/// O grupo pelo id (`120363…` ou `…-…`), com ou sem o sufixo.
fn group_jid(text: &str) -> Option<String> {
    let text = text.trim();
    let id = text.strip_suffix(GROUP).unwrap_or(text);
    (id.len() >= 10 && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')).then(|| format!("{id}{GROUP}"))
}

/// O vigiado pode ser uma pessoa ou um grupo: o sufixo decide; sem ele, número de telefone antes do id de grupo. O telefone
/// sem o 55 não vira grupo.
fn watched_jid(text: &str) -> Option<String> {
    if text.trim().ends_with(GROUP) { group_jid(text) } else { direct_jid(text).or_else(|| group_jid(text).filter(|_| !country_missing(text))) }
}

/// O nome que a tela mostra para um JID: o que o dono deu ao vigiado, senão o número ou o id do grupo.
fn jid_label(jid: &str, known: &[WatchedContact]) -> String {
    if let Some(contact) = known.iter().find(|c| c.jid == jid && !c.name.trim().is_empty()) { return contact.name.clone(); }
    match jid.strip_suffix(DIRECT) { Some(digits) => phone_text(digits), None => jid.strip_suffix(GROUP).unwrap_or(jid).to_owned() }
}

/// A lista com mais um autorizado (ou grupo); `None` quando ele já está nela.
fn allowed_adding(current: &Allowed, jid: String, group: bool) -> Option<Allowed> {
    let mut next = current.clone();
    let list = if group { &mut next.groups } else { &mut next.allowed };
    if jid == current.owner || list.contains(&jid) { return None; }
    list.push(jid);
    Some(next)
}

/// A lista sem `jid`; o dono nunca sai.
fn allowed_removing(current: &Allowed, jid: &str) -> Allowed {
    let mut next = current.clone();
    if jid != current.owner { next.allowed.retain(|j| j != jid); }
    next.groups.retain(|j| j != jid);
    next
}

/// O número sem o nono dígito do celular brasileiro: o WhatsApp registra as contas antigas sem ele, e a pessoa digita com.
fn same_phone(a: &str, b: &str) -> bool {
    let plain = |number: &str| match number.as_bytes() {
        [b'5', b'5', _, _, b'9', b'6'..=b'9', ..] if number.len() == 13 => format!("{}{}", &number[..4], &number[5..]),
        _ => number.to_owned(),
    };
    plain(a.trim_end_matches(DIRECT)) == plain(b.trim_end_matches(DIRECT))
}

/// A lista com `jid` de dono; o dono de antes sai dela.
fn allowed_with_owner(current: &Allowed, jid: String) -> Allowed {
    let mut next = current.clone();
    next.allowed.retain(|j| !same_phone(j, &current.owner) && !same_phone(j, &jid));
    next.owner = jid;
    next
}

/// Por que `jid` não pode virar o dono: já é ele, ou é o próprio número de agente. O dono gravado com o nono dígito trocado se
/// corrige aqui: o WhatsApp compara o número inteiro.
fn owner_refusal(current: &Allowed, agent: Option<&str>, jid: &str) -> Option<&'static str> {
    if current.owner.trim_end_matches(DIRECT) == jid.trim_end_matches(DIRECT) { return Some("whatsapp_agent_owner_already"); }
    agent.is_some_and(|number| same_phone(number, jid)).then_some("whatsapp_agent_owner_is_agent")
}

/// Quem o número de agente pode vigiar: quem pode falar com ele, sem o dono, e os grupos dele. De outro número a mensagem
/// nem chega à fila do agente, e o vigia não teria efeito.
fn agent_watch_options(allowed: &Allowed) -> Vec<String> {
    allowed.allowed.iter().filter(|jid| **jid != allowed.owner).chain(&allowed.groups).cloned().collect()
}

/// Uma conta Codex da máquina do Assistente: o `id` que a configuração grava, o nome e se é a padrão.
#[derive(Clone, Debug, PartialEq)]
struct CodexChoice { id: String, name: String, default: bool }

/// O corpo que troca a voz da ligação. A do Codex vai com a conta, a escolhida ou a padrão da lista: sem ela o servidor
/// recusa a troca.
fn call_voice_patch(voice: &str, chosen: Option<&str>, accounts: &[CodexChoice]) -> Value {
    if voice != "codex" { return json!({"call_voice": voice}); }
    let account = chosen.map(str::to_owned)
        .or_else(|| accounts.iter().find(|account| account.default).map(|account| account.id.clone()))
        .unwrap_or_else(|| "default".to_owned());
    json!({"call_voice": voice, "call_voice_account": account})
}

/// Os modos de cada número: "Responder" sai só pelo número de agente.
fn modes_for(number: WhatsappNumber) -> &'static [WatchMode] {
    match number {
        WhatsappNumber::Agent => &[WatchMode::Notify, WatchMode::Draft, WatchMode::Reply],
        WhatsappNumber::Personal => &[WatchMode::Notify, WatchMode::Draft],
    }
}

fn mode_key(mode: WatchMode) -> &'static str {
    match mode { WatchMode::Notify => "zap_mode_notify", WatchMode::Draft => "zap_mode_draft", WatchMode::Reply => "zap_mode_reply" }
}

#[derive(Debug, PartialEq)]
enum AddWatched { Added(Vec<WatchedContact>), Already, Full }

/// Os vigiados de `number` com mais um, até `WATCHED_CONTACTS_MAX` por número.
fn watched_adding(all: &[WatchedContact], number: WhatsappNumber, jid: String, name: String) -> AddWatched {
    let mut mine: Vec<WatchedContact> = all.iter().filter(|c| c.number == number).cloned().collect();
    if mine.iter().any(|c| c.jid == jid) { return AddWatched::Already; }
    if mine.len() >= WATCHED_CONTACTS_MAX { return AddWatched::Full; }
    mine.push(WatchedContact { number, jid, name, mode: WatchMode::Notify });
    AddWatched::Added(mine)
}

/// A cor do ponto da aba e do cartão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone { Green, Amber, Red, Accent, Grey }

fn tone_color(tone: Tone) -> Hsla {
    match tone { Tone::Green => theme::success(), Tone::Amber => theme::warning(), Tone::Red => theme::danger(), Tone::Accent => theme::accent(),
        Tone::Grey => theme::faint() }
}

/// O ponto e a nota da aba do número de agente; sem nota, a aba oferece criar o número.
fn agent_tab(s: &ZapState, owner: Option<&str>, last_number: Option<&str>) -> Option<(Tone, String)> {
    let number = || s.number.as_deref().filter(|n| !n.is_empty()).or(last_number).map(masked_phone);
    Some(match agent_view(s) {
        AgentView::Off => return None,
        AgentView::Unsupported => (Tone::Red, tr("zap_tab_unavailable")),
        AgentView::Elsewhere => (Tone::Grey, owner.map_or_else(|| tr("zap_tab_elsewhere"), |owner| tr("zap_tab_on").replace("{machine}", owner))),
        AgentView::Working => (Tone::Accent, tr(if s.job.as_ref().is_some_and(|j| j.kind == "update") { "zap_tab_updating" } else { "zap_tab_installing" })),
        AgentView::NoAccount => (Tone::Amber, tr("zap_tab_no_account")),
        AgentView::Paused => (Tone::Amber, number().unwrap_or_else(|| tr("zap_state_paused"))),
        AgentView::Stopped => (Tone::Red, tr("zap_state_stopped")),
        AgentView::Unreachable => (Tone::Red, tr_shared("whatsapp_agent_pill_off", &[])),
        AgentView::Pairing => (Tone::Amber, tr("zap_tab_waiting_phone")),
        AgentView::Connected => (Tone::Green, number().unwrap_or_default()),
    })
}

/// Como a linha da página do Assistente chama o estado do número de agente.
fn status_word(view: AgentView) -> String {
    tr(match view {
        AgentView::Unsupported => "zap_tab_unavailable",
        AgentView::Elsewhere => "zap_tab_elsewhere",
        AgentView::Working => "zap_tab_installing",
        AgentView::Off => "zap_state_off",
        AgentView::NoAccount => "zap_tab_no_account",
        AgentView::Paused => "zap_state_paused",
        AgentView::Stopped => "zap_state_stopped",
        AgentView::Unreachable => return tr_shared("whatsapp_agent_pill_off", &[]),
        AgentView::Pairing => "zap_tab_waiting_phone",
        AgentView::Connected => "zap_state_connected",
    })
}

/// O estado do número de agente lido do `GET /api/zap` da máquina do Assistente, para a linha de atalho da página dele.
pub(in crate::app) fn assistant_line(value: Value) -> Result<String, String> {
    serde_json::from_value::<ZapState>(value).map(|s| status_word(agent_view(&s))).map_err(|_| tr("invalid_response"))
}

fn zap_failure(error: &Failure) -> String {
    match error.code.as_deref() {
        Some("zap_disconnect_refused") => tr("zap_err_disconnect_refused").replace("{reason}", &error.detail),
        Some("zap_no_call") => tr_shared("whatsapp_agent_err_no_call", &[]),
        Some(code) if code.starts_with("zap_") => {
            let key = format!("zap_err_{}", &code[4..]);
            let text = tr(&key);
            if text == key { Hangar::setting_failure(error) } else { text }
        }
        _ => Hangar::setting_failure(error),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZapAct { Install, Account, Pair, Update, Disconnect, Pause, Resume, Uninstall, HangUp }

impl ZapAct {
    fn path(self) -> &'static [&'static str] {
        match self { Self::Install => &["zap", "install"], Self::Account => &["zap", "account"], Self::Pair => &["zap", "pair"],
            Self::Update => &["zap", "update"], Self::Disconnect => &["zap", "disconnect"], Self::Pause => &["zap", "pause"],
            Self::Resume => &["zap", "resume"], Self::Uninstall => &["zap", "uninstall"], Self::HangUp => &["zap", "call", "hangup"] }
    }

    /// Pausar, religar e remover param ou sobem o serviço e esperam o socket do zap antes de responder.
    fn timeout(self) -> u64 { match self { Self::Pause | Self::Resume | Self::Uninstall => 90, Self::Disconnect => 45, _ => 30 } }
}

/// Onde o campo de adicionar está aberto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adding { Allowed, Group, Owner, Watched(WhatsappNumber) }

struct Inputs { owner: Entity<InputState>, phone: Entity<InputState>, add: Entity<InputState>, search: Entity<InputState>, _subscriptions: Vec<Subscription> }

#[derive(Default)]
pub(in crate::app) struct AgentUi {
    state: Remote<ZapState>,
    allowed: Remote<Allowed>,
    overview: Remote<WhatsappOverview>,
    settings: Remote<AssistantSettings>,
    /// As contas Codex da máquina do Assistente.
    codex: Remote<Vec<CodexChoice>>,
    /// A máquina (`Api::identity`) de onde vieram a configuração, os vigiados e os números lidos.
    assistant_from: Option<String>,
    /// Uma ação do zap por vez.
    busy: Option<ZapAct>,
    /// Uma gravação por vez (quem pode falar, vigiados, configuração): duas soltas podiam chegar trocadas.
    saving: bool,
    error: Option<String>,
    accepted: bool,
    /// O QR dá acesso ao número: só aparece depois que a pessoa pede, nesta visita.
    qr_wanted: bool,
    by_phone: bool,
    qr: Option<(String, Arc<Image>)>,
    awaiting_pair: Option<Instant>,
    /// O código que a pessoa trocou ("Trocar o número"): o servidor ainda o manda até sair outro.
    hidden_code: Option<String>,
    owner_error: Option<String>,
    phone_error: Option<String>,
    unconfirmed_logout: bool,
    /// O número visto com o zap de pé: pausado, o servidor não o tem.
    last_number: Option<String>,
    /// Uma leitura do estado em voo (a releitura do ritmo inclusive): o desenho não pede outra por cima.
    reading: bool,
    /// Releituras de fundo seguidas que falharam com o estado na tela.
    follow_misses: u32,
    adding: Option<Adding>,
    add_error: Option<String>,
    /// Quem foi escolhido para dono, à espera da confirmação.
    next_owner: Option<String>,
    /// Os contatos e grupos do número de agente da busca aberta em "+ contato" ou "+ grupo".
    chats: Remote<Vec<ZapChat>>,
    /// O nome de cada conversa já vista no zap nesta visita, para os chips de quem pode falar.
    chat_names: HashMap<String, String>,
    inputs: Option<Inputs>,
}

impl AgentUi {
    fn reset_pairing(&mut self) {
        (self.qr_wanted, self.by_phone, self.awaiting_pair, self.phone_error) = (false, false, None, None);
    }
}

fn card_title(text: String) -> Div { div().text_base().font_weight(FontWeight::SEMIBOLD).child(text) }

fn card_text(text: String) -> Div { div().text_sm().text_color(theme::muted()).whitespace_normal().child(text) }

fn dot(tone: Tone) -> Div { dot_color(tone_color(tone)) }

fn dot_color(color: Hsla) -> Div { div().size(px(8.)).flex_shrink_0().rounded_full().bg(color) }

/// O seletor "Número", da página e da animação da novidade: o pessoal com o ponto e o número, e o de agente com o ponto
/// e a nota, ou sem eles o convite a criar. `press` liga cada aba (`true` = a do agente) ao que ela faz.
pub(crate) fn number_picker(agent_on: bool, personal: (Hsla, Option<String>), agent: Option<(Hsla, String)>, cx: &App,
    press: impl Fn(Button, bool) -> Button) -> Div {
    let active_bg = if theme::is_floating() { theme::accent().alpha(0.24) } else { theme::selected_row() };
    let item = |id: &'static str, on: bool, body: Div, agent: bool| press(Button::new(id)
        .role(Role::Tab).aria_selected(on)
        .custom(ButtonCustomVariant::new(cx).color(if on { active_bg } else { transparent_black() })
            .foreground(if on { theme::text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
        .h(px(29.)).px(px(11.)).rounded(px(7.)).border_1().border_color(if on { theme::border_strong() } else { transparent_black() })
        .when(on, |el| el.bg(active_bg))
        .child(body), agent);
    let label = |text: String, on: bool| div().text_size(px(12.8)).when(on, |el| el.font_weight(FontWeight::SEMIBOLD)).child(text);
    let note = |text: String| div().text_size(px(12.5)).text_color(theme::faint()).child(text);
    let (personal_color, device) = personal;
    let personal = div().flex().items_center().gap(px(7.)).child(dot_color(personal_color))
        .child(label(tr_shared("whatsapp_number_personal", &[]), !agent_on)).children(device.map(note));
    let agent = match agent {
        Some((color, text)) => div().flex().items_center().gap(px(7.)).child(dot_color(color)).child(label(tr("zap_tab_agent"), agent_on))
            .when(!text.is_empty(), |el| el.child(note(text))),
        None => div().text_color(theme::accent_text()).child(label(tr_shared("whatsapp_number_agent_add", &[]), agent_on)),
    };
    let tray = div().id("whatsapp-number-tabs").role(Role::TabList).aria_label(tr_shared("whatsapp_number_label", &[]))
        .flex().flex_wrap().items_center().gap(px(3.)).p(px(3.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::inset())
        .child(item("whatsapp-number-personal", !agent_on, personal, false))
        .child(item("whatsapp-number-agent", agent_on, agent, true));
    div().w_full().flex().flex_wrap().items_center().gap(px(10.)).pl(px(12.)).pr(px(10.)).py(px(6.)).rounded(px(11.))
        .border_1().border_color(theme::border()).bg(theme::settings_section_head_bg())
        .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(tr_shared("whatsapp_number_label", &[])))
        .child(tray)
}

/// O cartão do número de agente conectado ou pausado, sem a linha da versão: da página e da animação da novidade.
pub(crate) fn agent_status_card(paused: bool, headline: String, body: String, tiles: Option<AnyElement>) -> Stateful<Div> {
    settings_box().id("zap-status").p_4().gap_2()
        .child(div().flex().items_center().gap_2().child(dot(if paused { Tone::Amber } else { Tone::Green })).child(card_title(headline)))
        .child(card_text(body))
        .children(tiles)
}

/// Os números da semana do número de agente: pedidos, aprovações pelo código e ligações.
pub(crate) fn agent_stat_tiles(requests: u32, approvals: u32, calls: u32) -> Div {
    div().pt_2().flex().flex_wrap().gap(px(10.))
        .child(tile(grouped_number(u64::from(requests)), tr_shared("whatsapp_agent_stat_requests", &[])))
        .child(tile(grouped_number(u64::from(approvals)), tr_shared("whatsapp_agent_stat_approvals", &[])))
        .child(tile(grouped_number(u64::from(calls)), tr_shared("whatsapp_agent_stat_calls", &[])))
}

/// O cartão "Ligação", da página e da animação da novidade: a faixa da ligação no ar (`live`), a voz com o detalhe dela e o
/// "Ligar para mim quando for urgente". `pick` liga cada opção da voz ao valor dela (`gemini`, `codex`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn call_card(voice: Option<CallVoice>, off: bool, live: Option<AnyElement>, detail: AnyElement, urgent: bool, pick: impl Fn(Press, &'static str) -> Press,
    change_urgent: impl Fn(bool, &mut Window, &mut App) + 'static, window: &mut Window, cx: &App) -> Stateful<Div> {
    let options = [(CallVoice::Gemini, "zap_voice_gemini", "gemini"), (CallVoice::Codex, "zap_voice_codex", "codex")].into_iter()
        .map(|(choice, key, value)| pick(seg_option(SharedString::from(format!("zap-voice-{value}")), tr(key), voice == Some(choice), off, window, cx), value)
            .into_any_element())
        .collect();
    let urgent_title = tr_shared("whatsapp_agent_call_urgent", &[]);
    let switch = toggle("zap-call-urgent".into(), urgent, off, urgent_title.clone(), window, cx, change_urgent);
    settings_box().id("zap-call").p_4().gap_2()
        .child(card_title(tr_shared("whatsapp_agent_call_title", &[])))
        .children(live)
        .child(card_text(tr_shared("whatsapp_agent_call_body", &[])))
        .child(div().pt_2().flex().flex_wrap().items_center().gap_3()
            .child(div().w(px(56.)).text_sm().text_color(theme::faint()).child(tr_shared("whatsapp_agent_call_voice", &[])))
            .child(seg(options))
            .child(detail))
        .child(div().mt_2().pt_3().border_t_1().border_color(theme::border()).flex().items_center().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_sm().child(urgent_title))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("whatsapp_agent_call_urgent_hint", &[]))))
            .child(switch))
}

/// A faixa verde da ligação no ar: a bolinha pulsando (`pulse`), com quem, o tempo, a voz e o modo, e o `hang_up`.
fn live_call_strip(call: &ZapCall, now: i64, pulse: bool, hang_up: Button) -> Stateful<Div> {
    let (title, detail) = call_strip_text(call, now);
    let strip_tint = theme::success();
    let ring = pulse.then(|| div().absolute().top_0().left_0().size(px(9.)).rounded_full().bg(strip_tint)
        .with_animation("zap-call-pulse", Animation::new(CALL_PULSE).repeat(), |el, t| {
            // O anel cresce e some em 70% da volta, e a bolinha fica parada no meio dele.
            let grow = (t / 0.7).min(1.);
            let size = 9. + 16. * grow;
            el.size(px(size)).top(px((9. - size) / 2.)).left(px((9. - size) / 2.)).opacity(0.55 * (1. - grow))
        }));
    div().id("zap-call-live").role(Role::Status).flex().items_center().gap_3().px_3().py(px(10.)).mb_1().rounded(px(9.))
        .border_1().border_color(strip_tint.opacity(0.35)).bg(strip_tint.opacity(0.08))
        .child(div().relative().size(px(9.)).flex_shrink_0().children(ring)
            .child(div().absolute().top_0().left_0().size(px(9.)).rounded_full().bg(strip_tint)))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).truncate().child(title))
            .child(div().text_xs().text_color(theme::muted()).child(detail)))
        .child(hang_up)
}

/// A nota da voz Gemini, no lugar da conta.
pub(crate) fn call_gemini_note() -> AnyElement {
    div().text_xs().text_color(theme::faint()).child(tr_shared("whatsapp_agent_call_gemini_note", &[])).into_any_element()
}

/// A conta Codex da ligação; a página põe o menu das contas.
pub(crate) fn call_account_button(current: &str, off: bool) -> Button {
    Button::new("zap-voice-account").outline().small().rounded(px(8.)).disabled(off)
        .child(div().flex().items_center().gap(px(6.)).max_w(px(220.))
            .child(div().truncate().child(tr_shared("whatsapp_agent_call_codex_account", &[]).replace("{name}", current)))
            .child(chrome::small_icon(IconName::ChevronDown, 13., theme::muted())))
}

/// Um número da semana, no desenho dos números do cartão do pessoal.
fn tile(value: String, label: String) -> Div {
    div().flex_1().min_w(px(140.)).p_3().rounded(px(9.)).border_1().border_color(theme::border()).flex().flex_col().gap(px(2.))
        .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(value))
        .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(label))
}

/// A inicial do nome; grupo em quadrado, pessoa em círculo.
fn avatar(name: &str, group: bool, size: f32) -> Div {
    let initial = name.chars().find(|c| c.is_alphanumeric()).map_or_else(|| "#".to_owned(), |c| c.to_uppercase().collect());
    let initial = if initial.chars().all(|c| c.is_ascii_digit()) { "#".to_owned() } else { initial };
    div().size(px(size)).flex_shrink_0().rounded(if group { px(size * 0.27) } else { px(size) }).flex().items_center().justify_center()
        .bg(if group { theme::success().opacity(0.16) } else { theme::accent().opacity(0.16) })
        .text_color(if group { theme::success() } else { theme::accent_text() })
        .text_size(px(size * 0.42)).font_weight(FontWeight::SEMIBOLD).child(initial)
}

/// O texto da busca no popover: para dono só entra pessoa.
fn chooser_search_label(adding: Adding) -> String {
    tr_shared(if adding == Adding::Owner { "whatsapp_agent_owner_search" } else { "whatsapp_contact_search" }, &[])
}

/// A ficha de uma pessoa ou grupo, com o × de tirar ou o "Trocar" do dono.
fn person_chip(name: String, group: bool, owner: bool, action: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(7.)).pl(px(6.)).pr(px(4.)).py(px(4.)).rounded_full().border_1()
        .border_color(if owner { theme::accent().opacity(0.45) } else { theme::border_strong() })
        .bg(if owner { theme::accent().opacity(0.14) } else { theme::hover() })
        .text_size(px(13.)).text_color(theme::text())
        .child(avatar(&name, group, 18.)).child(name)
        .child(action)
}

impl Hangar {
    /// A máquina do Assistente guarda os avisos, a ligação e os vigiados; sem ela conhecida, a escolhida em "Em".
    fn zap_assistant_api(&self) -> Option<Api> {
        self.assistant_owner_api().map(|(_, _, api)| api).or_else(|| self.api.clone())
    }

    /// A máquina do Assistente para gravar, se o que a tela mostra veio dela. Descoberta depois da leitura, a tela relê
    /// dela em vez de gravar por cima a lista lida de outra máquina.
    fn zap_assistant_write(&mut self, cx: &mut Context<Self>) -> Option<Api> {
        let api = self.zap_assistant_api()?;
        if self.whatsapp.agent.assistant_from.as_deref() == Some(api.identity().as_str()) { return Some(api); }
        self.zap_read_assistant(cx);
        cx.notify();
        None
    }

    /// A linha da página do Assistente abre a tela já na aba do número de agente.
    pub(in crate::app) fn show_agent_number(&mut self) { self.whatsapp.tab = NumberTab::Agent; }

    pub(super) fn zap_opened(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        a.reset_pairing();
        (a.adding, a.add_error, a.owner_error) = (None, None, None);
        if a.busy.is_none() && !a.saving { a.error = None; }
        self.zap_read(false, cx);
        self.zap_read_assistant(cx);
    }

    /// Fora da página: o QR sai da memória e a releitura para.
    pub(super) fn zap_page_left(&mut self) {
        let a = &mut self.whatsapp.agent;
        a.state.seq += 1;
        (a.state.loading, a.reading, a.qr, a.unconfirmed_logout) = (false, false, None, false);
        a.reset_pairing();
        if let Some(Ok(state)) = a.state.value.as_mut() && let Some(pairing) = state.pairing.as_mut() { pairing.qr_svg = None; }
    }

    fn zap_pick_tab(&mut self, tab: NumberTab, cx: &mut Context<Self>) {
        if self.whatsapp.tab == tab { return; }
        self.whatsapp.tab = tab;
        if tab == NumberTab::Agent { self.zap_read(false, cx); } else { self.whatsapp_read(false, cx); }
        cx.notify();
    }

    fn zap_read(&mut self, delay: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let a = &mut self.whatsapp.agent;
        // A releitura não volta ao "Carregando": o que está na tela fica até a resposta.
        let seq = if a.state.value.is_none() { a.state.start() } else { a.state.seq += 1; a.state.seq };
        a.reading = true;
        let wait = a.state.ok().map_or(POLL_EVERY, poll_wait);
        run_no_window(&self.runtime, async move {
            if delay { tokio::time::sleep(wait).await; }
            api.server_read(&["zap"], &[], 15).await
        }, cx, move |this: &mut Self, result, cx| this.zap_loaded(seq, delay, result, cx));
    }

    /// A tela do número de agente está aberta: só nela a releitura segue.
    fn zap_watching(&self) -> bool {
        self.settings == Some(Page::WhatsApp) && self.whatsapp.tab == NumberTab::Agent && !self.window_tray.hidden
    }

    /// `follow`: a releitura de fundo, que não troca pela falha o estado que já está na tela.
    fn zap_loaded(&mut self, seq: u64, follow: bool, result: Result<Value, Failure>, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        if seq != a.state.seq { return; }
        a.reading = false;
        // Servidor anterior ao número de agente: sem a rota, a aba diz que falta atualizar.
        let result = result.map_err(|error| if error.status == Some(404) { tr("zap_old_server") } else { zap_failure(&error) })
            .and_then(|value| serde_json::from_value::<ZapState>(value).map_err(|_| tr("invalid_response")));
        // Falha de acompanhamento: o estado da tela fica, a falha vai ao log, sem aviso, e a releitura segue. Repetida, vai
        // para a tela como qualquer falha, e a faixa da ligação não fica com o relógio andando sem servidor.
        let missed = follow && a.state.ok().is_some() && (result.is_err() || result.as_ref().is_ok_and(call_stalled));
        a.follow_misses = if missed { a.follow_misses + 1 } else { 0 };
        if missed && a.follow_misses < FOLLOW_MISSES {
            let why = match &result { Err(error) => format!("{error}"), Ok(_) => "o zap não respondeu ao status com a ligação no ar".to_owned() };
            crate::log_line(&format!("[zap] releitura do número de agente falhou: {why}"));
            let asked = a.qr_wanted || a.by_phone || a.awaiting_pair.is_some_and(|until| Instant::now() < until);
            if a.state.ok().is_some_and(|state| should_poll_state(state, asked)) && self.zap_watching() { self.zap_read(true, cx); }
            return;
        }
        let was_connected = a.state.ok().map(agent_view) == Some(AgentView::Connected);
        let mut read_allowed = false;
        if let Ok(state) = &result {
            let svg = state.pairing.as_ref().and_then(|p| p.qr_svg.clone());
            a.qr = match (svg, a.qr.take()) {
                (Some(svg), Some((old, image))) if svg == old => Some((old, image)),
                (Some(svg), _) => Some((svg.clone(), Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))),
                (None, _) => None,
            };
            if let Some(number) = state.number.clone().filter(|n| !n.is_empty()) { a.last_number = Some(number); }
            let awaiting = a.awaiting_pair.is_some_and(|until| Instant::now() < until);
            match agent_view(state) {
                AgentView::Connected => {
                    a.reset_pairing();
                    a.unconfirmed_logout = false;
                    read_allowed = !was_connected || a.allowed.value.is_none();
                }
                // O pedido falhou ou a espera passou sem pareamento: o botão de pedir o QR volta.
                AgentView::Pairing if state.pairing.is_none() && a.busy != Some(ZapAct::Pair) && !awaiting => (a.qr_wanted, a.awaiting_pair) = (false, None),
                AgentView::Pairing => {}
                _ => a.awaiting_pair = None,
            }
        }
        let asked = a.qr_wanted || a.by_phone || a.awaiting_pair.is_some_and(|until| Instant::now() < until);
        let poll = result.as_ref().is_ok_and(|state| should_poll_state(state, asked));
        a.state.finish(seq, result);
        if read_allowed {
            self.zap_read_allowed(cx);
            self.zap_search_chats(String::new(), false, cx);
        }
        if poll && self.zap_watching() { self.zap_read(true, cx); }
        cx.notify();
    }

    fn zap_read_allowed(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.whatsapp.agent.allowed.start();
        run_no_window(&self.runtime, async move { api.server_read(&["zap", "allowed"], &[], 15).await }, cx, move |this: &mut Self, result, _| {
            let value = result.map_err(|error| zap_failure(&error))
                .and_then(|value| serde_json::from_value::<Allowed>(value).map_err(|_| tr("invalid_response")));
            this.whatsapp.agent.allowed.finish(seq, value);
        });
    }

    /// Os números da semana, os vigiados, a configuração do Assistente e as contas Codex, da máquina dele.
    fn zap_read_assistant(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.zap_assistant_api() else { return };
        let a = &mut self.whatsapp.agent;
        a.assistant_from = Some(api.identity());
        let (overview, settings, codex) = (a.overview.start(), a.settings.start(), a.codex.start());
        let read = api.clone();
        run_no_window(&self.runtime, async move { read.server_read(&["assistant", "whatsapp"], &[], 15).await }, cx, move |this: &mut Self, result, _| {
            let value = result.map_err(|error| Self::assistant_failure(&error))
                .and_then(|value| serde_json::from_value::<WhatsappOverview>(value).map_err(|_| tr("invalid_response")));
            this.whatsapp.agent.overview.finish(overview, value);
        });
        let read = api.clone();
        run_no_window(&self.runtime, async move { read.server_read(&["assistant"], &[], 15).await }, cx, move |this: &mut Self, result, _| {
            let value = result.map_err(|error| Self::assistant_failure(&error))
                .and_then(|value| serde_json::from_value::<AssistantStatus>(value).map(|status| status.settings).map_err(|_| tr("invalid_response")));
            this.whatsapp.agent.settings.finish(settings, value);
        });
        run_no_window(&self.runtime, async move { api.server_read(&["codex-contas"], &[], 15).await }, cx, move |this: &mut Self, result, _| {
            let value = result.map_err(|error| Self::fetch_failure(&error)).map(|value| value.as_array().into_iter().flatten()
                .filter_map(|account| {
                    let id = account["id"].as_str()?.to_owned();
                    let name = account["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id).to_owned();
                    Some(CodexChoice { id, name, default: account["is_default"].as_bool() == Some(true) })
                }).collect());
            this.whatsapp.agent.codex.finish(codex, value);
        });
    }

    fn zap_act(&mut self, act: ZapAct, body: Option<Value>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let a = &mut self.whatsapp.agent;
        if a.busy.is_some() { return; }
        (a.busy, a.error) = (Some(act), None);
        if act != ZapAct::Pair { a.unconfirmed_logout = false; }
        let path = act.path();
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::POST, path, body, act.timeout()).await }, cx,
            move |this: &mut Self, result, cx| this.zap_acted(act, result, cx));
        cx.notify();
    }

    fn zap_acted(&mut self, act: ZapAct, result: Result<Value, Failure>, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        a.busy = None;
        match result {
            Ok(reply) => {
                if act == ZapAct::Pair { a.awaiting_pair = Some(Instant::now() + PAIR_GRACE); }
                if act == ZapAct::Disconnect { a.unconfirmed_logout = logout_unconfirmed(&reply); }
                if act == ZapAct::Uninstall { (a.allowed, a.last_number) = (Remote::default(), None); }
            }
            // Outra tarefa já em curso: a releitura mostra qual.
            Err(error) if error.code.as_deref() == Some("zap_busy") && matches!(act, ZapAct::Install | ZapAct::Update) => {}
            Err(error) => {
                if act == ZapAct::Pair { a.qr_wanted = false; }
                a.error = Some(zap_failure(&error));
            }
        }
        if self.settings == Some(Page::WhatsApp) { self.zap_read(false, cx); }
        cx.notify();
    }

    fn zap_install(&mut self, cx: &mut Context<Self>) {
        let a = &self.whatsapp.agent;
        if !(a.accepted || a.state.ok().is_some_and(|s| s.accepted_at.is_some())) { return; }
        self.zap_act(ZapAct::Install, Some(json!({"accept": true})), cx);
    }

    fn zap_submit_owner(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.whatsapp.agent.inputs.as_ref().map(|i| i.owner.clone()) else { return };
        let typed = input.read(cx).value();
        match phone_digits(&typed) {
            Some(owner) => { self.whatsapp.agent.owner_error = None; self.zap_act(ZapAct::Account, Some(json!({"owner": format!("+{owner}")})), cx); }
            None => { self.whatsapp.agent.owner_error = Some(phone_error(&typed, "zap_owner_invalid")); cx.notify(); }
        }
    }

    fn zap_by_qr(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        a.by_phone = false;
        // Já em pareamento com QR, só mostra: pedir de novo trocaria o código.
        let showing = a.state.ok().and_then(|s| s.pairing.as_ref()).is_some_and(|p| p.qr_svg.is_some() && !p.qr_expired && p.error.is_empty());
        a.qr_wanted = true;
        if showing { cx.notify(); } else { self.zap_act(ZapAct::Pair, Some(json!({"method": "qr"})), cx); }
    }

    fn zap_by_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        (a.by_phone, a.qr_wanted) = (true, false);
        if let Some(input) = a.inputs.as_ref().map(|i| i.phone.clone()) { input.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    fn zap_submit_phone(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.whatsapp.agent.inputs.as_ref().map(|i| i.phone.clone()) else { return };
        let typed = input.read(cx).value();
        match phone_digits(&typed) {
            Some(phone) => {
                self.whatsapp.agent.phone_error = None;
                self.zap_act(ZapAct::Pair, Some(json!({"method": "code", "phone": phone})), cx);
            }
            None => { self.whatsapp.agent.phone_error = Some(phone_error(&typed, "whatsapp_pair_phone_invalid")); cx.notify(); }
        }
    }

    /// "Trocar o número": o formulário volta sem o código da vez.
    fn zap_change_phone(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        a.hidden_code = a.state.ok().and_then(|s| s.pairing.as_ref()).and_then(|p| p.code.as_ref()).map(|c| c.code.clone());
        cx.notify();
    }

    fn zap_open_add(&mut self, adding: Adding, window: &mut Window, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        (a.adding, a.add_error) = (Some(adding), None);
        if let Some(input) = a.inputs.as_ref().map(|i| i.add.clone()) {
            input.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
        }
        cx.notify();
    }

    fn zap_close_add(&mut self, cx: &mut Context<Self>) {
        (self.whatsapp.agent.adding, self.whatsapp.agent.add_error) = (None, None);
        cx.notify();
    }

    /// Abre ou fecha o popover de "+ contato", "+ grupo" ou "Trocar" do dono: aberto, a busca e o número começam vazios e a lista vem do zap.
    fn zap_open_chooser(&mut self, adding: Adding, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        a.next_owner = None;
        if !open {
            if a.adding == Some(adding) { (a.adding, a.add_error) = (None, None); }
            cx.notify();
            return;
        }
        (a.adding, a.add_error) = (Some(adding), None);
        a.chats.reset();
        if let Some(inputs) = a.inputs.as_ref() {
            let (search, add) = (inputs.search.clone(), inputs.add.clone());
            window.defer(cx, move |window, cx| {
                add.update(cx, |input, cx| input.set_value("", window, cx));
                search.update(cx, |input, cx| {
                    input.set_placeholder(chooser_search_label(adding), window, cx);
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            });
        }
        self.zap_search_chats(String::new(), false, cx);
        cx.notify();
    }

    /// `GET /api/zap/chats?q=`: só a última busca pinta; os nomes achados ficam para os chips.
    fn zap_search_chats(&mut self, query: String, delay: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.whatsapp.agent.chats.start();
        run_no_window(&self.runtime, async move {
            if delay { tokio::time::sleep(SEARCH_DELAY).await; }
            api.server_read(&["zap", "chats"], &[("q", query.trim())], 15).await
        }, cx, move |this: &mut Self, result, _| {
            let value = result.map_err(|error| zap_failure(&error))
                .and_then(|value| serde_json::from_value::<ZapChats>(value).map(|list| list.chats).map_err(|_| tr("invalid_response")));
            let a = &mut this.whatsapp.agent;
            if let Ok(chats) = &value { remember_names(&mut a.chat_names, chats); }
            a.chats.finish(seq, value);
        });
    }

    /// Um contato ou grupo escolhido na lista do zap entra em quem pode falar.
    fn zap_pick_chat(&mut self, chat: ZapChat, cx: &mut Context<Self>) {
        let Some(current) = self.whatsapp.agent.allowed.ok().cloned() else { return };
        if self.whatsapp.agent.saving { return; }
        remember_names(&mut self.whatsapp.agent.chat_names, std::slice::from_ref(&chat));
        if self.whatsapp.agent.adding == Some(Adding::Owner) {
            self.whatsapp.agent.add_error = self.zap_ask_owner(&current, chat.jid).err();
            cx.notify();
            return;
        }
        match allowed_adding(&current, chat.jid, chat.group) {
            Some(next) => {
                (self.whatsapp.agent.adding, self.whatsapp.agent.add_error) = (None, None);
                self.zap_save_allowed(next, cx);
            }
            None => self.whatsapp.agent.add_error = Some(tr("zap_add_already")),
        }
        cx.notify();
    }

    /// Alguém escolhido para dono passa à confirmação, ou volta com o motivo da recusa.
    fn zap_ask_owner(&mut self, current: &Allowed, jid: String) -> Result<(), String> {
        let a = &mut self.whatsapp.agent;
        let agent = a.state.ok().and_then(|s| s.number.as_deref()).filter(|n| !n.is_empty()).or(a.last_number.as_deref());
        if let Some(key) = owner_refusal(current, agent, &jid) { return Err(tr_shared(key, &[])); }
        a.next_owner = Some(jid);
        Ok(())
    }

    fn zap_confirm_owner(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        if a.saving { return; }
        let (Some(current), Some(jid)) = (a.allowed.ok().cloned(), a.next_owner.take()) else { return };
        (a.adding, a.add_error) = (None, None);
        self.zap_save_allowed(allowed_with_owner(&current, jid), cx);
    }

    /// Alguém de quem pode falar entra nos vigiados do número de agente, em "Só avisar".
    fn zap_pick_watched(&mut self, jid: String, name: String, cx: &mut Context<Self>) {
        let Some(overview) = self.whatsapp.agent.overview.ok() else { return };
        match watched_adding(&overview.watched_contacts, WhatsappNumber::Agent, jid, name) {
            AddWatched::Added(next) => {
                (self.whatsapp.agent.adding, self.whatsapp.agent.add_error) = (None, None);
                self.zap_save_watched(WhatsappNumber::Agent, next, cx);
            }
            AddWatched::Already => self.whatsapp.agent.add_error = Some(tr("zap_add_already")),
            AddWatched::Full => self.whatsapp.agent.add_error = Some(tr("zap_watched_full").replace("{n}", &WATCHED_CONTACTS_MAX.to_string())),
        }
        cx.notify();
    }

    /// Tira alguém dos recusados: a próxima mensagem dele volta a virar pergunta ao dono.
    fn zap_unignore(&mut self, jid: String, cx: &mut Context<Self>) {
        if self.whatsapp.agent.saving { return; }
        let Some(api) = self.zap_assistant_write(cx) else { return };
        let a = &mut self.whatsapp.agent;
        if a.saving { return; }
        (a.saving, a.error) = (true, None);
        let body = json!({"jid": jid});
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::POST, &["assistant", "whatsapp", "unignore"], Some(body), 15).await }, cx,
            move |this: &mut Self, result, cx| {
                let a = &mut this.whatsapp.agent;
                a.saving = false;
                let saved = result.map_err(|error| Self::assistant_failure(&error))
                    .and_then(|v| serde_json::from_value::<WhatsappOverview>(v).map_err(|_| tr("invalid_response")));
                match saved {
                    Ok(overview) => a.overview.set(Ok(overview)),
                    Err(error) => { a.error = Some(tr("zap_save_failed").replace("{reason}", &error)); this.zap_read_assistant(cx); }
                }
            });
        cx.notify();
    }

    fn zap_submit_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let a = &mut self.whatsapp.agent;
        let (Some(adding), Some(input)) = (a.adding, a.inputs.as_ref().map(|i| i.add.clone())) else { return };
        if a.saving { return; }
        let text = input.read(cx).value().to_string();
        let added = match adding {
            Adding::Allowed | Adding::Group => {
                let group = adding == Adding::Group;
                let Some(current) = a.allowed.ok().cloned() else { return };
                let jid = if group { group_jid(&text) } else { direct_jid(&text) };
                match jid {
                    None if group => Err(tr("zap_add_group_invalid")),
                    None => Err(phone_error(&text, "whatsapp_pair_phone_invalid")),
                    Some(jid) => match allowed_adding(&current, jid, group) {
                        None => Err(tr("zap_add_already")),
                        Some(next) => { self.zap_save_allowed(next, cx); Ok(()) }
                    },
                }
            }
            Adding::Owner => {
                let Some(current) = a.allowed.ok().cloned() else { return };
                let asked = direct_jid(&text).ok_or_else(|| phone_error(&text, "whatsapp_pair_phone_invalid"))
                    .and_then(|jid| self.zap_ask_owner(&current, jid));
                self.whatsapp.agent.add_error = asked.err();
                cx.notify();
                return;
            }
            Adding::Watched(number) => {
                let Some(overview) = a.overview.ok() else { return };
                match watched_jid(&text) {
                    None => Err(phone_error(&text, "zap_add_watched_invalid")),
                    Some(jid) => {
                        let name = jid_label(&jid, &overview.watched_contacts);
                        match watched_adding(&overview.watched_contacts, number, jid, name) {
                            AddWatched::Already => Err(tr("zap_add_already")),
                            AddWatched::Full => Err(tr("zap_watched_full").replace("{n}", &WATCHED_CONTACTS_MAX.to_string())),
                            AddWatched::Added(next) => { self.zap_save_watched(number, next, cx); Ok(()) }
                        }
                    }
                }
            }
        };
        let a = &mut self.whatsapp.agent;
        match added {
            Ok(()) => { (a.adding, a.add_error) = (None, None); input.update(cx, |input, cx| input.set_value("", window, cx)); }
            Err(error) => a.add_error = Some(error),
        }
        cx.notify();
    }

    fn zap_save_allowed(&mut self, next: Allowed, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let a = &mut self.whatsapp.agent;
        if a.saving { return; }
        (a.saving, a.error) = (true, None);
        let body = json!({"owner": next.owner, "allowed": next.allowed, "groups": next.groups});
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PUT, &["zap", "allowed"], Some(body), 15).await }, cx,
            move |this: &mut Self, result, cx| {
                let a = &mut this.whatsapp.agent;
                a.saving = false;
                match result.map_err(|error| zap_failure(&error)).and_then(|v| serde_json::from_value::<Allowed>(v).map_err(|_| tr("invalid_response"))) {
                    Ok(saved) => a.allowed.set(Ok(saved)),
                    Err(error) => { a.error = Some(tr("zap_save_failed").replace("{reason}", &error)); this.zap_read_allowed(cx); }
                }
            });
        cx.notify();
    }

    fn zap_save_watched(&mut self, number: WhatsappNumber, contacts: Vec<WatchedContact>, cx: &mut Context<Self>) {
        if self.whatsapp.agent.saving { return; }
        let Some(api) = self.zap_assistant_write(cx) else { return };
        let a = &mut self.whatsapp.agent;
        if a.saving { return; }
        (a.saving, a.error) = (true, None);
        // A tela mostra já; a resposta é o que fica.
        if let Some(Ok(overview)) = a.overview.value.as_mut() {
            overview.watched_contacts.retain(|c| c.number != number);
            overview.watched_contacts.extend(contacts.iter().cloned());
        }
        let body = json!({"number": number, "contacts": contacts});
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PUT, &["assistant", "whatsapp", "watched"], Some(body), 15).await }, cx,
            move |this: &mut Self, result, cx| {
                let a = &mut this.whatsapp.agent;
                a.saving = false;
                let saved = result.map_err(|error| Self::assistant_failure(&error))
                    .and_then(|v| serde_json::from_value::<WhatsappOverview>(v).map_err(|_| tr("invalid_response")));
                match saved {
                    Ok(overview) => a.overview.set(Ok(overview)),
                    Err(error) => { a.error = Some(tr("zap_save_failed").replace("{reason}", &error)); this.zap_read_assistant(cx); }
                }
            });
        cx.notify();
    }

    /// Grava só o campo que mudou na configuração do Assistente; a tela muda já e a resposta é o que fica.
    fn zap_patch_settings(&mut self, patch: Value, cx: &mut Context<Self>) {
        if self.whatsapp.agent.saving { return; }
        let Some(api) = self.zap_assistant_write(cx) else { return };
        let a = &mut self.whatsapp.agent;
        if a.saving { return; }
        (a.saving, a.error) = (true, None);
        if let Some(Ok(settings)) = a.settings.value.as_mut()
            && let (Ok(Value::Object(mut current)), Value::Object(fields)) = (serde_json::to_value(&*settings), &patch) {
            current.extend(fields.clone());
            if let Ok(next) = serde_json::from_value::<AssistantSettings>(Value::Object(current)) { *settings = next; }
        }
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(patch), 15).await }, cx,
            move |this: &mut Self, result, cx| {
                let a = &mut this.whatsapp.agent;
                a.saving = false;
                let saved = result.map_err(|error| Self::assistant_failure(&error))
                    .and_then(|v| serde_json::from_value::<AssistantSettings>(v).map_err(|_| tr("invalid_response")));
                match saved {
                    Ok(settings) => a.settings.set(Ok(settings)),
                    Err(error) => { a.error = Some(tr("zap_save_failed").replace("{reason}", &error)); this.zap_read_assistant(cx); }
                }
            });
        cx.notify();
    }

    fn confirm_zap_disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("whatsapp_agent_disconnect_title", &[]), tr_shared("whatsapp_agent_disconnect_body", &[]),
            tr_shared("whatsapp_agent_disconnect", &[]), ButtonVariant::Danger,
            move |_, cx| { let _ = this.update(cx, |this, cx| this.zap_act(ZapAct::Disconnect, None, cx)); true });
    }

    fn confirm_zap_uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("zap_remove_title"), tr("zap_remove_body"), tr_shared("whatsapp_agent_remove_ok", &[]), ButtonVariant::Danger,
            move |_, cx| { let _ = this.update(cx, |this, cx| this.zap_act(ZapAct::Uninstall, None, cx)); true });
    }

    /// Os campos da página, criados uma vez com a janela à mão.
    pub(super) fn zap_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.whatsapp.agent.inputs.is_some() { return; }
        let owner = cx.new(|cx| InputState::new(window, cx).placeholder(tr("zap_owner_placeholder")));
        let phone = cx.new(|cx| InputState::new(window, cx).placeholder(tr("whatsapp_pair_phone_placeholder")));
        let add = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("whatsapp_contact_typed_placeholder", &[])));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("whatsapp_contact_search", &[])));
        let subscriptions = vec![
            cx.subscribe_in(&owner, window, |this: &mut Hangar, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => { this.whatsapp.agent.owner_error = None; cx.notify(); }
                InputEvent::PressEnter { .. } => this.zap_submit_owner(cx),
                _ => {}
            }),
            cx.subscribe_in(&phone, window, |this: &mut Hangar, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => { this.whatsapp.agent.phone_error = None; cx.notify(); }
                InputEvent::PressEnter { .. } => this.zap_submit_phone(cx),
                _ => {}
            }),
            cx.subscribe_in(&add, window, |this: &mut Hangar, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => { this.whatsapp.agent.add_error = None; cx.notify(); }
                InputEvent::PressEnter { .. } => this.zap_submit_add(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&search, window, |this: &mut Hangar, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) && this.whatsapp.agent.adding.is_some() {
                    let query = input.read(cx).value().to_string();
                    this.zap_search_chats(query, true, cx);
                }
            }),
        ];
        self.whatsapp.agent.inputs = Some(Inputs { owner, phone, add, search, _subscriptions: subscriptions });
    }

    /// O seletor "Número", no desenho da faixa "Em" logo acima.
    pub(super) fn render_number_picker(&self, cx: &mut Context<Self>) -> Div {
        // O pessoal: o ponto pela vista dele e o número que o servidor já manda mascarado.
        let personal = self.whatsapp.state.ok();
        let personal_tone = match personal.map(view_of) {
            Some(View::Connected) => Tone::Green,
            Some(View::Unpaired | View::Pairing | View::Working) => Tone::Amber,
            Some(View::Off) | None => Tone::Grey,
            Some(_) => Tone::Red,
        };
        let device = personal.and_then(|s| s.status.as_ref()).and_then(|s| s.device.clone()).filter(|d| !d.is_empty());
        let owner = self.assistant_owner_api().map(|(_, label, _)| label);
        let a = &self.whatsapp.agent;
        let agent = match a.state.ok() {
            Some(state) => agent_tab(state, owner.as_deref(), a.last_number.as_deref()),
            None => Some((Tone::Grey, String::new())),
        };
        let picker = number_picker(self.whatsapp.tab == NumberTab::Agent, (tone_color(personal_tone), device),
            agent.map(|(tone, text)| (tone_color(tone), text)), cx,
            |button, agent| button.on_click(cx.listener(move |this, _, _, cx|
                this.zap_pick_tab(if agent { NumberTab::Agent } else { NumberTab::Personal }, cx))));
        // Só o seletor da página leva a âncora da dica; o da animação da novidade não.
        crate::app::popup::anchor(picker.relative(), crate::tour::anchors::WHATSAPP_NUMBERS)
    }

    pub(super) fn render_whatsapp_agent(&mut self, mut header: PageHeader, mut page: Div, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        if let Some(error) = self.whatsapp.agent.error.clone() { header = header.note(alert_banner("zap-write-error", error)); }
        // A máquina do Assistente achada depois da leitura: a configuração, os vigiados e os números vêm dela.
        if let Some(from) = self.whatsapp.agent.assistant_from.clone()
            && self.zap_assistant_api().is_some_and(|api| api.identity() != from) { self.zap_read_assistant(cx); }
        let a = &self.whatsapp.agent;
        let asked = a.qr_wanted || a.by_phone || a.awaiting_pair.is_some_and(|until| Instant::now() < until);
        if !a.reading && a.busy.is_none() && a.state.ok().is_some_and(|s| should_poll_state(s, asked)) { self.zap_read(true, cx); }
        let state = match &self.whatsapp.agent.state.value {
            Some(Ok(state)) => state.clone(),
            Some(Err(error)) => return SettingsPage::new(header, page.child(alert_banner("zap-load-error", error.clone()))
                .child(div().flex().child(Button::new("zap-retry-load").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| { this.whatsapp.agent.error = None; this.zap_read(false, cx); }))))),
            None if self.whatsapp.agent.state.loading => return SettingsPage::new(header, page.child(div().id("zap-loading").role(Role::Status)
                .text_sm().text_color(theme::muted()).child(tr("loading")))),
            None => return SettingsPage::new(header, page),
        };
        let view = agent_view(&state);
        let busy = self.whatsapp.agent.busy;
        if let Some((kind, reason)) = failed_zap_job(&state).filter(|_| view != AgentView::Working) {
            let key = match kind.as_str() { "update" => "zap_update_failed", "account" => "zap_account_failed", _ => "zap_install_failed" };
            let retry = Button::new("zap-retry-job").outline().small().label(tr("server_retry")).disabled(busy.is_some())
                .on_click(cx.listener(move |this, _, _, cx| match kind.as_str() {
                    "update" => this.zap_act(ZapAct::Update, None, cx),
                    "account" => this.zap_submit_owner(cx),
                    _ => this.zap_install(cx),
                }));
            page = page.child(alert_row("zap-job-failed", tr(key).replace("{reason}", &reason), retry));
        }
        page = match view {
            AgentView::Unsupported => {
                let key = if state.unsupported_reason.as_deref() == Some("glibc_too_old") { "zap_unsupported_glibc" } else { "zap_unsupported_platform" };
                page.child(settings_alert_banner(theme::Alert::Danger, tr(key)).id("zap-unsupported").role(Role::Alert))
            }
            AgentView::Elsewhere => page.children(self.render_zap_elsewhere(&state, cx)),
            AgentView::Working => page.child(render_zap_working(&state)),
            AgentView::Off => page.children(self.render_zap_off(cx)),
            AgentView::NoAccount => page.child(self.render_zap_account(cx)),
            AgentView::Stopped | AgentView::Unreachable => page.child(if view == AgentView::Stopped {
                problem_box("zap-stopped", tr("zap_stopped_title"), tr("zap_stopped_body"))
            } else {
                problem_box("zap-unreachable", tr_shared("whatsapp_agent_unreachable_title", &[]), tr_shared("whatsapp_agent_unreachable_body", &[]))
            }
                .child(div().pt_1().flex().gap_2()
                    .child(Button::new("zap-restart").outline().small().label(tr("server_retry")).loading(busy == Some(ZapAct::Install))
                        .disabled(busy.is_some() || state.accepted_at.is_none()).on_click(cx.listener(|this, _, _, cx| this.zap_install(cx))))
                    .child(Button::new("zap-stopped-remove").ghost().small().label(tr("zap_remove")).loading(busy == Some(ZapAct::Uninstall))
                        .disabled(busy.is_some()).on_click(cx.listener(|this, _, window, cx| this.confirm_zap_uninstall(window, cx)))))),
            AgentView::Pairing => {
                if self.whatsapp.agent.unconfirmed_logout {
                    page = page.child(settings_alert_banner(theme::Alert::Warning, tr("zap_logout_unconfirmed")).id("zap-logout-unconfirmed").role(Role::Status));
                }
                page.child(self.render_zap_pair(&state, cx))
            }
            AgentView::Paused | AgentView::Connected => {
                let paused = view == AgentView::Paused;
                let body = div().flex().flex_col().gap_4()
                    .child(self.render_zap_who(paused, cx))
                    .child(self.render_zap_notify(paused, window, cx))
                    .child(self.render_watched_card(WhatsappNumber::Agent, paused, window, cx))
                    .child(self.render_zap_call(paused, window, cx));
                page.child(self.render_zap_status(&state, paused, cx))
                    .child(if paused { body.opacity(0.45) } else { body })
                    .child(self.render_zap_actions(paused, cx))
            }
        };
        SettingsPage::new(header, page)
    }

    fn render_zap_elsewhere(&self, state: &ZapState, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let text = match self.assistant_owner_api() {
            Some((_, owner, _)) => tr("zap_elsewhere").replace("{machine}", &owner),
            None => tr("zap_elsewhere_unknown"),
        };
        let mut out = vec![settings_alert_banner(theme::Alert::Info, text).id("zap-elsewhere").role(Role::Status).into_any_element()];
        if state.installed {
            let busy = self.whatsapp.agent.busy;
            let here = self.server_label(cx);
            out.push(settings_box().id("zap-left-here").p_4().flex_row().items_center().gap_3()
                .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                    .child(card_title(tr_shared("whatsapp_agent_leftover_title", &[]).replace("{machine}", &here)))
                    .child(card_text(tr_shared("whatsapp_agent_leftover_body", &[]))))
                .child(Button::new("zap-remove-here").small().label(tr_shared("whatsapp_agent_leftover_remove", &[]))
                    .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::danger()).hover(theme::hover()).active(theme::hover()))
                    .border_1().border_color(theme::border()).loading(busy == Some(ZapAct::Uninstall)).disabled(busy.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_zap_uninstall(window, cx))))
                .into_any_element());
        }
        out
    }

    fn render_zap_off(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let a = &self.whatsapp.agent;
        let intro = settings_box().p_4().gap_2().child(card_title(tr_shared("whatsapp_agent_intro_title", &[]))).child(card_text(tr("zap_intro")));
        let risks = RISKS.into_iter().map(|(lead, body)| {
            let lead = tr(lead);
            let text = format!("{lead} {}", tr(body));
            div().text_sm().whitespace_normal().text_color(theme::muted())
                .child(StyledText::new(text).with_highlights([(0..lead.len(),
                    HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })]))
        });
        let accept = Checkbox::new("zap-accept").checked(a.accepted).disabled(a.busy.is_some()).label(tr_shared("whatsapp_agent_accept", &[]))
            .on_click(cx.listener(|this, checked: &bool, _, cx| { this.whatsapp.agent.accepted = *checked; cx.notify(); }));
        let install = Button::new("zap-install").primary().small().label(tr_shared("whatsapp_agent_install", &[])).loading(a.busy == Some(ZapAct::Install))
            .disabled(a.busy.is_some() || !a.accepted).on_click(cx.listener(|this, _, _, cx| this.zap_install(cx)));
        let risk = settings_box().id("zap-risk").p_4().gap_3().child(card_title(tr_shared("whatsapp_agent_risk_title", &[]))).children(risks)
            .child(div().pt_3().border_t_1().border_color(theme::border()).child(accept))
            .child(div().flex().child(install));
        vec![intro, div().child(risk)]
    }

    fn render_zap_account(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let busy = a.busy.is_some();
        let input = a.inputs.as_ref().map(|i| i.owner.clone());
        settings_box().id("zap-account").p_4().gap_3()
            .child(card_title(tr_shared("whatsapp_agent_account_title", &[])))
            .child(card_text(tr("zap_account_body")))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .children(input.map(|input| div().w(px(260.)).child(Input::new(&input).small().disabled(busy).aria_label(tr_shared("whatsapp_agent_account_title", &[])))))
                .child(Button::new("zap-create-account").primary().small().label(tr_shared("whatsapp_agent_account_create", &[])).loading(a.busy == Some(ZapAct::Account))
                    .disabled(busy).on_click(cx.listener(|this, _, _, cx| this.zap_submit_owner(cx)))))
            .children(a.owner_error.clone().map(|error| field_error("zap-owner-error", error)))
    }

    fn render_zap_pair(&self, state: &ZapState, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let busy = a.busy.is_some();
        let pairing = state.pairing.clone().unwrap_or_default();
        let link = |id: &'static str, label: String| Button::new(id).ghost().small().label(label).disabled(busy);
        let title = if a.unconfirmed_logout { tr_shared("whatsapp_agent_pair_again_title", &[]) } else { tr_shared("whatsapp_agent_pair_title", &[]) };
        let mut card = settings_box().id("zap-pair").p_4().gap_3();
        if !pairing.error.trim().is_empty() {
            card = card.child(alert_row("zap-pair-error", tr("zap_pair_error").replace("{reason}", pairing.error.trim()),
                Button::new("zap-pair-retry").outline().small().label(tr("server_retry")).disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| if this.whatsapp.agent.by_phone { this.zap_submit_phone(cx) } else {
                        this.zap_act(ZapAct::Pair, Some(json!({"method": "qr"})), cx);
                    }))));
        }
        let code = pairing.code.clone().filter(|c| !c.code.is_empty() && a.hidden_code.as_deref() != Some(c.code.as_str()));
        card = match (a.by_phone, code) {
            (true, Some(code)) => {
                let boxes = code.code.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '-' {
                    div().px_1().text_color(theme::faint()).child("–")
                } else {
                    div().w(px(34.)).h(px(44.)).rounded(px(8.)).border_1().border_color(theme::border_strong()).bg(theme::inset())
                        .flex().items_center().justify_center().font_family(theme::MONO).text_size(px(20.)).font_weight(FontWeight::SEMIBOLD)
                        .child(c.to_string())
                });
                let minutes = minutes_left(code.valid_until, chrono::Utc::now().timestamp());
                card.child(card_title(tr_shared("whatsapp_agent_code_title", &[])))
                    .child(card_text(tr("zap_code_path")))
                    .child(div().id("zap-pair-code").flex().items_center().gap(px(6.)).children(boxes))
                    .child(div().flex().flex_wrap().items_center().gap_3()
                        .child(div().text_xs().text_color(theme::muted()).child(tr_shared("whatsapp_agent_code_for", &[]).replace("{phone}", &phone_text(&code.phone))
                            .replace("{n}", &minutes.to_string())))
                        .child(link("zap-change-phone", tr_shared("whatsapp_agent_code_change", &[])).on_click(cx.listener(|this, _, _, cx| this.zap_change_phone(cx))))
                        .child(link("zap-back-qr", tr("whatsapp_pair_back_qr")).on_click(cx.listener(|this, _, _, cx| this.zap_by_qr(cx)))))
            }
            (true, None) => {
                let input = a.inputs.as_ref().map(|i| i.phone.clone());
                card.child(card_title(title))
                    .child(card_text(tr("zap_pair_phone_hint")))
                    .child(div().flex().flex_wrap().items_center().gap_2()
                        .children(input.map(|input| div().w(px(220.)).child(Input::new(&input).small().disabled(busy).aria_label(tr("zap_pair_phone_hint")))))
                        .child(Button::new("zap-request-code").primary().small().label(tr("whatsapp_pair_request_code"))
                            .loading(a.busy == Some(ZapAct::Pair)).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.zap_submit_phone(cx)))))
                    .children(a.phone_error.clone().map(|error| field_error("zap-phone-error", error)))
                    .child(div().flex().child(link("zap-back-qr", tr("whatsapp_pair_back_qr")).on_click(cx.listener(|this, _, _, cx| this.zap_by_qr(cx)))))
            }
            (false, _) if a.qr_wanted => {
                let qr = a.qr.as_ref().map(|(_, image)| image.clone()).filter(|_| !pairing.qr_expired);
                let square = div().flex_shrink_0().size(px(184.)).p(px(10.)).rounded(px(12.)).bg(gpui_kit::white()).flex().items_center().justify_center()
                    .child(match qr {
                        Some(qr) => img(qr).size_full().into_any_element(),
                        None => div().text_size(px(12.5)).text_color(gpui_kit::black()).child(tr("whatsapp_pair_waiting")).into_any_element(),
                    });
                let side = div().flex_1().min_w(px(240.)).flex().flex_col().gap_2()
                    .child(card_title(title))
                    .child(card_text(tr_shared("whatsapp_agent_pair_steps", &[])))
                    .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("zap_pair_qr_note")))
                    .when(pairing.qr_expired, |el| el.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(div().text_sm().text_color(theme::warning_text()).child(tr("zap_pair_qr_expired")))
                        .child(Button::new("zap-qr-again").outline().small().label(tr("zap_pair_qr_again")).loading(a.busy == Some(ZapAct::Pair))
                            .disabled(busy).on_click(cx.listener(|this, _, _, cx| this.zap_act(ZapAct::Pair, Some(json!({"method": "qr"})), cx))))))
                    .child(div().flex().child(link("zap-by-phone", tr("zap_pair_by_phone"))
                        .on_click(cx.listener(|this, _, window, cx| this.zap_by_phone(window, cx)))));
                card.child(div().flex().flex_wrap().items_start().gap(px(22.)).child(div().id("zap-qr").child(square)).child(side))
            }
            (false, _) => card.child(card_title(title))
                .child(card_text(tr("zap_pair_show_hint")))
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .child(Button::new("zap-show-qr").primary().small().label(tr("whatsapp_pair_show")).loading(a.busy == Some(ZapAct::Pair))
                        .disabled(busy).on_click(cx.listener(|this, _, _, cx| this.zap_by_qr(cx))))
                    .child(link("zap-by-phone", tr("zap_pair_by_phone")).on_click(cx.listener(|this, _, window, cx| this.zap_by_phone(window, cx))))),
        };
        if a.unconfirmed_logout { card = card.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("whatsapp_agent_pair_keep", &[]))); }
        if a.qr_wanted || a.by_phone {
            card = card.child(div().flex().child(Button::new("zap-cancel-pair").outline().small().label(tr("cancel")).disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| { this.whatsapp.agent.reset_pairing(); cx.notify(); }))));
        }
        card
    }

    /// Conectado ou pausado: o número, onde atende, os três números da semana e a versão.
    fn render_zap_status(&self, state: &ZapState, paused: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let number = state.number.as_deref().filter(|n| !n.is_empty()).or(a.last_number.as_deref()).map(masked_phone);
        let headline = match (paused, number) {
            (false, Some(number)) => tr_shared("whatsapp_agent_connected", &[]).replace("{number}", &number),
            (true, Some(number)) => tr_shared("whatsapp_agent_paused", &[]).replace("{number}", &number),
            (false, None) => tr("zap_state_connected"),
            (true, None) => tr("zap_state_paused"),
        };
        let body = if paused { tr("zap_paused_body") } else { tr_shared("whatsapp_agent_serving", &[]).replace("{machine}", &self.server_label(cx)) };
        let tiles: Option<AnyElement> = match &a.overview.value {
            Some(Ok(o)) => Some(agent_stat_tiles(o.requests_week, o.text_decisions_week, o.calls_week).into_any_element()),
            Some(Err(error)) => Some(alert_row("zap-overview-error", error.clone(), Button::new("zap-overview-retry").outline().small()
                .label(tr("server_retry")).on_click(cx.listener(|this, _, _, cx| this.zap_read_assistant(cx)))).into_any_element()),
            None => Some(div().text_sm().text_color(theme::muted()).child(tr("loading")).into_any_element()),
        };
        let busy = a.busy.is_some();
        let version = state.version.clone().map(|version| {
            let (note, color) = match &state.update {
                Some(update) => (tr("zap_update_available").replace("{tag}", &update.latest), theme::success()),
                None => (tr_shared("whatsapp_agent_up_to_date", &[]), theme::muted()),
            };
            let button = match state.update {
                Some(_) => Button::new("zap-update").primary().small().label(tr("whatsapp_update")),
                None => Button::new("zap-check-update").outline().small().label(tr("whatsapp_check_update")),
            }.loading(a.busy == Some(ZapAct::Update)).disabled(busy || paused)
                .on_click(cx.listener(|this, _, _, cx| this.zap_act(ZapAct::Update, None, cx)));
            div().mt_2().pt_3().border_t_1().border_color(theme::border()).flex().items_center().gap_3()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().flex().items_center().gap_1().text_sm().child("zap").child(div().font_weight(FontWeight::SEMIBOLD).child(format!("v{version}"))))
                    .child(div().text_xs().text_color(color).whitespace_normal().child(note)))
                .child(div().flex_shrink_0().child(button))
        });
        agent_status_card(paused, headline, body, tiles).children(version)
    }

    fn render_zap_who(&self, locked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let mut card = settings_box().id("zap-who").p_4().gap_3().child(card_title(tr_shared("whatsapp_agent_who_title", &[]))).child(card_text(tr("zap_who_body")));
        let allowed = match &a.allowed.value {
            Some(Ok(allowed)) => allowed.clone(),
            Some(Err(error)) => return card.child(alert_row("zap-who-error", error.clone(), Button::new("zap-who-retry").outline().small()
                .label(tr("server_retry")).disabled(locked).on_click(cx.listener(|this, _, _, cx| this.zap_read_allowed(cx))))),
            None => return card.child(div().text_sm().text_color(theme::muted()).child(tr(if locked { "zap_who_paused" } else { "loading" }))),
        };
        let known = a.overview.ok().map(|o| o.watched_contacts.clone()).unwrap_or_default();
        let label = |jid: &str| a.chat_names.get(jid).cloned().unwrap_or_else(|| jid_label(jid, &known));
        let off = locked || a.saving;
        let remove = |jid: &str, name: &str, cx: &mut Context<Self>| {
            let jid = jid.to_owned();
            press(SharedString::from(format!("zap-who-x-{jid}")), Look::Ghost).px(px(4.)).py_0().rounded_full().border_0().disabled(off)
                .text_color(theme::faint()).accessibility_label(tr_shared("whatsapp_contact_remove", &[]).replace("{name}", name)).child("×")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(current) = this.whatsapp.agent.allowed.ok().cloned() else { return };
                    this.zap_save_allowed(allowed_removing(&current, &jid), cx);
                }))
        };
        let owner = person_chip(tr_shared("whatsapp_agent_owner_chip", &[]).replace("{number}", &jid_label(&allowed.owner, &[])), false, true,
            self.zap_chooser(Adding::Owner, off, cx));
        let mut people = vec![owner];
        for jid in allowed.allowed.iter().filter(|jid| **jid != allowed.owner) {
            let name = label(jid);
            let x = remove(jid.as_str(), &name, cx);
            people.push(person_chip(name, false, false, x));
        }
        let mut groups = Vec::new();
        for jid in &allowed.groups {
            let name = label(jid);
            let x = remove(jid.as_str(), &name, cx);
            groups.push(person_chip(name, true, false, x));
        }
        card = card.child(div().flex().flex_wrap().items_center().gap_2().children(people)
                .child(self.zap_chooser(Adding::Allowed, off, cx)))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().w(px(56.)).text_sm().text_color(theme::faint()).child(tr_shared("whatsapp_agent_groups", &[])))
                .children(groups)
                .child(self.zap_chooser(Adding::Group, off, cx)));
        let ignored = a.overview.ok().map(|o| o.ignored.clone()).unwrap_or_default();
        if ignored.is_empty() { return card; }
        let rows: Vec<Div> = ignored.into_iter().enumerate().map(|(n, person)| {
            let name = if person.name.trim().is_empty() { jid_label(&person.jid, &[]) } else { person.name.clone() };
            let jid = person.jid;
            div().flex().items_center().gap_3().py(px(4.))
                .child(avatar(&name, false, 22.))
                .child(div().flex_1().min_w_0().text_sm().truncate().child(name))
                .child(press(SharedString::from(format!("zap-unignore-{n}")), Look::Plain).px(px(10.)).py(px(4.)).text_size(px(12.5)).disabled(off)
                    .child(tr_shared("whatsapp_agent_unignore", &[]))
                    .on_click(cx.listener(move |this, _, _, cx| this.zap_unignore(jid.clone(), cx))))
        }).collect();
        card.child(div().id("zap-ignored").pt_3().border_t_1().border_color(theme::border()).flex().flex_col().gap_1()
            .child(div().text_xs().text_color(theme::faint()).child(tr_shared("whatsapp_agent_ignored_title", &[])))
            .children(rows))
    }

    /// "+ contato" e "+ grupo" de quem pode falar, e o "Trocar" do dono: o popover com a busca nos contatos e grupos do número de agente e o campo
    /// de digitar o número (ou o id do grupo).
    fn zap_chooser(&self, adding: Adding, off: bool, cx: &mut Context<Self>) -> Popover {
        let (id, trigger_id, label) = match adding {
            Adding::Group => ("zap-who-group-chooser", "zap-who-add-group", tr_shared("whatsapp_contact_add_group", &[])),
            Adding::Owner => ("zap-owner-chooser", "zap-owner-change", tr_shared("whatsapp_agent_owner_change", &[])),
            _ => ("zap-who-contact-chooser", "zap-who-add", tr_shared("whatsapp_contact_add_contact", &[])),
        };
        let view = cx.entity();
        let trigger = Button::new(trigger_id).ghost().rounded_full().disabled(off).label(label);
        let trigger = if adding == Adding::Owner {
            trigger.xsmall().bg(theme::accent().opacity(0.22)).text_color(theme::accent_text())
        } else {
            trigger.small().border_1().border_color(theme::border_strong())
        };
        Popover::new(id).anchor(Anchor::TopLeft).open(self.whatsapp.agent.adding == Some(adding))
            .on_open_change({ let view = view.clone(); move |open, window, cx| view.update(cx, |this, cx| this.zap_open_chooser(adding, *open, window, cx)) })
            .trigger(trigger)
            .content(move |_, _, cx| view.update(cx, |this, cx| this.render_zap_chooser(adding, cx)))
    }

    /// A busca, os contatos e os grupos que o zap achou (quem já pode falar aparece sem o Adicionar) e o campo de digitar.
    fn render_zap_chooser(&self, adding: Adding, cx: &mut Context<Self>) -> AnyElement {
        let a = &self.whatsapp.agent;
        let Some((search, add)) = a.inputs.as_ref().map(|i| (i.search.clone(), i.add.clone())) else { return div().into_any_element() };
        if let Some(jid) = a.next_owner.as_deref().filter(|_| adding == Adding::Owner) { return self.render_zap_next_owner(jid, cx); }
        let (groups_only, owner) = (adding == Adding::Group, adding == Adding::Owner);
        let current = a.allowed.ok().cloned().unwrap_or_default();
        let taken = |jid: &str| jid == current.owner
            || (!owner && (current.allowed.iter().any(|j| j == jid) || current.groups.iter().any(|j| j == jid)));
        let (taken_label, pick_label) = if owner { ("whatsapp_agent_owner_current", "whatsapp_agent_owner_choose") }
            else { ("whatsapp_contact_taken", "whatsapp_contact_add") };
        let found = a.chats.ok().cloned().unwrap_or_default();
        let people: Vec<ZapChat> = found.iter().filter(|c| !c.group && !groups_only).cloned().collect();
        let groups: Vec<ZapChat> = found.iter().filter(|c| c.group && !owner).cloned().collect();
        let section = |text: String| div().px_2().pt_2().pb_1().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(text);
        let mut list = div().id("zap-chooser-list").max_h(px(300.)).overflow_y_scroll().flex().flex_col().gap(px(1.));
        let row = |chat: ZapChat, n: usize, cx: &mut Context<Self>| {
            let on_list = taken(&chat.jid);
            let name = if chat.name.trim().is_empty() { jid_label(&chat.jid, &[]) } else { chat.name.trim().to_owned() };
            let sub = chat_sub(&chat);
            let right = if on_list {
                div().text_xs().text_color(theme::accent_text()).child(tr_shared(taken_label, &[]))
            } else {
                div().px(px(9.)).py(px(3.)).rounded(px(7.)).border_1().border_color(theme::border_strong()).text_size(px(12.5))
                    .opacity(0.).group_hover(CHOOSER_ROW_GROUP, |s| s.opacity(1.)).child(tr_shared(pick_label, &[]))
            };
            let group = chat.group;
            press(SharedString::from(format!("zap-chooser-{n}")), Look::Ghost).group(CHOOSER_ROW_GROUP).w_full().justify_between().px_2().py(px(6.)).disabled(on_list || a.saving)
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(10.))
                    .child(avatar(&name, group, 26.))
                    .child(div().min_w_0().flex().flex_col()
                        .child(div().text_sm().text_color(theme::text()).truncate().child(name))
                        .when(!sub.is_empty(), |el| el.child(div().text_xs().text_color(theme::faint()).child(sub)))))
                .child(right)
                .on_click(cx.listener(move |this, _, _, cx| this.zap_pick_chat(chat.clone(), cx)))
        };
        let mut n = 0;
        if !people.is_empty() { list = list.child(section(tr_shared("whatsapp_contact_section_agent", &[]))); }
        for chat in people { list = list.child(row(chat, n, cx)); n += 1; }
        if !groups.is_empty() { list = list.child(section(tr_shared("whatsapp_contact_section_groups", &[]))); }
        for chat in groups { list = list.child(row(chat, n, cx)); n += 1; }
        let status = match &a.chats.value {
            Some(Err(error)) => Some(div().px_2().py_1().text_sm().text_color(theme::danger()).whitespace_normal()
                .child(tr_shared("whatsapp_contact_list_error", &[("error", error.as_str())]))),
            Some(Ok(_)) if n == 0 => Some(div().px_2().py_1().text_sm().text_color(theme::muted()).child(tr_shared("whatsapp_contact_list_empty", &[]))),
            None if a.chats.loading => Some(div().px_2().py_1().text_sm().text_color(theme::muted()).child(tr("loading"))),
            _ => None,
        };
        let hint = groups_only.then(|| div().px_1().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("zap_add_group_hint")));
        let intro = owner.then(|| div().px_1().pt_1().flex().flex_col().gap(px(2.))
            .child(card_title(tr_shared("whatsapp_agent_owner_pick_title", &[]))).child(card_text(tr_shared("whatsapp_agent_owner_pick_body", &[]))));
        div().w(px(340.)).p(px(6.)).flex().flex_col().gap_1()
            .children(intro)
            .child(div().p_1().child(Input::new(&search).small().cleanable(true).aria_label(chooser_search_label(adding))))
            .children(status)
            .when(n > 0, |el| el.child(list))
            .child(div().mt_1().pt_2().px_1().border_t_1().border_color(theme::border()).flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&add).small().disabled(a.saving).aria_label(tr_shared("whatsapp_contact_typed_placeholder", &[]))))
                .child(press("zap-add-ok", Look::Plain).px(px(10.)).py(px(4.)).disabled(a.saving).child(tr_shared(pick_label, &[]))
                    .on_click(cx.listener(|this, _, window, cx| this.zap_submit_add(window, cx)))))
            .children(hint)
            .children(a.add_error.clone().map(|error| field_error("zap-add-error", error)))
            .into_any_element()
    }

    /// O que muda com o dono novo, antes de gravar.
    fn render_zap_next_owner(&self, jid: &str, cx: &mut Context<Self>) -> AnyElement {
        let a = &self.whatsapp.agent;
        let number = jid_label(jid, &[]);
        let name = a.chat_names.get(jid).cloned().unwrap_or_else(|| number.clone());
        let old = a.allowed.ok().map(|allowed| jid_label(&allowed.owner, &[])).unwrap_or_default();
        let point = |text: String| div().flex().gap_2().text_sm().text_color(theme::muted()).child("•").child(div().flex_1().min_w_0().whitespace_normal().child(text));
        div().id("zap-next-owner").w(px(340.)).p(px(10.)).flex().flex_col().gap_2()
            .child(card_title(tr_shared("whatsapp_agent_owner_confirm_title", &[("name", &name)])).whitespace_normal())
            .when(number != name, |el| el.child(card_text(number)))
            .child(point(tr_shared("whatsapp_agent_owner_confirm_talk", &[])))
            .child(point(tr_shared("whatsapp_agent_owner_confirm_approve", &[])))
            .child(point(tr_shared("whatsapp_agent_owner_confirm_old", &[("number", &old)])))
            .child(div().pt_1().flex().justify_end().gap_2()
                .child(Button::new("zap-next-owner-back").outline().small().label(tr_shared("whatsapp_agent_owner_confirm_back", &[]))
                    .on_click(cx.listener(|this, _, _, cx| { this.whatsapp.agent.next_owner = None; cx.notify(); })))
                .child(Button::new("zap-next-owner-ok").primary().small().disabled(a.saving).label(tr_shared("whatsapp_agent_owner_confirm_ok", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.zap_confirm_owner(cx)))))
            .into_any_element()
    }

    /// O campo de adicionar aberto embaixo da lista: número digitado (ou id do grupo).
    fn render_zap_add(&self, adding: Adding, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let input = a.inputs.as_ref().map(|i| i.add.clone());
        let hint = match adding { Adding::Allowed | Adding::Owner => None, Adding::Group => Some(tr("zap_add_group_hint")), Adding::Watched(_) => Some(tr("zap_add_watched_hint")) };
        div().id("zap-add").pt_3().border_t_1().border_color(theme::border()).flex().flex_col().gap_2()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .children(input.map(|input| div().flex_1().min_w(px(220.)).child(Input::new(&input).small().disabled(a.saving).aria_label(tr_shared("whatsapp_contact_typed_placeholder", &[])))))
                .child(press("zap-add-ok", Look::Plain).disabled(a.saving).child(tr_shared("whatsapp_contact_add", &[]))
                    .on_click(cx.listener(|this, _, window, cx| this.zap_submit_add(window, cx))))
                .child(press("zap-add-cancel", Look::Ghost).child(tr("cancel")).on_click(cx.listener(|this, _, _, cx| this.zap_close_add(cx)))))
            .children(hint.map(|hint| div().text_xs().text_color(theme::muted()).whitespace_normal().child(hint)))
            .children(a.add_error.clone().map(|error| field_error("zap-add-error", error)))
    }

    /// Erro da configuração do Assistente dentro do cartão, com o tentar de novo; sem ela ainda, o "Carregando".
    fn zap_settings_problem(&self, id: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.whatsapp.agent.settings.value {
            Some(Ok(_)) => None,
            Some(Err(error)) => Some(alert_row(id, error.clone(), Button::new(SharedString::from(format!("{id}-retry"))).outline().small()
                .label(tr("server_retry")).on_click(cx.listener(|this, _, _, cx| this.zap_read_assistant(cx)))).into_any_element()),
            None => Some(div().text_sm().text_color(theme::muted()).child(tr("loading")).into_any_element()),
        }
    }

    fn render_zap_notify(&self, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let on = a.settings.ok().is_some_and(|s| s.whatsapp_notify);
        let weak = cx.entity().downgrade();
        let switch = toggle("zap-notify".into(), on, locked || a.saving || a.settings.ok().is_none(), tr("zap_notify_title"), window, cx,
            move |next, _, cx| { let _ = weak.update(cx, |this, cx| this.zap_patch_settings(json!({"whatsapp_notify": next}), cx)); });
        settings_box().id("zap-notify-card").p_4().gap_2()
            .child(div().flex().items_center().gap_3()
                .child(div().flex_1().min_w_0().flex().flex_col().gap_1().child(card_title(tr("zap_notify_title"))).child(card_text(tr("zap_notify_body"))))
                .child(switch))
            .children(self.zap_settings_problem("zap-notify-error", cx))
    }

    /// Os contatos vigiados de um número; o pessoal só avisa ou rascunha.
    pub(super) fn render_watched_card(&self, number: WhatsappNumber, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let (id, add_id, body) = match number {
            WhatsappNumber::Agent => ("zap-watched-agent", "zap-watched-agent-add", tr("zap_watched_agent_body")),
            WhatsappNumber::Personal => ("zap-watched-personal", "zap-watched-personal-add", tr_shared("whatsapp_watched_body_personal", &[])),
        };
        let off = locked || a.saving;
        let head = div().flex().items_start().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1().child(card_title(tr_shared("whatsapp_watched_title", &[]))).child(card_text(body)))
            .child(press(add_id, Look::Plain).px(px(10.)).py(px(4.)).disabled(off || a.overview.ok().is_none()).child(tr_shared("whatsapp_contact_add_contact", &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.zap_open_add(Adding::Watched(number), window, cx))));
        let mut card = settings_box().id(id).p_4().gap_2().child(head);
        let all = match &a.overview.value {
            Some(Ok(overview)) => overview.watched_contacts.clone(),
            Some(Err(error)) => return card.child(alert_row(if number == WhatsappNumber::Agent { "zap-watched-agent-error" } else { "zap-watched-personal-error" },
                error.clone(), Button::new(SharedString::from(format!("{id}-retry"))).outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.zap_read_assistant(cx))))),
            None => return card.child(div().text_sm().text_color(theme::muted()).child(tr("loading"))),
        };
        let mine: Vec<WatchedContact> = all.iter().filter(|c| c.number == number).cloned().collect();
        if mine.is_empty() { card = card.child(div().py_2().text_sm().text_color(theme::faint()).child(tr("zap_watched_empty"))); }
        for (n, contact) in mine.iter().enumerate() {
            let name = if contact.name.trim().is_empty() { jid_label(&contact.jid, &[]) } else { contact.name.clone() };
            let options = modes_for(number).iter().map(|&mode| {
                let (base, jid) = (mine.clone(), contact.jid.clone());
                seg_option(SharedString::from(format!("{id}-{}-{n}", mode_key(mode))), tr(mode_key(mode)), contact.mode == mode, off, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = base.iter().cloned().map(|mut c| { if c.jid == jid { c.mode = mode; } c }).collect();
                        this.zap_save_watched(number, next, cx);
                    })).into_any_element()
            }).collect();
            let (base, jid) = (mine.clone(), contact.jid.clone());
            let remove = press(SharedString::from(format!("{id}-x-{n}")), Look::Ghost).px(px(6.)).py_0().border_0().disabled(off)
                .text_color(theme::faint()).accessibility_label(tr_shared("whatsapp_contact_remove", &[]).replace("{name}", &name)).child("×")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = base.iter().filter(|c| c.jid != jid).cloned().collect();
                    this.zap_save_watched(number, next, cx);
                }));
            let group = contact.is_group();
            card = card.child(div().flex().items_center().gap_3().py(px(9.)).when(n > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(10.))
                    .child(avatar(&name, group, 26.))
                    .child(div().min_w_0().flex().flex_col()
                        .child(div().text_sm().truncate().child(name.clone()))
                        .child(div().text_xs().text_color(theme::faint()).child(tr(if group { "zap_kind_group" } else { "zap_kind_chat" })))))
                .child(seg(options))
                .child(remove));
        }
        if a.adding == Some(Adding::Watched(number)) {
            card = card.child(if number == WhatsappNumber::Agent { self.render_zap_watch_pick(cx) } else { self.render_zap_add(Adding::Watched(number), cx) });
        }
        card
    }

    /// O "+ contato" dos vigiados do número de agente: a escolha entre quem pode falar com ele (`agent_watch_options`).
    fn render_zap_watch_pick(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let watched = a.overview.ok().map(|o| o.watched_contacts.clone()).unwrap_or_default();
        let options = a.allowed.ok().map(agent_watch_options).unwrap_or_default();
        let mut list = div().flex().flex_col().gap(px(1.));
        for (n, jid) in options.iter().enumerate() {
            let name = a.chat_names.get(jid).cloned().unwrap_or_else(|| jid_label(jid, &watched));
            let taken = watched.iter().any(|c| c.number == WhatsappNumber::Agent && c.jid == *jid);
            let right = if taken {
                div().text_xs().text_color(theme::accent_text()).child(tr_shared("whatsapp_contact_taken", &[]))
            } else {
                div().text_size(px(12.5)).child(tr_shared("whatsapp_contact_add", &[]))
            };
            let (jid, label) = (jid.clone(), name.clone());
            list = list.child(press(SharedString::from(format!("zap-watch-pick-{n}")), Look::Ghost).w_full().justify_between().px_2().py(px(6.))
                .disabled(taken || a.saving)
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(10.))
                    .child(avatar(&name, jid.ends_with(GROUP), 26.))
                    .child(div().text_sm().truncate().child(name)))
                .child(right)
                .on_click(cx.listener(move |this, _, _, cx| this.zap_pick_watched(jid.clone(), label.clone(), cx))));
        }
        let empty = options.is_empty().then(|| div().text_sm().text_color(theme::muted()).child(tr_shared("whatsapp_contact_list_empty", &[])));
        div().id("zap-watch-pick").pt_3().border_t_1().border_color(theme::border()).flex().flex_col().gap_2()
            .child(list)
            .children(empty)
            .child(div().flex().child(press("zap-add-cancel", Look::Ghost).child(tr("cancel")).on_click(cx.listener(|this, _, _, cx| this.zap_close_add(cx)))))
            .children(a.add_error.clone().map(|error| field_error("zap-add-error", error)))
    }

    fn render_zap_call(&self, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = &self.whatsapp.agent;
        let settings = a.settings.ok();
        let voice = settings.map(|s| s.call_voice);
        let off = locked || a.saving || settings.is_none();
        let detail = match voice {
            Some(CallVoice::Codex) => {
                let accounts = a.codex.ok().cloned().unwrap_or_default();
                let chosen = settings.and_then(|s| s.call_voice_account.clone());
                let current = chosen.as_ref().and_then(|id| accounts.iter().find(|account| account.id == *id)).map(|account| account.name.clone())
                    .or(chosen.clone()).unwrap_or_else(|| tr("assistant_engines_default"));
                let weak = cx.entity().downgrade();
                let loading = a.codex.loading;
                let failed = a.codex.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
                call_account_button(&current, off)
                    .dropdown_menu(move |menu, _, _| {
                        let menu = accounts.iter().fold(menu, |menu, account| {
                            let (weak, id) = (weak.clone(), account.id.clone());
                            menu.item(PopupMenuItem::new(account.name.clone()).checked(chosen.as_deref() == Some(id.as_str()))
                                .on_click(move |_, _, cx| { let _ = weak.update(cx, |this, cx| this.zap_patch_settings(json!({"call_voice_account": id}), cx)); }))
                        });
                        match (&failed, loading) {
                            (Some(error), _) => menu.item(PopupMenuItem::new(error.clone()).disabled(true)),
                            (None, true) => menu.item(PopupMenuItem::new(tr("loading")).disabled(true)),
                            _ => menu,
                        }
                    }).into_any_element()
            }
            _ => call_gemini_note(),
        };
        let urgent = settings.is_some_and(|s| s.call_owner_urgent);
        let live = a.state.ok().and_then(|state| state.call.as_ref()).map(|call| {
            let id = call.id.clone();
            let hang_up = Button::new("zap-call-hang-up").danger().outline().small().label(tr_shared("whatsapp_agent_call_hang_up", &[]))
                .loading(a.busy == Some(ZapAct::HangUp)).disabled(a.busy.is_some())
                .on_click(cx.listener(move |this, _, _, cx| this.zap_act(ZapAct::HangUp, Some(json!({"id": id})), cx)));
            let pulse = !cx.reduce_motion() && chrome::window_active();
            live_call_strip(call, chrono::Utc::now().timestamp(), pulse, hang_up).into_any_element()
        });
        let weak = cx.entity().downgrade();
        call_card(voice, off, live, detail, urgent,
            |option, value| option.on_click(cx.listener(move |this, _, _, cx| {
                let a = &this.whatsapp.agent;
                let chosen = a.settings.ok().and_then(|s| s.call_voice_account.clone());
                let patch = call_voice_patch(value, chosen.as_deref(), a.codex.ok().map_or(&[][..], Vec::as_slice));
                this.zap_patch_settings(patch, cx);
            })),
            move |next, _, cx| { let _ = weak.update(cx, |this, cx| this.zap_patch_settings(json!({"call_owner_urgent": next}), cx)); },
            window, cx)
            .children(self.zap_settings_problem("zap-call-error", cx))
    }

    fn render_zap_actions(&self, paused: bool, cx: &mut Context<Self>) -> Div {
        let a = &self.whatsapp.agent;
        let busy = a.busy.is_some();
        let toggle_run = if paused {
            Button::new("zap-resume").primary().small().label(tr_shared("whatsapp_agent_resume", &[])).loading(a.busy == Some(ZapAct::Resume))
                .on_click(cx.listener(|this, _, _, cx| this.zap_act(ZapAct::Resume, None, cx)))
        } else {
            Button::new("zap-pause").outline().small().label(tr_shared("whatsapp_agent_pause", &[])).loading(a.busy == Some(ZapAct::Pause))
                .on_click(cx.listener(|this, _, _, cx| this.zap_act(ZapAct::Pause, None, cx)))
        }.disabled(busy);
        div().flex().flex_wrap().items_center().gap_2()
            .child(toggle_run)
            .child(Button::new("zap-disconnect").outline().small().label(tr_shared("whatsapp_agent_disconnect", &[])).loading(a.busy == Some(ZapAct::Disconnect))
                .disabled(busy || paused).on_click(cx.listener(|this, _, window, cx| this.confirm_zap_disconnect(window, cx))))
            .child(Button::new("zap-remove").ghost().small().label(tr("zap_remove")).loading(a.busy == Some(ZapAct::Uninstall))
                .disabled(busy).on_click(cx.listener(|this, _, window, cx| this.confirm_zap_uninstall(window, cx))))
    }
}

/// A instalação, a criação da conta ou a atualização em curso, com as etapas na ordem do `step` do servidor.
fn render_zap_working(state: &ZapState) -> Stateful<Div> {
    let job = state.job.as_ref();
    let kind = job.map_or("install", |job| job.kind.as_str());
    let (title, steps) = match kind {
        "account" => ("zap_account_working", &ACCOUNT_STEPS),
        "update" | "auto_update" => ("zap_updating_title", &INSTALL_STEPS),
        _ => ("zap_installing_title", &INSTALL_STEPS),
    };
    let phases = step_states(steps, job.map_or("", |job| job.step.as_str()));
    settings_box().id("zap-working").role(Role::Status).p_4().gap_3()
        .child(card_title(tr(title)))
        .children(steps.iter().zip(phases).enumerate().map(|(n, ((_, label), phase))| step_item(&format!("zap-step-{n}"), tr(label), phase)))
        .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("zap_working_note")))
}

#[cfg(test)]
mod tests {
    use super::{AddWatched, AgentView, Allowed, CodexChoice, WhatsappNumber, WatchMode, WatchedContact, ZapAct, ZapState, agent_tab, agent_view,
        agent_watch_options, allowed_adding, call_voice_patch,
        allowed_removing, allowed_with_owner, direct_jid, failed_zap_job, group_jid, jid_label, logout_unconfirmed, masked_phone, minutes_left, modes_for, phone_text,
        owner_refusal, should_poll_agent, watched_adding, watched_jid, Tone, ZapChats, chat_sub, remember_names, ZapCall, CALL_WATCH_EVERY, call_elapsed,
        call_stalled, call_strip_text, poll_wait, should_poll_state};
    use core::prelude::v1::test;
    use serde_json::json;

    fn zap(value: serde_json::Value) -> ZapState { serde_json::from_value(value).expect("valid zap state") }

    /// Conectado, nesta máquina, com conta: cada teste troca só o campo que o interessa.
    fn running() -> serde_json::Value {
        json!({"supported": true, "unsupported_reason": null, "installed": true, "accepted_at": "2026-12-20T10:00:00Z", "paused": false,
            "assistant_elsewhere": false, "installed_tag": "v0.9.2", "version": "0.9.2", "account": "hangar", "service": "running",
            "connected": true, "number": "5521987654321", "pairing": null, "job": null, "update": null})
    }

    fn with(mut value: serde_json::Value, key: &str, field: serde_json::Value) -> serde_json::Value { value[key] = field; value }

    #[test]
    fn a_silent_status_with_the_call_on_air_is_a_hiccup_and_without_it_the_zap_is_off() {
        let call = json!({"contact": "5564999990000", "name": "Piterson", "started_at": "2026-12-21T10:00:00Z", "voice": "gemini", "mode": "message"});
        assert!(call_stalled(&zap(with(with(running(), "reachable", json!(false)), "call", call.clone()))));
        assert!(!call_stalled(&zap(with(running(), "reachable", json!(false)))), "sem ligação, o zap calado aparece como fora");
        assert!(!call_stalled(&zap(with(with(running(), "reachable", json!(true)), "call", call))));
    }

    #[test]
    fn each_server_state_has_its_own_view() {
        assert_eq!(agent_view(&zap(running())), AgentView::Connected);
        assert_eq!(agent_view(&zap(with(running(), "connected", json!(false)))), AgentView::Pairing);
        assert_eq!(agent_view(&zap(with(with(running(), "service", json!("stopped")), "connected", json!(false)))), AgentView::Stopped);
        let silent = with(with(running(), "reachable", json!(false)), "connected", json!(false));
        assert_eq!(agent_view(&zap(silent)), AgentView::Unreachable, "aceita a conexão e não responde não é parear");
        assert_eq!(agent_view(&zap(with(running(), "reachable", json!(true)))), AgentView::Connected);
        assert_eq!(agent_view(&zap(with(running(), "account", json!(null)))), AgentView::NoAccount);
        assert_eq!(agent_view(&zap(with(running(), "installed", json!(false)))), AgentView::Off);
        let job = json!({"kind": "install", "step": "download", "done": false, "error": null, "outcome": null});
        assert_eq!(agent_view(&zap(with(with(running(), "installed", json!(false)), "job", job))), AgentView::Working);
    }

    /// A passada do relógio do servidor atualiza sem trocar a tela, como o `zapView` do core; a do dono troca.
    #[test]
    fn the_clock_update_keeps_the_screen() {
        let job = |kind: &str| json!({"kind": kind, "step": "download", "done": false, "error": null, "outcome": null});
        assert_eq!(agent_view(&zap(with(running(), "job", job("auto_update")))), AgentView::Connected);
        assert_eq!(agent_view(&zap(with(running(), "job", job("update")))), AgentView::Working);
    }

    /// Trocar para a voz do Codex leva a conta, a escolhida ou a padrão da lista: o servidor recusa Codex sem conta.
    #[test]
    fn choosing_the_codex_voice_sends_an_account() {
        let accounts = [CodexChoice { id: "work".into(), name: "Work".into(), default: false },
            CodexChoice { id: "main".into(), name: "Main".into(), default: true }];
        assert_eq!(call_voice_patch("codex", None, &accounts), json!({"call_voice": "codex", "call_voice_account": "main"}));
        assert_eq!(call_voice_patch("codex", Some("work"), &accounts), json!({"call_voice": "codex", "call_voice_account": "work"}));
        assert_eq!(call_voice_patch("codex", None, &[]), json!({"call_voice": "codex", "call_voice_account": "default"}), "a lista ainda não lida");
        assert_eq!(call_voice_patch("gemini", Some("work"), &accounts), json!({"call_voice": "gemini"}));
    }

    /// O número de agente só vigia quem pode falar com ele (sem o dono) e os grupos dele.
    #[test]
    fn the_agent_number_watches_only_who_can_talk() {
        let owner = "5511999990002@s.whatsapp.net".to_owned();
        let allowed = Allowed { owner: owner.clone(), allowed: vec![owner, "5511999990012@s.whatsapp.net".into()],
            groups: vec!["120363000000000012@g.us".into()] };
        assert_eq!(agent_watch_options(&allowed), ["5511999990012@s.whatsapp.net", "120363000000000012@g.us"]);
    }

    /// Pausado tem o serviço parado: a tela é a de pausado (religar), não a de parado.
    #[test]
    fn paused_wins_over_a_stopped_service() {
        let paused = with(with(with(running(), "paused", json!(true)), "service", json!("stopped")), "number", json!(null));
        assert_eq!(agent_view(&zap(paused)), AgentView::Paused);
    }

    /// Sem pacote nada roda aqui, nem com o Assistente noutra máquina; o Assistente noutra máquina vem antes de instalar.
    #[test]
    fn unsupported_and_elsewhere_come_first() {
        let unsupported = with(with(running(), "supported", json!(false)), "assistant_elsewhere", json!(true));
        assert_eq!(agent_view(&zap(unsupported)), AgentView::Unsupported);
        let elsewhere = with(with(running(), "assistant_elsewhere", json!(true)), "installed", json!(false));
        assert_eq!(agent_view(&zap(elsewhere)), AgentView::Elsewhere);
    }

    #[test]
    fn an_unknown_service_is_an_invalid_reply() {
        assert!(serde_json::from_value::<ZapState>(with(running(), "service", json!("sleeping"))).is_err());
    }

    #[test]
    fn the_failed_job_says_its_kind_and_the_server_reason() {
        let job = |kind: &str, error: serde_json::Value| zap(with(running(), "job", json!({"kind": kind, "step": "start", "done": true, "error": error, "outcome": null})));
        assert_eq!(failed_zap_job(&job("account", json!({"code": "zap_account_refused", "detail": "dono inválido"}))),
            Some(("account".into(), "dono inválido".into())));
        assert_eq!(failed_zap_job(&job("install", json!({"code": "zap_download_failed", "detail": ""}))), Some(("install".into(), "zap_download_failed".into())));
        assert_eq!(failed_zap_job(&job("auto_update", json!({"code": "x", "detail": "y"}))), None, "a passada automática não abre a faixa do dono");
        assert_eq!(failed_zap_job(&job("install", json!(null))), None);
    }

    #[test]
    fn polling_only_while_a_job_runs_or_the_asked_pairing_waits() {
        assert!(should_poll_agent(AgentView::Working, false));
        assert!(should_poll_agent(AgentView::Pairing, true));
        assert!(!should_poll_agent(AgentView::Pairing, false), "sem pedido, o QR não roda à toa");
        assert!(!should_poll_agent(AgentView::Connected, true));
    }

    #[test]
    fn an_unconfirmed_logout_is_flagged_only_when_the_server_says_so() {
        assert!(logout_unconfirmed(&json!({"ok": true, "confirmed": false, "warning": "x"})));
        assert!(!logout_unconfirmed(&json!({"ok": true, "confirmed": true})));
        assert!(!logout_unconfirmed(&json!({"ok": true})));
    }

    #[test]
    fn the_code_counts_whole_minutes_up_and_never_below_zero() {
        assert_eq!(minutes_left(1_000_180, 1_000_000), 3);
        assert_eq!(minutes_left(1_000_121, 1_000_000), 3);
        assert_eq!(minutes_left(1_000_060, 1_000_000), 1);
        assert_eq!(minutes_left(999_000, 1_000_000), 0);
    }

    #[test]
    fn phones_read_like_the_mock() {
        assert_eq!(phone_text("5521991234567"), "+55 21 99123-4567");
        assert_eq!(phone_text("552133334444"), "+55 21 3333-4444");
        assert_eq!(phone_text("14155550100"), "+14155550100");
        assert_eq!(masked_phone("5521987654321"), "+55 21 9876••4321");
        assert_eq!(masked_phone("556499995160"), "+55 64 99••5160");
        assert_eq!(masked_phone("123"), "+123");
    }

    #[test]
    fn typed_numbers_and_group_ids_become_jids() {
        assert_eq!(direct_jid("+55 (21) 99123-4567"), Some("5521991234567@s.whatsapp.net".into()));
        assert_eq!(direct_jid("5521991234567@s.whatsapp.net"), Some("5521991234567@s.whatsapp.net".into()));
        assert_eq!(direct_jid("abc"), None);
        assert_eq!(group_jid("120363012345678901@g.us"), Some("120363012345678901@g.us".into()));
        assert_eq!(group_jid("120363012345678901"), Some("120363012345678901@g.us".into()));
        assert_eq!(group_jid("12345"), None);
        assert_eq!(watched_jid("+55 21 99123-4567"), Some("5521991234567@s.whatsapp.net".into()));
        assert_eq!(watched_jid("120363012345678901"), Some("120363012345678901@g.us".into()), "longo demais para telefone: grupo");
        assert_eq!(watched_jid("64999991234"), None, "telefone sem o 55 não é grupo");
    }

    #[test]
    fn a_jid_shows_the_given_name_or_the_number() {
        let named = WatchedContact { number: WhatsappNumber::Agent, jid: "5521991234567@s.whatsapp.net".into(), name: "Ana".into(), mode: WatchMode::Notify };
        assert_eq!(jid_label("5521991234567@s.whatsapp.net", &[named]), "Ana");
        assert_eq!(jid_label("5521991234567@s.whatsapp.net", &[]), "+55 21 99123-4567");
        assert_eq!(jid_label("120363@g.us", &[]), "120363");
    }

    #[test]
    fn a_new_owner_takes_the_old_one_off_the_list() {
        let (old, ana, new) = ("552181112222@s.whatsapp.net", "5521900000001@s.whatsapp.net", "5564999991234@s.whatsapp.net");
        let current = Allowed { owner: old.into(), allowed: vec![old.into(), ana.into(), "556499991234@s.whatsapp.net".into()], groups: vec!["1@g.us".into()] };
        assert_eq!(allowed_with_owner(&current, new.into()), Allowed { owner: new.into(), allowed: vec![ana.into()], groups: vec!["1@g.us".into()] });
        assert_eq!(owner_refusal(&current, None, old), Some("whatsapp_agent_owner_already"));
        assert_eq!(owner_refusal(&current, None, "5521981112222@s.whatsapp.net"), None, "o nono dígito gravado errado se corrige");
        assert_eq!(owner_refusal(&current, Some("556499991234"), new), Some("whatsapp_agent_owner_is_agent"));
        assert_eq!(owner_refusal(&current, Some("552130004000"), ana), None);
    }

    #[test]
    fn the_owner_never_leaves_the_allowed_list() {
        let owner = "5521991234567@s.whatsapp.net".to_owned();
        let ana = "5521900000001@s.whatsapp.net".to_owned();
        let current = Allowed { owner: owner.clone(), allowed: vec![owner.clone(), ana.clone()], groups: vec!["1@g.us".into()] };
        let after = allowed_removing(&current, &owner);
        assert!(after.allowed.contains(&owner));
        let after = allowed_removing(&current, &ana);
        assert_eq!(after.allowed, vec![owner.clone()]);
        assert_eq!(allowed_removing(&current, "1@g.us").groups, Vec::<String>::new());
        assert_eq!(allowed_adding(&current, ana.clone(), false), None, "já está");
        assert_eq!(allowed_adding(&current, owner.clone(), false), None, "o dono já pode");
        let added = allowed_adding(&current, "5521900000002@s.whatsapp.net".into(), false).expect("novo");
        assert_eq!(added.allowed.len(), 3);
        let group = allowed_adding(&current, "2@g.us".into(), true).expect("grupo novo");
        assert_eq!((group.allowed.len(), group.groups.len()), (2, 2));
    }

    /// "Responder" é só do número de agente (o pessoal não muda de comportamento).
    #[test]
    fn the_personal_number_never_offers_reply() {
        assert!(!modes_for(WhatsappNumber::Personal).contains(&WatchMode::Reply));
        assert!(modes_for(WhatsappNumber::Agent).contains(&WatchMode::Reply));
    }

    #[test]
    fn watched_contacts_stop_at_the_ceiling_of_each_number() {
        let contact = |number, n: usize| WatchedContact { number, jid: format!("55219000000{n:02}@s.whatsapp.net"), name: String::new(), mode: WatchMode::Notify };
        let agent: Vec<WatchedContact> = (0..10).map(|n| contact(WhatsappNumber::Agent, n)).collect();
        assert_eq!(watched_adding(&agent, WhatsappNumber::Agent, "5521911111111@s.whatsapp.net".into(), "x".into()), AddWatched::Full);
        assert_eq!(watched_adding(&agent, WhatsappNumber::Agent, agent[0].jid.clone(), "x".into()), AddWatched::Already);
        // O teto é por número: o pessoal ainda tem vaga, e a lista gravada é só a dele.
        match watched_adding(&agent, WhatsappNumber::Personal, "5521911111111@s.whatsapp.net".into(), "Mãe".into()) {
            AddWatched::Added(list) => {
                assert_eq!(list.len(), 1);
                assert_eq!((list[0].number, list[0].mode, list[0].name.as_str()), (WhatsappNumber::Personal, WatchMode::Notify, "Mãe"));
            }
            other => panic!("devia entrar: {other:?}"),
        }
    }

    #[test]
    fn the_agent_tab_offers_to_add_only_without_the_zap() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(agent_tab(&zap(with(running(), "installed", json!(false))), None, None), None);
        assert_eq!(agent_tab(&zap(running()), None, None), Some((Tone::Green, "+55 21 9876••4321".into())));
        let paused = with(with(with(running(), "paused", json!(true)), "service", json!("stopped")), "number", json!(null));
        assert_eq!(agent_tab(&zap(paused), None, Some("5521987654321")), Some((Tone::Amber, "+55 21 9876••4321".into())), "pausado mostra o último número");
        let elsewhere = with(running(), "assistant_elsewhere", json!(true));
        assert_eq!(agent_tab(&zap(elsewhere), Some("Notebook"), None).map(|(tone, text)| (tone, text.contains("Notebook"))), Some((Tone::Grey, true)));
    }

    /// Os chips de quem pode falar ganham o nome que o zap deu; sem nome, fica o número ou o id.
    #[test]
    fn chats_from_the_zap_keep_only_named_contacts_for_the_chips() {
        let list: ZapChats = serde_json::from_value(json!({"chats": [
            {"jid": "5521900000001@s.whatsapp.net", "name": " Ana ", "number": "5521900000001", "group": false},
            {"jid": "120363000000000012@g.us", "name": "", "number": "", "group": true}]})).expect("lista do servidor");
        let mut names = std::collections::HashMap::new();
        remember_names(&mut names, &list.chats);
        assert_eq!(names.get("5521900000001@s.whatsapp.net").map(String::as_str), Some("Ana"));
        assert!(!names.contains_key("120363000000000012@g.us"), "sem nome, o chip mostra o id");
    }

    /// Na escolha, o grupo mostra quantas pessoas tem como no mock ("Família · 12 pessoas"); sem o tamanho, só "grupo".
    #[test]
    fn a_group_shows_how_many_people_only_when_the_size_is_known() {
        crate::i18n::english_in_this_thread(false);
        let list: ZapChats = serde_json::from_value(json!({"chats": [
            {"jid": "120363000000000012@g.us", "name": "Família", "number": "", "group": true, "participants": 12},
            {"jid": "120363000000000013@g.us", "name": "Só eu", "number": "", "group": true, "participants": 1},
            {"jid": "120363000000000011@g.us", "name": "Avisos", "number": "", "group": true},
            {"jid": "5521900000001@s.whatsapp.net", "name": "Ana", "number": "5521900000001", "group": false}]})).expect("lista do servidor");
        let subs: Vec<String> = list.chats.iter().map(chat_sub).collect();
        assert_eq!(subs, ["12 pessoas", "1 pessoa", "grupo", "+55 21 90000-0001"]);
    }

    /// A faixa da ligação no ar como no mock: o nome da agenda, ou o número sem ele, o tempo em mm:ss (h:mm:ss passando
    /// de uma hora, nunca negativo), a voz e se é conversa com o dono ou recado.
    #[test]
    fn the_live_call_strip_reads_like_the_mock() {
        crate::i18n::english_in_this_thread(false);
        let call = |name: &str, voice: &str, mode: &str| ZapCall { id: "C1".into(), contact: "5521991234567@s.whatsapp.net".into(), name: name.into(),
            started_at: "2026-12-21T14:00:00Z".into(), voice: voice.into(), mode: mode.into() };
        let start = 1_797_861_600;
        assert_eq!(call_strip_text(&call("Piterson", "gemini", "message"), start + 133),
            ("Em ligação com Piterson".to_owned(), "02:13 · voz Gemini · só anota o recado".to_owned()));
        assert_eq!(call_strip_text(&call(" ", "codex", "owner"), start + 3725),
            ("Em ligação com +55 21 99123-4567".to_owned(), "1:02:05 · voz Codex · conversa com você".to_owned()));
        assert_eq!(call_elapsed("2026-12-21T14:00:00Z", start - 5), 0, "o relógio daqui atrás do servidor");
        assert_eq!(call_elapsed("ontem", start), 0);
    }

    /// Conectado, a tela relê para a ligação aparecer e sumir sozinha: devagar sem ela, a cada segundo com ela no ar.
    #[test]
    fn a_connected_number_is_reread_and_faster_with_a_call_on_air() {
        let idle = zap(running());
        assert!(should_poll_state(&idle, false));
        assert_eq!(poll_wait(&idle), CALL_WATCH_EVERY);
        let on_air = zap(with(running(), "call", json!({"contact": "5521991234567@s.whatsapp.net", "name": "Ana",
            "started_at": "2026-12-21T14:00:00Z", "voice": "gemini", "mode": "owner"})));
        assert_eq!(poll_wait(&on_air), std::time::Duration::from_secs(1));
        let paused = with(with(running(), "paused", json!(true)), "service", json!("stopped"));
        assert!(!should_poll_state(&zap(paused), false), "pausado não relê");
    }

    #[test]
    fn slow_actions_wait_past_the_service_start() {
        assert!(ZapAct::Pause.timeout() >= 90 && ZapAct::Resume.timeout() >= 90 && ZapAct::Uninstall.timeout() >= 90);
        assert!(ZapAct::Disconnect.timeout() > 30);
    }
}
