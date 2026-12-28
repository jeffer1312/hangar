//! Os computadores da conta do Connect entram sozinhos neste app, ao entrar na conta e enquanto ele está aberto. O que a
//! pessoa tirou daqui fica guardado e só volta pelo "Adicionar". Sai daqui também o aviso de quem entrou na conta sem
//! ninguém liberar.
use super::*;
use super::servers::ServerEntry;
use super::sign_in::Client;
use hangar_connect_client::{AccountDevice, AccountSession, CONNECT_SERVICE_URL, Code, ConnectMachine, MachineEntry};
use std::collections::BTreeSet;

/// A volta do relógio. A conta só é relida quando a última leitura passa de `READ_EVERY`, ou de `READ_ENTERED` com a tela
/// "Você entrou" aberta.
const TICK: Duration = Duration::from_secs(5);
const READ_EVERY: Duration = Duration::from_secs(60);
const READ_ENTERED: Duration = Duration::from_secs(15);
/// Espera entre as tentativas de um computador que não respondeu, em minutos; a última se repete.
const RETRY_MINUTES: [u64; 4] = [1, 5, 15, 60];
/// O brilho da linha que acabou de entrar.
pub(super) const FLASH: Duration = Duration::from_millis(2200);

/// O que a pessoa escolheu neste computador, por serviço, conta e máquina: sobrevive a sair e entrar.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Memory {
    /// Fora deste app: tirado pela pessoa, ou que recusou a credencial guardada. Só o "Adicionar" o traz de volta.
    kept_out: BTreeSet<String>,
    /// Os avisos de aparelho novo já dispensados.
    dismissed: BTreeSet<String>,
}

fn memory_path() -> std::io::Result<PathBuf> {
    appearance::dir().map(|dir| dir.join("connect-app-machines.json")).ok_or_else(|| std::io::Error::other("sem pasta de configuração"))
}

/// Arquivo que existe e não se lê é erro: tomado por vazio, devolveria ao app o que a pessoa tirou.
fn read_memory(path: &std::path::Path) -> std::io::Result<Memory> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Memory::default()),
        Err(error) => Err(error),
    }
}

fn write_memory(path: &std::path::Path, memory: &Memory) -> std::io::Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(memory).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, path)
}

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
    [Some(entry.address.as_str()), entry.connect.as_ref().map(|route| route.url.as_str())].into_iter().flatten()
        .filter_map(|address| url::Url::parse(address).ok()?.host_str().map(str::to_owned)).collect()
}

/// A entrada de um computador que ainda não terminou. `next`: quando tenta de novo sozinho (segundos Unix); sem ele, só pelo
/// toque da pessoa.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Attempt { Asking, Waiting, Failed { error: String, next: Option<f64> } }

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
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EnterFailure { pub(super) text: String, pub(super) retry: bool }

impl EnterFailure {
    pub(super) fn of_client(error: &hangar_connect_client::Error, text: String) -> Self {
        let retry = match error.status() { Some(status) => status >= 500, None => error.code() == Code::NetworkFailed };
        Self { text, retry }
    }

    pub(super) fn of_server(error: &Failure, text: String) -> Self { Self { text, retry: error.status.is_none_or(|status| status >= 500) } }
}

/// A situação de um computador da conta neste app.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Standing { This, InApp, Adding, Waiting, WhenOn, Failed(String), Out }

fn standing(this: bool, in_app: bool, online: bool, kept_out: bool, attempt: Option<&Attempt>) -> Standing {
    match attempt {
        _ if this => Standing::This,
        _ if in_app => Standing::InApp,
        Some(Attempt::Asking) => Standing::Adding,
        Some(Attempt::Waiting) => Standing::Waiting,
        _ if kept_out => Standing::Out,
        _ if !online => Standing::WhenOn,
        Some(Attempt::Failed { error, .. }) => Standing::Failed(error.clone()),
        None => Standing::Out,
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

/// `own`: a linha de quem lê (este app ou o servidor). `blocked`: a conta ainda não liberou este app.
struct Listed { machines: Result<Vec<ConnectMachine>, ListFailure>, devices: Vec<AccountDevice>, own: Option<String>, blocked: bool }

impl AccountSource {
    async fn list(&self) -> Listed {
        match self {
            Self::Account { client, session, .. } => {
                let (machines, devices) = futures::future::join(client.list_machines(session), client.list_account_devices(session)).await;
                let blocked = devices.as_ref().is_err_and(|error| matches!(error.code(),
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
                let devices: Vec<AccountDevice> = devices.ok().and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
                let body = match machines {
                    Ok(value) => serde_json::from_value::<Body>(value).map_err(|_| ListFailure::Text(tr("invalid_response"))),
                    // Servidor fora da conta, ou de antes do Connect: não há lista a ler.
                    Err(error) if matches!(error.status, Some(404 | 409)) => Err(ListFailure::Unlinked),
                    Err(error) => Err(ListFailure::Text(super::connect::failure_text(&error))),
                };
                let own = body.as_ref().ok().and_then(|body| devices.iter().find(|row| row.kind == "machine" && row.name == body.this.machine_id))
                    .map(|row| row.device_id.clone());
                Listed { machines: body.map(|body| body.machines), devices, own, blocked: false }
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
}

/// `Search` pergunta ao sistema pelo serviço instalado: uma vez por abertura do app.
enum Local { Known(Api), Search, Absent }

async fn read_this(local: Local) -> ThisComputer {
    let (api, found) = match local {
        Local::Known(api) => (Some(api), None),
        Local::Absent => (None, None),
        Local::Search => match super::setup::local_server().await {
            Some((address, token)) => (Api::new(&address, &token).ok(), Some((address, token))),
            None => (None, None),
        },
    };
    let Some(api) = api else { return ThisComputer::default() };
    match super::connect::read_status(&api).await {
        Ok(status) => ThisComputer { host: status["host"].as_str().map(str::to_owned), link_session: status["link_session"] == true, read: true, api: Some(api), found },
        Err(error) => {
            crate::log_line(&format!("connect: o estado deste computador não foi lido codigo={}", error.code.as_deref().unwrap_or("sem_resposta")));
            ThisComputer { api: Some(api), found, ..ThisComputer::default() }
        }
    }
}

/// `base`, `base-2`, `base-3`…, sem passar dos 32 caracteres que o serviço aceita.
fn numbered_name(base: &str, n: usize) -> String {
    if n == 1 { return base.to_owned(); }
    let suffix = format!("-{n}");
    let kept: String = base.chars().take(32 - suffix.len()).collect();
    format!("{}{suffix}", kept.trim_end_matches('-'))
}

/// Liga o Hangar de `api` à conta com a sessão do app e devolve o estado do Connect dele. Nome já usado por outro computador nunca
/// é tomado: tenta o seguinte.
pub(super) async fn link_this_computer(api: &Api, account: &str, token: &str, base: &str) -> Result<Value, Failure> {
    let mut n = 1;
    loop {
        let body = json!({"service_url": CONNECT_SERVICE_URL, "account": account, "session_token": token, "only_new": true,
            "machine_name": numbered_name(base, n), "create_account": false});
        match api.server_send(reqwest::Method::POST, &["connect", "link"], Some(body), 180).await {
            Err(error) if n < 9 && error.code.as_deref() == Some("connect_machine_taken") => n += 1,
            reply => return reply,
        }
    }
}

/// Os dois computadores se ligam para as sessões de um falarem com as do outro, como o "Adicionar" da tela sempre fez.
async fn link_computers(api: Api, machine: ConnectMachine) {
    let outcome = async {
        let list = api.server_read(&["connect", "machines"], &[], 15).await?;
        let apart = list["machines"].as_array().is_some_and(|rows| rows.iter().any(|row| row["host"] == machine.host.as_str() && row["added"] == false));
        if !apart { return Ok(()); }
        api.server_send(reqwest::Method::POST, &["connect", "peers", &machine.machine_id, "link"], None, 15).await.map(drop)
    };
    if let Err(error) = outcome.await {
        crate::log_line(&format!("connect: os computadores não se ligaram codigo={}", error.code.as_deref().unwrap_or("sem_resposta")));
    }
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

#[derive(Clone)]
struct Newcomer { key: String, device: String, name: String, machine: bool }

struct NewcomerToast;

#[derive(Default)]
pub(in crate::app) struct AccountWatch {
    memory: Option<Memory>,
    memory_failing: bool,
    pub(super) list: Option<Result<Vec<ConnectMachine>, String>>,
    pub(super) this: Option<ThisComputer>,
    /// Por endereço: o pedido que ainda não terminou, e quando cada um entrou, para o brilho da linha.
    attempts: HashMap<String, Attempt>,
    added_at: HashMap<String, Instant>,
    /// Falhas seguidas de cada um: o tamanho da espera.
    tries: HashMap<String, usize>,
    announced: HashSet<String>,
    denying: HashSet<String>,
    /// O nome com que este computador está entrando na conta: a máquina nova dela não pode entrar aqui como se fosse outra.
    pub(super) linking: Option<String>,
    reading: bool,
    last_read: Option<Instant>,
    failing: bool,
    /// Sair da conta muda o número: a resposta de antes não entra mais.
    epoch: u64,
}

impl Hangar {
    pub(super) fn start_account_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            if this.update_in(cx, |this, window, cx| this.account_tick(window, cx)).is_err() { break; }
        }).detach();
    }

    fn account_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entered = self.sign_in.entered();
        // No meio da entrada quem manda é a tela dela.
        if !entered && (self.api.is_none() || self.sign_in.in_flow()) { return; }
        let every = if entered { READ_ENTERED } else { READ_EVERY };
        if self.account.last_read.is_none_or(|at| at.elapsed() >= every) { self.read_connect_account(window, cx); }
    }

    /// A sessão guardada no app; sem ela, o servidor conectado.
    fn account_source(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AccountSource> {
        if let Some((client, session, install_id)) = self.sign_in_known(window, cx) { return Some(AccountSource::Account { client, session, install_id }); }
        if self.active_invite() { return None; }
        let api = self.api.clone()?;
        Some(AccountSource::Server { api, label: self.vault_machine_label(&self.active_key(), cx) })
    }

    pub(super) fn read_connect_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.reading { return; }
        let Some(source) = self.account_source(window, cx) else { return };
        let local = match (self.this_machine_api(), &self.account.this) {
            (Some(api), _) => Local::Known(api),
            (None, None) => Local::Search,
            (None, Some(this)) => this.api.clone().map_or(Local::Absent, Local::Known),
        };
        (self.account.reading, self.account.last_read) = (true, Some(Instant::now()));
        let epoch = self.account.epoch;
        let (tx, rx) = futures::channel::oneshot::channel();
        self.runtime.spawn(async move {
            let (listed, this) = futures::future::join(source.list(), read_this(local)).await;
            let _ = tx.send((source, listed, this));
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = rx.await.ok();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.account.epoch != epoch { return; }
                this.account.reading = false;
                if let Some((source, listed, computer)) = read { this.account_was_read(source, listed, computer, window, cx); }
            });
        }).detach();
    }

    fn account_was_read(&mut self, source: AccountSource, listed: Listed, computer: ThisComputer, window: &mut Window, cx: &mut Context<Self>) {
        self.account.this = Some(computer);
        let entered = self.sign_in.entered();
        let machines = match listed.machines {
            Ok(machines) => machines,
            Err(ListFailure::Ended) => return self.sign_in_ended(window, cx),
            Err(ListFailure::Unlinked) => { self.account.list = None; return; }
            // A lista boa de antes fica; a queda vai ao diário uma vez.
            Err(ListFailure::Text(text)) => {
                if !std::mem::replace(&mut self.account.failing, true) { crate::log_line(&format!("connect: os computadores da conta não foram lidos: {text}")); }
                if !matches!(self.account.list, Some(Ok(_))) { self.account.list = Some(Err(text)); }
                if entered { cx.notify(); }
                return;
            }
        };
        self.account.failing = false;
        self.account.list = Some(Ok(machines.clone()));
        // Antes de adicionar os outros: este computador entra na lista pelo endereço dele, não pelo do Connect.
        if entered { self.sign_in_list_read(window, cx); }
        if !listed.blocked { self.add_missing(&source, &machines, window, cx); }
        if !entered && let Some(own) = listed.own { self.announce_newcomers(&source, &listed.devices, &own, window, cx); }
        self.connect_account_changed(cx);
        if entered { cx.notify(); }
    }

    /// Cada computador ligado da conta que falta neste app ganha um pedido.
    pub(super) fn add_missing(&mut self, source: &AccountSource, machines: &[ConnectMachine], window: &mut Window, cx: &mut Context<Self>) {
        // Sem saber qual deles é este computador, ele entraria uma segunda vez.
        if self.account.this.is_none() || self.account_memory().is_none() { return; }
        let now = super::side::now_seconds();
        let missing: Vec<ConnectMachine> = machines.iter().filter(|machine| !self.is_this_host(&machine.host) && !self.in_app_list(&machine.host)
            && enters_alone(machine.online, self.kept_out(&machine.host), self.account.attempts.get(&machine.host), now)).cloned().collect();
        for machine in missing { self.enter_account_machine(source.clone(), machine, false, window, cx); }
    }

    fn is_this_host(&self, host: &str) -> bool {
        self.account.this.as_ref().and_then(|this| this.host.as_deref()) == Some(host)
            || self.account.linking.as_deref().is_some_and(|base| split_host(host).is_some_and(|(machine, _)| machine.starts_with(base)))
    }

    fn kept_out(&self, host: &str) -> bool {
        self.account.memory.as_ref().is_some_and(|memory| memory_key(host).is_some_and(|key| memory.kept_out.contains(&key)))
    }

    pub(super) fn account_standing(&self, host: &str, online: bool) -> Standing {
        standing(self.is_this_host(host), self.in_app_list(host), online, self.kept_out(host), self.account.attempts.get(host))
    }

    /// Entrou há pouco: a linha brilha.
    pub(super) fn just_added(&self, host: &str) -> bool { self.account.added_at.get(host).is_some_and(|at| at.elapsed() < FLASH) }

    /// "Adicionar" e "Tentar de novo": desfaz o "Tirar deste app" e pede já; desligado, ele entra quando ligar.
    pub(super) fn add_by_hand(&mut self, machine: ConnectMachine, source: Option<AccountSource>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.account.attempts.get(&machine.host), Some(Attempt::Asking | Attempt::Waiting)) { return; }
        if self.kept_out(&machine.host) && let Some(key) = memory_key(&machine.host) {
            self.change_memory(|memory| { memory.kept_out.remove(&key); }, window, cx);
        }
        self.account.attempts.remove(&machine.host);
        if machine.online && let Some(source) = source.or_else(|| self.account_source(window, cx)) {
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
        let (host, name, epoch) = (machine.host.clone(), machine.name.clone(), self.account.epoch);
        let (tx, rx) = futures::channel::oneshot::channel();
        let (waiting, asked) = futures::channel::oneshot::channel::<()>();
        self.runtime.spawn(async move {
            let result = source.enter(&machine, move || { let _ = waiting.send(()); }).await;
            let entered = result.is_ok();
            // O token sai uma vez só: a lista o guarda antes de qualquer outro pedido.
            let _ = tx.send(result);
            if entered && let Some(api) = link { link_computers(api, machine).await; }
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
            let _ = this.update_in(cx, |this, _, cx| {
                if this.account.epoch != epoch { return; }
                this.account.attempts.remove(&host);
                match result {
                    Ok(Ok((entry, machine_id))) => {
                        this.account.tries.remove(&host);
                        this.account.added_at.insert(host, Instant::now());
                        this.keep_entered(super::servers::new_id(), entry, machine_id, cx);
                        this.connect_account_changed(cx);
                    }
                    Ok(Err(failure)) => {
                        this.account.tries.insert(host.clone(), tries + 1);
                        let next = failure.retry.then(|| super::side::now_seconds() + (60 * retry_minutes(tries + 1)) as f64);
                        this.account.attempts.insert(host, Attempt::Failed { error: failure.text, next });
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
            match memory_path().and_then(|path| read_memory(&path)) {
                Ok(memory) => (self.account.memory, self.account.memory_failing) = (Some(memory), false),
                Err(error) => if !std::mem::replace(&mut self.account.memory_failing, true) {
                    crate::log_line(&format!("connect: o que foi tirado deste app não foi lido codigo={:?}", error.kind()));
                },
            }
        }
        self.account.memory.as_mut()
    }

    fn change_memory(&mut self, change: impl FnOnce(&mut Memory), window: &mut Window, cx: &mut Context<Self>) {
        let written = match self.account_memory() {
            None => Err(std::io::Error::other("arquivo sem leitura")),
            Some(memory) => {
                let before = memory.clone();
                change(memory);
                if *memory == before { return; }
                memory_path().and_then(|path| write_memory(&path, memory))
            }
        };
        if let Err(error) = written {
            crate::log_line(&format!("connect: o que foi tirado deste app não foi guardado codigo={:?}", error.kind()));
            window.push_notification(Notification::warning(tr_shared("connect_app_memory_failed", &[])), cx);
        }
    }

    /// Os computadores destes endereços não voltam sozinhos.
    pub(super) fn keep_out(&mut self, hosts: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<String> = hosts.iter().filter_map(|host| memory_key(host)).collect();
        if keys.is_empty() { return; }
        for host in &hosts { self.account.attempts.remove(host); }
        self.change_memory(|memory| memory.kept_out.extend(keys), window, cx);
    }

    /// Saiu da conta: o que estava em voo era dela.
    pub(super) fn account_left(&mut self) {
        let account = &mut self.account;
        (account.epoch, account.reading, account.last_read, account.list) = (account.epoch + 1, false, None, None);
        account.attempts.clear();
        account.tries.clear();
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
            notices.push(Notification::new().id1::<NewcomerToast>(SharedString::from(newcomer.key.clone())).placement(Anchor::BottomRight)
                .icon(if newcomer.machine { IconName::Monitor } else { IconName::Smartphone })
                .title(tr_shared("connect_new_device_notice", &[("name", &newcomer.name)])).message(line)
                .on_close(move |window, cx| {
                    let _ = closed.update(cx, |this, cx| if !this.account.denying.contains(&key) {
                        this.change_memory(|memory| { memory.dismissed.insert(key.clone()); }, window, cx);
                    });
                })
                .action(move |_, _, cx| {
                    let (owner, source, denied) = (acting.clone(), source.clone(), denied.clone());
                    Button::new("connect-not-me").ghost().text_color(theme::danger_text()).label(tr_shared("connect_not_me", &[]))
                        .on_click(cx.listener(move |notice, _, window, cx| {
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
        let device = newcomer.device.clone();
        self.runtime.spawn(async move { let _ = tx.send(source.deny(&device).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await.unwrap_or_else(|_| Err(tr_shared("connect_error_unavailable", &[])));
            let _ = this.update_in(cx, |this, window, cx| {
                this.account.denying.remove(&newcomer.key);
                match result {
                    Ok(()) => {
                        this.change_memory(|memory| { memory.dismissed.insert(newcomer.key.clone()); }, window, cx);
                        if newcomer.machine { this.drop_denied(&newcomer.name, window, cx); }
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

    /// O computador negado já tinha entrado sozinho neste app: sai junto.
    fn drop_denied(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.account.list.as_ref().and_then(|list| list.as_ref().ok())
            .and_then(|list| list.iter().find(|row| row.machine_id == machine)).map(|row| row.host.clone()) else { return };
        let address = super::servers::norm(&format!("https://{host}"));
        let entries: Vec<String> = self.servers.iter().filter(|entry| super::servers::norm(&entry.address) == address).map(|entry| entry.id.clone()).collect();
        if !entries.is_empty() { self.forget_entries(&entries, window, cx); }
    }
}

#[cfg(test)]
mod tests {
    use super::{Attempt, EnterFailure, Memory, Standing, connect_hosts, enters_alone, memory_key, newcomers, numbered_name, read_memory, retry_minutes, standing, write_memory};
    // O nome explícito vence qualquer `test` trazido por glob.
    use core::prelude::v1::test;
    use hangar_connect_client::{AccountDevice, Code, Error};
    use std::collections::BTreeSet;

    const HOST: &str = "casa.jeff.hangar.dev.br";

    #[test]
    fn what_was_removed_is_kept_by_account_and_machine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nova").join("memoria.json");
        assert_eq!(read_memory(&path).unwrap(), Memory::default(), "sem arquivo, nada foi tirado");
        let memory = Memory { kept_out: BTreeSet::from([memory_key(HOST).unwrap()]), dismissed: BTreeSet::from(["login-1".to_owned()]) };
        write_memory(&path, &memory).unwrap();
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

    #[test]
    fn a_taken_name_gets_a_number_and_still_fits() {
        assert_eq!([1, 2, 3].map(|n| numbered_name("notebook", n)), ["notebook", "notebook-2", "notebook-3"]);
        let long = format!("{}-b", "a".repeat(29));
        assert_eq!(numbered_name(&"a".repeat(32), 2), format!("{}-2", "a".repeat(30)));
        assert_eq!(numbered_name(&long, 2), format!("{}-2", "a".repeat(29)), "sem hífen dobrado, que o serviço recusa");
    }

    #[test]
    fn waits_grow_and_the_last_one_repeats() {
        let minutes: Vec<u64> = (1..=6).map(retry_minutes).collect();
        assert_eq!(minutes, [1, 5, 15, 60, 60, 60]);
    }

    #[test]
    fn a_machine_enters_alone_once_at_a_time_and_never_after_a_refusal() {
        let now = 1_000.;
        let failed = |next| Attempt::Failed { error: "x".into(), next };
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
    }

    #[test]
    fn the_row_says_where_the_machine_stands() {
        let failed = Attempt::Failed { error: "rede".into(), next: None };
        assert_eq!(standing(false, true, false, false, None), Standing::InApp);
        assert_eq!(standing(false, false, false, false, None), Standing::WhenOn);
        assert_eq!(standing(false, false, true, true, None), Standing::Out);
        assert_eq!(standing(false, false, true, false, Some(&Attempt::Waiting)), Standing::Waiting);
        assert_eq!(standing(false, false, true, false, Some(&failed)), Standing::Failed("rede".into()));
        assert_eq!(standing(true, false, true, false, None), Standing::This);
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
