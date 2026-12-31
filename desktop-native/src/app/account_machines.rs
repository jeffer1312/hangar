//! Os computadores da conta do Connect entram sozinhos neste app, ao entrar na conta e enquanto ele está aberto. O que a
//! pessoa tirou daqui fica guardado e só volta pelo "Adicionar". Sai daqui também o aviso de quem entrou na conta sem
//! ninguém liberar.
use super::*;
use super::servers::ServerEntry;
use super::sign_in::Client;
use hangar_connect_client::{AccountDevice, AccountSession, CONNECT_SERVICE_URL, Code, ConnectMachine, DeviceStatus, MachineEntry};
use std::{cell::Cell, collections::BTreeSet, rc::Rc, sync::atomic::{AtomicU64, Ordering}};

/// A volta do relógio. A conta só é relida quando a última leitura passa de `READ_EVERY`, ou de `READ_ENTERED` com a tela
/// "Você entrou" aberta ou enquanto a conta não libera quem lê.
const TICK: Duration = Duration::from_secs(5);
const READ_EVERY: Duration = Duration::from_secs(60);
const READ_ENTERED: Duration = Duration::from_secs(15);
/// Espera entre as tentativas de um computador que não respondeu, em minutos; a última se repete.
const RETRY_MINUTES: [u64; 4] = [1, 5, 15, 60];
/// Computador que recusa a credencial que acabou de dar não ganha outra a cada leitura.
const REENTER_AFTER: Duration = Duration::from_secs(600);
/// O brilho da linha que acabou de entrar.
pub(super) const FLASH: Duration = Duration::from_millis(2200);

/// O que a pessoa escolheu neste computador, por serviço, conta e máquina: sobrevive a sair e entrar.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Memory {
    /// Tirados deste app pela pessoa. Só o "Adicionar" os traz de volta.
    kept_out: BTreeSet<String>,
    /// Os avisos de aparelho novo já dispensados.
    dismissed: BTreeSet<String>,
    /// O nome deste computador no Hangar, para reconhecê-lo na conta quando o Hangar daqui não responde.
    this_name: Option<String>,
}

/// Gravações em ordem: a atrasada não desfaz a mais nova.
static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
static NEXT_WRITE: AtomicU64 = AtomicU64::new(1);

fn memory_path() -> Option<PathBuf> { Some(appearance::dir()?.join("connect-app-machines.json")) }

/// Arquivo que existe e não se lê é erro: tomado por vazio, devolveria ao app o que a pessoa tirou.
fn read_memory(path: &std::path::Path) -> Result<Memory, String> { Ok(appearance::read_json(path)?.unwrap_or_default()) }

/// `(máquina, conta)` do endereço que o Connect dá: `<máquina>.<conta>.hangar.dev.br`. Fora dele, não é da conta.
pub(super) fn split_host(host: &str) -> Option<(&str, &str)> {
    let (machine, account) = host.strip_suffix(".hangar.dev.br")?.split_once('.')?;
    (!machine.is_empty() && !account.is_empty() && !account.contains('.')).then_some((machine, account))
}

fn memory_key(host: &str) -> Option<String> {
    let host = host.to_ascii_lowercase();
    split_host(&host).map(|(machine, account)| format!("{CONNECT_SERVICE_URL}|{account}|{machine}"))
}

/// Os endereços do Connect de uma entrada da lista: o dela e o do terceiro caminho.
pub(super) fn connect_hosts(entry: &ServerEntry) -> Vec<String> {
    [Some(entry.address.as_str()), entry.connect.as_ref().map(|route| route.url.as_str())].into_iter().flatten().filter_map(crate::voice::host_of).collect()
}

/// A entrada de um computador que ainda não terminou. `next`: quando tenta de novo sozinho (segundos Unix); sem ele, só pelo
/// toque da pessoa.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Attempt { Asking, Waiting, Failed { error: String, next: Option<f64>, dropped: bool } }

/// `tries`: as tentativas que já falharam, contando a de agora.
fn retry_minutes(tries: usize) -> u64 { RETRY_MINUTES[tries.saturating_sub(1).min(RETRY_MINUTES.len() - 1)] }

/// O computador entra sozinho agora: ligado, não tirado, sem pedido em voo e com a espera vencida.
fn enters_alone(online: bool, kept_out: bool, attempt: Option<&Attempt>, now: f64) -> bool {
    online && !kept_out && match attempt {
        None => true,
        Some(Attempt::Failed { next: Some(at), .. }) => *at <= now,
        Some(_) => false,
    }
}

/// Por que a entrada num computador falhou. `retry`: pode ser só rede; recusa, limite e pedido vencido esperam a pessoa.
/// `dropped`: ninguém respondeu, ou respondeu com defeito (5xx); só aí a chave do servidor pode entrar no lugar.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EnterFailure { pub(super) text: String, pub(super) retry: bool, pub(super) dropped: bool }

impl EnterFailure {
    pub(super) fn of_client(error: &hangar_connect_client::Error, text: String) -> Self {
        let dropped = match error.status() { Some(status) => status >= 500, None => error.code() == Code::NetworkFailed };
        Self { text, retry: dropped, dropped }
    }

    /// Hangar conectado de antes do `device_status`: só a recusa diz que o outro computador espera a liberação, e ela acaba sozinha.
    pub(super) fn of_server(error: &Failure, text: String) -> Self {
        let code = error.code.as_deref();
        let unreadable = matches!(code, Some("invalid_response" | "connect_peer_invalid"));
        let dropped = error.status.is_none_or(|status| status >= 500) && !unreadable;
        Self { text, retry: dropped || unreadable || code == Some("connect_peer_pending"), dropped }
    }
}

/// A situação de um computador da conta neste app.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Standing { This, InApp, Adding, Waiting, WhenOn, Failed(String), Out }

/// O computador ainda espera a liberação da conta: o pedido seria recusado.
fn unreleased(machine: &ConnectMachine) -> bool { machine.device_status.as_deref() == Some("pending") }

fn standing(this: bool, in_app: bool, online: bool, kept_out: bool, unreleased: bool, attempt: Option<&Attempt>) -> Standing {
    match attempt {
        _ if this => Standing::This,
        _ if in_app => Standing::InApp,
        Some(Attempt::Asking) => Standing::Adding,
        Some(Attempt::Waiting) => Standing::Waiting,
        _ if kept_out => Standing::Out,
        _ if unreleased => Standing::Waiting,
        _ if !online => Standing::WhenOn,
        Some(Attempt::Failed { error, .. }) => Standing::Failed(error.clone()),
        None => Standing::Out,
    }
}

/// Quedas seguidas pela conta antes de usar a chave do servidor: com ela o computador conta como dentro, e a credencial própria não é
/// mais pedida.
const BORROW_AFTER: usize = 2;

/// `failures`: contando a de agora. `answered`: a conta ou o computador já disse não a este app, e a queda seguinte não muda isso.
fn borrows(failure: &EnterFailure, failures: usize, answered: bool) -> bool { failure.dropped && !answered && failures >= BORROW_AFTER }

/// O que a tela Máquinas diz da entrada. A queda que tenta de novo sozinha não é motivo a mostrar: fica só o botão.
fn ahead(standing: Standing, attempt: Option<&Attempt>) -> Option<Standing> {
    match standing {
        Standing::Failed(_) if matches!(attempt, Some(Attempt::Failed { next: Some(_), dropped: true, .. })) => None,
        Standing::Adding | Standing::Waiting | Standing::Failed(_) => Some(standing),
        _ => None,
    }
}

/// A situação à direita do nome; `None` é a que pede um botão. `entering`: a tela "Você entrou", que fala da conexão.
pub(super) fn standing_label(standing: &Standing, entering: bool) -> Option<Div> {
    let text = |key: &str, color: Hsla| div().flex().items_center().gap(px(5.)).flex_shrink_0().text_sm().text_color(color).child(tr_shared(key, &[]));
    Some(match standing {
        Standing::This => text("connect_row_this", theme::muted()),
        Standing::InApp => div().flex().items_center().gap(px(5.)).flex_shrink_0().child(chrome::small_icon(IconName::Check, 14., theme::success_text()))
            .child(text(if entering { "connect_row_connected" } else { "connect_row_in_app" }, theme::success_text())),
        Standing::Adding if entering => text("connect_row_connecting", theme::accent_text()),
        Standing::Adding => text("connect_row_adding", theme::muted()),
        Standing::Waiting => text("connect_row_waiting", theme::warning_text()),
        Standing::WhenOn => text("connect_row_when_on", theme::muted()),
        Standing::Failed(_) | Standing::Out => return None,
    })
}

/// Por onde o app lê a conta: a sessão guardada nele ou, sem ela, o servidor conectado que está na conta.
#[derive(Clone)]
pub(super) enum AccountSource {
    Account { client: Client, session: AccountSession, install_id: String },
    Server { api: Api, label: String },
}

enum ListFailure { Ended, Unlinked, Text(String) }

/// `own`: a linha de quem lê (este app ou o servidor). `blocked`: a conta ainda não liberou quem lê, ou tirou o acesso dele;
/// `None`: os aparelhos não foram lidos, e não se sabe.
struct Listed { machines: Result<Vec<ConnectMachine>, ListFailure>, devices: Vec<AccountDevice>, own: Option<String>, blocked: Option<bool> }

/// Liberado só com os aparelhos lidos: queda não é liberação nem recusa.
fn blocked_by<T, E>(devices: &Result<T, E>, refused: impl FnOnce(&E) -> bool) -> Option<bool> {
    match devices { Ok(_) => Some(false), Err(error) => refused(error).then_some(true) }
}

impl AccountSource {
    async fn list(&self) -> Listed {
        match self {
            Self::Account { client, session, .. } => {
                let (machines, devices) = futures::future::join(client.list_machines(session), client.list_account_devices(session)).await;
                let blocked = blocked_by(&devices, |error| matches!(error.code(),
                    Code::ConnectDevicePending | Code::ConnectDeviceRevoked | Code::ConnectDeviceRequired));
                Listed {
                    machines: machines.map_err(|error| if error.status() == Some(401) { ListFailure::Ended }
                        else { ListFailure::Text(super::sign_in::failure_text(&error, false)) }),
                    devices: devices.unwrap_or_default(), own: session.device.as_ref().map(|key| key.id.clone()), blocked,
                }
            }
            Self::Server { api, .. } => {
                #[derive(serde::Deserialize)]
                struct This { machine_id: String }
                #[derive(serde::Deserialize)]
                struct Body { this: This, machines: Vec<ConnectMachine> }
                let (machines, devices) = futures::future::join(api.server_read(&["connect", "machines"], &[], 15), super::connect::read_account_devices(api)).await;
                let blocked = blocked_by(&devices, super::connect::account_blocked);
                let devices: Vec<AccountDevice> = devices.ok().and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
                let body = match machines {
                    Ok(value) => serde_json::from_value::<Body>(value).map_err(|_| ListFailure::Text(tr("invalid_response"))),
                    // Servidor fora da conta, ou de antes do Connect: não há lista a ler.
                    Err(error) if matches!(error.status, Some(404 | 409)) => Err(ListFailure::Unlinked),
                    Err(error) => Err(ListFailure::Text(super::connect::failure_text(&error))),
                };
                let own = body.as_ref().ok().and_then(|body| devices.iter().find(|row| row.kind == "machine" && row.name == body.this.machine_id))
                    .map(|row| row.device_id.clone());
                Listed { machines: body.map(|body| body.machines), devices, own, blocked }
            }
        }
    }

    async fn enter(&self, machine: &ConnectMachine, waiting: impl FnOnce() + Send) -> Result<(MachineEntry, Option<String>), EnterFailure> {
        match self {
            Self::Account { client, session, install_id } => {
                let entry = client.add_machine(session, machine, &super::sign_in::device_name(), Some(install_id.as_str()), waiting).await
                    .map_err(|error| EnterFailure::of_client(&error, super::sign_in::failure_text(&error, false)))?;
                Ok(super::sign_in::entered(entry).await)
            }
            Self::Server { api, label } => super::connect::enter_machine(api, machine, label, waiting).await,
        }
    }

    /// "Não fui eu": a conta tira o aparelho e o que entrou com ele.
    async fn deny(&self, device: &str) -> Result<(), String> {
        match self {
            Self::Account { client, session, .. } => client.deny_account_device(session, device).await
                .map_err(|error| super::sign_in::failure_text(&error, false)),
            Self::Server { api, .. } => api.server_send(reqwest::Method::POST, &["connect", "account-devices", device, "deny"], None, 20).await
                .map(drop).map_err(|error| super::connect::failure_text(&error)),
        }
    }
}

/// O que uma volta leu. `waiting`: a conta não libera a credencial deste app (`None`: não respondeu); `device`: ela como ficou
/// depois de conferida.
struct Reading { source: AccountSource, listed: Listed, waiting: Option<bool>, device: Option<(AccountSession, DeviceStatus)> }

/// Sem a liberação deste app, confere a credencial dele e lê pelo servidor conectado, quando ele está numa conta.
async fn read_account(mut source: AccountSource, server: Option<AccountSource>) -> Reading {
    let mut listed = source.list().await;
    let mut device = None;
    let mut waiting = if matches!(source, AccountSource::Account { .. }) { listed.blocked } else { Some(false) };
    if let AccountSource::Account { client, session, install_id } = &mut source && waiting == Some(true) {
        device = super::sign_in::recheck_device(client.clone(), session.clone(), install_id.clone()).await;
        if let Some((fresh, DeviceStatus::Approved)) = &device { (*session, waiting) = (fresh.clone(), Some(false)); }
    }
    // Liberado no meio da conferência: a lista de antes foi recusada.
    if waiting == Some(false) && device.is_some() { listed = source.list().await; }
    if waiting == Some(true) && let Some(server) = server {
        let other = server.list().await;
        if other.machines.is_ok() { (source, listed) = (server, other); }
    }
    Reading { source, listed, waiting, device }
}

/// O Hangar deste computador e o que o Connect dele diz; sem Hangar aqui, tudo vazio.
#[derive(Clone, Default)]
pub(super) struct ThisComputer {
    pub(super) api: Option<Api>,
    pub(super) host: Option<String>,
    /// Aceita entrar na conta pela sessão do app, sem a senha.
    pub(super) link_session: bool,
    /// O estado do Connect foi lido: sem ele não se sabe se já está em outra conta.
    pub(super) read: bool,
    /// Endereço e token do que foi achado fora da lista deste app.
    pub(super) found: Option<(String, String)>,
    /// Está instalado aqui e não respondeu.
    pub(super) unreachable: bool,
    /// Fora da conta: a conta e o nome em que ele já esteve.
    pub(super) previous: Option<(String, String)>,
    /// O nome dele no Hangar, que é o que ele leva para a conta.
    pub(super) id: Option<String>,
}

/// A conta e o nome que o Hangar daquele estado já teve; ligado, ou de antes deste campo, nenhum.
fn previous_link(status: &Value) -> Option<(String, String)> {
    let field = |name: &str| status["previous"][name].as_str().filter(|value| !value.is_empty()).map(str::to_owned);
    Some((field("account")?, field("machine_id")?))
}

impl ThisComputer {
    /// `host` é ele antes de sair da conta.
    fn was(&self, host: &str) -> bool {
        self.host.is_none() && self.previous.as_ref().is_some_and(|(account, name)| split_host(host) == Some((name, account)))
    }

    /// Há um Hangar aqui e ele não disse quem é na conta.
    fn unread(&self) -> bool { !self.read && (self.api.is_some() || self.unreachable) }

    /// Sem resposta agora, vale o endereço da última leitura.
    fn or_before(mut self, before: Option<Self>) -> Self {
        let Some(before) = before else { return self };
        if self.unread() { self.host = before.host; }
        if self.id.is_none() && (self.api.is_some() || self.unreachable) { self.id = before.id; }
        self
    }

    /// Pode ser este computador, pelo nome dele no Hangar ou por `name`, o do sistema: adicionado, ele estaria na lista duas vezes.
    fn may_be(&self, host: &str, name: &str) -> bool {
        self.unread() && split_host(host).is_some_and(|(machine, _)| is_name_of(machine, name)
            || self.id.as_deref().is_some_and(|id| is_name_of(machine, &super::sign_in::link_name(id))))
    }
}

/// `Search` pergunta ao sistema pelo serviço instalado.
enum Local { Known(Api), Search, Absent }

async fn read_this(local: Local) -> ThisComputer {
    let (api, found) = match local {
        Local::Known(api) => (Some(api), None),
        Local::Absent => (None, None),
        Local::Search => match super::setup::local_server().await {
            super::setup::LocalServer::Ready { address, token } => (Api::new(&address, &token).ok(), Some((address, token))),
            super::setup::LocalServer::Unreachable => return ThisComputer { unreachable: true, ..ThisComputer::default() },
            super::setup::LocalServer::Missing => (None, None),
        },
    };
    let Some(api) = api else { return ThisComputer::default() };
    let (status, id) = futures::future::join(super::connect::read_status(&api), super::placement::ident(&api)).await;
    match status {
        Ok(status) => ThisComputer { id, host: status["host"].as_str().map(str::to_owned), link_session: status["link_session"] == true, previous: previous_link(&status),
            read: true, api: Some(api), found, unreachable: false },
        // Hangar de antes do Connect: não está em conta nenhuma.
        Err(error) if error.status == Some(404) => ThisComputer { read: true, api: Some(api), found, id, ..ThisComputer::default() },
        Err(error) => {
            crate::log_line(&format!("connect: o estado deste computador não foi lido codigo={}", error.code.as_deref().unwrap_or("sem_resposta")));
            ThisComputer { api: Some(api), found, id, ..ThisComputer::default() }
        }
    }
}

/// O nome com que o servidor entra em `account`: o que ele já teve nela, o dele no Hangar ou `fallback`.
fn name_in_account(previous: Option<(String, String)>, account: &str, id: Option<String>, fallback: &str) -> String {
    previous.filter(|(owner, _)| owner == account).map(|(_, name)| name)
        .or_else(|| id.map(|id| super::sign_in::link_name(&id))).unwrap_or_else(|| fallback.to_owned())
}

/// `base`, `base-2`, `base-3`…, sem passar dos 32 caracteres que o serviço aceita.
fn numbered_name(base: &str, n: usize) -> String {
    if n == 1 { return base.to_owned(); }
    let suffix = format!("-{n}");
    let kept: String = base.chars().take(32 - suffix.len()).collect();
    format!("{}{suffix}", kept.trim_end_matches('-'))
}

/// Até que número a ligação tenta quando o nome já é de outro computador.
const LAST_NUMBER: usize = 9;

/// `machine` é `base` ou um dos números que a ligação lhe daria; "casamento" não é "casa".
fn is_name_of(machine: &str, base: &str) -> bool { (1..=LAST_NUMBER).any(|n| numbered_name(base, n) == machine) }

/// Liga o Hangar de `api` à conta com a sessão do app e devolve o estado do Connect dele. O nome vem de
/// `name_in_account` e vai por `named` antes do pedido; o de outro computador nunca é tomado: tenta o seguinte.
pub(super) async fn link_this_computer(api: &Api, account: &str, token: &str, fallback: &str, named: futures::channel::oneshot::Sender<String>)
    -> Result<Value, Failure> {
    let (status, id) = futures::future::join(super::connect::read_status(api), super::placement::ident(api)).await;
    if id.is_none() { crate::log_line("connect: o nome deste servidor no Hangar não foi lido; a ligação usa o que o app já sabia"); }
    let base = name_in_account(status.ok().as_ref().and_then(previous_link), account, id, fallback);
    let _ = named.send(base.clone());
    let mut n = 1;
    loop {
        let body = json!({"service_url": CONNECT_SERVICE_URL, "account": account, "session_token": token, "only_new": true,
            "machine_name": numbered_name(&base, n), "create_account": false});
        match api.server_send_private(&super::connect::LINK_PATH, body, 180).await {
            Err(error) if n < LAST_NUMBER && error.code.as_deref() == Some("connect_machine_taken") => n += 1,
            reply => return reply,
        }
    }
}

/// Os dois computadores se ligam para as sessões de um falarem com as do outro, como o "Adicionar" da tela sempre fez.
/// Sem ninguém pedir, o que a pessoa tirou daqui continua fora.
async fn link_computers(api: Api, machine: ConnectMachine, by_hand: bool) {
    let outcome = async {
        let list = api.server_read(&["connect", "machines"], &[], 15).await?;
        let apart = list["machines"].as_array().is_some_and(|rows| rows.iter().any(|row| row["host"] == machine.host.as_str() && row["added"] == false));
        if !apart { return Ok(()); }
        api.server_send(reqwest::Method::POST, &["connect", "peers", &machine.machine_id, "link"], (!by_hand).then(|| json!({"auto": true})), 15).await.map(drop)
    };
    if let Err(error) = outcome.await {
        crate::log_line(&format!("connect: os computadores não se ligaram codigo={}", error.code.as_deref().unwrap_or("sem_resposta")));
    }
}

/// A chave que o servidor conectado já usa para falar com o computador; sem `device_id`, que é de credencial própria, e com o nome
/// que o servidor dá a ele no `id`.
async fn borrow_key(api: &Api, machine: &ConnectMachine) -> Result<(MachineEntry, Option<String>), String> {
    let list = api.server_read(&["peers"], &[], 15).await.map_err(|error| Hangar::fetch_failure(&error))?;
    let (peer, url) = super::machines::peer_at(&list, &machine.host).ok_or_else(|| "o servidor não a tem pelo endereço da conta".to_owned())?;
    let token = super::machines::server_key(api, &peer, &url).await?;
    // Sem `ConnectRoute`: a chave é do servidor, e a prova de aparelho desta rota pede a emitida para este app.
    Ok((MachineEntry { id: peer, label: machine.name.clone(), base_url: url, token, device_id: String::new() }, None))
}

/// Quem entrou na conta sem ninguém liberar depois deste aparelho, com a chave de dispensa: um por login, porque o PC e o
/// app dele entram juntos; o PC é quem dá nome ao aviso.
fn newcomers<'a>(rows: &'a [AccountDevice], own: &str, dismissed: &BTreeSet<String>) -> Vec<(&'a str, &'a AccountDevice)> {
    let Some(own) = rows.iter().find(|row| row.device_id == own) else { return Vec::new() };
    let mut found: Vec<(&'a str, &'a AccountDevice)> = Vec::new();
    for row in rows {
        let same_login = row.login.is_some() && row.login == own.login;
        if row.device_id == own.device_id || same_login || !row.self_approved || row.status != "approved" || row.created_at <= own.created_at { continue; }
        let key: &'a str = row.login.as_deref().unwrap_or(&row.device_id);
        if dismissed.contains(key) { continue; }
        match found.iter_mut().find(|(at, _)| *at == key) {
            Some(slot) => if row.kind == "machine" { slot.1 = row; },
            None => found.push((key, row)),
        }
    }
    found
}

/// Os endereços que estavam na conta e não estão mais.
fn gone_hosts(before: &[ConnectMachine], after: &[ConnectMachine]) -> Vec<String> {
    before.iter().filter(|row| !after.iter().any(|kept| kept.machine_id == row.machine_id)).map(|row| row.host.clone()).collect()
}

#[derive(Clone)]
struct Newcomer { key: String, device: String, name: String, machine: bool }

struct NewcomerToast;

#[derive(Default)]
pub(in crate::app) struct AccountWatch {
    memory: Option<Memory>,
    memory_failing: bool,
    pub(super) list: Option<Result<Vec<ConnectMachine>, String>>,
    pub(super) this: Option<ThisComputer>,
    /// Por endereço: o pedido que ainda não terminou, e quando cada um entrou, para o brilho da linha e a espera da reentrada.
    attempts: HashMap<String, Attempt>,
    added_at: HashMap<String, Instant>,
    /// Os endereços salvos que recusaram a credencial deste app (401), até a máquina aceitar uma.
    refused: HashSet<String>,
    /// Os que já têm a credencial nova e seguem abertos com a antiga.
    reconnect: HashSet<String>,
    /// Falhas seguidas de cada um: o tamanho da espera.
    tries: HashMap<String, usize>,
    /// Os que responderam não a este app desde a última entrada ou liberação.
    answered: HashSet<String>,
    /// Os que a pessoa mandou adicionar e ainda não entraram: a entrada que vier depois também é pedido dela.
    wanted: HashSet<String>,
    announced: HashSet<String>,
    denying: HashSet<String>,
    /// O nome com que este computador está entrando na conta: a máquina nova dela não pode entrar aqui como se fosse outra.
    pub(super) linking: Option<String>,
    reading: bool,
    /// Numera as leituras: a que saiu com uma credencial já trocada não entra mais.
    reads: u64,
    last_read: Option<Instant>,
    failing: bool,
    /// Sair da conta muda o número: a resposta de antes não entra mais.
    epoch: u64,
    /// "Sair" deste app também: gravada depois dele, a lista devolveria ao disco as outras máquinas com o token.
    pub(super) exits: u64,
    /// A conta não libera este app: `Pending` espera alguém, `Revoked` espera a pessoa pedir de novo.
    pub(super) waiting: Option<DeviceStatus>,
    /// Por onde a conta foi lida ainda não está liberado.
    blocked: bool,
    /// "Pedir liberação de novo" em voo.
    pub(super) requesting: bool,
}

impl AccountWatch {
    /// A máquina de `address` respondeu à credencial deste app; recusada agora (`true`), a conta é relida já.
    pub(super) fn credential_answered(&mut self, address: String, refused: bool) -> bool {
        if !refused { self.refused.remove(&address); }
        let new = refused && self.refused.insert(address);
        if new { self.last_read = None; }
        new
    }

    /// Liberado agora: as recusas de antes já não valem, e tudo entra sozinho.
    pub(super) fn forget_failures(&mut self) {
        self.attempts.retain(|_, attempt| !matches!(attempt, Attempt::Failed { .. }));
        self.tries.clear();
        self.answered.clear();
    }

    /// O que falhou com quem espera a liberação não conta: liberado, ele entra na hora.
    fn forget_unreleased(&mut self, machines: &[ConnectMachine]) {
        for machine in machines.iter().filter(|machine| unreleased(machine)) {
            if matches!(self.attempts.get(&machine.host), Some(Attempt::Failed { .. })) { self.attempts.remove(&machine.host); }
            self.tries.remove(&machine.host);
        }
    }

    /// A liberação deste app e a de quem lê a conta, como a leitura as deixou; sem resposta (`None`), ficam como estavam. Quem
    /// estava preso e soltou recomeça sem as recusas de antes. Diz se a espera deste app mudou.
    fn release_read(&mut self, waiting: Option<bool>, blocked: Option<bool>, status: Option<DeviceStatus>) -> bool {
        let (before, held) = (self.waiting, self.waiting.is_some() || self.blocked);
        if let Some(waiting) = waiting { self.waiting = waiting.then(|| status.or(before).unwrap_or(DeviceStatus::Pending)); }
        self.blocked = blocked.unwrap_or(self.blocked);
        if held && self.waiting.is_none() && !self.blocked { self.forget_failures(); }
        self.waiting != before
    }
}

impl Hangar {
    pub(super) fn start_account_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            if this.update_in(cx, |this, window, cx| this.account_tick(window, cx)).is_err() { break; }
        }).detach();
    }

    fn account_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in_wait_closed();
        let entered = self.sign_in.entered();
        // No meio da entrada quem manda é a tela dela.
        if !entered && (self.api.is_none() || self.sign_in.in_flow()) { return; }
        let every = if entered || self.account.waiting.is_some() || self.account.blocked { READ_ENTERED } else { READ_EVERY };
        if self.account.last_read.is_none_or(|at| at.elapsed() >= every) { self.read_connect_account(window, cx); }
    }

    /// A sessão guardada no app e o servidor conectado.
    fn account_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Option<AccountSource>, Option<AccountSource>) {
        let account = self.sign_in_known(window, cx).map(|(client, session, install_id)| AccountSource::Account { client, session, install_id });
        let server = self.api.clone().filter(|_| !self.active_invite())
            .map(|api| AccountSource::Server { api, label: self.vault_machine_label(&self.active_key(), cx) });
        (account, server)
    }

    /// Por onde um computador entra: a sessão do app ou, sem ela ou enquanto a conta não a libera, o servidor.
    fn account_source(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AccountSource> {
        let (account, server) = self.account_sources(window, cx);
        if self.account.waiting.is_some() { server.or(account) } else { account.or(server) }
    }

    pub(super) fn read_connect_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.reading || self.account.requesting { return; }
        let (source, server) = match self.account_sources(window, cx) {
            (Some(account), server) => (account, server),
            (None, Some(server)) => (server, None),
            (None, None) => return,
        };
        let entered = self.sign_in.entered();
        // Na entrada ele precisa estar na lista: é o que o "Continuar" abre.
        let listed_here = self.servers.iter().any(|entry| super::servers::is_this_computer(&entry.address));
        let local = match (self.this_machine_api().filter(|_| listed_here || !entered), &self.account.this) {
            (Some(api), _) => Local::Known(api),
            // Nada instalado aqui: fora da entrada não se pergunta ao sistema a cada volta.
            (None, Some(this)) if this.api.is_none() && !this.unreachable && !entered => Local::Absent,
            (None, _) => Local::Search,
        };
        (self.account.reading, self.account.last_read, self.account.reads) = (true, Some(Instant::now()), self.account.reads + 1);
        let reads = self.account.reads;
        let (tx, rx) = futures::channel::oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(futures::future::join(read_account(source, server), read_this(local)).await);
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = rx.await.ok();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.account.reads != reads { return; }
                this.account.reading = false;
                if let Some((reading, computer)) = read { this.account_was_read(reading, computer, window, cx); }
            });
        }).detach();
    }

    fn account_release_read(&mut self, reading: &mut Reading, window: &mut Window, cx: &mut Context<Self>) {
        let status = reading.device.take().map(|(session, status)| { self.sign_in_rechecked(session, status, window, cx); status });
        if !self.account.release_read(reading.waiting, reading.listed.blocked, status) { return; }
        if let Some(status) = self.account.waiting {
            let key = if status == DeviceStatus::Revoked { "connect_error_device_revoked" } else { "connect_device_waiting_release" };
            window.push_notification(Notification::warning(tr_shared(key, &[])), cx);
        }
        cx.notify();
    }

    fn account_was_read(&mut self, mut reading: Reading, computer: ThisComputer, window: &mut Window, cx: &mut Context<Self>) {
        let mut computer = computer.or_before(self.account.this.take());
        match computer.id.clone() {
            Some(id) => if self.account_memory().is_some() { self.change_memory(|memory| memory.this_name = Some(id), window, cx); },
            None if computer.unread() => computer.id = self.account_memory().and_then(|memory| memory.this_name.clone()),
            None => {}
        }
        self.account.this = Some(computer);
        self.account_release_read(&mut reading, window, cx);
        let Reading { source, listed, .. } = reading;
        let entered = self.sign_in.entered();
        let machines = match listed.machines {
            Ok(machines) => machines,
            Err(ListFailure::Ended) => return self.sign_in_ended(window, cx),
            Err(ListFailure::Unlinked) => { (self.account.list, self.account.blocked) = (None, false); return; }
            // A lista boa de antes fica; a queda vai ao diário uma vez.
            Err(ListFailure::Text(text)) => {
                if !std::mem::replace(&mut self.account.failing, true) { crate::log_line(&format!("connect: os computadores da conta não foram lidos: {text}")); }
                if !matches!(self.account.list, Some(Ok(_))) { self.account.list = Some(Err(text)); }
                if entered { cx.notify(); }
                return;
            }
        };
        self.account.failing = false;
        let changed = !matches!(&self.account.list, Some(Ok(before)) if *before == machines);
        self.account.list = Some(Ok(machines.clone()));
        // Antes de adicionar os outros: este computador entra na lista pelo endereço dele, não pelo do Connect.
        if entered { self.sign_in_list_read(window, cx); }
        let held = self.account.blocked || matches!(source, AccountSource::Account { .. }) && self.account.waiting.is_some();
        if !held { self.add_missing(&source, &machines, window, cx); }
        if !entered && let Some(own) = listed.own { self.announce_newcomers(&source, &listed.devices, &own, window, cx); }
        if changed { self.connect_account_changed(cx); }
        if entered { cx.notify(); }
    }

    /// Cada computador ligado da conta que falta neste app ganha um pedido.
    pub(super) fn add_missing(&mut self, source: &AccountSource, machines: &[ConnectMachine], window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect_entered(window, cx);
        // Antes da primeira leitura deste computador não se sabe se ele é um deles.
        let Some(this) = self.account.this.clone() else { return };
        if self.account_memory().is_none() { return; }
        self.account.forget_unreleased(machines);
        let here = super::sign_in::link_name(&super::invite::computer_name().unwrap_or_default());
        let now = super::side::now_seconds();
        let missing: Vec<ConnectMachine> = machines.iter().filter(|machine| !self.is_this_host(&machine.host) && !this.may_be(&machine.host, &here)
            && !self.inside(&machine.host) && !unreleased(machine)
            && self.account.added_at.get(&machine.host).is_none_or(|at| at.elapsed() >= REENTER_AFTER)
            && enters_alone(machine.online, self.kept_out(&machine.host), self.account.attempts.get(&machine.host), now)).cloned().collect();
        for machine in missing { self.enter_account_machine(source.clone(), machine, false, window, cx); }
    }

    /// Está no app e aceita a credencial dele. A recusada nasce de novo pela conta, que é quem libera este app.
    fn inside(&self, host: &str) -> bool { self.in_app_list(host) && !self.refuses(host) }

    fn refuses(&self, host: &str) -> bool {
        self.servers.iter().any(|entry| !entry.disabled && !entry.invite && crate::voice::host_of(&entry.address).as_deref() == Some(host)
            && self.account.refused.contains(&super::servers::norm(&entry.address)))
    }

    /// Reabre com a credencial nova o servidor ativo ou a conversa na tela. Trocaria o que a pessoa está digitando (a mensagem da
    /// fila em edição, ou outro servidor no diálogo de conexão): aí espera a próxima leitura da conta.
    fn reconnect_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for address in std::mem::take(&mut self.account.reconnect) {
            if self.queue_edit_active() || self.connection_dialog && super::servers::norm(&self.address.read(cx).value()) != address {
                self.account.reconnect.insert(address);
                continue;
            }
            let Some(entry) = self.servers.iter().find(|entry| super::servers::norm(&entry.address) == address).cloned() else { continue };
            if self.is_active_key(&address) { self.activate_server(entry, window, cx); }
            else if self.open_key().as_deref() == Some(address.as_str()) && let Some(session) = self.selected.clone()
                && let Ok(api) = crate::api::Api::new(&entry.address, &entry.token) { self.open_session(Some(api), session, window, cx); }
        }
    }

    fn is_this_host(&self, host: &str) -> bool {
        self.account.this.as_ref().is_some_and(|this| this.host.as_deref() == Some(host) || this.was(host))
            || self.account.linking.as_deref().is_some_and(|base| split_host(host).is_some_and(|(machine, _)| is_name_of(machine, base)))
    }

    fn kept_out(&self, host: &str) -> bool {
        self.account.memory.as_ref().is_some_and(|memory| memory_key(host).is_some_and(|key| memory.kept_out.contains(&key)))
    }

    pub(super) fn account_standing(&self, machine: &ConnectMachine) -> Standing {
        let host = &machine.host;
        standing(self.is_this_host(host), self.inside(host), machine.online, self.kept_out(host), unreleased(machine), self.account.attempts.get(host))
    }

    /// O que a entrada sozinha faz agora com a máquina que o servidor conhece por `url` e falta neste app. `None`: não há entrada a
    /// esperar, e quem decide é a pessoa.
    pub(super) fn entry_ahead(&self, url: &str) -> Option<Standing> {
        let machine = self.account_machine_at(url)?;
        ahead(self.account_standing(machine), self.account.attempts.get(&machine.host))
    }

    /// O pedido foi feito e espera a liberação na outra máquina; a que só falta liberar na conta não tem pedido em curso.
    pub(super) fn entry_awaits_approval(&self, url: &str) -> bool {
        self.account_machine_at(url).is_some_and(|machine| self.account.attempts.get(&machine.host) == Some(&Attempt::Waiting))
    }

    fn account_machine_at(&self, url: &str) -> Option<&ConnectMachine> {
        let host = crate::voice::host_of(url)?;
        let Some(Ok(list)) = &self.account.list else { return None };
        list.iter().find(|machine| machine.host.eq_ignore_ascii_case(&host))
    }

    /// A máquina `id` já está salva aqui, ou pode estar: a entrada que ainda não disse o nome dela pode ser esta por outro endereço, e a
    /// chave do servidor abriria uma segunda linha.
    fn may_be_saved(&self, id: &str) -> bool {
        let identities = self.identities();
        self.servers.iter().filter(|entry| !entry.invite && !entry.ephemeral).any(|entry| {
            let name = entry.lan.as_ref().map(|lan| lan.id.as_str()).filter(|id| !id.is_empty())
                .or_else(|| identities.get(&super::servers::norm(&entry.address)).map(String::as_str)).or_else(|| self.known_id(&entry.id));
            name.is_none_or(|name| name == id)
        })
    }

    /// Entrou há pouco: a linha brilha.
    pub(super) fn just_added(&self, host: &str) -> bool { self.account.added_at.get(host).is_some_and(|at| at.elapsed() < FLASH) }

    /// "Adicionar" e "Tentar de novo": desfaz o "Tirar deste app" e pede já; desligado ou sem a liberação, ele entra depois.
    pub(super) fn add_by_hand(&mut self, machine: ConnectMachine, source: Option<AccountSource>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.account.attempts.get(&machine.host), Some(Attempt::Asking | Attempt::Waiting)) { return; }
        if self.kept_out(&machine.host) && let Some(key) = memory_key(&machine.host) {
            self.change_memory(|memory| { memory.kept_out.remove(&key); }, window, cx);
        }
        self.account.attempts.remove(&machine.host);
        self.account.wanted.insert(machine.host.clone());
        if machine.online && !unreleased(&machine) && let Some(source) = source.or_else(|| self.account_source(window, cx)) {
            self.enter_account_machine(source, machine, true, window, cx);
        }
        cx.notify();
    }

    fn enter_account_machine(&mut self, source: AccountSource, machine: ConnectMachine, by_hand: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tries = self.account.tries.get(&machine.host).copied().filter(|_| !by_hand).unwrap_or(0);
        self.account.attempts.insert(machine.host.clone(), Attempt::Asking);
        let link = match &source {
            AccountSource::Server { api, .. } => Some(api.clone()),
            AccountSource::Account { .. } => self.account.this.as_ref().filter(|this| this.host.is_some()).and_then(|this| this.api.clone()),
        };
        let (host, name, epoch, exits) = (machine.host.clone(), machine.name.clone(), self.account.epoch, self.account.exits);
        // Quem está no app e foi recusado pode ter sido tirado de propósito: a chave do servidor só entra em quem falta.
        let lender = self.api.clone().filter(|_| !self.active_invite() && !self.in_app_list(&host));
        let answered = self.account.answered.contains(&host);
        let wanted = self.account.wanted.contains(&host);
        let (tx, rx) = futures::channel::oneshot::channel();
        let (waiting, asked) = futures::channel::oneshot::channel::<()>();
        self.runtime.spawn(async move {
            let mut result = source.enter(&machine, move || { let _ = waiting.send(()); }).await;
            if let Err(failure) = &result {
                crate::log_line(&format!("connect: {} não entrou neste app pela conta: {}", machine.machine_id, failure.text));
                if let Some(api) = lender.filter(|_| borrows(failure, tries + 1, answered)) {
                    match borrow_key(&api, &machine).await {
                        Ok(entry) => result = Ok(entry),
                        Err(error) => crate::log_line(&format!("connect: {} também não entrou com a chave do servidor: {error}", machine.machine_id)),
                    }
                }
            }
            // Quem emprestou a chave já está ligado a ele.
            let entered = result.as_ref().is_ok_and(|(entry, _)| !entry.device_id.is_empty());
            // O token sai uma vez só: a lista o guarda antes de qualquer outro pedido.
            let _ = tx.send(result);
            if entered && let Some(api) = link { link_computers(api, machine, wanted).await; }
        });
        cx.spawn_in(window, async move |this, cx| {
            if asked.await.is_ok() {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.account.epoch != epoch { return; }
                    this.account.attempts.insert(host.clone(), Attempt::Waiting);
                    if by_hand { window.push_notification(Notification::info(tr("connect_computer_approve_there").replace("{name}", &name)), cx); }
                    cx.notify();
                });
            }
            let result = rx.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let same_account = this.account.epoch == epoch;
                if same_account { this.account.attempts.remove(&host); }
                if this.account.exits != exits { return; }
                match result {
                    // A chave do servidor pode ser lida de novo: não entra depois de a pessoa sair da conta ou tirar o computador.
                    Ok(Ok((entry, _))) if entry.device_id.is_empty() && (!same_account || this.kept_out(&host)) => return cx.notify(),
                    Ok(Ok((entry, _))) if entry.device_id.is_empty() && (this.in_app_list(&host) || this.may_be_saved(&entry.id)) => {
                        let failure = tr_shared("connect_error_network", &[]);
                        crate::log_line(&format!("connect: a chave do servidor para {} foi deixada: pode já estar neste app por outro endereço", entry.id));
                        this.account.tries.insert(host.clone(), tries + 1);
                        let next = Some(super::side::now_seconds() + (60 * retry_minutes(tries + 1)) as f64);
                        this.account.attempts.insert(host, Attempt::Failed { error: failure, next, dropped: true });
                    }
                    // O token sai uma vez só e o computador é desta pessoa: fica guardado mesmo se a conta mudou na espera.
                    Ok(Ok((entry, machine_id))) => {
                        let url = entry.base_url.clone();
                        let entry = this.keep_entered(entry, machine_id, cx);
                        this.machine_entered(None, &url, &entry.address, cx);
                        this.account.wanted.remove(&host);
                        let address = super::servers::norm(&entry.address);
                        if this.account.refused.remove(&address) {
                            this.account.reconnect.insert(address);
                            this.reconnect_entered(window, cx);
                        }
                        if same_account {
                            this.account.tries.remove(&host);
                            this.account.answered.remove(&host);
                            this.account.added_at.insert(host, Instant::now());
                            this.connect_account_changed(cx);
                        }
                    }
                    _ if !same_account => return,
                    Ok(Err(failure)) => {
                        this.account.tries.insert(host.clone(), tries + 1);
                        if !failure.dropped { this.account.answered.insert(host.clone()); }
                        let next = failure.retry.then(|| super::side::now_seconds() + (60 * retry_minutes(tries + 1)) as f64);
                        this.account.attempts.insert(host, Attempt::Failed { error: failure.text, next, dropped: failure.dropped });
                    }
                    // O pedido morreu sem resposta: a próxima leitura tenta de novo.
                    Err(_) => {}
                }
                cx.notify();
            });
        }).detach();
    }

    /// `None`: o arquivo existe e não foi lido, e sem ele nada entra sozinho.
    fn account_memory(&mut self) -> Option<&mut Memory> {
        if self.account.memory.is_none() {
            match memory_path().ok_or_else(|| "sem pasta de configuração".to_owned()).and_then(|path| read_memory(&path)) {
                Ok(memory) => (self.account.memory, self.account.memory_failing) = (Some(memory), false),
                Err(error) => if !std::mem::replace(&mut self.account.memory_failing, true) {
                    crate::log_line(&format!("connect: o que foi tirado deste app não foi lido: {error}"));
                },
            }
        }
        self.account.memory.as_mut()
    }

    fn change_memory(&mut self, change: impl FnOnce(&mut Memory), window: &mut Window, cx: &mut Context<Self>) {
        let (done, written) = futures::channel::oneshot::channel();
        match self.account_memory() {
            None => { let _ = done.send(Err(std::io::Error::other("arquivo sem leitura"))); }
            Some(memory) => {
                let before = memory.clone();
                change(memory);
                if *memory == before { return; }
                let (copy, generation) = (memory.clone(), NEXT_WRITE.fetch_add(1, Ordering::Relaxed));
                self.runtime.spawn_blocking(move || { let _ = done.send(appearance::save_json(memory_path(), generation, &WRITTEN, &copy)); });
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Err(error)) = written.await else { return };
            crate::log_line(&format!("connect: o que foi tirado deste app não foi guardado codigo={:?}", error.kind()));
            let _ = this.update_in(cx, |_, window, cx| window.push_notification(Notification::warning(tr_shared("connect_app_memory_failed", &[])), cx));
        }).detach();
    }

    /// As entradas da lista destes endereços do Connect, também quando ele é só a rota extra.
    pub(super) fn entries_at(&self, hosts: &[String]) -> Vec<String> {
        self.servers.iter().filter(|entry| connect_hosts(entry).iter().any(|at| hosts.iter().any(|host| host.eq_ignore_ascii_case(at))))
            .map(|entry| entry.id.clone()).collect()
    }

    /// Os computadores destes endereços não voltam sozinhos.
    pub(super) fn keep_out(&mut self, hosts: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<String> = hosts.iter().filter_map(|host| memory_key(host)).collect();
        if keys.is_empty() { return; }
        for host in &hosts {
            self.account.attempts.remove(host);
            self.account.wanted.remove(host);
        }
        self.change_memory(|memory| memory.kept_out.extend(keys), window, cx);
    }

    /// Saiu da conta: o que estava em voo era dela.
    pub(super) fn account_left(&mut self) {
        let account = &mut self.account;
        (account.epoch, account.reads, account.reading, account.last_read, account.list) = (account.epoch + 1, account.reads + 1, false, None, None);
        (account.waiting, account.blocked, account.requesting) = (None, false, false);
        account.attempts.clear();
        account.tries.clear();
        account.answered.clear();
        account.wanted.clear();
        account.added_at.clear();
    }

    /// "Pedir liberação de novo", depois de a conta tirar o acesso deste app.
    pub(super) fn request_release_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.requesting { return; }
        let Some((client, session, install_id)) = self.sign_in_known(window, cx) else { return };
        (self.account.requesting, self.account.reading, self.account.reads) = (true, false, self.account.reads + 1);
        let epoch = self.account.epoch;
        let (tx, rx) = futures::channel::oneshot::channel();
        self.runtime.spawn(async move { let _ = tx.send(super::sign_in::recheck_device(client, AccountSession { device: None, ..session }, install_id).await); });
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.account.epoch != epoch { return; }
                this.account.requesting = false;
                match answer {
                    Some((session, status)) => {
                        this.sign_in_rechecked(session, status, window, cx);
                        this.account.waiting = Some(status);
                        this.read_connect_account(window, cx);
                    }
                    None => window.push_notification(Notification::error(tr_shared("connect_error_unavailable", &[])), cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Quem entrou sozinho na conta desde que este aparelho está nela.
    fn announce_newcomers(&mut self, source: &AccountSource, devices: &[AccountDevice], own: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dismissed) = self.account_memory().map(|memory| memory.dismissed.clone()) else { return };
        let now = super::side::now_seconds();
        let mut notices = Vec::new();
        for (key, row) in newcomers(devices, own, &dismissed) {
            if !self.account.announced.insert(key.to_owned()) { continue; }
            let newcomer = Newcomer { key: key.to_owned(), device: row.device_id.clone(), name: row.name.clone(), machine: row.kind == "machine" };
            let elapsed = now - row.created_at;
            let when = if elapsed < 60. { tr("since_now") } else { super::side::ago(elapsed) };
            let line = row.city.as_ref().map_or_else(|| when.clone(), |city| format!("{when} · {city}"));
            let (closed, acting) = (cx.entity().downgrade(), cx.entity().downgrade());
            let (source, denied, key) = (source.clone(), newcomer.clone(), newcomer.key.clone());
            // Fechar pelo "Não fui eu" não dispensa o aviso: se a recusa falhar, ele volta.
            let answered = Rc::new(Cell::new(false));
            let pressed = answered.clone();
            notices.push(Notification::new().id1::<NewcomerToast>(SharedString::from(newcomer.key.clone())).placement(Anchor::BottomRight)
                .icon(if newcomer.machine { IconName::Monitor } else { IconName::Smartphone })
                .title(tr_shared("connect_new_device_notice", &[("name", &newcomer.name)])).message(line)
                .on_close(move |window, cx| {
                    if answered.get() { return; }
                    let _ = closed.update(cx, |this, cx| this.change_memory(|memory| { memory.dismissed.insert(key.clone()); }, window, cx));
                })
                .action(move |_, _, cx| {
                    let (owner, source, denied, pressed) = (acting.clone(), source.clone(), denied.clone(), pressed.clone());
                    Button::new("connect-not-me").ghost().text_color(theme::danger_text()).label(tr_shared("connect_not_me", &[]))
                        .on_click(cx.listener(move |notice, _, window, cx| {
                            pressed.set(true);
                            let _ = owner.update(cx, |this, cx| this.deny_newcomer(source.clone(), denied.clone(), window, cx));
                            notice.dismiss(window, cx);
                        }))
                }));
        }
        super::chime::alert(notices, window, cx);
    }

    /// Recusa que falhou não conta como dispensa: o aviso volta na próxima leitura.
    fn deny_newcomer(&mut self, source: AccountSource, newcomer: Newcomer, window: &mut Window, cx: &mut Context<Self>) {
        if !self.account.denying.insert(newcomer.key.clone()) { return; }
        let (tx, rx) = futures::channel::oneshot::channel();
        let (device, epoch) = (newcomer.device.clone(), self.account.epoch);
        self.runtime.spawn(async move {
            let before = source.list().await.machines.unwrap_or_default();
            let denied = source.deny(&device).await;
            // Negar um aparelho tira também o que entrou com ele: só a lista de depois diz o que saiu.
            let after = if denied.is_ok() { source.list().await.machines.ok() } else { None };
            let _ = tx.send(denied.map(|()| (before, after)));
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await.unwrap_or_else(|_| Err(tr_shared("connect_error_unavailable", &[])));
            let _ = this.update_in(cx, |this, window, cx| {
                this.account.denying.remove(&newcomer.key);
                // Saiu da conta na espera: a lista e o que está guardado já não são dela.
                if this.account.epoch != epoch { return; }
                match result {
                    Ok((before, after)) => {
                        this.change_memory(|memory| { memory.dismissed.insert(newcomer.key.clone()); }, window, cx);
                        // Sem a lista nova, sai ao menos o computador negado.
                        let read = after.is_some();
                        let after = after.unwrap_or_else(|| before.iter().filter(|row| !newcomer.machine || row.machine_id != newcomer.name).cloned().collect());
                        let entries = this.entries_at(&gone_hosts(&before, &after));
                        if !entries.is_empty() { this.drop_entries(&entries, window, cx); }
                        // Uma leitura que saiu antes da recusa traria de volta quem acabou de sair.
                        if read {
                            (this.account.list, this.account.reading, this.account.reads) = (Some(Ok(after)), false, this.account.reads + 1);
                        }
                        window.push_notification(Notification::success(tr_shared("connect_not_me_done", &[("name", &newcomer.name)])), cx);
                        this.connect_account_changed(cx);
                    }
                    Err(error) => {
                        this.account.announced.remove(&newcomer.key);
                        window.push_notification(Notification::error(error), cx);
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{AccountWatch, Attempt, EnterFailure, Memory, Standing, ThisComputer, ahead, blocked_by, borrows, connect_hosts, enters_alone, gone_hosts,
        is_name_of, memory_key, name_in_account, newcomers, numbered_name, previous_link, read_memory, retry_minutes, standing, unreleased};
    // O nome explícito vence qualquer `test` trazido por glob.
    use core::prelude::v1::test;
    use hangar_connect_client::{AccountDevice, Code, ConnectMachine, DeviceStatus, Error};
    use std::collections::BTreeSet;

    const HOST: &str = "casa.jeff.hangar.dev.br";

    #[test]
    fn what_was_removed_is_kept_by_account_and_machine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nova").join("memoria.json");
        assert_eq!(read_memory(&path).unwrap(), Memory::default(), "sem arquivo, nada foi tirado");
        let memory = Memory { kept_out: BTreeSet::from([memory_key(HOST).unwrap()]), dismissed: BTreeSet::from(["login-1".to_owned()]),
            this_name: Some("casa".into()) };
        crate::appearance::save_json(Some(path.clone()), 1, &std::sync::Mutex::new(0), &memory).unwrap();
        assert_eq!(read_memory(&path).unwrap(), memory);
        assert_eq!(memory_key("Casa.Jeff.hangar.dev.br"), memory_key(HOST));
        assert_ne!(memory_key("casa.outra.hangar.dev.br"), memory_key(HOST), "a mesma máquina em outra conta é outra escolha");
        for other in ["casa.tail1.ts.net", "hangar.dev.br", "a.b.c.hangar.dev.br", "127.0.0.1"] { assert_eq!(memory_key(other), None, "{other}"); }
        // Ilegível não é vazio: o que foi tirado voltaria.
        std::fs::write(&path, b"{nao e json").unwrap();
        assert!(read_memory(&path).is_err());
    }

    #[test]
    fn a_removed_entry_is_found_by_its_address_or_its_connect_route() {
        use crate::{api::route::ConnectRoute, app::servers::ServerEntry};
        let entry = ServerEntry { address: "https://casa.tail1.ts.net".into(),
            connect: Some(ConnectRoute { url: format!("https://{HOST}"), ..ConnectRoute::default() }), ..ServerEntry::default() };
        assert_eq!(connect_hosts(&entry), ["casa.tail1.ts.net", HOST]);
    }

    fn machine(id: &str) -> ConnectMachine {
        ConnectMachine { machine_id: id.into(), name: id.into(), host: format!("{id}.jeff.hangar.dev.br"), online: true, device_status: None }
    }

    #[test]
    fn who_left_the_account_with_the_denied_device_leaves_the_app() {
        let before = [machine("casa"), machine("intruso"), machine("intruso-2")];
        assert_eq!(gone_hosts(&before, &[machine("casa"), machine("novo")]), ["intruso.jeff.hangar.dev.br", "intruso-2.jeff.hangar.dev.br"]);
        assert!(gone_hosts(&before, &before).is_empty());
    }

    #[test]
    fn a_hangar_here_that_did_not_say_who_it_is_holds_only_what_may_be_it() {
        let api = || crate::api::Api::new("http://127.0.0.1:8765", "token").ok();
        let silent = || ThisComputer { api: api(), ..ThisComputer::default() };
        let stopped = || ThisComputer { unreachable: true, ..ThisComputer::default() };
        for this in [silent(), stopped()] {
            assert!(this.may_be(HOST, "casa") && this.may_be("casa-2.jeff.hangar.dev.br", "casa"), "ele mesmo entraria como se fosse outro");
            for other in ["vps.jeff.hangar.dev.br", "casamento.jeff.hangar.dev.br", "casa-nova.jeff.hangar.dev.br", "casa-10.jeff.hangar.dev.br"] {
                assert!(!this.may_be(other, "casa"), "os outros não esperam por ele: {other}");
            }
        }
        assert!(!ThisComputer { api: api(), read: true, ..ThisComputer::default() }.may_be(HOST, "casa"), "lido, quem diz é o endereço dele");
        assert!(!ThisComputer::default().may_be(HOST, "casa"), "sem Hangar aqui não há o que confundir");
        // O endereço da última leitura fica enquanto ele não responde, e sai quando ele responde que não está em conta nenhuma.
        let known = || Some(ThisComputer { api: api(), host: Some(HOST.into()), read: true, ..ThisComputer::default() });
        assert_eq!(silent().or_before(known()).host.as_deref(), Some(HOST));
        assert_eq!(stopped().or_before(known()).host.as_deref(), Some(HOST));
        assert_eq!(ThisComputer { api: api(), read: true, ..ThisComputer::default() }.or_before(known()).host, None);
        // O nome do sistema e o do Hangar podem ser diferentes; com qualquer um dos dois ele pode estar na conta.
        let named = || Some(ThisComputer { api: api(), id: Some("Notebook_Casa".into()), read: true, ..ThisComputer::default() });
        for this in [silent().or_before(named()), stopped().or_before(named())] {
            for own in ["notebook-casa.jeff.hangar.dev.br", "notebook-casa-2.jeff.hangar.dev.br", "desktop-abc.jeff.hangar.dev.br"] {
                assert!(this.may_be(own, "desktop-abc"), "{own}");
            }
            assert!(!this.may_be("vps.jeff.hangar.dev.br", "desktop-abc"));
        }
        assert_eq!(ThisComputer::default().or_before(named()).id, None, "sem Hangar aqui não sobra o nome dele");
    }

    #[test]
    fn a_computer_enters_the_account_with_the_name_it_has_in_hangar() {
        let before = || Some(("jeff".to_owned(), "sala".to_owned()));
        let id = || Some("Notebook_Casa".to_owned());
        assert_eq!(name_in_account(before(), "jeff", id(), "desktop-abc"), "sala", "de volta à mesma conta, o nome que ele tinha nela");
        assert_eq!(name_in_account(before(), "outra", id(), "desktop-abc"), "notebook-casa");
        assert_eq!(name_in_account(None, "jeff", None, "desktop-abc"), "desktop-abc", "sem o do Hangar, o do sistema");
    }

    #[test]
    fn a_computer_off_the_account_keeps_the_name_it_had_there() {
        let status = serde_json::json!({"linked": false, "previous": {"account": "jeff", "machine_id": "notebook"}});
        let this = ThisComputer { previous: previous_link(&status), read: true, ..ThisComputer::default() };
        assert_eq!(this.previous, Some(("jeff".to_owned(), "notebook".to_owned())));
        assert!(this.was("notebook.jeff.hangar.dev.br"), "a linha dele na conta não entra como outro computador");
        for other in [HOST, "notebook.outra.hangar.dev.br"] { assert!(!this.was(other), "{other}"); }
        let linked = ThisComputer { host: Some(HOST.into()), ..this };
        assert!(!linked.was("notebook.jeff.hangar.dev.br"), "ligado, quem diz é o endereço de agora");
        for old in [serde_json::json!({"linked": false}), serde_json::json!({"previous": {"account": "jeff", "machine_id": ""}})] { assert_eq!(previous_link(&old), None); }
    }

    #[test]
    fn a_refused_credential_reads_the_account_again_once() {
        let mut watch = AccountWatch::default();
        assert!(watch.credential_answered(HOST.into(), true) && watch.refused.contains(HOST));
        assert!(!watch.credential_answered(HOST.into(), true), "a mesma recusa não relê a conta a cada resposta");
        assert!(!watch.credential_answered(HOST.into(), false) && watch.refused.is_empty());
    }

    #[test]
    fn a_dropped_read_is_neither_a_release_nor_a_refusal() {
        let refused = |error: &u16| *error == 403;
        assert_eq!([Ok(()), Err(403), Err(502)].map(|devices: Result<(), u16>| blocked_by(&devices, refused)), [Some(false), Some(true), None]);
        let mut watch = AccountWatch::default();
        assert!(watch.release_read(Some(true), Some(true), Some(DeviceStatus::Pending)));
        assert!(!watch.release_read(None, None, None), "a queda não conta como mudança, e o aviso não se repete");
        assert_eq!((watch.waiting, watch.blocked), (Some(DeviceStatus::Pending), true));
        watch.attempts.insert("a".into(), Attempt::Failed { error: "pendente".into(), next: None, dropped: true });
        assert!(watch.release_read(Some(false), Some(false), None));
        assert!(watch.waiting.is_none() && !watch.blocked && watch.attempts.is_empty());
        assert!(!watch.release_read(None, None, None) && !watch.blocked, "liberado continua liberado na queda");
    }

    #[test]
    fn who_waits_for_the_release_is_not_a_failure() {
        let pending = ConnectMachine { device_status: Some("pending".into()), ..machine("casa") };
        let approved = ConnectMachine { device_status: Some("approved".into()), ..machine("casa") };
        assert!(unreleased(&pending) && !unreleased(&approved) && !unreleased(&machine("casa")));
        let failed = || Attempt::Failed { error: "recusado".into(), next: None, dropped: true };
        let mut watch = AccountWatch::default();
        for host in [HOST, "vps.jeff.hangar.dev.br"] { watch.attempts.insert(host.into(), failed()); }
        watch.tries.insert(HOST.into(), 2);
        watch.forget_unreleased(&[pending, machine("vps")]);
        assert!(enters_alone(true, false, watch.attempts.get(HOST), 0.), "liberado, entra na leitura seguinte");
        assert!(watch.tries.is_empty());
        assert_eq!(watch.attempts.get("vps.jeff.hangar.dev.br"), Some(&failed()), "a recusa de outro continua");
    }

    #[test]
    fn a_release_forgets_the_refusals_and_keeps_what_is_running() {
        let mut watch = AccountWatch::default();
        watch.attempts.insert("a".into(), Attempt::Failed { error: "pendente".into(), next: None, dropped: true });
        watch.attempts.insert("b".into(), Attempt::Asking);
        watch.tries.insert("a".into(), 3);
        watch.forget_failures();
        assert_eq!(watch.attempts.into_iter().collect::<Vec<_>>(), [("b".to_owned(), Attempt::Asking)]);
        assert!(watch.tries.is_empty());
    }

    #[test]
    fn a_taken_name_gets_a_number_and_still_fits() {
        assert_eq!([1, 2, 3].map(|n| numbered_name("notebook", n)), ["notebook", "notebook-2", "notebook-3"]);
        let long = format!("{}-b", "a".repeat(29));
        assert_eq!(numbered_name(&"a".repeat(32), 2), format!("{}-2", "a".repeat(30)));
        assert_eq!(numbered_name(&long, 2), format!("{}-2", "a".repeat(29)), "sem hífen dobrado, que o serviço recusa");
        assert!(is_name_of(&numbered_name(&long, 2), &long), "o nome cortado para caber ainda é deste");
    }

    #[test]
    fn waits_grow_and_the_last_one_repeats() {
        let minutes: Vec<u64> = (1..=6).map(retry_minutes).collect();
        assert_eq!(minutes, [1, 5, 15, 60, 60, 60]);
    }

    #[test]
    fn a_machine_enters_alone_once_at_a_time_and_never_after_a_refusal() {
        let now = 1_000.;
        let failed = |next| Attempt::Failed { error: "x".into(), next, dropped: true };
        assert!(enters_alone(true, false, None, now));
        assert!(!enters_alone(false, false, None, now), "desligado entra quando ligar");
        assert!(!enters_alone(true, true, None, now), "tirado deste app não volta sozinho");
        assert!(!enters_alone(true, false, Some(&Attempt::Asking), now) && !enters_alone(true, false, Some(&Attempt::Waiting), now));
        assert!(enters_alone(true, false, Some(&failed(Some(now))), now));
        assert!(!enters_alone(true, false, Some(&failed(Some(now + 1.))), now));
        assert!(!enters_alone(true, false, Some(&failed(None)), now), "recusa espera a pessoa");
        let retry = |error: Error| EnterFailure::of_client(&error, String::new()).retry;
        assert!(retry(Error::network("timeout")) && retry(Error::new(Code::ConnectRequestFailed, Some(502))));
        for (code, status) in [(Code::ConnectDeviceDenied, None), (Code::ConnectApprovalExpired, None), (Code::ConnectTokenLost, None),
            (Code::ConnectTooManyAttempts, Some(429)), (Code::ConnectRequestFailed, Some(403))] {
            assert!(!retry(Error::new(code, status)), "{code:?}");
        }
        let refused = |code: &str| EnterFailure::of_server(&crate::api::Failure { status: Some(403), code: Some(code.into()), ..crate::api::Failure::local("x") }, String::new()).retry;
        assert!(refused("connect_peer_pending") && !refused("connect_peer_revoked"), "a espera da liberação acaba sozinha");
    }

    #[test]
    fn the_server_key_enters_only_after_two_drops_and_never_over_an_answer() {
        let client = |code, status| EnterFailure::of_client(&Error::new(code, status), String::new());
        let server = |status, code: &str| EnterFailure::of_server(&crate::api::Failure { status, code: Some(code.into()), ..crate::api::Failure::local("x") }, String::new());
        for drop in [client(Code::NetworkFailed, None), client(Code::ConnectRequestFailed, Some(502)), server(None, ""), server(Some(502), "connect_service_failed")] {
            assert!(!borrows(&drop, 1, false), "uma queda passa sozinha, e a credencial própria é melhor");
            assert!(borrows(&drop, 2, false));
            assert!(!borrows(&drop, 9, true), "a queda depois de um não continua sendo não");
        }
        for answer in [client(Code::ConnectDeviceDenied, None), client(Code::ConnectApprovalExpired, None), client(Code::ConnectTooManyAttempts, Some(429)),
            client(Code::ConnectRequestFailed, Some(404)), client(Code::CredentialsMismatch, Some(401)), server(Some(403), "connect_peer_pending"),
            server(Some(429), "connect_peer_refused")] {
            assert!(!borrows(&answer, 9, false), "{answer:?}");
        }
    }

    #[test]
    fn an_unreadable_reply_is_not_a_drop() {
        let failure = crate::api::Failure { uncertain: true, code: Some("invalid_response".into()), ..crate::api::Failure::local("delivery_uncertain") };
        let failure = EnterFailure::of_server(&failure, String::new());
        assert!(!failure.dropped && failure.retry, "{failure:?}");
        let relayed = crate::api::Failure { status: Some(502), code: Some("connect_peer_invalid".into()), ..crate::api::Failure::local("x") };
        assert!(!EnterFailure::of_server(&relayed, String::new()).dropped);
    }

    #[test]
    fn a_failure_that_retries_by_itself_does_not_ask_for_the_person() {
        let failed = |next, dropped| Attempt::Failed { error: "motivo".into(), next, dropped };
        let seen = |attempt: &Attempt| ahead(standing(false, false, true, false, false, Some(attempt)), Some(attempt));
        assert_eq!(seen(&failed(Some(10.), true)), None);
        assert_eq!(seen(&failed(Some(10.), false)), Some(Standing::Failed("motivo".into())), "a liberação pendente quem resolve é a pessoa");
        assert_eq!(seen(&failed(None, false)), Some(Standing::Failed("motivo".into())));
        assert_eq!(seen(&Attempt::Waiting), Some(Standing::Waiting));
        assert_eq!(ahead(Standing::Out, None), None);
    }

    #[test]
    fn a_release_forgets_who_said_no() {
        let mut watch = AccountWatch::default();
        watch.answered.insert(HOST.into());
        watch.forget_failures();
        assert!(watch.answered.is_empty());
    }

    #[test]
    fn the_row_says_where_the_machine_stands() {
        let failed = Attempt::Failed { error: "rede".into(), next: None, dropped: true };
        assert_eq!(standing(false, true, false, false, false, None), Standing::InApp);
        assert_eq!(standing(false, false, false, false, false, None), Standing::WhenOn);
        assert_eq!(standing(false, false, true, true, false, None), Standing::Out);
        assert_eq!(standing(false, false, true, false, false, Some(&Attempt::Waiting)), Standing::Waiting);
        assert_eq!(standing(false, false, true, false, false, Some(&failed)), Standing::Failed("rede".into()));
        assert_eq!(standing(true, false, true, false, false, None), Standing::This);
        assert_eq!(standing(false, false, false, false, true, Some(&failed)), Standing::Waiting, "espera a liberação, ligado ou não");
        assert_eq!(standing(false, false, true, true, true, None), Standing::Out, "tirado daqui não entra ao ser liberado");
    }

    fn device(id: &str, kind: &str, created_at: f64, login: Option<&str>) -> AccountDevice {
        AccountDevice { device_id: id.into(), name: id.into(), status: "approved".into(), kind: kind.into(), created_at, approved_at: None, revoked_at: None,
            install_code: None, last_used: None, city: None, test: false, self_approved: true, login: login.map(Into::into) }
    }

    #[test]
    fn the_notice_is_one_per_login_and_only_for_who_came_after_by_itself() {
        let released = AccountDevice { self_approved: false, ..device("liberado", "device", 30., Some("l4")) };
        let revoked = AccountDevice { status: "revoked".into(), ..device("tirado", "device", 30., Some("l5")) };
        let rows = [device("eu", "device", 10., Some("l1")), device("meu-pc", "machine", 11., Some("l1")), device("antigo", "device", 5., Some("l0")),
            device("app-linux", "device", 20., Some("l2")), device("linux", "machine", 21., Some("l2")), device("celular", "device", 22., None), released, revoked];
        let keys = |dismissed: &[&str]| newcomers(&rows, "eu", &dismissed.iter().map(|key| (*key).to_owned()).collect())
            .into_iter().map(|(key, row)| (key.to_owned(), row.device_id.clone())).collect::<Vec<_>>();
        assert_eq!(keys(&[]), [("l2".to_owned(), "linux".to_owned()), ("celular".to_owned(), "celular".to_owned())]);
        assert_eq!(keys(&["l2"]), [("celular".to_owned(), "celular".to_owned())], "dispensado não volta");
        assert!(newcomers(&rows, "outro", &BTreeSet::new()).is_empty(), "sem a linha deste aparelho não se sabe quem veio depois");
    }
}
